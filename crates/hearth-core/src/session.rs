//! Sans-IO `AgentSession`: deterministic state machine with Inbox (`Steer`/`Followup`/`ask_user`),
//! Level-1/Level-2 Skill progressive disclosure, approval gate, and snapshot persistence.

use crate::hooks::{PreToolHookDecision, SessionHook};
use crate::inbox::Inbox;
use crate::policy::{evaluate_tool_call_with_rules, ApprovalDecision};
use crate::pricing::{estimate_cost_usd, SessionMetrics};
use crate::skill::{SkillRegistry, SKILL_TOOL_NAME};
use crate::sse::{
    build_anthropic_messages_request_with_options, build_gemini_generate_content_request_with_options,
    build_openai_chat_request_with_options, ProviderKind, RequestOptions, SseDecoder, StreamDelta,
    WireMessage, WireToolCall, WireToolFunction,
};
use hearth_proto::{
    estimate_tokens, ApprovalRequest, ContentBlock, ErrorCode, ErrorInfo, FinishReason,
    HearthError, HttpRequestSpec, InboxKind, NextAction, PermissionEffect, PermissionRule,
    ReasoningEffort, ResponseFormat, RiskLevel, SessionEvent, SessionMode, SessionPhase,
    StepOutput, TokenUsage, ToolCallRequest, ToolSpec, UserPart,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;

/// Built-in interactive user question tool name.
pub const ASK_USER_TOOL_NAME: &str = "ask_user";

/// Built-in multi-agent delegation tool name (`delegate_task`).
pub const DELEGATE_TASK_TOOL_NAME: &str = "delegate_task";

/// Declarative specification for spawning an isolated child `AgentSession`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SubagentSpec {
    /// Human-readable role name (e.g. `"researcher"`, `"reviewer"`).
    pub role: String,
    /// System prompt governing the child session.
    pub system_prompt: String,
    /// Optional provider override (inherits parent's active provider if omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderKind>,
    /// Optional base URL override (inherits parent's active base_url if omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Optional API key override (inherits parent's active api_key if omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Optional model override (inherits parent's active model if omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Optional tool allowlist; when `Some`, only listed tools from the parent are exposed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_tools: Option<Vec<String>>,
    /// Optional per-turn cap override (defaults to `parent.max_turns.min(8)`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u32>,
    /// Optional hard USD cost cap for the child session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
    /// Optional execution mode override (`Normal` or read-only `Plan`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<SessionMode>,
}

/// Secondary provider/model profile used for automatic failover on 429/5xx/transport errors.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FallbackProfile {
    #[serde(default)]
    pub provider: ProviderKind,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_headers: Vec<(String, String)>,
}

/// Lightweight public metadata for a saved session checkpoint.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckpointSummary {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub turn_id: u64,
    pub message_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct SessionCheckpoint {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    turn_id: u64,
    message_count: usize,
    usage: TokenUsage,
    estimated_cost_usd: f64,
    messages: Vec<WireMessage>,
}

#[derive(Default)]
struct HookList(Vec<Arc<dyn SessionHook>>);

impl std::fmt::Debug for HookList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookList")
            .field("len", &self.0.len())
            .finish()
    }
}

/// Static configuration for an `AgentSession`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionConfig {
    #[serde(default)]
    pub provider: ProviderKind,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub system_prompt: String,
    #[serde(default = "default_max_turns")]
    pub max_turns: u32,
    #[serde(default = "default_max_tokens")]
    pub max_total_tokens: u64,
    #[serde(default = "default_max_output_tokens")]
    pub max_output_tokens: u32,
    /// Model context window in tokens used for proactive compaction threshold checks.
    #[serde(default = "default_context_window")]
    pub context_window: u64,
    /// Percentage of `context_window` (default 80) that triggers proactive `CompactContext`.
    #[serde(default = "default_compaction_threshold_percent")]
    pub compaction_threshold_percent: u8,
    /// Number of most-recent user turns to preserve verbatim when compacting.
    #[serde(default = "default_compaction_keep_recent_turns")]
    pub compaction_keep_recent_turns: u32,
    /// Maximum automatic compactions allowed within a single user turn before failing.
    #[serde(default = "default_max_compactions_per_turn")]
    pub max_compactions_per_turn: u32,
    /// Execution mode (`normal` or read-only `plan` mode).
    #[serde(default)]
    pub mode: SessionMode,
    /// Maximum byte size of a single tool result sent to the model (default 32 KiB; 0 disables truncation).
    #[serde(default = "default_max_tool_output_bytes")]
    pub max_tool_output_bytes: usize,
    /// Enable provider prompt caching breakpoints (e.g. Anthropic `cache_control: ephemeral`).
    #[serde(default)]
    pub enable_prompt_caching: bool,
    /// Optional sampling temperature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Optional nucleus sampling `top_p`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    /// Optional reasoning depth hint (`low` / `medium` / `high`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    /// Optional explicit thinking token budget (Anthropic `thinking.budget_tokens`, Gemini `thinkingBudget`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_budget_tokens: Option<u32>,
    /// Optional structured output constraint (`text` / `json_object` / `json_schema`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
    /// Optional ordered list of fallback provider/model profiles tried on 429/5xx/transport failure.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback_profiles: Vec<FallbackProfile>,
    /// Optional declarative tool permission rules evaluated before default `RiskLevel` checks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permission_rules: Vec<PermissionRule>,
    /// Optional hard USD cost cap for the session (checked using the built-in model pricing table).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
    /// Optional extra HTTP headers attached to every provider request (e.g. `x-opencode-session`, `HTTP-Referer`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_headers: Vec<(String, String)>,
    #[serde(default)]
    pub tools: Vec<ToolSpec>,
}

fn default_max_turns() -> u32 {
    12
}

fn default_max_tokens() -> u64 {
    200_000
}

fn default_max_output_tokens() -> u32 {
    8_192
}

fn default_context_window() -> u64 {
    128_000
}

fn default_compaction_threshold_percent() -> u8 {
    80
}

fn default_compaction_keep_recent_turns() -> u32 {
    2
}

fn default_max_compactions_per_turn() -> u32 {
    2
}

fn default_max_tool_output_bytes() -> usize {
    32 * 1024
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
enum MachineState {
    Idle,
    ReadyToInfer,
    AwaitingHttp { req_id: String, request: HttpRequestSpec },
    AwaitingApproval,
    AwaitingUserQuestion,
    AwaitingTools,
    AwaitingCompaction {
        reason: String,
        target_tokens: u64,
        estimated_tokens: u64,
        keep_recent_turns: u32,
        summary_request: HttpRequestSpec,
    },
    Done { final_text: String },
    Cancelled,
    Failed { error: ErrorInfo },
}

/// Serializable, zero-IO agent state machine.
#[derive(Debug, Serialize, Deserialize)]
pub struct AgentSession {
    config: SessionConfig,
    state: MachineState,
    turn_id: u64,
    turns_in_request: u32,
    next_msg_seq: u64,
    usage: TokenUsage,
    #[serde(default)]
    last_prompt_tokens: u64,
    #[serde(default)]
    compactions_in_turn: u32,
    #[serde(default)]
    active_fallback_index: Option<usize>,
    #[serde(default)]
    estimated_cost_usd: f64,
    #[serde(default)]
    tool_calls_total: u64,
    #[serde(default)]
    tool_errors_total: u64,
    #[serde(default)]
    compactions_total: u64,
    #[serde(default)]
    fallbacks_total: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    session_permission_rules: Vec<PermissionRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    checkpoints: Vec<SessionCheckpoint>,
    #[serde(default)]
    next_checkpoint_seq: u64,
    messages: Vec<WireMessage>,
    event_log: Vec<SessionEvent>,
    pending_events: Vec<SessionEvent>,
    pending_approvals: Vec<ApprovalRequest>,
    approved_queue: VecDeque<ToolCallRequest>,
    in_flight_tools: Vec<ToolCallRequest>,
    inbox: Inbox,
    skills: SkillRegistry,
    #[serde(skip)]
    hooks: HookList,
    #[serde(skip)]
    active_decoder: Option<SseDecoder>,
    #[serde(skip)]
    active_turn_usage: Option<TokenUsage>,
}

impl AgentSession {
    /// Create a fresh session with the given configuration.
    pub fn new(config: SessionConfig) -> Self {
        Self {
            config,
            state: MachineState::Idle,
            turn_id: 0,
            turns_in_request: 0,
            next_msg_seq: 0,
            usage: TokenUsage::default(),
            last_prompt_tokens: 0,
            compactions_in_turn: 0,
            active_fallback_index: None,
            estimated_cost_usd: 0.0,
            tool_calls_total: 0,
            tool_errors_total: 0,
            compactions_total: 0,
            fallbacks_total: 0,
            session_permission_rules: Vec::new(),
            checkpoints: Vec::new(),
            next_checkpoint_seq: 0,
            messages: Vec::new(),
            event_log: Vec::new(),
            pending_events: Vec::new(),
            pending_approvals: Vec::new(),
            approved_queue: VecDeque::new(),
            in_flight_tools: Vec::new(),
            inbox: Inbox::new(),
            skills: SkillRegistry::new(),
            hooks: HookList::default(),
            active_decoder: None,
            active_turn_usage: None,
        }
    }

    /// Serialize the full session state to JSON (safe at `WaitApproval`, `WaitUserQuestion`, `Idle`, `Done`).
    pub fn to_json(&self) -> Result<String, HearthError> {
        Ok(serde_json::to_string(self)?)
    }

    /// Restore a session from a JSON snapshot.
    pub fn from_json(json: &str) -> Result<Self, HearthError> {
        Ok(serde_json::from_str(json)?)
    }

    /// Register a `SKILL.md` document for Level-1/Level-2 progressive disclosure.
    pub fn register_skill_markdown(&mut self, markdown: impl Into<String>) -> Option<String> {
        self.skills.register_markdown(markdown)
    }

    /// Access the progressive-disclosure skill registry.
    pub fn skills(&self) -> &SkillRegistry {
        &self.skills
    }

    /// Replace the registered host tool specifications (e.g. after attaching MCP servers).
    pub fn set_tools(&mut self, tools: Vec<ToolSpec>) {
        self.config.tools = tools;
    }

    /// Hot-add or update a single tool specification on a live session.
    pub fn upsert_tool(&mut self, spec: ToolSpec) {
        if let Some(existing) = self.config.tools.iter_mut().find(|t| t.name == spec.name) {
            *existing = spec;
        } else {
            self.config.tools.push(spec);
        }
    }

    /// Hot-remove a registered tool specification by name. Returns `true` if removed.
    pub fn remove_tool(&mut self, name: &str) -> bool {
        let before = self.config.tools.len();
        self.config.tools.retain(|t| t.name != name);
        self.config.tools.len() < before
    }

    /// Current execution mode (`Normal` or read-only `Plan`).
    pub fn mode(&self) -> SessionMode {
        self.config.mode
    }

    /// Switch execution mode (`Normal` or read-only `Plan`).
    pub fn set_mode(&mut self, mode: SessionMode) {
        self.config.mode = mode;
    }

    /// Currently active model name (primary or active fallback profile).
    pub fn active_model(&self) -> &str {
        match self
            .active_fallback_index
            .and_then(|idx| self.config.fallback_profiles.get(idx))
        {
            Some(fb) => &fb.model,
            None => &self.config.model,
        }
    }

    /// Cumulative estimated USD cost computed from the built-in model pricing table.
    pub fn estimated_cost_usd(&self) -> f64 {
        self.estimated_cost_usd
    }

    /// Structured observability snapshot of the session.
    pub fn metrics(&self) -> SessionMetrics {
        SessionMetrics {
            active_model: self.active_model().to_string(),
            turns_completed: self.turn_id,
            tool_calls_total: self.tool_calls_total,
            tool_errors_total: self.tool_errors_total,
            compactions_total: self.compactions_total,
            fallbacks_total: self.fallbacks_total,
            usage: self.usage,
            estimated_cost_usd: self.estimated_cost_usd,
        }
    }

    /// Attach a zero-IO lifecycle hook (`on_pre_request`, `on_pre_tool_use`, `on_post_tool_use`).
    pub fn add_hook(&mut self, hook: Arc<dyn SessionHook>) {
        self.hooks.0.push(hook);
    }

    /// Add a session-scoped permission rule (evaluated alongside `config.permission_rules`).
    pub fn add_permission_rule(&mut self, rule: PermissionRule) {
        self.session_permission_rules.push(rule);
    }

    /// Capture an immutable checkpoint of the current conversation history and return its ID.
    pub fn create_checkpoint(&mut self, label: Option<String>) -> String {
        self.next_checkpoint_seq += 1;
        let id = format!("cp_{}", self.next_checkpoint_seq);
        self.checkpoints.push(SessionCheckpoint {
            id: id.clone(),
            label,
            turn_id: self.turn_id,
            message_count: self.messages.len(),
            usage: self.usage,
            estimated_cost_usd: self.estimated_cost_usd,
            messages: self.messages.clone(),
        });
        id
    }

    /// List saved checkpoints in chronological order.
    pub fn checkpoints(&self) -> Vec<CheckpointSummary> {
        self.checkpoints
            .iter()
            .map(|cp| CheckpointSummary {
                id: cp.id.clone(),
                label: cp.label.clone(),
                turn_id: cp.turn_id,
                message_count: cp.message_count,
            })
            .collect()
    }

    /// Rewind the session's message history back to `checkpoint_id` and return to `Idle`.
    pub fn rewind_to_checkpoint(&mut self, checkpoint_id: &str) -> Result<(), HearthError> {
        let Some(pos) = self.checkpoints.iter().position(|c| c.id == checkpoint_id) else {
            return Err(HearthError::InvalidState(format!(
                "checkpoint `{checkpoint_id}` not found"
            )));
        };
        let cp = self.checkpoints[pos].clone();
        self.checkpoints.truncate(pos + 1);
        self.messages = cp.messages;
        self.last_prompt_tokens = 0;
        self.active_decoder = None;
        self.active_turn_usage = None;
        self.pending_approvals.clear();
        self.approved_queue.clear();
        self.in_flight_tools.clear();
        self.inbox.clear_pending_question();
        self.emit(SessionEvent::CheckpointRewound {
            checkpoint_id: cp.id,
            message_count: self.messages.len(),
        });
        self.transition(MachineState::Idle);
        Ok(())
    }

    /// Read-only access to the session's static configuration.
    pub fn config(&self) -> &SessionConfig {
        &self.config
    }

    /// Standard MCP-aligned `ToolSpec` for delegating a subtask to a child `AgentSession`.
    pub fn delegate_task_tool_spec() -> ToolSpec {
        ToolSpec {
            name: DELEGATE_TASK_TOOL_NAME.to_string(),
            description: "Delegate a focused subtask to an isolated sub-agent session and return its final summary.".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "role": {
                        "type": "string",
                        "description": "Named sub-agent role (e.g. 'researcher', 'reviewer', 'coder')"
                    },
                    "task": {
                        "type": "string",
                        "description": "Self-contained instructions and context for the sub-agent"
                    }
                },
                "required": ["role", "task"]
            }),
            risk: RiskLevel::ReadOnly,
        }
    }

    /// Spawn an isolated child `AgentSession` from this session using `spec`.
    ///
    /// The child inherits the parent's active provider/credentials/fallback profiles,
    /// permission rules, and skills, filters its tool list via `spec.allowed_tools`
    /// (always excluding `delegate_task` unless explicitly allowlisted), and starts
    /// with a clean, isolated conversation history.
    pub fn spawn_subagent(&self, spec: SubagentSpec) -> Self {
        let (active_provider, active_base_url, active_api_key, active_model, active_headers) =
            self.active_endpoint();

        let filtered_tools = match &spec.allowed_tools {
            Some(allow) => self
                .config
                .tools
                .iter()
                .filter(|t| allow.iter().any(|name| name == &t.name))
                .cloned()
                .collect(),
            None => self
                .config
                .tools
                .iter()
                .filter(|t| t.name != DELEGATE_TASK_TOOL_NAME)
                .cloned()
                .collect(),
        };

        let mut child_cfg = self.config.clone();
        child_cfg.provider = spec.provider.unwrap_or(active_provider);
        child_cfg.base_url = spec
            .base_url
            .unwrap_or_else(|| active_base_url.to_string());
        child_cfg.api_key = spec.api_key.unwrap_or_else(|| active_api_key.to_string());
        child_cfg.model = spec.model.unwrap_or_else(|| active_model.to_string());
        child_cfg.extra_headers = active_headers.to_vec();
        child_cfg.system_prompt = spec.system_prompt;
        child_cfg.tools = filtered_tools;
        child_cfg.max_turns = spec.max_turns.unwrap_or_else(|| self.config.max_turns.min(8));
        if spec.max_cost_usd.is_some() {
            child_cfg.max_cost_usd = spec.max_cost_usd;
        }
        if let Some(mode) = spec.mode {
            child_cfg.mode = mode;
        }

        let mut child = Self::new(child_cfg);
        child.skills = self.skills.clone();
        child.session_permission_rules = self.session_permission_rules.clone();
        child
    }

    /// Fork an independent `AgentSession` starting from the message state at `checkpoint_id`.
    pub fn fork_from_checkpoint(&self, checkpoint_id: &str) -> Result<Self, HearthError> {
        let Some(pos) = self.checkpoints.iter().position(|c| c.id == checkpoint_id) else {
            return Err(HearthError::InvalidState(format!(
                "checkpoint `{checkpoint_id}` not found"
            )));
        };
        let cp = &self.checkpoints[pos];
        let mut forked = Self::new(self.config.clone());
        forked.skills = self.skills.clone();
        forked.session_permission_rules = self.session_permission_rules.clone();
        forked.active_fallback_index = self.active_fallback_index;
        forked.messages = cp.messages.clone();
        forked.turn_id = cp.turn_id;
        forked.checkpoints = self.checkpoints[..=pos].to_vec();
        forked.next_checkpoint_seq = self.next_checkpoint_seq;
        Ok(forked)
    }

    /// Enqueue a step-boundary steer ("change course NOW").
    pub fn steer(&mut self, message: impl Into<String>) {
        self.inbox.steer(message);
    }

    /// Enqueue a next-turn followup ("run this after current turn finishes").
    pub fn followup(&mut self, message: impl Into<String>) {
        self.inbox.followup(message);
    }

    /// Pop the next queued followup message, if any.
    pub fn pop_followup(&mut self) -> Option<String> {
        self.inbox.pop_followup()
    }

    /// Current high-level lifecycle phase.
    pub fn phase(&self) -> SessionPhase {
        match self.state {
            MachineState::Idle => SessionPhase::Idle,
            MachineState::ReadyToInfer => SessionPhase::AwaitingModel,
            MachineState::AwaitingHttp { .. } => SessionPhase::StreamingModel,
            MachineState::AwaitingApproval => SessionPhase::AwaitingApproval,
            MachineState::AwaitingUserQuestion => SessionPhase::AwaitingUserQuestion,
            MachineState::AwaitingTools => SessionPhase::AwaitingTools,
            MachineState::AwaitingCompaction { .. } => SessionPhase::Compacting,
            MachineState::Done { .. } => SessionPhase::Done,
            MachineState::Cancelled => SessionPhase::Cancelled,
            MachineState::Failed { .. } => SessionPhase::Failed,
        }
    }

    /// Estimated context size in tokens (max of heuristic message length and last reported prompt_tokens).
    pub fn estimate_context_tokens(&self) -> u64 {
        let mut heuristic = 0u64;
        for msg in self.build_wire_messages() {
            if let Some(parts) = &msg.parts {
                for p in parts {
                    match p {
                        UserPart::Text { text } => heuristic += estimate_tokens(text),
                        // Count inline images as a flat budget (~1,000 tokens) instead of raw base64 byte length.
                        UserPart::ImageBase64 { .. } => heuristic += 1_000,
                    }
                }
            } else if let Some(content) = &msg.content {
                heuristic += estimate_tokens(content);
            }
            if let Some(calls) = &msg.tool_calls {
                for c in calls {
                    heuristic += estimate_tokens(&c.function.name);
                    heuristic += estimate_tokens(&c.function.arguments);
                }
            }
            heuristic += 4;
        }
        heuristic.max(self.last_prompt_tokens)
    }

    /// Full append-only event log recorded by this session.
    pub fn event_log(&self) -> &[SessionEvent] {
        &self.event_log
    }

    /// Push a new user message and arm the state machine for inference.
    pub fn push_user_message(&mut self, text: String) {
        let _ = self.create_checkpoint(Some(format!("before_user_{}", self.next_msg_seq + 1)));
        self.next_msg_seq += 1;
        let msg_id = format!("u_{}", self.next_msg_seq);
        self.messages.push(WireMessage {
            role: "user".to_string(),
            content: Some(text.clone()),
            parts: None,
            tool_calls: None,
            tool_call_id: None,
            is_error: None,
        });
        self.turns_in_request = 0;
        self.compactions_in_turn = 0;
        self.emit(SessionEvent::UserMessage {
            message_id: msg_id,
            content: text,
        });
        self.transition(MachineState::ReadyToInfer);
    }

    /// Push a multimodal user turn (`Text` / `ImageBase64`) and arm the state machine for inference.
    pub fn push_user_parts(&mut self, parts: Vec<UserPart>) {
        let _ = self.create_checkpoint(Some(format!("before_user_{}", self.next_msg_seq + 1)));
        let has_image = parts
            .iter()
            .any(|p| matches!(p, UserPart::ImageBase64 { .. }));
        let summary_text = parts
            .iter()
            .map(|p| match p {
                UserPart::Text { text } => text.clone(),
                UserPart::ImageBase64 { media_type, .. } => format!("[image:{media_type}]"),
            })
            .collect::<Vec<_>>()
            .join("\n");

        self.next_msg_seq += 1;
        let msg_id = format!("u_{}", self.next_msg_seq);
        self.messages.push(WireMessage {
            role: "user".to_string(),
            content: Some(summary_text.clone()),
            parts: has_image.then_some(parts),
            tool_calls: None,
            tool_call_id: None,
            is_error: None,
        });
        self.turns_in_request = 0;
        self.compactions_in_turn = 0;
        self.emit(SessionEvent::UserMessage {
            message_id: msg_id,
            content: summary_text,
        });
        self.transition(MachineState::ReadyToInfer);
    }

    /// Advance the state machine and tell the host what side effect to perform next.
    pub fn step(&mut self) -> StepOutput {
        let action = match self.state.clone() {
            MachineState::Idle => NextAction::Idle,
            MachineState::ReadyToInfer => {
                self.splice_pending_steers();
                if self.turns_in_request >= self.config.max_turns {
                    let err = ErrorInfo::new(
                        ErrorCode::MaxTurnsExceeded,
                        format!("exceeded max_turns ({})", self.config.max_turns),
                    );
                    self.fail_with(err)
                } else if self.usage.total_tokens >= self.config.max_total_tokens {
                    let err = ErrorInfo::new(
                        ErrorCode::TokenBudgetExceeded,
                        format!("exceeded token budget ({})", self.config.max_total_tokens),
                    );
                    self.fail_with(err)
                } else if self
                    .config
                    .max_cost_usd
                    .is_some_and(|limit| limit > 0.0 && self.estimated_cost_usd >= limit)
                {
                    let limit = self.config.max_cost_usd.unwrap_or_default();
                    let err = ErrorInfo::new(
                        ErrorCode::CostBudgetExceeded,
                        format!(
                            "exceeded cost budget (${:.4} >= ${:.4})",
                            self.estimated_cost_usd, limit
                        ),
                    );
                    self.fail_with(err)
                } else if self.should_proactively_compact() {
                    let estimated = self.estimate_context_tokens();
                    let pct = self.config.compaction_threshold_percent;
                    let reason = format!(
                        "context usage reached {pct}% threshold (estimated={estimated} / window={})",
                        self.config.context_window
                    );
                    self.enter_compaction(reason)
                } else {
                    self.turn_id += 1;
                    self.turns_in_request += 1;
                    let req_id = format!("req_{}", self.turn_id);
                    let wire_messages = self.build_wire_messages();
                    let advertised_tools = self.advertised_tools();
                    let request = self.build_provider_request(
                        req_id.clone(),
                        &wire_messages,
                        &advertised_tools,
                    );
                    self.active_decoder = Some(SseDecoder::for_provider(self.active_provider()));
                    self.active_turn_usage = None;
                    self.emit(SessionEvent::TurnStart {
                        turn_id: self.turn_id,
                    });
                    self.transition(MachineState::AwaitingHttp {
                        req_id,
                        request: request.clone(),
                    });
                    NextAction::SendHttp { request }
                }
            }
            MachineState::AwaitingHttp { request, .. } => NextAction::SendHttp { request },
            MachineState::AwaitingApproval => NextAction::WaitApproval {
                requests: self.pending_approvals.clone(),
            },
            MachineState::AwaitingUserQuestion => match self.inbox.pending_question().cloned() {
                Some(question) => NextAction::WaitUserQuestion { question },
                None => {
                    self.transition(MachineState::ReadyToInfer);
                    return self.step();
                }
            },
            MachineState::AwaitingTools => {
                if self.in_flight_tools.is_empty() && !self.approved_queue.is_empty() {
                    let batch: Vec<ToolCallRequest> = self.approved_queue.drain(..).collect();
                    for call in &batch {
                        self.emit(SessionEvent::ToolCallStarted {
                            call_id: call.call_id.clone(),
                        });
                    }
                    self.in_flight_tools = batch;
                }
                NextAction::RunTools {
                    calls: self.in_flight_tools.clone(),
                }
            }
            MachineState::AwaitingCompaction {
                reason,
                target_tokens,
                estimated_tokens,
                keep_recent_turns,
                summary_request,
            } => NextAction::CompactContext {
                reason,
                target_tokens,
                estimated_tokens,
                keep_recent_turns,
                summary_request,
            },
            MachineState::Done { final_text } => NextAction::Done {
                final_text,
                usage: self.usage,
            },
            MachineState::Cancelled => NextAction::Failed {
                error: ErrorInfo::new(ErrorCode::Cancelled, "session cancelled by host"),
            },
            MachineState::Failed { error } => NextAction::Failed { error },
        };

        StepOutput {
            action,
            events: std::mem::take(&mut self.pending_events),
        }
    }

    /// Feed raw SSE response bytes received by the host HTTP stack.
    pub fn feed_sse_bytes(&mut self, req_id: &str, bytes: &[u8]) -> Vec<SessionEvent> {
        let expected_id = match &self.state {
            MachineState::AwaitingHttp { req_id: id, .. } => id.as_str(),
            _ => return Vec::new(),
        };
        if expected_id != req_id {
            return Vec::new();
        }
        let provider = self.active_provider();
        let decoder = self
            .active_decoder
            .get_or_insert_with(|| SseDecoder::for_provider(provider));

        let mut emitted = Vec::new();
        match decoder.feed_bytes(bytes) {
            Ok(deltas) => {
                for delta in deltas {
                    let ev = match delta {
                        StreamDelta::Text(d) => SessionEvent::AssistantDelta {
                            turn_id: self.turn_id,
                            delta: d,
                        },
                        StreamDelta::Reasoning(d) => SessionEvent::ReasoningDelta {
                            turn_id: self.turn_id,
                            delta: d,
                        },
                        StreamDelta::Usage(u) => {
                            self.active_turn_usage = Some(u);
                            if u.prompt_tokens > 0 {
                                self.last_prompt_tokens = u.prompt_tokens;
                            }
                            SessionEvent::UsageUpdated {
                                usage: self.effective_usage(),
                            }
                        }
                    };
                    self.event_log.push(ev.clone());
                    emitted.push(ev);
                }
            }
            Err(err) => {
                self.fail_with(err);
                emitted.append(&mut self.pending_events);
            }
        }
        emitted
    }

    /// Notify the state machine that the streaming HTTP response ended.
    pub fn finish_http(&mut self, req_id: &str, status: u16, transport_error: Option<String>) {
        let expected_id = match &self.state {
            MachineState::AwaitingHttp { req_id: id, .. } => id.as_str(),
            _ => return,
        };
        if expected_id != req_id {
            return;
        }
        let provider = self.active_provider();
        let decoder = self
            .active_decoder
            .take()
            .unwrap_or_else(|| SseDecoder::for_provider(provider));

        if status >= 400 {
            let detail = transport_error
                .clone()
                .unwrap_or_else(|| format!("provider HTTP status {status}"));
            if status == 400 && is_context_overflow_error(&detail) {
                if self.can_compact() {
                    self.turns_in_request = self.turns_in_request.saturating_sub(1);
                    let _ = self.enter_compaction(format!("http_400_context_overflow: {detail}"));
                } else {
                    self.fail_with(ErrorInfo::new(ErrorCode::ContextLengthExceeded, detail));
                }
                return;
            }
            if (status == 429 || (500..=599).contains(&status)) && self.try_fallback(detail.clone())
            {
                return;
            }
            let code = match status {
                401 | 403 => ErrorCode::AuthFailed,
                429 => ErrorCode::RateLimited,
                _ => ErrorCode::HttpFailed,
            };
            self.fail_with(ErrorInfo::new(code, detail));
            return;
        }
        if let Some(err_msg) = transport_error {
            if self.try_fallback(err_msg.clone()) {
                return;
            }
            self.fail_with(ErrorInfo::new(ErrorCode::HttpFailed, err_msg));
            return;
        }

        let decoded = match decoder.finish() {
            Ok(d) => d,
            Err(err) => {
                self.fail_with(err);
                return;
            }
        };

        let saw_stream_usage = self.active_turn_usage.take();
        if let Some(u) = decoded.usage.or(saw_stream_usage) {
            self.usage.prompt_tokens += u.prompt_tokens;
            self.usage.completion_tokens += u.completion_tokens;
            self.usage.total_tokens += u.total_tokens;
            self.usage.cache_read_tokens += u.cache_read_tokens;
            self.usage.cache_creation_tokens += u.cache_creation_tokens;
            if let Some(delta_cost) = estimate_cost_usd(self.active_model(), u) {
                self.estimated_cost_usd += delta_cost;
            }
            if u.prompt_tokens > 0 {
                self.last_prompt_tokens = u.prompt_tokens;
            }
            if saw_stream_usage.is_none() {
                self.emit(SessionEvent::UsageUpdated { usage: self.usage });
            }
        }

        self.next_msg_seq += 1;
        let msg_id = format!("a_{}", self.next_msg_seq);
        self.emit(SessionEvent::AssistantMessage {
            message_id: msg_id,
            content: decoded.blocks.clone(),
        });

        let mut text_parts = Vec::new();
        let mut tool_calls = Vec::new();
        let mut tool_sigs: Vec<Option<String>> = Vec::new();
        for block in &decoded.blocks {
            match block {
                ContentBlock::Text { text } => text_parts.push(text.as_str()),
                ContentBlock::ToolCall {
                    id,
                    name,
                    arguments,
                    thought_signature,
                } => {
                    tool_calls.push(ToolCallRequest {
                        call_id: id.clone(),
                        name: name.clone(),
                        arguments: arguments.clone(),
                        risk: RiskLevel::ReadOnly,
                    });
                    tool_sigs.push(thought_signature.clone());
                }
                _ => {}
            }
        }
        let combined_text = text_parts.join("");

        let wire_tool_calls = if tool_calls.is_empty() {
            None
        } else {
            Some(
                tool_calls
                    .iter()
                    .zip(tool_sigs)
                    .map(|(tc, thought_signature)| WireToolCall {
                        id: tc.call_id.clone(),
                        kind: "function".to_string(),
                        function: WireToolFunction {
                            name: tc.name.clone(),
                            arguments: serde_json::to_string(&tc.arguments)
                                .unwrap_or_else(|_| "{}".to_string()),
                        },
                        thought_signature,
                    })
                    .collect(),
            )
        };
        self.messages.push(WireMessage {
            role: "assistant".to_string(),
            content: if combined_text.is_empty() {
                None
            } else {
                Some(combined_text.clone())
            },
            parts: None,
            tool_calls: wire_tool_calls,
            tool_call_id: None,
            is_error: None,
        });

        if tool_calls.is_empty() {
            let finish_reason = match decoded.finish_reason.as_deref() {
                Some("length") | Some("max_tokens") | Some("MAX_TOKENS") => FinishReason::MaxTokens,
                _ => FinishReason::Stop,
            };
            self.emit(SessionEvent::TurnEnd {
                turn_id: self.turn_id,
                finish_reason,
            });
            self.transition(MachineState::Done {
                final_text: combined_text,
            });
            return;
        }

        let mut effective_rules = self.config.permission_rules.clone();
        effective_rules.extend(self.session_permission_rules.iter().cloned());

        for tc in tool_calls {
            self.tool_calls_total += 1;
            self.emit(SessionEvent::ToolCallScheduled {
                call_id: tc.call_id.clone(),
                name: tc.name.clone(),
                arguments: tc.arguments.clone(),
            });

            // Built-in Level-2 `skill(name)` tool: resolved in-process, zero host round-trip.
            if tc.name == SKILL_TOOL_NAME {
                self.emit(SessionEvent::ToolCallStarted {
                    call_id: tc.call_id.clone(),
                });
                let skill_name = tc
                    .arguments
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                match self.skills.read_body_for_model(skill_name) {
                    Some(body) => {
                        let out = serde_json::json!({ "name": skill_name, "body": body });
                        self.record_tool_result(tc.call_id, out, false);
                    }
                    None => {
                        let out = serde_json::json!({
                            "error": format!("skill `{skill_name}` not found")
                        });
                        self.record_tool_result(tc.call_id, out, true);
                    }
                }
                continue;
            }

            // Built-in `ask_user` tool: suspends cleanly into `WaitUserQuestion`.
            if tc.name == ASK_USER_TOOL_NAME {
                self.emit(SessionEvent::ToolCallStarted {
                    call_id: tc.call_id.clone(),
                });
                let prompt = tc
                    .arguments
                    .get("prompt")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let options: Vec<String> = tc
                    .arguments
                    .get("options")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(ToString::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let req = self
                    .inbox
                    .request_question(tc.call_id, prompt, options);
                self.emit(SessionEvent::UserQuestionRequested {
                    id: req.id,
                    prompt: req.prompt,
                    options: req.options,
                });
                continue;
            }

            let spec = self.config.tools.iter().find(|t| t.name == tc.name).cloned();
            let mut tc = tc;
            tc.risk = spec.as_ref().map(|s| s.risk).unwrap_or(RiskLevel::Write);

            // Run PreToolUse lifecycle hooks (can modify arguments or block execution).
            let mut blocked_reason: Option<String> = None;
            for hook in &self.hooks.0 {
                match hook.on_pre_tool_use(&tc) {
                    PreToolHookDecision::Proceed => {}
                    PreToolHookDecision::ModifyArguments(new_args) => {
                        tc.arguments = new_args;
                    }
                    PreToolHookDecision::Block { reason } => {
                        blocked_reason = Some(reason);
                        break;
                    }
                }
            }
            if let Some(reason) = blocked_reason {
                self.record_tool_result(
                    tc.call_id,
                    serde_json::json!({ "blocked_by_hook": true, "reason": reason }),
                    true,
                );
                continue;
            }

            if self.config.mode == SessionMode::Plan && tc.risk != RiskLevel::ReadOnly {
                self.record_tool_result(
                    tc.call_id,
                    serde_json::json!({
                        "blocked_by_plan_mode": true,
                        "reason": format!(
                            "tool `{}` requires write/high permission; currently in read-only plan mode — present your plan and ask the user before switching to normal mode",
                            tc.name
                        )
                    }),
                    true,
                );
                continue;
            }

            match evaluate_tool_call_with_rules(spec.as_ref(), &tc, &effective_rules) {
                ApprovalDecision::Allow => {
                    self.approved_queue.push_back(tc);
                }
                ApprovalDecision::RequireApproval { risk, summary } => {
                    self.emit(SessionEvent::ApprovalRequired {
                        call_id: tc.call_id.clone(),
                        name: tc.name.clone(),
                        risk,
                        summary: summary.clone(),
                    });
                    self.pending_approvals.push(ApprovalRequest {
                        call_id: tc.call_id,
                        name: tc.name,
                        risk,
                        arguments: tc.arguments,
                        summary,
                    });
                }
                ApprovalDecision::Deny { reason } => {
                    self.record_tool_result(
                        tc.call_id,
                        serde_json::json!({ "error": reason }),
                        true,
                    );
                }
            }
        }

        self.advance_after_tool_triage();
    }

    /// Resolve a pending `ask_user` question. Returns `false` if `question_id` is unknown/stale.
    pub fn submit_user_answer(&mut self, question_id: &str, answer: String) -> bool {
        let Some(req) = self.inbox.resolve_question(question_id) else {
            return false;
        };
        self.record_tool_result(
            req.call_id,
            serde_json::json!({ "answer": answer }),
            false,
        );
        self.advance_after_tool_triage();
        true
    }

    /// Resolve one pending approval request.
    pub fn submit_approval(&mut self, call_id: &str, approved: bool, reason: Option<String>) {
        self.submit_approval_with_remember(call_id, approved, false, reason);
    }

    /// Resolve one pending approval request, optionally remembering an approval for the
    /// remainder of this session ("always allow `<tool>` in this session").
    pub fn submit_approval_with_remember(
        &mut self,
        call_id: &str,
        approved: bool,
        remember_for_session: bool,
        reason: Option<String>,
    ) {
        let Some(pos) = self
            .pending_approvals
            .iter()
            .position(|r| r.call_id == call_id)
        else {
            return;
        };
        let req = self.pending_approvals.remove(pos);
        self.emit(SessionEvent::ApprovalResolved {
            call_id: req.call_id.clone(),
            approved,
            reason: reason.clone(),
        });

        if approved {
            if remember_for_session {
                self.session_permission_rules.push(PermissionRule {
                    tool: req.name.clone(),
                    arg_key: None,
                    arg_prefix: None,
                    effect: PermissionEffect::Allow,
                    reason: Some("remembered by user for session".to_string()),
                });
            }
            self.approved_queue.push_back(ToolCallRequest {
                call_id: req.call_id,
                name: req.name,
                arguments: req.arguments,
                risk: req.risk,
            });
        } else {
            let msg = reason.unwrap_or_else(|| "denied by user".to_string());
            self.record_tool_result(
                req.call_id,
                serde_json::json!({ "denied": true, "reason": msg }),
                true,
            );
        }

        self.advance_after_tool_triage();
    }

    /// Feed the result of an executed tool call back into the session.
    pub fn submit_tool_result(&mut self, call_id: &str, output_json: String, is_error: bool) {
        let Some(pos) = self
            .in_flight_tools
            .iter()
            .position(|c| c.call_id == call_id)
        else {
            return;
        };
        self.in_flight_tools.remove(pos);
        let parsed = serde_json::from_str(&output_json)
            .unwrap_or(serde_json::Value::String(output_json));
        self.record_tool_result(call_id.to_string(), parsed, is_error);

        // Steer barrier: if a steer arrived during tool execution, cancel any
        // remaining uncompleted tools in this batch and pivot immediately.
        if self.inbox.has_steers() {
            self.cancel_remaining_tools_for_steer();
            self.splice_pending_steers();
            self.transition(MachineState::ReadyToInfer);
            return;
        }

        if self.in_flight_tools.is_empty() && self.approved_queue.is_empty() {
            self.advance_after_tool_triage();
        }
    }

    /// Apply a host-generated context summary, replacing older turns while keeping the
    /// most recent turns verbatim (without splitting assistant tool_calls from tool results).
    ///
    /// Returns the number of truncated turns. If the session is awaiting compaction, it
    /// transitions back to `ReadyToInfer` so the next `step()` resumes inference.
    pub fn apply_compaction(&mut self, summary: String, keep_recent_turns: Option<u32>) -> u32 {
        let keep = keep_recent_turns
            .unwrap_or(self.config.compaction_keep_recent_turns)
            .max(1);
        let split_idx = self.compute_compaction_split(keep);
        if split_idx == 0 {
            self.last_prompt_tokens = 0;
            self.compactions_in_turn += 1;
            if matches!(self.state, MachineState::AwaitingCompaction { .. }) {
                self.transition(MachineState::ReadyToInfer);
            }
            return 0;
        }

        let tail = self.messages.split_off(split_idx);
        let dropped = std::mem::take(&mut self.messages);
        let user_turns = dropped.iter().filter(|m| m.role == "user").count() as u32;
        let truncated_turn_count = user_turns.max(1);

        let clean_summary = if summary.trim().is_empty() {
            fallback_summary_for(&dropped)
        } else {
            summary.trim().to_string()
        };

        let mut compacted = Vec::with_capacity(tail.len() + 1);
        compacted.push(WireMessage {
            role: "user".to_string(),
            content: Some(format!("[Context Summary]\n{clean_summary}")),
            parts: None,
            tool_calls: None,
            tool_call_id: None,
            is_error: None,
        });
        compacted.extend(tail);
        self.messages = compacted;
        self.last_prompt_tokens = 0;
        self.compactions_in_turn += 1;
        self.compactions_total += 1;

        self.emit(SessionEvent::CompactionOccurred {
            truncated_turn_count,
            summary: clean_summary,
        });

        if matches!(self.state, MachineState::AwaitingCompaction { .. }) {
            self.transition(MachineState::ReadyToInfer);
        }
        truncated_turn_count
    }

    /// Decode raw SSE bytes returned by executing `NextAction::CompactContext::summary_request`
    /// using the session's active provider decoder, then apply compaction (falling back to a
    /// deterministic local summary if decoding yields no text).
    pub fn apply_compaction_from_sse(
        &mut self,
        sse_bytes: &[u8],
        keep_recent_turns: Option<u32>,
    ) -> u32 {
        let summary = if sse_bytes.is_empty() {
            String::new()
        } else {
            let mut decoder = SseDecoder::for_provider(self.active_provider());
            if decoder.feed_bytes(sse_bytes).is_ok() {
                decoder
                    .finish()
                    .map(|decoded| {
                        decoded
                            .blocks
                            .into_iter()
                            .filter_map(|b| match b {
                                ContentBlock::Text { text } => Some(text),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join("")
                    })
                    .unwrap_or_default()
            } else {
                String::new()
            }
        };
        self.apply_compaction(summary, keep_recent_turns)
    }

    /// Cancel the active turn and clear all pending work cleanly.
    pub fn cancel(&mut self) {
        self.active_decoder = None;
        self.active_turn_usage = None;
        self.pending_approvals.clear();
        self.approved_queue.clear();
        self.in_flight_tools.clear();
        self.inbox.clear_pending_question();
        if self.turn_id > 0 {
            self.emit(SessionEvent::TurnEnd {
                turn_id: self.turn_id,
                finish_reason: FinishReason::Cancelled,
            });
        }
        self.transition(MachineState::Cancelled);
    }

    fn build_wire_messages(&self) -> Vec<WireMessage> {
        let mut out = Vec::with_capacity(self.messages.len() + 1);
        let skills_block = self.skills.available_skills_block();
        let mut system_text = match (self.config.system_prompt.is_empty(), skills_block.is_empty()) {
            (true, true) => String::new(),
            (false, true) => self.config.system_prompt.clone(),
            (true, false) => skills_block,
            (false, false) => format!("{}\n\n{}", self.config.system_prompt, skills_block),
        };
        if self.config.mode == SessionMode::Plan {
            const PLAN_NOTE: &str = "[PLAN MODE] You are in read-only planning mode. Only ReadOnly tools may run; do not attempt write/mutating actions until the user approves the plan.";
            if system_text.is_empty() {
                system_text.push_str(PLAN_NOTE);
            } else {
                system_text.push_str("\n\n");
                system_text.push_str(PLAN_NOTE);
            }
        }
        if !system_text.is_empty() {
            out.push(WireMessage {
                role: "system".to_string(),
                content: Some(system_text),
                parts: None,
                tool_calls: None,
                tool_call_id: None,
                is_error: None,
            });
        }
        out.extend(self.messages.iter().cloned());
        out
    }

    fn advertised_tools(&self) -> Vec<ToolSpec> {
        let mut tools = self.config.tools.clone();
        if !tools.iter().any(|t| t.name == ASK_USER_TOOL_NAME) {
            tools.push(ToolSpec {
                name: ASK_USER_TOOL_NAME.to_string(),
                description: "Ask the user a clarifying question and wait for their answer"
                    .to_string(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": {
                        "prompt": { "type": "string" },
                        "options": { "type": "array", "items": { "type": "string" } }
                    },
                    "required": ["prompt"]
                }),
                risk: RiskLevel::ReadOnly,
            });
        }
        if self.skills.has_model_visible_skills()
            && !tools.iter().any(|t| t.name == SKILL_TOOL_NAME)
        {
            tools.push(SkillRegistry::lookup_tool_spec());
        }
        tools
    }

    fn cancel_remaining_tools_for_steer(&mut self) {
        let remaining_inflight = std::mem::take(&mut self.in_flight_tools);
        let remaining_approved: Vec<ToolCallRequest> = self.approved_queue.drain(..).collect();
        let remaining_approvals = std::mem::take(&mut self.pending_approvals);

        for tc in remaining_inflight.into_iter().chain(remaining_approved) {
            self.record_tool_result(
                tc.call_id,
                serde_json::json!({ "cancelled": true, "reason": "steered by user" }),
                true,
            );
        }
        for req in remaining_approvals {
            self.record_tool_result(
                req.call_id,
                serde_json::json!({ "cancelled": true, "reason": "steered by user" }),
                true,
            );
        }
    }

    fn splice_pending_steers(&mut self) {
        for msg in self.inbox.drain_steers() {
            self.messages.push(WireMessage {
                role: "user".to_string(),
                content: Some(msg.clone()),
                parts: None,
                tool_calls: None,
                tool_call_id: None,
                is_error: None,
            });
            self.emit(SessionEvent::InboxSpliced {
                kind: InboxKind::Steer,
                message: msg,
            });
        }
    }

    fn advance_after_tool_triage(&mut self) {
        if self.inbox.pending_question().is_some() {
            self.transition(MachineState::AwaitingUserQuestion);
        } else if !self.pending_approvals.is_empty() {
            self.transition(MachineState::AwaitingApproval);
        } else if !self.approved_queue.is_empty() || !self.in_flight_tools.is_empty() {
            self.transition(MachineState::AwaitingTools);
        } else {
            self.transition(MachineState::ReadyToInfer);
        }
    }

    fn record_tool_result(
        &mut self,
        call_id: String,
        mut output: serde_json::Value,
        mut is_error: bool,
    ) {
        for hook in &self.hooks.0 {
            hook.on_post_tool_use(&call_id, &mut output, &mut is_error);
        }
        if is_error {
            self.tool_errors_total += 1;
        }
        let raw_str = serde_json::to_string(&output).unwrap_or_else(|_| "{}".to_string());
        let content_str = if self.config.max_tool_output_bytes > 0
            && raw_str.len() > self.config.max_tool_output_bytes
        {
            truncate_tool_output_head_tail(&raw_str, self.config.max_tool_output_bytes)
        } else {
            raw_str
        };
        self.messages.push(WireMessage {
            role: "tool".to_string(),
            content: Some(content_str),
            parts: None,
            tool_calls: None,
            tool_call_id: Some(call_id.clone()),
            is_error: is_error.then_some(true),
        });
        self.emit(SessionEvent::ToolCallCompleted {
            call_id,
            output,
            is_error,
        });
    }

    fn effective_usage(&self) -> TokenUsage {
        match self.active_turn_usage {
            Some(u) => TokenUsage {
                prompt_tokens: self.usage.prompt_tokens + u.prompt_tokens,
                completion_tokens: self.usage.completion_tokens + u.completion_tokens,
                total_tokens: self.usage.total_tokens + u.total_tokens,
                cache_read_tokens: self.usage.cache_read_tokens + u.cache_read_tokens,
                cache_creation_tokens: self.usage.cache_creation_tokens + u.cache_creation_tokens,
            },
            None => self.usage,
        }
    }

    fn active_provider(&self) -> ProviderKind {
        match self
            .active_fallback_index
            .and_then(|idx| self.config.fallback_profiles.get(idx))
        {
            Some(fb) => fb.provider,
            None => self.config.provider,
        }
    }

    fn active_endpoint(&self) -> (ProviderKind, &str, &str, &str, &[(String, String)]) {
        match self
            .active_fallback_index
            .and_then(|idx| self.config.fallback_profiles.get(idx))
        {
            Some(fb) => (
                fb.provider,
                fb.base_url.as_str(),
                fb.api_key.as_str(),
                fb.model.as_str(),
                fb.extra_headers.as_slice(),
            ),
            None => (
                self.config.provider,
                self.config.base_url.as_str(),
                self.config.api_key.as_str(),
                self.config.model.as_str(),
                self.config.extra_headers.as_slice(),
            ),
        }
    }

    fn try_fallback(&mut self, reason: String) -> bool {
        let next_idx = match self.active_fallback_index {
            None => 0,
            Some(i) => i + 1,
        };
        if next_idx >= self.config.fallback_profiles.len() {
            return false;
        }
        let from_model = self.active_model().to_string();
        self.active_fallback_index = Some(next_idx);
        let to_model = self.active_model().to_string();
        self.fallbacks_total += 1;
        self.turns_in_request = self.turns_in_request.saturating_sub(1);
        self.emit(SessionEvent::ProviderFallback {
            from_model,
            to_model,
            reason,
        });
        self.transition(MachineState::ReadyToInfer);
        true
    }

    fn fail_with(&mut self, error: ErrorInfo) -> NextAction {
        self.active_decoder = None;
        self.active_turn_usage = None;
        self.emit(SessionEvent::Error {
            error: error.clone(),
        });
        if self.turn_id > 0 {
            self.emit(SessionEvent::TurnEnd {
                turn_id: self.turn_id,
                finish_reason: FinishReason::Error(error.message.clone()),
            });
        }
        self.transition(MachineState::Failed {
            error: error.clone(),
        });
        NextAction::Failed { error }
    }

    fn should_proactively_compact(&self) -> bool {
        if self.config.context_window == 0 || self.config.compaction_threshold_percent == 0 {
            return false;
        }
        if !self.can_compact() {
            return false;
        }
        let pct = u64::from(self.config.compaction_threshold_percent.min(100));
        let threshold = self.config.context_window.saturating_mul(pct) / 100;
        threshold > 0 && self.estimate_context_tokens() >= threshold
    }

    fn can_compact(&self) -> bool {
        self.compactions_in_turn < self.config.max_compactions_per_turn && self.messages.len() > 1
    }

    fn enter_compaction(&mut self, reason: String) -> NextAction {
        let estimated_tokens = self.estimate_context_tokens();
        let target_tokens = if self.config.context_window > 0 {
            self.config.context_window / 2
        } else {
            estimated_tokens / 2
        };
        let keep_recent_turns = self.config.compaction_keep_recent_turns.max(1);
        let summary_request = self.build_compaction_request(keep_recent_turns);
        self.transition(MachineState::AwaitingCompaction {
            reason: reason.clone(),
            target_tokens,
            estimated_tokens,
            keep_recent_turns,
            summary_request: summary_request.clone(),
        });
        NextAction::CompactContext {
            reason,
            target_tokens,
            estimated_tokens,
            keep_recent_turns,
            summary_request,
        }
    }

    fn build_provider_request(
        &self,
        req_id: String,
        wire_messages: &[WireMessage],
        advertised_tools: &[ToolSpec],
    ) -> HttpRequestSpec {
        let (provider, base_url, api_key, model, extra_headers) = self.active_endpoint();
        let options = RequestOptions {
            temperature: self.config.temperature,
            top_p: self.config.top_p,
            reasoning_effort: self.config.reasoning_effort,
            thinking_budget_tokens: self.config.thinking_budget_tokens,
            response_format: self.config.response_format.clone(),
            enable_prompt_caching: self.config.enable_prompt_caching,
        };
        let mut req = match provider {
            ProviderKind::OpenAiCompatible => build_openai_chat_request_with_options(
                req_id,
                base_url,
                api_key,
                model,
                wire_messages,
                advertised_tools,
                &options,
            ),
            ProviderKind::AnthropicMessages => build_anthropic_messages_request_with_options(
                req_id,
                base_url,
                api_key,
                model,
                self.config.max_output_tokens,
                wire_messages,
                advertised_tools,
                &options,
            ),
            ProviderKind::GeminiNative => build_gemini_generate_content_request_with_options(
                req_id,
                base_url,
                api_key,
                model,
                self.config.max_output_tokens,
                wire_messages,
                advertised_tools,
                &options,
            ),
        };
        if !extra_headers.is_empty() {
            req.headers.extend(extra_headers.iter().cloned());
        }
        for hook in &self.hooks.0 {
            hook.on_pre_request(&mut req);
        }
        req
    }

    fn compute_compaction_split(&self, keep_recent_turns: u32) -> usize {
        if self.messages.len() <= 1 {
            return 0;
        }
        let user_indices: Vec<usize> = self
            .messages
            .iter()
            .enumerate()
            .filter_map(|(i, m)| (m.role == "user").then_some(i))
            .collect();
        let keep = keep_recent_turns as usize;
        if user_indices.len() > keep {
            let idx = user_indices[user_indices.len() - keep];
            if idx > 0 {
                return idx;
            }
        }
        if let Some(&last_user) = user_indices.last() {
            if last_user > 0 {
                return last_user;
            }
        }
        // Single-turn fallback: find the latest safe message boundary that is not a tool result.
        for i in (1..self.messages.len()).rev() {
            if self.messages[i].role != "tool" {
                return i;
            }
        }
        self.messages.len().saturating_sub(1)
    }

    fn build_compaction_request(&self, keep_recent_turns: u32) -> HttpRequestSpec {
        let split_idx = self.compute_compaction_split(keep_recent_turns);
        let slice = &self.messages[..split_idx.max(1).min(self.messages.len())];
        let mut transcript = String::new();
        for msg in slice {
            let text = msg.content.as_deref().unwrap_or("");
            if !text.is_empty() {
                transcript.push_str(&format!("{}: {}\n", msg.role, truncate_chars(text, 600)));
            }
            if transcript.len() > 16_000 {
                transcript.push_str("... [truncated]\n");
                break;
            }
        }
        let wire = vec![
            WireMessage {
                role: "system".to_string(),
                content: Some(
                    "Summarize the earlier conversation concisely, preserving key facts, decisions, tool outputs, and user constraints."
                        .to_string(),
                ),
                parts: None,
                tool_calls: None,
                tool_call_id: None,
                is_error: None,
            },
            WireMessage {
                role: "user".to_string(),
                content: Some(transcript),
                parts: None,
                tool_calls: None,
                tool_call_id: None,
                is_error: None,
            },
        ];
        let req_id = format!("compact_{}_{}", self.turn_id, self.compactions_in_turn + 1);
        self.build_provider_request(req_id, &wire, &[])
    }

    fn transition(&mut self, next: MachineState) {
        self.state = next;
        let phase = self.phase();
        self.emit(SessionEvent::StateChanged { phase });
    }

    fn emit(&mut self, event: SessionEvent) {
        self.event_log.push(event.clone());
        self.pending_events.push(event);
    }
}

fn is_context_overflow_error(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    const PATTERNS: &[&str] = &[
        "context_length_exceeded",
        "maximum context length",
        "context window",
        "too many tokens",
        "prompt is too long",
        "input is too long",
        "exceeds the maximum",
        "token limit",
        "max_tokens_exceeded",
        "context_length",
    ];
    PATTERNS.iter().any(|p| lower.contains(p))
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push_str("...");
    out
}

fn fallback_summary_for(dropped: &[WireMessage]) -> String {
    let mut lines = Vec::new();
    for msg in dropped.iter().take(6) {
        if let Some(c) = &msg.content {
            if !c.trim().is_empty() {
                lines.push(format!("- {}: {}", msg.role, truncate_chars(c.trim(), 120)));
            }
        }
    }
    if lines.is_empty() {
        format!("Compacted {} earlier messages.", dropped.len())
    } else {
        lines.join("\n")
    }
}

/// UTF-8-safe head+tail truncation keeping 70% head and 20% tail when a tool result
/// exceeds `max_bytes`.
fn truncate_tool_output_head_tail(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes || max_bytes < 64 {
        return s.to_string();
    }
    let mut head_end = (max_bytes * 7) / 10;
    while head_end > 0 && !s.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let tail_budget = (max_bytes * 2) / 10;
    let mut tail_start = s.len().saturating_sub(tail_budget);
    while tail_start < s.len() && !s.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    if tail_start <= head_end {
        return s.to_string();
    }
    let omitted = tail_start - head_end;
    format!(
        "{}\n...[truncated {omitted} bytes]...\n{}",
        &s[..head_end],
        &s[tail_start..]
    )
}

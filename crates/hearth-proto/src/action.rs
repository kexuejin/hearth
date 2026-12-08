//! Sans-IO host action contract: what the state machine asks the host to do next.

use crate::error::ErrorInfo;
use crate::events::SessionEvent;
use serde::{Deserialize, Serialize};

/// Execution mode for an `AgentSession`.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionMode {
    /// Standard execution mode (policy evaluates tool risk normally).
    #[default]
    Normal,
    /// Read-only planning mode: blocks `Write` and `High` risk tools until switched back to `Normal`.
    Plan,
}

/// Risk classification for a tool, used by the approval gate.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    /// Pure read / query; auto-allowed by default.
    ReadOnly,
    /// Mutates local state, files, or external systems; requires approval by default.
    Write,
    /// High-impact or irreversible action; always requires explicit approval or denial.
    High,
}

/// Decision outcome for a fine-grained tool permission rule.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PermissionEffect {
    /// Auto-allow matching tool invocations without prompting.
    Allow,
    /// Always prompt the user for approval even if the tool is `ReadOnly`.
    Ask,
    /// Always deny matching tool invocations fail-closed.
    Deny,
}

/// Declarative tool permission rule matching tool name and optional argument prefix.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PermissionRule {
    /// Tool name to match, or `"*"` to match any tool.
    pub tool: String,
    /// Optional JSON object key inside tool arguments to inspect (e.g. `"command"`, `"path"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arg_key: Option<String>,
    /// Optional prefix matched against the selected argument string (or serialized JSON if `arg_key` is omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arg_prefix: Option<String>,
    /// Rule effect (`allow`, `ask`, or `deny`).
    pub effect: PermissionEffect,
    /// Optional human-readable rationale surfaced on denial or approval prompts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// MCP-aligned tool schema registered by the host.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
    #[serde(default = "default_risk")]
    pub risk: RiskLevel,
}

fn default_risk() -> RiskLevel {
    RiskLevel::ReadOnly
}

/// Concrete HTTP request the host must execute via its native transport
/// (`URLSession`, `OkHttp`, `Ktor`, or `reqwest`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HttpRequestSpec {
    pub req_id: String,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

/// One approved tool invocation for the host to execute.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolCallRequest {
    pub call_id: String,
    pub name: String,
    pub arguments: serde_json::Value,
    #[serde(default = "default_risk")]
    pub risk: RiskLevel,
}

/// One pending approval prompt for the host UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ApprovalRequest {
    pub call_id: String,
    pub name: String,
    pub risk: RiskLevel,
    pub arguments: serde_json::Value,
    pub summary: String,
}

/// One pending `ask_user` question waiting for the host UI to answer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserQuestionRequest {
    pub id: String,
    pub call_id: String,
    pub prompt: String,
    pub options: Vec<String>,
}

/// Reasoning / thinking depth hint mapped across OpenAI, Anthropic, and Gemini.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
}

/// Structured output constraint mapped to provider-native JSON / schema modes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponseFormat {
    Text,
    JsonObject,
    JsonSchema {
        name: String,
        schema: serde_json::Value,
        #[serde(default = "default_strict")]
        strict: bool,
    },
}

fn default_strict() -> bool {
    true
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

/// Cumulative token accounting for the session (including prompt cache hits/writes).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_read_tokens: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_creation_tokens: u64,
}

/// Next side effect requested by `AgentSession::step()`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NextAction {
    /// Idle: waiting for the host to call `push_user_message`.
    Idle,
    /// Host must issue this streaming HTTP request and feed bytes via `feed_sse_bytes`.
    SendHttp { request: HttpRequestSpec },
    /// Host must execute these approved tool calls and feed results via `submit_tool_result`.
    RunTools { calls: Vec<ToolCallRequest> },
    /// Host must obtain user approval and call `submit_approval` (safe to serialize & suspend here).
    WaitApproval { requests: Vec<ApprovalRequest> },
    /// Host must display `ask_user` prompt and call `submit_user_answer` (safe to serialize & suspend).
    WaitUserQuestion { question: UserQuestionRequest },
    /// Context reached compaction threshold (e.g. 80% window or HTTP 400 overflow);
    /// host may execute `summary_request` (or a custom summarizer) and call `apply_compaction`.
    CompactContext {
        reason: String,
        target_tokens: u64,
        estimated_tokens: u64,
        keep_recent_turns: u32,
        summary_request: HttpRequestSpec,
    },
    /// Current user turn completed.
    Done { final_text: String, usage: TokenUsage },
    /// Turn ended in a terminal error.
    Failed { error: ErrorInfo },
}

/// Output of a single `AgentSession::step()` call.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StepOutput {
    pub action: NextAction,
    pub events: Vec<SessionEvent>,
}

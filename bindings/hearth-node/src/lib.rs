//! Node.js (N-API) bindings for `hearth-runtime` (`RuntimeDriver`, `ToolRouter`,
//! `McpStdioClient`, `scan_skill_roots`) and `hearth-core`.

#[macro_use]
extern crate napi_derive;

use async_trait::async_trait;
use hearth_core::{AgentSession, SessionConfig};
use hearth_proto::{
    ApprovalRequest, ErrorCode, RiskLevel, SessionEvent, TokenUsage, ToolSpec, UserPart,
    UserQuestionRequest,
};
use hearth_runtime::{
    default_skill_roots, scan_skill_roots, CancelToken, HostCallbacks, McpStdioClient,
    RuntimeDriver, RuntimeTool, ToolRouter,
};
use napi::bindgen_prelude::*;
use napi::threadsafe_function::{
    ErrorStrategy, ThreadSafeCallContext, ThreadsafeFunction, ThreadsafeFunctionCallMode,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::{oneshot, Mutex as AsyncMutex};

/// Canonical `snake_case` wire error codes from `hearth-proto::ErrorCode::ALL`.
#[napi]
pub fn get_error_codes() -> Vec<String> {
    ErrorCode::ALL
        .iter()
        .map(|c| c.as_str().to_string())
        .collect()
}

/// JSON-encoded array of all 22 built-in declarative `ProviderPreset` entries.
#[napi]
pub fn list_provider_presets_json() -> String {
    serde_json::to_string(&hearth_core::builtin_presets()).unwrap_or_else(|_| "[]".to_string())
}

/// Build a JSON-encoded `SessionConfig` from a preset id or alias (e.g. `"claude"`, `"gemini"`, `"deepseek"`, `"ollama"`).
#[napi]
pub fn session_config_from_preset_json(
    preset_id: String,
    api_key: String,
    model_override: Option<String>,
    base_url_override: Option<String>,
    system_prompt: String,
) -> Result<String> {
    let cfg = hearth_core::session_config_from_preset(
        &preset_id,
        api_key,
        model_override,
        base_url_override,
        system_prompt,
    )
    .map_err(|e| Error::new(Status::InvalidArg, e.message))?;
    serde_json::to_string(&cfg).map_err(|e| Error::from_reason(e.to_string()))
}

/// Summary of one verified skill discovered on disk.
#[napi(object)]
pub struct JsSkillMeta {
    pub name: String,
    pub description: String,
    pub when_to_use: Option<String>,
    pub disable_model_invocation: bool,
    pub file_path: String,
}

/// Result of scanning universal skill directories with `.skill-lock.json` checks.
#[napi(object)]
pub struct JsSkillScanReport {
    pub skills: Vec<JsSkillMeta>,
    pub skipped: Vec<String>,
}

/// Scan `<cwd>/.agents/skills`, `~/.agents/skills`, `~/.agent/skills`, and `{configDir}/skills`.
#[napi]
pub fn scan_skills(cwd: Option<String>, config_dir: Option<String>) -> JsSkillScanReport {
    let cwd_pb = cwd.map(PathBuf::from);
    let cfg_pb = config_dir.map(PathBuf::from);
    let roots = default_skill_roots(cwd_pb.as_deref(), cfg_pb.as_deref());
    let report = scan_skill_roots(&roots);
    JsSkillScanReport {
        skills: report
            .skills
            .into_iter()
            .map(|s| JsSkillMeta {
                name: s.meta.name,
                description: s.meta.description,
                when_to_use: s.meta.when_to_use,
                disable_model_invocation: s.meta.disable_model_invocation,
                file_path: s.file_path.to_string_lossy().into_owned(),
            })
            .collect(),
        skipped: report.skipped,
    }
}

/// Final turn result returned by `HearthNodeSession.runTurn(...)`.
#[napi(object)]
pub struct JsTurnResult {
    pub final_text: String,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
}

fn parse_risk_level(raw: Option<String>) -> Result<RiskLevel> {
    match raw.as_deref().unwrap_or("write") {
        "read_only" => Ok(RiskLevel::ReadOnly),
        "write" => Ok(RiskLevel::Write),
        "high" => Ok(RiskLevel::High),
        other => Err(Error::new(
            Status::InvalidArg,
            format!("unknown risk level '{other}'; expected 'read_only', 'write', or 'high'"),
        )),
    }
}

struct PendingWaiters {
    approvals: HashMap<String, oneshot::Sender<(bool, Option<String>)>>,
    questions: HashMap<String, oneshot::Sender<String>>,
    tools: HashMap<String, oneshot::Sender<(String, bool)>>,
}

impl PendingWaiters {
    fn new() -> Self {
        Self {
            approvals: HashMap::new(),
            questions: HashMap::new(),
            tools: HashMap::new(),
        }
    }
}

struct JsHostTool {
    spec: ToolSpec,
    waiters: Arc<Mutex<PendingWaiters>>,
    tsfn: ThreadsafeFunction<String, ErrorStrategy::Fatal>,
}

#[async_trait]
impl RuntimeTool for JsHostTool {
    fn spec(&self) -> ToolSpec {
        self.spec.clone()
    }

    async fn execute(&self, args: serde_json::Value) -> std::result::Result<serde_json::Value, String> {
        let call_id = format!("js_call_{}", uuid_seq());
        let (tx, rx) = oneshot::channel();
        {
            let mut guard = self
                .waiters
                .lock()
                .map_err(|_| "waiters lock poisoned".to_string())?;
            guard.tools.insert(call_id.clone(), tx);
        }
        let payload = serde_json::json!({
            "type": "tool_exec_request",
            "data": {
                "call_id": call_id,
                "name": self.spec.name,
                "arguments": args,
            }
        })
        .to_string();
        self.tsfn.call(payload, ThreadsafeFunctionCallMode::NonBlocking);

        let (output_json, is_error) = rx
            .await
            .map_err(|_| "JS tool handler dropped without resolving".to_string())?;
        let parsed: serde_json::Value =
            serde_json::from_str(&output_json).unwrap_or(serde_json::Value::String(output_json));
        if is_error {
            Err(parsed.to_string())
        } else {
            Ok(parsed)
        }
    }
}

fn uuid_seq() -> u64 {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

struct NodeCallbacks {
    tsfn: ThreadsafeFunction<String, ErrorStrategy::Fatal>,
    waiters: Arc<Mutex<PendingWaiters>>,
    pending_steers: Arc<Mutex<Vec<String>>>,
    auto_approve: bool,
}

#[async_trait]
impl HostCallbacks for NodeCallbacks {
    fn on_event(&self, event: &SessionEvent) {
        if let Ok(json) = serde_json::to_string(event) {
            self.tsfn.call(json, ThreadsafeFunctionCallMode::NonBlocking);
        }
    }

    async fn on_approval(&self, req: &ApprovalRequest) -> (bool, Option<String>) {
        if self.auto_approve {
            return (true, None);
        }
        let (tx, rx) = oneshot::channel();
        if let Ok(mut guard) = self.waiters.lock() {
            guard.approvals.insert(req.call_id.clone(), tx);
        }
        if let Ok(payload) = serde_json::to_string(&serde_json::json!({
            "type": "approval_prompt",
            "data": req,
        })) {
            self.tsfn.call(payload, ThreadsafeFunctionCallMode::NonBlocking);
        }
        rx.await
            .unwrap_or((false, Some("approval channel closed".to_string())))
    }

    async fn on_user_question(&self, q: &UserQuestionRequest) -> String {
        let (tx, rx) = oneshot::channel();
        if let Ok(mut guard) = self.waiters.lock() {
            guard.questions.insert(q.id.clone(), tx);
        }
        if let Ok(payload) = serde_json::to_string(&serde_json::json!({
            "type": "user_question_prompt",
            "data": q,
        })) {
            self.tsfn.call(payload, ThreadsafeFunctionCallMode::NonBlocking);
        }
        rx.await.unwrap_or_default()
    }

    fn drain_steers(&self) -> Vec<String> {
        self.pending_steers
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default()
    }
}

/// Stateful Node.js agent session backed by `hearth_runtime::RuntimeDriver`.
#[napi]
pub struct HearthNodeSession {
    session: Arc<AsyncMutex<AgentSession>>,
    router: Arc<AsyncMutex<ToolRouter>>,
    mcp_clients: Arc<AsyncMutex<Vec<Arc<McpStdioClient>>>>,
    waiters: Arc<Mutex<PendingWaiters>>,
    pending_steers: Arc<Mutex<Vec<String>>>,
    active_cancel: Arc<Mutex<Option<CancelToken>>>,
    driver: Arc<RuntimeDriver>,
}

#[napi]
impl HearthNodeSession {
    /// Create a new session from a JSON-encoded `SessionConfig`.
    #[napi(constructor)]
    pub fn new(config_json: String) -> Result<Self> {
        let cfg: SessionConfig = serde_json::from_str(&config_json)
            .map_err(|e| Error::new(Status::InvalidArg, format!("invalid SessionConfig: {e}")))?;
        Ok(Self {
            session: Arc::new(AsyncMutex::new(AgentSession::new(cfg))),
            router: Arc::new(AsyncMutex::new(ToolRouter::new())),
            mcp_clients: Arc::new(AsyncMutex::new(Vec::new())),
            waiters: Arc::new(Mutex::new(PendingWaiters::new())),
            pending_steers: Arc::new(Mutex::new(Vec::new())),
            active_cancel: Arc::new(Mutex::new(None)),
            driver: Arc::new(RuntimeDriver::new()),
        })
    }

    /// Restore a previously suspended or completed session from `snapshotJson()`.
    #[napi(factory)]
    pub fn from_snapshot(snapshot_json: String) -> Result<Self> {
        let restored = AgentSession::from_json(&snapshot_json)
            .map_err(|e| Error::new(Status::InvalidArg, format!("invalid snapshot: {e}")))?;
        Ok(Self {
            session: Arc::new(AsyncMutex::new(restored)),
            router: Arc::new(AsyncMutex::new(ToolRouter::new())),
            mcp_clients: Arc::new(AsyncMutex::new(Vec::new())),
            waiters: Arc::new(Mutex::new(PendingWaiters::new())),
            pending_steers: Arc::new(Mutex::new(Vec::new())),
            active_cancel: Arc::new(Mutex::new(None)),
            driver: Arc::new(RuntimeDriver::new()),
        })
    }

    /// Register a `SKILL.md` document for Level-1/Level-2 progressive disclosure.
    #[napi]
    pub async fn register_skill_markdown(&self, markdown: String) -> Option<String> {
        self.session.lock().await.register_skill_markdown(markdown)
    }

    /// Scan universal skill roots on disk and load verified skills into this session.
    #[napi]
    pub async fn load_skills(&self, cwd: Option<String>, config_dir: Option<String>) -> u32 {
        let cwd_pb = cwd.map(PathBuf::from);
        let cfg_pb = config_dir.map(PathBuf::from);
        let roots = default_skill_roots(cwd_pb.as_deref(), cfg_pb.as_deref());
        let report = scan_skill_roots(&roots);
        report.load_into_session(&mut *self.session.lock().await) as u32
    }

    /// Spawn a stdio MCP server via `rmcp` and register its tools into this session.
    #[napi]
    pub async fn attach_mcp_stdio(
        &self,
        server_name: String,
        program: String,
        args: Vec<String>,
        default_risk: Option<String>,
    ) -> Result<u32> {
        let risk = parse_risk_level(default_risk)?;
        let client = Arc::new(
            McpStdioClient::spawn(server_name, &program, &args)
                .await
                .map_err(Error::from_reason)?,
        );
        let count = {
            let mut router = self.router.lock().await;
            let n = router
                .register_mcp_client(client.clone(), risk)
                .await
                .map_err(Error::from_reason)?;
            let specs = router.tool_specs();
            self.session.lock().await.set_tools(specs);
            n
        };
        self.mcp_clients.lock().await.push(client);
        Ok(count as u32)
    }

    /// Register a JS-implemented tool (`specJson` = `ToolSpec` JSON).
    /// When invoked, `onToolRequest` receives `{"type":"tool_exec_request","data":{call_id,name,arguments}}`;
    /// resolve it by calling `resolveToolResult(callId, outputJson, isError)`.
    #[napi(
        ts_args_type = "specJson: string, onToolRequest: (eventJson: string) => void",
        ts_return_type = "Promise<void>"
    )]
    pub fn register_js_tool(
        &self,
        env: Env,
        spec_json: String,
        on_tool_request: JsFunction,
    ) -> Result<Object> {
        let spec: ToolSpec = serde_json::from_str(&spec_json)
            .map_err(|e| Error::new(Status::InvalidArg, format!("invalid ToolSpec: {e}")))?;
        let mut tsfn: ThreadsafeFunction<String, ErrorStrategy::Fatal> = on_tool_request
            .create_threadsafe_function(0, |ctx: ThreadSafeCallContext<String>| {
                Ok(vec![ctx.env.create_string(&ctx.value)?.into_unknown()])
            })?;
        // Unref so registering a tool does not keep the Node.js event loop alive when idle.
        tsfn.unref(&env)?;
        let tool = Arc::new(JsHostTool {
            spec,
            waiters: self.waiters.clone(),
            tsfn,
        });
        let router = self.router.clone();
        let session = self.session.clone();
        env.execute_tokio_future(
            async move {
                let mut router_guard = router.lock().await;
                router_guard.register_local(tool);
                let specs = router_guard.tool_specs();
                session.lock().await.set_tools(specs);
                Ok(())
            },
            |&mut env, ()| env.get_undefined(),
        )
    }

    /// Run one full turn using `hearth_runtime::RuntimeDriver` (async Promise, supports mid-stream cancel & steer).
    #[napi(
        ts_args_type = "prompt: string, onEvent: (eventJson: string) => void, autoApprove?: boolean | null",
        ts_return_type = "Promise<JsTurnResult>"
    )]
    pub fn run_turn(
        &self,
        env: Env,
        prompt: String,
        on_event: JsFunction,
        auto_approve: Option<bool>,
    ) -> Result<Object> {
        let tsfn: ThreadsafeFunction<String, ErrorStrategy::Fatal> = on_event
            .create_threadsafe_function(0, |ctx: ThreadSafeCallContext<String>| {
                Ok(vec![ctx.env.create_string(&ctx.value)?.into_unknown()])
            })?;
        let callbacks = NodeCallbacks {
            tsfn,
            waiters: self.waiters.clone(),
            pending_steers: self.pending_steers.clone(),
            auto_approve: auto_approve.unwrap_or(false),
        };
        let session = self.session.clone();
        let router = self.router.clone();
        let driver = self.driver.clone();
        let active_cancel = self.active_cancel.clone();
        let cancel_token = CancelToken::new();
        if let Ok(mut guard) = active_cancel.lock() {
            *guard = Some(cancel_token.clone());
        }
        env.execute_tokio_future(
            async move {
                let mut session_guard = session.lock().await;
                let router_guard = router.lock().await;
                let res = driver
                    .run_turn_cancellable(
                        &mut session_guard,
                        prompt,
                        &router_guard,
                        &callbacks,
                        cancel_token,
                    )
                    .await;
                if let Ok(mut guard) = active_cancel.lock() {
                    *guard = None;
                }
                let (final_text, usage): (String, TokenUsage) = res.map_err(|e| {
                    Error::from_reason(
                        serde_json::to_string(&e)
                            .unwrap_or_else(|_| format!("{}: {}", e.code_str(), e.message)),
                    )
                })?;
                Ok(JsTurnResult {
                    final_text,
                    prompt_tokens: usage.prompt_tokens as i64,
                    completion_tokens: usage.completion_tokens as i64,
                    total_tokens: usage.total_tokens as i64,
                })
            },
            |&mut _env, res| Ok(res),
        )
    }

    /// Run one full multimodal user turn (`partsJson` = JSON array of `UserPart`: `text` / `image_base64`).
    #[napi(
        ts_args_type = "partsJson: string, onEvent: (eventJson: string) => void, autoApprove?: boolean | null",
        ts_return_type = "Promise<JsTurnResult>"
    )]
    pub fn run_turn_parts(
        &self,
        env: Env,
        parts_json: String,
        on_event: JsFunction,
        auto_approve: Option<bool>,
    ) -> Result<Object> {
        let parts: Vec<UserPart> = serde_json::from_str(&parts_json)
            .map_err(|e| Error::new(Status::InvalidArg, format!("invalid UserPart array: {e}")))?;
        let tsfn: ThreadsafeFunction<String, ErrorStrategy::Fatal> = on_event
            .create_threadsafe_function(0, |ctx: ThreadSafeCallContext<String>| {
                Ok(vec![ctx.env.create_string(&ctx.value)?.into_unknown()])
            })?;
        let callbacks = NodeCallbacks {
            tsfn,
            waiters: self.waiters.clone(),
            pending_steers: self.pending_steers.clone(),
            auto_approve: auto_approve.unwrap_or(false),
        };
        let session = self.session.clone();
        let router = self.router.clone();
        let driver = self.driver.clone();
        let active_cancel = self.active_cancel.clone();
        let cancel_token = CancelToken::new();
        if let Ok(mut guard) = active_cancel.lock() {
            *guard = Some(cancel_token.clone());
        }
        env.execute_tokio_future(
            async move {
                let mut session_guard = session.lock().await;
                let router_guard = router.lock().await;
                let res = driver
                    .run_turn_parts_cancellable(
                        &mut session_guard,
                        parts,
                        &router_guard,
                        &callbacks,
                        cancel_token,
                    )
                    .await;
                if let Ok(mut guard) = active_cancel.lock() {
                    *guard = None;
                }
                let (final_text, usage): (String, TokenUsage) = res.map_err(|e| {
                    Error::from_reason(
                        serde_json::to_string(&e)
                            .unwrap_or_else(|_| format!("{}: {}", e.code_str(), e.message)),
                    )
                })?;
                Ok(JsTurnResult {
                    final_text,
                    prompt_tokens: usage.prompt_tokens as i64,
                    completion_tokens: usage.completion_tokens as i64,
                    total_tokens: usage.total_tokens as i64,
                })
            },
            |&mut _env, res| Ok(res),
        )
    }

    /// Resolve a pending `approval_prompt` emitted to `onEvent`.
    #[napi]
    pub fn resolve_approval(&self, call_id: String, approved: bool, reason: Option<String>) -> bool {
        if let Ok(mut guard) = self.waiters.lock() {
            if let Some(tx) = guard.approvals.remove(&call_id) {
                return tx.send((approved, reason)).is_ok();
            }
        }
        false
    }

    /// Resolve a pending `user_question_prompt` emitted to `onEvent`.
    #[napi]
    pub fn resolve_user_answer(&self, question_id: String, answer: String) -> bool {
        if let Ok(mut guard) = self.waiters.lock() {
            if let Some(tx) = guard.questions.remove(&question_id) {
                return tx.send(answer).is_ok();
            }
        }
        false
    }

    /// Resolve a pending `tool_exec_request` emitted to `registerJsTool`.
    #[napi]
    pub fn resolve_tool_result(&self, call_id: String, output_json: String, is_error: bool) -> bool {
        if let Ok(mut guard) = self.waiters.lock() {
            if let Some(tx) = guard.tools.remove(&call_id) {
                return tx.send((output_json, is_error)).is_ok();
            }
        }
        false
    }

    /// Enqueue a step-boundary steer message (non-blocking even while `runTurn` is active).
    #[napi]
    pub async fn steer(&self, message: String) {
        if let Ok(mut session_guard) = self.session.try_lock() {
            session_guard.steer(message);
        } else if let Ok(mut guard) = self.pending_steers.lock() {
            guard.push(message);
        }
    }

    /// Enqueue a next-turn followup message.
    #[napi]
    pub async fn followup(&self, message: String) {
        self.session.lock().await.followup(message);
    }

    /// Pop the next queued followup message, if any.
    #[napi]
    pub async fn pop_followup(&self) -> Option<String> {
        self.session.lock().await.pop_followup()
    }

    /// Switch execution mode (`"normal"` or read-only `"plan"`).
    #[napi]
    pub async fn set_mode(&self, mode: String) -> Result<()> {
        let parsed = match mode.trim().to_ascii_lowercase().as_str() {
            "normal" => hearth_proto::SessionMode::Normal,
            "plan" => hearth_proto::SessionMode::Plan,
            other => {
                return Err(Error::new(
                    Status::InvalidArg,
                    format!("unknown session mode '{other}'; expected 'normal' or 'plan'"),
                ));
            }
        };
        self.session.lock().await.set_mode(parsed);
        Ok(())
    }

    /// Manually apply a context compaction summary, returning the number of truncated turns.
    #[napi]
    pub async fn apply_compaction(&self, summary: String, keep_recent_turns: Option<u32>) -> u32 {
        self.session
            .lock()
            .await
            .apply_compaction(summary, keep_recent_turns)
    }

    /// Cancel the active turn immediately (aborts in-flight HTTP/tools/approvals without deadlocking).
    #[napi]
    pub async fn cancel(&self) {
        if let Ok(guard) = self.active_cancel.lock() {
            if let Some(tok) = guard.as_ref() {
                tok.cancel();
            }
        }
        if let Ok(mut guard) = self.waiters.lock() {
            guard.approvals.clear();
            guard.questions.clear();
            guard.tools.clear();
        }
        if let Ok(mut session_guard) = self.session.try_lock() {
            session_guard.cancel();
        }
    }

    /// Connect to a remote Streamable HTTP/SSE MCP server and register its tools into this session.
    #[napi]
    pub async fn attach_mcp_http(
        &self,
        server_name: String,
        endpoint_url: String,
        headers_json: Option<String>,
        default_risk: Option<String>,
    ) -> Result<u32> {
        let risk = parse_risk_level(default_risk)?;
        let headers: Vec<(String, String)> = match headers_json {
            Some(raw) if !raw.trim().is_empty() => serde_json::from_str(&raw)
                .map_err(|e| Error::new(Status::InvalidArg, format!("invalid headersJson: {e}")))?,
            _ => Vec::new(),
        };
        let client = Arc::new(
            hearth_runtime::McpHttpClient::connect(server_name, endpoint_url, headers)
                .await
                .map_err(Error::from_reason)?,
        );
        let mut router = self.router.lock().await;
        let count = router
            .register_mcp_http_client(client, risk)
            .await
            .map_err(Error::from_reason)?;
        let specs = router.tool_specs();
        self.session.lock().await.set_tools(specs);
        Ok(count as u32)
    }

    /// Hot-remove all tools belonging to a specific MCP server name.
    #[napi]
    pub async fn unregister_mcp_server(&self, server_name: String) -> u32 {
        let mut router = self.router.lock().await;
        let removed = router.unregister_mcp_server(&server_name);
        let specs = router.tool_specs();
        self.session.lock().await.set_tools(specs);
        removed as u32
    }

    /// Add a session-scoped JSON-encoded `PermissionRule`.
    #[napi]
    pub async fn add_permission_rule_json(&self, rule_json: String) -> Result<()> {
        let rule: hearth_proto::PermissionRule = serde_json::from_str(&rule_json)
            .map_err(|e| Error::new(Status::InvalidArg, format!("invalid PermissionRule: {e}")))?;
        self.session.lock().await.add_permission_rule(rule);
        Ok(())
    }

    /// Create a conversation checkpoint and return its ID.
    #[napi]
    pub async fn create_checkpoint(&self, label: Option<String>) -> String {
        self.session.lock().await.create_checkpoint(label)
    }

    /// Return a JSON-encoded list of `CheckpointSummary` entries.
    #[napi]
    pub async fn checkpoints_json(&self) -> Result<String> {
        let cps = self.session.lock().await.checkpoints();
        serde_json::to_string(&cps).map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Rewind the session history back to `checkpoint_id`.
    #[napi]
    pub async fn rewind_to_checkpoint(&self, checkpoint_id: String) -> Result<()> {
        self.session
            .lock()
            .await
            .rewind_to_checkpoint(&checkpoint_id)
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Return a JSON-encoded `SessionMetrics` snapshot.
    #[napi]
    pub async fn metrics_json(&self) -> Result<String> {
        let metrics = self.session.lock().await.metrics();
        serde_json::to_string(&metrics).map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Attach built-in `memory_search`, `memory_save`, and `memory_delete` tools backed by `store`.
    #[napi]
    pub async fn attach_memory_store(
        &self,
        store: &HearthMemoryStore,
        default_namespace: Option<String>,
    ) -> Result<()> {
        let mut router = self.router.lock().await;
        router.register_memory_tools(store.inner.clone(), default_namespace);
        let specs = router.tool_specs();
        self.session.lock().await.set_tools(specs);
        Ok(())
    }

    /// Enable the built-in `delegate_task` multi-agent tool with a JSON array of `SubagentSpec` roles.
    #[napi]
    pub async fn enable_subagent_delegation_json(
        &self,
        roles_json: String,
        max_depth: Option<u32>,
        max_concurrent: Option<u32>,
    ) -> Result<()> {
        let roles: Vec<hearth_core::SubagentSpec> = serde_json::from_str(&roles_json)
            .map_err(|e| Error::new(Status::InvalidArg, format!("invalid SubagentSpec array: {e}")))?;
        let parent_cfg = self.session.lock().await.config().clone();
        let child_router = Arc::new(ToolRouter::new());
        let mut orch = hearth_runtime::SubagentOrchestrator::new(
            parent_cfg,
            child_router,
            self.driver.clone(),
        )
        .with_limits(
            max_depth.unwrap_or(2),
            max_concurrent.unwrap_or(4) as usize,
        );
        for spec in roles {
            orch.register_role(spec);
        }
        let tool = Arc::new(orch).into_delegate_tool();
        let mut router = self.router.lock().await;
        router.register_local(tool);
        let specs = router.tool_specs();
        self.session.lock().await.set_tools(specs);
        Ok(())
    }

    /// Serialize the full session state to JSON.
    #[napi]
    pub async fn snapshot_json(&self) -> Result<String> {
        self.session
            .lock()
            .await
            .to_json()
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Shut down any attached stdio MCP child processes cleanly.
    #[napi]
    pub async fn shutdown(&self) {
        // Release MCP client Arcs held by the ToolRouter first so Arc::try_unwrap succeeds.
        self.router.lock().await.clear_mcp();
        let clients: Vec<Arc<McpStdioClient>> = {
            let mut guard = self.mcp_clients.lock().await;
            std::mem::take(&mut *guard)
        };
        for c in clients {
            if let Ok(owned) = Arc::try_unwrap(c) {
                owned.shutdown().await;
            }
        }
    }
}

/// Persistent SQLite FTS5 + vector hybrid memory store exported to Node.js.
#[napi]
pub struct HearthMemoryStore {
    inner: Arc<hearth_runtime::MemoryStore>,
}

#[napi]
impl HearthMemoryStore {
    /// Open or create a persistent SQLite memory database at `dbPath`.
    #[napi(factory)]
    pub fn open(db_path: String) -> Result<Self> {
        let store = hearth_runtime::MemoryStore::open(std::path::Path::new(&db_path))
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(store),
        })
    }

    /// Open an ephemeral in-memory SQLite memory store.
    #[napi(factory)]
    pub fn open_in_memory() -> Result<Self> {
        let store = hearth_runtime::MemoryStore::open_in_memory()
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(store),
        })
    }

    /// Insert or update a JSON-encoded `MemoryEntry`.
    #[napi]
    pub fn upsert_json(&self, entry_json: String) -> Result<()> {
        let entry: hearth_runtime::MemoryEntry = serde_json::from_str(&entry_json)
            .map_err(|e| Error::new(Status::InvalidArg, format!("invalid MemoryEntry: {e}")))?;
        self.inner
            .upsert(&entry)
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Search memories using FTS5 BM25 + optional dense vector cosine similarity (RRF hybrid).
    #[napi]
    pub fn search_hybrid_json(
        &self,
        query: String,
        query_embedding: Option<Vec<f64>>,
        namespace: Option<String>,
        limit: Option<u32>,
    ) -> Result<String> {
        let emb_f32: Option<Vec<f32>> =
            query_embedding.map(|v| v.into_iter().map(|x| x as f32).collect());
        let hits = self
            .inner
            .search_hybrid(
                &query,
                emb_f32.as_deref(),
                namespace.as_deref(),
                limit.unwrap_or(8) as usize,
            )
            .map_err(|e| Error::from_reason(e.to_string()))?;
        serde_json::to_string(&hits).map_err(|e| Error::from_reason(e.to_string()))
    }

    /// Delete a memory entry by ID.
    #[napi]
    pub fn delete(&self, id: String) -> Result<bool> {
        self.inner
            .delete(&id)
            .map_err(|e| Error::from_reason(e.to_string()))
    }

    /// List recent memories as a JSON array.
    #[napi]
    pub fn list_json(&self, namespace: Option<String>, limit: Option<u32>) -> Result<String> {
        let entries = self
            .inner
            .list(namespace.as_deref(), limit.unwrap_or(50) as usize)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        serde_json::to_string(&entries).map_err(|e| Error::from_reason(e.to_string()))
    }
}

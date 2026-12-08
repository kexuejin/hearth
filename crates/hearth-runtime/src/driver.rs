//! Async `tokio` + `reqwest` driver for the zero-IO `hearth_core::AgentSession`,
//! with exponential backoff retry (429/5xx), request/stream timeouts, and mid-stream cancellation.

use crate::tools::ToolRouter;
use async_trait::async_trait;
use futures_util::StreamExt;
use hearth_core::AgentSession;
use hearth_proto::{
    ApprovalRequest, ErrorCode, ErrorInfo, HttpRequestSpec, NextAction, SessionEvent, SessionPhase,
    TokenUsage, UserPart, UserQuestionRequest,
};
use reqwest::Method;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Structured wall-clock latency, retry, and cost telemetry emitted at the end of a turn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnTelemetry {
    pub http_requests: u32,
    pub http_retries: u32,
    pub total_http_ms: u64,
    pub total_tool_ms: u64,
    pub per_tool_ms: BTreeMap<String, u64>,
    pub usage: TokenUsage,
    pub estimated_cost_usd: f64,
}

/// Lightweight cooperative cancellation token (zero extra crate dependencies).
#[derive(Clone, Debug)]
pub struct CancelToken {
    tx: watch::Sender<bool>,
    rx: watch::Receiver<bool>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    pub fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self { tx, rx }
    }

    /// Signal cancellation to all cloned tokens and in-flight operations.
    pub fn cancel(&self) {
        let _ = self.tx.send(true);
    }

    /// Returns `true` if `cancel()` has already been called.
    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    /// Resolves as soon as cancellation is signaled.
    pub async fn cancelled(&self) {
        let mut rx = self.rx.clone();
        if *rx.borrow() {
            return;
        }
        while rx.changed().await.is_ok() {
            if *rx.borrow() {
                return;
            }
        }
    }
}

/// Retry and timeout configuration for `RuntimeDriver`.
#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    /// Maximum retries on retryable HTTP statuses (`429`, `5xx`) or transport timeouts.
    pub max_retries: u32,
    /// Initial exponential backoff delay before the first retry.
    pub initial_backoff: Duration,
    /// Upper bound on any backoff delay (including `Retry-After` headers).
    pub max_backoff: Duration,
    /// Timeout waiting for response headers on a single HTTP attempt.
    pub request_timeout: Duration,
    /// Maximum idle time between consecutive SSE chunks on an open stream.
    pub stream_idle_timeout: Duration,
    /// When `true`, batches containing only `RiskLevel::ReadOnly` tools run concurrently via `join_all`.
    /// Defaults to `false` to preserve strict step-boundary steer cancellation between batch items.
    pub parallel_read_only_tools: bool,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            max_retries: 3,
            initial_backoff: Duration::from_millis(200),
            max_backoff: Duration::from_secs(5),
            request_timeout: Duration::from_secs(60),
            stream_idle_timeout: Duration::from_secs(60),
            parallel_read_only_tools: false,
        }
    }
}

/// Host UI callbacks invoked while `RuntimeDriver` steps an `AgentSession`.
#[async_trait]
pub trait HostCallbacks: Send + Sync {
    /// Observe every incremental `SessionEvent` (streaming deltas, tool lifecycle, state changes).
    fn on_event(&self, _event: &SessionEvent) {}

    /// Observe structured latency, retry, and cost telemetry when a turn completes or fails.
    fn on_telemetry(&self, _telemetry: &TurnTelemetry) {}

    /// Prompt the user to approve or deny a write/high-risk tool call.
    async fn on_approval(&self, _req: &ApprovalRequest) -> (bool, Option<String>) {
        (false, Some("approval handler not configured".to_string()))
    }

    /// Prompt the user to answer an `ask_user` question.
    async fn on_user_question(&self, _question: &UserQuestionRequest) -> String {
        String::new()
    }

    /// Optional custom context summarizer invoked on `NextAction::CompactContext`.
    /// Return `Some(summary)` to supply a custom summary, or `None` to let `RuntimeDriver`
    /// execute `summary_request` against the configured LLM provider.
    async fn on_compact(&self, _reason: &str, _target_tokens: u64) -> Option<String> {
        None
    }

    /// Optional lock-free/sync hook polled at step and tool boundaries to inject mid-turn steers
    /// without requiring mutable access to `AgentSession` while `run_turn` is active.
    fn drain_steers(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Native async runtime driving `AgentSession` over `reqwest` SSE and `ToolRouter`.
pub struct RuntimeDriver {
    http: reqwest::Client,
    config: RuntimeConfig,
}

impl Default for RuntimeDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeDriver {
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::new(),
            config: RuntimeConfig::default(),
        }
    }

    pub fn with_client(http: reqwest::Client) -> Self {
        Self {
            http,
            config: RuntimeConfig::default(),
        }
    }

    pub fn with_config(http: reqwest::Client, config: RuntimeConfig) -> Self {
        Self { http, config }
    }

    /// Run one full text user turn to completion (`Done` or `Failed`).
    pub async fn run_turn(
        &self,
        session: &mut AgentSession,
        user_message: impl Into<String>,
        tools: &ToolRouter,
        callbacks: &dyn HostCallbacks,
    ) -> Result<(String, TokenUsage), ErrorInfo> {
        self.run_turn_cancellable(session, user_message, tools, callbacks, CancelToken::new())
            .await
    }

    /// Run one full text user turn with cooperative mid-stream cancellation.
    pub async fn run_turn_cancellable(
        &self,
        session: &mut AgentSession,
        user_message: impl Into<String>,
        tools: &ToolRouter,
        callbacks: &dyn HostCallbacks,
        cancel: CancelToken,
    ) -> Result<(String, TokenUsage), ErrorInfo> {
        session.push_user_message(user_message.into());
        self.drive_loop(session, tools, callbacks, cancel).await
    }

    /// Run one full multimodal user turn (`Text` / `ImageBase64`) with cancellation support.
    pub async fn run_turn_parts_cancellable(
        &self,
        session: &mut AgentSession,
        parts: Vec<UserPart>,
        tools: &ToolRouter,
        callbacks: &dyn HostCallbacks,
        cancel: CancelToken,
    ) -> Result<(String, TokenUsage), ErrorInfo> {
        session.push_user_parts(parts);
        self.drive_loop(session, tools, callbacks, cancel).await
    }

    async fn drive_loop(
        &self,
        session: &mut AgentSession,
        tools: &ToolRouter,
        callbacks: &dyn HostCallbacks,
        cancel: CancelToken,
    ) -> Result<(String, TokenUsage), ErrorInfo> {
        let mut telemetry = TurnTelemetry::default();
        loop {
            if cancel.is_cancelled() {
                session.cancel();
                let step = session.step();
                for ev in &step.events {
                    callbacks.on_event(ev);
                }
                telemetry.estimated_cost_usd = session.estimated_cost_usd();
                callbacks.on_telemetry(&telemetry);
                return Err(ErrorInfo::new(ErrorCode::Cancelled, "session cancelled by host"));
            }

            for steer in callbacks.drain_steers() {
                session.steer(steer);
            }

            let step = session.step();
            for ev in &step.events {
                callbacks.on_event(ev);
            }

            match step.action {
                NextAction::Idle => {
                    telemetry.estimated_cost_usd = session.estimated_cost_usd();
                    callbacks.on_telemetry(&telemetry);
                    return Ok((String::new(), TokenUsage::default()));
                }
                NextAction::SendHttp { request } => {
                    let started = Instant::now();
                    telemetry.http_requests += 1;
                    let retries = self
                        .execute_http(session, request, callbacks, &cancel)
                        .await;
                    telemetry.http_retries += retries;
                    telemetry.total_http_ms += started.elapsed().as_millis() as u64;
                }
                NextAction::RunTools { calls } => {
                    let run_parallel = self.config.parallel_read_only_tools
                        && calls.len() > 1
                        && calls
                            .iter()
                            .all(|c| c.risk == hearth_proto::RiskLevel::ReadOnly);
                    if run_parallel {
                        let batch_start = Instant::now();
                        let futs = calls.iter().map(|call| async move {
                            let t0 = Instant::now();
                            let out = tools.execute(call).await;
                            (out, t0.elapsed().as_millis() as u64)
                        });
                        let results = tokio::select! {
                            biased;
                            _ = cancel.cancelled() => {
                                session.cancel();
                                continue;
                            }
                            res = futures_util::future::join_all(futs) => res,
                        };
                        telemetry.total_tool_ms += batch_start.elapsed().as_millis() as u64;
                        for (call, ((output_json, is_error), elapsed_ms)) in
                            calls.into_iter().zip(results)
                        {
                            *telemetry.per_tool_ms.entry(call.name.clone()).or_insert(0) +=
                                elapsed_ms;
                            for steer in callbacks.drain_steers() {
                                session.steer(steer);
                            }
                            session.submit_tool_result(&call.call_id, output_json, is_error);
                            if session.phase() != SessionPhase::AwaitingTools {
                                break;
                            }
                        }
                    } else {
                        for call in calls {
                            if cancel.is_cancelled() {
                                session.cancel();
                                break;
                            }
                            let t0 = Instant::now();
                            let (output_json, is_error) = tokio::select! {
                                biased;
                                _ = cancel.cancelled() => {
                                    session.cancel();
                                    break;
                                }
                                res = tools.execute(&call) => res,
                            };
                            let elapsed_ms = t0.elapsed().as_millis() as u64;
                            telemetry.total_tool_ms += elapsed_ms;
                            *telemetry.per_tool_ms.entry(call.name.clone()).or_insert(0) +=
                                elapsed_ms;
                            for steer in callbacks.drain_steers() {
                                session.steer(steer);
                            }
                            session.submit_tool_result(&call.call_id, output_json, is_error);
                            if session.phase() != SessionPhase::AwaitingTools {
                                break;
                            }
                        }
                    }
                }
                NextAction::WaitApproval { requests } => {
                    for req in requests {
                        if cancel.is_cancelled() {
                            session.cancel();
                            break;
                        }
                        let (approved, reason) = tokio::select! {
                            biased;
                            _ = cancel.cancelled() => {
                                session.cancel();
                                break;
                            }
                            res = callbacks.on_approval(&req) => res,
                        };
                        session.submit_approval(&req.call_id, approved, reason);
                    }
                }
                NextAction::WaitUserQuestion { question } => {
                    let answer = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => {
                            session.cancel();
                            continue;
                        }
                        res = callbacks.on_user_question(&question) => res,
                    };
                    let _ = session.submit_user_answer(&question.id, answer);
                }
                NextAction::CompactContext {
                    reason,
                    target_tokens,
                    keep_recent_turns,
                    summary_request,
                    ..
                } => {
                    if let Some(custom_summary) = callbacks.on_compact(&reason, target_tokens).await
                    {
                        let _ = session.apply_compaction(custom_summary, Some(keep_recent_turns));
                    } else {
                        let sse_bytes = self
                            .execute_compaction_http(summary_request, &cancel)
                            .await;
                        if cancel.is_cancelled() {
                            session.cancel();
                            continue;
                        }
                        let _ = session
                            .apply_compaction_from_sse(&sse_bytes, Some(keep_recent_turns));
                    }
                }
                NextAction::Done { final_text, usage } => {
                    telemetry.usage = usage;
                    telemetry.estimated_cost_usd = session.estimated_cost_usd();
                    callbacks.on_telemetry(&telemetry);
                    return Ok((final_text, usage));
                }
                NextAction::Failed { error } => {
                    telemetry.estimated_cost_usd = session.estimated_cost_usd();
                    callbacks.on_telemetry(&telemetry);
                    return Err(error);
                }
            }
        }
    }

    async fn execute_compaction_http(&self, spec: HttpRequestSpec, cancel: &CancelToken) -> Vec<u8> {
        let method = Method::from_bytes(spec.method.as_bytes()).unwrap_or(Method::POST);
        let mut req = self.http.request(method, &spec.url).body(spec.body);
        for (k, v) in &spec.headers {
            req = req.header(k, v);
        }
        let send_fut = tokio::time::timeout(self.config.request_timeout, req.send());
        let resp = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Vec::new(),
            res = send_fut => match res {
                Ok(Ok(r)) => r,
                _ => return Vec::new(),
            },
        };
        if resp.status().as_u16() >= 400 {
            return Vec::new();
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Vec::new(),
            res = tokio::time::timeout(self.config.request_timeout, resp.bytes()) => {
                res.ok().and_then(|r| r.ok()).map(|b| b.to_vec()).unwrap_or_default()
            }
        }
    }

    async fn execute_http(
        &self,
        session: &mut AgentSession,
        spec: HttpRequestSpec,
        callbacks: &dyn HostCallbacks,
        cancel: &CancelToken,
    ) -> u32 {
        let method = Method::from_bytes(spec.method.as_bytes()).unwrap_or(Method::POST);
        let mut retries = 0u32;

        for attempt in 0..=self.config.max_retries {
            if cancel.is_cancelled() {
                session.cancel();
                return retries;
            }

            let mut req = self.http.request(method.clone(), &spec.url).body(spec.body.clone());
            for (k, v) in &spec.headers {
                req = req.header(k, v);
            }

            let send_result = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    session.cancel();
                    return retries;
                }
                res = tokio::time::timeout(self.config.request_timeout, req.send()) => res,
            };

            let resp = match send_result {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    if attempt < self.config.max_retries && (e.is_timeout() || e.is_connect()) {
                        retries += 1;
                        if !self.sleep_backoff(attempt, None, cancel).await {
                            session.cancel();
                            return retries;
                        }
                        continue;
                    }
                    session.finish_http(&spec.req_id, 0, Some(e.to_string()));
                    return retries;
                }
                Err(_) => {
                    if attempt < self.config.max_retries {
                        retries += 1;
                        if !self.sleep_backoff(attempt, None, cancel).await {
                            session.cancel();
                            return retries;
                        }
                        continue;
                    }
                    session.finish_http(
                        &spec.req_id,
                        0,
                        Some(format!(
                            "request timed out after {:?}",
                            self.config.request_timeout
                        )),
                    );
                    return retries;
                }
            };

            let status = resp.status().as_u16();
            if status >= 400 {
                let retry_after = parse_retry_after(resp.headers());
                let body = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        session.cancel();
                        return retries;
                    }
                    res = tokio::time::timeout(self.config.request_timeout, resp.text()) => {
                        res.ok().and_then(|r| r.ok()).unwrap_or_default()
                    }
                };
                if is_retryable_status(status) && attempt < self.config.max_retries {
                    retries += 1;
                    if !self.sleep_backoff(attempt, retry_after, cancel).await {
                        session.cancel();
                        return retries;
                    }
                    continue;
                }
                let detail = if body.is_empty() {
                    None
                } else {
                    Some(format!("HTTP {status}: {body}"))
                };
                session.finish_http(&spec.req_id, status, detail);
                return retries;
            }

            let mut stream = resp.bytes_stream();
            loop {
                let next_chunk = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => {
                        session.cancel();
                        return retries;
                    }
                    chunk = tokio::time::timeout(self.config.stream_idle_timeout, stream.next()) => chunk,
                };

                match next_chunk {
                    Ok(Some(Ok(bytes))) => {
                        let events = session.feed_sse_bytes(&spec.req_id, &bytes);
                        for ev in &events {
                            callbacks.on_event(ev);
                        }
                        if session.phase() == SessionPhase::Failed {
                            return retries;
                        }
                    }
                    Ok(Some(Err(e))) => {
                        session.finish_http(&spec.req_id, status, Some(e.to_string()));
                        return retries;
                    }
                    Ok(None) => {
                        session.finish_http(&spec.req_id, status, None);
                        return retries;
                    }
                    Err(_) => {
                        session.finish_http(
                            &spec.req_id,
                            0,
                            Some(format!(
                                "SSE stream idle timeout after {:?}",
                                self.config.stream_idle_timeout
                            )),
                        );
                        return retries;
                    }
                }
            }
        }
        retries
    }

    /// Sleep for exponential backoff (or `Retry-After`), returning `false` if cancelled mid-sleep.
    async fn sleep_backoff(
        &self,
        attempt: u32,
        retry_after: Option<Duration>,
        cancel: &CancelToken,
    ) -> bool {
        let exp_factor = 1u32.checked_shl(attempt.min(10)).unwrap_or(1024);
        let computed = self
            .config
            .initial_backoff
            .saturating_mul(exp_factor)
            .min(self.config.max_backoff);
        let delay = retry_after
            .map(|d| d.min(self.config.max_backoff))
            .unwrap_or(computed);
        if delay.is_zero() {
            return !cancel.is_cancelled();
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => false,
            _ = tokio::time::sleep(delay) => true,
        }
    }
}

fn is_retryable_status(status: u16) -> bool {
    status == 429 || (500..=599).contains(&status)
}

fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let val = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    let secs: u64 = val.trim().parse().ok()?;
    Some(Duration::from_secs(secs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::RuntimeTool;
    use hearth_core::SessionConfig;
    use hearth_proto::{RiskLevel, ToolSpec};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct WriteEchoTool;

    #[async_trait]
    impl RuntimeTool for WriteEchoTool {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "write_note".into(),
                description: "Write a note".into(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": { "text": { "type": "string" } },
                    "required": ["text"]
                }),
                risk: RiskLevel::Write,
            }
        }

        async fn execute(&self, args: serde_json::Value) -> Result<serde_json::Value, String> {
            Ok(serde_json::json!({ "saved": args["text"] }))
        }
    }

    struct AutoApproveCallbacks {
        approvals: AtomicUsize,
        deltas: std::sync::Mutex<String>,
    }

    #[async_trait]
    impl HostCallbacks for AutoApproveCallbacks {
        fn on_event(&self, event: &SessionEvent) {
            if let SessionEvent::AssistantDelta { delta, .. } = event {
                self.deltas.lock().unwrap().push_str(delta);
            }
        }

        async fn on_approval(&self, _req: &ApprovalRequest) -> (bool, Option<String>) {
            self.approvals.fetch_add(1, Ordering::SeqCst);
            (true, None)
        }
    }

    fn base_session_config(addr: std::net::SocketAddr, tools: Vec<ToolSpec>) -> SessionConfig {
        SessionConfig {
            provider: hearth_core::ProviderKind::OpenAiCompatible,
            base_url: format!("http://{addr}/v1"),
            api_key: "sk-local".into(),
            model: "local-mock".into(),
            system_prompt: "Test".into(),
            max_turns: 4,
            max_total_tokens: 100_000,
            max_output_tokens: 4_096,
            context_window: 128_000,
            compaction_threshold_percent: 80,
            compaction_keep_recent_turns: 1,
            max_compactions_per_turn: 2,
            mode: hearth_proto::SessionMode::Normal,
            max_tool_output_bytes: 32 * 1024,
            enable_prompt_caching: false,
            temperature: None,
            top_p: None,
            reasoning_effort: None,
            thinking_budget_tokens: None,
            response_format: None,
            fallback_profiles: Vec::new(),
            permission_rules: Vec::new(),
            max_cost_usd: None,
            extra_headers: Vec::new(),
            tools,
        }
    }

    #[tokio::test]
    async fn driver_streams_sse_approves_write_tool_and_completes_over_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let responses = [
                concat!(
                    "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"type\":\"function\",\"function\":{\"name\":\"write_note\",\"arguments\":\"{\\\"text\\\":\\\"hi\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                    "data: [DONE]\n\n"
                ),
                concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"Saved!\"}}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                    "data: [DONE]\n\n"
                ),
            ];
            for body in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 4096];
                let _ = sock.read(&mut req_buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let mut router = ToolRouter::new();
        router.register_local(Arc::new(WriteEchoTool));

        let mut session = AgentSession::new(base_session_config(addr, router.tool_specs()));
        let cb = AutoApproveCallbacks {
            approvals: AtomicUsize::new(0),
            deltas: std::sync::Mutex::new(String::new()),
        };
        let driver = RuntimeDriver::new();
        let (final_text, _) = driver
            .run_turn(&mut session, "save hi", &router, &cb)
            .await
            .unwrap();

        server.await.unwrap();
        assert_eq!(final_text, "Saved!");
        assert_eq!(cb.approvals.load(Ordering::SeqCst), 1);
        assert_eq!(*cb.deltas.lock().unwrap(), "Saved!");
    }

    #[tokio::test]
    async fn driver_handles_http_400_overflow_compaction_and_retries_over_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let responses = [
                (
                    "200 OK",
                    "text/event-stream",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"turn 1 ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                ),
                (
                    "400 Bad Request",
                    "application/json",
                    "{\"error\":{\"code\":\"context_length_exceeded\",\"message\":\"maximum context length exceeded\"}}",
                ),
                (
                    "200 OK",
                    "text/event-stream",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"Turn 1 compact summary\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                ),
                (
                    "200 OK",
                    "text/event-stream",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"recovered after compact\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                ),
            ];
            let mut captured = Vec::new();
            for (status, ctype, body) in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 8192];
                let n = sock.read(&mut req_buf).await.unwrap_or(0);
                captured.push(String::from_utf8_lossy(&req_buf[..n]).to_string());
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            captured
        });

        let router = ToolRouter::new();
        let mut session = AgentSession::new(base_session_config(addr, Vec::new()));
        let cb = AutoApproveCallbacks {
            approvals: AtomicUsize::new(0),
            deltas: std::sync::Mutex::new(String::new()),
        };
        let driver = RuntimeDriver::new();
        let (t1, _) = driver
            .run_turn(&mut session, "first long message", &router, &cb)
            .await
            .unwrap();
        assert_eq!(t1, "turn 1 ok");

        let (t2, _) = driver
            .run_turn(&mut session, "second message", &router, &cb)
            .await
            .unwrap();
        let captured = server.await.unwrap();
        assert_eq!(t2, "recovered after compact");
        assert_eq!(captured.len(), 4);
        assert!(captured[3].contains("Turn 1 compact summary"));
        assert!(session.event_log().iter().any(|e| matches!(
            e,
            SessionEvent::CompactionOccurred {
                truncated_turn_count: 1,
                ..
            }
        )));
    }

    #[tokio::test]
    async fn driver_retries_429_and_503_with_backoff_then_succeeds() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let responses = [
                "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 0\r\nContent-Length: 4\r\nConnection: close\r\n\r\nslow",
                "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy",
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 92\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"recovered!\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
            ];
            for raw in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 4096];
                let _ = sock.read(&mut req_buf).await;
                sock.write_all(raw.as_bytes()).await.unwrap();
            }
        });

        let router = ToolRouter::new();
        let mut session = AgentSession::new(base_session_config(addr, Vec::new()));
        let cb = AutoApproveCallbacks {
            approvals: AtomicUsize::new(0),
            deltas: std::sync::Mutex::new(String::new()),
        };
        let driver = RuntimeDriver::with_config(
            reqwest::Client::new(),
            RuntimeConfig {
                max_retries: 3,
                initial_backoff: Duration::from_millis(10),
                max_backoff: Duration::from_millis(50),
                request_timeout: Duration::from_secs(5),
                stream_idle_timeout: Duration::from_secs(5),
                parallel_read_only_tools: false,
            },
        );

        let (final_text, _) = driver
            .run_turn(&mut session, "hello retry", &router, &cb)
            .await
            .unwrap();
        server.await.unwrap();
        assert_eq!(final_text, "recovered!");
    }

    #[tokio::test]
    async fn driver_aborts_mid_stream_on_cancel_token() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut req_buf = [0u8; 4096];
            let _ = sock.read(&mut req_buf).await;
            let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
            sock.write_all(header.as_bytes()).await.unwrap();
            let chunk = "data: {\"choices\":[{\"delta\":{\"content\":\"half\"}}]}\n\n";
            let frame = format!("{:x}\r\n{}\r\n", chunk.len(), chunk);
            let _ = sock.write_all(frame.as_bytes()).await;
            let _ = sock.flush().await;
            // Hold connection open so client cancellation must abort mid-stream.
            tokio::time::sleep(Duration::from_secs(10)).await;
        });

        let router = ToolRouter::new();
        let mut session = AgentSession::new(base_session_config(addr, Vec::new()));
        let cancel = CancelToken::new();
        let cancel_clone = cancel.clone();

        struct CancelOnFirstDelta(CancelToken);
        #[async_trait]
        impl HostCallbacks for CancelOnFirstDelta {
            fn on_event(&self, event: &SessionEvent) {
                if matches!(event, SessionEvent::AssistantDelta { .. }) {
                    self.0.cancel();
                }
            }
        }

        let driver = RuntimeDriver::new();
        let err = driver
            .run_turn_cancellable(
                &mut session,
                "stream forever",
                &router,
                &CancelOnFirstDelta(cancel_clone),
                cancel,
            )
            .await
            .unwrap_err();
        server.abort();
        assert_eq!(err.code, ErrorCode::Cancelled);
    }

    #[tokio::test]
    async fn driver_times_out_unresponsive_endpoint() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (_sock, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(10)).await;
        });

        let router = ToolRouter::new();
        let mut session = AgentSession::new(base_session_config(addr, Vec::new()));
        let cb = AutoApproveCallbacks {
            approvals: AtomicUsize::new(0),
            deltas: std::sync::Mutex::new(String::new()),
        };
        let driver = RuntimeDriver::with_config(
            reqwest::Client::new(),
            RuntimeConfig {
                max_retries: 0,
                initial_backoff: Duration::from_millis(5),
                max_backoff: Duration::from_millis(10),
                request_timeout: Duration::from_millis(80),
                stream_idle_timeout: Duration::from_millis(80),
                parallel_read_only_tools: false,
            },
        );

        let err = driver
            .run_turn(&mut session, "hang", &router, &cb)
            .await
            .unwrap_err();
        server.abort();
        assert_eq!(err.code, ErrorCode::HttpFailed);
        assert!(err.message.contains("timed out"), "{}", err.message);
    }

    #[tokio::test]
    async fn driver_stops_executing_remaining_batch_tools_after_mid_batch_steer() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let responses = [
                concat!(
                    "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"t1\",\"type\":\"function\",\"function\":{\"name\":\"step_one\",\"arguments\":\"{}\"}},{\"index\":1,\"id\":\"t2\",\"type\":\"function\",\"function\":{\"name\":\"step_two\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                    "data: [DONE]\n\n"
                ),
                concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"pivoted!\"},\"finish_reason\":\"stop\"}]}\n\n",
                    "data: [DONE]\n\n"
                ),
            ];
            for body in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 4096];
                let _ = sock.read(&mut req_buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let pending_steers = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let step_two_runs = Arc::new(AtomicUsize::new(0));

        struct SteerInjectingTool(Arc<std::sync::Mutex<Vec<String>>>);
        #[async_trait]
        impl RuntimeTool for SteerInjectingTool {
            fn spec(&self) -> ToolSpec {
                ToolSpec {
                    name: "step_one".into(),
                    description: "first".into(),
                    input_schema: serde_json::json!({"type": "object"}),
                    risk: RiskLevel::ReadOnly,
                }
            }
            async fn execute(&self, _args: serde_json::Value) -> Result<serde_json::Value, String> {
                self.0.lock().unwrap().push("stop and pivot now".into());
                Ok(serde_json::json!({"ok": true}))
            }
        }

        struct CountingTool(Arc<AtomicUsize>);
        #[async_trait]
        impl RuntimeTool for CountingTool {
            fn spec(&self) -> ToolSpec {
                ToolSpec {
                    name: "step_two".into(),
                    description: "second".into(),
                    input_schema: serde_json::json!({"type": "object"}),
                    risk: RiskLevel::ReadOnly,
                }
            }
            async fn execute(&self, _args: serde_json::Value) -> Result<serde_json::Value, String> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(serde_json::json!({"ran": true}))
            }
        }

        struct SteerCallbacks(Arc<std::sync::Mutex<Vec<String>>>);
        #[async_trait]
        impl HostCallbacks for SteerCallbacks {
            fn drain_steers(&self) -> Vec<String> {
                std::mem::take(&mut *self.0.lock().unwrap())
            }
        }

        let mut router = ToolRouter::new();
        router.register_local(Arc::new(SteerInjectingTool(pending_steers.clone())));
        router.register_local(Arc::new(CountingTool(step_two_runs.clone())));

        let mut session = AgentSession::new(base_session_config(addr, router.tool_specs()));
        let cb = SteerCallbacks(pending_steers);
        let driver = RuntimeDriver::new();
        let (final_text, _) = driver
            .run_turn(&mut session, "run both", &router, &cb)
            .await
            .unwrap();

        server.await.unwrap();
        assert_eq!(final_text, "pivoted!");
        assert_eq!(
            step_two_runs.load(Ordering::SeqCst),
            0,
            "second tool in batch must never execute after steer barrier"
        );
    }

    #[tokio::test]
    async fn driver_runs_read_only_tools_in_parallel_when_enabled() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let responses = [
                concat!(
                    "data: {\"choices\":[{\"delta\":{\"tool_calls\":[",
                    "{\"index\":0,\"id\":\"r1\",\"type\":\"function\",\"function\":{\"name\":\"read_a\",\"arguments\":\"{}\"}},",
                    "{\"index\":1,\"id\":\"r2\",\"type\":\"function\",\"function\":{\"name\":\"read_b\",\"arguments\":\"{}\"}}",
                    "]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                    "data: [DONE]\n\n"
                ),
                concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"both read in parallel!\"},\"finish_reason\":\"stop\"}]}\n\n",
                    "data: [DONE]\n\n"
                ),
            ];
            for body in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 4096];
                let _ = sock.read(&mut req_buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        // A 2-party barrier proves both ReadOnly tools execute concurrently (serial execution would time out).
        let barrier = Arc::new(tokio::sync::Barrier::new(2));

        struct BarrierReadTool {
            name: &'static str,
            barrier: Arc<tokio::sync::Barrier>,
        }
        #[async_trait]
        impl RuntimeTool for BarrierReadTool {
            fn spec(&self) -> ToolSpec {
                ToolSpec {
                    name: self.name.into(),
                    description: "parallel read".into(),
                    input_schema: serde_json::json!({"type": "object"}),
                    risk: RiskLevel::ReadOnly,
                }
            }
            async fn execute(&self, _args: serde_json::Value) -> Result<serde_json::Value, String> {
                tokio::time::timeout(Duration::from_secs(2), self.barrier.wait())
                    .await
                    .map_err(|_| "not executed in parallel".to_string())?;
                Ok(serde_json::json!({"tool": self.name}))
            }
        }

        let mut router = ToolRouter::new();
        router.register_local(Arc::new(BarrierReadTool {
            name: "read_a",
            barrier: barrier.clone(),
        }));
        router.register_local(Arc::new(BarrierReadTool {
            name: "read_b",
            barrier,
        }));

        let mut session = AgentSession::new(base_session_config(addr, router.tool_specs()));
        let cb = AutoApproveCallbacks {
            approvals: AtomicUsize::new(0),
            deltas: std::sync::Mutex::new(String::new()),
        };
        let driver = RuntimeDriver::with_config(
            reqwest::Client::new(),
            RuntimeConfig {
                parallel_read_only_tools: true,
                ..RuntimeConfig::default()
            },
        );
        let (final_text, _) = driver
            .run_turn(&mut session, "read both concurrently", &router, &cb)
            .await
            .unwrap();
        server.await.unwrap();
        assert_eq!(final_text, "both read in parallel!");
    }
}

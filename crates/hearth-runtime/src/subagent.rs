//! Multi-agent sub-session orchestration with depth/concurrency bounds, cancellation
//! propagation, parallel fan-out/fan-in, and a built-in `delegate_task` `RuntimeTool`.

use crate::driver::{CancelToken, HostCallbacks, RuntimeDriver};
use crate::tools::{RuntimeTool, ToolRouter};
use async_trait::async_trait;
use hearth_core::{AgentSession, SessionConfig, SubagentSpec};
use hearth_proto::{ErrorCode, ErrorInfo, SessionEvent, TokenUsage, ToolSpec};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// One subtask dispatched to a named sub-agent role.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SubagentTask {
    pub role: String,
    pub task: String,
}

/// Aggregated result returned when a child `AgentSession` finishes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SubagentOutcome {
    pub subagent_id: String,
    pub role: String,
    pub success: bool,
    pub final_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorInfo>,
    pub usage: TokenUsage,
    pub estimated_cost_usd: f64,
}

type EventSink = Arc<dyn Fn(SessionEvent) + Send + Sync>;

/// Coordinates spawning, bounding, and executing isolated child `AgentSession`s.
pub struct SubagentOrchestrator {
    parent_config: SessionConfig,
    roles: HashMap<String, SubagentSpec>,
    tools: Arc<ToolRouter>,
    driver: Arc<RuntimeDriver>,
    max_depth: u32,
    current_depth: u32,
    semaphore: Arc<Semaphore>,
    cancel: CancelToken,
    event_sink: Option<EventSink>,
    seq: AtomicU64,
}

impl SubagentOrchestrator {
    /// Create a new orchestrator anchored to `parent_config`, `tools`, and `driver`.
    pub fn new(
        parent_config: SessionConfig,
        tools: Arc<ToolRouter>,
        driver: Arc<RuntimeDriver>,
    ) -> Self {
        Self {
            parent_config,
            roles: HashMap::new(),
            tools,
            driver,
            max_depth: 2,
            current_depth: 0,
            semaphore: Arc::new(Semaphore::new(4)),
            cancel: CancelToken::new(),
            event_sink: None,
            seq: AtomicU64::new(0),
        }
    }

    /// Override recursion depth limit (default `2`) and concurrent sub-agent limit (default `4`).
    pub fn with_limits(mut self, max_depth: u32, max_concurrent: usize) -> Self {
        self.max_depth = max_depth;
        self.semaphore = Arc::new(Semaphore::new(max_concurrent.max(1)));
        self
    }

    /// Set the current nesting depth (used when constructing nested orchestrators).
    pub fn with_depth(mut self, current_depth: u32) -> Self {
        self.current_depth = current_depth;
        self
    }

    /// Share a parent `CancelToken` so cancelling the parent aborts all active children.
    pub fn with_cancel_token(mut self, cancel: CancelToken) -> Self {
        self.cancel = cancel;
        self
    }

    /// Observe `SubagentSpawned` and `SubagentCompleted` lifecycle events.
    pub fn with_event_sink(mut self, sink: EventSink) -> Self {
        self.event_sink = Some(sink);
        self
    }

    /// Register (or replace) a named `SubagentSpec` role.
    pub fn register_role(&mut self, spec: SubagentSpec) {
        self.roles.insert(spec.role.clone(), spec);
    }

    /// Execute one isolated child `AgentSession` for `(role, task)`.
    pub async fn run_task(&self, role: &str, task: &str) -> SubagentOutcome {
        let id_num = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let subagent_id = format!("sub_{}_{}", self.current_depth + 1, id_num);

        if self.current_depth >= self.max_depth {
            let err = ErrorInfo::new(
                ErrorCode::InvalidState,
                format!(
                    "subagent recursion depth limit ({}) exceeded for role `{role}`",
                    self.max_depth
                ),
            );
            return SubagentOutcome {
                subagent_id,
                role: role.to_string(),
                success: false,
                final_text: String::new(),
                error: Some(err),
                usage: TokenUsage::default(),
                estimated_cost_usd: 0.0,
            };
        }

        let _permit = match self.semaphore.acquire().await {
            Ok(p) => p,
            Err(_) => {
                return SubagentOutcome {
                    subagent_id,
                    role: role.to_string(),
                    success: false,
                    final_text: String::new(),
                    error: Some(ErrorInfo::new(
                        ErrorCode::Cancelled,
                        "subagent concurrency semaphore closed",
                    )),
                    usage: TokenUsage::default(),
                    estimated_cost_usd: 0.0,
                };
            }
        };

        self.emit(SessionEvent::SubagentSpawned {
            subagent_id: subagent_id.clone(),
            role: role.to_string(),
            task: task.to_string(),
        });

        let spec = self.roles.get(role).cloned().unwrap_or_else(|| SubagentSpec {
            role: role.to_string(),
            system_prompt: format!(
                "You are a focused sub-agent acting as `{role}`. Complete the delegated task concisely and accurately."
            ),
            provider: None,
            base_url: None,
            api_key: None,
            model: None,
            allowed_tools: None,
            max_turns: None,
            max_cost_usd: None,
            mode: None,
        });

        let parent = AgentSession::new(self.parent_config.clone());
        let mut child = parent.spawn_subagent(spec);
        let cb = ChildNoopCallbacks;

        let result = self
            .driver
            .run_turn_cancellable(&mut child, task, &self.tools, &cb, self.cancel.clone())
            .await;

        let cost = child.estimated_cost_usd();
        let outcome = match result {
            Ok((final_text, usage)) => SubagentOutcome {
                subagent_id: subagent_id.clone(),
                role: role.to_string(),
                success: true,
                final_text,
                error: None,
                usage,
                estimated_cost_usd: cost,
            },
            Err(err) => SubagentOutcome {
                subagent_id: subagent_id.clone(),
                role: role.to_string(),
                success: false,
                final_text: String::new(),
                error: Some(err),
                usage: child.metrics().usage,
                estimated_cost_usd: cost,
            },
        };

        let summary = if outcome.success {
            outcome.final_text.clone()
        } else {
            outcome
                .error
                .as_ref()
                .map(|e| e.message.clone())
                .unwrap_or_else(|| "subagent failed".to_string())
        };
        self.emit(SessionEvent::SubagentCompleted {
            subagent_id,
            role: role.to_string(),
            success: outcome.success,
            summary,
            usage: outcome.usage,
        });

        outcome
    }

    /// Execute multiple sub-agent tasks concurrently (bounded by `max_concurrent`).
    pub async fn run_parallel(&self, tasks: Vec<SubagentTask>) -> Vec<SubagentOutcome> {
        let futs = tasks
            .into_iter()
            .map(|t| async move { self.run_task(&t.role, &t.task).await });
        futures_util::future::join_all(futs).await
    }

    /// Wrap this orchestrator as a `RuntimeTool` exposing `delegate_task` to a parent session.
    pub fn into_delegate_tool(self: Arc<Self>) -> Arc<DelegateTaskTool> {
        Arc::new(DelegateTaskTool { orchestrator: self })
    }

    fn emit(&self, event: SessionEvent) {
        if let Some(sink) = &self.event_sink {
            sink(event);
        }
    }
}

/// Built-in `delegate_task` `RuntimeTool` backed by a [`SubagentOrchestrator`].
pub struct DelegateTaskTool {
    orchestrator: Arc<SubagentOrchestrator>,
}

#[async_trait]
impl RuntimeTool for DelegateTaskTool {
    fn spec(&self) -> ToolSpec {
        AgentSession::delegate_task_tool_spec()
    }

    async fn execute(&self, args: serde_json::Value) -> Result<serde_json::Value, String> {
        let role = args
            .get("role")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "missing required string argument `role`".to_string())?;
        let task = args
            .get("task")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "missing required string argument `task`".to_string())?;

        let outcome = self.orchestrator.run_task(role, task).await;
        if outcome.success {
            Ok(serde_json::json!({
                "subagent_id": outcome.subagent_id,
                "role": outcome.role,
                "summary": outcome.final_text,
                "usage": outcome.usage,
                "estimated_cost_usd": outcome.estimated_cost_usd,
            }))
        } else {
            let msg = outcome
                .error
                .map(|e| format!("{}: {}", e.code_str(), e.message))
                .unwrap_or_else(|| "subagent execution failed".to_string());
            Err(msg)
        }
    }
}

struct ChildNoopCallbacks;

#[async_trait]
impl HostCallbacks for ChildNoopCallbacks {}

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_core::ProviderKind;
    use hearth_proto::SessionMode;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn test_session_config(addr: std::net::SocketAddr) -> SessionConfig {
        SessionConfig {
            provider: ProviderKind::OpenAiCompatible,
            base_url: format!("http://{addr}/v1"),
            api_key: "sk-local".into(),
            model: "gpt-4o-mini".into(),
            system_prompt: "Parent orchestrator".into(),
            max_turns: 4,
            max_total_tokens: 100_000,
            max_output_tokens: 4_096,
            context_window: 128_000,
            compaction_threshold_percent: 80,
            compaction_keep_recent_turns: 1,
            max_compactions_per_turn: 2,
            mode: SessionMode::Normal,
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
            tools: Vec::new(),
        }
    }

    #[tokio::test]
    async fn orchestrator_delegates_via_tool_runs_parallel_and_enforces_max_depth() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        // Loopback mock server serving 5 requests:
        // 1) parent calls delegate_task(researcher)
        // 2) child researcher returns findings
        // 3) parent synthesizes final answer
        // 4-5) two parallel subagent tasks
        let server = tokio::spawn(async move {
            for idx in 0..5 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_text = String::from_utf8_lossy(&buf[..n]);

                let body = if idx == 0 {
                    concat!(
                        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c_del\",\"type\":\"function\",\"function\":{\"name\":\"delegate_task\",\"arguments\":\"{\\\"role\\\":\\\"researcher\\\",\\\"task\\\":\\\"check latency\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                        "data: [DONE]\n\n"
                    )
                    .to_string()
                } else if req_text.contains("Specialized researcher") {
                    concat!(
                        "data: {\"choices\":[{\"delta\":{\"content\":\"latency is 12ms\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":20,\"completion_tokens\":5,\"total_tokens\":25}}\n\n",
                        "data: [DONE]\n\n"
                    )
                    .to_string()
                } else if req_text.contains("latency is 12ms") {
                    concat!(
                        "data: {\"choices\":[{\"delta\":{\"content\":\"Final: 12ms\"},\"finish_reason\":\"stop\"}]}\n\n",
                        "data: [DONE]\n\n"
                    )
                    .to_string()
                } else {
                    concat!(
                        "data: {\"choices\":[{\"delta\":{\"content\":\"parallel ok\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":4,\"total_tokens\":14}}\n\n",
                        "data: [DONE]\n\n"
                    )
                    .to_string()
                };

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let events = Arc::new(Mutex::new(Vec::<SessionEvent>::new()));
        let events_clone = events.clone();

        let base_cfg = test_session_config(addr);
        let driver = Arc::new(RuntimeDriver::new());
        let child_tools = Arc::new(ToolRouter::new());

        let mut orch = SubagentOrchestrator::new(base_cfg.clone(), child_tools, driver.clone())
            .with_limits(2, 2)
            .with_event_sink(Arc::new(move |ev| {
                events_clone.lock().unwrap().push(ev);
            }));
        orch.register_role(SubagentSpec {
            role: "researcher".into(),
            system_prompt: "Specialized researcher".into(),
            provider: None,
            base_url: None,
            api_key: None,
            model: None,
            allowed_tools: None,
            max_turns: Some(2),
            max_cost_usd: None,
            mode: Some(SessionMode::Plan),
        });
        let orch = Arc::new(orch);

        // 1) Parent session delegates to researcher via `delegate_task`.
        let mut parent_router = ToolRouter::new();
        parent_router.register_local(orch.clone().into_delegate_tool());
        let mut parent_cfg = base_cfg.clone();
        parent_cfg.tools = parent_router.tool_specs();
        let mut parent_session = AgentSession::new(parent_cfg);
        let (final_text, _) = driver
            .run_turn(
                &mut parent_session,
                "delegate latency check",
                &parent_router,
                &ChildNoopCallbacks,
            )
            .await
            .unwrap();
        assert_eq!(final_text, "Final: 12ms");

        // 2) Parallel fan-out/fan-in execution.
        let outcomes = orch
            .run_parallel(vec![
                SubagentTask {
                    role: "worker_a".into(),
                    task: "part A".into(),
                },
                SubagentTask {
                    role: "worker_b".into(),
                    task: "part B".into(),
                },
            ])
            .await;
        server.await.unwrap();
        assert_eq!(outcomes.len(), 2);
        assert!(outcomes.iter().all(|o| o.success && o.final_text == "parallel ok"));
        assert!(events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, SessionEvent::SubagentCompleted { role, success: true, .. } if role == "researcher")));

        // 3) Depth cap fails closed without issuing HTTP.
        let deep_orch = SubagentOrchestrator::new(base_cfg, Arc::new(ToolRouter::new()), driver)
            .with_limits(2, 2)
            .with_depth(2);
        let blocked = deep_orch.run_task("researcher", "should block").await;
        assert!(!blocked.success);
        assert_eq!(
            blocked.error.as_ref().map(|e| e.code),
            Some(ErrorCode::InvalidState)
        );
    }
}

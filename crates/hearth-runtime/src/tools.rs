//! Unified tool router combining in-process Rust tools and external stdio/HTTP MCP servers,
//! with per-tool timeout, retry policies, and dynamic hot-add/hot-remove.

use crate::mcp::{McpHttpClient, McpStdioClient};
use async_trait::async_trait;
use hearth_proto::{RiskLevel, ToolCallRequest, ToolSpec};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

/// One in-process native Rust tool executed directly inside the host process.
#[async_trait]
pub trait RuntimeTool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    async fn execute(&self, args: serde_json::Value) -> Result<serde_json::Value, String>;
}

/// Execution timeout and retry policy applied by [`ToolRouter`] per tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolExecutionPolicy {
    /// Maximum wall-clock duration allowed for a single attempt before failing with a timeout error.
    pub timeout: Duration,
    /// Number of retry attempts after an error or timeout (`0` disables retries).
    pub max_retries: u32,
    /// Delay between consecutive retry attempts.
    pub retry_backoff: Duration,
}

impl Default for ToolExecutionPolicy {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(30),
            max_retries: 0,
            retry_backoff: Duration::from_millis(100),
        }
    }
}

enum McpBackend {
    Stdio(Arc<McpStdioClient>),
    Http(Arc<McpHttpClient>),
}

impl McpBackend {
    fn server_name(&self) -> &str {
        match self {
            Self::Stdio(c) => c.server_name(),
            Self::Http(c) => c.server_name(),
        }
    }

    async fn call_tool(
        &self,
        name: &str,
        arguments: serde_json::Value,
    ) -> Result<(serde_json::Value, bool), String> {
        match self {
            Self::Stdio(c) => c.call_tool(name, arguments).await,
            Self::Http(c) => c.call_tool(name, arguments).await,
        }
    }
}

/// Dispatches `NextAction::RunTools` across local tools and connected stdio/HTTP MCP servers.
#[derive(Default)]
pub struct ToolRouter {
    local: BTreeMap<String, Arc<dyn RuntimeTool>>,
    mcp_routes: BTreeMap<String, (McpBackend, ToolSpec)>,
    default_policy: ToolExecutionPolicy,
    tool_policies: BTreeMap<String, ToolExecutionPolicy>,
}

impl ToolRouter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the default timeout/retry policy for tools without a per-tool override.
    pub fn set_default_policy(&mut self, policy: ToolExecutionPolicy) {
        self.default_policy = policy;
    }

    /// Set a timeout/retry policy override for a specific tool name.
    pub fn set_tool_policy(&mut self, name: impl Into<String>, policy: ToolExecutionPolicy) {
        self.tool_policies.insert(name.into(), policy);
    }

    /// Register (or hot-replace) an in-process Rust tool.
    pub fn register_local(&mut self, tool: Arc<dyn RuntimeTool>) {
        let name = tool.spec().name;
        self.local.insert(name, tool);
    }

    /// Hot-remove a local tool by name. Returns `true` if a tool was removed.
    pub fn unregister_local(&mut self, name: &str) -> bool {
        self.local.remove(name).is_some()
    }

    /// Register the built-in `memory_search`, `memory_save`, and `memory_delete` tools
    /// backed by a shared [`crate::memory::MemoryStore`].
    pub fn register_memory_tools(
        &mut self,
        store: Arc<crate::memory::MemoryStore>,
        default_namespace: Option<String>,
    ) {
        self.register_local(Arc::new(crate::memory::MemorySearchTool::new(
            store.clone(),
            default_namespace.clone(),
        )));
        self.register_local(Arc::new(crate::memory::MemorySaveTool::new(
            store.clone(),
            default_namespace,
        )));
        self.register_local(Arc::new(crate::memory::MemoryDeleteTool::new(store)));
    }

    /// Discover and register all tools from a connected stdio `McpStdioClient`.
    pub async fn register_mcp_client(
        &mut self,
        client: Arc<McpStdioClient>,
        default_risk: RiskLevel,
    ) -> Result<usize, String> {
        let specs = client.list_tool_specs(default_risk).await?;
        let count = specs.len();
        for spec in specs {
            self.mcp_routes
                .insert(spec.name.clone(), (McpBackend::Stdio(client.clone()), spec));
        }
        Ok(count)
    }

    /// Discover and register all tools from a connected Streamable HTTP `McpHttpClient`.
    pub async fn register_mcp_http_client(
        &mut self,
        client: Arc<McpHttpClient>,
        default_risk: RiskLevel,
    ) -> Result<usize, String> {
        let specs = client.list_tool_specs(default_risk).await?;
        let count = specs.len();
        for spec in specs {
            self.mcp_routes
                .insert(spec.name.clone(), (McpBackend::Http(client.clone()), spec));
        }
        Ok(count)
    }

    /// Hot-remove all MCP tool routes belonging to a specific `server_name`.
    pub fn unregister_mcp_server(&mut self, server_name: &str) -> usize {
        let before = self.mcp_routes.len();
        self.mcp_routes
            .retain(|_, (backend, _)| backend.server_name() != server_name);
        before - self.mcp_routes.len()
    }

    /// Remove all MCP tool routes, releasing MCP client handles so they can shut down cleanly.
    pub fn clear_mcp(&mut self) {
        self.mcp_routes.clear();
    }

    /// All registered tool specs (local tools take precedence over MCP tools on collision).
    pub fn tool_specs(&self) -> Vec<ToolSpec> {
        let mut specs = Vec::new();
        for tool in self.local.values() {
            specs.push(tool.spec());
        }
        for (name, (_, spec)) in &self.mcp_routes {
            if !self.local.contains_key(name) {
                specs.push(spec.clone());
            }
        }
        specs
    }

    /// Execute one approved tool call with configured timeout & retry policy; returns `(output_json, is_error)`.
    pub async fn execute(&self, call: &ToolCallRequest) -> (String, bool) {
        let policy = self
            .tool_policies
            .get(&call.name)
            .copied()
            .unwrap_or(self.default_policy);

        for attempt in 0..=policy.max_retries {
            let (output, is_error) = self.execute_once_with_timeout(call, policy.timeout).await;
            if !is_error || attempt == policy.max_retries {
                return (output, is_error);
            }
            if !policy.retry_backoff.is_zero() {
                tokio::time::sleep(policy.retry_backoff).await;
            }
        }
        unreachable!("retry loop always returns on final attempt")
    }

    async fn execute_once_with_timeout(
        &self,
        call: &ToolCallRequest,
        timeout: Duration,
    ) -> (String, bool) {
        if let Some(tool) = self.local.get(&call.name) {
            let res = tokio::time::timeout(timeout, tool.execute(call.arguments.clone())).await;
            return match res {
                Ok(Ok(val)) => (
                    serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string()),
                    false,
                ),
                Ok(Err(msg)) => (serde_json::json!({ "error": msg }).to_string(), true),
                Err(_) => (
                    serde_json::json!({
                        "error": format!("tool `{}` timed out after {:?}", call.name, timeout)
                    })
                    .to_string(),
                    true,
                ),
            };
        }

        if let Some((backend, _)) = self.mcp_routes.get(&call.name) {
            let res = tokio::time::timeout(
                timeout,
                backend.call_tool(&call.name, call.arguments.clone()),
            )
            .await;
            return match res {
                Ok(Ok((val, is_error))) => (
                    serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string()),
                    is_error,
                ),
                Ok(Err(msg)) => (serde_json::json!({ "error": msg }).to_string(), true),
                Err(_) => (
                    serde_json::json!({
                        "error": format!("MCP tool `{}` timed out after {:?}", call.name, timeout)
                    })
                    .to_string(),
                    true,
                ),
            };
        }

        (
            serde_json::json!({ "error": format!("tool `{}` not found in router", call.name) })
                .to_string(),
            true,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct FlakyTool {
        attempts: Arc<AtomicU32>,
    }

    #[async_trait]
    impl RuntimeTool for FlakyTool {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "flaky_read".into(),
                description: "Succeeds on 2nd attempt".into(),
                input_schema: serde_json::json!({"type": "object"}),
                risk: RiskLevel::ReadOnly,
            }
        }
        async fn execute(&self, _args: serde_json::Value) -> Result<serde_json::Value, String> {
            let n = self.attempts.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                Err("transient error".into())
            } else {
                Ok(serde_json::json!({ "attempt": n + 1 }))
            }
        }
    }

    struct SlowTool;
    #[async_trait]
    impl RuntimeTool for SlowTool {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "slow_op".into(),
                description: "Sleeps".into(),
                input_schema: serde_json::json!({"type": "object"}),
                risk: RiskLevel::ReadOnly,
            }
        }
        async fn execute(&self, _args: serde_json::Value) -> Result<serde_json::Value, String> {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(serde_json::json!({"ok": true}))
        }
    }

    #[tokio::test]
    async fn tool_router_enforces_per_tool_retry_timeout_and_hot_unregister() {
        let mut router = ToolRouter::new();
        let attempts = Arc::new(AtomicU32::new(0));
        router.register_local(Arc::new(FlakyTool {
            attempts: attempts.clone(),
        }));
        router.register_local(Arc::new(SlowTool));

        router.set_tool_policy(
            "flaky_read",
            ToolExecutionPolicy {
                timeout: Duration::from_secs(2),
                max_retries: 2,
                retry_backoff: Duration::from_millis(5),
            },
        );
        router.set_tool_policy(
            "slow_op",
            ToolExecutionPolicy {
                timeout: Duration::from_millis(40),
                max_retries: 0,
                retry_backoff: Duration::ZERO,
            },
        );

        let (out, is_err) = router
            .execute(&ToolCallRequest {
                call_id: "c1".into(),
                name: "flaky_read".into(),
                arguments: serde_json::json!({}),
                risk: RiskLevel::ReadOnly,
            })
            .await;
        assert!(!is_err, "{out}");
        assert_eq!(attempts.load(Ordering::SeqCst), 2);

        let (out_to, is_err_to) = router
            .execute(&ToolCallRequest {
                call_id: "c2".into(),
                name: "slow_op".into(),
                arguments: serde_json::json!({}),
                risk: RiskLevel::ReadOnly,
            })
            .await;
        assert!(is_err_to);
        assert!(out_to.contains("timed out"), "{out_to}");

        assert!(router.unregister_local("slow_op"));
        assert!(!router.tool_specs().iter().any(|t| t.name == "slow_op"));
    }
}

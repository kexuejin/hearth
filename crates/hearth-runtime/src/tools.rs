//! Unified tool router combining in-process Rust tools and external `rmcp` servers.

use crate::mcp::McpStdioClient;
use async_trait::async_trait;
use hearth_proto::{RiskLevel, ToolCallRequest, ToolSpec};
use std::collections::BTreeMap;
use std::sync::Arc;

/// One in-process native Rust tool executed directly inside the host process.
#[async_trait]
pub trait RuntimeTool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    async fn execute(&self, args: serde_json::Value) -> Result<serde_json::Value, String>;
}

/// Dispatches `NextAction::RunTools` across local tools and connected MCP clients.
#[derive(Default)]
pub struct ToolRouter {
    local: BTreeMap<String, Arc<dyn RuntimeTool>>,
    mcp_routes: BTreeMap<String, (Arc<McpStdioClient>, ToolSpec)>,
}

impl ToolRouter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register an in-process Rust tool.
    pub fn register_local(&mut self, tool: Arc<dyn RuntimeTool>) {
        let name = tool.spec().name;
        self.local.insert(name, tool);
    }

    /// Discover and register all tools from a connected `McpStdioClient`.
    pub async fn register_mcp_client(
        &mut self,
        client: Arc<McpStdioClient>,
        default_risk: RiskLevel,
    ) -> Result<usize, String> {
        let specs = client.list_tool_specs(default_risk).await?;
        let count = specs.len();
        for spec in specs {
            self.mcp_routes
                .insert(spec.name.clone(), (client.clone(), spec));
        }
        Ok(count)
    }

    /// Remove all MCP tool routes, releasing `Arc<McpStdioClient>` handles so they can shut down cleanly.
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

    /// Execute one approved tool call; returns `(output_json, is_error)`.
    pub async fn execute(&self, call: &ToolCallRequest) -> (String, bool) {
        if let Some(tool) = self.local.get(&call.name) {
            return match tool.execute(call.arguments.clone()).await {
                Ok(val) => (
                    serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string()),
                    false,
                ),
                Err(msg) => (
                    serde_json::json!({ "error": msg }).to_string(),
                    true,
                ),
            };
        }

        if let Some((client, _)) = self.mcp_routes.get(&call.name) {
            return match client.call_tool(&call.name, call.arguments.clone()).await {
                Ok((val, is_error)) => (
                    serde_json::to_string(&val).unwrap_or_else(|_| "{}".to_string()),
                    is_error,
                ),
                Err(msg) => (
                    serde_json::json!({ "error": msg }).to_string(),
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

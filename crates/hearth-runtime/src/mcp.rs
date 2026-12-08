//! Official `rmcp` v3 stdio MCP client bridge for `hearth-runtime`.

use hearth_proto::{RiskLevel, ToolSpec};
use rmcp::{
    model::CallToolRequestParams,
    service::{RoleClient, RunningService},
    transport::TokioChildProcess,
    ServiceExt,
};
use std::sync::Arc;
use tokio::process::Command;

/// Connected stdio MCP server backed by `rmcp`.
pub struct McpStdioClient {
    server_name: String,
    service: Arc<RunningService<RoleClient, ()>>,
}

impl McpStdioClient {
    /// Spawn a local MCP server binary over stdio and complete the MCP handshake.
    pub async fn spawn(
        server_name: impl Into<String>,
        program: &str,
        args: &[String],
    ) -> Result<Self, String> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        let transport =
            TokioChildProcess::new(cmd).map_err(|e| format!("failed to spawn MCP process: {e}"))?;
        let service = ()
            .serve(transport)
            .await
            .map_err(|e| format!("MCP handshake failed: {e}"))?;
        Ok(Self {
            server_name: server_name.into(),
            service: Arc::new(service),
        })
    }

    pub fn server_name(&self) -> &str {
        &self.server_name
    }

    /// List all tools from the MCP server and map them to Hearth `ToolSpec`.
    pub async fn list_tool_specs(&self, default_risk: RiskLevel) -> Result<Vec<ToolSpec>, String> {
        let tools = self
            .service
            .list_all_tools()
            .await
            .map_err(|e| format!("MCP list_all_tools failed: {e}"))?;

        let specs = tools
            .into_iter()
            .map(|t| {
                let schema = serde_json::Value::Object(t.input_schema.as_ref().clone());
                ToolSpec {
                    name: t.name.into_owned(),
                    description: t.description.map(|d| d.into_owned()).unwrap_or_default(),
                    input_schema: schema,
                    risk: default_risk,
                }
            })
            .collect();
        Ok(specs)
    }

    /// Invoke one tool on the MCP server and return `(output_json, is_error)`.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: serde_json::Value,
    ) -> Result<(serde_json::Value, bool), String> {
        let mut params = CallToolRequestParams::new(name.to_string());
        if let serde_json::Value::Object(map) = arguments {
            params = params.with_arguments(map);
        }
        let result = self
            .service
            .call_tool(params)
            .await
            .map_err(|e| format!("MCP call_tool `{name}` failed: {e}"))?;
        let is_error = result.is_error.unwrap_or(false);
        let value = serde_json::to_value(&result)
            .map_err(|e| format!("serialize MCP CallToolResult failed: {e}"))?;
        Ok((value, is_error))
    }

    /// Gracefully shut down the underlying MCP child process.
    pub async fn shutdown(self) {
        if let Ok(service) = Arc::try_unwrap(self.service) {
            let _ = service.cancel().await;
        }
    }
}

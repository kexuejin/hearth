//! Official `rmcp` v3 stdio MCP client + Streamable HTTP/SSE remote MCP client for `hearth-runtime`.

use hearth_proto::{RiskLevel, ToolSpec};
use rmcp::{
    model::CallToolRequestParams,
    service::{RoleClient, RunningService},
    transport::TokioChildProcess,
    ServiceExt,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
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

/// Remote MCP client implementing Streamable HTTP (JSON-RPC 2.0 over HTTP POST supporting both
/// `application/json` and `text/event-stream` SSE responses, with `Mcp-Session-Id` tracking).
pub struct McpHttpClient {
    server_name: String,
    endpoint_url: String,
    headers: Vec<(String, String)>,
    http: reqwest::Client,
    session_id: RwLock<Option<String>>,
    next_id: AtomicU64,
}

impl McpHttpClient {
    /// Connect to a remote Streamable HTTP MCP server, performing `initialize` and
    /// `notifications/initialized`.
    pub async fn connect(
        server_name: impl Into<String>,
        endpoint_url: impl Into<String>,
        headers: Vec<(String, String)>,
    ) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("failed to build HTTP client: {e}"))?;
        let client = Self {
            server_name: server_name.into(),
            endpoint_url: endpoint_url.into(),
            headers,
            http,
            session_id: RwLock::new(None),
            next_id: AtomicU64::new(1),
        };
        let init_params = serde_json::json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {
                "name": "hearth-runtime",
                "version": env!("CARGO_PKG_VERSION")
            }
        });
        let _ = client.rpc_call("initialize", Some(init_params)).await?;
        let _ = client.send_notification("notifications/initialized").await;
        Ok(client)
    }

    pub fn server_name(&self) -> &str {
        &self.server_name
    }

    pub fn session_id(&self) -> Option<String> {
        self.session_id.read().ok().and_then(|g| g.clone())
    }

    /// List all tools exposed by the remote MCP server (`tools/list`).
    pub async fn list_tool_specs(&self, default_risk: RiskLevel) -> Result<Vec<ToolSpec>, String> {
        let result = self.rpc_call("tools/list", Some(serde_json::json!({}))).await?;
        let tools = result
            .get("tools")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "MCP tools/list response missing `tools` array".to_string())?;
        let mut specs = Vec::with_capacity(tools.len());
        for t in tools {
            let Some(name) = t.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let description = t
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let input_schema = t
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({ "type": "object" }));
            specs.push(ToolSpec {
                name: name.to_string(),
                description,
                input_schema,
                risk: default_risk,
            });
        }
        Ok(specs)
    }

    /// Invoke a tool on the remote MCP server (`tools/call`) and return `(output_json, is_error)`.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: serde_json::Value,
    ) -> Result<(serde_json::Value, bool), String> {
        let params = serde_json::json!({
            "name": name,
            "arguments": arguments
        });
        let result = self.rpc_call("tools/call", Some(params)).await?;
        let is_error = result
            .get("isError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Ok((result, is_error))
    }

    async fn send_notification(&self, method: &str) -> Result<(), String> {
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method
        });
        let req = self.build_post(body);
        let resp = req
            .send()
            .await
            .map_err(|e| format!("MCP HTTP notification `{method}` failed: {e}"))?;
        self.capture_session_id(resp.headers());
        Ok(())
    }

    async fn rpc_call(
        &self,
        method: &str,
        params: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let mut payload = serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method
        });
        if let Some(p) = params {
            payload["params"] = p;
        }
        let resp = self
            .build_post(payload)
            .send()
            .await
            .map_err(|e| format!("MCP HTTP `{method}` failed: {e}"))?;
        let status = resp.status();
        self.capture_session_id(resp.headers());
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("MCP HTTP read body failed: {e}"))?;
        if !status.is_success() {
            return Err(format!("MCP HTTP `{method}` returned {status}: {text}"));
        }

        let rpc_msg: serde_json::Value = if content_type.contains("text/event-stream") {
            extract_jsonrpc_from_sse(&text, id)?
        } else {
            serde_json::from_str(&text)
                .map_err(|e| format!("MCP HTTP invalid JSON for `{method}`: {e}"))?
        };

        if let Some(err) = rpc_msg.get("error") {
            return Err(format!("MCP JSON-RPC error on `{method}`: {err}"));
        }
        rpc_msg
            .get("result")
            .cloned()
            .ok_or_else(|| format!("MCP JSON-RPC response for `{method}` missing `result`"))
    }

    fn build_post(&self, payload: serde_json::Value) -> reqwest::RequestBuilder {
        let mut req = self
            .http
            .post(&self.endpoint_url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");
        if let Some(sid) = self.session_id() {
            req = req.header("Mcp-Session-Id", sid);
        }
        for (k, v) in &self.headers {
            req = req.header(k, v);
        }
        req.body(payload.to_string())
    }

    fn capture_session_id(&self, headers: &reqwest::header::HeaderMap) {
        if let Some(sid) = headers
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            if let Ok(mut guard) = self.session_id.write() {
                *guard = Some(sid);
            }
        }
    }
}

fn extract_jsonrpc_from_sse(raw: &str, expected_id: u64) -> Result<serde_json::Value, String> {
    let mut last_valid = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = data.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(payload) {
            if val.get("id").and_then(|v| v.as_u64()) == Some(expected_id) {
                return Ok(val);
            }
            if val.get("result").is_some() || val.get("error").is_some() {
                last_valid = Some(val);
            }
        }
    }
    last_valid.ok_or_else(|| "MCP SSE response contained no JSON-RPC payload".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn mcp_http_client_handshakes_lists_tools_and_calls_over_sse() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let mut saw_session_header = false;
            for step in 0..4 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_text = String::from_utf8_lossy(&buf[..n]);
                if step >= 2 && req_text.to_ascii_lowercase().contains("mcp-session-id: ses_42") {
                    saw_session_header = true;
                }
                let resp = match step {
                    0 => {
                        let body = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","capabilities":{}}}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: ses_42\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    }
                    1 => "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
                    2 => {
                        let body = r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"remote_ping","description":"Ping remote MCP","inputSchema":{"type":"object"}}]}}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    }
                    _ => {
                        let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"pong\"}],\"isError\":false}}\n\n";
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    }
                };
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            saw_session_header
        });

        let client = McpHttpClient::connect(
            "remote_demo",
            format!("http://{addr}/mcp"),
            vec![("Authorization".into(), "Bearer tok".into())],
        )
        .await
        .unwrap();
        assert_eq!(client.session_id().as_deref(), Some("ses_42"));

        let specs = client.list_tool_specs(RiskLevel::ReadOnly).await.unwrap();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].name, "remote_ping");

        let (res, is_error) = client
            .call_tool("remote_ping", serde_json::json!({}))
            .await
            .unwrap();
        assert!(!is_error);
        assert_eq!(res["content"][0]["text"], "pong");
        assert!(server.await.unwrap(), "client must propagate Mcp-Session-Id");
    }
}

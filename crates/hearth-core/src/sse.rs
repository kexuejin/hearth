//! Pure Sans-IO request builders and incremental SSE decoders for
//! OpenAI-compatible Chat Completions and Anthropic Messages APIs.

use hearth_proto::{
    ContentBlock, ErrorCode, ErrorInfo, HttpRequestSpec, ReasoningEffort, ResponseFormat,
    TokenUsage, ToolSpec, UserPart,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Optional per-request sampling, reasoning budget, structured output, and prompt caching controls.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RequestOptions {
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub reasoning_effort: Option<ReasoningEffort>,
    pub thinking_budget_tokens: Option<u32>,
    pub response_format: Option<ResponseFormat>,
    pub enable_prompt_caching: bool,
}

fn effort_to_budget_tokens(effort: ReasoningEffort) -> u32 {
    match effort {
        ReasoningEffort::Low => 1_024,
        ReasoningEffort::Medium => 4_096,
        ReasoningEffort::High => 16_384,
    }
}

/// Wire protocol family selected by `SessionConfig::provider`.
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    #[default]
    OpenAiCompatible,
    AnthropicMessages,
    GeminiNative,
}

/// Normalized conversation message projected into provider HTTP payloads.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WireMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Optional multimodal user parts (`text` / `image_base64`); when present, overrides plain `content` on the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<UserPart>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<WireToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Whether a `role == "tool"` result represents an error (projected to Anthropic `tool_result.is_error`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
}

/// OpenAI Chat Completions tool call shape (also used as canonical internal wire shape).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WireToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub function: WireToolFunction,
    /// Optional provider-specific opaque signature (e.g. Gemini 2.5/3 `thoughtSignature`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WireToolFunction {
    pub name: String,
    pub arguments: String,
}

/// Build an OpenAI-compatible streaming Chat Completions request with default options.
pub fn build_openai_chat_request(
    req_id: String,
    base_url: &str,
    api_key: &str,
    model: &str,
    messages: &[WireMessage],
    tools: &[ToolSpec],
) -> HttpRequestSpec {
    build_openai_chat_request_with_options(
        req_id,
        base_url,
        api_key,
        model,
        messages,
        tools,
        &RequestOptions::default(),
    )
}

/// Build an OpenAI-compatible streaming Chat Completions request with sampling, reasoning, and schema options.
pub fn build_openai_chat_request_with_options(
    req_id: String,
    base_url: &str,
    api_key: &str,
    model: &str,
    messages: &[WireMessage],
    tools: &[ToolSpec],
    options: &RequestOptions,
) -> HttpRequestSpec {
    let trimmed = base_url.trim_end_matches('/');
    let url = if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/chat/completions")
    };
    let mut headers = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Accept".to_string(), "text/event-stream".to_string()),
    ];
    if !api_key.is_empty() {
        headers.push(("Authorization".to_string(), format!("Bearer {api_key}")));
    }

    let openai_messages: Vec<serde_json::Value> = messages
        .iter()
        .map(|msg| {
            if msg.role == "user" {
                if let Some(parts) = &msg.parts {
                    if !parts.is_empty() {
                        let content_blocks: Vec<serde_json::Value> = parts
                            .iter()
                            .map(|p| match p {
                                UserPart::Text { text } => serde_json::json!({
                                    "type": "text",
                                    "text": text,
                                }),
                                UserPart::ImageBase64 { media_type, data } => serde_json::json!({
                                    "type": "image_url",
                                    "image_url": {
                                        "url": format!("data:{media_type};base64,{data}"),
                                    }
                                }),
                            })
                            .collect();
                        return serde_json::json!({
                            "role": "user",
                            "content": content_blocks,
                        });
                    }
                }
            }
            let mut obj = serde_json::Map::new();
            obj.insert("role".into(), serde_json::Value::String(msg.role.clone()));
            if let Some(c) = &msg.content {
                obj.insert("content".into(), serde_json::Value::String(c.clone()));
            }
            if let Some(tcs) = &msg.tool_calls {
                if let Ok(v) = serde_json::to_value(tcs) {
                    obj.insert("tool_calls".into(), v);
                }
            }
            if let Some(id) = &msg.tool_call_id {
                obj.insert("tool_call_id".into(), serde_json::Value::String(id.clone()));
            }
            serde_json::Value::Object(obj)
        })
        .collect();

    let mut payload = serde_json::json!({
        "model": model,
        "messages": openai_messages,
        "stream": true,
        "stream_options": { "include_usage": true },
    });

    if let Some(temp) = options.temperature {
        payload["temperature"] = serde_json::json!(temp);
    }
    if let Some(top_p) = options.top_p {
        payload["top_p"] = serde_json::json!(top_p);
    }
    if let Some(effort) = options.reasoning_effort {
        let s = match effort {
            ReasoningEffort::Low => "low",
            ReasoningEffort::Medium => "medium",
            ReasoningEffort::High => "high",
        };
        payload["reasoning_effort"] = serde_json::Value::String(s.to_string());
    }
    if let Some(fmt) = &options.response_format {
        match fmt {
            ResponseFormat::Text => {}
            ResponseFormat::JsonObject => {
                payload["response_format"] = serde_json::json!({ "type": "json_object" });
            }
            ResponseFormat::JsonSchema {
                name,
                schema,
                strict,
            } => {
                payload["response_format"] = serde_json::json!({
                    "type": "json_schema",
                    "json_schema": {
                        "name": name,
                        "schema": schema,
                        "strict": strict,
                    }
                });
            }
        }
    }

    if !tools.is_empty() {
        let tool_defs: Vec<serde_json::Value> = tools
            .iter()
            .map(|t| {
                serde_json::json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.input_schema,
                    }
                })
            })
            .collect();
        payload["tools"] = serde_json::Value::Array(tool_defs);
    }

    HttpRequestSpec {
        req_id,
        method: "POST".to_string(),
        url,
        headers,
        body: serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string()),
    }
}

/// Build an Anthropic Messages API streaming request (`POST /v1/messages`) with default options.
pub fn build_anthropic_messages_request(
    req_id: String,
    base_url: &str,
    api_key: &str,
    model: &str,
    max_tokens: u32,
    messages: &[WireMessage],
    tools: &[ToolSpec],
) -> HttpRequestSpec {
    build_anthropic_messages_request_with_options(
        req_id,
        base_url,
        api_key,
        model,
        max_tokens,
        messages,
        tools,
        &RequestOptions::default(),
    )
}

/// Build an Anthropic Messages API streaming request (`POST /v1/messages`) with
/// prompt caching breakpoints, thinking budget, sampling, and structured output options.
#[allow(clippy::too_many_arguments)]
pub fn build_anthropic_messages_request_with_options(
    req_id: String,
    base_url: &str,
    api_key: &str,
    model: &str,
    max_tokens: u32,
    messages: &[WireMessage],
    tools: &[ToolSpec],
    options: &RequestOptions,
) -> HttpRequestSpec {
    let trimmed = base_url.trim_end_matches('/');
    let url = if trimmed.ends_with("/messages") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/messages")
    };

    let mut headers = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Accept".to_string(), "text/event-stream".to_string()),
        ("anthropic-version".to_string(), "2023-06-01".to_string()),
    ];
    if !api_key.is_empty() {
        headers.push(("x-api-key".to_string(), api_key.to_string()));
    }

    let mut system_parts: Vec<String> = Vec::new();
    let mut anthropic_messages: Vec<serde_json::Value> = Vec::new();
    let mut pending_tool_results: Vec<serde_json::Value> = Vec::new();

    let push_user_blocks = |blocks: Vec<serde_json::Value>, out: &mut Vec<serde_json::Value>| {
        if blocks.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut() {
            if last.get("role").and_then(|r| r.as_str()) == Some("user") {
                match last.get_mut("content") {
                    Some(serde_json::Value::Array(arr)) => {
                        arr.extend(blocks);
                        return;
                    }
                    Some(serde_json::Value::String(prev)) => {
                        let mut merged = Vec::with_capacity(blocks.len() + 1);
                        if !prev.is_empty() {
                            merged.push(serde_json::json!({ "type": "text", "text": prev.clone() }));
                        }
                        merged.extend(blocks);
                        last["content"] = serde_json::Value::Array(merged);
                        return;
                    }
                    _ => {}
                }
            }
        }
        out.push(serde_json::json!({
            "role": "user",
            "content": blocks,
        }));
    };

    let flush_tool_results =
        |pending: &mut Vec<serde_json::Value>, out: &mut Vec<serde_json::Value>| {
            if !pending.is_empty() {
                let blocks = std::mem::take(pending);
                push_user_blocks(blocks, out);
            }
        };

    for msg in messages {
        match msg.role.as_str() {
            "system" => {
                if let Some(c) = &msg.content {
                    if !c.is_empty() {
                        system_parts.push(c.clone());
                    }
                }
            }
            "tool" => {
                let mut tr = serde_json::json!({
                    "type": "tool_result",
                    "tool_use_id": msg.tool_call_id.clone().unwrap_or_default(),
                    "content": msg.content.clone().unwrap_or_default(),
                });
                if msg.is_error == Some(true) {
                    tr["is_error"] = serde_json::Value::Bool(true);
                }
                pending_tool_results.push(tr);
            }
            "user" => {
                flush_tool_results(&mut pending_tool_results, &mut anthropic_messages);
                let prev_is_user = anthropic_messages
                    .last()
                    .and_then(|m| m.get("role"))
                    .and_then(|r| r.as_str())
                    == Some("user");
                match &msg.parts {
                    Some(parts) if !parts.is_empty() => {
                        let blocks: Vec<serde_json::Value> = parts
                            .iter()
                            .map(|p| match p {
                                UserPart::Text { text } => serde_json::json!({
                                    "type": "text",
                                    "text": text,
                                }),
                                UserPart::ImageBase64 { media_type, data } => serde_json::json!({
                                    "type": "image",
                                    "source": {
                                        "type": "base64",
                                        "media_type": media_type,
                                        "data": data,
                                    }
                                }),
                            })
                            .collect();
                        push_user_blocks(blocks, &mut anthropic_messages);
                    }
                    _ => {
                        let text = msg.content.clone().unwrap_or_default();
                        if prev_is_user {
                            push_user_blocks(
                                vec![serde_json::json!({ "type": "text", "text": text })],
                                &mut anthropic_messages,
                            );
                        } else {
                            anthropic_messages.push(serde_json::json!({
                                "role": "user",
                                "content": text,
                            }));
                        }
                    }
                }
            }
            "assistant" => {
                flush_tool_results(&mut pending_tool_results, &mut anthropic_messages);
                let mut blocks = Vec::new();
                if let Some(text) = &msg.content {
                    if !text.is_empty() {
                        blocks.push(serde_json::json!({
                            "type": "text",
                            "text": text,
                        }));
                    }
                }
                if let Some(tcs) = &msg.tool_calls {
                    for tc in tcs {
                        let input: serde_json::Value =
                            serde_json::from_str(&tc.function.arguments)
                                .unwrap_or_else(|_| serde_json::json!({}));
                        blocks.push(serde_json::json!({
                            "type": "tool_use",
                            "id": tc.id,
                            "name": tc.function.name,
                            "input": input,
                        }));
                    }
                }
                anthropic_messages.push(serde_json::json!({
                    "role": "assistant",
                    "content": blocks,
                }));
            }
            _ => {}
        }
    }
    flush_tool_results(&mut pending_tool_results, &mut anthropic_messages);

    if let Some(fmt) = &options.response_format {
        match fmt {
            ResponseFormat::Text => {}
            ResponseFormat::JsonObject => {
                system_parts.push("Respond with a valid JSON object only.".to_string());
            }
            ResponseFormat::JsonSchema { name, schema, .. } => {
                system_parts.push(format!(
                    "Respond with a valid JSON object conforming to schema `{name}`: {schema}"
                ));
            }
        }
    }

    if options.enable_prompt_caching {
        if let Some(last_msg) = anthropic_messages.last_mut() {
            match last_msg.get_mut("content") {
                Some(serde_json::Value::Array(arr)) => {
                    if let Some(last_block) = arr.last_mut().and_then(|b| b.as_object_mut()) {
                        last_block.insert(
                            "cache_control".into(),
                            serde_json::json!({ "type": "ephemeral" }),
                        );
                    }
                }
                Some(serde_json::Value::String(text)) if !text.is_empty() => {
                    let s = text.clone();
                    last_msg["content"] = serde_json::json!([{
                        "type": "text",
                        "text": s,
                        "cache_control": { "type": "ephemeral" },
                    }]);
                }
                _ => {}
            }
        }
    }

    let thinking_budget = options
        .thinking_budget_tokens
        .or_else(|| options.reasoning_effort.map(effort_to_budget_tokens));
    let effective_max_tokens = match thinking_budget {
        Some(budget) => max_tokens.max(budget.saturating_add(1_024)),
        None => max_tokens.max(1),
    };

    let mut payload = serde_json::json!({
        "model": model,
        "max_tokens": effective_max_tokens,
        "stream": true,
        "messages": anthropic_messages,
    });
    if let Some(budget) = thinking_budget {
        payload["thinking"] = serde_json::json!({
            "type": "enabled",
            "budget_tokens": budget.max(1_024),
        });
    }
    if let Some(temp) = options.temperature {
        payload["temperature"] = serde_json::json!(temp);
    }
    if let Some(top_p) = options.top_p {
        payload["top_p"] = serde_json::json!(top_p);
    }
    if !system_parts.is_empty() {
        let joined = system_parts.join("\n\n");
        if options.enable_prompt_caching {
            payload["system"] = serde_json::json!([{
                "type": "text",
                "text": joined,
                "cache_control": { "type": "ephemeral" },
            }]);
        } else {
            payload["system"] = serde_json::Value::String(joined);
        }
    }
    if !tools.is_empty() {
        let tool_defs: Vec<serde_json::Value> = tools
            .iter()
            .map(|t| {
                serde_json::json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.input_schema,
                })
            })
            .collect();
        payload["tools"] = serde_json::Value::Array(tool_defs);
    }

    HttpRequestSpec {
        req_id,
        method: "POST".to_string(),
        url,
        headers,
        body: serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string()),
    }
}

/// Incremental deltas produced while feeding SSE bytes.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamDelta {
    Text(String),
    Reasoning(String),
    Usage(TokenUsage),
}

/// Finalized assistant turn decoded from an SSE stream.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedTurn {
    pub blocks: Vec<ContentBlock>,
    pub finish_reason: Option<String>,
    pub usage: Option<TokenUsage>,
}

/// Provider-agnostic SSE decoder held by `AgentSession` during an active stream.
/// Build a Google Gemini native streaming request (`POST /models/{model}:streamGenerateContent?alt=sse`)
/// with default options.
pub fn build_gemini_generate_content_request(
    req_id: String,
    base_url: &str,
    api_key: &str,
    model: &str,
    max_tokens: u32,
    messages: &[WireMessage],
    tools: &[ToolSpec],
) -> HttpRequestSpec {
    build_gemini_generate_content_request_with_options(
        req_id,
        base_url,
        api_key,
        model,
        max_tokens,
        messages,
        tools,
        &RequestOptions::default(),
    )
}

/// Build a Google Gemini native streaming request with sampling, thinking budget, and JSON schema options.
#[allow(clippy::too_many_arguments)]
pub fn build_gemini_generate_content_request_with_options(
    req_id: String,
    base_url: &str,
    api_key: &str,
    model: &str,
    max_tokens: u32,
    messages: &[WireMessage],
    tools: &[ToolSpec],
    options: &RequestOptions,
) -> HttpRequestSpec {
    let trimmed = base_url.trim_end_matches('/');
    let model_path = model.strip_prefix("models/").unwrap_or(model);
    let url = format!("{trimmed}/models/{model_path}:streamGenerateContent?alt=sse");

    let mut headers = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Accept".to_string(), "text/event-stream".to_string()),
    ];
    if !api_key.is_empty() {
        headers.push(("x-goog-api-key".to_string(), api_key.to_string()));
    }

    let mut call_id_to_name: BTreeMap<String, String> = BTreeMap::new();
    for msg in messages {
        if let Some(tcs) = &msg.tool_calls {
            for tc in tcs {
                call_id_to_name.insert(tc.id.clone(), tc.function.name.clone());
            }
        }
    }

    let mut system_parts = Vec::new();
    let mut contents: Vec<serde_json::Value> = Vec::new();
    let mut pending_fn_responses: Vec<serde_json::Value> = Vec::new();

    let push_gemini_user_parts =
        |parts: Vec<serde_json::Value>, out: &mut Vec<serde_json::Value>| {
            if parts.is_empty() {
                return;
            }
            if let Some(last) = out.last_mut() {
                if last.get("role").and_then(|r| r.as_str()) == Some("user") {
                    if let Some(arr) = last.get_mut("parts").and_then(|p| p.as_array_mut()) {
                        arr.extend(parts);
                        return;
                    }
                }
            }
            out.push(serde_json::json!({
                "role": "user",
                "parts": parts,
            }));
        };

    let flush_fn_responses =
        |pending: &mut Vec<serde_json::Value>, out: &mut Vec<serde_json::Value>| {
            if !pending.is_empty() {
                let parts = std::mem::take(pending);
                push_gemini_user_parts(parts, out);
            }
        };

    for msg in messages {
        match msg.role.as_str() {
            "system" => {
                if let Some(c) = &msg.content {
                    if !c.is_empty() {
                        system_parts.push(c.as_str());
                    }
                }
            }
            "tool" => {
                let call_id = msg.tool_call_id.clone().unwrap_or_default();
                let fn_name = call_id_to_name
                    .get(&call_id)
                    .cloned()
                    .unwrap_or_else(|| call_id.clone());
                let raw = msg.content.clone().unwrap_or_default();
                let response_val: serde_json::Value = serde_json::from_str(&raw)
                    .unwrap_or_else(|_| serde_json::json!({ "result": raw }));
                let response_obj = match response_val {
                    serde_json::Value::Object(_) => response_val,
                    other => serde_json::json!({ "result": other }),
                };
                pending_fn_responses.push(serde_json::json!({
                    "functionResponse": {
                        "name": fn_name,
                        "response": response_obj,
                    }
                }));
            }
            "user" => {
                flush_fn_responses(&mut pending_fn_responses, &mut contents);
                let parts: Vec<serde_json::Value> = match &msg.parts {
                    Some(up) if !up.is_empty() => up
                        .iter()
                        .map(|p| match p {
                            UserPart::Text { text } => serde_json::json!({ "text": text }),
                            UserPart::ImageBase64 { media_type, data } => serde_json::json!({
                                "inlineData": {
                                    "mimeType": media_type,
                                    "data": data,
                                }
                            }),
                        })
                        .collect(),
                    _ => vec![serde_json::json!({ "text": msg.content.clone().unwrap_or_default() })],
                };
                push_gemini_user_parts(parts, &mut contents);
            }
            "assistant" => {
                flush_fn_responses(&mut pending_fn_responses, &mut contents);
                let mut parts = Vec::new();
                if let Some(text) = &msg.content {
                    if !text.is_empty() {
                        parts.push(serde_json::json!({ "text": text }));
                    }
                }
                if let Some(tcs) = &msg.tool_calls {
                    for tc in tcs {
                        let args: serde_json::Value = serde_json::from_str(&tc.function.arguments)
                            .unwrap_or_else(|_| serde_json::json!({}));
                        let mut fc_part = serde_json::json!({
                            "functionCall": {
                                "name": tc.function.name,
                                "args": args,
                            }
                        });
                        if let Some(sig) = &tc.thought_signature {
                            fc_part["thoughtSignature"] = serde_json::Value::String(sig.clone());
                        }
                        parts.push(fc_part);
                    }
                }
                contents.push(serde_json::json!({
                    "role": "model",
                    "parts": parts,
                }));
            }
            _ => {}
        }
    }
    flush_fn_responses(&mut pending_fn_responses, &mut contents);

    let mut gen_cfg = serde_json::json!({
        "maxOutputTokens": max_tokens.max(1),
    });
    if let Some(temp) = options.temperature {
        gen_cfg["temperature"] = serde_json::json!(temp);
    }
    if let Some(top_p) = options.top_p {
        gen_cfg["topP"] = serde_json::json!(top_p);
    }
    if let Some(budget) = options
        .thinking_budget_tokens
        .or_else(|| options.reasoning_effort.map(effort_to_budget_tokens))
    {
        gen_cfg["thinkingConfig"] = serde_json::json!({
            "thinkingBudget": budget,
        });
    }
    if let Some(fmt) = &options.response_format {
        match fmt {
            ResponseFormat::Text => {}
            ResponseFormat::JsonObject => {
                gen_cfg["responseMimeType"] = serde_json::Value::String("application/json".into());
            }
            ResponseFormat::JsonSchema { schema, .. } => {
                gen_cfg["responseMimeType"] = serde_json::Value::String("application/json".into());
                gen_cfg["responseSchema"] = schema.clone();
            }
        }
    }

    let mut payload = serde_json::json!({
        "contents": contents,
        "generationConfig": gen_cfg,
    });
    if !system_parts.is_empty() {
        payload["systemInstruction"] = serde_json::json!({
            "parts": [{ "text": system_parts.join("\n\n") }],
        });
    }
    if !tools.is_empty() {
        let decls: Vec<serde_json::Value> = tools
            .iter()
            .map(|t| {
                serde_json::json!({
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.input_schema,
                })
            })
            .collect();
        payload["tools"] = serde_json::json!([{ "functionDeclarations": decls }]);
    }

    HttpRequestSpec {
        req_id,
        method: "POST".to_string(),
        url,
        headers,
        body: serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string()),
    }
}

#[derive(Debug)]
pub enum SseDecoder {
    OpenAi(OpenAiSseDecoder),
    Anthropic(AnthropicSseDecoder),
    Gemini(GeminiSseDecoder),
}

impl SseDecoder {
    pub fn for_provider(kind: ProviderKind) -> Self {
        match kind {
            ProviderKind::OpenAiCompatible => Self::OpenAi(OpenAiSseDecoder::default()),
            ProviderKind::AnthropicMessages => Self::Anthropic(AnthropicSseDecoder::default()),
            ProviderKind::GeminiNative => Self::Gemini(GeminiSseDecoder::default()),
        }
    }

    pub fn feed_bytes(&mut self, bytes: &[u8]) -> Result<Vec<StreamDelta>, ErrorInfo> {
        match self {
            Self::OpenAi(d) => d.feed_bytes(bytes),
            Self::Anthropic(d) => d.feed_bytes(bytes),
            Self::Gemini(d) => d.feed_bytes(bytes),
        }
    }

    pub fn finish(self) -> Result<DecodedTurn, ErrorInfo> {
        match self {
            Self::OpenAi(d) => d.finish(),
            Self::Anthropic(d) => d.finish(),
            Self::Gemini(d) => d.finish(),
        }
    }
}

#[derive(Debug, Default)]
struct PartialToolCall {
    id: String,
    name: String,
    arguments_raw: String,
}

/// Zero-IO incremental SSE line buffer + OpenAI Chat Completions delta assembler.
#[derive(Debug, Default)]
pub struct OpenAiSseDecoder {
    buf: Vec<u8>,
    text: String,
    reasoning: String,
    tool_calls: BTreeMap<usize, PartialToolCall>,
    finish_reason: Option<String>,
    usage: Option<TokenUsage>,
    done: bool,
}

impl OpenAiSseDecoder {
    pub fn feed_bytes(&mut self, bytes: &[u8]) -> Result<Vec<StreamDelta>, ErrorInfo> {
        self.buf.extend_from_slice(bytes);
        let mut deltas = Vec::new();

        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let mut line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
            if line_bytes.ends_with(b"\n") {
                line_bytes.pop();
            }
            if line_bytes.ends_with(b"\r") {
                line_bytes.pop();
            }
            let line = String::from_utf8_lossy(&line_bytes);
            self.process_line(&line, &mut deltas)?;
        }

        Ok(deltas)
    }

    pub fn finish(mut self) -> Result<DecodedTurn, ErrorInfo> {
        if !self.buf.is_empty() {
            let leftover = std::mem::take(&mut self.buf);
            let line = String::from_utf8_lossy(&leftover);
            let mut ignored = Vec::new();
            self.process_line(line.trim_end_matches('\r'), &mut ignored)?;
        }

        let mut blocks = Vec::new();
        if !self.reasoning.is_empty() {
            blocks.push(ContentBlock::Reasoning {
                text: self.reasoning,
            });
        }
        if !self.text.is_empty() {
            blocks.push(ContentBlock::Text { text: self.text });
        }
        for (idx, tc) in self.tool_calls {
            let id = if tc.id.is_empty() {
                format!("call_{idx}")
            } else {
                tc.id
            };
            let args: serde_json::Value = if tc.arguments_raw.trim().is_empty() {
                serde_json::json!({})
            } else {
                serde_json::from_str(&tc.arguments_raw).map_err(|e| {
                    ErrorInfo::new(
                        ErrorCode::ProtocolDecodeFailed,
                        format!("invalid JSON args for tool `{}`: {e}", tc.name),
                    )
                })?
            };
            blocks.push(ContentBlock::ToolCall {
                id,
                name: tc.name,
                arguments: args,
                thought_signature: None,
            });
        }

        Ok(DecodedTurn {
            blocks,
            finish_reason: self.finish_reason,
            usage: self.usage,
        })
    }

    fn process_line(&mut self, line: &str, out: &mut Vec<StreamDelta>) -> Result<(), ErrorInfo> {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(':') {
            return Ok(());
        }
        let Some(data) = trimmed.strip_prefix("data:") else {
            return Ok(());
        };
        let payload = data.trim();
        if payload.is_empty() {
            return Ok(());
        }
        if payload == "[DONE]" {
            self.done = true;
            return Ok(());
        }

        let v: serde_json::Value = serde_json::from_str(payload).map_err(|e| {
            ErrorInfo::new(
                ErrorCode::ProtocolDecodeFailed,
                format!("invalid SSE JSON chunk: {e}"),
            )
        })?;

        if let Some(u) = v.get("usage").and_then(|u| u.as_object()) {
            let prompt = u.get("prompt_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let completion = u
                .get("completion_tokens")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let total = u
                .get("total_tokens")
                .and_then(|x| x.as_u64())
                .unwrap_or(prompt + completion);
            let cached = u
                .get("prompt_tokens_details")
                .and_then(|d| d.get("cached_tokens"))
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let usage = TokenUsage {
                prompt_tokens: prompt,
                completion_tokens: completion,
                total_tokens: total,
                cache_read_tokens: cached,
                cache_creation_tokens: 0,
            };
            self.usage = Some(usage);
            out.push(StreamDelta::Usage(usage));
        }

        if let Some(choice) = v
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
        {
            if let Some(reason) = choice.get("finish_reason").and_then(|r| r.as_str()) {
                self.finish_reason = Some(reason.to_string());
            }
            if let Some(delta) = choice.get("delta") {
                if let Some(r) = delta.get("reasoning_content").and_then(|x| x.as_str()) {
                    if !r.is_empty() {
                        self.reasoning.push_str(r);
                        out.push(StreamDelta::Reasoning(r.to_string()));
                    }
                }
                if let Some(c) = delta.get("content").and_then(|x| x.as_str()) {
                    if !c.is_empty() {
                        self.text.push_str(c);
                        out.push(StreamDelta::Text(c.to_string()));
                    }
                }
                if let Some(tcs) = delta.get("tool_calls").and_then(|x| x.as_array()) {
                    for tc in tcs {
                        let idx = tc.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                        let entry = self.tool_calls.entry(idx).or_default();
                        if let Some(id) = tc.get("id").and_then(|x| x.as_str()) {
                            entry.id.push_str(id);
                        }
                        if let Some(func) = tc.get("function") {
                            if let Some(name) = func.get("name").and_then(|x| x.as_str()) {
                                entry.name.push_str(name);
                            }
                            if let Some(args) = func.get("arguments").and_then(|x| x.as_str()) {
                                entry.arguments_raw.push_str(args);
                            }
                        }
                    }
                }
            }
        }

        Ok(())
    }
}

#[derive(Debug)]
enum AnthropicBlock {
    Text(String),
    Thinking(String),
    ToolUse {
        id: String,
        name: String,
        initial_input: Option<serde_json::Value>,
        partial_json: String,
    },
}

/// Zero-IO incremental SSE decoder for Anthropic Messages API
/// (`message_start`, `content_block_start`, `content_block_delta`, `message_delta`, `error`).
#[derive(Debug, Default)]
pub struct AnthropicSseDecoder {
    buf: Vec<u8>,
    blocks: BTreeMap<usize, AnthropicBlock>,
    stop_reason: Option<String>,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_creation_tokens: u64,
    saw_usage: bool,
}

impl AnthropicSseDecoder {
    pub fn feed_bytes(&mut self, bytes: &[u8]) -> Result<Vec<StreamDelta>, ErrorInfo> {
        self.buf.extend_from_slice(bytes);
        let mut deltas = Vec::new();

        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let mut line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
            if line_bytes.ends_with(b"\n") {
                line_bytes.pop();
            }
            if line_bytes.ends_with(b"\r") {
                line_bytes.pop();
            }
            let line = String::from_utf8_lossy(&line_bytes);
            self.process_line(&line, &mut deltas)?;
        }

        Ok(deltas)
    }

    pub fn finish(mut self) -> Result<DecodedTurn, ErrorInfo> {
        if !self.buf.is_empty() {
            let leftover = std::mem::take(&mut self.buf);
            let line = String::from_utf8_lossy(&leftover);
            let mut ignored = Vec::new();
            self.process_line(line.trim_end_matches('\r'), &mut ignored)?;
        }

        let mut content_blocks = Vec::new();
        for (idx, block) in self.blocks {
            match block {
                AnthropicBlock::Thinking(t) if !t.is_empty() => {
                    content_blocks.push(ContentBlock::Reasoning { text: t });
                }
                AnthropicBlock::Text(t) if !t.is_empty() => {
                    content_blocks.push(ContentBlock::Text { text: t });
                }
                AnthropicBlock::ToolUse {
                    id,
                    name,
                    initial_input,
                    partial_json,
                } => {
                    let call_id = if id.is_empty() {
                        format!("toolu_{idx}")
                    } else {
                        id
                    };
                    let arguments = if !partial_json.trim().is_empty() {
                        serde_json::from_str(&partial_json).map_err(|e| {
                            ErrorInfo::new(
                                ErrorCode::ProtocolDecodeFailed,
                                format!("invalid Anthropic tool_use JSON for `{name}`: {e}"),
                            )
                        })?
                    } else {
                        initial_input.unwrap_or_else(|| serde_json::json!({}))
                    };
                    content_blocks.push(ContentBlock::ToolCall {
                        id: call_id,
                        name,
                        arguments,
                        thought_signature: None,
                    });
                }
                _ => {}
            }
        }

        let usage = self.saw_usage.then_some(TokenUsage {
            prompt_tokens: self.input_tokens,
            completion_tokens: self.output_tokens,
            total_tokens: self.input_tokens + self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_creation_tokens: self.cache_creation_tokens,
        });

        Ok(DecodedTurn {
            blocks: content_blocks,
            finish_reason: self.stop_reason,
            usage,
        })
    }

    fn process_line(&mut self, line: &str, out: &mut Vec<StreamDelta>) -> Result<(), ErrorInfo> {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(':') || trimmed.starts_with("event:") {
            return Ok(());
        }
        let Some(data) = trimmed.strip_prefix("data:") else {
            return Ok(());
        };
        let payload = data.trim();
        if payload.is_empty() {
            return Ok(());
        }

        let v: serde_json::Value = serde_json::from_str(payload).map_err(|e| {
            ErrorInfo::new(
                ErrorCode::ProtocolDecodeFailed,
                format!("invalid Anthropic SSE JSON chunk: {e}"),
            )
        })?;

        match v.get("type").and_then(|t| t.as_str()).unwrap_or_default() {
            "message_start" => {
                if let Some(u) = v
                    .get("message")
                    .and_then(|m| m.get("usage"))
                    .and_then(|u| u.as_object())
                {
                    self.input_tokens =
                        u.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                    self.output_tokens =
                        u.get("output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                    self.cache_read_tokens = u
                        .get("cache_read_input_tokens")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0);
                    self.cache_creation_tokens = u
                        .get("cache_creation_input_tokens")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0);
                    self.saw_usage = true;
                }
            }
            "content_block_start" => {
                let idx = v.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                if let Some(cb) = v.get("content_block") {
                    match cb.get("type").and_then(|t| t.as_str()).unwrap_or_default() {
                        "thinking" => {
                            let init = cb
                                .get("thinking")
                                .and_then(|x| x.as_str())
                                .unwrap_or_default()
                                .to_string();
                            if !init.is_empty() {
                                out.push(StreamDelta::Reasoning(init.clone()));
                            }
                            self.blocks.insert(idx, AnthropicBlock::Thinking(init));
                        }
                        "text" => {
                            let init = cb
                                .get("text")
                                .and_then(|x| x.as_str())
                                .unwrap_or_default()
                                .to_string();
                            if !init.is_empty() {
                                out.push(StreamDelta::Text(init.clone()));
                            }
                            self.blocks.insert(idx, AnthropicBlock::Text(init));
                        }
                        "tool_use" => {
                            let id = cb
                                .get("id")
                                .and_then(|x| x.as_str())
                                .unwrap_or_default()
                                .to_string();
                            let name = cb
                                .get("name")
                                .and_then(|x| x.as_str())
                                .unwrap_or_default()
                                .to_string();
                            let initial_input = cb.get("input").cloned().filter(|val| {
                                val.as_object().is_some_and(|m| !m.is_empty())
                            });
                            self.blocks.insert(
                                idx,
                                AnthropicBlock::ToolUse {
                                    id,
                                    name,
                                    initial_input,
                                    partial_json: String::new(),
                                },
                            );
                        }
                        _ => {}
                    }
                }
            }
            "content_block_delta" => {
                let idx = v.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                if let Some(delta) = v.get("delta") {
                    match delta.get("type").and_then(|t| t.as_str()).unwrap_or_default() {
                        "thinking_delta" => {
                            if let Some(t) = delta.get("thinking").and_then(|x| x.as_str()) {
                                if !t.is_empty() {
                                    if let Some(AnthropicBlock::Thinking(buf)) =
                                        self.blocks.get_mut(&idx)
                                    {
                                        buf.push_str(t);
                                    } else {
                                        self.blocks
                                            .insert(idx, AnthropicBlock::Thinking(t.to_string()));
                                    }
                                    out.push(StreamDelta::Reasoning(t.to_string()));
                                }
                            }
                        }
                        "text_delta" => {
                            if let Some(t) = delta.get("text").and_then(|x| x.as_str()) {
                                if !t.is_empty() {
                                    if let Some(AnthropicBlock::Text(buf)) =
                                        self.blocks.get_mut(&idx)
                                    {
                                        buf.push_str(t);
                                    } else {
                                        self.blocks
                                            .insert(idx, AnthropicBlock::Text(t.to_string()));
                                    }
                                    out.push(StreamDelta::Text(t.to_string()));
                                }
                            }
                        }
                        "input_json_delta" => {
                            if let Some(pj) = delta.get("partial_json").and_then(|x| x.as_str()) {
                                if let Some(AnthropicBlock::ToolUse { partial_json, .. }) =
                                    self.blocks.get_mut(&idx)
                                {
                                    partial_json.push_str(pj);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            "message_delta" => {
                if let Some(reason) = v
                    .get("delta")
                    .and_then(|d| d.get("stop_reason"))
                    .and_then(|r| r.as_str())
                {
                    self.stop_reason = Some(reason.to_string());
                }
                if let Some(u) = v.get("usage").and_then(|u| u.as_object()) {
                    if let Some(input) = u.get("input_tokens").and_then(|x| x.as_u64()) {
                        self.input_tokens = input;
                    }
                    if let Some(output) = u.get("output_tokens").and_then(|x| x.as_u64()) {
                        self.output_tokens = output;
                    }
                    if let Some(cr) = u.get("cache_read_input_tokens").and_then(|x| x.as_u64()) {
                        self.cache_read_tokens = cr;
                    }
                    if let Some(cc) = u
                        .get("cache_creation_input_tokens")
                        .and_then(|x| x.as_u64())
                    {
                        self.cache_creation_tokens = cc;
                    }
                    self.saw_usage = true;
                    out.push(StreamDelta::Usage(TokenUsage {
                        prompt_tokens: self.input_tokens,
                        completion_tokens: self.output_tokens,
                        total_tokens: self.input_tokens + self.output_tokens,
                        cache_read_tokens: self.cache_read_tokens,
                        cache_creation_tokens: self.cache_creation_tokens,
                    }));
                }
            }
            "error" => {
                let msg = v
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|m| m.as_str())
                    .unwrap_or("Anthropic stream error");
                return Err(ErrorInfo::new(ErrorCode::HttpFailed, msg));
            }
            _ => {}
        }

        Ok(())
    }
}

/// Zero-IO incremental SSE decoder for Google Gemini `streamGenerateContent?alt=sse`
/// (supports `thought: true` reasoning parts, text parts, `functionCall`, and `usageMetadata`).
#[derive(Debug, Default)]
pub struct GeminiSseDecoder {
    buf: Vec<u8>,
    thinking: String,
    text: String,
    tool_calls: Vec<(String, String, serde_json::Value, Option<String>)>,
    finish_reason: Option<String>,
    usage: Option<TokenUsage>,
}

impl GeminiSseDecoder {
    pub fn feed_bytes(&mut self, bytes: &[u8]) -> Result<Vec<StreamDelta>, ErrorInfo> {
        self.buf.extend_from_slice(bytes);
        let mut deltas = Vec::new();

        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let mut line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
            if line_bytes.ends_with(b"\n") {
                line_bytes.pop();
            }
            if line_bytes.ends_with(b"\r") {
                line_bytes.pop();
            }
            let line = String::from_utf8_lossy(&line_bytes);
            self.process_line(&line, &mut deltas)?;
        }

        Ok(deltas)
    }

    pub fn finish(mut self) -> Result<DecodedTurn, ErrorInfo> {
        if !self.buf.is_empty() {
            let leftover = std::mem::take(&mut self.buf);
            let line = String::from_utf8_lossy(&leftover);
            let mut ignored = Vec::new();
            self.process_line(line.trim_end_matches('\r'), &mut ignored)?;
        }

        let mut blocks = Vec::new();
        if !self.thinking.is_empty() {
            blocks.push(ContentBlock::Reasoning {
                text: self.thinking,
            });
        }
        if !self.text.is_empty() {
            blocks.push(ContentBlock::Text { text: self.text });
        }
        for (id, name, arguments, thought_signature) in self.tool_calls {
            blocks.push(ContentBlock::ToolCall {
                id,
                name,
                arguments,
                thought_signature,
            });
        }

        Ok(DecodedTurn {
            blocks,
            finish_reason: self.finish_reason,
            usage: self.usage,
        })
    }

    fn process_line(&mut self, line: &str, out: &mut Vec<StreamDelta>) -> Result<(), ErrorInfo> {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(':') || trimmed.starts_with("event:") {
            return Ok(());
        }
        let Some(data) = trimmed.strip_prefix("data:") else {
            return Ok(());
        };
        let payload = data.trim();
        if payload.is_empty() {
            return Ok(());
        }

        let v: serde_json::Value = serde_json::from_str(payload).map_err(|e| {
            ErrorInfo::new(
                ErrorCode::ProtocolDecodeFailed,
                format!("invalid Gemini SSE JSON chunk: {e}"),
            )
        })?;

        if let Some(err) = v.get("error") {
            let msg = err
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("Gemini stream error");
            return Err(ErrorInfo::new(ErrorCode::HttpFailed, msg));
        }

        if let Some(u) = v.get("usageMetadata").and_then(|u| u.as_object()) {
            let prompt = u
                .get("promptTokenCount")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let candidates = u
                .get("candidatesTokenCount")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let thoughts = u
                .get("thoughtsTokenCount")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let completion = candidates + thoughts;
            let total = u
                .get("totalTokenCount")
                .and_then(|x| x.as_u64())
                .unwrap_or(prompt + completion);
            let cached = u
                .get("cachedContentTokenCount")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let usage = TokenUsage {
                prompt_tokens: prompt,
                completion_tokens: completion,
                total_tokens: total,
                cache_read_tokens: cached,
                cache_creation_tokens: 0,
            };
            self.usage = Some(usage);
            out.push(StreamDelta::Usage(usage));
        }

        if let Some(cand) = v
            .get("candidates")
            .and_then(|c| c.as_array())
            .and_then(|arr| arr.first())
        {
            if let Some(reason) = cand.get("finishReason").and_then(|r| r.as_str()) {
                self.finish_reason = Some(reason.to_string());
            }
            if let Some(parts) = cand
                .get("content")
                .and_then(|c| c.get("parts"))
                .and_then(|p| p.as_array())
            {
                for part in parts {
                    let is_thought = part
                        .get("thought")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false);
                    if let Some(text) = part.get("text").and_then(|t| t.as_str()) {
                        if !text.is_empty() {
                            if is_thought {
                                self.thinking.push_str(text);
                                out.push(StreamDelta::Reasoning(text.to_string()));
                            } else {
                                self.text.push_str(text);
                                out.push(StreamDelta::Text(text.to_string()));
                            }
                        }
                    }
                    if let Some(fc) = part.get("functionCall") {
                        let name = fc
                            .get("name")
                            .and_then(|n| n.as_str())
                            .unwrap_or_default()
                            .to_string();
                        let id = fc
                            .get("id")
                            .and_then(|i| i.as_str())
                            .map(ToString::to_string)
                            .unwrap_or_else(|| format!("call_gemini_{}", self.tool_calls.len()));
                        let args = fc
                            .get("args")
                            .cloned()
                            .unwrap_or_else(|| serde_json::json!({}));
                        let thought_sig = part
                            .get("thoughtSignature")
                            .and_then(|s| s.as_str())
                            .map(ToString::to_string);
                        self.tool_calls.push((id, name, args, thought_sig));
                    }
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_proto::RiskLevel;

    #[test]
    fn gemini_request_maps_system_tools_and_function_responses() {
        let msgs = vec![
            WireMessage {
                role: "system".into(),
                content: Some("You are Hearth.".into()),
                parts: None,
                tool_calls: None,
                tool_call_id: None,
                is_error: None,
            },
            WireMessage {
                role: "user".into(),
                content: Some("read note 7".into()),
                parts: None,
                tool_calls: None,
                tool_call_id: None,
                is_error: None,
            },
            WireMessage {
                role: "assistant".into(),
                content: None,
                parts: None,
                tool_calls: Some(vec![WireToolCall {
                    id: "call_gemini_0".into(),
                    kind: "function".into(),
                    function: WireToolFunction {
                        name: "read_note".into(),
                        arguments: r#"{"id":"7"}"#.into(),
                    },
                    thought_signature: Some("sig_abc".into()),
                }]),
                tool_call_id: None,
                is_error: None,
            },
            WireMessage {
                role: "tool".into(),
                content: Some(r#"{"text":"hi"}"#.into()),
                parts: None,
                tool_calls: None,
                tool_call_id: Some("call_gemini_0".into()),
                is_error: None,
            },
        ];
        let tools = vec![ToolSpec {
            name: "read_note".into(),
            description: "Read note".into(),
            input_schema: serde_json::json!({"type": "object"}),
            risk: RiskLevel::ReadOnly,
        }];

        let req = build_gemini_generate_content_request(
            "req_g1".into(),
            "https://generativelanguage.googleapis.com/v1beta",
            "AIza-test",
            "gemini-2.5-flash",
            4096,
            &msgs,
            &tools,
        );
        assert_eq!(
            req.url,
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
        );
        assert!(req
            .headers
            .iter()
            .any(|(k, v)| k == "x-goog-api-key" && v == "AIza-test"));

        let body: serde_json::Value = serde_json::from_str(&req.body).unwrap();
        assert_eq!(body["systemInstruction"]["parts"][0]["text"], "You are Hearth.");
        assert_eq!(body["contents"][1]["role"], "model");
        assert_eq!(body["contents"][1]["parts"][0]["thoughtSignature"], "sig_abc");
        assert_eq!(
            body["contents"][2]["parts"][0]["functionResponse"]["name"],
            "read_note"
        );
        assert_eq!(
            body["tools"][0]["functionDeclarations"][0]["name"],
            "read_note"
        );
    }

    #[test]
    fn gemini_sse_decodes_thought_text_function_call_and_usage_across_byte_splits() {
        let sse = concat!(
            "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"thought\":true,\"text\":\"先思考\"}]}}]}\n\n",
            "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"查笔记。\"},{\"functionCall\":{\"name\":\"read_note\",\"args\":{\"id\":\"7\"}}}]}}]}\n\n",
            "data: {\"candidates\":[{\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":30,\"candidatesTokenCount\":12,\"thoughtsTokenCount\":8,\"totalTokenCount\":50}}\n\n"
        );

        let mut decoder = GeminiSseDecoder::default();
        let mut thinking = String::new();
        let mut text = String::new();
        let mut usage = None;

        for chunk in sse.as_bytes().chunks(13) {
            for delta in decoder.feed_bytes(chunk).unwrap() {
                match delta {
                    StreamDelta::Reasoning(r) => thinking.push_str(&r),
                    StreamDelta::Text(t) => text.push_str(&t),
                    StreamDelta::Usage(u) => usage = Some(u),
                }
            }
        }
        assert_eq!(thinking, "先思考");
        assert_eq!(text, "查笔记。");
        let u = usage.expect("usageMetadata must emit Usage");
        assert_eq!(u.prompt_tokens, 30);
        assert_eq!(u.completion_tokens, 20);
        assert_eq!(u.total_tokens, 50);

        let turn = decoder.finish().unwrap();
        assert_eq!(turn.finish_reason.as_deref(), Some("STOP"));
        assert_eq!(turn.blocks.len(), 3);
        assert_eq!(
            turn.blocks[2],
            ContentBlock::ToolCall {
                id: "call_gemini_0".into(),
                name: "read_note".into(),
                arguments: serde_json::json!({ "id": "7" }),
                thought_signature: None,
            }
        );
    }

    #[test]
    fn anthropic_request_merges_tool_results_and_extracts_system() {
        let msgs = vec![
            WireMessage {
                role: "system".into(),
                content: Some("Be concise.".into()),
                parts: None,
                tool_calls: None,
                tool_call_id: None,
                is_error: None,
            },
            WireMessage {
                role: "user".into(),
                content: Some("check both".into()),
                parts: None,
                tool_calls: None,
                tool_call_id: None,
                is_error: None,
            },
            WireMessage {
                role: "assistant".into(),
                content: Some("Checking...".into()),
                parts: None,
                tool_calls: Some(vec![
                    WireToolCall {
                        id: "toolu_1".into(),
                        kind: "function".into(),
                        function: WireToolFunction {
                            name: "read_a".into(),
                            arguments: r#"{"k":1}"#.into(),
                        },
                        thought_signature: None,
                    },
                    WireToolCall {
                        id: "toolu_2".into(),
                        kind: "function".into(),
                        function: WireToolFunction {
                            name: "read_b".into(),
                            arguments: r#"{"k":2}"#.into(),
                        },
                        thought_signature: None,
                    },
                ]),
                tool_call_id: None,
                is_error: None,
            },
            WireMessage {
                role: "tool".into(),
                content: Some(r#"{"v":1}"#.into()),
                parts: None,
                tool_calls: None,
                tool_call_id: Some("toolu_1".into()),
                is_error: Some(false),
            },
            WireMessage {
                role: "tool".into(),
                content: Some(r#"{"error":"boom"}"#.into()),
                parts: None,
                tool_calls: None,
                tool_call_id: Some("toolu_2".into()),
                is_error: Some(true),
            },
            WireMessage {
                role: "user".into(),
                content: Some("steer right after tools".into()),
                parts: None,
                tool_calls: None,
                tool_call_id: None,
                is_error: None,
            },
        ];
        let tools = vec![ToolSpec {
            name: "read_a".into(),
            description: "Read A".into(),
            input_schema: serde_json::json!({"type": "object"}),
            risk: RiskLevel::ReadOnly,
        }];

        let req = build_anthropic_messages_request(
            "req_1".into(),
            "https://api.anthropic.com/v1",
            "sk-ant-test",
            "claude-sonnet-4-5",
            4096,
            &msgs,
            &tools,
        );
        assert_eq!(req.url, "https://api.anthropic.com/v1/messages");
        assert!(req
            .headers
            .iter()
            .any(|(k, v)| k == "anthropic-version" && v == "2023-06-01"));
        assert!(req
            .headers
            .iter()
            .any(|(k, v)| k == "x-api-key" && v == "sk-ant-test"));

        let body: serde_json::Value = serde_json::from_str(&req.body).unwrap();
        assert_eq!(body["system"], "Be concise.");
        assert_eq!(body["max_tokens"], 4096);
        assert_eq!(body["stream"], true);
        let arr = body["messages"].as_array().unwrap();
        assert_eq!(arr.len(), 3, "tool results + following steer must merge into one user turn");
        assert_eq!(arr[2]["role"], "user");
        assert_eq!(arr[2]["content"].as_array().unwrap().len(), 3);
        assert_eq!(arr[2]["content"][0]["type"], "tool_result");
        assert!(arr[2]["content"][0].get("is_error").is_none());
        assert_eq!(arr[2]["content"][1]["tool_use_id"], "toolu_2");
        assert_eq!(arr[2]["content"][1]["is_error"], true);
        assert_eq!(arr[2]["content"][2]["type"], "text");
        assert_eq!(arr[2]["content"][2]["text"], "steer right after tools");
    }

    #[test]
    fn anthropic_sse_decodes_thinking_text_tool_use_and_usage_across_byte_splits() {
        let sse = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"usage\":{\"input_tokens\":42,\"output_tokens\":0}}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"先分析\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"需求\"}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"正在查询。\"}}\n\n",
            "event: content_block_start\n",
            "data: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_99\",\"name\":\"read_note\",\"input\":{}}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"id\\\":\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"n7\\\"}\"}}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":19}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n"
        );

        let mut decoder = AnthropicSseDecoder::default();
        let mut thinking = String::new();
        let mut text = String::new();
        let mut saw_usage = None;

        for chunk in sse.as_bytes().chunks(11) {
            for delta in decoder.feed_bytes(chunk).unwrap() {
                match delta {
                    StreamDelta::Reasoning(r) => thinking.push_str(&r),
                    StreamDelta::Text(t) => text.push_str(&t),
                    StreamDelta::Usage(u) => saw_usage = Some(u),
                }
            }
        }

        assert_eq!(thinking, "先分析需求");
        assert_eq!(text, "正在查询。");
        let usage = saw_usage.expect("must emit usage on message_delta");
        assert_eq!(usage.prompt_tokens, 42);
        assert_eq!(usage.completion_tokens, 19);
        assert_eq!(usage.total_tokens, 61);

        let turn = decoder.finish().unwrap();
        assert_eq!(turn.finish_reason.as_deref(), Some("tool_use"));
        assert_eq!(turn.blocks.len(), 3);
        assert_eq!(
            turn.blocks[0],
            ContentBlock::Reasoning {
                text: "先分析需求".into()
            }
        );
        assert_eq!(
            turn.blocks[1],
            ContentBlock::Text {
                text: "正在查询。".into()
            }
        );
        assert_eq!(
            turn.blocks[2],
            ContentBlock::ToolCall {
                id: "toolu_99".into(),
                name: "read_note".into(),
                arguments: serde_json::json!({ "id": "n7" }),
                thought_signature: None,
            }
        );
    }
}

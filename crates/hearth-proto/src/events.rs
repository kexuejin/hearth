//! Canonical event-sourced session vocabulary (evolved from `firefly-agent`).

use crate::action::{RiskLevel, TokenUsage};
use crate::error::ErrorInfo;
use serde::{Deserialize, Serialize};

/// Why a turn ended.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    Stop,
    ToolCalls,
    MaxTokens,
    Cancelled,
    Error(String),
}

/// One block inside an assistant or tool message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContentBlock {
    Text {
        text: String,
    },
    Reasoning {
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        arguments: serde_json::Value,
        /// Optional provider-specific opaque signature (e.g. Gemini 2.5/3 `thoughtSignature`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thought_signature: Option<String>,
    },
    ToolResult {
        tool_call_id: String,
        content: serde_json::Value,
        is_error: bool,
    },
}

/// Multimodal content part inside a user turn (`text` or inline base64 image).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UserPart {
    Text {
        text: String,
    },
    ImageBase64 {
        media_type: String,
        data: String,
    },
}

/// How an intervention entered the inbox.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InboxKind {
    /// Step-boundary injection inside the current turn.
    Steer,
    /// Queued for the next turn.
    Followup,
}

/// High-level lifecycle phase of a session, for host UI badges.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionPhase {
    Idle,
    AwaitingModel,
    StreamingModel,
    AwaitingApproval,
    AwaitingTools,
    AwaitingUserQuestion,
    Compacting,
    Done,
    Cancelled,
    Failed,
}

/// Canonical event stream rendered by Compose, SwiftUI, Tauri, and Web UIs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum SessionEvent {
    TurnStart {
        turn_id: u64,
    },
    TurnEnd {
        turn_id: u64,
        finish_reason: FinishReason,
    },
    UserMessage {
        message_id: String,
        content: String,
    },
    AssistantDelta {
        turn_id: u64,
        delta: String,
    },
    ReasoningDelta {
        turn_id: u64,
        delta: String,
    },
    AssistantMessage {
        message_id: String,
        content: Vec<ContentBlock>,
    },
    ToolCallScheduled {
        call_id: String,
        name: String,
        arguments: serde_json::Value,
    },
    ToolCallStarted {
        call_id: String,
    },
    ApprovalRequired {
        call_id: String,
        name: String,
        risk: RiskLevel,
        summary: String,
    },
    ApprovalResolved {
        call_id: String,
        approved: bool,
        reason: Option<String>,
    },
    ToolCallCompleted {
        call_id: String,
        output: serde_json::Value,
        is_error: bool,
    },
    UserQuestionRequested {
        id: String,
        prompt: String,
        options: Vec<String>,
    },
    InboxSpliced {
        kind: InboxKind,
        message: String,
    },
    CompactionOccurred {
        truncated_turn_count: u32,
        summary: String,
    },
    ProviderFallback {
        from_model: String,
        to_model: String,
        reason: String,
    },
    CheckpointRewound {
        checkpoint_id: String,
        message_count: usize,
    },
    SubagentSpawned {
        subagent_id: String,
        role: String,
        task: String,
    },
    SubagentCompleted {
        subagent_id: String,
        role: String,
        success: bool,
        summary: String,
        usage: TokenUsage,
    },
    StateChanged {
        phase: SessionPhase,
    },
    UsageUpdated {
        usage: TokenUsage,
    },
    Error {
        error: ErrorInfo,
    },
}

/// Heuristic token estimator (~4 chars per token) for offline budget/compaction checks.
pub fn estimate_tokens(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(4)
}

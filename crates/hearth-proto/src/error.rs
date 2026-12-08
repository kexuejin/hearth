//! Structured wire error taxonomy (aligned with `luciola-proto` and `firefly-agent`).

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Stable `snake_case` wire error codes shared across Rust, Kotlin, Swift, and Node hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidConfig,
    InvalidState,
    AuthFailed,
    RateLimited,
    ContextLengthExceeded,
    MaxTurnsExceeded,
    TokenBudgetExceeded,
    CostBudgetExceeded,
    ToolNotFound,
    ToolInvalidArgs,
    ToolDenied,
    ToolFailed,
    ProtocolDecodeFailed,
    HttpFailed,
    Cancelled,
    Unknown,
}

impl ErrorCode {
    /// Complete ordered table of all canonical error codes.
    pub const ALL: &'static [Self] = &[
        Self::InvalidConfig,
        Self::InvalidState,
        Self::AuthFailed,
        Self::RateLimited,
        Self::ContextLengthExceeded,
        Self::MaxTurnsExceeded,
        Self::TokenBudgetExceeded,
        Self::CostBudgetExceeded,
        Self::ToolNotFound,
        Self::ToolInvalidArgs,
        Self::ToolDenied,
        Self::ToolFailed,
        Self::ProtocolDecodeFailed,
        Self::HttpFailed,
        Self::Cancelled,
        Self::Unknown,
    ];

    /// Canonical `snake_case` wire representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidConfig => "invalid_config",
            Self::InvalidState => "invalid_state",
            Self::AuthFailed => "auth_failed",
            Self::RateLimited => "rate_limited",
            Self::ContextLengthExceeded => "context_length_exceeded",
            Self::MaxTurnsExceeded => "max_turns_exceeded",
            Self::TokenBudgetExceeded => "token_budget_exceeded",
            Self::CostBudgetExceeded => "cost_budget_exceeded",
            Self::ToolNotFound => "tool_not_found",
            Self::ToolInvalidArgs => "tool_invalid_args",
            Self::ToolDenied => "tool_denied",
            Self::ToolFailed => "tool_failed",
            Self::ProtocolDecodeFailed => "protocol_decode_failed",
            Self::HttpFailed => "http_failed",
            Self::Cancelled => "cancelled",
            Self::Unknown => "unknown",
        }
    }

    /// Whether the host may safely retry the failed step.
    pub const fn retryable(self) -> bool {
        matches!(
            self,
            Self::RateLimited | Self::HttpFailed | Self::ProtocolDecodeFailed
        )
    }
}

/// Wire-ready structured error payload emitted in `SessionEvent` and `NextAction::Failed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorInfo {
    pub code: ErrorCode,
    pub message: String,
    pub retryable: bool,
}

impl ErrorInfo {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: code.retryable(),
        }
    }

    pub fn code_str(&self) -> &'static str {
        self.code.as_str()
    }
}

/// Typed internal error returned by `hearth-core` operations.
#[derive(Debug, Error)]
pub enum HearthError {
    #[error("invalid config: {0}")]
    InvalidConfig(String),
    #[error("invalid state: {0}")]
    InvalidState(String),
    #[error("protocol decode failed: {0}")]
    ProtocolDecode(String),
    #[error("serialization failed: {0}")]
    Serialization(#[from] serde_json::Error),
}

impl From<HearthError> for ErrorInfo {
    fn from(err: HearthError) -> Self {
        let code = match &err {
            HearthError::InvalidConfig(_) => ErrorCode::InvalidConfig,
            HearthError::InvalidState(_) => ErrorCode::InvalidState,
            HearthError::ProtocolDecode(_) | HearthError::Serialization(_) => {
                ErrorCode::ProtocolDecodeFailed
            }
        };
        Self::new(code, err.to_string())
    }
}

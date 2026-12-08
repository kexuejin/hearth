//! `hearth-proto`: Zero-IO protocol vocabulary for the Hearth embedded agent engine.

pub mod action;
pub mod error;
pub mod events;

pub use action::{
    ApprovalRequest, HttpRequestSpec, NextAction, PermissionEffect, PermissionRule,
    ReasoningEffort, ResponseFormat, RiskLevel, SessionMode, StepOutput, TokenUsage,
    ToolCallRequest, ToolSpec, UserQuestionRequest,
};
pub use error::{ErrorCode, ErrorInfo, HearthError};
pub use events::{
    estimate_tokens, ContentBlock, FinishReason, InboxKind, SessionEvent, SessionPhase, UserPart,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_code_table_is_unique_and_non_empty() {
        assert!(!ErrorCode::ALL.is_empty());
        let mut seen = std::collections::HashSet::new();
        for code in ErrorCode::ALL {
            assert!(seen.insert(code.as_str()), "duplicate code: {}", code.as_str());
        }
    }

    #[test]
    fn session_event_roundtrips_json() {
        let ev = SessionEvent::ApprovalRequired {
            call_id: "call_1".into(),
            name: "delete_file".into(),
            risk: RiskLevel::High,
            summary: "delete /tmp/demo.txt".into(),
        };
        let raw = serde_json::to_string(&ev).unwrap();
        assert!(raw.contains(r#""type":"approval_required""#));
        let back: SessionEvent = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, ev);
    }
}

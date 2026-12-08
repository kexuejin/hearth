//! Zero-IO dual-buffer inbox (`Steer` / `Followup`) + serializable `ask_user` state.
//!
//! Ported from `firefly-agent::inbox` with `tokio::sync::oneshot` replaced by
//! deterministic Sans-IO state so sessions remain 100% serializable across
//! mobile background suspension.

use hearth_proto::UserQuestionRequest;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Serializable dual-lane intervention inbox owned by `AgentSession`.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Inbox {
    steers: VecDeque<String>,
    followups: VecDeque<String>,
    next_question_seq: u64,
    #[serde(default)]
    pending_questions: VecDeque<UserQuestionRequest>,
}

impl Inbox {
    pub fn new() -> Self {
        Self::default()
    }

    /// Enqueue a step-boundary steer ("change course NOW").
    pub fn steer(&mut self, message: impl Into<String>) {
        self.steers.push_back(message.into());
    }

    /// Enqueue a next-turn followup ("run this after current turn finishes").
    pub fn followup(&mut self, message: impl Into<String>) {
        self.followups.push_back(message.into());
    }

    pub fn has_steers(&self) -> bool {
        !self.steers.is_empty()
    }

    pub fn has_followups(&self) -> bool {
        !self.followups.is_empty()
    }

    /// Drain all pending steers in arrival order at a step boundary.
    pub fn drain_steers(&mut self) -> Vec<String> {
        self.steers.drain(..).collect()
    }

    /// Pop the next queued followup once the current turn finishes.
    pub fn pop_followup(&mut self) -> Option<String> {
        self.followups.pop_front()
    }

    /// Register a new `ask_user` question with deterministic `q{n}` id (FIFO queued).
    pub fn request_question(
        &mut self,
        call_id: String,
        prompt: String,
        options: Vec<String>,
    ) -> UserQuestionRequest {
        let id = format!("q{}", self.next_question_seq);
        self.next_question_seq += 1;
        let req = UserQuestionRequest {
            id,
            call_id,
            prompt,
            options,
        };
        self.pending_questions.push_back(req.clone());
        req
    }

    pub fn pending_question(&self) -> Option<&UserQuestionRequest> {
        self.pending_questions.front()
    }

    /// Resolve the active pending question if `id` matches; returns the original request.
    /// Stale or unknown ids return `None` (fail loud, never swallow silently).
    pub fn resolve_question(&mut self, id: &str) -> Option<UserQuestionRequest> {
        if self.pending_questions.front().is_some_and(|q| q.id == id) {
            self.pending_questions.pop_front()
        } else {
            None
        }
    }

    pub fn clear_pending_question(&mut self) {
        self.pending_questions.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steers_and_followups_preserve_fifo_order() {
        let mut inbox = Inbox::new();
        inbox.steer("先停一下");
        inbox.steer("改用方案 B");
        inbox.followup("下轮继续");
        assert!(inbox.has_steers());
        assert!(inbox.has_followups());
        assert_eq!(inbox.drain_steers(), vec!["先停一下", "改用方案 B"]);
        assert!(!inbox.has_steers());
        assert_eq!(inbox.pop_followup().as_deref(), Some("下轮继续"));
        assert!(!inbox.has_followups());
    }

    #[test]
    fn question_ids_are_deterministic_and_reject_stale_answers() {
        let mut inbox = Inbox::new();
        let q = inbox.request_question("call_1".into(), "选哪个?".into(), vec!["A".into(), "B".into()]);
        assert_eq!(q.id, "q0");
        assert!(inbox.resolve_question("wrong").is_none());
        let resolved = inbox.resolve_question("q0").expect("should match q0");
        assert_eq!(resolved.call_id, "call_1");
        assert!(inbox.resolve_question("q0").is_none(), "second resolve must fail");
    }
}

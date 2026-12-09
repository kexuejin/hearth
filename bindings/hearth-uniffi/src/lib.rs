//! Zero-tokio UniFFI surface for Hearth (`hearth-core`).
//!
//! Every method is synchronous and lock-protected; hosts drive HTTP SSE and
//! local tools using their native runtime (`URLSession`, `OkHttp`, `Ktor`).

#![deny(missing_docs)]

uniffi::setup_scaffolding!();

use hearth_core::{AgentSession, SessionConfig};
use hearth_proto::ErrorCode;
use std::sync::Mutex;

/// Errors surfaced across the Hearth FFI boundary.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum HearthFfiError {
    /// Invalid JSON configuration or snapshot payload.
    #[error("invalid payload: {detail}")]
    InvalidPayload {
        /// Diagnostic description.
        detail: String,
    },
    /// Internal session lock was poisoned.
    #[error("session lock poisoned")]
    Internal,
}

/// Every canonical `snake_case` error code in `hearth-proto::ErrorCode::ALL`.
#[uniffi::export]
pub fn error_codes() -> Vec<String> {
    ErrorCode::ALL
        .iter()
        .map(|c| c.as_str().to_string())
        .collect()
}

/// JSON-encoded array of all 22 built-in declarative `ProviderPreset` entries.
#[uniffi::export]
pub fn provider_presets_json() -> String {
    serde_json::to_string(&hearth_core::builtin_presets()).unwrap_or_else(|_| "[]".to_string())
}

/// Build a JSON-encoded `SessionConfig` from a preset id or alias (e.g. `"claude"`, `"gemini"`, `"deepseek"`, `"ollama"`).
#[uniffi::export]
pub fn session_config_from_preset_json(
    preset_id: String,
    api_key: String,
    model_override: Option<String>,
    base_url_override: Option<String>,
    system_prompt: String,
) -> Result<String, HearthFfiError> {
    let cfg = hearth_core::session_config_from_preset(
        &preset_id,
        api_key,
        model_override,
        base_url_override,
        system_prompt,
    )
    .map_err(|e| HearthFfiError::InvalidPayload {
        detail: e.message,
    })?;
    serde_json::to_string(&cfg).map_err(|e| HearthFfiError::InvalidPayload {
        detail: e.to_string(),
    })
}

/// Synchronous Sans-IO agent session handle exported to Kotlin and Swift.
#[derive(uniffi::Object)]
pub struct HearthSession {
    inner: Mutex<AgentSession>,
}

#[uniffi::export]
impl HearthSession {
    /// Create a new session from a JSON-encoded `SessionConfig`.
    #[uniffi::constructor]
    pub fn from_config_json(config_json: String) -> Result<Self, HearthFfiError> {
        let cfg: SessionConfig =
            serde_json::from_str(&config_json).map_err(|e| HearthFfiError::InvalidPayload {
                detail: e.to_string(),
            })?;
        Ok(Self {
            inner: Mutex::new(AgentSession::new(cfg)),
        })
    }

    /// Restore a previously suspended session from `to_json()`.
    #[uniffi::constructor]
    pub fn from_snapshot_json(snapshot_json: String) -> Result<Self, HearthFfiError> {
        let session = AgentSession::from_json(&snapshot_json).map_err(|e| {
            HearthFfiError::InvalidPayload {
                detail: e.to_string(),
            }
        })?;
        Ok(Self {
            inner: Mutex::new(session),
        })
    }

    /// Append a user message and arm the session for the next `step()`.
    pub fn push_user_message(&self, text: String) -> Result<(), HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.push_user_message(text);
        Ok(())
    }

    /// Append a multimodal user turn from a JSON-encoded `Vec<UserPart>` (`text` / `image_base64`).
    pub fn push_user_parts_json(&self, parts_json: String) -> Result<(), HearthFfiError> {
        let parts: Vec<hearth_proto::UserPart> =
            serde_json::from_str(&parts_json).map_err(|e| HearthFfiError::InvalidPayload {
                detail: e.to_string(),
            })?;
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.push_user_parts(parts);
        Ok(())
    }

    /// Advance the state machine and return a JSON-encoded `StepOutput`.
    pub fn step_json(&self) -> Result<String, HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        let out = guard.step();
        serde_json::to_string(&out).map_err(|e| HearthFfiError::InvalidPayload {
            detail: e.to_string(),
        })
    }

    /// Feed raw SSE response bytes; returns a JSON-encoded `Vec<SessionEvent>`.
    pub fn feed_sse_bytes(&self, req_id: String, bytes: Vec<u8>) -> Result<String, HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        let events = guard.feed_sse_bytes(&req_id, &bytes);
        serde_json::to_string(&events).map_err(|e| HearthFfiError::InvalidPayload {
            detail: e.to_string(),
        })
    }

    /// Notify the session that the streaming HTTP response finished.
    pub fn finish_http(
        &self,
        req_id: String,
        status: u16,
        transport_error: Option<String>,
    ) -> Result<(), HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.finish_http(&req_id, status, transport_error);
        Ok(())
    }

    /// Resolve a pending high-risk tool approval request.
    pub fn submit_approval(
        &self,
        call_id: String,
        approved: bool,
        reason: Option<String>,
    ) -> Result<(), HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.submit_approval(&call_id, approved, reason);
        Ok(())
    }

    /// Resolve a pending approval request, optionally remembering an approval for the session.
    pub fn submit_approval_with_remember(
        &self,
        call_id: String,
        approved: bool,
        remember_for_session: bool,
        reason: Option<String>,
    ) -> Result<(), HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.submit_approval_with_remember(&call_id, approved, remember_for_session, reason);
        Ok(())
    }

    /// Add a session-scoped JSON-encoded `PermissionRule`.
    pub fn add_permission_rule_json(&self, rule_json: String) -> Result<(), HearthFfiError> {
        let rule: hearth_proto::PermissionRule =
            serde_json::from_str(&rule_json).map_err(|e| HearthFfiError::InvalidPayload {
                detail: e.to_string(),
            })?;
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.add_permission_rule(rule);
        Ok(())
    }

    /// Hot-add or update a single JSON-encoded `ToolSpec` on a live session.
    pub fn upsert_tool_json(&self, spec_json: String) -> Result<(), HearthFfiError> {
        let spec: hearth_proto::ToolSpec =
            serde_json::from_str(&spec_json).map_err(|e| HearthFfiError::InvalidPayload {
                detail: e.to_string(),
            })?;
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.upsert_tool(spec);
        Ok(())
    }

    /// Hot-remove a registered tool by name; returns `true` if removed.
    pub fn remove_tool(&self, name: String) -> Result<bool, HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        Ok(guard.remove_tool(&name))
    }

    /// Capture an immutable conversation checkpoint and return its ID (e.g. `"cp_1"`).
    pub fn create_checkpoint(&self, label: Option<String>) -> Result<String, HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        Ok(guard.create_checkpoint(label))
    }

    /// Return a JSON-encoded list of `CheckpointSummary` records for this session.
    pub fn checkpoints_json(&self) -> Result<String, HearthFfiError> {
        let guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        serde_json::to_string(&guard.checkpoints()).map_err(|e| HearthFfiError::InvalidPayload {
            detail: e.to_string(),
        })
    }

    /// Rewind the session back to `checkpoint_id` and return to `Idle`.
    pub fn rewind_to_checkpoint(&self, checkpoint_id: String) -> Result<(), HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard
            .rewind_to_checkpoint(&checkpoint_id)
            .map_err(|e| HearthFfiError::InvalidPayload {
                detail: e.to_string(),
            })
    }

    /// Fork an independent `HearthSession` starting from `checkpoint_id`.
    pub fn fork_from_checkpoint(&self, checkpoint_id: String) -> Result<Self, HearthFfiError> {
        let guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        let forked = guard
            .fork_from_checkpoint(&checkpoint_id)
            .map_err(|e| HearthFfiError::InvalidPayload {
                detail: e.to_string(),
            })?;
        Ok(Self {
            inner: Mutex::new(forked),
        })
    }

    /// Spawn an isolated child `HearthSession` from a JSON-encoded `SubagentSpec`.
    pub fn spawn_subagent_json(&self, spec_json: String) -> Result<Self, HearthFfiError> {
        let spec: hearth_core::SubagentSpec =
            serde_json::from_str(&spec_json).map_err(|e| HearthFfiError::InvalidPayload {
                detail: e.to_string(),
            })?;
        let guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        Ok(Self {
            inner: Mutex::new(guard.spawn_subagent(spec)),
        })
    }

    /// Return a JSON-encoded `SessionMetrics` observability snapshot.
    pub fn metrics_json(&self) -> Result<String, HearthFfiError> {
        let guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        serde_json::to_string(&guard.metrics()).map_err(|e| HearthFfiError::InvalidPayload {
            detail: e.to_string(),
        })
    }

    /// Feed a completed tool execution result back into the session.
    pub fn submit_tool_result(
        &self,
        call_id: String,
        output_json: String,
        is_error: bool,
    ) -> Result<(), HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.submit_tool_result(&call_id, output_json, is_error);
        Ok(())
    }

    /// Resolve a pending `ask_user` question; returns `false` if `question_id` is stale or unknown.
    pub fn submit_user_answer(
        &self,
        question_id: String,
        answer: String,
    ) -> Result<bool, HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        Ok(guard.submit_user_answer(&question_id, answer))
    }

    /// Enqueue a step-boundary steer message ("change course NOW").
    pub fn steer(&self, message: String) -> Result<(), HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.steer(message);
        Ok(())
    }

    /// Enqueue a next-turn followup message.
    pub fn followup(&self, message: String) -> Result<(), HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.followup(message);
        Ok(())
    }

    /// Pop the next queued followup message, if any.
    pub fn pop_followup(&self) -> Result<Option<String>, HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        Ok(guard.pop_followup())
    }

    /// Register a `SKILL.md` document for Level-1/Level-2 progressive disclosure.
    pub fn register_skill_markdown(
        &self,
        markdown: String,
    ) -> Result<Option<String>, HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        Ok(guard.register_skill_markdown(markdown))
    }

    /// Apply a host-generated context summary, replacing older turns while keeping recent turns.
    pub fn apply_compaction(
        &self,
        summary: String,
        keep_recent_turns: Option<u32>,
    ) -> Result<u32, HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        Ok(guard.apply_compaction(summary, keep_recent_turns))
    }

    /// Decode raw SSE bytes returned by executing `CompactContext::summary_request`, then apply compaction.
    pub fn apply_compaction_from_sse(
        &self,
        sse_bytes: Vec<u8>,
        keep_recent_turns: Option<u32>,
    ) -> Result<u32, HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        Ok(guard.apply_compaction_from_sse(&sse_bytes, keep_recent_turns))
    }

    /// Switch execution mode (`"normal"` or read-only `"plan"`).
    pub fn set_mode(&self, mode: String) -> Result<(), HearthFfiError> {
        let parsed = match mode.trim().to_ascii_lowercase().as_str() {
            "normal" => hearth_proto::SessionMode::Normal,
            "plan" => hearth_proto::SessionMode::Plan,
            other => {
                return Err(HearthFfiError::InvalidPayload {
                    detail: format!("unknown session mode `{other}`; expected `normal` or `plan`"),
                });
            }
        };
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.set_mode(parsed);
        Ok(())
    }

    /// Cancel the active turn and clear pending work.
    pub fn cancel(&self) -> Result<(), HearthFfiError> {
        let mut guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.cancel();
        Ok(())
    }

    /// Serialize the full session state to JSON for persistence across app restarts.
    pub fn snapshot_json(&self) -> Result<String, HearthFfiError> {
        let guard = self.inner.lock().map_err(|_| HearthFfiError::Internal)?;
        guard.to_json().map_err(|e| HearthFfiError::InvalidPayload {
            detail: e.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffi_session_roundtrips_json_config_and_step() {
        let cfg = r#"{
            "base_url": "https://api.example.invalid/v1",
            "api_key": "sk-test",
            "model": "gpt-test",
            "system_prompt": "Hi"
        }"#;
        let session = HearthSession::from_config_json(cfg.into()).unwrap();
        session.push_user_message("ping".into()).unwrap();
        let step = session.step_json().unwrap();
        assert!(step.contains(r#""type":"send_http""#), "{step}");
        assert!(!error_codes().is_empty());
    }
}

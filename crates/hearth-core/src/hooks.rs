//! Zero-IO lifecycle hooks for intercepting requests and tool calls inside `AgentSession`.

use hearth_proto::{HttpRequestSpec, ToolCallRequest};

/// Decision returned by [`SessionHook::on_pre_tool_use`].
#[derive(Debug, Clone, PartialEq)]
pub enum PreToolHookDecision {
    /// Proceed with the original tool call.
    Proceed,
    /// Replace the tool call arguments before approval / execution.
    ModifyArguments(serde_json::Value),
    /// Block the tool call and return an error result with `reason` back to the model.
    Block { reason: String },
}

/// Synchronous, zero-IO lifecycle hook attached to an [`crate::AgentSession`].
///
/// Hosts can inject custom headers, audit or rewrite tool arguments, block unsafe invocations,
/// or post-process / redact tool outputs before they enter session history.
pub trait SessionHook: Send + Sync {
    /// Mutate an outbound provider `HttpRequestSpec` before `NextAction::SendHttp` is emitted.
    fn on_pre_request(&self, _request: &mut HttpRequestSpec) {}

    /// Inspect or block a tool call before policy evaluation and execution.
    fn on_pre_tool_use(&self, _call: &ToolCallRequest) -> PreToolHookDecision {
        PreToolHookDecision::Proceed
    }

    /// Inspect or transform a tool result before it is recorded into conversation history and events.
    fn on_post_tool_use(
        &self,
        _call_id: &str,
        _output: &mut serde_json::Value,
        _is_error: &mut bool,
    ) {
    }
}

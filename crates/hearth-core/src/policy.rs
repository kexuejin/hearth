//! Risk-based tool approval policy (zero I/O).

use hearth_proto::{RiskLevel, ToolCallRequest, ToolSpec};

/// Outcome of evaluating a tool call before execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalDecision {
    Allow,
    RequireApproval { risk: RiskLevel, summary: String },
    Deny { reason: String },
}

/// Default policy: `ReadOnly` auto-allows, `Write`/`High` require user approval,
/// and unregistered tools are denied fail-closed.
pub fn evaluate_tool_call(tool: Option<&ToolSpec>, call: &ToolCallRequest) -> ApprovalDecision {
    let Some(spec) = tool else {
        return ApprovalDecision::Deny {
            reason: format!("tool `{}` is not registered", call.name),
        };
    };

    match spec.risk {
        RiskLevel::ReadOnly => ApprovalDecision::Allow,
        RiskLevel::Write | RiskLevel::High => {
            let args_preview = serde_json::to_string(&call.arguments).unwrap_or_default();
            let preview: String = args_preview.chars().take(160).collect();
            ApprovalDecision::RequireApproval {
                risk: spec.risk,
                summary: format!("{}({})", call.name, preview),
            }
        }
    }
}

//! Risk-based and fine-grained rule-based tool approval policy (zero I/O).

use hearth_proto::{PermissionEffect, PermissionRule, RiskLevel, ToolCallRequest, ToolSpec};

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
    evaluate_tool_call_with_rules(tool, call, &[])
}

/// Evaluate a tool call against declarative [`PermissionRule`]s with strict precedence:
/// 1. Unregistered tools are always denied fail-closed.
/// 2. Any matching `Deny` rule wins immediately.
/// 3. Any matching `Allow` rule auto-allows.
/// 4. Any matching `Ask` rule forces user approval (even for `ReadOnly` tools).
/// 5. Otherwise falls back to the tool's default [`RiskLevel`].
pub fn evaluate_tool_call_with_rules(
    tool: Option<&ToolSpec>,
    call: &ToolCallRequest,
    rules: &[PermissionRule],
) -> ApprovalDecision {
    let Some(spec) = tool else {
        return ApprovalDecision::Deny {
            reason: format!("tool `{}` is not registered", call.name),
        };
    };

    let mut matched_allow = false;
    let mut matched_ask: Option<Option<String>> = None;

    for rule in rules {
        if !rule_matches(rule, call) {
            continue;
        }
        match rule.effect {
            PermissionEffect::Deny => {
                let reason = rule
                    .reason
                    .clone()
                    .unwrap_or_else(|| format!("tool `{}` denied by permission rule", call.name));
                return ApprovalDecision::Deny { reason };
            }
            PermissionEffect::Allow => {
                matched_allow = true;
            }
            PermissionEffect::Ask => {
                if matched_ask.is_none() {
                    matched_ask = Some(rule.reason.clone());
                }
            }
        }
    }

    if matched_allow {
        return ApprovalDecision::Allow;
    }

    if let Some(reason) = matched_ask {
        let base_summary = format_call_summary(call);
        let summary = match reason {
            Some(r) if !r.is_empty() => format!("{base_summary} [{r}]"),
            _ => base_summary,
        };
        return ApprovalDecision::RequireApproval {
            risk: spec.risk,
            summary,
        };
    }

    match spec.risk {
        RiskLevel::ReadOnly => ApprovalDecision::Allow,
        RiskLevel::Write | RiskLevel::High => ApprovalDecision::RequireApproval {
            risk: spec.risk,
            summary: format_call_summary(call),
        },
    }
}

fn rule_matches(rule: &PermissionRule, call: &ToolCallRequest) -> bool {
    if rule.tool != "*" && rule.tool != call.name {
        return false;
    }
    let Some(prefix) = &rule.arg_prefix else {
        return true;
    };
    match &rule.arg_key {
        Some(key) => match call.arguments.get(key) {
            Some(serde_json::Value::String(s)) => s.starts_with(prefix),
            Some(other) => other.to_string().starts_with(prefix),
            None => false,
        },
        None => {
            let serialized = serde_json::to_string(&call.arguments).unwrap_or_default();
            serialized.starts_with(prefix)
        }
    }
}

fn format_call_summary(call: &ToolCallRequest) -> String {
    let args_preview = serde_json::to_string(&call.arguments).unwrap_or_default();
    let preview: String = args_preview.chars().take(160).collect();
    format!("{}({})", call.name, preview)
}

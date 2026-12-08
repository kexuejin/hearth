//! Zero-IO Skill frontmatter parser and Level-1 / Level-2 progressive disclosure.
//!
//! Ported from `firefly-agent::seams::skill` without filesystem or `tokio`
//! dependencies:
//! - **Level 1**: compact `<available_skills>` metadata block injected into the
//!   system prompt (filters out `disable_model_invocation: true`).
//! - **Level 2**: built-in `skill(name)` tool resolved in-process by
//!   `AgentSession`, returning the full skill markdown body on demand.

use hearth_proto::{RiskLevel, ToolSpec};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Built-in Level-2 skill lookup tool name.
pub const SKILL_TOOL_NAME: &str = "skill";

/// Parsed leading `---` YAML-style frontmatter from a `SKILL.md` document.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillFrontmatter {
    pub name: String,
    pub description: String,
    pub when_to_use: Option<String>,
    pub disable_model_invocation: bool,
}

/// Parse `SKILL.md` frontmatter (`---` fence of `key: value` lines).
/// Supports canonical snake_case, camelCase, and kebab-case aliases; unknown
/// keys are tolerated for forward compatibility.
pub fn parse_frontmatter(body: &str) -> SkillFrontmatter {
    let mut meta = SkillFrontmatter::default();
    let trimmed_body = body.strip_prefix('\u{feff}').unwrap_or(body);
    let Some(rest) = trimmed_body.strip_prefix("---") else {
        return meta;
    };
    for line in rest.lines() {
        let line = line.trim();
        if line == "---" {
            break;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = strip_yaml_quotes(value.trim());
        match key.as_str() {
            "name" => meta.name = value.to_string(),
            "description" => meta.description = value.to_string(),
            "when_to_use" | "whentouse" | "when-to-use" => {
                meta.when_to_use = Some(value.to_string());
            }
            "disable_model_invocation"
            | "disablemodelinvocation"
            | "disable-model-invocation" => {
                meta.disable_model_invocation =
                    matches!(value.to_ascii_lowercase().as_str(), "true" | "1" | "yes");
            }
            _ => {}
        }
    }
    meta
}

fn strip_yaml_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

/// One registered skill stored in memory inside `AgentSession`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillEntry {
    pub name: String,
    pub description: String,
    pub when_to_use: Option<String>,
    pub disable_model_invocation: bool,
    pub body: String,
}

/// Serializable, deterministic (`BTreeMap`) progressive-disclosure skill registry.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SkillRegistry {
    entries: BTreeMap<String, SkillEntry>,
}

impl SkillRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a skill directly from its raw `SKILL.md` markdown content.
    /// Returns the parsed skill name, or `None` if frontmatter lacks `name`.
    pub fn register_markdown(&mut self, markdown: impl Into<String>) -> Option<String> {
        let body = markdown.into();
        let fm = parse_frontmatter(&body);
        if fm.name.is_empty() {
            return None;
        }
        let name = fm.name.clone();
        self.entries.insert(
            name.clone(),
            SkillEntry {
                name: fm.name,
                description: fm.description,
                when_to_use: fm.when_to_use,
                disable_model_invocation: fm.disable_model_invocation,
                body,
            },
        );
        Some(name)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn has_model_visible_skills(&self) -> bool {
        self.entries.values().any(|s| !s.disable_model_invocation)
    }

    /// Level-1 compact metadata block injected into the system prompt.
    pub fn available_skills_block(&self) -> String {
        let mut lines = Vec::new();
        for entry in self.entries.values() {
            if entry.disable_model_invocation {
                continue;
            }
            let mut line = format!("- {}: {}", entry.name, entry.description);
            if let Some(when) = &entry.when_to_use {
                line.push_str(&format!(" (use when: {when})"));
            }
            lines.push(line);
        }
        if lines.is_empty() {
            return String::new();
        }
        format!(
            "<available_skills>\n{}\n</available_skills>",
            lines.join("\n")
        )
    }

    /// Level-2 on-demand body read (host/human lookup; includes disabled-for-model skills).
    pub fn read_body(&self, name: &str) -> Option<&str> {
        self.entries.get(name).map(|e| e.body.as_str())
    }

    /// Level-2 on-demand body read for model tool invocation; refuses skills with
    /// `disable_model_invocation: true`.
    pub fn read_body_for_model(&self, name: &str) -> Option<&str> {
        self.entries
            .get(name)
            .filter(|e| !e.disable_model_invocation)
            .map(|e| e.body.as_str())
    }

    /// Built-in `ToolSpec` advertised to the model when model-visible skills exist.
    pub fn lookup_tool_spec() -> ToolSpec {
        ToolSpec {
            name: SKILL_TOOL_NAME.to_string(),
            description: "Load a skill's full instructions by name".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": { "name": { "type": "string" } },
                "required": ["name"],
            }),
            risk: RiskLevel::ReadOnly,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_proto::estimate_tokens;

    #[test]
    fn frontmatter_parses_aliases_and_ignores_unknown_keys() {
        let md = "---\nname: my-helper\ndescription: does helper things\nwhenToUse: when helpers are needed\ndisable-model-invocation: true\ncustom-future-key: ok\n---\n\n# Body\n";
        let fm = parse_frontmatter(md);
        assert_eq!(fm.name, "my-helper");
        assert_eq!(fm.description, "does helper things");
        assert_eq!(fm.when_to_use.as_deref(), Some("when helpers are needed"));
        assert!(fm.disable_model_invocation);
    }

    #[test]
    fn level1_filters_disabled_skills_and_stays_under_3_percent_budget() {
        let mut reg = SkillRegistry::new();
        reg.register_markdown(
            "---\nname: secret\ndescription: human only\ndisable-model-invocation: true\n---\n# Secret",
        );
        for i in 0..30 {
            reg.register_markdown(format!(
                "---\nname: skill-{i:02}\ndescription: Skill number {i}: does thing {i}\nwhen_to_use: whenever\n---\n# Body {i}"
            ));
        }
        let block = reg.available_skills_block();
        assert!(!block.contains("secret"));
        assert!(block.starts_with("<available_skills>"));
        let budget = 128_000.0 * 0.03;
        let used = estimate_tokens(&block) as f64;
        assert!(used < budget, "used {used} tokens, budget {budget}");
    }
}

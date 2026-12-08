//! Workspace instruction discovery (`<cwd>/AGENTS.md` / `CLAUDE.md`) with a 30 KiB UTF-8-safe cap.

use std::path::{Path, PathBuf};

/// Maximum byte size injected from workspace instructions (aligned with `firefly-agent`).
pub const MAX_WORKSPACE_INSTRUCTIONS_BYTES: usize = 30 * 1024;

/// Discovered workspace instruction file and its bounded content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceInstructions {
    pub path: PathBuf,
    pub content: String,
    pub truncated: bool,
}

/// Discover and read `<cwd>/AGENTS.md` (falling back to `<cwd>/CLAUDE.md`),
/// truncating cleanly on a UTF-8 character boundary at `MAX_WORKSPACE_INSTRUCTIONS_BYTES` (30 KiB).
pub fn load_workspace_instructions(cwd: &Path) -> Option<WorkspaceInstructions> {
    let candidates = [cwd.join("AGENTS.md"), cwd.join("CLAUDE.md")];
    let path = candidates.into_iter().find(|p| p.is_file())?;
    let raw = std::fs::read_to_string(&path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (content, truncated) = truncate_utf8_bytes(trimmed, MAX_WORKSPACE_INSTRUCTIONS_BYTES);
    Some(WorkspaceInstructions {
        path,
        content,
        truncated,
    })
}

/// Compose a base system prompt with discovered workspace instructions, if any.
pub fn compose_system_prompt_with_workspace(base_prompt: &str, cwd: &Path) -> String {
    match load_workspace_instructions(cwd) {
        Some(ws) => {
            let block = format!(
                "<workspace_instructions path=\"{}\">\n{}\n</workspace_instructions>",
                ws.path.display(),
                ws.content
            );
            if base_prompt.trim().is_empty() {
                block
            } else {
                format!("{base_prompt}\n\n{block}")
            }
        }
        None => base_prompt.to_string(),
    }
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = s[..end].to_string();
    out.push_str("\n...[truncated at 30 KiB]");
    (out, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_agents_md_and_truncates_utf8_safely_at_30kib() {
        let dir = tempfile::tempdir().unwrap();
        let body = "火".repeat(12_000); // 36,000 bytes > 30,720 bytes
        std::fs::write(dir.path().join("AGENTS.md"), &body).unwrap();

        let ws = load_workspace_instructions(dir.path()).expect("must find AGENTS.md");
        assert!(ws.truncated);
        assert!(ws.content.ends_with("...[truncated at 30 KiB]"));
        assert!(ws.content.len() <= MAX_WORKSPACE_INSTRUCTIONS_BYTES + 32);

        let composed = compose_system_prompt_with_workspace("Base", dir.path());
        assert!(composed.contains("<workspace_instructions"));
        assert!(composed.contains("Base"));
    }

    #[test]
    fn falls_back_to_claude_md_when_agents_md_missing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("CLAUDE.md"), "Use strict checks.").unwrap();
        let ws = load_workspace_instructions(dir.path()).expect("must fall back to CLAUDE.md");
        assert!(!ws.truncated);
        assert_eq!(ws.content, "Use strict checks.");
    }
}

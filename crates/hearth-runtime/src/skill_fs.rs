//! Universal filesystem Skill scanner with `.skill-lock.json` v3 SHA-256 anti-tamper.
//!
//! Ported from `firefly-agent::seams::skill::FsSkillProvider` so native hosts
//! (Tauri, CLI, Daemon) scan disk and feed verified markdown into zero-IO `AgentSession`.

use hearth_core::{parse_frontmatter, AgentSession, SkillFrontmatter};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Universal skill root priority:
/// 1. `<cwd>/.agents/skills/` (workspace-local shadows global)
/// 2. `~/.agents/skills/` (cross-tool universal directory)
/// 3. `~/.agent/skills/` (legacy singular directory)
/// 4. `{config_dir}/skills/` (app-managed imported skills)
pub fn default_skill_roots(cwd: Option<&Path>, config_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(cwd) = cwd {
        roots.push(cwd.join(".agents").join("skills"));
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        roots.push(home.join(".agents").join("skills"));
        roots.push(home.join(".agent").join("skills"));
    }
    if let Some(config) = config_dir {
        roots.push(config.join("skills"));
    }
    roots
}

/// `.skill-lock.json` (v3): when present, `SKILL.md` bytes must match the pinned SHA-256.
#[derive(Debug, Clone, Deserialize)]
pub struct SkillLock {
    pub version: u32,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub skill_path: Option<String>,
    #[serde(default)]
    pub hash: String,
}

/// One verified skill discovered on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedSkill {
    pub meta: SkillFrontmatter,
    pub file_path: PathBuf,
    pub body: String,
}

/// Result of scanning all configured skill roots.
#[derive(Debug, Default, Clone)]
pub struct SkillScanReport {
    pub skills: Vec<ScannedSkill>,
    pub skipped: Vec<String>,
}

impl SkillScanReport {
    /// Register every verified skill into a zero-IO `AgentSession`.
    pub fn load_into_session(&self, session: &mut AgentSession) -> usize {
        let mut loaded = 0;
        for skill in &self.skills {
            if session.register_skill_markdown(skill.body.clone()).is_some() {
                loaded += 1;
            }
        }
        loaded
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Scan `roots` in priority order (first-wins shadowing) with `.skill-lock.json` verification.
pub fn scan_skill_roots(roots: &[PathBuf]) -> SkillScanReport {
    let mut found: BTreeMap<String, ScannedSkill> = BTreeMap::new();
    let mut skipped = Vec::new();

    for root in roots {
        let entries = match std::fs::read_dir(root) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                skipped.push(format!("{}: {e}", root.display()));
                continue;
            }
        };

        let mut dir_paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        dir_paths.sort();

        for dir_path in dir_paths {
            let skill_md = dir_path.join("SKILL.md");
            if !skill_md.is_file() {
                continue;
            }
            let bytes = match std::fs::read(&skill_md) {
                Ok(b) => b,
                Err(e) => {
                    skipped.push(format!("{}: {e}", skill_md.display()));
                    continue;
                }
            };

            let lock_path = dir_path.join(".skill-lock.json");
            if lock_path.is_file() {
                let lock_raw = std::fs::read_to_string(&lock_path).unwrap_or_default();
                match serde_json::from_str::<SkillLock>(&lock_raw) {
                    Ok(lock) if lock.version == 3 && !lock.hash.is_empty() => {
                        if sha256_hex(&bytes) != lock.hash.to_lowercase() {
                            skipped.push(format!(
                                "{}: SKILL.md hash does not match .skill-lock.json (tampered or stale)",
                                dir_path.display()
                            ));
                            continue;
                        }
                    }
                    Ok(_) => {
                        skipped.push(format!(
                            "{}: .skill-lock.json is not version 3 with a hash — refusing to trust it",
                            dir_path.display()
                        ));
                        continue;
                    }
                    Err(e) => {
                        skipped.push(format!(
                            "{}: unreadable .skill-lock.json ({e}) — refusing to trust it",
                            dir_path.display()
                        ));
                        continue;
                    }
                }
            }

            let body = String::from_utf8_lossy(&bytes).to_string();
            let meta = parse_frontmatter(&body);
            if meta.name.is_empty() {
                skipped.push(format!(
                    "{}: SKILL.md frontmatter has no `name`",
                    skill_md.display()
                ));
                continue;
            }
            if found.contains_key(&meta.name) {
                skipped.push(format!(
                    "{}: skill `{}` shadowed by a higher-priority root",
                    dir_path.display(),
                    meta.name
                ));
                continue;
            }
            found.insert(
                meta.name.clone(),
                ScannedSkill {
                    meta,
                    file_path: skill_md,
                    body,
                },
            );
        }
    }

    SkillScanReport {
        skills: found.into_values().collect(),
        skipped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_lock_accepts_matching_hash_and_rejects_tampered_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(".agents").join("skills");
        let skill_dir = root.join("pinned");
        std::fs::create_dir_all(&skill_dir).unwrap();

        let body = b"---\nname: pinned\ndescription: verified\n---\n# Body\n";
        let hash = sha256_hex(body);
        std::fs::write(skill_dir.join("SKILL.md"), body).unwrap();
        std::fs::write(
            skill_dir.join(".skill-lock.json"),
            format!(r#"{{"version": 3, "hash": "{hash}"}}"#),
        )
        .unwrap();

        let ok_report = scan_skill_roots(std::slice::from_ref(&root));
        assert_eq!(ok_report.skills.len(), 1);
        assert!(ok_report.skipped.is_empty());

        std::fs::write(
            skill_dir.join("SKILL.md"),
            b"---\nname: pinned\ndescription: TAMPERED\n---\n# Body\n",
        )
        .unwrap();
        let bad_report = scan_skill_roots(&[root]);
        assert_eq!(bad_report.skills.len(), 0);
        assert!(bad_report
            .skipped
            .iter()
            .any(|s| s.contains("does not match")));
    }

    #[test]
    fn higher_priority_root_shadows_lower_root() {
        let dir = tempfile::tempdir().unwrap();
        let high = dir.path().join("workspace").join("deploy");
        let low = dir.path().join("global").join("deploy");
        std::fs::create_dir_all(&high).unwrap();
        std::fs::create_dir_all(&low).unwrap();
        std::fs::write(
            high.join("SKILL.md"),
            "---\nname: deploy\ndescription: workspace version\n---\n",
        )
        .unwrap();
        std::fs::write(
            low.join("SKILL.md"),
            "---\nname: deploy\ndescription: global version\n---\n",
        )
        .unwrap();

        let report = scan_skill_roots(&[
            dir.path().join("workspace"),
            dir.path().join("global"),
        ]);
        assert_eq!(report.skills.len(), 1);
        assert_eq!(report.skills[0].meta.description, "workspace version");
        assert!(report.skipped.iter().any(|s| s.contains("shadowed")));
    }
}

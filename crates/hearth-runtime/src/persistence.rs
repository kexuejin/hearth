//! Crash-safe JSONL event log persistence and SQLite session secondary index
//! (ported from `firefly-agent` §6.7).

use hearth_proto::SessionEvent;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// Append-only per-session JSONL event store (`<root>/<session_id>.jsonl`).
#[derive(Debug, Clone)]
pub struct JsonlPersistence {
    root: PathBuf,
}

impl JsonlPersistence {
    /// Open or create a JSONL persistence directory.
    pub fn open(root: impl Into<PathBuf>) -> std::io::Result<Self> {
        let root = root.into();
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    /// Path to a specific session's `.jsonl` file (sanitizes path traversal characters).
    pub fn session_path(&self, session_id: &str) -> PathBuf {
        let safe: String = session_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.root.join(format!("{safe}.jsonl"))
    }

    /// Append one `SessionEvent` as a single JSON line and flush.
    pub fn append_event(&self, session_id: &str, event: &SessionEvent) -> std::io::Result<()> {
        let path = self.session_path(session_id);
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        let line = serde_json::to_string(event)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        writeln!(file, "{line}")?;
        file.flush()
    }

    /// Append a batch of `SessionEvent`s atomically per line and flush once.
    pub fn append_events(&self, session_id: &str, events: &[SessionEvent]) -> std::io::Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        let path = self.session_path(session_id);
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        for event in events {
            let line = serde_json::to_string(event)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            writeln!(file, "{line}")?;
        }
        file.flush()
    }

    /// Read all valid events for `session_id`, gracefully skipping a torn trailing line after a crash.
    pub fn read_events(&self, session_id: &str) -> std::io::Result<Vec<SessionEvent>> {
        let path = self.session_path(session_id);
        if !path.is_file() {
            return Ok(Vec::new());
        }
        let file = File::open(path)?;
        let reader = BufReader::new(file);
        let mut out = Vec::new();
        for line_res in reader.lines() {
            let line = match line_res {
                Ok(l) => l,
                Err(_) => break,
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(ev) = serde_json::from_str::<SessionEvent>(trimmed) {
                out.push(ev);
            }
        }
        Ok(out)
    }

    /// Remove the `.jsonl` file for a session if present.
    pub fn delete_session(&self, session_id: &str) -> std::io::Result<()> {
        let path = self.session_path(session_id);
        if path.is_file() {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }
}

/// Indexed metadata record for one persisted agent session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionRecord {
    pub id: String,
    pub title: String,
    pub model: String,
    pub cwd: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub event_count: i64,
    pub snapshot_json: Option<String>,
}

/// SQLite-backed secondary index for fast session listing, metadata lookup, and snapshot recovery.
pub struct SessionIndex {
    conn: Connection,
}

impl SessionIndex {
    /// Open or create the SQLite index database at `db_path`.
    pub fn open(db_path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(db_path)?;
        Self::init(conn)
    }

    /// Open an in-memory SQLite index (useful for tests or ephemeral sessions).
    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS sessions (
                 id TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 model TEXT NOT NULL,
                 cwd TEXT,
                 created_at_ms INTEGER NOT NULL,
                 updated_at_ms INTEGER NOT NULL,
                 event_count INTEGER NOT NULL DEFAULT 0,
                 snapshot_json TEXT
             );
             CREATE INDEX IF NOT EXISTS idx_sessions_updated ON sessions(updated_at_ms DESC);",
        )?;
        Ok(Self { conn })
    }

    /// Insert or update a session metadata + snapshot record.
    pub fn upsert(&self, rec: &SessionRecord) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO sessions (id, title, model, cwd, created_at_ms, updated_at_ms, event_count, snapshot_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                 title = excluded.title,
                 model = excluded.model,
                 cwd = excluded.cwd,
                 updated_at_ms = excluded.updated_at_ms,
                 event_count = excluded.event_count,
                 snapshot_json = excluded.snapshot_json",
            params![
                rec.id,
                rec.title,
                rec.model,
                rec.cwd,
                rec.created_at_ms,
                rec.updated_at_ms,
                rec.event_count,
                rec.snapshot_json,
            ],
        )?;
        Ok(())
    }

    /// Fetch one session record by ID.
    pub fn get(&self, id: &str) -> rusqlite::Result<Option<SessionRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, model, cwd, created_at_ms, updated_at_ms, event_count, snapshot_json
             FROM sessions WHERE id = ?1",
        )?;
        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(SessionRecord {
                id: row.get(0)?,
                title: row.get(1)?,
                model: row.get(2)?,
                cwd: row.get(3)?,
                created_at_ms: row.get(4)?,
                updated_at_ms: row.get(5)?,
                event_count: row.get(6)?,
                snapshot_json: row.get(7)?,
            }))
        } else {
            Ok(None)
        }
    }

    /// List the most recently updated sessions (descending by `updated_at_ms`).
    pub fn list_recent(&self, limit: usize) -> rusqlite::Result<Vec<SessionRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, model, cwd, created_at_ms, updated_at_ms, event_count, snapshot_json
             FROM sessions ORDER BY updated_at_ms DESC LIMIT ?1",
        )?;
        let iter = stmt.query_map(params![limit as i64], |row| {
            Ok(SessionRecord {
                id: row.get(0)?,
                title: row.get(1)?,
                model: row.get(2)?,
                cwd: row.get(3)?,
                created_at_ms: row.get(4)?,
                updated_at_ms: row.get(5)?,
                event_count: row.get(6)?,
                snapshot_json: row.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for item in iter {
            out.push(item?);
        }
        Ok(out)
    }

    /// Delete a session record from the index.
    pub fn delete(&self, id: &str) -> rusqlite::Result<bool> {
        let n = self
            .conn
            .execute("DELETE FROM sessions WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_proto::FinishReason;

    #[test]
    fn jsonl_persistence_appends_reads_and_ignores_torn_trailing_line() {
        let dir = tempfile::tempdir().unwrap();
        let store = JsonlPersistence::open(dir.path()).unwrap();
        let evs = vec![
            SessionEvent::TurnStart { turn_id: 1 },
            SessionEvent::AssistantDelta {
                turn_id: 1,
                delta: "hello".into(),
            },
            SessionEvent::TurnEnd {
                turn_id: 1,
                finish_reason: FinishReason::Stop,
            },
        ];
        store.append_events("sess_1", &evs).unwrap();

        // Simulate crash mid-write with a torn trailing JSON fragment.
        let mut f = OpenOptions::new()
            .append(true)
            .open(store.session_path("sess_1"))
            .unwrap();
        write!(f, "{{\"type\":\"assistant_delta\",\"data\":{{\"turn_id\":2").unwrap();

        let loaded = store.read_events("sess_1").unwrap();
        assert_eq!(loaded, evs);
    }

    #[test]
    fn sqlite_session_index_upserts_lists_recent_and_deletes() {
        let idx = SessionIndex::open_in_memory().unwrap();
        idx.upsert(&SessionRecord {
            id: "s1".into(),
            title: "First".into(),
            model: "gpt-4o-mini".into(),
            cwd: Some("/tmp".into()),
            created_at_ms: 1000,
            updated_at_ms: 1000,
            event_count: 3,
            snapshot_json: Some("{\"v\":1}".into()),
        })
        .unwrap();
        idx.upsert(&SessionRecord {
            id: "s2".into(),
            title: "Second".into(),
            model: "claude-sonnet-4-5".into(),
            cwd: None,
            created_at_ms: 2000,
            updated_at_ms: 2500,
            event_count: 8,
            snapshot_json: None,
        })
        .unwrap();

        let recent = idx.list_recent(10).unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].id, "s2");
        assert_eq!(recent[1].id, "s1");

        let s1 = idx.get("s1").unwrap().expect("s1 must exist");
        assert_eq!(s1.snapshot_json.as_deref(), Some("{\"v\":1}"));
        assert!(idx.delete("s1").unwrap());
        assert!(idx.get("s1").unwrap().is_none());
    }
}

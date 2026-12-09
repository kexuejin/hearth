//! Local persistent memory store with SQLite FTS5 full-text search, optional dense vector
//! cosine similarity, Reciprocal Rank Fusion (RRF) hybrid ranking, and built-in `RuntimeTool`s.

use crate::tools::RuntimeTool;
use async_trait::async_trait;
use hearth_proto::{RiskLevel, ToolSpec};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// One persistent memory item stored in SQLite.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryEntry {
    pub id: String,
    #[serde(default = "default_namespace")]
    pub namespace: String,
    pub title: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Priority weight in `[0.0, 1.0]` used as a light tie-break boost in hybrid ranking.
    #[serde(default = "default_importance")]
    pub importance: f32,
    /// Optional dense embedding vector stored as packed little-endian `f32` bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding: Option<Vec<f32>>,
    #[serde(default)]
    pub created_at_ms: i64,
    #[serde(default)]
    pub updated_at_ms: i64,
}

fn default_namespace() -> String {
    "default".to_string()
}

fn default_importance() -> f32 {
    0.5
}

/// Ranked memory hit returned by `MemoryStore::search_fts` or `MemoryStore::search_hybrid`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemorySearchHit {
    pub entry: MemoryEntry,
    pub score: f64,
    pub lexical_score: f64,
    pub vector_score: f64,
}

/// Thread-safe SQLite-backed memory store supporting FTS5 + vector hybrid retrieval.
pub struct MemoryStore {
    conn: Mutex<Connection>,
}

impl MemoryStore {
    /// Open or create a persistent SQLite memory database at `db_path`.
    pub fn open(db_path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(db_path)?;
        Self::init(conn)
    }

    /// Open an in-memory SQLite memory store (ideal for tests or ephemeral sessions).
    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS memories (
                 id TEXT PRIMARY KEY,
                 namespace TEXT NOT NULL,
                 title TEXT NOT NULL,
                 content TEXT NOT NULL,
                 tags_json TEXT NOT NULL,
                 importance REAL NOT NULL DEFAULT 0.5,
                 embedding_blob BLOB,
                 created_at_ms INTEGER NOT NULL,
                 updated_at_ms INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_memories_ns_updated
                 ON memories(namespace, updated_at_ms DESC);
             CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
                 id UNINDEXED,
                 namespace UNINDEXED,
                 title,
                 content,
                 tags
             );",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Insert or update a memory entry and refresh its FTS5 index row.
    pub fn upsert(&self, entry: &MemoryEntry) -> rusqlite::Result<()> {
        let now = now_ms();
        let created = if entry.created_at_ms > 0 {
            entry.created_at_ms
        } else {
            now
        };
        let updated = if entry.updated_at_ms > 0 {
            entry.updated_at_ms
        } else {
            now
        };
        let namespace = if entry.namespace.trim().is_empty() {
            "default"
        } else {
            entry.namespace.as_str()
        };
        let tags_json = serde_json::to_string(&entry.tags).unwrap_or_else(|_| "[]".to_string());
        let tags_flat = entry.tags.join(" ");
        let emb_blob = entry.embedding.as_deref().map(encode_f32_le);
        let importance = entry.importance.clamp(0.0, 1.0) as f64;

        let conn = self.conn.lock().expect("memory store lock poisoned");
        conn.execute(
            "INSERT INTO memories (id, namespace, title, content, tags_json, importance, embedding_blob, created_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
                 namespace = excluded.namespace,
                 title = excluded.title,
                 content = excluded.content,
                 tags_json = excluded.tags_json,
                 importance = excluded.importance,
                 embedding_blob = excluded.embedding_blob,
                 updated_at_ms = excluded.updated_at_ms",
            params![
                entry.id,
                namespace,
                entry.title,
                entry.content,
                tags_json,
                importance,
                emb_blob,
                created,
                updated,
            ],
        )?;
        conn.execute("DELETE FROM memories_fts WHERE id = ?1", params![entry.id])?;
        conn.execute(
            "INSERT INTO memories_fts (id, namespace, title, content, tags) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![entry.id, namespace, entry.title, entry.content, tags_flat],
        )?;
        Ok(())
    }

    /// Fetch a single memory entry by ID.
    pub fn get(&self, id: &str) -> rusqlite::Result<Option<MemoryEntry>> {
        let conn = self.conn.lock().expect("memory store lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, namespace, title, content, tags_json, importance, embedding_blob, created_at_ms, updated_at_ms
             FROM memories WHERE id = ?1",
        )?;
        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(row_to_entry(row)?))
        } else {
            Ok(None)
        }
    }

    /// Delete a memory entry by ID. Returns `true` if a row was removed.
    pub fn delete(&self, id: &str) -> rusqlite::Result<bool> {
        let conn = self.conn.lock().expect("memory store lock poisoned");
        let n = conn.execute("DELETE FROM memories WHERE id = ?1", params![id])?;
        let _ = conn.execute("DELETE FROM memories_fts WHERE id = ?1", params![id]);
        Ok(n > 0)
    }

    /// List recent memories, optionally filtered by `namespace`.
    pub fn list(&self, namespace: Option<&str>, limit: usize) -> rusqlite::Result<Vec<MemoryEntry>> {
        let conn = self.conn.lock().expect("memory store lock poisoned");
        let mut out = Vec::new();
        if let Some(ns) = namespace {
            let mut stmt = conn.prepare(
                "SELECT id, namespace, title, content, tags_json, importance, embedding_blob, created_at_ms, updated_at_ms
                 FROM memories WHERE namespace = ?1 ORDER BY updated_at_ms DESC LIMIT ?2",
            )?;
            let iter = stmt.query_map(params![ns, limit as i64], row_to_entry)?;
            for item in iter {
                out.push(item?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, namespace, title, content, tags_json, importance, embedding_blob, created_at_ms, updated_at_ms
                 FROM memories ORDER BY updated_at_ms DESC LIMIT ?1",
            )?;
            let iter = stmt.query_map(params![limit as i64], row_to_entry)?;
            for item in iter {
                out.push(item?);
            }
        }
        Ok(out)
    }

    /// Full-text lexical search via FTS5 BM25 (with automatic CJK/substring `LIKE` fallback).
    pub fn search_fts(
        &self,
        query: &str,
        namespace: Option<&str>,
        limit: usize,
    ) -> rusqlite::Result<Vec<MemorySearchHit>> {
        self.search_hybrid(query, None, namespace, limit)
    }

    /// Hybrid retrieval combining FTS5 BM25 lexical ranking + cosine vector similarity
    /// via Reciprocal Rank Fusion (`1 / (60 + rank)`), with a light `importance` tie-break.
    pub fn search_hybrid(
        &self,
        query: &str,
        query_embedding: Option<&[f32]>,
        namespace: Option<&str>,
        limit: usize,
    ) -> rusqlite::Result<Vec<MemorySearchHit>> {
        let limit = limit.max(1);
        let conn = self.conn.lock().expect("memory store lock poisoned");

        // 1) Lexical candidates via FTS5 BM25 (falls back to LIKE for CJK / substring queries).
        let mut lexical_ranked: Vec<(String, f64)> = Vec::new();
        let trimmed = query.trim();
        if !trimmed.is_empty() {
            if let Some(fts_query) = sanitize_fts_query(trimmed) {
                let fts_sql = if namespace.is_some() {
                    "SELECT id, bm25(memories_fts) AS rank
                     FROM memories_fts
                     WHERE memories_fts MATCH ?1 AND namespace = ?2
                     ORDER BY rank ASC LIMIT ?3"
                } else {
                    "SELECT id, bm25(memories_fts) AS rank
                     FROM memories_fts
                     WHERE memories_fts MATCH ?1
                     ORDER BY rank ASC LIMIT ?2"
                };
                if let Ok(mut stmt) = conn.prepare(fts_sql) {
                    let cap = (limit * 4).max(20) as i64;
                    let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<(String, f64)> {
                        Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))
                    };
                    let rows_res = if let Some(ns) = namespace {
                        stmt.query_map(params![fts_query, ns, cap], map_row)
                    } else {
                        stmt.query_map(params![fts_query, cap], map_row)
                    };
                    if let Ok(iter) = rows_res {
                        for item in iter.flatten() {
                            // BM25 returns more-negative numbers for stronger matches; invert to (0, 1].
                            let norm = 1.0 / (1.0 + (-item.1).max(0.0).recip().min(1000.0));
                            lexical_ranked.push((item.0, norm));
                        }
                    }
                }
            }

            // Substring LIKE fallback when FTS5 yields no hits (e.g. CJK characters without spaces).
            if lexical_ranked.is_empty() {
                let pattern = format!("%{trimmed}%");
                let cap = (limit * 4).max(20) as i64;
                if let Some(ns) = namespace {
                    let mut stmt = conn.prepare(
                        "SELECT id FROM memories
                         WHERE namespace = ?1 AND (title LIKE ?2 OR content LIKE ?2 OR tags_json LIKE ?2)
                         ORDER BY importance DESC, updated_at_ms DESC LIMIT ?3",
                    )?;
                    let iter = stmt.query_map(params![ns, pattern, cap], |r| r.get::<_, String>(0))?;
                    for (idx, id) in iter.flatten().enumerate() {
                        lexical_ranked.push((id, 1.0 / (1.0 + idx as f64)));
                    }
                } else {
                    let mut stmt = conn.prepare(
                        "SELECT id FROM memories
                         WHERE title LIKE ?1 OR content LIKE ?1 OR tags_json LIKE ?1
                         ORDER BY importance DESC, updated_at_ms DESC LIMIT ?2",
                    )?;
                    let iter = stmt.query_map(params![pattern, cap], |r| r.get::<_, String>(0))?;
                    for (idx, id) in iter.flatten().enumerate() {
                        lexical_ranked.push((id, 1.0 / (1.0 + idx as f64)));
                    }
                }
            }
        }

        // 2) Vector similarity candidates via cosine similarity over stored embeddings.
        let mut vector_ranked: Vec<(String, f64)> = Vec::new();
        if let Some(q_emb) = query_embedding.filter(|v| !v.is_empty()) {
            let mut candidates = Vec::new();
            if let Some(ns) = namespace {
                let mut stmt = conn.prepare(
                    "SELECT id, embedding_blob FROM memories WHERE namespace = ?1 AND embedding_blob IS NOT NULL",
                )?;
                let iter = stmt.query_map(params![ns], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
                })?;
                for item in iter.flatten() {
                    candidates.push(item);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT id, embedding_blob FROM memories WHERE embedding_blob IS NOT NULL",
                )?;
                let iter = stmt.query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
                })?;
                for item in iter.flatten() {
                    candidates.push(item);
                }
            }
            for (id, blob) in candidates {
                let vec = decode_f32_le(&blob);
                let sim = cosine_similarity(q_emb, &vec);
                if sim > 0.0 {
                    vector_ranked.push((id, sim));
                }
            }
            vector_ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
            vector_ranked.truncate((limit * 4).max(20));
        }

        // 3) Reciprocal Rank Fusion (RRF, k = 60).
        const RRF_K: f64 = 60.0;
        let mut combined: HashMap<String, (f64, f64, f64)> = HashMap::new();
        for (rank, (id, lex_score)) in lexical_ranked.into_iter().enumerate() {
            let entry = combined.entry(id).or_insert((0.0, 0.0, 0.0));
            entry.0 += 1.0 / (RRF_K + rank as f64 + 1.0);
            entry.1 = lex_score;
        }
        for (rank, (id, vec_score)) in vector_ranked.into_iter().enumerate() {
            let entry = combined.entry(id).or_insert((0.0, 0.0, 0.0));
            entry.0 += 1.0 / (RRF_K + rank as f64 + 1.0);
            entry.2 = vec_score;
        }

        let mut hits = Vec::with_capacity(combined.len());
        let mut get_stmt = conn.prepare(
            "SELECT id, namespace, title, content, tags_json, importance, embedding_blob, created_at_ms, updated_at_ms
             FROM memories WHERE id = ?1",
        )?;
        for (id, (rrf, lex_score, vec_score)) in combined {
            let mut rows = get_stmt.query(params![id])?;
            if let Some(row) = rows.next()? {
                let entry = row_to_entry(row)?;
                let score = rrf + (entry.importance as f64) * 0.001;
                hits.push(MemorySearchHit {
                    entry,
                    score,
                    lexical_score: lex_score,
                    vector_score: vec_score,
                });
            }
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(limit);
        Ok(hits)
    }
}

/// Built-in `memory_search` (`ReadOnly`) tool backed by [`MemoryStore`].
pub struct MemorySearchTool {
    store: Arc<MemoryStore>,
    default_namespace: Option<String>,
}

impl MemorySearchTool {
    pub fn new(store: Arc<MemoryStore>, default_namespace: Option<String>) -> Self {
        Self {
            store,
            default_namespace,
        }
    }
}

#[async_trait]
impl RuntimeTool for MemorySearchTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "memory_search".to_string(),
            description: "Search persistent local memories using full-text and optional vector hybrid retrieval.".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "namespace": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                },
                "required": ["query"]
            }),
            risk: RiskLevel::ReadOnly,
        }
    }

    async fn execute(&self, args: serde_json::Value) -> Result<serde_json::Value, String> {
        let query = args
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let ns = args
            .get("namespace")
            .and_then(|v| v.as_str())
            .or(self.default_namespace.as_deref());
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| n.clamp(1, 50) as usize)
            .unwrap_or(8);

        let hits = self
            .store
            .search_fts(query, ns, limit)
            .map_err(|e| format!("memory_search failed: {e}"))?;
        let items: Vec<serde_json::Value> = hits
            .into_iter()
            .map(|h| {
                serde_json::json!({
                    "id": h.entry.id,
                    "namespace": h.entry.namespace,
                    "title": h.entry.title,
                    "content": h.entry.content,
                    "tags": h.entry.tags,
                    "score": h.score,
                })
            })
            .collect();
        Ok(serde_json::json!({ "hits": items }))
    }
}

/// Built-in `memory_save` (`Write`) tool backed by [`MemoryStore`].
pub struct MemorySaveTool {
    store: Arc<MemoryStore>,
    default_namespace: String,
}

impl MemorySaveTool {
    pub fn new(store: Arc<MemoryStore>, default_namespace: Option<String>) -> Self {
        Self {
            store,
            default_namespace: default_namespace.unwrap_or_else(|| "default".to_string()),
        }
    }
}

#[async_trait]
impl RuntimeTool for MemorySaveTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "memory_save".to_string(),
            description: "Save or update a persistent local memory entry.".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "title": { "type": "string" },
                    "content": { "type": "string" },
                    "namespace": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "importance": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
                },
                "required": ["id", "title", "content"]
            }),
            risk: RiskLevel::Write,
        }
    }

    async fn execute(&self, args: serde_json::Value) -> Result<serde_json::Value, String> {
        let id = args
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "missing required string `id`".to_string())?;
        let title = args
            .get("title")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing required string `title`".to_string())?;
        let content = args
            .get("content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing required string `content`".to_string())?;
        let namespace = args
            .get("namespace")
            .and_then(|v| v.as_str())
            .unwrap_or(&self.default_namespace)
            .to_string();
        let tags: Vec<String> = args
            .get("tags")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let importance = args
            .get("importance")
            .and_then(|v| v.as_f64())
            .map(|v| v as f32)
            .unwrap_or(0.5);

        let now = now_ms();
        let entry = MemoryEntry {
            id: id.to_string(),
            namespace,
            title: title.to_string(),
            content: content.to_string(),
            tags,
            importance,
            embedding: None,
            created_at_ms: now,
            updated_at_ms: now,
        };
        self.store
            .upsert(&entry)
            .map_err(|e| format!("memory_save failed: {e}"))?;
        Ok(serde_json::json!({ "saved": true, "id": id }))
    }
}

/// Built-in `memory_delete` (`Write`) tool backed by [`MemoryStore`].
pub struct MemoryDeleteTool {
    store: Arc<MemoryStore>,
}

impl MemoryDeleteTool {
    pub fn new(store: Arc<MemoryStore>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl RuntimeTool for MemoryDeleteTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "memory_delete".to_string(),
            description: "Delete a persistent local memory entry by ID.".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" }
                },
                "required": ["id"]
            }),
            risk: RiskLevel::Write,
        }
    }

    async fn execute(&self, args: serde_json::Value) -> Result<serde_json::Value, String> {
        let id = args
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "missing required string `id`".to_string())?;
        let deleted = self
            .store
            .delete(id)
            .map_err(|e| format!("memory_delete failed: {e}"))?;
        Ok(serde_json::json!({ "deleted": deleted, "id": id }))
    }
}

fn row_to_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryEntry> {
    let tags_json: String = row.get(4)?;
    let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
    let importance: f64 = row.get(5)?;
    let emb_blob: Option<Vec<u8>> = row.get(6)?;
    Ok(MemoryEntry {
        id: row.get(0)?,
        namespace: row.get(1)?,
        title: row.get(2)?,
        content: row.get(3)?,
        tags,
        importance: importance as f32,
        embedding: emb_blob.map(|b| decode_f32_le(&b)),
        created_at_ms: row.get(7)?,
        updated_at_ms: row.get(8)?,
    })
}

fn encode_f32_le(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 4);
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn decode_f32_le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&c| f32::from_le_bytes(c))
        .collect()
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f64;
    let mut norm_a = 0.0f64;
    let mut norm_b = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let xf = f64::from(x);
        let yf = f64::from(y);
        dot += xf * yf;
        norm_a += xf * xf;
        norm_b += yf * yf;
    }
    let denom = norm_a.sqrt() * norm_b.sqrt();
    if denom == 0.0 {
        0.0
    } else {
        dot / denom
    }
}

fn sanitize_fts_query(raw: &str) -> Option<String> {
    let tokens: Vec<String> = raw
        .split_whitespace()
        .map(|t| {
            t.chars()
                .filter(|c| c.is_alphanumeric() || *c == '_')
                .collect::<String>()
        })
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\""))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" OR "))
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::ToolRouter;
    use hearth_proto::ToolCallRequest;

    #[test]
    fn memory_store_hybrid_rrf_combines_fts5_cjk_and_cosine_vectors() {
        let store = MemoryStore::open_in_memory().unwrap();
        store
            .upsert(&MemoryEntry {
                id: "m_rust".into(),
                namespace: "proj".into(),
                title: "Hearth Zero-IO Core".into(),
                content: "Sans-IO Rust state machine with deterministic SSE replay.".into(),
                tags: vec!["rust".into(), "architecture".into()],
                importance: 0.9,
                embedding: Some(vec![0.9, 0.1, 0.0]),
                created_at_ms: 1000,
                updated_at_ms: 1000,
            })
            .unwrap();
        store
            .upsert(&MemoryEntry {
                id: "m_semantic".into(),
                namespace: "proj".into(),
                title: "Mobile FFI Footprint".into(),
                content: "Avoid async runtime bloat on Android and iOS targets.".into(),
                tags: vec!["mobile".into()],
                importance: 0.7,
                embedding: Some(vec![0.0, 0.95, 0.05]),
                created_at_ms: 1001,
                updated_at_ms: 1001,
            })
            .unwrap();
        store
            .upsert(&MemoryEntry {
                id: "m_cjk".into(),
                namespace: "notes".into(),
                title: "火塘架构笔记".into(),
                content: "本地优先的跨端智能体内核支持断点回滚与分支。".into(),
                tags: vec!["中文".into()],
                importance: 0.8,
                embedding: None,
                created_at_ms: 1002,
                updated_at_ms: 1002,
            })
            .unwrap();

        // 1) Pure FTS5 lexical query scoped to namespace "proj".
        let fts_hits = store.search_fts("deterministic SSE", Some("proj"), 5).unwrap();
        assert_eq!(fts_hits.len(), 1);
        assert_eq!(fts_hits[0].entry.id, "m_rust");

        // 2) CJK substring fallback query.
        let cjk_hits = store.search_fts("断点回滚", Some("notes"), 5).unwrap();
        assert_eq!(cjk_hits.len(), 1);
        assert_eq!(cjk_hits[0].entry.id, "m_cjk");

        // 3) Hybrid RRF: vector closely matches `m_semantic` even without lexical overlap.
        let hybrid_hits = store
            .search_hybrid("nonexistent_keyword", Some(&[0.0, 1.0, 0.0]), Some("proj"), 5)
            .unwrap();
        assert!(!hybrid_hits.is_empty());
        assert_eq!(hybrid_hits[0].entry.id, "m_semantic");
        assert!(hybrid_hits[0].vector_score > 0.9);
    }

    #[tokio::test]
    async fn memory_tools_save_search_and_delete_through_tool_router() {
        let store = Arc::new(MemoryStore::open_in_memory().unwrap());
        let mut router = ToolRouter::new();
        router.register_memory_tools(store, Some("tenon".into()));

        let (save_out, save_err) = router
            .execute(&ToolCallRequest {
                call_id: "c1".into(),
                name: "memory_save".into(),
                arguments: serde_json::json!({
                    "id": "pref_1",
                    "title": "Code Style",
                    "content": "Always run clippy with -D warnings before committing.",
                    "tags": ["workflow"],
                    "importance": 0.9
                }),
                risk: RiskLevel::Write,
            })
            .await;
        assert!(!save_err, "{save_out}");

        let (search_out, search_err) = router
            .execute(&ToolCallRequest {
                call_id: "c2".into(),
                name: "memory_search".into(),
                arguments: serde_json::json!({ "query": "clippy warnings" }),
                risk: RiskLevel::ReadOnly,
            })
            .await;
        assert!(!search_err, "{search_out}");
        assert!(search_out.contains("pref_1"), "{search_out}");

        let (del_out, del_err) = router
            .execute(&ToolCallRequest {
                call_id: "c3".into(),
                name: "memory_delete".into(),
                arguments: serde_json::json!({ "id": "pref_1" }),
                risk: RiskLevel::Write,
            })
            .await;
        assert!(!del_err, "{del_out}");
        assert!(del_out.contains("true"), "{del_out}");
    }
}

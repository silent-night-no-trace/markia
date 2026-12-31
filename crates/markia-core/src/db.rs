use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use chrono::Utc;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use uuid::Uuid;

use crate::error::Result;
use crate::markdown::{parse_markdown, sha256_hex};
use crate::models::{
    BacklinkItem, DocumentMeta, DocumentSummary, ExtractedKeyword, GraphEdge, GraphNode, Heading,
    KeywordSource, KnowledgeGraphData, ParsedDocument, PendingEmbeddingChunk, RelatedNoteItem,
    SearchResult, SyncConflictRecord, SyncStateRecord, TagSummary,
};
use crate::tokenizer::{build_fts_query, tokenize_for_fts, tokenize_title_and_path};
use crate::vector::{
    compute_local_chunk_vector, compute_local_query_vector, QuantizedInt8Vector,
    LOCAL_VECTOR_MODEL_ID,
};

const MAX_POOLED_READERS: usize = 4;
const CURRENT_FTS_VERSION: &str = "2";
const CURRENT_VECTOR_VERSION: &str = "1";

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS documents (
    id               TEXT PRIMARY KEY,
    path             TEXT NOT NULL UNIQUE,
    title            TEXT NOT NULL,
    content_hash     TEXT NOT NULL,
    size_bytes       INTEGER NOT NULL DEFAULT 0,
    disk_mtime_ms    INTEGER NOT NULL DEFAULT 0,
    word_count       INTEGER NOT NULL DEFAULT 0,
    frontmatter_json TEXT,
    excerpt          TEXT,
    created_at_ms    INTEGER NOT NULL,
    updated_at_ms    INTEGER NOT NULL,
    indexed_at_ms    INTEGER NOT NULL,
    is_deleted       INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_documents_updated
    ON documents(updated_at_ms DESC) WHERE is_deleted = 0;

CREATE TABLE IF NOT EXISTS headings (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    doc_id      TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    level       INTEGER NOT NULL CHECK (level BETWEEN 1 AND 6),
    text        TEXT NOT NULL,
    slug        TEXT NOT NULL,
    line_number INTEGER NOT NULL,
    byte_offset INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_headings_doc ON headings(doc_id, line_number);

CREATE TABLE IF NOT EXISTS links (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    source_doc_id    TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    target_raw       TEXT NOT NULL,
    target_norm      TEXT NOT NULL DEFAULT '',
    target_stem_norm TEXT NOT NULL DEFAULT '',
    target_doc_id    TEXT REFERENCES documents(id) ON DELETE SET NULL,
    link_type        TEXT NOT NULL CHECK (link_type IN ('wikilink', 'markdown', 'embed')),
    anchor           TEXT,
    context_snippet  TEXT
);

CREATE INDEX IF NOT EXISTS idx_links_source ON links(source_doc_id);
CREATE INDEX IF NOT EXISTS idx_links_target ON links(target_doc_id);
CREATE INDEX IF NOT EXISTS idx_links_target_raw ON links(target_raw);

CREATE TABLE IF NOT EXISTS tags (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);

CREATE TABLE IF NOT EXISTS document_tags (
    doc_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    source TEXT NOT NULL DEFAULT 'inline' CHECK (source IN ('frontmatter', 'inline')),
    PRIMARY KEY (doc_id, tag_id)
);

CREATE INDEX IF NOT EXISTS idx_document_tags_tag ON document_tags(tag_id);

CREATE TABLE IF NOT EXISTS document_keywords (
    doc_id             TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    keyword            TEXT NOT NULL,
    normalized_keyword TEXT NOT NULL,
    weight             REAL NOT NULL DEFAULT 1.0,
    source             TEXT NOT NULL CHECK (source IN ('manual', 'local_auto', 'ai')),
    updated_at_ms      INTEGER NOT NULL,
    PRIMARY KEY (doc_id, normalized_keyword, source)
);

CREATE INDEX IF NOT EXISTS idx_keywords_norm ON document_keywords(normalized_keyword);
CREATE INDEX IF NOT EXISTS idx_keywords_doc_weight ON document_keywords(doc_id, weight DESC);

CREATE VIRTUAL TABLE IF NOT EXISTS documents_fts USING fts5(
    doc_id UNINDEXED,
    title_tokens,
    keywords_tokens,
    tags_tokens,
    body_tokens,
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TABLE IF NOT EXISTS document_chunks (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    doc_id       TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    chunk_index  INTEGER NOT NULL,
    heading_path TEXT,
    content      TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    UNIQUE (doc_id, chunk_index)
);

CREATE INDEX IF NOT EXISTS idx_chunks_doc ON document_chunks(doc_id);

CREATE TABLE IF NOT EXISTS chunk_embeddings (
    chunk_id      INTEGER PRIMARY KEY REFERENCES document_chunks(id) ON DELETE CASCADE,
    model_id      TEXT NOT NULL,
    dim           INTEGER NOT NULL,
    quantization  TEXT NOT NULL CHECK (quantization IN ('int8', 'f16')),
    scale         REAL NOT NULL DEFAULT 1.0,
    vector_blob   BLOB NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_state (
    path            TEXT PRIMARY KEY,
    file_id         TEXT NOT NULL,
    kind            TEXT NOT NULL CHECK (kind IN ('note', 'attachment')),
    base_hash       TEXT,
    base_deleted    INTEGER NOT NULL DEFAULT 0,
    remote_etag     TEXT,
    remote_revision INTEGER NOT NULL DEFAULT 0,
    sync_status     TEXT NOT NULL DEFAULT 'synced'
                    CHECK (sync_status IN ('synced', 'dirty', 'conflict')),
    last_synced_ms  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_base_blobs (
    path              TEXT PRIMARY KEY REFERENCES sync_state(path) ON DELETE CASCADE,
    content_hash      TEXT NOT NULL,
    content_zstd      BLOB NOT NULL,
    updated_at_ms     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_conflicts (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    original_path      TEXT NOT NULL,
    conflict_copy_path TEXT NOT NULL UNIQUE,
    remote_device_name TEXT NOT NULL,
    detected_at_ms     INTEGER NOT NULL,
    resolved           INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS app_settings (
    key           TEXT PRIMARY KEY,
    value_json    TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS attachment_cache (
    path          TEXT PRIMARY KEY,
    size_bytes    INTEGER NOT NULL DEFAULT 0,
    disk_mtime_ms INTEGER NOT NULL DEFAULT 0,
    content_hash  TEXT NOT NULL
);
"#;

fn lock_unpoisoned<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn normalize_link_keys(target_raw: &str) -> (String, String) {
    let norm = target_raw
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_lowercase();
    let stem = norm
        .rsplit('/')
        .next()
        .unwrap_or(&norm)
        .strip_suffix(".md")
        .unwrap_or(&norm)
        .to_string();
    let norm_no_ext = norm.strip_suffix(".md").unwrap_or(&norm).to_string();
    (norm_no_ext, stem)
}

#[derive(Debug, Clone)]
pub struct DiskStatRecord {
    pub size_bytes: u64,
    pub disk_mtime_ms: i64,
    pub content_hash: String,
}

/// WAL-optimized SQLite connection pool:
/// - 1 serialized writer connection (prevents `SQLITE_BUSY` contention)
/// - Up to 4 concurrent read-only WAL connections so UI search/list/meta queries
///   never block behind background indexing or sync writes.
pub struct DatabasePool {
    db_path: Option<PathBuf>,
    writer: Mutex<Database>,
    readers: Mutex<Vec<Database>>,
}

impl DatabasePool {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        let p = path.as_ref().to_path_buf();
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let writer = Database::open(&p)?;
        Ok(Self {
            db_path: Some(p),
            writer: Mutex::new(writer),
            readers: Mutex::new(Vec::with_capacity(MAX_POOLED_READERS)),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let writer = Database::open_in_memory()?;
        Ok(Self {
            db_path: None,
            writer: Mutex::new(writer),
            readers: Mutex::new(Vec::new()),
        })
    }

    pub fn with_writer<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&mut Database) -> Result<R>,
    {
        let mut guard = lock_unpoisoned(&self.writer);
        f(&mut guard)
    }

    pub fn with_reader<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&Database) -> Result<R>,
    {
        let Some(ref path) = self.db_path else {
            let guard = lock_unpoisoned(&self.writer);
            return f(&guard);
        };

        let reader = {
            let mut pool = lock_unpoisoned(&self.readers);
            pool.pop()
        };

        let conn = match reader {
            Some(existing) => existing,
            None => Database::open_reader(path)?,
        };

        let res = f(&conn);

        {
            let mut pool = lock_unpoisoned(&self.readers);
            if pool.len() < MAX_POOLED_READERS {
                pool.push(conn);
            }
        }

        res
    }
}

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        let conn = Connection::open(path)?;
        let db = Self { conn };
        db.init()?;
        Ok(db)
    }

    pub fn open_reader<P: AsRef<Path>>(path: P) -> Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        conn.execute_batch(
            "PRAGMA query_only = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -4000;
             PRAGMA busy_timeout = 5000;",
        )?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self { conn };
        db.init()?;
        Ok(db)
    }

    fn init(&self) -> Result<()> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -8000;
             PRAGMA busy_timeout = 5000;",
        )?;
        self.conn.execute_batch(SCHEMA_SQL)?;

        // Idempotent forward migrations for existing index DBs
        let _ = self.conn.execute(
            "ALTER TABLE documents ADD COLUMN disk_mtime_ms INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = self.conn.execute(
            "ALTER TABLE links ADD COLUMN target_norm TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = self.conn.execute(
            "ALTER TABLE links ADD COLUMN target_stem_norm TEXT NOT NULL DEFAULT ''",
            [],
        );
        self.conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_links_target_norm ON links(target_norm);
             CREATE INDEX IF NOT EXISTS idx_links_target_stem_norm ON links(target_stem_norm);",
        )?;

        let now = Utc::now().timestamp_millis();
        self.conn.execute(
            "INSERT OR IGNORE INTO app_settings (key, value_json, updated_at_ms) VALUES (?1, ?2, ?3)",
            params!["search.local_keyword_extract", "true", now],
        )?;
        self.conn.execute(
            "INSERT OR IGNORE INTO app_settings (key, value_json, updated_at_ms) VALUES (?1, ?2, ?3)",
            params!["ai.auto_keyword_extract", "false", now],
        )?;
        self.conn.execute(
            "INSERT OR IGNORE INTO app_settings (key, value_json, updated_at_ms) VALUES (?1, ?2, ?3)",
            params!["ai.write_keywords_to_frontmatter", "false", now],
        )?;

        if self.get_setting_json("index.fts_version")?.as_deref() != Some(CURRENT_FTS_VERSION) {
            self.migrate_fts_title_tokens()?;
        }

        if self.get_setting_json("index.vector_version")?.as_deref() != Some(CURRENT_VECTOR_VERSION)
        {
            self.migrate_seed_local_vectors()?;
        }

        Ok(())
    }

    /// Seed baseline `document_chunks` + `local-fh-256` `chunk_embeddings` in-place from SQLite metadata
    /// (`path`, `title`, `excerpt`, `headings`, `keywords`, `tags`) so existing 200+ note index DBs
    /// immediately support Hybrid RRF search and Related Notes in `< 15 ms` without re-reading disk.
    fn migrate_seed_local_vectors(&self) -> Result<()> {
        let missing_docs: Vec<(String, String, String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT d.id, d.path, d.title, COALESCE(d.excerpt, '')
                 FROM documents d
                 WHERE d.is_deleted = 0
                   AND NOT EXISTS (SELECT 1 FROM document_chunks c WHERE c.doc_id = d.id)",
            )?;
            let mapped = stmt.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            mapped.collect::<std::result::Result<Vec<_>, _>>()?
        };

        if !missing_docs.is_empty() {
            let now = Utc::now().timestamp_millis();
            let tx = self.conn.unchecked_transaction()?;
            for (doc_id, path, title, excerpt) in &missing_docs {
                let headings_text: Vec<String> = {
                    let mut hs =
                        tx.prepare("SELECT text FROM headings WHERE doc_id = ?1 ORDER BY line_number ASC")?;
                    let rows = hs.query_map(params![doc_id], |r| r.get(0))?;
                    rows.collect::<std::result::Result<Vec<_>, _>>()?
                };
                let kw_text: Vec<String> = {
                    let mut ks =
                        tx.prepare("SELECT keyword FROM document_keywords WHERE doc_id = ?1")?;
                    let rows = ks.query_map(params![doc_id], |r| r.get(0))?;
                    rows.collect::<std::result::Result<Vec<_>, _>>()?
                };
                let tag_text: Vec<String> = {
                    let mut ts = tx.prepare(
                        "SELECT t.name FROM document_tags dt JOIN tags t ON t.id = dt.tag_id WHERE dt.doc_id = ?1",
                    )?;
                    let rows = ts.query_map(params![doc_id], |r| r.get(0))?;
                    rows.collect::<std::result::Result<Vec<_>, _>>()?
                };

                let h_joined = if headings_text.is_empty() {
                    title.clone()
                } else {
                    headings_text.join(" > ")
                };
                let kw_tags = format!("{} {}", kw_text.join(" "), tag_text.join(" "));
                let body = if excerpt.is_empty() {
                    title.clone()
                } else {
                    excerpt.clone()
                };
                let chash = sha256_hex(&format!("seed:{}:{}:{}", title, h_joined, body));

                tx.execute(
                    "INSERT OR REPLACE INTO document_chunks (doc_id, chunk_index, heading_path, content, content_hash)
                     VALUES (?1, 0, ?2, ?3, ?4)",
                    params![doc_id, h_joined, body, chash],
                )?;
                let chunk_id = tx.last_insert_rowid();
                let qvec = compute_local_chunk_vector(path, title, &h_joined, &kw_tags, &body);
                tx.execute(
                    "INSERT OR REPLACE INTO chunk_embeddings
                     (chunk_id, model_id, dim, quantization, scale, vector_blob, updated_at_ms)
                     VALUES (?1, ?2, ?3, 'int8', ?4, ?5, ?6)",
                    params![
                        chunk_id,
                        LOCAL_VECTOR_MODEL_ID,
                        qvec.dim() as i64,
                        qvec.scale as f64,
                        qvec.to_blob(),
                        now
                    ],
                )?;
            }
            tx.commit()?;
        }
        self.set_setting_json("index.vector_version", CURRENT_VECTOR_VERSION)?;
        Ok(())
    }

    /// Upgrade existing `documents_fts.title_tokens` in-place from `(path, title)` without re-reading disk.
    fn migrate_fts_title_tokens(&self) -> Result<()> {
        let rows: Vec<(String, String, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id, path, title FROM documents WHERE is_deleted = 0")?;
            let mapped = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            mapped.collect::<std::result::Result<Vec<_>, _>>()?
        };
        if !rows.is_empty() {
            let tx = self.conn.unchecked_transaction()?;
            {
                let mut upd =
                    tx.prepare("UPDATE documents_fts SET title_tokens = ?1 WHERE doc_id = ?2")?;
                for (doc_id, path, title) in &rows {
                    let tokens = tokenize_title_and_path(path, title);
                    upd.execute(params![tokens, doc_id])?;
                }
            }
            tx.commit()?;
        }
        self.set_setting_json("index.fts_version", CURRENT_FTS_VERSION)?;
        Ok(())
    }

    pub fn set_setting_json(&self, key: &str, value_json: &str) -> Result<()> {
        let now = Utc::now().timestamp_millis();
        self.conn.execute(
            "INSERT INTO app_settings (key, value_json, updated_at_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
                 value_json = excluded.value_json,
                 updated_at_ms = excluded.updated_at_ms",
            params![key, value_json, now],
        )?;
        Ok(())
    }

    pub fn get_setting_json(&self, key: &str) -> Result<Option<String>> {
        let val = self
            .conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(val)
    }

    pub fn get_setting_bool(&self, key: &str, default: bool) -> Result<bool> {
        let val = self.get_setting_json(key)?;
        Ok(val
            .and_then(|v| serde_json::from_str::<bool>(&v).ok())
            .unwrap_or(default))
    }

    /// Parse and index a Markdown note in a single transaction.
    pub fn index_markdown(&mut self, path: &str, raw_markdown: &str) -> Result<DocumentSummary> {
        self.index_markdown_with_mtime(path, raw_markdown, 0)
    }

    pub fn index_markdown_with_mtime(
        &mut self,
        path: &str,
        raw_markdown: &str,
        disk_mtime_ms: i64,
    ) -> Result<DocumentSummary> {
        let enable_local_kw = self.get_setting_bool("search.local_keyword_extract", true)?;
        let parsed = parse_markdown(path, raw_markdown, enable_local_kw);
        self.upsert_document_with_mtime(&parsed, disk_mtime_ms)
    }

    pub fn upsert_document(&mut self, doc: &ParsedDocument) -> Result<DocumentSummary> {
        self.upsert_document_with_mtime(doc, 0)
    }

    pub fn upsert_document_with_mtime(
        &mut self,
        doc: &ParsedDocument,
        disk_mtime_ms: i64,
    ) -> Result<DocumentSummary> {
        let now = Utc::now().timestamp_millis();
        let effective_updated_ms = if disk_mtime_ms > 0 {
            disk_mtime_ms
        } else {
            now
        };
        let tx = self.conn.transaction()?;

        let existing_id: Option<String> = tx
            .query_row(
                "SELECT id FROM documents WHERE path = ?1",
                params![doc.path],
                |r| r.get(0),
            )
            .optional()?;

        let doc_id = existing_id.unwrap_or_else(|| Uuid::now_v7().to_string());

        tx.execute(
            "INSERT INTO documents (
                id, path, title, content_hash, size_bytes, disk_mtime_ms, word_count,
                frontmatter_json, excerpt, created_at_ms, updated_at_ms, indexed_at_ms, is_deleted
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?10, 0)
            ON CONFLICT(path) DO UPDATE SET
                title = excluded.title,
                content_hash = excluded.content_hash,
                size_bytes = excluded.size_bytes,
                disk_mtime_ms = excluded.disk_mtime_ms,
                word_count = excluded.word_count,
                frontmatter_json = excluded.frontmatter_json,
                excerpt = excluded.excerpt,
                updated_at_ms = excluded.updated_at_ms,
                indexed_at_ms = excluded.indexed_at_ms,
                is_deleted = 0",
            params![
                doc_id,
                doc.path,
                doc.title,
                doc.content_hash,
                doc.size_bytes as i64,
                disk_mtime_ms,
                doc.word_count as i64,
                doc.frontmatter_json,
                doc.excerpt,
                now,
                effective_updated_ms
            ],
        )?;

        tx.execute("DELETE FROM headings WHERE doc_id = ?1", params![doc_id])?;
        for h in &doc.headings {
            tx.execute(
                "INSERT INTO headings (doc_id, level, text, slug, line_number, byte_offset)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    doc_id,
                    h.level as i64,
                    h.text,
                    h.slug,
                    h.line_number as i64,
                    h.byte_offset as i64
                ],
            )?;
        }

        tx.execute("DELETE FROM links WHERE source_doc_id = ?1", params![doc_id])?;
        for link in &doc.links {
            let (target_norm, target_stem_norm) = normalize_link_keys(&link.target_raw);
            let resolved_target_id: Option<String> = tx
                .query_row(
                    "SELECT id FROM documents
                     WHERE is_deleted = 0
                       AND (LOWER(path) = ?1 OR LOWER(path) = ?2 OR LOWER(title) = ?1)
                     LIMIT 1",
                    params![target_norm, format!("{}.md", target_norm)],
                    |r| r.get(0),
                )
                .optional()?;

            tx.execute(
                "INSERT INTO links (
                    source_doc_id, target_raw, target_norm, target_stem_norm,
                    target_doc_id, link_type, anchor, context_snippet
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    doc_id,
                    link.target_raw,
                    target_norm,
                    target_stem_norm,
                    resolved_target_id,
                    link.link_type.as_str(),
                    link.anchor,
                    link.context_snippet
                ],
            )?;
        }

        tx.execute("DELETE FROM document_tags WHERE doc_id = ?1", params![doc_id])?;
        for (tag_name, source) in &doc.tags {
            tx.execute(
                "INSERT OR IGNORE INTO tags (name) VALUES (?1)",
                params![tag_name],
            )?;
            let tag_id: i64 = tx.query_row(
                "SELECT id FROM tags WHERE name = ?1",
                params![tag_name],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO document_tags (doc_id, tag_id, source) VALUES (?1, ?2, ?3)",
                params![doc_id, tag_id, source],
            )?;
        }

        tx.execute(
            "DELETE FROM document_keywords WHERE doc_id = ?1 AND source IN ('manual', 'local_auto')",
            params![doc_id],
        )?;
        for kw in &doc.keywords {
            if kw.source != KeywordSource::Ai {
                tx.execute(
                    "INSERT OR REPLACE INTO document_keywords
                     (doc_id, keyword, normalized_keyword, weight, source, updated_at_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        doc_id,
                        kw.keyword,
                        kw.normalized,
                        kw.weight,
                        kw.source.as_str(),
                        now
                    ],
                )?;
            }
        }

        let all_keywords: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT keyword FROM document_keywords WHERE doc_id = ?1 ORDER BY weight DESC",
            )?;
            let rows = stmt.query_map(params![doc_id], |r| r.get(0))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };

        let title_tokens = tokenize_title_and_path(&doc.path, &doc.title);
        let keywords_tokens = tokenize_for_fts(&all_keywords.join(" "));
        let tags_tokens = tokenize_for_fts(
            &doc.tags
                .iter()
                .map(|(t, _)| t.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        );
        let body_tokens = tokenize_for_fts(&doc.plain_text);

        tx.execute("DELETE FROM documents_fts WHERE doc_id = ?1", params![doc_id])?;
        tx.execute(
            "INSERT INTO documents_fts (doc_id, title_tokens, keywords_tokens, tags_tokens, body_tokens)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![doc_id, title_tokens, keywords_tokens, tags_tokens, body_tokens],
        )?;

        // Upsert semantic `document_chunks` & `chunk_embeddings`, preserving any existing neural `emb:*`
        // embedding whose `content_hash` did not change!
        let existing_neural_by_hash: HashMap<String, (String, i64, f64, Vec<u8>)> = {
            let mut stmt = tx.prepare(
                "SELECT c.content_hash, e.model_id, e.dim, e.scale, e.vector_blob
                 FROM document_chunks c
                 JOIN chunk_embeddings e ON e.chunk_id = c.id
                 WHERE c.doc_id = ?1 AND e.model_id LIKE 'emb:%'",
            )?;
            let rows = stmt.query_map(params![doc_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, f64>(3)?,
                        r.get::<_, Vec<u8>>(4)?,
                    ),
                ))
            })?;
            let mut map = HashMap::new();
            for row in rows {
                let (h, payload) = row?;
                map.insert(h, payload);
            }
            map
        };

        tx.execute("DELETE FROM document_chunks WHERE doc_id = ?1", params![doc_id])?;

        let kw_and_tags_raw = format!(
            "{} {}",
            all_keywords.join(" "),
            doc.tags
                .iter()
                .map(|(t, _)| t.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        );

        for chunk in &doc.chunks {
            tx.execute(
                "INSERT INTO document_chunks (doc_id, chunk_index, heading_path, content, content_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    doc_id,
                    chunk.chunk_index as i64,
                    chunk.heading_path,
                    chunk.content,
                    chunk.content_hash
                ],
            )?;
            let chunk_id = tx.last_insert_rowid();

            if let Some((model_id, dim, scale, blob)) =
                existing_neural_by_hash.get(&chunk.content_hash)
            {
                tx.execute(
                    "INSERT INTO chunk_embeddings
                     (chunk_id, model_id, dim, quantization, scale, vector_blob, updated_at_ms)
                     VALUES (?1, ?2, ?3, 'int8', ?4, ?5, ?6)",
                    params![chunk_id, model_id, dim, scale, blob, now],
                )?;
            } else {
                let qvec = compute_local_chunk_vector(
                    &doc.path,
                    &doc.title,
                    &chunk.heading_path,
                    &kw_and_tags_raw,
                    &chunk.content,
                );
                tx.execute(
                    "INSERT INTO chunk_embeddings
                     (chunk_id, model_id, dim, quantization, scale, vector_blob, updated_at_ms)
                     VALUES (?1, ?2, ?3, 'int8', ?4, ?5, ?6)",
                    params![
                        chunk_id,
                        LOCAL_VECTOR_MODEL_ID,
                        qvec.dim() as i64,
                        qvec.scale as f64,
                        qvec.to_blob(),
                        now
                    ],
                )?;
            }
        }

        tx.commit()?;

        Ok(DocumentSummary {
            id: doc_id,
            path: doc.path.clone(),
            title: doc.title.clone(),
            excerpt: doc.excerpt.clone(),
            word_count: doc.word_count as i64,
            updated_at_ms: effective_updated_ms,
        })
    }

    pub fn touch_disk_mtime(&self, path: &str, disk_mtime_ms: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE documents SET disk_mtime_ms = ?2 WHERE path = ?1 AND is_deleted = 0",
            params![path, disk_mtime_ms],
        )?;
        Ok(())
    }

    /// Load lightweight `(size_bytes, disk_mtime_ms, content_hash)` map in 1 SQL query
    /// for O(1) incremental directory scanning and sync planning without reading unchanged files.
    pub fn list_disk_stat_index(&self) -> Result<HashMap<String, DiskStatRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, size_bytes, disk_mtime_ms, content_hash
             FROM documents
             WHERE is_deleted = 0",
        )?;
        let rows = stmt.query_map([], |r| {
            let path: String = r.get(0)?;
            let size: i64 = r.get(1)?;
            let mtime: i64 = r.get(2)?;
            let hash: String = r.get(3)?;
            Ok((
                path,
                DiskStatRecord {
                    size_bytes: size.max(0) as u64,
                    disk_mtime_ms: mtime,
                    content_hash: hash,
                },
            ))
        })?;

        let mut map = HashMap::new();
        for row in rows {
            let (p, rec) = row?;
            map.insert(p, rec);
        }
        Ok(map)
    }

    pub fn list_attachment_stat_index(&self) -> Result<HashMap<String, DiskStatRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, size_bytes, disk_mtime_ms, content_hash FROM attachment_cache",
        )?;
        let rows = stmt.query_map([], |r| {
            let path: String = r.get(0)?;
            let size: i64 = r.get(1)?;
            let mtime: i64 = r.get(2)?;
            let hash: String = r.get(3)?;
            Ok((
                path,
                DiskStatRecord {
                    size_bytes: size.max(0) as u64,
                    disk_mtime_ms: mtime,
                    content_hash: hash,
                },
            ))
        })?;
        let mut map = HashMap::new();
        for row in rows {
            let (p, rec) = row?;
            map.insert(p, rec);
        }
        Ok(map)
    }

    pub fn upsert_attachment_stat(
        &self,
        path: &str,
        size_bytes: u64,
        disk_mtime_ms: i64,
        content_hash: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO attachment_cache (path, size_bytes, disk_mtime_ms, content_hash)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(path) DO UPDATE SET
                 size_bytes = excluded.size_bytes,
                 disk_mtime_ms = excluded.disk_mtime_ms,
                 content_hash = excluded.content_hash",
            params![path, size_bytes as i64, disk_mtime_ms, content_hash],
        )?;
        Ok(())
    }

    pub fn remove_attachment_stat(&self, path: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM attachment_cache WHERE path = ?1",
            params![path],
        )?;
        Ok(())
    }

    /// Rebind an attachment's Vault-relative path on rename/move (including sibling `.assets` folder
    /// migrations), updating `attachment_cache` and carrying forward `sync_state.file_id`.
    pub fn rebind_attachment_path(
        &mut self,
        old_path: &str,
        new_path: &str,
        size_bytes: u64,
        disk_mtime_ms: i64,
        content_hash: &str,
    ) -> Result<()> {
        if old_path == new_path {
            self.upsert_attachment_stat(new_path, size_bytes, disk_mtime_ms, content_hash)?;
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM attachment_cache WHERE path = ?1", params![old_path])?;
        tx.execute(
            "INSERT INTO attachment_cache (path, size_bytes, disk_mtime_ms, content_hash)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(path) DO UPDATE SET
                 size_bytes = excluded.size_bytes,
                 disk_mtime_ms = excluded.disk_mtime_ms,
                 content_hash = excluded.content_hash",
            params![new_path, size_bytes as i64, disk_mtime_ms, content_hash],
        )?;

        let sync_row: Option<(String, String, Option<String>, i64)> = tx
            .query_row(
                "SELECT file_id, kind, base_hash, base_deleted FROM sync_state WHERE path = ?1",
                params![old_path],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        if let Some((file_id, kind, base_hash, base_deleted)) = sync_row {
            let now = Utc::now().timestamp_millis();
            if base_hash.is_none() || base_deleted != 0 {
                tx.execute("DELETE FROM sync_state WHERE path = ?1", params![old_path])?;
            }
            tx.execute(
                "INSERT INTO sync_state (
                    path, file_id, kind, base_hash, base_deleted, remote_etag,
                    remote_revision, sync_status, last_synced_ms
                 ) VALUES (?1, ?2, ?3, NULL, 0, NULL, 0, 'dirty', ?4)
                 ON CONFLICT(path) DO UPDATE SET
                    file_id = excluded.file_id,
                    sync_status = 'dirty'",
                params![new_path, file_id, kind, now],
            )?;
        }

        tx.execute(
            "UPDATE sync_conflicts SET original_path = ?2 WHERE original_path = ?1 AND resolved = 0",
            params![old_path, new_path],
        )?;
        tx.execute(
            "UPDATE sync_conflicts SET conflict_copy_path = ?2 WHERE conflict_copy_path = ?1 AND resolved = 0",
            params![old_path, new_path],
        )?;

        tx.commit()?;
        Ok(())
    }

    /// Rebind an existing document's logical path on rename/move, preserving its stable
    /// `documents.id` (UUID v7) and carrying forward `sync_state.file_id` while keeping
    /// any previously synced `old_path` entry intact so remote emits a clean tombstone.
    pub fn rebind_document_path(&mut self, old_path: &str, new_path: &str) -> Result<bool> {
        if old_path == new_path {
            return Ok(true);
        }
        let tx = self.conn.transaction()?;
        let doc_row: Option<(String, String)> = tx
            .query_row(
                "SELECT id, title FROM documents WHERE path = ?1 AND is_deleted = 0",
                params![old_path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((doc_id, doc_title)) = doc_row else {
            return Ok(false);
        };

        // Clear any stale soft-deleted row occupying `new_path`
        tx.execute(
            "DELETE FROM documents WHERE path = ?1 AND is_deleted = 1",
            params![new_path],
        )?;

        let active_collision: Option<String> = tx
            .query_row(
                "SELECT id FROM documents WHERE path = ?1 AND is_deleted = 0",
                params![new_path],
                |r| r.get(0),
            )
            .optional()?;
        if active_collision.is_some() {
            return Ok(false);
        }

        tx.execute(
            "UPDATE documents SET path = ?2 WHERE id = ?1",
            params![doc_id, new_path],
        )?;
        let updated_title_tokens = tokenize_title_and_path(new_path, &doc_title);
        tx.execute(
            "UPDATE documents_fts SET title_tokens = ?1 WHERE doc_id = ?2",
            params![updated_title_tokens, doc_id],
        )?;

        let sync_row: Option<(String, String, Option<String>, i64)> = tx
            .query_row(
                "SELECT file_id, kind, base_hash, base_deleted FROM sync_state WHERE path = ?1",
                params![old_path],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        if let Some((file_id, kind, base_hash, base_deleted)) = sync_row {
            let now = Utc::now().timestamp_millis();
            if base_hash.is_none() || base_deleted != 0 {
                tx.execute("DELETE FROM sync_state WHERE path = ?1", params![old_path])?;
            }
            tx.execute(
                "INSERT INTO sync_state (
                    path, file_id, kind, base_hash, base_deleted, remote_etag,
                    remote_revision, sync_status, last_synced_ms
                 ) VALUES (?1, ?2, ?3, NULL, 0, NULL, 0, 'dirty', ?4)
                 ON CONFLICT(path) DO UPDATE SET
                    file_id = excluded.file_id,
                    sync_status = 'dirty'",
                params![new_path, file_id, kind, now],
            )?;
        }

        tx.execute(
            "UPDATE sync_conflicts SET original_path = ?2 WHERE original_path = ?1 AND resolved = 0",
            params![old_path, new_path],
        )?;
        tx.execute(
            "UPDATE sync_conflicts SET conflict_copy_path = ?2 WHERE conflict_copy_path = ?1 AND resolved = 0",
            params![old_path, new_path],
        )?;

        tx.commit()?;
        Ok(true)
    }

    pub fn search(&self, raw_query: &str, limit: usize) -> Result<Vec<SearchResult>> {
        let trimmed = raw_query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let q_lower = trimmed.to_lowercase();
        let q_with_ext = if q_lower.ends_with(".md") {
            q_lower.clone()
        } else {
            format!("{}.md", q_lower)
        };
        let q_stem = q_lower.strip_suffix(".md").unwrap_or(&q_lower);

        let mut results = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        if let Some(fts_query) = build_fts_query(trimmed) {
            let mut stmt = self.conn.prepare(
                "SELECT
                    d.id,
                    d.path,
                    d.title,
                    COALESCE(d.excerpt, ''),
                    (
                        bm25(documents_fts, 0.0, 10.0, 6.0, 4.0, 1.0)
                        + CASE
                            WHEN LOWER(d.path) = ?3 OR LOWER(d.path) = ?4 THEN -200.0
                            WHEN INSTR(LOWER(d.path), ?5) > 0 THEN -30.0
                            ELSE 0.0
                          END
                    ) AS rank_score
                 FROM documents_fts
                 JOIN documents d ON d.id = documents_fts.doc_id
                 WHERE documents_fts MATCH ?1
                   AND d.is_deleted = 0
                 ORDER BY rank_score ASC
                 LIMIT ?2",
            )?;

            let rows = stmt.query_map(
                params![fts_query, limit as i64, q_lower, q_with_ext, q_stem],
                |r| {
                    Ok(SearchResult {
                        id: r.get(0)?,
                        path: r.get(1)?,
                        title: r.get(2)?,
                        excerpt: r.get(3)?,
                        rank_score: r.get(4)?,
                    })
                },
            )?;

            for row in rows {
                let item = row?;
                seen_ids.insert(item.id.clone());
                results.push(item);
            }
        }

        // Substring fallback on filename/path & title (handles mid-word substrings like "ecurity")
        if results.len() < limit && !q_stem.is_empty() {
            let fetch_cap = (limit - results.len()) + seen_ids.len();
            let mut fb_stmt = self.conn.prepare(
                "SELECT
                    id,
                    path,
                    title,
                    COALESCE(excerpt, ''),
                    CASE
                        WHEN LOWER(path) = ?1 OR LOWER(path) = ?2 THEN -150.0
                        WHEN INSTR(LOWER(path), ?3) > 0 THEN -20.0
                        ELSE -5.0
                    END AS rank_score
                 FROM documents
                 WHERE is_deleted = 0
                   AND (INSTR(LOWER(path), ?3) > 0 OR INSTR(LOWER(title), ?3) > 0)
                 ORDER BY rank_score ASC, updated_at_ms DESC
                 LIMIT ?4",
            )?;
            let fb_rows = fb_stmt.query_map(
                params![q_lower, q_with_ext, q_stem, fetch_cap as i64],
                |r| {
                    Ok(SearchResult {
                        id: r.get(0)?,
                        path: r.get(1)?,
                        title: r.get(2)?,
                        excerpt: r.get(3)?,
                        rank_score: r.get(4)?,
                    })
                },
            )?;
            for row in fb_rows {
                if results.len() >= limit {
                    break;
                }
                let item = row?;
                if seen_ids.insert(item.id.clone()) {
                    results.push(item);
                }
            }
        }

        results.sort_by(|a, b| {
            a.rank_score
                .partial_cmp(&b.rank_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        results.truncate(limit);
        Ok(results)
    }

    pub fn count_documents(&self) -> Result<i64> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM documents WHERE is_deleted = 0",
            [],
            |r| r.get(0),
        )?;
        Ok(count)
    }

    pub fn get_document_hash(&self, path: &str) -> Result<Option<String>> {
        let hash = self
            .conn
            .query_row(
                "SELECT content_hash FROM documents WHERE path = ?1 AND is_deleted = 0",
                params![path],
                |r| r.get(0),
            )
            .optional()?;
        Ok(hash)
    }

    pub fn list_active_paths(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path FROM documents WHERE is_deleted = 0")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn mark_deleted_by_path(&mut self, path: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        let doc_id: Option<String> = tx
            .query_row(
                "SELECT id FROM documents WHERE path = ?1",
                params![path],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = doc_id {
            tx.execute(
                "UPDATE documents SET is_deleted = 1 WHERE id = ?1",
                params![id],
            )?;
            tx.execute("DELETE FROM documents_fts WHERE doc_id = ?1", params![id])?;
            tx.execute("DELETE FROM document_chunks WHERE doc_id = ?1", params![id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_documents(&self) -> Result<Vec<DocumentSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, path, title, COALESCE(excerpt, ''), word_count, updated_at_ms
             FROM documents
             WHERE is_deleted = 0
             ORDER BY updated_at_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(DocumentSummary {
                id: r.get(0)?,
                path: r.get(1)?,
                title: r.get(2)?,
                excerpt: r.get(3)?,
                word_count: r.get(4)?,
                updated_at_ms: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_document_meta(&self, path: &str) -> Result<Option<DocumentMeta>> {
        let row: Option<(String, String, i64)> = self
            .conn
            .query_row(
                "SELECT id, title, word_count FROM documents WHERE path = ?1 AND is_deleted = 0",
                params![path],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        let Some((doc_id, title, word_count)) = row else {
            return Ok(None);
        };

        let mut h_stmt = self.conn.prepare(
            "SELECT level, text, slug, line_number, byte_offset
             FROM headings WHERE doc_id = ?1 ORDER BY line_number ASC",
        )?;
        let headings = h_stmt
            .query_map(params![doc_id], |r| {
                Ok(Heading {
                    level: r.get::<_, i64>(0)? as u8,
                    text: r.get(1)?,
                    slug: r.get(2)?,
                    line_number: r.get::<_, i64>(3)? as usize,
                    byte_offset: r.get::<_, i64>(4)? as usize,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut kw_stmt = self.conn.prepare(
            "SELECT keyword, normalized_keyword, weight, source
             FROM document_keywords WHERE doc_id = ?1 ORDER BY weight DESC, keyword ASC",
        )?;
        let keywords = kw_stmt
            .query_map(params![doc_id], |r| {
                let src: String = r.get(3)?;
                Ok(ExtractedKeyword {
                    keyword: r.get(0)?,
                    normalized: r.get(1)?,
                    weight: r.get(2)?,
                    source: KeywordSource::from_db(&src),
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let title_norm = title.trim().to_lowercase();
        let path_no_ext_norm = path
            .strip_suffix(".md")
            .unwrap_or(path)
            .trim()
            .to_lowercase();
        let stem_norm = path_no_ext_norm
            .rsplit('/')
            .next()
            .unwrap_or(&path_no_ext_norm)
            .to_string();

        // Uses indexed `target_doc_id`, `target_norm`, and `target_stem_norm` (no `LOWER(col)` full scan!)
        let mut bl_stmt = self.conn.prepare(
            "SELECT DISTINCT d.id, d.path, d.title, COALESCE(l.context_snippet, '')
             FROM links l
             JOIN documents d ON d.id = l.source_doc_id
             WHERE d.is_deleted = 0
               AND l.source_doc_id != ?1
               AND (
                   l.target_doc_id = ?1
                   OR l.target_norm = ?2
                   OR l.target_norm = ?3
                   OR l.target_stem_norm = ?4
               )",
        )?;
        let backlinks = bl_stmt
            .query_map(
                params![doc_id, title_norm, path_no_ext_norm, stem_norm],
                |r| {
                    Ok(BacklinkItem {
                        source_doc_id: r.get(0)?,
                        source_path: r.get(1)?,
                        source_title: r.get(2)?,
                        context_snippet: r.get(3)?,
                    })
                },
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut tag_stmt = self.conn.prepare(
            "SELECT t.name
             FROM document_tags dt
             JOIN tags t ON t.id = dt.tag_id
             WHERE dt.doc_id = ?1
             ORDER BY t.name ASC",
        )?;
        let tags = tag_stmt
            .query_map(params![doc_id], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let related_notes =
            self.compute_related_notes_internal(&doc_id, path, &title, &keywords, &tags, &backlinks, 5)?;

        Ok(Some(DocumentMeta {
            id: doc_id,
            path: path.to_string(),
            title,
            word_count,
            tags,
            headings,
            keywords,
            backlinks,
            related_notes,
        }))
    }

    pub fn list_sync_states(&self) -> Result<Vec<SyncStateRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, file_id, kind, base_hash, base_deleted, remote_etag,
                    remote_revision, sync_status, last_synced_ms
             FROM sync_state",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SyncStateRecord {
                path: r.get(0)?,
                file_id: r.get(1)?,
                kind: r.get(2)?,
                base_hash: r.get(3)?,
                base_deleted: r.get::<_, i64>(4)? != 0,
                remote_etag: r.get(5)?,
                remote_revision: r.get::<_, i64>(6)? as u64,
                sync_status: r.get(7)?,
                last_synced_ms: r.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_sync_state(&self, rec: &SyncStateRecord) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sync_state (
                path, file_id, kind, base_hash, base_deleted, remote_etag,
                remote_revision, sync_status, last_synced_ms
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(path) DO UPDATE SET
                file_id = excluded.file_id,
                kind = excluded.kind,
                base_hash = excluded.base_hash,
                base_deleted = excluded.base_deleted,
                remote_etag = excluded.remote_etag,
                remote_revision = excluded.remote_revision,
                sync_status = excluded.sync_status,
                last_synced_ms = excluded.last_synced_ms",
            params![
                rec.path,
                rec.file_id,
                rec.kind,
                rec.base_hash,
                if rec.base_deleted { 1 } else { 0 },
                rec.remote_etag,
                rec.remote_revision as i64,
                rec.sync_status,
                rec.last_synced_ms
            ],
        )?;
        Ok(())
    }

    /// Commit multiple `sync_state` and compressed `sync_base_blobs` updates in a single SQLite transaction.
    pub fn commit_sync_batch(
        &mut self,
        updates: &[(SyncStateRecord, Option<Vec<u8>>)],
    ) -> Result<()> {
        if updates.is_empty() {
            return Ok(());
        }
        let now = Utc::now().timestamp_millis();
        let tx = self.conn.transaction()?;
        for (rec, compressed_opt) in updates {
            tx.execute(
                "INSERT INTO sync_state (
                    path, file_id, kind, base_hash, base_deleted, remote_etag,
                    remote_revision, sync_status, last_synced_ms
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                ON CONFLICT(path) DO UPDATE SET
                    file_id = excluded.file_id,
                    kind = excluded.kind,
                    base_hash = excluded.base_hash,
                    base_deleted = excluded.base_deleted,
                    remote_etag = excluded.remote_etag,
                    remote_revision = excluded.remote_revision,
                    sync_status = excluded.sync_status,
                    last_synced_ms = excluded.last_synced_ms",
                params![
                    rec.path,
                    rec.file_id,
                    rec.kind,
                    rec.base_hash,
                    if rec.base_deleted { 1 } else { 0 },
                    rec.remote_etag,
                    rec.remote_revision as i64,
                    rec.sync_status,
                    rec.last_synced_ms
                ],
            )?;

            if rec.base_deleted {
                tx.execute(
                    "DELETE FROM sync_base_blobs WHERE path = ?1",
                    params![rec.path],
                )?;
            } else if let Some(blob) = compressed_opt {
                let hash = rec.base_hash.as_deref().unwrap_or("");
                tx.execute(
                    "INSERT INTO sync_base_blobs (path, content_hash, content_zstd, updated_at_ms)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(path) DO UPDATE SET
                         content_hash = excluded.content_hash,
                         content_zstd = excluded.content_zstd,
                         updated_at_ms = excluded.updated_at_ms",
                    params![rec.path, hash, blob, now],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_sync_base_blob(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let blob = self
            .conn
            .query_row(
                "SELECT content_zstd FROM sync_base_blobs WHERE path = ?1",
                params![path],
                |r| r.get(0),
            )
            .optional()?;
        Ok(blob)
    }

    pub fn upsert_sync_base_blob(
        &self,
        path: &str,
        content_hash: &str,
        content_zstd: &[u8],
    ) -> Result<()> {
        let now = Utc::now().timestamp_millis();
        self.conn.execute(
            "INSERT INTO sync_base_blobs (path, content_hash, content_zstd, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(path) DO UPDATE SET
                 content_hash = excluded.content_hash,
                 content_zstd = excluded.content_zstd,
                 updated_at_ms = excluded.updated_at_ms",
            params![path, content_hash, content_zstd, now],
        )?;
        Ok(())
    }

    pub fn record_sync_conflict(
        &self,
        original_path: &str,
        conflict_copy_path: &str,
        remote_device_name: &str,
    ) -> Result<()> {
        let now = Utc::now().timestamp_millis();
        self.conn.execute(
            "INSERT OR IGNORE INTO sync_conflicts
             (original_path, conflict_copy_path, remote_device_name, detected_at_ms, resolved)
             VALUES (?1, ?2, ?3, ?4, 0)",
            params![original_path, conflict_copy_path, remote_device_name, now],
        )?;
        Ok(())
    }

    pub fn list_unresolved_conflicts(&self) -> Result<Vec<SyncConflictRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, original_path, conflict_copy_path, remote_device_name, detected_at_ms, resolved
             FROM sync_conflicts
             WHERE resolved = 0
             ORDER BY detected_at_ms DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SyncConflictRecord {
                id: r.get(0)?,
                original_path: r.get(1)?,
                conflict_copy_path: r.get(2)?,
                remote_device_name: r.get(3)?,
                detected_at_ms: r.get(4)?,
                resolved: r.get::<_, i64>(5)? != 0,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn resolve_sync_conflict(&self, id: i64) -> Result<()> {
        let orig_opt: Option<String> = self
            .conn
            .query_row(
                "SELECT original_path FROM sync_conflicts WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        self.conn.execute(
            "UPDATE sync_conflicts SET resolved = 1 WHERE id = ?1",
            params![id],
        )?;
        if let Some(orig) = orig_opt {
            let remaining: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM sync_conflicts WHERE original_path = ?1 AND resolved = 0",
                params![orig],
                |r| r.get(0),
            )?;
            if remaining == 0 {
                self.conn.execute(
                    "UPDATE sync_state SET sync_status = 'dirty' WHERE path = ?1 AND sync_status = 'conflict'",
                    params![orig],
                )?;
            }
        }
        Ok(())
    }

    pub fn get_sync_conflict(&self, id: i64) -> Result<Option<SyncConflictRecord>> {
        let rec = self
            .conn
            .query_row(
                "SELECT id, original_path, conflict_copy_path, remote_device_name, detected_at_ms, resolved
                 FROM sync_conflicts
                 WHERE id = ?1",
                params![id],
                |r| {
                    Ok(SyncConflictRecord {
                        id: r.get(0)?,
                        original_path: r.get(1)?,
                        conflict_copy_path: r.get(2)?,
                        remote_device_name: r.get(3)?,
                        detected_at_ms: r.get(4)?,
                        resolved: r.get::<_, i64>(5)? != 0,
                    })
                },
            )
            .optional()?;
        Ok(rec)
    }

    /// Replace AI-extracted keywords (`source = 'ai'`, weight = 2.0) for a document
    /// without touching `manual` or `local_auto` keywords, then refresh FTS5 `keywords_tokens`.
    pub fn save_ai_keywords(&mut self, path: &str, keywords: &[String]) -> Result<()> {
        let now = Utc::now().timestamp_millis();
        let tx = self.conn.transaction()?;

        let doc_id: Option<String> = tx
            .query_row(
                "SELECT id FROM documents WHERE path = ?1 AND is_deleted = 0",
                params![path],
                |r| r.get(0),
            )
            .optional()?;

        let Some(doc_id) = doc_id else {
            return Ok(());
        };

        tx.execute(
            "DELETE FROM document_keywords WHERE doc_id = ?1 AND source = 'ai'",
            params![doc_id],
        )?;

        for kw in keywords {
            let trimmed = kw.trim();
            let norm = trimmed.to_lowercase();
            if norm.chars().count() < 2 {
                continue;
            }
            tx.execute(
                "INSERT OR REPLACE INTO document_keywords
                 (doc_id, keyword, normalized_keyword, weight, source, updated_at_ms)
                 VALUES (?1, ?2, ?3, 2.0, 'ai', ?4)",
                params![doc_id, trimmed, norm, now],
            )?;
        }

        let all_keywords: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT keyword FROM document_keywords WHERE doc_id = ?1 ORDER BY weight DESC",
            )?;
            let rows = stmt.query_map(params![doc_id], |r| r.get(0))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let keywords_tokens = tokenize_for_fts(&all_keywords.join(" "));

        let existing_fts: Option<(String, String, String)> = tx
            .query_row(
                "SELECT title_tokens, tags_tokens, body_tokens FROM documents_fts WHERE doc_id = ?1",
                params![doc_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        if let Some((title_tokens, tags_tokens, body_tokens)) = existing_fts {
            tx.execute("DELETE FROM documents_fts WHERE doc_id = ?1", params![doc_id])?;
            tx.execute(
                "INSERT INTO documents_fts (doc_id, title_tokens, keywords_tokens, tags_tokens, body_tokens)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![doc_id, title_tokens, keywords_tokens, tags_tokens, body_tokens],
            )?;
        }

        tx.commit()?;
        Ok(())
    }

    /// Merge AI-suggested tags into `tags` + `document_tags` and refresh FTS5 `tags_tokens`.
    pub fn save_ai_tags(&mut self, path: &str, suggested_tags: &[String]) -> Result<Vec<String>> {
        let tx = self.conn.transaction()?;
        let doc_id: Option<String> = tx
            .query_row(
                "SELECT id FROM documents WHERE path = ?1 AND is_deleted = 0",
                params![path],
                |r| r.get(0),
            )
            .optional()?;
        let Some(doc_id) = doc_id else {
            return Ok(Vec::new());
        };

        for raw_tag in suggested_tags {
            let clean = raw_tag.trim().trim_start_matches('#').trim();
            if clean.is_empty() || clean.chars().count() > 28 {
                continue;
            }
            tx.execute(
                "INSERT OR IGNORE INTO tags (name) VALUES (?1)",
                params![clean],
            )?;
            let tag_id: i64 = tx.query_row(
                "SELECT id FROM tags WHERE name = ?1 COLLATE NOCASE",
                params![clean],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO document_tags (doc_id, tag_id, source) VALUES (?1, ?2, 'frontmatter')",
                params![doc_id, tag_id],
            )?;
        }

        let all_tags: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT t.name FROM document_tags dt JOIN tags t ON t.id = dt.tag_id WHERE dt.doc_id = ?1 ORDER BY t.name ASC",
            )?;
            let rows = stmt.query_map(params![doc_id], |r| r.get(0))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let tags_tokens = tokenize_for_fts(&all_tags.join(" "));

        let existing_fts: Option<(String, String, String)> = tx
            .query_row(
                "SELECT title_tokens, keywords_tokens, body_tokens FROM documents_fts WHERE doc_id = ?1",
                params![doc_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        if let Some((title_tokens, keywords_tokens, body_tokens)) = existing_fts {
            tx.execute("DELETE FROM documents_fts WHERE doc_id = ?1", params![doc_id])?;
            tx.execute(
                "INSERT INTO documents_fts (doc_id, title_tokens, keywords_tokens, tags_tokens, body_tokens)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![doc_id, title_tokens, keywords_tokens, tags_tokens, body_tokens],
            )?;
        }

        tx.commit()?;
        Ok(all_tags)
    }

    /// Scan `chunk_embeddings` in memory (`int8` dot-product cosine similarity) for a given `model_id`,
    /// returning top matching documents sorted by maximum chunk cosine similarity.
    pub fn vector_search_by_model(
        &self,
        model_id: &str,
        query_vec: &QuantizedInt8Vector,
        exclude_doc_id: Option<&str>,
        min_cosine: f32,
        limit: usize,
    ) -> Result<Vec<(SearchResult, f32)>> {
        if limit == 0 || query_vec.data.is_empty() {
            return Ok(Vec::new());
        }

        let mut stmt = self.conn.prepare(
            "SELECT d.id, d.path, d.title, COALESCE(d.excerpt, ''), e.vector_blob
             FROM chunk_embeddings e
             JOIN document_chunks c ON c.id = e.chunk_id
             JOIN documents d ON d.id = c.doc_id
             WHERE d.is_deleted = 0
               AND e.model_id = ?1
               AND e.dim = ?2",
        )?;

        let rows = stmt.query_map(params![model_id, query_vec.dim() as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Vec<u8>>(4)?,
            ))
        })?;

        let mut best_by_doc: HashMap<String, (String, String, String, f32)> = HashMap::new();
        for row in rows {
            let (doc_id, path, title, excerpt, blob) = row?;
            if exclude_doc_id == Some(doc_id.as_str()) {
                continue;
            }
            let other_i8: Vec<i8> = blob.into_iter().map(|b| b as i8).collect();
            let sim = query_vec.cosine_similarity_slice(&other_i8);
            if sim < min_cosine {
                continue;
            }
            match best_by_doc.get_mut(&doc_id) {
                Some(entry) => {
                    if sim > entry.3 {
                        entry.3 = sim;
                    }
                }
                None => {
                    best_by_doc.insert(doc_id, (path, title, excerpt, sim));
                }
            }
        }

        let mut scored: Vec<(SearchResult, f32)> = best_by_doc
            .into_iter()
            .map(|(id, (path, title, excerpt, sim))| {
                (
                    SearchResult {
                        id,
                        path,
                        title,
                        excerpt,
                        rank_score: -(sim as f64),
                    },
                    sim,
                )
            })
            .collect();

        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(limit);
        Ok(scored)
    }

    /// Hybrid Search combining lexical SQLite FTS5 (`bm25` + filename exact/substring boost)
    /// and quantized `int8` vector cosine similarity via Reciprocal Rank Fusion (`k = 60.0`).
    ///
    /// Automatically computes the zero-config offline `local-fh-256` query vector and optionally
    /// incorporates a BYOK/Ollama neural embedding query vector `(model_id, vec)` when provided.
    pub fn hybrid_search(
        &self,
        raw_query: &str,
        neural_query: Option<(&str, &QuantizedInt8Vector)>,
        limit: usize,
    ) -> Result<Vec<SearchResult>> {
        let trimmed = raw_query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let candidate_cap = (limit * 2).max(24);
        let fts_hits = self.search(trimmed, candidate_cap)?;

        let local_qvec = compute_local_query_vector(trimmed);
        // Zero-mean 256-dim signed projections have random noise std ~ 1/sqrt(256) = 0.0625,
        // so 0.12 (~2 sigma) captures multi-concept partial matches cleanly while rejecting noise.
        let local_vec_hits = self.vector_search_by_model(
            LOCAL_VECTOR_MODEL_ID,
            &local_qvec,
            None,
            0.12,
            candidate_cap,
        )?;

        let neural_vec_hits = if let Some((model_id, qvec)) = neural_query {
            self.vector_search_by_model(model_id, qvec, None, 0.25, candidate_cap)?
        } else {
            Vec::new()
        };

        const RRF_K: f64 = 60.0;
        let q_lower = trimmed.to_lowercase();
        let q_ext = if q_lower.ends_with(".md") {
            q_lower.clone()
        } else {
            format!("{}.md", q_lower)
        };

        let mut fused: HashMap<String, (SearchResult, f64)> = HashMap::new();

        for (rank, item) in fts_hits.into_iter().enumerate() {
            let exact_bonus = if item.path.to_lowercase() == q_lower
                || item.path.to_lowercase() == q_ext
            {
                2.0
            } else {
                0.0
            };
            let score = 1.15 / (RRF_K + (rank + 1) as f64) + exact_bonus;
            fused.insert(item.id.clone(), (item, score));
        }

        for (rank, (item, sim)) in local_vec_hits.into_iter().enumerate() {
            let rrf = (0.75 * (sim as f64).max(0.0)) / (RRF_K + (rank + 1) as f64);
            match fused.get_mut(&item.id) {
                Some((_, s)) => *s += rrf,
                None => {
                    fused.insert(item.id.clone(), (item, rrf));
                }
            }
        }

        for (rank, (item, sim)) in neural_vec_hits.into_iter().enumerate() {
            let rrf = (1.05 * (sim as f64).max(0.0)) / (RRF_K + (rank + 1) as f64);
            match fused.get_mut(&item.id) {
                Some((_, s)) => *s += rrf,
                None => {
                    fused.insert(item.id.clone(), (item, rrf));
                }
            }
        }

        let mut out: Vec<SearchResult> = fused
            .into_values()
            .map(|(mut item, rrf_score)| {
                // Keep Markia convention where smaller (more negative) `rank_score` means higher relevance
                item.rank_score = -rrf_score;
                item
            })
            .collect();

        out.sort_by(|a, b| {
            a.rank_score
                .partial_cmp(&b.rank_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        out.truncate(limit);
        Ok(out)
    }

    fn compute_related_notes_internal(
        &self,
        doc_id: &str,
        doc_path: &str,
        doc_title: &str,
        keywords: &[ExtractedKeyword],
        tags: &[String],
        backlinks: &[BacklinkItem],
        limit: usize,
    ) -> Result<Vec<RelatedNoteItem>> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        // Load primary vector for this document (preferring first chunk's embedding, or computing on the fly)
        let primary_emb: Option<(String, Vec<u8>)> = self
            .conn
            .query_row(
                "SELECT e.model_id, e.vector_blob
                 FROM chunk_embeddings e
                 JOIN document_chunks c ON c.id = e.chunk_id
                 WHERE c.doc_id = ?1
                 ORDER BY CASE WHEN e.model_id LIKE 'emb:%' THEN 0 ELSE 1 END, c.chunk_index ASC
                 LIMIT 1",
                params![doc_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        let (model_id, qvec) = match primary_emb {
            Some((mid, blob)) => (mid, QuantizedInt8Vector::from_blob(1.0, &blob)),
            None => {
                let kw_str = keywords
                    .iter()
                    .map(|k| k.keyword.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                (
                    LOCAL_VECTOR_MODEL_ID.to_string(),
                    compute_local_chunk_vector(doc_path, doc_title, doc_title, &kw_str, doc_title),
                )
            }
        };

        let backlink_ids: HashSet<&str> = backlinks
            .iter()
            .map(|b| b.source_doc_id.as_str())
            .collect();

        let min_sim = if model_id.starts_with("emb:") { 0.28 } else { 0.13 };
        let vec_candidates =
            self.vector_search_by_model(&model_id, &qvec, Some(doc_id), min_sim, limit * 4)?;

        let my_kw_map: HashMap<String, &str> = keywords
            .iter()
            .map(|k| (k.normalized.clone(), k.keyword.as_str()))
            .collect();
        let my_tag_set: HashSet<String> = tags.iter().map(|t| t.to_lowercase()).collect();

        let mut kw_stmt = self.conn.prepare(
            "SELECT normalized_keyword FROM document_keywords WHERE doc_id = ?1",
        )?;
        let mut tag_stmt = self.conn.prepare(
            "SELECT t.name FROM document_tags dt JOIN tags t ON t.id = dt.tag_id WHERE dt.doc_id = ?1",
        )?;

        let mut related: Vec<RelatedNoteItem> = Vec::new();
        for (hit, cosine) in vec_candidates {
            if backlink_ids.contains(hit.id.as_str()) {
                continue;
            }

            let mut shared_terms: Vec<String> = Vec::new();
            if !my_tag_set.is_empty() {
                let rows = tag_stmt.query_map(params![hit.id], |r| r.get::<_, String>(0))?;
                for r in rows.flatten() {
                    if my_tag_set.contains(&r.to_lowercase()) && shared_terms.len() < 2 {
                        shared_terms.push(format!("#{}", r));
                    }
                }
            }
            if !my_kw_map.is_empty() && shared_terms.len() < 2 {
                let rows = kw_stmt.query_map(params![hit.id], |r| r.get::<_, String>(0))?;
                for r in rows.flatten() {
                    if let Some(&orig) = my_kw_map.get(&r) {
                        if !shared_terms.iter().any(|s| s.eq_ignore_ascii_case(orig))
                            && shared_terms.len() < 2
                        {
                            shared_terms.push(orig.to_string());
                        }
                    }
                }
            }

            let bonus = (shared_terms.len() as f32) * 0.08;
            let final_score = (cosine + bonus).clamp(0.0, 0.99);
            if final_score < 0.20 {
                continue;
            }
            let pct = (final_score * 100.0).round() as i32;
            let reason = if !shared_terms.is_empty() {
                format!("共同主题: {} · {}%", shared_terms.join(", "), pct)
            } else {
                format!("语义关联 · {}%", pct)
            };

            related.push(RelatedNoteItem {
                id: hit.id,
                path: hit.path,
                title: hit.title,
                score: final_score,
                reason,
            });
        }

        related.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        related.truncate(limit);
        Ok(related)
    }

    /// Return chunks whose active `chunk_embeddings.model_id` does not yet match `target_model_id`
    /// (e.g. `emb:text-embedding-3-small`), for incremental BYOK/Ollama background vector indexing.
    pub fn list_pending_embedding_chunks(
        &self,
        target_model_id: &str,
        limit: usize,
    ) -> Result<Vec<PendingEmbeddingChunk>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.id, d.path, d.title, COALESCE(c.heading_path, ''), c.content
             FROM document_chunks c
             JOIN documents d ON d.id = c.doc_id
             LEFT JOIN chunk_embeddings e ON e.chunk_id = c.id
             WHERE d.is_deleted = 0
               AND (e.model_id IS NULL OR e.model_id != ?1)
             ORDER BY d.updated_at_ms DESC, c.chunk_index ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![target_model_id, limit as i64], |r| {
            Ok(PendingEmbeddingChunk {
                chunk_id: r.get(0)?,
                doc_path: r.get(1)?,
                doc_title: r.get(2)?,
                heading_path: r.get(3)?,
                content: r.get(4)?,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Persist a batch of quantized `int8` neural chunk embeddings in a single transaction.
    pub fn save_chunk_embeddings(
        &mut self,
        model_id: &str,
        items: &[(i64, QuantizedInt8Vector)],
    ) -> Result<usize> {
        if items.is_empty() {
            return Ok(0);
        }
        let now = Utc::now().timestamp_millis();
        let tx = self.conn.transaction()?;
        let mut saved = 0usize;
        for (chunk_id, qvec) in items {
            let changed = tx.execute(
                "INSERT OR REPLACE INTO chunk_embeddings
                 (chunk_id, model_id, dim, quantization, scale, vector_blob, updated_at_ms)
                 VALUES (?1, ?2, ?3, 'int8', ?4, ?5, ?6)",
                params![
                    chunk_id,
                    model_id,
                    qvec.dim() as i64,
                    qvec.scale as f64,
                    qvec.to_blob(),
                    now
                ],
            )?;
            saved += changed;
        }
        tx.commit()?;
        Ok(saved)
    }

    /// List all active tags in the Vault ordered by frequency descending (`#tag` autocomplete & taxonomy).
    pub fn list_tags(&self) -> Result<Vec<TagSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.name, COUNT(dt.doc_id) AS cnt
             FROM tags t
             JOIN document_tags dt ON dt.tag_id = t.id
             JOIN documents d ON d.id = dt.doc_id
             WHERE d.is_deleted = 0
             GROUP BY t.id
             HAVING cnt > 0
             ORDER BY cnt DESC, t.name ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(TagSummary {
                name: r.get(0)?,
                note_count: r.get::<_, i64>(1)?.max(0) as usize,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    /// Build the Vault's bidirectional Knowledge Graph (`[[wikilink]]` + relative Markdown `.md` links).
    /// - When `center_path` is `None`, returns the Global Vault Graph.
    /// - When `center_path` is `Some(path)`, extracts the `max_hops`-neighborhood ego network around that note.
    pub fn build_knowledge_graph(
        &self,
        center_path: Option<&str>,
        max_hops: usize,
    ) -> Result<KnowledgeGraphData> {
        let mut doc_stmt = self.conn.prepare(
            "SELECT id, path, title FROM documents WHERE is_deleted = 0 ORDER BY updated_at_ms DESC",
        )?;
        let doc_rows = doc_stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;

        let mut nodes_by_id: HashMap<String, GraphNode> = HashMap::new();
        let mut id_by_path_norm: HashMap<String, String> = HashMap::new();
        let mut id_by_stem_norm: HashMap<String, String> = HashMap::new();
        let mut id_by_title_norm: HashMap<String, String> = HashMap::new();
        let mut ordered_ids: Vec<String> = Vec::new();

        for row in doc_rows {
            let (id, path, title) = row?;
            let (p_norm, stem_norm) = normalize_link_keys(&path);
            id_by_path_norm.entry(p_norm).or_insert_with(|| id.clone());
            id_by_stem_norm
                .entry(stem_norm)
                .or_insert_with(|| id.clone());
            id_by_title_norm
                .entry(title.trim().to_lowercase())
                .or_insert_with(|| id.clone());
            ordered_ids.push(id.clone());
            nodes_by_id.insert(
                id.clone(),
                GraphNode {
                    id,
                    path,
                    title,
                    degree: 0,
                    is_phantom: false,
                    tags: Vec::new(),
                },
            );
        }

        // Attach tags per document
        {
            let mut dt_stmt = self.conn.prepare(
                "SELECT dt.doc_id, t.name
                 FROM document_tags dt
                 JOIN tags t ON t.id = dt.tag_id",
            )?;
            let rows = dt_stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (doc_id, tag_name) = row?;
                if let Some(node) = nodes_by_id.get_mut(&doc_id) {
                    node.tags.push(tag_name);
                }
            }
        }

        // Resolve all non-embed links into directed edges (creating phantom nodes for uncreated wikilinks)
        let mut link_stmt = self.conn.prepare(
            "SELECT source_doc_id, target_raw, target_norm, target_stem_norm, target_doc_id, link_type
             FROM links
             WHERE link_type IN ('wikilink', 'markdown')",
        )?;
        let link_rows = link_stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;

        let mut seen_edges: HashSet<(String, String)> = HashSet::new();
        let mut all_edges: Vec<GraphEdge> = Vec::new();

        for row in link_rows {
            let (src_id, target_raw, target_norm, target_stem_norm, target_doc_id, link_type) =
                row?;
            if !nodes_by_id.contains_key(&src_id) {
                continue;
            }

            let resolved_id = target_doc_id
                .filter(|tid| nodes_by_id.contains_key(tid))
                .or_else(|| id_by_path_norm.get(&target_norm).cloned())
                .or_else(|| id_by_title_norm.get(&target_norm).cloned())
                .or_else(|| id_by_stem_norm.get(&target_stem_norm).cloned())
                .or_else(|| {
                    if link_type == "wikilink" && !target_norm.is_empty() {
                        let phantom_id = format!("phantom:{}", target_norm);
                        if !nodes_by_id.contains_key(&phantom_id) {
                            ordered_ids.push(phantom_id.clone());
                            nodes_by_id.insert(
                                phantom_id.clone(),
                                GraphNode {
                                    id: phantom_id.clone(),
                                    path: format!("{}.md", target_raw.trim()),
                                    title: target_raw.trim().to_string(),
                                    degree: 0,
                                    is_phantom: true,
                                    tags: Vec::new(),
                                },
                            );
                        }
                        Some(phantom_id)
                    } else {
                        None
                    }
                });

            let Some(dst_id) = resolved_id else {
                continue;
            };
            if dst_id == src_id {
                continue;
            }
            if seen_edges.insert((src_id.clone(), dst_id.clone())) {
                all_edges.push(GraphEdge {
                    source: src_id,
                    target: dst_id,
                    link_type,
                });
            }
        }

        // Optional ego-network BFS filtering around `center_path`
        let allowed_ids: Option<HashSet<String>> = if let Some(cp) = center_path {
            let (cp_norm, cp_stem) = normalize_link_keys(cp);
            if let Some(start_id) = id_by_path_norm
                .get(&cp_norm)
                .or_else(|| id_by_stem_norm.get(&cp_stem))
                .cloned()
            {
                let hops = max_hops.max(1);
                let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
                for e in &all_edges {
                    adj.entry(e.source.as_str()).or_default().push(e.target.as_str());
                    adj.entry(e.target.as_str()).or_default().push(e.source.as_str());
                }
                let mut visited: HashSet<String> = HashSet::new();
                let mut q: VecDeque<(String, usize)> = VecDeque::new();
                visited.insert(start_id.clone());
                q.push_back((start_id, 0));
                while let Some((curr, d)) = q.pop_front() {
                    if d >= hops {
                        continue;
                    }
                    if let Some(neighbors) = adj.get(curr.as_str()) {
                        for &nb in neighbors {
                            if visited.insert(nb.to_string()) {
                                q.push_back((nb.to_string(), d + 1));
                            }
                        }
                    }
                }
                Some(visited)
            } else {
                None
            }
        } else {
            None
        };

        let edges: Vec<GraphEdge> = match allowed_ids {
            Some(ref set) => all_edges
                .into_iter()
                .filter(|e| set.contains(&e.source) && set.contains(&e.target))
                .collect(),
            None => all_edges,
        };

        for e in &edges {
            if let Some(n) = nodes_by_id.get_mut(&e.source) {
                n.degree += 1;
            }
            if let Some(n) = nodes_by_id.get_mut(&e.target) {
                n.degree += 1;
            }
        }

        let nodes: Vec<GraphNode> = ordered_ids
            .into_iter()
            .filter(|id| allowed_ids.as_ref().map(|s| s.contains(id)).unwrap_or(true))
            .filter_map(|id| nodes_by_id.remove(&id))
            .collect();

        Ok(KnowledgeGraphData { nodes, edges })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_and_searches_chinese_single_char_hyphens_and_backlinks() {
        let mut db = Database::open_in_memory().unwrap();

        let md1 = r#"---
title: Markia 同步架构设计
tags: [rust, local-first]
keywords: [三方合并, BYOS]
---
# 同步方案
采用 **WebDAV** 与 `XChaCha20-Poly1305` 实现端到端加密同步，关联 [[日常随笔]]。
"#;

        let md2 = r#"# 日常随笔
今天测试了 Svelte 5 Runes 与 CodeMirror 6 实时预览。
"#;

        db.index_markdown("notes/sync.md", md1).unwrap();
        db.index_markdown("notes/daily.md", md2).unwrap();

        assert_eq!(db.count_documents().unwrap(), 2);

        let res = db.search("同步", 10).unwrap();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].path, "notes/sync.md");

        // Single-character Chinese query inside a 4-char phrase ("三方合并") must match
        let res_single = db.search("并", 10).unwrap();
        assert_eq!(res_single.len(), 1);
        assert_eq!(res_single[0].path, "notes/sync.md");

        // Hyphenated term query ("Local-First") must match
        let res_hyphen = db.search("Local-First", 10).unwrap();
        assert_eq!(res_hyphen.len(), 1);
        assert_eq!(res_hyphen[0].path, "notes/sync.md");

        // Backlinks resolved via indexed normalized keys even when target note is indexed AFTER source note!
        let daily_meta = db.get_document_meta("notes/daily.md").unwrap().unwrap();
        assert_eq!(daily_meta.backlinks.len(), 1);
        assert_eq!(daily_meta.backlinks[0].source_path, "notes/sync.md");
    }

    #[test]
    fn searches_by_filename_when_h1_differs_and_migrates_legacy_fts() {
        let dir = std::env::temp_dir().join(format!("markia-db-test-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("index.db");

        {
            let mut db = Database::open(&db_path).unwrap();
            db.index_markdown(
                "SpringCloud.md",
                "# 设置 hystrix 超时时间\n\n配置熔断与降级参数。",
            )
            .unwrap();
            db.index_markdown(
                "SpringSecurity.md",
                "# Spring Security OAuth2.0认证授权\n\n认证与授权基础概念。",
            )
            .unwrap();
            db.index_markdown("other.md", "# 其他笔记\n\n正文提到了 SpringCloud 一词。")
                .unwrap();

            // Exact filename (with or without .md) must rank #1 even when # H1 is completely different
            let hit_cloud = db.search("SpringCloud.md", 10).unwrap();
            assert!(!hit_cloud.is_empty());
            assert_eq!(hit_cloud[0].path, "SpringCloud.md");

            let hit_cloud_sub = db.search("Cloud", 10).unwrap();
            assert!(!hit_cloud_sub.is_empty());
            assert_eq!(hit_cloud_sub[0].path, "SpringCloud.md");

            let hit_sec = db.search("SpringSecurity.md", 10).unwrap();
            assert!(!hit_sec.is_empty());
            assert_eq!(hit_sec[0].path, "SpringSecurity.md");

            // Mid-word filename substring fallback
            let hit_mid = db.search("ecurity", 10).unwrap();
            assert!(!hit_mid.is_empty());
            assert_eq!(hit_mid[0].path, "SpringSecurity.md");

            // Simulate a v1 legacy FTS row that only indexed the H1 title without filename
            db.conn
                .execute(
                    "UPDATE documents_fts SET title_tokens = '设置 hystrix 超时时间'",
                    [],
                )
                .unwrap();
            db.set_setting_json("index.fts_version", "1").unwrap();
        }

        // Re-opening Database must automatically migrate `title_tokens` in-place to v2
        let reopened = Database::open(&db_path).unwrap();
        let migrated_hit = reopened.search("SpringCloud.md", 10).unwrap();
        assert!(!migrated_hit.is_empty());
        assert_eq!(migrated_hit[0].path, "SpringCloud.md");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hybrid_rrf_search_related_notes_and_knowledge_graph_work_end_to_end() {
        let mut db = Database::open_in_memory().unwrap();

        db.index_markdown(
            "backend/SpringSecurity.md",
            "---\ntags: [security, spring]\n---\n# Spring Security 认证体系\n\n基于 OAuth2 与 JWT 过滤器链完成统一鉴权，详见 [[OAuth2网关]] 与 [[未创建的设计稿]]。\n",
        )
        .unwrap();
        db.index_markdown(
            "backend/OAuth2网关.md",
            "---\ntags: [security, gateway]\n---\n# OAuth2 微服务网关\n\n集成 JWT 令牌校验、刷新令牌与 Spring 权限注解。\n",
        )
        .unwrap();
        db.index_markdown(
            "life/Cooking.md",
            "# 周末红烧肉做法\n\n五花肉焯水后加冰糖小火慢炖。\n",
        )
        .unwrap();

        // 1. Related notes on `OAuth2网关.md` (note: SpringSecurity links TO OAuth2网关, so it's a backlink;
        //    check `SpringSecurity.md` -> `OAuth2网关.md` is recommended as related note with high score!)
        let sec_meta = db
            .get_document_meta("backend/SpringSecurity.md")
            .unwrap()
            .unwrap();
        assert!(sec_meta.tags.contains(&"security".to_string()));
        assert!(!sec_meta.related_notes.is_empty());
        assert_eq!(sec_meta.related_notes[0].path, "backend/OAuth2网关.md");
        assert!(
            !sec_meta
                .related_notes
                .iter()
                .any(|r| r.path == "life/Cooking.md")
        );

        // 2. Hybrid RRF search handles partial / multi-concept query where one term isn't verbatim in doc
        let hybrid_hits = db
            .hybrid_search("OAuth2 权限过滤器 Kubernetes", None, 5)
            .unwrap();
        assert!(!hybrid_hits.is_empty());
        assert!(hybrid_hits[0].path.starts_with("backend/"));

        // 3. Tag taxonomy & AI tag merge
        let merged_tags = db
            .save_ai_tags("backend/OAuth2网关.md", &["jwt".to_string()])
            .unwrap();
        assert!(merged_tags.contains(&"jwt".to_string()));
        let all_tags = db.list_tags().unwrap();
        assert!(all_tags.iter().any(|t| t.name == "security" && t.note_count == 2));

        // 4. Knowledge Graph (Global + Local 1-hop Ego Network + phantom uncreated wikilink node)
        let global_graph = db.build_knowledge_graph(None, 2).unwrap();
        assert_eq!(global_graph.nodes.len(), 4); // 3 real notes + 1 phantom `未创建的设计稿`
        assert_eq!(global_graph.edges.len(), 2);

        let local_graph = db
            .build_knowledge_graph(Some("backend/SpringSecurity.md"), 1)
            .unwrap();
        assert_eq!(local_graph.nodes.len(), 3); // Excludes isolated `life/Cooking.md`!
        assert!(!local_graph.nodes.iter().any(|n| n.path == "life/Cooking.md"));
    }
}

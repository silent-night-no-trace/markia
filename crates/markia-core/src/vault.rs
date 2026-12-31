use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::db::DatabasePool;
use crate::error::{CoreError, Result};
use crate::markdown::{sha256_bytes_hex, sha256_hex};
use crate::models::{
    DocumentMeta, DocumentSummary, KnowledgeGraphData, PendingEmbeddingChunk, SearchResult,
    SyncConflictRecord, SyncStateRecord, TagSummary,
};
use crate::vector::QuantizedInt8Vector;
use crate::storage::{
    is_markdown_path, normalize_rel_path, PosixStorage, StorageFileEntry, VaultStorage,
};

#[cfg(feature = "fs-watcher")]
use crate::storage::should_ignore_rel;
#[cfg(feature = "fs-watcher")]
use notify::RecursiveMode;
#[cfg(feature = "fs-watcher")]
use notify_debouncer_mini::{new_debouncer, DebounceEventResult, Debouncer};

const SELF_WRITE_TTL: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub struct LocalFileMeta {
    pub path: String,
    pub content_hash: String,
    pub size_bytes: u64,
    pub mtime_ms: i64,
}

/// Cross-platform Vault engine managing Markdown files & binary attachments via `VaultStorage`
/// (POSIX / SAF / iOS), an isolated WAL SQLite `DatabasePool` (concurrent readers + serialized writer),
/// streaming O(1) incremental scans with rename detection, and optional desktop filesystem watching.
pub struct Vault {
    storage: Arc<dyn VaultStorage>,
    db_pool: Arc<DatabasePool>,
    self_writes: Arc<Mutex<HashMap<String, (String, Instant)>>>,
}

#[derive(Debug, Clone, Default)]
pub struct ScanStats {
    pub indexed: usize,
    pub skipped_unchanged: usize,
    pub removed: usize,
    pub renamed: usize,
}

impl Vault {
    /// Standalone constructor (stores `index.db` inside `<root>/.markia/index.db`).
    /// For production desktop/mobile apps, prefer `open_with_db_path` so the SQLite WAL
    /// index lives in the OS cache directory and never pollutes iCloud/OneDrive/Git folders.
    pub fn open<P: AsRef<Path>>(root: P) -> Result<Self> {
        let root_path = root.as_ref().to_path_buf();
        let db_path = root_path.join(".markia").join("index.db");
        Self::open_with_db_path(root_path, db_path)
    }

    /// Recommended production constructor: keeps `<root>` 100% pure Markdown/assets
    /// while placing the rebuildable SQLite WAL index at `db_path` (e.g. `<app_cache_dir>`).
    pub fn open_with_db_path<P1: AsRef<Path>, P2: AsRef<Path>>(
        root: P1,
        db_path: P2,
    ) -> Result<Self> {
        let storage = Arc::new(PosixStorage::open(root)?);
        Self::from_storage(storage, db_path.as_ref())
    }

    /// Mobile/VFS constructor for custom storage providers (Android SAF / iOS FileCoordinator).
    pub fn from_storage(storage: Arc<dyn VaultStorage>, db_path: &Path) -> Result<Self> {
        let db_pool = DatabasePool::open(db_path)?;
        Ok(Self {
            storage,
            db_pool: Arc::new(db_pool),
            self_writes: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn root(&self) -> Option<&Path> {
        self.storage.root_path()
    }

    pub fn root_display(&self) -> String {
        self.storage.root_display()
    }

    pub fn storage(&self) -> &Arc<dyn VaultStorage> {
        &self.storage
    }

    pub fn normalize_rel_path(rel: &str) -> Result<String> {
        normalize_rel_path(rel)
    }

    fn record_self_write(&self, norm_path: &str, hash: String) {
        let mut guard = self
            .self_writes
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        guard.retain(|_, (_, ts)| ts.elapsed() < SELF_WRITE_TTL);
        guard.insert(norm_path.to_string(), (hash, Instant::now()));
    }

    /// Stream lightweight Markdown file metadata `(rel_path, size_bytes, mtime_ms)`.
    pub fn list_disk_entries(&self) -> Result<Vec<StorageFileEntry>> {
        self.storage.list_markdown_entries()
    }

    /// Stream lightweight binary attachment metadata `(rel_path, size_bytes, mtime_ms)`.
    pub fn list_attachment_entries(&self) -> Result<Vec<StorageFileEntry>> {
        self.storage.list_attachment_entries()
    }

    /// Build a low-memory local Markdown hash snapshot for sync planning:
    /// Reuses cached `content_hash` from SQLite whenever `(size_bytes, mtime_ms)` is unchanged.
    pub fn snapshot_local_markdown_hashes(&self) -> Result<HashMap<String, LocalFileMeta>> {
        let entries = self.storage.list_markdown_entries()?;
        let cached = self.db_pool.with_reader(|db| db.list_disk_stat_index())?;
        let mut out = HashMap::with_capacity(entries.len());

        for entry in entries {
            if let Some(stat) = cached.get(&entry.rel_path) {
                if stat.disk_mtime_ms > 0
                    && stat.disk_mtime_ms == entry.mtime_ms
                    && stat.size_bytes == entry.size_bytes
                {
                    out.insert(
                        entry.rel_path.clone(),
                        LocalFileMeta {
                            path: entry.rel_path,
                            content_hash: stat.content_hash.clone(),
                            size_bytes: entry.size_bytes,
                            mtime_ms: entry.mtime_ms,
                        },
                    );
                    continue;
                }
            }

            let Ok(content) = self.storage.read_to_string(&entry.rel_path) else {
                continue;
            };
            let hash = sha256_hex(&content);
            out.insert(
                entry.rel_path.clone(),
                LocalFileMeta {
                    path: entry.rel_path,
                    content_hash: hash,
                    size_bytes: entry.size_bytes,
                    mtime_ms: entry.mtime_ms,
                },
            );
        }

        Ok(out)
    }

    /// Build an O(1) incremental local attachment hash snapshot (`assets/*.png`, PDFs, etc.),
    /// caching `(size_bytes, mtime_ms) -> sha256` in SQLite so unchanged binary assets
    /// are never re-read into RAM on subsequent sync cycles.
    pub fn snapshot_local_attachment_hashes(&self) -> Result<HashMap<String, LocalFileMeta>> {
        let entries = self.storage.list_attachment_entries()?;
        let cached = self
            .db_pool
            .with_reader(|db| db.list_attachment_stat_index())?;
        let mut out = HashMap::with_capacity(entries.len());
        let mut dirty_cache_updates: Vec<(String, u64, i64, String)> = Vec::new();

        for entry in entries {
            if let Some(stat) = cached.get(&entry.rel_path) {
                if stat.disk_mtime_ms > 0
                    && stat.disk_mtime_ms == entry.mtime_ms
                    && stat.size_bytes == entry.size_bytes
                {
                    out.insert(
                        entry.rel_path.clone(),
                        LocalFileMeta {
                            path: entry.rel_path,
                            content_hash: stat.content_hash.clone(),
                            size_bytes: entry.size_bytes,
                            mtime_ms: entry.mtime_ms,
                        },
                    );
                    continue;
                }
            }

            let Ok(bytes) = self.storage.read_bytes(&entry.rel_path) else {
                continue;
            };
            let hash = sha256_bytes_hex(&bytes);
            dirty_cache_updates.push((
                entry.rel_path.clone(),
                entry.size_bytes,
                entry.mtime_ms,
                hash.clone(),
            ));
            out.insert(
                entry.rel_path.clone(),
                LocalFileMeta {
                    path: entry.rel_path,
                    content_hash: hash,
                    size_bytes: entry.size_bytes,
                    mtime_ms: entry.mtime_ms,
                },
            );
        }

        if !dirty_cache_updates.is_empty() {
            let _ = self.db_pool.with_writer(|db| {
                for (path, size, mtime, hash) in &dirty_cache_updates {
                    db.upsert_attachment_stat(path, *size, *mtime, hash)?;
                }
                Ok(())
            });
        }

        Ok(out)
    }

    /// Fast incremental scan:
    /// 1. Skips opening or hashing any file whose `(size_bytes, mtime_ms)` matches SQLite.
    /// 2. Detects external file renames/moves by matching `content_hash` between newly
    ///    appeared paths and disappeared paths, preserving `documents.id` and `sync_state.file_id`.
    /// 3. Auto-resolves conflict gates if the user deleted a conflict copy file externally.
    pub fn scan_all(&self) -> Result<ScanStats> {
        let mut stats = ScanStats::default();
        let entries = self.storage.list_markdown_entries()?;
        let cached = self.db_pool.with_reader(|db| db.list_disk_stat_index())?;
        let mut seen_paths: HashSet<String> = HashSet::with_capacity(entries.len());
        let mut newly_added: Vec<(StorageFileEntry, String, String)> = Vec::new();

        for entry in entries {
            seen_paths.insert(entry.rel_path.clone());

            if let Some(stat) = cached.get(&entry.rel_path) {
                if stat.disk_mtime_ms > 0
                    && stat.disk_mtime_ms == entry.mtime_ms
                    && stat.size_bytes == entry.size_bytes
                {
                    stats.skipped_unchanged += 1;
                    continue;
                }
            }

            let Ok(content) = self.storage.read_to_string(&entry.rel_path) else {
                continue;
            };
            let hash = sha256_hex(&content);

            if let Some(stat) = cached.get(&entry.rel_path) {
                if stat.content_hash == hash {
                    let _ = self
                        .db_pool
                        .with_writer(|db| db.touch_disk_mtime(&entry.rel_path, entry.mtime_ms));
                    stats.skipped_unchanged += 1;
                    continue;
                }
                self.db_pool.with_writer(|db| {
                    db.index_markdown_with_mtime(&entry.rel_path, &content, entry.mtime_ms)
                })?;
                stats.indexed += 1;
            } else {
                newly_added.push((entry, content, hash));
            }
        }

        // Group disappeared paths by `content_hash` so pure external renames/moves preserve `doc_id` & `file_id`
        let mut disappeared_by_hash: HashMap<String, Vec<String>> = HashMap::new();
        for (existing_path, stat) in &cached {
            if !seen_paths.contains(existing_path) {
                disappeared_by_hash
                    .entry(stat.content_hash.clone())
                    .or_default()
                    .push(existing_path.clone());
            }
        }
        // Sort buckets for deterministic matching
        for bucket in disappeared_by_hash.values_mut() {
            bucket.sort();
        }

        for (entry, content, hash) in newly_added {
            let matched_old = disappeared_by_hash
                .get_mut(&hash)
                .and_then(|bucket| if !bucket.is_empty() { Some(bucket.remove(0)) } else { None });

            if let Some(old_path) = matched_old {
                let rebound = self
                    .db_pool
                    .with_writer(|db| db.rebind_document_path(&old_path, &entry.rel_path))?;
                if rebound {
                    stats.renamed += 1;
                }
            }

            self.db_pool.with_writer(|db| {
                db.index_markdown_with_mtime(&entry.rel_path, &content, entry.mtime_ms)
            })?;
            stats.indexed += 1;
        }

        for leftover_paths in disappeared_by_hash.into_values() {
            for old_path in leftover_paths {
                self.db_pool
                    .with_writer(|db| db.mark_deleted_by_path(&old_path))?;
                stats.removed += 1;
            }
        }

        self.auto_resolve_deleted_conflict_copies()?;
        Ok(stats)
    }

    fn auto_resolve_deleted_conflict_copies(&self) -> Result<()> {
        let unresolved = self.list_unresolved_conflicts()?;
        for c in unresolved {
            if self.storage.stat_file(&c.conflict_copy_path)?.is_none() {
                let _ = self.resolve_sync_conflict(c.id);
            }
        }
        Ok(())
    }

    pub fn read_note(&self, rel_path: &str) -> Result<String> {
        self.storage.read_to_string(rel_path)
    }

    pub fn write_note(&self, rel_path: &str, content: &str) -> Result<DocumentSummary> {
        let norm = normalize_rel_path(rel_path)?;
        let hash = sha256_hex(content);
        self.record_self_write(&norm, hash);

        self.storage.write_atomic(&norm, content.as_bytes())?;
        let mtime_ms = self
            .storage
            .stat_file(&norm)?
            .map(|s| s.mtime_ms)
            .unwrap_or(0);

        self.db_pool
            .with_writer(|db| db.index_markdown_with_mtime(&norm, content, mtime_ms))
    }

    /// Rename or move a Markdown note within the Vault while preserving its stable `documents.id`
    /// and `sync_state.file_id`, preventing accidental overwrite of another note.
    /// By default also migrates any sibling `<note>.assets/` directory and updates relative links.
    pub fn rename_note(&self, old_path: &str, new_path: &str) -> Result<DocumentSummary> {
        self.rename_note_with_options(old_path, new_path, true)
    }

    /// Rename or move a Markdown note with optional automatic sibling `<note>.assets/` migration.
    pub fn rename_note_with_options(
        &self,
        old_path: &str,
        new_path: &str,
        migrate_sibling_assets: bool,
    ) -> Result<DocumentSummary> {
        let old_norm = normalize_rel_path(old_path)?;
        let mut new_norm = normalize_rel_path(new_path)?;
        if !is_markdown_path(Path::new(&new_norm)) {
            new_norm.push_str(".md");
        }

        let mut content = self.storage.read_to_string(&old_norm)?;
        if old_norm == new_norm {
            let mtime_ms = self
                .storage
                .stat_file(&new_norm)?
                .map(|s| s.mtime_ms)
                .unwrap_or(0);
            return self
                .db_pool
                .with_writer(|db| db.index_markdown_with_mtime(&new_norm, &content, mtime_ms));
        }

        if old_norm.to_lowercase() != new_norm.to_lowercase()
            && self.storage.stat_file(&new_norm)?.is_some()
        {
            return Err(CoreError::InvalidPath(format!(
                "目标路径已存在同名笔记: {}",
                new_norm
            )));
        }

        if migrate_sibling_assets {
            if let Ok(rewritten) = self.migrate_sibling_assets_for_note(&old_norm, &new_norm, &content) {
                content = rewritten;
            }
        }

        let hash = sha256_hex(&content);
        self.record_self_write(&new_norm, hash);
        self.storage.write_atomic(&new_norm, content.as_bytes())?;
        if old_norm != new_norm {
            self.storage.remove_file(&old_norm)?;
        }

        let mtime_ms = self
            .storage
            .stat_file(&new_norm)?
            .map(|s| s.mtime_ms)
            .unwrap_or(0);

        self.db_pool.with_writer(|db| {
            let _ = db.rebind_document_path(&old_norm, &new_norm)?;
            db.index_markdown_with_mtime(&new_norm, &content, mtime_ms)
        })
    }

    /// Move or rename a binary attachment inside the Vault atomically while preserving
    /// its `attachment_cache` hash and `sync_state.file_id`.
    pub fn move_attachment(&self, old_rel: &str, new_rel: &str) -> Result<String> {
        let old_norm = normalize_rel_path(old_rel)?;
        let new_norm = normalize_rel_path(new_rel)?;
        if old_norm == new_norm {
            return Ok(new_norm);
        }
        if old_norm.to_lowercase() != new_norm.to_lowercase()
            && self.storage.stat_file(&new_norm)?.is_some()
        {
            return Err(CoreError::InvalidPath(format!(
                "目标附件已存在同名文件: {}",
                new_norm
            )));
        }

        let data = self.storage.read_bytes(&old_norm)?;
        let hash = sha256_bytes_hex(&data);
        self.record_self_write(&new_norm, hash.clone());
        self.storage.write_atomic(&new_norm, &data)?;
        if old_norm != new_norm {
            self.storage.remove_file(&old_norm)?;
        }
        if let Some(stat) = self.storage.stat_file(&new_norm)? {
            let _ = self.db_pool.with_writer(|db| {
                db.rebind_attachment_path(&old_norm, &new_norm, stat.size_bytes, stat.mtime_ms, &hash)
            });
        }
        Ok(new_norm)
    }

    fn migrate_sibling_assets_for_note(
        &self,
        old_note_norm: &str,
        new_note_norm: &str,
        content: &str,
    ) -> Result<String> {
        let (old_dir, old_stem) = split_note_dir_and_stem(old_note_norm);
        let (new_dir, new_stem) = split_note_dir_and_stem(new_note_norm);

        let old_assets_rel = if old_dir.is_empty() {
            format!("{}.assets", old_stem)
        } else {
            format!("{}/{}.assets", old_dir, old_stem)
        };
        let new_assets_rel = if new_dir.is_empty() {
            format!("{}.assets", new_stem)
        } else {
            format!("{}/{}.assets", new_dir, new_stem)
        };

        if old_assets_rel == new_assets_rel {
            return Ok(content.to_string());
        }

        let prefix = format!("{}/", old_assets_rel);
        let matching: Vec<String> = self
            .storage
            .list_attachment_entries()?
            .into_iter()
            .filter_map(|e| {
                if e.rel_path.starts_with(&prefix) {
                    Some(e.rel_path)
                } else {
                    None
                }
            })
            .collect();

        if matching.is_empty() {
            return Ok(content.to_string());
        }

        for old_att in matching {
            if let Some(suffix) = old_att.strip_prefix(&prefix) {
                let target_att = format!("{}/{}", new_assets_rel, suffix);
                let _ = self.move_attachment(&old_att, &target_att);
            }
        }

        Ok(rewrite_note_sibling_asset_links(
            content,
            &old_assets_rel,
            &old_stem,
            &new_stem,
        ))
    }

    pub fn delete_note(&self, rel_path: &str) -> Result<()> {
        let norm = normalize_rel_path(rel_path)?;
        self.storage.remove_file(&norm)?;
        self.db_pool
            .with_writer(|db| db.mark_deleted_by_path(&norm))?;
        self.auto_resolve_deleted_conflict_copies()
    }

    /// Write a binary attachment (e.g. pasted image `assets/202612/img.png`) atomically
    /// and update the incremental SQLite attachment hash cache.
    pub fn write_attachment(&self, rel_path: &str, data: &[u8]) -> Result<String> {
        let norm = normalize_rel_path(rel_path)?;
        let hash = sha256_bytes_hex(data);
        self.record_self_write(&norm, hash.clone());
        self.storage.write_atomic(&norm, data)?;
        if let Some(stat) = self.storage.stat_file(&norm)? {
            let _ = self.db_pool.with_writer(|db| {
                db.upsert_attachment_stat(&norm, stat.size_bytes, stat.mtime_ms, &hash)
            });
        }
        Ok(norm)
    }

    pub fn read_attachment(&self, rel_path: &str) -> Result<Vec<u8>> {
        self.storage.read_bytes(rel_path)
    }

    pub fn delete_attachment(&self, rel_path: &str) -> Result<()> {
        let norm = normalize_rel_path(rel_path)?;
        self.storage.remove_file(&norm)?;
        let _ = self
            .db_pool
            .with_writer(|db| db.remove_attachment_stat(&norm));
        self.auto_resolve_deleted_conflict_copies()
    }

    /// Delete either a Markdown note or a binary attachment safely by path.
    pub fn delete_entry(&self, rel_path: &str) -> Result<()> {
        let norm = normalize_rel_path(rel_path)?;
        if is_markdown_path(Path::new(&norm)) {
            self.delete_note(&norm)
        } else {
            self.delete_attachment(&norm)
        }
    }

    pub fn list_notes(&self) -> Result<Vec<DocumentSummary>> {
        self.db_pool.with_reader(|db| db.list_documents())
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchResult>> {
        self.db_pool.with_reader(|db| db.search(query, limit))
    }

    pub fn hybrid_search(
        &self,
        query: &str,
        neural_query: Option<(&str, &QuantizedInt8Vector)>,
        limit: usize,
    ) -> Result<Vec<SearchResult>> {
        self.db_pool
            .with_reader(|db| db.hybrid_search(query, neural_query, limit))
    }

    pub fn list_tags(&self) -> Result<Vec<TagSummary>> {
        self.db_pool.with_reader(|db| db.list_tags())
    }

    pub fn build_knowledge_graph(
        &self,
        center_path: Option<&str>,
        max_hops: usize,
    ) -> Result<KnowledgeGraphData> {
        self.db_pool
            .with_reader(|db| db.build_knowledge_graph(center_path, max_hops))
    }

    pub fn list_pending_embedding_chunks(
        &self,
        target_model_id: &str,
        limit: usize,
    ) -> Result<Vec<PendingEmbeddingChunk>> {
        self.db_pool
            .with_reader(|db| db.list_pending_embedding_chunks(target_model_id, limit))
    }

    pub fn save_chunk_embeddings(
        &self,
        model_id: &str,
        items: &[(i64, QuantizedInt8Vector)],
    ) -> Result<usize> {
        self.db_pool
            .with_writer(|db| db.save_chunk_embeddings(model_id, items))
    }

    pub fn save_ai_tags(&self, rel_path: &str, tags: &[String]) -> Result<Vec<String>> {
        let norm = normalize_rel_path(rel_path)?;
        self.db_pool
            .with_writer(|db| db.save_ai_tags(&norm, tags))
    }

    pub fn get_note_meta(&self, rel_path: &str) -> Result<Option<DocumentMeta>> {
        let norm = normalize_rel_path(rel_path)?;
        self.db_pool.with_reader(|db| db.get_document_meta(&norm))
    }

    pub fn get_setting_json(&self, key: &str) -> Result<Option<String>> {
        self.db_pool.with_reader(|db| db.get_setting_json(key))
    }

    pub fn set_setting_json(&self, key: &str, value_json: &str) -> Result<()> {
        self.db_pool
            .with_writer(|db| db.set_setting_json(key, value_json))
    }

    pub fn get_setting_bool(&self, key: &str, default: bool) -> Result<bool> {
        self.db_pool
            .with_reader(|db| db.get_setting_bool(key, default))
    }

    pub fn list_sync_states(&self) -> Result<Vec<SyncStateRecord>> {
        self.db_pool.with_reader(|db| db.list_sync_states())
    }

    pub fn upsert_sync_state(&self, rec: &SyncStateRecord) -> Result<()> {
        self.db_pool.with_writer(|db| db.upsert_sync_state(rec))
    }

    pub fn commit_sync_batch(
        &self,
        updates: &[(SyncStateRecord, Option<Vec<u8>>)],
    ) -> Result<()> {
        self.db_pool.with_writer(|db| db.commit_sync_batch(updates))
    }

    pub fn get_sync_base_blob(&self, path: &str) -> Result<Option<Vec<u8>>> {
        self.db_pool.with_reader(|db| db.get_sync_base_blob(path))
    }

    pub fn upsert_sync_base_blob(
        &self,
        path: &str,
        content_hash: &str,
        content_zstd: &[u8],
    ) -> Result<()> {
        self.db_pool
            .with_writer(|db| db.upsert_sync_base_blob(path, content_hash, content_zstd))
    }

    pub fn record_sync_conflict(
        &self,
        original_path: &str,
        conflict_copy_path: &str,
        remote_device_name: &str,
    ) -> Result<()> {
        self.db_pool.with_writer(|db| {
            db.record_sync_conflict(original_path, conflict_copy_path, remote_device_name)
        })
    }

    pub fn list_unresolved_conflicts(&self) -> Result<Vec<SyncConflictRecord>> {
        self.db_pool
            .with_reader(|db| db.list_unresolved_conflicts())
    }

    pub fn get_sync_conflict(&self, id: i64) -> Result<Option<SyncConflictRecord>> {
        self.db_pool.with_reader(|db| db.get_sync_conflict(id))
    }

    pub fn resolve_sync_conflict(&self, id: i64) -> Result<()> {
        self.db_pool
            .with_writer(|db| db.resolve_sync_conflict(id))
    }

    pub fn save_ai_keywords(&self, rel_path: &str, keywords: &[String]) -> Result<()> {
        let norm = normalize_rel_path(rel_path)?;
        self.db_pool
            .with_writer(|db| db.save_ai_keywords(&norm, keywords))
    }

    #[cfg(feature = "fs-watcher")]
    pub fn start_watcher<F>(&self, on_change: F) -> Result<Debouncer<notify::RecommendedWatcher>>
    where
        F: Fn(Vec<String>) + Send + 'static,
    {
        let Some(root_ref) = self.storage.root_path() else {
            return Err(CoreError::InvalidPath(
                "filesystem watcher requires a POSIX root path".to_string(),
            ));
        };
        let root = root_ref.to_path_buf();
        let storage = Arc::clone(&self.storage);
        let db_pool = Arc::clone(&self.db_pool);
        let self_writes = Arc::clone(&self.self_writes);

        let mut debouncer = new_debouncer(
            Duration::from_millis(400),
            move |res: DebounceEventResult| {
                let Ok(events) = res else { return };
                let mut changed_paths: Vec<String> = Vec::new();
                let mut seen: HashSet<String> = HashSet::new();

                for ev in events {
                    let abs = ev.path;
                    if !is_markdown_path(&abs) {
                        continue;
                    }
                    let Ok(rel_os) = abs.strip_prefix(&root) else {
                        continue;
                    };
                    let raw_rel = rel_os.to_string_lossy().replace('\\', "/");
                    if raw_rel.is_empty() || should_ignore_rel(&raw_rel) {
                        continue;
                    }
                    let Ok(rel) = normalize_rel_path(&raw_rel) else {
                        continue;
                    };
                    if !seen.insert(rel.clone()) {
                        continue;
                    }

                    let Ok(stat_opt) = storage.stat_file(&rel) else {
                        continue;
                    };
                    let Some(stat) = stat_opt else {
                        if db_pool
                            .with_writer(|db| db.mark_deleted_by_path(&rel))
                            .is_ok()
                        {
                            changed_paths.push(rel);
                        }
                        continue;
                    };

                    let Ok(content) = storage.read_to_string(&rel) else {
                        continue;
                    };
                    let hash = sha256_hex(&content);

                    {
                        let mut sw = self_writes.lock().unwrap_or_else(|p| p.into_inner());
                        sw.retain(|_, (_, ts)| ts.elapsed() < SELF_WRITE_TTL);
                        if let Some((written_hash, _)) = sw.get(&rel) {
                            if written_hash == &hash {
                                continue;
                            }
                        }
                    }

                    let existing_hash = db_pool
                        .with_reader(|db| db.get_document_hash(&rel))
                        .ok()
                        .flatten();
                    if existing_hash.as_deref() != Some(hash.as_str()) {
                        if db_pool
                            .with_writer(|db| {
                                db.index_markdown_with_mtime(&rel, &content, stat.mtime_ms)
                            })
                            .is_ok()
                        {
                            changed_paths.push(rel);
                        }
                    }
                }

                if !changed_paths.is_empty() {
                    on_change(changed_paths);
                }
            },
        )
        .map_err(|e| CoreError::Io(std::io::Error::new(std::io::ErrorKind::Other, e)))?;

        debouncer
            .watcher()
            .watch(root_ref, RecursiveMode::Recursive)
            .map_err(|e| CoreError::Io(std::io::Error::new(std::io::ErrorKind::Other, e)))?;

        Ok(debouncer)
    }
}

fn split_note_dir_and_stem(note_rel: &str) -> (String, String) {
    let (dir, filename) = match note_rel.rsplit_once('/') {
        Some((d, f)) => (d.to_string(), f),
        None => (String::new(), note_rel),
    };
    let stem = filename
        .strip_suffix(".md")
        .or_else(|| filename.strip_suffix(".MD"))
        .unwrap_or(filename)
        .to_string();
    (dir, stem)
}

fn is_link_prefix_boundary(prev: Option<char>) -> bool {
    match prev {
        None => true,
        Some(c) => matches!(c, '(' | '<' | '"' | '\'' | '[' | ' ' | '\t' | '='),
    }
}

fn rewrite_line_asset_prefixes(
    line: &str,
    old_assets_rel: &str,
    old_stem: &str,
    new_stem: &str,
) -> String {
    let dot_old = format!("./{}.assets/", old_stem);
    let plain_old = format!("{}.assets/", old_stem);
    let rel_old = format!("{}/", old_assets_rel);

    let dot_new = format!("./{}.assets/", new_stem);
    let plain_new = format!("{}.assets/", new_stem);

    let mut out = String::with_capacity(line.len());
    let mut idx = 0;

    while idx < line.len() {
        let rest = &line[idx..];
        let prev_char = line[..idx].chars().next_back();

        if is_link_prefix_boundary(prev_char) {
            if rest.starts_with(&dot_old) {
                out.push_str(&dot_new);
                idx += dot_old.len();
                continue;
            }
            if rel_old != plain_old && rest.starts_with(&rel_old) {
                out.push_str(&plain_new);
                idx += rel_old.len();
                continue;
            }
            if rest.starts_with(&plain_old) {
                out.push_str(&plain_new);
                idx += plain_old.len();
                continue;
            }
        }

        let ch = rest.chars().next().unwrap();
        out.push(ch);
        idx += ch.len_utf8();
    }

    out
}

fn rewrite_note_sibling_asset_links(
    content: &str,
    old_assets_rel: &str,
    old_stem: &str,
    new_stem: &str,
) -> String {
    if old_stem == new_stem && old_assets_rel == format!("{}.assets", old_stem) {
        return content.to_string();
    }
    let mut out = String::with_capacity(content.len());
    let mut in_fence: Option<char> = None;

    for chunk in content.split_inclusive('\n') {
        let trimmed = chunk.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = trimmed.chars().next().unwrap();
            match in_fence {
                None => in_fence = Some(marker),
                Some(open_m) if open_m == marker => in_fence = None,
                _ => {}
            }
            out.push_str(chunk);
            continue;
        }

        if in_fence.is_some() {
            out.push_str(chunk);
        } else {
            out.push_str(&rewrite_line_asset_prefixes(
                chunk,
                old_assets_rel,
                old_stem,
                new_stem,
            ));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renaming_note_migrates_sibling_assets_and_rewrites_links_safely() {
        let base =
            std::env::temp_dir().join(format!("markia_sibling_assets_{}", uuid::Uuid::new_v4()));
        let notes_dir = base.join("vault");
        let cache_db = base.join("cache").join("index.db");

        let vault = Vault::open_with_db_path(&notes_dir, &cache_db).unwrap();
        let png_bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

        vault
            .write_attachment("backend/Security.assets/arch.png", &png_bytes)
            .unwrap();
        vault
            .write_attachment("backend/Security.assets/flow.png", &png_bytes)
            .unwrap();

        let md = "# 认证架构\n\n![架构](Security.assets/arch.png)\n<img src=\"./Security.assets/flow.png\" alt=\"flow\" style=\"zoom:50%;\" />\n\n```markdown\n![示例不改](Security.assets/arch.png)\n```\n";
        vault.write_note("backend/Security.md", md).unwrap();

        // Rename `Security` -> `SpringSecurity` (tests substring stem without double-replacement!)
        let summary = vault
            .rename_note("backend/Security.md", "auth/SpringSecurity.md")
            .unwrap();
        assert_eq!(summary.path, "auth/SpringSecurity.md");

        assert!(vault.storage().stat_file("backend/Security.assets/arch.png").unwrap().is_none());
        assert!(vault.storage().stat_file("auth/SpringSecurity.assets/arch.png").unwrap().is_some());
        assert!(vault.storage().stat_file("auth/SpringSecurity.assets/flow.png").unwrap().is_some());

        let updated_md = vault.read_note("auth/SpringSecurity.md").unwrap();
        assert!(updated_md.contains("![架构](SpringSecurity.assets/arch.png)"));
        assert!(updated_md.contains("src=\"./SpringSecurity.assets/flow.png\""));
        // Code block example must remain untouched
        assert!(updated_md.contains("![示例不改](Security.assets/arch.png)"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn vault_external_index_db_rename_and_attachments() {
        let base =
            std::env::temp_dir().join(format!("markia_vault_test_{}", uuid::Uuid::new_v4()));
        let notes_dir = base.join("vault");
        let cache_db = base.join("cache").join("index.db");

        let vault = Vault::open_with_db_path(&notes_dir, &cache_db).unwrap();

        let summary = vault
            .write_note(
                "notes/hello.md",
                "# 本地笔记\n测试 **增量扫描** 与 [[双链目标]] #rust",
            )
            .unwrap();
        let original_doc_id = summary.id.clone();
        assert_eq!(summary.title, "本地笔记");
        assert!(!notes_dir.join(".markia").exists());
        assert!(cache_db.exists());

        // Seed a synced `file_id` and test explicit `rename_note`
        vault
            .upsert_sync_state(&SyncStateRecord {
                path: "notes/hello.md".to_string(),
                file_id: "file-stable-123".to_string(),
                kind: "note".to_string(),
                base_hash: Some("sha256:old".to_string()),
                base_deleted: false,
                remote_etag: None,
                remote_revision: 1,
                sync_status: "synced".to_string(),
                last_synced_ms: 100,
            })
            .unwrap();

        let renamed = vault
            .rename_note("notes/hello.md", "archive/hello-renamed")
            .unwrap();
        assert_eq!(renamed.path, "archive/hello-renamed.md");
        assert_eq!(renamed.id, original_doc_id);

        // External filesystem move/rename detected by `scan_all()` must also preserve `doc_id` & `file_id`!
        std::fs::create_dir_all(notes_dir.join("moved")).unwrap();
        std::fs::rename(
            notes_dir.join("archive/hello-renamed.md"),
            notes_dir.join("moved/final.md"),
        )
        .unwrap();

        let scan_stats = vault.scan_all().unwrap();
        assert_eq!(scan_stats.renamed, 1);
        assert_eq!(scan_stats.removed, 0);

        let all_notes = vault.list_notes().unwrap();
        assert_eq!(all_notes.len(), 1);
        assert_eq!(all_notes[0].path, "moved/final.md");
        assert_eq!(all_notes[0].id, original_doc_id);

        let sync_states = vault.list_sync_states().unwrap();
        let moved_sync = sync_states
            .iter()
            .find(|s| s.path == "moved/final.md")
            .unwrap();
        assert_eq!(moved_sync.file_id, "file-stable-123");

        // Binary attachment write + O(1) snapshot cache
        let png_bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let saved_att = vault
            .write_attachment("assets/diagram.png", &png_bytes)
            .unwrap();
        assert_eq!(saved_att, "assets/diagram.png");
        assert_eq!(vault.read_attachment("assets/diagram.png").unwrap(), png_bytes);
        let att_hashes = vault.snapshot_local_attachment_hashes().unwrap();
        assert!(att_hashes.contains_key("assets/diagram.png"));

        // Path traversal must be rejected
        assert!(vault.write_note("../escape.md", "bad").is_err());
        assert!(vault.read_note("C:/Windows/win.ini").is_err());

        vault.delete_note("moved/final.md").unwrap();
        assert!(vault.list_notes().unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }
}

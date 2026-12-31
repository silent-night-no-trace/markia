use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use markia_core::{
    is_markdown_path, sha256_bytes_hex, sha256_hex, LocalFileMeta, SyncConflictRecord,
    SyncStateRecord, Vault,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::crypto::{
    compress_zstd, decompress_zstd, VaultKey, VaultKeyCache, DEFAULT_ARGON2_ITERATIONS,
    DEFAULT_ARGON2_MEM_KIB, DEFAULT_ARGON2_PARALLELISM,
};
use crate::{
    decide_sync_action, format_conflict_path, three_way_merge, DeviceInfo, EntryKind,
    ManifestEntry, MergeOutcome, Result, SyncAction, SyncError, SyncManifest, SyncProvider,
};

const MAX_COMMIT_RETRIES: usize = 3;
const MAX_CONCURRENT_TRANSFERS: usize = 4;
const TOMBSTONE_RETENTION_DAYS: i64 = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDavSyncConfig {
    pub enabled: bool,
    pub base_url: String,
    pub username: String,
    #[serde(default)]
    pub password: String,
    pub device_name: String,
    #[serde(default)]
    pub e2ee_enabled: bool,
    #[serde(default)]
    pub e2ee_passphrase: String,
}

impl Default for WebDavSyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            username: String::new(),
            password: String::new(),
            device_name: "Markia-Desktop".to_string(),
            e2ee_enabled: false,
            e2ee_passphrase: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SyncOptions {
    pub vault_id: String,
    pub device_id: String,
    pub device_name: String,
    pub e2ee_enabled: bool,
    pub e2ee_passphrase: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncReport {
    pub pushed: usize,
    pub pulled: usize,
    pub merged: usize,
    pub conflicts: usize,
    pub deleted: usize,
    pub revision: u64,
    pub encrypted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RemoteVaultMeta {
    schema_version: u32,
    vault_id: String,
    created_at: String,
    encryption: RemoteEncryptionMeta,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RemoteEncryptionMeta {
    enabled: bool,
    cipher: String,
    kdf: String,
    kdf_params: KdfParams,
    key_check_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KdfParams {
    salt_b64: String,
    mem_kib: u32,
    iterations: u32,
    parallelism: u32,
}

enum StagedLocalMutation {
    WriteEntry {
        path: String,
        kind: EntryKind,
        bytes: Vec<u8>,
    },
    DeleteEntry {
        path: String,
    },
    RecordConflict {
        original_path: String,
        conflict_copy_path: String,
        kind: EntryKind,
        conflict_bytes: Vec<u8>,
        remote_device_name: String,
    },
}

fn entry_kind_for_path(path: &str) -> EntryKind {
    if is_markdown_path(Path::new(path)) {
        EntryKind::Note
    } else {
        EntryKind::Attachment
    }
}

fn entry_kind_str(kind: &EntryKind) -> &'static str {
    match kind {
        EntryKind::Note => "note",
        EntryKind::Attachment => "attachment",
    }
}

/// Cross-platform BYOS sync coordinator (shared across Desktop, iOS, Android, and CLI).
///
/// Guarantees:
/// - Per-Vault reentrancy protection (`SyncError::AlreadyRunning`)
/// - Session `VaultKeyCache` + `spawn_blocking` for Argon2id, zstd, and disk/SQLite I/O
/// - Full support for Markdown 3-way merge (`diffy`) AND binary attachments (`EntryKind::Attachment`)
/// - Unresolved conflict gate: holds auto-push of unresolved conflicted notes & skips pushing
///   local `(conflict-...)` recovery copies until the user resolves the conflict
/// - Staged local mutations committed ONLY after remote manifest `If-Match` / `If-None-Match`
///   (or weak-WebDAV secondary revision check) succeeds
/// - Post-commit garbage collection of superseded E2EE `.enc` blobs and tombstoned blobs
/// - `CancellationToken` support for mobile background suspension
#[derive(Default)]
pub struct SyncCoordinator {
    vault_locks: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    key_cache: Arc<VaultKeyCache>,
}

impl SyncCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn key_cache(&self) -> &Arc<VaultKeyCache> {
        &self.key_cache
    }

    fn lock_for_vault(&self, vault_key: &str) -> Arc<AsyncMutex<()>> {
        let mut guard = self.vault_locks.lock().unwrap_or_else(|p| p.into_inner());
        Arc::clone(
            guard
                .entry(vault_key.to_string())
                .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
        )
    }

    pub async fn sync_vault(
        &self,
        vault: Arc<Vault>,
        provider: Arc<dyn SyncProvider>,
        options: SyncOptions,
        cancel: CancellationToken,
    ) -> Result<(SyncReport, String)> {
        let lock = self.lock_for_vault(&vault.root_display());
        let Ok(_permit) = lock.try_lock_owned() else {
            return Err(SyncError::AlreadyRunning);
        };

        check_cancelled(&cancel)?;

        let (e2ee_key, effective_vault_id) = if options.e2ee_enabled {
            let (k, vid) = init_or_verify_e2ee_key(
                provider.as_ref(),
                &self.key_cache,
                &options.vault_id,
                &options.e2ee_passphrase,
            )
            .await?;
            (Some(Arc::new(k)), vid)
        } else {
            verify_remote_not_encrypted(provider.as_ref(), &options.vault_id).await?;
            (None, options.vault_id.clone())
        };

        for attempt in 0..MAX_COMMIT_RETRIES {
            check_cancelled(&cancel)?;

            let mut report = SyncReport {
                encrypted: options.e2ee_enabled,
                ..Default::default()
            };

            let remote_opt =
                fetch_manifest(provider.as_ref(), e2ee_key.as_deref(), &effective_vault_id).await?;
            let is_initial_manifest = remote_opt.is_none();
            let expected_prev_revision = remote_opt.as_ref().map(|(m, _)| m.revision);
            let remote_etag = remote_opt.as_ref().and_then(|(_, etag)| etag.clone());
            let remote_device_name = remote_opt
                .as_ref()
                .map(|(m, _)| m.last_writer_device.device_name.clone())
                .unwrap_or_else(|| "Remote".to_string());

            let mut next_manifest =
                remote_opt
                    .as_ref()
                    .map(|(m, _)| m.clone())
                    .unwrap_or_else(|| SyncManifest {
                        schema_version: 1,
                        vault_id: effective_vault_id.clone(),
                        revision: 0,
                        updated_at: Utc::now().to_rfc3339(),
                        last_writer_device: DeviceInfo {
                            device_id: options.device_id.clone(),
                            device_name: options.device_name.clone(),
                        },
                        entries: BTreeMap::new(),
                    });

            // Non-blocking snapshot of local Markdown + Attachment hashes, sync base records, and unresolved conflicts
            let vault_for_snap = Arc::clone(&vault);
            let (local_meta_map, base_map, unresolved_conflicts) = tokio::task::spawn_blocking(
                move || -> std::result::Result<
                    (
                        HashMap<String, (LocalFileMeta, EntryKind)>,
                        HashMap<String, SyncStateRecord>,
                        Vec<SyncConflictRecord>,
                    ),
                    String,
                > {
                    // Auto-clear conflict gates if user manually deleted a conflict copy
                    let _ = vault_for_snap.scan_all();
                    let md_hashes = vault_for_snap
                        .snapshot_local_markdown_hashes()
                        .map_err(|e| e.to_string())?;
                    let att_hashes = vault_for_snap
                        .snapshot_local_attachment_hashes()
                        .map_err(|e| e.to_string())?;
                    let mut combined = HashMap::with_capacity(md_hashes.len() + att_hashes.len());
                    for (k, v) in md_hashes {
                        combined.insert(k, (v, EntryKind::Note));
                    }
                    for (k, v) in att_hashes {
                        combined.insert(k, (v, EntryKind::Attachment));
                    }
                    let bases = vault_for_snap
                        .list_sync_states()
                        .map_err(|e| e.to_string())?
                        .into_iter()
                        .map(|s| (s.path.clone(), s))
                        .collect();
                    let conflicts = vault_for_snap
                        .list_unresolved_conflicts()
                        .map_err(|e| e.to_string())?;
                    Ok((combined, bases, conflicts))
                },
            )
            .await
            .map_err(|e| SyncError::Provider(e.to_string()))?
            .map_err(SyncError::Provider)?;

            let unresolved_originals: HashSet<String> = unresolved_conflicts
                .iter()
                .map(|c| c.original_path.clone())
                .collect();
            let unresolved_copies: HashSet<String> = unresolved_conflicts
                .iter()
                .map(|c| c.conflict_copy_path.clone())
                .collect();

            let mut all_paths: Vec<String> = {
                let mut set: HashSet<String> = HashSet::new();
                set.extend(local_meta_map.keys().cloned());
                set.extend(base_map.keys().cloned());
                set.extend(next_manifest.entries.keys().cloned());
                let mut v: Vec<String> = set.into_iter().collect();
                v.sort();
                v
            };

            let now_utc = Utc::now();
            let now_ms = now_utc.timestamp_millis();
            let mut candidate_dead_blobs: HashSet<String> = HashSet::new();

            // Garbage-collect tombstones older than 30 days that are absent locally
            let mut gc_removed = false;
            next_manifest.entries.retain(|path, entry| {
                if !entry.deleted || local_meta_map.contains_key(path) {
                    return true;
                }
                if let Some(ref ts_str) = entry.deleted_at {
                    if let Ok(dt) = DateTime::parse_from_rfc3339(ts_str) {
                        if now_utc.signed_duration_since(dt.with_timezone(&Utc))
                            > ChronoDuration::days(TOMBSTONE_RETENTION_DAYS)
                        {
                            if let Some(ref old_ref) = entry.blob_ref {
                                candidate_dead_blobs.insert(old_ref.clone());
                            }
                            gc_removed = true;
                            return false;
                        }
                    }
                }
                true
            });
            if gc_removed {
                all_paths.retain(|p| {
                    local_meta_map.contains_key(p)
                        || base_map.contains_key(p)
                        || next_manifest.entries.contains_key(p)
                });
            }

            let mut manifest_dirty = is_initial_manifest || gc_removed;
            let mut staged_mutations: Vec<StagedLocalMutation> = Vec::new();
            // `(SyncStateRecord, Option<String>)` where `Option<String>` is Markdown text for `sync_base_blobs`
            let mut pending_base_updates: Vec<(SyncStateRecord, Option<String>)> = Vec::new();

            let mut push_tasks: Vec<(String, String, EntryKind, String, Option<String>)> =
                Vec::new();
            let mut pull_tasks: Vec<(String, String, EntryKind, String)> = Vec::new();
            let mut delete_remote_tasks: Vec<(String, String, EntryKind, Option<String>)> =
                Vec::new();
            let mut merge_tasks: Vec<(String, String, EntryKind, ManifestEntry)> = Vec::new();

            for path in all_paths {
                let base_rec = base_map.get(&path);
                let base_hash = base_rec.and_then(|b| {
                    if b.base_deleted {
                        None
                    } else {
                        b.base_hash.as_deref()
                    }
                });

                let local_pair = local_meta_map.get(&path);
                let local_hash = local_pair.map(|(m, _)| m.content_hash.as_str());

                let remote_entry = next_manifest.entries.get(&path).cloned();
                let remote_hash = remote_entry.as_ref().and_then(|e| {
                    if e.deleted {
                        None
                    } else {
                        Some(e.content_hash.as_str())
                    }
                });

                // Gate 1: Never push local recovery conflict copy files while their conflict is unresolved
                if unresolved_copies.contains(&path) && base_hash.is_none() && remote_hash.is_none()
                {
                    continue;
                }

                let kind = local_pair
                    .map(|(_, k)| k.clone())
                    .or_else(|| remote_entry.as_ref().map(|e| e.kind.clone()))
                    .unwrap_or_else(|| entry_kind_for_path(&path));

                let file_id = remote_entry
                    .as_ref()
                    .map(|e| e.file_id.clone())
                    .or_else(|| base_rec.map(|b| b.file_id.clone()))
                    .unwrap_or_else(|| Uuid::now_v7().to_string());

                match decide_sync_action(base_hash, local_hash, remote_hash) {
                    SyncAction::Noop => {}
                    SyncAction::ConvergedUpdateBase => {
                        if let Some(hash) = local_hash {
                            let base_text = if kind == EntryKind::Note {
                                Some(read_local_note_async(&vault, &path).await?)
                            } else {
                                None
                            };
                            pending_base_updates.push((
                                SyncStateRecord {
                                    path,
                                    file_id,
                                    kind: entry_kind_str(&kind).to_string(),
                                    base_hash: Some(hash.to_string()),
                                    base_deleted: false,
                                    remote_etag: None,
                                    remote_revision: next_manifest.revision,
                                    sync_status: "synced".to_string(),
                                    last_synced_ms: now_ms,
                                },
                                base_text,
                            ));
                        }
                    }
                    SyncAction::PushLocal => {
                        // Gate 2: Hold auto-push of an unresolved conflicted original path
                        // until the user explicitly resolves the conflict in UI or removes the conflict copy.
                        if unresolved_originals.contains(&path) {
                            continue;
                        }
                        if let Some(hash) = local_hash {
                            let prev_blob_ref = remote_entry.and_then(|e| e.blob_ref);
                            push_tasks.push((
                                path,
                                file_id,
                                kind,
                                hash.to_string(),
                                prev_blob_ref,
                            ));
                        }
                    }
                    SyncAction::ReviveLocalOverRemoteDelete => {
                        if let Some(hash) = local_hash {
                            let prev_blob_ref = remote_entry.and_then(|e| e.blob_ref);
                            push_tasks.push((
                                path,
                                file_id,
                                kind,
                                hash.to_string(),
                                prev_blob_ref,
                            ));
                        }
                    }
                    SyncAction::DeleteRemote => {
                        let old_ref = remote_entry.and_then(|e| e.blob_ref);
                        delete_remote_tasks.push((path, file_id, kind, old_ref));
                    }
                    SyncAction::PullRemote | SyncAction::RestoreRemoteOverLocalDelete => {
                        if let Some(entry) = remote_entry {
                            let blob_ref = entry.blob_ref.unwrap_or_else(|| path.clone());
                            pull_tasks.push((path, file_id, kind, blob_ref));
                        }
                    }
                    SyncAction::DeleteLocal => {
                        staged_mutations.push(StagedLocalMutation::DeleteEntry {
                            path: path.clone(),
                        });
                        report.deleted += 1;
                        pending_base_updates.push((
                            SyncStateRecord {
                                path,
                                file_id,
                                kind: entry_kind_str(&kind).to_string(),
                                base_hash: None,
                                base_deleted: true,
                                remote_etag: None,
                                remote_revision: next_manifest.revision,
                                sync_status: "synced".to_string(),
                                last_synced_ms: now_ms,
                            },
                            None,
                        ));
                    }
                    SyncAction::ThreeWayMerge => {
                        if let Some(entry) = remote_entry {
                            merge_tasks.push((path, file_id, kind, entry));
                        }
                    }
                }
            }

            // 1. Bounded-concurrency Pull downloads (staged in memory, NOT written to disk until manifest commits!)
            if !pull_tasks.is_empty() {
                let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_TRANSFERS));
                let mut set = JoinSet::new();
                for (path, file_id, kind, blob_ref) in pull_tasks {
                    check_cancelled(&cancel)?;
                    let permit = sem
                        .clone()
                        .acquire_owned()
                        .await
                        .map_err(|e| SyncError::Provider(e.to_string()))?;
                    let prov = Arc::clone(&provider);
                    let key_clone = e2ee_key.clone();
                    let vid = effective_vault_id.clone();
                    set.spawn(async move {
                        let _p = permit;
                        let bytes = download_entry_payload(
                            prov.as_ref(),
                            &blob_ref,
                            key_clone.as_deref(),
                            &vid,
                        )
                        .await?;
                        Ok::<(String, String, EntryKind, Vec<u8>), SyncError>((
                            path, file_id, kind, bytes,
                        ))
                    });
                }
                while let Some(joined) = set.join_next().await {
                    let (path, file_id, kind, bytes) =
                        joined.map_err(|e| SyncError::Provider(e.to_string()))??;
                    let base_text = if kind == EntryKind::Note {
                        let text = String::from_utf8(bytes.clone()).map_err(|e| {
                            SyncError::Provider(format!("UTF-8 解码失败 ({}): {}", path, e))
                        })?;
                        Some(text)
                    } else {
                        None
                    };
                    let hash = sha256_bytes_hex(&bytes);
                    staged_mutations.push(StagedLocalMutation::WriteEntry {
                        path: path.clone(),
                        kind: kind.clone(),
                        bytes,
                    });
                    report.pulled += 1;
                    pending_base_updates.push((
                        SyncStateRecord {
                            path,
                            file_id,
                            kind: entry_kind_str(&kind).to_string(),
                            base_hash: Some(hash),
                            base_deleted: false,
                            remote_etag: None,
                            remote_revision: next_manifest.revision,
                            sync_status: "synced".to_string(),
                            last_synced_ms: now_ms,
                        },
                        base_text,
                    ));
                }
            }

            // 2. Bounded-concurrency Push uploads
            if !push_tasks.is_empty() {
                let sem = Arc::new(Semaphore::new(MAX_CONCURRENT_TRANSFERS));
                let mut set = JoinSet::new();
                for (path, file_id, kind, hash, prev_blob_ref) in push_tasks {
                    check_cancelled(&cancel)?;
                    let bytes = read_local_bytes_async(&vault, &path).await?;
                    let permit = sem
                        .clone()
                        .acquire_owned()
                        .await
                        .map_err(|e| SyncError::Provider(e.to_string()))?;
                    let prov = Arc::clone(&provider);
                    let key_clone = e2ee_key.clone();
                    let vid = effective_vault_id.clone();
                    set.spawn(async move {
                        let _p = permit;
                        let (blob_ref, etag, enc_size) = upload_entry_payload(
                            prov.as_ref(),
                            &path,
                            &file_id,
                            &hash,
                            &bytes,
                            key_clone.as_deref(),
                            &vid,
                        )
                        .await?;
                        Ok::<_, SyncError>((
                            path,
                            file_id,
                            kind,
                            hash,
                            bytes,
                            blob_ref,
                            etag,
                            enc_size,
                            prev_blob_ref,
                        ))
                    });
                }
                while let Some(joined) = set.join_next().await {
                    let (
                        path,
                        file_id,
                        kind,
                        hash,
                        bytes,
                        blob_ref,
                        etag,
                        enc_size,
                        prev_blob_ref,
                    ) = joined.map_err(|e| SyncError::Provider(e.to_string()))??;

                    if let Some(old_ref) = prev_blob_ref {
                        if old_ref != blob_ref {
                            candidate_dead_blobs.insert(old_ref);
                        }
                    }

                    let plain_len = bytes.len() as u64;
                    let base_text = if kind == EntryKind::Note {
                        String::from_utf8(bytes).ok()
                    } else {
                        None
                    };

                    next_manifest.entries.insert(
                        path.clone(),
                        ManifestEntry {
                            file_id: file_id.clone(),
                            kind: kind.clone(),
                            content_hash: hash.clone(),
                            size: plain_len,
                            mtime_ms: now_ms,
                            deleted: false,
                            deleted_at: None,
                            blob_ref: Some(blob_ref),
                            encrypted_size: enc_size,
                        },
                    );
                    manifest_dirty = true;
                    report.pushed += 1;
                    pending_base_updates.push((
                        SyncStateRecord {
                            path,
                            file_id,
                            kind: entry_kind_str(&kind).to_string(),
                            base_hash: Some(hash),
                            base_deleted: false,
                            remote_etag: etag,
                            remote_revision: next_manifest.revision + 1,
                            sync_status: "synced".to_string(),
                            last_synced_ms: now_ms,
                        },
                        base_text,
                    ));
                }
            }

            // 3. Stage Remote Tombstones (actual remote blob deletion runs AFTER manifest commit!)
            for (path, file_id, kind, old_ref) in delete_remote_tasks {
                check_cancelled(&cancel)?;
                let target = old_ref.unwrap_or_else(|| path.clone());
                candidate_dead_blobs.insert(target);

                next_manifest.entries.insert(
                    path.clone(),
                    ManifestEntry {
                        file_id: file_id.clone(),
                        kind: kind.clone(),
                        content_hash: String::new(),
                        size: 0,
                        mtime_ms: now_ms,
                        deleted: true,
                        deleted_at: Some(now_utc.to_rfc3339()),
                        blob_ref: None,
                        encrypted_size: None,
                    },
                );
                manifest_dirty = true;
                report.deleted += 1;
                pending_base_updates.push((
                    SyncStateRecord {
                        path,
                        file_id,
                        kind: entry_kind_str(&kind).to_string(),
                        base_hash: None,
                        base_deleted: true,
                        remote_etag: None,
                        remote_revision: next_manifest.revision + 1,
                        sync_status: "synced".to_string(),
                        last_synced_ms: now_ms,
                    },
                    None,
                ));
            }

            // 4. Three-Way Merges (Markdown `diffy`) & Binary Attachment Conflict Copies
            for (path, file_id, kind, entry) in merge_tasks {
                check_cancelled(&cancel)?;
                let blob_ref = entry.blob_ref.as_deref().unwrap_or(&path);
                let remote_bytes = download_entry_payload(
                    provider.as_ref(),
                    blob_ref,
                    e2ee_key.as_deref(),
                    &effective_vault_id,
                )
                .await?;

                if kind == EntryKind::Attachment {
                    // Binary attachments cannot be text-merged: preserve local file & save remote conflict copy
                    let conflict_path = format_conflict_path(&path, &remote_device_name, now_utc);
                    let remote_hash_str = sha256_bytes_hex(&remote_bytes);
                    staged_mutations.push(StagedLocalMutation::RecordConflict {
                        original_path: path.clone(),
                        conflict_copy_path: conflict_path,
                        kind: EntryKind::Attachment,
                        conflict_bytes: remote_bytes,
                        remote_device_name: remote_device_name.clone(),
                    });
                    report.conflicts += 1;
                    pending_base_updates.push((
                        SyncStateRecord {
                            path,
                            file_id,
                            kind: "attachment".to_string(),
                            base_hash: Some(remote_hash_str),
                            base_deleted: false,
                            remote_etag: None,
                            remote_revision: next_manifest.revision,
                            sync_status: "conflict".to_string(),
                            last_synced_ms: now_ms,
                        },
                        None,
                    ));
                    continue;
                }

                let local_text = read_local_note_async(&vault, &path).await?;
                let remote_text = String::from_utf8(remote_bytes).map_err(|e| {
                    SyncError::Provider(format!("UTF-8 解码失败 ({}): {}", blob_ref, e))
                })?;

                let vault_for_base = Arc::clone(&vault);
                let path_for_base = path.clone();
                let base_text = tokio::task::spawn_blocking(move || {
                    vault_for_base
                        .get_sync_base_blob(&path_for_base)
                        .ok()
                        .flatten()
                        .and_then(|z| decompress_zstd(&z).ok())
                        .and_then(|b| String::from_utf8(b).ok())
                        .unwrap_or_default()
                })
                .await
                .unwrap_or_default();

                match three_way_merge(&base_text, &local_text, &remote_text) {
                    MergeOutcome::Clean(merged) => {
                        let merged_hash = sha256_hex(&merged);
                        let (next_ref, etag, enc_size) = upload_entry_payload(
                            provider.as_ref(),
                            &path,
                            &file_id,
                            &merged_hash,
                            merged.as_bytes(),
                            e2ee_key.as_deref(),
                            &effective_vault_id,
                        )
                        .await?;
                        if let Some(old_ref) = entry.blob_ref {
                            if old_ref != next_ref {
                                candidate_dead_blobs.insert(old_ref);
                            }
                        }
                        staged_mutations.push(StagedLocalMutation::WriteEntry {
                            path: path.clone(),
                            kind: EntryKind::Note,
                            bytes: merged.as_bytes().to_vec(),
                        });
                        next_manifest.entries.insert(
                            path.clone(),
                            ManifestEntry {
                                file_id: file_id.clone(),
                                kind: EntryKind::Note,
                                content_hash: merged_hash.clone(),
                                size: merged.len() as u64,
                                mtime_ms: now_ms,
                                deleted: false,
                                deleted_at: None,
                                blob_ref: Some(next_ref),
                                encrypted_size: enc_size,
                            },
                        );
                        manifest_dirty = true;
                        report.merged += 1;
                        pending_base_updates.push((
                            SyncStateRecord {
                                path,
                                file_id,
                                kind: "note".to_string(),
                                base_hash: Some(merged_hash),
                                base_deleted: false,
                                remote_etag: etag,
                                remote_revision: next_manifest.revision + 1,
                                sync_status: "synced".to_string(),
                                last_synced_ms: now_ms,
                            },
                            Some(merged),
                        ));
                    }
                    MergeOutcome::Conflict {
                        local_preserved: _,
                        remote_copy,
                    } => {
                        let conflict_path =
                            format_conflict_path(&path, &remote_device_name, now_utc);
                        staged_mutations.push(StagedLocalMutation::RecordConflict {
                            original_path: path.clone(),
                            conflict_copy_path: conflict_path,
                            kind: EntryKind::Note,
                            conflict_bytes: remote_copy.as_bytes().to_vec(),
                            remote_device_name: remote_device_name.clone(),
                        });
                        let remote_hash_str = sha256_hex(&remote_copy);
                        report.conflicts += 1;
                        pending_base_updates.push((
                            SyncStateRecord {
                                path,
                                file_id,
                                kind: "note".to_string(),
                                base_hash: Some(remote_hash_str),
                                base_deleted: false,
                                remote_etag: None,
                                remote_revision: next_manifest.revision,
                                sync_status: "conflict".to_string(),
                                last_synced_ms: now_ms,
                            },
                            Some(remote_copy),
                        ));
                    }
                }
            }

            // 5. Commit Remote Manifest FIRST with optimistic `If-Match` / `If-None-Match: "*"`
            if manifest_dirty {
                check_cancelled(&cancel)?;
                next_manifest.revision += 1;
                next_manifest.updated_at = Utc::now().to_rfc3339();
                next_manifest.last_writer_device = DeviceInfo {
                    device_id: options.device_id.clone(),
                    device_name: options.device_name.clone(),
                };

                match commit_manifest(
                    provider.as_ref(),
                    &next_manifest,
                    is_initial_manifest,
                    expected_prev_revision,
                    remote_etag.as_deref(),
                    e2ee_key.as_deref(),
                    &effective_vault_id,
                )
                .await
                {
                    Ok(_) => {}
                    Err(SyncError::PreconditionFailed) if attempt + 1 < MAX_COMMIT_RETRIES => {
                        // Neither local disk/SQLite nor live remote blobs were mutated — safe to retry!
                        continue;
                    }
                    Err(e) => return Err(e),
                }

                // 5b. Post-commit GC of superseded E2EE `.enc` blobs & retired tombstone blobs.
                // Never deletes a blob_ref still referenced by ANY active manifest entry (e.g. file rename).
                if !candidate_dead_blobs.is_empty() {
                    let active_blob_refs: HashSet<String> = next_manifest
                        .entries
                        .iter()
                        .filter(|(_, e)| !e.deleted)
                        .map(|(path, e)| e.blob_ref.clone().unwrap_or_else(|| path.clone()))
                        .collect();

                    for dead_ref in candidate_dead_blobs {
                        if !active_blob_refs.contains(&dead_ref) {
                            let _ = provider.delete_blob(&dead_ref).await;
                        }
                    }
                }
            }

            // 6. Apply staged local disk mutations & commit SQLite base states in one blocking batch
            let vault_apply = Arc::clone(&vault);
            tokio::task::spawn_blocking(move || -> Result<()> {
                for mutation in staged_mutations {
                    match mutation {
                        StagedLocalMutation::WriteEntry { path, kind, bytes } => match kind {
                            EntryKind::Note => {
                                let content = String::from_utf8(bytes)
                                    .map_err(|e| SyncError::Provider(e.to_string()))?;
                                vault_apply
                                    .write_note(&path, &content)
                                    .map_err(|e| SyncError::Provider(e.to_string()))?;
                            }
                            EntryKind::Attachment => {
                                vault_apply
                                    .write_attachment(&path, &bytes)
                                    .map_err(|e| SyncError::Provider(e.to_string()))?;
                            }
                        },
                        StagedLocalMutation::DeleteEntry { path } => {
                            vault_apply
                                .delete_entry(&path)
                                .map_err(|e| SyncError::Provider(e.to_string()))?;
                        }
                        StagedLocalMutation::RecordConflict {
                            original_path,
                            conflict_copy_path,
                            kind,
                            conflict_bytes,
                            remote_device_name,
                        } => {
                            match kind {
                                EntryKind::Note => {
                                    let content = String::from_utf8(conflict_bytes)
                                        .map_err(|e| SyncError::Provider(e.to_string()))?;
                                    vault_apply
                                        .write_note(&conflict_copy_path, &content)
                                        .map_err(|e| SyncError::Provider(e.to_string()))?;
                                }
                                EntryKind::Attachment => {
                                    vault_apply
                                        .write_attachment(&conflict_copy_path, &conflict_bytes)
                                        .map_err(|e| SyncError::Provider(e.to_string()))?;
                                }
                            }
                            vault_apply
                                .record_sync_conflict(
                                    &original_path,
                                    &conflict_copy_path,
                                    &remote_device_name,
                                )
                                .map_err(|e| SyncError::Provider(e.to_string()))?;
                        }
                    }
                }

                let mut batch_rows: Vec<(SyncStateRecord, Option<Vec<u8>>)> =
                    Vec::with_capacity(pending_base_updates.len());
                for (rec, text_opt) in pending_base_updates {
                    let compressed = match text_opt {
                        Some(text) => Some(compress_zstd(text.as_bytes())?),
                        None => None,
                    };
                    batch_rows.push((rec, compressed));
                }
                vault_apply
                    .commit_sync_batch(&batch_rows)
                    .map_err(|e| SyncError::Provider(e.to_string()))?;

                Ok(())
            })
            .await
            .map_err(|e| SyncError::Provider(e.to_string()))??;

            report.revision = next_manifest.revision;
            return Ok((report, effective_vault_id));
        }

        Err(SyncError::PreconditionFailed)
    }
}

fn check_cancelled(cancel: &CancellationToken) -> Result<()> {
    if cancel.is_cancelled() {
        Err(SyncError::Cancelled)
    } else {
        Ok(())
    }
}

async fn read_local_note_async(vault: &Arc<Vault>, path: &str) -> Result<String> {
    let v = Arc::clone(vault);
    let p = path.to_string();
    tokio::task::spawn_blocking(move || v.read_note(&p))
        .await
        .map_err(|e| SyncError::Provider(e.to_string()))?
        .map_err(|e| SyncError::Provider(e.to_string()))
}

async fn read_local_bytes_async(vault: &Arc<Vault>, path: &str) -> Result<Vec<u8>> {
    let v = Arc::clone(vault);
    let p = path.to_string();
    tokio::task::spawn_blocking(move || v.storage().read_bytes(&p))
        .await
        .map_err(|e| SyncError::Provider(e.to_string()))?
        .map_err(|e| SyncError::Provider(e.to_string()))
}

async fn verify_remote_not_encrypted(
    provider: &dyn SyncProvider,
    vault_id: &str,
) -> Result<()> {
    if let Some((meta_bytes, _)) = provider
        .download_optional_blob(".markia/meta.json")
        .await?
    {
        let meta: RemoteVaultMeta = serde_json::from_slice(&meta_bytes)
            .map_err(|e| SyncError::Provider(format!("解析远端 meta.json 失败: {}", e)))?;
        if meta.encryption.enabled {
            return Err(SyncError::Crypto(
                "远端仓库已启用端到端加密，请在设置中开启加密并输入主口令".to_string(),
            ));
        }
    } else {
        let meta = RemoteVaultMeta {
            schema_version: 1,
            vault_id: vault_id.to_string(),
            created_at: Utc::now().to_rfc3339(),
            encryption: RemoteEncryptionMeta {
                enabled: false,
                cipher: "none".to_string(),
                kdf: "none".to_string(),
                kdf_params: KdfParams {
                    salt_b64: String::new(),
                    mem_kib: 0,
                    iterations: 0,
                    parallelism: 0,
                },
                key_check_b64: String::new(),
            },
        };
        if let Ok(bytes) = serde_json::to_vec(&meta) {
            let _ = provider
                .create_blob_if_none_match(".markia/meta.json", bytes)
                .await;
        }
    }
    Ok(())
}

async fn init_or_verify_e2ee_key(
    provider: &dyn SyncProvider,
    key_cache: &Arc<VaultKeyCache>,
    vault_id: &str,
    passphrase: &str,
) -> Result<(VaultKey, String)> {
    if passphrase.trim().is_empty() {
        return Err(SyncError::Crypto(
            "已开启端到端加密，请先填写主加密口令".to_string(),
        ));
    }

    if let Some((meta_bytes, _)) = provider
        .download_optional_blob(".markia/meta.json")
        .await?
    {
        let meta: RemoteVaultMeta = serde_json::from_slice(&meta_bytes)
            .map_err(|e| SyncError::Crypto(format!("解析远端 meta.json 失败: {}", e)))?;
        if !meta.encryption.enabled {
            return Err(SyncError::Crypto(
                "远端仓库当前为明文模式，请先关闭加密开关或使用新远端目录".to_string(),
            ));
        }
        let salt = B64
            .decode(&meta.encryption.kdf_params.salt_b64)
            .map_err(|e| SyncError::Crypto(format!("解码 salt 失败: {}", e)))?;
        let check_bytes = B64
            .decode(&meta.encryption.key_check_b64)
            .map_err(|e| SyncError::Crypto(format!("解码 key_check 失败: {}", e)))?;

        let cache = Arc::clone(key_cache);
        let pass = passphrase.to_string();
        let remote_vid = meta.vault_id.clone();
        let mem_kib = meta.encryption.kdf_params.mem_kib;
        let iterations = meta.encryption.kdf_params.iterations;
        let parallelism = meta.encryption.kdf_params.parallelism;

        let key = tokio::task::spawn_blocking(move || -> Result<VaultKey> {
            let k = cache.get_or_derive(
                &remote_vid,
                &pass,
                &salt,
                mem_kib,
                iterations,
                parallelism,
            )?;
            if !k.verify_key_check(&remote_vid, &check_bytes) {
                return Err(SyncError::Crypto(
                    "端到端加密口令错误，已中止同步以保护远端数据".to_string(),
                ));
            }
            Ok(k)
        })
        .await
        .map_err(|e| SyncError::Provider(e.to_string()))??;

        return Ok((key, meta.vault_id));
    }

    // First-time E2EE initialization on remote
    let mut salt = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt);
    let mem_kib = DEFAULT_ARGON2_MEM_KIB;
    let iterations = DEFAULT_ARGON2_ITERATIONS;
    let parallelism = DEFAULT_ARGON2_PARALLELISM;

    let cache = Arc::clone(key_cache);
    let pass = passphrase.to_string();
    let vid = vault_id.to_string();
    let salt_vec = salt.to_vec();

    let (key, check_bytes) =
        tokio::task::spawn_blocking(move || -> Result<(VaultKey, Vec<u8>)> {
            let k = cache.get_or_derive(&vid, &pass, &salt_vec, mem_kib, iterations, parallelism)?;
            let chk = k.create_key_check(&vid)?;
            Ok((k, chk))
        })
        .await
        .map_err(|e| SyncError::Provider(e.to_string()))??;

    let meta = RemoteVaultMeta {
        schema_version: 1,
        vault_id: vault_id.to_string(),
        created_at: Utc::now().to_rfc3339(),
        encryption: RemoteEncryptionMeta {
            enabled: true,
            cipher: "xchacha20-poly1305".to_string(),
            kdf: "argon2id".to_string(),
            kdf_params: KdfParams {
                salt_b64: B64.encode(salt),
                mem_kib,
                iterations,
                parallelism,
            },
            key_check_b64: B64.encode(check_bytes),
        },
    };
    let meta_bytes =
        serde_json::to_vec(&meta).map_err(|e| SyncError::Provider(e.to_string()))?;
    match provider
        .create_blob_if_none_match(".markia/meta.json", meta_bytes)
        .await
    {
        Ok(_) => Ok((key, vault_id.to_string())),
        Err(SyncError::PreconditionFailed) => {
            // Another device initialized `.markia/meta.json` concurrently — verify against theirs!
            Box::pin(init_or_verify_e2ee_key(
                provider, key_cache, vault_id, passphrase,
            ))
            .await
        }
        Err(e) => Err(e),
    }
}

/// Content-addressed encrypted blob path (`blobs/<sha256_prefix_2>/<file_id>-<hash_short>.enc`)
/// so concurrent uploads never overwrite an older blob before manifest `If-Match` succeeds.
fn encrypted_blob_ref(file_id: &str, content_hash: &str) -> String {
    let hex_part = content_hash.strip_prefix("sha256:").unwrap_or(content_hash);
    let prefix = hex_part.get(0..2).unwrap_or("00");
    let short_hash = hex_part.get(0..12).unwrap_or(hex_part);
    format!("blobs/{}/{}-{}.enc", prefix, file_id, short_hash)
}

async fn fetch_manifest(
    provider: &dyn SyncProvider,
    e2ee_key: Option<&VaultKey>,
    vault_id: &str,
) -> Result<Option<(SyncManifest, Option<String>)>> {
    if let Some(key) = e2ee_key {
        let Some((enc_bytes, etag)) = provider
            .download_optional_blob(".markia/manifest.enc")
            .await?
        else {
            return Ok(None);
        };
        let key_clone = key.clone();
        let aad = format!("{}:manifest", vault_id);
        let manifest = tokio::task::spawn_blocking(move || -> Result<SyncManifest> {
            let compressed = key_clone.decrypt_envelope(&enc_bytes, aad.as_bytes())?;
            let raw = decompress_zstd(&compressed)?;
            serde_json::from_slice(&raw)
                .map_err(|e| SyncError::Provider(format!("解析加密清单失败: {}", e)))
        })
        .await
        .map_err(|e| SyncError::Provider(e.to_string()))??;
        Ok(Some((manifest, etag)))
    } else {
        let opt = provider.get_manifest().await?;
        Ok(opt.map(|r| (r.manifest, r.etag)))
    }
}

async fn commit_manifest(
    provider: &dyn SyncProvider,
    manifest: &SyncManifest,
    is_initial_manifest: bool,
    expected_prev_revision: Option<u64>,
    expected_etag: Option<&str>,
    e2ee_key: Option<&VaultKey>,
    vault_id: &str,
) -> Result<Option<String>> {
    // Fallback concurrency guard for weak WebDAV servers that omit HTTP `ETag` headers:
    // Re-fetch right before PUT to verify `revision` has not advanced since plan computation.
    if !is_initial_manifest && expected_etag.is_none() {
        let latest = fetch_manifest(provider, e2ee_key, vault_id).await?;
        let latest_rev = latest.map(|(m, _)| m.revision);
        if latest_rev != expected_prev_revision {
            return Err(SyncError::PreconditionFailed);
        }
    }

    if let Some(key) = e2ee_key {
        let raw = serde_json::to_vec(manifest).map_err(|e| SyncError::Provider(e.to_string()))?;
        let key_clone = key.clone();
        let aad = format!("{}:manifest", vault_id);
        let enc = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
            let compressed = compress_zstd(&raw)?;
            key_clone.encrypt_envelope(&compressed, aad.as_bytes())
        })
        .await
        .map_err(|e| SyncError::Provider(e.to_string()))??;

        if is_initial_manifest {
            provider
                .create_blob_if_none_match(".markia/manifest.enc", enc)
                .await
        } else {
            provider
                .upload_blob_if_match(".markia/manifest.enc", enc, expected_etag)
                .await
        }
    } else if is_initial_manifest {
        provider.create_manifest_if_none_match(manifest).await
    } else {
        provider.put_manifest(manifest, expected_etag).await
    }
}

async fn upload_entry_payload(
    provider: &dyn SyncProvider,
    logical_path: &str,
    file_id: &str,
    content_hash: &str,
    plain_bytes: &[u8],
    e2ee_key: Option<&VaultKey>,
    vault_id: &str,
) -> Result<(String, Option<String>, Option<u64>)> {
    if let Some(key) = e2ee_key {
        let blob_ref = encrypted_blob_ref(file_id, content_hash);
        let key_clone = key.clone();
        let aad = format!("{}:{}", vault_id, blob_ref);
        let owned_bytes = plain_bytes.to_vec();
        let enc = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
            let compressed = compress_zstd(&owned_bytes)?;
            key_clone.encrypt_envelope(&compressed, aad.as_bytes())
        })
        .await
        .map_err(|e| SyncError::Provider(e.to_string()))??;

        let enc_len = enc.len() as u64;
        let etag = provider.upload_blob(&blob_ref, enc).await?;
        Ok((blob_ref, etag, Some(enc_len)))
    } else {
        let etag = provider
            .upload_blob(logical_path, plain_bytes.to_vec())
            .await?;
        Ok((logical_path.to_string(), etag, None))
    }
}

async fn download_entry_payload(
    provider: &dyn SyncProvider,
    blob_ref: &str,
    e2ee_key: Option<&VaultKey>,
    vault_id: &str,
) -> Result<Vec<u8>> {
    let bytes = provider.download_blob(blob_ref).await?;
    if let Some(key) = e2ee_key {
        let key_clone = key.clone();
        let aad = format!("{}:{}", vault_id, blob_ref);
        tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
            let compressed = key_clone.decrypt_envelope(&bytes, aad.as_bytes())?;
            decompress_zstd(&compressed)
        })
        .await
        .map_err(|e| SyncError::Provider(e.to_string()))?
    } else {
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;

    #[derive(Default)]
    struct InMemoryProvider {
        blobs: Mutex<HashMap<String, (Vec<u8>, String)>>,
        seq: Mutex<u64>,
        omit_etags: bool,
    }

    impl InMemoryProvider {
        fn blob_keys(&self) -> Vec<String> {
            let guard = self.blobs.lock().unwrap();
            guard.keys().cloned().collect()
        }
    }

    #[async_trait]
    impl SyncProvider for InMemoryProvider {
        async fn download_optional_blob(
            &self,
            remote_path: &str,
        ) -> Result<Option<(Vec<u8>, Option<String>)>> {
            let guard = self.blobs.lock().unwrap();
            Ok(guard.get(remote_path).map(|(data, etag)| {
                let reported_etag = if self.omit_etags {
                    None
                } else {
                    Some(etag.clone())
                };
                (data.clone(), reported_etag)
            }))
        }

        async fn upload_blob_if_match(
            &self,
            remote_path: &str,
            data: Vec<u8>,
            expected_etag: Option<&str>,
        ) -> Result<Option<String>> {
            let mut guard = self.blobs.lock().unwrap();
            if let Some(expected) = expected_etag {
                let current_etag = guard.get(remote_path).map(|(_, e)| e.as_str());
                if current_etag != Some(expected) {
                    return Err(SyncError::PreconditionFailed);
                }
            }
            let mut seq = self.seq.lock().unwrap();
            *seq += 1;
            let new_etag = format!("etag-{}", *seq);
            guard.insert(remote_path.to_string(), (data, new_etag.clone()));
            Ok(if self.omit_etags {
                None
            } else {
                Some(new_etag)
            })
        }

        async fn create_blob_if_none_match(
            &self,
            remote_path: &str,
            data: Vec<u8>,
        ) -> Result<Option<String>> {
            let mut guard = self.blobs.lock().unwrap();
            if guard.contains_key(remote_path) {
                return Err(SyncError::PreconditionFailed);
            }
            let mut seq = self.seq.lock().unwrap();
            *seq += 1;
            let new_etag = format!("etag-{}", *seq);
            guard.insert(remote_path.to_string(), (data, new_etag.clone()));
            Ok(if self.omit_etags {
                None
            } else {
                Some(new_etag)
            })
        }

        async fn delete_blob(&self, remote_path: &str) -> Result<()> {
            let mut guard = self.blobs.lock().unwrap();
            guard.remove(remote_path);
            Ok(())
        }
    }

    #[tokio::test]
    async fn e2ee_two_device_merge_conflict_gate_blob_gc_and_attachments() {
        let base_dir =
            std::env::temp_dir().join(format!("markia_sync_e2ee_test_{}", Uuid::new_v4()));
        let vault_a = Arc::new(
            Vault::open_with_db_path(base_dir.join("dev_a"), base_dir.join("cache_a/index.db"))
                .unwrap(),
        );
        let vault_b = Arc::new(
            Vault::open_with_db_path(base_dir.join("dev_b"), base_dir.join("cache_b/index.db"))
                .unwrap(),
        );
        let mem_remote = Arc::new(InMemoryProvider::default());
        let remote: Arc<dyn SyncProvider> = mem_remote.clone();
        let coord = SyncCoordinator::new();

        let opts_a = SyncOptions {
            vault_id: "vault-shared".to_string(),
            device_id: "dev-a".to_string(),
            device_name: "MacBook".to_string(),
            e2ee_enabled: true,
            e2ee_passphrase: "correct-horse-battery-staple".to_string(),
        };
        let opts_b = SyncOptions {
            vault_id: "vault-local-b".to_string(),
            device_id: "dev-b".to_string(),
            device_name: "iPhone".to_string(),
            e2ee_enabled: true,
            e2ee_passphrase: "correct-horse-battery-staple".to_string(),
        };

        // 1. Device A creates Markdown note + binary PNG attachment & pushes encrypted
        vault_a
            .write_note("notes/roadmap.md", "# Roadmap\n\nSection A\n\nSection B\n")
            .unwrap();
        let png_bytes = vec![0x89, b'P', b'N', b'G', 0x01, 0x02, 0x03];
        vault_a
            .write_attachment("assets/arch.png", &png_bytes)
            .unwrap();

        let (rep_a1, _) = coord
            .sync_vault(
                Arc::clone(&vault_a),
                Arc::clone(&remote),
                opts_a.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rep_a1.pushed, 2);

        // 2. Device B pulls & decrypts both note and binary attachment
        let (rep_b1, adopted_vid) = coord
            .sync_vault(
                Arc::clone(&vault_b),
                Arc::clone(&remote),
                opts_b.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rep_b1.pulled, 2);
        assert_eq!(adopted_vid, "vault-shared");
        assert_eq!(
            vault_b.read_attachment("assets/arch.png").unwrap(),
            png_bytes
        );

        // 3. Non-overlapping edits on A and B -> clean 3-way merge AND old `.enc` blob GC!
        vault_a
            .write_note(
                "notes/roadmap.md",
                "# Roadmap\n\nSection A edited on MacBook\n\nSection B\n",
            )
            .unwrap();
        vault_b
            .write_note(
                "notes/roadmap.md",
                "# Roadmap\n\nSection A\n\nSection B edited on iPhone\n",
            )
            .unwrap();

        coord
            .sync_vault(
                Arc::clone(&vault_a),
                Arc::clone(&remote),
                opts_a.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        let (rep_b2, _) = coord
            .sync_vault(
                Arc::clone(&vault_b),
                Arc::clone(&remote),
                opts_b.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rep_b2.merged, 1);

        // Verify superseded `.enc` blobs were garbage-collected: only 2 live content `.enc` blobs remain!
        let enc_blobs: Vec<String> = mem_remote
            .blob_keys()
            .into_iter()
            .filter(|k| k.starts_with("blobs/"))
            .collect();
        assert_eq!(enc_blobs.len(), 2);

        // 4. Same-line conflicting edit -> conflict copy generated AND conflict gate blocks premature overwrite!
        coord
            .sync_vault(
                Arc::clone(&vault_a),
                Arc::clone(&remote),
                opts_a.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();

        vault_a
            .write_note("notes/roadmap.md", "# Roadmap Mac Conflict\n")
            .unwrap();
        vault_b
            .write_note("notes/roadmap.md", "# Roadmap iPhone Conflict\n")
            .unwrap();

        coord
            .sync_vault(
                Arc::clone(&vault_a),
                Arc::clone(&remote),
                opts_a.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        let (rep_b3, _) = coord
            .sync_vault(
                Arc::clone(&vault_b),
                Arc::clone(&remote),
                opts_b.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rep_b3.conflicts, 1);

        // While conflict is UNRESOLVED on B, an immediate subsequent sync MUST NOT overwrite remote Mac version
        // and MUST NOT push the `(conflict-...)` recovery copy to remote!
        let (rep_b_gated, _) = coord
            .sync_vault(
                Arc::clone(&vault_b),
                Arc::clone(&remote),
                opts_b.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rep_b_gated.pushed, 0);

        // Once user resolves conflict on B (deleting conflict copy & resolving record), B's chosen version pushes cleanly!
        let conflicts = vault_b.list_unresolved_conflicts().unwrap();
        assert_eq!(conflicts.len(), 1);
        vault_b
            .delete_note(&conflicts[0].conflict_copy_path)
            .unwrap();
        vault_b.resolve_sync_conflict(conflicts[0].id).unwrap();

        let (rep_b_resolved, _) = coord
            .sync_vault(
                Arc::clone(&vault_b),
                Arc::clone(&remote),
                opts_b.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rep_b_resolved.pushed, 1);

        // 5. Rename note on Device A preserving `file_id` -> syncs cleanly without deleting shared E2EE blob!
        coord
            .sync_vault(
                Arc::clone(&vault_a),
                Arc::clone(&remote),
                opts_a.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        vault_a
            .rename_note("notes/roadmap.md", "notes/roadmap-v2.md")
            .unwrap();
        coord
            .sync_vault(
                Arc::clone(&vault_a),
                Arc::clone(&remote),
                opts_a,
                CancellationToken::new(),
            )
            .await
            .unwrap();
        let (rep_b_rename, _) = coord
            .sync_vault(
                Arc::clone(&vault_b),
                Arc::clone(&remote),
                opts_b,
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rep_b_rename.pulled, 1);
        assert_eq!(rep_b_rename.deleted, 1);
        assert_eq!(
            vault_b.read_note("notes/roadmap-v2.md").unwrap(),
            "# Roadmap iPhone Conflict\n"
        );

        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[tokio::test]
    async fn weak_webdav_without_etags_syncs_and_verifies_revisions_cleanly() {
        let base_dir =
            std::env::temp_dir().join(format!("markia_weak_dav_test_{}", Uuid::new_v4()));
        let vault_a = Arc::new(
            Vault::open_with_db_path(base_dir.join("dev_a"), base_dir.join("cache_a/index.db"))
                .unwrap(),
        );
        let vault_b = Arc::new(
            Vault::open_with_db_path(base_dir.join("dev_b"), base_dir.join("cache_b/index.db"))
                .unwrap(),
        );
        let remote: Arc<dyn SyncProvider> = Arc::new(InMemoryProvider {
            omit_etags: true,
            ..Default::default()
        });
        let coord = SyncCoordinator::new();

        let opts_a = SyncOptions {
            vault_id: "vault-plain".to_string(),
            device_id: "dev-a".to_string(),
            device_name: "LinuxDesktop".to_string(),
            e2ee_enabled: false,
            e2ee_passphrase: String::new(),
        };
        let opts_b = SyncOptions {
            vault_id: "vault-plain".to_string(),
            device_id: "dev-b".to_string(),
            device_name: "AndroidPhone".to_string(),
            e2ee_enabled: false,
            e2ee_passphrase: String::new(),
        };

        vault_a
            .write_note("notes/weak-dav.md", "# Weak WebDAV\n\nInitial paragraph\n")
            .unwrap();
        let (rep_a1, _) = coord
            .sync_vault(
                Arc::clone(&vault_a),
                Arc::clone(&remote),
                opts_a.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rep_a1.pushed, 1);
        assert_eq!(rep_a1.revision, 1);

        let (rep_b1, _) = coord
            .sync_vault(
                Arc::clone(&vault_b),
                Arc::clone(&remote),
                opts_b.clone(),
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rep_b1.pulled, 1);

        vault_b
            .write_note("notes/weak-dav.md", "# Weak WebDAV\n\nEdited on Android\n")
            .unwrap();
        let (rep_b2, _) = coord
            .sync_vault(
                Arc::clone(&vault_b),
                Arc::clone(&remote),
                opts_b,
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rep_b2.pushed, 1);
        assert_eq!(rep_b2.revision, 2);

        let (rep_a2, _) = coord
            .sync_vault(
                Arc::clone(&vault_a),
                Arc::clone(&remote),
                opts_a,
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rep_a2.pulled, 1);
        assert!(vault_a
            .read_note("notes/weak-dav.md")
            .unwrap()
            .contains("Edited on Android"));

        let _ = std::fs::remove_dir_all(&base_dir);
    }
}

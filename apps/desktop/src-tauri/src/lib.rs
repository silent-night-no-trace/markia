mod clipper;
mod image_ops;
mod menu;
mod quick_capture;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use notify_debouncer_mini::Debouncer;
use markia_ai::{AiConfig, OpenAiCompatibleClient, QuantizedInt8Vector};
use markia_core::{
    is_markdown_path, upsert_frontmatter_keywords, upsert_frontmatter_tags, DocumentMeta,
    DocumentSummary, KnowledgeGraphData, SearchResult, SyncConflictRecord, TagSummary, Vault,
};
use markia_sync::{
    build_sync_provider, poll_github_device_token, start_github_device_flow, AppConfigStore,
    CancellationToken, GitHubDeviceCodeResponse, GitHubDevicePollOutcome, ImageAssetSettings,
    KeywordSettings, StoredAiProviderConfig, SyncCoordinator, SyncOptions, SyncReport,
    UnifiedSyncConfig, WebClipperSettings, WebDavSyncConfig,
};
use serde::Serialize;
use tauri::{
    http::{Request as HttpRequest, Response as HttpResponse, StatusCode},
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WindowEvent,
};

const MAX_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;
pub(crate) const MAX_MEDIA_PREVIEW_BYTES: u64 = 35 * 1024 * 1024;

const WELCOME_NOTE: &str = "---\ntitle: 欢迎使用 Markia\ntags: [markia, local-first]\nkeywords: [纯文本, 三方合并]\n---\n\n# 欢迎使用 Markia\n\n采用 **Tauri v2 + Rust + Svelte 5 + CodeMirror 6** 构建。\n\n- [x] 本地 `.md` 文件夹直读与增量索引（SQLite WAL 缓存与 Vault 目录彻底隔离）\n- [x] 中文 2-gram 毫秒级全文检索与零配置关键词提取\n- [x] 支持粘贴/拖拽图片附件自动归档 `assets/` 并参与端到端加密同步\n- [ ] 在右上角设置中配置 WebDAV / S3 / GitHub 同步（支持 E2EE）或 BYOK AI 模型\n\n试试点击双链：[[同步架构]]，按 `Cmd+K` 唤起命令面板，或按 `Cmd+Shift+N` 快速速记。\n";

struct ActiveVault {
    root: PathBuf,
    vault: Arc<Vault>,
    _watcher: Option<Debouncer<notify::RecommendedWatcher>>,
}

struct AppState {
    active: Mutex<Option<ActiveVault>>,
    config_store: Arc<AppConfigStore>,
    sync_coordinator: Arc<SyncCoordinator>,
    clipper_manager: Arc<clipper::ClipperBridgeManager>,
    active_sync_cancel: Mutex<Option<CancellationToken>>,
    closing_confirmed: AtomicBool,
}

#[derive(Serialize)]
struct OpenVaultResponse {
    root: String,
    indexed: usize,
    skipped_unchanged: usize,
    removed: usize,
    renamed: usize,
}

#[derive(Serialize)]
struct AiKeywordsResponse {
    keywords: Vec<String>,
    updated_markdown: Option<String>,
    summary: Option<DocumentSummary>,
}

#[derive(Serialize)]
struct AiAutoTagResponse {
    tags: Vec<String>,
    updated_markdown: Option<String>,
    summary: Option<DocumentSummary>,
}

#[derive(Serialize)]
struct EmbeddingIndexReport {
    embedded_chunks: usize,
    remaining_chunks: usize,
    model_id: String,
}

fn to_ai_config(stored: StoredAiProviderConfig) -> AiConfig {
    AiConfig {
        enabled: stored.enabled,
        base_url: stored.base_url,
        api_key: stored.api_key,
        model: stored.model,
        embedding_model: stored.embedding_model,
        auto_background_organize: stored.auto_background_organize,
    }
}

fn to_stored_ai_config(cfg: &AiConfig) -> StoredAiProviderConfig {
    StoredAiProviderConfig {
        enabled: cfg.enabled,
        base_url: cfg.base_url.clone(),
        api_key: cfg.api_key.clone(),
        model: cfg.model.clone(),
        embedding_model: cfg.embedding_model.clone(),
        auto_background_organize: cfg.auto_background_organize,
    }
}

fn default_vault_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .document_dir()
        .or_else(|_| app.path().app_data_dir())
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("MarkiaVault")
}

/// Fast non-blocking Vault mount for `< 0.5s` cold start:
/// Opens the external WAL SQLite index immediately and attaches the filesystem watcher,
/// deferring disk incremental `scan_all()` to a background worker thread.
fn mount_vault_fast(
    app: &AppHandle,
    config_store: &AppConfigStore,
    root: PathBuf,
) -> Result<ActiveVault, String> {
    let db_path = config_store.index_db_path_for_vault(&root);
    let vault = Arc::new(Vault::open_with_db_path(&root, &db_path).map_err(|e| e.to_string())?);

    // Sync keyword extraction flag into the index DB so `index_markdown` honors it
    let kw = config_store.get_keyword_settings(&root);
    let _ = vault.set_setting_json(
        "search.local_keyword_extract",
        &kw.local_keyword_extract.to_string(),
    );

    let _ = config_store.set_last_vault_root(&root);

    let handle = app.clone();
    let watcher = vault
        .start_watcher(move |changed_paths| {
            let _ = handle.emit("vault-changed", changed_paths);
        })
        .ok();

    Ok(ActiveVault {
        root,
        vault,
        _watcher: watcher,
    })
}

fn spawn_background_scan(app: AppHandle, vault: Arc<Vault>) {
    tauri::async_runtime::spawn_blocking(move || {
        if let Ok(stats) = vault.scan_all() {
            let is_empty = vault.list_notes().map(|n| n.is_empty()).unwrap_or(false);
            if is_empty {
                let _ = vault.write_note("welcome.md", WELCOME_NOTE);
                let _ = app.emit("vault-changed", vec!["welcome.md".to_string()]);
            } else if stats.indexed > 0 || stats.removed > 0 || stats.renamed > 0 {
                let _ = app.emit("vault-changed", Vec::<String>::new());
            }
        }
    });
}

fn clone_active_vault(state: &State<'_, AppState>) -> Result<(PathBuf, Arc<Vault>), String> {
    let guard = state.active.lock().unwrap_or_else(|p| p.into_inner());
    let active = guard.as_ref().ok_or("尚未打开本地笔记目录")?;
    Ok((active.root.clone(), Arc::clone(&active.vault)))
}

pub(crate) fn sanitize_attachment_filename(raw_name: &str) -> (String, String) {
    let file_part = raw_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("attachment")
        .trim();
    let (raw_stem, raw_ext) = match file_part.rsplit_once('.') {
        Some((s, e)) if !e.is_empty() && e.len() <= 10 => (s, e),
        _ => (file_part, "bin"),
    };
    let stem: String = raw_stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let safe_stem = if stem.is_empty() {
        "paste".to_string()
    } else {
        stem.chars().take(40).collect()
    };
    let ext: String = raw_ext
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    let safe_ext = if ext.is_empty() || ext == "md" {
        "bin".to_string()
    } else {
        ext
    };
    (safe_stem, safe_ext)
}

#[tauri::command]
async fn open_vault(
    app: AppHandle,
    state: State<'_, AppState>,
    root_path: String,
) -> Result<OpenVaultResponse, String> {
    let config_store = Arc::clone(&state.config_store);
    let app_clone = app.clone();
    let target_root = PathBuf::from(root_path);

    let (active, resp) =
        tokio::task::spawn_blocking(move || -> Result<(ActiveVault, OpenVaultResponse), String> {
            let active = mount_vault_fast(&app_clone, &config_store, target_root.clone())?;
            let stats = active.vault.scan_all().map_err(|e| e.to_string())?;
            if active
                .vault
                .list_notes()
                .map_err(|e| e.to_string())?
                .is_empty()
            {
                let _ = active.vault.write_note("welcome.md", WELCOME_NOTE);
            }
            let resp = OpenVaultResponse {
                root: target_root.to_string_lossy().to_string(),
                indexed: stats.indexed,
                skipped_unchanged: stats.skipped_unchanged,
                removed: stats.removed,
                renamed: stats.renamed,
            };
            Ok((active, resp))
        })
        .await
        .map_err(|e| e.to_string())??;

    let active_root = active.root.clone();
    {
        let mut guard = state.active.lock().unwrap_or_else(|p| p.into_inner());
        *guard = Some(active);
    }
    let clipper_cfg = state.config_store.get_clipper_settings(&active_root);
    let _ = state.clipper_manager.apply_settings(app.clone(), &clipper_cfg);
    let _ = app.emit("vault-changed", Vec::<String>::new());
    Ok(resp)
}

#[tauri::command]
fn get_vault_root(state: State<'_, AppState>) -> Result<String, String> {
    let (root, _) = clone_active_vault(&state)?;
    Ok(root.to_string_lossy().to_string())
}

#[tauri::command]
async fn list_notes(state: State<'_, AppState>) -> Result<Vec<DocumentSummary>, String> {
    let (_, vault) = clone_active_vault(&state)?;
    tokio::task::spawn_blocking(move || vault.list_notes().map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn read_note(state: State<'_, AppState>, path: String) -> Result<String, String> {
    let (_, vault) = clone_active_vault(&state)?;
    tokio::task::spawn_blocking(move || vault.read_note(&path).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

/// Atomically save a note (guarded by `expected_root` so delayed saves never cross Vault boundaries)
/// and return its updated `DocumentSummary` for O(1) UI updates.
#[tauri::command]
async fn save_note(
    state: State<'_, AppState>,
    path: String,
    content: String,
    expected_root: Option<String>,
) -> Result<DocumentSummary, String> {
    let (root, vault) = clone_active_vault(&state)?;
    if let Some(ref exp) = expected_root {
        let current_root = root.to_string_lossy();
        if !exp.is_empty() && exp.as_str() != current_root.as_ref() {
            return Err("活跃 Vault 已切换，忽略旧目录挂起写入".to_string());
        }
    }
    tokio::task::spawn_blocking(move || vault.write_note(&path, &content).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn rename_note(
    state: State<'_, AppState>,
    old_path: String,
    new_path: String,
) -> Result<DocumentSummary, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let auto_follow = state
        .config_store
        .get_image_settings(&root)
        .auto_follow_note_rename;
    tokio::task::spawn_blocking(move || {
        vault
            .rename_note_with_options(&old_path, &new_path, auto_follow)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn delete_note(state: State<'_, AppState>, path: String) -> Result<(), String> {
    let (_, vault) = clone_active_vault(&state)?;
    tokio::task::spawn_blocking(move || vault.delete_note(&path).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

/// Save a pasted or dropped binary attachment according to the Vault's `ImageAssetSettings`
/// (defaults to sibling `./<note_stem>.assets/`, or `assets/<YYYYMM>/`, or custom fixed directory).
#[tauri::command]
async fn save_attachment(
    state: State<'_, AppState>,
    filename: String,
    data_base64: String,
    note_path: Option<String>,
) -> Result<String, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let img_settings = state.config_store.get_image_settings(&root);
    let active_note = note_path.unwrap_or_default();
    tokio::task::spawn_blocking(move || -> Result<String, String> {
        let bytes = B64
            .decode(data_base64.trim())
            .map_err(|e| format!("附件 Base64 解码失败: {}", e))?;
        if bytes.is_empty() {
            return Err("附件内容为空".to_string());
        }
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            return Err("单个附件大小上限为 25 MB".to_string());
        }

        image_ops::save_pasted_attachment_with_settings(
            &root,
            &vault,
            &img_settings,
            &active_note,
            &filename,
            &bytes,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_image_settings(state: State<'_, AppState>) -> Result<ImageAssetSettings, String> {
    let (root, _) = clone_active_vault(&state)?;
    Ok(state.config_store.get_image_settings(&root))
}

#[tauri::command]
fn save_image_settings(
    state: State<'_, AppState>,
    settings: ImageAssetSettings,
) -> Result<(), String> {
    let (root, _) = clone_active_vault(&state)?;
    state.config_store.save_image_settings(&root, &settings)
}

#[tauri::command]
async fn pick_directory_dialog(
    initial_dir: Option<String>,
    prompt: Option<String>,
) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || {
        Ok(image_ops::pick_directory_native(
            initial_dir.as_deref(),
            prompt.as_deref(),
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn pick_image_file_dialog() -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(|| Ok(image_ops::pick_image_file_native()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn copy_image_asset(
    state: State<'_, AppState>,
    src: String,
    note_path: String,
    target_mode: String,
    custom_dir: Option<String>,
) -> Result<image_ops::ImageOpResponse, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let settings = state.config_store.get_image_settings(&root);
    image_ops::copy_image_to_target(
        root,
        vault,
        settings,
        src,
        note_path,
        target_mode,
        custom_dir,
    )
    .await
}

#[tauri::command]
async fn move_image_asset(
    app: AppHandle,
    state: State<'_, AppState>,
    src: String,
    note_path: String,
    target_mode: String,
    custom_dir: Option<String>,
    update_all_notes: bool,
) -> Result<image_ops::ImageOpResponse, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let settings = state.config_store.get_image_settings(&root);
    let resp = tokio::task::spawn_blocking(move || {
        image_ops::move_image_to_target_sync(
            &root,
            &vault,
            &settings,
            &src,
            &note_path,
            &target_mode,
            custom_dir.as_deref(),
            update_all_notes,
        )
    })
    .await
    .map_err(|e| e.to_string())??;
    if resp.updated_notes_count > 0 {
        let _ = app.emit("vault-changed", Vec::<String>::new());
    }
    Ok(resp)
}

#[tauri::command]
async fn rename_image_asset(
    app: AppHandle,
    state: State<'_, AppState>,
    src: String,
    note_path: String,
    new_name: String,
    update_all_notes: bool,
) -> Result<image_ops::ImageOpResponse, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let settings = state.config_store.get_image_settings(&root);
    let resp = tokio::task::spawn_blocking(move || {
        image_ops::rename_image_sync(
            &root,
            &vault,
            &settings,
            &src,
            &note_path,
            &new_name,
            update_all_notes,
        )
    })
    .await
    .map_err(|e| e.to_string())??;
    if resp.updated_notes_count > 0 {
        let _ = app.emit("vault-changed", Vec::<String>::new());
    }
    Ok(resp)
}

#[tauri::command]
async fn archive_note_external_images(
    state: State<'_, AppState>,
    note_path: String,
) -> Result<image_ops::BatchArchiveResponse, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let settings = state.config_store.get_image_settings(&root);
    tokio::task::spawn_blocking(move || {
        image_ops::archive_external_images_in_note_sync(&root, &vault, &settings, &note_path)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn reveal_image_in_folder(
    state: State<'_, AppState>,
    src: String,
    note_path: String,
) -> Result<(), String> {
    let (root, vault) = clone_active_vault(&state)?;
    tokio::task::spawn_blocking(move || {
        let (abs, _) = image_ops::resolve_existing_local_image(&root, &vault, &src, &note_path)?;
        image_ops::reveal_in_file_manager(&abs)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn search_notes(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
    use_neural: Option<bool>,
) -> Result<Vec<SearchResult>, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let lim = limit.unwrap_or(30);

    // Optional neural query vector when an embedding model is configured (falls back silently)
    let mut neural_pair: Option<(String, QuantizedInt8Vector)> = None;
    if use_neural.unwrap_or(false) && !query.trim().is_empty() {
        let ai_cfg = to_ai_config(state.config_store.get_ai_provider_config(&root));
        if ai_cfg.enabled && !ai_cfg.embedding_model.trim().is_empty() {
            if let Ok(client) = OpenAiCompatibleClient::new(ai_cfg) {
                if let Ok((model_id, mut vecs)) = client.embed_texts(&[query.clone()]).await {
                    if let Some(first) = vecs.pop() {
                        neural_pair = Some((model_id, QuantizedInt8Vector::from_f32(&first)));
                    }
                }
            }
        }
    }

    tokio::task::spawn_blocking(move || {
        let neural_ref = neural_pair.as_ref().map(|(m, v)| (m.as_str(), v));
        vault
            .hybrid_search(&query, neural_ref, lim)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_knowledge_graph(
    state: State<'_, AppState>,
    center_path: Option<String>,
    max_hops: Option<usize>,
) -> Result<KnowledgeGraphData, String> {
    let (_, vault) = clone_active_vault(&state)?;
    let hops = max_hops.unwrap_or(2);
    tokio::task::spawn_blocking(move || {
        vault
            .build_knowledge_graph(center_path.as_deref(), hops)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn list_vault_tags(state: State<'_, AppState>) -> Result<Vec<TagSummary>, String> {
    let (_, vault) = clone_active_vault(&state)?;
    tokio::task::spawn_blocking(move || vault.list_tags().map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_note_meta(
    state: State<'_, AppState>,
    path: String,
) -> Result<Option<DocumentMeta>, String> {
    let (_, vault) = clone_active_vault(&state)?;
    tokio::task::spawn_blocking(move || vault.get_note_meta(&path).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_sync_config(state: State<'_, AppState>) -> Result<WebDavSyncConfig, String> {
    let (root, _) = clone_active_vault(&state)?;
    Ok(state.config_store.get_sync_config(&root))
}

#[tauri::command]
fn save_sync_config(state: State<'_, AppState>, config: WebDavSyncConfig) -> Result<(), String> {
    let (root, _) = clone_active_vault(&state)?;
    state.config_store.save_sync_config(&root, &config)
}

#[tauri::command]
fn get_unified_sync_config(state: State<'_, AppState>) -> Result<UnifiedSyncConfig, String> {
    let (root, _) = clone_active_vault(&state)?;
    Ok(state.config_store.get_unified_sync_config(&root))
}

#[tauri::command]
fn save_unified_sync_config(
    state: State<'_, AppState>,
    config: UnifiedSyncConfig,
) -> Result<(), String> {
    let (root, _) = clone_active_vault(&state)?;
    state.config_store.save_unified_sync_config(&root, &config)
}

#[tauri::command]
async fn github_device_flow_start(
    client_id: String,
    web_origin: Option<String>,
) -> Result<GitHubDeviceCodeResponse, String> {
    start_github_device_flow(&client_id, web_origin.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn github_device_flow_poll(
    client_id: String,
    device_code: String,
    web_origin: Option<String>,
) -> Result<GitHubDevicePollOutcome, String> {
    poll_github_device_token(&client_id, &device_code, web_origin.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn run_sync(app: AppHandle, state: State<'_, AppState>) -> Result<SyncReport, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let cfg = state.config_store.get_unified_sync_config(&root);
    let provider = build_sync_provider(&cfg).map_err(|e| e.to_string())?;

    let (vault_id, device_id) = state.config_store.vault_identity(&root);
    let cancel = CancellationToken::new();
    {
        let mut guard = state
            .active_sync_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *guard = Some(cancel.clone());
    }

    let options = SyncOptions {
        vault_id,
        device_id,
        device_name: cfg.device_name,
        e2ee_enabled: cfg.e2ee_enabled,
        e2ee_passphrase: cfg.e2ee_passphrase,
    };

    let sync_res = state
        .sync_coordinator
        .sync_vault(vault, provider, options, cancel)
        .await;

    {
        let mut guard = state
            .active_sync_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *guard = None;
    }

    let (report, effective_vid) = sync_res.map_err(|e| e.to_string())?;
    let _ = state.config_store.update_vault_id(&root, &effective_vid);
    let _ = app.emit("vault-changed", Vec::<String>::new());
    Ok(report)
}

#[tauri::command]
fn cancel_sync(state: State<'_, AppState>) -> Result<(), String> {
    let guard = state
        .active_sync_cancel
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(ref token) = *guard {
        token.cancel();
    }
    Ok(())
}

#[tauri::command]
async fn list_conflicts(state: State<'_, AppState>) -> Result<Vec<SyncConflictRecord>, String> {
    let (_, vault) = clone_active_vault(&state)?;
    tokio::task::spawn_blocking(move || {
        vault
            .list_unresolved_conflicts()
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn resolve_conflict(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    let (_, vault) = clone_active_vault(&state)?;
    tokio::task::spawn_blocking(move || {
        vault.resolve_sync_conflict(id).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Resolve a sync conflict with an explicit user strategy:
/// - `"keep_local"`: preserve `original_path`, remove `conflict_copy_path`, clear conflict gate
/// - `"accept_remote"`: overwrite `original_path` with `conflict_copy_path`, remove copy, clear gate
/// - `"keep_both"`: keep both files and clear conflict gate
#[tauri::command]
async fn resolve_conflict_with_strategy(
    app: AppHandle,
    state: State<'_, AppState>,
    id: i64,
    strategy: String,
) -> Result<(), String> {
    let (_, vault) = clone_active_vault(&state)?;
    let changed = tokio::task::spawn_blocking(move || -> Result<Vec<String>, String> {
        let Some(rec) = vault.get_sync_conflict(id).map_err(|e| e.to_string())? else {
            return Ok(Vec::new());
        };
        let mut touched = Vec::new();
        match strategy.as_str() {
            "keep_local" => {
                let _ = vault.delete_entry(&rec.conflict_copy_path);
                touched.push(rec.conflict_copy_path);
            }
            "accept_remote" => {
                if let Ok(remote_bytes) = vault.storage().read_bytes(&rec.conflict_copy_path) {
                    if is_markdown_path(Path::new(&rec.original_path)) {
                        let text = String::from_utf8(remote_bytes).map_err(|e| e.to_string())?;
                        vault
                            .write_note(&rec.original_path, &text)
                            .map_err(|e| e.to_string())?;
                    } else {
                        vault
                            .write_attachment(&rec.original_path, &remote_bytes)
                            .map_err(|e| e.to_string())?;
                    }
                    touched.push(rec.original_path);
                }
                let _ = vault.delete_entry(&rec.conflict_copy_path);
                touched.push(rec.conflict_copy_path);
            }
            _ => {}
        }
        vault.resolve_sync_conflict(id).map_err(|e| e.to_string())?;
        Ok(touched)
    })
    .await
    .map_err(|e| e.to_string())??;

    if !changed.is_empty() {
        let _ = app.emit("vault-changed", changed);
    }
    Ok(())
}

#[tauri::command]
fn get_keyword_settings(state: State<'_, AppState>) -> Result<KeywordSettings, String> {
    let (root, _) = clone_active_vault(&state)?;
    Ok(state.config_store.get_keyword_settings(&root))
}

#[tauri::command]
async fn save_keyword_settings(
    state: State<'_, AppState>,
    settings: KeywordSettings,
) -> Result<(), String> {
    let (root, vault) = clone_active_vault(&state)?;
    state.config_store.save_keyword_settings(&root, &settings)?;
    let local_flag = settings.local_keyword_extract.to_string();
    tokio::task::spawn_blocking(move || {
        vault
            .set_setting_json("search.local_keyword_extract", &local_flag)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_ai_config(state: State<'_, AppState>) -> Result<AiConfig, String> {
    let (root, _) = clone_active_vault(&state)?;
    Ok(to_ai_config(state.config_store.get_ai_provider_config(&root)))
}

#[tauri::command]
fn save_ai_config(state: State<'_, AppState>, config: AiConfig) -> Result<(), String> {
    let (root, _) = clone_active_vault(&state)?;
    state
        .config_store
        .save_ai_provider_config(&root, &to_stored_ai_config(&config))
}

#[tauri::command]
async fn ai_summarize_note(state: State<'_, AppState>, path: String) -> Result<String, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let cfg = to_ai_config(state.config_store.get_ai_provider_config(&root));

    let path_for_read = path.clone();
    let (title, content) =
        tokio::task::spawn_blocking(move || -> Result<(String, String), String> {
            let content = vault
                .read_note(&path_for_read)
                .map_err(|e| e.to_string())?;
            let title = vault
                .get_note_meta(&path_for_read)
                .ok()
                .flatten()
                .map(|m| m.title)
                .unwrap_or(path_for_read);
            Ok((title, content))
        })
        .await
        .map_err(|e| e.to_string())??;

    let client = OpenAiCompatibleClient::new(cfg).map_err(|e| e.to_string())?;
    client
        .summarize_note(&title, &content)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn ai_extract_keywords(
    state: State<'_, AppState>,
    path: String,
) -> Result<AiKeywordsResponse, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let cfg = to_ai_config(state.config_store.get_ai_provider_config(&root));
    let kw_settings = state.config_store.get_keyword_settings(&root);

    let vault_read = Arc::clone(&vault);
    let path_for_read = path.clone();
    let (title, content) =
        tokio::task::spawn_blocking(move || -> Result<(String, String), String> {
            let content = vault_read
                .read_note(&path_for_read)
                .map_err(|e| e.to_string())?;
            let title = vault_read
                .get_note_meta(&path_for_read)
                .ok()
                .flatten()
                .map(|m| m.title)
                .unwrap_or(path_for_read);
            Ok((title, content))
        })
        .await
        .map_err(|e| e.to_string())??;

    let client = OpenAiCompatibleClient::new(cfg).map_err(|e| e.to_string())?;
    let keywords = client
        .extract_semantic_keywords(&title, &content)
        .await
        .map_err(|e| e.to_string())?;

    let kw_for_save = keywords.clone();
    let write_frontmatter = kw_settings.write_keywords_to_frontmatter;
    let (updated_markdown, summary) = tokio::task::spawn_blocking(
        move || -> Result<(Option<String>, Option<DocumentSummary>), String> {
            let mut updated_md = None;
            let mut updated_sum = None;
            if write_frontmatter && !kw_for_save.is_empty() {
                if let Ok(latest) = vault.read_note(&path) {
                    let merged_md = upsert_frontmatter_keywords(&latest, &kw_for_save);
                    if merged_md != latest {
                        let sum = vault
                            .write_note(&path, &merged_md)
                            .map_err(|e| e.to_string())?;
                        updated_md = Some(merged_md);
                        updated_sum = Some(sum);
                    }
                }
            }
            vault
                .save_ai_keywords(&path, &kw_for_save)
                .map_err(|e| e.to_string())?;
            Ok((updated_md, updated_sum))
        },
    )
    .await
    .map_err(|e| e.to_string())??;

    Ok(AiKeywordsResponse {
        keywords,
        updated_markdown,
        summary,
    })
}

#[tauri::command]
async fn ai_auto_tag_note(
    state: State<'_, AppState>,
    path: String,
) -> Result<AiAutoTagResponse, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let cfg = to_ai_config(state.config_store.get_ai_provider_config(&root));
    let kw_settings = state.config_store.get_keyword_settings(&root);

    let vault_read = Arc::clone(&vault);
    let path_for_read = path.clone();
    let (title, content, existing_tags) = tokio::task::spawn_blocking(
        move || -> Result<(String, String, Vec<String>), String> {
            let content = vault_read
                .read_note(&path_for_read)
                .map_err(|e| e.to_string())?;
            let title = vault_read
                .get_note_meta(&path_for_read)
                .ok()
                .flatten()
                .map(|m| m.title)
                .unwrap_or(path_for_read);
            let tags = vault_read
                .list_tags()
                .unwrap_or_default()
                .into_iter()
                .map(|t| t.name)
                .collect();
            Ok((title, content, tags))
        },
    )
    .await
    .map_err(|e| e.to_string())??;

    let client = OpenAiCompatibleClient::new(cfg).map_err(|e| e.to_string())?;
    let suggested = client
        .suggest_tags(&title, &content, &existing_tags)
        .await
        .map_err(|e| e.to_string())?;

    let write_frontmatter = kw_settings.write_keywords_to_frontmatter;
    let (all_tags, updated_markdown, summary) = tokio::task::spawn_blocking(
        move || -> Result<(Vec<String>, Option<String>, Option<DocumentSummary>), String> {
            let mut updated_md = None;
            let mut updated_sum = None;
            if write_frontmatter && !suggested.is_empty() {
                if let Ok(latest) = vault.read_note(&path) {
                    let merged_md = upsert_frontmatter_tags(&latest, &suggested);
                    if merged_md != latest {
                        let sum = vault
                            .write_note(&path, &merged_md)
                            .map_err(|e| e.to_string())?;
                        updated_md = Some(merged_md);
                        updated_sum = Some(sum);
                    }
                }
            }
            let tags = vault
                .save_ai_tags(&path, &suggested)
                .map_err(|e| e.to_string())?;
            Ok((tags, updated_md, updated_sum))
        },
    )
    .await
    .map_err(|e| e.to_string())??;

    Ok(AiAutoTagResponse {
        tags: all_tags,
        updated_markdown,
        summary,
    })
}

#[tauri::command]
async fn ai_index_embeddings(
    state: State<'_, AppState>,
    batch_limit: Option<usize>,
) -> Result<EmbeddingIndexReport, String> {
    let (root, vault) = clone_active_vault(&state)?;
    let cfg = to_ai_config(state.config_store.get_ai_provider_config(&root));
    let emb_name = cfg.embedding_model.trim().to_string();
    if emb_name.is_empty() {
        return Err("请先在「设置 -> 开放 AI」填写 Embedding 向量模型名（如 text-embedding-3-small 或 nomic-embed-text）".to_string());
    }
    let target_model_id = format!("emb:{}", emb_name);
    let client = OpenAiCompatibleClient::new(cfg).map_err(|e| e.to_string())?;

    let cap = batch_limit.unwrap_or(32).clamp(1, 96);
    let vault_for_list = Arc::clone(&vault);
    let model_for_list = target_model_id.clone();
    let pending = tokio::task::spawn_blocking(move || {
        vault_for_list
            .list_pending_embedding_chunks(&model_for_list, cap + 1)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;

    if pending.is_empty() {
        return Ok(EmbeddingIndexReport {
            embedded_chunks: 0,
            remaining_chunks: 0,
            model_id: target_model_id,
        });
    }

    let has_more = pending.len() > cap;
    let slice = &pending[..pending.len().min(cap)];
    let inputs: Vec<String> = slice
        .iter()
        .map(|c| {
            format!(
                "标题: {}\n章节: {}\n\n{}",
                c.doc_title,
                c.heading_path,
                c.content.chars().take(1200).collect::<String>()
            )
        })
        .collect();

    let (resolved_model_id, raw_vecs) = client
        .embed_texts(&inputs)
        .await
        .map_err(|e| e.to_string())?;
    let quantized: Vec<(i64, QuantizedInt8Vector)> = slice
        .iter()
        .zip(raw_vecs.into_iter())
        .map(|(chunk, v)| (chunk.chunk_id, QuantizedInt8Vector::from_f32(&v)))
        .collect();

    let model_to_save = resolved_model_id.clone();
    let vault_save = Arc::clone(&vault);
    let saved = tokio::task::spawn_blocking(move || {
        vault_save
            .save_chunk_embeddings(&model_to_save, &quantized)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;

    let model_rem = resolved_model_id.clone();
    let remaining = if has_more {
        tokio::task::spawn_blocking(move || {
            vault
                .list_pending_embedding_chunks(&model_rem, 5000)
                .map(|v| v.len())
                .unwrap_or(0)
        })
        .await
        .unwrap_or(0)
    } else {
        0
    };

    Ok(EmbeddingIndexReport {
        embedded_chunks: saved,
        remaining_chunks: remaining,
        model_id: resolved_model_id,
    })
}

#[tauri::command]
fn get_clipper_settings(state: State<'_, AppState>) -> Result<WebClipperSettings, String> {
    let (root, _) = clone_active_vault(&state)?;
    Ok(state.config_store.get_clipper_settings(&root))
}

#[tauri::command]
fn save_clipper_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: WebClipperSettings,
) -> Result<WebClipperSettings, String> {
    let (root, _) = clone_active_vault(&state)?;
    state.config_store.save_clipper_settings(&root, &settings)?;
    let effective = state.config_store.get_clipper_settings(&root);
    state.clipper_manager.apply_settings(app, &effective)?;
    Ok(effective)
}

#[tauri::command]
fn toggle_quick_capture_hud(app: AppHandle) -> Result<(), String> {
    quick_capture::toggle_quick_capture_window(&app)
}

#[tauri::command]
fn hide_quick_capture_hud(app: AppHandle) {
    quick_capture::hide_quick_capture_window(&app);
}

#[tauri::command]
async fn submit_quick_capture(
    app: AppHandle,
    state: State<'_, AppState>,
    content: String,
    mode: String,
    tags: Vec<String>,
) -> Result<DocumentSummary, String> {
    let (_, vault) = clone_active_vault(&state)?;
    let summary = tokio::task::spawn_blocking(move || {
        quick_capture::save_quick_capture_to_vault(&vault, &content, &mode, &tags)
    })
    .await
    .map_err(|e| e.to_string())??;

    let _ = app.emit("vault-changed", vec![summary.path.clone()]);
    Ok(summary)
}

#[tauri::command]
fn sync_native_menu_state(
    app: AppHandle,
    payload: menu::NativeMenuStatePayload,
) -> Result<(), String> {
    if let Some(handles) = app.try_state::<menu::NativeMenuHandles>() {
        handles.apply(&payload);
    }
    Ok(())
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control()) {
        return Err("无效的链接地址".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:"))
    {
        return Err("仅允许打开 http(s):// 或 mailto: 外部链接".to_string());
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", trimmed])
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn ack_quit(app: AppHandle, state: State<'_, AppState>) {
    state.closing_confirmed.store(true, Ordering::SeqCst);
    app.exit(0);
}

#[tauri::command]
fn ack_close(window: tauri::WebviewWindow, state: State<'_, AppState>) {
    state.closing_confirmed.store(true, Ordering::SeqCst);
    let _ = window.close();
}

pub(crate) fn focus_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub(crate) fn request_graceful_quit(app: &AppHandle) {
    let _ = app.emit("app-will-quit", ());
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(450)).await;
        handle.exit(0);
    });
}

fn setup_system_tray(app: &tauri::App) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
    let hud_item = MenuItem::with_id(app, "quick_capture_hud", "悬浮速记小窗", true, None::<&str>)?;
    let quick_item = MenuItem::with_id(app, "quick_capture", "主窗口新建速记", true, None::<&str>)?;
    let daily_item = MenuItem::with_id(app, "daily_note", "打开今日日记", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出 Markia", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[&show_item, &hud_item, &quick_item, &daily_item, &quit_item],
    )?;

    let mut builder = TrayIconBuilder::with_id("markia-tray")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("Markia")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => focus_main_window(app),
            "quick_capture_hud" => {
                let _ = quick_capture::toggle_quick_capture_window(app);
            }
            "quick_capture" => {
                focus_main_window(app);
                let _ = app.emit("tray-action", "quick_capture");
            }
            "daily_note" => {
                focus_main_window(app);
                let _ = app.emit("tray-action", "daily_note");
            }
            "quit" => request_graceful_quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                focus_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    let _ = builder.build(app)?;
    Ok(())
}

pub(crate) fn percent_decode_str(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(percent_decode_str(v));
            }
        }
    }
    None
}

pub(crate) fn image_mime_for_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        "avif" => Some("image/avif"),
        "tif" | "tiff" => Some("image/tiff"),
        _ => None,
    }
}

pub(crate) fn resolve_vault_rel_candidate(base_note_rel: &str, target_rel: &str) -> Option<String> {
    let base_clean = base_note_rel.replace('\\', "/");
    let target_clean = target_rel.replace('\\', "/");
    let mut stack: Vec<&str> = base_clean
        .rsplit_once('/')
        .map(|(dir, _)| dir.split('/').filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();

    for seg in target_clean.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        } else if seg == ".." {
            stack.pop()?;
        } else {
            stack.push(seg);
        }
    }

    if stack.is_empty() {
        None
    } else {
        Some(stack.join("/"))
    }
}

pub(crate) fn expand_local_abs_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("file://localhost")
        .or_else(|| trimmed.strip_prefix("file://"))
        .unwrap_or(trimmed);

    if let Some(rest) = stripped.strip_prefix("~/") {
        let home = std::env::var_os("HOME")?;
        return Some(PathBuf::from(home).join(rest));
    }
    let p = Path::new(stripped);
    if p.is_absolute()
        || (stripped.len() >= 3
            && stripped.as_bytes()[1] == b':'
            && matches!(stripped.as_bytes()[2], b'/' | b'\\'))
    {
        return Some(p.to_path_buf());
    }
    None
}

fn build_media_error_response(status: StatusCode, msg: &'static str) -> HttpResponse<Vec<u8>> {
    HttpResponse::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .header("Access-Control-Allow-Origin", "*")
        .body(msg.as_bytes().to_vec())
        .unwrap_or_else(|_| HttpResponse::new(msg.as_bytes().to_vec()))
}

fn build_media_ok_response(mime: &'static str, bytes: Vec<u8>) -> HttpResponse<Vec<u8>> {
    let mut builder = HttpResponse::builder()
        .status(StatusCode::OK)
        .header("Content-Type", mime)
        .header("Cache-Control", "private, max-age=120")
        .header("Access-Control-Allow-Origin", "*");
    if mime == "image/svg+xml" {
        builder = builder.header(
            "Content-Security-Policy",
            "default-src 'none'; style-src 'unsafe-inline'",
        );
    }
    builder
        .body(bytes)
        .unwrap_or_else(|_| HttpResponse::new(Vec::new()))
}

/// Secure local image loader for `markia-media://localhost/resolve?src=...&note=...`:
/// - Strictly whitelists image file extensions (`.png`, `.jpg`, `.gif`, `.webp`, `.svg`, etc.)
///   so non-image system or secret files can NEVER be read.
/// - Resolves Vault-relative paths first via `VaultStorage` (note-relative then Vault-root),
///   falling back to desktop absolute image paths (e.g. `/usr/local/develop/markdown-source-image/...`
///   or Typora `~/Library/Application Support/typora-user-images/...`).
fn handle_markia_media_sync(
    app: &AppHandle,
    request: HttpRequest<Vec<u8>>,
) -> HttpResponse<Vec<u8>> {
    let query = request.uri().query().unwrap_or("");
    let Some(raw_src) = parse_query_param(query, "src") else {
        return build_media_error_response(StatusCode::BAD_REQUEST, "missing src");
    };
    let note_rel = parse_query_param(query, "note").unwrap_or_default();

    let clean_src = raw_src.trim().split('#').next().unwrap_or("").split('?').next().unwrap_or("").trim();
    if clean_src.is_empty() {
        return build_media_error_response(StatusCode::BAD_REQUEST, "empty src");
    }
    let decoded_src = percent_decode_str(clean_src);

    let mime = image_mime_for_path(Path::new(&decoded_src))
        .or_else(|| image_mime_for_path(Path::new(clean_src)));
    let Some(mime) = mime else {
        return build_media_error_response(
            StatusCode::FORBIDDEN,
            "only image extensions are permitted",
        );
    };

    // 1. Absolute local image path (`/...`, `~/...`, `file:///...`, `C:\...`)
    if let Some(abs_primary) =
        expand_local_abs_path(clean_src).or_else(|| expand_local_abs_path(&decoded_src))
    {
        let mut candidates = vec![abs_primary];
        if let Some(abs_dec) = expand_local_abs_path(&decoded_src) {
            if !candidates.contains(&abs_dec) {
                candidates.push(abs_dec);
            }
        }

        for candidate in candidates {
            if image_mime_for_path(&candidate).is_none() {
                continue;
            }
            if let Ok(meta) = std::fs::metadata(&candidate) {
                if meta.is_file() && meta.len() <= MAX_MEDIA_PREVIEW_BYTES {
                    if let Ok(bytes) = std::fs::read(&candidate) {
                        return build_media_ok_response(mime, bytes);
                    }
                }
            }
        }
        return build_media_error_response(StatusCode::NOT_FOUND, "image not found");
    }

    // 2. Vault-relative image path (note-relative first, then Vault-root)
    let active_vault = {
        let state = app.state::<AppState>();
        let guard = state.active.lock().unwrap_or_else(|p| p.into_inner());
        guard.as_ref().map(|a| Arc::clone(&a.vault))
    };

    if let Some(vault) = active_vault {
        let mut rel_candidates = Vec::with_capacity(4);
        for variant in [clean_src, decoded_src.as_str()] {
            if let Some(from_note) = resolve_vault_rel_candidate(&note_rel, variant) {
                if !rel_candidates.contains(&from_note) {
                    rel_candidates.push(from_note);
                }
            }
            let from_root = variant
                .replace('\\', "/")
                .trim_start_matches("./")
                .to_string();
            if !from_root.is_empty() && !rel_candidates.contains(&from_root) {
                rel_candidates.push(from_root);
            }
        }

        for rel in rel_candidates {
            if let Ok(Some(stat)) = vault.storage().stat_file(&rel) {
                if stat.size_bytes <= MAX_MEDIA_PREVIEW_BYTES {
                    if let Ok(bytes) = vault.read_attachment(&rel) {
                        return build_media_ok_response(mime, bytes);
                    }
                }
            }
        }
    }

    build_media_error_response(StatusCode::NOT_FOUND, "image not found")
}

/// One-time non-destructive migration of legacy `dev.opennote.desktop` config & secrets
/// into `dev.markia.desktop` when upgrading from OpenNote to Markia.
fn migrate_legacy_opennote_config_dir(app_data: &Path) {
    if app_data.join("config.json").exists() {
        return;
    }
    let Some(parent) = app_data.parent() else {
        return;
    };
    let legacy_dir = parent.join("dev.opennote.desktop");
    if !legacy_dir.join("config.json").exists() {
        return;
    }
    if std::fs::create_dir_all(app_data).is_err() {
        return;
    }
    for file_name in ["config.json", ".local_master.key", "secrets.enc"] {
        let src = legacy_dir.join(file_name);
        let dst = app_data.join(file_name);
        if src.exists() && !dst.exists() {
            let _ = std::fs::copy(&src, &dst);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol("markia-media", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                let response = handle_markia_media_sync(&app, request);
                responder.respond(response);
            });
        })
        .setup(|app| {
            let app_data = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("markia-data"));
            let app_cache = app
                .path()
                .app_cache_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("markia-cache"));

            migrate_legacy_opennote_config_dir(&app_data);

            let config_store = Arc::new(
                AppConfigStore::open(app_data, app_cache)
                    .expect("failed to initialize Markia AppConfigStore"),
            );

            let initial_root = config_store
                .last_vault_root()
                .unwrap_or_else(|| default_vault_dir(app.handle()));

            let mut active_opt = None;
            let clipper_manager = Arc::new(clipper::ClipperBridgeManager::new());
            if let Ok(active) = mount_vault_fast(app.handle(), &config_store, initial_root.clone()) {
                let bg_vault = Arc::clone(&active.vault);
                active_opt = Some(active);
                spawn_background_scan(app.handle().clone(), bg_vault);
            }

            app.manage(AppState {
                active: Mutex::new(active_opt),
                config_store: Arc::clone(&config_store),
                sync_coordinator: Arc::new(SyncCoordinator::new()),
                clipper_manager: Arc::clone(&clipper_manager),
                active_sync_cancel: Mutex::new(None),
                closing_confirmed: AtomicBool::new(false),
            });

            // Start the localhost Web Clipper bridge only AFTER `AppState` is managed
            let initial_clipper = config_store.get_clipper_settings(&initial_root);
            if initial_clipper.enabled {
                let _ = clipper_manager.apply_settings(app.handle().clone(), &initial_clipper);
            }

            let _ = menu::setup_app_menu(app);
            let _ = setup_system_tray(app);
            Ok(())
        })
        .on_window_event(|window, event| {
            // Only the main window runs the flush-before-close handshake; the HUD hides itself
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let state = app.state::<AppState>();
                if !state.closing_confirmed.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.emit("app-will-close", ());
                    if let Some(wv) = app.get_webview_window(window.label()) {
                        let app_clone = app.clone();
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(400)).await;
                            let st = app_clone.state::<AppState>();
                            st.closing_confirmed.store(true, Ordering::SeqCst);
                            let _ = wv.close();
                        });
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            open_vault,
            get_vault_root,
            list_notes,
            read_note,
            save_note,
            rename_note,
            delete_note,
            save_attachment,
            get_image_settings,
            save_image_settings,
            pick_directory_dialog,
            pick_image_file_dialog,
            copy_image_asset,
            move_image_asset,
            rename_image_asset,
            archive_note_external_images,
            reveal_image_in_folder,
            search_notes,
            get_note_meta,
            get_knowledge_graph,
            list_vault_tags,
            get_sync_config,
            save_sync_config,
            get_unified_sync_config,
            save_unified_sync_config,
            github_device_flow_start,
            github_device_flow_poll,
            run_sync,
            cancel_sync,
            list_conflicts,
            resolve_conflict,
            resolve_conflict_with_strategy,
            get_keyword_settings,
            save_keyword_settings,
            get_ai_config,
            save_ai_config,
            ai_summarize_note,
            ai_extract_keywords,
            ai_auto_tag_note,
            ai_index_embeddings,
            get_clipper_settings,
            save_clipper_settings,
            toggle_quick_capture_hud,
            hide_quick_capture_hud,
            submit_quick_capture,
            sync_native_menu_state,
            open_external_url,
            ack_quit,
            ack_close
        ])
        .run(tauri::generate_context!())
        .expect("error while running Markia desktop application");
}

//! Cross-platform pure-Rust App Config & Encrypted Secret Store.
//!
//! Reusable across Desktop (`src-tauri`) and Mobile FFI (iOS Keychain / Android Keystore)
//! via the pluggable `MasterKeyProvider` trait, keeping all user preferences and credentials
//! 100% OUTSIDE the user's Markdown Vault folder and outside rebuildable `index.db`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroize;

use crate::{GitHubSyncConfig, S3SyncConfig, VaultKey, WebDavSyncConfig};

fn default_true() -> bool {
    true
}

fn default_clipper_port() -> u16 {
    27123
}

fn default_clipper_folder() -> String {
    "clips".to_string()
}

fn default_github_api_base() -> String {
    "https://api.github.com".to_string()
}

fn default_github_branch() -> String {
    "main".to_string()
}

fn default_s3_region() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncBackendKind {
    Webdav,
    S3,
    Github,
}

impl Default for SyncBackendKind {
    fn default() -> Self {
        Self::Webdav
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnifiedSyncConfig {
    #[serde(default)]
    pub backend: SyncBackendKind,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub e2ee_enabled: bool,
    #[serde(default)]
    pub e2ee_passphrase: String,

    // WebDAV
    #[serde(default)]
    pub webdav_base_url: String,
    #[serde(default)]
    pub webdav_username: String,
    #[serde(default)]
    pub webdav_password: String,

    // S3-Compatible (Cloudflare R2 / AWS S3 / OSS / COS / MinIO)
    #[serde(default)]
    pub s3_endpoint: String,
    #[serde(default = "default_s3_region")]
    pub s3_region: String,
    #[serde(default)]
    pub s3_bucket: String,
    #[serde(default)]
    pub s3_prefix: String,
    #[serde(default)]
    pub s3_access_key_id: String,
    #[serde(default)]
    pub s3_secret_access_key: String,
    #[serde(default = "default_true")]
    pub s3_force_path_style: bool,

    // GitHub Private Repository (REST Contents + Git Blobs API + Device Flow)
    #[serde(default = "default_github_api_base")]
    pub github_api_base_url: String,
    #[serde(default)]
    pub github_owner: String,
    #[serde(default)]
    pub github_repo: String,
    #[serde(default = "default_github_branch")]
    pub github_branch: String,
    #[serde(default)]
    pub github_prefix: String,
    #[serde(default)]
    pub github_token: String,
    #[serde(default)]
    pub github_oauth_client_id: String,
}

impl Default for UnifiedSyncConfig {
    fn default() -> Self {
        Self {
            backend: SyncBackendKind::Webdav,
            enabled: false,
            device_name: "Markia-Desktop".to_string(),
            e2ee_enabled: false,
            e2ee_passphrase: String::new(),
            webdav_base_url: String::new(),
            webdav_username: String::new(),
            webdav_password: String::new(),
            s3_endpoint: String::new(),
            s3_region: default_s3_region(),
            s3_bucket: String::new(),
            s3_prefix: String::new(),
            s3_access_key_id: String::new(),
            s3_secret_access_key: String::new(),
            s3_force_path_style: true,
            github_api_base_url: default_github_api_base(),
            github_owner: String::new(),
            github_repo: String::new(),
            github_branch: default_github_branch(),
            github_prefix: String::new(),
            github_token: String::new(),
            github_oauth_client_id: String::new(),
        }
    }
}

impl UnifiedSyncConfig {
    pub fn to_s3_config(&self) -> S3SyncConfig {
        S3SyncConfig {
            endpoint: self.s3_endpoint.clone(),
            region: self.s3_region.clone(),
            bucket: self.s3_bucket.clone(),
            prefix: self.s3_prefix.clone(),
            access_key_id: self.s3_access_key_id.clone(),
            secret_access_key: self.s3_secret_access_key.clone(),
            force_path_style: self.s3_force_path_style,
        }
    }

    pub fn to_github_config(&self) -> GitHubSyncConfig {
        GitHubSyncConfig {
            api_base_url: self.github_api_base_url.clone(),
            owner: self.github_owner.clone(),
            repo: self.github_repo.clone(),
            branch: self.github_branch.clone(),
            prefix: self.github_prefix.clone(),
            token: self.github_token.clone(),
            oauth_client_id: self.github_oauth_client_id.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebClipperSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_clipper_port")]
    pub port: u16,
    #[serde(default = "default_clipper_folder")]
    pub target_folder: String,
    #[serde(default)]
    pub auth_token: String,
}

impl Default for WebClipperSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: default_clipper_port(),
            target_folder: default_clipper_folder(),
            auth_token: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageSaveMode {
    /// 默认推荐：Typora 经典笔记同级目录 `./<笔记名>.assets/`（存于 Vault 内、相对路径、防系统清理、支持多端同步）
    SiblingAssets,
    /// Vault 根目录集中资产目录 `assets/<YYYYMM>/`
    VaultAssets,
    /// 用户指定的自定义固定目录（如 `/usr/local/develop/markdown-source-image`）
    CustomDir,
}

impl Default for ImageSaveMode {
    fn default() -> Self {
        Self::SiblingAssets
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageAssetSettings {
    #[serde(default)]
    pub save_mode: ImageSaveMode,
    #[serde(default)]
    pub custom_dir: String,
    #[serde(default = "default_true")]
    pub prefer_relative_path: bool,
    #[serde(default = "default_true")]
    pub auto_follow_note_rename: bool,
}

impl Default for ImageAssetSettings {
    fn default() -> Self {
        Self {
            save_mode: ImageSaveMode::SiblingAssets,
            custom_dir: String::new(),
            prefer_relative_path: true,
            auto_follow_note_rename: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeywordSettings {
    pub local_keyword_extract: bool,
    pub ai_auto_keyword_extract: bool,
    pub write_keywords_to_frontmatter: bool,
}

impl Default for KeywordSettings {
    fn default() -> Self {
        Self {
            local_keyword_extract: true,
            ai_auto_keyword_extract: false,
            write_keywords_to_frontmatter: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredAiProviderConfig {
    pub enabled: bool,
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    pub model: String,
    #[serde(default)]
    pub embedding_model: String,
    #[serde(default)]
    pub auto_background_organize: bool,
}

impl Default for StoredAiProviderConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            api_key: String::new(),
            model: "gpt-4o-mini".to_string(),
            embedding_model: String::new(),
            auto_background_organize: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredSyncPublic {
    #[serde(default)]
    pub backend: SyncBackendKind,
    pub enabled: bool,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub username: String,
    pub device_name: String,
    pub e2ee_enabled: bool,

    #[serde(default)]
    pub s3_endpoint: String,
    #[serde(default = "default_s3_region")]
    pub s3_region: String,
    #[serde(default)]
    pub s3_bucket: String,
    #[serde(default)]
    pub s3_prefix: String,
    #[serde(default)]
    pub s3_access_key_id: String,
    #[serde(default = "default_true")]
    pub s3_force_path_style: bool,

    #[serde(default = "default_github_api_base")]
    pub github_api_base_url: String,
    #[serde(default)]
    pub github_owner: String,
    #[serde(default)]
    pub github_repo: String,
    #[serde(default = "default_github_branch")]
    pub github_branch: String,
    #[serde(default)]
    pub github_prefix: String,
    #[serde(default)]
    pub github_oauth_client_id: String,
}

impl Default for StoredSyncPublic {
    fn default() -> Self {
        Self {
            backend: SyncBackendKind::Webdav,
            enabled: false,
            base_url: String::new(),
            username: String::new(),
            device_name: "Markia-Desktop".to_string(),
            e2ee_enabled: false,
            s3_endpoint: String::new(),
            s3_region: default_s3_region(),
            s3_bucket: String::new(),
            s3_prefix: String::new(),
            s3_access_key_id: String::new(),
            s3_force_path_style: true,
            github_api_base_url: default_github_api_base(),
            github_owner: String::new(),
            github_repo: String::new(),
            github_branch: default_github_branch(),
            github_prefix: String::new(),
            github_oauth_client_id: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredAiPublic {
    pub enabled: bool,
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub embedding_model: String,
    #[serde(default)]
    pub auto_background_organize: bool,
}

impl Default for StoredAiPublic {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            model: "gpt-4o-mini".to_string(),
            embedding_model: String::new(),
            auto_background_organize: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredClipperPublic {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_clipper_port")]
    pub port: u16,
    #[serde(default = "default_clipper_folder")]
    pub target_folder: String,
}

impl Default for StoredClipperPublic {
    fn default() -> Self {
        Self {
            enabled: false,
            port: default_clipper_port(),
            target_folder: default_clipper_folder(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultProfile {
    pub vault_id: String,
    pub device_id: String,
    #[serde(default)]
    sync: StoredSyncPublic,
    #[serde(default)]
    ai: StoredAiPublic,
    #[serde(default)]
    pub keywords: KeywordSettings,
    #[serde(default)]
    pub images: ImageAssetSettings,
    #[serde(default)]
    clipper: StoredClipperPublic,
}

impl Default for VaultProfile {
    fn default() -> Self {
        Self {
            vault_id: Uuid::now_v7().to_string(),
            device_id: format!("dev-{}", Uuid::new_v4()),
            sync: StoredSyncPublic::default(),
            ai: StoredAiPublic::default(),
            keywords: KeywordSettings::default(),
            images: ImageAssetSettings::default(),
            clipper: StoredClipperPublic::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AppConfigFile {
    pub last_vault_root: Option<String>,
    #[serde(default)]
    pub vaults: HashMap<String, VaultProfile>,
}

const SECRET_AAD: &[u8] = b"markia-local-secrets-v1";
const LEGACY_SECRET_AAD: &[u8] = b"opennote-local-secrets-v1";

fn write_restricted_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension(format!("tmp.{}", Uuid::new_v4().simple()));
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

/// Pluggable local master key provider so iOS Keychain, Android Keystore,
/// Windows DPAPI, or POSIX `0600` sandboxed files can supply the 256-bit wrapping key.
pub trait MasterKeyProvider: Send + Sync {
    fn load_or_init_master_key(&self) -> Result<VaultKey, String>;
}

pub struct FileMasterKeyProvider {
    key_path: PathBuf,
}

impl FileMasterKeyProvider {
    pub fn new(key_path: PathBuf) -> Self {
        Self { key_path }
    }
}

impl MasterKeyProvider for FileMasterKeyProvider {
    fn load_or_init_master_key(&self) -> Result<VaultKey, String> {
        if let Ok(mut bytes) = fs::read(&self.key_path) {
            if bytes.len() == 32 {
                let mut arr = [0u8; 32];
                arr.copy_from_slice(&bytes);
                bytes.zeroize();
                return Ok(VaultKey::from_bytes(arr));
            }
            bytes.zeroize();
        }
        let mut arr = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut arr);
        write_restricted_file(&self.key_path, &arr)?;
        Ok(VaultKey::from_bytes(arr))
    }
}

pub fn vault_fingerprint(root: &Path) -> String {
    let canonical = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    hex::encode(hasher.finalize())[..24].to_string()
}

pub struct AppConfigStore {
    config_path: PathBuf,
    secrets_path: PathBuf,
    cache_dir: PathBuf,
    local_key: VaultKey,
    config: Mutex<AppConfigFile>,
    secrets: Mutex<HashMap<String, String>>,
}

impl AppConfigStore {
    pub fn open(app_data_dir: PathBuf, app_cache_dir: PathBuf) -> Result<Self, String> {
        let key_provider = Arc::new(FileMasterKeyProvider::new(
            app_data_dir.join(".local_master.key"),
        ));
        Self::open_with_key_provider(app_data_dir, app_cache_dir, key_provider)
    }

    pub fn open_with_key_provider(
        app_data_dir: PathBuf,
        app_cache_dir: PathBuf,
        key_provider: Arc<dyn MasterKeyProvider>,
    ) -> Result<Self, String> {
        fs::create_dir_all(&app_data_dir).map_err(|e| e.to_string())?;
        fs::create_dir_all(&app_cache_dir).map_err(|e| e.to_string())?;

        let local_key = key_provider.load_or_init_master_key()?;

        let config_path = app_data_dir.join("config.json");
        let config: AppConfigFile = if config_path.exists() {
            fs::read(&config_path)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        } else {
            AppConfigFile::default()
        };

        let secrets_path = app_data_dir.join("secrets.enc");
        let secrets: HashMap<String, String> = if secrets_path.exists() {
            fs::read(&secrets_path)
                .ok()
                .and_then(|enc| {
                    local_key
                        .decrypt_envelope(&enc, SECRET_AAD)
                        .or_else(|_| local_key.decrypt_envelope(&enc, LEGACY_SECRET_AAD))
                        .ok()
                })
                .and_then(|pt| serde_json::from_slice(&pt).ok())
                .unwrap_or_default()
        } else {
            HashMap::new()
        };

        Ok(Self {
            config_path,
            secrets_path,
            cache_dir: app_cache_dir,
            local_key,
            config: Mutex::new(config),
            secrets: Mutex::new(secrets),
        })
    }

    pub fn index_db_path_for_vault(&self, vault_root: &Path) -> PathBuf {
        let fp = vault_fingerprint(vault_root);
        self.cache_dir
            .join("vault-indexes")
            .join(format!("{}.db", fp))
    }

    pub fn last_vault_root(&self) -> Option<PathBuf> {
        let guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
        guard.last_vault_root.as_ref().map(PathBuf::from)
    }

    pub fn set_last_vault_root(&self, vault_root: &Path) -> Result<(), String> {
        let fp = vault_fingerprint(vault_root);
        let mut guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
        guard.last_vault_root = Some(vault_root.to_string_lossy().to_string());
        guard.vaults.entry(fp).or_default();
        self.persist_config_locked(&guard)
    }

    pub fn vault_identity(&self, vault_root: &Path) -> (String, String) {
        let fp = vault_fingerprint(vault_root);
        let mut guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
        let profile = guard.vaults.entry(fp).or_default();
        let out = (profile.vault_id.clone(), profile.device_id.clone());
        let _ = self.persist_config_locked(&guard);
        out
    }

    pub fn update_vault_id(&self, vault_root: &Path, vault_id: &str) -> Result<(), String> {
        let fp = vault_fingerprint(vault_root);
        let mut guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
        let profile = guard.vaults.entry(fp).or_default();
        if profile.vault_id != vault_id {
            profile.vault_id = vault_id.to_string();
            self.persist_config_locked(&guard)?;
        }
        Ok(())
    }

    pub fn get_unified_sync_config(&self, vault_root: &Path) -> UnifiedSyncConfig {
        let fp = vault_fingerprint(vault_root);
        let pub_sync = {
            let guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
            guard
                .vaults
                .get(&fp)
                .map(|v| v.sync.clone())
                .unwrap_or_default()
        };
        let secrets = self.secrets.lock().unwrap_or_else(|p| p.into_inner());
        let webdav_password = secrets
            .get(&format!("{}:webdav_password", fp))
            .cloned()
            .unwrap_or_default();
        let s3_secret_access_key = secrets
            .get(&format!("{}:s3_secret_key", fp))
            .cloned()
            .unwrap_or_default();
        let github_token = secrets
            .get(&format!("{}:github_token", fp))
            .cloned()
            .unwrap_or_default();
        let e2ee_passphrase = secrets
            .get(&format!("{}:e2ee_passphrase", fp))
            .cloned()
            .unwrap_or_default();

        UnifiedSyncConfig {
            backend: pub_sync.backend,
            enabled: pub_sync.enabled,
            device_name: pub_sync.device_name,
            e2ee_enabled: pub_sync.e2ee_enabled,
            e2ee_passphrase,
            webdav_base_url: pub_sync.base_url,
            webdav_username: pub_sync.username,
            webdav_password,
            s3_endpoint: pub_sync.s3_endpoint,
            s3_region: pub_sync.s3_region,
            s3_bucket: pub_sync.s3_bucket,
            s3_prefix: pub_sync.s3_prefix,
            s3_access_key_id: pub_sync.s3_access_key_id,
            s3_secret_access_key,
            s3_force_path_style: pub_sync.s3_force_path_style,
            github_api_base_url: pub_sync.github_api_base_url,
            github_owner: pub_sync.github_owner,
            github_repo: pub_sync.github_repo,
            github_branch: pub_sync.github_branch,
            github_prefix: pub_sync.github_prefix,
            github_token,
            github_oauth_client_id: pub_sync.github_oauth_client_id,
        }
    }

    pub fn save_unified_sync_config(
        &self,
        vault_root: &Path,
        cfg: &UnifiedSyncConfig,
    ) -> Result<(), String> {
        let fp = vault_fingerprint(vault_root);
        {
            let mut guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
            let profile = guard.vaults.entry(fp.clone()).or_default();
            profile.sync = StoredSyncPublic {
                backend: cfg.backend.clone(),
                enabled: cfg.enabled,
                base_url: cfg.webdav_base_url.clone(),
                username: cfg.webdav_username.clone(),
                device_name: cfg.device_name.clone(),
                e2ee_enabled: cfg.e2ee_enabled,
                s3_endpoint: cfg.s3_endpoint.clone(),
                s3_region: cfg.s3_region.clone(),
                s3_bucket: cfg.s3_bucket.clone(),
                s3_prefix: cfg.s3_prefix.clone(),
                s3_access_key_id: cfg.s3_access_key_id.clone(),
                s3_force_path_style: cfg.s3_force_path_style,
                github_api_base_url: cfg.github_api_base_url.clone(),
                github_owner: cfg.github_owner.clone(),
                github_repo: cfg.github_repo.clone(),
                github_branch: cfg.github_branch.clone(),
                github_prefix: cfg.github_prefix.clone(),
                github_oauth_client_id: cfg.github_oauth_client_id.clone(),
            };
            self.persist_config_locked(&guard)?;
        }
        {
            let mut sec = self.secrets.lock().unwrap_or_else(|p| p.into_inner());
            sec.insert(
                format!("{}:webdav_password", fp),
                cfg.webdav_password.clone(),
            );
            sec.insert(
                format!("{}:s3_secret_key", fp),
                cfg.s3_secret_access_key.clone(),
            );
            sec.insert(format!("{}:github_token", fp), cfg.github_token.clone());
            sec.insert(
                format!("{}:e2ee_passphrase", fp),
                cfg.e2ee_passphrase.clone(),
            );
            self.persist_secrets_locked(&sec)?;
        }
        Ok(())
    }

    pub fn get_sync_config(&self, vault_root: &Path) -> WebDavSyncConfig {
        let u = self.get_unified_sync_config(vault_root);
        WebDavSyncConfig {
            enabled: u.enabled,
            base_url: u.webdav_base_url,
            username: u.webdav_username,
            password: u.webdav_password,
            device_name: u.device_name,
            e2ee_enabled: u.e2ee_enabled,
            e2ee_passphrase: u.e2ee_passphrase,
        }
    }

    pub fn save_sync_config(
        &self,
        vault_root: &Path,
        cfg: &WebDavSyncConfig,
    ) -> Result<(), String> {
        let mut u = self.get_unified_sync_config(vault_root);
        u.backend = SyncBackendKind::Webdav;
        u.enabled = cfg.enabled;
        u.webdav_base_url = cfg.base_url.clone();
        u.webdav_username = cfg.username.clone();
        u.webdav_password = cfg.password.clone();
        u.device_name = cfg.device_name.clone();
        u.e2ee_enabled = cfg.e2ee_enabled;
        u.e2ee_passphrase = cfg.e2ee_passphrase.clone();
        self.save_unified_sync_config(vault_root, &u)
    }

    pub fn get_ai_provider_config(&self, vault_root: &Path) -> StoredAiProviderConfig {
        let fp = vault_fingerprint(vault_root);
        let pub_ai = {
            let guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
            guard
                .vaults
                .get(&fp)
                .map(|v| v.ai.clone())
                .unwrap_or_default()
        };
        let secrets = self.secrets.lock().unwrap_or_else(|p| p.into_inner());
        let api_key = secrets
            .get(&format!("{}:ai_api_key", fp))
            .cloned()
            .unwrap_or_default();

        StoredAiProviderConfig {
            enabled: pub_ai.enabled,
            base_url: pub_ai.base_url,
            api_key,
            model: pub_ai.model,
            embedding_model: pub_ai.embedding_model,
            auto_background_organize: pub_ai.auto_background_organize,
        }
    }

    pub fn save_ai_provider_config(
        &self,
        vault_root: &Path,
        cfg: &StoredAiProviderConfig,
    ) -> Result<(), String> {
        let fp = vault_fingerprint(vault_root);
        {
            let mut guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
            let profile = guard.vaults.entry(fp.clone()).or_default();
            profile.ai = StoredAiPublic {
                enabled: cfg.enabled,
                base_url: cfg.base_url.clone(),
                model: cfg.model.clone(),
                embedding_model: cfg.embedding_model.clone(),
                auto_background_organize: cfg.auto_background_organize,
            };
            self.persist_config_locked(&guard)?;
        }
        {
            let mut sec = self.secrets.lock().unwrap_or_else(|p| p.into_inner());
            sec.insert(format!("{}:ai_api_key", fp), cfg.api_key.clone());
            self.persist_secrets_locked(&sec)?;
        }
        Ok(())
    }

    pub fn get_clipper_settings(&self, vault_root: &Path) -> WebClipperSettings {
        let fp = vault_fingerprint(vault_root);
        let pub_clipper = {
            let guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
            guard
                .vaults
                .get(&fp)
                .map(|v| v.clipper.clone())
                .unwrap_or_default()
        };

        let token_key = format!("{}:clipper_token", fp);
        let mut sec = self.secrets.lock().unwrap_or_else(|p| p.into_inner());
        let auth_token = match sec.get(&token_key).cloned().filter(|s| !s.is_empty()) {
            Some(t) => t,
            None => {
                let mut bytes = [0u8; 16];
                rand::thread_rng().fill_bytes(&mut bytes);
                let generated = format!("mkclip_{}", hex::encode(bytes));
                sec.insert(token_key, generated.clone());
                let _ = self.persist_secrets_locked(&sec);
                generated
            }
        };

        WebClipperSettings {
            enabled: pub_clipper.enabled,
            port: pub_clipper.port,
            target_folder: pub_clipper.target_folder,
            auth_token,
        }
    }

    pub fn save_clipper_settings(
        &self,
        vault_root: &Path,
        settings: &WebClipperSettings,
    ) -> Result<(), String> {
        let fp = vault_fingerprint(vault_root);
        {
            let mut guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
            let profile = guard.vaults.entry(fp.clone()).or_default();
            profile.clipper = StoredClipperPublic {
                enabled: settings.enabled,
                port: if settings.port == 0 {
                    default_clipper_port()
                } else {
                    settings.port
                },
                target_folder: if settings.target_folder.trim().is_empty() {
                    default_clipper_folder()
                } else {
                    settings.target_folder.trim().trim_matches('/').to_string()
                },
            };
            self.persist_config_locked(&guard)?;
        }
        if !settings.auth_token.trim().is_empty() {
            let mut sec = self.secrets.lock().unwrap_or_else(|p| p.into_inner());
            sec.insert(
                format!("{}:clipper_token", fp),
                settings.auth_token.trim().to_string(),
            );
            self.persist_secrets_locked(&sec)?;
        }
        Ok(())
    }

    pub fn get_keyword_settings(&self, vault_root: &Path) -> KeywordSettings {
        let fp = vault_fingerprint(vault_root);
        let guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
        guard
            .vaults
            .get(&fp)
            .map(|v| v.keywords.clone())
            .unwrap_or_default()
    }

    pub fn save_keyword_settings(
        &self,
        vault_root: &Path,
        settings: &KeywordSettings,
    ) -> Result<(), String> {
        let fp = vault_fingerprint(vault_root);
        let mut guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
        let profile = guard.vaults.entry(fp).or_default();
        profile.keywords = settings.clone();
        self.persist_config_locked(&guard)
    }

    pub fn get_image_settings(&self, vault_root: &Path) -> ImageAssetSettings {
        let fp = vault_fingerprint(vault_root);
        let guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
        guard
            .vaults
            .get(&fp)
            .map(|v| v.images.clone())
            .unwrap_or_default()
    }

    pub fn save_image_settings(
        &self,
        vault_root: &Path,
        settings: &ImageAssetSettings,
    ) -> Result<(), String> {
        let fp = vault_fingerprint(vault_root);
        let mut guard = self.config.lock().unwrap_or_else(|p| p.into_inner());
        let profile = guard.vaults.entry(fp).or_default();
        profile.images = settings.clone();
        self.persist_config_locked(&guard)
    }

    fn persist_config_locked(&self, cfg: &AppConfigFile) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?;
        write_restricted_file(&self.config_path, &json)
    }

    fn persist_secrets_locked(&self, secrets: &HashMap<String, String>) -> Result<(), String> {
        let raw = serde_json::to_vec(secrets).map_err(|e| e.to_string())?;
        let enc = self
            .local_key
            .encrypt_envelope(&raw, SECRET_AAD)
            .map_err(|e| e.to_string())?;
        write_restricted_file(&self.secrets_path, &enc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_encrypted_secrets_outside_vault_directory() {
        let dir =
            std::env::temp_dir().join(format!("markia_cfg_store_test_{}", Uuid::new_v4()));
        let data_dir = dir.join("data");
        let cache_dir = dir.join("cache");
        let fake_vault = dir.join("notes");
        fs::create_dir_all(&fake_vault).unwrap();

        {
            let store = AppConfigStore::open(data_dir.clone(), cache_dir.clone()).unwrap();
            store
                .save_sync_config(
                    &fake_vault,
                    &WebDavSyncConfig {
                        enabled: true,
                        base_url: "https://dav.example.com/notes".to_string(),
                        username: "alice".to_string(),
                        password: "super-secret-dav-pass".to_string(),
                        device_name: "MacBook".to_string(),
                        e2ee_enabled: true,
                        e2ee_passphrase: "vault-master-passphrase".to_string(),
                    },
                )
                .unwrap();
        }

        // Plaintext `config.json` must NOT contain any password or passphrase!
        let plain_cfg = fs::read_to_string(data_dir.join("config.json")).unwrap();
        assert!(!plain_cfg.contains("super-secret-dav-pass"));
        assert!(!plain_cfg.contains("vault-master-passphrase"));

        // Re-opening decrypts secrets cleanly
        let reopened = AppConfigStore::open(data_dir, cache_dir).unwrap();
        let sync = reopened.get_sync_config(&fake_vault);
        assert_eq!(sync.password, "super-secret-dav-pass");
        assert_eq!(sync.e2ee_passphrase, "vault-master-passphrase");

        // Default image storage mode is SiblingAssets (`./<note>.assets/`) and persists updates
        let default_img = reopened.get_image_settings(&fake_vault);
        assert_eq!(default_img.save_mode, ImageSaveMode::SiblingAssets);
        assert!(default_img.auto_follow_note_rename);
        reopened
            .save_image_settings(
                &fake_vault,
                &ImageAssetSettings {
                    save_mode: ImageSaveMode::CustomDir,
                    custom_dir: "/usr/local/develop/markdown-source-image".to_string(),
                    prefer_relative_path: true,
                    auto_follow_note_rename: true,
                },
            )
            .unwrap();
        assert_eq!(
            reopened.get_image_settings(&fake_vault).save_mode,
            ImageSaveMode::CustomDir
        );

        // Multi-cloud S3 & GitHub secrets also roundtrip in encrypted `secrets.enc` without leaking into `config.json`
        let mut unified = reopened.get_unified_sync_config(&fake_vault);
        unified.backend = SyncBackendKind::S3;
        unified.s3_endpoint = "https://acc.r2.cloudflarestorage.com".to_string();
        unified.s3_bucket = "vault".to_string();
        unified.s3_access_key_id = "AKIA_PUBLIC".to_string();
        unified.s3_secret_access_key = "SUPER_SECRET_S3_KEY".to_string();
        unified.github_token = "ghp_SUPER_SECRET_GITHUB_TOKEN".to_string();
        reopened
            .save_unified_sync_config(&fake_vault, &unified)
            .unwrap();

        let plain_after = fs::read_to_string(reopened.config_path.clone()).unwrap();
        assert!(!plain_after.contains("SUPER_SECRET_S3_KEY"));
        assert!(!plain_after.contains("ghp_SUPER_SECRET_GITHUB_TOKEN"));

        let loaded_u = reopened.get_unified_sync_config(&fake_vault);
        assert_eq!(loaded_u.backend, SyncBackendKind::S3);
        assert_eq!(loaded_u.s3_secret_access_key, "SUPER_SECRET_S3_KEY");
        assert_eq!(loaded_u.github_token, "ghp_SUPER_SECRET_GITHUB_TOKEN");

        let clipper = reopened.get_clipper_settings(&fake_vault);
        assert!(clipper.auth_token.starts_with("mkclip_"));
        assert_eq!(clipper.port, 27123);

        let _ = fs::remove_dir_all(&dir);
    }
}

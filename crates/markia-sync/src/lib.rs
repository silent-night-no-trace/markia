pub mod config_store;
pub mod coordinator;
pub mod crypto;
pub mod engine;
pub mod github;
pub mod s3;
pub mod webdav;

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use config_store::{
    vault_fingerprint, AppConfigStore, FileMasterKeyProvider, ImageAssetSettings, ImageSaveMode,
    KeywordSettings, MasterKeyProvider, StoredAiProviderConfig, SyncBackendKind, UnifiedSyncConfig,
    VaultProfile, WebClipperSettings,
};
pub use coordinator::{SyncCoordinator, SyncOptions, SyncReport, WebDavSyncConfig};
pub use crypto::{VaultKey, VaultKeyCache};
pub use engine::{decide_sync_action, format_conflict_path, SyncAction};
pub use github::{
    poll_github_device_token, start_github_device_flow, GitHubApiProvider,
    GitHubDeviceCodeResponse, GitHubDevicePollOutcome, GitHubSyncConfig,
};
pub use s3::{hmac_sha256, S3Provider, S3SyncConfig, SignedS3Headers};
pub use tokio_util::sync::CancellationToken;
pub use webdav::{encode_remote_rel_path, RemoteManifest, SyncProvider, WebDavProvider};

/// Build a concrete `SyncProvider` (`WebDavProvider`, `S3Provider`, or `GitHubApiProvider`)
/// from a `UnifiedSyncConfig`.
pub fn build_sync_provider(cfg: &UnifiedSyncConfig) -> Result<Arc<dyn SyncProvider>> {
    if !cfg.enabled {
        return Err(SyncError::Provider(
            "云同步尚未启用，请先在设置中开启并填写存储配置".to_string(),
        ));
    }
    match cfg.backend {
        SyncBackendKind::Webdav => {
            if cfg.webdav_base_url.trim().is_empty() {
                return Err(SyncError::Provider(
                    "请先配置 WebDAV 服务器地址".to_string(),
                ));
            }
            Ok(Arc::new(WebDavProvider::new(
                &cfg.webdav_base_url,
                cfg.webdav_username.clone(),
                cfg.webdav_password.clone(),
            )?))
        }
        SyncBackendKind::S3 => Ok(Arc::new(S3Provider::new(cfg.to_s3_config())?)),
        SyncBackendKind::Github => Ok(Arc::new(GitHubApiProvider::new(cfg.to_github_config())?)),
    }
}

#[derive(Debug, Error)]
pub enum SyncError {
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),

    #[error("manifest conflict (remote revision advanced)")]
    PreconditionFailed,

    #[error("sync already running for this vault")]
    AlreadyRunning,

    #[error("sync cancelled")]
    Cancelled,

    #[error("encryption error: {0}")]
    Crypto(String),

    #[error("provider error: {0}")]
    Provider(String),
}

pub type Result<T> = std::result::Result<T, SyncError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub device_id: String,
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Note,
    Attachment,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestEntry {
    pub file_id: String,
    pub kind: EntryKind,
    pub content_hash: String,
    pub size: u64,
    pub mtime_ms: i64,
    pub deleted: bool,
    pub deleted_at: Option<String>,
    pub blob_ref: Option<String>,
    pub encrypted_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncManifest {
    pub schema_version: u32,
    pub vault_id: String,
    pub revision: u64,
    pub updated_at: String,
    pub last_writer_device: DeviceInfo,
    pub entries: BTreeMap<String, ManifestEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    Clean(String),
    Conflict {
        local_preserved: String,
        remote_copy: String,
    },
}

/// Three-way Markdown merge powered by `diffy`.
/// Never silently discards concurrent edits on the same paragraph.
pub fn three_way_merge(base: &str, local: &str, remote: &str) -> MergeOutcome {
    match diffy::merge(base, local, remote) {
        Ok(merged) => MergeOutcome::Clean(merged),
        Err(_) => MergeOutcome::Conflict {
            local_preserved: local.to_string(),
            remote_copy: remote.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_non_overlapping_paragraphs_cleanly() {
        let base = "# Title\n\nPara A\n\nPara B\n";
        let local = "# Title\n\nPara A edited locally\n\nPara B\n";
        let remote = "# Title\n\nPara A\n\nPara B edited remotely\n";

        match three_way_merge(base, local, remote) {
            MergeOutcome::Clean(merged) => {
                assert!(merged.contains("Para A edited locally"));
                assert!(merged.contains("Para B edited remotely"));
            }
            MergeOutcome::Conflict { .. } => panic!("expected clean merge"),
        }
    }

    #[test]
    fn flags_same_line_conflict_without_data_loss() {
        let base = "line 1\n";
        let local = "line 1 local\n";
        let remote = "line 1 remote\n";

        assert_eq!(
            three_way_merge(base, local, remote),
            MergeOutcome::Conflict {
                local_preserved: local.to_string(),
                remote_copy: remote.to_string(),
            }
        );
    }
}

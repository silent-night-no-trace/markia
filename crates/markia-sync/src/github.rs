//! Pure-Rust GitHub Private Repository BYOS Sync Adapter (REST Contents + Git Blobs API)
//! & OAuth Device Flow helper.
//!
//! Zero native `git` or `libgit2` dependencies:
//! - Uses GitHub's blob `sha` CAS semantics for atomic `.markia/manifest.json` updates
//! - Falls back seamlessly to Git Blobs API (`/git/blobs/{sha}`) for attachments > 1 MB
//! - Compatible with GitHub.com, GitHub Enterprise, and Gitea/Forgejo (`api_base_url`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};

use crate::{encode_remote_rel_path, Result, SyncError, SyncProvider};

fn default_github_api_base() -> String {
    "https://api.github.com".to_string()
}

fn default_branch() -> String {
    "main".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubSyncConfig {
    /// Defaults to `https://api.github.com` (can also target Gitea/Forgejo `/api/v1` or GHE)
    #[serde(default = "default_github_api_base")]
    pub api_base_url: String,
    pub owner: String,
    pub repo: String,
    #[serde(default = "default_branch")]
    pub branch: String,
    /// Optional subdirectory inside the repository
    #[serde(default)]
    pub prefix: String,
    /// Fine-grained PAT, OAuth Device Flow token, or Classic PAT (stored encrypted in `secrets.enc`)
    #[serde(default)]
    pub token: String,
    /// Optional GitHub OAuth App Client ID for 1-click Device Flow authorization
    #[serde(default)]
    pub oauth_client_id: String,
}

impl Default for GitHubSyncConfig {
    fn default() -> Self {
        Self {
            api_base_url: default_github_api_base(),
            owner: String::new(),
            repo: String::new(),
            branch: default_branch(),
            prefix: String::new(),
            token: String::new(),
            oauth_client_id: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitHubDeviceCodeResponse {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum GitHubDevicePollOutcome {
    Authorized { access_token: String },
    Pending { interval_hint: Option<u64> },
    Expired,
    Denied { message: String },
}

/// Step 1 of GitHub OAuth Device Flow (`POST https://github.com/login/device/code`).
pub async fn start_github_device_flow(
    client_id: &str,
    github_web_origin: Option<&str>,
) -> Result<GitHubDeviceCodeResponse> {
    let cid = client_id.trim();
    if cid.is_empty() {
        return Err(SyncError::Provider(
            "请先填写 GitHub OAuth App Client ID（或直接填入 Fine-grained Personal Access Token）"
                .to_string(),
        ));
    }
    let origin = github_web_origin
        .unwrap_or("https://github.com")
        .trim_end_matches('/');
    let url = format!("{}/login/device/code", origin);

    let client = Client::builder()
        .user_agent("Markia/0.2")
        .timeout(Duration::from_secs(20))
        .build()?;

    let resp = client
        .post(&url)
        .header(reqwest::header::ACCEPT, "application/json")
        .json(&serde_json::json!({
            "client_id": cid,
            "scope": "repo"
        }))
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(SyncError::Provider(format!(
            "GitHub Device Flow 启动失败 ({}): {}",
            status, text
        )));
    }

    resp.json::<GitHubDeviceCodeResponse>()
        .await
        .map_err(SyncError::Network)
}

/// Step 2 of GitHub OAuth Device Flow (`POST https://github.com/login/oauth/access_token`).
pub async fn poll_github_device_token(
    client_id: &str,
    device_code: &str,
    github_web_origin: Option<&str>,
) -> Result<GitHubDevicePollOutcome> {
    let origin = github_web_origin
        .unwrap_or("https://github.com")
        .trim_end_matches('/');
    let url = format!("{}/login/oauth/access_token", origin);

    let client = Client::builder()
        .user_agent("Markia/0.2")
        .timeout(Duration::from_secs(20))
        .build()?;

    let resp = client
        .post(&url)
        .header(reqwest::header::ACCEPT, "application/json")
        .json(&serde_json::json!({
            "client_id": client_id.trim(),
            "device_code": device_code.trim(),
            "grant_type": "urn:ietf:params:oauth:grant-type:device_code"
        }))
        .send()
        .await?;

    let val: serde_json::Value = resp.json().await?;
    if let Some(tok) = val.get("access_token").and_then(|v| v.as_str()) {
        if !tok.is_empty() {
            return Ok(GitHubDevicePollOutcome::Authorized {
                access_token: tok.to_string(),
            });
        }
    }

    match val.get("error").and_then(|v| v.as_str()).unwrap_or("") {
        "authorization_pending" => Ok(GitHubDevicePollOutcome::Pending { interval_hint: None }),
        "slow_down" => {
            let next_iv = val.get("interval").and_then(|v| v.as_u64());
            Ok(GitHubDevicePollOutcome::Pending {
                interval_hint: next_iv,
            })
        }
        "expired_token" => Ok(GitHubDevicePollOutcome::Expired),
        other => Ok(GitHubDevicePollOutcome::Denied {
            message: val
                .get("error_description")
                .and_then(|v| v.as_str())
                .unwrap_or(other)
                .to_string(),
        }),
    }
}

#[derive(Deserialize)]
struct ContentsGetResponse {
    sha: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    encoding: Option<String>,
}

#[derive(Deserialize)]
struct ContentsPutResponse {
    content: Option<ContentsPutContent>,
}

#[derive(Deserialize)]
struct ContentsPutContent {
    sha: String,
}

#[derive(Deserialize)]
struct GitBlobResponse {
    content: String,
    encoding: String,
}

pub struct GitHubApiProvider {
    client: Client,
    api_base_url: String,
    owner: String,
    repo: String,
    branch: String,
    prefix: String,
    token: String,
    sha_cache: Mutex<HashMap<String, String>>,
}

impl GitHubApiProvider {
    pub fn new(cfg: GitHubSyncConfig) -> Result<Self> {
        let owner = cfg.owner.trim().trim_matches('/').to_string();
        let repo = cfg
            .repo
            .trim()
            .trim_matches('/')
            .strip_suffix(".git")
            .unwrap_or(cfg.repo.trim().trim_matches('/'))
            .to_string();
        if owner.is_empty() || repo.is_empty() {
            return Err(SyncError::Provider(
                "GitHub 仓库 Owner 与 Repo 名称不能为空".to_string(),
            ));
        }
        if cfg.token.trim().is_empty() {
            return Err(SyncError::Provider(
                "请先完成 GitHub Device Flow 授权或填写 Access Token".to_string(),
            ));
        }
        let api_base = if cfg.api_base_url.trim().is_empty() {
            default_github_api_base()
        } else {
            cfg.api_base_url.trim().trim_end_matches('/').to_string()
        };
        let branch = if cfg.branch.trim().is_empty() {
            default_branch()
        } else {
            cfg.branch.trim().to_string()
        };

        let client = Client::builder()
            .user_agent("Markia/0.2")
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(90))
            .build()?;

        Ok(Self {
            client,
            api_base_url: api_base,
            owner,
            repo,
            branch,
            prefix: cfg.prefix.trim().trim_matches('/').to_string(),
            token: cfg.token.trim().to_string(),
            sha_cache: Mutex::new(HashMap::new()),
        })
    }

    fn repo_rel_path(&self, remote_path: &str) -> String {
        let clean = remote_path.trim_start_matches('/');
        if self.prefix.is_empty() {
            clean.to_string()
        } else if clean.is_empty() {
            self.prefix.clone()
        } else {
            format!("{}/{}", self.prefix, clean)
        }
    }

    fn contents_url(&self, repo_path: &str, include_ref: bool) -> String {
        let encoded = encode_remote_rel_path(repo_path);
        if include_ref {
            let encoded_branch = encode_remote_rel_path(&self.branch);
            format!(
                "{}/repos/{}/{}/contents/{}?ref={}",
                self.api_base_url, self.owner, self.repo, encoded, encoded_branch
            )
        } else {
            format!(
                "{}/repos/{}/{}/contents/{}",
                self.api_base_url, self.owner, self.repo, encoded
            )
        }
    }

    fn blob_url(&self, sha: &str) -> String {
        format!(
            "{}/repos/{}/{}/git/blobs/{}",
            self.api_base_url, self.owner, self.repo, sha
        )
    }

    fn cached_sha(&self, repo_path: &str) -> Option<String> {
        let guard = self.sha_cache.lock().unwrap_or_else(|p| p.into_inner());
        guard.get(repo_path).cloned()
    }

    fn store_sha(&self, repo_path: &str, sha: &str) {
        let mut guard = self.sha_cache.lock().unwrap_or_else(|p| p.into_inner());
        guard.insert(repo_path.to_string(), sha.to_string());
    }

    fn remove_sha(&self, repo_path: &str) {
        let mut guard = self.sha_cache.lock().unwrap_or_else(|p| p.into_inner());
        guard.remove(repo_path);
    }

    fn decode_github_base64(raw: &str) -> Result<Vec<u8>> {
        let stripped: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        B64.decode(stripped.as_bytes())
            .map_err(|e| SyncError::Provider(format!("GitHub Base64 解码失败: {}", e)))
    }

    async fn fetch_current_sha(&self, repo_path: &str) -> Result<Option<String>> {
        let url = self.contents_url(repo_path, true);
        let resp = self
            .client
            .get(&url)
            .bearer_auth(&self.token)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await?;

        if resp.status() == StatusCode::NOT_FOUND {
            self.remove_sha(repo_path);
            return Ok(None);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let msg = resp.text().await.unwrap_or_default();
            if status == StatusCode::CONFLICT && msg.contains("Git Repository is empty") {
                return Ok(None);
            }
            return Err(SyncError::Provider(format!(
                "GitHub GET sha {} failed ({}): {}",
                repo_path,
                status,
                msg.chars().take(180).collect::<String>()
            )));
        }

        let parsed: ContentsGetResponse = resp.json().await?;
        self.store_sha(repo_path, &parsed.sha);
        Ok(Some(parsed.sha))
    }

    async fn download_git_blob(&self, sha: &str) -> Result<Vec<u8>> {
        let resp = self
            .client
            .get(self.blob_url(sha))
            .bearer_auth(&self.token)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(SyncError::Provider(format!(
                "GitHub GET blob {} failed with {}",
                sha,
                resp.status()
            )));
        }
        let blob: GitBlobResponse = resp.json().await?;
        if blob.encoding != "base64" {
            return Err(SyncError::Provider(format!(
                "Unsupported GitHub blob encoding: {}",
                blob.encoding
            )));
        }
        Self::decode_github_base64(&blob.content)
    }

    async fn put_contents(
        &self,
        repo_path: &str,
        data: &[u8],
        sha_opt: Option<&str>,
    ) -> Result<reqwest::Response> {
        let url = self.contents_url(repo_path, false);
        let mut body = serde_json::json!({
            "message": format!("sync(markia): update {}", repo_path),
            "content": B64.encode(data),
            "branch": self.branch,
        });
        if let Some(sha) = sha_opt {
            body["sha"] = serde_json::Value::String(sha.trim_matches('"').to_string());
        }

        Ok(self
            .client
            .put(&url)
            .bearer_auth(&self.token)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .json(&body)
            .send()
            .await?)
    }
}

#[async_trait]
impl SyncProvider for GitHubApiProvider {
    async fn download_optional_blob(
        &self,
        remote_path: &str,
    ) -> Result<Option<(Vec<u8>, Option<String>)>> {
        let repo_path = self.repo_rel_path(remote_path);
        let url = self.contents_url(&repo_path, true);
        let resp = self
            .client
            .get(&url)
            .bearer_auth(&self.token)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await?;

        if resp.status() == StatusCode::NOT_FOUND {
            self.remove_sha(&repo_path);
            return Ok(None);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let msg = resp.text().await.unwrap_or_default();
            if status == StatusCode::CONFLICT && msg.contains("Git Repository is empty") {
                return Ok(None);
            }
            return Err(SyncError::Provider(format!(
                "GitHub GET {} failed ({}): {}",
                repo_path,
                status,
                msg.chars().take(180).collect::<String>()
            )));
        }

        let parsed: ContentsGetResponse = resp.json().await?;
        self.store_sha(&repo_path, &parsed.sha);

        let bytes = match parsed.content {
            Some(ref b64) if !b64.trim().is_empty() && parsed.encoding.as_deref() == Some("base64") => {
                Self::decode_github_base64(b64)?
            }
            _ if parsed.size == 0 => Vec::new(),
            _ => self.download_git_blob(&parsed.sha).await?,
        };

        Ok(Some((bytes, Some(parsed.sha))))
    }

    async fn upload_blob_if_match(
        &self,
        remote_path: &str,
        data: Vec<u8>,
        expected_etag: Option<&str>,
    ) -> Result<Option<String>> {
        let repo_path = self.repo_rel_path(remote_path);

        let sha_to_use = if let Some(exp) = expected_etag {
            Some(exp.to_string())
        } else if let Some(cached) = self.cached_sha(&repo_path) {
            Some(cached)
        } else {
            self.fetch_current_sha(&repo_path).await?
        };

        let mut resp = self
            .put_contents(&repo_path, &data, sha_to_use.as_deref())
            .await?;

        // If `expected_etag` was None and our cached SHA was stale, refresh SHA once and retry
        if expected_etag.is_none()
            && (resp.status() == StatusCode::CONFLICT
                || resp.status() == StatusCode::UNPROCESSABLE_ENTITY)
        {
            let fresh_sha = self.fetch_current_sha(&repo_path).await?;
            resp = self
                .put_contents(&repo_path, &data, fresh_sha.as_deref())
                .await?;
        }

        if resp.status() == StatusCode::CONFLICT
            || (expected_etag.is_some() && resp.status() == StatusCode::UNPROCESSABLE_ENTITY)
        {
            return Err(SyncError::PreconditionFailed);
        }

        if !resp.status().is_success() {
            let status = resp.status();
            let msg = resp.text().await.unwrap_or_default();
            return Err(SyncError::Provider(format!(
                "GitHub PUT {} failed ({}): {}",
                repo_path,
                status,
                msg.chars().take(180).collect::<String>()
            )));
        }

        let put_res: ContentsPutResponse = resp.json().await?;
        let new_sha = put_res.content.map(|c| c.sha);
        if let Some(ref s) = new_sha {
            self.store_sha(&repo_path, s);
        }
        Ok(new_sha)
    }

    async fn create_blob_if_none_match(
        &self,
        remote_path: &str,
        data: Vec<u8>,
    ) -> Result<Option<String>> {
        let repo_path = self.repo_rel_path(remote_path);
        // Omitting `sha` tells GitHub to ONLY create a new file (rejects with 422 if already present)
        let resp = self.put_contents(&repo_path, &data, None).await?;

        if resp.status() == StatusCode::UNPROCESSABLE_ENTITY || resp.status() == StatusCode::CONFLICT
        {
            return Err(SyncError::PreconditionFailed);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let msg = resp.text().await.unwrap_or_default();
            return Err(SyncError::Provider(format!(
                "GitHub CREATE {} failed ({}): {}",
                repo_path,
                status,
                msg.chars().take(180).collect::<String>()
            )));
        }

        let put_res: ContentsPutResponse = resp.json().await?;
        let new_sha = put_res.content.map(|c| c.sha);
        if let Some(ref s) = new_sha {
            self.store_sha(&repo_path, s);
        }
        Ok(new_sha)
    }

    async fn delete_blob(&self, remote_path: &str) -> Result<()> {
        let repo_path = self.repo_rel_path(remote_path);
        let sha_opt = match self.cached_sha(&repo_path) {
            Some(s) => Some(s),
            None => self.fetch_current_sha(&repo_path).await?,
        };
        let Some(sha) = sha_opt else {
            return Ok(());
        };

        let url = self.contents_url(&repo_path, false);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.token)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .json(&serde_json::json!({
                "message": format!("sync(markia): remove {}", repo_path),
                "sha": sha,
                "branch": self.branch,
            }))
            .send()
            .await?;

        self.remove_sha(&repo_path);
        if resp.status() == StatusCode::NOT_FOUND || resp.status().is_success() {
            Ok(())
        } else {
            let status = resp.status();
            let msg = resp.text().await.unwrap_or_default();
            Err(SyncError::Provider(format!(
                "GitHub DELETE {} failed ({}): {}",
                repo_path,
                status,
                msg.chars().take(180).collect::<String>()
            )))
        }
    }
}

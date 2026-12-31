use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::{Client, Method, StatusCode};

use crate::{Result, SyncError, SyncManifest};

/// RFC 3986 unreserved characters (`ALPHA / DIGIT / "-" / "." / "_" / "~"`) kept unencoded
/// within each individual POSIX path segment; spaces, CJK, parentheses, `#`, `?`, `%` are encoded.
const PATH_SEGMENT_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub fn encode_remote_rel_path(rel_path: &str) -> String {
    rel_path
        .trim_start_matches('/')
        .split('/')
        .filter(|seg| !seg.is_empty())
        .map(|seg| utf8_percent_encode(seg, PATH_SEGMENT_ENCODE_SET).to_string())
        .collect::<Vec<_>>()
        .join("/")
}

#[derive(Debug, Clone)]
pub struct RemoteManifest {
    pub manifest: SyncManifest,
    pub etag: Option<String>,
}

/// Unified BYOS storage adapter trait (WebDAV / GitHub API / S3 / Google Drive).
/// Covers both plaintext and E2EE blob operations without leaking concrete provider types.
#[async_trait]
pub trait SyncProvider: Send + Sync {
    async fn download_optional_blob(
        &self,
        remote_path: &str,
    ) -> Result<Option<(Vec<u8>, Option<String>)>>;

    async fn upload_blob_if_match(
        &self,
        remote_path: &str,
        data: Vec<u8>,
        expected_etag: Option<&str>,
    ) -> Result<Option<String>>;

    /// Create a remote blob ONLY if it does not yet exist (`If-None-Match: "*"`).
    /// Prevents two devices initializing a brand-new remote vault concurrently from
    /// silently clobbering each other's initial `manifest`.
    async fn create_blob_if_none_match(
        &self,
        remote_path: &str,
        data: Vec<u8>,
    ) -> Result<Option<String>> {
        if self.download_optional_blob(remote_path).await?.is_some() {
            return Err(SyncError::PreconditionFailed);
        }
        self.upload_blob_if_match(remote_path, data, None).await
    }

    async fn delete_blob(&self, remote_path: &str) -> Result<()>;

    async fn download_blob(&self, remote_path: &str) -> Result<Vec<u8>> {
        match self.download_optional_blob(remote_path).await? {
            Some((bytes, _)) => Ok(bytes),
            None => Err(SyncError::Provider(format!(
                "remote blob not found: {}",
                remote_path
            ))),
        }
    }

    async fn upload_blob(&self, remote_path: &str, data: Vec<u8>) -> Result<Option<String>> {
        self.upload_blob_if_match(remote_path, data, None).await
    }

    async fn get_manifest(&self) -> Result<Option<RemoteManifest>> {
        let Some((bytes, etag)) = self
            .download_optional_blob(".markia/manifest.json")
            .await?
        else {
            return Ok(None);
        };
        let manifest: SyncManifest =
            serde_json::from_slice(&bytes).map_err(|e| SyncError::Provider(e.to_string()))?;
        Ok(Some(RemoteManifest { manifest, etag }))
    }

    async fn put_manifest(
        &self,
        manifest: &SyncManifest,
        expected_etag: Option<&str>,
    ) -> Result<Option<String>> {
        let body = serde_json::to_vec(manifest).map_err(|e| SyncError::Provider(e.to_string()))?;
        self.upload_blob_if_match(".markia/manifest.json", body, expected_etag)
            .await
    }

    async fn create_manifest_if_none_match(
        &self,
        manifest: &SyncManifest,
    ) -> Result<Option<String>> {
        let body = serde_json::to_vec(manifest).map_err(|e| SyncError::Provider(e.to_string()))?;
        self.create_blob_if_none_match(".markia/manifest.json", body)
            .await
    }
}

/// Lightweight WebDAV adapter built directly on `reqwest` (`rustls-tls`),
/// compatible with Jianguoyun (坚果云), Nextcloud, NAS, and AList/OpenList.
///
/// Includes:
/// - Segment-level RFC 3986 Percent-Encoding (safe for CJK, spaces, conflict parentheses)
/// - Session-level `MKCOL` directory existence cache (prevents WebDAV 429 QPS throttling)
/// - `If-Match` & `If-None-Match: "*"` optimistic concurrency headers
/// - Explicit connect & request timeouts for mobile/weak-network resilience
pub struct WebDavProvider {
    client: Client,
    base_url: String,
    username: String,
    password: String,
    ensured_dirs: Mutex<HashSet<String>>,
}

impl WebDavProvider {
    pub fn new(base_url: &str, username: String, password: String) -> Result<Self> {
        let client = Client::builder()
            .user_agent("Markia/0.2")
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            username,
            password,
            ensured_dirs: Mutex::new(HashSet::new()),
        })
    }

    fn url_for(&self, rel_path: &str) -> String {
        let encoded = encode_remote_rel_path(rel_path);
        if encoded.is_empty() {
            self.base_url.clone()
        } else {
            format!("{}/{}", self.base_url, encoded)
        }
    }

    async fn ensure_parent_dirs(&self, rel_path: &str) -> Result<()> {
        let parts: Vec<&str> = rel_path
            .trim_start_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        if parts.len() <= 1 {
            return Ok(());
        }

        let mut current = String::new();
        for dir in &parts[..parts.len() - 1] {
            if !current.is_empty() {
                current.push('/');
            }
            current.push_str(dir);

            {
                let guard = self.ensured_dirs.lock().unwrap_or_else(|p| p.into_inner());
                if guard.contains(&current) {
                    continue;
                }
            }

            let url = self.url_for(&current);
            let method =
                Method::from_bytes(b"MKCOL").map_err(|e| SyncError::Provider(e.to_string()))?;
            let resp = self
                .client
                .request(method, &url)
                .basic_auth(&self.username, Some(&self.password))
                .send()
                .await?;

            let status = resp.status();
            if !status.is_success() && status != StatusCode::METHOD_NOT_ALLOWED {
                return Err(SyncError::Provider(format!(
                    "MKCOL {} failed with {}",
                    current, status
                )));
            }

            let mut guard = self.ensured_dirs.lock().unwrap_or_else(|p| p.into_inner());
            guard.insert(current.clone());
        }
        Ok(())
    }
}

#[async_trait]
impl SyncProvider for WebDavProvider {
    async fn download_optional_blob(
        &self,
        remote_path: &str,
    ) -> Result<Option<(Vec<u8>, Option<String>)>> {
        let url = self.url_for(remote_path);
        let resp = self
            .client
            .get(&url)
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .await?;

        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(SyncError::Provider(format!(
                "GET {} failed with {}",
                remote_path,
                resp.status()
            )));
        }
        let etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        Ok(Some((resp.bytes().await?.to_vec(), etag)))
    }

    async fn upload_blob_if_match(
        &self,
        remote_path: &str,
        data: Vec<u8>,
        expected_etag: Option<&str>,
    ) -> Result<Option<String>> {
        self.ensure_parent_dirs(remote_path).await?;
        let url = self.url_for(remote_path);
        let mut req = self
            .client
            .put(&url)
            .basic_auth(&self.username, Some(&self.password))
            .body(data);

        if remote_path.ends_with(".json") {
            req = req.header(reqwest::header::CONTENT_TYPE, "application/json");
        }
        if let Some(etag) = expected_etag {
            req = req.header(reqwest::header::IF_MATCH, etag);
        }

        let resp = req.send().await?;
        if resp.status() == StatusCode::PRECONDITION_FAILED {
            return Err(SyncError::PreconditionFailed);
        }
        if !resp.status().is_success() {
            return Err(SyncError::Provider(format!(
                "PUT {} failed with {}",
                remote_path,
                resp.status()
            )));
        }
        let new_etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        Ok(new_etag)
    }

    async fn create_blob_if_none_match(
        &self,
        remote_path: &str,
        data: Vec<u8>,
    ) -> Result<Option<String>> {
        self.ensure_parent_dirs(remote_path).await?;
        let url = self.url_for(remote_path);
        let mut req = self
            .client
            .put(&url)
            .basic_auth(&self.username, Some(&self.password))
            .header(reqwest::header::IF_NONE_MATCH, "*")
            .body(data);

        if remote_path.ends_with(".json") {
            req = req.header(reqwest::header::CONTENT_TYPE, "application/json");
        }

        let resp = req.send().await?;
        if resp.status() == StatusCode::PRECONDITION_FAILED {
            return Err(SyncError::PreconditionFailed);
        }
        if !resp.status().is_success() {
            return Err(SyncError::Provider(format!(
                "PUT (If-None-Match) {} failed with {}",
                remote_path,
                resp.status()
            )));
        }
        let new_etag = resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        Ok(new_etag)
    }

    async fn delete_blob(&self, remote_path: &str) -> Result<()> {
        let url = self.url_for(remote_path);
        let resp = self
            .client
            .delete(&url)
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .await?;

        if resp.status() == StatusCode::NOT_FOUND || resp.status().is_success() {
            Ok(())
        } else {
            Err(SyncError::Provider(format!(
                "DELETE {} failed with {}",
                remote_path,
                resp.status()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encodes_cjk_spaces_and_conflict_filenames() {
        let encoded =
            encode_remote_rel_path("notes/同步架构 (conflict-MacBook-Pro-20261228).md");
        assert!(encoded.starts_with("notes/"));
        assert!(!encoded.contains(' '));
        assert!(!encoded.contains('('));
        assert!(!encoded.contains('同'));
        assert!(encoded.ends_with(".md"));
    }
}

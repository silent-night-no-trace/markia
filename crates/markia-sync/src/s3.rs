//! Pure-Rust S3-compatible BYOS Sync Adapter (`AWS4-HMAC-SHA256` SigV4).
//!
//! Compatible with Cloudflare R2, AWS S3, Aliyun OSS, Tencent COS, and MinIO.
//! Zero `aws-sdk-s3` bloat: built directly on `reqwest` (`rustls-tls`) + `sha2::Sha256`.

use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use reqwest::{Client, Method, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Result, SyncError, SyncProvider};

/// AWS SigV4 URI encode set: leave ONLY unreserved `A-Z a-z 0-9 - . _ ~` unencoded.
const SIGV4_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'!')
    .add(b'"')
    .add(b'#')
    .add(b'$')
    .add(b'%')
    .add(b'&')
    .add(b'\'')
    .add(b'(')
    .add(b')')
    .add(b'*')
    .add(b'+')
    .add(b',')
    .add(b'/')
    .add(b':')
    .add(b';')
    .add(b'<')
    .add(b'=')
    .add(b'>')
    .add(b'?')
    .add(b'@')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

fn sigv4_encode(input: &str) -> String {
    utf8_percent_encode(input, SIGV4_ENCODE_SET).to_string()
}

fn sigv4_encode_path(path: &str) -> String {
    if path.is_empty() || path == "/" {
        return "/".to_string();
    }
    let trimmed = path.trim_start_matches('/');
    let encoded = trimmed
        .split('/')
        .map(sigv4_encode)
        .collect::<Vec<_>>()
        .join("/");
    format!("/{}", encoded)
}

/// Pure-Rust RFC 2104 HMAC-SHA256 built directly on `sha2::Sha256` (64-byte block size).
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut block_key = [0u8; 64];
    if key.len() > 64 {
        let hashed = Sha256::digest(key);
        block_key[..32].copy_from_slice(&hashed);
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block_key[i];
        opad[i] ^= block_key[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let out = outer.finalize();

    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    arr
}

fn sha256_lower_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn derive_sigv4_signing_key(secret_key: &str, date_yyyymmdd: &str, region: &str, service: &str) -> [u8; 32] {
    let k_secret = format!("AWS4{}", secret_key);
    let k_date = hmac_sha256(k_secret.as_bytes(), date_yyyymmdd.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    hmac_sha256(&k_service, b"aws4_request")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct S3SyncConfig {
    /// E.g. `https://<accountid>.r2.cloudflarestorage.com`, `https://s3.us-east-1.amazonaws.com`,
    /// `https://oss-cn-hangzhou.aliyuncs.com`, or `http://127.0.0.1:9000` (MinIO)
    pub endpoint: String,
    /// E.g. `auto` (Cloudflare R2), `us-east-1`, `cn-hangzhou`
    pub region: String,
    pub bucket: String,
    /// Optional key prefix inside the bucket (e.g. `markia`)
    #[serde(default)]
    pub prefix: String,
    pub access_key_id: String,
    #[serde(default)]
    pub secret_access_key: String,
    /// Path-style (`endpoint/bucket/key`) vs virtual-hosted (`bucket.endpoint/key`).
    /// Defaults to `true` for maximum compatibility across R2, MinIO, and custom endpoints.
    #[serde(default = "default_true")]
    pub force_path_style: bool,
}

fn default_true() -> bool {
    true
}

impl Default for S3SyncConfig {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            region: "auto".to_string(),
            bucket: String::new(),
            prefix: String::new(),
            access_key_id: String::new(),
            secret_access_key: String::new(),
            force_path_style: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SignedS3Headers {
    pub url: String,
    pub host: String,
    pub amz_date: String,
    pub payload_hash: String,
    pub authorization: String,
}

pub struct S3Provider {
    client: Client,
    scheme: String,
    authority: String,
    base_path: String,
    region: String,
    bucket: String,
    prefix: String,
    access_key_id: String,
    secret_access_key: String,
    force_path_style: bool,
}

impl S3Provider {
    pub fn new(cfg: S3SyncConfig) -> Result<Self> {
        let raw_ep = cfg.endpoint.trim().trim_end_matches('/');
        if raw_ep.is_empty() {
            return Err(SyncError::Provider("S3 Endpoint 不能为空".to_string()));
        }
        let bucket = cfg.bucket.trim().trim_matches('/').to_string();
        if bucket.is_empty() {
            return Err(SyncError::Provider("S3 Bucket 名称不能为空".to_string()));
        }
        if cfg.access_key_id.trim().is_empty() || cfg.secret_access_key.trim().is_empty() {
            return Err(SyncError::Provider(
                "S3 Access Key ID 与 Secret Access Key 不能为空".to_string(),
            ));
        }

        let (scheme, rest) = if let Some(r) = raw_ep.strip_prefix("https://") {
            ("https".to_string(), r)
        } else if let Some(r) = raw_ep.strip_prefix("http://") {
            ("http".to_string(), r)
        } else {
            ("https".to_string(), raw_ep)
        };

        let (authority, base_path) = match rest.split_once('/') {
            Some((h, p)) => (h.to_string(), p.trim_matches('/').to_string()),
            None => (rest.to_string(), String::new()),
        };

        let region = if cfg.region.trim().is_empty() {
            "auto".to_string()
        } else {
            cfg.region.trim().to_string()
        };

        let client = Client::builder()
            .user_agent("Markia/0.2")
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(90))
            .build()?;

        Ok(Self {
            client,
            scheme,
            authority,
            base_path,
            region,
            bucket,
            prefix: cfg.prefix.trim().trim_matches('/').to_string(),
            access_key_id: cfg.access_key_id.trim().to_string(),
            secret_access_key: cfg.secret_access_key.trim().to_string(),
            force_path_style: cfg.force_path_style,
        })
    }

    fn object_key(&self, remote_path: &str) -> String {
        let clean = remote_path.trim_start_matches('/');
        if self.prefix.is_empty() {
            clean.to_string()
        } else if clean.is_empty() {
            self.prefix.clone()
        } else {
            format!("{}/{}", self.prefix, clean)
        }
    }

    pub fn sign_request(
        &self,
        method: &Method,
        remote_path: &str,
        payload: &[u8],
        now: DateTime<Utc>,
        extra_headers: &[(&str, &str)],
    ) -> SignedS3Headers {
        let key = self.object_key(remote_path);
        let (host, raw_uri_path) = if self.force_path_style {
            let mut segments = Vec::new();
            if !self.base_path.is_empty() {
                segments.push(self.base_path.as_str());
            }
            segments.push(self.bucket.as_str());
            if !key.is_empty() {
                segments.push(key.as_str());
            }
            (self.authority.clone(), format!("/{}", segments.join("/")))
        } else {
            let mut segments = Vec::new();
            if !self.base_path.is_empty() {
                segments.push(self.base_path.as_str());
            }
            if !key.is_empty() {
                segments.push(key.as_str());
            }
            (
                format!("{}.{}", self.bucket, self.authority),
                format!("/{}", segments.join("/")),
            )
        };

        let canonical_uri = sigv4_encode_path(&raw_uri_path);
        let url = format!("{}://{}{}", self.scheme, host, canonical_uri);

        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let payload_hash = sha256_lower_hex(payload);

        let mut headers: Vec<(String, String)> = vec![
            ("host".to_string(), host.clone()),
            ("x-amz-content-sha256".to_string(), payload_hash.clone()),
            ("x-amz-date".to_string(), amz_date.clone()),
        ];
        for (k, v) in extra_headers {
            headers.push((k.to_ascii_lowercase(), v.trim().to_string()));
        }
        headers.sort_by(|a, b| a.0.cmp(&b.0));

        let canonical_headers = headers
            .iter()
            .map(|(k, v)| format!("{}:{}\n", k, v))
            .collect::<String>();
        let signed_headers = headers
            .iter()
            .map(|(k, _)| k.as_str())
            .collect::<Vec<_>>()
            .join(";");

        let canonical_request = format!(
            "{}\n{}\n\n{}\n{}\n{}",
            method.as_str(),
            canonical_uri,
            canonical_headers,
            signed_headers,
            payload_hash
        );

        let credential_scope = format!("{}/{}/s3/aws4_request", date_stamp, self.region);
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{}\n{}\n{}",
            amz_date,
            credential_scope,
            sha256_lower_hex(canonical_request.as_bytes())
        );

        let signing_key =
            derive_sigv4_signing_key(&self.secret_access_key, &date_stamp, &self.region, "s3");
        let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));

        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
            self.access_key_id, credential_scope, signed_headers, signature
        );

        SignedS3Headers {
            url,
            host,
            amz_date,
            payload_hash,
            authorization,
        }
    }

    async fn head_etag(&self, remote_path: &str) -> Result<Option<String>> {
        let signed = self.sign_request(&Method::HEAD, remote_path, b"", Utc::now(), &[]);
        let resp = self
            .client
            .head(&signed.url)
            .header("x-amz-date", signed.amz_date)
            .header("x-amz-content-sha256", signed.payload_hash)
            .header(reqwest::header::AUTHORIZATION, signed.authorization)
            .send()
            .await?;

        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            return Err(SyncError::Provider(format!(
                "S3 HEAD {} failed with {}",
                remote_path,
                resp.status()
            )));
        }
        Ok(resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string()))
    }

    async fn send_put(
        &self,
        remote_path: &str,
        data: &[u8],
        conditional: Option<(&str, &str)>,
    ) -> Result<reqwest::Response> {
        let content_type = if remote_path.ends_with(".json") {
            "application/json"
        } else {
            "application/octet-stream"
        };
        let mut extras = vec![("content-type", content_type)];
        if let Some((hk, hv)) = conditional {
            extras.push((hk, hv));
        }

        let signed = self.sign_request(&Method::PUT, remote_path, data, Utc::now(), &extras);
        let mut req = self
            .client
            .put(&signed.url)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .header("x-amz-date", signed.amz_date)
            .header("x-amz-content-sha256", signed.payload_hash)
            .header(reqwest::header::AUTHORIZATION, signed.authorization)
            .body(data.to_vec());

        if let Some((hk, hv)) = conditional {
            req = req.header(hk, hv);
        }

        Ok(req.send().await?)
    }
}

#[async_trait]
impl SyncProvider for S3Provider {
    async fn download_optional_blob(
        &self,
        remote_path: &str,
    ) -> Result<Option<(Vec<u8>, Option<String>)>> {
        let signed = self.sign_request(&Method::GET, remote_path, b"", Utc::now(), &[]);
        let resp = self
            .client
            .get(&signed.url)
            .header("x-amz-date", signed.amz_date)
            .header("x-amz-content-sha256", signed.payload_hash)
            .header(reqwest::header::AUTHORIZATION, signed.authorization)
            .send()
            .await?;

        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            return Err(SyncError::Provider(format!(
                "S3 GET {} failed with {}: {}",
                remote_path,
                status,
                detail.chars().take(180).collect::<String>()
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
        let cond = expected_etag.map(|etag| ("if-match", etag));
        let mut resp = self.send_put(remote_path, &data, cond).await?;

        // Fallback for older S3-compatible stores that return 501 NotImplemented on conditional PUT
        if expected_etag.is_some() && resp.status() == StatusCode::NOT_IMPLEMENTED {
            let current = self.head_etag(remote_path).await?;
            if current.as_deref() != expected_etag {
                return Err(SyncError::PreconditionFailed);
            }
            resp = self.send_put(remote_path, &data, None).await?;
        }

        if resp.status() == StatusCode::PRECONDITION_FAILED || resp.status() == StatusCode::CONFLICT
        {
            return Err(SyncError::PreconditionFailed);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            return Err(SyncError::Provider(format!(
                "S3 PUT {} failed with {}: {}",
                remote_path,
                status,
                detail.chars().take(180).collect::<String>()
            )));
        }
        Ok(resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string()))
    }

    async fn create_blob_if_none_match(
        &self,
        remote_path: &str,
        data: Vec<u8>,
    ) -> Result<Option<String>> {
        let mut resp = self
            .send_put(remote_path, &data, Some(("if-none-match", "*")))
            .await?;

        if resp.status() == StatusCode::NOT_IMPLEMENTED {
            if self.head_etag(remote_path).await?.is_some() {
                return Err(SyncError::PreconditionFailed);
            }
            resp = self.send_put(remote_path, &data, None).await?;
        }

        if resp.status() == StatusCode::PRECONDITION_FAILED || resp.status() == StatusCode::CONFLICT
        {
            return Err(SyncError::PreconditionFailed);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let detail = resp.text().await.unwrap_or_default();
            return Err(SyncError::Provider(format!(
                "S3 PUT (If-None-Match) {} failed with {}: {}",
                remote_path,
                status,
                detail.chars().take(180).collect::<String>()
            )));
        }
        Ok(resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string()))
    }

    async fn delete_blob(&self, remote_path: &str) -> Result<()> {
        let signed = self.sign_request(&Method::DELETE, remote_path, b"", Utc::now(), &[]);
        let resp = self
            .client
            .delete(&signed.url)
            .header("x-amz-date", signed.amz_date)
            .header("x-amz-content-sha256", signed.payload_hash)
            .header(reqwest::header::AUTHORIZATION, signed.authorization)
            .send()
            .await?;

        if resp.status() == StatusCode::NOT_FOUND || resp.status().is_success() {
            Ok(())
        } else {
            Err(SyncError::Provider(format!(
                "S3 DELETE {} failed with {}",
                remote_path,
                resp.status()
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn rfc4231_hmac_sha256_test_vector() {
        // RFC 4231 Test Case 2: Key = "Jefe", Data = "what do ya want for nothing?"
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex::encode(mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn aws_sigv4_signs_canonical_path_and_cjk_keys_deterministically() {
        let provider = S3Provider::new(S3SyncConfig {
            endpoint: "https://demo.r2.cloudflarestorage.com".to_string(),
            region: "auto".to_string(),
            bucket: "markia-vault".to_string(),
            prefix: "notes-prod".to_string(),
            access_key_id: "AKIAIOSFODNN7EXAMPLE".to_string(),
            secret_access_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
            force_path_style: true,
        })
        .unwrap();

        let ts = Utc.with_ymd_and_hms(2026, 12, 30, 12, 0, 0).unwrap();
        let signed = provider.sign_request(
            &Method::PUT,
            "notes/架构设计 (v2).md",
            b"# Architecture",
            ts,
            &[("if-none-match", "*")],
        );

        assert!(signed
            .url
            .starts_with("https://demo.r2.cloudflarestorage.com/markia-vault/notes-prod/notes/"));
        assert!(!signed.url.contains(' '));
        assert!(!signed.url.contains('('));
        assert!(signed
            .authorization
            .contains("Credential=AKIAIOSFODNN7EXAMPLE/20261230/auto/s3/aws4_request"));
        assert!(signed
            .authorization
            .contains("SignedHeaders=host;if-none-match;x-amz-content-sha256;x-amz-date"));
    }
}

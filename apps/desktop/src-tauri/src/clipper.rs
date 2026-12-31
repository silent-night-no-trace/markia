//! Localhost-only (`127.0.0.1`) Token-Authenticated Browser Web Clipper HTTP Bridge.
//!
//! Security boundary:
//! - Binds strictly to loopback `127.0.0.1:<port>` (never `0.0.0.0`).
//! - Disabled by default until enabled in Settings (`WebClipperSettings.enabled`).
//! - Requires constant-time verified `mkclip_...` (or legacy `onclip_...`) token via `Authorization: Bearer`,
//!   `X-Markia-Token` (or legacy `X-OpenNote-Token`), or JSON body `"token"`.
//! - Caps request payload at 2 MiB and writes pure `.md` notes inside the active Vault.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use chrono::Local;
use markia_core::upsert_frontmatter_tags;
use markia_sync::WebClipperSettings;
use regex::Regex;
use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;

const MAX_CLIP_HTTP_BYTES: usize = 2 * 1024 * 1024;

struct RunningBridge {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

#[derive(Default)]
pub struct ClipperBridgeManager {
    running: Mutex<Option<RunningBridge>>,
}

#[derive(Debug, Deserialize)]
struct ClipPayload {
    #[serde(default)]
    token: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    markdown: String,
    #[serde(default)]
    html: String,
    #[serde(default)]
    selection: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    folder: String,
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

impl ClipperBridgeManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stop(&self) {
        let mut guard = self.running.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(mut bridge) = guard.take() {
            bridge.stop.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], bridge.port)));
            if let Some(h) = bridge.handle.take() {
                let _ = h.join();
            }
        }
    }

    pub fn apply_settings(&self, app: AppHandle, settings: &WebClipperSettings) -> Result<(), String> {
        if !settings.enabled {
            self.stop();
            return Ok(());
        }

        let port = if settings.port == 0 { 27123 } else { settings.port };
        {
            let guard = self.running.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(ref existing) = *guard {
                if existing.port == port && !existing.stop.load(Ordering::SeqCst) {
                    return Ok(());
                }
            }
        }

        self.stop();

        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let listener = TcpListener::bind(addr)
            .map_err(|e| format!("无法监听本地剪藏端口 127.0.0.1:{}: {}", port, e))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| e.to_string())?;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, peer)) => {
                        if !peer.ip().is_loopback() {
                            continue;
                        }
                        let _ = handle_clipper_connection(&app, stream);
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(90));
                    }
                    Err(_) => {
                        thread::sleep(Duration::from_millis(150));
                    }
                }
            }
        });

        let mut guard = self.running.lock().unwrap_or_else(|p| p.into_inner());
        *guard = Some(RunningBridge {
            port,
            stop,
            handle: Some(handle),
        });
        Ok(())
    }
}

fn write_json_response(mut stream: TcpStream, status: &str, json_body: &str) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type, Authorization, X-Markia-Token, X-OpenNote-Token\r\n\
         Access-Control-Allow-Private-Network: true\r\n\
         Connection: close\r\n\r\n\
         {}",
        status,
        json_body.len(),
        json_body
    );
    stream.write_all(resp.as_bytes())?;
    stream.flush()
}

fn handle_clipper_connection(app: &AppHandle, mut stream: TcpStream) -> std::io::Result<()> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut buf = Vec::with_capacity(8192);
    let mut chunk = [0u8; 4096];
    let mut header_end_opt: Option<usize> = None;
    let mut expected_body_len = 0usize;

    loop {
        let n = match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(e) => return Err(e),
        };
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_CLIP_HTTP_BYTES {
            return write_json_response(
                stream,
                "413 Payload Too Large",
                r#"{"ok":false,"error":"payload exceeds 2MB limit"}"#,
            );
        }

        if header_end_opt.is_none() {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let hdr_end = pos + 4;
                header_end_opt = Some(hdr_end);
                let hdr_text = String::from_utf8_lossy(&buf[..pos]);
                for line in hdr_text.lines().skip(1) {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            expected_body_len = v.trim().parse::<usize>().unwrap_or(0);
                        }
                    }
                }
                if expected_body_len > MAX_CLIP_HTTP_BYTES {
                    return write_json_response(
                        stream,
                        "413 Payload Too Large",
                        r#"{"ok":false,"error":"content-length exceeds 2MB"}"#,
                    );
                }
            }
        }

        if let Some(hdr_end) = header_end_opt {
            if buf.len() >= hdr_end + expected_body_len {
                break;
            }
        }
    }

    let Some(hdr_end) = header_end_opt else {
        return Ok(());
    };

    let header_str = String::from_utf8_lossy(&buf[..hdr_end - 4]).to_string();
    let mut lines = header_str.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("").split('?').next().unwrap_or("");

    if method.eq_ignore_ascii_case("OPTIONS") {
        let resp = "HTTP/1.1 204 No Content\r\n\
                    Access-Control-Allow-Origin: *\r\n\
                    Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
                    Access-Control-Allow-Headers: Content-Type, Authorization, X-Markia-Token, X-OpenNote-Token\r\n\
                    Access-Control-Allow-Private-Network: true\r\n\
                    Content-Length: 0\r\n\
                    Connection: close\r\n\r\n";
        stream.write_all(resp.as_bytes())?;
        return stream.flush();
    }

    if method.eq_ignore_ascii_case("GET") && path == "/api/v1/ping" {
        return write_json_response(
            stream,
            "200 OK",
            r#"{"ok":true,"app":"Markia","version":"0.2.0"}"#,
        );
    }

    if !(method.eq_ignore_ascii_case("POST") && path == "/api/v1/clip") {
        return write_json_response(
            stream,
            "404 Not Found",
            r#"{"ok":false,"error":"not found"}"#,
        );
    }

    let mut header_token = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("x-markia-token")
                || key.eq_ignore_ascii_case("x-opennote-token")
            {
                header_token = val.to_string();
            } else if key.eq_ignore_ascii_case("authorization") {
                if let Some(b) = val.strip_prefix("Bearer ").or_else(|| val.strip_prefix("bearer "))
                {
                    header_token = b.trim().to_string();
                }
            }
        }
    }

    let body_slice = &buf[hdr_end..buf.len().min(hdr_end + expected_body_len)];
    let payload: ClipPayload = match serde_json::from_slice(body_slice) {
        Ok(p) => p,
        Err(e) => {
            let msg = serde_json::json!({ "ok": false, "error": format!("invalid json: {}", e) })
                .to_string();
            return write_json_response(stream, "400 Bad Request", &msg);
        }
    };

    let state = app.state::<AppState>();
    let (vault_root, vault) = {
        let guard = state.active.lock().unwrap_or_else(|p| p.into_inner());
        match guard.as_ref() {
            Some(a) => (a.root.clone(), Arc::clone(&a.vault)),
            None => {
                return write_json_response(
                    stream,
                    "503 Service Unavailable",
                    r#"{"ok":false,"error":"no active vault"}"#,
                );
            }
        }
    };

    let clipper_cfg = state.config_store.get_clipper_settings(&vault_root);
    if !clipper_cfg.enabled {
        return write_json_response(
            stream,
            "403 Forbidden",
            r#"{"ok":false,"error":"web clipper disabled"}"#,
        );
    }

    let candidate_token = if !header_token.is_empty() {
        header_token.as_str()
    } else {
        payload.token.trim()
    };

    if !constant_time_eq(candidate_token.as_bytes(), clipper_cfg.auth_token.as_bytes()) {
        return write_json_response(
            stream,
            "401 Unauthorized",
            r#"{"ok":false,"error":"invalid clipper token"}"#,
        );
    }

    match save_web_clip(&vault, &clipper_cfg, payload) {
        Ok(saved_path) => {
            let _ = app.emit("vault-changed", vec![saved_path.clone()]);
            let _ = app.emit("web-clip-received", saved_path.clone());
            let ok_body = serde_json::json!({
                "ok": true,
                "path": saved_path
            })
            .to_string();
            write_json_response(stream, "200 OK", &ok_body)
        }
        Err(err) => {
            let err_body = serde_json::json!({
                "ok": false,
                "error": err
            })
            .to_string();
            write_json_response(stream, "400 Bad Request", &err_body)
        }
    }
}

fn sanitize_note_slug(raw_title: &str) -> String {
    let cleaned: String = raw_title
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t')
            {
                '-'
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    let trimmed = cleaned.trim_matches(|c| c == '-' || c == '.' || c == ' ');
    if trimmed.is_empty() {
        format!("网页剪藏-{}", Local::now().format("%Y%m%d-%H%M%S"))
    } else {
        trimmed.chars().take(68).collect()
    }
}

fn decode_basic_html_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Lightweight server-side HTML-to-Markdown fallback when a bookmarklet or extension sends raw HTML.
pub fn html_fragment_to_markdown(html: &str) -> String {
    let mut s = html.replace("\r\n", "\n");
    for &(pat, rep) in &[
        (r"(?is)<script\b[^>]*>.*?</script>", ""),
        (r"(?is)<style\b[^>]*>.*?</style>", ""),
        (r"(?is)<h1\b[^>]*>(.*?)</h1>", "\n\n# $1\n\n"),
        (r"(?is)<h2\b[^>]*>(.*?)</h2>", "\n\n## $1\n\n"),
        (r"(?is)<h3\b[^>]*>(.*?)</h3>", "\n\n### $1\n\n"),
        (r"(?is)<h4\b[^>]*>(.*?)</h4>", "\n\n#### $1\n\n"),
        (r"(?is)<pre\b[^>]*>\s*<code\b[^>]*>(.*?)</code>\s*</pre>", "\n\n```\n$1\n```\n\n"),
        (r"(?is)<code\b[^>]*>(.*?)</code>", "`$1`"),
        (r"(?is)<(?:strong|b)\b[^>]*>(.*?)</(?:strong|b)>", "**$1**"),
        (r"(?is)<(?:em|i)\b[^>]*>(.*?)</(?:em|i)>", "*$1*"),
        (r#"(?is)<a\b[^>]*href=["']([^"']+)["'][^>]*>(.*?)</a>"#, "[$2]($1)"),
        (r#"(?is)<img\b[^>]*src=["']([^"']+)["'][^>]*alt=["']([^"']*)["'][^>]*/?>"#, "![$2]($1)"),
        (r#"(?is)<img\b[^>]*src=["']([^"']+)["'][^>]*/?>"#, "![]($1)"),
        (r"(?is)<li\b[^>]*>(.*?)</li>", "\n- $1"),
        (r"(?is)<blockquote\b[^>]*>(.*?)</blockquote>", "\n\n> $1\n\n"),
        (r"(?is)<br\s*/?>", "\n"),
        (r"(?is)</p\s*>", "\n\n"),
        (r"(?is)</div\s*>", "\n"),
        (r"(?is)<[^>]+>", ""),
    ] {
        if let Ok(re) = Regex::new(pat) {
            s = re.replace_all(&s, rep).into_owned();
        }
    }
    let decoded = decode_basic_html_entities(&s);
    let mut collapsed = String::with_capacity(decoded.len());
    let mut blank_run = 0usize;
    for line in decoded.lines() {
        let rtrimmed = line.trim_end();
        if rtrimmed.trim().is_empty() {
            blank_run += 1;
            if blank_run <= 1 {
                collapsed.push('\n');
            }
        } else {
            blank_run = 0;
            collapsed.push_str(rtrimmed);
            collapsed.push('\n');
        }
    }
    collapsed.trim().to_string()
}

fn save_web_clip(
    vault: &markia_core::Vault,
    cfg: &WebClipperSettings,
    payload: ClipPayload,
) -> Result<String, String> {
    let now = Local::now();
    let title = if payload.title.trim().is_empty() {
        format!("网页剪藏 {}", now.format("%Y-%m-%d %H:%M"))
    } else {
        payload.title.trim().to_string()
    };

    let body = if !payload.markdown.trim().is_empty() {
        payload.markdown.trim().to_string()
    } else if !payload.html.trim().is_empty() {
        html_fragment_to_markdown(&payload.html)
    } else if !payload.selection.trim().is_empty() {
        payload.selection.trim().to_string()
    } else {
        String::new()
    };

    if body.is_empty() && payload.url.trim().is_empty() {
        return Err("剪藏正文与网址均为空".to_string());
    }

    let base_folder = if !payload.folder.trim().is_empty() {
        payload.folder.trim().trim_matches('/').to_string()
    } else if !cfg.target_folder.trim().is_empty() {
        cfg.target_folder.trim().trim_matches('/').to_string()
    } else {
        "clips".to_string()
    };
    let month_dir = format!("{}/{}", base_folder, now.format("%Y-%m"));
    let slug = sanitize_note_slug(&title);

    let mut rel_path = format!("{}/{}.md", month_dir, slug);
    let mut seq = 1usize;
    while vault
        .storage()
        .stat_file(&rel_path)
        .ok()
        .flatten()
        .is_some()
    {
        seq += 1;
        rel_path = format!("{}/{} ({}).md", month_dir, slug, seq);
    }

    let url_clean = payload.url.trim();
    let mut doc = format!(
        "---\ntitle: \"{}\"\nclipped_at: \"{}\"\n{}---\n\n# {}\n\n",
        title.replace('\\', "\\\\").replace('"', "\\\""),
        now.to_rfc3339(),
        if url_clean.is_empty() {
            String::new()
        } else {
            format!("source_url: \"{}\"\n", url_clean.replace('"', "%22"))
        },
        title
    );

    if !url_clean.is_empty() {
        doc.push_str(&format!("> 原文链接：[{}]({})\n\n", url_clean, url_clean));
    }
    if !body.is_empty() {
        doc.push_str(&body);
        doc.push('\n');
    }

    let mut tags = vec!["web-clip".to_string()];
    for t in payload.tags {
        let clean = t.trim().trim_start_matches('#').trim().to_string();
        if !clean.is_empty() && !tags.iter().any(|x| x.eq_ignore_ascii_case(&clean)) {
            tags.push(clean);
        }
    }
    doc = upsert_frontmatter_tags(&doc, &tags);

    let summary = vault.write_note(&rel_path, &doc).map_err(|e| e.to_string())?;
    Ok(summary.path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_clipped_html_fragment_to_clean_markdown() {
        let html = r#"<h2>Spring Security 架构</h2><p>详见 <a href="https://spring.io"><strong>官方文档</strong></a> 与 <code>FilterChain</code>。</p><ul><li>认证</li><li>鉴权</li></ul>"#;
        let md = html_fragment_to_markdown(html);
        assert!(md.contains("## Spring Security 架构"));
        assert!(md.contains("[**官方文档**](https://spring.io)"));
        assert!(md.contains("`FilterChain`"));
        assert!(md.contains("- 认证"));
    }
}

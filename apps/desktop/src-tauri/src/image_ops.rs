use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use chrono::Utc;
use markia_core::{sha256_bytes_hex, DocumentSummary, Vault};
use markia_sync::{ImageAssetSettings, ImageSaveMode};
use regex::Regex;
use serde::Serialize;

use crate::{
    expand_local_abs_path, image_mime_for_path, percent_decode_str, resolve_vault_rel_candidate,
    sanitize_attachment_filename, MAX_MEDIA_PREVIEW_BYTES,
};

#[derive(Debug, Clone, Serialize)]
pub struct ImageOpResponse {
    pub new_src: String,
    pub new_alt: Option<String>,
    pub abs_path: String,
    pub updated_notes_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct BatchArchiveResponse {
    pub archived_count: usize,
    pub skipped_missing: usize,
    pub updated_markdown: Option<String>,
    pub summary: Option<DocumentSummary>,
}

pub fn pick_directory_native(initial_dir: Option<&str>, prompt: Option<&str>) -> Option<String> {
    let title = prompt.unwrap_or("选择图片存储目录");

    #[cfg(target_os = "macos")]
    {
        let escaped_title = title.replace('\\', "\\\\").replace('"', "\\\"");
        let script = if let Some(dir) = initial_dir.filter(|d| !d.trim().is_empty()) {
            let expanded = expand_local_abs_path(dir).unwrap_or_else(|| PathBuf::from(dir));
            if expanded.is_dir() {
                let escaped_dir = expanded
                    .to_string_lossy()
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"");
                format!(
                    "POSIX path of (choose folder with prompt \"{}\" default location (POSIX file \"{}\"))",
                    escaped_title, escaped_dir
                )
            } else {
                format!("POSIX path of (choose folder with prompt \"{}\")", escaped_title)
            }
        } else {
            format!("POSIX path of (choose folder with prompt \"{}\")", escaped_title)
        };

        let output = Command::new("osascript")
            .arg("-e")
            .arg(&script)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let clean = raw.trim_end_matches('/').to_string();
        return if clean.is_empty() {
            if raw == "/" {
                Some("/".to_string())
            } else {
                None
            }
        } else {
            Some(clean)
        };
    }

    #[cfg(target_os = "windows")]
    {
        let _ = initial_dir;
        let ps = format!(
            "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object System.Windows.Forms.FolderBrowserDialog; $f.Description = '{}'; if ($f.ShowDialog() -eq 'OK') {{ Write-Output $f.SelectedPath }}",
            title.replace('\'', "''")
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-Command", &ps])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return if path.is_empty() { None } else { Some(path) };
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = initial_dir;
        let output = Command::new("zenity")
            .args(["--file-selection", "--directory", "--title", title])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return if path.is_empty() { None } else { Some(path) };
    }
}

pub fn pick_image_file_native() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let script = "POSIX path of (choose file of type {\"public.image\"} with prompt \"选择要插入的本地图片\")";
        let output = Command::new("osascript")
            .arg("-e")
            .arg(script)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return if path.is_empty() { None } else { Some(path) };
    }

    #[cfg(target_os = "windows")]
    {
        let ps = "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object System.Windows.Forms.OpenFileDialog; $f.Filter = 'Images|*.png;*.jpg;*.jpeg;*.gif;*.webp;*.svg;*.bmp;*.avif'; if ($f.ShowDialog() -eq 'OK') { Write-Output $f.FileName }";
        let output = Command::new("powershell")
            .args(["-NoProfile", "-Command", ps])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return if path.is_empty() { None } else { Some(path) };
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let output = Command::new("zenity")
            .args([
                "--file-selection",
                "--title",
                "选择要插入的本地图片",
                "--file-filter=Images | *.png *.jpg *.jpeg *.gif *.webp *.svg *.bmp *.avif",
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return if path.is_empty() { None } else { Some(path) };
    }
}

pub fn reveal_in_file_manager(abs_path: &Path) -> Result<(), String> {
    if !abs_path.exists() {
        return Err(format!("图片文件不存在: {}", abs_path.display()));
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-R")
            .arg(abs_path)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer")
            .arg(format!("/select,{}", abs_path.display()))
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = abs_path.parent().unwrap_or(abs_path);
        Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
}

fn note_dir_and_stem(note_rel: &str) -> (String, String) {
    let clean = note_rel.replace('\\', "/").trim_matches('/').to_string();
    let (dir, file) = match clean.rsplit_once('/') {
        Some((d, f)) => (d.to_string(), f),
        None => (String::new(), clean.as_str()),
    };
    let stem = file
        .strip_suffix(".md")
        .or_else(|| file.strip_suffix(".MD"))
        .unwrap_or(file)
        .trim();
    let safe_stem = if stem.is_empty() { "untitled" } else { stem };
    (dir, safe_stem.to_string())
}

/// Compute a clean POSIX relative path from `note_rel`'s parent directory to `target_vault_rel`.
pub fn relative_posix_from_note(note_rel: &str, target_vault_rel: &str) -> String {
    let (note_dir, _) = note_dir_and_stem(note_rel);
    let from_parts: Vec<&str> = note_dir
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let target_clean = target_vault_rel.replace('\\', "/");
    let to_parts: Vec<&str> = target_clean
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }

    let mut rel_parts: Vec<&str> = Vec::new();
    for _ in common..from_parts.len() {
        rel_parts.push("..");
    }
    for seg in &to_parts[common..] {
        rel_parts.push(seg);
    }

    if rel_parts.is_empty() {
        target_vault_rel.to_string()
    } else {
        rel_parts.join("/")
    }
}

fn canonical_or_lexical_vault_rel(vault_root: &Path, target_abs: &Path) -> Option<String> {
    if let Ok(stripped) = target_abs.strip_prefix(vault_root) {
        let s = stripped.to_string_lossy().replace('\\', "/");
        if let Ok(norm) = Vault::normalize_rel_path(&s) {
            return Some(norm);
        }
    }
    let canon_root = fs::canonicalize(vault_root).ok()?;
    let parent = target_abs.parent()?;
    let file_name = target_abs.file_name()?;
    let canon_parent = fs::canonicalize(parent).ok()?;
    let full_canon = canon_parent.join(file_name);
    let stripped = full_canon.strip_prefix(&canon_root).ok()?;
    let s = stripped.to_string_lossy().replace('\\', "/");
    Vault::normalize_rel_path(&s).ok()
}

pub fn format_markdown_src_for_dest(
    vault_root: &Path,
    dest_abs: &Path,
    note_rel: &str,
    prefer_relative: bool,
) -> String {
    if let Some(vault_rel) = canonical_or_lexical_vault_rel(vault_root, dest_abs) {
        if prefer_relative {
            return relative_posix_from_note(note_rel, &vault_rel);
        }
    }
    dest_abs.to_string_lossy().replace('\\', "/")
}

/// Resolve an image `src` string (local absolute path, `~/...`, `file://...`, or Vault-relative)
/// to its verified existing disk path `(abs_path, optional_vault_rel_path)`.
pub fn resolve_existing_local_image(
    vault_root: &Path,
    vault: &Vault,
    raw_src: &str,
    note_rel: &str,
) -> Result<(PathBuf, Option<String>), String> {
    let clean_src = raw_src
        .trim()
        .split('#')
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("")
        .trim();
    if clean_src.is_empty() {
        return Err("图片链接为空".to_string());
    }
    let decoded_src = percent_decode_str(clean_src);

    if image_mime_for_path(Path::new(&decoded_src))
        .or_else(|| image_mime_for_path(Path::new(clean_src)))
        .is_none()
    {
        return Err("仅允许操作受支持的图片格式文件".to_string());
    }

    // 1. Absolute local path
    if let Some(abs_primary) =
        expand_local_abs_path(clean_src).or_else(|| expand_local_abs_path(&decoded_src))
    {
        let mut candidates = vec![abs_primary];
        if let Some(abs_dec) = expand_local_abs_path(&decoded_src) {
            if !candidates.contains(&abs_dec) {
                candidates.push(abs_dec);
            }
        }
        for cand in candidates {
            if image_mime_for_path(&cand).is_none() {
                continue;
            }
            if let Ok(meta) = fs::metadata(&cand) {
                if meta.is_file() && meta.len() <= MAX_MEDIA_PREVIEW_BYTES {
                    let vault_rel = canonical_or_lexical_vault_rel(vault_root, &cand);
                    return Ok((cand, vault_rel));
                }
            }
        }
        return Err(format!("未找到本地图片文件: {}", decoded_src));
    }

    // 2. Vault-relative path (note-relative first, then Vault-root)
    let mut rel_candidates = Vec::with_capacity(4);
    for variant in [clean_src, decoded_src.as_str()] {
        if let Some(from_note) = resolve_vault_rel_candidate(note_rel, variant) {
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
                let abs = vault_root.join(&stat.rel_path);
                return Ok((abs, Some(stat.rel_path)));
            }
        }
    }

    Err(format!("未找到图片文件: {}", decoded_src))
}

fn resolve_target_directory(
    vault_root: &Path,
    note_rel: &str,
    mode: &ImageSaveMode,
    custom_dir: &str,
) -> Result<(PathBuf, Option<String>), String> {
    match mode {
        ImageSaveMode::SiblingAssets => {
            if note_rel.trim().is_empty() {
                let ym = Utc::now().format("%Y%m");
                let rel = format!("assets/{}", ym);
                return Ok((vault_root.join(&rel), Some(rel)));
            }
            let (dir, stem) = note_dir_and_stem(note_rel);
            let rel_dir = if dir.is_empty() {
                format!("{}.assets", stem)
            } else {
                format!("{}/{}.assets", dir, stem)
            };
            let norm = Vault::normalize_rel_path(&rel_dir).map_err(|e| e.to_string())?;
            Ok((vault_root.join(&norm), Some(norm)))
        }
        ImageSaveMode::VaultAssets => {
            let ym = Utc::now().format("%Y%m");
            let rel = format!("assets/{}", ym);
            Ok((vault_root.join(&rel), Some(rel)))
        }
        ImageSaveMode::CustomDir => {
            let trimmed = custom_dir.trim();
            if trimmed.is_empty() {
                return Err("请先选择或输入目标目录路径".to_string());
            }
            if let Some(abs) = expand_local_abs_path(trimmed) {
                fs::create_dir_all(&abs).map_err(|e| format!("创建目标目录失败: {}", e))?;
                let maybe_rel = canonical_or_lexical_vault_rel(vault_root, &abs.join("__probe__.png"))
                    .and_then(|p| p.rsplit_once('/').map(|(d, _)| d.to_string()));
                Ok((abs, maybe_rel))
            } else {
                // Treat relative custom_dir as inside Vault
                let clean = trimmed.trim_matches('/');
                let norm = Vault::normalize_rel_path(clean).map_err(|e| e.to_string())?;
                let abs = vault_root.join(&norm);
                fs::create_dir_all(&abs).map_err(|e| format!("创建目标目录失败: {}", e))?;
                Ok((abs, Some(norm)))
            }
        }
    }
}

fn parse_mode_str(mode_str: &str, fallback: &ImageSaveMode) -> ImageSaveMode {
    match mode_str.trim() {
        "sibling_assets" => ImageSaveMode::SiblingAssets,
        "vault_assets" => ImageSaveMode::VaultAssets,
        "custom_dir" => ImageSaveMode::CustomDir,
        _ => fallback.clone(),
    }
}

fn write_external_file_atomic(dest_abs: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = dest_abs.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = dest_abs.with_extension(format!("tmp.{}", uuid::Uuid::new_v4().simple()));
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    if let Err(err) = fs::rename(&tmp, dest_abs) {
        let _ = fs::remove_file(&tmp);
        return Err(err.to_string());
    }
    Ok(())
}

/// Save a newly pasted or dragged-and-dropped image/attachment according to the Vault's
/// `ImageAssetSettings` (defaults to `./<note_stem>.assets/`), returning the Markdown target link.
pub fn save_pasted_attachment_with_settings(
    vault_root: &Path,
    vault: &Vault,
    settings: &ImageAssetSettings,
    note_rel: &str,
    filename: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let (stem, ext) = sanitize_attachment_filename(filename);
    let full_hash = sha256_bytes_hex(bytes);
    let short_hash = full_hash
        .strip_prefix("sha256:")
        .unwrap_or(&full_hash)
        .get(0..10)
        .unwrap_or("0000000000");

    // Non-image binary attachments (e.g. PDFs) insideCustomDir still work, or fallback to sibling/vault assets
    let effective_mode = if settings.save_mode == ImageSaveMode::CustomDir
        && settings.custom_dir.trim().is_empty()
    {
        ImageSaveMode::SiblingAssets
    } else {
        settings.save_mode.clone()
    };

    let (dest_dir_abs, dest_dir_vault_rel) =
        resolve_target_directory(vault_root, note_rel, &effective_mode, &settings.custom_dir)?;
    let final_filename = format!("{}-{}.{}", stem, short_hash, ext);

    if let Some(dir_rel) = dest_dir_vault_rel {
        let file_rel = format!("{}/{}", dir_rel, final_filename);
        let norm_rel = vault.write_attachment(&file_rel, bytes).map_err(|e| e.to_string())?;
        let dest_abs = vault_root.join(&norm_rel);
        Ok(format_markdown_src_for_dest(
            vault_root,
            &dest_abs,
            note_rel,
            settings.prefer_relative_path,
        ))
    } else {
        let dest_abs = dest_dir_abs.join(&final_filename);
        write_external_file_atomic(&dest_abs, bytes)?;
        Ok(format_markdown_src_for_dest(
            vault_root,
            &dest_abs,
            note_rel,
            settings.prefer_relative_path,
        ))
    }
}

fn sanitize_preserved_image_filename(raw_name: &str, fallback_ext: &str) -> Result<(String, String), String> {
    let base = raw_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim();
    if base.is_empty() {
        return Err("图片文件名不能为空".to_string());
    }
    let (raw_stem, raw_ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.trim().is_empty() && !e.trim().is_empty() => (s.trim(), e.trim()),
        _ => (base, fallback_ext),
    };
    let clean_stem: String = raw_stem
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0')
                || c.is_control()
            {
                '-'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .to_string();
    if clean_stem.is_empty() || clean_stem == "." || clean_stem == ".." {
        return Err("图片文件名包含无效字符".to_string());
    }
    let clean_ext = raw_ext.to_ascii_lowercase();
    let probe = format!("probe.{}", clean_ext);
    if image_mime_for_path(Path::new(&probe)).is_none() {
        return Err(format!("不支持的图片扩展名: .{}", clean_ext));
    }
    Ok((clean_stem, clean_ext))
}

fn pick_collision_free_filename(
    dest_dir_abs: &Path,
    stem: &str,
    ext: &str,
    bytes: &[u8],
) -> String {
    let candidate_name = format!("{}.{}", stem, ext);
    let candidate_abs = dest_dir_abs.join(&candidate_name);
    if !candidate_abs.exists() {
        return candidate_name;
    }
    // Reuse existing file cleanly if content SHA-256 is identical!
    if let Ok(existing) = fs::read(&candidate_abs) {
        if existing == bytes {
            return candidate_name;
        }
    }
    let full_hash = sha256_bytes_hex(bytes);
    let short_hash = full_hash
        .strip_prefix("sha256:")
        .unwrap_or(&full_hash)
        .get(0..8)
        .unwrap_or("copy");
    format!("{}-{}.{}", stem, short_hash, ext)
}

pub async fn copy_image_to_target(
    vault_root: PathBuf,
    vault: std::sync::Arc<Vault>,
    settings: ImageAssetSettings,
    raw_src: String,
    note_rel: String,
    target_mode: String,
    custom_dir: Option<String>,
) -> Result<ImageOpResponse, String> {
    let trimmed_src = raw_src.trim().to_string();
    let is_remote = trimmed_src.starts_with("https://") || trimmed_src.starts_with("http://");

    let (bytes, orig_filename) = if is_remote {
        let resp = reqwest::get(&trimmed_src)
            .await
            .map_err(|e| format!("下载远程图片失败: {}", e))?;
        if !resp.status().is_success() {
            return Err(format!("下载远程图片返回状态码 {}", resp.status()));
        }
        let url_path = trimmed_src
            .split('?')
            .next()
            .unwrap_or(&trimmed_src)
            .rsplit('/')
            .next()
            .unwrap_or("remote-image.png");
        let fallback_ext = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|ct| {
                if ct.contains("jpeg") || ct.contains("jpg") {
                    Some("jpg")
                } else if ct.contains("gif") {
                    Some("gif")
                } else if ct.contains("webp") {
                    Some("webp")
                } else if ct.contains("svg") {
                    Some("svg")
                } else {
                    Some("png")
                }
            })
            .unwrap_or("png");
        let decoded_name = percent_decode_str(url_path);
        let name = if image_mime_for_path(Path::new(&decoded_name)).is_some() {
            decoded_name
        } else {
            format!("remote-image.{}", fallback_ext)
        };
        let raw_bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("读取远程图片内容失败: {}", e))?;
        if raw_bytes.is_empty() || raw_bytes.len() as u64 > MAX_MEDIA_PREVIEW_BYTES {
            return Err("远程图片大小超出限制或为空".to_string());
        }
        (raw_bytes.to_vec(), name)
    } else {
        let vr = vault_root.clone();
        let v = std::sync::Arc::clone(&vault);
        let ns = note_rel.clone();
        let rs = trimmed_src.clone();
        tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, String), String> {
            let (abs, maybe_rel) = resolve_existing_local_image(&vr, &v, &rs, &ns)?;
            let fname = abs
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("image.png")
                .to_string();
            let data = if let Some(rel) = maybe_rel {
                v.read_attachment(&rel).map_err(|e| e.to_string())?
            } else {
                fs::read(&abs).map_err(|e| e.to_string())?
            };
            Ok((data, fname))
        })
        .await
        .map_err(|e| e.to_string())??
    };

    tokio::task::spawn_blocking(move || -> Result<ImageOpResponse, String> {
        let mode = parse_mode_str(&target_mode, &settings.save_mode);
        let eff_custom = custom_dir
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&settings.custom_dir);
        let (dest_dir_abs, dest_dir_rel) =
            resolve_target_directory(&vault_root, &note_rel, &mode, eff_custom)?;
        let (stem, ext) = sanitize_preserved_image_filename(&orig_filename, "png")?;
        let final_name = pick_collision_free_filename(&dest_dir_abs, &stem, &ext, &bytes);

        let dest_abs = if let Some(dir_rel) = dest_dir_rel {
            let file_rel = format!("{}/{}", dir_rel, final_name);
            let norm = vault
                .write_attachment(&file_rel, &bytes)
                .map_err(|e| e.to_string())?;
            vault_root.join(norm)
        } else {
            let abs = dest_dir_abs.join(&final_name);
            if !abs.exists() {
                write_external_file_atomic(&abs, &bytes)?;
            }
            abs
        };

        let new_src = format_markdown_src_for_dest(
            &vault_root,
            &dest_abs,
            &note_rel,
            settings.prefer_relative_path,
        );

        Ok(ImageOpResponse {
            new_src,
            new_alt: None,
            abs_path: dest_abs.to_string_lossy().to_string(),
            updated_notes_count: 0,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn rewrite_image_reference_across_vault(
    vault_root: &Path,
    vault: &Vault,
    exclude_note_rel: &str,
    old_abs: &Path,
    old_vault_rel: Option<&str>,
    new_abs: &Path,
    prefer_relative: bool,
) -> usize {
    let Ok(notes) = vault.list_notes() else {
        return 0;
    };
    let old_abs_str = old_abs.to_string_lossy().replace('\\', "/");
    let mut updated_count = 0;

    for note in notes {
        if note.path == exclude_note_rel {
            continue;
        }
        let Ok(content) = vault.read_note(&note.path) else {
            continue;
        };
        let mut candidates = vec![old_abs_str.clone()];
        if let Some(old_rel) = old_vault_rel {
            let note_rel_old = relative_posix_from_note(&note.path, old_rel);
            candidates.push(format!("./{}", note_rel_old));
            candidates.push(note_rel_old);
            if !candidates.contains(&old_rel.to_string()) {
                candidates.push(old_rel.to_string());
            }
        }
        if !candidates.iter().any(|c| !c.is_empty() && content.contains(c)) {
            continue;
        }

        let target_for_this_note =
            format_markdown_src_for_dest(vault_root, new_abs, &note.path, prefer_relative);

        let mut next_content = String::with_capacity(content.len());
        let mut in_fence: Option<char> = None;
        for line in content.split_inclusive('\n') {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                let marker = trimmed.chars().next().unwrap();
                match in_fence {
                    None => in_fence = Some(marker),
                    Some(open_m) if open_m == marker => in_fence = None,
                    _ => {}
                }
                next_content.push_str(line);
                continue;
            }
            if in_fence.is_some() {
                next_content.push_str(line);
                continue;
            }
            let mut replaced = line.to_string();
            for cand in &candidates {
                if !cand.is_empty() && replaced.contains(cand) {
                    replaced = replaced.replace(cand, &target_for_this_note);
                }
            }
            next_content.push_str(&replaced);
        }

        if next_content != content && vault.write_note(&note.path, &next_content).is_ok() {
            updated_count += 1;
        }
    }

    updated_count
}

pub fn move_image_to_target_sync(
    vault_root: &Path,
    vault: &Vault,
    settings: &ImageAssetSettings,
    raw_src: &str,
    note_rel: &str,
    target_mode: &str,
    custom_dir: Option<&str>,
    update_all_notes: bool,
) -> Result<ImageOpResponse, String> {
    if raw_src.trim().starts_with("http://") || raw_src.trim().starts_with("https://") {
        return Err("远程网络图片不支持移动，请使用“复制/归档到本地”".to_string());
    }
    let (src_abs, src_vault_rel) =
        resolve_existing_local_image(vault_root, vault, raw_src, note_rel)?;
    let orig_filename = src_abs
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("无法解析源图片文件名")?;
    let (stem, ext) = sanitize_preserved_image_filename(orig_filename, "png")?;

    let mode = parse_mode_str(target_mode, &settings.save_mode);
    let eff_custom = custom_dir
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&settings.custom_dir);
    let (dest_dir_abs, dest_dir_rel) =
        resolve_target_directory(vault_root, note_rel, &mode, eff_custom)?;

    let bytes = if let Some(ref rel) = src_vault_rel {
        vault.read_attachment(rel).map_err(|e| e.to_string())?
    } else {
        fs::read(&src_abs).map_err(|e| e.to_string())?
    };

    // Check if source is already in the exact destination directory
    let same_dir = match (
        src_abs.parent().and_then(|p| fs::canonicalize(p).ok()),
        fs::canonicalize(&dest_dir_abs).ok(),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => src_abs.parent() == Some(dest_dir_abs.as_path()),
    };
    if same_dir {
        let new_src = format_markdown_src_for_dest(
            vault_root,
            &src_abs,
            note_rel,
            settings.prefer_relative_path,
        );
        return Ok(ImageOpResponse {
            new_src,
            new_alt: None,
            abs_path: src_abs.to_string_lossy().to_string(),
            updated_notes_count: 0,
        });
    }

    let final_name = pick_collision_free_filename(&dest_dir_abs, &stem, &ext, &bytes);

    let dest_abs = match (&src_vault_rel, &dest_dir_rel) {
        (Some(old_rel), Some(dir_rel)) => {
            let target_rel = format!("{}/{}", dir_rel, final_name);
            let target_abs = vault_root.join(&target_rel);
            if target_abs.exists() {
                // Identical content hash already exists at destination: just remove old attachment
                vault.delete_attachment(old_rel).map_err(|e| e.to_string())?;
                target_abs
            } else {
                let norm = vault
                    .move_attachment(old_rel, &target_rel)
                    .map_err(|e| e.to_string())?;
                vault_root.join(norm)
            }
        }
        (None, Some(dir_rel)) => {
            let target_rel = format!("{}/{}", dir_rel, final_name);
            let norm = vault
                .write_attachment(&target_rel, &bytes)
                .map_err(|e| e.to_string())?;
            let target_abs = vault_root.join(&norm);
            if target_abs.exists() {
                let _ = fs::remove_file(&src_abs);
            }
            target_abs
        }
        (Some(old_rel), None) => {
            let target_abs = dest_dir_abs.join(&final_name);
            if !target_abs.exists() {
                write_external_file_atomic(&target_abs, &bytes)?;
            }
            if target_abs.exists() {
                vault.delete_attachment(old_rel).map_err(|e| e.to_string())?;
            }
            target_abs
        }
        (None, None) => {
            let target_abs = dest_dir_abs.join(&final_name);
            if !target_abs.exists() {
                write_external_file_atomic(&target_abs, &bytes)?;
            }
            if target_abs.exists() {
                let _ = fs::remove_file(&src_abs);
            }
            target_abs
        }
    };

    let updated_notes_count = if update_all_notes {
        rewrite_image_reference_across_vault(
            vault_root,
            vault,
            note_rel,
            &src_abs,
            src_vault_rel.as_deref(),
            &dest_abs,
            settings.prefer_relative_path,
        )
    } else {
        0
    };

    let new_src = format_markdown_src_for_dest(
        vault_root,
        &dest_abs,
        note_rel,
        settings.prefer_relative_path,
    );

    Ok(ImageOpResponse {
        new_src,
        new_alt: None,
        abs_path: dest_abs.to_string_lossy().to_string(),
        updated_notes_count,
    })
}

pub fn rename_image_sync(
    vault_root: &Path,
    vault: &Vault,
    settings: &ImageAssetSettings,
    raw_src: &str,
    note_rel: &str,
    new_name_input: &str,
    update_all_notes: bool,
) -> Result<ImageOpResponse, String> {
    if raw_src.trim().starts_with("http://") || raw_src.trim().starts_with("https://") {
        return Err("远程网络图片无法直接重命名，请先复制/归档到本地".to_string());
    }
    let (src_abs, src_vault_rel) =
        resolve_existing_local_image(vault_root, vault, raw_src, note_rel)?;
    let orig_ext = src_abs
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_ascii_lowercase();
    let (new_stem, new_ext) = sanitize_preserved_image_filename(new_name_input, &orig_ext)?;
    let final_filename = format!("{}.{}", new_stem, new_ext);

    let parent_dir = src_abs.parent().ok_or("无法定位原图片所在目录")?;
    let dest_abs = parent_dir.join(&final_filename);

    if dest_abs == src_abs {
        let new_src = format_markdown_src_for_dest(
            vault_root,
            &src_abs,
            note_rel,
            settings.prefer_relative_path,
        );
        return Ok(ImageOpResponse {
            new_src,
            new_alt: Some(new_stem),
            abs_path: src_abs.to_string_lossy().to_string(),
            updated_notes_count: 0,
        });
    }

    if src_abs
        .to_string_lossy()
        .to_lowercase()
        != dest_abs.to_string_lossy().to_lowercase()
        && dest_abs.exists()
    {
        return Err(format!("同目录下已存在同名图片: {}", final_filename));
    }

    let final_abs = if let Some(ref old_rel) = src_vault_rel {
        let new_rel = match old_rel.rsplit_once('/') {
            Some((dir, _)) => format!("{}/{}", dir, final_filename),
            None => final_filename.clone(),
        };
        let norm = vault
            .move_attachment(old_rel, &new_rel)
            .map_err(|e| e.to_string())?;
        vault_root.join(norm)
    } else {
        fs::rename(&src_abs, &dest_abs).map_err(|e| format!("重命名文件失败: {}", e))?;
        dest_abs
    };

    let updated_notes_count = if update_all_notes {
        rewrite_image_reference_across_vault(
            vault_root,
            vault,
            note_rel,
            &src_abs,
            src_vault_rel.as_deref(),
            &final_abs,
            settings.prefer_relative_path,
        )
    } else {
        0
    };

    let new_src = format_markdown_src_for_dest(
        vault_root,
        &final_abs,
        note_rel,
        settings.prefer_relative_path,
    );

    Ok(ImageOpResponse {
        new_src,
        new_alt: Some(new_stem),
        abs_path: final_abs.to_string_lossy().to_string(),
        updated_notes_count,
    })
}

fn md_image_link_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(!\[[^\]]*\]\()(<[^>]+>|[^)\s]+(?:\s+[^)"']+)*)(\s+(?:"[^"]*"|'[^']*'))?(\))"#)
            .unwrap()
    })
}

fn html_img_src_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(<img\b[^>]*?\bsrc=["'])([^"']+)(["'][^>]*?>)"#).unwrap())
}

/// Batch archive all external local images referenced in `note_rel` (e.g. Typora's
/// `~/Library/Application Support/typora-user-images/...` or `/usr/local/develop/markdown-source-image/...`)
/// into the Vault's `.assets` directory and rewrite links to clean relative paths.
pub fn archive_external_images_in_note_sync(
    vault_root: &Path,
    vault: &Vault,
    settings: &ImageAssetSettings,
    note_rel: &str,
) -> Result<BatchArchiveResponse, String> {
    let content = vault.read_note(note_rel).map_err(|e| e.to_string())?;
    let archive_mode = match settings.save_mode {
        ImageSaveMode::VaultAssets => ImageSaveMode::VaultAssets,
        _ => ImageSaveMode::SiblingAssets,
    };
    let (dest_dir_abs, dest_dir_rel) =
        resolve_target_directory(vault_root, note_rel, &archive_mode, "")?;
    let Some(dir_rel) = dest_dir_rel else {
        return Err("无法解析 Vault 归档目录".to_string());
    };

    let mut archived_count = 0usize;
    let mut skipped_missing = 0usize;
    let mut out = String::with_capacity(content.len());
    let mut in_fence: Option<char> = None;

    let mut archive_one = |raw_target: &str, wrap_angle_if_needed: bool| -> Option<String> {
        let trimmed = raw_target
            .trim()
            .strip_prefix('<')
            .and_then(|s| s.strip_suffix('>'))
            .unwrap_or(raw_target.trim());
        if trimmed.starts_with("http://")
            || trimmed.starts_with("https://")
            || trimmed.starts_with("data:")
        {
            return None;
        }
        // Only migrate external local paths (`/...`, `~/...`, `file://...`, `C:\...`)
        let Some(_) = expand_local_abs_path(trimmed)
            .or_else(|| expand_local_abs_path(&percent_decode_str(trimmed)))
        else {
            return None;
        };

        let Ok((abs, maybe_in_vault)) =
            resolve_existing_local_image(vault_root, vault, trimmed, note_rel)
        else {
            skipped_missing += 1;
            return None;
        };
        if maybe_in_vault.is_some() {
            // Already inside Vault: normalize to relative path if desired
            let rel_src = format_markdown_src_for_dest(vault_root, &abs, note_rel, true);
            if rel_src != trimmed {
                archived_count += 1;
                return Some(if wrap_angle_if_needed && (rel_src.contains(' ') || rel_src.contains('(') || rel_src.contains(')')) {
                    format!("<{}>", rel_src)
                } else {
                    rel_src
                });
            }
            return None;
        }

        let Ok(bytes) = fs::read(&abs) else {
            skipped_missing += 1;
            return None;
        };
        let fname = abs
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("image.png");
        let Ok((stem, ext)) = sanitize_preserved_image_filename(fname, "png") else {
            return None;
        };
        let final_name = pick_collision_free_filename(&dest_dir_abs, &stem, &ext, &bytes);
        let target_rel = format!("{}/{}", dir_rel, final_name);
        let Ok(norm_rel) = vault.write_attachment(&target_rel, &bytes) else {
            return None;
        };
        let new_abs = vault_root.join(&norm_rel);
        let rel_link = format_markdown_src_for_dest(vault_root, &new_abs, note_rel, true);
        archived_count += 1;
        if wrap_angle_if_needed
            && (rel_link.contains(' ') || rel_link.contains('(') || rel_link.contains(')'))
        {
            Some(format!("<{}>", rel_link))
        } else {
            Some(rel_link)
        }
    };

    for line in content.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = trimmed.chars().next().unwrap();
            match in_fence {
                None => in_fence = Some(marker),
                Some(open_m) if open_m == marker => in_fence = None,
                _ => {}
            }
            out.push_str(line);
            continue;
        }
        if in_fence.is_some() {
            out.push_str(line);
            continue;
        }

        let after_md = md_image_link_re().replace_all(line, |caps: &regex::Captures| {
            let prefix = &caps[1];
            let dest = &caps[2];
            let title_part = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            let suffix = &caps[4];
            if let Some(new_dest) = archive_one(dest, true) {
                format!("{}{}{}{}", prefix, new_dest, title_part, suffix)
            } else {
                caps[0].to_string()
            }
        });

        let after_html = html_img_src_re().replace_all(&after_md, |caps: &regex::Captures| {
            let prefix = &caps[1];
            let src = &caps[2];
            let suffix = &caps[3];
            if let Some(new_src) = archive_one(src, false) {
                format!("{}{}{}", prefix, new_src, suffix)
            } else {
                caps[0].to_string()
            }
        });

        out.push_str(&after_html);
    }

    if out != content {
        let summary = vault.write_note(note_rel, &out).map_err(|e| e.to_string())?;
        Ok(BatchArchiveResponse {
            archived_count,
            skipped_missing,
            updated_markdown: Some(out),
            summary: Some(summary),
        })
    } else {
        Ok(BatchArchiveResponse {
            archived_count: 0,
            skipped_missing,
            updated_markdown: None,
            summary: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_paste_sibling_assets_move_rename_and_batch_archive() {
        let base =
            std::env::temp_dir().join(format!("markia_img_ops_test_{}", uuid::Uuid::new_v4()));
        let vault_dir = base.join("vault");
        let ext_dir = base.join("typora-user-images");
        let custom_dir = base.join("markdown-source-image");
        let cache_db = base.join("cache").join("index.db");

        fs::create_dir_all(&ext_dir).unwrap();
        fs::create_dir_all(&custom_dir).unwrap();

        let vault = Vault::open_with_db_path(&vault_dir, &cache_db).unwrap();
        let png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

        // 1. Default SiblingAssets paste into `backend/SpringSecurity.md` -> `SpringSecurity.assets/...`
        let default_settings = ImageAssetSettings::default();
        let link = save_pasted_attachment_with_settings(
            &vault_dir,
            &vault,
            &default_settings,
            "backend/SpringSecurity.md",
            "oauth-flow.png",
            &png,
        )
        .unwrap();
        assert!(link.starts_with("SpringSecurity.assets/oauth-flow-"));
        assert!(link.ends_with(".png"));

        // 2. Rename image inside sibling `.assets`
        let renamed = rename_image_sync(
            &vault_dir,
            &vault,
            &default_settings,
            &link,
            "backend/SpringSecurity.md",
            "token-exchange",
            false,
        )
        .unwrap();
        assert_eq!(renamed.new_src, "SpringSecurity.assets/token-exchange.png");
        assert_eq!(renamed.new_alt.as_deref(), Some("token-exchange"));

        // 3. Move image to external custom directory
        let moved = move_image_to_target_sync(
            &vault_dir,
            &vault,
            &default_settings,
            &renamed.new_src,
            "backend/SpringSecurity.md",
            "custom_dir",
            Some(&custom_dir.to_string_lossy()),
            false,
        )
        .unwrap();
        assert!(moved.new_src.ends_with("markdown-source-image/token-exchange.png"));
        assert!(custom_dir.join("token-exchange.png").exists());

        // 4. Batch archive rescues external `typora-user-images` & `markdown-source-image` into `.assets`
        let ext_img = ext_dir.join("legacy-shot.png");
        fs::write(&ext_img, &png).unwrap();
        let note_md = format!(
            "# OAuth2\n\n![shot]({})\n<img src=\"{}\" alt=\"tok\" style=\"zoom:50%;\">\n",
            ext_img.display(),
            moved.new_src
        );
        vault.write_note("backend/SpringSecurity.md", &note_md).unwrap();

        let batch = archive_external_images_in_note_sync(
            &vault_dir,
            &vault,
            &default_settings,
            "backend/SpringSecurity.md",
        )
        .unwrap();
        assert_eq!(batch.archived_count, 2);
        let updated = batch.updated_markdown.unwrap();
        assert!(updated.contains("![shot](SpringSecurity.assets/legacy-shot.png)"));
        assert!(updated.contains("src=\"SpringSecurity.assets/token-exchange.png\""));
        assert!(updated.contains("style=\"zoom:50%;\""));

        let _ = fs::remove_dir_all(&base);
    }
}

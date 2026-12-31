//! Virtual Filesystem (`VaultStorage`) abstraction for cross-platform Vault I/O.
//!
//! - Desktop & Mobile App Sandbox use `PosixStorage` (atomic `.tmp` + `rename`, streaming stat).
//! - Android SAF (`content://`) and iOS `NSFileCoordinator` external folders can implement
//!   `VaultStorage` via FFI/UniFFI without changing `Vault` or `markia-sync`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use icu_normalizer::ComposingNormalizerBorrowed;
use walkdir::WalkDir;

use crate::error::{CoreError, Result};

#[derive(Debug, Clone)]
pub struct StorageFileEntry {
    pub rel_path: String,
    pub size_bytes: u64,
    pub mtime_ms: i64,
}

pub trait VaultStorage: Send + Sync {
    fn root_display(&self) -> String;
    fn root_path(&self) -> Option<&Path>;
    fn list_markdown_entries(&self) -> Result<Vec<StorageFileEntry>>;
    fn list_attachment_entries(&self) -> Result<Vec<StorageFileEntry>> {
        Ok(Vec::new())
    }
    fn stat_file(&self, rel_path: &str) -> Result<Option<StorageFileEntry>>;
    fn read_to_string(&self, rel_path: &str) -> Result<String>;
    fn read_bytes(&self, rel_path: &str) -> Result<Vec<u8>>;
    fn write_atomic(&self, rel_path: &str, data: &[u8]) -> Result<()>;
    fn remove_file(&self, rel_path: &str) -> Result<()>;
}

/// Validate a logical POSIX relative path without applying Unicode NFC yet.
fn validate_clean_rel_path(rel: &str) -> Result<String> {
    if rel.bytes().any(|b| b == 0 || b < 0x20) {
        return Err(CoreError::InvalidPath(rel.to_string()));
    }
    let cleaned = rel.replace('\\', "/");
    let trimmed = cleaned.trim();
    if trimmed.starts_with('/') {
        return Err(CoreError::InvalidPath(rel.to_string()));
    }
    if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
        return Err(CoreError::InvalidPath(rel.to_string()));
    }
    if trimmed.is_empty() {
        return Err(CoreError::InvalidPath(rel.to_string()));
    }
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(CoreError::InvalidPath(rel.to_string()));
        }
    }
    Ok(trimmed.to_string())
}

/// Validate and normalize a logical POSIX relative path inside a Vault to **Unicode NFC**.
/// Rejects path traversal (`..`), leading slashes, Windows drive prefixes (`C:`),
/// and NUL/control bytes, while unifying macOS APFS NFD and Windows/Linux/Android NFC filenames.
pub fn normalize_rel_path(rel: &str) -> Result<String> {
    let valid = validate_clean_rel_path(rel)?;
    if valid.is_ascii() {
        return Ok(valid);
    }
    let nfc = ComposingNormalizerBorrowed::new_nfc()
        .normalize(&valid)
        .into_owned();
    // Re-check segments after NFC composition for defense-in-depth
    for seg in nfc.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(CoreError::InvalidPath(rel.to_string()));
        }
    }
    Ok(nfc)
}

fn is_ignored_segment(seg: &str) -> bool {
    seg.starts_with('.')
        || seg == "node_modules"
        || seg == "target"
        || seg.eq_ignore_ascii_case("Thumbs.db")
        || seg.eq_ignore_ascii_case("desktop.ini")
}

pub fn should_ignore_rel(rel: &str) -> bool {
    rel.split('/').any(is_ignored_segment)
}

pub fn is_markdown_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("md"))
        .unwrap_or(false)
}

fn metadata_mtime_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub struct PosixStorage {
    root: PathBuf,
    canonical_root: PathBuf,
}

impl PosixStorage {
    pub fn open<P: AsRef<Path>>(root: P) -> Result<Self> {
        let root_path = root.as_ref().to_path_buf();
        fs::create_dir_all(&root_path)?;
        let canonical_root = fs::canonicalize(&root_path).unwrap_or_else(|_| root_path.clone());
        Ok(Self {
            root: root_path,
            canonical_root,
        })
    }

    fn verify_inside_vault(&self, abs: &Path, display_rel: &str) -> Result<()> {
        let mut ancestor = abs;
        while !ancestor.exists() {
            let Some(parent) = ancestor.parent() else {
                break;
            };
            ancestor = parent;
        }
        if ancestor.exists() {
            let canon_anc = fs::canonicalize(ancestor)?;
            if !canon_anc.starts_with(&self.canonical_root) {
                return Err(CoreError::InvalidPath(format!(
                    "path escapes vault root: {}",
                    display_rel
                )));
            }
        }
        if let Ok(meta) = fs::symlink_metadata(abs) {
            if meta.file_type().is_symlink() {
                return Err(CoreError::InvalidPath(format!(
                    "symlinks are not allowed for direct vault writes/reads: {}",
                    display_rel
                )));
            }
        }
        Ok(())
    }

    fn resolve_write_path(&self, rel: &str) -> Result<(String, PathBuf)> {
        let norm = normalize_rel_path(rel)?;
        let abs = self.root.join(&norm);
        self.verify_inside_vault(&abs, rel)?;
        Ok((norm, abs))
    }

    /// Resolve an existing path for read/stat/remove: prefers canonical NFC path,
    /// with fallback to raw NFD path on normalization-sensitive filesystems (e.g. Linux ext4).
    fn resolve_read_path(&self, rel: &str) -> Result<(String, PathBuf)> {
        let raw_clean = validate_clean_rel_path(rel)?;
        let norm = normalize_rel_path(&raw_clean)?;
        let nfc_abs = self.root.join(&norm);
        self.verify_inside_vault(&nfc_abs, rel)?;

        if nfc_abs.exists() || raw_clean == norm {
            return Ok((norm, nfc_abs));
        }

        let raw_abs = self.root.join(&raw_clean);
        if raw_abs.exists() {
            self.verify_inside_vault(&raw_abs, rel)?;
            return Ok((norm, raw_abs));
        }

        Ok((norm, nfc_abs))
    }

    fn abs_to_rel_nfc(&self, abs: &Path) -> Option<String> {
        let rel = abs.strip_prefix(&self.root).ok()?;
        let s = rel.to_string_lossy().replace('\\', "/");
        if s.is_empty() {
            return None;
        }
        normalize_rel_path(&s).ok()
    }

    fn walk_entries(&self, markdown_only: bool) -> Result<Vec<StorageFileEntry>> {
        let mut entries = Vec::new();
        for entry in WalkDir::new(&self.root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                if e.depth() == 0 {
                    return true;
                }
                let name = e.file_name().to_string_lossy();
                !is_ignored_segment(&name)
            })
        {
            let Ok(entry) = entry else { continue };
            if !entry.file_type().is_file() {
                continue;
            }
            let is_md = is_markdown_path(entry.path());
            if markdown_only != is_md {
                continue;
            }
            let Some(rel_path) = self.abs_to_rel_nfc(entry.path()) else {
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            entries.push(StorageFileEntry {
                rel_path,
                size_bytes: meta.len(),
                mtime_ms: metadata_mtime_ms(&meta),
            });
        }
        Ok(entries)
    }
}

impl VaultStorage for PosixStorage {
    fn root_display(&self) -> String {
        self.root.to_string_lossy().to_string()
    }

    fn root_path(&self) -> Option<&Path> {
        Some(&self.root)
    }

    fn list_markdown_entries(&self) -> Result<Vec<StorageFileEntry>> {
        self.walk_entries(true)
    }

    fn list_attachment_entries(&self) -> Result<Vec<StorageFileEntry>> {
        self.walk_entries(false)
    }

    fn stat_file(&self, rel_path: &str) -> Result<Option<StorageFileEntry>> {
        let (norm, abs) = self.resolve_read_path(rel_path)?;
        match fs::symlink_metadata(&abs) {
            Ok(meta) if meta.is_file() => Ok(Some(StorageFileEntry {
                rel_path: norm,
                size_bytes: meta.len(),
                mtime_ms: metadata_mtime_ms(&meta),
            })),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(CoreError::Io(e)),
        }
    }

    fn read_to_string(&self, rel_path: &str) -> Result<String> {
        let (_, abs) = self.resolve_read_path(rel_path)?;
        Ok(fs::read_to_string(abs)?)
    }

    fn read_bytes(&self, rel_path: &str) -> Result<Vec<u8>> {
        let (_, abs) = self.resolve_read_path(rel_path)?;
        Ok(fs::read(abs)?)
    }

    fn write_atomic(&self, rel_path: &str, data: &[u8]) -> Result<()> {
        let (_, abs) = self.resolve_write_path(rel_path)?;
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent)?;
            let canon_parent = fs::canonicalize(parent)?;
            if !canon_parent.starts_with(&self.canonical_root) {
                return Err(CoreError::InvalidPath(rel_path.to_string()));
            }
        }

        let unique_suffix = uuid::Uuid::new_v4().simple();
        let tmp_name = format!(
            ".{}.{}.markia.tmp",
            abs.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("note"),
            unique_suffix
        );
        let tmp_path = abs.with_file_name(tmp_name);
        fs::write(&tmp_path, data)?;
        if let Err(err) = fs::rename(&tmp_path, &abs) {
            let _ = fs::remove_file(&tmp_path);
            return Err(CoreError::Io(err));
        }
        Ok(())
    }

    fn remove_file(&self, rel_path: &str) -> Result<()> {
        let (_, abs) = self.resolve_read_path(rel_path)?;
        match fs::remove_file(&abs) {
            Ok(()) => {
                // Clean up empty `*.assets` directory automatically after moving/deleting its last asset
                if let Some(parent) = abs.parent() {
                    if parent != self.root
                        && parent
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| n.ends_with(".assets"))
                            .unwrap_or(false)
                    {
                        let _ = fs::remove_dir(parent);
                    }
                }
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(CoreError::Io(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_nfd_paths_to_nfc_and_blocks_traversal() {
        // NFD decomposed "café" (`e` + `\u{0301}`) and Hangul/Japanese kana decomposed forms
        let nfd = "notes/caf\u{0065}\u{0301}-笔记.md";
        let nfc = normalize_rel_path(nfd).unwrap();
        assert_eq!(nfc, "notes/caf\u{00e9}-笔记.md");

        let already_nfc = normalize_rel_path("notes/caf\u{00e9}-笔记.md").unwrap();
        assert_eq!(nfc, already_nfc);

        assert!(normalize_rel_path("../secret.md").is_err());
        assert!(normalize_rel_path("/abs/path.md").is_err());
        assert!(normalize_rel_path("C:\\notes\\a.md").is_err());
    }
}

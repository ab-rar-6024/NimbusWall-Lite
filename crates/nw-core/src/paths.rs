//! Safe Windows user-directory layout, filename sanitization, and atomic writes.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use crate::{CoreError, CoreResult};

pub const APP_FOLDER_NAME: &str = "NimbusWallLite";

/// Allowed video container extensions (lowercase, without leading dot).
pub const SUPPORTED_VIDEO_EXTS: &[&str] = &["mp4", "m4v", "webm", "mkv", "mov"];

/// Standard application directory layout under `%LOCALAPPDATA%\NimbusWallLite`.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub config_file: PathBuf,
    pub library_file: PathBuf,
    pub catalog_cache_file: PathBuf,
    pub cache_dir: PathBuf,
    pub cache_index_file: PathBuf,
    pub videos_dir: PathBuf,
    pub thumbs_dir: PathBuf,
    pub tmp_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub log_file: PathBuf,
}

impl AppPaths {
    /// Builds paths relative to an explicit base directory (useful for tests & portable mode).
    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        let data_dir = root.into();
        let cache_dir = data_dir.join("cache");
        let logs_dir = data_dir.join("logs");
        Self {
            config_file: data_dir.join("config.json"),
            library_file: data_dir.join("library.json"),
            catalog_cache_file: data_dir.join("catalog_cache.json"),
            cache_index_file: cache_dir.join("index.json"),
            videos_dir: cache_dir.join("videos"),
            thumbs_dir: cache_dir.join("thumbs"),
            tmp_dir: cache_dir.join("tmp"),
            log_file: logs_dir.join("nimbuswall.log"),
            cache_dir,
            logs_dir,
            data_dir,
        }
    }

    /// Resolves the default per-user directory (`%LOCALAPPDATA%\NimbusWallLite`).
    pub fn default_user_paths() -> Self {
        let base = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("APPDATA")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            })
            .unwrap_or_else(std::env::temp_dir);
        Self::from_root(base.join(APP_FOLDER_NAME))
    }

    /// Creates all required subdirectories.
    pub fn ensure_dirs(&self) -> CoreResult<()> {
        for dir in [
            &self.data_dir,
            &self.cache_dir,
            &self.videos_dir,
            &self.thumbs_dir,
            &self.tmp_dir,
            &self.logs_dir,
        ] {
            fs::create_dir_all(dir).map_err(|source| CoreError::Io {
                context: format!("create directory {}", dir.display()),
                source,
            })?;
        }
        Ok(())
    }
}

/// Checks whether a path has a supported video container extension.
pub fn is_supported_video_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            SUPPORTED_VIDEO_EXTS.contains(&lower.as_str())
        })
        .unwrap_or(false)
}

/// Returns the lowercase extension if it is in [`SUPPORTED_VIDEO_EXTS`], else `"mp4"`.
pub fn normalized_video_ext(hint: &str) -> &'static str {
    let clean = hint.trim().trim_start_matches('.').to_ascii_lowercase();
    for &ext in SUPPORTED_VIDEO_EXTS {
        if clean == ext {
            return ext;
        }
    }
    "mp4"
}

/// Sanitizes an identifier for safe use inside Windows filenames.
/// Only ASCII alphanumerics, `-`, and `_` are retained; output length is bounded.
pub fn sanitize_id(raw: &str) -> CoreResult<String> {
    let filtered: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = filtered.trim_matches(|c| c == '-' || c == '_');
    if trimmed.is_empty() {
        return Err(CoreError::Validation(format!(
            "identifier '{raw}' contains no usable characters"
        )));
    }
    let bounded: String = trimmed.chars().take(64).collect();
    if is_reserved_windows_name(&bounded) {
        return Ok(format!("nw-{bounded}"));
    }
    Ok(bounded)
}

/// Sanitizes a single filename component (blocks traversal, separators, reserved names).
pub fn sanitize_filename(raw: &str) -> CoreResult<String> {
    let mut cleaned = String::with_capacity(raw.len().min(128));
    for c in raw.chars().take(128) {
        let forbidden = matches!(
            c,
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\0'
        ) || c.is_control();
        if forbidden {
            cleaned.push('_');
        } else {
            cleaned.push(c);
        }
    }
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() || trimmed == ".." {
        return Err(CoreError::Validation(format!("unsafe filename '{raw}'")));
    }
    let stem = trimmed.split('.').next().unwrap_or(trimmed);
    if is_reserved_windows_name(stem) {
        return Ok(format!("_{trimmed}"));
    }
    Ok(trimmed.to_string())
}

/// Rejects Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`).
pub fn is_reserved_windows_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit()
            && upper.as_bytes()[3] != b'0')
}

/// Verifies a relative child path has no traversal components (`..`, root, prefix).
pub fn join_safe(base: &Path, child_rel: &str) -> CoreResult<PathBuf> {
    let rel = Path::new(child_rel);
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => {}
            _ => {
                return Err(CoreError::Validation(format!(
                    "path traversal rejected: '{child_rel}'"
                )));
            }
        }
    }
    Ok(base.join(rel))
}

/// Atomically writes bytes to `target` via sibling temp file + flush + sync + rename.
pub fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> CoreResult<()> {
    let parent = target.parent().ok_or_else(|| {
        CoreError::Validation(format!("target has no parent: {}", target.display()))
    })?;
    fs::create_dir_all(parent).map_err(|source| CoreError::Io {
        context: format!("create parent dir {}", parent.display()),
        source,
    })?;

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("data");
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut f: File = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        f.flush()?;
        f.sync_all()?;
        drop(f);
        // On Windows, rename fails if destination already exists on older std paths
        // in rare cases; try rename first, fallback to remove+rename.
        if fs::rename(&tmp_path, target).is_err() {
            let _ = fs::remove_file(target);
            fs::rename(&tmp_path, target)?;
        }
        Ok(())
    })();

    if let Err(source) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(CoreError::Io {
            context: format!("atomic write {}", target.display()),
            source,
        });
    }
    Ok(())
}

/// Formats byte counts concisely (e.g., `12.4 MB`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_id_blocks_bad_chars_and_reserved() {
        assert_eq!(
            sanitize_id("Aurora Borealis 4K!").unwrap(),
            "aurora-borealis-4k"
        );
        assert_eq!(sanitize_id("CON").unwrap(), "nw-con");
        assert!(sanitize_id("!!!").is_err());
    }

    #[test]
    fn sanitize_filename_strips_separators_and_traversal() {
        assert_eq!(
            sanitize_filename("../evil:name?.mp4").unwrap(),
            "_evil_name_.mp4"
        );
        assert!(sanitize_filename("..").is_err());
        assert_eq!(sanitize_filename("NUL.mp4").unwrap(), "_NUL.mp4");
    }

    #[test]
    fn join_safe_rejects_traversal() {
        let base = Path::new("C:\\cache");
        assert!(join_safe(base, "video.mp4").is_ok());
        assert!(join_safe(base, "../secret.txt").is_err());
        assert!(join_safe(base, "/abs/path.mp4").is_err());
    }

    #[test]
    fn format_bytes_readable() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }
}

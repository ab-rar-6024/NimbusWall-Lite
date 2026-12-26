//! HTTPS-only wallpaper catalogue manifest fetcher with strict size limits and retries.

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use nw_core::manifest::{parse_manifest, WallpaperManifest, MAX_MANIFEST_BYTES};
use nw_core::paths::atomic_write_bytes;

use crate::downloader::{download_to_vec, DownloadOptions};
use crate::{NetError, NetResult};

const DEFAULT_TIMEOUT_MS: i32 = 15_000;
const MAX_RETRIES: u32 = 2;

/// Fetches and validates a remote wallpaper catalogue JSON manifest.
/// Saves a local copy to `cache_path` for offline browsing.
pub fn fetch_manifest(
    url: &str,
    allow_http: bool,
    max_video_bytes: u64,
    cache_path: Option<&Path>,
    cancel: &AtomicBool,
) -> NetResult<WallpaperManifest> {
    let opts = DownloadOptions {
        allow_http,
        max_bytes: MAX_MANIFEST_BYTES as u64,
        timeout_ms: DEFAULT_TIMEOUT_MS,
        retries: MAX_RETRIES,
    };

    let bytes = download_to_vec(url, &opts, cancel)?;
    let raw = std::str::from_utf8(&bytes)
        .map_err(|e| NetError::Transport(format!("manifest is not valid UTF-8: {e}")))?;
    let manifest = parse_manifest(raw, allow_http, max_video_bytes)?;

    if let Some(path) = cache_path {
        let _ = atomic_write_bytes(path, raw.as_bytes());
    }
    Ok(manifest)
}

/// Loads the previously cached catalogue JSON for offline viewing.
pub fn load_cached_manifest(
    cache_path: &Path,
    allow_http: bool,
    max_video_bytes: u64,
) -> NetResult<WallpaperManifest> {
    let raw = fs::read_to_string(cache_path)
        .map_err(|e| NetError::Transport(format!("no cached catalogue available: {e}")))?;
    let manifest = parse_manifest(&raw, allow_http, max_video_bytes)?;
    Ok(manifest)
}

/// Simple bounded retry backoff helper.
#[allow(dead_code)]
pub(crate) fn retry_delay(attempt: u32) -> Duration {
    Duration::from_millis(400u64.saturating_mul(1u64 << attempt.min(3)))
}

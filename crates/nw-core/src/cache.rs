//! Streaming SHA-256 verification and LRU disk cache with corruption recovery.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::paths::{atomic_write_bytes, join_safe, normalized_video_ext, sanitize_id, AppPaths};
use crate::{unix_now_secs, CoreError, CoreResult};

const HASH_CHUNK_BYTES: usize = 64 * 1024; // 64 KB streaming buffer (never loads full video in RAM).

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheEntry {
    pub cache_key: String,
    pub wallpaper_id: String,
    pub title: String,
    pub file_name: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
    pub last_used_unix: u64,
    pub created_unix: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CacheIndex {
    #[serde(default)]
    entries: BTreeMap<String, CacheEntry>,
}

/// Manages cached video files on disk with SHA-256 verification and LRU eviction.
pub struct DiskCache {
    paths: AppPaths,
    index: CacheIndex,
}

/// Metadata supplied when ingesting a verified temporary download into the cache.
#[derive(Debug, Clone)]
pub struct IngestMeta {
    pub wallpaper_id: String,
    pub title: String,
    pub expected_sha256: String,
    pub ext_hint: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
}

impl DiskCache {
    pub fn open(paths: AppPaths) -> CoreResult<Self> {
        paths.ensure_dirs()?;
        let index = match fs::read_to_string(&paths.cache_index_file) {
            Ok(raw) => serde_json::from_str::<CacheIndex>(raw.trim_start_matches('\u{FEFF}'))
                .unwrap_or_else(|_| {
                    let backup = paths.cache_index_file.with_extension("json.corrupt");
                    let _ = fs::copy(&paths.cache_index_file, backup);
                    CacheIndex::default()
                }),
            Err(_) => CacheIndex::default(),
        };
        let mut cache = Self { paths, index };
        cache.verify_and_repair();
        Ok(cache)
    }

    pub fn save(&self) -> CoreResult<()> {
        let bytes = serde_json::to_vec_pretty(&self.index).map_err(|source| CoreError::Json {
            context: "serialize cache index".to_string(),
            source,
        })?;
        atomic_write_bytes(&self.paths.cache_index_file, &bytes)
    }

    /// Returns total bytes currently tracked in the cache index.
    pub fn usage_bytes(&self) -> u64 {
        self.index.entries.values().map(|e| e.size_bytes).sum()
    }

    pub fn entry_count(&self) -> usize {
        self.index.entries.len()
    }

    pub fn entries(&self) -> impl Iterator<Item = &CacheEntry> {
        self.index.entries.values()
    }

    /// Looks up a cached entry by exact SHA-256 (duplicate detection).
    pub fn find_by_sha256(&self, sha256: &str) -> Option<&CacheEntry> {
        let needle = sha256.trim().to_ascii_lowercase();
        self.index
            .entries
            .values()
            .find(|e| e.sha256 == needle && self.entry_path(e).is_some_and(|p| p.exists()))
    }

    pub fn get(&self, cache_key: &str) -> Option<&CacheEntry> {
        self.index.entries.get(cache_key)
    }

    pub fn resolve_path(&self, cache_key: &str) -> Option<PathBuf> {
        let entry = self.index.entries.get(cache_key)?;
        let path = self.entry_path(entry)?;
        path.exists().then_some(path)
    }

    fn entry_path(&self, entry: &CacheEntry) -> Option<PathBuf> {
        join_safe(&self.paths.videos_dir, &entry.file_name).ok()
    }

    /// Marks an entry as recently used and persists the index.
    pub fn touch(&mut self, cache_key: &str) -> CoreResult<()> {
        if let Some(entry) = self.index.entries.get_mut(cache_key) {
            entry.last_used_unix = unix_now_secs();
            self.save()?;
        }
        Ok(())
    }

    /// Verifies `tmp_path` size + SHA-256, deduplicates, moves atomically into cache,
    /// and evicts oldest non-protected entries to honor `limit_bytes`.
    pub fn ingest_verified_file(
        &mut self,
        tmp_path: &Path,
        meta: IngestMeta,
        max_file_bytes: u64,
        limit_bytes: u64,
        protected_key: Option<&str>,
    ) -> CoreResult<CacheEntry> {
        let file_meta = fs::metadata(tmp_path).map_err(|source| CoreError::Io {
            context: format!("stat temp download {}", tmp_path.display()),
            source,
        })?;
        let actual_size = file_meta.len();
        if actual_size == 0 || actual_size > max_file_bytes {
            let _ = fs::remove_file(tmp_path);
            return Err(CoreError::SizeLimitExceeded {
                actual: actual_size,
                limit: max_file_bytes,
            });
        }

        let expected = meta.expected_sha256.trim().to_ascii_lowercase();
        let actual_sha = compute_file_sha256(tmp_path)?;
        if actual_sha != expected {
            let _ = fs::remove_file(tmp_path);
            return Err(CoreError::ChecksumMismatch {
                expected,
                actual: actual_sha,
            });
        }

        // Deduplicate: if exact SHA-256 already exists on disk, reuse it.
        if let Some(existing) = self.find_by_sha256(&actual_sha).cloned() {
            let _ = fs::remove_file(tmp_path);
            let _ = self.touch(&existing.cache_key);
            return Ok(existing);
        }

        let safe_id = sanitize_id(&meta.wallpaper_id)?;
        let ext = normalized_video_ext(&meta.ext_hint);
        let short_hash = &actual_sha[..12];
        let cache_key = format!("{safe_id}-{short_hash}");
        let file_name = format!("{cache_key}.{ext}");
        let dest = join_safe(&self.paths.videos_dir, &file_name)?;

        if fs::rename(tmp_path, &dest).is_err() {
            fs::copy(tmp_path, &dest).map_err(|source| CoreError::Io {
                context: format!("copy verified video to {}", dest.display()),
                source,
            })?;
            let _ = fs::remove_file(tmp_path);
        }

        let now = unix_now_secs();
        let entry = CacheEntry {
            cache_key: cache_key.clone(),
            wallpaper_id: safe_id,
            title: meta.title,
            file_name,
            sha256: actual_sha,
            size_bytes: actual_size,
            width: meta.width,
            height: meta.height,
            fps: meta.fps,
            codec: meta.codec,
            last_used_unix: now,
            created_unix: now,
        };
        self.index.entries.insert(cache_key.clone(), entry.clone());
        let protect = protected_key.unwrap_or(&cache_key);
        let _ = self.evict_to_limit(limit_bytes, Some(protect));
        self.save()?;
        Ok(entry)
    }

    /// Removes least-recently-used entries until total usage <= `limit_bytes`.
    /// Never removes `protected_key` (the currently active wallpaper).
    pub fn evict_to_limit(&mut self, limit_bytes: u64, protected_key: Option<&str>) -> u64 {
        let mut usage = self.usage_bytes();
        if usage <= limit_bytes {
            return 0;
        }
        let mut candidates: Vec<(u64, String, u64)> = self
            .index
            .entries
            .values()
            .filter(|e| Some(e.cache_key.as_str()) != protected_key)
            .map(|e| (e.last_used_unix, e.cache_key.clone(), e.size_bytes))
            .collect();
        // Oldest last_used_unix first; tie-break by cache_key for determinism.
        candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        let mut removed_bytes = 0u64;
        for (_, key, size) in candidates {
            if usage <= limit_bytes {
                break;
            }
            if let Some(entry) = self.index.entries.remove(&key) {
                if let Some(path) = self.entry_path(&entry) {
                    let _ = fs::remove_file(path);
                }
                usage = usage.saturating_sub(size);
                removed_bytes = removed_bytes.saturating_add(size);
            }
        }
        let _ = self.save();
        removed_bytes
    }

    /// Deletes a single cached entry unless it matches `protected_key`. Returns bytes freed.
    pub fn remove_entry(&mut self, cache_key: &str, protected_key: Option<&str>) -> u64 {
        if Some(cache_key) == protected_key {
            return 0;
        }
        let Some(entry) = self.index.entries.remove(cache_key) else {
            return 0;
        };
        if let Some(path) = self.entry_path(&entry) {
            let _ = fs::remove_file(path);
        }
        let _ = self.save();
        entry.size_bytes
    }

    /// Deletes all cached videos except `protected_key`. Returns bytes freed.
    pub fn clear_all(&mut self, protected_key: Option<&str>) -> u64 {
        let freed = self.evict_to_limit(0, protected_key);
        // Also wipe stale temp files.
        if let Ok(read_dir) = fs::read_dir(&self.paths.tmp_dir) {
            for item in read_dir.flatten() {
                let _ = fs::remove_file(item.path());
            }
        }
        freed
    }

    /// Drops index entries whose backing files are missing or have mismatched size.
    pub fn verify_and_repair(&mut self) {
        let mut stale = Vec::new();
        for (key, entry) in &self.index.entries {
            let valid = self
                .entry_path(entry)
                .and_then(|p| fs::metadata(p).ok())
                .map(|m| m.is_file() && m.len() == entry.size_bytes)
                .unwrap_or(false);
            if !valid {
                stale.push(key.clone());
            }
        }
        let changed = !stale.is_empty();
        for key in stale {
            if let Some(entry) = self.index.entries.remove(&key) {
                if let Some(p) = self.entry_path(&entry) {
                    let _ = fs::remove_file(p);
                }
            }
        }
        if changed {
            let _ = self.save();
        }
    }
}

/// Computes SHA-256 hex digest of a file using a bounded 64 KB streaming buffer.
pub fn compute_file_sha256(path: &Path) -> CoreResult<String> {
    let mut file = File::open(path).map_err(|source| CoreError::Io {
        context: format!("open {} for sha256", path.display()),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; HASH_CHUNK_BYTES];
    loop {
        let read = file.read(&mut buf).map_err(|source| CoreError::Io {
            context: format!("read {} for sha256", path.display()),
            source,
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let digest = hasher.finalize();
    Ok(bytes_to_hex(&digest))
}

pub fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(tag: &str) -> AppPaths {
        let dir = std::env::temp_dir().join(format!("nw_cache_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        AppPaths::from_root(dir)
    }

    #[test]
    fn ingest_dedup_checksum_and_lru_eviction_protect_active() {
        let paths = temp_paths("lru");
        let mut cache = DiskCache::open(paths.clone()).unwrap();

        let data1 = vec![1u8; 1024];
        let tmp1 = paths.tmp_dir.join("a.part");
        fs::write(&tmp1, &data1).unwrap();
        let sha1 = compute_file_sha256(&tmp1).unwrap();
        let e1 = cache
            .ingest_verified_file(
                &tmp1,
                IngestMeta {
                    wallpaper_id: "one".into(),
                    title: "One".into(),
                    expected_sha256: sha1.clone(),
                    ext_hint: "mp4".into(),
                    width: 1920,
                    height: 1080,
                    fps: 24.0,
                    codec: "h264".into(),
                },
                10_000,
                10_000,
                None,
            )
            .unwrap();

        // Duplicate SHA-256 reuses existing entry.
        let tmp_dup = paths.tmp_dir.join("dup.part");
        fs::write(&tmp_dup, &data1).unwrap();
        let dup = cache
            .ingest_verified_file(
                &tmp_dup,
                IngestMeta {
                    wallpaper_id: "one-copy".into(),
                    title: "One Copy".into(),
                    expected_sha256: sha1,
                    ext_hint: "mp4".into(),
                    width: 1920,
                    height: 1080,
                    fps: 24.0,
                    codec: "h264".into(),
                },
                10_000,
                10_000,
                None,
            )
            .unwrap();
        assert_eq!(dup.cache_key, e1.cache_key);
        assert_eq!(cache.entry_count(), 1);

        // Ingest second file with limit smaller than both; protect e1.
        let data2 = vec![2u8; 1024];
        let tmp2 = paths.tmp_dir.join("b.part");
        fs::write(&tmp2, &data2).unwrap();
        let sha2 = compute_file_sha256(&tmp2).unwrap();
        let e2 = cache
            .ingest_verified_file(
                &tmp2,
                IngestMeta {
                    wallpaper_id: "two".into(),
                    title: "Two".into(),
                    expected_sha256: sha2,
                    ext_hint: "mp4".into(),
                    width: 1920,
                    height: 1080,
                    fps: 24.0,
                    codec: "h264".into(),
                },
                10_000,
                1500,
                Some(&e1.cache_key),
            )
            .unwrap();

        // e1 is protected so e2 gets evicted even though e2 is newer.
        assert!(cache.resolve_path(&e1.cache_key).is_some());
        assert!(cache.resolve_path(&e2.cache_key).is_none());
        let _ = fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn bad_checksum_is_rejected_and_deleted() {
        let paths = temp_paths("badsha");
        let mut cache = DiskCache::open(paths.clone()).unwrap();
        let tmp = paths.tmp_dir.join("bad.part");
        fs::write(&tmp, b"corrupt bytes").unwrap();

        let res = cache.ingest_verified_file(
            &tmp,
            IngestMeta {
                wallpaper_id: "bad".into(),
                title: "Bad".into(),
                expected_sha256: "0".repeat(64),
                ext_hint: "mp4".into(),
                width: 1920,
                height: 1080,
                fps: 24.0,
                codec: "h264".into(),
            },
            10_000,
            10_000,
            None,
        );
        assert!(matches!(res, Err(CoreError::ChecksumMismatch { .. })));
        assert!(!tmp.exists());
        let _ = fs::remove_dir_all(&paths.data_dir);
    }

    #[test]
    fn corruption_recovery_drops_missing_files() {
        let paths = temp_paths("repair");
        let mut cache = DiskCache::open(paths.clone()).unwrap();
        let tmp = paths.tmp_dir.join("x.part");
        fs::write(&tmp, b"hello world").unwrap();
        let sha = compute_file_sha256(&tmp).unwrap();
        let entry = cache
            .ingest_verified_file(
                &tmp,
                IngestMeta {
                    wallpaper_id: "x".into(),
                    title: "X".into(),
                    expected_sha256: sha,
                    ext_hint: "mp4".into(),
                    width: 1280,
                    height: 720,
                    fps: 30.0,
                    codec: "h264".into(),
                },
                10_000,
                10_000,
                None,
            )
            .unwrap();
        let p = cache.resolve_path(&entry.cache_key).unwrap();
        fs::remove_file(p).unwrap();

        let reopened = DiskCache::open(paths.clone()).unwrap();
        assert_eq!(reopened.entry_count(), 0);
        let _ = fs::remove_dir_all(&paths.data_dir);
    }
}

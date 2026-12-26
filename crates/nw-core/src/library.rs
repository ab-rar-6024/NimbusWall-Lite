//! Local wallpaper library metadata with associated optimized variants.
//! Removing an entry never deletes the source video.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::budget::estimated_cost_score;
use crate::config::PerformanceMode;
use crate::paths::{atomic_write_bytes, is_supported_video_path, sanitize_id};
use crate::{unix_now_secs, CoreError, CoreResult};
use sha2::{Digest, Sha256};

/// A pre-encoded optimized variant linked to an original local wallpaper.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalVariant {
    pub label: String,
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
    pub file_size_bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub profile: String,
    #[serde(default = "default_true")]
    pub hw_compatible: bool,
}

fn default_true() -> bool {
    true
}

/// Result of resolving which file to play for a local wallpaper under the active mode.
#[derive(Debug, Clone)]
pub struct ResolvedLocalMedia {
    pub path: String,
    pub label: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub codec: Option<String>,
    pub is_optimized_variant: bool,
    pub exceeds_profile: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalWallpaper {
    pub id: String,
    pub title: String,
    pub path: String,
    pub file_size_bytes: u64,
    pub extension: String,
    pub added_unix: u64,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub fps: Option<f64>,
    #[serde(default)]
    pub duration_secs: Option<f64>,
    #[serde(default)]
    pub codec: Option<String>,
    /// Universal fast content fingerprint (SHA-256 of size + head 1 MB + tail 1 MB).
    #[serde(default)]
    pub source_fingerprint: Option<String>,
    #[serde(default)]
    pub variants: Vec<LocalVariant>,
}

/// Computes a fast, deterministic content fingerprint for any video file
/// without loading the entire video into RAM.
pub fn compute_source_fingerprint(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut hasher = Sha256::new();
    hasher.update(len.to_le_bytes());
    let chunk_cap = 1024 * 1024usize;
    let mut buf = vec![0u8; chunk_cap.min(len as usize).max(1)];
    if len > 0 {
        let n = f.read(&mut buf).ok()?;
        hasher.update(&buf[..n]);
        if len > (chunk_cap as u64) * 2 {
            let _ = f.seek(SeekFrom::End(-(chunk_cap as i64)));
            let n2 = f.read(&mut buf).ok()?;
            hasher.update(&buf[..n2]);
        }
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    Some(hex)
}

/// Returns a comparable hardware cost score for ranking local variants (lower = lighter).
pub fn variant_cost_score(v: &LocalVariant) -> u64 {
    estimated_cost_score(v.width, v.height, v.fps, &v.codec)
}

/// Loads `variants_meta.json` from a variant folder matching `entry`'s id or stem.
/// Universal for any wallpaper — zero hardcoded wallpaper names.
pub fn auto_discover_variants(entry: &LocalWallpaper, variants_root: &Path) -> Vec<LocalVariant> {
    if !variants_root.is_dir() {
        return Vec::new();
    }
    let stem_slug = Path::new(&entry.path)
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| sanitize_id(s).ok())
        .unwrap_or_default();
    let mut candidates = vec![variants_root.join(&entry.id)];
    if !stem_slug.is_empty() && stem_slug != entry.id {
        candidates.push(variants_root.join(&stem_slug));
    }
    // Also check any folder whose slug starts with the sanitized stem (e.g. `samurai-vs-dragon`).
    if let Ok(rd) = fs::read_dir(variants_root) {
        for item in rd.flatten() {
            let p = item.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    let norm = name.to_ascii_lowercase();
                    if (!stem_slug.is_empty()
                        && (norm == stem_slug || stem_slug.starts_with(&norm)))
                        && !candidates.iter().any(|c| c == &p)
                    {
                        candidates.push(p);
                    }
                }
            }
        }
    }
    for dir in candidates {
        let meta_path = dir.join("variants_meta.json");
        if let Ok(raw) = fs::read_to_string(&meta_path) {
            if let Ok(list) =
                serde_json::from_str::<Vec<LocalVariant>>(raw.trim_start_matches('\u{FEFF}'))
            {
                let valid: Vec<LocalVariant> = list
                    .into_iter()
                    .filter(|v| v.hw_compatible && Path::new(&v.path).exists())
                    .collect();
                if !valid.is_empty() {
                    return valid;
                }
            }
        }
    }
    Vec::new()
}

/// Selects the most appropriate local file (original or optimized variant) for the active
/// `PerformanceMode`, display height, battery state, and explicit original-override flag.
///
/// v1.2.1 Policy:
/// - `UltraEco`:       <= 800p,  <= 15 FPS (prefers HEVC)
/// - `Eco`:            <= native display height, <= 15 FPS (prefers HEVC)
/// - `AutoEfficiency`: <= native display height, <= 24 FPS (<= 15 FPS on battery; prefers HEVC)
/// - `Balanced`:       <= native display height, <= 30 FPS (prefers HEVC)
/// - `Quality`:        <= 1600p, <= 30 FPS (prefers HEVC)
/// - `Ultra`:          original file up to 4K60
pub fn select_local_variant(
    entry: &LocalWallpaper,
    mode: PerformanceMode,
    display_height: u32,
    on_battery: bool,
    allow_original_override: bool,
) -> ResolvedLocalMedia {
    let orig = ResolvedLocalMedia {
        path: entry.path.clone(),
        label: "Original".to_string(),
        width: entry.width,
        height: entry.height,
        fps: entry.fps,
        codec: entry.codec.clone(),
        is_optimized_variant: false,
        exceeds_profile: false,
    };

    if mode.is_original_fidelity() || allow_original_override {
        return orig;
    }

    let native_h = display_height.max(720);
    let (max_h, max_fps): (u32, f64) = match mode {
        PerformanceMode::OriginalFidelity => return orig,
        PerformanceMode::UltraEco => (800, 12.0),
        PerformanceMode::Eco => (native_h, 15.0),
        PerformanceMode::AutoEfficiency => {
            if on_battery {
                (800.min(native_h), 12.0)
            } else {
                (native_h, 24.0)
            }
        }
        PerformanceMode::Balanced => (native_h, 30.0),
        PerformanceMode::Quality => (1600.max(native_h), 30.0),
        // Ultra requests highest quality, but still reports `exceeds_profile` when
        // unoptimized 4K exceeds typical strict budgets unless Unlimited override is set.
        PerformanceMode::Ultra => {
            let orig_h = entry.height.unwrap_or(0);
            return ResolvedLocalMedia {
                exceeds_profile: orig_h >= 2160,
                ..orig
            };
        }
    };

    let best = entry
        .variants
        .iter()
        .filter(|v| v.hw_compatible && Path::new(&v.path).exists())
        .min_by_key(|v| {
            let over_res = u8::from(v.height > max_h);
            let over_fps = u8::from(v.fps > max_fps + 0.5);
            let res_diff = max_h.abs_diff(v.height);
            let fps_diff = ((max_fps - v.fps).abs() * 10.0).round() as u32;
            let codec_rank = codec_efficiency_rank(&v.codec);
            (
                over_res,
                over_fps,
                res_diff,
                fps_diff,
                codec_rank,
                v.file_size_bytes,
            )
        });

    if let Some(v) = best {
        // Choose optimized variant whenever it fits better than the original!
        let orig_h = entry.height.unwrap_or(0);
        let orig_fps = entry.fps.unwrap_or(0.0);
        let orig_exceeds = orig_h > max_h || orig_fps > max_fps + 0.5;
        let v_fits = v.height <= max_h && v.fps <= max_fps + 0.5;
        let v_lighter = v.height < orig_h
            || (v.height == orig_h && v.fps < orig_fps)
            || (v.codec.eq_ignore_ascii_case("hevc")
                && !entry
                    .codec
                    .as_deref()
                    .unwrap_or("")
                    .eq_ignore_ascii_case("hevc"));
        if v_fits || orig_exceeds || v_lighter {
            return ResolvedLocalMedia {
                path: v.path.clone(),
                label: v.label.clone(),
                width: Some(v.width),
                height: Some(v.height),
                fps: Some(v.fps),
                codec: Some(v.codec.clone()),
                is_optimized_variant: true,
                exceeds_profile: !v_fits,
            };
        }
    }

    let orig_h = entry.height.unwrap_or(0);
    let orig_fps = entry.fps.unwrap_or(0.0);
    ResolvedLocalMedia {
        exceeds_profile: orig_h > max_h || orig_fps > max_fps + 0.5,
        ..orig
    }
}

fn codec_efficiency_rank(codec: &str) -> u8 {
    let lower = codec.to_ascii_lowercase();
    if lower.contains("hevc") || lower.contains("265") || lower.contains("hvc1") {
        0
    } else if lower.contains("av1") {
        1
    } else if lower.contains("264") || lower.contains("avc") {
        2
    } else {
        3
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LocalLibrary {
    #[serde(default)]
    pub entries: Vec<LocalWallpaper>,
}

impl LocalLibrary {
    pub fn load_or_empty(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(raw.trim_start_matches('\u{FEFF}')).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save_atomic(&self, path: &Path) -> CoreResult<()> {
        let data = serde_json::to_vec_pretty(self).map_err(|source| CoreError::Json {
            context: "serialize local library".to_string(),
            source,
        })?;
        atomic_write_bytes(path, &data)
    }

    /// Adds a local video file reference without copying or moving the file.
    pub fn import_file(&mut self, file_path: &Path) -> CoreResult<LocalWallpaper> {
        if !file_path.exists() {
            return Err(CoreError::NotFound(file_path.display().to_string()));
        }
        if !is_supported_video_path(file_path) {
            return Err(CoreError::Validation(format!(
                "unsupported video container: {}",
                file_path.display()
            )));
        }
        let path_str = file_path.to_string_lossy().to_string();
        if let Some(existing) = self
            .entries
            .iter()
            .find(|e| e.path.eq_ignore_ascii_case(&path_str))
        {
            return Ok(existing.clone());
        }

        let meta = fs::metadata(file_path).map_err(|source| CoreError::Io {
            context: format!("stat local video {}", file_path.display()),
            source,
        })?;
        let stem = file_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("wallpaper");
        let ext = file_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mp4")
            .to_ascii_lowercase();
        let base_id = sanitize_id(stem).unwrap_or_else(|_| "local-video".to_string());
        let id = format!("{base_id}-{:x}", unix_now_secs() & 0xffff_ffff);

        let entry = LocalWallpaper {
            id,
            title: stem.replace(['_', '-'], " "),
            path: path_str,
            file_size_bytes: meta.len(),
            extension: ext,
            added_unix: unix_now_secs(),
            width: None,
            height: None,
            fps: None,
            duration_secs: None,
            codec: None,
            source_fingerprint: compute_source_fingerprint(file_path),
            variants: Vec::new(),
        };
        self.entries.push(entry.clone());
        Ok(entry)
    }

    /// Removes a library entry ONLY. Does NOT delete the source file from disk.
    pub fn remove_entry(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_and_remove_preserves_source_file() {
        let dir = std::env::temp_dir().join(format!("nw_lib_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let vid = dir.join("Ocean_Wave.mp4");
        fs::write(&vid, b"dummy video payload").unwrap();

        let mut lib = LocalLibrary::default();
        let entry = lib.import_file(&vid).unwrap();
        assert_eq!(lib.entries.len(), 1);
        assert!(lib.remove_entry(&entry.id));
        assert!(lib.entries.is_empty());
        assert!(vid.exists(), "source file must remain on disk");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_variant_selection_follows_v121_policy() {
        let dir = std::env::temp_dir().join(format!("nw_var_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let touch = |name: &str| {
            let p = dir.join(name);
            fs::write(&p, b"x").unwrap();
            p.to_string_lossy().to_string()
        };
        let mk = |label: &str, name: &str, w, h, fps, codec: &str, sz| LocalVariant {
            label: label.to_string(),
            path: touch(name),
            width: w,
            height: h,
            fps,
            codec: codec.to_string(),
            file_size_bytes: sz,
            sha256: "0".repeat(64),
            profile: String::new(),
            hw_compatible: true,
        };
        let entry = LocalWallpaper {
            id: "samurai".to_string(),
            title: "Samurai".to_string(),
            path: touch("orig.mp4"),
            file_size_bytes: 37_000_000,
            extension: "mp4".to_string(),
            added_unix: 0,
            width: Some(3840),
            height: Some(2160),
            fps: Some(60.0),
            duration_secs: Some(25.0),
            codec: Some("H.264".to_string()),
            source_fingerprint: None,
            variants: vec![
                mk(
                    "800p15 H264",
                    "800_h264.mp4",
                    1280,
                    800,
                    15.0,
                    "H.264",
                    3_000_000,
                ),
                mk(
                    "800p15 HEVC",
                    "800_hevc.mp4",
                    1280,
                    800,
                    15.0,
                    "HEVC",
                    2_000_000,
                ),
                mk(
                    "1200p15 HEVC",
                    "1200_15.mp4",
                    1920,
                    1200,
                    15.0,
                    "HEVC",
                    3_500_000,
                ),
                mk(
                    "1200p24 HEVC",
                    "1200_24.mp4",
                    1920,
                    1200,
                    24.0,
                    "HEVC",
                    4_500_000,
                ),
                mk(
                    "1200p30 HEVC",
                    "1200_30.mp4",
                    1920,
                    1200,
                    30.0,
                    "HEVC",
                    5_500_000,
                ),
                mk(
                    "4K24 HEVC",
                    "4k_24.mp4",
                    3840,
                    2160,
                    24.0,
                    "HEVC",
                    12_000_000,
                ),
            ],
        };

        let ueco = select_local_variant(&entry, PerformanceMode::UltraEco, 1200, false, false);
        assert_eq!(ueco.label, "800p15 HEVC");
        assert!(ueco.is_optimized_variant);

        let eco = select_local_variant(&entry, PerformanceMode::Eco, 1200, false, false);
        assert_eq!(eco.label, "1200p15 HEVC");

        let auto_ac =
            select_local_variant(&entry, PerformanceMode::AutoEfficiency, 1200, false, false);
        assert_eq!(auto_ac.label, "1200p24 HEVC");

        let auto_bat =
            select_local_variant(&entry, PerformanceMode::AutoEfficiency, 1200, true, false);
        assert_eq!(auto_bat.label, "800p15 HEVC");

        let bal = select_local_variant(&entry, PerformanceMode::Balanced, 1200, false, false);
        assert_eq!(bal.label, "1200p30 HEVC");

        let ultra = select_local_variant(&entry, PerformanceMode::Ultra, 1200, false, false);
        assert!(!ultra.is_optimized_variant);
        assert_eq!(ultra.label, "Original");
        assert!(ultra.exceeds_profile);

        let ov = select_local_variant(&entry, PerformanceMode::AutoEfficiency, 1200, false, true);
        assert!(!ov.is_optimized_variant);

        // Universal fingerprint is deterministic for identical content.
        let fp1 = compute_source_fingerprint(&dir.join("orig.mp4"));
        let fp2 = compute_source_fingerprint(&dir.join("orig.mp4"));
        assert!(fp1.is_some());
        assert_eq!(fp1, fp2);

        let _ = fs::remove_dir_all(&dir);
    }
}

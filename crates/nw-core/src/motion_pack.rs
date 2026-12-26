//! Safe experimental Nimbus Motion Pack (`.nwp`) manifest validator.
//!
//! A motion pack animates small targeted regions (glows, floating particles, light pulses,
//! drifting fog) over a single high-resolution static background — eliminating full-frame
//! video decoding entirely (`0.00%` Video Decode & `0.00%` Video Processing).
//!
//! Security rules:
//! - Strict JSON validation only; zero scripts, zero executable code.
//! - Rejects path traversal (`..`, `/`, `\`, `:`), oversized assets, and excessive regions.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::manifest::validate_sha256_hex;
use crate::paths::sanitize_id;
use crate::{CoreError, CoreResult};

pub const MAX_MOTION_REGIONS: usize = 32;
pub const MAX_PACK_ASSET_BYTES: u64 = 10 * 1024 * 1024; // 10 MB

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionEffectKind {
    GlowPulse,
    Particles,
    FogDrift,
    LightBeam,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MotionRegion {
    pub id: String,
    pub kind: MotionEffectKind,
    /// Normalized coordinates in `[0.0, 1.0]`.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// RGB hex string (e.g., `"#39C95A"` or `"#E879F9"`).
    pub color_hex: String,
    #[serde(default = "default_intensity")]
    pub intensity: f32,
    #[serde(default = "default_speed")]
    pub speed: f32,
    #[serde(default = "default_count")]
    pub count: u32,
}

fn default_intensity() -> f32 {
    0.55
}
fn default_speed() -> f32 {
    1.0
}
fn default_count() -> u32 {
    12
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MotionPackManifest {
    #[serde(default = "default_schema")]
    pub schema_version: u32,
    pub id: String,
    pub title: String,
    /// Safe relative filename inside the pack directory (no path separators or `..`).
    pub background_file: String,
    #[serde(default)]
    pub background_sha256: Option<String>,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default)]
    pub regions: Vec<MotionRegion>,
    #[serde(default)]
    pub static_fallback: bool,
}

fn default_schema() -> u32 {
    1
}
fn default_fps() -> u32 {
    12
}

/// Validates a relative pack filename against path traversal and unsafe characters.
pub fn validate_pack_filename(name: &str) -> CoreResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(CoreError::Validation(format!(
            "unsafe motion pack asset filename: '{name}'"
        )));
    }
    let lower = trimmed.to_ascii_lowercase();
    let allowed = lower.ends_with(".jpg") || lower.ends_with(".jpeg") || lower.ends_with(".png");
    if !allowed {
        return Err(CoreError::Validation(format!(
            "motion pack background must be .jpg/.png: '{name}'"
        )));
    }
    Ok(trimmed.to_string())
}

/// Parses and validates a `.nwp` / `manifest.json` motion pack descriptor.
pub fn parse_motion_pack(raw: &str) -> CoreResult<MotionPackManifest> {
    let mut m: MotionPackManifest = serde_json::from_str(raw.trim_start_matches('\u{FEFF}'))
        .map_err(|source| CoreError::Json {
            context: "parse motion pack".to_string(),
            source,
        })?;
    m.id = sanitize_id(&m.id)?;
    m.background_file = validate_pack_filename(&m.background_file)?;
    if let Some(ref sha) = m.background_sha256 {
        m.background_sha256 = Some(validate_sha256_hex(sha)?);
    }
    m.fps = m.fps.clamp(1, 30);
    if m.regions.len() > MAX_MOTION_REGIONS {
        return Err(CoreError::Validation(format!(
            "motion pack exceeds max {MAX_MOTION_REGIONS} regions"
        )));
    }
    for r in &mut m.regions {
        r.x = r.x.clamp(0.0, 1.0);
        r.y = r.y.clamp(0.0, 1.0);
        r.width = r.width.clamp(0.01, 1.0);
        r.height = r.height.clamp(0.01, 1.0);
        r.intensity = r.intensity.clamp(0.0, 1.0);
        r.speed = r.speed.clamp(0.1, 4.0);
        r.count = r.count.clamp(1, 48);
    }
    Ok(m)
}

/// Loads a motion pack manifest from disk and verifies the background asset size.
pub fn load_motion_pack_dir(dir: &Path) -> CoreResult<(MotionPackManifest, std::path::PathBuf)> {
    let manifest_path = dir.join("manifest.json");
    let raw = fs::read_to_string(&manifest_path).map_err(|source| CoreError::Io {
        context: format!("read motion pack {}", manifest_path.display()),
        source,
    })?;
    let manifest = parse_motion_pack(&raw)?;
    let bg_path = dir.join(&manifest.background_file);
    let meta = fs::metadata(&bg_path).map_err(|source| CoreError::Io {
        context: format!("stat motion pack background {}", bg_path.display()),
        source,
    })?;
    if meta.len() > MAX_PACK_ASSET_BYTES {
        return Err(CoreError::SizeLimitExceeded {
            actual: meta.len(),
            limit: MAX_PACK_ASSET_BYTES,
        });
    }
    Ok((manifest, bg_path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_and_scripts() {
        assert!(validate_pack_filename("../evil.jpg").is_err());
        assert!(validate_pack_filename("script.js").is_err());
        assert!(validate_pack_filename("C:\\bg.png").is_err());
        assert!(validate_pack_filename("background.jpg").is_ok());
    }

    #[test]
    fn parses_valid_motion_pack() {
        let json = r##"{
            "id": "samurai-glow",
            "title": "Samurai Selective Glow",
            "background_file": "background.jpg",
            "fps": 12,
            "regions": [
                { "id": "eyes", "kind": "glow_pulse", "x": 0.34, "y": 0.25, "width": 0.08, "height": 0.06, "color_hex": "#E879F9", "intensity": 0.7, "speed": 1.2 },
                { "id": "embers", "kind": "particles", "x": 0.1, "y": 0.1, "width": 0.8, "height": 0.8, "color_hex": "#39C95A", "count": 16 }
            ]
        }"##;
        let m = parse_motion_pack(json).unwrap();
        assert_eq!(m.id, "samurai-glow");
        assert_eq!(m.regions.len(), 2);
        assert_eq!(m.fps, 12);
    }
}

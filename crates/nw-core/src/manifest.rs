//! Cloud wallpaper catalogue manifest schema, URL safety validation, and variant selection.

use serde::{Deserialize, Serialize};

use crate::config::{PerformanceMode, VideoQuality};
use crate::paths::sanitize_id;
use crate::{CoreError, CoreResult};

pub const MAX_MANIFEST_BYTES: usize = 2 * 1024 * 1024; // 2 MB

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WallpaperManifest {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub wallpapers: Vec<WallpaperItem>,
}

fn default_schema_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WallpaperItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    pub video_url: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
    #[serde(default)]
    pub duration_secs: f64,
    pub file_size_bytes: u64,
    pub sha256: String,
    #[serde(default)]
    pub variants: Vec<QualityVariant>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub license: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QualityVariant {
    #[serde(default)]
    pub label: String,
    pub video_url: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
    pub file_size_bytes: u64,
    pub sha256: String,
}

/// Selected downloadable media source after applying mode/quality/display rules.
#[derive(Debug, Clone)]
pub struct SelectedVariant {
    pub label: String,
    pub video_url: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
    pub file_size_bytes: u64,
    pub sha256: String,
    pub is_fallback: bool,
    /// Human-readable status note (e.g., warns when Auto/Eco falls back to original 4K).
    pub selection_note: String,
}

/// Validates a remote URL. HTTPS is required unless `allow_http` is explicitly enabled.
/// Rejects embedded credentials, control characters, empty hosts, and unsafe schemes.
pub fn validate_remote_url(raw: &str, allow_http: bool) -> CoreResult<String> {
    let url = raw.trim();
    if url.is_empty() {
        return Err(CoreError::Validation("URL is empty".to_string()));
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(CoreError::Validation(format!(
            "URL contains whitespace or control characters: '{url}'"
        )));
    }
    let lower = url.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if allow_http {
        lower
            .strip_prefix("http://")
            .ok_or_else(|| CoreError::Validation(format!("unsupported URL scheme: '{url}'")))?
    } else {
        return Err(CoreError::Validation(format!(
            "HTTPS is required for remote URL: '{url}'"
        )));
    };

    let authority = rest.split('/').next().unwrap_or("");
    let authority = authority.split('?').next().unwrap_or("");
    let authority = authority.split('#').next().unwrap_or("");
    if authority.is_empty() {
        return Err(CoreError::Validation(format!("URL missing host: '{url}'")));
    }
    if authority.contains('@') {
        return Err(CoreError::Validation(format!(
            "URL must not contain embedded credentials: '{url}'"
        )));
    }
    Ok(url.to_string())
}

/// Validates a SHA-256 hex digest string (64 ASCII hex digits) and returns lowercase.
pub fn validate_sha256_hex(raw: &str) -> CoreResult<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::Validation(format!(
            "invalid SHA-256 hex digest: '{raw}'"
        )));
    }
    Ok(trimmed)
}

/// Parses and validates a catalogue JSON document.
pub fn parse_manifest(
    raw: &str,
    allow_http: bool,
    max_file_bytes: u64,
) -> CoreResult<WallpaperManifest> {
    if raw.len() > MAX_MANIFEST_BYTES {
        return Err(CoreError::SizeLimitExceeded {
            actual: raw.len() as u64,
            limit: MAX_MANIFEST_BYTES as u64,
        });
    }
    let raw = raw.trim_start_matches('\u{FEFF}');
    let mut manifest: WallpaperManifest =
        serde_json::from_str(raw).map_err(|source| CoreError::Json {
            context: "parse wallpaper manifest".to_string(),
            source,
        })?;

    for item in &mut manifest.wallpapers {
        item.id = sanitize_id(&item.id)?;
        if item.title.trim().is_empty() {
            return Err(CoreError::Validation(format!(
                "wallpaper '{}' has empty title",
                item.id
            )));
        }
        item.video_url = validate_remote_url(&item.video_url, allow_http)?;
        if let Some(ref thumb) = item.thumbnail_url {
            if !thumb.trim().is_empty() {
                item.thumbnail_url = Some(validate_remote_url(thumb, allow_http)?);
            } else {
                item.thumbnail_url = None;
            }
        }
        item.sha256 = validate_sha256_hex(&item.sha256)?;
        validate_media_specs(
            &item.id,
            item.width,
            item.height,
            item.fps,
            item.file_size_bytes,
            max_file_bytes,
        )?;
        for v in &mut item.variants {
            v.video_url = validate_remote_url(&v.video_url, allow_http)?;
            v.sha256 = validate_sha256_hex(&v.sha256)?;
            validate_media_specs(
                &item.id,
                v.width,
                v.height,
                v.fps,
                v.file_size_bytes,
                max_file_bytes,
            )?;
        }
    }
    Ok(manifest)
}

fn validate_media_specs(
    id: &str,
    width: u32,
    height: u32,
    fps: f64,
    size_bytes: u64,
    max_file_bytes: u64,
) -> CoreResult<()> {
    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return Err(CoreError::Validation(format!(
            "wallpaper '{id}' has invalid resolution {width}x{height}"
        )));
    }
    if !fps.is_finite() || fps <= 0.0 || fps > 120.0 {
        return Err(CoreError::Validation(format!(
            "wallpaper '{id}' has invalid fps {fps}"
        )));
    }
    if size_bytes == 0 {
        return Err(CoreError::Validation(format!(
            "wallpaper '{id}' has zero file size"
        )));
    }
    if size_bytes > max_file_bytes {
        return Err(CoreError::SizeLimitExceeded {
            actual: size_bytes,
            limit: max_file_bytes,
        });
    }
    Ok(())
}

/// Runtime codec availability hints passed into variant selection.
#[derive(Debug, Clone, Copy)]
pub struct CodecHints {
    pub hevc_dxva: bool,
    pub av1_dxva: bool,
    pub on_battery: bool,
}

impl Default for CodecHints {
    fn default() -> Self {
        Self {
            hevc_dxva: true,
            av1_dxva: true,
            on_battery: false,
        }
    }
}

/// Selects the best encoded variant for the given performance mode, quality override,
/// and display resolution. Prefers matching encoded variants rather than upscaling.
pub fn select_best_variant(
    item: &WallpaperItem,
    mode: PerformanceMode,
    quality: VideoQuality,
    display_height: u32,
) -> SelectedVariant {
    select_best_variant_with_hints(item, mode, quality, display_height, CodecHints::default())
}

/// Codec- and battery-aware variant selection.
/// - For 4K, prefers **HEVC 24 FPS** when available, **AV1** as alternative, **H.264** fallback.
/// - For `VideoQuality::Native`, caps at detected `display_height` to avoid wasteful 4K decode.
/// - For `PerformanceMode::AutoEfficiency`, steps down on battery to conserve power.
pub fn select_best_variant_with_hints(
    item: &WallpaperItem,
    mode: PerformanceMode,
    quality: VideoQuality,
    display_height: u32,
    hints: CodecHints,
) -> SelectedVariant {
    let display_cap = display_height.max(720);
    let target_max_height = match quality {
        VideoQuality::Native => display_cap,
        VideoQuality::Auto => match mode {
            PerformanceMode::UltraEco => 800.min(display_cap),
            PerformanceMode::AutoEfficiency => {
                if hints.on_battery {
                    800.min(display_cap)
                } else {
                    display_cap
                }
            }
            PerformanceMode::Eco => 800.min(display_cap),
            PerformanceMode::Balanced => display_cap.min(2160),
            PerformanceMode::OriginalFidelity
            | PerformanceMode::Quality
            | PerformanceMode::Ultra => mode.target_max_height(),
        },
        explicit => explicit.max_height().unwrap_or(display_cap),
    };
    let target_fps = if (mode == PerformanceMode::AutoEfficiency && hints.on_battery)
        || mode == PerformanceMode::UltraEco
    {
        15.0
    } else {
        mode.preferred_fps()
    };

    let mut candidates: Vec<SelectedVariant> = Vec::with_capacity(item.variants.len() + 1);
    candidates.push(SelectedVariant {
        label: format!("{}p {}fps", item.height, item.fps.round() as u32),
        video_url: item.video_url.clone(),
        width: item.width,
        height: item.height,
        fps: item.fps,
        codec: item.codec.clone(),
        file_size_bytes: item.file_size_bytes,
        sha256: item.sha256.clone(),
        is_fallback: false,
        selection_note: String::new(),
    });
    for v in &item.variants {
        let label = if v.label.trim().is_empty() {
            format!("{}p {}fps", v.height, v.fps.round() as u32)
        } else {
            v.label.clone()
        };
        candidates.push(SelectedVariant {
            label,
            video_url: v.video_url.clone(),
            width: v.width,
            height: v.height,
            fps: v.fps,
            codec: v.codec.clone(),
            file_size_bytes: v.file_size_bytes,
            sha256: v.sha256.clone(),
            is_fallback: false,
            selection_note: String::new(),
        });
    }

    let best_idx = candidates
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            score_variant(a, target_max_height, target_fps, hints).cmp(&score_variant(
                b,
                target_max_height,
                target_fps,
                hints,
            ))
        })
        .map(|(idx, _)| idx)
        .unwrap_or(0);

    let mut chosen = candidates.swap_remove(best_idx);
    let exact_res = chosen.height <= target_max_height;
    let exact_fps = chosen.fps <= target_fps + 0.5;
    chosen.is_fallback = !(exact_res && exact_fps);
    chosen.selection_note = if chosen.height >= 2160 && target_max_height < 2160 {
        "Original 4K video — optimized variant unavailable.".to_string()
    } else if chosen.is_fallback {
        format!(
            "Closest available: {}×{} @ {:.0} FPS ({})",
            chosen.width,
            chosen.height,
            chosen.fps,
            chosen.codec.to_ascii_uppercase()
        )
    } else {
        format!(
            "Optimized match: {}×{} @ {:.0} FPS ({})",
            chosen.width,
            chosen.height,
            chosen.fps,
            chosen.codec.to_ascii_uppercase()
        )
    };
    chosen
}

fn codec_rank(codec: &str, hints: CodecHints) -> u8 {
    let lower = codec.to_ascii_lowercase();
    if lower.contains("hevc") || lower.contains("265") || lower.contains("hvc1") {
        if hints.hevc_dxva {
            0
        } else {
            3
        }
    } else if lower.contains("av1") {
        if hints.av1_dxva {
            1
        } else {
            4
        }
    } else if lower.contains("264") || lower.contains("avc") {
        2
    } else {
        5
    }
}

fn score_variant(
    v: &SelectedVariant,
    target_max_h: u32,
    target_fps: f64,
    hints: CodecHints,
) -> (u8, u32, u32, u8, u64) {
    let over_res = u8::from(v.height > target_max_h);
    let res_penalty = target_max_h.abs_diff(v.height);
    let fps_penalty =
        (v.fps - target_fps).abs().round() as u32 + if v.fps > target_fps + 0.5 { 20 } else { 0 };
    let c_rank = codec_rank(&v.codec, hints);
    (
        over_res,
        res_penalty,
        fps_penalty,
        c_rank,
        v.file_size_bytes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH_A: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const HASH_B: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

    #[test]
    fn url_validation_enforces_https_and_rejects_abuse() {
        assert!(validate_remote_url(
            "https://example.supabase.co/storage/v1/object/public/w/a.mp4",
            false
        )
        .is_ok());
        assert!(validate_remote_url("http://example.com/a.mp4", false).is_err());
        assert!(validate_remote_url("http://127.0.0.1:8080/a.mp4", true).is_ok());
        assert!(validate_remote_url("file:///C:/Windows/System32/cmd.exe", true).is_err());
        assert!(validate_remote_url("https://user:pass@example.com/a.mp4", false).is_err());
        assert!(validate_remote_url("javascript:alert(1)", false).is_err());
    }

    #[test]
    fn manifest_parse_and_variant_selection() {
        let json = format!(
            r#"{{
                "schema_version": 1,
                "wallpapers": [{{
                    "id": "Aurora Loop",
                    "title": "Aurora Borealis",
                    "video_url": "https://example.supabase.co/storage/v1/object/public/wp/aurora-4k60.mp4",
                    "width": 3840,
                    "height": 2160,
                    "fps": 60,
                    "codec": "h264",
                    "duration_secs": 12.0,
                    "file_size_bytes": 20000000,
                    "sha256": "{HASH_A}",
                    "variants": [
                        {{
                            "label": "1080p 15fps Eco",
                            "video_url": "https://example.supabase.co/storage/v1/object/public/wp/aurora-1080p15.mp4",
                            "width": 1920,
                            "height": 1080,
                            "fps": 15,
                            "codec": "h264",
                            "file_size_bytes": 4000000,
                            "sha256": "{HASH_B}"
                        }}
                    ]
                }}]
            }}"#
        );

        let manifest = parse_manifest(&json, false, 50 * 1024 * 1024).unwrap();
        assert_eq!(manifest.wallpapers.len(), 1);
        let wp = &manifest.wallpapers[0];
        assert_eq!(wp.id, "aurora-loop");

        let eco = select_best_variant(wp, PerformanceMode::Eco, VideoQuality::Auto, 1440);
        assert_eq!(eco.height, 1080);
        assert_eq!(eco.fps, 15.0);
        assert!(eco.is_fallback); // Eco targets <=800p; 1080p is closest fallback

        let ultra = select_best_variant(wp, PerformanceMode::Ultra, VideoQuality::Auto, 2160);
        assert_eq!(ultra.height, 2160);
        assert_eq!(ultra.fps, 60.0);

        let only_4k = WallpaperItem {
            variants: Vec::new(),
            ..wp.clone()
        };
        let auto_4k = select_best_variant(
            &only_4k,
            PerformanceMode::AutoEfficiency,
            VideoQuality::Native,
            1200,
        );
        assert!(auto_4k.is_fallback);
        assert_eq!(
            auto_4k.selection_note,
            "Original 4K video — optimized variant unavailable."
        );
    }

    #[test]
    fn prefers_hevc_over_av1_and_h264_for_4k() {
        let json = format!(
            r#"{{
                "schema_version": 1,
                "wallpapers": [{{
                    "id": "city-4k",
                    "title": "City 4K",
                    "video_url": "https://example.supabase.co/storage/v1/object/public/wp/city-h264.mp4",
                    "width": 3840, "height": 2160, "fps": 24, "codec": "h264",
                    "file_size_bytes": 12000000, "sha256": "{HASH_A}",
                    "variants": [
                        {{
                            "label": "4K HEVC",
                            "video_url": "https://example.supabase.co/storage/v1/object/public/wp/city-hevc.mp4",
                            "width": 3840, "height": 2160, "fps": 24, "codec": "hevc",
                            "file_size_bytes": 8000000, "sha256": "{HASH_B}"
                        }},
                        {{
                            "label": "4K AV1",
                            "video_url": "https://example.supabase.co/storage/v1/object/public/wp/city-av1.mp4",
                            "width": 3840, "height": 2160, "fps": 24, "codec": "av1",
                            "file_size_bytes": 6000000, "sha256": "{HASH_B}"
                        }}
                    ]
                }}]
            }}"#
        );
        let wp = &parse_manifest(&json, false, 50 * 1024 * 1024)
            .unwrap()
            .wallpapers[0];
        let v_hevc = select_best_variant_with_hints(
            wp,
            PerformanceMode::Quality,
            VideoQuality::P2160,
            1200,
            CodecHints {
                hevc_dxva: true,
                av1_dxva: true,
                on_battery: false,
            },
        );
        assert_eq!(v_hevc.codec, "hevc");

        let v_av1 = select_best_variant_with_hints(
            wp,
            PerformanceMode::Quality,
            VideoQuality::P2160,
            1200,
            CodecHints {
                hevc_dxva: false,
                av1_dxva: true,
                on_battery: false,
            },
        );
        assert_eq!(v_av1.codec, "av1");

        let v_h264 = select_best_variant_with_hints(
            wp,
            PerformanceMode::Quality,
            VideoQuality::P2160,
            1200,
            CodecHints {
                hevc_dxva: false,
                av1_dxva: false,
                on_battery: false,
            },
        );
        assert_eq!(v_h264.codec, "h264");
    }

    #[test]
    fn manifest_rejects_oversized_and_bad_sha256() {
        let bad = r#"{"wallpapers":[{"id":"x","title":"X","video_url":"https://a.com/x.mp4","width":1920,"height":1080,"fps":24,"codec":"h264","file_size_bytes":100,"sha256":"short"}]}"#;
        assert!(parse_manifest(bad, false, 50 * 1024 * 1024).is_err());

        let too_big = format!(
            r#"{{"wallpapers":[{{"id":"x","title":"X","video_url":"https://a.com/x.mp4","width":1920,"height":1080,"fps":24,"codec":"h264","file_size_bytes":99999999,"sha256":"{HASH_A}"}}]}}"#
        );
        assert!(parse_manifest(&too_big, false, 50 * 1024 * 1024).is_err());
    }
}

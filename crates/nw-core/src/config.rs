//! Application configuration with atomic persistence and corruption recovery.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::budget::GpuBudget;
use crate::paths::atomic_write_bytes;
use crate::{CoreError, CoreResult};

pub const DEFAULT_CACHE_LIMIT_MB: u64 = 500;
pub const MIN_CACHE_LIMIT_MB: u64 = 50;
pub const MAX_CACHE_LIMIT_MB: u64 = 100_000;
pub const DEFAULT_MAX_DOWNLOAD_MB: u64 = 50; // Matches Supabase Free Tier max file size.
pub const DEFAULT_DEBOUNCE_MS: u64 = 1500;
pub const DEFAULT_DEEP_SUSPEND_SECS: u64 = 30;
pub const MIN_DEEP_SUSPEND_SECS: u64 = 5;
pub const MAX_DEEP_SUSPEND_SECS: u64 = 3600;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceMode {
    #[default]
    OriginalFidelity,
    UltraEco,
    Eco,
    Balanced,
    Quality,
    Ultra,
    AutoEfficiency,
}

impl PerformanceMode {
    pub const ALL: [Self; 7] = [
        Self::OriginalFidelity,
        Self::AutoEfficiency,
        Self::UltraEco,
        Self::Eco,
        Self::Balanced,
        Self::Quality,
        Self::Ultra,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::OriginalFidelity => "Original",
            Self::UltraEco => "Ultra Eco",
            Self::Eco => "Eco",
            Self::Balanced => "Balanced",
            Self::Quality => "Quality",
            Self::Ultra => "Ultra",
            Self::AutoEfficiency => "Auto Efficiency",
        }
    }

    /// Returns true when the mode must play the exact original file with zero
    /// automatic quality reduction or variant switching.
    pub fn is_original_fidelity(self) -> bool {
        matches!(self, Self::OriginalFidelity)
    }

    pub fn target_max_height(self) -> u32 {
        match self {
            Self::UltraEco => 800,
            Self::Eco => 1080,
            Self::OriginalFidelity
            | Self::AutoEfficiency
            | Self::Balanced
            | Self::Quality
            | Self::Ultra => 2160,
        }
    }

    pub fn preferred_fps(self) -> f64 {
        match self {
            Self::UltraEco => 12.0,
            Self::Eco => 15.0,
            Self::AutoEfficiency | Self::Balanced => 24.0,
            Self::Quality => 30.0,
            Self::OriginalFidelity | Self::Ultra => 60.0,
        }
    }

    /// Deep Suspend timeout capped shorter in Ultra Eco mode for minimum idle GPU/RAM footprint.
    pub fn effective_deep_suspend_secs(self, configured: u64) -> u64 {
        match self {
            Self::UltraEco => configured.min(10),
            _ => configured,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuPreference {
    #[default]
    Automatic,
    Integrated,
    Dedicated,
}

impl GpuPreference {
    pub const ALL: [Self; 3] = [Self::Automatic, Self::Integrated, Self::Dedicated];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::Integrated => "Integrated GPU Preferred",
            Self::Dedicated => "Dedicated GPU Preferred",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoQuality {
    Auto,
    #[default]
    Native,
    P720,
    P1080,
    P1440,
    P2160,
}

impl VideoQuality {
    pub const ALL: [Self; 6] = [
        Self::Auto,
        Self::Native,
        Self::P720,
        Self::P1080,
        Self::P1440,
        Self::P2160,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Auto => "Auto (match mode/display)",
            Self::Native => "Native Resolution",
            Self::P720 => "720p",
            Self::P1080 => "1080p",
            Self::P1440 => "1440p",
            Self::P2160 => "4K (2160p)",
        }
    }

    pub fn max_height(self) -> Option<u32> {
        match self {
            Self::Auto | Self::Native => None,
            Self::P720 => Some(720),
            Self::P1080 => Some(1080),
            Self::P1440 => Some(1440),
            Self::P2160 => Some(2160),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatterySaverBehavior {
    #[default]
    StaticWallpaper,
    Pause,
    Continue,
}

impl BatterySaverBehavior {
    pub const ALL: [Self; 3] = [Self::StaticWallpaper, Self::Pause, Self::Continue];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::StaticWallpaper => "Use static wallpaper",
            Self::Pause => "Pause playback",
            Self::Continue => "Continue playback",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActiveWallpaperRef {
    Local {
        id: String,
        path: String,
    },
    Cloud {
        id: String,
        cache_key: String,
        title: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub schema_version: u32,
    pub launch_at_startup: bool,
    pub start_minimized: bool,
    pub pause_on_maximized: bool,
    pub pause_on_fullscreen: bool,
    pub pause_during_gaming: bool,
    pub pause_when_desktop_hidden: bool,
    pub battery_saver_behavior: BatterySaverBehavior,
    pub gpu_preference: GpuPreference,
    pub default_video_quality: VideoQuality,
    pub performance_mode: PerformanceMode,
    pub cache_limit_mb: u64,
    pub max_download_mb: u64,
    pub catalog_url: String,
    pub allow_http_local_testing: bool,
    pub mute_audio: bool,
    pub debounce_ms: u64,
    pub deep_suspend_enabled: bool,
    pub deep_suspend_after_secs: u64,
    pub static_fallback_image: Option<String>,
    pub active_wallpaper: Option<ActiveWallpaperRef>,
    /// Persisted manual Stop intent so auto-resume / restart respects explicit Stop.
    pub user_stopped: bool,
    /// Explicit user override permitting original 4K60 playback even in Eco / Auto Efficiency.
    pub allow_original_4k_override: bool,
    /// Adaptive GPU budget target (default 2%).
    pub gpu_budget: GpuBudget,
    /// Prefer continuous animation over static fallback when budget is exceeded.
    pub prefer_animation_over_budget: bool,
    /// Permit automatic static fallback when no animated variant fits the budget.
    pub allow_budget_static_fallback: bool,
    /// Gradually recover higher quality variants when GPU stays well under budget.
    pub adaptive_recovery_enabled: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: 2,
            launch_at_startup: false,
            start_minimized: false,
            pause_on_maximized: true,
            pause_on_fullscreen: true,
            pause_during_gaming: true,
            pause_when_desktop_hidden: true,
            battery_saver_behavior: BatterySaverBehavior::StaticWallpaper,
            gpu_preference: GpuPreference::Automatic,
            default_video_quality: VideoQuality::Native,
            performance_mode: PerformanceMode::OriginalFidelity,
            cache_limit_mb: DEFAULT_CACHE_LIMIT_MB,
            max_download_mb: DEFAULT_MAX_DOWNLOAD_MB,
            catalog_url: String::new(),
            allow_http_local_testing: false,
            mute_audio: true,
            debounce_ms: DEFAULT_DEBOUNCE_MS,
            deep_suspend_enabled: true,
            deep_suspend_after_secs: DEFAULT_DEEP_SUSPEND_SECS,
            static_fallback_image: None,
            active_wallpaper: None,
            user_stopped: false,
            allow_original_4k_override: false,
            gpu_budget: GpuBudget::P2,
            prefer_animation_over_budget: true,
            allow_budget_static_fallback: false,
            adaptive_recovery_enabled: true,
        }
    }
}

/// Outcome of loading configuration from disk.
pub struct LoadedConfig {
    pub config: AppConfig,
    /// Set if an unreadable/corrupt file was backed up and replaced by defaults.
    pub recovered_from_corruption: bool,
}

impl AppConfig {
    /// Clamps numeric fields to safe bounds and normalizes whitespace.
    pub fn validate(&mut self) {
        self.schema_version = 2;
        self.cache_limit_mb = self
            .cache_limit_mb
            .clamp(MIN_CACHE_LIMIT_MB, MAX_CACHE_LIMIT_MB);
        self.max_download_mb = self.max_download_mb.clamp(1, 2048);
        self.debounce_ms = self.debounce_ms.clamp(250, 10_000);
        self.deep_suspend_after_secs = self
            .deep_suspend_after_secs
            .clamp(MIN_DEEP_SUSPEND_SECS, MAX_DEEP_SUSPEND_SECS);
        self.catalog_url = self.catalog_url.trim().to_string();
    }

    pub fn cache_limit_bytes(&self) -> u64 {
        self.cache_limit_mb.saturating_mul(1024 * 1024)
    }

    pub fn max_download_bytes(&self) -> u64 {
        self.max_download_mb.saturating_mul(1024 * 1024)
    }

    /// Loads config JSON from `path`, recovering cleanly if missing or corrupted.
    pub fn load_or_recover(path: &Path) -> LoadedConfig {
        let Ok(raw) = fs::read_to_string(path) else {
            return LoadedConfig {
                config: Self::default(),
                recovered_from_corruption: false,
            };
        };

        match serde_json::from_str::<Self>(raw.trim_start_matches('\u{FEFF}')) {
            Ok(mut cfg) => {
                cfg.validate();
                LoadedConfig {
                    config: cfg,
                    recovered_from_corruption: false,
                }
            }
            Err(_) => {
                // Preserve corrupted file for user inspection before restoring defaults.
                let backup = path.with_extension("json.corrupt");
                let _ = fs::copy(path, backup);
                let defaults = Self::default();
                let _ = defaults.save_atomic(path);
                LoadedConfig {
                    config: defaults,
                    recovered_from_corruption: true,
                }
            }
        }
    }

    /// Serializes and atomically writes configuration JSON.
    pub fn save_atomic(&self, path: &Path) -> CoreResult<()> {
        let mut copy = self.clone();
        copy.validate();
        let data = serde_json::to_vec_pretty(&copy).map_err(|source| CoreError::Json {
            context: "serialize config".to_string(),
            source,
        })?;
        atomic_write_bytes(path, &data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_round_trips_and_validates() {
        let dir = std::env::temp_dir().join(format!("nw_cfg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.json");

        let cfg = AppConfig {
            cache_limit_mb: 5, // Below min -> clamped to 50
            debounce_ms: 50,   // Below min -> clamped to 250
            mute_audio: true,
            ..Default::default()
        };
        cfg.save_atomic(&path).unwrap();

        let loaded = AppConfig::load_or_recover(&path);
        assert!(!loaded.recovered_from_corruption);
        assert_eq!(loaded.config.cache_limit_mb, MIN_CACHE_LIMIT_MB);
        assert_eq!(loaded.config.debounce_ms, 250);
        assert_eq!(
            loaded.config.performance_mode,
            PerformanceMode::OriginalFidelity
        );
        assert_eq!(loaded.config.default_video_quality, VideoQuality::Native);
        assert!(loaded.config.mute_audio);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_config_recovers_and_backs_up() {
        let dir = std::env::temp_dir().join(format!("nw_cfg_corrupt_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        fs::write(&path, "{ invalid json !!!").unwrap();

        let loaded = AppConfig::load_or_recover(&path);
        assert!(loaded.recovered_from_corruption);
        assert_eq!(loaded.config.cache_limit_mb, DEFAULT_CACHE_LIMIT_MB);
        assert!(dir.join("config.json.corrupt").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_json_uses_serde_defaults() {
        let cfg: AppConfig = serde_json::from_str(r#"{"cache_limit_mb": 1024}"#).unwrap();
        assert_eq!(cfg.cache_limit_mb, 1024);
        assert!(cfg.pause_on_fullscreen);
        assert_eq!(cfg.performance_mode, PerformanceMode::OriginalFidelity);
    }
}

//! Central application controller coordinating config, cache, library, desktop host,
//! Media Foundation playback, explicit state machine, power policy, background downloads,
//! and UI-scoped telemetry.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::motion::MotionPackPlayer;
use nw_core::budget::{BudgetAction, BudgetPolicy, BudgetStatus, GpuBudget, GpuBudgetController};
use nw_core::cache::{DiskCache, IngestMeta};
use nw_core::config::{ActiveWallpaperRef, AppConfig, PerformanceMode};
use nw_core::library::{
    auto_discover_variants, select_local_variant, variant_cost_score, LocalLibrary, LocalVariant,
};
use nw_core::manifest::{
    select_best_variant_with_hints, CodecHints, WallpaperItem, WallpaperManifest,
};
use nw_core::paths::{format_bytes, AppPaths};
use nw_core::playback::{tick_interval_ms, PauseReason, PlaybackState, UserIntent};
use nw_core::power::{evaluate_power_policy, DebounceGate, PowerDecision, PowerSnapshot};
use nw_core::{log_error, log_info, log_warn};
use nw_net::client::{fetch_manifest, load_cached_manifest};
use nw_net::downloader::{download_to_file_resumable, DownloadOptions};
use nw_win32::codec::{
    detect_video_decoders, is_codec_hw_accelerated, CodecCapability, DecoderSupport,
};
use nw_win32::desktop::{
    apply_static_wallpaper, attach_behind_desktop_icons, detach_from_desktop,
    get_current_system_wallpaper, resize_wallpaper_window, restore_desktop_background,
    restore_original_wallpaper_path, virtual_desktop_bounds, AttachStrategy,
};
use nw_win32::metrics::{ProcessMetrics, ResourceMonitor};
use nw_win32::onevpl::probe_intel_onevpl;
use nw_win32::player::{MediaEnginePlayer, MediaEventKind, PlayerBackend};
use nw_win32::power_win::sample_environment;
use nw_win32::probe::probe_local_video_info;
use nw_win32::sourcereader::SourceReaderPlayer;
use nw_win32::startup::set_launch_at_startup;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer};

pub const TIMER_VIDEO_TICK: usize = 1;
pub const TIMER_POWER_POLL: usize = 2;
pub const TIMER_PERF_UI: usize = 3;

pub const WM_APP_NET_EVENT: u32 = 0x8000 + 50;

pub const HISTORY_CAP: usize = 60;

pub enum NetCompletion {
    CatalogLoaded(WallpaperManifest),
    CatalogError(String),
    DownloadProgress {
        received: u64,
        total: Option<u64>,
    },
    DownloadFinished {
        id: String,
        title: String,
        cache_key: String,
        path: PathBuf,
        fps: f64,
        codec: String,
    },
    DownloadError {
        error: String,
    },
}

pub struct AppController {
    pub paths: AppPaths,
    pub config: AppConfig,
    pub cache: DiskCache,
    pub library: LocalLibrary,
    pub manifest: WallpaperManifest,
    pub codecs: Vec<CodecCapability>,
    pub power_snap: PowerSnapshot,
    pub power_gate: DebounceGate,
    pub monitor: ResourceMonitor,
    pub last_metrics: ProcessMetrics,
    pub cpu_history: VecDeque<f32>,
    pub mem_history: VecDeque<f32>,
    pub gpu_dec_history: VecDeque<f32>,
    pub pdh_generation: u64,
    pub budget_ctrl: GpuBudgetController,
    pub last_app_gpu_pct: Option<f32>,
    bg_budget_poll_tick: u32,

    pub main_hwnd: HWND,
    pub wallpaper_hwnd: HWND,
    pub settings_hwnd: HWND,
    pub attach_strategy: AttachStrategy,
    pub wallpaper_attached: bool,
    pub player_backend: PlayerBackend,
    pub player: Option<MediaEnginePlayer>,
    pub sr_player: Option<SourceReaderPlayer>,
    // Cumulative loop & presentation telemetry (reconciles resets across MF loops).
    pub loop_count: u32,
    pub cum_rendered: u64,
    pub cum_dropped: u64,
    pub counter_resets: u32,
    pub decoder_recreations: u32,
    play_started_at: Option<std::time::Instant>,
    last_pts_secs: f64,
    last_raw_rendered: u32,
    last_raw_dropped: u32,
    max_loop_stall_ms: u64,
    last_poll_at: Option<std::time::Instant>,
    pub motion_player: Option<MotionPackPlayer>,

    pub playback_state: PlaybackState,
    pub user_intent: UserIntent,
    pub pause_reason: Option<PauseReason>,
    pub status_message: String,
    pub active_fps_hint: f64,
    pub active_source_fps: Option<f64>,
    pub active_container_label: String,
    pub active_codec_hint: String,
    pub active_resolution_label: String,
    pub active_original_resolution: Option<(u32, u32)>,
    pub active_original_fps: Option<f64>,
    pub preferred_variant_label: String,
    pub active_variant_label: String,
    pub active_variant_is_optimized: bool,
    pub active_variant_exceeds_profile: bool,
    pub active_variant_note: Option<String>,
    pub budget_reason: Option<String>,
    pub display_resolution: (u32, u32),
    pub static_fallback_applied: bool,
    original_system_wallpaper: Option<String>,
    last_render_err: Option<String>,

    // Deep Suspend state preservation (engine/D3D11/swapchain genuinely dropped).
    pub saved_source_path: Option<PathBuf>,
    pub saved_timestamp_secs: f64,
    pub saved_fps_hint: f64,
    pending_seek_secs: Option<f64>,
    paused_since: Option<std::time::Instant>,
    resume_started_at: Option<std::time::Instant>,
    pub last_resume_latency_ms: Option<u64>,

    // On-demand network task state.
    pub net_busy: bool,
    pub net_progress_pct: Option<u8>,
    pub net_status: String,
    pub net_cancel: Arc<AtomicBool>,
    pub net_inbox: Arc<Mutex<Vec<NetCompletion>>>,
    start_instant: std::time::Instant,
}

impl AppController {
    pub fn new(main_hwnd: HWND, wallpaper_hwnd: HWND) -> Self {
        let paths = AppPaths::default_user_paths();
        let _ = paths.ensure_dirs();
        let loaded = AppConfig::load_or_recover(&paths.config_file);
        if loaded.recovered_from_corruption {
            log_warn!(
                "config",
                "Corrupted config.json backed up and restored to defaults"
            );
        }
        let config = loaded.config;
        let cache = DiskCache::open(paths.clone()).unwrap_or_else(|e| {
            log_error!("cache", "Failed to open cache: {e}");
            DiskCache::open(AppPaths::from_root(
                std::env::temp_dir().join("NimbusWallLiteFallback"),
            ))
            .expect("fallback cache")
        });
        let library = LocalLibrary::load_or_empty(&paths.library_file);
        let manifest = load_cached_manifest(
            &paths.catalog_cache_file,
            config.allow_http_local_testing,
            config.max_download_bytes(),
        )
        .unwrap_or(WallpaperManifest {
            schema_version: 1,
            updated_at: String::new(),
            wallpapers: Vec::new(),
        });
        let codecs = detect_video_decoders();
        let debounce_ms = config.debounce_ms;
        let initial_intent = if config.user_stopped {
            UserIntent::Stop
        } else {
            UserIntent::Play
        };

        Self {
            paths,
            config,
            cache,
            library,
            manifest,
            codecs,
            power_snap: PowerSnapshot::default(),
            power_gate: DebounceGate::new(PowerDecision::Play, debounce_ms),
            monitor: ResourceMonitor::new(),
            last_metrics: ProcessMetrics::default(),
            cpu_history: VecDeque::with_capacity(HISTORY_CAP),
            mem_history: VecDeque::with_capacity(HISTORY_CAP),
            gpu_dec_history: VecDeque::with_capacity(HISTORY_CAP),
            pdh_generation: 1,
            budget_ctrl: GpuBudgetController::new(),
            last_app_gpu_pct: None,
            bg_budget_poll_tick: 0,
            main_hwnd,
            wallpaper_hwnd,
            settings_hwnd: HWND::default(),
            attach_strategy: AttachStrategy::Failed,
            wallpaper_attached: false,
            player_backend: PlayerBackend::HwndRender,
            player: None,
            sr_player: None,
            loop_count: 0,
            cum_rendered: 0,
            cum_dropped: 0,
            counter_resets: 0,
            decoder_recreations: 0,
            play_started_at: None,
            last_pts_secs: 0.0,
            last_raw_rendered: 0,
            last_raw_dropped: 0,
            max_loop_stall_ms: 0,
            last_poll_at: None,
            motion_player: None,
            playback_state: PlaybackState::Stopped,
            user_intent: initial_intent,
            pause_reason: None,
            status_message: if initial_intent == UserIntent::Stop {
                "Stopped".to_string()
            } else {
                "Ready".to_string()
            },
            active_fps_hint: 24.0,
            active_source_fps: None,
            active_container_label: "-".to_string(),
            active_codec_hint: "Unknown".to_string(),
            active_resolution_label: "-".to_string(),
            active_original_resolution: None,
            active_original_fps: None,
            preferred_variant_label: "Original".to_string(),
            active_variant_label: "Original".to_string(),
            active_variant_is_optimized: false,
            active_variant_exceeds_profile: false,
            active_variant_note: None,
            budget_reason: None,
            display_resolution: {
                let b = virtual_desktop_bounds();
                (b.width.max(1) as u32, b.height.max(1) as u32)
            },
            static_fallback_applied: false,
            original_system_wallpaper: get_current_system_wallpaper(),
            last_render_err: None,
            saved_source_path: None,
            saved_timestamp_secs: 0.0,
            saved_fps_hint: 24.0,
            pending_seek_secs: None,
            paused_since: None,
            resume_started_at: None,
            last_resume_latency_ms: None,
            net_busy: false,
            net_progress_pct: None,
            net_status: "Idle".to_string(),
            net_cancel: Arc::new(AtomicBool::new(false)),
            net_inbox: Arc::new(Mutex::new(Vec::new())),
            start_instant: std::time::Instant::now(),
        }
    }

    pub fn push_metrics_sample(&mut self, include_pdh: bool) {
        if let Some(ref mut player) = self.player {
            player.refresh_native_fps();
        }
        let m = self.monitor.sample(include_pdh, self.pdh_generation);
        self.last_metrics = m;
        if self.cpu_history.len() >= HISTORY_CAP {
            self.cpu_history.pop_front();
        }
        self.cpu_history.push_back(m.cpu_percent);
        let mem = m.private_working_set_mb.unwrap_or(m.private_committed_mb);
        if self.mem_history.len() >= HISTORY_CAP {
            self.mem_history.pop_front();
        }
        self.mem_history.push_back(mem);
        if let Some(dec) = m.gpu_video_decode_pct {
            if self.gpu_dec_history.len() >= HISTORY_CAP {
                self.gpu_dec_history.pop_front();
            }
            self.gpu_dec_history.push_back(dec);
        }
        self.last_app_gpu_pct = GpuBudgetController::max_engine_pct(
            m.gpu_video_decode_pct,
            m.gpu_video_processing_pct,
            m.gpu_copy_pct,
            m.gpu_3d_pct,
        );
        if self.playback_state == PlaybackState::Playing {
            if let Some(gpu_pct) = self.last_app_gpu_pct {
                self.evaluate_gpu_budget(gpu_pct);
            } else if self.config.gpu_budget != GpuBudget::Unlimited
                && !self.config.allow_original_4k_override
            {
                self.budget_ctrl.observe_unavailable();
                self.budget_reason = self.budget_ctrl.last_reason.clone();
            }
        } else if self.config.gpu_budget == GpuBudget::Unlimited
            || self.config.allow_original_4k_override
        {
            self.budget_ctrl.status = BudgetStatus::Unlimited;
            self.budget_reason = Some("Unlimited override enabled".to_string());
        }
    }

    fn evaluate_gpu_budget(&mut self, gpu_pct: f32) {
        if self.config.performance_mode.is_original_fidelity() {
            self.budget_ctrl.status = BudgetStatus::WithinBudget;
            self.budget_reason = Some(format!(
                "Original Fidelity: advisory only (max engine {gpu_pct:.1}%, no quality reduction)"
            ));
            return;
        }
        if self.config.allow_original_4k_override || self.config.gpu_budget == GpuBudget::Unlimited
        {
            self.budget_ctrl.status = BudgetStatus::Unlimited;
            self.budget_reason = Some("Unlimited override enabled".to_string());
            return;
        }
        let sorted = self.active_local_variants_sorted();
        let cur_idx = self.current_variant_index(&sorted);
        let can_down = cur_idx.is_some_and(|i| i > 0);
        let can_up = cur_idx.is_some_and(|i| i + 1 < sorted.len());
        let policy = BudgetPolicy {
            budget: self.config.gpu_budget,
            prefer_animation: self.config.prefer_animation_over_budget,
            allow_static_fallback: self.config.allow_budget_static_fallback,
            adaptive_recovery: self.config.adaptive_recovery_enabled,
            cooldown_down_secs: 12,
            cooldown_up_secs: 45,
        };
        let now_secs = self.start_instant.elapsed().as_secs();
        let action = self
            .budget_ctrl
            .observe(gpu_pct, now_secs, policy, can_down, can_up);
        self.budget_reason = self.budget_ctrl.last_reason.clone();
        match action {
            BudgetAction::None => {}
            BudgetAction::StepDownVariant => {
                if let Some(i) = cur_idx.filter(|&i| i > 0) {
                    let next = &sorted[i - 1];
                    let reason = format!(
                        "GPU {:.1}% exceeded {} budget; stepped down to '{}'",
                        gpu_pct,
                        self.config.gpu_budget.display_name(),
                        next.label
                    );
                    log_info!("budget", "{reason}");
                    self.budget_reason = Some(reason);
                    let path = PathBuf::from(&next.path);
                    let fps = next.fps;
                    let _ = self.play_video_file(&path, fps);
                }
            }
            BudgetAction::StepUpVariant => {
                if let Some(i) = cur_idx.filter(|&i| i + 1 < sorted.len()) {
                    let next = &sorted[i + 1];
                    let reason = format!(
                        "GPU {:.1}% well below {} budget; recovering to '{}'",
                        gpu_pct,
                        self.config.gpu_budget.display_name(),
                        next.label
                    );
                    log_info!("budget", "{reason}");
                    self.budget_reason = Some(reason);
                    let path = PathBuf::from(&next.path);
                    let fps = next.fps;
                    let _ = self.play_video_file(&path, fps);
                }
            }
            BudgetAction::UseStaticFallback => {
                let reason = format!(
                    "GPU {:.1}% exceeded {} budget; applying static fallback",
                    gpu_pct,
                    self.config.gpu_budget.display_name()
                );
                log_info!("budget", "{reason}");
                self.budget_reason = Some(reason);
                self.enter_static_fallback(PauseReason::DesktopObscured);
            }
        }
    }

    /// Returns all available hardware-compatible variants **plus the original file**
    /// sorted strictly by hardware cost score (HEVC weighted lighter than H.264).
    fn active_local_variants_sorted(&self) -> Vec<LocalVariant> {
        let Some(ActiveWallpaperRef::Local { id, .. }) = &self.config.active_wallpaper else {
            return Vec::new();
        };
        let Some(entry) = self.library.entries.iter().find(|e| e.id == *id) else {
            return Vec::new();
        };
        let mut vars: Vec<LocalVariant> = entry
            .variants
            .iter()
            .filter(|v| v.hw_compatible && Path::new(&v.path).exists())
            .cloned()
            .collect();
        // Always include the original source so stepping down from Ultra/Original works!
        if Path::new(&entry.path).exists()
            && !vars
                .iter()
                .any(|v| v.path.eq_ignore_ascii_case(&entry.path))
        {
            vars.push(LocalVariant {
                label: "Original".to_string(),
                path: entry.path.clone(),
                width: entry.width.unwrap_or(0),
                height: entry.height.unwrap_or(0),
                fps: entry.fps.unwrap_or(24.0),
                codec: entry.codec.clone().unwrap_or_else(|| "H.264".to_string()),
                file_size_bytes: entry.file_size_bytes,
                sha256: String::new(),
                profile: "original".to_string(),
                hw_compatible: true,
            });
        }
        vars.sort_by_key(|v| (variant_cost_score(v), v.file_size_bytes));
        vars
    }

    fn current_variant_index(&self, sorted: &[LocalVariant]) -> Option<usize> {
        let cur = self
            .saved_source_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())?;
        sorted
            .iter()
            .position(|v| v.path.eq_ignore_ascii_case(&cur))
    }

    /// Universally checks for pre-generated optimized variants in `%LOCALAPPDATA%\NimbusWallLite\variants\`.
    pub fn try_auto_attach_variants_for(&mut self, entry_id: &str) {
        let variants_root = self.paths.data_dir.join("variants");
        let mut updated = false;
        if let Some(entry) = self.library.entries.iter_mut().find(|e| e.id == entry_id) {
            if entry.variants.is_empty() {
                let found = auto_discover_variants(entry, &variants_root);
                if !found.is_empty() {
                    log_info!(
                        "library",
                        "Auto-discovered {} optimized variant(s) for '{}'",
                        found.len(),
                        entry.title
                    );
                    entry.variants = found;
                    updated = true;
                }
            }
        }
        if updated {
            let _ = self.library.save_atomic(&self.paths.library_file);
        }
    }

    pub fn ensure_desktop_attached(&mut self) -> bool {
        if self.wallpaper_attached && self.attach_strategy != AttachStrategy::Failed {
            return true;
        }
        match attach_behind_desktop_icons(self.wallpaper_hwnd) {
            Ok(res) => {
                self.attach_strategy = res.strategy;
                if res.strategy == AttachStrategy::Failed {
                    self.wallpaper_attached = false;
                    self.enter_static_fallback(PauseReason::IntegrationFallback);
                    false
                } else {
                    self.wallpaper_attached = true;
                    log_info!(
                        "desktop",
                        "Attached strategy={} size={}x{}",
                        res.strategy.label(),
                        res.width,
                        res.height
                    );
                    true
                }
            }
            Err(e) => {
                log_error!("desktop", "Desktop attach failed: {e}");
                self.attach_strategy = AttachStrategy::Failed;
                self.wallpaper_attached = false;
                self.enter_static_fallback(PauseReason::IntegrationFallback);
                false
            }
        }
    }

    fn detach_wallpaper_host(&mut self) {
        if self.wallpaper_attached {
            detach_from_desktop(self.wallpaper_hwnd);
            self.wallpaper_attached = false;
            log_info!(
                "desktop",
                "Detached wallpaper host; original desktop visible"
            );
        }
        if self.static_fallback_applied {
            if let Some(ref orig) = self.original_system_wallpaper {
                restore_original_wallpaper_path(orig);
            } else {
                restore_desktop_background();
            }
            self.static_fallback_applied = false;
        }
    }

    pub fn initialize_desktop_and_player(&mut self) {
        // Start low-frequency debounced power/occlusion timer.
        unsafe {
            let _ = SetTimer(self.main_hwnd, TIMER_POWER_POLL, 1500, None);
        }

        // Remember configured wallpaper path for UI display even when stopped.
        self.populate_saved_source_from_config();

        // Respect persisted manual Stop intent: never attach host or spin up D3D11/MF!
        if self.user_intent == UserIntent::Stop || self.config.active_wallpaper.is_none() {
            self.playback_state = PlaybackState::Stopped;
            self.status_message = "Stopped".to_string();
            log_info!(
                "player",
                "Startup kept Stopped (user_stopped={} or no active wallpaper)",
                self.config.user_stopped
            );
            return;
        }

        // Sample environment BEFORE spinning up D3D11/MediaEngine so startup stays ultra-light
        // when the desktop is already covered by a maximized/fullscreen app.
        sample_environment(&mut self.power_snap, std::process::id());
        let initial_decision = evaluate_power_policy(&self.config, &self.power_snap, false);
        if initial_decision != PowerDecision::Play {
            let reason = match initial_decision {
                PowerDecision::Pause(r)
                | PowerDecision::Suspend(r)
                | PowerDecision::DeepSuspend(r)
                | PowerDecision::StaticFallback(r) => r,
                PowerDecision::Play => PauseReason::DesktopObscured,
            };
            self.playback_state = PlaybackState::DeepSuspended;
            self.pause_reason = Some(reason);
            self.status_message = format!("Deferred startup ({})", reason.label());
            log_info!(
                "player",
                "Deferred D3D11/MediaEngine init at startup ({})",
                reason.label()
            );
            return;
        }

        if !self.ensure_desktop_attached() {
            return;
        }
        let (w, h) = resize_wallpaper_window(self.wallpaper_hwnd, self.attach_strategy);
        if self.player_backend != PlayerBackend::SourceReader {
            self.create_player(w, h);
        }
        self.restore_active_wallpaper();
    }

    fn populate_saved_source_from_config(&mut self) {
        if let Some(ref active) = self.config.active_wallpaper.clone() {
            match active {
                ActiveWallpaperRef::Local { path, .. } => {
                    let p = PathBuf::from(path);
                    self.probe_and_update_active_meta(&p);
                    self.saved_source_path = Some(p);
                }
                ActiveWallpaperRef::Cloud { cache_key, .. } => {
                    if let Some(p) = self.cache.resolve_path(cache_key) {
                        self.probe_and_update_active_meta(&p);
                        self.saved_source_path = Some(p);
                    }
                }
            }
        }
    }

    pub fn probe_and_update_active_meta(&mut self, path: &Path) {
        self.active_container_label = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("MP4")
            .to_ascii_uppercase();
        if let Some(info) = probe_local_video_info(path) {
            self.active_container_label = info.container;
            self.active_codec_hint = info.codec;
            if info.width > 0 && info.height > 0 {
                self.active_resolution_label = format!("{}×{}", info.width, info.height);
                self.active_original_resolution = Some((info.width, info.height));
            }
            if let Some(fps) = info.source_fps {
                self.active_source_fps = Some(fps);
                self.active_fps_hint = fps;
                self.saved_fps_hint = fps;
            }
            // Persist probed metadata into matching local library entry so cards stay truthful.
            let p_str = path.to_string_lossy().to_string();
            let mut changed = false;
            for entry in &mut self.library.entries {
                if entry.path.eq_ignore_ascii_case(&p_str) {
                    if info.width > 0 && info.height > 0 {
                        entry.width = Some(info.width);
                        entry.height = Some(info.height);
                    }
                    entry.fps = info.source_fps;
                    entry.duration_secs = info.duration_secs;
                    entry.codec = Some(self.active_codec_hint.clone());
                    changed = true;
                    break;
                }
            }
            if changed {
                let _ = self.library.save_atomic(&self.paths.library_file);
            }
            self.sync_actual_variant_label(path);
            self.refresh_variant_efficiency_note();
        } else {
            self.active_codec_hint = infer_codec_from_path(path);
            self.sync_actual_variant_label(path);
        }
    }

    /// Atomically binds `active_variant_label` and `active_variant_is_optimized` strictly
    /// to the **actual** file currently being decoded — never overwriting it with the mode's
    /// preferred variant.
    fn sync_actual_variant_label(&mut self, actual_path: &Path) {
        let actual_str = actual_path.to_string_lossy();
        if let Some(ActiveWallpaperRef::Local { id, .. }) = &self.config.active_wallpaper {
            if let Some(entry) = self.library.entries.iter().find(|e| e.id == *id) {
                self.active_original_resolution = entry.width.zip(entry.height);
                self.active_original_fps = entry.fps;
                if let Some(v) = entry
                    .variants
                    .iter()
                    .find(|v| v.path.eq_ignore_ascii_case(&actual_str))
                {
                    self.active_variant_label = v.label.clone();
                    self.active_variant_is_optimized = true;
                    return;
                }
                if entry.path.eq_ignore_ascii_case(&actual_str) {
                    self.active_variant_label = "Original".to_string();
                    self.active_variant_is_optimized = false;
                    return;
                }
            }
        }
        let fps_tag = self
            .active_source_fps
            .map(|f| format!(" {f:.0}fps"))
            .unwrap_or_default();
        self.active_variant_label = format!(
            "{}{} {}",
            self.active_resolution_label, fps_tag, self.active_codec_hint
        );
        self.active_variant_is_optimized = false;
    }

    pub fn refresh_variant_efficiency_note(&mut self) {
        let (_, disp_h) = self.display_resolution;
        if let Some(ActiveWallpaperRef::Local { id, .. }) = self.config.active_wallpaper.clone() {
            if let Some(entry) = self.library.entries.iter().find(|e| e.id == id) {
                let resolved = select_local_variant(
                    entry,
                    self.config.performance_mode,
                    disp_h,
                    !self.power_snap.on_ac_power,
                    self.config.allow_original_4k_override,
                );
                self.active_original_resolution = entry.width.zip(entry.height);
                self.active_original_fps = entry.fps;
                self.preferred_variant_label = resolved.label;
                self.active_variant_exceeds_profile =
                    !self.active_variant_is_optimized && resolved.exceeds_profile;
                if let Some(ref actual_p) = self.saved_source_path {
                    self.sync_actual_variant_label(&actual_p.clone());
                }
                self.active_variant_note = if self.active_variant_is_optimized {
                    if self.active_variant_label != self.preferred_variant_label {
                        Some(format!(
                            "Active: {} (budget-adjusted from {})",
                            self.active_variant_label, self.preferred_variant_label
                        ))
                    } else {
                        Some(format!(
                            "Active: {} ({})",
                            self.active_variant_label,
                            self.config.performance_mode.display_name()
                        ))
                    }
                } else if self.active_variant_exceeds_profile {
                    Some("Original 4K video — optimized variant unavailable.".to_string())
                } else {
                    None
                };
                return;
            }
        }
        let orig_h = self.active_original_resolution.map(|(_, h)| h).unwrap_or(0);
        let eff_mode = matches!(
            self.config.performance_mode,
            PerformanceMode::AutoEfficiency | PerformanceMode::Eco | PerformanceMode::UltraEco
        );
        self.active_variant_is_optimized = false;
        self.active_variant_exceeds_profile = orig_h >= 2160 && disp_h < 2160 && eff_mode;
        self.active_variant_note = if self.active_variant_exceeds_profile {
            Some("Original 4K video — optimized variant unavailable.".to_string())
        } else if orig_h > 0 && orig_h <= disp_h {
            Some(format!("Native-fit variant ({}p)", orig_h))
        } else {
            None
        };
    }

    fn create_player(&mut self, w: i32, h: i32) {
        if self.player_backend == PlayerBackend::OneVpl {
            let probe = probe_intel_onevpl();
            log_info!("onevpl", "{}", probe.detail);
            log_info!(
                "onevpl",
                "Delegating MP4 demux/present to Native HWND (MF) — full raw-bitstream oneVPL decode requires Annex-B demuxer & C-SDK surface allocator"
            );
        }
        let chain = match self.player_backend {
            PlayerBackend::DirectComp => vec![
                PlayerBackend::DirectComp,
                PlayerBackend::HwndRender,
                PlayerBackend::FrameServer,
            ],
            PlayerBackend::HwndRender | PlayerBackend::OneVpl | PlayerBackend::SourceReader => {
                vec![PlayerBackend::HwndRender, PlayerBackend::FrameServer]
            }
            PlayerBackend::FrameServer => vec![PlayerBackend::FrameServer],
        };
        let mut last_err = String::new();
        for backend in chain {
            match MediaEnginePlayer::new_with_backend(
                self.wallpaper_hwnd,
                self.main_hwnd,
                w,
                h,
                self.config.gpu_preference,
                self.config.mute_audio,
                backend,
            ) {
                Ok(p) => {
                    self.pdh_generation = self.pdh_generation.wrapping_add(1);
                    self.decoder_recreations = self.decoder_recreations.wrapping_add(1);
                    if backend != self.player_backend {
                        log_warn!(
                            "player",
                            "Preferred backend {} unavailable; fell back to {}",
                            self.player_backend.label(),
                            backend.label()
                        );
                    }
                    log_info!(
                        "player",
                        "Initialized MediaEngine [backend={} #{}] on GPU '{}' ({})",
                        p.backend.label(),
                        self.decoder_recreations,
                        p.adapter_info.description,
                        p.adapter_reason
                    );
                    self.player = Some(p);
                    return;
                }
                Err(e) => {
                    last_err = e.to_string();
                    log_warn!(
                        "player",
                        "Backend {} init failed: {last_err}",
                        backend.label()
                    );
                }
            }
        }
        log_error!(
            "player",
            "All MediaEngine backends failed (last error: {last_err})"
        );
        self.status_message = format!("Video engine init failed: {last_err}");
        self.playback_state = PlaybackState::Error;
    }

    pub fn restore_active_wallpaper(&mut self) {
        let Some(active) = self.config.active_wallpaper.clone() else {
            return;
        };
        match active {
            ActiveWallpaperRef::Local { id, path } => {
                self.try_auto_attach_variants_for(&id);
                if let Some(entry) = self.library.entries.iter().find(|e| e.id == id).cloned() {
                    let (_, disp_h) = self.display_resolution;
                    let resolved = select_local_variant(
                        &entry,
                        self.config.performance_mode,
                        disp_h,
                        !self.power_snap.on_ac_power,
                        self.config.allow_original_4k_override,
                    );
                    let target = PathBuf::from(&resolved.path);
                    self.active_original_resolution = entry.width.zip(entry.height);
                    self.active_original_fps = entry.fps;
                    self.preferred_variant_label = resolved.label;
                    if target.exists() {
                        let _ = self.play_video_file(&target, resolved.fps.unwrap_or(24.0));
                        return;
                    }
                }
                let p = PathBuf::from(path);
                if p.exists() {
                    let _ = self.play_video_file(&p, 24.0);
                }
            }
            ActiveWallpaperRef::Cloud {
                cache_key, title, ..
            } => {
                if let Some(p) = self.cache.resolve_path(&cache_key) {
                    let _ = self.cache.touch(&cache_key);
                    self.status_message = format!("Playing cached: {title}");
                    let _ = self.play_video_file(&p, 24.0);
                }
            }
        }
    }

    pub fn play_motion_pack(&mut self, pack_dir: &Path) -> bool {
        if self.playback_state == PlaybackState::ShuttingDown {
            return false;
        }
        self.user_intent = UserIntent::Play;
        self.config.user_stopped = false;
        self.stop_video_timer();
        if let Some(mut p) = self.player.take() {
            p.shutdown();
            drop(p);
            self.pdh_generation = self.pdh_generation.wrapping_add(1);
        }
        self.motion_player = None;
        if !self.ensure_desktop_attached() {
            return false;
        }
        let (w, h) = resize_wallpaper_window(self.wallpaper_hwnd, self.attach_strategy);
        match MotionPackPlayer::load(self.wallpaper_hwnd, pack_dir, w, h) {
            Ok(mp) => {
                let interval = mp.interval_ms();
                self.active_container_label = "NWP".to_string();
                self.active_codec_hint = "MotionPack".to_string();
                self.active_resolution_label = format!("{w}×{h}");
                self.active_source_fps = Some(mp.manifest.fps as f64);
                self.active_fps_hint = mp.manifest.fps as f64;
                self.active_variant_label = mp.manifest.title.clone();
                self.active_variant_is_optimized = true;
                self.active_variant_exceeds_profile = false;
                self.active_variant_note =
                    Some("Experimental selective motion (.nwp) — software D2D".to_string());
                self.playback_state = PlaybackState::Playing;
                self.pause_reason = None;
                self.status_message = format!("Playing .nwp: {}", mp.manifest.title);
                self.motion_player = Some(mp);
                unsafe {
                    let _ = SetTimer(self.main_hwnd, TIMER_VIDEO_TICK, interval, None);
                }
                log_info!(
                    "motion",
                    "Playing .nwp pack '{}' at {} ms interval",
                    pack_dir.display(),
                    interval
                );
                true
            }
            Err(e) => {
                log_error!("motion", "Failed to load motion pack: {e}");
                self.playback_state = PlaybackState::Error;
                self.status_message = format!("Motion pack error: {e}");
                false
            }
        }
    }

    pub fn play_video_file(&mut self, path: &Path, fps_hint: f64) -> bool {
        if self.playback_state == PlaybackState::ShuttingDown {
            return false;
        }
        // Explicitly release any active selective-motion pack or SourceReader when switching to video.
        self.motion_player = None;
        if let Some(mut sr) = self.sr_player.take() {
            sr.shutdown();
        }
        // Reset per-file cumulative loop/frame telemetry.
        self.loop_count = 0;
        self.cum_rendered = 0;
        self.cum_dropped = 0;
        self.counter_resets = 0;
        self.play_started_at = None;
        self.last_pts_secs = 0.0;
        self.last_raw_rendered = 0;
        self.last_raw_dropped = 0;
        self.max_loop_stall_ms = 0;
        self.last_poll_at = None;

        if self.player_backend == PlayerBackend::SourceReader {
            if !self.ensure_desktop_attached() {
                return false;
            }
            if let Some(mut old) = self.player.take() {
                old.shutdown();
            }
            let _ = resize_wallpaper_window(self.wallpaper_hwnd, self.attach_strategy);
            self.saved_source_path = Some(path.to_path_buf());
            self.probe_and_update_active_meta(path);
            match SourceReaderPlayer::start(self.wallpaper_hwnd, path, self.config.gpu_preference) {
                Ok(sr) => {
                    log_info!(
                        "player",
                        "State=Playing [backend=IMFSourceReader] GPU='{}' source={}",
                        sr.adapter_name,
                        path.display()
                    );
                    self.sr_player = Some(sr);
                    self.playback_state = PlaybackState::Playing;
                    self.pause_reason = None;
                    self.status_message = "Playing (IMFSourceReader)".to_string();
                    let _ = self.config.save_atomic(&self.paths.config_file);
                    return true;
                }
                Err(e) => {
                    log_error!("player", "SourceReader start failed: {e}");
                    self.playback_state = PlaybackState::Error;
                    self.status_message = format!("SourceReader error: {e}");
                    return false;
                }
            }
        }
        // Explicitly clear manual Stop / Pause intent when user plays a wallpaper.
        self.user_intent = UserIntent::Play;
        self.config.user_stopped = false;
        if self.static_fallback_applied {
            if let Some(ref orig) = self.original_system_wallpaper {
                restore_original_wallpaper_path(orig);
            }
            self.static_fallback_applied = false;
        }
        if !self.ensure_desktop_attached() {
            return false;
        }
        if self.player.is_none() {
            let (w, h) = resize_wallpaper_window(self.wallpaper_hwnd, self.attach_strategy);
            self.create_player(w, h);
        }
        // Set saved_source_path FIRST so metadata syncing always matches the actual decoder source.
        self.saved_source_path = Some(path.to_path_buf());
        // Probe actual container, codec (H.264/HEVC/AV1/VP9), resolution, and source FPS via MF!
        self.probe_and_update_active_meta(path);
        let effective_fps = self.active_source_fps.unwrap_or(fps_hint).max(6.0);
        let Some(ref mut player) = self.player else {
            return false;
        };
        match player.load_file(path) {
            Ok(()) => {
                self.pause_reason = None;
                self.paused_since = None;
                self.saved_source_path = Some(path.to_path_buf());
                self.saved_fps_hint = effective_fps;
                self.active_fps_hint = effective_fps;
                self.playback_state = PlaybackState::Loading;
                self.status_message = format!(
                    "Loading {}",
                    path.file_name().and_then(|s| s.to_str()).unwrap_or("video")
                );
                let _ = self.config.save_atomic(&self.paths.config_file);
                true
            }
            Err(e) => {
                log_error!("player", "load_file failed: {e}");
                self.playback_state = PlaybackState::Error;
                self.status_message = format!("Error: {e}");
                false
            }
        }
    }

    pub fn apply_local_entry(&mut self, index: usize) {
        let Some(mut entry) = self.library.entries.get(index).cloned() else {
            return;
        };
        // Reset rolling GPU budget telemetry when changing wallpapers (keep global target!).
        self.budget_ctrl.reset();
        self.budget_reason = None;
        self.try_auto_attach_variants_for(&entry.id);
        if let Some(updated) = self.library.entries.iter().find(|e| e.id == entry.id) {
            entry = updated.clone();
        }
        self.config.active_wallpaper = Some(ActiveWallpaperRef::Local {
            id: entry.id.clone(),
            path: entry.path.clone(),
        });
        self.config.user_stopped = false;
        self.user_intent = UserIntent::Play;
        let (_, disp_h) = self.display_resolution;
        let resolved = select_local_variant(
            &entry,
            self.config.performance_mode,
            disp_h,
            !self.power_snap.on_ac_power,
            self.config.allow_original_4k_override,
        );
        self.active_original_resolution = entry.width.zip(entry.height);
        self.active_original_fps = entry.fps;
        self.preferred_variant_label = resolved.label.clone();
        self.active_variant_label = resolved.label.clone();
        self.active_variant_is_optimized = resolved.is_optimized_variant;
        self.active_variant_exceeds_profile = resolved.exceeds_profile;
        let _ = self.config.save_atomic(&self.paths.config_file);
        log_info!(
            "player",
            "Selected variant '{}' (optimized={}) for mode={} path={}",
            resolved.label,
            resolved.is_optimized_variant,
            self.config.performance_mode.display_name(),
            resolved.path
        );
        self.play_video_file(Path::new(&resolved.path), resolved.fps.unwrap_or(24.0));
    }

    pub fn pause_by_user(&mut self) {
        if self.playback_state.is_terminal_or_stopped() {
            return;
        }
        self.user_intent = UserIntent::Pause;
        self.stop_video_timer();
        if let Some(ref mut player) = self.player {
            player.pause();
        }
        if let Some(ref sr) = self.sr_player {
            sr.set_paused(true);
        }
        self.playback_state = PlaybackState::UserPaused;
        self.pause_reason = Some(PauseReason::User);
        self.paused_since = None;
        self.status_message = "Paused by user".to_string();
        log_info!("player", "State=UserPaused");
    }

    pub fn resume_by_user(&mut self) {
        self.user_intent = UserIntent::Play;
        self.config.user_stopped = false;
        self.paused_since = None;
        if matches!(
            self.playback_state,
            PlaybackState::DeepSuspended | PlaybackState::Stopped | PlaybackState::Error
        ) || self.player.is_none()
        {
            self.resume_from_deep_suspend();
            return;
        }
        if !self.ensure_desktop_attached() {
            return;
        }
        if let Some(ref mut player) = self.player {
            if player.current_source.is_some() && player.play().is_ok() {
                self.playback_state = PlaybackState::Playing;
                self.pause_reason = None;
                self.start_video_timer();
                self.status_message = "Playing".to_string();
                let _ = self.config.save_atomic(&self.paths.config_file);
            } else {
                self.resume_from_deep_suspend();
            }
        }
    }

    /// Manually triggers Deep Suspend (releases IMFMediaEngine, D3D11, DXGI swap chain
    /// and hides wallpaper host to show static/original wallpaper).
    pub fn deep_suspend_by_user(&mut self) {
        self.user_intent = UserIntent::DeepSuspend;
        self.enter_deep_suspend(PauseReason::User);
    }

    /// Releases IMFMediaEngine, D3D11 device, DXGI device manager, and swap chain genuinely.
    /// Preserves wallpaper path, timestamp, FPS hint, and user settings.
    pub fn enter_deep_suspend(&mut self, reason: PauseReason) {
        self.stop_video_timer();
        self.paused_since = None;
        self.pending_seek_secs = None;
        if let Some(mut player) = self.player.take() {
            if let Some(ref src) = player.current_source {
                self.saved_source_path = Some(PathBuf::from(src));
            }
            self.saved_timestamp_secs = player.current_time_secs();
            self.saved_fps_hint = self.active_fps_hint;
            player.shutdown();
            drop(player);
            self.pdh_generation = self.pdh_generation.wrapping_add(1);
        }
        self.motion_player = None;
        // Detach/hide wallpaper host so no stale swap-chain frame lingers behind desktop icons.
        self.detach_wallpaper_host();
        if let Some(ref img) = self.config.static_fallback_image {
            if apply_static_wallpaper(Path::new(img)).is_ok() {
                self.static_fallback_applied = true;
            }
        }
        self.playback_state = PlaybackState::DeepSuspended;
        self.pause_reason = Some(reason);
        self.status_message = format!("Deep Suspended ({})", reason.label());
        log_info!(
            "player",
            "State=DeepSuspended reason={} saved_ts={:.2}s",
            reason.label(),
            self.saved_timestamp_secs
        );
    }

    /// Reinitializes D3D11 + MediaEngine after Deep Suspend / Stop and seeks to saved timestamp.
    pub fn resume_from_deep_suspend(&mut self) {
        if self.saved_source_path.is_none() {
            self.populate_saved_source_from_config();
        }
        let Some(path) = self.saved_source_path.clone() else {
            self.restore_active_wallpaper();
            return;
        };
        if !path.exists() {
            self.playback_state = PlaybackState::Error;
            self.status_message = "Saved wallpaper file not found".to_string();
            return;
        }
        self.resume_started_at = Some(std::time::Instant::now());
        self.pending_seek_secs =
            (self.saved_timestamp_secs > 0.25).then_some(self.saved_timestamp_secs);
        let fps = self.saved_fps_hint.max(6.0);
        log_info!(
            "player",
            "Resuming from {} -> {} seek={:.2}s",
            self.playback_state.label(),
            path.display(),
            self.saved_timestamp_secs
        );
        let _ = self.play_video_file(&path, fps);
    }

    /// Full, idempotent Stop:
    /// 1. Cancels pending init/seek/timers.
    /// 2. Persists explicit Stop intent so auto-resume never overrides it.
    /// 3. Shuts down & drops IMFMediaEngine, swap chain, DXGI manager, and D3D11 device.
    /// 4. Hides & detaches WallpaperHost HWND and reveals the original Windows wallpaper.
    pub fn stop_playback(&mut self) {
        self.user_intent = UserIntent::Stop;
        self.config.user_stopped = true;
        self.playback_state = PlaybackState::Stopped;
        self.pause_reason = None;
        self.paused_since = None;
        self.pending_seek_secs = None;
        self.resume_started_at = None;
        self.saved_timestamp_secs = 0.0;
        self.stop_video_timer();

        if let Some(mut player) = self.player.take() {
            player.shutdown();
            drop(player);
            self.pdh_generation = self.pdh_generation.wrapping_add(1);
        }
        if let Some(mut sr) = self.sr_player.take() {
            sr.shutdown();
        }
        self.motion_player = None;

        self.detach_wallpaper_host();
        self.status_message = "Stopped — original wallpaper restored".to_string();
        let _ = self.config.save_atomic(&self.paths.config_file);
        log_info!(
            "player",
            "State=Stopped (engine released, wallpaper host detached, original desktop restored)"
        );
    }

    pub fn set_performance_mode(&mut self, mode: PerformanceMode) {
        // Never silently disable or reset the global GPU budget when switching modes!
        self.config.performance_mode = mode;
        let _ = self.config.save_atomic(&self.paths.config_file);
        self.status_message = format!("Performance mode: {}", mode.display_name());

        // Automatically switch active local wallpaper to its matching optimized variant!
        if let Some(ActiveWallpaperRef::Local { id, .. }) = self.config.active_wallpaper.clone() {
            self.try_auto_attach_variants_for(&id);
            if let Some(entry) = self.library.entries.iter().find(|e| e.id == id).cloned() {
                let (_, disp_h) = self.display_resolution;
                let resolved = select_local_variant(
                    &entry,
                    mode,
                    disp_h,
                    !self.power_snap.on_ac_power,
                    self.config.allow_original_4k_override,
                );
                self.preferred_variant_label = resolved.label.clone();
                let current_path = self
                    .saved_source_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if !current_path.eq_ignore_ascii_case(&resolved.path)
                    && self.user_intent == UserIntent::Play
                    && Path::new(&resolved.path).exists()
                {
                    log_info!(
                        "player",
                        "Auto-switching variant for mode '{}': {} (global GPU budget={} preserved)",
                        mode.display_name(),
                        resolved.label,
                        self.config.gpu_budget.display_name()
                    );
                    let _ = self
                        .play_video_file(Path::new(&resolved.path), resolved.fps.unwrap_or(24.0));
                    return;
                }
            }
        }
        self.refresh_variant_efficiency_note();
        self.evaluate_power_now(true);
    }

    pub fn handle_media_event(&mut self, event: u32, param1: usize) {
        // Ignore stale asynchronous callbacks from a stopped, suspended, or exiting engine.
        if self.player.is_none()
            || matches!(
                self.playback_state,
                PlaybackState::Stopped | PlaybackState::DeepSuspended | PlaybackState::ShuttingDown
            )
        {
            return;
        }

        let kind = MediaEventKind::from_raw(event, param1);
        match kind {
            MediaEventKind::LoadedMetadata => {
                if let Some(ref mut player) = self.player {
                    player.refresh_metadata();
                    if player.video_width > 0 && player.video_height > 0 {
                        self.active_resolution_label =
                            format!("{}×{}", player.video_width, player.video_height);
                    }
                    if let Some(seek_to) = self.pending_seek_secs.take() {
                        let _ = player.seek(seek_to);
                    }
                    log_info!(
                        "player",
                        "Loaded metadata: {}x{} ({:.2}s)",
                        player.video_width,
                        player.video_height,
                        player.duration_secs
                    );
                }
            }
            MediaEventKind::CanPlay => {
                if self.user_intent == UserIntent::Play
                    && self.playback_state == PlaybackState::Loading
                {
                    if let Some(ref mut player) = self.player {
                        if player.play().is_ok() {
                            self.playback_state = PlaybackState::Playing;
                            self.pause_reason = None;
                            self.start_video_timer();
                            self.status_message = "Playing".to_string();
                        }
                    }
                }
            }
            MediaEventKind::Playing => {
                if self.user_intent != UserIntent::Play {
                    // Safety guard: never transition back to Playing if user paused/stopped.
                    if let Some(ref mut player) = self.player {
                        player.pause();
                    }
                    return;
                }
                self.playback_state = PlaybackState::Playing;
                self.paused_since = None;
                if self.play_started_at.is_none() {
                    self.play_started_at = Some(std::time::Instant::now());
                }
                self.start_video_timer();
                if let Some(started) = self.resume_started_at.take() {
                    let ms = started.elapsed().as_millis() as u64;
                    self.last_resume_latency_ms = Some(ms);
                    log_info!("player", "Resume latency: {} ms", ms);
                }
                if let Some(ref player) = self.player {
                    if player.video_width > 0 && player.video_height > 0 {
                        self.active_resolution_label =
                            format!("{}×{}", player.video_width, player.video_height);
                    }
                    log_info!(
                        "player",
                        "State=Playing source={} {}x{}",
                        player.current_source.as_deref().unwrap_or("-"),
                        player.video_width,
                        player.video_height
                    );
                }
            }
            MediaEventKind::Paused => {
                self.stop_video_timer();
                if self.user_intent == UserIntent::Pause {
                    self.playback_state = PlaybackState::UserPaused;
                } else if self.playback_state == PlaybackState::Playing {
                    self.playback_state = PlaybackState::AutoPaused;
                }
                log_info!("player", "State={}", self.playback_state.label());
            }
            MediaEventKind::Ended => {
                if self.user_intent == UserIntent::Play {
                    if let Some(ref mut player) = self.player {
                        let _ = player.seek(0.0);
                        let _ = player.play();
                    }
                }
            }
            MediaEventKind::Error(code) => {
                let desc = MediaEventKind::error_description(code);
                log_error!("player", "MF error {code}: {desc}");
                self.stop_video_timer();
                self.playback_state = PlaybackState::Error;
                self.status_message = format!("Playback error: {desc}");
            }
            MediaEventKind::Other(_) => {}
        }
    }

    pub fn on_video_tick(&mut self) {
        if self.playback_state != PlaybackState::Playing || self.user_intent != UserIntent::Play {
            self.stop_video_timer();
            return;
        }
        if let Some(ref mut mp) = self.motion_player {
            mp.render_frame();
            return;
        }
        if let Some(ref mut player) = self.player {
            match player.tick_render() {
                Ok(true) => {
                    self.last_render_err = None;
                }
                Ok(false) => {}
                Err(e) => {
                    let msg = e.to_string();
                    if self.last_render_err.as_deref() != Some(&msg) {
                        log_warn!("player", "tick_render warning: {msg}");
                        self.last_render_err = Some(msg);
                    }
                }
            }
        }
    }

    /// Reconciles `IMFMediaEngineEx::GetStatistics` deltas into true cumulative session
    /// totals and detects every loop boundary (`pts` wrap) and counter reset.
    fn poll_cumulative_frame_telemetry(&mut self, player: &MediaEnginePlayer) {
        let pts = player.current_time_secs();
        let looped = self.last_pts_secs > 1.0 && pts + 0.5 < self.last_pts_secs;
        if let Some(st) = player.frame_stats() {
            let mut reset_detected = false;
            if st.frames_rendered >= self.last_raw_rendered {
                self.cum_rendered += (st.frames_rendered - self.last_raw_rendered) as u64;
            } else {
                self.cum_rendered += st.frames_rendered as u64;
                reset_detected = true;
            }
            if st.frames_dropped >= self.last_raw_dropped {
                self.cum_dropped += (st.frames_dropped - self.last_raw_dropped) as u64;
            } else {
                self.cum_dropped += st.frames_dropped as u64;
                reset_detected = true;
            }
            if reset_detected {
                self.counter_resets = self.counter_resets.wrapping_add(1);
            }
            self.last_raw_rendered = st.frames_rendered;
            self.last_raw_dropped = st.frames_dropped;

            if looped || reset_detected {
                if looped {
                    self.loop_count = self.loop_count.wrapping_add(1);
                }
                log_info!(
                    "loop",
                    "loop=#{} pts={:.2}s prev_pts={:.2}s raw_r={} raw_d={} cum_r={} cum_d={} reset={} resets={} priv_cmt={:.1}MB",
                    self.loop_count,
                    pts,
                    self.last_pts_secs,
                    st.frames_rendered,
                    st.frames_dropped,
                    self.cum_rendered,
                    self.cum_dropped,
                    reset_detected,
                    self.counter_resets,
                    self.last_metrics.private_committed_mb
                );
            }
        }
        self.last_pts_secs = pts;
    }

    pub fn on_power_poll(&mut self) {
        if self.playback_state.is_terminal_or_stopped()
            || self.power_snap.system_sleeping
            || self.power_snap.session_locked
            || !self.power_snap.display_on
        {
            return;
        }
        // Sample cumulative frame/loop telemetry on every 1.5s poll while actively playing.
        if self.playback_state == PlaybackState::Playing {
            let mut snap_data = None;
            if let Some(ref player) = self.player {
                snap_data = Some((player.current_time_secs(), player.frame_stats()));
            }
            if let Some((pts, st_opt)) = snap_data {
                let looped = self.last_pts_secs > 1.0 && pts + 0.5 < self.last_pts_secs;
                if let Some(st) = st_opt {
                    let now_i = std::time::Instant::now();
                    if let Some(prev_i) = self.last_poll_at {
                        let dt_ms = now_i.duration_since(prev_i).as_millis() as u64;
                        if dt_ms > self.max_loop_stall_ms {
                            self.max_loop_stall_ms = dt_ms;
                        }
                    }
                    self.last_poll_at = Some(now_i);
                    let mut reset_detected = false;
                    if st.frames_rendered >= self.last_raw_rendered {
                        self.cum_rendered += (st.frames_rendered - self.last_raw_rendered) as u64;
                    } else {
                        self.cum_rendered += st.frames_rendered as u64;
                        reset_detected = true;
                    }
                    if st.frames_dropped >= self.last_raw_dropped {
                        self.cum_dropped += (st.frames_dropped - self.last_raw_dropped) as u64;
                    } else {
                        self.cum_dropped += st.frames_dropped as u64;
                        reset_detected = true;
                    }
                    if reset_detected {
                        self.counter_resets = self.counter_resets.wrapping_add(1);
                    }
                    self.last_raw_rendered = st.frames_rendered;
                    self.last_raw_dropped = st.frames_dropped;
                    if looped || reset_detected {
                        if looped {
                            self.loop_count = self.loop_count.wrapping_add(1);
                        }
                        log_info!(
                            "loop",
                            "loop=#{} pts={:.2}s prev_pts={:.2}s raw_r={} raw_d={} cum_r={} cum_d={} reset={} resets={} priv_cmt={:.1}MB",
                            self.loop_count,
                            pts,
                            self.last_pts_secs,
                            st.frames_rendered,
                            st.frames_dropped,
                            self.cum_rendered,
                            self.cum_dropped,
                            reset_detected,
                            self.counter_resets,
                            self.last_metrics.private_committed_mb
                        );
                    }
                }
                self.last_pts_secs = pts;
            }
        }
        sample_environment(&mut self.power_snap, std::process::id());
        self.evaluate_power_now(false);

        // Promote continuous automatic pause (obscured desktop) to Deep Suspend after timeout.
        let timeout_secs = self
            .config
            .performance_mode
            .effective_deep_suspend_secs(self.config.deep_suspend_after_secs);
        if self.config.deep_suspend_enabled
            && self.playback_state == PlaybackState::AutoPaused
            && self.pause_reason == Some(PauseReason::DesktopObscured)
            && self.user_intent.allows_auto_resume()
        {
            if let Some(since) = self.paused_since {
                if since.elapsed().as_secs() >= timeout_secs {
                    self.enter_deep_suspend(PauseReason::DesktopObscured);
                }
            }
        }

        // Low-frequency background GPU budget enforcement (every ~6s) when playing
        // with an active budget, without requiring the Settings window to remain open.
        // Release PDH handles when paused/stopped/Unlimited to preserve zero idle overhead.
        if self.playback_state == PlaybackState::Playing
            && self.config.gpu_budget != GpuBudget::Unlimited
            && !self.config.allow_original_4k_override
        {
            if self.settings_hwnd.0.is_null() {
                self.bg_budget_poll_tick = self.bg_budget_poll_tick.wrapping_add(1);
                if self.bg_budget_poll_tick.is_multiple_of(4) {
                    let m = self.monitor.sample(true, self.pdh_generation);
                    self.last_metrics = m;
                    self.last_app_gpu_pct = GpuBudgetController::max_engine_pct(
                        m.gpu_video_decode_pct,
                        m.gpu_video_processing_pct,
                        m.gpu_copy_pct,
                        m.gpu_3d_pct,
                    );
                    if let Some(gpu_pct) = self.last_app_gpu_pct {
                        self.evaluate_gpu_budget(gpu_pct);
                    } else {
                        self.budget_ctrl.observe_unavailable();
                        self.budget_reason = self.budget_ctrl.last_reason.clone();
                    }
                }
            }
        } else if self.settings_hwnd.0.is_null() {
            self.bg_budget_poll_tick = 0;
            self.monitor.release_gpu_counters();
        }
    }

    pub fn evaluate_power_now(&mut self, force: bool) {
        if matches!(
            self.playback_state,
            PlaybackState::Stopped | PlaybackState::Error | PlaybackState::ShuttingDown
        ) || self.user_intent == UserIntent::Stop
        {
            return;
        }

        let now_ms = self.start_instant.elapsed().as_millis() as u64;
        let user_held = !self.user_intent.allows_auto_resume();
        let candidate = evaluate_power_policy(&self.config, &self.power_snap, user_held);
        let transition = if force {
            Some(candidate)
        } else {
            self.power_gate.update(candidate, now_ms)
        };
        let Some(decision) = transition else {
            return;
        };

        match decision {
            PowerDecision::Play => {
                if !self.user_intent.allows_auto_resume() {
                    return;
                }
                if self.playback_state == PlaybackState::DeepSuspended {
                    self.resume_from_deep_suspend();
                } else if self.playback_state == PlaybackState::AutoPaused {
                    if !self.ensure_desktop_attached() {
                        return;
                    }
                    if let Some(ref mut player) = self.player {
                        if player.play().is_ok() {
                            self.playback_state = PlaybackState::Playing;
                            self.pause_reason = None;
                            self.paused_since = None;
                            self.start_video_timer();
                            self.status_message = "Playing".to_string();
                        }
                    }
                }
            }
            PowerDecision::Pause(reason) => {
                if reason == PauseReason::User {
                    if self.playback_state != PlaybackState::DeepSuspended {
                        self.stop_video_timer();
                        if let Some(ref mut player) = self.player {
                            player.pause();
                        }
                        self.playback_state = PlaybackState::UserPaused;
                        self.pause_reason = Some(PauseReason::User);
                    }
                } else if self.playback_state != PlaybackState::DeepSuspended
                    && self.playback_state != PlaybackState::UserPaused
                {
                    self.apply_auto_pause(reason);
                }
            }
            PowerDecision::Suspend(reason) => {
                self.stop_video_timer();
                if let Some(ref mut player) = self.player {
                    player.suspend();
                }
                self.playback_state = PlaybackState::AutoPaused;
                self.pause_reason = Some(reason);
                self.status_message = reason.label().to_string();
            }
            PowerDecision::DeepSuspend(reason) => {
                if self.playback_state != PlaybackState::DeepSuspended {
                    self.enter_deep_suspend(reason);
                }
            }
            PowerDecision::StaticFallback(reason) => {
                self.enter_static_fallback(reason);
            }
        }
    }

    fn apply_auto_pause(&mut self, reason: PauseReason) {
        self.stop_video_timer();
        if let Some(ref mut player) = self.player {
            player.auto_pause();
        }
        self.playback_state = PlaybackState::AutoPaused;
        self.pause_reason = Some(reason);
        if self.paused_since.is_none() {
            self.paused_since = Some(std::time::Instant::now());
        }
        self.status_message = reason.label().to_string();
    }

    fn enter_static_fallback(&mut self, reason: PauseReason) {
        self.stop_video_timer();
        if let Some(mut player) = self.player.take() {
            player.shutdown();
            drop(player);
            self.pdh_generation = self.pdh_generation.wrapping_add(1);
        }
        if self.wallpaper_attached {
            detach_from_desktop(self.wallpaper_hwnd);
            self.wallpaper_attached = false;
        }
        if let Some(ref img) = self.config.static_fallback_image {
            if apply_static_wallpaper(Path::new(img)).is_ok() {
                self.static_fallback_applied = true;
            }
        }
        self.playback_state = PlaybackState::DeepSuspended;
        self.pause_reason = Some(reason);
        self.status_message = format!("Static fallback: {}", reason.label());
    }

    pub fn handle_display_change(&mut self) {
        if !self.wallpaper_attached || self.attach_strategy == AttachStrategy::Failed {
            return;
        }
        let (w, h) = resize_wallpaper_window(self.wallpaper_hwnd, self.attach_strategy);
        if let Some(ref mut player) = self.player {
            if let Err(e) = player.resize(w, h) {
                log_warn!("player", "ResizeBuffers failed: {e}");
            }
        }
    }

    pub fn handle_explorer_restart(&mut self) {
        if self.playback_state.is_terminal_or_stopped() || self.user_intent == UserIntent::Stop {
            return;
        }
        log_info!(
            "desktop",
            "Explorer restarted (TaskbarCreated); re-attaching wallpaper host"
        );
        self.wallpaper_attached = false;
        if self.ensure_desktop_attached() {
            self.handle_display_change();
        }
    }

    pub fn rebuild_player_for_gpu_pref(&mut self) {
        let prev_source = self.player.as_ref().and_then(|p| p.current_source.clone());
        let was_playing = self.playback_state == PlaybackState::Playing;
        if let Some(mut old) = self.player.take() {
            old.shutdown();
            self.pdh_generation = self.pdh_generation.wrapping_add(1);
        }
        if was_playing {
            if let Some(src) = prev_source {
                let _ = self.play_video_file(Path::new(&src), self.active_fps_hint);
            }
        }
    }

    pub fn start_catalog_refresh(&mut self) {
        if self.net_busy {
            return;
        }
        let url = self.config.catalog_url.trim().to_string();
        if url.is_empty() {
            self.net_status = "Set a Cloud Catalogue URL in Settings first.".to_string();
            return;
        }
        self.net_busy = true;
        self.net_progress_pct = None;
        self.net_status = "Fetching catalogue...".to_string();
        self.net_cancel.store(false, Ordering::Relaxed);

        let allow_http = self.config.allow_http_local_testing;
        let max_video_bytes = self.config.max_download_bytes();
        let cache_file = self.paths.catalog_cache_file.clone();
        let cancel = self.net_cancel.clone();
        let inbox = self.net_inbox.clone();
        let hwnd_val = self.main_hwnd.0 as isize;

        thread::spawn(move || {
            let msg = match fetch_manifest(
                &url,
                allow_http,
                max_video_bytes,
                Some(&cache_file),
                &cancel,
            ) {
                Ok(m) => NetCompletion::CatalogLoaded(m),
                Err(e) => NetCompletion::CatalogError(e.to_string()),
            };
            push_net_msg(hwnd_val, &inbox, msg);
        });
    }

    pub fn start_cloud_download(&mut self, item: &WallpaperItem) {
        if self.net_busy {
            return;
        }
        let display_h = self
            .player
            .as_ref()
            .map(|p| p.height.max(720) as u32)
            .unwrap_or_else(|| virtual_desktop_bounds().height.max(720) as u32);
        let hints = CodecHints {
            hevc_dxva: matches!(
                is_codec_hw_accelerated("hevc", &self.codecs),
                DecoderSupport::Hardware | DecoderSupport::DxvaCapable
            ),
            av1_dxva: matches!(
                is_codec_hw_accelerated("av1", &self.codecs),
                DecoderSupport::Hardware | DecoderSupport::DxvaCapable
            ),
            on_battery: !self.power_snap.on_ac_power,
        };
        let chosen = select_best_variant_with_hints(
            item,
            self.config.performance_mode,
            self.config.default_video_quality,
            display_h,
            hints,
        );

        // Reuse already-cached matching file immediately (zero network traffic!).
        if let Some(existing) = self.cache.find_by_sha256(&chosen.sha256).cloned() {
            if let Some(path) = self.cache.resolve_path(&existing.cache_key) {
                let _ = self.cache.touch(&existing.cache_key);
                self.config.active_wallpaper = Some(ActiveWallpaperRef::Cloud {
                    id: item.id.clone(),
                    cache_key: existing.cache_key,
                    title: item.title.clone(),
                });
                self.config.user_stopped = false;
                let _ = self.config.save_atomic(&self.paths.config_file);
                self.net_status = format!("Playing cached '{}'", item.title);
                self.active_codec_hint = chosen.codec.clone();
                let _ = self.play_video_file(&path, chosen.fps);
                return;
            }
        }

        self.net_busy = true;
        self.net_progress_pct = Some(0);
        self.net_status = format!("Downloading {} ({})...", item.title, chosen.label);
        self.net_cancel.store(false, Ordering::Relaxed);

        let paths = self.paths.clone();
        let part_path = paths
            .tmp_dir
            .join(format!("{}-{}.part", item.id, &chosen.sha256[..12]));
        let opts = DownloadOptions {
            allow_http: self.config.allow_http_local_testing,
            max_bytes: self.config.max_download_bytes(),
            timeout_ms: 25_000,
            retries: 2,
        };
        let limit_bytes = self.config.cache_limit_bytes();
        let protected = self.active_cache_key().map(|s| s.to_string());
        let id = item.id.clone();
        let title = item.title.clone();
        let url = chosen.video_url.clone();
        let sha = chosen.sha256.clone();
        let width = chosen.width;
        let height = chosen.height;
        let fps = chosen.fps;
        let codec = chosen.codec.clone();
        let cancel = self.net_cancel.clone();
        let inbox = self.net_inbox.clone();
        let hwnd_val = self.main_hwnd.0 as isize;

        thread::spawn(move || {
            let mut last_pct: u64 = 101;
            let dl_res = download_to_file_resumable(&url, &part_path, &opts, &cancel, |prog| {
                let pct = prog
                    .total_bytes
                    .filter(|&t| t > 0)
                    .map(|t| (prog.bytes_received * 100) / t)
                    .unwrap_or(0);
                if pct != last_pct && (pct % 5 == 0 || pct == 100) {
                    last_pct = pct;
                    push_net_msg(
                        hwnd_val,
                        &inbox,
                        NetCompletion::DownloadProgress {
                            received: prog.bytes_received,
                            total: prog.total_bytes,
                        },
                    );
                }
            });

            let msg = match dl_res {
                Ok(_) => {
                    let ext_hint = url
                        .rsplit('.')
                        .next()
                        .and_then(|s| s.split('?').next())
                        .unwrap_or("mp4")
                        .to_string();
                    match DiskCache::open(paths.clone()).and_then(|mut c| {
                        c.ingest_verified_file(
                            &part_path,
                            IngestMeta {
                                wallpaper_id: id.clone(),
                                title: title.clone(),
                                expected_sha256: sha,
                                ext_hint,
                                width,
                                height,
                                fps,
                                codec: codec.clone(),
                            },
                            opts.max_bytes,
                            limit_bytes,
                            protected.as_deref(),
                        )
                    }) {
                        Ok(entry) => {
                            let path = paths.videos_dir.join(&entry.file_name);
                            NetCompletion::DownloadFinished {
                                id,
                                title,
                                cache_key: entry.cache_key,
                                path,
                                fps,
                                codec,
                            }
                        }
                        Err(e) => NetCompletion::DownloadError {
                            error: format!("Cache verification failed: {e}"),
                        },
                    }
                }
                Err(e) => NetCompletion::DownloadError {
                    error: e.to_string(),
                },
            };
            push_net_msg(hwnd_val, &inbox, msg);
        });
    }

    pub fn cancel_network_task(&mut self) {
        self.net_cancel.store(true, Ordering::Relaxed);
        self.net_status = "Cancelling...".to_string();
    }

    pub fn drain_net_events(&mut self) {
        let msgs: Vec<NetCompletion> = {
            let Ok(mut guard) = self.net_inbox.lock() else {
                return;
            };
            guard.drain(..).collect()
        };
        for msg in msgs {
            match msg {
                NetCompletion::CatalogLoaded(m) => {
                    self.net_busy = false;
                    self.net_progress_pct = None;
                    self.net_status = format!("Loaded {} wallpaper(s).", m.wallpapers.len());
                    self.manifest = m;
                }
                NetCompletion::CatalogError(err) => {
                    self.net_busy = false;
                    self.net_progress_pct = None;
                    self.net_status = format!("Catalogue error: {err}");
                }
                NetCompletion::DownloadProgress { received, total } => {
                    self.net_status = match total {
                        Some(t) if t > 0 => {
                            let pct = ((received * 100) / t).min(100) as u8;
                            self.net_progress_pct = Some(pct);
                            format!(
                                "Downloading {pct}% ({} / {})",
                                format_bytes(received),
                                format_bytes(t)
                            )
                        }
                        _ => format!("Downloading {}", format_bytes(received)),
                    };
                }
                NetCompletion::DownloadFinished {
                    id,
                    title,
                    cache_key,
                    path,
                    fps,
                    codec,
                } => {
                    self.net_busy = false;
                    self.net_progress_pct = None;
                    if let Ok(reloaded) = DiskCache::open(self.paths.clone()) {
                        self.cache = reloaded;
                    }
                    self.config.active_wallpaper = Some(ActiveWallpaperRef::Cloud {
                        id,
                        cache_key,
                        title: title.clone(),
                    });
                    self.config.user_stopped = false;
                    let _ = self.config.save_atomic(&self.paths.config_file);
                    self.net_status = format!("Cached and applied '{title}'.");
                    self.active_codec_hint = codec;
                    let _ = self.play_video_file(&path, fps);
                }
                NetCompletion::DownloadError { error } => {
                    self.net_busy = false;
                    self.net_progress_pct = None;
                    self.net_status = format!("Download failed: {error}");
                }
            }
        }
    }

    pub fn active_cache_key(&self) -> Option<&str> {
        match self.config.active_wallpaper {
            Some(ActiveWallpaperRef::Cloud { ref cache_key, .. }) => Some(cache_key.as_str()),
            _ => None,
        }
    }

    pub fn active_wallpaper_title(&self) -> String {
        match &self.config.active_wallpaper {
            Some(ActiveWallpaperRef::Cloud { title, .. }) => title.clone(),
            Some(ActiveWallpaperRef::Local { path, .. }) => Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Local video")
                .to_string(),
            None => "No wallpaper selected".to_string(),
        }
    }

    pub fn clear_cache(&mut self) -> u64 {
        let protected = self.active_cache_key().map(|s| s.to_string());
        let freed = self.cache.clear_all(protected.as_deref());
        self.status_message = format!("Cache cleared (freed {}).", format_bytes(freed));
        freed
    }

    pub fn remove_cached_by_sha256(&mut self, sha256: &str) -> Result<u64, &'static str> {
        let Some(entry) = self.cache.find_by_sha256(sha256).cloned() else {
            return Err("Wallpaper is not currently cached.");
        };
        let protected = self.active_cache_key().map(|s| s.to_string());
        if protected.as_deref() == Some(entry.cache_key.as_str()) {
            return Err("Cannot delete the currently active wallpaper.");
        }
        let freed = self
            .cache
            .remove_entry(&entry.cache_key, protected.as_deref());
        self.net_status = format!(
            "Removed cached '{}' ({}).",
            entry.title,
            format_bytes(freed)
        );
        Ok(freed)
    }

    pub fn apply_startup_setting(&self) {
        if let Err(e) =
            set_launch_at_startup(self.config.launch_at_startup, self.config.start_minimized)
        {
            log_warn!("startup", "Could not update HKCU Run key: {e}");
        }
    }

    pub fn start_video_timer(&self) {
        // Native HWND and DirectComposition modes are fully event/vsync-driven:
        // zero SetTimer CPU wakeups and zero TransferVideoFrame polling!
        if self.motion_player.is_none()
            && self
                .player
                .as_ref()
                .is_some_and(|p| !p.backend.needs_render_timer())
        {
            return;
        }
        let interval = tick_interval_ms(self.active_fps_hint);
        unsafe {
            let _ = SetTimer(self.main_hwnd, TIMER_VIDEO_TICK, interval, None);
        }
    }

    pub fn stop_video_timer(&self) {
        unsafe {
            let _ = KillTimer(self.main_hwnd, TIMER_VIDEO_TICK);
        }
    }

    pub fn cleanup_on_exit(&mut self) {
        self.playback_state = PlaybackState::ShuttingDown;
        self.net_cancel.store(true, Ordering::Relaxed);
        self.stop_video_timer();
        unsafe {
            let _ = KillTimer(self.main_hwnd, TIMER_POWER_POLL);
            let _ = KillTimer(self.main_hwnd, TIMER_PERF_UI);
        }
        self.monitor.release_gpu_counters();
        if let Some(mut sr) = self.sr_player.take() {
            let s = sr.snapshot();
            log_info!(
                "stats",
                "backend=IMFSourceReader decoded={} presented={} dropped={} loops={} gpu_surfaces={} cpu_fallbacks={} last_pts_ms={} res={}x{}",
                s.frames_decoded,
                s.frames_presented,
                s.frames_dropped,
                s.loop_count,
                s.gpu_surfaces,
                s.cpu_fallbacks,
                s.last_pts_ms,
                s.video_w,
                s.video_h
            );
            sr.shutdown();
        }
        if let Some(mut player) = self.player.take() {
            self.poll_cumulative_frame_telemetry(&player);
            let elapsed_ms = self
                .play_started_at
                .map(|t| t.elapsed().as_millis() as u64)
                .unwrap_or(0);
            let rate = player.playback_rate();
            let avg_fps = if elapsed_ms > 0 {
                self.cum_rendered as f64 / (elapsed_ms as f64 / 1000.0)
            } else {
                0.0
            };
            let drop_pct = if self.cum_rendered + self.cum_dropped > 0 {
                self.cum_dropped as f64 / (self.cum_rendered + self.cum_dropped) as f64 * 100.0
            } else {
                0.0
            };
            if let Some(st) = player.frame_stats() {
                log_info!(
                    "stats",
                    "backend={} elapsed_ms={} rate={:.2} avg_fps={:.2} drop_pct={:.2}% raw_r={} raw_d={} corrupted={} cum_r={} cum_d={} loops={} resets={} recreations={} max_poll_gap_ms={}",
                    player.backend.label(),
                    elapsed_ms,
                    rate,
                    avg_fps,
                    drop_pct,
                    st.frames_rendered,
                    st.frames_dropped,
                    st.frames_corrupted,
                    self.cum_rendered,
                    self.cum_dropped,
                    self.loop_count,
                    self.counter_resets,
                    self.decoder_recreations,
                    self.max_loop_stall_ms
                );
            }
            player.shutdown();
            drop(player);
        }
        self.motion_player = None;
        self.detach_wallpaper_host();
        let _ = self.config.save_atomic(&self.paths.config_file);
        log_info!("app", "Clean shutdown complete");
    }
}

fn infer_codec_from_path(path: &Path) -> String {
    let lower = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if lower.contains("hevc") || lower.contains("h265") || lower.contains("265") {
        "hevc".to_string()
    } else if lower.contains("av1") {
        "av1".to_string()
    } else if lower.contains("vp9") {
        "vp9".to_string()
    } else if lower.contains("h264") || lower.contains("264") {
        "h264".to_string()
    } else {
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mp4")
            .to_ascii_lowercase()
    }
}

fn push_net_msg(hwnd_val: isize, inbox: &Arc<Mutex<Vec<NetCompletion>>>, msg: NetCompletion) {
    if let Ok(mut guard) = inbox.lock() {
        guard.push(msg);
    }
    let hwnd = HWND(hwnd_val as *mut std::ffi::c_void);
    if !hwnd.0.is_null() {
        unsafe {
            let _ = PostMessageW(hwnd, WM_APP_NET_EVENT, WPARAM(0), LPARAM(0));
        }
    }
}

//! Hardware-accelerated video playback engine using Windows Media Foundation (`IMFMediaEngine`),
//! Direct3D 11, DXGI, and optional DirectComposition presentation.
//!
//! Backends supported for direct A/B benchmarking:
//! - `FrameServer`: Legacy v1.3.x mode (`CreateInstance(0)`, forced BGRA output, `SetTimer`
//!   polling, `TransferVideoFrame` into a Rust-owned BGRA swap chain).
//! - `HwndRender`: Native Rendering Mode (`MF_MEDIA_ENGINE_PLAYBACK_HWND`, `MF_MEDIA_ENGINE_FORCEMUTE`,
//!   no forced BGRA override, `IMFMediaEngineEx::UpdateVideoStream`, **zero** `SetTimer` polling
//!   and **zero** `TransferVideoFrame` calls from Rust).
//! - `DirectComp`: Windowless DirectComposition visual (`MF_MEDIA_ENGINE_PLAYBACK_VISUAL`,
//!   `EnableWindowlessSwapchainMode`, `GetVideoSwapchainHandle`, `IDCompositionDevice`,
//!   **zero** `SetTimer` polling and **zero** `TransferVideoFrame` calls from Rust).

use std::path::Path;
use std::time::Instant;

use nw_core::config::GpuPreference;
use nw_core::playback::{compute_aspect_fill_norm_src, PlaybackState};
use windows::core::{implement, Interface, BSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Media::MediaFoundation::{
    CLSID_MFMediaEngineClassFactory, IMFAttributes, IMFDXGIDeviceManager, IMFMediaEngine,
    IMFMediaEngineClassFactory, IMFMediaEngineEx, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl,
    MFCreateAttributes, MFCreateDXGIDeviceManager, MFVideoNormalizedRect, MFARGB,
    MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_DXGI_MANAGER, MF_MEDIA_ENGINE_ERR_ABORTED,
    MF_MEDIA_ENGINE_ERR_DECODE, MF_MEDIA_ENGINE_ERR_NETWORK, MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED,
    MF_MEDIA_ENGINE_EVENT_CANPLAY, MF_MEDIA_ENGINE_EVENT_ENDED, MF_MEDIA_ENGINE_EVENT_ERROR,
    MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA, MF_MEDIA_ENGINE_EVENT_PAUSE,
    MF_MEDIA_ENGINE_EVENT_PLAYING, MF_MEDIA_ENGINE_FORCEMUTE, MF_MEDIA_ENGINE_PLAYBACK_HWND,
    MF_MEDIA_ENGINE_PLAYBACK_VISUAL, MF_MEDIA_ENGINE_STATISTIC_FRAMES_CORRUPTED,
    MF_MEDIA_ENGINE_STATISTIC_FRAMES_DROPPED, MF_MEDIA_ENGINE_STATISTIC_FRAMES_PER_SECOND,
    MF_MEDIA_ENGINE_STATISTIC_FRAMES_RENDERED, MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::gpu::{select_preferred_adapter, GpuAdapterInfo};
use crate::{from_windows_err, WinError, WinResult};

/// Custom window message posted from MF worker threads to the main STA thread.
pub const WM_APP_MEDIA_EVENT: u32 = 0x8000 + 42;

/// Selectable Media Foundation presentation backend for benchmarking and validation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PlayerBackend {
    /// Legacy v1.3.x frame-server mode (forced BGRA + `SetTimer` + `TransferVideoFrame`).
    FrameServer,
    /// Native rendering mode (`MF_MEDIA_ENGINE_PLAYBACK_HWND`, zero Rust timer polling).
    #[default]
    HwndRender,
    /// Windowless DirectComposition visual mode (`EnableWindowlessSwapchainMode`).
    DirectComp,
    /// Independent `IMFSourceReader` hardware decode + DXGI swap chain prototype.
    SourceReader,
    /// Runtime Intel oneVPL capability probe (falls back safely to `HwndRender` for demux/present).
    OneVpl,
}

impl PlayerBackend {
    pub fn label(self) -> &'static str {
        match self {
            Self::FrameServer => "FrameServer (BGRA)",
            Self::HwndRender => "Native HWND (MF)",
            Self::DirectComp => "DirectComposition",
            Self::SourceReader => "IMFSourceReader (D3D11)",
            Self::OneVpl => "Intel oneVPL (probe+MF)",
        }
    }

    pub fn from_cli(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "frameserver" | "fs" | "bgra" => Self::FrameServer,
            "dcomp" | "directcomp" | "directcomposition" => Self::DirectComp,
            "sourcereader" | "sr" => Self::SourceReader,
            "onevpl" | "vpl" => Self::OneVpl,
            _ => Self::HwndRender,
        }
    }

    pub fn needs_render_timer(self) -> bool {
        matches!(self, Self::FrameServer)
    }
}

/// Presenter frame statistics returned directly by `IMFMediaEngineEx::GetStatistics`.
#[derive(Debug, Clone, Copy, Default)]
pub struct EngineFrameStats {
    pub frames_rendered: u32,
    pub frames_dropped: u32,
    pub frames_corrupted: u32,
    pub mf_fps: u32,
}

/// Subset of Media Engine events surfaced to the application controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaEventKind {
    LoadedMetadata,
    CanPlay,
    Playing,
    Paused,
    Ended,
    Error(u16),
    Other(u32),
}

impl MediaEventKind {
    pub fn from_raw(event: u32, param1: usize) -> Self {
        if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32 {
            Self::LoadedMetadata
        } else if event == MF_MEDIA_ENGINE_EVENT_CANPLAY.0 as u32 {
            Self::CanPlay
        } else if event == MF_MEDIA_ENGINE_EVENT_PLAYING.0 as u32 {
            Self::Playing
        } else if event == MF_MEDIA_ENGINE_EVENT_PAUSE.0 as u32 {
            Self::Paused
        } else if event == MF_MEDIA_ENGINE_EVENT_ENDED.0 as u32 {
            Self::Ended
        } else if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            Self::Error(param1 as u16)
        } else {
            Self::Other(event)
        }
    }

    pub fn error_description(code: u16) -> &'static str {
        if code as i32 == MF_MEDIA_ENGINE_ERR_ABORTED.0 {
            "Playback aborted"
        } else if code as i32 == MF_MEDIA_ENGINE_ERR_NETWORK.0 {
            "Network error while reading media"
        } else if code as i32 == MF_MEDIA_ENGINE_ERR_DECODE.0 {
            "Video decode error (corrupted file or incompatible codec)"
        } else if code as i32 == MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED.0 {
            "Format or codec not supported (missing Windows Video Extension?)"
        } else {
            "Unknown Media Foundation playback error"
        }
    }
}

#[implement(IMFMediaEngineNotify)]
struct MediaEngineCallback {
    notify_hwnd: isize,
}

impl IMFMediaEngineNotify_Impl for MediaEngineCallback_Impl {
    fn EventNotify(&self, event: u32, param1: usize, _param2: u32) -> windows::core::Result<()> {
        let hwnd = HWND(self.notify_hwnd as *mut std::ffi::c_void);
        if !hwnd.0.is_null() {
            // SAFETY: PostMessageW is thread-safe and delivers the event asynchronously to the UI thread.
            unsafe {
                let _ = PostMessageW(
                    hwnd,
                    WM_APP_MEDIA_EVENT,
                    WPARAM(event as usize),
                    LPARAM(param1 as isize),
                );
            }
        }
        Ok(())
    }
}

/// Manages D3D11 device, optional DXGI/DirectComposition target, and `IMFMediaEngine`.
pub struct MediaEnginePlayer {
    target_hwnd: HWND,
    notify_hwnd: HWND,
    pub backend: PlayerBackend,
    // Drop order matters: Rust drops struct fields top-to-bottom.
    // Release IMFMediaEngine first, then DComp/SwapChain, DXGI manager, Context, and Device last.
    engine: IMFMediaEngine,
    engine_ex: Option<IMFMediaEngineEx>,
    swap_chain: Option<IDXGISwapChain1>,
    dcomp_visual: Option<IDCompositionVisual>,
    dcomp_target: Option<IDCompositionTarget>,
    dcomp_device: Option<IDCompositionDevice>,
    _dxgi_manager: IMFDXGIDeviceManager,
    d3d_context: ID3D11DeviceContext,
    d3d_device: ID3D11Device,
    pub adapter_info: GpuAdapterInfo,
    pub adapter_reason: String,
    pub state: PlaybackState,
    pub width: i32,
    pub height: i32,
    pub video_width: u32,
    pub video_height: u32,
    pub duration_secs: f64,
    pub muted: bool,
    // Actual presented FPS measurement window.
    fps_window_start: Instant,
    fps_frame_count: u32,
    last_rendered_count: u32,
    pub measured_fps: f32,
    pub current_source: Option<String>,
    dcomp_bound: bool,
}

impl MediaEnginePlayer {
    /// Initializes D3D11 + DXGI Device Manager + selected backend + `IMFMediaEngine`.
    pub fn new(
        target_hwnd: HWND,
        notify_hwnd: HWND,
        width: i32,
        height: i32,
        gpu_pref: GpuPreference,
        mute_audio: bool,
    ) -> WinResult<Self> {
        Self::new_with_backend(
            target_hwnd,
            notify_hwnd,
            width,
            height,
            gpu_pref,
            mute_audio,
            PlayerBackend::HwndRender,
        )
    }

    pub fn new_with_backend(
        target_hwnd: HWND,
        notify_hwnd: HWND,
        width: i32,
        height: i32,
        gpu_pref: GpuPreference,
        mute_audio: bool,
        backend: PlayerBackend,
    ) -> WinResult<Self> {
        let w = width.max(1) as u32;
        let h = height.max(1) as u32;

        let selected = select_preferred_adapter(gpu_pref, Some(target_hwnd))?;
        let (d3d_device, d3d_context) = create_d3d11_device(&selected.adapter)?;

        // Enable multithread protection because MF decoder threads share the D3D11 device.
        if let Ok(mt) = d3d_device.cast::<ID3D11Multithread>() {
            // SAFETY: Valid COM interface queried from the freshly created D3D11 device.
            unsafe {
                let _ = mt.SetMultithreadProtected(true);
            }
        }

        let mut reset_token = 0u32;
        let mut dxgi_manager_opt: Option<IMFDXGIDeviceManager> = None;
        // SAFETY: Creates a DXGI device manager bound to our selected D3D11 device.
        unsafe { MFCreateDXGIDeviceManager(&mut reset_token, &mut dxgi_manager_opt) }
            .map_err(|e| from_windows_err("MFCreateDXGIDeviceManager", e))?;
        let dxgi_manager = dxgi_manager_opt
            .ok_or_else(|| WinError::new("MFCreateDXGIDeviceManager", "returned null"))?;
        unsafe { dxgi_manager.ResetDevice(&d3d_device, reset_token) }
            .map_err(|e| from_windows_err("IMFDXGIDeviceManager::ResetDevice", e))?;

        let callback: IMFMediaEngineNotify = MediaEngineCallback {
            notify_hwnd: notify_hwnd.0 as isize,
        }
        .into();

        let mut attrs_opt: Option<IMFAttributes> = None;
        // SAFETY: Standard Media Foundation attribute store creation.
        unsafe { MFCreateAttributes(&mut attrs_opt, 6) }
            .map_err(|e| from_windows_err("MFCreateAttributes", e))?;
        let attrs =
            attrs_opt.ok_or_else(|| WinError::new("MFCreateAttributes", "returned null"))?;
        unsafe {
            attrs
                .SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &callback)
                .map_err(|e| from_windows_err("SetUnknown(CALLBACK)", e))?;
            attrs
                .SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &dxgi_manager)
                .map_err(|e| from_windows_err("SetUnknown(DXGI_MANAGER)", e))?;
        }

        let mut swap_chain = None;
        let mut dcomp_device = None;
        let mut dcomp_target = None;
        let mut dcomp_visual = None;

        match backend {
            PlayerBackend::FrameServer => {
                unsafe {
                    attrs
                        .SetUINT32(
                            &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
                            DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
                        )
                        .map_err(|e| from_windows_err("SetUINT32(OUTPUT_FORMAT)", e))?;
                }
                swap_chain = Some(create_swap_chain(&d3d_device, target_hwnd, w, h)?);
            }
            PlayerBackend::HwndRender | PlayerBackend::OneVpl | PlayerBackend::SourceReader => {
                // Native Rendering Mode: do NOT override OUTPUT_FORMAT to BGRA!
                // Lets Media Foundation use native YUV/NV12/DXVA presentation directly.
                unsafe {
                    attrs
                        .SetUINT64(
                            &MF_MEDIA_ENGINE_PLAYBACK_HWND,
                            target_hwnd.0 as usize as u64,
                        )
                        .map_err(|e| from_windows_err("SetUINT64(PLAYBACK_HWND)", e))?;
                }
            }
            PlayerBackend::DirectComp => {
                let dxgi_dev: IDXGIDevice = d3d_device
                    .cast()
                    .map_err(|e| from_windows_err("cast(IDXGIDevice)", e))?;
                // SAFETY: Creates DirectComposition device bound to our DXGI device.
                let dc_dev: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi_dev) }
                    .map_err(|e| from_windows_err("DCompositionCreateDevice", e))?;
                let dc_tgt = unsafe { dc_dev.CreateTargetForHwnd(target_hwnd, true) }
                    .map_err(|e| from_windows_err("CreateTargetForHwnd", e))?;
                let dc_vis = unsafe { dc_dev.CreateVisual() }
                    .map_err(|e| from_windows_err("CreateVisual", e))?;
                unsafe {
                    // Attach MF's playback visual to the HWND target immediately and commit.
                    // MF manages the visual content directly when MF_MEDIA_ENGINE_PLAYBACK_VISUAL
                    // is set; do NOT combine with EnableWindowlessSwapchainMode(true).
                    dc_tgt
                        .SetRoot(&dc_vis)
                        .map_err(|e| from_windows_err("SetRoot", e))?;
                    dc_dev
                        .Commit()
                        .map_err(|e| from_windows_err("DComp Commit", e))?;
                    // MF_MEDIA_ENGINE_PLAYBACK_VISUAL expects an IUnknown* (IDCompositionVisual),
                    // NOT a UINT64 (which causes MF_E_INVALIDTYPE 0xC00D36BD).
                    attrs
                        .SetUnknown(&MF_MEDIA_ENGINE_PLAYBACK_VISUAL, &dc_vis)
                        .map_err(|e| from_windows_err("SetUnknown(PLAYBACK_VISUAL)", e))?;
                }
                dcomp_device = Some(dc_dev);
                dcomp_target = Some(dc_tgt);
                dcomp_visual = Some(dc_vis);
            }
        }

        // SAFETY: CoCreateInstance for CLSID_MFMediaEngineClassFactory; requires MFStartup + COM init.
        let factory: IMFMediaEngineClassFactory = unsafe {
            CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)
        }
        .map_err(|e| from_windows_err("CoCreateInstance(MFMediaEngineClassFactory)", e))?;

        let create_flags = if mute_audio {
            MF_MEDIA_ENGINE_FORCEMUTE.0 as u32
        } else {
            0
        };
        let engine = unsafe { factory.CreateInstance(create_flags, &attrs) }
            .map_err(|e| from_windows_err("IMFMediaEngineClassFactory::CreateInstance", e))?;
        let engine_ex = engine.cast::<IMFMediaEngineEx>().ok();

        unsafe {
            let _ = engine.SetLoop(true);
            let _ = engine.SetMuted(mute_audio);
            let _ = engine.SetAutoPlay(false);
        }

        let player = Self {
            target_hwnd,
            notify_hwnd,
            backend,
            engine,
            engine_ex,
            swap_chain,
            dcomp_visual,
            dcomp_target,
            dcomp_device,
            _dxgi_manager: dxgi_manager,
            d3d_context,
            d3d_device,
            adapter_info: selected.info,
            adapter_reason: selected.selection_reason,
            state: PlaybackState::Stopped,
            width: w as i32,
            height: h as i32,
            video_width: 0,
            video_height: 0,
            duration_secs: 0.0,
            muted: mute_audio,
            fps_window_start: Instant::now(),
            fps_frame_count: 0,
            last_rendered_count: 0,
            measured_fps: 0.0,
            current_source: None,
            dcomp_bound: false,
        };
        if backend != PlayerBackend::FrameServer {
            player.update_native_video_rect();
        }
        Ok(player)
    }

    /// Reads real frame counters directly from `IMFMediaEngineEx::GetStatistics`.
    pub fn frame_stats(&self) -> Option<EngineFrameStats> {
        let ex = self.engine_ex.as_ref()?;
        let read_u32 = |id| -> u32 {
            // SAFETY: Standard PROPVARIANT query from IMFMediaEngineEx.
            let Ok(pv) = (unsafe { ex.GetStatistics(id) }) else {
                return 0;
            };
            let raw = pv.as_raw();
            // VT_UI4 = 19, VT_I4 = 3
            unsafe {
                let vt = raw.Anonymous.Anonymous.vt;
                if vt == 19 {
                    raw.Anonymous.Anonymous.Anonymous.ulVal
                } else if vt == 3 {
                    raw.Anonymous.Anonymous.Anonymous.lVal.max(0) as u32
                } else {
                    0
                }
            }
        };
        Some(EngineFrameStats {
            frames_rendered: read_u32(MF_MEDIA_ENGINE_STATISTIC_FRAMES_RENDERED),
            frames_dropped: read_u32(MF_MEDIA_ENGINE_STATISTIC_FRAMES_DROPPED),
            frames_corrupted: read_u32(MF_MEDIA_ENGINE_STATISTIC_FRAMES_CORRUPTED),
            mf_fps: read_u32(MF_MEDIA_ENGINE_STATISTIC_FRAMES_PER_SECOND),
        })
    }

    /// Refreshes `measured_fps` in native rendering modes from MF's own frame counter.
    pub fn refresh_native_fps(&mut self) {
        if self.backend == PlayerBackend::FrameServer {
            return;
        }
        if let Some(st) = self.frame_stats() {
            let elapsed = self.fps_window_start.elapsed().as_secs_f32();
            if elapsed >= 0.8 {
                if st.frames_rendered >= self.last_rendered_count {
                    let delta = st.frames_rendered - self.last_rendered_count;
                    self.measured_fps = delta as f32 / elapsed;
                } else if st.mf_fps > 0 {
                    self.measured_fps = st.mf_fps as f32;
                }
                self.last_rendered_count = st.frames_rendered;
                self.fps_window_start = Instant::now();
            }
        }
    }

    /// Commits the DirectComposition visual tree after MF attaches its playback visual.
    pub fn try_bind_dcomp_surface(&mut self) {
        if self.backend != PlayerBackend::DirectComp {
            return;
        }
        let (Some(dc_dev), Some(dc_tgt), Some(dc_vis)) = (
            self.dcomp_device.as_ref(),
            self.dcomp_target.as_ref(),
            self.dcomp_visual.as_ref(),
        ) else {
            return;
        };
        // SAFETY: Ensures visual root stays attached and commits any pending MF visual updates.
        unsafe {
            if !self.dcomp_bound {
                let _ = dc_tgt.SetRoot(dc_vis);
                self.dcomp_bound = true;
            }
            let _ = dc_dev.Commit();
        }
    }

    /// Updates aspect-fill destination rect for native `HwndRender` / `DirectComp` modes.
    pub fn update_native_video_rect(&self) {
        let Some(ref ex) = self.engine_ex else {
            return;
        };
        let vw = self.video_width.max(self.width as u32);
        let vh = self.video_height.max(self.height as u32);
        let src_norm = compute_aspect_fill_norm_src(vw, vh, self.width, self.height);
        let src_rect = MFVideoNormalizedRect {
            left: src_norm.left,
            top: src_norm.top,
            right: src_norm.right,
            bottom: src_norm.bottom,
        };
        let exact_1to1 =
            self.video_width == self.width as u32 && self.video_height == self.height as u32;
        let psrc = (!exact_1to1).then_some(&src_rect as *const MFVideoNormalizedRect);
        let dst = RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };
        let bg = MFARGB {
            rgbBlue: 0,
            rgbGreen: 0,
            rgbRed: 0,
            rgbAlpha: 255,
        };
        // SAFETY: Tells MF's native presenter the exact viewport & crop rect.
        unsafe {
            let _ = ex.UpdateVideoStream(psrc, Some(&dst as *const RECT), Some(&bg as *const _));
        }
    }

    /// Loads a local video file and begins playback when ready.
    pub fn load_file(&mut self, path: &Path) -> WinResult<()> {
        if !path.exists() {
            return Err(WinError::new(
                "load_file",
                format!("video file does not exist: {}", path.display()),
            ));
        }
        let path_str = path.to_string_lossy().to_string();
        let file_uri = path_to_file_uri(path);
        let bstr = BSTR::from(&file_uri);
        // SAFETY: Passing valid percent-encoded file:/// BSTR URI to IMFMediaEngine.
        unsafe {
            self.engine
                .SetLoop(true)
                .map_err(|e| from_windows_err("SetLoop", e))?;
            self.engine
                .SetMuted(self.muted)
                .map_err(|e| from_windows_err("SetMuted", e))?;
            self.engine
                .SetSource(&bstr)
                .map_err(|e| from_windows_err("SetSource", e))?;
            self.engine
                .Load()
                .map_err(|e| from_windows_err("Load", e))?;
        }
        self.current_source = Some(path_str);
        self.state = PlaybackState::Loading;
        self.video_width = 0;
        self.video_height = 0;
        self.duration_secs = 0.0;
        self.dcomp_bound = false;
        self.reset_fps_counter();
        Ok(())
    }

    pub fn play(&mut self) -> WinResult<()> {
        // SAFETY: Standard IMFMediaEngine play call.
        unsafe { self.engine.Play() }.map_err(|e| from_windows_err("Play", e))?;
        self.state = PlaybackState::Playing;
        self.reset_fps_counter();
        if self.backend == PlayerBackend::DirectComp {
            self.try_bind_dcomp_surface();
        }
        Ok(())
    }

    pub fn pause(&mut self) {
        // SAFETY: Standard IMFMediaEngine pause call.
        let _ = unsafe { self.engine.Pause() };
        self.state = PlaybackState::UserPaused;
        self.measured_fps = 0.0;
    }

    pub fn auto_pause(&mut self) {
        // SAFETY: Standard IMFMediaEngine pause call for automatic policy pause.
        let _ = unsafe { self.engine.Pause() };
        self.state = PlaybackState::AutoPaused;
        self.measured_fps = 0.0;
    }

    pub fn stop(&mut self) {
        // SAFETY: Pause and clear source to halt decoding and release frame buffers.
        unsafe {
            let _ = self.engine.Pause();
            let _ = self.engine.SetSource(&BSTR::new());
            let _ = self.engine.SetCurrentTime(0.0);
        }
        self.current_source = None;
        self.state = PlaybackState::Stopped;
        self.measured_fps = 0.0;
    }

    pub fn seek(&mut self, seconds: f64) -> WinResult<()> {
        let clamped = if self.duration_secs > 0.0 {
            seconds.clamp(0.0, self.duration_secs)
        } else {
            seconds.max(0.0)
        };
        unsafe { self.engine.SetCurrentTime(clamped) }
            .map_err(|e| from_windows_err("SetCurrentTime", e))
    }

    pub fn playback_rate(&self) -> f64 {
        // SAFETY: Read-only IMFMediaEngine playback rate query.
        let r = unsafe { self.engine.GetPlaybackRate() };
        if r.is_finite() {
            r
        } else {
            1.0
        }
    }

    /// Returns the current playback timestamp in seconds (`0.0` if unavailable).
    pub fn current_time_secs(&self) -> f64 {
        // SAFETY: Standard IMFMediaEngine read-only timestamp query.
        let t = unsafe { self.engine.GetCurrentTime() };
        if t.is_finite() && t >= 0.0 {
            t
        } else {
            0.0
        }
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        unsafe {
            let _ = self.engine.SetMuted(muted);
        }
    }

    /// Refreshes cached video metadata once `MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA` fires.
    pub fn refresh_metadata(&mut self) {
        let mut vw = 0u32;
        let mut vh = 0u32;
        // SAFETY: Queries decoded native video dimensions and duration from IMFMediaEngine.
        unsafe {
            if self
                .engine
                .GetNativeVideoSize(Some(&mut vw), Some(&mut vh))
                .is_ok()
            {
                self.video_width = vw;
                self.video_height = vh;
            }
            let d = self.engine.GetDuration();
            if d.is_finite() && d > 0.0 {
                self.duration_secs = d;
            }
        }
        if self.backend != PlayerBackend::FrameServer {
            self.update_native_video_rect();
            if self.backend == PlayerBackend::DirectComp {
                self.try_bind_dcomp_surface();
            }
        }
    }

    /// Legacy Frame-Server render tick. No-op in `HwndRender` and `DirectComp` modes.
    pub fn tick_render(&mut self) -> WinResult<bool> {
        if self.state != PlaybackState::Playing || self.backend != PlayerBackend::FrameServer {
            return Ok(false);
        }
        let Some(ref swap_chain) = self.swap_chain else {
            return Ok(false);
        };
        let mut pts = 0i64;
        // SAFETY: Call OnVideoStreamTick via vtable directly so we distinguish S_OK (0 = new frame)
        // from S_FALSE (1 = no new frame yet); windows-rs .map() treats both as Ok.
        let hr = unsafe {
            (Interface::vtable(&self.engine).OnVideoStreamTick)(self.engine.as_raw(), &mut pts)
        };
        if hr != windows::Win32::Foundation::S_OK {
            return Ok(false);
        }

        let back_buffer: ID3D11Texture2D =
            unsafe { swap_chain.GetBuffer(0) }.map_err(|e| from_windows_err("GetBuffer(0)", e))?;

        let exact_1to1 =
            self.video_width == self.width as u32 && self.video_height == self.height as u32;
        let src_norm = compute_aspect_fill_norm_src(
            self.video_width.max(self.width as u32),
            self.video_height.max(self.height as u32),
            self.width,
            self.height,
        );
        let src_rect = MFVideoNormalizedRect {
            left: src_norm.left,
            top: src_norm.top,
            right: src_norm.right,
            bottom: src_norm.bottom,
        };
        let psrc = (!exact_1to1).then_some(&src_rect as *const MFVideoNormalizedRect);
        let dst = RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };
        let bg = MFARGB {
            rgbBlue: 0,
            rgbGreen: 0,
            rgbRed: 0,
            rgbAlpha: 255,
        };

        // SAFETY: Transfers GPU decoded video texture directly to swap chain back buffer.
        unsafe {
            self.engine
                .TransferVideoFrame(&back_buffer, psrc, &dst, Some(&bg))
                .map_err(|e| from_windows_err("TransferVideoFrame", e))?;
            let _ = swap_chain.Present(1, DXGI_PRESENT(0));
        }

        self.fps_frame_count += 1;
        let elapsed = self.fps_window_start.elapsed().as_secs_f32();
        if elapsed >= 1.0 {
            self.measured_fps = self.fps_frame_count as f32 / elapsed;
            self.fps_frame_count = 0;
            self.fps_window_start = Instant::now();
        }
        Ok(true)
    }

    /// Resizes presenter viewport after resolution or DPI changes.
    pub fn resize(&mut self, width: i32, height: i32) -> WinResult<()> {
        let w = width.max(1) as u32;
        let h = height.max(1) as u32;
        if w as i32 == self.width && h as i32 == self.height {
            return Ok(());
        }
        self.width = w as i32;
        self.height = h as i32;
        if let Some(ref swap_chain) = self.swap_chain {
            // SAFETY: Caller ensures no outstanding back-buffer references exist.
            unsafe {
                swap_chain
                    .ResizeBuffers(2, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0))
                    .map_err(|e| from_windows_err("ResizeBuffers", e))?;
            }
        } else {
            self.update_native_video_rect();
        }
        Ok(())
    }

    /// Suspends playback for sleep/lock states.
    pub fn suspend(&mut self) {
        unsafe {
            let _ = self.engine.Pause();
        }
        self.state = PlaybackState::AutoPaused;
        self.measured_fps = 0.0;
    }

    /// Explicitly shuts down the Media Engine and flushes D3D11 state before drop.
    pub fn shutdown(&mut self) {
        unsafe {
            let _ = self.engine.Pause();
            let _ = self.engine.SetSource(&BSTR::new());
            let _ = self.engine.Shutdown();
            if let Some(ref dc_tgt) = self.dcomp_target {
                let _ = dc_tgt.SetRoot(None);
            }
            if let Some(ref dc_dev) = self.dcomp_device {
                let _ = dc_dev.Commit();
            }
            self.d3d_context.ClearState();
            self.d3d_context.Flush();
        }
        self.state = PlaybackState::Stopped;
        self.measured_fps = 0.0;
    }

    #[allow(dead_code)]
    pub fn handles(&self) -> (HWND, HWND) {
        (self.target_hwnd, self.notify_hwnd)
    }

    #[allow(dead_code)]
    pub fn device(&self) -> &ID3D11Device {
        &self.d3d_device
    }

    fn reset_fps_counter(&mut self) {
        self.fps_window_start = Instant::now();
        self.fps_frame_count = 0;
        self.last_rendered_count = 0;
        self.measured_fps = 0.0;
    }
}

impl Drop for MediaEnginePlayer {
    fn drop(&mut self) {
        // SAFETY: Guarantee IMFMediaEngine shuts down and D3D11 context flushes before drop.
        unsafe {
            let _ = self.engine.Shutdown();
            self.d3d_context.ClearState();
            self.d3d_context.Flush();
        }
    }
}

fn create_d3d11_device(
    adapter: &windows::Win32::Graphics::Dxgi::IDXGIAdapter1,
) -> WinResult<(ID3D11Device, ID3D11DeviceContext)> {
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;

    // Try with VIDEO_SUPPORT first (preferred for DXVA hardware decoding); fallback without it.
    // SAFETY: Passing explicit adapter requires D3D_DRIVER_TYPE_UNKNOWN per D3D11 docs.
    let hr = unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            None,
            flags,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    };
    if hr.is_err() {
        unsafe {
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(|e| from_windows_err("D3D11CreateDevice", e))?;
    }

    Ok((
        device.ok_or_else(|| WinError::new("D3D11CreateDevice", "null device"))?,
        context.ok_or_else(|| WinError::new("D3D11CreateDevice", "null context"))?,
    ))
}

fn create_swap_chain(
    d3d_device: &ID3D11Device,
    hwnd: HWND,
    width: u32,
    height: u32,
) -> WinResult<IDXGISwapChain1> {
    let dxgi_device: IDXGIDevice = d3d_device
        .cast()
        .map_err(|e| from_windows_err("cast(IDXGIDevice)", e))?;
    let adapter =
        unsafe { dxgi_device.GetAdapter() }.map_err(|e| from_windows_err("GetAdapter", e))?;
    let factory: IDXGIFactory2 = unsafe { adapter.GetParent() }
        .map_err(|e| from_windows_err("GetParent(IDXGIFactory2)", e))?;

    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        Stereo: false.into(),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        Flags: 0,
    };

    // SAFETY: Creates a flip-model swap chain targeting our wallpaper host HWND.
    unsafe { factory.CreateSwapChainForHwnd(d3d_device, hwnd, &desc, None, None) }
        .map_err(|e| from_windows_err("CreateSwapChainForHwnd", e))
}

/// Converts a local Windows path into a properly percent-encoded `file:///` URI
/// so Media Foundation handles spaces, `#`, `%`, and Unicode cleanly.
fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix("\\\\?\\").unwrap_or(&raw);
    let normalized = stripped.replace('\\', "/");
    let mut uri = String::with_capacity(normalized.len() + 16);
    uri.push_str("file:///");
    for byte in normalized.bytes() {
        let safe =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/' | b':');
        if safe {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

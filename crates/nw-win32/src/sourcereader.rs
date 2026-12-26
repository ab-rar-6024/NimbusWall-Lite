//! Independent experimental rendering backend using `IMFSourceReader` + hardware MFT
//! transforms + `IMFDXGIDeviceManager` + DXGI flip-model swap chain (`DXGI_SCALING_STRETCH`).
//!
//! Uses a dedicated MTA decode/present thread paced strictly by video sample timestamps.
//! Seamless looping via `SetCurrentPosition(0)` — **zero decoder recreation on loop**.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use nw_core::config::GpuPreference;
use windows::core::{Interface, GUID, PCWSTR, PROPVARIANT};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaType,
    IMFSourceReader, MFCreateAttributes, MFCreateDXGIDeviceManager, MFCreateMediaType,
    MFCreateSourceReaderFromURL, MFVideoFormat_RGB32, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE,
    MF_MT_SUBTYPE, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READERF_ERROR, MF_SOURCE_READER_D3D_MANAGER, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::gpu::select_preferred_adapter;
use crate::{from_windows_err, to_wide_null, WinError, WinResult};

#[derive(Debug, Clone, Default)]
pub struct SourceReaderStats {
    pub frames_decoded: u64,
    pub frames_presented: u64,
    pub frames_dropped: u64,
    pub loop_count: u32,
    pub gpu_surfaces: u64,
    pub cpu_fallbacks: u64,
    pub last_pts_ms: u64,
    pub video_w: u32,
    pub video_h: u32,
}

struct SharedStats {
    decoded: AtomicU64,
    presented: AtomicU64,
    dropped: AtomicU64,
    loops: AtomicU32,
    gpu_surfaces: AtomicU64,
    cpu_fallbacks: AtomicU64,
    last_pts_ms: AtomicU64,
    video_w: AtomicU32,
    video_h: AtomicU32,
}

impl Default for SharedStats {
    fn default() -> Self {
        Self {
            decoded: AtomicU64::new(0),
            presented: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            loops: AtomicU32::new(0),
            gpu_surfaces: AtomicU64::new(0),
            cpu_fallbacks: AtomicU64::new(0),
            last_pts_ms: AtomicU64::new(0),
            video_w: AtomicU32::new(0),
            video_h: AtomicU32::new(0),
        }
    }
}

pub struct SourceReaderPlayer {
    stop_flag: Arc<AtomicBool>,
    pause_flag: Arc<AtomicBool>,
    stats: Arc<SharedStats>,
    worker: Option<JoinHandle<()>>,
    pub adapter_name: String,
}

impl SourceReaderPlayer {
    pub fn start(target_hwnd: HWND, path: &Path, gpu_pref: GpuPreference) -> WinResult<Self> {
        if !path.exists() {
            return Err(WinError::new(
                "SourceReaderPlayer::start",
                format!("file not found: {}", path.display()),
            ));
        }
        let selected = select_preferred_adapter(gpu_pref, Some(target_hwnd))?;
        let adapter_name = selected.info.description.clone();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let pause_flag = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(SharedStats::default());

        let stop_t = stop_flag.clone();
        let pause_t = pause_flag.clone();
        let stats_t = stats.clone();
        let path_owned: PathBuf = path.to_path_buf();
        let hwnd_raw = target_hwnd.0 as usize;

        let worker = thread::Builder::new()
            .name("nw-sourcereader".to_string())
            .spawn(move || {
                // SAFETY: Dedicated MTA thread for SourceReader + D3D11 + DXGI swap chain.
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
                if let Err(e) = run_worker(hwnd, &path_owned, gpu_pref, &stop_t, &pause_t, &stats_t)
                {
                    nw_core::log_error!("sourcereader", "worker failed: {e}");
                }
                unsafe { CoUninitialize() };
            })
            .map_err(|e| WinError::new("spawn(nw-sourcereader)", e.to_string()))?;

        Ok(Self {
            stop_flag,
            pause_flag,
            stats,
            worker: Some(worker),
            adapter_name,
        })
    }

    pub fn set_paused(&self, paused: bool) {
        self.pause_flag.store(paused, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> SourceReaderStats {
        SourceReaderStats {
            frames_decoded: self.stats.decoded.load(Ordering::Relaxed),
            frames_presented: self.stats.presented.load(Ordering::Relaxed),
            frames_dropped: self.stats.dropped.load(Ordering::Relaxed),
            loop_count: self.stats.loops.load(Ordering::Relaxed),
            gpu_surfaces: self.stats.gpu_surfaces.load(Ordering::Relaxed),
            cpu_fallbacks: self.stats.cpu_fallbacks.load(Ordering::Relaxed),
            last_pts_ms: self.stats.last_pts_ms.load(Ordering::Relaxed),
            video_w: self.stats.video_w.load(Ordering::Relaxed),
            video_h: self.stats.video_h.load(Ordering::Relaxed),
        }
    }

    pub fn shutdown(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for SourceReaderPlayer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_worker(
    hwnd: HWND,
    path: &Path,
    gpu_pref: GpuPreference,
    stop: &AtomicBool,
    pause: &AtomicBool,
    stats: &SharedStats,
) -> WinResult<()> {
    let selected = select_preferred_adapter(gpu_pref, Some(hwnd))?;
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let mut dev_opt: Option<ID3D11Device> = None;
    let mut ctx_opt: Option<ID3D11DeviceContext> = None;
    unsafe {
        D3D11CreateDevice(
            &selected.adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut dev_opt),
            None,
            Some(&mut ctx_opt),
        )
        .map_err(|e| from_windows_err("D3D11CreateDevice(sr)", e))?;
    }
    let d3d_dev = dev_opt.ok_or_else(|| WinError::new("D3D11CreateDevice(sr)", "null device"))?;
    let d3d_ctx = ctx_opt.ok_or_else(|| WinError::new("D3D11CreateDevice(sr)", "null ctx"))?;
    if let Ok(mt) = d3d_dev.cast::<ID3D11Multithread>() {
        unsafe {
            let _ = mt.SetMultithreadProtected(true);
        }
    }

    let mut reset_token = 0u32;
    let mut mgr_opt: Option<IMFDXGIDeviceManager> = None;
    unsafe { MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr_opt) }
        .map_err(|e| from_windows_err("MFCreateDXGIDeviceManager(sr)", e))?;
    let mgr = mgr_opt.ok_or_else(|| WinError::new("MFCreateDXGIDeviceManager(sr)", "null"))?;
    unsafe { mgr.ResetDevice(&d3d_dev, reset_token) }
        .map_err(|e| from_windows_err("ResetDevice(sr)", e))?;

    let mut attrs_opt: Option<IMFAttributes> = None;
    unsafe { MFCreateAttributes(&mut attrs_opt, 3) }
        .map_err(|e| from_windows_err("MFCreateAttributes(sr)", e))?;
    let attrs = attrs_opt.ok_or_else(|| WinError::new("MFCreateAttributes(sr)", "null"))?;
    unsafe {
        // Note: MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING conflicts with D3D_MANAGER +
        // ENABLE_HARDWARE_TRANSFORMS (returns E_INVALIDARG 0x80070057).
        let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
        let _ = attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &mgr);
    }

    let wide = to_wide_null(&path.to_string_lossy());
    let reader: IMFSourceReader =
        unsafe { MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), &attrs) }
            .map_err(|e| from_windows_err("MFCreateSourceReaderFromURL", e))?;

    // Configure native hardware output type (NV12) to measure pure DXVA decode floor
    // with zero forced CPU RGB32 conversion.
    let mut set_ok = false;
    let mut is_nv12 = false;
    for (subtype, nv12) in [
        (
            windows::Win32::Media::MediaFoundation::MFVideoFormat_NV12,
            true,
        ),
        (
            windows::Win32::Media::MediaFoundation::MFVideoFormat_ARGB32,
            false,
        ),
        (MFVideoFormat_RGB32, false),
    ] {
        let out_mt: IMFMediaType =
            unsafe { MFCreateMediaType() }.map_err(|e| from_windows_err("MFCreateMediaType", e))?;
        unsafe {
            let _ = out_mt.SetGUID(
                &MF_MT_MAJOR_TYPE,
                &windows::Win32::Media::MediaFoundation::MFMediaType_Video,
            );
            let _ = out_mt.SetGUID(&MF_MT_SUBTYPE, &subtype);
            if reader
                .SetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, None, &out_mt)
                .is_ok()
            {
                set_ok = true;
                is_nv12 = nv12;
                break;
            }
        }
    }
    if !set_ok {
        return Err(WinError::new(
            "SetCurrentMediaType",
            "NV12/ARGB32/RGB32 not accepted with D3D manager",
        ));
    }
    nw_core::log_info!(
        "sourcereader",
        "Negotiated hardware output subtype: {} (nv12_pure_decode={is_nv12})",
        if is_nv12 { "NV12" } else { "ARGB32/RGB32" }
    );

    let cur_mt = unsafe {
        reader
            .GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32)
            .map_err(|e| from_windows_err("GetCurrentMediaType", e))?
    };
    let packed = unsafe { cur_mt.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0) };
    let vw = (packed >> 32).max(1) as u32;
    let vh = (packed & 0xFFFF_FFFF).max(1) as u32;
    stats.video_w.store(vw, Ordering::Relaxed);
    stats.video_h.store(vh, Ordering::Relaxed);

    // Size swap chain to exact decoded dimensions and rely on DXGI_SCALING_STRETCH
    // so DWM/display engine handles aspect scaling with zero extra shader pass.
    let dxgi_dev: IDXGIDevice = d3d_dev
        .cast()
        .map_err(|e| from_windows_err("cast(IDXGIDevice)", e))?;
    let adapter =
        unsafe { dxgi_dev.GetAdapter() }.map_err(|e| from_windows_err("GetAdapter", e))?;
    let factory: IDXGIFactory2 = unsafe { adapter.GetParent() }
        .map_err(|e| from_windows_err("GetParent(IDXGIFactory2)", e))?;
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: vw,
        Height: vh,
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
    let swap_chain: IDXGISwapChain1 =
        unsafe { factory.CreateSwapChainForHwnd(&d3d_dev, hwnd, &desc, None, None) }
            .map_err(|e| from_windows_err("CreateSwapChainForHwnd(sr)", e))?;

    let mut loop_origin = Instant::now();
    let mut first_pts_100ns: Option<i64> = None;

    while !stop.load(Ordering::Relaxed) {
        if pause.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(50));
            loop_origin = Instant::now();
            first_pts_100ns = None;
            continue;
        }

        let mut flags = 0u32;
        let mut ts_100ns = 0i64;
        let mut sample_opt = None;
        let res = unsafe {
            reader.ReadSample(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                0,
                None,
                Some(&mut flags),
                Some(&mut ts_100ns),
                Some(&mut sample_opt),
            )
        };
        if res.is_err() || (flags & MF_SOURCE_READERF_ERROR.0 as u32) != 0 {
            break;
        }
        if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
            // Seamless in-place loop — zero decoder/reader/device recreation!
            let zero = PROPVARIANT::from(0i64);
            unsafe {
                let _ = reader.SetCurrentPosition(&GUID::zeroed(), &zero);
            }
            stats.loops.fetch_add(1, Ordering::Relaxed);
            loop_origin = Instant::now();
            first_pts_100ns = None;
            continue;
        }
        let Some(sample) = sample_opt else {
            continue;
        };
        stats.decoded.fetch_add(1, Ordering::Relaxed);

        let base_pts = *first_pts_100ns.get_or_insert(ts_100ns);
        let rel_100ns = (ts_100ns - base_pts).max(0);
        stats
            .last_pts_ms
            .store((rel_100ns / 10_000) as u64, Ordering::Relaxed);
        let target_time = loop_origin + Duration::from_nanos((rel_100ns as u64) * 100);
        let now = Instant::now();
        if target_time > now {
            thread::sleep(target_time - now);
        } else if now.duration_since(target_time) > Duration::from_millis(40) {
            stats.dropped.fetch_add(1, Ordering::Relaxed);
            continue;
        }

        // Prefer GPU-to-GPU copy via IMFDXGIBuffer::GetResource (zero CPU readback).
        let buf_opt: Option<IMFMediaBuffer> = unsafe { sample.GetBufferByIndex(0).ok() };
        let Some(buf) = buf_opt else { continue };
        if is_nv12 {
            // Pure NV12 DXVA decode benchmark path: verifies real GPU surface receipt
            // without introducing an extra NV12->BGRA color-conversion pass.
            if let Ok(dxgi_buf) = buf.cast::<IMFDXGIBuffer>() {
                let mut raw_tex: *mut std::ffi::c_void = std::ptr::null_mut();
                if unsafe { dxgi_buf.GetResource(&ID3D11Texture2D::IID, &mut raw_tex) }.is_ok()
                    && !raw_tex.is_null()
                {
                    let _tex = unsafe { ID3D11Texture2D::from_raw(raw_tex) };
                    stats.gpu_surfaces.fetch_add(1, Ordering::Relaxed);
                }
            }
            continue;
        }
        let back_buffer: ID3D11Texture2D = match unsafe { swap_chain.GetBuffer(0) } {
            Ok(bb) => bb,
            Err(_) => continue,
        };

        let mut copied_gpu = false;
        if let Ok(dxgi_buf) = buf.cast::<IMFDXGIBuffer>() {
            let mut raw_tex: *mut std::ffi::c_void = std::ptr::null_mut();
            if unsafe { dxgi_buf.GetResource(&ID3D11Texture2D::IID, &mut raw_tex) }.is_ok()
                && !raw_tex.is_null()
            {
                let src_tex = unsafe { ID3D11Texture2D::from_raw(raw_tex) };
                let subidx = unsafe { dxgi_buf.GetSubresourceIndex().unwrap_or(0) };
                let src_box = D3D11_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: vw,
                    bottom: vh,
                    back: 1,
                };
                unsafe {
                    d3d_ctx.CopySubresourceRegion(
                        &back_buffer,
                        0,
                        0,
                        0,
                        0,
                        &src_tex,
                        subidx,
                        Some(&src_box),
                    );
                }
                stats.gpu_surfaces.fetch_add(1, Ordering::Relaxed);
                copied_gpu = true;
            }
        }
        if !copied_gpu {
            let mut raw_ptr: *mut u8 = std::ptr::null_mut();
            let mut max_len = 0u32;
            let mut cur_len = 0u32;
            if unsafe { buf.Lock(&mut raw_ptr, Some(&mut max_len), Some(&mut cur_len)) }.is_ok() {
                if !raw_ptr.is_null() && cur_len >= vw * vh * 4 {
                    unsafe {
                        d3d_ctx.UpdateSubresource(
                            &back_buffer,
                            0,
                            None,
                            raw_ptr as *const _,
                            vw * 4,
                            vw * vh * 4,
                        );
                    }
                    stats.cpu_fallbacks.fetch_add(1, Ordering::Relaxed);
                }
                unsafe {
                    let _ = buf.Unlock();
                }
            }
        }

        unsafe {
            let _ = swap_chain.Present(1, DXGI_PRESENT(0));
        }
        stats.presented.fetch_add(1, Ordering::Relaxed);
    }

    unsafe {
        d3d_ctx.ClearState();
        d3d_ctx.Flush();
    }
    Ok(())
}

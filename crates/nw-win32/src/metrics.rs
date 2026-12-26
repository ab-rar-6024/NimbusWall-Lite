//! Real process resource telemetry:
//! - CPU %, Private Committed, Total Working Set via `GetProcessTimes` / `GetProcessMemoryInfo`
//! - Private Working Set, GPU engines (VideoDecode, VideoProcessing, Copy, 3D), and
//!   process-attributed GPU Shared / Dedicated memory via Windows PDH counters.
//!
//! PDH handles are optional and only created when explicitly enabled (e.g. while the
//! Settings window is open) and closed deterministically on drop so background playback
//! has zero monitoring overhead.

use std::time::Instant;

use windows::core::PCWSTR;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhExpandWildCardPathW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

use crate::to_wide_null;

#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessMetrics {
    pub cpu_percent: f32,
    /// True process Private Working Set (matches Task Manager "Memory (active private working set)").
    pub private_working_set_mb: Option<f32>,
    /// Private committed virtual bytes (`PROCESS_MEMORY_COUNTERS_EX::PrivateUsage`).
    pub private_committed_mb: f32,
    /// Total working set (`PROCESS_MEMORY_COUNTERS_EX::WorkingSetSize`).
    pub total_working_set_mb: f32,
    /// Process-specific GPU engine utilization (None = counter unavailable).
    pub gpu_video_decode_pct: Option<f32>,
    pub gpu_video_processing_pct: Option<f32>,
    pub gpu_copy_pct: Option<f32>,
    pub gpu_3d_pct: Option<f32>,
    /// Process-attributed GPU memory usage in MB (None = counter unavailable).
    pub gpu_shared_mb: Option<f32>,
    pub gpu_dedicated_mb: Option<f32>,
}

/// Optional PDH handle bundle, created only while the UI monitors metrics.
struct PdhSampler {
    query: isize,
    priv_ws_counter: Option<isize>,
    gpu_decode_counters: Vec<isize>,
    gpu_vp_counters: Vec<isize>,
    gpu_copy_counters: Vec<isize>,
    gpu_3d_counters: Vec<isize>,
    gpu_shared_counters: Vec<isize>,
    gpu_ded_counters: Vec<isize>,
    primed: bool,
}

impl PdhSampler {
    fn open(pid: u32) -> Option<Self> {
        let mut query: isize = 0;
        // SAFETY: Opens a standard local PDH performance query.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }

        let priv_ws_counter = {
            let exe_name = std::env::current_exe()
                .ok()
                .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "NimbusWallLite".to_string());
            let path = format!("\\Process({exe_name})\\Working Set - Private");
            add_counter(query, &path)
        };

        let gpu_decode_counters = expand_and_add(
            query,
            &format!("\\GPU Engine(*pid_{pid}_*engtype_VideoDecode*)\\Utilization Percentage"),
        );
        let gpu_vp_counters = expand_and_add(
            query,
            &format!("\\GPU Engine(*pid_{pid}_*engtype_VideoProcessing*)\\Utilization Percentage"),
        );
        let gpu_copy_counters = expand_and_add(
            query,
            &format!("\\GPU Engine(*pid_{pid}_*engtype_Copy*)\\Utilization Percentage"),
        );
        let gpu_3d_counters = expand_and_add(
            query,
            &format!("\\GPU Engine(*pid_{pid}_*engtype_3D*)\\Utilization Percentage"),
        );
        let gpu_shared_counters = expand_and_add(
            query,
            &format!("\\GPU Process Memory(*pid_{pid}_*)\\Shared Usage"),
        );
        let gpu_ded_counters = expand_and_add(
            query,
            &format!("\\GPU Process Memory(*pid_{pid}_*)\\Dedicated Usage"),
        );

        // Prime first sample so rate counters compute deltas on the next call.
        let _ = unsafe { PdhCollectQueryData(query) };

        Some(Self {
            query,
            priv_ws_counter,
            gpu_decode_counters,
            gpu_vp_counters,
            gpu_copy_counters,
            gpu_3d_counters,
            gpu_shared_counters,
            gpu_ded_counters,
            primed: true,
        })
    }

    fn collect_into(&mut self, m: &mut ProcessMetrics) {
        if !self.primed {
            return;
        }
        // SAFETY: Collects fresh samples from our open PDH query.
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return;
        }
        if let Some(c) = self.priv_ws_counter {
            m.private_working_set_mb = read_double(c).map(|b| (b / (1024.0 * 1024.0)) as f32);
        }
        m.gpu_video_decode_pct =
            sum_doubles(&self.gpu_decode_counters).map(|v| v.min(100.0) as f32);
        m.gpu_video_processing_pct =
            sum_doubles(&self.gpu_vp_counters).map(|v| v.min(100.0) as f32);
        m.gpu_copy_pct = sum_doubles(&self.gpu_copy_counters).map(|v| v.min(100.0) as f32);
        m.gpu_3d_pct = sum_doubles(&self.gpu_3d_counters).map(|v| v.min(100.0) as f32);
        m.gpu_shared_mb =
            sum_doubles(&self.gpu_shared_counters).map(|b| (b / (1024.0 * 1024.0)) as f32);
        m.gpu_dedicated_mb =
            sum_doubles(&self.gpu_ded_counters).map(|b| (b / (1024.0 * 1024.0)) as f32);
    }
}

impl Drop for PdhSampler {
    fn drop(&mut self) {
        // SAFETY: Closes PDH query exclusively owned by this struct.
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

fn add_counter(query: isize, path: &str) -> Option<isize> {
    let w = to_wide_null(path);
    let mut counter: isize = 0;
    // SAFETY: Valid NUL-terminated English counter path.
    let rc = unsafe { PdhAddEnglishCounterW(query, PCWSTR(w.as_ptr()), 0, &mut counter) };
    (rc == 0).then_some(counter)
}

fn expand_and_add(query: isize, wildcard: &str) -> Vec<isize> {
    let w = to_wide_null(wildcard);
    let mut size: u32 = 0;
    // SAFETY: First call queries required buffer size in WCHARs.
    unsafe {
        let _ = PdhExpandWildCardPathW(
            PCWSTR::null(),
            PCWSTR(w.as_ptr()),
            windows::core::PWSTR::null(),
            &mut size,
            0,
        );
    }
    if size == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u16; size as usize + 2];
    let rc = unsafe {
        PdhExpandWildCardPathW(
            PCWSTR::null(),
            PCWSTR(w.as_ptr()),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
            0,
        )
    };
    if rc != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    let max_len = (size as usize).min(buf.len());
    while start < max_len {
        if buf[start] == 0 {
            break;
        }
        let end = buf[start..max_len]
            .iter()
            .position(|&c| c == 0)
            .map(|p| start + p)
            .unwrap_or(max_len);
        let path = String::from_utf16_lossy(&buf[start..end]);
        if let Some(c) = add_counter(query, &path) {
            out.push(c);
        }
        start = end + 1;
    }
    out
}

fn read_double(counter: isize) -> Option<f64> {
    let mut val = PDH_FMT_COUNTERVALUE::default();
    // SAFETY: Reads formatted double value from an open PDH counter.
    let rc = unsafe { PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut val) };
    if rc != 0 {
        return None;
    }
    let v = unsafe { val.Anonymous.doubleValue };
    v.is_finite().then_some(v.max(0.0))
}

fn sum_doubles(counters: &[isize]) -> Option<f64> {
    if counters.is_empty() {
        return None;
    }
    let mut sum = 0.0f64;
    let mut any = false;
    for &c in counters {
        if let Some(v) = read_double(c) {
            sum += v;
            any = true;
        }
    }
    any.then_some(sum)
}

/// Stateful sampler computing real CPU utilization deltas and optional PDH GPU metrics.
pub struct ResourceMonitor {
    last_wall: Instant,
    last_cpu_100ns: u64,
    num_cpus: f32,
    pdh: Option<PdhSampler>,
    /// Last GPU instance generation (re-opened when player creates/destroys D3D11 device).
    pdh_generation: u64,
}

impl Default for ResourceMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl ResourceMonitor {
    pub fn new() -> Self {
        let num_cpus = std::thread::available_parallelism()
            .map(|n| n.get() as f32)
            .unwrap_or(1.0);
        Self {
            last_wall: Instant::now(),
            last_cpu_100ns: read_process_cpu_100ns(),
            num_cpus,
            pdh: None,
            pdh_generation: 0,
        }
    }

    /// Enables or refreshes PDH counters (call only while UI is open).
    pub fn refresh_gpu_counters(&mut self, generation: u64) {
        if self.pdh.is_none() || self.pdh_generation != generation {
            self.pdh = PdhSampler::open(std::process::id());
            self.pdh_generation = generation;
        }
    }

    /// Releases PDH query handles completely when the Settings window closes.
    pub fn release_gpu_counters(&mut self) {
        self.pdh = None;
    }

    pub fn sample(&mut self, include_pdh: bool, pdh_generation: u64) -> ProcessMetrics {
        let now_wall = Instant::now();
        let now_cpu = read_process_cpu_100ns();
        let wall_secs = now_wall.duration_since(self.last_wall).as_secs_f32();
        let cpu_secs = now_cpu.saturating_sub(self.last_cpu_100ns) as f32 / 10_000_000.0;

        let cpu_percent = if wall_secs > 0.05 {
            ((cpu_secs / wall_secs) / self.num_cpus * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };

        self.last_wall = now_wall;
        self.last_cpu_100ns = now_cpu;

        let (priv_commit_mb, total_ws_mb) = read_memory_mb();
        let mut metrics = ProcessMetrics {
            cpu_percent,
            private_working_set_mb: None,
            private_committed_mb: priv_commit_mb,
            total_working_set_mb: total_ws_mb,
            gpu_video_decode_pct: None,
            gpu_video_processing_pct: None,
            gpu_copy_pct: None,
            gpu_3d_pct: None,
            gpu_shared_mb: None,
            gpu_dedicated_mb: None,
        };

        if include_pdh {
            self.refresh_gpu_counters(pdh_generation);
            if let Some(ref mut pdh) = self.pdh {
                pdh.collect_into(&mut metrics);
            }
        }
        metrics
    }
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn read_process_cpu_100ns() -> u64 {
    let mut create = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: GetCurrentProcess returns a pseudo-handle; all out-pointers are stack-allocated.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut create,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    }
    .is_ok();
    if ok {
        filetime_to_u64(kernel).saturating_add(filetime_to_u64(user))
    } else {
        0
    }
}

fn read_memory_mb() -> (f32, f32) {
    let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: PROCESS_MEMORY_COUNTERS_EX is layout-compatible when cast to PROCESS_MEMORY_COUNTERS.
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX as *mut _,
            pmc.cb,
        )
    }
    .is_ok();
    if ok {
        let mb = 1024.0 * 1024.0;
        (pmc.PrivateUsage as f32 / mb, pmc.WorkingSetSize as f32 / mb)
    } else {
        (0.0, 0.0)
    }
}

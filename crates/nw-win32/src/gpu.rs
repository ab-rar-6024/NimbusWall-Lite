//! DXGI 1.6 adapter enumeration, integrated GPU preference, and cross-adapter awareness.

use nw_core::config::GpuPreference;
use windows::core::Interface;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6, DXGI_ADAPTER_DESC1,
    DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    DXGI_GPU_PREFERENCE_MINIMUM_POWER,
};
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, HMONITOR, MONITOR_DEFAULTTOPRIMARY};

use crate::{from_windows_err, WinResult};

#[derive(Debug, Clone)]
pub struct GpuAdapterInfo {
    pub index: u32,
    pub description: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub dedicated_vram_mb: u64,
    pub is_software: bool,
    pub owns_primary_output: bool,
    pub luid_low: u32,
    pub luid_high: i32,
}

impl GpuAdapterInfo {
    /// Heuristic classification for integrated vs. discrete adapters (never hardcodes model names).
    /// Integrated GPUs typically report very small dedicated VRAM (< 1024 MB) and share system RAM.
    pub fn likely_integrated(&self) -> bool {
        !self.is_software && self.dedicated_vram_mb < 1024
    }
}

#[derive(Debug, Clone)]
pub struct SelectedAdapter {
    pub adapter: IDXGIAdapter1,
    pub info: GpuAdapterInfo,
    pub selection_reason: String,
}

/// Enumerates all DXGI adapters and records whether each owns the monitor of `target_hwnd`.
pub fn enumerate_adapters(target_hwnd: Option<HWND>) -> WinResult<Vec<GpuAdapterInfo>> {
    // SAFETY: Standard DXGI factory creation.
    let factory: IDXGIFactory1 =
        unsafe { CreateDXGIFactory1() }.map_err(|e| from_windows_err("CreateDXGIFactory1", e))?;

    let target_monitor: Option<HMONITOR> =
        target_hwnd.map(|hwnd| unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) });

    let mut out = Vec::new();
    let mut index = 0u32;
    loop {
        // SAFETY: Enumerating adapters sequentially until DXGI_ERROR_NOT_FOUND.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        if let Some(info) = describe_adapter(index, &adapter, target_monitor) {
            out.push(info);
        }
        index += 1;
    }
    Ok(out)
}

/// Selects the optimal D3D11 DXGI adapter according to user preference and monitor topology.
///
/// - `Integrated`: uses `DXGI_GPU_PREFERENCE_MINIMUM_POWER`.
/// - `Dedicated`: uses `DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE`.
/// - `Automatic`: prefers the minimum-power adapter that owns the target display (avoiding
///   costly cross-adapter copies on external monitors wired to a dGPU).
pub fn select_preferred_adapter(
    pref: GpuPreference,
    target_hwnd: Option<HWND>,
) -> WinResult<SelectedAdapter> {
    let factory1: IDXGIFactory1 =
        unsafe { CreateDXGIFactory1() }.map_err(|e| from_windows_err("CreateDXGIFactory1", e))?;
    let target_monitor: Option<HMONITOR> =
        target_hwnd.map(|hwnd| unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) });

    let dxgi_pref = match pref {
        GpuPreference::Automatic | GpuPreference::Integrated => DXGI_GPU_PREFERENCE_MINIMUM_POWER,
        GpuPreference::Dedicated => DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    };

    let mut ordered: Vec<(IDXGIAdapter1, GpuAdapterInfo)> = Vec::new();
    if let Ok(factory6) = factory1.cast::<IDXGIFactory6>() {
        let mut idx = 0u32;
        loop {
            let res: windows::core::Result<IDXGIAdapter1> =
                unsafe { factory6.EnumAdapterByGpuPreference(idx, dxgi_pref) };
            match res {
                Ok(adapter) => {
                    if let Some(info) = describe_adapter(idx, &adapter, target_monitor) {
                        ordered.push((adapter, info));
                    }
                    idx += 1;
                }
                Err(_) => break,
            }
        }
    } else {
        let mut idx = 0u32;
        while let Ok(adapter) = unsafe { factory1.EnumAdapters1(idx) } {
            if let Some(info) = describe_adapter(idx, &adapter, target_monitor) {
                ordered.push((adapter, info));
            }
            idx += 1;
        }
    }

    if ordered.is_empty() {
        return Err(crate::WinError::new("DXGI", "no graphics adapters found"));
    }

    // Filter out software adapters unless nothing else exists.
    let hw_indices: Vec<usize> = ordered
        .iter()
        .enumerate()
        .filter(|(_, (_, info))| !info.is_software)
        .map(|(i, _)| i)
        .collect();

    if hw_indices.is_empty() {
        let (adapter, info) = ordered.remove(0);
        return Ok(SelectedAdapter {
            adapter,
            info,
            selection_reason: "Software fallback (no hardware adapter found)".to_string(),
        });
    }

    let chosen_idx = match pref {
        GpuPreference::Automatic => {
            // Prefer the first minimum-power hardware adapter that directly owns the target monitor.
            hw_indices
                .iter()
                .copied()
                .find(|&i| ordered[i].1.owns_primary_output)
                .unwrap_or(hw_indices[0])
        }
        GpuPreference::Integrated => hw_indices[0],
        GpuPreference::Dedicated => hw_indices[0],
    };

    let reason = match pref {
        GpuPreference::Automatic => {
            if ordered[chosen_idx].1.owns_primary_output {
                "Automatic: matches target monitor output (minimal cross-adapter copy)".to_string()
            } else {
                "Automatic: minimum-power hardware adapter".to_string()
            }
        }
        GpuPreference::Integrated => "User preference: integrated / minimum-power GPU".to_string(),
        GpuPreference::Dedicated => "User preference: dedicated / high-performance GPU".to_string(),
    };

    let (adapter, info) = ordered.swap_remove(chosen_idx);
    Ok(SelectedAdapter {
        adapter,
        info,
        selection_reason: reason,
    })
}

fn describe_adapter(
    index: u32,
    adapter: &IDXGIAdapter1,
    target_monitor: Option<HMONITOR>,
) -> Option<GpuAdapterInfo> {
    // SAFETY: GetDesc1 populates stack-allocated DXGI_ADAPTER_DESC1.
    let desc: DXGI_ADAPTER_DESC1 = unsafe { adapter.GetDesc1().ok()? };
    let nul_pos = desc
        .Description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.Description.len());
    let description = String::from_utf16_lossy(&desc.Description[..nul_pos]);
    let is_software = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0;

    let mut owns_primary_output = false;
    let mut out_idx = 0u32;
    loop {
        let Ok(output) = (unsafe { adapter.EnumOutputs(out_idx) }) else {
            break;
        };
        if let Ok(odesc) = unsafe { output.GetDesc() } {
            match target_monitor {
                Some(mon) => {
                    if odesc.Monitor == mon {
                        owns_primary_output = true;
                        break;
                    }
                }
                None => {
                    owns_primary_output = true;
                    break;
                }
            }
        }
        out_idx += 1;
    }

    Some(GpuAdapterInfo {
        index,
        description,
        vendor_id: desc.VendorId,
        device_id: desc.DeviceId,
        dedicated_vram_mb: (desc.DedicatedVideoMemory / (1024 * 1024)) as u64,
        is_software,
        owns_primary_output,
        luid_low: desc.AdapterLuid.LowPart,
        luid_high: desc.AdapterLuid.HighPart,
    })
}

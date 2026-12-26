//! Event-driven Windows power, session, fullscreen/gaming, and desktop occlusion helpers.

use nw_core::power::PowerSnapshot;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
    HPOWERNOTIFY, POWERBROADCAST_SETTING, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::SystemServices::{
    GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING, GUID_CONSOLE_DISPLAY_STATE,
    GUID_POWER_SAVING_STATUS,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowRect, IsIconic, IsWindowVisible, IsZoomed,
    DEVICE_NOTIFY_WINDOW_HANDLE,
};

/// Holds registered power & session notification handles until dropped.
pub struct PowerNotifications {
    hwnd: HWND,
    handles: Vec<HPOWERNOTIFY>,
    wts_registered: bool,
}

impl PowerNotifications {
    pub fn register(hwnd: HWND) -> Self {
        let mut handles = Vec::new();
        for guid in [
            &GUID_POWER_SAVING_STATUS,
            &GUID_ACDC_POWER_SOURCE,
            &GUID_BATTERY_PERCENTAGE_REMAINING,
            &GUID_CONSOLE_DISPLAY_STATE,
        ] {
            // SAFETY: Valid window handle and static Windows power setting GUIDs.
            if let Ok(h) =
                unsafe { RegisterPowerSettingNotification(hwnd, guid, DEVICE_NOTIFY_WINDOW_HANDLE) }
            {
                handles.push(h);
            }
        }
        // SAFETY: Registers for WM_WTSSESSION_CHANGE on the current session.
        let wts_registered =
            unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }.is_ok();
        Self {
            hwnd,
            handles,
            wts_registered,
        }
    }

    /// Parses a `PBT_POWERSETTINGCHANGE` `LPARAM` pointer into the snapshot.
    ///
    /// # Safety
    /// `lparam` must be a valid `POWERBROADCAST_SETTING*` delivered by Windows during
    /// `WM_POWERBROADCAST` / `PBT_POWERSETTINGCHANGE`.
    pub unsafe fn apply_power_setting_change(lparam: isize, snap: &mut PowerSnapshot) {
        if lparam == 0 {
            return;
        }
        let setting = &*(lparam as *const POWERBROADCAST_SETTING);
        if setting.DataLength == 0 {
            return;
        }
        let value = setting.Data[0];
        if setting.PowerSetting == GUID_POWER_SAVING_STATUS {
            snap.battery_saver = value != 0;
        } else if setting.PowerSetting == GUID_ACDC_POWER_SOURCE {
            snap.on_ac_power = value == 0; // 0 = AC, 1 = Battery, 2 = Short-term
        } else if setting.PowerSetting == GUID_BATTERY_PERCENTAGE_REMAINING {
            snap.battery_percent = Some(value.min(100));
        } else if setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
            snap.display_on = value != 0; // 0 = off, 1 = on, 2 = dimmed
        }
    }
}

impl Drop for PowerNotifications {
    fn drop(&mut self) {
        for h in self.handles.drain(..) {
            unsafe {
                let _ = UnregisterPowerSettingNotification(h);
            }
        }
        if self.wts_registered {
            unsafe {
                let _ = WTSUnRegisterSessionNotification(self.hwnd);
            }
        }
    }
}

/// Refreshes power, memory, fullscreen/gaming, and maximized-window state on demand.
pub fn sample_environment(snap: &mut PowerSnapshot, own_pid: u32) {
    // 1. Battery / AC / Energy Saver status.
    let mut sps = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut sps) }.is_ok() {
        snap.on_ac_power = sps.ACLineStatus != 0;
        snap.battery_saver = (sps.SystemStatusFlag & 1) != 0;
        snap.battery_percent = if sps.BatteryLifePercent <= 100 {
            Some(sps.BatteryLifePercent)
        } else {
            None
        };
    }

    // 2. Low-memory check (> 92% memory load or < 256 MB available physical RAM).
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
        snap.low_memory = mem.dwMemoryLoad >= 92 || mem.ullAvailPhys < 256 * 1024 * 1024;
    }

    // 3. Fullscreen / D3D game heuristic via OS notification state (no process scanning).
    snap.fullscreen_d3d = false;
    snap.gaming_detected = false;
    if let Ok(state) = unsafe { SHQueryUserNotificationState() } {
        if state == QUNS_RUNNING_D3D_FULL_SCREEN {
            snap.fullscreen_d3d = true;
            snap.gaming_detected = true;
        } else if state == QUNS_PRESENTATION_MODE || state == QUNS_BUSY {
            snap.fullscreen_d3d = true;
        }
    }

    // 4. Conservative maximized-window desktop occlusion check.
    snap.desktop_obscured_by_maximized = is_foreground_obscuring_desktop(own_pid);
}

fn is_foreground_obscuring_desktop(own_pid: u32) -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null()
        || !unsafe { IsWindowVisible(fg) }.as_bool()
        || unsafe { IsIconic(fg) }.as_bool()
    {
        return false;
    }
    // Ignore shell/desktop/taskbar windows and our own settings window.
    let mut cls_buf = [0u16; 64];
    let len = unsafe { GetClassNameW(fg, &mut cls_buf) };
    if len > 0 {
        let cls = String::from_utf16_lossy(&cls_buf[..len as usize]);
        if matches!(
            cls.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
        ) {
            return false;
        }
    }

    let mut fg_pid = 0u32;
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(fg, Some(&mut fg_pid));
    }
    if fg_pid == own_pid {
        return false;
    }

    if unsafe { IsZoomed(fg) }.as_bool() {
        return true;
    }

    // Check borderless fullscreen coverage on the monitor containing the foreground window.
    let mut win_rect = RECT::default();
    if unsafe { GetWindowRect(fg, &mut win_rect) }.is_err() {
        return false;
    }
    let mon = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
        let mr = mi.rcMonitor;
        return win_rect.left <= mr.left
            && win_rect.top <= mr.top
            && win_rect.right >= mr.right
            && win_rect.bottom >= mr.bottom;
    }
    false
}

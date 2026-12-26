//! Native Windows notification-area (system tray) icon and context menu.
//! Recreates the icon automatically after Explorer restarts (`TaskbarCreated`).

use nw_core::config::PerformanceMode;
use nw_win32::to_wide_null;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HGDIOBJ};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    GetSystemMetrics, LoadImageW, SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, IMAGE_ICON,
    LR_DEFAULTCOLOR, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, SM_CXSMICON, SM_CYSMICON,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON,
};

const IDI_TRAY_ICON: u16 = 2;

pub const WM_TRAY_CALLBACK: u32 = 0x8000 + 10;
const TRAY_UID: u32 = 1;

pub const CMD_TRAY_OPEN: usize = 1001;
pub const CMD_TRAY_PAUSE: usize = 1002;
pub const CMD_TRAY_RESUME: usize = 1003;
pub const CMD_TRAY_CHANGE: usize = 1004;
pub const CMD_TRAY_STOP: usize = 1005;
pub const CMD_TRAY_EXIT: usize = 1006;
pub const CMD_TRAY_DEEP_SUSPEND: usize = 1007;
pub const CMD_TRAY_MODE_ULTRA_ECO: usize = 1008;
pub const CMD_TRAY_MODE_AUTO: usize = 1009;
pub const CMD_TRAY_MODE_ECO: usize = 1010;
pub const CMD_TRAY_MODE_BALANCED: usize = 1011;
pub const CMD_TRAY_MODE_QUALITY: usize = 1012;
pub const CMD_TRAY_MODE_ULTRA: usize = 1013;

pub struct TrayIcon {
    hwnd: HWND,
    icon: HICON,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let icon = load_embedded_tray_icon().unwrap_or_else(create_aurora_tray_icon);
        let mut tray = Self {
            hwnd,
            icon,
            added: false,
        };
        tray.add();
        tray
    }

    /// Adds or re-adds the notification icon (call on `TaskbarCreated`).
    pub fn add(&mut self) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: self.icon,
            ..Default::default()
        };
        let tip = "NimbusWall Lite — Living wallpapers";
        for (i, ch) in tip.encode_utf16().enumerate().take(nid.szTip.len() - 1) {
            nid.szTip[i] = ch;
        }
        // SAFETY: Valid NOTIFYICONDATAW structure pointing to our live HWND and HICON.
        self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool();
    }

    pub fn remove(&mut self) {
        if !self.added {
            return;
        }
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
        self.added = false;
    }

    /// Displays the native tray context menu at the cursor position.
    pub fn show_menu(&self, current_mode: PerformanceMode) {
        // SAFETY: Standard Win32 popup menu tied to our message window.
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let Ok(mode_menu) = CreatePopupMenu() else {
                let _ = DestroyMenu(menu);
                return;
            };

            let add_item = |m, id, text: &str, flags| {
                let w = to_wide_null(text);
                let _ = AppendMenuW(m, flags, id, PCWSTR(w.as_ptr()));
            };

            let mode_flag = |m: PerformanceMode| {
                if m == current_mode {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                }
            };

            add_item(
                mode_menu,
                CMD_TRAY_MODE_AUTO,
                "Auto Efficiency",
                mode_flag(PerformanceMode::AutoEfficiency),
            );
            add_item(
                mode_menu,
                CMD_TRAY_MODE_ULTRA_ECO,
                "Ultra Eco (12-15 FPS)",
                mode_flag(PerformanceMode::UltraEco),
            );
            add_item(
                mode_menu,
                CMD_TRAY_MODE_ECO,
                "Eco (15 FPS)",
                mode_flag(PerformanceMode::Eco),
            );
            add_item(
                mode_menu,
                CMD_TRAY_MODE_BALANCED,
                "Balanced (24 FPS)",
                mode_flag(PerformanceMode::Balanced),
            );
            add_item(
                mode_menu,
                CMD_TRAY_MODE_QUALITY,
                "Quality (30 FPS)",
                mode_flag(PerformanceMode::Quality),
            );
            add_item(
                mode_menu,
                CMD_TRAY_MODE_ULTRA,
                "Ultra (60 FPS)",
                mode_flag(PerformanceMode::Ultra),
            );

            add_item(menu, CMD_TRAY_OPEN, "Open NimbusWall", MF_STRING);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add_item(menu, CMD_TRAY_PAUSE, "Pause wallpaper", MF_STRING);
            add_item(
                menu,
                CMD_TRAY_DEEP_SUSPEND,
                "Deep suspend (free RAM)",
                MF_STRING,
            );
            add_item(menu, CMD_TRAY_RESUME, "Resume wallpaper", MF_STRING);
            add_item(menu, CMD_TRAY_CHANGE, "Change wallpaper...", MF_STRING);
            let mode_label = to_wide_null("Performance mode");
            let _ = AppendMenuW(
                menu,
                MF_POPUP,
                mode_menu.0 as usize,
                PCWSTR(mode_label.as_ptr()),
            );
            add_item(menu, CMD_TRAY_STOP, "Stop wallpaper", MF_STRING);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add_item(menu, CMD_TRAY_EXIT, "Exit", MF_STRING);

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
        if !self.icon.0.is_null() {
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

fn load_embedded_tray_icon() -> Option<HICON> {
    // SAFETY: Loads compiled icon resource ID 2 from the current module at native tray DPI metrics.
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let cy = GetSystemMetrics(SM_CYSMICON).max(16);
        let handle = LoadImageW(
            hinst,
            PCWSTR(std::ptr::without_provenance::<u16>(IDI_TRAY_ICON as usize)),
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR,
        )
        .ok()?;
        (!handle.0.is_null()).then_some(HICON(handle.0))
    }
}

/// Generates a crisp 16×16 fallback icon if embedded resources are unavailable.
fn create_aurora_tray_icon() -> HICON {
    const W: i32 = 16;
    const H: i32 = 16;
    let mut pixels = [0u32; (W * H) as usize]; // BGRA little-endian
    for y in 0..H {
        for x in 0..W {
            let dx = x as f32 - 7.5;
            let dy = y as f32 - 7.5;
            let r = (dx * dx + dy * dy).sqrt();
            let color = if r <= 7.2 {
                // Smooth dark circle with glowing aurora green diagonal ring.
                if (r - 4.6).abs() <= 1.25 {
                    0xFF2EE59Du32 // ARGB aurora green
                } else if r <= 2.4 {
                    0xFF1F9D71u32
                } else {
                    0xFF121417u32 // dark charcoal
                }
            } else {
                0x00000000u32
            };
            pixels[(y * W + x) as usize] = color;
        }
    }
    let mask = [0u8; (W * H / 8) as usize];
    // SAFETY: Creating a small 16x16 icon from stack-allocated bitmaps and freeing temp bitmaps.
    unsafe {
        let hcolor = CreateBitmap(W, H, 1, 32, Some(pixels.as_ptr() as *const _));
        let hmask = CreateBitmap(W, H, 1, 1, Some(mask.as_ptr() as *const _));
        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hmask,
            hbmColor: hcolor,
        };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(HGDIOBJ(hcolor.0));
        let _ = DeleteObject(HGDIOBJ(hmask.0));
        icon
    }
}

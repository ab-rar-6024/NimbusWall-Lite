//! Native Windows desktop integration behind desktop icons.
//!
//! Supports two runtime-detected shell layouts with zero Explorer injection and zero admin rights:
//! - Strategy A (Windows 11 24H2 / 25H2 / 26H2 "Raised Desktop"):
//!   `Progman` hosts both `SHELLDLL_DefView` (icons) and a sibling child `WorkerW`.
//!   We parent our layered wallpaper host window directly to `Progman` and place it
//!   immediately below `SHELLDLL_DefView` using `SetWindowPos`.
//! - Strategy B (Classic Windows 10 / pre-24H2):
//!   Sending `0x052C` to `Progman` spawns a secondary top-level `WorkerW` behind
//!   the `WorkerW` hosting `SHELLDLL_DefView`.
//! - Strategy C (Static fallback):
//!   Applies a static wallpaper image via `SystemParametersInfoW(SPI_SETDESKWALLPAPER, ...)`.

use std::ffi::c_void;
use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RDW_UPDATENOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowRect, SendMessageTimeoutW, SetLayeredWindowAttributes, SetParent,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, GWL_EXSTYLE, GWL_STYLE,
    LWA_ALPHA, SMTO_NORMAL, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_GETDESKWALLPAPER,
    SPI_SETDESKWALLPAPER, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW,
    WS_CHILD, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

use crate::{to_wide_null, WinError, WinResult};

/// Undocumented shell message that triggers Progman to create its background WorkerW layer.
const WM_SPAWN_WORKER: u32 = 0x052C;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachStrategy {
    /// Windows 11 24H2+ raised desktop: child of `Progman`, immediately under `SHELLDLL_DefView`.
    RaisedDesktopProgmanChild,
    /// Classic pre-24H2: child of the secondary top-level `WorkerW`.
    ClassicWorkerW,
    /// Could not attach to desktop hierarchy; static wallpaper fallback recommended.
    Failed,
}

impl AttachStrategy {
    pub fn label(self) -> &'static str {
        match self {
            Self::RaisedDesktopProgmanChild => "Windows 11 24H2+ Progman Child",
            Self::ClassicWorkerW => "Classic WorkerW",
            Self::Failed => "Fallback (Static)",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AttachResult {
    pub strategy: AttachStrategy,
    pub parent_hwnd: HWND,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct DesktopBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Returns the virtual desktop bounding rectangle across all connected monitors.
pub fn virtual_desktop_bounds() -> DesktopBounds {
    // SAFETY: GetSystemMetrics is thread-safe and has no pointer arguments.
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        DesktopBounds {
            x,
            y,
            width,
            height,
        }
    }
}

/// Attaches `wallpaper_hwnd` behind Windows desktop icons using the detected shell layout.
///
/// The wallpaper window will:
/// - Stay strictly behind desktop icons (`SHELLDLL_DefView`)
/// - Never intercept desktop mouse clicks (`WS_EX_TRANSPARENT`)
/// - Never appear in taskbar or Alt+Tab (`WS_EX_TOOLWINDOW`)
/// - Never steal keyboard focus (`WS_EX_NOACTIVATE`)
pub fn attach_behind_desktop_icons(wallpaper_hwnd: HWND) -> WinResult<AttachResult> {
    let progman_cls = to_wide_null("Progman");
    // SAFETY: Valid NUL-terminated class name.
    let progman = unsafe { FindWindowW(PCWSTR(progman_cls.as_ptr()), None) }
        .map_err(|e| WinError::new("FindWindowW(Progman)", e.to_string()))?;
    if progman.0.is_null() {
        return Err(WinError::new(
            "FindWindowW(Progman)",
            "Progman window not found",
        ));
    }

    // Request shell to prepare its WorkerW layer. Ignore timeout errors so we can still inspect.
    let mut _res = 0usize;
    // SAFETY: Sending standard wallpaper trigger message to Progman with timeout.
    unsafe {
        let _ = SendMessageTimeoutW(
            progman,
            WM_SPAWN_WORKER,
            WPARAM(0xD),
            LPARAM(0x1),
            SMTO_NORMAL,
            1000,
            Some(&mut _res),
        );
    }

    let bounds = virtual_desktop_bounds();

    // Strategy A: Windows 11 24H2+ raised desktop (SHELLDLL_DefView and WorkerW are children of Progman).
    let defview_cls = to_wide_null("SHELLDLL_DefView");
    let worker_cls = to_wide_null("WorkerW");
    let progman_defview =
        unsafe { FindWindowExW(progman, HWND::default(), PCWSTR(defview_cls.as_ptr()), None) }
            .unwrap_or_default();
    let progman_worker =
        unsafe { FindWindowExW(progman, HWND::default(), PCWSTR(worker_cls.as_ptr()), None) }
            .unwrap_or_default();

    if !progman_defview.0.is_null() && !progman_worker.0.is_null() {
        configure_embedded_styles(wallpaper_hwnd, true);
        // SAFETY: Reparenting our own window under Progman and inserting immediately below SHELLDLL_DefView.
        unsafe {
            let _ = SetParent(wallpaper_hwnd, progman);
            let _ = SetLayeredWindowAttributes(
                wallpaper_hwnd,
                windows::Win32::Foundation::COLORREF(0),
                255,
                LWA_ALPHA,
            );
            let _ = SetWindowPos(
                wallpaper_hwnd,
                progman_defview,
                0,
                0,
                bounds.width,
                bounds.height,
                SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(wallpaper_hwnd, SW_SHOW);
        }
        return Ok(AttachResult {
            strategy: AttachStrategy::RaisedDesktopProgmanChild,
            parent_hwnd: progman,
            width: bounds.width,
            height: bounds.height,
        });
    }

    // Strategy B: Classic pre-24H2 top-level WorkerW behind the WorkerW hosting SHELLDLL_DefView.
    if let Some(workerw) = find_classic_workerw() {
        configure_embedded_styles(wallpaper_hwnd, false);
        let mut rect = RECT::default();
        // SAFETY: Querying dimensions of the target WorkerW.
        let (w, h) = unsafe {
            if GetWindowRect(workerw, &mut rect).is_ok() {
                (
                    (rect.right - rect.left).max(1),
                    (rect.bottom - rect.top).max(1),
                )
            } else {
                (bounds.width, bounds.height)
            }
        };
        // SAFETY: Reparenting our own window onto the background WorkerW.
        unsafe {
            let _ = SetParent(wallpaper_hwnd, workerw);
            let _ = SetWindowPos(
                wallpaper_hwnd,
                HWND::default(),
                0,
                0,
                w,
                h,
                SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(wallpaper_hwnd, SW_SHOW);
        }
        return Ok(AttachResult {
            strategy: AttachStrategy::ClassicWorkerW,
            parent_hwnd: workerw,
            width: w,
            height: h,
        });
    }

    Ok(AttachResult {
        strategy: AttachStrategy::Failed,
        parent_hwnd: HWND::default(),
        width: bounds.width,
        height: bounds.height,
    })
}

/// Resizes an attached wallpaper window to match updated desktop bounds (resolution/DPI/monitor changes).
pub fn resize_wallpaper_window(wallpaper_hwnd: HWND, strategy: AttachStrategy) -> (i32, i32) {
    let bounds = virtual_desktop_bounds();
    let mut parent_rect = RECT::default();
    let (w, h) = if strategy == AttachStrategy::ClassicWorkerW {
        if let Some(workerw) = find_classic_workerw() {
            unsafe {
                if GetWindowRect(workerw, &mut parent_rect).is_ok() {
                    (
                        (parent_rect.right - parent_rect.left).max(1),
                        (parent_rect.bottom - parent_rect.top).max(1),
                    )
                } else {
                    (bounds.width, bounds.height)
                }
            }
        } else {
            (bounds.width, bounds.height)
        }
    } else {
        (bounds.width, bounds.height)
    };

    // SAFETY: Updating position/size of our own wallpaper window without stealing focus.
    unsafe {
        if strategy == AttachStrategy::RaisedDesktopProgmanChild {
            let progman_cls = to_wide_null("Progman");
            let defview_cls = to_wide_null("SHELLDLL_DefView");
            if let Ok(progman) = FindWindowW(PCWSTR(progman_cls.as_ptr()), None) {
                if let Ok(defview) =
                    FindWindowExW(progman, HWND::default(), PCWSTR(defview_cls.as_ptr()), None)
                {
                    if !defview.0.is_null() {
                        let _ = SetWindowPos(
                            wallpaper_hwnd,
                            defview,
                            0,
                            0,
                            w,
                            h,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                        return (w, h);
                    }
                }
            }
        }
        let _ = SetWindowPos(
            wallpaper_hwnd,
            HWND::default(),
            0,
            0,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    (w, h)
}

/// Hides and detaches the wallpaper window from Explorer so the original Windows
/// wallpaper is revealed immediately with zero frozen swap-chain frame remaining.
pub fn detach_from_desktop(wallpaper_hwnd: HWND) {
    // SAFETY: Hiding and detaching our own window before destroying or stopping playback.
    unsafe {
        let _ = ShowWindow(wallpaper_hwnd, SW_HIDE);
        let style = GetWindowLongPtrW(wallpaper_hwnd, GWL_STYLE);
        let new_style = (style & !((WS_CHILD.0 | WS_VISIBLE.0) as isize)) | (WS_POPUP.0 as isize);
        let _ = SetWindowLongPtrW(wallpaper_hwnd, GWL_STYLE, new_style);
        let _ = SetParent(wallpaper_hwnd, HWND::default());

        // Ask Progman (and its children) to repaint the original desktop wallpaper immediately
        // without touching HKCU wallpaper registry settings.
        let progman_cls = to_wide_null("Progman");
        if let Ok(progman) = FindWindowW(PCWSTR(progman_cls.as_ptr()), None) {
            if !progman.0.is_null() {
                let _ = RedrawWindow(
                    progman,
                    None,
                    None,
                    RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
                );
            }
        }
    }
}

/// Reads the user's current Windows desktop wallpaper path so static fallback can restore it safely.
pub fn get_current_system_wallpaper() -> Option<String> {
    let mut buf = [0u16; 520];
    // SAFETY: Valid UTF-16 buffer of length buf.len() passed to SPI_GETDESKWALLPAPER.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr() as *mut c_void),
            windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    if !ok {
        return None;
    }
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..nul]);
    (!path.is_empty()).then_some(path)
}

/// Triggers Windows to repaint the user's configured static wallpaper (or restores a saved path).
pub fn restore_desktop_background() {
    // SAFETY: Passing None asks Windows to reload the currently configured wallpaper.
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, None, SPIF_SENDCHANGE);
    }
}

/// Restores an explicit previously saved original wallpaper path without disturbing unrelated settings.
pub fn restore_original_wallpaper_path(path: &str) {
    let wide = to_wide_null(path);
    // SAFETY: Valid NUL-terminated UTF-16 path kept alive across the call.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(wide.as_ptr() as *mut c_void),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        );
    }
}

/// Applies an explicit static image file as fallback desktop wallpaper.
pub fn apply_static_wallpaper(image_path: &Path) -> WinResult<()> {
    if !image_path.exists() {
        return Err(WinError::new(
            "apply_static_wallpaper",
            format!("image not found: {}", image_path.display()),
        ));
    }
    let wide = to_wide_null(&image_path.to_string_lossy());
    // SAFETY: Valid NUL-terminated UTF-16 path kept alive across the call.
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(wide.as_ptr() as *mut c_void),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
    }
    .map_err(|e| WinError::new("SPI_SETDESKWALLPAPER", e.to_string()))
}

/// Ensures our window cannot intercept clicks, appear in taskbar/Alt+Tab, or take focus.
fn configure_embedded_styles(hwnd: HWND, layered: bool) {
    // SAFETY: Modifying window styles of our own HWND.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let new_style = (style & !(WS_POPUP.0 as isize))
            | (WS_CHILD.0 | WS_VISIBLE.0 | WS_CLIPSIBLINGS.0) as isize;
        let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, new_style);

        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let mut add = WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0;
        if layered {
            add |= WS_EX_LAYERED.0;
        }
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | add as isize);
    }
}

fn find_classic_workerw() -> Option<HWND> {
    let mut found: HWND = HWND::default();
    let ptr = &mut found as *mut HWND;
    // SAFETY: EnumWindows synchronously invokes our callback on the current thread.
    unsafe {
        let _ = EnumWindows(Some(enum_top_workerw), LPARAM(ptr as isize));
    }
    (!found.0.is_null()).then_some(found)
}

unsafe extern "system" fn enum_top_workerw(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let defview_cls = to_wide_null("SHELLDLL_DefView");
    let defview = FindWindowExW(hwnd, HWND::default(), PCWSTR(defview_cls.as_ptr()), None)
        .unwrap_or_default();
    if !defview.0.is_null() {
        let worker_cls = to_wide_null("WorkerW");
        if let Ok(sibling) = FindWindowExW(HWND::default(), hwnd, PCWSTR(worker_cls.as_ptr()), None)
        {
            if !sibling.0.is_null() {
                let out = lparam.0 as *mut HWND;
                *out = sibling;
                return BOOL(0); // Stop enumeration.
            }
        }
    }
    // Keep scanning in case SHELLDLL_DefView is nested deeper.
    let _ = EnumChildWindows(hwnd, Some(noop_child_cb), LPARAM(0));
    BOOL(1)
}

unsafe extern "system" fn noop_child_cb(_hwnd: HWND, _lparam: LPARAM) -> BOOL {
    BOOL(1)
}

/// Utility to read a window class name (used in diagnostics/logging).
pub fn window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: Buffer length is passed accurately.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

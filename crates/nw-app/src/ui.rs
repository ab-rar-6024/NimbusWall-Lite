//! Premium native Windows 11-inspired UI for NimbusWall Lite v1.1.0.
//!
//! Architecture:
//! - Event-driven Direct2D **software** render target (`D2D1_RENDER_TARGET_TYPE_SOFTWARE`)
//!   + DirectWrite ClearType typography (`Segoe UI Variable Text`, `Segoe UI` fallback).
//! - Zero GPU 3D usage and zero GPU memory allocated for the Settings window itself.
//! - Native Windows 11 dark title bar and rounded window corners via DWM attributes.
//! - Minimal embedded borderless dark native `EDIT` controls ONLY for text inputs
//!   (clipboard, selection, IME, cursor blinking).
//! - Full DIP-based responsive layout (`WM_DPICHANGED` + resize + scrolling + min size).
//! - All D2D/DirectWrite/GDI/PDH resources released deterministically on window close.

use std::collections::HashMap;
use std::path::PathBuf;

use nw_core::budget::GpuBudget;
use nw_core::config::{
    AppConfig, BatterySaverBehavior, GpuPreference, PerformanceMode, VideoQuality,
};
use nw_core::paths::{format_bytes, is_supported_video_path};
use nw_core::playback::PlaybackState;
use nw_win32::codec::{is_codec_hw_accelerated, DecoderSupport};
use nw_win32::to_wide_null;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1PathGeometry,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, InvalidateRect,
    SelectObject, SetBkColor, SetTextColor, HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, ShellExecuteW, HDROP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, IsIconic, KillTimer, LoadIconW, MoveWindow,
    RegisterClassW, SendMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, ShowWindow, EN_CHANGE, GWLP_USERDATA, ICON_BIG, ICON_SMALL, MINMAXINFO,
    SWP_NOACTIVATE, SWP_NOZORDER, SW_RESTORE, SW_SHOW, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT,
    WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETFONT, WM_SETICON, WM_SIZE, WM_TIMER, WNDCLASSW,
    WS_CHILD, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_TABSTOP,
};

use crate::controller::{AppController, TIMER_PERF_UI};
use crate::theme::{
    apply_dark_window_chrome, d2d_rgb, d2d_rgba, EditTheme, COL_EDIT_BG, COL_EDIT_TEXT, C_ACCENT,
    C_ACCENT_HOVER, C_ACCENT_TINT, C_BG, C_BORDER, C_CARD, C_DANGER, C_DANGER_TINT,
    C_DARK_TEXT_ON_ACCENT, C_ELEVATED, C_ELEVATED_HOVER, C_INFO, C_INFO_TINT, C_SIDEBAR, C_TEXT,
    C_TEXT_MUTED, C_WARN, C_WARN_TINT,
};

const SETTINGS_CLASS: &str = "NimbusWallLite.SettingsWindow";
const SIDEBAR_W: f32 = 212.0;
const MIN_W_DIP: f32 = 960.0;
const MIN_H_DIP: f32 = 620.0;
const DEFAULT_W_DIP: f32 = 1120.0;
const DEFAULT_H_DIP: f32 = 720.0;

const TAB_OVERVIEW: usize = 0;
const TAB_CLOUD: usize = 1;
const TAB_LOCAL: usize = 2;
const TAB_PERF: usize = 3;
const TAB_SETTINGS: usize = 4;

const ID_EDIT_SEARCH: i32 = 801;
const ID_EDIT_CATALOG: i32 = 802;
const ID_EDIT_CACHE_MB: i32 = 803;
const ID_EDIT_DEEP_SECS: i32 = 804;

const RES_FILTERS: [&str; 4] = ["All", "1080p", "1440p", "4K"];
const CODEC_FILTERS: [&str; 5] = ["All", "H.264", "HEVC", "AV1", "VP9"];

#[derive(Clone, Copy)]
struct RectF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl RectF {
    const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }

    fn to_round(self, radius: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT {
            rect: self.to_d2d(),
            radiusX: radius,
            radiusY: radius,
        }
    }
}

#[derive(Clone, PartialEq)]
enum UiAction {
    Nav(usize),
    PlayOrResume,
    Pause,
    DeepSuspend,
    Stop,
    SetPerfMode(PerformanceMode),
    // Cloud
    CloudRefresh,
    CloudCancel,
    CloudFilterRes(usize),
    CloudFilterCodec(usize),
    CloudToggleCachedOnly,
    CloudApply(usize),
    CloudRemoveCached(usize),
    // Local
    LocalAdd,
    LocalOpenFolder,
    LocalApply(usize),
    LocalReveal(usize),
    LocalRemove(usize),
    // Settings
    SetQuality(VideoQuality),
    SetGpuPref(GpuPreference),
    SetGpuBudget(GpuBudget),
    TogglePreferAnim,
    ToggleBudgetStaticFallback,
    ToggleAdaptiveRecovery,
    SetBattery(BatterySaverBehavior),
    TogglePauseMax,
    TogglePauseFs,
    TogglePauseGame,
    TogglePauseHidden,
    ToggleDeepSuspend,
    ToggleStartup,
    ToggleStartMinimized,
    SaveCloudSettings,
    TestCloudUrl,
    ClearCache,
    RestoreDefaults,
    OpenLogsFolder,
    OptimizeWallpaper,
}

#[derive(Clone)]
struct HitBox {
    rect: RectF,
    action: UiAction,
}

struct D2dResources {
    factory: ID2D1Factory,
    _dwrite: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    f_brand: IDWriteTextFormat,
    f_h1: IDWriteTextFormat,
    f_h2: IDWriteTextFormat,
    f_body: IDWriteTextFormat,
    f_body_bold: IDWriteTextFormat,
    f_small: IDWriteTextFormat,
    f_kpi: IDWriteTextFormat,
    f_center: IDWriteTextFormat,
    f_center_bold: IDWriteTextFormat,
}

impl D2dResources {
    fn new(_hwnd: HWND, dpi: u32) -> Option<Self> {
        // SAFETY: Pure software DC render target -> 0.00% GPU 3D, 0 MB GPU memory,
        // and works natively in WM_PAINT, WM_PRINTCLIENT, PrintWindow, and RDP.
        let factory: ID2D1Factory =
            match unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) } {
                Ok(f) => f,
                Err(e) => {
                    nw_core::log_error!("ui", "D2D1CreateFactory failed: {e}");
                    return None;
                }
            };
        let dwrite: IDWriteFactory =
            match unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) } {
                Ok(f) => f,
                Err(e) => {
                    nw_core::log_error!("ui", "DWriteCreateFactory failed: {e}");
                    return None;
                }
            };

        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: dpi as f32,
            dpiY: dpi as f32,
            ..Default::default()
        };
        let target: ID2D1DCRenderTarget = match unsafe { factory.CreateDCRenderTarget(&rt_props) } {
            Ok(t) => t,
            Err(e) => {
                nw_core::log_error!("ui", "CreateDCRenderTarget failed: {e}");
                return None;
            }
        };
        let brush = match unsafe { target.CreateSolidColorBrush(&C_TEXT, None) } {
            Ok(b) => b,
            Err(e) => {
                nw_core::log_error!("ui", "CreateSolidColorBrush failed: {e}");
                return None;
            }
        };

        let make_fmt = |size: f32, weight, align, wrap| -> Option<IDWriteTextFormat> {
            // Segoe UI Variable Text falls back automatically to Segoe UI on Windows 10.
            let fmt = unsafe {
                dwrite
                    .CreateTextFormat(
                        w!("Segoe UI Variable Text"),
                        None,
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        w!("en-US"),
                    )
                    .ok()?
            };
            unsafe {
                let _ = fmt.SetTextAlignment(align);
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(wrap);
            }
            Some(fmt)
        };

        let f_brand = make_fmt(
            15.0,
            DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?;
        let f_h1 = make_fmt(
            22.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?;
        let f_h2 = make_fmt(
            14.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?;
        let f_body = make_fmt(
            12.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_WORD_WRAPPING_WRAP,
        )?;
        let f_body_bold = make_fmt(
            12.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?;
        let f_small = make_fmt(
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_WORD_WRAPPING_WRAP,
        )?;
        let f_kpi = make_fmt(
            24.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?;
        let f_center = make_fmt(
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?;
        let f_center_bold = make_fmt(
            12.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_WORD_WRAPPING_NO_WRAP,
        )?;

        unsafe {
            let _ = f_body.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = f_small.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        }

        Some(Self {
            factory,
            _dwrite: dwrite,
            target,
            brush,
            f_brand,
            f_h1,
            f_h2,
            f_body,
            f_body_bold,
            f_small,
            f_kpi,
            f_center,
            f_center_bold,
        })
    }

    fn set_color(&self, c: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&c);
        }
    }

    fn fill_round(&self, r: RectF, radius: f32, c: D2D1_COLOR_F) {
        self.set_color(c);
        unsafe {
            self.target
                .FillRoundedRectangle(&r.to_round(radius), &self.brush);
        }
    }

    fn stroke_round(&self, r: RectF, radius: f32, c: D2D1_COLOR_F, stroke_w: f32) {
        self.set_color(c);
        unsafe {
            self.target
                .DrawRoundedRectangle(&r.to_round(radius), &self.brush, stroke_w, None);
        }
    }

    fn draw_text(&self, s: &str, r: RectF, fmt: &IDWriteTextFormat, c: D2D1_COLOR_F) {
        self.set_color(c);
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.target.DrawText(
                &wide,
                fmt,
                &r.to_d2d(),
                &self.brush,
                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    fn draw_text_right(&self, s: &str, r: RectF, fmt: &IDWriteTextFormat, c: D2D1_COLOR_F) {
        unsafe {
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
        }
        self.draw_text(s, r, fmt, c);
        unsafe {
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        }
    }

    fn draw_line(&self, x1: f32, y1: f32, x2: f32, y2: f32, c: D2D1_COLOR_F, w: f32) {
        self.set_color(c);
        unsafe {
            self.target.DrawLine(
                D2D_POINT_2F { x: x1, y: y1 },
                D2D_POINT_2F { x: x2, y: y2 },
                &self.brush,
                w,
                None,
            );
        }
    }

    fn draw_circle_fill(&self, cx: f32, cy: f32, radius: f32, c: D2D1_COLOR_F) {
        self.set_color(c);
        let el = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            self.target.FillEllipse(&el, &self.brush);
        }
    }
}

pub struct SettingsWindowState {
    pub hwnd: HWND,
    pub active_tab: usize,
    dpi: u32,
    d2d: Option<D2dResources>,
    edit_theme: EditTheme,
    // Native dark-styled child EDIT controls (hidden when not on their tab)
    edit_search: HWND,
    edit_catalog_url: HWND,
    edit_cache_mb: HWND,
    edit_deep_secs: HWND,
    // Dynamic edit input frame rects (DIPs) updated on every layout pass
    rect_search_input: Option<RectF>,
    rect_catalog_input: Option<RectF>,
    rect_cache_input: Option<RectF>,
    rect_deep_input: Option<RectF>,
    // Filters & scroll
    cloud_res_filter: usize,
    cloud_codec_filter: usize,
    cloud_cached_only: bool,
    scroll_y: [f32; 5],
    max_scroll_y: [f32; 5],
    // Pointer interaction
    hover_pos: Option<(f32, f32)>,
    tracking_leave: bool,
    hit_boxes: Vec<HitBox>,
    // Cached static shell thumbnails (cleared deterministically on WM_DESTROY).
    thumb_cache: HashMap<String, Option<ID2D1Bitmap>>,
    // Feedback message on Settings page
    settings_feedback: String,
    settings_feedback_err: bool,
    controller_ptr: *mut AppController,
}

static CLASS_REGISTERED: std::sync::Once = std::sync::Once::new();

pub fn is_metrics_page_active(ctrl: &AppController) -> bool {
    if ctrl.settings_hwnd.0.is_null() {
        return false;
    }
    let st_ptr = unsafe { GetWindowLongPtrW(ctrl.settings_hwnd, GWLP_USERDATA) }
        as *const SettingsWindowState;
    if st_ptr.is_null() {
        return false;
    }
    let tab = unsafe { (*st_ptr).active_tab };
    tab == TAB_OVERVIEW || tab == TAB_PERF
}

pub fn open_or_focus_settings(ctrl: &mut AppController, initial_tab: usize) {
    if !ctrl.settings_hwnd.0.is_null() {
        unsafe {
            let st_ptr =
                GetWindowLongPtrW(ctrl.settings_hwnd, GWLP_USERDATA) as *mut SettingsWindowState;
            if !st_ptr.is_null() && initial_tab <= TAB_SETTINGS {
                (*st_ptr).active_tab = initial_tab;
                let _ = InvalidateRect(ctrl.settings_hwnd, None, false);
            }
            if IsIconic(ctrl.settings_hwnd).as_bool() {
                let _ = ShowWindow(ctrl.settings_hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(ctrl.settings_hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(ctrl.settings_hwnd);
        }
        return;
    }

    let cls = to_wide_null(SETTINGS_CLASS);
    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let app_icon = unsafe {
        LoadIconW(hinst, PCWSTR(std::ptr::without_provenance::<u16>(1))).unwrap_or_default()
    };

    CLASS_REGISTERED.call_once(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinst.into(),
            hIcon: app_icon,
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }
    });

    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls.as_ptr()),
            w!("NimbusWall Lite"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            60,
            40,
            DEFAULT_W_DIP as i32,
            DEFAULT_H_DIP as i32,
            None,
            None,
            hinst,
            None,
        )
    }
    .unwrap_or_default();

    if hwnd.0.is_null() {
        return;
    }

    let dpi = unsafe { GetDpiForWindow(hwnd).max(96) };
    // Size deterministically using the actual target monitor DPI (fixes 125%/150% clipping
    // where GetDeviceCaps(GetDC(None), LOGPIXELSX) can still report 96 DPI).
    let target_w = dip_to_px(DEFAULT_W_DIP, dpi);
    let target_h = dip_to_px(DEFAULT_H_DIP, dpi);
    let screen_w = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
        )
    };
    let screen_h = unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
        )
    };
    let pos_x = ((screen_w - target_w) / 2).max(20);
    let pos_y = ((screen_h - target_h) / 2).max(20);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND::default(),
            pos_x,
            pos_y,
            target_w.min(screen_w.saturating_sub(24)),
            target_h.min(screen_h.saturating_sub(48)),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }

    apply_dark_window_chrome(hwnd);

    unsafe {
        if !app_icon.0.is_null() {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                WPARAM(ICON_BIG as usize),
                LPARAM(app_icon.0 as isize),
            );
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                WPARAM(ICON_SMALL as usize),
                LPARAM(app_icon.0 as isize),
            );
        }
        DragAcceptFiles(hwnd, true);
    }

    let edit_theme = EditTheme::new(dpi);
    let d2d = D2dResources::new(hwnd, dpi);

    let make_edit = |id: i32, text: &str, numeric: bool| -> HWND {
        let mut style = WS_CHILD | WS_TABSTOP;
        if numeric {
            style |= windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                windows::Win32::UI::WindowsAndMessaging::ES_NUMBER as u32,
            );
        } else {
            style |= windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                windows::Win32::UI::WindowsAndMessaging::ES_AUTOHSCROLL as u32,
            );
        }
        let h = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                PCWSTR(to_wide_null(text).as_ptr()),
                style,
                0,
                0,
                10,
                10,
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::HMENU(id as isize as *mut _),
                hinst,
                None,
            )
        }
        .unwrap_or_default();
        unsafe {
            let _ = SendMessageW(h, WM_SETFONT, WPARAM(edit_theme.font.0 as usize), LPARAM(1));
        }
        h
    };

    let edit_search = make_edit(ID_EDIT_SEARCH, "", false);
    let edit_catalog_url = make_edit(ID_EDIT_CATALOG, &ctrl.config.catalog_url, false);
    let edit_cache_mb = make_edit(
        ID_EDIT_CACHE_MB,
        &ctrl.config.cache_limit_mb.to_string(),
        true,
    );
    let edit_deep_secs = make_edit(
        ID_EDIT_DEEP_SECS,
        &ctrl.config.deep_suspend_after_secs.to_string(),
        true,
    );

    let state = Box::new(SettingsWindowState {
        hwnd,
        active_tab: initial_tab.min(TAB_SETTINGS),
        dpi,
        d2d,
        edit_theme,
        edit_search,
        edit_catalog_url,
        edit_cache_mb,
        edit_deep_secs,
        rect_search_input: None,
        rect_catalog_input: None,
        rect_cache_input: None,
        rect_deep_input: None,
        cloud_res_filter: 0,
        cloud_codec_filter: 0,
        cloud_cached_only: false,
        scroll_y: [0.0; 5],
        max_scroll_y: [0.0; 5],
        hover_pos: None,
        tracking_leave: false,
        hit_boxes: Vec::with_capacity(64),
        thumb_cache: HashMap::new(),
        settings_feedback: String::new(),
        settings_feedback_err: false,
        controller_ptr: ctrl as *mut AppController,
    });

    ctrl.settings_hwnd = hwnd;
    ctrl.push_metrics_sample(true);

    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(hwnd, None, false);
        // 1 Hz metrics refresh ONLY while Settings window is alive.
        let _ = SetTimer(ctrl.main_hwnd, TIMER_PERF_UI, 1000, None);
    }
}

pub fn refresh_open_settings(ctrl: &mut AppController) {
    if !ctrl.settings_hwnd.0.is_null() {
        unsafe {
            let _ = InvalidateRect(ctrl.settings_hwnd, None, false);
        }
    }
}

pub fn refresh_metrics_only(ctrl: &mut AppController) {
    if !ctrl.settings_hwnd.0.is_null() && is_metrics_page_active(ctrl) {
        unsafe {
            let _ = InvalidateRect(ctrl.settings_hwnd, None, false);
        }
    }
}

fn read_hwnd_text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let got = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..got.max(0) as usize])
}

fn set_hwnd_text(hwnd: HWND, text: &str) {
    let w = to_wide_null(text);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(w.as_ptr()));
    }
}

fn dip_to_px(dip: f32, dpi: u32) -> i32 {
    ((dip * dpi as f32) / 96.0).round() as i32
}

fn px_to_dip(px: i32, dpi: u32) -> f32 {
    px as f32 * 96.0 / dpi.max(96) as f32
}

fn status_palette(state: PlaybackState) -> (D2D1_COLOR_F, D2D1_COLOR_F) {
    match state {
        PlaybackState::Playing => (C_ACCENT, C_ACCENT_TINT),
        PlaybackState::Loading => (C_INFO, C_INFO_TINT),
        PlaybackState::UserPaused | PlaybackState::AutoPaused => (C_WARN, C_WARN_TINT),
        PlaybackState::DeepSuspended => (C_INFO, C_INFO_TINT),
        PlaybackState::Error => (C_DANGER, C_DANGER_TINT),
        PlaybackState::Stopped | PlaybackState::ShuttingDown => (C_TEXT_MUTED, C_ELEVATED),
    }
}

fn pick_video_file(owner: HWND) -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    let filter: Vec<u16> =
        "Video files (*.mp4;*.webm;*.mkv;*.mov)\0*.mp4;*.webm;*.mkv;*.mov\0All files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: windows::core::PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    let ok = unsafe { GetOpenFileNameW(&mut ofn) }.as_bool();
    if !ok {
        return None;
    }
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..nul])))
}

fn shell_open_path(path: &str, args: Option<&str>) {
    let p = to_wide_null(path);
    let a = args.map(to_wide_null);
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(p.as_ptr()),
            a.as_ref()
                .map(|v| PCWSTR(v.as_ptr()))
                .unwrap_or(PCWSTR::null()),
            PCWSTR::null(),
            SW_SHOW,
        );
    }
}

fn draw_logo(d: &D2dResources, x: f32, y: f32, s: f32) {
    // Stylized monitor + aurora wave matching assets/branding/nimbuswall.svg
    d.fill_round(
        RectF::new(x, y, s, s * 0.72),
        s * 0.16,
        d2d_rgb(0x0B, 0x24, 0x18),
    );
    d.stroke_round(RectF::new(x, y, s, s * 0.72), s * 0.16, C_ACCENT, 1.8);
    // Flowing aurora arc
    let gx = x + s * 0.14;
    let gy = y + s * 0.52;
    d.draw_line(gx, gy, x + s * 0.48, y + s * 0.36, C_ACCENT, 2.2);
    d.draw_line(
        x + s * 0.48,
        y + s * 0.36,
        x + s * 0.86,
        y + s * 0.24,
        C_ACCENT,
        2.2,
    );
    // Cloud dot
    d.draw_circle_fill(x + s * 0.30, y + s * 0.24, s * 0.08, C_TEXT);
    // Monitor stand
    d.fill_round(
        RectF::new(x + s * 0.42, y + s * 0.72, s * 0.16, s * 0.14),
        1.5,
        C_BORDER,
    );
    d.fill_round(
        RectF::new(x + s * 0.26, y + s * 0.86, s * 0.48, s * 0.09),
        2.0,
        C_BORDER,
    );
}

fn draw_nav_icon(d: &D2dResources, tab: usize, cx: f32, cy: f32, c: D2D1_COLOR_F) {
    match tab {
        TAB_OVERVIEW => {
            d.stroke_round(RectF::new(cx - 7.0, cy - 7.0, 6.0, 6.0), 1.2, c, 1.5);
            d.stroke_round(RectF::new(cx + 1.0, cy - 7.0, 6.0, 6.0), 1.2, c, 1.5);
            d.stroke_round(RectF::new(cx - 7.0, cy + 1.0, 6.0, 6.0), 1.2, c, 1.5);
            d.stroke_round(RectF::new(cx + 1.0, cy + 1.0, 6.0, 6.0), 1.2, c, 1.5);
        }
        TAB_CLOUD => {
            d.stroke_round(RectF::new(cx - 8.0, cy - 1.5, 16.0, 7.5), 3.6, c, 1.5);
            d.draw_circle_fill(cx - 2.0, cy - 2.0, 3.0, C_SIDEBAR);
            d.set_color(c);
            unsafe {
                let el = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: cx - 1.5,
                        y: cy - 2.0,
                    },
                    radiusX: 4.0,
                    radiusY: 4.0,
                };
                d.target.DrawEllipse(&el, &d.brush, 1.5, None);
            }
        }
        TAB_LOCAL => {
            d.stroke_round(RectF::new(cx - 7.5, cy - 4.5, 15.0, 10.5), 1.8, c, 1.5);
            d.draw_line(cx - 7.0, cy - 4.5, cx - 2.0, cy - 7.0, c, 1.5);
            d.draw_line(cx - 2.0, cy - 7.0, cx + 1.5, cy - 4.5, c, 1.5);
        }
        TAB_PERF => {
            d.draw_line(cx - 7.5, cy + 3.0, cx - 3.5, cy + 3.0, c, 1.6);
            d.draw_line(cx - 3.5, cy + 3.0, cx - 1.0, cy - 5.5, c, 1.6);
            d.draw_line(cx - 1.0, cy - 5.5, cx + 2.5, cy + 5.0, c, 1.6);
            d.draw_line(cx + 2.5, cy + 5.0, cx + 4.8, cy - 1.0, c, 1.6);
            d.draw_line(cx + 4.8, cy - 1.0, cx + 7.5, cy - 1.0, c, 1.6);
        }
        _ => {
            d.set_color(c);
            unsafe {
                let outer = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: 6.2,
                    radiusY: 6.2,
                };
                let inner = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: 2.5,
                    radiusY: 2.5,
                };
                d.target.DrawEllipse(&outer, &d.brush, 1.5, None);
                d.target.DrawEllipse(&inner, &d.brush, 1.5, None);
            }
        }
    }
}

/// Static procedural artwork card preview (zero second video decoder!).
fn draw_wallpaper_art(d: &D2dResources, r: RectF, seed: u32, label: &str) {
    let dark = d2d_rgb(0x0B, 0x1A, 0x14);
    d.fill_round(r, 8.0, dark);

    let accent = match seed % 4 {
        0 => C_ACCENT,
        1 => d2d_rgb(0x2D, 0xD4, 0xBF),
        2 => d2d_rgb(0x60, 0xA5, 0xFA),
        _ => d2d_rgb(0xA7, 0x8B, 0xFA),
    };
    let soft = d2d_rgba(
        (accent.r * 255.0) as u8,
        (accent.g * 255.0) as u8,
        (accent.b * 255.0) as u8,
        0.22,
    );

    // Subtle geometric aurora bands using a D2D path geometry.
    if let Ok(geo) = unsafe { d.factory.CreatePathGeometry() } {
        let opened = unsafe { geo.Open() };
        if let Ok(sink) = opened {
            unsafe {
                let y0 = r.y + r.h * (0.62 - (seed % 3) as f32 * 0.06);
                let y1 = r.y + r.h * (0.30 + (seed % 2) as f32 * 0.08);
                sink.BeginFigure(
                    D2D_POINT_2F {
                        x: r.x,
                        y: r.y + r.h,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                sink.AddLine(D2D_POINT_2F { x: r.x, y: y0 });
                sink.AddLine(D2D_POINT_2F {
                    x: r.x + r.w * 0.35,
                    y: y0 - r.h * 0.14,
                });
                sink.AddLine(D2D_POINT_2F {
                    x: r.x + r.w * 0.68,
                    y: y1 + r.h * 0.12,
                });
                sink.AddLine(D2D_POINT_2F {
                    x: r.x + r.w,
                    y: y1,
                });
                sink.AddLine(D2D_POINT_2F {
                    x: r.x + r.w,
                    y: r.y + r.h,
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sink.Close();
            }
            let g: ID2D1PathGeometry = geo;
            d.set_color(soft);
            unsafe {
                d.target.FillGeometry(&g, &d.brush, None);
            }
        }
    }

    // Crisp horizon glow line
    d.draw_line(
        r.x + 12.0,
        r.y + r.h * 0.56,
        r.x + r.w * 0.55,
        r.y + r.h * 0.42,
        d2d_rgba(
            (accent.r * 255.0) as u8,
            (accent.g * 255.0) as u8,
            (accent.b * 255.0) as u8,
            0.75,
        ),
        2.0,
    );
    d.draw_line(
        r.x + r.w * 0.55,
        r.y + r.h * 0.42,
        r.x + r.w - 12.0,
        r.y + r.h * 0.32,
        d2d_rgba(255, 255, 255, 0.35),
        1.5,
    );

    // Corner label badge (codec/resolution)
    if !label.is_empty() {
        let bw = (label.len() as f32 * 6.8 + 18.0).clamp(48.0, r.w - 16.0);
        let br = RectF::new(r.x + 10.0, r.y + 10.0, bw, 22.0);
        d.fill_round(br, 6.0, d2d_rgba(0x10, 0x11, 0x13, 0.80));
        d.stroke_round(br, 6.0, d2d_rgba(255, 255, 255, 0.14), 1.0);
        d.draw_text(label, br, &d.f_center_bold, C_TEXT);
    }

    d.stroke_round(r, 8.0, C_BORDER, 1.0);
}

fn draw_sparkline(
    d: &D2dResources,
    r: RectF,
    title: &str,
    value_label: &str,
    values: &std::collections::VecDeque<f32>,
    max_hint: f32,
    color: D2D1_COLOR_F,
) {
    d.fill_round(r, 10.0, C_CARD);
    d.stroke_round(r, 10.0, C_BORDER, 1.0);
    d.draw_text(
        title,
        RectF::new(r.x + 14.0, r.y + 10.0, r.w * 0.6, 20.0),
        &d.f_body_bold,
        C_TEXT,
    );
    d.draw_text_right(
        value_label,
        RectF::new(r.x + r.w * 0.5, r.y + 10.0, r.w * 0.5 - 14.0, 20.0),
        &d.f_body_bold,
        color,
    );

    let plot = RectF::new(r.x + 14.0, r.y + 38.0, r.w - 28.0, r.h - 50.0);
    d.fill_round(plot, 6.0, d2d_rgb(0x14, 0x16, 0x19));
    // Horizontal guide line at 50%
    d.draw_line(
        plot.x,
        plot.y + plot.h * 0.5,
        plot.x + plot.w,
        plot.y + plot.h * 0.5,
        d2d_rgba(0x30, 0x34, 0x3A, 0.6),
        1.0,
    );

    if values.len() < 2 {
        d.draw_text("Collecting samples...", plot, &d.f_center, C_TEXT_MUTED);
        return;
    }

    let peak = values.iter().copied().fold(max_hint, f32::max).max(0.01);
    let n = values.len();
    let step = plot.w / (n - 1) as f32;
    for i in 0..(n - 1) {
        let x1 = plot.x + i as f32 * step;
        let x2 = plot.x + (i + 1) as f32 * step;
        let y1 = plot.y + plot.h - (values[i] / peak).clamp(0.0, 1.0) * (plot.h - 6.0) - 3.0;
        let y2 = plot.y + plot.h - (values[i + 1] / peak).clamp(0.0, 1.0) * (plot.h - 6.0) - 3.0;
        d.draw_line(x1, y1, x2, y2, color, 2.0);
    }
}

fn hash_seed(s: &str) -> u32 {
    s.bytes()
        .fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32))
}

impl SettingsWindowState {
    fn is_hovered(&self, r: RectF) -> bool {
        self.hover_pos.is_some_and(|(x, y)| r.contains(x, y))
    }

    fn btn(&mut self, d: &D2dResources, r: RectF, label: &str, action: UiAction, style: BtnStyle) {
        let hov = self.is_hovered(r);
        let (bg, border, fg) = match style {
            BtnStyle::Primary => (
                if hov { C_ACCENT_HOVER } else { C_ACCENT },
                C_ACCENT,
                C_DARK_TEXT_ON_ACCENT,
            ),
            BtnStyle::Danger => (
                if hov {
                    d2d_rgba(0xF8, 0x71, 0x71, 0.25)
                } else {
                    C_DANGER_TINT
                },
                C_DANGER,
                C_DANGER,
            ),
            BtnStyle::Selected => (C_ACCENT_TINT, C_ACCENT, C_ACCENT),
            BtnStyle::Secondary => (
                if hov { C_ELEVATED_HOVER } else { C_ELEVATED },
                C_BORDER,
                C_TEXT,
            ),
        };
        d.fill_round(r, 7.0, bg);
        d.stroke_round(r, 7.0, border, 1.0);
        d.draw_text(label, r, &d.f_center_bold, fg);
        self.hit_boxes.push(HitBox { rect: r, action });
    }

    #[allow(clippy::too_many_arguments)]
    fn toggle_row(
        &mut self,
        d: &D2dResources,
        x: f32,
        y: f32,
        w: f32,
        label: &str,
        desc: &str,
        checked: bool,
        action: UiAction,
    ) {
        d.draw_text(
            label,
            RectF::new(x, y, w - 64.0, 20.0),
            &d.f_body_bold,
            C_TEXT,
        );
        d.draw_text(
            desc,
            RectF::new(x, y + 19.0, w - 64.0, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let sw = RectF::new(x + w - 44.0, y + 7.0, 42.0, 22.0);
        let bg = if checked { C_ACCENT } else { C_ELEVATED };
        let bd = if checked { C_ACCENT } else { C_BORDER };
        d.fill_round(sw, 11.0, bg);
        d.stroke_round(sw, 11.0, bd, 1.0);
        let knob_x = if checked {
            sw.x + sw.w - 11.0
        } else {
            sw.x + 11.0
        };
        d.draw_circle_fill(
            knob_x,
            sw.y + 11.0,
            7.5,
            if checked {
                C_DARK_TEXT_ON_ACCENT
            } else {
                C_TEXT_MUTED
            },
        );
        self.hit_boxes.push(HitBox {
            rect: RectF::new(x, y, w, 38.0),
            action,
        });
    }

    /// Renders a real cached Windows Shell static video thumbnail if available,
    /// otherwise falls back cleanly to stylized aurora artwork. Zero second video decoder!
    fn draw_thumb_or_art(
        &mut self,
        d: &D2dResources,
        r: RectF,
        path: &str,
        seed: u32,
        label: &str,
    ) {
        if !self.thumb_cache.contains_key(path) {
            let bmp =
                nw_win32::thumb::extract_shell_thumbnail(std::path::Path::new(path), 360, 220)
                    .and_then(|t| {
                        let props = D2D1_BITMAP_PROPERTIES {
                            pixelFormat: D2D1_PIXEL_FORMAT {
                                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                            },
                            dpiX: 96.0,
                            dpiY: 96.0,
                        };
                        // SAFETY: BGRA slice matches pitch = width * 4 and size = width x height.
                        unsafe {
                            d.target
                                .CreateBitmap(
                                    D2D_SIZE_U {
                                        width: t.width,
                                        height: t.height,
                                    },
                                    Some(t.bgra.as_ptr() as *const _),
                                    t.width * 4,
                                    &props,
                                )
                                .ok()
                        }
                    });
            self.thumb_cache.insert(path.to_string(), bmp);
        }

        if let Some(Some(bmp)) = self.thumb_cache.get(path) {
            unsafe {
                d.target.DrawBitmap(
                    bmp,
                    Some(&r.to_d2d()),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
            if !label.is_empty() {
                let bw = (label.len() as f32 * 6.8 + 18.0).clamp(48.0, r.w - 16.0);
                let br = RectF::new(r.x + 10.0, r.y + 10.0, bw, 22.0);
                d.fill_round(br, 6.0, d2d_rgba(0x10, 0x11, 0x13, 0.82));
                d.stroke_round(br, 6.0, d2d_rgba(255, 255, 255, 0.16), 1.0);
                d.draw_text(label, br, &d.f_center_bold, C_TEXT);
            }
            d.stroke_round(r, 8.0, C_BORDER, 1.0);
        } else {
            draw_wallpaper_art(d, r, seed, label);
        }
    }

    fn render_to_dc(&mut self, dest_hdc: HDC) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let pw = (rc.right - rc.left).max(1);
        let ph = (rc.bottom - rc.top).max(1);
        let w = px_to_dip(pw, self.dpi).max(400.0);
        let h = px_to_dip(ph, self.dpi).max(300.0);

        if self.d2d.is_none() {
            self.d2d = D2dResources::new(self.hwnd, self.dpi);
        }
        let Some(d) = self.d2d.take() else {
            return;
        };

        // Double-buffered offscreen bitmap for flicker-free presentation & PrintWindow support.
        let mem_dc = unsafe { CreateCompatibleDC(dest_hdc) };
        let mem_bmp = unsafe { CreateCompatibleBitmap(dest_hdc, pw, ph) };
        let old_bmp = unsafe { SelectObject(mem_dc, HGDIOBJ(mem_bmp.0)) };

        let bind_rc = RECT {
            left: 0,
            top: 0,
            right: pw,
            bottom: ph,
        };
        if let Err(e) = unsafe { d.target.BindDC(mem_dc, &bind_rc) } {
            nw_core::log_error!("ui", "BindDC failed: {e}");
            unsafe {
                let _ = SelectObject(mem_dc, old_bmp);
                let _ = DeleteObject(HGDIOBJ(mem_bmp.0));
                let _ = DeleteDC(mem_dc);
            }
            self.d2d = Some(d);
            return;
        }

        self.hit_boxes.clear();
        self.rect_search_input = None;
        self.rect_catalog_input = None;
        self.rect_cache_input = None;
        self.rect_deep_input = None;

        unsafe {
            d.target.BeginDraw();
            d.target.Clear(Some(&C_BG));
        }

        // Sidebar background & right divider
        d.set_color(C_SIDEBAR);
        unsafe {
            d.target
                .FillRectangle(&RectF::new(0.0, 0.0, SIDEBAR_W, h).to_d2d(), &d.brush);
        }
        d.draw_line(SIDEBAR_W, 0.0, SIDEBAR_W, h, C_BORDER, 1.0);

        let ctrl = unsafe { &*self.controller_ptr };

        // Sidebar brand header
        draw_logo(&d, 20.0, 20.0, 30.0);
        d.draw_text(
            "NimbusWall Lite",
            RectF::new(58.0, 18.0, 146.0, 20.0),
            &d.f_brand,
            C_TEXT,
        );
        d.draw_text(
            "v1.4.2  •  Native",
            RectF::new(58.0, 38.0, 146.0, 16.0),
            &d.f_small,
            C_TEXT_MUTED,
        );

        // Sidebar navigation items
        let nav_labels = [
            "Overview",
            "Cloud Library",
            "Local Library",
            "Performance",
            "Settings",
        ];
        for (i, label) in nav_labels.iter().enumerate() {
            let nr = RectF::new(12.0, 82.0 + i as f32 * 44.0, SIDEBAR_W - 24.0, 38.0);
            let active = self.active_tab == i;
            let hov = self.is_hovered(nr);
            if active {
                d.fill_round(nr, 8.0, C_ELEVATED);
                d.fill_round(
                    RectF::new(nr.x, nr.y + 8.0, 3.5, nr.h - 16.0),
                    2.0,
                    C_ACCENT,
                );
            } else if hov {
                d.fill_round(nr, 8.0, d2d_rgba(0x24, 0x27, 0x2B, 0.55));
            }
            let ic = if active { C_ACCENT } else { C_TEXT_MUTED };
            draw_nav_icon(&d, i, nr.x + 22.0, nr.y + nr.h * 0.5, ic);
            if active {
                d.draw_text(
                    label,
                    RectF::new(nr.x + 42.0, nr.y, nr.w - 48.0, nr.h),
                    &d.f_body_bold,
                    C_TEXT,
                );
            } else {
                unsafe {
                    let _ = d
                        .f_body
                        .SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                }
                d.draw_text(
                    label,
                    RectF::new(nr.x + 42.0, nr.y, nr.w - 48.0, nr.h),
                    &d.f_body,
                    C_TEXT_MUTED,
                );
                unsafe {
                    let _ = d
                        .f_body
                        .SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                }
            }
            self.hit_boxes.push(HitBox {
                rect: nr,
                action: UiAction::Nav(i),
            });
        }

        // Sidebar bottom status chip (cloud + playback)
        let cloud_ok =
            !ctrl.config.catalog_url.trim().is_empty() && !ctrl.manifest.wallpapers.is_empty();
        let chip_r = RectF::new(14.0, h - 66.0, SIDEBAR_W - 28.0, 50.0);
        d.fill_round(chip_r, 8.0, C_CARD);
        d.stroke_round(chip_r, 8.0, C_BORDER, 1.0);
        d.draw_circle_fill(
            chip_r.x + 16.0,
            chip_r.y + 18.0,
            4.5,
            if cloud_ok { C_ACCENT } else { C_TEXT_MUTED },
        );
        d.draw_text(
            if cloud_ok {
                "Cloud Connected"
            } else if ctrl.config.catalog_url.trim().is_empty() {
                "Local Only"
            } else {
                "Cloud Configured"
            },
            RectF::new(chip_r.x + 28.0, chip_r.y + 9.0, chip_r.w - 36.0, 18.0),
            &d.f_body_bold,
            C_TEXT,
        );
        d.draw_text(
            &format!(
                "{} • {} cached",
                ctrl.playback_state.label(),
                format_bytes(ctrl.cache.usage_bytes())
            ),
            RectF::new(chip_r.x + 12.0, chip_r.y + 28.0, chip_r.w - 20.0, 16.0),
            &d.f_small,
            C_TEXT_MUTED,
        );

        // Main content area clip
        let content_x = SIDEBAR_W + 24.0;
        let content_w = (w - SIDEBAR_W - 48.0).max(320.0);
        let clip_rect = RectF::new(SIDEBAR_W + 1.0, 0.0, w - SIDEBAR_W - 1.0, h).to_d2d();
        unsafe {
            d.target
                .PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        let scroll = self.scroll_y[self.active_tab];
        let total_content_h = match self.active_tab {
            TAB_OVERVIEW => self.render_overview(&d, ctrl, content_x, content_w),
            TAB_CLOUD => self.render_cloud(&d, ctrl, content_x, content_w, scroll),
            TAB_LOCAL => self.render_local(&d, ctrl, content_x, content_w, scroll),
            TAB_PERF => self.render_performance(&d, ctrl, content_x, content_w),
            TAB_SETTINGS => self.render_settings(&d, ctrl, content_x, content_w, scroll),
            _ => 0.0,
        };
        let max_s = (total_content_h - h + 24.0).max(0.0);
        self.max_scroll_y[self.active_tab] = max_s;
        if self.scroll_y[self.active_tab] > max_s {
            self.scroll_y[self.active_tab] = max_s;
        }

        // Subtle scrollbar indicator when scrollable
        if max_s > 4.0 {
            let track_h = h - 40.0;
            let thumb_h = ((h / total_content_h) * track_h).clamp(32.0, track_h);
            let thumb_y = 20.0 + (self.scroll_y[self.active_tab] / max_s) * (track_h - thumb_h);
            d.fill_round(
                RectF::new(w - 9.0, thumb_y, 4.5, thumb_h),
                2.5,
                d2d_rgba(0x9C, 0xA3, 0xAF, 0.35),
            );
        }

        unsafe {
            d.target.PopAxisAlignedClip();
            let hr = d.target.EndDraw(None, None);
            if hr.is_err() {
                nw_core::log_error!("ui", "EndDraw failed: {:?}", hr);
                let _ = SelectObject(mem_dc, old_bmp);
                let _ = DeleteObject(HGDIOBJ(mem_bmp.0));
                let _ = DeleteDC(mem_dc);
                self.d2d = None;
                self.thumb_cache.clear();
                self.reposition_edits();
                return;
            }
            let _ = BitBlt(dest_hdc, 0, 0, pw, ph, mem_dc, 0, 0, SRCCOPY);
            let _ = SelectObject(mem_dc, old_bmp);
            let _ = DeleteObject(HGDIOBJ(mem_bmp.0));
            let _ = DeleteDC(mem_dc);
        }

        self.d2d = Some(d);
        self.reposition_edits();
    }

    fn render_overview(&mut self, d: &D2dResources, ctrl: &AppController, x: f32, w: f32) -> f32 {
        d.draw_text("Overview", RectF::new(x, 22.0, w, 30.0), &d.f_h1, C_TEXT);
        d.draw_text(
            "Living wallpapers. Minimal footprint.",
            RectF::new(x, 54.0, w, 20.0),
            &d.f_small,
            C_TEXT_MUTED,
        );

        // Hero Card
        let hero = RectF::new(x, 86.0, w, 196.0);
        d.fill_round(hero, 12.0, C_CARD);
        d.stroke_round(hero, 12.0, C_BORDER, 1.0);

        let art_w = (w * 0.36).clamp(180.0, 290.0);
        let art = RectF::new(hero.x + 16.0, hero.y + 16.0, art_w, hero.h - 32.0);
        let title = ctrl.active_wallpaper_title();
        let badge = format!(
            "{}  {}",
            ctrl.active_resolution_label,
            ctrl.active_codec_hint.to_ascii_uppercase()
        );
        let active_path = ctrl
            .saved_source_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        if let Some(ref p) = active_path {
            self.draw_thumb_or_art(d, art, p, hash_seed(&title), &badge);
        } else {
            draw_wallpaper_art(d, art, hash_seed(&title), &badge);
        }

        let ix = art.x + art.w + 22.0;
        let iw = hero.x + hero.w - ix - 18.0;

        // Status pill
        let (st_fg, st_bg) = status_palette(ctrl.playback_state);
        let st_txt = ctrl.playback_state.label();
        let pill_w = (st_txt.len() as f32 * 7.2 + 28.0).clamp(84.0, 170.0);
        let pill = RectF::new(ix, hero.y + 18.0, pill_w, 24.0);
        d.fill_round(pill, 12.0, st_bg);
        d.draw_circle_fill(pill.x + 12.0, pill.y + 12.0, 3.8, st_fg);
        d.draw_text(
            st_txt,
            RectF::new(pill.x + 21.0, pill.y, pill.w - 26.0, pill.h),
            &d.f_body_bold,
            st_fg,
        );

        d.draw_text(
            &title,
            RectF::new(ix, hero.y + 50.0, iw, 28.0),
            &d.f_h1,
            C_TEXT,
        );
        let hw_label = if ctrl.player.is_none() {
            "Released (engine stopped)"
        } else if ctrl.playback_state == PlaybackState::Playing
            && ctrl
                .last_metrics
                .gpu_video_decode_pct
                .is_some_and(|v| v > 0.1)
        {
            "Hardware (DXVA Active)"
        } else {
            match is_codec_hw_accelerated(&ctrl.active_codec_hint, &ctrl.codecs) {
                DecoderSupport::Hardware => "Hardware MFT (DXVA)",
                DecoderSupport::DxvaCapable => "DXVA / D3D11 capable",
                DecoderSupport::SoftwareOnly => "Sync MFT (DXVA via MediaEngine)",
                DecoderSupport::Unavailable => "Codec check pending",
            }
        };
        let fps = ctrl.player.as_ref().map(|p| p.measured_fps).unwrap_or(0.0);
        let src_fps_str = ctrl
            .active_source_fps
            .map(|f| format!("{f:.0}"))
            .unwrap_or_else(|| "-".to_string());
        let meta1 = format!(
            "{} • {}   •   {}   •   Src {} FPS / Pres {:.1} FPS",
            ctrl.active_container_label,
            ctrl.active_codec_hint,
            ctrl.active_resolution_label,
            src_fps_str,
            fps,
        );
        let note_str = ctrl
            .active_variant_note
            .as_deref()
            .unwrap_or(&ctrl.status_message);
        let meta2 = format!("Decoder: {}   •   {}", hw_label, note_str);
        d.draw_text(
            &meta1,
            RectF::new(ix, hero.y + 84.0, iw, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        d.draw_text(
            &meta2,
            RectF::new(ix, hero.y + 104.0, iw, 30.0),
            &d.f_small,
            if ctrl
                .active_variant_note
                .as_deref()
                .is_some_and(|n| n.starts_with("Original 4K"))
            {
                C_WARN
            } else {
                C_TEXT_MUTED
            },
        );

        // Action buttons row
        let by = hero.y + hero.h - 54.0;
        let gap = 8.0;
        let play_lbl = if ctrl.playback_state == PlaybackState::Playing {
            "Playing"
        } else if ctrl.playback_state == PlaybackState::Stopped {
            "Play / Apply"
        } else {
            "Resume"
        };
        let bw1 = ((iw - gap * 3.0) * 0.30).max(90.0);
        let bw2 = ((iw - gap * 3.0) * 0.21).max(70.0);
        let bw3 = ((iw - gap * 3.0) * 0.28).max(92.0);
        let bw4 = (iw - gap * 3.0 - bw1 - bw2 - bw3).max(66.0);
        self.btn(
            d,
            RectF::new(ix, by, bw1, 36.0),
            play_lbl,
            UiAction::PlayOrResume,
            BtnStyle::Primary,
        );
        self.btn(
            d,
            RectF::new(ix + bw1 + gap, by, bw2, 36.0),
            "Pause",
            UiAction::Pause,
            BtnStyle::Secondary,
        );
        self.btn(
            d,
            RectF::new(ix + bw1 + bw2 + gap * 2.0, by, bw3, 36.0),
            "Deep Suspend",
            UiAction::DeepSuspend,
            BtnStyle::Secondary,
        );
        self.btn(
            d,
            RectF::new(ix + bw1 + bw2 + bw3 + gap * 3.0, by, bw4, 36.0),
            "Stop",
            UiAction::Stop,
            BtnStyle::Danger,
        );

        // Performance Mode Segmented Bar
        let pm_card = RectF::new(x, 298.0, w, 82.0);
        d.fill_round(pm_card, 10.0, C_CARD);
        d.stroke_round(pm_card, 10.0, C_BORDER, 1.0);
        d.draw_text(
            "Performance Mode",
            RectF::new(pm_card.x + 16.0, pm_card.y + 12.0, 200.0, 18.0),
            &d.f_body_bold,
            C_TEXT,
        );
        d.draw_text_right(
            "Original Fidelity preserves source; other modes save power",
            RectF::new(pm_card.x + 210.0, pm_card.y + 12.0, pm_card.w - 226.0, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let pg = 6.0;
        let count = PerformanceMode::ALL.len() as f32;
        let pw = (pm_card.w - 32.0 - pg * (count - 1.0)) / count;
        for (i, &mode) in PerformanceMode::ALL.iter().enumerate() {
            let pr = RectF::new(
                pm_card.x + 16.0 + i as f32 * (pw + pg),
                pm_card.y + 38.0,
                pw,
                32.0,
            );
            let st = if ctrl.config.performance_mode == mode {
                BtnStyle::Selected
            } else {
                BtnStyle::Secondary
            };
            self.btn(d, pr, mode.display_name(), UiAction::SetPerfMode(mode), st);
        }

        // 4 KPI Metric Cards
        let m = ctrl.last_metrics;
        let kg = 12.0;
        let kw = (w - kg * 3.0) / 4.0;
        let ky = 398.0;
        let pws_str = m
            .private_working_set_mb
            .map(|v| format!("{v:.1} MB"))
            .unwrap_or_else(|| "Unavailable".to_string());
        let gpu_str = m
            .gpu_video_decode_pct
            .map(|v| format!("{v:.1}%"))
            .unwrap_or_else(|| "N/A".to_string());
        let gpu_sub = match (m.gpu_video_processing_pct, m.gpu_3d_pct) {
            (Some(vp), Some(g3)) => format!("VP {vp:.1}% • 3D {g3:.1}%"),
            _ => "Process PDH pending".to_string(),
        };
        let kpis = [
            (
                "CPU USAGE",
                format!("{:.2}%", m.cpu_percent),
                "Normalized process CPU".to_string(),
                C_ACCENT,
            ),
            (
                "PRIVATE WS",
                pws_str,
                format!(
                    "Commit {:.1} MB • WS {:.1} MB",
                    m.private_committed_mb, m.total_working_set_mb
                ),
                C_INFO,
            ),
            ("GPU DECODE", gpu_str, gpu_sub, C_TEXT),
            (
                "RENDERED FPS",
                format!("{fps:.1}"),
                ctrl.last_resume_latency_ms
                    .map(|ms| format!("Last resume: {ms} ms"))
                    .unwrap_or_else(|| "MF presenter submissions".to_string()),
                C_TEXT,
            ),
        ];
        for (i, (label, val, sub, vc)) in kpis.iter().enumerate() {
            let kr = RectF::new(x + i as f32 * (kw + kg), ky, kw, 108.0);
            d.fill_round(kr, 10.0, C_CARD);
            d.stroke_round(kr, 10.0, C_BORDER, 1.0);
            d.draw_text(
                label,
                RectF::new(kr.x + 16.0, kr.y + 14.0, kr.w - 32.0, 16.0),
                &d.f_small,
                C_TEXT_MUTED,
            );
            d.draw_text(
                val,
                RectF::new(kr.x + 16.0, kr.y + 38.0, kr.w - 32.0, 32.0),
                &d.f_kpi,
                *vc,
            );
            d.draw_text(
                sub,
                RectF::new(kr.x + 16.0, kr.y + 78.0, kr.w - 32.0, 18.0),
                &d.f_small,
                C_TEXT_MUTED,
            );
        }

        // Bottom efficiency & optimization strip
        let info = RectF::new(x, 524.0, w, 118.0);
        d.fill_round(info, 10.0, C_CARD);
        d.stroke_round(info, 10.0, C_BORDER, 1.0);
        let attach_lbl = if ctrl.wallpaper_attached {
            ctrl.attach_strategy.label()
        } else {
            "Detached (original Windows wallpaper visible)"
        };
        let gpu_lbl = ctrl
            .player
            .as_ref()
            .map(|p| format!("{} [{}]", p.adapter_info.description, p.backend.label()))
            .unwrap_or_else(|| "playback GPU resources released".to_string());
        let (dw, dh) = ctrl.display_resolution;
        let orig_lbl = ctrl
            .active_original_resolution
            .map(|(ow, oh)| {
                let ofps = ctrl
                    .active_original_fps
                    .map(|f| format!("@{f:.0}"))
                    .unwrap_or_default();
                format!("{ow}×{oh}{ofps}")
            })
            .unwrap_or_else(|| "-".to_string());
        d.draw_text(
            &format!("Desktop Host: {attach_lbl}   •   GPU: {gpu_lbl}"),
            RectF::new(info.x + 16.0, info.y + 12.0, info.w - 196.0, 18.0),
            &d.f_body_bold,
            C_TEXT,
        );
        d.draw_text(
            &format!(
                "Display: {dw}×{dh}  •  Orig: {orig_lbl}  •  Active: {}  •  {} / {}  •  Shared GPU: {}",
                ctrl.active_variant_label,
                ctrl.active_container_label,
                ctrl.active_codec_hint,
                ctrl.last_metrics
                    .gpu_shared_mb
                    .map(|v| format!("{v:.0} MB"))
                    .unwrap_or_else(|| "N/A".to_string())
            ),
            RectF::new(info.x + 16.0, info.y + 36.0, info.w - 196.0, 22.0),
            &d.f_small,
            if ctrl.active_variant_is_optimized {
                C_ACCENT
            } else if ctrl.active_variant_exceeds_profile {
                C_WARN
            } else {
                C_TEXT_MUTED
            },
        );
        // Compact GPU Budget proxy indicator row
        let b_status = ctrl.budget_ctrl.status;
        let b_color = match b_status {
            nw_core::budget::BudgetStatus::WithinBudget => C_ACCENT,
            nw_core::budget::BudgetStatus::Measuring
            | nw_core::budget::BudgetStatus::Optimizing => C_INFO,
            nw_core::budget::BudgetStatus::ReducedQuality => C_WARN,
            nw_core::budget::BudgetStatus::BudgetExceeded
            | nw_core::budget::BudgetStatus::StaticFallback => C_DANGER,
            nw_core::budget::BudgetStatus::Unlimited => C_TEXT_MUTED,
        };
        let b_target = if ctrl.config.allow_original_4k_override
            || ctrl.config.gpu_budget == GpuBudget::Unlimited
        {
            "Unlimited override".to_string()
        } else {
            ctrl.config.gpu_budget.display_name().to_string()
        };
        let b_proxy = ctrl
            .last_app_gpu_pct
            .map(|v| format!("{v:.1}%"))
            .unwrap_or_else(|| "Measuring".to_string());
        let b_reason = ctrl
            .budget_reason
            .as_deref()
            .unwrap_or("Global budget applies to all modes (max single engine proxy)");
        d.draw_line(
            info.x + 16.0,
            info.y + 66.0,
            info.x + info.w - 16.0,
            info.y + 66.0,
            C_BORDER,
            1.0,
        );
        d.draw_text(
            &format!(
                "GPU Budget: {}  •  Target: {}  •  Max Engine (proxy): {}  •  Mode: {}  •  Preferred: {}",
                b_status.label(),
                b_target,
                b_proxy,
                ctrl.config.performance_mode.display_name(),
                ctrl.preferred_variant_label,
            ),
            RectF::new(info.x + 16.0, info.y + 74.0, info.w - 32.0, 18.0),
            &d.f_small,
            b_color,
        );
        d.draw_text(
            b_reason,
            RectF::new(info.x + 16.0, info.y + 93.0, info.w - 32.0, 16.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        self.btn(
            d,
            RectF::new(info.x + info.w - 168.0, info.y + 18.0, 152.0, 32.0),
            "Optimize Wallpaper",
            UiAction::OptimizeWallpaper,
            BtnStyle::Secondary,
        );

        658.0
    }

    fn render_cloud(
        &mut self,
        d: &D2dResources,
        ctrl: &AppController,
        x: f32,
        w: f32,
        scroll: f32,
    ) -> f32 {
        let mut y = 22.0 - scroll;
        d.draw_text(
            "Cloud Library",
            RectF::new(x, y, w * 0.5, 30.0),
            &d.f_h1,
            C_TEXT,
        );
        if ctrl.net_busy {
            self.btn(
                d,
                RectF::new(x + w - 208.0, y, 96.0, 32.0),
                "Cancel",
                UiAction::CloudCancel,
                BtnStyle::Danger,
            );
        }
        self.btn(
            d,
            RectF::new(x + w - 104.0, y, 104.0, 32.0),
            "Refresh",
            UiAction::CloudRefresh,
            BtnStyle::Primary,
        );
        y += 40.0;

        // Search box frame + filter row
        let search_r = RectF::new(x, y, (w * 0.36).clamp(180.0, 290.0), 32.0);
        d.fill_round(search_r, 7.0, d2d_rgb(0x14, 0x16, 0x19));
        d.stroke_round(search_r, 7.0, C_BORDER, 1.0);
        self.rect_search_input = Some(RectF::new(
            search_r.x + 10.0,
            search_r.y + 6.0,
            search_r.w - 20.0,
            20.0,
        ));

        let mut fx = search_r.x + search_r.w + 10.0;
        for (i, &lbl) in RES_FILTERS.iter().enumerate() {
            let pw = 54.0;
            if fx + pw <= x + w {
                self.btn(
                    d,
                    RectF::new(fx, y, pw, 32.0),
                    lbl,
                    UiAction::CloudFilterRes(i),
                    if self.cloud_res_filter == i {
                        BtnStyle::Selected
                    } else {
                        BtnStyle::Secondary
                    },
                );
                fx += pw + 6.0;
            }
        }
        self.btn(
            d,
            RectF::new(x + w - 108.0, y, 108.0, 32.0),
            if self.cloud_cached_only {
                "Cached: ON"
            } else {
                "Cached only"
            },
            UiAction::CloudToggleCachedOnly,
            if self.cloud_cached_only {
                BtnStyle::Selected
            } else {
                BtnStyle::Secondary
            },
        );
        y += 40.0;

        // Codec filter pills
        let mut cx = x;
        for (i, &lbl) in CODEC_FILTERS.iter().enumerate() {
            let pw = 62.0;
            self.btn(
                d,
                RectF::new(cx, y, pw, 26.0),
                lbl,
                UiAction::CloudFilterCodec(i),
                if self.cloud_codec_filter == i {
                    BtnStyle::Selected
                } else {
                    BtnStyle::Secondary
                },
            );
            cx += pw + 6.0;
        }
        d.draw_text_right(
            &ctrl.net_status,
            RectF::new(cx + 8.0, y + 3.0, (x + w) - (cx + 8.0), 20.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        y += 34.0;

        // Download progress bar
        if let Some(pct) = ctrl.net_progress_pct {
            let bar = RectF::new(x, y, w, 6.0);
            d.fill_round(bar, 3.0, C_ELEVATED);
            let fw = (w * pct as f32 / 100.0).max(6.0);
            d.fill_round(RectF::new(x, y, fw, 6.0), 3.0, C_ACCENT);
            y += 16.0;
        }

        let query = read_hwnd_text(self.edit_search).trim().to_ascii_lowercase();
        let filtered: Vec<usize> = ctrl
            .manifest
            .wallpapers
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                if !query.is_empty() && !item.title.to_ascii_lowercase().contains(&query) {
                    return false;
                }
                if self.cloud_res_filter > 0 {
                    let want_h = match self.cloud_res_filter {
                        1 => 1080,
                        2 => 1440,
                        _ => 2160,
                    };
                    let ok =
                        item.height == want_h || item.variants.iter().any(|v| v.height == want_h);
                    if !ok {
                        return false;
                    }
                }
                if self.cloud_codec_filter > 0 {
                    let want = CODEC_FILTERS[self.cloud_codec_filter]
                        .to_ascii_lowercase()
                        .replace('.', "");
                    let norm = |c: &str| c.to_ascii_lowercase().replace('.', "");
                    let ok = norm(&item.codec).contains(&want)
                        || item.variants.iter().any(|v| norm(&v.codec).contains(&want));
                    if !ok {
                        return false;
                    }
                }
                if self.cloud_cached_only {
                    let cached = ctrl.cache.find_by_sha256(&item.sha256).is_some()
                        || item
                            .variants
                            .iter()
                            .any(|v| ctrl.cache.find_by_sha256(&v.sha256).is_some());
                    if !cached {
                        return false;
                    }
                }
                true
            })
            .map(|(i, _)| i)
            .collect();

        if filtered.is_empty() {
            let empty = RectF::new(x, y + 12.0, w, 120.0);
            d.fill_round(empty, 12.0, C_CARD);
            d.stroke_round(empty, 12.0, C_BORDER, 1.0);
            let msg = if ctrl.config.catalog_url.trim().is_empty() {
                "No Cloud Catalogue URL configured. Open Settings → Cloud & Cache to add your public Supabase Storage URL."
            } else if ctrl.manifest.wallpapers.is_empty() {
                "Catalogue is empty or offline. Click Refresh to fetch the latest JSON manifest."
            } else {
                "No wallpapers match your current search/filter criteria."
            };
            d.draw_text(
                msg,
                RectF::new(empty.x + 24.0, empty.y + 44.0, empty.w - 48.0, 40.0),
                &d.f_center,
                C_TEXT_MUTED,
            );
            return (y + scroll) + 156.0;
        }

        let cols = if w >= 980.0 { 3 } else { 2 };
        let gap = 14.0;
        let card_w = (w - gap * (cols - 1) as f32) / cols as f32;
        let card_h = 224.0;

        for (pos, &idx) in filtered.iter().enumerate() {
            let item = &ctrl.manifest.wallpapers[idx];
            let col = pos % cols;
            let row = pos / cols;
            let cr = RectF::new(
                x + col as f32 * (card_w + gap),
                y + row as f32 * (card_h + gap),
                card_w,
                card_h,
            );
            d.fill_round(cr, 12.0, C_CARD);
            d.stroke_round(cr, 12.0, C_BORDER, 1.0);

            let cached = ctrl.cache.find_by_sha256(&item.sha256).is_some()
                || item
                    .variants
                    .iter()
                    .any(|v| ctrl.cache.find_by_sha256(&v.sha256).is_some());
            let art_lbl = format!(
                "{}×{} {}",
                item.width,
                item.height,
                item.codec.to_ascii_uppercase()
            );
            draw_wallpaper_art(
                d,
                RectF::new(cr.x + 10.0, cr.y + 10.0, cr.w - 20.0, 108.0),
                hash_seed(&item.id),
                &art_lbl,
            );

            d.draw_text(
                &item.title,
                RectF::new(cr.x + 14.0, cr.y + 126.0, cr.w - 28.0, 20.0),
                &d.f_body_bold,
                C_TEXT,
            );
            let meta = format!(
                "{} • {:.0} FPS • {}",
                format_bytes(item.file_size_bytes),
                item.fps,
                if cached {
                    "Cached offline"
                } else {
                    "Cloud download"
                }
            );
            d.draw_text(
                &meta,
                RectF::new(cr.x + 14.0, cr.y + 148.0, cr.w - 28.0, 18.0),
                &d.f_small,
                if cached { C_ACCENT } else { C_TEXT_MUTED },
            );

            let by = cr.y + cr.h - 44.0;
            if cached {
                let aw = (cr.w - 36.0) * 0.62;
                self.btn(
                    d,
                    RectF::new(cr.x + 14.0, by, aw, 30.0),
                    "Apply",
                    UiAction::CloudApply(idx),
                    BtnStyle::Primary,
                );
                self.btn(
                    d,
                    RectF::new(cr.x + 22.0 + aw, by, cr.w - 36.0 - aw, 30.0),
                    "Remove",
                    UiAction::CloudRemoveCached(idx),
                    BtnStyle::Danger,
                );
            } else {
                self.btn(
                    d,
                    RectF::new(cr.x + 14.0, by, cr.w - 28.0, 30.0),
                    "Download & Apply",
                    UiAction::CloudApply(idx),
                    BtnStyle::Primary,
                );
            }
        }

        let rows = filtered.len().div_ceil(cols);
        (y + scroll) + rows as f32 * (card_h + gap) + 20.0
    }

    fn render_local(
        &mut self,
        d: &D2dResources,
        ctrl: &AppController,
        x: f32,
        w: f32,
        scroll: f32,
    ) -> f32 {
        let mut y = 22.0 - scroll;
        d.draw_text(
            "Local Library",
            RectF::new(x, y, w * 0.5, 30.0),
            &d.f_h1,
            C_TEXT,
        );
        self.btn(
            d,
            RectF::new(x + w - 234.0, y, 112.0, 32.0),
            "Open Folder",
            UiAction::LocalOpenFolder,
            BtnStyle::Secondary,
        );
        self.btn(
            d,
            RectF::new(x + w - 114.0, y, 114.0, 32.0),
            "+ Add Video",
            UiAction::LocalAdd,
            BtnStyle::Primary,
        );
        y += 40.0;
        d.draw_text(
            "Drag & drop MP4, WebM, MKV, or MOV files directly onto this window. Removing an entry never deletes the source video.",
            RectF::new(x, y, w, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        y += 28.0;

        if ctrl.library.entries.is_empty() {
            let empty = RectF::new(x, y + 12.0, w, 130.0);
            d.fill_round(empty, 12.0, C_CARD);
            d.stroke_round(empty, 12.0, C_BORDER, 1.0);
            d.draw_text(
                "Your local library is empty.\nClick '+ Add Video' or drag & drop a video file here.",
                RectF::new(empty.x + 24.0, empty.y + 42.0, empty.w - 48.0, 48.0),
                &d.f_center,
                C_TEXT_MUTED,
            );
            return (y + scroll) + 170.0;
        }

        let cols = if w >= 980.0 { 3 } else { 2 };
        let gap = 14.0;
        let card_w = (w - gap * (cols - 1) as f32) / cols as f32;
        let card_h = 224.0;

        for (idx, entry) in ctrl.library.entries.iter().enumerate() {
            let col = idx % cols;
            let row = idx / cols;
            let cr = RectF::new(
                x + col as f32 * (card_w + gap),
                y + row as f32 * (card_h + gap),
                card_w,
                card_h,
            );
            d.fill_round(cr, 12.0, C_CARD);
            d.stroke_round(cr, 12.0, C_BORDER, 1.0);

            let res_txt = match (entry.width, entry.height) {
                (Some(ew), Some(eh)) => format!("{ew}×{eh}"),
                _ => entry.extension.to_ascii_uppercase(),
            };
            self.draw_thumb_or_art(
                d,
                RectF::new(cr.x + 10.0, cr.y + 10.0, cr.w - 20.0, 108.0),
                &entry.path,
                hash_seed(&entry.path),
                &res_txt,
            );

            d.draw_text(
                &entry.title,
                RectF::new(cr.x + 14.0, cr.y + 126.0, cr.w - 28.0, 20.0),
                &d.f_body_bold,
                C_TEXT,
            );
            let exists = std::path::Path::new(&entry.path).exists();
            let codec_lbl = entry.codec.as_deref().unwrap_or("Unknown").to_string();
            let fps_lbl = entry
                .fps
                .map(|f| format!("{f:.0} FPS"))
                .unwrap_or_else(|| "-".to_string());
            let var_suffix = if entry.variants.is_empty() {
                String::new()
            } else {
                format!(" • {} opt", entry.variants.len())
            };
            let meta = format!(
                "{} / {} • {} • {}{}",
                entry.extension.to_ascii_uppercase(),
                codec_lbl,
                fps_lbl,
                if exists {
                    format_bytes(entry.file_size_bytes)
                } else {
                    "File missing".to_string()
                },
                var_suffix
            );
            d.draw_text(
                &meta,
                RectF::new(cr.x + 14.0, cr.y + 148.0, cr.w - 28.0, 18.0),
                &d.f_small,
                if exists { C_TEXT_MUTED } else { C_DANGER },
            );

            let by = cr.y + cr.h - 44.0;
            let aw = (cr.w - 44.0) * 0.44;
            let fw = (cr.w - 44.0) * 0.28;
            let rw = cr.w - 44.0 - aw - fw;
            self.btn(
                d,
                RectF::new(cr.x + 14.0, by, aw, 30.0),
                "Apply",
                UiAction::LocalApply(idx),
                BtnStyle::Primary,
            );
            self.btn(
                d,
                RectF::new(cr.x + 22.0 + aw, by, fw, 30.0),
                "Folder",
                UiAction::LocalReveal(idx),
                BtnStyle::Secondary,
            );
            self.btn(
                d,
                RectF::new(cr.x + 30.0 + aw + fw, by, rw, 30.0),
                "Remove",
                UiAction::LocalRemove(idx),
                BtnStyle::Danger,
            );
        }

        let rows = ctrl.library.entries.len().div_ceil(cols);
        (y + scroll) + rows as f32 * (card_h + gap) + 20.0
    }

    fn render_performance(
        &mut self,
        d: &D2dResources,
        ctrl: &AppController,
        x: f32,
        w: f32,
    ) -> f32 {
        d.draw_text("Performance", RectF::new(x, 22.0, w, 30.0), &d.f_h1, C_TEXT);
        d.draw_text(
            "Process-specific telemetry sampled at 1 Hz only while Overview or Performance is open.",
            RectF::new(x, 54.0, w, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );

        let m = ctrl.last_metrics;
        let kg = 12.0;
        let kw = (w - kg * 3.0) / 4.0;
        let ky = 84.0;
        let fmt_opt = |v: Option<f32>, unit: &str| {
            v.map(|x| format!("{x:.2}{unit}"))
                .unwrap_or_else(|| "Unavailable".to_string())
        };
        let top_kpis = [
            ("PROCESS CPU", format!("{:.2}%", m.cpu_percent), C_ACCENT),
            (
                "PRIVATE WS",
                fmt_opt(m.private_working_set_mb, " MB"),
                C_INFO,
            ),
            (
                "PRIVATE COMMIT",
                format!("{:.1} MB", m.private_committed_mb),
                C_TEXT,
            ),
            (
                "TOTAL WS",
                format!("{:.1} MB", m.total_working_set_mb),
                C_TEXT,
            ),
        ];
        for (i, (lbl, val, col)) in top_kpis.iter().enumerate() {
            let kr = RectF::new(x + i as f32 * (kw + kg), ky, kw, 84.0);
            d.fill_round(kr, 10.0, C_CARD);
            d.stroke_round(kr, 10.0, C_BORDER, 1.0);
            d.draw_text(
                lbl,
                RectF::new(kr.x + 14.0, kr.y + 12.0, kr.w - 28.0, 16.0),
                &d.f_small,
                C_TEXT_MUTED,
            );
            d.draw_text(
                val,
                RectF::new(kr.x + 14.0, kr.y + 34.0, kr.w - 28.0, 34.0),
                &d.f_kpi,
                *col,
            );
        }

        // Process-specific GPU engine card
        let gc = RectF::new(x, 184.0, w, 104.0);
        d.fill_round(gc, 10.0, C_CARD);
        d.stroke_round(gc, 10.0, C_BORDER, 1.0);
        d.draw_text(
            "Process-Specific GPU Engines & Memory (Windows PDH)",
            RectF::new(gc.x + 16.0, gc.y + 12.0, gc.w * 0.65, 18.0),
            &d.f_body_bold,
            C_TEXT,
        );
        d.draw_text_right(
            "Task Manager shows system-wide GPU across all apps",
            RectF::new(gc.x + gc.w * 0.45, gc.y + 12.0, gc.w * 0.55 - 16.0, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let gw = (gc.w - 32.0) / 6.0;
        let gpu_items = [
            ("Video Decode", fmt_opt(m.gpu_video_decode_pct, "%")),
            ("Video Process", fmt_opt(m.gpu_video_processing_pct, "%")),
            ("Copy", fmt_opt(m.gpu_copy_pct, "%")),
            ("3D", fmt_opt(m.gpu_3d_pct, "%")),
            ("Shared Mem", fmt_opt(m.gpu_shared_mb, " MB")),
            ("Dedicated Mem", fmt_opt(m.gpu_dedicated_mb, " MB")),
        ];
        for (i, (lbl, val)) in gpu_items.iter().enumerate() {
            let gx = gc.x + 16.0 + i as f32 * gw;
            d.draw_text(
                lbl,
                RectF::new(gx, gc.y + 42.0, gw - 6.0, 16.0),
                &d.f_small,
                C_TEXT_MUTED,
            );
            d.draw_text(
                val,
                RectF::new(gx, gc.y + 62.0, gw - 6.0, 22.0),
                &d.f_h2,
                C_TEXT,
            );
        }

        // 3 Sparkline charts
        let cw = (w - kg * 2.0) / 3.0;
        draw_sparkline(
            d,
            RectF::new(x, 304.0, cw, 134.0),
            "CPU History",
            &format!("{:.2}%", m.cpu_percent),
            &ctrl.cpu_history,
            5.0,
            C_ACCENT,
        );
        draw_sparkline(
            d,
            RectF::new(x + cw + kg, 304.0, cw, 134.0),
            "Memory History",
            &format!(
                "{:.1} MB",
                m.private_working_set_mb.unwrap_or(m.private_committed_mb)
            ),
            &ctrl.mem_history,
            50.0,
            C_INFO,
        );
        draw_sparkline(
            d,
            RectF::new(x + (cw + kg) * 2.0, 304.0, cw, 134.0),
            "GPU Decode",
            &fmt_opt(m.gpu_video_decode_pct, "%"),
            &ctrl.gpu_dec_history,
            25.0,
            C_WARN,
        );

        // Playback & Cache summary card
        let pc = RectF::new(x, 454.0, w, 128.0);
        d.fill_round(pc, 10.0, C_CARD);
        d.stroke_round(pc, 10.0, C_BORDER, 1.0);
        let fps = ctrl.player.as_ref().map(|p| p.measured_fps).unwrap_or(0.0);
        let hw = if ctrl.player.is_none() {
            "Released (engine stopped)"
        } else if ctrl.playback_state == PlaybackState::Playing
            && ctrl
                .last_metrics
                .gpu_video_decode_pct
                .is_some_and(|v| v > 0.1)
        {
            "Hardware (DXVA Active)"
        } else {
            match is_codec_hw_accelerated(&ctrl.active_codec_hint, &ctrl.codecs) {
                DecoderSupport::Hardware => "Hardware MFT",
                DecoderSupport::DxvaCapable => "DXVA / D3D11 Capable",
                DecoderSupport::SoftwareOnly => "Sync MFT (DXVA)",
                DecoderSupport::Unavailable => "Unavailable",
            }
        };
        let resume_txt = ctrl
            .last_resume_latency_ms
            .map(|ms| format!("{ms} ms"))
            .unwrap_or_else(|| "N/A".to_string());
        let app_gpu_txt = ctrl
            .last_app_gpu_pct
            .map(|v| format!("{v:.2}%"))
            .unwrap_or_else(|| "Unavailable".to_string());
        d.draw_text(
            &format!(
                "Playback, Budget ({}) & Cache Summary",
                ctrl.budget_ctrl.status.label()
            ),
            RectF::new(pc.x + 16.0, pc.y + 12.0, 420.0, 20.0),
            &d.f_body_bold,
            C_TEXT,
        );
        d.draw_text_right(
            &format!(
                "Target: {}  •  Max Engine: {app_gpu_txt}",
                ctrl.config.gpu_budget.display_name()
            ),
            RectF::new(pc.x + 420.0, pc.y + 12.0, pc.w - 436.0, 20.0),
            &d.f_small,
            C_ACCENT,
        );
        d.draw_text(
            &format!(
                "State: {}   •   Resolution: {}   •   Presented FPS: {:.1}   •   Decoder: {}   •   Resume Latency: {}",
                ctrl.playback_state.label(),
                ctrl.active_resolution_label,
                fps,
                hw,
                resume_txt
            ),
            RectF::new(pc.x + 16.0, pc.y + 40.0, pc.w - 32.0, 20.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let used = ctrl.cache.usage_bytes();
        let limit = ctrl.config.cache_limit_bytes().max(1);
        let pct = (used as f64 / limit as f64).clamp(0.0, 1.0) as f32;
        d.draw_text(
            &format!(
                "Disk Cache: {} / {} ({:.0}%)",
                format_bytes(used),
                format_bytes(limit),
                pct * 100.0
            ),
            RectF::new(pc.x + 16.0, pc.y + 70.0, pc.w - 32.0, 18.0),
            &d.f_small,
            C_TEXT,
        );
        let bar = RectF::new(pc.x + 16.0, pc.y + 96.0, pc.w - 32.0, 8.0);
        d.fill_round(bar, 4.0, C_ELEVATED);
        d.fill_round(
            RectF::new(bar.x, bar.y, (bar.w * pct).max(4.0), 8.0),
            4.0,
            C_ACCENT,
        );

        610.0
    }

    fn render_settings(
        &mut self,
        d: &D2dResources,
        ctrl: &AppController,
        x: f32,
        w: f32,
        scroll: f32,
    ) -> f32 {
        let mut y = 22.0 - scroll;
        d.draw_text("Settings", RectF::new(x, y, w, 30.0), &d.f_h1, C_TEXT);
        y += 42.0;

        if !self.settings_feedback.is_empty() {
            let fg = if self.settings_feedback_err {
                C_DANGER
            } else {
                C_ACCENT
            };
            let bg = if self.settings_feedback_err {
                C_DANGER_TINT
            } else {
                C_ACCENT_TINT
            };
            let fb = RectF::new(x, y, w, 34.0);
            d.fill_round(fb, 8.0, bg);
            d.stroke_round(fb, 8.0, fg, 1.0);
            let msg = self.settings_feedback.clone();
            d.draw_text(
                &msg,
                RectF::new(fb.x + 14.0, fb.y + 8.0, fb.w - 28.0, 20.0),
                &d.f_body,
                fg,
            );
            y += 44.0;
        }

        // Section: Playback & GPU Budget
        let c1 = RectF::new(x, y, w, 344.0);
        d.fill_round(c1, 10.0, C_CARD);
        d.stroke_round(c1, 10.0, C_BORDER, 1.0);
        d.draw_text(
            "Playback & Adaptive GPU Budget",
            RectF::new(c1.x + 16.0, c1.y + 12.0, 280.0, 20.0),
            &d.f_h2,
            C_TEXT,
        );
        d.draw_text_right(
            ctrl.budget_ctrl.status.label(),
            RectF::new(c1.x + 300.0, c1.y + 12.0, c1.w - 316.0, 20.0),
            &d.f_body_bold,
            C_ACCENT,
        );
        d.draw_text(
            "Performance Mode",
            RectF::new(c1.x + 16.0, c1.y + 40.0, 140.0, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let gap = 5.0;
        let m_count = PerformanceMode::ALL.len() as f32;
        let mw = (c1.w - 170.0 - gap * (m_count - 1.0)) / m_count;
        for (i, &mode) in PerformanceMode::ALL.iter().enumerate() {
            self.btn(
                d,
                RectF::new(c1.x + 154.0 + i as f32 * (mw + gap), c1.y + 36.0, mw, 28.0),
                mode.display_name(),
                UiAction::SetPerfMode(mode),
                if ctrl.config.performance_mode == mode {
                    BtnStyle::Selected
                } else {
                    BtnStyle::Secondary
                },
            );
        }
        d.draw_text(
            "GPU Budget Target",
            RectF::new(c1.x + 16.0, c1.y + 166.0, 140.0, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let bw_g = (c1.w - 170.0 - gap * 5.0) / 6.0;
        for (i, &b) in GpuBudget::ALL.iter().enumerate() {
            self.btn(
                d,
                RectF::new(
                    c1.x + 154.0 + i as f32 * (bw_g + gap),
                    c1.y + 162.0,
                    bw_g,
                    28.0,
                ),
                b.display_name(),
                UiAction::SetGpuBudget(b),
                if ctrl.config.gpu_budget == b {
                    BtnStyle::Selected
                } else {
                    BtnStyle::Secondary
                },
            );
        }
        self.toggle_row(
            d,
            c1.x + 16.0,
            c1.y + 204.0,
            c1.w - 32.0,
            "Prefer continuous animation",
            "Keep playing the lowest available variant instead of switching to static.",
            ctrl.config.prefer_animation_over_budget,
            UiAction::TogglePreferAnim,
        );
        self.toggle_row(
            d,
            c1.x + 16.0,
            c1.y + 246.0,
            c1.w - 32.0,
            "Allow automatic static fallback",
            "Fall back to static wallpaper if no animated variant fits the budget.",
            ctrl.config.allow_budget_static_fallback,
            UiAction::ToggleBudgetStaticFallback,
        );
        self.toggle_row(
            d,
            c1.x + 16.0,
            c1.y + 288.0,
            c1.w - 32.0,
            "Adaptive quality recovery",
            "Step back up when GPU usage stays well below budget.",
            ctrl.config.adaptive_recovery_enabled,
            UiAction::ToggleAdaptiveRecovery,
        );
        d.draw_text(
            "Video Quality",
            RectF::new(c1.x + 16.0, c1.y + 82.0, 140.0, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let qw = (c1.w - 170.0 - gap * 5.0) / 6.0;
        let q_labels = ["Auto", "Native", "720p", "1080p", "1440p", "4K"];
        for (i, &q) in VideoQuality::ALL.iter().enumerate() {
            self.btn(
                d,
                RectF::new(c1.x + 154.0 + i as f32 * (qw + gap), c1.y + 78.0, qw, 28.0),
                q_labels[i],
                UiAction::SetQuality(q),
                if ctrl.config.default_video_quality == q {
                    BtnStyle::Selected
                } else {
                    BtnStyle::Secondary
                },
            );
        }
        d.draw_text(
            "GPU Preference",
            RectF::new(c1.x + 16.0, c1.y + 124.0, 140.0, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let gw = (c1.w - 170.0 - gap * 2.0) / 3.0;
        let g_labels = ["Automatic", "Integrated", "Dedicated"];
        for (i, &g) in GpuPreference::ALL.iter().enumerate() {
            self.btn(
                d,
                RectF::new(c1.x + 154.0 + i as f32 * (gw + gap), c1.y + 120.0, gw, 28.0),
                g_labels[i],
                UiAction::SetGpuPref(g),
                if ctrl.config.gpu_preference == g {
                    BtnStyle::Selected
                } else {
                    BtnStyle::Secondary
                },
            );
        }
        y += c1.h + 14.0;

        // Section: Power Management
        let c2 = RectF::new(x, y, w, 318.0);
        d.fill_round(c2, 10.0, C_CARD);
        d.stroke_round(c2, 10.0, C_BORDER, 1.0);
        d.draw_text(
            "Power Management",
            RectF::new(c2.x + 16.0, c2.y + 12.0, 240.0, 20.0),
            &d.f_h2,
            C_TEXT,
        );
        self.toggle_row(
            d,
            c2.x + 16.0,
            c2.y + 42.0,
            c2.w - 32.0,
            "Pause on maximized windows",
            "Stops decoding when a maximized window covers the desktop.",
            ctrl.config.pause_on_maximized,
            UiAction::TogglePauseMax,
        );
        self.toggle_row(
            d,
            c2.x + 16.0,
            c2.y + 84.0,
            c2.w - 32.0,
            "Pause on fullscreen apps",
            "Immediately deep-suspends during fullscreen video or apps.",
            ctrl.config.pause_on_fullscreen,
            UiAction::TogglePauseFs,
        );
        self.toggle_row(
            d,
            c2.x + 16.0,
            c2.y + 126.0,
            c2.w - 32.0,
            "Pause during gaming",
            "Releases GPU/DXVA resources when D3D fullscreen gaming is detected.",
            ctrl.config.pause_during_gaming,
            UiAction::TogglePauseGame,
        );
        self.toggle_row(
            d,
            c2.x + 16.0,
            c2.y + 168.0,
            c2.w - 32.0,
            "Pause when desktop hidden",
            "Conserves power when desktop is obscured.",
            ctrl.config.pause_when_desktop_hidden,
            UiAction::TogglePauseHidden,
        );
        self.toggle_row(
            d,
            c2.x + 16.0,
            c2.y + 210.0,
            c2.w - 32.0,
            "Enable Deep Suspend",
            "Fully drops MediaEngine, swap chain, and D3D11 after timeout.",
            ctrl.config.deep_suspend_enabled,
            UiAction::ToggleDeepSuspend,
        );

        d.draw_text(
            "Deep Suspend Timeout (s)",
            RectF::new(c2.x + 16.0, c2.y + 266.0, 180.0, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let d_in = RectF::new(c2.x + 186.0, c2.y + 260.0, 74.0, 28.0);
        d.fill_round(d_in, 6.0, d2d_rgb(0x14, 0x16, 0x19));
        d.stroke_round(d_in, 6.0, C_BORDER, 1.0);
        self.rect_deep_input = Some(RectF::new(d_in.x + 8.0, d_in.y + 5.0, d_in.w - 16.0, 18.0));

        d.draw_text(
            "Battery Saver:",
            RectF::new(c2.x + 280.0, c2.y + 266.0, 95.0, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let bw = ((c2.w - 394.0 - gap * 2.0) / 3.0).max(60.0);
        let b_labels = ["Static", "Pause", "Continue"];
        for (i, &b) in BatterySaverBehavior::ALL.iter().enumerate() {
            self.btn(
                d,
                RectF::new(c2.x + 378.0 + i as f32 * (bw + gap), c2.y + 260.0, bw, 28.0),
                b_labels[i],
                UiAction::SetBattery(b),
                if ctrl.config.battery_saver_behavior == b {
                    BtnStyle::Selected
                } else {
                    BtnStyle::Secondary
                },
            );
        }
        y += c2.h + 14.0;

        // Section: Cloud & Cache
        let c3 = RectF::new(x, y, w, 152.0);
        d.fill_round(c3, 10.0, C_CARD);
        d.stroke_round(c3, 10.0, C_BORDER, 1.0);
        d.draw_text(
            "Cloud & Cache",
            RectF::new(c3.x + 16.0, c3.y + 12.0, 240.0, 20.0),
            &d.f_h2,
            C_TEXT,
        );
        d.draw_text(
            "Supabase Catalogue URL (HTTPS)",
            RectF::new(c3.x + 16.0, c3.y + 40.0, 240.0, 16.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let url_r = RectF::new(c3.x + 16.0, c3.y + 58.0, c3.w - 230.0, 30.0);
        d.fill_round(url_r, 6.0, d2d_rgb(0x14, 0x16, 0x19));
        d.stroke_round(url_r, 6.0, C_BORDER, 1.0);
        self.rect_catalog_input = Some(RectF::new(
            url_r.x + 8.0,
            url_r.y + 6.0,
            url_r.w - 16.0,
            18.0,
        ));
        self.btn(
            d,
            RectF::new(c3.x + c3.w - 204.0, c3.y + 58.0, 96.0, 30.0),
            "Test URL",
            UiAction::TestCloudUrl,
            BtnStyle::Secondary,
        );
        self.btn(
            d,
            RectF::new(c3.x + c3.w - 100.0, c3.y + 58.0, 84.0, 30.0),
            "Save",
            UiAction::SaveCloudSettings,
            BtnStyle::Primary,
        );

        d.draw_text(
            "Cache Limit (MB)",
            RectF::new(c3.x + 16.0, c3.y + 108.0, 120.0, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        let cm_r = RectF::new(c3.x + 126.0, c3.y + 102.0, 84.0, 28.0);
        d.fill_round(cm_r, 6.0, d2d_rgb(0x14, 0x16, 0x19));
        d.stroke_round(cm_r, 6.0, C_BORDER, 1.0);
        self.rect_cache_input = Some(RectF::new(cm_r.x + 8.0, cm_r.y + 5.0, cm_r.w - 16.0, 18.0));
        d.draw_text(
            &format!("Used: {}", format_bytes(ctrl.cache.usage_bytes())),
            RectF::new(c3.x + 224.0, c3.y + 108.0, 180.0, 18.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        self.btn(
            d,
            RectF::new(c3.x + c3.w - 168.0, c3.y + 102.0, 152.0, 28.0),
            "Clear Inactive Cache",
            UiAction::ClearCache,
            BtnStyle::Danger,
        );
        y += c3.h + 14.0;

        // Section: Startup & About
        let c4 = RectF::new(x, y, w, 178.0);
        d.fill_round(c4, 10.0, C_CARD);
        d.stroke_round(c4, 10.0, C_BORDER, 1.0);
        d.draw_text(
            "Startup & About",
            RectF::new(c4.x + 16.0, c4.y + 12.0, 240.0, 20.0),
            &d.f_h2,
            C_TEXT,
        );
        self.toggle_row(
            d,
            c4.x + 16.0,
            c4.y + 42.0,
            c4.w - 32.0,
            "Launch at Windows startup",
            "Starts NimbusWall Lite per-user via HKCU Run (uses --minimized).",
            ctrl.config.launch_at_startup,
            UiAction::ToggleStartup,
        );
        self.toggle_row(
            d,
            c4.x + 16.0,
            c4.y + 84.0,
            c4.w - 32.0,
            "Start minimized to tray",
            "Keeps Settings closed during automatic Windows startup.",
            ctrl.config.start_minimized,
            UiAction::ToggleStartMinimized,
        );
        d.draw_text(
            "NimbusWall Lite v1.3.0  •  Mohamed Abrar S A  •  MIT License  •  Unsigned personal build",
            RectF::new(c4.x + 16.0, c4.y + 138.0, c4.w - 280.0, 20.0),
            &d.f_small,
            C_TEXT_MUTED,
        );
        self.btn(
            d,
            RectF::new(c4.x + c4.w - 252.0, c4.y + 132.0, 114.0, 30.0),
            "Open Logs",
            UiAction::OpenLogsFolder,
            BtnStyle::Secondary,
        );
        self.btn(
            d,
            RectF::new(c4.x + c4.w - 130.0, c4.y + 132.0, 114.0, 30.0),
            "Defaults",
            UiAction::RestoreDefaults,
            BtnStyle::Danger,
        );
        y += c4.h + 16.0;

        y + scroll
    }

    fn reposition_edits(&self) {
        let place = |h: HWND, r_opt: Option<RectF>| unsafe {
            if let Some(r) = r_opt {
                let _ = MoveWindow(
                    h,
                    dip_to_px(r.x, self.dpi),
                    dip_to_px(r.y, self.dpi),
                    dip_to_px(r.w, self.dpi).max(20),
                    dip_to_px(r.h, self.dpi).max(16),
                    true,
                );
                let _ = ShowWindow(h, SW_SHOW);
            } else {
                let _ = ShowWindow(h, windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
            }
        };
        place(self.edit_search, self.rect_search_input);
        place(self.edit_catalog_url, self.rect_catalog_input);
        place(self.edit_cache_mb, self.rect_cache_input);
        place(self.edit_deep_secs, self.rect_deep_input);
    }

    fn handle_action(&mut self, action: UiAction) {
        let ctrl = unsafe { &mut *self.controller_ptr };
        match action {
            UiAction::Nav(tab) => {
                self.active_tab = tab;
                if tab == TAB_OVERVIEW || tab == TAB_PERF {
                    ctrl.push_metrics_sample(true);
                }
            }
            UiAction::PlayOrResume => ctrl.resume_by_user(),
            UiAction::Pause => ctrl.pause_by_user(),
            UiAction::DeepSuspend => ctrl.deep_suspend_by_user(),
            UiAction::Stop => ctrl.stop_playback(),
            UiAction::SetPerfMode(m) => {
                ctrl.set_performance_mode(m);
                self.settings_feedback = format!("Performance mode set to {}.", m.display_name());
                self.settings_feedback_err = false;
            }
            UiAction::CloudRefresh => ctrl.start_catalog_refresh(),
            UiAction::CloudCancel => ctrl.cancel_network_task(),
            UiAction::CloudFilterRes(i) => self.cloud_res_filter = i,
            UiAction::CloudFilterCodec(i) => self.cloud_codec_filter = i,
            UiAction::CloudToggleCachedOnly => self.cloud_cached_only = !self.cloud_cached_only,
            UiAction::CloudApply(idx) => {
                if let Some(item) = ctrl.manifest.wallpapers.get(idx).cloned() {
                    ctrl.start_cloud_download(&item);
                }
            }
            UiAction::CloudRemoveCached(idx) => {
                if let Some(item) = ctrl.manifest.wallpapers.get(idx).cloned() {
                    let sha = ctrl
                        .cache
                        .find_by_sha256(&item.sha256)
                        .map(|_| item.sha256.clone())
                        .or_else(|| {
                            item.variants
                                .iter()
                                .find(|v| ctrl.cache.find_by_sha256(&v.sha256).is_some())
                                .map(|v| v.sha256.clone())
                        });
                    if let Some(s) = sha {
                        if let Err(e) = ctrl.remove_cached_by_sha256(&s) {
                            ctrl.net_status = e.to_string();
                        }
                    }
                }
            }
            UiAction::LocalAdd => {
                if let Some(path) = pick_video_file(self.hwnd) {
                    if let Ok(entry) = ctrl.library.import_file(&path) {
                        ctrl.try_auto_attach_variants_for(&entry.id);
                    }
                    let _ = ctrl.library.save_atomic(&ctrl.paths.library_file);
                }
            }
            UiAction::LocalOpenFolder => {
                if let Some(entry) = ctrl.library.entries.first() {
                    if let Some(parent) = std::path::Path::new(&entry.path).parent() {
                        shell_open_path(&parent.to_string_lossy(), None);
                        return;
                    }
                }
                shell_open_path(&ctrl.paths.data_dir.to_string_lossy(), None);
            }
            UiAction::LocalApply(idx) => ctrl.apply_local_entry(idx),
            UiAction::LocalReveal(idx) => {
                if let Some(entry) = ctrl.library.entries.get(idx) {
                    shell_open_path("explorer.exe", Some(&format!("/select,\"{}\"", entry.path)));
                }
            }
            UiAction::LocalRemove(idx) => {
                if let Some(entry) = ctrl.library.entries.get(idx).cloned() {
                    ctrl.library.remove_entry(&entry.id);
                    let _ = ctrl.library.save_atomic(&ctrl.paths.library_file);
                }
            }
            UiAction::SetQuality(q) => {
                ctrl.config.default_video_quality = q;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
            }
            UiAction::SetGpuPref(g) => {
                ctrl.config.gpu_preference = g;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
                ctrl.rebuild_player_for_gpu_pref();
            }
            UiAction::SetGpuBudget(b) => {
                ctrl.config.gpu_budget = b;
                ctrl.budget_ctrl.reset();
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
            }
            UiAction::TogglePreferAnim => {
                ctrl.config.prefer_animation_over_budget =
                    !ctrl.config.prefer_animation_over_budget;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
            }
            UiAction::ToggleBudgetStaticFallback => {
                ctrl.config.allow_budget_static_fallback =
                    !ctrl.config.allow_budget_static_fallback;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
            }
            UiAction::ToggleAdaptiveRecovery => {
                ctrl.config.adaptive_recovery_enabled = !ctrl.config.adaptive_recovery_enabled;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
            }
            UiAction::SetBattery(b) => {
                ctrl.config.battery_saver_behavior = b;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
                ctrl.evaluate_power_now(true);
            }
            UiAction::TogglePauseMax => {
                ctrl.config.pause_on_maximized = !ctrl.config.pause_on_maximized;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
                ctrl.evaluate_power_now(true);
            }
            UiAction::TogglePauseFs => {
                ctrl.config.pause_on_fullscreen = !ctrl.config.pause_on_fullscreen;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
                ctrl.evaluate_power_now(true);
            }
            UiAction::TogglePauseGame => {
                ctrl.config.pause_during_gaming = !ctrl.config.pause_during_gaming;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
                ctrl.evaluate_power_now(true);
            }
            UiAction::TogglePauseHidden => {
                ctrl.config.pause_when_desktop_hidden = !ctrl.config.pause_when_desktop_hidden;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
                ctrl.evaluate_power_now(true);
            }
            UiAction::ToggleDeepSuspend => {
                ctrl.config.deep_suspend_enabled = !ctrl.config.deep_suspend_enabled;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
            }
            UiAction::ToggleStartup => {
                ctrl.config.launch_at_startup = !ctrl.config.launch_at_startup;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
                ctrl.apply_startup_setting();
            }
            UiAction::ToggleStartMinimized => {
                ctrl.config.start_minimized = !ctrl.config.start_minimized;
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
                ctrl.apply_startup_setting();
            }
            UiAction::SaveCloudSettings => {
                let url = read_hwnd_text(self.edit_catalog_url).trim().to_string();
                if !url.is_empty()
                    && !url.starts_with("https://")
                    && !ctrl.config.allow_http_local_testing
                {
                    self.settings_feedback = "Catalogue URL must use HTTPS.".to_string();
                    self.settings_feedback_err = true;
                } else {
                    ctrl.config.catalog_url = url;
                    if let Ok(mb) = read_hwnd_text(self.edit_cache_mb).trim().parse::<u64>() {
                        ctrl.config.cache_limit_mb = mb;
                    }
                    if let Ok(sec) = read_hwnd_text(self.edit_deep_secs).trim().parse::<u64>() {
                        ctrl.config.deep_suspend_after_secs = sec;
                    }
                    ctrl.config.validate();
                    let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
                    set_hwnd_text(self.edit_cache_mb, &ctrl.config.cache_limit_mb.to_string());
                    set_hwnd_text(
                        self.edit_deep_secs,
                        &ctrl.config.deep_suspend_after_secs.to_string(),
                    );
                    self.settings_feedback = "Saved cloud and cache settings.".to_string();
                    self.settings_feedback_err = false;
                }
            }
            UiAction::TestCloudUrl => {
                let url = read_hwnd_text(self.edit_catalog_url).trim().to_string();
                if !url.starts_with("https://") && !ctrl.config.allow_http_local_testing {
                    self.settings_feedback = "Catalogue URL must start with https://.".to_string();
                    self.settings_feedback_err = true;
                } else {
                    ctrl.config.catalog_url = url;
                    let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
                    ctrl.start_catalog_refresh();
                    self.settings_feedback =
                        "Testing catalogue URL... check Cloud Library status.".to_string();
                    self.settings_feedback_err = false;
                }
            }
            UiAction::ClearCache => {
                let freed = ctrl.clear_cache();
                self.settings_feedback =
                    format!("Cleared inactive cache (freed {}).", format_bytes(freed));
                self.settings_feedback_err = false;
            }
            UiAction::RestoreDefaults => {
                let keep_url = ctrl.config.catalog_url.clone();
                let keep_wp = ctrl.config.active_wallpaper.clone();
                ctrl.config = AppConfig {
                    catalog_url: keep_url,
                    active_wallpaper: keep_wp,
                    ..AppConfig::default()
                };
                let _ = ctrl.config.save_atomic(&ctrl.paths.config_file);
                set_hwnd_text(self.edit_cache_mb, &ctrl.config.cache_limit_mb.to_string());
                set_hwnd_text(
                    self.edit_deep_secs,
                    &ctrl.config.deep_suspend_after_secs.to_string(),
                );
                ctrl.apply_startup_setting();
                self.settings_feedback =
                    "Restored defaults (Supabase URL & active wallpaper kept).".to_string();
                self.settings_feedback_err = false;
            }
            UiAction::OpenLogsFolder => {
                shell_open_path(&ctrl.paths.logs_dir.to_string_lossy(), None);
            }
            UiAction::OptimizeWallpaper => {
                // Opens the external Google Colab optimizer guide (no background laptop transcoding).
                let guide = PathBuf::from(r"D:\NimbusWall-Lite\tools\cloud_optimizer\README.md");
                if guide.exists() {
                    shell_open_path(&guide.to_string_lossy(), None);
                } else {
                    self.settings_feedback =
                        "See tools/cloud_optimizer/NimbusWall_Optimizer.ipynb (Google Colab)."
                            .to_string();
                    self.settings_feedback_err = false;
                }
            }
        }
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }
}

#[derive(Clone, Copy)]
enum BtnStyle {
    Primary,
    Secondary,
    Selected,
    Danger,
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_GETMINMAXINFO {
        let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
        let dpi = GetDpiForWindow(hwnd).max(96);
        mmi.ptMinTrackSize.x = dip_to_px(MIN_W_DIP, dpi);
        mmi.ptMinTrackSize.y = dip_to_px(MIN_H_DIP, dpi);
        return LRESULT(0);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsWindowState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let hdc = windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
            st.render_to_dc(hdc);
            let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        0x0318 /* WM_PRINTCLIENT */ => {
            let hdc = HDC(wparam.0 as *mut _);
            if !hdc.0.is_null() {
                st.render_to_dc(hdc);
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            st.dpi = new_dpi.max(96);
            st.edit_theme = EditTheme::new(st.dpi);
            for h in [
                st.edit_search,
                st.edit_catalog_url,
                st.edit_cache_mb,
                st.edit_deep_secs,
            ] {
                let _ = SendMessageW(
                    h,
                    WM_SETFONT,
                    WPARAM(st.edit_theme.font.0 as usize),
                    LPARAM(1),
                );
            }
            if let Some(ref d) = st.d2d {
                d.target.SetDpi(st.dpi as f32, st.dpi as f32);
            }
            let suggested = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !st.tracking_leave {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                st.tracking_leave = true;
            }
            let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
            let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
            st.hover_pos = Some((x, y));
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            st.tracking_leave = false;
            st.hover_pos = None;
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = px_to_dip((lparam.0 & 0xFFFF) as i16 as i32, st.dpi);
            let y = px_to_dip(((lparam.0 >> 16) & 0xFFFF) as i16 as i32, st.dpi);
            let hit = st
                .hit_boxes
                .iter()
                .rev()
                .find(|hb| hb.rect.contains(x, y))
                .map(|hb| hb.action.clone());
            if let Some(act) = hit {
                st.handle_action(act);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let tab = st.active_tab;
            let max_s = st.max_scroll_y[tab];
            if max_s > 0.0 {
                st.scroll_y[tab] = (st.scroll_y[tab] - (delta / 120.0) * 48.0).clamp(0.0, max_s);
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut _);
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            let ctrl = &mut *st.controller_ptr;
            let mut imported = 0usize;
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; len as usize + 1];
                let got = DragQueryFileW(hdrop, i, Some(&mut buf));
                let p = PathBuf::from(String::from_utf16_lossy(&buf[..got as usize]));
                if is_supported_video_path(&p) {
                    if let Ok(entry) = ctrl.library.import_file(&p) {
                        ctrl.try_auto_attach_variants_for(&entry.id);
                        imported += 1;
                    }
                }
            }
            DragFinish(hdrop);
            if imported > 0 {
                let _ = ctrl.library.save_atomic(&ctrl.paths.library_file);
                st.active_tab = TAB_LOCAL;
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            SetBkColor(hdc, COL_EDIT_BG);
            SetTextColor(hdc, COL_EDIT_TEXT);
            LRESULT(st.edit_theme.bg_brush.0 as isize)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if id == ID_EDIT_SEARCH && code == EN_CHANGE {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let mut state = Box::from_raw(ptr);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            state.thumb_cache.clear();
            state.d2d = None;
            if !state.controller_ptr.is_null() {
                let ctrl = &mut *state.controller_ptr;
                ctrl.settings_hwnd = HWND::default();
                let _ = KillTimer(ctrl.main_hwnd, TIMER_PERF_UI);
                // Release PDH query handles completely when UI closes!
                ctrl.monitor.release_gpu_counters();
            }
            drop(state); // Drops D2D factory, render target, brushes, DirectWrite, EditTheme.
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

//! NimbusWall Lite v1.1.0 design tokens, DWM dark title-bar helper, and GDI colors
//! for embedded borderless native `EDIT` inputs.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, FF_SWISS, FW_NORMAL, HBRUSH, HFONT, HGDIOBJ,
    OUT_DEFAULT_PRECIS,
};

use nw_win32::to_wide_null;

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

pub const fn d2d_rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

pub const fn d2d_rgb(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    d2d_rgba(r, g, b, 1.0)
}

// v1.1.0 Windows 11 Dark Design System
pub const C_BG: D2D1_COLOR_F = d2d_rgb(0x10, 0x11, 0x13); // #101113
pub const C_SIDEBAR: D2D1_COLOR_F = d2d_rgb(0x15, 0x17, 0x19); // #151719
pub const C_CARD: D2D1_COLOR_F = d2d_rgb(0x1B, 0x1E, 0x21); // #1B1E21
pub const C_ELEVATED: D2D1_COLOR_F = d2d_rgb(0x24, 0x27, 0x2B); // #24272B
pub const C_ELEVATED_HOVER: D2D1_COLOR_F = d2d_rgb(0x2C, 0x30, 0x36); // #2C3036
pub const C_ACCENT: D2D1_COLOR_F = d2d_rgb(0x39, 0xC9, 0x5A); // #39C95A
pub const C_ACCENT_HOVER: D2D1_COLOR_F = d2d_rgb(0x47, 0xD8, 0x67);
pub const C_ACCENT_TINT: D2D1_COLOR_F = d2d_rgba(0x39, 0xC9, 0x5A, 0.14);
pub const C_TEXT: D2D1_COLOR_F = d2d_rgb(0xF4, 0xF5, 0xF6); // #F4F5F6
pub const C_TEXT_MUTED: D2D1_COLOR_F = d2d_rgb(0x9C, 0xA3, 0xAF); // #9CA3AF
pub const C_BORDER: D2D1_COLOR_F = d2d_rgb(0x30, 0x34, 0x3A); // #30343A
pub const C_DANGER: D2D1_COLOR_F = d2d_rgb(0xF8, 0x71, 0x71); // #F87171
pub const C_DANGER_TINT: D2D1_COLOR_F = d2d_rgba(0xF8, 0x71, 0x71, 0.15);
pub const C_WARN: D2D1_COLOR_F = d2d_rgb(0xFB, 0xBF, 0x24); // #FBBF24
pub const C_WARN_TINT: D2D1_COLOR_F = d2d_rgba(0xFB, 0xBF, 0x24, 0.14);
pub const C_INFO: D2D1_COLOR_F = d2d_rgb(0x60, 0xA5, 0xFA); // #60A5FA
pub const C_INFO_TINT: D2D1_COLOR_F = d2d_rgba(0x60, 0xA5, 0xFA, 0.14);
pub const C_DARK_TEXT_ON_ACCENT: D2D1_COLOR_F = d2d_rgb(0x0B, 0x1A, 0x0E);

// GDI equivalents for native borderless dark EDIT controls
pub const COL_EDIT_BG: COLORREF = rgb(0x14, 0x16, 0x19);
pub const COL_EDIT_TEXT: COLORREF = rgb(0xF4, 0xF5, 0xF6);
pub const COL_CAPTION: COLORREF = rgb(0x10, 0x11, 0x13);
pub const COL_BORDER_REF: COLORREF = rgb(0x30, 0x34, 0x3A);

/// Applies native Windows 11 dark title bar, caption/border color, and rounded corners.
pub fn apply_dark_window_chrome(hwnd: HWND) {
    let dark: i32 = 1;
    let corners: u32 = DWMWCP_ROUND.0 as u32;
    let caption: u32 = COL_CAPTION.0;
    let text: u32 = COL_EDIT_TEXT.0;
    let border: u32 = COL_BORDER_REF.0;
    // SAFETY: Standard DWM attributes applied to our own top-level HWND; unsupported attributes
    // on older Windows 10 builds cleanly return an error we ignore.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corners as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            &caption as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            &text as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// Minimal GDI resources solely for embedded native dark text inputs (EDIT controls).
pub struct EditTheme {
    pub bg_brush: HBRUSH,
    pub font: HFONT,
}

impl EditTheme {
    pub fn new(dpi: u32) -> Self {
        let height = -((9 * dpi as i32) / 72).max(12);
        let face = to_wide_null("Segoe UI Variable Text");
        // SAFETY: Standard GDI brush/font creation; freed deterministically in Drop.
        unsafe {
            Self {
                bg_brush: CreateSolidBrush(COL_EDIT_BG),
                font: CreateFontW(
                    height,
                    0,
                    0,
                    0,
                    FW_NORMAL.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    OUT_DEFAULT_PRECIS.0 as u32,
                    CLIP_DEFAULT_PRECIS.0 as u32,
                    CLEARTYPE_QUALITY.0 as u32,
                    (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                    PCWSTR(face.as_ptr()),
                ),
            }
        }
    }
}

impl Drop for EditTheme {
    fn drop(&mut self) {
        // SAFETY: Deleting GDI objects exclusively owned by EditTheme.
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.bg_brush.0));
            let _ = DeleteObject(HGDIOBJ(self.font.0));
        }
    }
}

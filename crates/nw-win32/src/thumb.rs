//! Static video thumbnail extraction via built-in Windows Shell `IShellItemImageFactory`.
//! Zero FFmpeg dependency, zero second `IMFMediaEngine`, and leverages Windows' own thumbnail cache.

use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
};

use crate::to_wide_null;

#[derive(Debug, Clone)]
pub struct ThumbnailRgba {
    pub width: u32,
    pub height: u32,
    /// Top-down premultiplied BGRA pixels suitable for `ID2D1RenderTarget::CreateBitmap`.
    pub bgra: Vec<u8>,
}

/// Extracts a static thumbnail frame for a local video file at up to `max_w x max_h`.
/// Returns `None` cleanly if Windows has no thumbnail provider for the file.
pub fn extract_shell_thumbnail(path: &Path, max_w: i32, max_h: i32) -> Option<ThumbnailRgba> {
    extract_shell_image_internal(path, max_w.clamp(64, 512), max_h.clamp(64, 512), true)
}

/// Decodes a local image file (e.g., `.nwp` JPEG/PNG background) at up to `max_w x max_h`
/// using the built-in Windows Shell image factory. Zero extra runtime dependencies.
pub fn extract_image_bgra(path: &Path, max_w: i32, max_h: i32) -> Option<ThumbnailRgba> {
    extract_shell_image_internal(path, max_w.clamp(64, 3840), max_h.clamp(64, 2160), false)
}

fn extract_shell_image_internal(
    path: &Path,
    max_w: i32,
    max_h: i32,
    thumbnail_only: bool,
) -> Option<ThumbnailRgba> {
    if !path.exists() {
        return None;
    }
    let wide = to_wide_null(&path.to_string_lossy());
    // SAFETY: Standard Windows Shell item factory call inside COM STA.
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()? };
    let size = SIZE {
        cx: max_w,
        cy: max_h,
    };
    let flags = if thumbnail_only {
        SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK
    } else {
        SIIGBF_BIGGERSIZEOK
    };
    let hbmp = unsafe { factory.GetImage(size, flags).ok()? };
    if hbmp.0.is_null() {
        return None;
    }

    let mut bm = BITMAP::default();
    let got_info = unsafe {
        GetObjectW(
            HGDIOBJ(hbmp.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as *mut _),
        )
    };
    if got_info == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(hbmp.0));
        }
        return None;
    }

    let w = bm.bmWidth as u32;
    let h = bm.bmHeight as u32;
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bm.bmWidth,
            biHeight: -bm.bmHeight, // Negative height = top-down DIB.
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bgra = vec![0u8; (w * h * 4) as usize];
    let hdc = unsafe { windows::Win32::Graphics::Gdi::GetDC(None) };
    let lines = unsafe {
        GetDIBits(
            hdc,
            hbmp,
            0,
            h,
            Some(bgra.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        )
    };
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
    }
    if lines == 0 {
        return None;
    }

    // Ensure opaque alpha (Shell video thumbnails sometimes leave alpha = 0).
    for chunk in bgra.as_chunks_mut::<4>().0 {
        chunk[3] = 255;
    }
    Some(ThumbnailRgba {
        width: w,
        height: h,
        bgra,
    })
}

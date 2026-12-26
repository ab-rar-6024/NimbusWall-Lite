//! Dynamic runtime probe for Intel oneVPL (`C:\Windows\System32\libvpl.dll`).
//!
//! Uses `LoadLibraryW` + `GetProcAddress` with zero compile-time SDK dependency and
//! **zero redistribution** of Intel runtime DLLs. Safely reports unavailable on non-Intel systems.

use std::ffi::c_void;

use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::FreeLibrary;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

use crate::to_wide_null;

#[derive(Debug, Clone)]
pub struct OneVplProbe {
    pub available: bool,
    pub hw_session_ok: bool,
    pub impl_code: i32,
    pub via_d3d11: bool,
    pub api_major: u16,
    pub api_minor: u16,
    pub detail: String,
}

type FnMfxLoad = unsafe extern "system" fn() -> *mut c_void;
type FnMfxUnload = unsafe extern "system" fn(*mut c_void);
type FnMfxCreateSession = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type FnMfxQueryImpl = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
type FnMfxQueryVersion = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
type FnMfxClose = unsafe extern "system" fn(*mut c_void) -> i32;

const MFX_IMPL_HARDWARE_MASK: i32 = 0x0200;
const MFX_IMPL_VIA_D3D11: i32 = 0x0400;

/// Dynamically loads `libvpl.dll` and attempts to create & query a real hardware session.
/// Frees the session, loader, and library handle deterministically before returning.
pub fn probe_intel_onevpl() -> OneVplProbe {
    let dll = to_wide_null("libvpl.dll");
    // SAFETY: Standard Win32 dynamic load of system oneVPL dispatcher (no redistribution).
    let Ok(module) = (unsafe { LoadLibraryW(PCWSTR(dll.as_ptr())) }) else {
        return OneVplProbe {
            available: false,
            hw_session_ok: false,
            impl_code: 0,
            via_d3d11: false,
            api_major: 0,
            api_minor: 0,
            detail: "libvpl.dll not present on this system".to_string(),
        };
    };

    let res = unsafe { probe_loaded_module(module) };
    // SAFETY: Releases module handle obtained from LoadLibraryW above.
    unsafe {
        let _ = FreeLibrary(module);
    }
    res
}

unsafe fn probe_loaded_module(module: windows::Win32::Foundation::HMODULE) -> OneVplProbe {
    let load_sym = |name: &[u8]| GetProcAddress(module, PCSTR(name.as_ptr()));
    let (Some(p_load), Some(p_unload), Some(p_create), Some(p_qimpl), Some(p_qver), Some(p_close)) = (
        load_sym(b"MFXLoad\0"),
        load_sym(b"MFXUnload\0"),
        load_sym(b"MFXCreateSession\0"),
        load_sym(b"MFXQueryIMPL\0"),
        load_sym(b"MFXQueryVersion\0"),
        load_sym(b"MFXClose\0"),
    ) else {
        return OneVplProbe {
            available: true,
            hw_session_ok: false,
            impl_code: 0,
            via_d3d11: false,
            api_major: 0,
            api_minor: 0,
            detail: "libvpl.dll loaded, missing required oneVPL 2.x exports".to_string(),
        };
    };

    let mfx_load: FnMfxLoad = std::mem::transmute(p_load);
    let mfx_unload: FnMfxUnload = std::mem::transmute(p_unload);
    let mfx_create: FnMfxCreateSession = std::mem::transmute(p_create);
    let mfx_qimpl: FnMfxQueryImpl = std::mem::transmute(p_qimpl);
    let mfx_qver: FnMfxQueryVersion = std::mem::transmute(p_qver);
    let mfx_close: FnMfxClose = std::mem::transmute(p_close);

    let loader = mfx_load();
    if loader.is_null() {
        return OneVplProbe {
            available: true,
            hw_session_ok: false,
            impl_code: 0,
            via_d3d11: false,
            api_major: 0,
            api_minor: 0,
            detail: "MFXLoad returned null".to_string(),
        };
    }

    let mut session: *mut c_void = std::ptr::null_mut();
    let st = mfx_create(loader, 0, &mut session);
    if st != 0 || session.is_null() {
        mfx_unload(loader);
        return OneVplProbe {
            available: true,
            hw_session_ok: false,
            impl_code: 0,
            via_d3d11: false,
            api_major: 0,
            api_minor: 0,
            detail: format!("MFXCreateSession failed with status {st}"),
        };
    }

    let mut impl_code: i32 = 0;
    let mut ver_raw: u32 = 0;
    let _ = mfx_qimpl(session, &mut impl_code);
    let _ = mfx_qver(session, &mut ver_raw);
    let _ = mfx_close(session);
    mfx_unload(loader);

    let hw = (impl_code & MFX_IMPL_HARDWARE_MASK) != 0;
    let via_d3d11 = (impl_code & MFX_IMPL_VIA_D3D11) != 0;
    // mfxVersion is packed as { mfxU16 Minor; mfxU16 Major; } on little-endian Windows.
    let minor = (ver_raw & 0xFFFF) as u16;
    let major = ((ver_raw >> 16) & 0xFFFF) as u16;

    OneVplProbe {
        available: true,
        hw_session_ok: hw,
        impl_code,
        via_d3d11,
        api_major: major,
        api_minor: minor,
        detail: format!(
            "oneVPL HW session OK (IMPL=0x{impl_code:X}, hw={hw}, d3d11={via_d3d11}, API={major}.{minor})"
        ),
    }
}

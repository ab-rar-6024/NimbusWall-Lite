//! Per-user Windows startup entry via HKCU\Software\Microsoft\Windows\CurrentVersion\Run.
//! Requires no administrator privileges.

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};

use crate::{to_wide_null, WinError, WinResult};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "NimbusWallLite";

/// Enables or disables launch at Windows sign-in for the current user.
pub fn set_launch_at_startup(enable: bool, start_minimized: bool) -> WinResult<()> {
    let subkey = to_wide_null(RUN_SUBKEY);
    let value_name = to_wide_null(VALUE_NAME);
    let mut hkey = HKEY::default();

    // SAFETY: Standard HKCU Run key access with valid NUL-terminated strings.
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        )
    };
    if status.is_err() {
        return Err(WinError::new(
            "RegOpenKeyExW(Run)",
            format!("Win32 error {}", status.0),
        ));
    }

    let result = if enable {
        let exe =
            std::env::current_exe().map_err(|e| WinError::new("current_exe", e.to_string()))?;
        let cmd = if start_minimized {
            format!("\"{}\" --minimized", exe.display())
        } else {
            format!("\"{}\"", exe.display())
        };
        let wide_cmd = to_wide_null(&cmd);
        let bytes = unsafe {
            std::slice::from_raw_parts(wide_cmd.as_ptr() as *const u8, wide_cmd.len() * 2)
        };
        // SAFETY: `bytes` points to valid NUL-terminated UTF-16 buffer for REG_SZ.
        let s =
            unsafe { RegSetValueExW(hkey, PCWSTR(value_name.as_ptr()), 0, REG_SZ, Some(bytes)) };
        if s.is_ok() {
            Ok(())
        } else {
            Err(WinError::new(
                "RegSetValueExW",
                format!("Win32 error {}", s.0),
            ))
        }
    } else {
        // SAFETY: Deleting our own Run value if present.
        let s = unsafe { RegDeleteValueW(hkey, PCWSTR(value_name.as_ptr())) };
        if s.is_ok() || s == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(WinError::new(
                "RegDeleteValueW",
                format!("Win32 error {}", s.0),
            ))
        }
    };

    // SAFETY: Closing opened registry key.
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    result
}

/// Checks whether the HKCU Run entry is currently registered.
pub fn is_launch_at_startup_enabled() -> bool {
    let subkey = to_wide_null(RUN_SUBKEY);
    let value_name = to_wide_null(VALUE_NAME);
    let mut hkey = HKEY::default();
    // SAFETY: Read-only check against current user's Run key.
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
    }
    .is_err()
    {
        return false;
    }
    let exists = unsafe {
        RegQueryValueExW(hkey, PCWSTR(value_name.as_ptr()), None, None, None, None).is_ok()
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    exists
}

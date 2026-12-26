//! Single-instance lock via named Win32 mutex and wake-up window message.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, WPARAM,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, RegisterWindowMessageW, HWND_BROADCAST,
};

use crate::{to_wide_null, WinError, WinResult};

const MUTEX_NAME: &str = "Local\\NimbusWallLite.SingleInstance";
const WAKE_MSG_NAME: &str = "NimbusWallLite.ActivateExisting";
const CONTROLLER_CLASS: &str = "NimbusWallLite.ControllerWindow";

pub struct SingleInstanceGuard {
    handle: HANDLE,
    pub wake_message: u32,
}

impl SingleInstanceGuard {
    /// Acquires the single-instance mutex. Returns `Ok(None)` if another instance is already running.
    /// When `notify_existing` is true, directs the running instance to open/restore its settings window.
    pub fn try_acquire_with_notify(notify_existing: bool) -> WinResult<Option<Self>> {
        let wide_msg = to_wide_null(WAKE_MSG_NAME);
        // SAFETY: NUL-terminated UTF-16 string lives for the duration of the call.
        let wake_message = unsafe { RegisterWindowMessageW(PCWSTR(wide_msg.as_ptr())) };

        let wide_name = to_wide_null(MUTEX_NAME);
        // SAFETY: Valid NUL-terminated mutex name, no security attributes needed (per-user Local\).
        let handle = unsafe { CreateMutexW(None, true, PCWSTR(wide_name.as_ptr())) }
            .map_err(|e| WinError::new("CreateMutexW", e.to_string()))?;

        // SAFETY: Reading GetLastError immediately after CreateMutexW.
        let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already_exists {
            // SAFETY: Close the duplicate handle we just opened.
            unsafe {
                let _ = CloseHandle(handle);
            }
            if notify_existing && wake_message != 0 {
                let cls = to_wide_null(CONTROLLER_CLASS);
                // SAFETY: Prefer direct message to our controller window; fall back to broadcast.
                let target = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), None) }.unwrap_or_default();
                unsafe {
                    if !target.0.is_null() {
                        let _ = PostMessageW(target, wake_message, WPARAM(0), LPARAM(0));
                    } else {
                        let _ = PostMessageW(HWND_BROADCAST, wake_message, WPARAM(0), LPARAM(0));
                    }
                }
            }
            return Ok(None);
        }

        Ok(Some(Self {
            handle,
            wake_message,
        }))
    }

    pub fn try_acquire() -> WinResult<Option<Self>> {
        Self::try_acquire_with_notify(true)
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            // SAFETY: Mutex handle is owned exclusively by this guard.
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

/// Helper to check whether a window message matches a registered message id.
pub fn is_registered_msg(msg: u32, registered: u32) -> bool {
    registered != 0 && msg == registered
}

/// Helper to suppress unused import if needed.
#[allow(dead_code)]
pub fn post_show(hwnd: HWND, wake_message: u32) {
    if wake_message != 0 {
        unsafe {
            let _ = PostMessageW(hwnd, wake_message, WPARAM(0), LPARAM(0));
        }
    }
}

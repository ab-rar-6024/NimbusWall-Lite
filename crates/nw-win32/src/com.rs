//! RAII guards for COM apartment and Windows Media Foundation initialization.

use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup, MFSTARTUP_FULL, MF_VERSION};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

use crate::{from_windows_err, WinResult};

/// Holds COM STA initialization for the lifetime of the main UI/shell thread.
pub struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    /// Initializes COM as Single-Threaded Apartment (required for Shell/Tray/Dialogs).
    pub fn init_sta() -> WinResult<Self> {
        // SAFETY: Called once on thread startup; paired with CoUninitialize on drop
        // only when this call returned S_OK or S_FALSE.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_ok() {
            Ok(Self {
                should_uninit: true,
            })
        } else {
            // RPC_E_CHANGED_MODE means COM is already initialized on this thread;
            // do not call CoUninitialize on drop in that case.
            const RPC_E_CHANGED_MODE: i32 = -2147417850; // 0x80010106
            if hr.0 == RPC_E_CHANGED_MODE {
                Ok(Self {
                    should_uninit: false,
                })
            } else {
                Err(from_windows_err(
                    "CoInitializeEx",
                    windows::core::Error::from(hr),
                ))
            }
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Matches a successful CoInitializeEx on this thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Holds Windows Media Foundation platform initialization.
pub struct MediaFoundationGuard;

impl MediaFoundationGuard {
    pub fn startup() -> WinResult<Self> {
        // SAFETY: Initializes the global Media Foundation platform; balanced by MFShutdown on drop.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }
            .map_err(|e| from_windows_err("MFStartup", e))?;
        Ok(Self)
    }
}

impl Drop for MediaFoundationGuard {
    fn drop(&mut self) {
        // SAFETY: Balanced with successful MFStartup.
        let _ = unsafe { MFShutdown() };
    }
}

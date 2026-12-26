//! Native Windows integration layer for NimbusWall Lite.
//!
//! All `unsafe` Win32/COM calls are isolated in this crate with explicit safety notes.

#[cfg(windows)]
pub mod codec;
#[cfg(windows)]
pub mod com;
#[cfg(windows)]
pub mod desktop;
#[cfg(windows)]
pub mod gpu;
#[cfg(windows)]
pub mod metrics;
#[cfg(windows)]
pub mod onevpl;
#[cfg(windows)]
pub mod player;
#[cfg(windows)]
pub mod power_win;
#[cfg(windows)]
pub mod probe;
#[cfg(windows)]
pub mod single_instance;
#[cfg(windows)]
pub mod sourcereader;
#[cfg(windows)]
pub mod startup;
#[cfg(windows)]
pub mod thumb;

use std::fmt;

#[derive(Debug)]
pub struct WinError {
    pub context: &'static str,
    pub detail: String,
}

impl WinError {
    pub fn new(context: &'static str, detail: impl Into<String>) -> Self {
        Self {
            context,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for WinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.context, self.detail)
    }
}

impl std::error::Error for WinError {}

pub type WinResult<T> = Result<T, WinError>;

#[cfg(windows)]
pub(crate) fn from_windows_err(context: &'static str, err: windows::core::Error) -> WinError {
    WinError::new(
        context,
        format!("0x{:08X}: {}", err.code().0 as u32, err.message()),
    )
}

/// Converts a Rust `&str` to a NUL-terminated UTF-16 vector for Win32 APIs.
pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

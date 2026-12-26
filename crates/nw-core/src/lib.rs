//! OS-agnostic core logic for NimbusWall Lite.
//!
//! Includes configuration, cloud catalogue manifest parsing/validation,
//! LRU disk cache management, local library metadata, playback & power
//! state machines, bounded rotating logging, and safe filesystem paths.

pub mod budget;
pub mod cache;
pub mod config;
pub mod library;
pub mod logging;
pub mod manifest;
pub mod motion_pack;
pub mod paths;
pub mod playback;
pub mod power;

use std::fmt;

/// Unified error type for core domain operations.
#[derive(Debug)]
pub enum CoreError {
    Io {
        context: String,
        source: std::io::Error,
    },
    Json {
        context: String,
        source: serde_json::Error,
    },
    Validation(String),
    ChecksumMismatch {
        expected: String,
        actual: String,
    },
    SizeLimitExceeded {
        actual: u64,
        limit: u64,
    },
    NotFound(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { context, source } => write!(f, "{context}: {source}"),
            Self::Json { context, source } => write!(f, "{context}: {source}"),
            Self::Validation(msg) => write!(f, "validation error: {msg}"),
            Self::ChecksumMismatch { expected, actual } => {
                write!(f, "SHA-256 mismatch: expected {expected}, got {actual}")
            }
            Self::SizeLimitExceeded { actual, limit } => {
                write!(f, "file size {actual} bytes exceeds limit {limit} bytes")
            }
            Self::NotFound(msg) => write!(f, "not found: {msg}"),
        }
    }
}

impl std::error::Error for CoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Json { source, .. } => Some(source),
            _ => None,
        }
    }
}

pub type CoreResult<T> = Result<T, CoreError>;

/// Returns current Unix timestamp in seconds (0 if clock precedes epoch).
pub fn unix_now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

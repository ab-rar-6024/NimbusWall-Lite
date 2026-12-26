//! Bounded rotating file logger with zero heavy dependencies.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const DEFAULT_MAX_LOG_BYTES: u64 = 2 * 1024 * 1024; // 2 MB
const MAX_BACKUPS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Error = 1,
    Warn = 2,
    Info = 3,
    Debug = 4,
}

impl LogLevel {
    fn as_str(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
        }
    }
}

struct LoggerInner {
    path: PathBuf,
    max_bytes: u64,
    level: LogLevel,
}

static LOGGER: OnceLock<Mutex<LoggerInner>> = OnceLock::new();

/// Initializes the global bounded file logger. Safe to call once at startup.
pub fn init(path: impl Into<PathBuf>, level: LogLevel) {
    let path = path.into();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = LOGGER.set(Mutex::new(LoggerInner {
        path,
        max_bytes: DEFAULT_MAX_LOG_BYTES,
        level,
    }));
}

pub fn log(level: LogLevel, target: &str, message: &str) {
    let Some(mutex) = LOGGER.get() else {
        return;
    };
    let Ok(inner) = mutex.lock() else {
        return;
    };
    if level > inner.level {
        return;
    }
    let _ = write_rotated(&inner.path, inner.max_bytes, level, target, message);
}

fn write_rotated(
    path: &Path,
    max_bytes: u64,
    level: LogLevel,
    target: &str,
    message: &str,
) -> std::io::Result<()> {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() >= max_bytes {
            rotate(path);
        }
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let ts = crate::unix_now_secs();
    writeln!(file, "[{ts}] [{}] [{target}] {message}", level.as_str())?;
    Ok(())
}

fn rotate(path: &Path) {
    let base = path.to_string_lossy();
    let oldest = format!("{base}.{MAX_BACKUPS}");
    let _ = fs::remove_file(&oldest);
    for i in (1..MAX_BACKUPS).rev() {
        let from = format!("{base}.{i}");
        let to = format!("{base}.{}", i + 1);
        let _ = fs::rename(from, to);
    }
    let _ = fs::rename(path, format!("{base}.1"));
}

#[macro_export]
macro_rules! log_error {
    ($target:expr, $($arg:tt)*) => {
        $crate::logging::log($crate::logging::LogLevel::Error, $target, &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_warn {
    ($target:expr, $($arg:tt)*) => {
        $crate::logging::log($crate::logging::LogLevel::Warn, $target, &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_info {
    ($target:expr, $($arg:tt)*) => {
        $crate::logging::log($crate::logging::LogLevel::Info, $target, &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_debug {
    ($target:expr, $($arg:tt)*) => {
        $crate::logging::log($crate::logging::LogLevel::Debug, $target, &format!($($arg)*))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_bounds_log_files() {
        let dir = std::env::temp_dir().join(format!("nw_log_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.log");

        for i in 0..10 {
            write_rotated(
                &path,
                120,
                LogLevel::Info,
                "test",
                &format!("entry number {i} padding padding"),
            )
            .unwrap();
        }

        assert!(path.exists());
        assert!(dir.join("test.log.1").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}

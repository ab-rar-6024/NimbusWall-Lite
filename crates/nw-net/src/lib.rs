//! Lightweight native HTTPS client and cancellable streaming download manager.
//!
//! Uses Windows WinHTTP directly on Windows:
//! - Strict OS TLS certificate validation enabled by default (never disabled).
//! - Respects system proxy settings without bundling OpenSSL/rustls/ring.
//! - Zero background polling threads; workers run only during user-requested actions.

pub mod client;
pub mod downloader;

use std::fmt;

#[derive(Debug)]
pub enum NetError {
    InvalidUrl(String),
    HttpStatus(u32),
    Cancelled,
    SizeLimitExceeded { actual: u64, limit: u64 },
    Transport(String),
    Core(nw_core::CoreError),
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl(msg) => write!(f, "invalid URL: {msg}"),
            Self::HttpStatus(code) => write!(f, "HTTP status {code}"),
            Self::Cancelled => write!(f, "download cancelled"),
            Self::SizeLimitExceeded { actual, limit } => {
                write!(
                    f,
                    "remote payload {actual} bytes exceeds limit {limit} bytes"
                )
            }
            Self::Transport(msg) => write!(f, "network error: {msg}"),
            Self::Core(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for NetError {}

impl From<nw_core::CoreError> for NetError {
    fn from(value: nw_core::CoreError) -> Self {
        Self::Core(value)
    }
}

pub type NetResult<T> = Result<T, NetError>;

/// Parsed components of a validated HTTP(S) URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub https: bool,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

/// Parses an already-validated HTTP/HTTPS URL into WinHTTP connection parts.
pub fn parse_url_parts(url: &str, allow_http: bool) -> NetResult<ParsedUrl> {
    let validated = nw_core::manifest::validate_remote_url(url, allow_http)
        .map_err(|e| NetError::InvalidUrl(e.to_string()))?;
    let (https, rest) = if let Some(r) = validated.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = validated.strip_prefix("HTTPS://") {
        (true, r)
    } else if allow_http {
        if let Some(r) = validated.strip_prefix("http://") {
            (false, r)
        } else if let Some(r) = validated.strip_prefix("HTTP://") {
            (false, r)
        } else {
            return Err(NetError::InvalidUrl("unsupported scheme".to_string()));
        }
    } else {
        return Err(NetError::InvalidUrl("HTTPS required".to_string()));
    };

    let (authority, path_and_query) = match rest.find(['/', '?']) {
        Some(idx) => {
            let auth = &rest[..idx];
            let tail = &rest[idx..];
            let pq = if tail.starts_with('?') {
                format!("/{tail}")
            } else {
                tail.split('#').next().unwrap_or(tail).to_string()
            };
            (auth, pq)
        }
        None => (rest.split('#').next().unwrap_or(rest), "/".to_string()),
    };

    let (host, port) = if let Some(colon) = authority.rfind(':') {
        let h = &authority[..colon];
        let p_str = &authority[colon + 1..];
        if let Ok(p) = p_str.parse::<u16>() {
            (h.to_string(), p)
        } else {
            return Err(NetError::InvalidUrl(format!(
                "invalid port in '{authority}'"
            )));
        }
    } else {
        (authority.to_string(), if https { 443 } else { 80 })
    };

    if host.is_empty() {
        return Err(NetError::InvalidUrl("empty host".to_string()));
    }

    Ok(ParsedUrl {
        https,
        host,
        port,
        path_and_query,
    })
}

/// Returns the total network bytes downloaded during the current session (atomic counter).
static SESSION_BYTES_RX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn add_session_rx_bytes(n: u64) {
    SESSION_BYTES_RX.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
}

pub fn session_rx_bytes() -> u64 {
    SESSION_BYTES_RX.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_parts_parse_https_and_port() {
        let u = parse_url_parts(
            "https://abc.supabase.co/storage/v1/object/public/w/cat.json?v=1#top",
            false,
        )
        .unwrap();
        assert!(u.https);
        assert_eq!(u.host, "abc.supabase.co");
        assert_eq!(u.port, 443);
        assert_eq!(u.path_and_query, "/storage/v1/object/public/w/cat.json?v=1");

        let local = parse_url_parts("http://127.0.0.1:8080/test.mp4", true).unwrap();
        assert!(!local.https);
        assert_eq!(local.port, 8080);
        assert!(parse_url_parts("http://127.0.0.1:8080/test.mp4", false).is_err());
    }
}

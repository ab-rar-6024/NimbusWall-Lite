//! Streaming HTTP(S) downloader using Windows WinHTTP.
//!
//! Features:
//! - Strict TLS certificate verification (never disabled)
//! - 64 KB streaming chunks (never loads whole video into RAM)
//! - Progress callbacks
//! - Cooperative cancellation via `AtomicBool`
//! - Resumable partial downloads via HTTP `Range: bytes=<offset>-`
//! - Hard byte-size limits and limited retries

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use crate::{add_session_rx_bytes, parse_url_parts, NetError, NetResult};

const READ_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub allow_http: bool,
    pub max_bytes: u64,
    pub timeout_ms: i32,
    pub retries: u32,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            allow_http: false,
            max_bytes: 50 * 1024 * 1024,
            timeout_ms: 20_000,
            retries: 2,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DownloadProgress {
    pub bytes_received: u64,
    pub total_bytes: Option<u64>,
}

/// Downloads a small resource (such as JSON manifest) into memory with a strict byte cap.
pub fn download_to_vec(
    url: &str,
    opts: &DownloadOptions,
    cancel: &AtomicBool,
) -> NetResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut last_err = None;
    for attempt in 0..=opts.retries {
        if cancel.load(Ordering::Relaxed) {
            return Err(NetError::Cancelled);
        }
        out.clear();
        match stream_get(url, 0, opts, cancel, &mut |chunk, _total| {
            if (out.len() as u64).saturating_add(chunk.len() as u64) > opts.max_bytes {
                return Err(NetError::SizeLimitExceeded {
                    actual: out.len() as u64 + chunk.len() as u64,
                    limit: opts.max_bytes,
                });
            }
            out.extend_from_slice(chunk);
            Ok(())
        }) {
            Ok(_) => return Ok(out),
            Err(NetError::Cancelled) => return Err(NetError::Cancelled),
            Err(NetError::HttpStatus(code))
                if (400..500).contains(&code) && code != 408 && code != 429 =>
            {
                return Err(NetError::HttpStatus(code));
            }
            Err(NetError::SizeLimitExceeded { actual, limit }) => {
                return Err(NetError::SizeLimitExceeded { actual, limit });
            }
            Err(e) => {
                last_err = Some(e);
                if attempt < opts.retries {
                    thread::sleep(Duration::from_millis(400u64 << attempt.min(3)));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| NetError::Transport("download failed".to_string())))
}

/// Streams a remote file to `part_path` with Range resume support, size enforcement,
/// cancellation, and progress reporting. Caller verifies SHA-256 and promotes atomically.
pub fn download_to_file_resumable<F>(
    url: &str,
    part_path: &Path,
    opts: &DownloadOptions,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> NetResult<u64>
where
    F: FnMut(DownloadProgress),
{
    if let Some(parent) = part_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| NetError::Transport(format!("create tmp dir: {e}")))?;
    }

    let mut last_err = None;
    for attempt in 0..=opts.retries {
        if cancel.load(Ordering::Relaxed) {
            return Err(NetError::Cancelled);
        }

        let existing_len = fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);
        if existing_len > opts.max_bytes {
            let _ = fs::remove_file(part_path);
        }
        let resume_from = fs::metadata(part_path).map(|m| m.len()).unwrap_or(0);

        match attempt_resumable_download(
            url,
            part_path,
            resume_from,
            opts,
            cancel,
            &mut on_progress,
        ) {
            Ok(total) => return Ok(total),
            Err(NetError::Cancelled) => return Err(NetError::Cancelled),
            Err(NetError::HttpStatus(code))
                if (400..500).contains(&code) && code != 408 && code != 429 =>
            {
                return Err(NetError::HttpStatus(code));
            }
            Err(NetError::SizeLimitExceeded { actual, limit }) => {
                let _ = fs::remove_file(part_path);
                return Err(NetError::SizeLimitExceeded { actual, limit });
            }
            Err(e) => {
                last_err = Some(e);
                if attempt < opts.retries {
                    thread::sleep(Duration::from_millis(500u64 << attempt.min(3)));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| NetError::Transport("download failed".to_string())))
}

fn attempt_resumable_download<F>(
    url: &str,
    part_path: &Path,
    resume_from: u64,
    opts: &DownloadOptions,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> NetResult<u64>
where
    F: FnMut(DownloadProgress),
{
    let mut state: Option<(std::fs::File, u64)> = None;

    let res = stream_get_with_status(
        url,
        resume_from,
        opts,
        cancel,
        |status, content_len| {
            // If server ignored Range and sent 200 instead of 206, truncate and restart from 0.
            let append = status == 206 && resume_from > 0;
            let start = if append { resume_from } else { 0 };
            let total = content_len.map(|cl| cl + start);
            if let Some(t) = total {
                if t > opts.max_bytes {
                    return Err(NetError::SizeLimitExceeded {
                        actual: t,
                        limit: opts.max_bytes,
                    });
                }
            }
            let file = OpenOptions::new()
                .create(true)
                .write(true)
                .append(append)
                .truncate(!append)
                .open(part_path)
                .map_err(|e| NetError::Transport(format!("open part file: {e}")))?;
            Ok((total, (file, start)))
        },
        &mut |chunk, total, (file, written): &mut (std::fs::File, u64)| {
            *written = written.saturating_add(chunk.len() as u64);
            if *written > opts.max_bytes {
                return Err(NetError::SizeLimitExceeded {
                    actual: *written,
                    limit: opts.max_bytes,
                });
            }
            file.write_all(chunk)
                .map_err(|e| NetError::Transport(format!("write part file: {e}")))?;
            on_progress(DownloadProgress {
                bytes_received: *written,
                total_bytes: total,
            });
            Ok(())
        },
        &mut state,
    );

    let written = if let Some((mut f, w)) = state {
        let _ = f.flush();
        w
    } else {
        0
    };
    res?;
    Ok(written)
}

fn stream_get<F>(
    url: &str,
    range_start: u64,
    opts: &DownloadOptions,
    cancel: &AtomicBool,
    on_chunk: &mut F,
) -> NetResult<()>
where
    F: FnMut(&[u8], Option<u64>) -> NetResult<()>,
{
    let mut state: Option<()> = None;
    stream_get_with_status(
        url,
        range_start,
        opts,
        cancel,
        |_status, len| Ok((len, ())),
        &mut |chunk, total, _| on_chunk(chunk, total),
        &mut state,
    )
}

#[cfg(windows)]
fn stream_get_with_status<H, F, S>(
    url: &str,
    range_start: u64,
    opts: &DownloadOptions,
    cancel: &AtomicBool,
    mut on_headers: H,
    on_chunk: &mut F,
    state: &mut Option<S>,
) -> NetResult<()>
where
    H: FnMut(u32, Option<u64>) -> NetResult<(Option<u64>, S)>,
    F: FnMut(&[u8], Option<u64>, &mut S) -> NetResult<()>,
{
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
        WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
        WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_REDIRECT_POLICY,
        WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP, WINHTTP_QUERY_CONTENT_LENGTH,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct HandleGuard(*mut std::ffi::c_void);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let parsed = parse_url_parts(url, opts.allow_http)?;
    let ua = wide("NimbusWallLite/0.1");
    let host_w = wide(&parsed.host);
    let method_w = wide("GET");
    let path_w = wide(&parsed.path_and_query);

    // SAFETY: WinHTTP handles are owned by RAII HandleGuard wrappers dropped in reverse order.
    // TLS certificate validation is strictly enforced (no SECURITY_FLAG_IGNORE_* flags set).
    let session = HandleGuard(unsafe {
        WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            None,
            None,
            0,
        )
    });
    if session.0.is_null() {
        return Err(NetError::Transport("WinHttpOpen failed".to_string()));
    }

    unsafe {
        let _ = WinHttpSetTimeouts(
            session.0,
            opts.timeout_ms,
            opts.timeout_ms,
            opts.timeout_ms,
            opts.timeout_ms,
        );
    }

    let conn =
        HandleGuard(unsafe { WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), parsed.port, 0) });
    if conn.0.is_null() {
        return Err(NetError::Transport("WinHttpConnect failed".to_string()));
    }

    let flags = if parsed.https {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    let req = HandleGuard(unsafe {
        WinHttpOpenRequest(
            conn.0,
            PCWSTR(method_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            None,
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    });
    if req.0.is_null() {
        return Err(NetError::Transport("WinHttpOpenRequest failed".to_string()));
    }

    // Security: block HTTPS -> HTTP downgrade redirects.
    let redir_policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
    let redir_bytes = redir_policy.to_ne_bytes();
    unsafe {
        let _ = WinHttpSetOption(
            Some(req.0 as *const std::ffi::c_void),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redir_bytes),
        );
    }

    let range_hdr = if range_start > 0 {
        Some(wide(&format!("Range: bytes={range_start}-\r\n")))
    } else {
        None
    };

    let sent = if let Some(ref rh) = range_hdr {
        unsafe { WinHttpSendRequest(req.0, Some(&rh[..rh.len() - 1]), None, 0, 0, 0) }
    } else {
        unsafe { WinHttpSendRequest(req.0, None, None, 0, 0, 0) }
    };
    if sent.is_err() {
        return Err(NetError::Transport(
            "WinHttpSendRequest failed (check internet or TLS cert)".to_string(),
        ));
    }

    if unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) }.is_err() {
        return Err(NetError::Transport(
            "WinHttpReceiveResponse failed".to_string(),
        ));
    }

    // Query HTTP status code.
    let mut status_code: u32 = 0;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    let _ = unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut std::ffi::c_void),
            &mut status_len,
            std::ptr::null_mut(),
        )
    };
    if !(200..300).contains(&status_code) {
        return Err(NetError::HttpStatus(status_code));
    }

    // Query Content-Length (optional — servers may use chunked encoding).
    let mut cl_val: u32 = 0;
    let mut cl_len = std::mem::size_of::<u32>() as u32;
    let content_length = if unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut cl_val as *mut u32 as *mut std::ffi::c_void),
            &mut cl_len,
            std::ptr::null_mut(),
        )
    }
    .is_ok()
    {
        Some(cl_val as u64)
    } else {
        None
    };

    let (total_expected, init_state) = on_headers(status_code, content_length)?;
    *state = Some(init_state);

    let mut buf = vec![0u8; READ_CHUNK_BYTES];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(NetError::Cancelled);
        }
        let mut bytes_read = 0u32;
        if unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr() as *mut std::ffi::c_void,
                buf.len() as u32,
                &mut bytes_read,
            )
        }
        .is_err()
        {
            return Err(NetError::Transport("WinHttpReadData failed".to_string()));
        }
        if bytes_read == 0 {
            break;
        }
        add_session_rx_bytes(bytes_read as u64);
        if let Some(ref mut s) = state {
            on_chunk(&buf[..bytes_read as usize], total_expected, s)?;
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn stream_get_with_status<H, F, S>(
    _url: &str,
    _range_start: u64,
    _opts: &DownloadOptions,
    _cancel: &AtomicBool,
    _on_headers: H,
    _on_chunk: &mut F,
    _state: &mut Option<S>,
) -> NetResult<()>
where
    H: FnMut(u32, Option<u64>) -> NetResult<(Option<u64>, S)>,
    F: FnMut(&[u8], Option<u64>, &mut S) -> NetResult<()>,
{
    Err(NetError::Transport(
        "WinHTTP transport is only available on Windows".to_string(),
    ))
}

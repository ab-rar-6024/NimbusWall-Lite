//! End-to-end loopback integration tests for `nw-net` WinHTTP transport,
//! manifest caching, streaming download, SHA-256 verification, duplicate reuse,
//! and cooperative cancellation.

#[cfg(windows)]
mod winhttp_loopback {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicBool;
    use std::thread;

    use nw_core::cache::{bytes_to_hex, DiskCache, IngestMeta};
    use nw_core::paths::AppPaths;
    use nw_net::client::{fetch_manifest, load_cached_manifest};
    use nw_net::downloader::{download_to_file_resumable, DownloadOptions};
    use sha2::{Digest, Sha256};

    fn spawn_static_server(
        routes: Vec<(String, &'static str, Vec<u8>)>,
    ) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            for stream in listener.incoming().take(routes.len() + 2) {
                let Ok(mut sock) = stream else {
                    break;
                };
                let mut req_buf = [0u8; 2048];
                let n = sock.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                if let Some((_, ctype, body)) = routes.iter().find(|(p, _, _)| p == path) {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes());
                    let _ = sock.write_all(body);
                } else {
                    let _ = sock.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
                let _ = sock.flush();
            }
        });
        (port, handle)
    }

    #[test]
    fn manifest_download_sha256_cache_and_offline_roundtrip() {
        let payload = vec![0x42u8; 16 * 1024]; // 16 KB deterministic test payload
        let sha = bytes_to_hex(&Sha256::digest(&payload));

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let video_url = format!("http://127.0.0.1:{port}/video.mp4");
        let catalog_url = format!("http://127.0.0.1:{port}/catalog.json");
        let catalog_json = format!(
            r#"{{
                "schema_version": 1,
                "updated_at": "2026-12-25",
                "wallpapers": [{{
                    "id": "loopback-test",
                    "title": "Loopback Aurora",
                    "video_url": "{video_url}",
                    "width": 1920,
                    "height": 1080,
                    "fps": 24,
                    "codec": "h264",
                    "duration_secs": 6.0,
                    "file_size_bytes": {},
                    "sha256": "{sha}"
                }}]
            }}"#,
            payload.len()
        );
        let payload_clone = payload.clone();
        let cat_bytes = catalog_json.into_bytes();
        let server = thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let Ok(mut sock) = stream else { break };
                let mut req_buf = [0u8; 2048];
                let n = sock.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (ctype, body): (&str, &[u8]) = if path == "/catalog.json" {
                    ("application/json", &cat_bytes)
                } else {
                    ("video/mp4", &payload_clone)
                };
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(hdr.as_bytes());
                let _ = sock.write_all(body);
                let _ = sock.flush();
            }
        });

        let dir = std::env::temp_dir().join(format!("nw_loopback_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_root(&dir);
        paths.ensure_dirs().unwrap();
        let cancel = AtomicBool::new(false);

        // 1. HTTPS enforcement rejects HTTP when allow_http is false.
        assert!(fetch_manifest(&catalog_url, false, 50_000_000, None, &cancel).is_err());

        // 2. Fetch manifest with explicit allow_http=true and persist offline copy.
        let m = fetch_manifest(
            &catalog_url,
            true,
            50_000_000,
            Some(&paths.catalog_cache_file),
            &cancel,
        )
        .expect("fetch_manifest");
        assert_eq!(m.wallpapers.len(), 1);
        let wp = &m.wallpapers[0];

        // 3. Stream download with progress callback.
        let part_path = paths.tmp_dir.join("loopback.part");
        let mut progress_hits = 0usize;
        let opts = DownloadOptions {
            allow_http: true,
            max_bytes: 50_000_000,
            timeout_ms: 5_000,
            retries: 0,
        };
        let bytes = download_to_file_resumable(&wp.video_url, &part_path, &opts, &cancel, |_| {
            progress_hits += 1;
        })
        .expect("download_to_file_resumable");
        assert_eq!(bytes, payload.len() as u64);
        assert!(progress_hits >= 1);

        // 4. Verify SHA-256 + ingest into DiskCache.
        let mut cache = DiskCache::open(paths.clone()).unwrap();
        let entry = cache
            .ingest_verified_file(
                &part_path,
                IngestMeta {
                    wallpaper_id: wp.id.clone(),
                    title: wp.title.clone(),
                    expected_sha256: wp.sha256.clone(),
                    ext_hint: "mp4".into(),
                    width: wp.width,
                    height: wp.height,
                    fps: wp.fps,
                    codec: wp.codec.clone(),
                },
                50_000_000,
                500_000_000,
                None,
            )
            .expect("ingest");
        assert!(cache.resolve_path(&entry.cache_key).is_some());
        assert!(cache.find_by_sha256(&sha).is_some());

        // 5. Offline catalogue load succeeds with server shut down.
        drop(server);
        let offline = load_cached_manifest(&paths.catalog_cache_file, true, 50_000_000).unwrap();
        assert_eq!(offline.wallpapers[0].id, "loopback-test");

        // 6. Cooperative cancellation stops immediately before contacting server.
        let pre_cancel = AtomicBool::new(true);
        let err = download_to_file_resumable(&wp.video_url, &part_path, &opts, &pre_cancel, |_| {})
            .unwrap_err();
        assert!(matches!(err, nw_net::NetError::Cancelled));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn http_404_returns_status_error() {
        let (port, _srv) = spawn_static_server(vec![]);
        let url = format!("http://127.0.0.1:{port}/missing.json");
        let cancel = AtomicBool::new(false);
        let err = fetch_manifest(&url, true, 50_000_000, None, &cancel).unwrap_err();
        assert!(matches!(err, nw_net::NetError::HttpStatus(404)));
    }

    #[test]
    #[ignore = "requires live internet access and NIMBUSWALL_LIVE_CATALOG_URL"]
    fn live_supabase_https_e2e() {
        let url =
            std::env::var("NIMBUSWALL_LIVE_CATALOG_URL").expect("set NIMBUSWALL_LIVE_CATALOG_URL");
        let dir = std::env::temp_dir().join(format!("nw_supa_e2e_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_root(&dir);
        paths.ensure_dirs().unwrap();
        let cancel = AtomicBool::new(false);

        // 1. Strict HTTPS WinHTTP manifest fetch (allow_http = false!)
        let manifest = fetch_manifest(
            &url,
            false,
            50_000_000,
            Some(&paths.catalog_cache_file),
            &cancel,
        )
        .expect("live Supabase fetch_manifest");
        assert!(!manifest.wallpapers.is_empty());
        println!("LIVE_FETCH_OK count={}", manifest.wallpapers.len());

        // 2. Download every wallpaper once via WinHTTP strict TLS & verify SHA-256 + ingest.
        let mut cache = DiskCache::open(paths.clone()).unwrap();
        let opts = DownloadOptions {
            allow_http: false,
            max_bytes: 50_000_000,
            timeout_ms: 30_000,
            retries: 2,
        };
        for wp in &manifest.wallpapers {
            let part = paths.tmp_dir.join(format!("{}.part", wp.id));
            let mut progress_hits = 0usize;
            let dl_bytes = download_to_file_resumable(&wp.video_url, &part, &opts, &cancel, |_| {
                progress_hits += 1;
            })
            .expect("live Supabase download");
            assert_eq!(dl_bytes, wp.file_size_bytes);
            assert!(progress_hits >= 1);

            let entry = cache
                .ingest_verified_file(
                    &part,
                    IngestMeta {
                        wallpaper_id: wp.id.clone(),
                        title: wp.title.clone(),
                        expected_sha256: wp.sha256.clone(),
                        ext_hint: "mp4".into(),
                        width: wp.width,
                        height: wp.height,
                        fps: wp.fps,
                        codec: wp.codec.clone(),
                    },
                    50_000_000,
                    500_000_000,
                    None,
                )
                .expect("SHA-256 ingest");
            assert!(cache.resolve_path(&entry.cache_key).is_some());
            println!(
                "LIVE_WALLPAPER_OK id={} bytes={} progress_events={} key={}",
                wp.id, dl_bytes, progress_hits, entry.cache_key
            );
        }

        // 3. Confirm cache hit yields zero extra network traffic.
        let rx_before = nw_net::session_rx_bytes();
        for wp in &manifest.wallpapers {
            assert!(cache.find_by_sha256(&wp.sha256).is_some());
        }
        assert_eq!(nw_net::session_rx_bytes(), rx_before);
        println!("CACHE_REUSE_ZERO_RX_OK");

        // 4. Offline manifest load.
        let offline = load_cached_manifest(&paths.catalog_cache_file, false, 50_000_000)
            .expect("offline manifest reload");
        assert_eq!(offline.wallpapers.len(), manifest.wallpapers.len());
        println!("OFFLINE_MANIFEST_OK count={}", offline.wallpapers.len());

        let _ = std::fs::remove_dir_all(&dir);
    }
}

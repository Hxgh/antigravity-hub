#![cfg(test)]

use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::resolve::{
    clean_release_notes, is_allowed_update_url, parse_semver, parse_sha256_sums,
    validate_release_url, EndpointConfig,
};
use super::{
    check_with_options, cleanup_stale_cache_in_dir, start_download_with_sink, ErrorStage,
    ManagerState, PlatformKind, StateSink, UpdateState,
};

// Offline ED fixtures signed with a disposable test key; no signing key is retained.
pub(super) const FIXTURE_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IGZpeHR1cmUKUldSZ3lmdnY4WStmek9ueEtGUXJvaUNTcjZxNTBteWlKRUM0OXdZNXBMV2I2SW1MdkNvWUpOeXIK";
const WIN_SIG: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IGZpeHR1cmUKUlVSZ3lmdnY4WStmek52aWJibldlQVlEbVVSQ0tWME1QeGl0N3Vpa2pSZDVrUCtWZ0lvMTE4aXNERmtkOEVoWmkwb0kxY3MzaDhPSHZyNml0RWE4eXE2dXR3Yk1LOU5ta3dFPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxCWZpbGU6YW50aWdyYXZpdHktaHViXzAuMi4wX3g2NC1zZXR1cC5leGUJdmVyc2lvbjowLjIuMApZR2FSdFdtYlNnMDJKb2tXRjhiNU9qWFEyOHRiQmJqbmk5OERlT2hiRHdWbWJBeFNyVWNhU0tuWmkwMUg4UDMvbmhIbU5DUVhGQ1BvSnNuNE43NVdDZz09Cg==";
const API_SIG: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IGZpeHR1cmUKUlVSZ3lmdnY4WStmekhzd0phYlBkd09ZTFpYbkpTcDdoanNsb0piVnVLQnEvS1lxdlVSbHdVenlFK0k4cmlKeDYzb1N4T2dsdE80ekRDdHhNS21TcmFVc2huODRBbW9nRGc4PQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxCWZpbGU6YW50aWdyYXZpdHktaHViXzAuMi4wX21hY29zLWFybTY0LmFwcC50YXIuZ3oJdmVyc2lvbjowLjIuMApsT09mTjVQSUlZR1NNelp5NVhzdFh6ekdhRTl3aWQ5cWRlbGpRdjBmbkRKY3N2d282T0xqSCsyT3NQem5jSmRZZk1sRUlBNlR3QThVUnNIaDZ1VDNEdz09Cg==";
const HTML_SIG: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IGZpeHR1cmUKUlVSZ3lmdnY4WStmekhzd0phYlBkd09ZTFpYbkpTcDdoanNsb0piVnVLQnEvS1lxdlVSbHdVenlFK0k4cmlKeDYzb1N4T2dsdE80ekRDdHhNS21TcmFVc2huODRBbW9nRGc4PQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxCWZpbGU6YW50aWdyYXZpdHktaHViXzAuMy4wX21hY29zLWFybTY0LXVuc2lnbmVkLmFwcC50YXIuZ3oJdmVyc2lvbjowLjMuMApvWG00OFhuRUFqMHlWbXdwTTVuSmhXUlNVejlqSzlmVWNpTHp4NkxLb3pJQVBvdWRrK09EcDJoVUs3c25lMSt4a1paSjVod0Rkd1ZjdzAxWHp0bFhEdz09Cg==";
const RANGE_SIG: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IGZpeHR1cmUKUlVSZ3lmdnY4WStmekd1ZmpVTnUxdmRadkxwVjNLLy9kR1VUMG1VajJCazJEZFpJWnQ1OWZlNmpUKy82S0huQjR6RkJGWXJGckNPRzhFdDdPdXRTY2M0UTRLOEgySHBsaUEwPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxCWZpbGU6YW50aWdyYXZpdHktaHViXzAuNC4wX21hY29zLWFybTY0LXVuc2lnbmVkLmFwcC50YXIuZ3oJdmVyc2lvbjowLjQuMApFNHM0dENnQjVOdWhoQmRPVHVwUzQyd0U5YlBBRXh5elBTTWVBUTBoSFNjQUVFUUU4bDJhMUVqQ0RDUU1ZUTBKT3ZyZmx5Mk5jU0U5dk0vTFhHSHFBZz09Cg==";
const CORRUPT_SIG: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IGZpeHR1cmUKUlVSZ3lmdnY4WStmelBNeGtyUGwyOWdYL2QvRFhKVm9hVDBMcCtEOVlpSGZSRUJTR1hVeDFyV1FwVFdhZUdnVGFFZnlJS2JlUkI4cExjcWdXblM3Yi9zTC9CdHl0bXo4YkFrPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxCWZpbGU6YW50aWdyYXZpdHktaHViXzAuNS4wX21hY29zLWFybTY0LXVuc2lnbmVkLmFwcC50YXIuZ3oJdmVyc2lvbjowLjUuMApmeDMwMlE2VFMwL0RSSklKakxGT0RrZTNuOHNnUzQ3OU9SWlJ1L2NiUjJ1WXpZZDZGZmV2aFZPdzRMR1J1U25oOFFHTU5FSGJPaE9pZWZhanZUbmZDZz09Cg==";

#[test]
fn release_key_is_valid_and_distinct_from_fixtures() {
    let key =
        crate::kit::update_verify::decode_minisign_pubkey(include_str!("../../update.key.pub"))
            .unwrap();
    assert!(crate::kit::update_verify::verify_signature_metadata(
        Some(&key),
        Some(WIN_SIG),
        "0.2.0",
        "antigravity-hub_0.2.0_x64-setup.exe"
    )
    .is_err());
}

#[derive(Clone)]
struct MockResp {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    slow_delay_per_chunk: Option<Duration>,
    chunk_size: usize,
}

impl MockResp {
    fn json(status: u16, body: serde_json::Value) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: serde_json::to_vec(&body).unwrap(),
            slow_delay_per_chunk: None,
            chunk_size: 4096,
        }
    }

    fn text(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "text/plain; charset=utf-8".into())],
            body: body.into().into_bytes(),
            slow_delay_per_chunk: None,
            chunk_size: 4096,
        }
    }

    fn binary(status: u16, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "application/octet-stream".into())],
            body,
            slow_delay_per_chunk: None,
            chunk_size: 4096,
        }
    }
}

type HandlerFn = Arc<dyn Fn(&str, &HashMap<String, String>) -> MockResp + Send + Sync>;

async fn spawn_mock_server(handler: HandlerFn) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://127.0.0.1:{}", addr.port());

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let handler = handler.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let Ok(n) = socket.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&buf[..n]);
                let mut lines = raw.split("\r\n");
                let req_line = lines.next().unwrap_or("");
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let mut headers = HashMap::new();
                for line in lines {
                    if line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                let resp = handler(path, &headers);
                let reason = match resp.status {
                    200 => "OK",
                    206 => "Partial Content",
                    302 => "Found",
                    403 => "Forbidden",
                    404 => "Not Found",
                    416 => "Range Not Satisfiable",
                    _ => "Status",
                };
                let mut head = format!(
                    "HTTP/1.1 {} {}\r\nConnection: close\r\nContent-Length: {}\r\n",
                    resp.status,
                    reason,
                    resp.body.len()
                );
                for (k, v) in &resp.headers {
                    head.push_str(&format!("{k}: {v}\r\n"));
                }
                head.push_str("\r\n");
                if socket.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                if let Some(delay) = resp.slow_delay_per_chunk {
                    let cs = resp.chunk_size.max(1);
                    for chunk in resp.body.chunks(cs) {
                        if socket.write_all(chunk).await.is_err() {
                            return;
                        }
                        let _ = socket.flush().await;
                        tokio::time::sleep(delay).await;
                    }
                } else {
                    let _ = socket.write_all(&resp.body).await;
                }
            });
        }
    });

    (base, handle)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

fn sink_collector() -> (StateSink, Arc<Mutex<Vec<UpdateState>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let clone = log.clone();
    let sink: StateSink = Arc::new(move |st| {
        clone.lock().unwrap().push(st.clone());
    });
    (sink, log)
}

#[test]
fn validates_release_urls_and_allowed_hosts() {
    assert!(
        validate_release_url("https://github.com/Hxgh/antigravity-hub/releases/tag/v0.2.0").is_ok()
    );
    assert!(validate_release_url("http://github.com/Hxgh/antigravity-hub/releases").is_err());
    assert!(validate_release_url("https://example.com/Hxgh/antigravity-hub/releases").is_err());
    assert!(validate_release_url("https://github.com/other/repo/releases").is_err());

    assert!(is_allowed_update_url(
        "https://objects.githubusercontent.com/github-production-release-asset/foo",
        false
    ));
    assert!(!is_allowed_update_url("http://127.0.0.1:8080/a", false));
    assert!(is_allowed_update_url("http://127.0.0.1:8080/a", true));
}

#[tokio::test]
async fn resolves_windows_nsis_from_latest_manifest() {
    let payload = b"windows-installer".to_vec();
    let sha = sha256_hex(&payload);
    let payload_size = payload.len();
    let expected_sha = sha.clone();
    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let holder = base_holder.clone();
    let (base, server) = spawn_mock_server(Arc::new(move |path, _| {
        let base = holder.lock().unwrap().clone();
        match path {
            "/releases/latest/download/latest.json" => MockResp::json(
                200,
                serde_json::json!({
                    "version": "0.2.0",
                    "tag": "v0.2.0",
                    "platforms": {
                        "windows-x86_64": {
                            "url": format!("{base}/download/antigravity-hub_0.2.0_x64-setup.exe"),
                            "signature": WIN_SIG,
                            "sha256": expected_sha.clone(),
                            "size": payload_size
                        },
                        "windows-x86_64-msi": {
                            "url": format!("{base}/download/antigravity-hub_0.2.0_x64_en-US.msi"),
                            "sha256": expected_sha.clone(),
                            "size": payload_size
                        }
                    }
                }),
            ),
            _ => MockResp::text(404, "not found"),
        }
    }))
    .await;
    *base_holder.lock().unwrap() = base.clone();

    let mgr = ManagerState::default();
    let (sink, _) = sink_collector();
    let endpoints = EndpointConfig {
        release_base: base.clone(),
        api_base: format!("{base}/api"),
        allow_insecure_localhost: true,
    };
    let state = check_with_options(
        &mgr,
        &endpoints,
        None,
        false,
        "0.1.0",
        PlatformKind::WindowsX86_64,
        false,
        sink,
    )
    .await;
    match state {
        UpdateState::Available { asset_name, .. } => {
            assert_eq!(asset_name, "antigravity-hub_0.2.0_x64-setup.exe");
        }
        other => panic!("expected Windows NSIS update, got {other:?}"),
    }
    server.abort();
}

#[test]
fn cleans_notes_and_parses_sha256_sums() {
    let raw = "<!-- auto -->\n\n### Highlights\r\n- Fix A\n- Fix B\n\nCo-Authored-By: Test\n**Full Changelog**: https://github.com/Hxgh/antigravity-hub/compare/v0.1.0...v0.2.0\n\n";
    let cleaned = clean_release_notes(raw);
    assert_eq!(cleaned, "### Highlights\n- Fix A\n- Fix B");

    let valid_sha = "a".repeat(64);
    let sums_raw = format!(
        "{valid_sha}  antigravity-hub_0.2.0_macos-arm64.app.tar.gz\nINVALID_HASH  foo.dmg\n"
    );
    let parsed = parse_sha256_sums(&sums_raw);
    assert_eq!(parsed.len(), 1);
    assert_eq!(
        parsed.get("antigravity-hub_0.2.0_macos-arm64.app.tar.gz"),
        Some(&valid_sha)
    );
}

#[test]
fn cleanup_removes_stale_archives_parts_and_staging_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let stale_tar = dir
        .path()
        .join("antigravity-hub_0.1.0_macos-arm64.app.tar.gz");
    let stale_part = dir
        .path()
        .join("antigravity-hub_0.1.0_macos-arm64.app.tar.gz.part");
    let newer_tar = dir
        .path()
        .join("antigravity-hub_0.2.0_macos-arm64.app.tar.gz");
    let staging = dir.path().join("staging-123");
    std::fs::create_dir_all(&staging).unwrap();
    std::fs::File::create(&stale_tar)
        .unwrap()
        .write_all(b"old")
        .unwrap();
    std::fs::File::create(&stale_part)
        .unwrap()
        .write_all(b"oldpart")
        .unwrap();
    std::fs::File::create(&newer_tar)
        .unwrap()
        .write_all(b"new")
        .unwrap();

    cleanup_stale_cache_in_dir(dir.path(), &parse_semver("0.1.0").unwrap());
    assert!(!stale_tar.exists());
    assert!(!stale_part.exists());
    assert!(!staging.exists());
    assert!(newer_tar.exists());
}

#[tokio::test]
async fn signed_build_refuses_unsigned_only_manifest() {
    let payload = b"fake-tar-gz".to_vec();
    let sha = sha256_hex(&payload);
    let (base, server) = spawn_mock_server(Arc::new(move |path, _| {
        if path == "/releases/latest/download/latest.json" {
            return MockResp::json(
                200,
                serde_json::json!({
                    "version": "0.2.0",
                    "tag": "v0.2.0",
                    "platforms": {
                        "darwin-aarch64-unsigned": {
                            "url": "https://github.com/Hxgh/antigravity-hub/releases/download/v0.2.0/antigravity-hub_0.2.0_macos-arm64-unsigned.app.tar.gz",
                            "sha256": sha
                        }
                    }
                }),
            );
        }
        MockResp::text(404, "not found")
    }))
    .await;

    let mgr = ManagerState::default();
    let (sink, _log) = sink_collector();
    let endpoints = EndpointConfig {
        release_base: base.clone(),
        api_base: format!("{base}/api"),
        allow_insecure_localhost: true,
    };
    let res = check_with_options(
        &mgr,
        &endpoints,
        None,
        false,
        "0.1.0",
        PlatformKind::DarwinAarch64,
        true, // signed app MUST NOT pick unsigned fallback
        sink,
    )
    .await;

    assert!(matches!(
        res,
        UpdateState::Error {
            stage: ErrorStage::Check,
            ..
        }
    ));
    server.abort();
}

#[tokio::test]
async fn resolves_via_api_and_html_fallbacks_with_sha256sums() {
    let payload = b"archive-bytes-v020".to_vec();
    let sha = sha256_hex(&payload);

    // Case 1: latest.json 404 -> GitHub API + SHA256SUMS + merged notes
    let sha_api = sha.clone();
    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let bh = base_holder.clone();
    let (base, server1) = spawn_mock_server(Arc::new(move |path, _| {
        let b = bh.lock().unwrap().clone();
        match path {
            "/pkg.tar.gz.sig" => MockResp::text(200, API_SIG),
            "/api/releases?per_page=15" => MockResp::json(
                200,
                serde_json::json!([
                    {
                        "tag_name": "v0.2.0",
                        "draft": false,
                        "prerelease": false,
                        "body": "- Feature B",
                        "html_url": format!("{b}/releases/tag/v0.2.0"),
                        "assets": [
                            { "name": "SHA256SUMS.txt", "browser_download_url": format!("{b}/sums"), "size": 100 },
                            { "name": "antigravity-hub_0.2.0_macos-arm64.app.tar.gz", "browser_download_url": format!("{b}/pkg.tar.gz"), "size": 18 }
                        ]
                    },
                    {
                        "tag_name": "v0.1.5",
                        "draft": false,
                        "prerelease": false,
                        "body": "- Intermediate A",
                        "assets": []
                    }
                ]),
            ),
            "/sums" => MockResp::text(
                200,
                format!("{sha_api}  antigravity-hub_0.2.0_macos-arm64.app.tar.gz\n"),
            ),
            _ => MockResp::text(404, "not found"),
        }
    }))
    .await;
    *base_holder.lock().unwrap() = base.clone();

    let mgr = ManagerState::default();
    let (sink, _) = sink_collector();
    let endpoints = EndpointConfig {
        release_base: base.clone(),
        api_base: format!("{base}/api"),
        allow_insecure_localhost: true,
    };
    let st = check_with_options(
        &mgr,
        &endpoints,
        None,
        false,
        "0.1.0",
        PlatformKind::DarwinAarch64,
        true,
        sink,
    )
    .await;
    match st {
        UpdateState::Available { version, notes, .. } => {
            assert_eq!(version, "0.2.0");
            assert!(notes.contains("Feature B"));
            assert!(notes.contains("Intermediate A"));
        }
        other => panic!("expected Available via API fallback, got {other:?}"),
    }
    server1.abort();

    // Case 2: latest.json 404 + API 403 -> HTML redirect + expanded_assets + SHA256SUMS fallback
    let base_holder2: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let bh2 = base_holder2.clone();
    let (base2, server2) = spawn_mock_server(Arc::new(move |path, _| {
        let b = bh2.lock().unwrap().clone();
        match path {
            "/releases/latest" => MockResp {
                status: 302,
                headers: vec![("Location".into(), format!("{b}/releases/tag/v0.3.0"))],
                body: Vec::new(),
                slow_delay_per_chunk: None,
                chunk_size: 4096,
            },
            "/releases/tag/v0.3.0" => MockResp::text(200, "<html>v0.3.0</html>"),
            "/releases/expanded_assets/v0.3.0" => MockResp::text(
                200,
                "<a href=\"/Hxgh/antigravity-hub/releases/download/v0.3.0/antigravity-hub_0.3.0_macos-arm64-unsigned.app.tar.gz\">dl</a>",
            ),
            "/releases/download/v0.3.0/antigravity-hub_0.3.0_macos-arm64-unsigned.app.tar.gz.sig" => MockResp::text(200, HTML_SIG),
            "/releases/download/v0.3.0/SHA256SUMS.txt" => MockResp::text(
                200,
                format!("{sha}  antigravity-hub_0.3.0_macos-arm64-unsigned.app.tar.gz\n"),
            ),
            "/api/releases?per_page=15" => MockResp::text(403, "rate limited"),
            _ => MockResp::text(404, "not found"),
        }
    }))
    .await;
    *base_holder2.lock().unwrap() = base2.clone();

    let mgr2 = ManagerState::default();
    let (sink2, _) = sink_collector();
    let endpoints2 = EndpointConfig {
        release_base: base2.clone(),
        api_base: format!("{base2}/api"),
        allow_insecure_localhost: true,
    };
    let st2 = check_with_options(
        &mgr2,
        &endpoints2,
        None,
        false,
        "0.1.0",
        PlatformKind::DarwinAarch64,
        false,
        sink2,
    )
    .await;
    match st2 {
        UpdateState::Available {
            version,
            asset_name,
            ..
        } => {
            assert_eq!(version, "0.3.0");
            assert_eq!(
                asset_name,
                "antigravity-hub_0.3.0_macos-arm64-unsigned.app.tar.gz"
            );
        }
        other => panic!("expected Available via HTML fallback, got {other:?}"),
    }
    server2.abort();
}

#[tokio::test]
async fn range_pause_resume_and_sha256_verification() {
    let payload: Vec<u8> = (0..16384u32).map(|i| (i % 251) as u8).collect();
    let expected_sha = sha256_hex(&payload);
    let total_len = payload.len();
    let payload_arc = Arc::new(payload.clone());
    let range_hits = Arc::new(AtomicUsize::new(0));
    let range_hits_srv = range_hits.clone();

    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let bh = base_holder.clone();
    let (base, server) = spawn_mock_server(Arc::new(move |path, headers| {
        let b = bh.lock().unwrap().clone();
        match path {
            "/releases/latest/download/latest.json" => MockResp::json(
                200,
                serde_json::json!({
                    "version": "0.4.0",
                    "tag": "v0.4.0",
                    "notes": "Range test",
                    "url": format!("{b}/releases/tag/v0.4.0"),
                    "platforms": {
                        "darwin-aarch64-unsigned": {
                            "url": format!("{b}/download/antigravity-hub_0.4.0_macos-arm64-unsigned.app.tar.gz"),
                            "signature": RANGE_SIG,
                            "sha256": expected_sha,
                            "size": total_len
                        }
                    }
                }),
            ),
            "/download/antigravity-hub_0.4.0_macos-arm64-unsigned.app.tar.gz" => {
                if let Some(range_val) = headers.get("range") {
                    if let Some(start_str) = range_val
                        .strip_prefix("bytes=")
                        .and_then(|s| s.strip_suffix('-'))
                    {
                        if let Ok(start) = start_str.parse::<usize>() {
                            range_hits_srv.fetch_add(1, Ordering::SeqCst);
                            if start < payload_arc.len() {
                                return MockResp {
                                    status: 206,
                                    headers: vec![
                                        (
                                            "Content-Range".into(),
                                            format!("bytes {start}-{}/{total_len}", total_len - 1),
                                        ),
                                        ("ETag".into(), "\"v040-etag\"".into()),
                                    ],
                                    body: payload_arc[start..].to_vec(),
                                    slow_delay_per_chunk: None,
                                    chunk_size: 4096,
                                };
                            }
                        }
                    }
                }
                MockResp {
                    status: 200,
                    headers: vec![("ETag".into(), "\"v040-etag\"".into())],
                    body: payload_arc.as_ref().clone(),
                    slow_delay_per_chunk: Some(Duration::from_millis(60)),
                    chunk_size: 2048,
                }
            }
            _ => MockResp::text(404, "missing"),
        }
    }))
    .await;
    *base_holder.lock().unwrap() = base.clone();

    let cache_dir = tempfile::tempdir().unwrap();
    let mgr = ManagerState::default();
    let (sink, _log) = sink_collector();
    let endpoints = EndpointConfig {
        release_base: base.clone(),
        api_base: format!("{base}/api"),
        allow_insecure_localhost: true,
    };

    let avail = check_with_options(
        &mgr,
        &endpoints,
        Some(cache_dir.path()),
        false,
        "0.1.0",
        PlatformKind::DarwinAarch64,
        false,
        sink.clone(),
    )
    .await;
    assert!(matches!(avail, UpdateState::Available { .. }));

    start_download_with_sink(
        &mgr,
        endpoints.clone(),
        cache_dir.path().to_path_buf(),
        sink.clone(),
    )
    .await
    .unwrap();

    // Wait until progress reports non-zero bytes written before pausing.
    let mut saw_bytes = false;
    for _ in 0..80 {
        if let UpdateState::Downloading {
            downloaded,
            speed_bps,
            ..
        } = mgr.snapshot().await
        {
            if downloaded > 0 {
                assert!(speed_bps > 0);
                saw_bytes = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(saw_bytes, "expected non-zero downloaded before pause");
    let _ = mgr.pause_download().await;

    let mut paused_ok = false;
    for _ in 0..40 {
        if matches!(mgr.snapshot().await, UpdateState::Paused { .. }) {
            paused_ok = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(paused_ok, "expected Paused state after pause_download");

    // Resume via start_download_with_sink and verify HTTP 206 Range + Ready
    start_download_with_sink(&mgr, endpoints, cache_dir.path().to_path_buf(), sink)
        .await
        .unwrap();

    let mut ready_ok = false;
    for _ in 0..60 {
        if matches!(mgr.snapshot().await, UpdateState::Ready { total, .. } if total == total_len as u64)
        {
            ready_ok = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(ready_ok, "expected Ready state after resumed download");
    assert!(
        range_hits.load(Ordering::SeqCst) >= 1,
        "expected HTTP Range resume request"
    );

    let final_file = cache_dir
        .path()
        .join("antigravity-hub_0.4.0_macos-arm64-unsigned.app.tar.gz");
    assert_eq!(std::fs::read(&final_file).unwrap(), payload);

    let candidate = mgr.inner.lock().await.candidate.clone().unwrap();
    let verify = super::verify_artifact;
    assert_eq!(
        verify(&final_file, &candidate).await.unwrap(),
        total_len as u64
    );
    for bad in ["", "!", API_SIG] {
        let mut c = candidate.clone();
        c.signature = bad.into();
        assert!(super::resolve::validate_candidate(c.clone()).is_err());
        assert!(verify(&final_file, &c).await.is_err());
    }
    let mut wrong = candidate.clone();
    wrong.version = "0.4.1".into();
    assert!(super::resolve::validate_candidate(wrong.clone()).is_err());
    assert!(verify(&final_file, &wrong).await.is_err());
    wrong = candidate.clone();
    wrong.asset_name = "antigravity-hub_other.app.tar.gz".into();
    assert!(super::resolve::validate_candidate(wrong.clone()).is_err());
    assert!(verify(&final_file, &wrong).await.is_err());
    wrong = candidate.clone();
    wrong.total += 1;
    assert!(verify(&final_file, &wrong)
        .await
        .unwrap_err()
        .contains("size mismatch"));

    let check_cache = || async {
        let endpoints = EndpointConfig {
            release_base: base.clone(),
            api_base: format!("{base}/api"),
            allow_insecure_localhost: true,
        };
        check_with_options(
            &ManagerState::default(),
            &endpoints,
            Some(cache_dir.path()),
            false,
            "0.1.0",
            PlatformKind::DarwinAarch64,
            false,
            sink_collector().0,
        )
        .await
    };
    assert!(matches!(check_cache().await, UpdateState::Ready { .. }));
    let tampered = vec![0; total_len];
    std::fs::write(&final_file, &tampered).unwrap();
    wrong = candidate.clone();
    wrong.sha256 = sha256_hex(&tampered);
    assert!(verify(&final_file, &wrong)
        .await
        .unwrap_err()
        .contains("signature verification failed"));
    assert!(matches!(check_cache().await, UpdateState::Available { .. }));
    assert!(!final_file.exists());
    std::fs::write(&final_file, &payload).unwrap();

    // Cancel clears cached archive and resets state back to Available.
    let cancelled = mgr.cancel_download(Some(cache_dir.path())).await;
    assert!(matches!(cancelled, UpdateState::Available { .. }));
    assert!(!final_file.exists());
    server.abort();
}

#[tokio::test]
async fn corrupt_sha256_errors_and_cleans_up() {
    let payload = b"corrupted-payload".to_vec();
    let wrong_sha = "f".repeat(64);
    let total_len = payload.len();

    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let bh = base_holder.clone();
    let (base, server) = spawn_mock_server(Arc::new(move |path, _| {
        let b = bh.lock().unwrap().clone();
        match path {
            "/releases/latest/download/latest.json" => MockResp::json(
                200,
                serde_json::json!({
                    "version": "0.5.0",
                    "tag": "v0.5.0",
                    "platforms": {
                        "darwin-aarch64-unsigned": {
                            "url": format!("{b}/download/antigravity-hub_0.5.0_macos-arm64-unsigned.app.tar.gz"),
                            "signature": CORRUPT_SIG,
                            "sha256": wrong_sha,
                            "size": total_len
                        }
                    }
                }),
            ),
            "/download/antigravity-hub_0.5.0_macos-arm64-unsigned.app.tar.gz" => {
                MockResp::binary(200, payload.clone())
            }
            _ => MockResp::text(404, "missing"),
        }
    }))
    .await;
    *base_holder.lock().unwrap() = base.clone();

    let cache_dir = tempfile::tempdir().unwrap();
    let mgr = ManagerState::default();
    let (sink, _) = sink_collector();
    let endpoints = EndpointConfig {
        release_base: base.clone(),
        api_base: format!("{base}/api"),
        allow_insecure_localhost: true,
    };

    check_with_options(
        &mgr,
        &endpoints,
        Some(cache_dir.path()),
        false,
        "0.1.0",
        PlatformKind::DarwinAarch64,
        false,
        sink.clone(),
    )
    .await;

    start_download_with_sink(&mgr, endpoints, cache_dir.path().to_path_buf(), sink)
        .await
        .unwrap();

    let mut verify_err = false;
    for _ in 0..40 {
        if matches!(
            mgr.snapshot().await,
            UpdateState::Error {
                stage: ErrorStage::Verify,
                ..
            }
        ) {
            verify_err = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        verify_err,
        "expected ErrorStage::Verify on SHA-256 mismatch"
    );
    assert!(
        !cache_dir
            .path()
            .join("antigravity-hub_0.5.0_macos-arm64-unsigned.app.tar.gz.part")
            .exists(),
        "corrupt .part file must be deleted"
    );
    server.abort();
}

#[tokio::test]
async fn resolves_api_digest_and_html_release_notes_via_kit_updater() {
    let payload = b"digest-archive".to_vec();
    let sha = sha256_hex(&payload);
    let sha_api = sha.clone();

    let base_holder: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let bh = base_holder.clone();
    let (base, server1) = spawn_mock_server(Arc::new(move |path, _| {
        let b = bh.lock().unwrap().clone();
        match path {
            "/pkg.tar.gz.sig" => MockResp::text(200, API_SIG),
            "/api/releases?per_page=15" => MockResp::json(
                200,
                serde_json::json!([
                    {
                        "tag_name": "v0.2.0",
                        "draft": false,
                        "prerelease": false,
                        "body": "## What's Changed\n- Digest support\n\n## Checksums\n- ignored",
                        "html_url": format!("{b}/releases/tag/v0.2.0"),
                        "assets": [
                            {
                                "name": "antigravity-hub_0.2.0_macos-arm64.app.tar.gz",
                                "browser_download_url": format!("{b}/pkg.tar.gz"),
                                "digest": format!("sha256:{sha_api}"),
                                "size": 14
                            }
                        ]
                    }
                ]),
            ),
            _ => MockResp::text(404, "not found"),
        }
    }))
    .await;
    *base_holder.lock().unwrap() = base.clone();

    let mgr = ManagerState::default();
    let (sink, _) = sink_collector();
    let endpoints = EndpointConfig {
        release_base: base.clone(),
        api_base: format!("{base}/api"),
        allow_insecure_localhost: true,
    };
    let st = check_with_options(
        &mgr,
        &endpoints,
        None,
        false,
        "0.1.0",
        PlatformKind::DarwinAarch64,
        true,
        sink,
    )
    .await;
    match st {
        UpdateState::Available { version, notes, .. } => {
            assert_eq!(version, "0.2.0");
            assert_eq!(notes, "- Digest support");
        }
        other => panic!("expected Available via API digest, got {other:?}"),
    }
    server1.abort();

    let base_holder2: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let bh2 = base_holder2.clone();
    let (base2, server2) = spawn_mock_server(Arc::new(move |path, _| {
        let b = bh2.lock().unwrap().clone();
        match path {
            "/releases/latest" => MockResp {
                status: 302,
                headers: vec![("Location".into(), format!("{b}/releases/tag/v0.3.0"))],
                body: Vec::new(),
                slow_delay_per_chunk: None,
                chunk_size: 4096,
            },
            "/releases/tag/v0.3.0" => MockResp::text(
                200,
                "<div class=\"markdown-body\"><h2>What's Changed</h2><ul><li>HTML Note <code>ok</code></li></ul></div>",
            ),
            "/releases/expanded_assets/v0.3.0" => MockResp::text(
                200,
                "<a href=\"/Hxgh/antigravity-hub/releases/download/v0.3.0/antigravity-hub_0.3.0_macos-arm64-unsigned.app.tar.gz\">dl</a>",
            ),
            "/releases/download/v0.3.0/antigravity-hub_0.3.0_macos-arm64-unsigned.app.tar.gz.sig" => MockResp::text(200, HTML_SIG),
            "/releases/download/v0.3.0/SHA256SUMS.txt" => MockResp::text(
                200,
                format!("{sha}  antigravity-hub_0.3.0_macos-arm64-unsigned.app.tar.gz\n"),
            ),
            _ => MockResp::text(404, "not found"),
        }
    }))
    .await;
    *base_holder2.lock().unwrap() = base2.clone();

    let mgr2 = ManagerState::default();
    let (sink2, _) = sink_collector();
    let endpoints2 = EndpointConfig {
        release_base: base2.clone(),
        api_base: format!("{base2}/api"),
        allow_insecure_localhost: true,
    };
    let st2 = check_with_options(
        &mgr2,
        &endpoints2,
        None,
        false,
        "0.1.0",
        PlatformKind::DarwinAarch64,
        false,
        sink2,
    )
    .await;
    match st2 {
        UpdateState::Available { version, notes, .. } => {
            assert_eq!(version, "0.3.0");
            assert_eq!(notes, "- HTML Note `ok`");
        }
        other => panic!("expected Available via HTML fallback with notes, got {other:?}"),
    }
    server2.abort();
}

#[tokio::test]
async fn restart_required_is_protected_and_serializes_to_panel_contract() {
    let mgr = ManagerState::default();
    let state = UpdateState::RestartRequired {
        version: "0.2.0".into(),
    };
    mgr.inner.lock().await.state = state.clone();
    assert_eq!(
        serde_json::to_value(&state).unwrap(),
        serde_json::json!({"status":"restart_required","version":"0.2.0"})
    );
    assert_eq!(mgr.cancel_download(None).await, state);
    assert_eq!(
        check_with_options(
            &mgr,
            &EndpointConfig::default(),
            None,
            false,
            "0.1.0",
            PlatformKind::Unsupported,
            false,
            sink_collector().0
        )
        .await,
        state
    );
}

#[tokio::test]
async fn manifest_requires_minisign_even_for_a_matching_cached_hash() {
    let dir = tempfile::tempdir().unwrap();
    let name = "antigravity-hub_0.2.0_x64-setup.exe";
    let bytes = b"windows-installer";
    std::fs::write(dir.path().join(name), bytes).unwrap();
    for signature in [
        None,
        Some("!".to_owned()),
        Some("A".repeat(4097)),
        Some(API_SIG.to_owned()),
    ] {
        let (base, server) = spawn_mock_server(Arc::new(move |path, _| {
            if path == "/releases/latest/download/latest.json" {
                let mut entry = serde_json::json!({
                    "url": format!("https://github.com/Hxgh/antigravity-hub/releases/download/v0.2.0/{name}"),
                    "sha256": sha256_hex(bytes),
                    "size": bytes.len(),
                });
                if let Some(sig) = &signature {
                    entry["signature"] = sig.clone().into();
                }
                return MockResp::json(200, serde_json::json!({
                    "version": "0.2.0", "platforms": {"windows-x86_64": entry},
                }));
            }
            MockResp::text(404, "missing")
        })).await;
        let endpoints = EndpointConfig {
            release_base: base.clone(),
            api_base: format!("{base}/api"),
            allow_insecure_localhost: true,
        };
        let state = check_with_options(
            &ManagerState::default(),
            &endpoints,
            Some(dir.path()),
            false,
            "0.1.0",
            PlatformKind::WindowsX86_64,
            false,
            sink_collector().0,
        )
        .await;
        server.abort();
        assert!(matches!(
            state,
            UpdateState::Error {
                stage: ErrorStage::Check,
                ..
            }
        ));
    }
}

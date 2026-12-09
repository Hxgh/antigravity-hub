#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use chrono::Utc;
use serde_json::{json, Value};
use t3_antigravity_manager_lib::fs_safe::write_json_atomic_0600;
use t3_antigravity_manager_lib::http_bridge::{
    start_embedded_web_server, stop_embedded_web_server,
};
use t3_antigravity_manager_lib::models::{
    AccountHealthStatus, AppSettings, BatchRefreshState, DedupeStrategy, GlobalProxySettings,
    HubEvent, QuotaAccountProgressStatus, QuotaJobScope, WebServerConfig,
};
use t3_antigravity_manager_lib::services::{AppService, SyncT3Request};
use t3_antigravity_manager_lib::store::{load_pool, pool_file_path, save_pool, save_settings};
use tempfile::TempDir;

const MANUAL_REFRESH: &str = "/api/accounts/refresh-batch";
const AUTO_REFRESH: &str = "/api/accounts/refresh-on-enter";

fn send_http(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    accept: &str,
    body: Option<&str>,
) -> (String, BufReader<TcpStream>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nAccept: {accept}\r\n",
    )
    .unwrap();
    if let Some(token) = bearer {
        write!(stream, "Authorization: Bearer {token}\r\n").unwrap();
    }
    if let Some(payload) = body {
        write!(
            stream,
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        )
        .unwrap();
        write!(stream, "\r\n{payload}").unwrap();
    } else {
        write!(stream, "\r\n").unwrap();
    }
    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        headers.push_str(&line);
    }
    (headers, reader)
}

fn request(
    port: u16,
    path: &str,
    bearer: Option<&str>,
    body: &str,
) -> (String, BufReader<TcpStream>) {
    send_http(port, "POST", path, bearer, "application/x-ndjson", Some(body))
}

fn read_chunk(reader: &mut BufReader<TcpStream>) -> Option<Vec<u8>> {
    let mut length = String::new();
    reader.read_line(&mut length).unwrap();
    let size = usize::from_str_radix(length.trim(), 16).unwrap();
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes).unwrap();
    let mut crlf = [0; 2];
    reader.read_exact(&mut crlf).unwrap();
    assert_eq!(&crlf, b"\r\n");
    (size > 0).then_some(bytes)
}

fn frame(reader: &mut BufReader<TcpStream>) -> Option<Value> {
    read_chunk(reader).map(|bytes| serde_json::from_slice(&bytes).unwrap())
}

fn request_json(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&str>,
) -> (String, Value) {
    let (headers, mut reader) = send_http(port, method, path, bearer, "application/json", body);
    let len = headers
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    let mut raw = vec![0; len];
    reader.read_exact(&mut raw).unwrap();
    (headers, serde_json::from_slice(&raw).unwrap())
}

fn next_sse_hub_event(reader: &mut BufReader<TcpStream>) -> Value {
    loop {
        let bytes = read_chunk(reader).expect("unexpected EOF on SSE stream");
        let text = String::from_utf8(bytes).unwrap();
        if let Some(data_line) = text.lines().find(|line| line.starts_with("data:")) {
            let json_str = data_line.trim_start_matches("data:").trim();
            return serde_json::from_str(json_str).unwrap();
        }
    }
}

struct QuotaFixture {
    _temp: TempDir,
    data_dir: PathBuf,
    settings: AppSettings,
    service: AppService,
    device_key: String,
    first: String,
    slow: String,
}

async fn quota_fixture() -> QuotaFixture {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("data");
    let mock_agy = temp.path().join("agy-mock");
    fs::write(
        &mock_agy,
        r#"#!/bin/sh
printf '%s\n' "$1" >> ../../agy-calls
case "$1" in
  usage)
    if /usr/bin/grep -q 'slow@example.com' usage-home/.gemini/antigravity-cli/antigravity-oauth-token; then
      attempt=0
      while [ ! -f ../../release-slow ] && [ "$attempt" -lt 100 ]; do
        /bin/sleep 0.05
        attempt=$((attempt + 1))
      done
      echo '401 UNAUTHENTICATED' >&2
      exit 1
    fi
    echo '{"status":"SUCCESS","command":{"data":{"tier":"pro","groups":[{"name":"Gemini","buckets":[]}]}}}'
    ;;
  models)
    printf 'gemini-example\tGemini Example\n'
    ;;
  *)
    exit 1
    ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&mock_agy, fs::Permissions::from_mode(0o700)).unwrap();
    let settings = AppSettings {
        data_dir: data_dir.to_string_lossy().into_owned(),
        agy_binary_path: mock_agy.to_string_lossy().into_owned(),
        t3_dir: temp.path().join("t3").to_string_lossy().into_owned(),
        stagger_delay_ms: 0,
        quota_concurrency: 2,
        probe_concurrency: 2,
        auto_refresh_on_enter: false,
        auto_refresh_interval_minutes: 20,
        close_to_tray: false,
        toggle_shortcut: None,
        auto_resolve_shortcut_conflict: true,
        t3_apply: Default::default(),
        global_proxy: GlobalProxySettings {
            proxy_url: String::new(),
            no_proxy: String::new(),
        },
        saved_proxies: Vec::new(),
        default_oauth_client_id: None,
        default_oauth_client_secret: None,
        web_server: WebServerConfig {
            auto_start: false,
            allow_lan: false,
            bind_host: "127.0.0.1".to_string(),
            port: 0,
            require_auth: true,
        },
    };
    save_settings(&data_dir, &settings).unwrap();
    let service = AppService::new(Some(data_dir.clone())).with_cli_home(data_dir.join("cli-home"));
    let device_key = service
        .create_web_device(Some("Quota Test Device".to_string()))
        .await
        .unwrap()
        .device_key;
    let imported = service
        .apply_import(
            r#"[
                {"type":"antigravity","email":"first@example.com","refresh_token":"1//0example-first-fixture"},
                {"type":"antigravity","email":"slow@example.com","refresh_token":"1//0example-slow-fixture"}
            ]"#,
            None,
            DedupeStrategy::Merge,
        )
        .await
        .unwrap();
    let account_id = |email| {
        imported
            .accounts
            .iter()
            .find(|account| account.email == email)
            .unwrap()
            .id
            .clone()
    };
    QuotaFixture {
        _temp: temp,
        data_dir,
        settings,
        service,
        device_key,
        first: account_id("first@example.com"),
        slow: account_id("slow@example.com"),
    }
}

#[tokio::test]
async fn quota_refresh_stream_runs_concurrently_and_delivers_results_before_slow_finishes() {
    let QuotaFixture {
        _temp,
        data_dir,
        service,
        device_key,
        first,
        slow,
        ..
    } = quota_fixture().await;
    let body = json!({"accountIds": [first, first, slow]}).to_string();
    let web = start_embedded_web_server(service.clone(), None)
        .await
        .unwrap();

    let (headers, _) = request(web.port, MANUAL_REFRESH, None, &body);
    assert!(headers.starts_with("HTTP/1.1 401"));
    assert!(!data_dir.join("agy-calls").exists());

    let (headers, mut stream) = request(web.port, MANUAL_REFRESH, Some(&device_key), &body);
    assert!(headers.starts_with("HTTP/1.1 200"));
    assert!(headers
        .to_ascii_lowercase()
        .contains("content-type: application/x-ndjson"));
    assert!(headers
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked"));

    let mut seen_first_models = false;
    let mut seen_slow_started = false;
    let completed = loop {
        let ev = frame(&mut stream).unwrap();
        assert_eq!(ev["type"], "progress");
        let acc_id = ev["data"]["accountId"].as_str().unwrap();
        let status = ev["data"]["status"].as_str().unwrap();
        if acc_id == slow {
            assert_eq!(status, "running");
            assert_eq!(ev["data"]["phase"], "usage");
            seen_slow_started = true;
            continue;
        }
        assert_eq!(acc_id, first);
        if status == "running" && ev["data"]["phase"] == "models" {
            seen_first_models = true;
        } else if status == "done" {
            break ev;
        }
    };
    assert!(seen_first_models);
    assert_eq!(
        completed["data"]["account"]["quota"]["groups"][0]["name"],
        "Gemini"
    );
    assert_eq!(
        completed["data"]["account"]["availableModels"][0]["id"],
        "gemini-example"
    );
    assert!(!completed.to_string().contains("1//0example-first-fixture"));

    // Fast account result is durable immediately while slow is still gated.
    let stored = load_pool(&data_dir).unwrap();
    assert!(stored
        .accounts
        .iter()
        .find(|acc| acc.id == first)
        .unwrap()
        .quota
        .is_some());
    assert!(stored
        .accounts
        .iter()
        .find(|acc| acc.id == slow)
        .unwrap()
        .quota
        .is_none());

    if !seen_slow_started {
        assert_eq!(
            frame(&mut stream).unwrap(),
            json!({"type":"progress","data":{
                "accountId":slow,"current":2,"total":2,"status":"running","phase":"usage"
            }}),
        );
    }
    fs::write(data_dir.join("release-slow"), []).unwrap();
    let failed = frame(&mut stream).unwrap();
    assert_eq!(failed["data"]["accountId"], slow);
    assert_eq!(failed["data"]["status"], "error");
    assert_eq!(failed["data"]["account"]["healthStatus"], "auth_expired");
    let result = frame(&mut stream).unwrap();
    assert_eq!(result["type"], "result");
    assert_eq!(result["data"]["succeeded"], 1);
    assert_eq!(result["data"]["failed"], 1);
    assert_eq!(frame(&mut stream), None);
    let calls = fs::read_to_string(data_dir.join("agy-calls")).unwrap();
    assert_eq!(calls.lines().filter(|l| *l == "usage").count(), 2);
    assert_eq!(calls.lines().filter(|l| *l == "models").count(), 1);

    let stopped = stop_embedded_web_server(&service).await.unwrap();
    assert!(!stopped.running);
}

#[tokio::test]
async fn on_enter_refresh_persists_its_interval_and_only_queues_stale_accounts() {
    let QuotaFixture {
        _temp,
        data_dir,
        mut settings,
        service,
        device_key,
        first,
        slow,
        ..
    } = quota_fixture().await;
    let web = start_embedded_web_server(service.clone(), None)
        .await
        .unwrap();
    let open_stream = |port, path: &str, body: &str| {
        let (headers, stream) = request(port, path, Some(&device_key), body);
        assert!(headers.starts_with("HTTP/1.1 200"));
        stream
    };
    let read_all = |port, path: &str, body: &str| {
        let mut stream = open_stream(port, path, body);
        std::iter::from_fn(|| frame(&mut stream)).collect::<Vec<_>>()
    };
    let assert_no_auto_refresh = |port| {
        assert_eq!(
            read_all(port, AUTO_REFRESH, "{}"),
            [json!({"type":"result","data":{"total":0,"succeeded":0,"failed":0,"results":[]}})],
        );
    };
    let (headers, _) = request(web.port, AUTO_REFRESH, None, "{}");
    assert!(headers.starts_with("HTTP/1.1 401"));
    assert_no_auto_refresh(web.port);
    assert!(!data_dir.join("agy-calls").exists());
    assert!(load_pool(&data_dir)
        .unwrap()
        .last_auto_quota_refresh_at
        .is_none());

    let manual_seed = read_all(
        web.port,
        MANUAL_REFRESH,
        &json!({"accountIds": [first]}).to_string(),
    );
    assert_eq!(manual_seed.last().unwrap()["data"]["succeeded"], 1);
    let inside_interval = Utc::now() - chrono::Duration::minutes(17);
    let outside_interval = Utc::now() - chrono::Duration::minutes(21);
    let mut pool = load_pool(&data_dir).unwrap();
    pool.accounts
        .iter_mut()
        .find(|account| account.id == first)
        .unwrap()
        .quota
        .as_mut()
        .unwrap()
        .checked_at = inside_interval.to_rfc3339();
    save_pool(&data_dir, &pool).unwrap();

    settings.auto_refresh_on_enter = true;
    save_settings(&data_dir, &settings).unwrap();
    let mut stream = open_stream(web.port, AUTO_REFRESH, "{}");
    assert_eq!(
        frame(&mut stream).unwrap(),
        json!({"type":"progress","data":{
            "accountId":slow,"current":0,"total":1,"status":"queued"
        }}),
    );
    assert_eq!(
        frame(&mut stream).unwrap(),
        json!({"type":"progress","data":{
            "accountId":slow,"current":1,"total":1,"status":"running","phase":"usage"
        }}),
    );
    let stored: Value =
        serde_json::from_slice(&fs::read(pool_file_path(&data_dir)).unwrap()).unwrap();
    let start = stored["lastAutoQuotaRefreshAt"].as_str().unwrap();
    assert!(start.parse::<chrono::DateTime<Utc>>().unwrap() > inside_interval);
    assert_no_auto_refresh(web.port);
    fs::write(data_dir.join("release-slow"), []).unwrap();
    let error = frame(&mut stream).unwrap();
    assert_eq!(error["data"]["accountId"], slow);
    assert_eq!(error["data"]["status"], "error");
    assert_eq!(frame(&mut stream).unwrap()["data"]["failed"], 1);
    assert_eq!(frame(&mut stream), None);
    stop_embedded_web_server(&service).await.unwrap();

    // Retest from a newly constructed service and move the clock via persisted fixture data.
    let mut pool = load_pool(&data_dir).unwrap();
    assert_eq!(
        pool.last_auto_quota_refresh_at,
        Some(start.parse().unwrap())
    );
    pool.last_auto_quota_refresh_at = Some(inside_interval);
    pool.accounts
        .iter_mut()
        .find(|account| account.id == slow)
        .unwrap()
        .quota = None;
    save_pool(&data_dir, &pool).unwrap();
    let restarted = AppService::new(Some(data_dir.clone())).with_cli_home(data_dir.join("cli-home"));
    let web = start_embedded_web_server(restarted.clone(), None)
        .await
        .unwrap();
    assert_no_auto_refresh(web.port);
    assert_eq!(
        fs::read_to_string(data_dir.join("agy-calls")).unwrap(),
        "usage\nmodels\nusage\n"
    );

    let manual = read_all(
        web.port,
        MANUAL_REFRESH,
        &json!({"accountIds": [slow]}).to_string(),
    );
    assert_eq!(manual.last().unwrap()["data"]["failed"], 1);
    let mut pool = load_pool(&data_dir).unwrap();
    assert_eq!(pool.last_auto_quota_refresh_at, Some(inside_interval));

    pool.last_auto_quota_refresh_at = Some(outside_interval);
    pool.accounts
        .iter_mut()
        .find(|account| account.id == slow)
        .unwrap()
        .quota
        .as_mut()
        .unwrap()
        .checked_at = outside_interval.to_rfc3339();
    save_pool(&data_dir, &pool).unwrap();
    let retry = read_all(web.port, AUTO_REFRESH, "{}");
    assert_eq!(retry[0]["data"]["status"], "queued");
    assert_eq!(retry[0]["data"]["accountId"], slow);
    assert_eq!(retry.last().unwrap()["data"]["total"], 1);
    assert_eq!(retry.last().unwrap()["data"]["failed"], 1);
    assert_eq!(
        fs::read_to_string(data_dir.join("agy-calls")).unwrap(),
        "usage\nmodels\nusage\nusage\nusage\n"
    );

    // Disabled accounts are skipped during on-enter auto refresh even when stale.
    let mut pool = load_pool(&data_dir).unwrap();
    pool.last_auto_quota_refresh_at = Some(outside_interval);
    for acc in &mut pool.accounts {
        if acc.id == slow {
            acc.disabled = true;
            acc.quota.as_mut().unwrap().checked_at = outside_interval.to_rfc3339();
        }
    }
    save_pool(&data_dir, &pool).unwrap();
    assert_no_auto_refresh(web.port);
    assert_eq!(
        fs::read_to_string(data_dir.join("agy-calls")).unwrap(),
        "usage\nmodels\nusage\nusage\nusage\n"
    );

    stop_embedded_web_server(&restarted).await.unwrap();
}

#[tokio::test]
async fn shared_quota_job_attaches_second_caller_streams_sse_events_and_syncs_linked_t3_cache() {
    let QuotaFixture {
        _temp,
        data_dir,
        settings,
        service,
        device_key,
        first,
        slow,
    } = quota_fixture().await;

    let t3_dir = PathBuf::from(&settings.t3_dir);
    fs::create_dir_all(t3_dir.join("userdata")).unwrap();
    write_json_atomic_0600(
        &t3_dir.join("userdata").join("settings.json"),
        &json!({ "providerInstances": {} }),
    )
    .unwrap();
    let synced = service
        .sync_account_to_t3(SyncT3Request {
            account_id: first.clone(),
            instance_id: None,
            display_name: "Antigravity · First".to_string(),
            accent_color: "#10B981".to_string(),
            enabled: true,
            sync_cache: true,
            hidden_models: None,
        })
        .await
        .unwrap();
    let instance_id = synced.account.t3_live_status.instance_id.unwrap();
    let cache_path = t3_dir.join("caches").join(format!("{instance_id}.json"));
    let initial_cache: Value =
        serde_json::from_str(&fs::read_to_string(&cache_path).unwrap()).unwrap();
    assert_eq!(
        initial_cache["models"].as_array().map(Vec::len),
        Some(0)
    );

    let web = start_embedded_web_server(service.clone(), None)
        .await
        .unwrap();

    let (unauth_sse, _) = send_http(web.port, "GET", "/api/events", None, "text/event-stream", None);
    assert!(unauth_sse.starts_with("HTTP/1.1 401"));
    let (unauth_status, _) = request_json(web.port, "GET", "/api/accounts/refresh-status", None, None);
    assert!(unauth_status.starts_with("HTTP/1.1 401"));

    let (sse_headers, mut sse_reader) = send_http(
        web.port,
        "GET",
        "/api/events",
        Some(&device_key),
        "text/event-stream",
        None,
    );
    assert!(sse_headers.starts_with("HTTP/1.1 200"));
    assert!(sse_headers
        .to_ascii_lowercase()
        .contains("content-type: text/event-stream"));
    let connected_chunk = String::from_utf8(read_chunk(&mut sse_reader).unwrap()).unwrap();
    assert_eq!(connected_chunk, ": connected\n\n");

    let start_body = json!({ "accountIds": [first, slow] }).to_string();
    let (start_headers, started_resp) = request_json(
        web.port,
        "POST",
        "/api/accounts/refresh-start",
        Some(&device_key),
        Some(&start_body),
    );
    assert!(start_headers.starts_with("HTTP/1.1 200"));
    assert_eq!(started_resp["started"], true);
    assert_eq!(started_resp["attached"], false);
    let job_id = started_resp["job"]["jobId"].as_u64().unwrap();

    let mut seen_started = false;
    let mut seen_first_done = false;
    while !(seen_started && seen_first_done) {
        let ev = next_sse_hub_event(&mut sse_reader);
        match ev["type"].as_str().unwrap() {
            "quota_started" => {
                assert_eq!(ev["data"]["jobId"], job_id);
                assert_eq!(ev["data"]["running"], true);
                seen_started = true;
            }
            "quota_progress"
                if ev["data"]["accountId"] == first && ev["data"]["status"] == "done" =>
            {
                assert_eq!(ev["data"]["jobId"], job_id);
                seen_first_done = true;
            }
            _ => {}
        }
    }

    let (_, mid_status) = request_json(
        web.port,
        "GET",
        "/api/accounts/refresh-status",
        Some(&device_key),
        None,
    );
    assert_eq!(mid_status["jobId"], job_id);
    assert_eq!(mid_status["running"], true);
    assert_eq!(mid_status["statuses"][&first], "done");

    let (_, attach_resp) = request_json(
        web.port,
        "POST",
        "/api/accounts/refresh-start",
        Some(&device_key),
        Some(&start_body),
    );
    assert_eq!(attach_resp["started"], false);
    assert_eq!(attach_resp["attached"], true);
    assert_eq!(attach_resp["job"]["jobId"], job_id);

    let (_, mut sse_late_reader) = send_http(
        web.port,
        "GET",
        "/api/events",
        Some(&device_key),
        "text/event-stream",
        None,
    );
    let late_initial = next_sse_hub_event(&mut sse_late_reader);
    assert_eq!(late_initial["type"], "quota_started");
    assert_eq!(late_initial["data"]["jobId"], job_id);
    assert_eq!(late_initial["data"]["running"], true);
    drop(sse_late_reader);

    fs::write(data_dir.join("release-slow"), []).unwrap();
    let mut seen_slow_error = false;
    let mut seen_completed = false;
    while !(seen_slow_error && seen_completed) {
        let ev = next_sse_hub_event(&mut sse_reader);
        match ev["type"].as_str().unwrap() {
            "quota_progress"
                if ev["data"]["accountId"] == slow && ev["data"]["status"] == "error" =>
            {
                seen_slow_error = true;
            }
            "quota_completed" => {
                assert_eq!(ev["data"]["jobId"], job_id);
                assert_eq!(ev["data"]["result"]["succeeded"], 1);
                assert_eq!(ev["data"]["result"]["failed"], 1);
                seen_completed = true;
            }
            _ => {}
        }
    }

    let (_, final_status) = request_json(
        web.port,
        "GET",
        "/api/accounts/refresh-status",
        Some(&device_key),
        None,
    );
    assert_eq!(final_status["running"], false);
    assert_eq!(final_status["statuses"][&first], "done");
    assert_eq!(final_status["statuses"][&slow], "error");

    let (_, updated_acc) = request_json(
        web.port,
        "POST",
        "/api/accounts/update",
        Some(&device_key),
        Some(&json!({ "id": first, "tier": "ultra20" }).to_string()),
    );
    assert_eq!(updated_acc["tier"], "ultra20");
    loop {
        let ev = next_sse_hub_event(&mut sse_reader);
        if ev["type"] == "state_changed" && ev["data"]["reason"] == "accounts_changed" {
            break;
        }
    }

    let updated_cache: Value =
        serde_json::from_str(&fs::read_to_string(&cache_path).unwrap()).unwrap();
    let model_slugs: Vec<&str> = updated_cache["models"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["slug"].as_str())
        .collect();
    assert_eq!(model_slugs, vec!["gemini-example"]);

    stop_embedded_web_server(&service).await.unwrap();
}

#[tokio::test]
async fn shared_probe_batch_uses_common_model_aborts_auth_hang_and_tracks_backend_elapsed() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("data");
    let mock_agy = temp.path().join("agy-probe-mock");
    fs::write(
        &mock_agy,
        r#"#!/bin/sh
case "$1" in
  usage)
    echo '{"status":"SUCCESS","command":{"data":{"groups":[{"name":"Gemini","buckets":[{"id":"5h","window":"5h","remainingFraction":0.95}]}]}}}'
    ;;
  models)
    if /usr/bin/grep -q 'ok@example.com' usage-home/.gemini/antigravity-cli/antigravity-oauth-token; then
      printf 'gemini-4-neon-high\tGemini 4 Neon (High)\n'
      printf 'gemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)\n'
      printf 'claude-opus-5-5-high\tClaude Opus 5.5 (High)\n'
    else
      printf 'gemini-4-carbon-low\tGemini 4 Carbon (Low)\n'
      printf 'gemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)\n'
    fi
    ;;
  -p)
    printf '%s\n' "$4" >> ../../probe-models
    if /usr/bin/grep -q 'auth@example.com' usage-home/.gemini/antigravity-cli/antigravity-oauth-token; then
      printf 'Authentication required. Please visit the URL to log in:\n'
      printf '  https://accounts.google.com/o/oauth2/auth?response_type=code&state=probe-fixture\n\n'
      printf 'Waiting for authentication (timeout 60s)...\n'
      /bin/sleep 30
      exit 1
    fi
    attempt=0
    while [ ! -f ../../release-probe-ok ] && [ "$attempt" -lt 100 ]; do
      /bin/sleep 0.05
      attempt=$((attempt + 1))
    done
    printf 'warning: transient cli notice\n{"status":"SUCCESS","response":"OK\\n"}\n'
    ;;
  *)
    exit 1
    ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&mock_agy, fs::Permissions::from_mode(0o700)).unwrap();

    let settings = AppSettings {
        data_dir: data_dir.to_string_lossy().into_owned(),
        agy_binary_path: mock_agy.to_string_lossy().into_owned(),
        t3_dir: temp.path().join("t3").to_string_lossy().into_owned(),
        stagger_delay_ms: 0,
        quota_concurrency: 2,
        probe_concurrency: 2,
        auto_refresh_on_enter: false,
        auto_refresh_interval_minutes: 20,
        close_to_tray: false,
        toggle_shortcut: None,
        auto_resolve_shortcut_conflict: true,
        t3_apply: Default::default(),
        global_proxy: GlobalProxySettings {
            proxy_url: String::new(),
            no_proxy: String::new(),
        },
        saved_proxies: Vec::new(),
        default_oauth_client_id: None,
        default_oauth_client_secret: None,
        web_server: WebServerConfig {
            auto_start: false,
            allow_lan: false,
            bind_host: "127.0.0.1".to_string(),
            port: 0,
            require_auth: true,
        },
    };
    save_settings(&data_dir, &settings).unwrap();
    let service = AppService::new(Some(data_dir.clone())).with_cli_home(data_dir.join("cli-home"));
    let device_key = service
        .create_web_device(Some("Probe Test Device".to_string()))
        .await
        .unwrap()
        .device_key;
    let imported = service
        .apply_import(
            r#"[
                {"type":"antigravity","email":"ok@example.com","refresh_token":"1//0example-probe-ok"},
                {"type":"antigravity","email":"auth@example.com","refresh_token":"1//0example-probe-auth"}
            ]"#,
            None,
            DedupeStrategy::Merge,
        )
        .await
        .unwrap();
    let ok_id = imported
        .accounts
        .iter()
        .find(|a| a.email == "ok@example.com")
        .unwrap()
        .id
        .clone();
    let auth_id = imported
        .accounts
        .iter()
        .find(|a| a.email == "auth@example.com")
        .unwrap()
        .id
        .clone();

    let web = start_embedded_web_server(service.clone(), None)
        .await
        .unwrap();

    // Populate available_models via normal quota refresh first.
    fs::write(data_dir.join("release-probe-ok"), []).unwrap();
    let _ = service
        .refresh_batch_quota(vec![ok_id.clone(), auth_id.clone()], |_| {})
        .await
        .unwrap();
    fs::remove_file(data_dir.join("release-probe-ok")).unwrap();

    let (sse_headers, mut sse_reader) = send_http(
        web.port,
        "GET",
        "/api/events",
        Some(&device_key),
        "text/event-stream",
        None,
    );
    assert!(sse_headers.starts_with("HTTP/1.1 200"));
    assert_eq!(
        String::from_utf8(read_chunk(&mut sse_reader).unwrap()).unwrap(),
        ": connected\n\n"
    );

    let start_body = json!({ "accountIds": [ok_id, auth_id] }).to_string();
    let started_at = std::time::Instant::now();
    let (_, start_resp) = request_json(
        web.port,
        "POST",
        "/api/accounts/probe-start",
        Some(&device_key),
        Some(&start_body),
    );
    assert_eq!(start_resp["started"], true);
    assert_eq!(start_resp["attached"], false);
    assert_eq!(start_resp["job"]["model"], "gemini-4-hydrogen-low");
    let job_id = start_resp["job"]["jobId"].as_u64().unwrap();

    // auth@example.com must abort interactive login prompt rapidly (< 3s, not 45s/60s hang).
    let mut seen_started = false;
    let mut seen_auth_aborted = false;
    while !(seen_started && seen_auth_aborted) {
        let ev = next_sse_hub_event(&mut sse_reader);
        match ev["type"].as_str().unwrap() {
            "probe_started" => {
                assert_eq!(ev["data"]["jobId"], job_id);
                assert_eq!(ev["data"]["model"], "gemini-4-hydrogen-low");
                seen_started = true;
            }
            "probe_progress"
                if ev["data"]["accountId"] == auth_id && ev["data"]["status"] == "error" =>
            {
                assert_eq!(ev["data"]["probe"]["status"], "auth_expired");
                assert_eq!(ev["data"]["probe"]["errorCode"], "AUTH_EXPIRED");
                seen_auth_aborted = true;
            }
            _ => {}
        }
    }
    assert!(
        started_at.elapsed() < Duration::from_secs(5),
        "auth prompt hang must abort promptly instead of waiting 30-60s"
    );

    // While ok@example.com is still probing, a second caller attaches cleanly to the same job.
    let (_, attach_resp) = request_json(
        web.port,
        "POST",
        "/api/accounts/probe-start",
        Some(&device_key),
        Some(&start_body),
    );
    assert_eq!(attach_resp["started"], false);
    assert_eq!(attach_resp["attached"], true);
    assert_eq!(attach_resp["job"]["jobId"], job_id);

    let (_, mid_status) = request_json(
        web.port,
        "GET",
        "/api/accounts/probe-status",
        Some(&device_key),
        None,
    );
    assert_eq!(mid_status["running"], true);
    assert_eq!(mid_status["model"], "gemini-4-hydrogen-low");

    fs::write(data_dir.join("release-probe-ok"), []).unwrap();
    let mut seen_ok_done = false;
    let mut seen_completed = false;
    while !(seen_ok_done && seen_completed) {
        let ev = next_sse_hub_event(&mut sse_reader);
        match ev["type"].as_str().unwrap() {
            "probe_progress"
                if ev["data"]["accountId"] == ok_id && ev["data"]["status"] == "done" =>
            {
                assert_eq!(ev["data"]["probe"]["status"], "healthy");
                seen_ok_done = true;
            }
            "probe_completed" => {
                assert_eq!(ev["data"]["jobId"], job_id);
                assert_eq!(ev["data"]["result"]["model"], "gemini-4-hydrogen-low");
                assert_eq!(ev["data"]["result"]["succeeded"], 1);
                assert_eq!(ev["data"]["result"]["failed"], 1);
                assert!(ev["data"]["result"]["elapsedMs"].as_u64().unwrap() > 0);
                seen_completed = true;
            }
            _ => {}
        }
    }

    let (_, dash) = request_json(web.port, "GET", "/api/dashboard", Some(&device_key), None);
    assert_eq!(dash["commonProbeModel"], "gemini-4-hydrogen-low");
    assert_eq!(dash["probeJob"]["running"], false);
    assert_eq!(dash["probeJob"]["lastResult"]["model"], "gemini-4-hydrogen-low");
    assert_eq!(dash["quotaJob"]["running"], false);

    let recorded_models: Vec<_> = fs::read_to_string(data_dir.join("probe-models"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        recorded_models,
        vec![
            "gemini-4-hydrogen-low".to_string(),
            "gemini-4-hydrogen-low".to_string(),
        ]
    );

    // Single-account manual probe reuses the exact same fast-abort + common-model pipeline.
    let single_started = std::time::Instant::now();
    let (single_acc, single_probe) = service
        .probe_account_manual(&auth_id, None, None)
        .await
        .unwrap();
    assert!(single_started.elapsed() < Duration::from_secs(5));
    assert_eq!(single_probe.status, t3_antigravity_manager_lib::models::AccountHealthStatus::AuthExpired);
    assert_eq!(single_acc.last_probe.as_ref().unwrap().model, "gemini-4-hydrogen-low");

    stop_embedded_web_server(&service).await.unwrap();
}

#[tokio::test]
async fn keep_alive_job_targets_only_dormant_accounts_and_syncs_refreshed_tokens() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("data");
    let t3_dir = temp.path().join("t3");
    let cli_home = temp.path().join("cli-home");
    let mock_agy = temp.path().join("agy-keepalive-mock");
    fs::create_dir_all(t3_dir.join("userdata")).unwrap();
    fs::write(
        t3_dir.join("userdata/settings.json"),
        r#"{"providerInstances":{}}"#,
    )
    .unwrap();

    fs::write(
        &mock_agy,
        r#"#!/bin/sh
if [ "$1" = "usage" ]; then
  email="$(sed -n 's/.*"id_token_email":[[:space:]]*"\([^"]*\)".*/\1/p' usage-home/.gemini/antigravity-cli/antigravity-oauth-token 2>/dev/null)"
  printf '%s\n' "$email" >> ../../keepalive-usage.log
  mkdir -p usage-home/.gemini/antigravity-cli
  printf '{"token":{"access_token":"ya29.example-refreshed-keepalive","refresh_token":"1//0example-dormant","token_type":"Bearer","expiry":"2099-01-01T00:00:00Z"},"id_token_email":"%s"}' "$email" \
    > usage-home/.gemini/antigravity-cli/antigravity-oauth-token
  echo '{"status":"SUCCESS","command":{"data":{"groups":[{"name":"Gemini","buckets":[{"id":"5h","window":"5h","remaining_fraction":0.9}]}]}}}'
  exit 0
fi
if [ "$1" = "models" ]; then
  printf 'gemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)\n'
  exit 0
fi
exit 1
"#,
    )
    .unwrap();
    fs::set_permissions(&mock_agy, fs::Permissions::from_mode(0o700)).unwrap();

    let settings = AppSettings {
        data_dir: data_dir.to_string_lossy().into_owned(),
        agy_binary_path: mock_agy.to_string_lossy().into_owned(),
        t3_dir: t3_dir.to_string_lossy().into_owned(),
        stagger_delay_ms: 0,
        quota_concurrency: 2,
        probe_concurrency: 2,
        auto_refresh_on_enter: false,
        auto_refresh_interval_minutes: 20,
        close_to_tray: false,
        toggle_shortcut: None,
        auto_resolve_shortcut_conflict: true,
        t3_apply: Default::default(),
        global_proxy: GlobalProxySettings {
            proxy_url: String::new(),
            no_proxy: String::new(),
        },
        saved_proxies: Vec::new(),
        default_oauth_client_id: None,
        default_oauth_client_secret: None,
        web_server: WebServerConfig {
            auto_start: false,
            allow_lan: false,
            bind_host: "127.0.0.1".to_string(),
            port: 0,
            require_auth: true,
        },
    };
    save_settings(&data_dir, &settings).unwrap();

    let service = AppService::new(Some(data_dir.clone())).with_cli_home(cli_home.clone());
    service
        .apply_import(
            r#"[
                {"type":"antigravity","email":"dormant@example.com","refresh_token":"1//0example-dormant"},
                {"type":"antigravity","email":"recent@example.com","refresh_token":"1//0example-recent"},
                {"type":"antigravity","email":"expired@example.com","refresh_token":"1//0example-expired","status":"expired"}
            ]"#,
            None,
            DedupeStrategy::Merge,
        )
        .await
        .unwrap();

    let old_ts = (chrono::Utc::now() - chrono::Duration::days(45)).to_rfc3339();
    let recent_ts = chrono::Utc::now().to_rfc3339();
    let mut pool = t3_antigravity_manager_lib::store::load_pool(&data_dir).unwrap();
    for acc in &mut pool.accounts {
        match acc.email.as_str() {
            "dormant@example.com" => {
                acc.created_at = old_ts.clone();
                acc.oauth.refreshed_at = Some(old_ts.clone());
            }
            "recent@example.com" => {
                acc.created_at = recent_ts.clone();
                acc.oauth.refreshed_at = Some(recent_ts.clone());
            }
            "expired@example.com" => {
                acc.created_at = old_ts.clone();
                acc.oauth.refreshed_at = Some(old_ts.clone());
            }
            _ => {}
        }
    }
    t3_antigravity_manager_lib::store::save_pool(&data_dir, &pool).unwrap();

    let dormant_id = pool
        .accounts
        .iter()
        .find(|a| a.email == "dormant@example.com")
        .unwrap()
        .id
        .clone();
    service
        .sync_account_to_t3(SyncT3Request {
            account_id: dormant_id.clone(),
            instance_id: Some("antigravity-dormant".into()),
            display_name: "Dormant".into(),
            accent_color: "#10B981".into(),
            enabled: true,
            sync_cache: true,
            hidden_models: None,
        })
        .await
        .unwrap();
    service
        .set_account_as_cli_default(&dormant_id, None)
        .await
        .unwrap();

    let dash_before = service.get_dashboard().await.unwrap();
    let dormant_before = dash_before
        .accounts
        .iter()
        .find(|a| a.id == dormant_id)
        .unwrap();
    assert!(dormant_before.needs_token_keep_alive);
    assert!(dormant_before.token_idle_days.unwrap() >= 45);
    let recent_before = dash_before
        .accounts
        .iter()
        .find(|a| a.email == "recent@example.com")
        .unwrap();
    assert!(!recent_before.needs_token_keep_alive);
    let expired_before = dash_before
        .accounts
        .iter()
        .find(|a| a.email == "expired@example.com")
        .unwrap();
    assert!(!expired_before.needs_token_keep_alive);

    let mut events = service.subscribe_events();
    let started = service
        .start_quota_refresh(Vec::new(), QuotaJobScope::KeepAlive)
        .await
        .unwrap();
    assert!(started.started);
    assert_eq!(started.job.total, 1);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let ev = tokio::time::timeout_at(deadline, events.recv())
            .await
            .unwrap()
            .unwrap();
        if let HubEvent::QuotaCompleted(done) = ev {
            assert_eq!(done.scope, QuotaJobScope::KeepAlive);
            assert_eq!(done.result.succeeded, 1);
            assert_eq!(done.result.failed, 0);
            break;
        }
    }

    let log = fs::read_to_string(data_dir.join("keepalive-usage.log")).unwrap();
    assert_eq!(log.lines().collect::<Vec<_>>(), vec!["dormant@example.com"]);

    let dash_after = service.get_dashboard().await.unwrap();
    let dormant_after = dash_after
        .accounts
        .iter()
        .find(|a| a.id == dormant_id)
        .unwrap();
    assert!(!dormant_after.needs_token_keep_alive);
    assert_eq!(dormant_after.token_idle_days, Some(0));

    // Refreshed AT from keep-alive must propagate automatically to T3 sandbox and CLI default.
    let t3_tok: Value = serde_json::from_slice(
        &fs::read(
            t3_antigravity_manager_lib::t3_sync::t3_sandbox_dir(&t3_dir, "antigravity-dormant")
                .join("antigravity-acp/antigravity-oauth-token"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(t3_tok["token"]["access_token"], "ya29.example-refreshed-keepalive");

    let cli_tok: Value = serde_json::from_slice(
        &fs::read(
            t3_antigravity_manager_lib::t3_sync::agy_cli_token_file_path(Some(&cli_home)).unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(cli_tok["token"]["access_token"], "ya29.example-refreshed-keepalive");
}

#[tokio::test]
async fn single_account_refreshes_run_concurrently_without_losing_sandbox_leases() {
    let QuotaFixture {
        _temp,
        data_dir,
        settings,
        service,
        first,
        slow,
        ..
    } = quota_fixture().await;

    fs::write(
        &settings.agy_binary_path,
        r#"#!/bin/sh
printf '%s\n' "$1" >> ../../agy-calls
case "$1" in
  usage)
    if /usr/bin/grep -q 'slow@example.com' usage-home/.gemini/antigravity-cli/antigravity-oauth-token; then
      attempt=0
      while [ ! -f ../../release-slow ] && [ "$attempt" -lt 100 ]; do
        /bin/sleep 0.05
        attempt=$((attempt + 1))
      done
      echo '401 UNAUTHENTICATED' >&2
      exit 1
    fi
    echo '{"status":"SUCCESS","command":{"data":{"tier":"pro","groups":[{"name":"Gemini","buckets":[]}]}}}'
    ;;
  models)
    printf 'gemini-example\tGemini Example\n'
    ;;
  -p)
    printf 'warning: transient cli notice\n{"status":"SUCCESS","response":"OK\\n"}\n'
    ;;
  *)
    exit 1
    ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&settings.agy_binary_path, fs::Permissions::from_mode(0o700)).unwrap();

    let mut events = service.subscribe_events();

    let slow_service = service.clone();
    let slow_id = slow.clone();
    let slow_handle = tokio::spawn(async move { slow_service.refresh_single_quota(&slow_id).await });

    // Wait until slow holds its sandbox lease and reports Usage progress in dashboard state.
    let mut slow_active = false;
    for _ in 0..250 {
        let dash = service.get_dashboard().await.unwrap();
        if dash.active_single_quotas.get(&slow) == Some(&QuotaAccountProgressStatus::Usage) {
            slow_active = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(slow_active, "slow refresh never entered active_single_quotas Usage state");

    // Same-account concurrent refresh or probe rejects immediately without queuing behind slow.
    let dup_err = service.refresh_single_quota(&slow).await.unwrap_err();
    assert!(
        dup_err.contains("该账号正在查额中，请稍候"),
        "unexpected duplicate single quota error: {dup_err}"
    );
    let probe_busy_err = service
        .probe_account_manual(&slow, None, None)
        .await
        .unwrap_err();
    assert!(
        probe_busy_err.contains("该账号正在查额中，请稍候"),
        "unexpected concurrent probe error while quota active: {probe_busy_err}"
    );

    // Refreshing another single account succeeds immediately without waiting for slow.
    let refreshed_first = service.refresh_single_quota(&first).await.unwrap();
    assert!(refreshed_first.quota.is_some());

    let mut saw_first_single_done = false;
    for _ in 0..100 {
        match tokio::time::timeout(Duration::from_secs(2), events.recv()).await {
            Ok(Ok(HubEvent::QuotaProgress(payload)))
                if payload.job_id == 0
                    && payload.scope == QuotaJobScope::Single
                    && payload.progress.account_id == first =>
            {
                if matches!(payload.progress.state, BatchRefreshState::Done { .. }) {
                    saw_first_single_done = true;
                    break;
                }
            }
            Ok(Ok(HubEvent::QuotaProgress(payload)))
                if payload.progress.account_id == slow =>
            {
                assert!(
                    !matches!(
                        payload.progress.state,
                        BatchRefreshState::Done { .. } | BatchRefreshState::Error { .. }
                    ),
                    "slow should still be blocked while first completed"
                );
            }
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
    assert!(saw_first_single_done, "missing Single Done event with job_id == 0 for first");

    // Manual probe and batch quota refresh on another account run concurrently without clearing slow's lease.
    let (_, first_probe) = service
        .probe_account_manual(&first, Some("gemini-example".to_string()), None)
        .await
        .unwrap();
    assert_eq!(
        first_probe.status,
        AccountHealthStatus::Healthy,
        "unexpected probe error: {} ({:?})",
        first_probe.message,
        first_probe.error_code
    );
    assert_eq!(first_probe.model, "gemini-example");

    let batch = service
        .start_quota_refresh(vec![first.clone()], QuotaJobScope::All)
        .await
        .unwrap();
    assert!(batch.started);
    assert!(batch.job.job_id >= 1);

    let mut saw_batch_completed = false;
    for _ in 0..100 {
        match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
            Ok(Ok(HubEvent::QuotaCompleted(done))) if done.job_id == batch.job.job_id => {
                saw_batch_completed = true;
                break;
            }
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
    assert!(saw_batch_completed, "concurrent batch refresh did not complete while slow was blocked");

    let mid_dash = service.get_dashboard().await.unwrap();
    assert_eq!(
        mid_dash.active_single_quotas.get(&slow),
        Some(&QuotaAccountProgressStatus::Usage),
        "batch quota job cleared active single-account lease on slow"
    );

    // Releasing slow finishes the task and drops its lease even on failure.
    fs::write(data_dir.join("release-slow"), []).unwrap();
    let slow_err = slow_handle.await.unwrap().unwrap_err();
    assert!(!slow_err.is_empty());

    let final_dash = service.get_dashboard().await.unwrap();
    assert!(final_dash.active_single_quotas.is_empty());
    assert!(final_dash.active_single_probes.is_empty());

    let (_, slow_probe_after_release) = service
        .probe_account_manual(&slow, Some("gemini-example".to_string()), None)
        .await
        .unwrap();
    assert_eq!(
        slow_probe_after_release.status,
        AccountHealthStatus::Healthy,
        "unexpected post-release probe error: {} ({:?})",
        slow_probe_after_release.message,
        slow_probe_after_release.error_code
    );
}

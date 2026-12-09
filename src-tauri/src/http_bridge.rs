use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::models::{
    BatchRefreshFrame, BatchRefreshProgressEvent, BatchRefreshState, DedupeStrategy, ExportFormat,
    HubEvent, ProbeAccountProgressStatus, ProbeProgressPayload, QuotaAccountProgressStatus,
    QuotaJobScope, QuotaProgressPayload, QuotaRefreshPhase, SourceFormat, StateChangedPayload,
    T3ToggleResponse, WebServerConfig, WebServerStatus,
};
use crate::services::{
    AddManualAccountInput, AppService, CancelOfficialLoginInput, CompleteOfficialLoginInput,
    ResolveRtInput, ServiceError, StartOfficialLoginInput, SyncT3Request, UpdateAccountInput,
    UpdateSettingsInput, T3ApplyPlan,
};
use crate::web_server::{
    default_bind_host, format_socket_addr, is_device_session_token,
    normalize_web_server_config_lossy, parse_bind_ip, AssetResolverFn, SESSION_MAX_AGE,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportReq {
    raw_json: Option<String>,
    raw_json_files: Option<Vec<String>>,
    explicit_format: Option<SourceFormat>,
    strategy: Option<DedupeStrategy>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportReq {
    account_ids: Option<Vec<String>>,
    format: ExportFormat,
    include_secrets: bool,
    confirmed_secret_export: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BatchRefreshReq {
    account_ids: Option<Vec<String>>,
}

const NDJSON: &str = "application/x-ndjson";
const MAX_API_BODY_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToggleT3Req {
    instance_id: String,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoveT3Req {
    instance_id: String,
    remove_sandbox_files: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthLoginReq {
    #[serde(default)]
    device_key: Option<String>,
    #[serde(default)]
    access_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairingReq {
    target_origin: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RedeemPairingReq {
    ticket: String,
}

/// Starts the embedded HTTP server inside the Tauri application lifecycle (or updates its binding).
pub async fn start_embedded_web_server(
    service: AppService,
    static_dir: Option<PathBuf>,
) -> Result<WebServerStatus, String> {
    let (_dir, settings, _pool) = service.load_state().await?;
    let cfg = normalize_web_server_config_lossy(settings.web_server);
    let bind_ip = parse_bind_ip(&cfg.bind_host).unwrap_or_else(|| {
        default_bind_host(cfg.allow_lan)
            .parse()
            .expect("default bind host is valid ip")
    });
    let bind_host = bind_ip.to_string();
    let requested_port = cfg.port;
    let bind_addr = format_socket_addr(bind_ip, requested_port);

    // Stop any existing listener first so rebinding to the same port succeeds.
    service.web_manager.stop().await;
    service.sessions.invalidate_pairings().await;

    let server = match Server::http(&bind_addr) {
        Ok(srv) => Arc::new(srv),
        Err(err) => {
            let msg = format!("无法启动 Web 服务 ({bind_addr}): {err}");
            service.web_manager.set_error(Some(msg.clone())).await;
            return Err(msg);
        }
    };

    let actual_port = server
        .server_addr()
        .to_ip()
        .map(|addr| addr.port())
        .unwrap_or(requested_port);

    let thread_service = service.clone();
    let thread_server = server.clone();
    let thread_static = static_dir.clone();

    let join_handle = std::thread::Builder::new()
        .name(format!("antigravity-hub-web-{actual_port}"))
        .spawn(move || {
            if let Err(err) = run_server_loop(thread_service.clone(), thread_server, thread_static) {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                if let Ok(rt) = rt {
                    rt.block_on(async {
                        thread_service.web_manager.set_error(Some(err)).await;
                    });
                }
            }
        })
        .map_err(|e| format!("创建 Web 服务线程失败: {e}"))?;

    service
        .web_manager
        .start_with_server(bind_host, actual_port, server, join_handle)
        .await;

    service.get_web_server_status(None).await
}

pub async fn stop_embedded_web_server(service: &AppService) -> Result<WebServerStatus, String> {
    service.web_manager.stop().await;
    service.sessions.invalidate_pairings().await;
    service.get_web_server_status(None).await
}

/// Starts a blocking HTTP server for headless `--serve` mode using persisted settings and auth.
pub fn run_headless_http_server(
    service: AppService,
    host_override: Option<String>,
    port_override: Option<u16>,
    allow_lan_override: Option<bool>,
    static_dir: Option<PathBuf>,
) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("初始化运行时失败: {e}"))?;

    let (status, bootstrap_key) = rt.block_on(async {
        let (_dir, mut settings, _pool) = service.load_state().await?;
        let mut changed = false;
        if let Some(p) = port_override {
            settings.web_server.port = p;
            changed = true;
        }
        if let Some(ref host) = host_override {
            let ip = parse_bind_ip(host)
                .ok_or_else(|| format!("无效的监听地址: {host}"))?;
            settings.web_server.bind_host = ip.to_string();
            settings.web_server.allow_lan = allow_lan_override.unwrap_or(!ip.is_loopback());
            settings.web_server.require_auth = true;
            changed = true;
        } else if let Some(lan) = allow_lan_override {
            settings.web_server.allow_lan = lan;
            settings.web_server.bind_host = default_bind_host(lan).to_string();
            settings.web_server.require_auth = true;
            changed = true;
        }
        if changed {
            service
                .update_web_server_config(settings.web_server.clone(), None)
                .await?;
        }
        let bootstrap_key = if service.sessions.device_count().await == 0 {
            let created = service
                .create_web_device(Some("Initial CLI Device".to_string()))
                .await?;
            Some(created.device_key)
        } else {
            None
        };
        let status = start_embedded_web_server(service.clone(), static_dir.clone()).await?;
        Ok::<_, String>((status, bootstrap_key))
    })?;

    println!(
        "Antigravity Hub HTTP server listening on {}:{} (auth required: {})",
        status.bind_host, status.port, status.require_auth
    );
    if let Some(ref local) = status.local_url {
        println!("  Local URL: {local}");
    }
    if let Some(ref lan) = status.lan_url {
        println!("  LAN URL:   {lan}");
    }
    if let Some(key) = bootstrap_key {
        println!("  Initial Device Key (shown once): {key}");
    } else {
        println!(
            "  Authorized Devices: {} (run with --issue-device-key [name] or use Desktop Settings to add a device)",
            status.devices.len()
        );
    }

    // Keep headless server alive until process signal.
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

fn run_server_loop(
    service: AppService,
    server: Arc<Server>,
    static_dir: Option<PathBuf>,
) -> Result<(), String> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("初始化 Tokio 运行时失败: {e}"))?;

    let handle = rt.handle().clone();
    for req in server.incoming_requests() {
        let svc = service.clone();
        let static_dir_cloned = static_dir.clone();
        handle.spawn(async move {
            let method = req.method().clone();
            let url_path = req.url().split('?').next().unwrap_or("/").to_string();
            let remote_ip = req
                .remote_addr()
                .map(|a| a.ip().to_string())
                .unwrap_or_default();
            let user_agent = extract_header(&req, "User-Agent").unwrap_or_default();

            if url_path.starts_with("/api/") {
                let origin = match validate_api_origin(&req) {
                    Ok(origin) => origin,
                    Err(error) => {
                        respond_json(req, Err(error)).await;
                        return;
                    }
                };
                let host = extract_header(&req, "Host").unwrap_or_default();
                let cookie_token = extract_session_cookie(&req, &host, origin.as_deref());
                let bearer_token = extract_bearer_token(&req);
                if method != Method::Get && method != Method::Head
                    && origin.is_none() && bearer_token.is_none() && cookie_token.is_some()
                {
                    respond_json(req, Err(ServiceError::forbidden("无法验证浏览器请求来源"))).await;
                    return;
                }
                // Require the legacy bearer specifically for migration. Other routes use
                // the browser cookie when present and fall back to a legacy bearer.
                let current_token = if url_path == "/api/auth/session" {
                    bearer_token
                } else {
                    cookie_token.or(bearer_token)
                };
                let max_body_bytes = if url_path.starts_with("/api/auth/") {
                    8 * 1024
                } else {
                    MAX_API_BODY_BYTES
                };
                let Ok((req, body)) = tokio::task::spawn_blocking(move || {
                    let mut req = req;
                    let body = read_api_body(&mut req, max_body_bytes);
                    (req, body)
                })
                .await
                else {
                    return;
                };
                let body = match body {
                    Ok(body) => body,
                    Err(err) => {
                        respond_json(req, Err(err)).await;
                        return;
                    }
                };

                if method == Method::Get && url_path == "/api/events" {
                    respond_sse_events(
                        &svc,
                        req,
                        current_token.as_deref(),
                        &remote_ip,
                        &user_agent,
                    )
                    .await;
                    return;
                }

                if method == Method::Post
                    && matches!(
                        url_path.as_str(),
                        "/api/accounts/refresh-batch" | "/api/accounts/refresh-on-enter"
                    )
                    && req.http_version() == &(1, 1)
                    && extract_header(&req, "Accept").as_deref() == Some(NDJSON)
                {
                    respond_batch_refresh_stream(
                        &svc,
                        req,
                        &body,
                        current_token.as_deref(),
                        &remote_ip,
                        &user_agent,
                        url_path == "/api/accounts/refresh-on-enter",
                    ).await;
                    return;
                }

                let mut res_json: Result<Value, ServiceError> = handle_api(
                    &svc,
                    ApiRequestContext {
                        method,
                        path: &url_path,
                        body: &body,
                        bearer_token: current_token.as_deref(),
                        remote_ip: &remote_ip,
                        user_agent: &user_agent,
                        origin: origin.as_deref(),
                    },
                )
                .await;

                let cookie_origin = origin.as_deref().and_then(|origin| url::Url::parse(origin).ok());
                let cookie = if let (Some(origin), Ok(value)) = (cookie_origin, res_json.as_mut()) {
                    let secure = origin.scheme() == "https";
                    let port = origin.port_or_known_default().unwrap_or(80);
                    match url_path.as_str() {
                        "/api/auth/login" | "/api/auth/session" | "/api/auth/pair/redeem" => value
                            .as_object_mut()
                            .and_then(|fields| fields.remove("sessionToken"))
                            .and_then(|token| token.as_str().map(|token| session_cookie(token, port, secure, false))),
                        "/api/auth/logout" => Some(session_cookie("", port, secure, true)),
                        _ => None,
                    }
                } else {
                    None
                };
                respond_json_with_cookie(req, res_json, cookie).await;
                return;
            }

            let resolver: Option<AssetResolverFn> = svc.web_manager.get_asset_resolver().await;
            let resp = serve_static_any(resolver.as_ref(), static_dir_cloned.as_deref(), &url_path)
                .unwrap_or_else(|| {
                    Response::from_string("Not Found").with_status_code(StatusCode(404))
                });
            let _ = tokio::task::spawn_blocking(move || {
                let _ = req.respond(resp);
            })
            .await;
        });
    }

    Ok(())
}

fn read_api_body(req: &mut Request, max_bytes: u64) -> Result<String, ServiceError> {
    let mut bytes = Vec::new();
    req.as_reader()
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ServiceError::bad_request("无法读取请求内容"))?;
    if bytes.len() as u64 > max_bytes {
        return Err(ServiceError::payload_too_large("请求内容超过允许大小"));
    }
    String::from_utf8(bytes).map_err(|_| ServiceError::bad_request("请求内容须使用 UTF-8"))
}

async fn respond_json(req: Request, result: Result<Value, ServiceError>) {
    respond_json_with_cookie(req, result, None).await;
}

async fn respond_json_with_cookie(
    req: Request,
    result: Result<Value, ServiceError>,
    cookie: Option<String>,
) {
    let (code, body) = match result {
        Ok(val) => (200, val),
        Err(err) => (err.status, json!({ "error": err.message })),
    };
    let _ = tokio::task::spawn_blocking(move || {
        let mut response = Response::from_string(body.to_string())
            .with_status_code(StatusCode(code))
            .with_header(json_header())
            .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
            .with_header(Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap());
        if code == 429 {
            response.add_header(Header::from_bytes("Retry-After", "60").unwrap());
        }
        if let Some(cookie) = cookie {
            if let Ok(header) = Header::from_bytes("Set-Cookie", cookie.as_bytes()) {
                response.add_header(header);
            }
        }
        let _ = req.respond(response);
    })
    .await;
}

async fn respond_batch_refresh_stream(
    service: &AppService,
    req: Request,
    body: &str,
    bearer_token: Option<&str>,
    remote_ip: &str,
    user_agent: &str,
    on_enter: bool,
) {
    if let Err(err) = service
        .validate_http_auth(bearer_token, remote_ip, user_agent)
        .await
    {
        respond_json(req, Err(err)).await;
        return;
    }
    let input: BatchRefreshReq = match serde_json::from_str(body) {
        Ok(input) => input,
        Err(e) => {
            respond_json(req, Err(ServiceError::bad_request(format!("参数解析失败: {e}")))).await;
            return;
        }
    };

    let (send, receive) = std::sync::mpsc::channel();
    let writer = tokio::task::spawn_blocking(move || write_batch_refresh_stream(req, receive));
    let on_progress = |event| {
        let _ = send.send(BatchRefreshFrame::Progress(Box::new(event)));
    };
    let result = if on_enter {
        service.refresh_quota_on_enter(on_progress).await
    } else {
        service.refresh_batch_quota(input.account_ids.unwrap_or_default(), on_progress).await
    };
    let _ = send.send(match result {
        Ok(result) => BatchRefreshFrame::Result(result),
        Err(error) => BatchRefreshFrame::Error(error),
    });
    drop(send);
    let _ = writer.await;
}

fn write_batch_refresh_stream(
    req: Request,
    frames: std::sync::mpsc::Receiver<BatchRefreshFrame>,
) -> std::io::Result<()> {
    // tiny_http buffers its normal responses. Flush each chunk so a browser can render
    // a small progress frame before the next CLI process finishes.
    let mut writer = req.into_writer();
    write!(
        writer,
        "HTTP/1.1 200 OK\r\nContent-Type: {NDJSON}; charset=utf-8\r\nCache-Control: no-store\r\nTransfer-Encoding: chunked\r\n\r\n"
    )?;
    writer.flush()?;
    for frame in frames {
        let mut line = serde_json::to_vec(&frame)?;
        line.push(b'\n');
        write!(writer, "{:X}\r\n", line.len())?;
        writer.write_all(&line)?;
        writer.write_all(b"\r\n")?;
        writer.flush()?;
    }
    writer.write_all(b"0\r\n\r\n")?;
    writer.flush()
}

enum SseFrame {
    Event(Box<HubEvent>),
    Ping,
}

async fn respond_sse_events(
    service: &AppService,
    req: Request,
    bearer_token: Option<&str>,
    remote_ip: &str,
    user_agent: &str,
) {
    if let Err(err) = service
        .validate_http_auth(bearer_token, remote_ip, user_agent)
        .await
    {
        respond_json(req, Err(err)).await;
        return;
    }

    let mut rx = service.subscribe_events();
    let mut shutdown_rx = service.web_manager.subscribe_shutdown();
    let initial_job = service.current_quota_job();
    let initial_probe_job = service.current_probe_job();
    let initial_single_quotas = service.active_single_quotas();
    let initial_single_probes = service.active_single_probes();
    let use_chunked = req.http_version() == &(1, 1);

    let (send, receive) = std::sync::mpsc::channel::<SseFrame>();
    let writer =
        tokio::task::spawn_blocking(move || write_sse_stream(req, receive, use_chunked));

    if !initial_job.running
        && !initial_probe_job.running
        && initial_single_quotas.is_empty()
        && initial_single_probes.is_empty()
    {
        if send.send(SseFrame::Ping).is_err() {
            return;
        }
    } else {
        if initial_job.running
            && send
                .send(SseFrame::Event(Box::new(HubEvent::QuotaStarted(initial_job))))
                .is_err()
        {
            return;
        }
        if initial_probe_job.running
            && send
                .send(SseFrame::Event(Box::new(HubEvent::ProbeStarted(
                    initial_probe_job,
                ))))
                .is_err()
        {
            return;
        }
        for (account_id, status) in initial_single_quotas {
            let phase = match status {
                QuotaAccountProgressStatus::Models => QuotaRefreshPhase::Models,
                _ => QuotaRefreshPhase::Usage,
            };
            let ev = HubEvent::QuotaProgress(QuotaProgressPayload {
                job_id: 0,
                scope: QuotaJobScope::Single,
                elapsed_ms: None,
                progress: BatchRefreshProgressEvent {
                    current: 1,
                    total: 1,
                    account_id,
                    state: BatchRefreshState::Running { phase },
                },
            });
            if send.send(SseFrame::Event(Box::new(ev))).is_err() {
                return;
            }
        }
        for (account_id, status) in initial_single_probes {
            if status == ProbeAccountProgressStatus::Probing {
                let ev = HubEvent::ProbeProgress(Box::new(ProbeProgressPayload {
                    job_id: 0,
                    model: String::new(),
                    current: 1,
                    total: 1,
                    account_id,
                    status,
                    elapsed_ms: None,
                    probe: None,
                    account: None,
                }));
                if send.send(SseFrame::Event(Box::new(ev))).is_err() {
                    return;
                }
            }
        }
    }

    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                let _ = changed;
                break;
            }
            recv = tokio::time::timeout(std::time::Duration::from_secs(15), rx.recv()) => {
                match recv {
                    Ok(Ok(event)) => {
                        if send.send(SseFrame::Event(Box::new(event))).is_err() {
                            break;
                        }
                    }
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                        if send.send(SseFrame::Event(Box::new(HubEvent::StateChanged(
                            StateChangedPayload {
                                reason: "resync".to_string(),
                            },
                        )))).is_err() {
                            break;
                        }
                    }
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => break,
                    Err(_) => {
                        if send.send(SseFrame::Ping).is_err() {
                            break;
                        }
                    }
                }
            }
        }
    }
    drop(send);
    let _ = writer.await;
}

fn write_sse_stream(
    req: Request,
    frames: std::sync::mpsc::Receiver<SseFrame>,
    use_chunked: bool,
) -> std::io::Result<()> {
    let mut writer = req.into_writer();
    if use_chunked {
        write!(
            writer,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-transform\r\nX-Accel-Buffering: no\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n"
        )?;
    } else {
        write!(
            writer,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-transform\r\nX-Accel-Buffering: no\r\nConnection: close\r\n\r\n"
        )?;
    }
    let write_payload =
        |writer: &mut Box<dyn Write + Send>, payload: &[u8]| -> std::io::Result<()> {
            if use_chunked {
                write!(writer, "{:X}\r\n", payload.len())?;
                writer.write_all(payload)?;
                writer.write_all(b"\r\n")?;
            } else {
                writer.write_all(payload)?;
            }
            writer.flush()
        };

    write_payload(&mut writer, b": connected\n\n")?;
    for frame in frames {
        match frame {
            SseFrame::Ping => {
                write_payload(&mut writer, b": ping\n\n")?;
            }
            SseFrame::Event(event) => {
                let json = serde_json::to_string(&event).map_err(std::io::Error::other)?;
                let msg = format!("event: hub\ndata: {json}\n\n");
                write_payload(&mut writer, msg.as_bytes())?;
            }
        }
    }
    if use_chunked {
        writer.write_all(b"0\r\n\r\n")?;
        writer.flush()?;
    }
    Ok(())
}

fn extract_header(req: &Request, name: &str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().trim().to_string())
}

fn parse_request_host(scheme: &str, host: &str) -> Option<url::Url> {
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || "/\\@,?#".contains(c)) {
        return None;
    }
    url::Url::parse(&format!("{scheme}://{host}/")).ok()
}

fn validate_api_origin(req: &Request) -> Result<Option<String>, ServiceError> {
    let invalid = || ServiceError::forbidden("此接口仅接受同源请求");
    if extract_header(req, "Sec-Fetch-Site").is_some_and(|site| site != "same-origin" && site != "none") {
        return Err(invalid());
    }
    let Some(origin) = extract_header(req, "Origin") else {
        return Ok(None);
    };
    let normalized = crate::web_server::normalize_web_origin(&origin).ok_or_else(invalid)?;
    let url = url::Url::parse(&normalized).map_err(|_| invalid())?;
    let host = extract_header(req, "Host")
        .and_then(|host| parse_request_host(url.scheme(), &host))
        .ok_or_else(invalid)?;
    if host.origin() != url.origin() {
        return Err(invalid());
    }
    Ok(Some(normalized))
}

fn session_cookie_name(port: u16, secure: bool) -> String {
    // Cookies are scoped to a hostname, while the browser's origin also includes the port.
    if secure {
        format!("__Host-ah_session_{port}")
    } else {
        format!("ah_session_{port}")
    }
}

fn session_cookie(token: &str, port: u16, secure: bool, clear: bool) -> String {
    let name = session_cookie_name(port, secure);
    let age = if clear { 0 } else { SESSION_MAX_AGE };
    let attributes = if secure { "Path=/; Secure" } else { "Path=/api/" };
    format!("{name}={token}; HttpOnly; SameSite=Strict; Max-Age={age}; {attributes}")
}

fn extract_session_cookie(req: &Request, host: &str, origin: Option<&str>) -> Option<String> {
    let cookies = extract_header(req, "Cookie")?;
    for secure in [true, false] {
        let scheme = if secure { "https" } else { "http" };
        if origin.is_some_and(|value| value.split_once("://").map(|(head, _)| head) != Some(scheme)) {
            continue;
        }
        let Some(port) = parse_request_host(scheme, host).and_then(|url| url.port_or_known_default())
        else {
            continue;
        };
        let expected_name = session_cookie_name(port, secure);
        let token = cookies.split(';').filter_map(|cookie| cookie.trim().split_once('='))
            .find_map(|(name, token)| (name == expected_name).then_some(token));
        if let Some(token) = token.filter(|token| is_device_session_token(token)) {
            return Some(token.to_string());
        }
    }
    None
}

fn extract_bearer_token(req: &Request) -> Option<String> {
    let auth = extract_header(req, "Authorization")?;
    let trimmed = auth.trim();
    if let Some(rest) = trimmed
        .strip_prefix("Bearer ")
        .or_else(|| trimmed.strip_prefix("bearer "))
    {
        let tok = rest.trim();
        if !tok.is_empty() {
            return Some(tok.to_string());
        }
    }
    None
}

struct ApiRequestContext<'a> {
    method: Method,
    path: &'a str,
    body: &'a str,
    bearer_token: Option<&'a str>,
    remote_ip: &'a str,
    user_agent: &'a str,
    origin: Option<&'a str>,
}

async fn handle_api(
    service: &AppService,
    ctx: ApiRequestContext<'_>,
) -> Result<Value, ServiceError> {
    let ApiRequestContext {
        method,
        path,
        body,
        bearer_token,
        remote_ip,
        user_agent,
        origin,
    } = ctx;
    // Public auth & health routes (do not leak secrets)
    match (method.clone(), path) {
        (Method::Get, "/api/health") => {
            return Ok(json!({ "ok": true, "app": "Antigravity Hub" }));
        }
        (Method::Get, "/api/auth/status") => {
            let res = service
                .auth_status(bearer_token, remote_ip, user_agent)
                .await?;
            return serde_json::to_value(res).map_err(|e| ServiceError::internal(e.to_string()));
        }
        (Method::Post, "/api/auth/login") => {
            let input: AuthLoginReq = serde_json::from_str(body)
                .map_err(|e| ServiceError::bad_request(format!("参数解析失败: {e}")))?;
            let key = input
                .device_key
                .or(input.access_key)
                .unwrap_or_default();
            let res = service
                .auth_login(
                    &key,
                    remote_ip.to_string(),
                    user_agent.to_string(),
                )
                .await?;
            return serde_json::to_value(res).map_err(|e| ServiceError::internal(e.to_string()));
        }
        (Method::Post, "/api/auth/session") => {
            if origin.is_none() {
                return Err(ServiceError::forbidden("无法验证浏览器请求来源"));
            }
            let token = bearer_token
                .ok_or_else(|| ServiceError::unauthorized("设备会话无效"))?;
            if !service.sessions.has_session(token).await {
                return Err(ServiceError::unauthorized("设备会话无效"));
            }
            return Ok(json!({ "ok": true, "sessionToken": token }));
        }
        (Method::Post, "/api/auth/pair") => {
            let token = bearer_token
                .ok_or_else(|| ServiceError::unauthorized("请先登录此浏览器"))?;
            let input: PairingReq = serde_json::from_str(body)
                .map_err(|_| ServiceError::bad_request("配对参数不正确"))?;
            let result = service
                .issue_web_pairing(Some(token), None, &input.target_origin)
                .await?;
            return serde_json::to_value(result).map_err(|e| ServiceError::internal(e.to_string()));
        }
        (Method::Post, "/api/auth/pair/redeem") => {
            let origin = origin.ok_or_else(|| ServiceError::forbidden("无法验证配对地址"))?;
            let input: RedeemPairingReq = serde_json::from_str(body)
                .map_err(|_| ServiceError::bad_request("配对参数不正确"))?;
            let result = service
                .redeem_web_pairing(
                    &input.ticket,
                    origin,
                    remote_ip.to_string(),
                    user_agent.to_string(),
                )
                .await?;
            return serde_json::to_value(result).map_err(|e| ServiceError::internal(e.to_string()));
        }
        (Method::Post, "/api/auth/logout") => {
            let revoked = service
                .auth_logout(bearer_token)
                .await
                .map_err(ServiceError::internal)?;
            return Ok(json!({ "ok": true, "revoked": revoked }));
        }
        _ => {}
    }

    // All remaining /api/* endpoints enforce per-device session or key auth
    let current_token = service
        .validate_http_auth(bearer_token, remote_ip, user_agent)
        .await?;

    if method == Method::Post
        && matches!(
            path,
            "/api/web-server/rotate-key"
                | "/api/web-server/devices/create"
                | "/api/web-server/devices/rotate"
                | "/api/web-server/devices/rename"
                | "/api/web-server/revoke-device"
                | "/api/web-server/revoke-all"
        )
    {
        return Err(ServiceError::forbidden("请在 Hub 桌面端管理授权设备与密钥"));
    }

    handle_authenticated_api(service, method, path, body, current_token.as_deref())
        .await
        .map_err(ServiceError::bad_request)
}

async fn handle_authenticated_api(
    service: &AppService,
    method: Method,
    path: &str,
    body: &str,
    current_token: Option<&str>,
) -> Result<Value, String> {
    match (method, path) {
        (Method::Get, "/api/dashboard") => {
            let dash = service.get_dashboard_for_token(current_token).await?;
            serde_json::to_value(dash).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/settings") => {
            let input: UpdateSettingsInput =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            if input.data_dir.is_some()
                || input.agy_binary_path.is_some()
                || input.t3_dir.is_some()
                || input.default_oauth_client_id.is_some()
                || input.default_oauth_client_secret.is_some()
                || input.clear_default_oauth_client_secret == Some(true)
                || input.toggle_shortcut.is_some()
                || input.auto_resolve_shortcut_conflict.is_some()
            {
                return Err("本机路径、OAuth 客户端和桌面快捷键由桌面端管理".to_string());
            }
            let updated = service.update_settings(input).await?;
            serde_json::to_value(updated).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/settings/discover-oauth") => {
            let updated = service.discover_oauth_defaults().await?;
            serde_json::to_value(updated).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/settings/sync-from-t3") => {
            let res = service.sync_defaults_from_t3().await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/import/from-t3") => {
            let res = service.import_from_t3().await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/batch") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct BatchReq {
                ids: Vec<String>,
                action: String,
                also_remove_from_t3: Option<bool>,
            }
            let input: BatchReq =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service
                .batch_account_action(
                    input.ids,
                    &input.action,
                    input.also_remove_from_t3.unwrap_or(false),
                )
                .await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/import/preview") => {
            let input: ImportReq =
                serde_json::from_str(body).map_err(|_| "导入参数无效".to_string())?;
            let res = service
                .preview_import_payload(
                    input.raw_json.as_deref(),
                    input.raw_json_files.as_deref(),
                    input.explicit_format,
                    input.strategy.unwrap_or(DedupeStrategy::Merge),
                )
                .await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/import/apply") => {
            let input: ImportReq =
                serde_json::from_str(body).map_err(|_| "导入参数无效".to_string())?;
            let res = service
                .apply_import_payload(
                    input.raw_json.as_deref(),
                    input.raw_json_files.as_deref(),
                    input.explicit_format,
                    input.strategy.unwrap_or(DedupeStrategy::Merge),
                )
                .await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/export") => {
            let input: ExportReq =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service
                .export_pool(
                    input.account_ids,
                    input.format,
                    input.include_secrets,
                    input.confirmed_secret_export,
                )
                .await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/resolve-rt") => {
            let input: ResolveRtInput =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service.resolve_rt_account(input).await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/login/start") => {
            let input: StartOfficialLoginInput =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service.start_official_login(input).await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/login/complete") => {
            let input: CompleteOfficialLoginInput =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service.complete_official_login(input).await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/login/cancel") => {
            let input: CancelOfficialLoginInput =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let cancelled = service.cancel_official_login(&input.session_id).await?;
            Ok(json!({ "ok": true, "cancelled": cancelled }))
        }
        (Method::Post, "/api/accounts/add") => {
            let input: AddManualAccountInput =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service.add_manual_account(input).await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/update") => {
            let input: UpdateAccountInput =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service.update_account(input).await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/delete") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct DelReq {
                id: String,
                also_remove_from_t3: Option<bool>,
            }
            let input: DelReq =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            service
                .delete_account(&input.id, input.also_remove_from_t3.unwrap_or(false))
                .await?;
            Ok(json!({ "ok": true }))
        }
        (Method::Post, "/api/accounts/refresh") => {
            #[derive(Deserialize)]
            struct IdReq {
                id: String,
            }
            let input: IdReq =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service.refresh_single_quota(&input.id).await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/refresh-start") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct StartRefreshReq {
                account_ids: Option<Vec<String>>,
                scope: Option<QuotaJobScope>,
                on_enter: Option<bool>,
            }
            let input: StartRefreshReq = if body.trim().is_empty() {
                StartRefreshReq {
                    account_ids: None,
                    scope: None,
                    on_enter: None,
                }
            } else {
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?
            };
            let scope = input.scope.unwrap_or_else(|| {
                if input.on_enter.unwrap_or(false) {
                    QuotaJobScope::Enter
                } else if input.account_ids.as_ref().is_none_or(Vec::is_empty) {
                    QuotaJobScope::All
                } else {
                    QuotaJobScope::Selected
                }
            });
            let res = service
                .start_quota_refresh(input.account_ids.unwrap_or_default(), scope)
                .await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Get, "/api/accounts/refresh-status") => {
            let job = service.current_quota_job();
            serde_json::to_value(job).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/refresh-batch") => {
            let input: BatchRefreshReq =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service
                .refresh_batch_quota(input.account_ids.unwrap_or_default(), |_| {})
                .await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/refresh-on-enter") => {
            let res = service.refresh_quota_on_enter(|_| {}).await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/probe") => {
            #[derive(Deserialize)]
            struct IdReq {
                id: String,
                model: Option<String>,
                prompt: Option<String>,
            }
            let input: IdReq =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let (account, probe) = service
                .probe_account_manual(&input.id, input.model, input.prompt)
                .await?;
            Ok(json!({ "account": account, "probe": probe }))
        }
        (Method::Post, "/api/accounts/probe-start") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct StartProbeReq {
                account_ids: Option<Vec<String>>,
                model: Option<String>,
                prompt: Option<String>,
            }
            let input: StartProbeReq = if body.trim().is_empty() {
                StartProbeReq {
                    account_ids: None,
                    model: None,
                    prompt: None,
                }
            } else {
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?
            };
            let res = service
                .start_probe_batch(
                    input.account_ids.unwrap_or_default(),
                    input.model,
                    input.prompt,
                )
                .await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Get, "/api/accounts/probe-status") => {
            let job = service.current_probe_job();
            serde_json::to_value(job).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/accounts/set-cli-default") => {
            #[derive(Deserialize)]
            struct IdReq {
                id: String,
            }
            let input: IdReq =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service.set_account_as_cli_default(&input.id, None).await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/t3/sync") => {
            let input: SyncT3Request =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service.sync_account_to_t3(input).await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/t3/apply/preview") => {
            let plan = service.preview_t3_apply().await?;
            serde_json::to_value(plan).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/t3/apply") => {
            let expected: T3ApplyPlan =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let result = service.apply_t3_selection(expected).await?;
            serde_json::to_value(result).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/t3/toggle") => {
            let input: ToggleT3Req =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let (backup_path, enabled_count) = service
                .toggle_t3_enabled(&input.instance_id, input.enabled)
                .await?;
            serde_json::to_value(T3ToggleResponse::new(backup_path, enabled_count))
                .map_err(|e| e.to_string())
        }
        (Method::Post, "/api/t3/remove") => {
            let input: RemoveT3Req =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let (backup_path, enabled_count) = service
                .remove_from_t3(&input.instance_id, input.remove_sandbox_files.unwrap_or(false))
                .await?;
            serde_json::to_value(T3ToggleResponse::new(backup_path, enabled_count))
                .map_err(|e| e.to_string())
        }
        (Method::Get, "/api/web-server/status") => {
            let res = service.get_web_server_status(current_token).await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        (Method::Post, "/api/web-server/config") => {
            let input: WebServerConfig =
                serde_json::from_str(body).map_err(|e| format!("参数解析失败: {e}"))?;
            let res = service.update_web_server_config(input, current_token).await?;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        _ => Err(format!("未知接口路径: {path}")),
    }
}

fn json_header() -> Header {
    Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]).unwrap()
}

fn sanitize_asset_rel(raw_path: &str) -> Option<String> {
    let trimmed = raw_path.trim_start_matches('/');
    if trimmed.is_empty() {
        return Some("index.html".to_string());
    }
    let path = Path::new(trimmed);
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(os) => {
                let s = os.to_string_lossy();
                if s.contains('\\') {
                    return None;
                }
                parts.push(s.to_string());
            }
            _ => return None,
        }
    }
    if parts.is_empty() {
        Some("index.html".to_string())
    } else {
        Some(parts.join("/"))
    }
}

fn content_type_for_path(rel: &str) -> &'static str {
    match Path::new(rel).extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("json") => "application/json; charset=utf-8",
        Some("webmanifest") => "application/manifest+json; charset=utf-8",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

fn serve_static_any(
    resolver: Option<&AssetResolverFn>,
    dist_dir: Option<&Path>,
    raw_path: &str,
) -> Option<Response<std::io::Cursor<Vec<u8>>>> {
    let rel = sanitize_asset_rel(raw_path)?;
    let looks_like_asset = Path::new(&rel).extension().is_some() && rel != "index.html";
    let no_cache = matches!(rel.as_str(), "sw.js" | "manifest.webmanifest");
    let service_worker_allowed = rel == "sw.js";

    let with_static_headers = |mut response: Response<std::io::Cursor<Vec<u8>>>| {
        response.add_header(Header::from_bytes("Referrer-Policy", "no-referrer").unwrap());
        response.add_header(Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap());
        response.add_header(Header::from_bytes("X-Frame-Options", "DENY").unwrap());
        response.add_header(Header::from_bytes(
            "Content-Security-Policy",
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'",
        ).unwrap());
        if no_cache {
            if let Ok(header) = Header::from_bytes(&b"Cache-Control"[..], &b"no-cache"[..]) {
                response.add_header(header);
            }
        }
        if service_worker_allowed {
            if let Ok(header) =
                Header::from_bytes(&b"Service-Worker-Allowed"[..], &b"/"[..])
            {
                response.add_header(header);
            }
        }
        response
    };

    // 1. Try Tauri's embedded asset resolver first (production bundle)
    if let Some(res_fn) = resolver {
        if let Some((bytes, mime)) = res_fn(&rel) {
            let mapped = content_type_for_path(&rel);
            let effective_mime = if mapped != "application/octet-stream" {
                mapped
            } else {
                mime.as_str()
            };
            if let Ok(header) = Header::from_bytes(&b"Content-Type"[..], effective_mime.as_bytes()) {
                return Some(with_static_headers(
                    Response::from_data(bytes).with_header(header),
                ));
            }
        }
        if !looks_like_asset {
            if let Some((bytes, mime)) = res_fn("index.html") {
                if let Ok(header) = Header::from_bytes(&b"Content-Type"[..], mime.as_bytes()) {
                    return Some(with_static_headers(Response::from_data(bytes).with_header(header)));
                }
            }
        }
    }

    // 2. Fallback to built dist directory on disk (`--serve` / `dev`)
    if let Some(dir) = dist_dir {
        let candidate = dir.join(&rel);
        let target = if candidate.is_file() {
            Some(candidate)
        } else if !looks_like_asset {
            let idx = dir.join("index.html");
            idx.is_file().then_some(idx)
        } else {
            None
        };
        if let Some(file_path) = target {
            if let Ok(bytes) = fs::read(&file_path) {
                let mime = content_type_for_path(&file_path.to_string_lossy());
                if let Ok(header) = Header::from_bytes(&b"Content-Type"[..], mime.as_bytes()) {
                    return Some(with_static_headers(
                        Response::from_data(bytes).with_header(header),
                    ));
                }
            }
        }
    }

    None
}

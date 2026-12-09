use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use serde_json::{json, Value};
use t3_antigravity_manager_lib::{
    fs_safe::write_json_atomic_0600,
    http_bridge::{start_embedded_web_server, stop_embedded_web_server},
    services::AppService,
};

struct Reply {
    status: u16,
    headers: String,
    body: Value,
}

impl Reply {
    fn cookie(&self) -> &str {
        self.headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("set-cookie")
                    .then(|| value.trim())
            })
            .expect("session cookie")
    }
}

fn request(
    port: u16,
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> Reply {
    let method = if body.is_some() { "POST" } else { "GET" };
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (key, value) in headers {
        request.push_str(&format!("{key}: {value}\r\n"));
    }
    if let Some(body) = body {
        let body = body.to_string();
        request.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
    } else {
        request.push_str("\r\n");
    }
    let mut conn = TcpStream::connect(("127.0.0.1", port)).unwrap();
    conn.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
    conn.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    conn.read_to_string(&mut response).unwrap();
    let (headers, content) = response.split_once("\r\n\r\n").unwrap();
    Reply {
        status: headers.split_whitespace().nth(1).unwrap().parse().unwrap(),
        headers: headers.to_string(),
        body: serde_json::from_str(content).unwrap(),
    }
}

#[tokio::test]
async fn browser_sessions_and_pairing_are_persistent_per_device_and_origin_bound() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("data");
    let port = TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    write_json_atomic_0600(
        &data_dir.join("settings.json"),
        &json!({
            "dataDir": data_dir,
            "agyBinaryPath": temp.path().join("mock-agy"),
            "t3Dir": temp.path().join("t3"),
            "staggerDelayMs": 500,
            "autoRefreshOnEnter": false,
            "globalProxy": {"proxyUrl": "", "noProxy": ""},
            "webServer": {"port": port, "allowLan": false, "bindHost": "127.0.0.1"}
        }),
    )
    .unwrap();
    let service = AppService::new(Some(data_dir.clone())).with_cli_home(temp.path().join("cli"));
    let created = service
        .create_web_device(Some("Fixture PWA".to_string()))
        .await
        .unwrap();
    let other_device = service
        .create_web_device(Some("Second Device".to_string()))
        .await
        .unwrap();
    let key = created.device_key;
    assert!(key.starts_with("ahd_"));
    start_embedded_web_server(service.clone(), None)
        .await
        .unwrap();

    let local = format!("127.0.0.1:{port}");
    let local_origin = format!("http://{local}");
    let alias = format!("localhost:{port}");
    let alias_origin = format!("http://{alias}");
    let login_body = json!({ "deviceKey": key });
    let login = request(
        port,
        &local,
        "/api/auth/login",
        &[("Origin", &local_origin)],
        Some(login_body.clone()),
    );
    assert_eq!(login.status, 200);
    assert!(login.body.get("sessionToken").is_none());
    assert_eq!(login.body["deviceId"], created.device.device_id);
    assert_eq!(login.body["deviceName"], "Fixture PWA");
    assert!(login.cookie().starts_with(&format!("ah_session_{port}=")));
    assert!(login.cookie().contains("HttpOnly; SameSite=Strict"));
    assert!(login.cookie().contains("Path=/api/"));
    let local_cookie = login.cookie().split(';').next().unwrap();
    let raw_session = local_cookie.split_once('=').unwrap().1;
    let on_disk = std::fs::read_to_string(data_dir.join("sessions.json")).unwrap();
    assert!(on_disk.contains("sha256:"));
    assert!(!on_disk.contains(raw_session));
    assert!(!on_disk.contains(&key));
    let reopened = AppService::new(Some(data_dir.clone()));
    assert!(
        reopened
            .auth_status(Some(raw_session), "127.0.0.1", "fixture")
            .await
            .unwrap()
            .authenticated
    );

    let pair_payload = json!({"targetOrigin": alias_origin});
    let local_headers = [("Origin", local_origin.as_str()), ("Cookie", local_cookie)];
    let attempted = request(
        port,
        &local,
        "/api/auth/pair",
        &[
            ("Origin", &local_origin),
            ("Authorization", &format!("Bearer {key}")),
        ],
        Some(pair_payload.clone()),
    );
    assert_eq!(attempted.status, 401);
    let bad_target = request(
        port,
        &local,
        "/api/auth/pair",
        &local_headers,
        Some(json!({"targetOrigin":"https://example.com"})),
    );
    assert_eq!(bad_target.status, 400);
    let wrong_browser_origin = request(
        port,
        &local,
        "/api/auth/pair",
        &[("Origin", &alias_origin), ("Cookie", local_cookie)],
        Some(pair_payload.clone()),
    );
    assert_eq!(wrong_browser_origin.status, 403);
    let cross_site = request(
        port,
        &local,
        "/api/auth/pair",
        &[
            ("Origin", &local_origin),
            ("Cookie", local_cookie),
            ("Sec-Fetch-Site", "cross-site"),
        ],
        Some(pair_payload.clone()),
    );
    assert_eq!(cross_site.status, 403);

    let issue = request(
        port,
        &local,
        "/api/auth/pair",
        &local_headers,
        Some(pair_payload.clone()),
    );
    assert_eq!(issue.status, 200);
    assert_eq!(issue.body["expiresInSeconds"], 120);
    let redeem_payload = json!({"ticket": issue.body["ticket"]});
    let alias_headers = [("Origin", alias_origin.as_str())];
    let wrong_address = request(
        port,
        &local,
        "/api/auth/pair/redeem",
        &local_headers,
        Some(redeem_payload.clone()),
    );
    assert_eq!(wrong_address.status, 401);
    let redeem = request(
        port,
        &alias,
        "/api/auth/pair/redeem",
        &alias_headers,
        Some(redeem_payload.clone()),
    );
    assert_eq!(redeem.status, 200);
    assert!(redeem.body.get("sessionToken").is_none());
    // Pairing attaches a second origin cookie to the SAME device without duplicating device records.
    assert_eq!(redeem.body["deviceId"], created.device.device_id);
    assert_eq!(
        service.get_web_server_status(None).await.unwrap().devices.len(),
        2
    );
    let paired_device = service
        .get_web_server_status(None)
        .await
        .unwrap()
        .devices
        .into_iter()
        .find(|d| d.device_id == created.device.device_id)
        .unwrap();
    assert_eq!(paired_device.active_sessions, 2);

    let alias_cookie = redeem.cookie().split(';').next().unwrap();
    let replay = request(
        port,
        &alias,
        "/api/auth/pair/redeem",
        &alias_headers,
        Some(redeem_payload),
    );
    assert_eq!(replay.status, 401);
    let alias_status = request(
        port,
        &alias,
        "/api/auth/status",
        &[("Cookie", alias_cookie)],
        None,
    );
    assert_eq!(alias_status.body["authenticated"], true);
    assert_eq!(alias_status.body["deviceName"], "Fixture PWA");

    let issued_before_logout = request(
        port,
        &local,
        "/api/auth/pair",
        &local_headers,
        Some(pair_payload),
    );
    assert_eq!(issued_before_logout.status, 200);
    let unverified_logout = request(
        port,
        &local,
        "/api/auth/logout",
        &[("Cookie", local_cookie)],
        Some(json!({})),
    );
    assert_eq!(unverified_logout.status, 403);
    let logout = request(
        port,
        &local,
        "/api/auth/logout",
        &local_headers,
        Some(json!({})),
    );
    assert_eq!(logout.status, 200);
    assert!(logout.cookie().contains("Max-Age=0"));
    let revoked_ticket = request(
        port,
        &alias,
        "/api/auth/pair/redeem",
        &alias_headers,
        Some(json!({
            "ticket": issued_before_logout.body["ticket"]
        })),
    );
    assert_eq!(revoked_ticket.status, 401);

    // Signing out one origin cookie keeps the device's other origin cookie and its device key intact.
    let alias_still_active = request(
        port,
        &alias,
        "/api/auth/status",
        &[("Cookie", alias_cookie)],
        None,
    );
    assert_eq!(alias_still_active.body["authenticated"], true);

    // A trusted HTTPS reverse proxy forwards the public Host and Origin unchanged.
    let proxied_host = "hub.example.test";
    let https_origin = "https://hub.example.test";
    let secure_login = request(
        port,
        proxied_host,
        "/api/auth/login",
        &[("Origin", https_origin)],
        Some(login_body.clone()),
    );
    assert_eq!(secure_login.status, 200);
    assert!(secure_login.cookie().starts_with("__Host-ah_session_443="));
    assert!(secure_login.cookie().ends_with("Path=/; Secure"));
    let secure_cookie = secure_login.cookie().split(';').next().unwrap();
    let secure_status = request(
        port,
        proxied_host,
        "/api/auth/status",
        &[("Cookie", secure_cookie)],
        None,
    );
    assert_eq!(secure_status.body["authenticated"], true);
    let secure_logout = request(
        port,
        proxied_host,
        "/api/auth/logout",
        &[("Origin", https_origin), ("Cookie", secure_cookie)],
        Some(json!({})),
    );
    assert!(secure_logout
        .cookie()
        .starts_with("__Host-ah_session_443=;"));
    assert!(secure_logout.cookie().contains("Max-Age=0"));

    let cli = request(port, &local, "/api/auth/login", &[], Some(login_body));
    let legacy_token = cli.body["sessionToken"].as_str().unwrap();
    let migration = request(
        port,
        &local,
        "/api/auth/session",
        &[
            ("Origin", &local_origin),
            ("Authorization", &format!("Bearer {legacy_token}")),
        ],
        Some(json!({})),
    );
    assert_eq!(migration.status, 200);
    assert!(migration.body.get("sessionToken").is_none());
    assert_eq!(
        migration
            .cookie()
            .split(';')
            .next()
            .unwrap()
            .split_once('=')
            .unwrap()
            .1,
        legacy_token
    );

    // Desktop pairing for Device A is invalidated when Device A rotates its key,
    // while Device B's pairing ticket remains completely unaffected.
    let desktop_a = service
        .issue_web_pairing(None, Some(&created.device.device_id), &alias_origin)
        .await
        .unwrap();
    let desktop_b = service
        .issue_web_pairing(None, Some(&other_device.device.device_id), &alias_origin)
        .await
        .unwrap();
    service
        .rotate_web_device_key(&created.device.device_id)
        .await
        .unwrap();
    let rotated_ticket = request(
        port,
        &alias,
        "/api/auth/pair/redeem",
        &alias_headers,
        Some(json!({ "ticket": desktop_a.ticket })),
    );
    assert_eq!(rotated_ticket.status, 401);
    let other_ticket = request(
        port,
        &alias,
        "/api/auth/pair/redeem",
        &alias_headers,
        Some(json!({ "ticket": desktop_b.ticket })),
    );
    assert_eq!(other_ticket.status, 200);
    assert_eq!(other_ticket.body["deviceId"], other_device.device.device_id);

    // Stale browser cookies must not burn the key brute-force budget.
    let stale_session_headers = [("Cookie", local_cookie)];
    for _ in 0..12 {
        let stale = request(
            port,
            &local,
            "/api/auth/status",
            &stale_session_headers,
            None,
        );
        assert_eq!(stale.status, 200);
        assert_eq!(stale.body["authenticated"], false);
    }
    let bad_bearer = [("Authorization", "Bearer fixture-invalid-device-key")];
    let status_attempt = request(port, &local, "/api/auth/status", &bad_bearer, None);
    assert_eq!(status_attempt.status, 200);
    assert_eq!(status_attempt.body["authenticated"], false);
    assert_eq!(
        request(port, &local, "/api/dashboard", &bad_bearer, None).status,
        401
    );
    for _ in 0..8 {
        assert_eq!(
            request(
                port,
                &local,
                "/api/auth/login",
                &[],
                Some(json!({"deviceKey": "wrong-fixture-key"}))
            )
            .status,
            401
        );
    }
    let limited = request(
        port,
        &local,
        "/api/auth/login",
        &[],
        Some(json!({"deviceKey": "wrong-fixture-key"})),
    );
    assert_eq!(limited.status, 429);
    assert_eq!(
        request(port, &local, "/api/dashboard", &bad_bearer, None).status,
        429
    );
    assert_eq!(
        request(port, &local, "/api/auth/status", &bad_bearer, None).status,
        429
    );
    assert!(limited
        .headers
        .to_ascii_lowercase()
        .contains("retry-after: 60"));

    stop_embedded_web_server(&service).await.unwrap();
}

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::path::Path;

use t3_antigravity_manager_lib::agy_runner::{
    build_isolated_cli_env, validate_google_oauth_authorize_url,
};
#[cfg(unix)]
use t3_antigravity_manager_lib::agy_runner::{
    detect_agy_version, execute_manual_probe_for_account, execute_usage_for_account,
};
#[cfg(unix)]
use t3_antigravity_manager_lib::fs_safe::{
    create_timestamped_backup_0600, ensure_dir_0700, write_json_atomic_0600,
};
use t3_antigravity_manager_lib::models::{
    AccountProxyConfig, AccountProxyMode, GlobalProxySettings, WebServerConfig,
};
#[cfg(unix)]
use t3_antigravity_manager_lib::models::{
    canonical_email_key, emails_match, AccountHealthStatus, AccountModelInfo, AccountRecord,
    AccountTier, AppSettings,
};
use t3_antigravity_manager_lib::proxy::{
    mask_proxy_url, normalize_proxy_url, resolve_account_proxy, ResolvedProxy,
};
#[cfg(unix)]
use t3_antigravity_manager_lib::services::{
    AppService, CompleteOfficialLoginInput, StartOfficialLoginInput, UpdateSettingsInput,
};
#[cfg(unix)]
use t3_antigravity_manager_lib::store::load_pool;

#[cfg(unix)]
fn fixture_account() -> AccountRecord {
    serde_json::from_value(serde_json::json!({
        "id": "compliance-fixture-1",
        "email": "compliance@example.com",
        "sourceFormat": "manual",
        "tier": "unknown",
        "healthStatus": "unchecked",
        "oauth": {
            "refreshToken": "1//0example-compliance-refresh"
        },
        "createdAt": "2026-01-01T00:00:00Z",
        "updatedAt": "2026-01-01T00:00:00Z"
    }))
    .unwrap()
}

#[test]
fn web_server_defaults_require_auth_and_bind_lan_port_2520() {
    let cfg = WebServerConfig::default();
    assert_eq!(cfg.bind_host, "0.0.0.0");
    assert_eq!(cfg.port, 2520);
    assert!(cfg.allow_lan);
    assert!(cfg.auto_start);
    assert!(cfg.require_auth);
}

#[test]
fn isolated_cli_env_forces_sandbox_and_file_token_storage() {
    let temp = tempfile::tempdir().unwrap();
    let sandbox = temp.path().join("sandbox-a");
    let proxy = ResolvedProxy {
        proxy_url: Some("http://127.0.0.1:7890".to_string()),
        no_proxy: "localhost,127.0.0.1,::1".to_string(),
        mode_label: "fixture".to_string(),
    };
    let env = build_isolated_cli_env(&sandbox, &proxy);

    assert_eq!(
        env.get("HOME").map(String::as_str),
        Some(sandbox.join("usage-home").to_string_lossy().as_ref())
    );
    assert_eq!(
        env.get("GEMINI_HOME").map(String::as_str),
        Some(sandbox.to_string_lossy().as_ref())
    );
    assert_eq!(
        env.get("ANTIGRAVITY_APP_DATA_DIR").map(String::as_str),
        Some(sandbox.join("antigravity-acp").to_string_lossy().as_ref())
    );
    assert_eq!(env.get("AGY_CLI_FORCE_FILE_TOKEN_STORAGE").map(String::as_str), Some("1"));
    assert_eq!(env.get("AGY_ACP_FORCE_FILE_TOKEN_STORAGE").map(String::as_str), Some("1"));
    assert_eq!(env.get("AGY_CLI_DISABLE_AUTO_UPDATE").map(String::as_str), Some("true"));
    assert_eq!(env.get("HTTPS_PROXY").map(String::as_str), Some("http://127.0.0.1:7890"));
    assert_eq!(env.get("HTTP_PROXY").map(String::as_str), Some("http://127.0.0.1:7890"));
    assert_eq!(env.get("ALL_PROXY").map(String::as_str), Some("http://127.0.0.1:7890"));
    assert_eq!(env.get("NO_PROXY").map(String::as_str), Some("localhost,127.0.0.1,::1"));
    assert!(!env.contains_key("GOOGLE_API_KEY"));
    assert!(!env.contains_key("GOOGLE_APPLICATION_CREDENTIALS"));
}

#[cfg(unix)]
#[test]
fn fs_safe_enforces_0700_dirs_and_0600_atomic_files_and_backups() {
    let temp = tempfile::tempdir().unwrap();
    let secret_dir = temp.path().join("vault");
    ensure_dir_0700(&secret_dir).unwrap();
    assert_eq!(fs::metadata(&secret_dir).unwrap().permissions().mode() & 0o777, 0o700);

    let file = secret_dir.join("pool.json");
    write_json_atomic_0600(&file, &serde_json::json!({"ok": true})).unwrap();
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);

    let backup = create_timestamped_backup_0600(&file).unwrap().unwrap();
    assert_eq!(fs::metadata(&backup).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::read(&backup).unwrap(), fs::read(&file).unwrap());
}

#[cfg(unix)]
#[tokio::test]
async fn agy_cli_commands_enforce_official_flags_sandbox_cwd_and_no_redundant_models_call() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("data");
    let log_file = temp.path().join("invocations.log");
    let mock_agy = temp.path().join("mock-agy");
    fs::write(
        &mock_agy,
        format!(
            r#"#!/bin/sh
printf 'CWD=%s|ARGS=%s|NO_UPD=%s|FILE_TOK=%s|ACP_TOK=%s\n' \
  "$(pwd)" "$*" "$AGY_CLI_DISABLE_AUTO_UPDATE" "$AGY_CLI_FORCE_FILE_TOKEN_STORAGE" "$AGY_ACP_FORCE_FILE_TOKEN_STORAGE" \
  >> "{}"
case "$1" in
  --version)
    echo "agy 1.0.0-fixture"
    ;;
  usage)
    echo '{{"status":"SUCCESS","command":{{"data":{{"groups":[{{"name":"Gemini","buckets":[]}}]}}}}}}'
    ;;
  models)
    printf 'gemini-fixture\tGemini Fixture\n'
    ;;
  -p)
    echo '{{"status":"SUCCESS","response":"OK"}}'
    ;;
  *)
    exit 2
    ;;
esac
"#,
            log_file.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&mock_agy, fs::Permissions::from_mode(0o700)).unwrap();

    let version = detect_agy_version(&mock_agy.to_string_lossy()).await;
    assert_eq!(version.as_deref(), Some("agy 1.0.0-fixture"));

    let settings = AppSettings {
        data_dir: data_dir.display().to_string(),
        agy_binary_path: mock_agy.display().to_string(),
        t3_dir: temp.path().join("t3").display().to_string(),
        stagger_delay_ms: 0,
        quota_concurrency: 3,
        probe_concurrency: 3,
        auto_refresh_on_enter: false,
        auto_refresh_interval_minutes: 15,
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
        web_server: WebServerConfig::default(),
    };

    // Account with cached models (even when tier is Unknown) must NOT trigger a secondary `agy models` call.
    let mut cached = fixture_account();
    cached.tier = AccountTier::Unknown;
    cached.available_models.push(AccountModelInfo {
        id: "gemini-fixture".into(),
        name: "Gemini Fixture".into(),
    });
    execute_usage_for_account(&data_dir, &settings, &mut cached)
        .await
        .unwrap();

    // Manual probe must invoke exact official headless flags.
    execute_manual_probe_for_account(
        &data_dir,
        &settings,
        &mut cached,
        Some("gemini-fixture"),
        Some("ping"),
    )
    .await
    .unwrap();

    let lines: Vec<String> = fs::read_to_string(&log_file)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(lines.len(), 3, "expected exactly --version, usage, and -p probe: {lines:?}");

    assert!(lines[0].contains("ARGS=--version|NO_UPD=true|"));
    let expected_sandbox = Path::new(&data_dir).join("sandboxes").join(&cached.id);
    let expected_sandbox_canon = fs::canonicalize(&expected_sandbox).unwrap();
    assert!(lines[1].contains(&format!("CWD={}|", expected_sandbox_canon.display())));
    assert!(lines[1].contains("ARGS=usage --json|NO_UPD=true|FILE_TOK=1|ACP_TOK=1"));
    assert!(lines[2].contains(&format!("CWD={}|", expected_sandbox_canon.display())));
    assert!(lines[2].contains(
        "ARGS=-p ping --model gemini-fixture --output-format json --disable-slash-commands|NO_UPD=true|FILE_TOK=1|ACP_TOK=1"
    ));
}

#[test]
fn proxy_errors_and_masking_never_leak_credentials_across_invalid_urls() {
    let global = GlobalProxySettings {
        proxy_url: String::new(),
        no_proxy: String::new(),
    };
    let cases = [
        "ftp://leakuser:leakpass@127.0.0.1:21",
        "http://leakuser:leakpass@127.0.0.1",
        "http://leakuser:leakpass@",
        "not a url ://leakuser:leakpass@host:8080",
        "独立代理: http://leakuser:leakpass@127.0.0.1:7890",
    ];
    for raw in cases {
        if let Err(err) = normalize_proxy_url(raw) {
            assert!(!err.contains("leakuser"), "normalize_proxy_url leaked user for {raw}: {err}");
            assert!(!err.contains("leakpass"), "normalize_proxy_url leaked pass for {raw}: {err}");
        }
        let custom = AccountProxyConfig {
            mode: AccountProxyMode::Custom,
            proxy_url: raw.to_string(),
            no_proxy: String::new(),
        };
        if let Err(err) = resolve_account_proxy(&global, &custom) {
            assert!(!err.contains("leakuser"), "resolve_account_proxy leaked user for {raw}: {err}");
            assert!(!err.contains("leakpass"), "resolve_account_proxy leaked pass for {raw}: {err}");
        }
        let masked = mask_proxy_url(raw);
        assert!(!masked.contains("leakuser"), "mask_proxy_url leaked user for {raw}: {masked}");
        assert!(!masked.contains("leakpass"), "mask_proxy_url leaked pass for {raw}: {masked}");
    }
}

#[test]
fn validate_google_oauth_authorize_url_allows_only_official_google_signin() {
    assert!(validate_google_oauth_authorize_url(
        "https://accounts.google.com/o/oauth2/auth?client_id=test&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback"
    )
    .is_ok());
    assert!(validate_google_oauth_authorize_url(
        "https://accounts.google.com/v3/signin/identifier?flowName=GlifWebSignIn"
    )
    .is_ok());

    for bad in [
        "",
        "http://accounts.google.com/o/oauth2/auth",
        "https://evil.example.test/o/oauth2/auth",
        "https://fixture-user@accounts.google.test/o/oauth2/auth",
        "https://accounts.google.com:8443/o/oauth2/auth",
        "https://accounts.google.com/mail/u/0",
        "https://accounts.google.com/o/oauth2/auth\nopen_evil",
    ] {
        assert!(
            validate_google_oauth_authorize_url(bad).is_err(),
            "URL should be rejected: {bad:?}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn official_login_new_account_and_relogin_guards_enforce_sandbox_email_and_sync() {
    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("data");
    let t3_dir = temp.path().join("t3");
    let cli_home = temp.path().join("cli-home");
    let login_log = temp.path().join("login.log");
    let mode_flag = temp.path().join("next-login-email");
    let mock_agy = temp.path().join("mock-agy");
    fs::create_dir_all(t3_dir.join("userdata")).unwrap();
    write_json_atomic_0600(
        &t3_dir.join("userdata").join("settings.json"),
        &serde_json::json!({ "providerInstances": {} }),
    )
    .unwrap();

    fs::write(
        &mock_agy,
        format!(
            r#"#!/bin/sh
if [ "$1" = "acp" ] && [ "$2" = "--login" ]; then
  printf 'LOGIN|CWD=%s|NO_BROWSER=%s|SSH_CONNECTION=%s|FILE_TOK=%s|ACP_TOK=%s|APP_DATA=%s\n' \
    "$(pwd)" "$NO_BROWSER" "$SSH_CONNECTION" "$AGY_CLI_FORCE_FILE_TOKEN_STORAGE" "$AGY_ACP_FORCE_FILE_TOKEN_STORAGE" "$ANTIGRAVITY_APP_DATA_DIR" \
    >> "{log}"
  printf 'Open this link in a browser to log in with Google:\n\n  https://accounts.google.com/o/oauth2/auth?response_type=code&state=fixture\n\nThen paste the authorization code:\n'
  if ! IFS= read -r code; then
    exit 1
  fi
  if [ "$code" = "sleep-forever" ]; then
    sleep 30
    exit 0
  fi
  email="$(cat "{mode_flag}" 2>/dev/null || echo 'fresh@example.com')"
  tok_tag="$(printf '%s' "$email" | tr '@.' '_')"
  mkdir -p "$ANTIGRAVITY_APP_DATA_DIR"
  printf '{{"token":{{"refresh_token":"1//0example-login-%s","access_token":"ya29.example-login","token_type":"Bearer","expiry":"2026-12-31T00:00:00Z"}},"id_token_email":"%s"}}' "$tok_tag" "$email" \
    > "$ANTIGRAVITY_APP_DATA_DIR/antigravity-oauth-token"
  exit 0
fi
if [ "$1" = "usage" ]; then
  email="$(sed -n 's/.*"id_token_email":"\([^"]*\)".*/\1/p' usage-home/.gemini/antigravity-cli/antigravity-oauth-token 2>/dev/null)"
  printf '{{"status":"SUCCESS","command":{{"data":{{"email":"%s","tier":"pro","groups":[{{"name":"Gemini","buckets":[]}}]}}}}}}\n' "$email"
  exit 0
fi
if [ "$1" = "models" ]; then
  printf 'gemini-fixture\tGemini Fixture\n'
  exit 0
fi
exit 1
"#,
            log = login_log.display(),
            mode_flag = mode_flag.display(),
        ),
    )
    .unwrap();
    fs::set_permissions(&mock_agy, fs::Permissions::from_mode(0o700)).unwrap();

    let service = AppService::new(Some(data_dir.clone())).with_cli_home(cli_home.clone());
    service
        .update_settings(UpdateSettingsInput {
            data_dir: Some(data_dir.display().to_string()),
            agy_binary_path: Some(mock_agy.display().to_string()),
            t3_dir: Some(t3_dir.display().to_string()),
            ..Default::default()
        })
        .await
        .unwrap();

    // 1. Add new account via official `agy acp --login`
    fs::write(&mode_flag, "fresh@example.com").unwrap();
    let start = service
        .start_official_login(StartOfficialLoginInput {
            account_id: None,
            proxy: None,
        })
        .await
        .unwrap();
    assert_eq!(start.mode, "new");
    assert!(start.auth_url.starts_with("https://accounts.google.com/o/oauth2/auth"));

    let done = service
        .complete_official_login(CompleteOfficialLoginInput {
            session_id: start.session_id,
            callback_input: "https://antigravity.google/oauth-callback?code=4/0example-code".to_string(),
            alias: None,
            accent_color: None,
            notes: Some("official login note".to_string()),
            locked: None,
            sync_to_t3: Some(true),
        })
        .await
        .unwrap();
    assert_eq!(done.mode, "new");
    assert_eq!(done.account.email, "fresh@example.com");
    assert_eq!(done.account.tier, AccountTier::Pro);
    assert!(done.account.t3_live_status.injected);

    // Ensure staging __login-* sandbox was cleaned up and NO_BROWSER=1 + sandbox isolation held.
    let sandboxes: Vec<_> = fs::read_dir(data_dir.join("sandboxes"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert!(!sandboxes.iter().any(|n| n.starts_with("__login")));
    let log_text = fs::read_to_string(&login_log).unwrap();
    assert!(log_text.contains("|NO_BROWSER=1|SSH_CONNECTION=1|FILE_TOK=1|ACP_TOK=1|"));

    // Mark fresh@example.com as local CLI default too.
    service
        .set_account_as_cli_default(&done.account.id, None)
        .await
        .unwrap();

    // 2. Relogin with mismatched email MUST reject without overwriting saved refresh_token.
    fs::write(&mode_flag, "other@example.com").unwrap();
    let relogin_bad = service
        .start_official_login(StartOfficialLoginInput {
            account_id: Some(done.account.id.clone()),
            proxy: None,
        })
        .await
        .unwrap();
    assert_eq!(relogin_bad.mode, "relogin");
    assert_eq!(relogin_bad.expected_email.as_deref(), Some("fresh@example.com"));
    let mismatch_err = service
        .complete_official_login(CompleteOfficialLoginInput {
            session_id: relogin_bad.session_id,
            callback_input: "4/0example-mismatch".to_string(),
            alias: None,
            accent_color: None,
            notes: None,
            locked: None,
            sync_to_t3: None,
        })
        .await
        .expect_err("mismatched relogin email must be rejected");
    assert!(mismatch_err.contains("邮箱不匹配"));
    let stored_after_mismatch = load_pool(&data_dir).unwrap();
    assert_eq!(
        stored_after_mismatch.accounts[0].oauth.refresh_token,
        "1//0example-login-fresh_example_com"
    );

    // 3. Relogin with matching email updates pool, provisions sandbox, and refreshes T3 + CLI default.
    // Give the updated token a distinguishable suffix by switching mode_flag string case.
    fs::write(&mode_flag, "Fresh@Example.com").unwrap();
    let relogin_ok = service
        .start_official_login(StartOfficialLoginInput {
            account_id: Some(done.account.id.clone()),
            proxy: None,
        })
        .await
        .unwrap();
    let relogin_done = service
        .complete_official_login(CompleteOfficialLoginInput {
            session_id: relogin_ok.session_id,
            callback_input: "4/0example-match".to_string(),
            alias: None,
            accent_color: None,
            notes: None,
            locked: None,
            sync_to_t3: None,
        })
        .await
        .unwrap();
    assert_eq!(relogin_done.mode, "relogin");
    assert!(relogin_done.t3_resynced);
    assert!(relogin_done.cli_default_updated);
    let cli_tok = fs::read_to_string(
        cli_home
            .join(".gemini")
            .join("antigravity-cli")
            .join("antigravity-oauth-token"),
    )
    .unwrap();
    assert!(cli_tok.contains("1//0example-login-Fresh_Example_com"));

    // 4. Cancel cleans up staging sandbox immediately.
    let cancel_start = service
        .start_official_login(StartOfficialLoginInput {
            account_id: None,
            proxy: None,
        })
        .await
        .unwrap();
    assert!(service
        .cancel_official_login(&cancel_start.session_id)
        .await
        .unwrap());
    let sandboxes_after: Vec<_> = fs::read_dir(data_dir.join("sandboxes"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert!(!sandboxes_after.iter().any(|n| n.starts_with("__login")));

    // 5. Relogin hitting VALIDATION_REQUIRED returns full error detail while preserving fresh OAuth and status.
    fs::write(
        &mock_agy,
        format!(
            r#"#!/bin/sh
if [ "$1" = "acp" ] && [ "$2" = "--login" ]; then
  printf 'Open this link in a browser to log in with Google:\n\n  https://accounts.google.com/o/oauth2/auth?response_type=code&state=fixture\n\nThen paste the authorization code:\n'
  IFS= read -r code || exit 1
  mkdir -p "$ANTIGRAVITY_APP_DATA_DIR"
  printf '{{"token":{{"refresh_token":"1//0example-relogin-verified-rt","access_token":"ya29.example-relogin","token_type":"Bearer","expiry":"2026-12-31T00:00:00Z"}},"id_token_email":"fresh@example.com"}}' \
    > "$ANTIGRAVITY_APP_DATA_DIR/antigravity-oauth-token"
  exit 0
fi
if [ "$1" = "usage" ]; then
  printf 'Error: Eligibility check failed: Your current account is not eligible for Antigravity. Verify your account to continue: https://accounts.google.com/v3/signin/continue?continue=https%%3A%%2F%%2Fexample.test%%2Fcb&dsh=%s\n' "{tail}" >&2
  exit 1
fi
exit 1
"#,
            tail = "fixture-segment-".repeat(12),
        ),
    )
    .unwrap();
    fs::set_permissions(&mock_agy, fs::Permissions::from_mode(0o700)).unwrap();

    let relogin_val_start = service
        .start_official_login(StartOfficialLoginInput {
            account_id: Some(done.account.id.clone()),
            proxy: None,
        })
        .await
        .unwrap();
    let relogin_val_err = service
        .complete_official_login(CompleteOfficialLoginInput {
            session_id: relogin_val_start.session_id,
            callback_input: "4/0example-verify".to_string(),
            alias: None,
            accent_color: None,
            notes: None,
            locked: None,
            sync_to_t3: None,
        })
        .await
        .expect_err("validation_required must surface full verification error");
    assert!(relogin_val_err.contains("https://accounts.google.com/v3/signin/continue?"));
    assert!(relogin_val_err.contains(&"fixture-segment-".repeat(12)));

    let stored_after_val = load_pool(&data_dir).unwrap();
    assert_eq!(
        stored_after_val.accounts[0].oauth.refresh_token,
        "1//0example-relogin-verified-rt"
    );
    assert_eq!(
        stored_after_val.accounts[0].health_status,
        AccountHealthStatus::ValidationRequired
    );
}

#[cfg(unix)]
#[tokio::test]
async fn gmail_dot_and_domain_aliases_match_across_relogin_dedupe_and_cli_sync() {
    let gmail = ["gmail", "com"].join(".");
    let googlemail = ["googlemail", "com"].join(".");
    let dotted = format!("alpha.beta@{gmail}");
    let dotless = format!("alphabeta@{gmail}");
    let dotless_googlemail = format!("Alpha.Beta@{googlemail}");

    assert_eq!(canonical_email_key(&dotted), dotless);
    assert_eq!(canonical_email_key(&dotless_googlemail), dotless);
    assert!(emails_match(&dotted, &dotless));
    assert!(emails_match(&dotted, &dotless_googlemail));
    assert!(!emails_match("alpha.beta@example.com", "alphabeta@example.com"));

    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("data");
    let t3_dir = temp.path().join("t3");
    let cli_home = temp.path().join("cli-home");
    let mode_flag = temp.path().join("next-login-email");
    let mock_agy = temp.path().join("mock-agy");
    fs::create_dir_all(t3_dir.join("userdata")).unwrap();
    write_json_atomic_0600(
        &t3_dir.join("userdata").join("settings.json"),
        &serde_json::json!({ "providerInstances": {} }),
    )
    .unwrap();

    fs::write(
        &mock_agy,
        format!(
            r#"#!/bin/sh
if [ "$1" = "acp" ] && [ "$2" = "--login" ]; then
  printf 'Open this link in a browser to log in with Google:\n\n  https://accounts.google.com/o/oauth2/auth?response_type=code&state=fixture\n\nThen paste the authorization code:\n'
  IFS= read -r code || exit 1
  email="$(cat "{mode_flag}")"
  tok_tag="$(printf '%s' "$email" | tr '@.' '_')"
  mkdir -p "$ANTIGRAVITY_APP_DATA_DIR"
  printf '{{"token":{{"refresh_token":"1//0example-rt-%s","access_token":"ya29.example-at","token_type":"Bearer","expiry":"2026-12-31T00:00:00Z"}},"id_token_email":"%s"}}' "$tok_tag" "$email" \
    > "$ANTIGRAVITY_APP_DATA_DIR/antigravity-oauth-token"
  exit 0
fi
if [ "$1" = "usage" ]; then
  email="$(sed -n 's/.*"id_token_email":"\([^"]*\)".*/\1/p' usage-home/.gemini/antigravity-cli/antigravity-oauth-token 2>/dev/null)"
  printf '{{"status":"SUCCESS","command":{{"data":{{"email":"%s","tier":"pro","groups":[{{"name":"Gemini","buckets":[]}}]}}}}}}\n' "$email"
  exit 0
fi
exit 0
"#,
            mode_flag = mode_flag.display(),
        ),
    )
    .unwrap();
    fs::set_permissions(&mock_agy, fs::Permissions::from_mode(0o700)).unwrap();

    let service = AppService::new(Some(data_dir.clone())).with_cli_home(cli_home.clone());
    service
        .update_settings(UpdateSettingsInput {
            data_dir: Some(data_dir.display().to_string()),
            agy_binary_path: Some(mock_agy.display().to_string()),
            t3_dir: Some(t3_dir.display().to_string()),
            ..Default::default()
        })
        .await
        .unwrap();

    fs::write(&mode_flag, &dotted).unwrap();
    let add_start = service
        .start_official_login(StartOfficialLoginInput {
            account_id: None,
            proxy: None,
        })
        .await
        .unwrap();
    let added = service
        .complete_official_login(CompleteOfficialLoginInput {
            session_id: add_start.session_id,
            callback_input: "4/0example-dotted".to_string(),
            alias: None,
            accent_color: None,
            notes: None,
            locked: None,
            sync_to_t3: Some(false),
        })
        .await
        .unwrap();
    assert_eq!(added.account.email, dotted);

    service
        .set_account_as_cli_default(&added.account.id, None)
        .await
        .unwrap();

    // Google OAuth returns canonical dotless Gmail while account stores dotted Gmail.
    fs::write(&mode_flag, &dotless).unwrap();
    let relogin_start = service
        .start_official_login(StartOfficialLoginInput {
            account_id: Some(added.account.id.clone()),
            proxy: None,
        })
        .await
        .unwrap();
    let relogin_done = service
        .complete_official_login(CompleteOfficialLoginInput {
            session_id: relogin_start.session_id,
            callback_input: "4/0example-dotless".to_string(),
            alias: None,
            accent_color: None,
            notes: None,
            locked: None,
            sync_to_t3: None,
        })
        .await
        .unwrap();
    assert_eq!(relogin_done.mode, "relogin");
    assert_eq!(relogin_done.account.email, dotted);
    assert!(relogin_done.cli_default_updated);

    // Official new login with Googlemail alias should also dedupe onto existing account rather than duplicate.
    fs::write(&mode_flag, &dotless_googlemail).unwrap();
    let dedupe_start = service
        .start_official_login(StartOfficialLoginInput {
            account_id: None,
            proxy: None,
        })
        .await
        .unwrap();
    let deduped = service
        .complete_official_login(CompleteOfficialLoginInput {
            session_id: dedupe_start.session_id,
            callback_input: "4/0example-googlemail".to_string(),
            alias: None,
            accent_color: None,
            notes: None,
            locked: None,
            sync_to_t3: Some(false),
        })
        .await
        .unwrap();
    assert_eq!(deduped.outcome, "updated");
    assert_eq!(deduped.account.id, added.account.id);
    assert_eq!(load_pool(&data_dir).unwrap().accounts.len(), 1);
}

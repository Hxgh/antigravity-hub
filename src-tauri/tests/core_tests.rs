use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
#[cfg(unix)]
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use t3_antigravity_manager_lib::adapters::{export_accounts, parse_import_json};
use t3_antigravity_manager_lib::agy_runner::{
    build_isolated_cli_env, classify_cli_error, parse_agy_models_output,
    parse_probe_json_output, parse_usage_json_output,
};
use t3_antigravity_manager_lib::fs_safe::write_json_atomic_0600;
use t3_antigravity_manager_lib::models::{
    AccountHealthStatus, AccountProxyConfig, AccountProxyMode, AccountTier, DedupeStrategy,
    ExportFormat, GlobalProxySettings, SourceFormat, DEFAULT_AUTO_REFRESH_INTERVAL_MINUTES,
};
use t3_antigravity_manager_lib::proxy::{
    build_t3_environment_entries, mask_proxy_url, normalize_no_proxy, normalize_proxy_url,
    resolve_account_proxy,
};
use t3_antigravity_manager_lib::services::{
    AddManualAccountInput, AppService, UpdateSettingsInput,
};
#[cfg(unix)]
use t3_antigravity_manager_lib::services::{SyncT3Request, UpdateAccountInput};
use t3_antigravity_manager_lib::store::{
    load_or_init_settings, settings_file_path, upsert_imported_accounts, PoolFile,
};
#[cfg(unix)]
use t3_antigravity_manager_lib::store::load_pool;
use t3_antigravity_manager_lib::t3_sync::{
    t3_client_settings_path, t3_sandbox_dir, t3_settings_path, write_t3_hidden_models,
};
#[cfg(unix)]
use t3_antigravity_manager_lib::t3_sync::inspect_t3_instances;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[cfg(unix)]
fn file_mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn isolated_service(data_dir: PathBuf) -> AppService {
    let settings_file = settings_file_path(&data_dir);
    if !settings_file.exists() {
        fs::create_dir_all(&data_dir).unwrap();
        write_json_atomic_0600(
            &settings_file,
            &json!({
                "dataDir": data_dir,
                "agyBinaryPath": data_dir.join("mock-agy"),
                "t3Dir": data_dir.join("t3"),
                "staggerDelayMs": 500,
                "globalProxy": { "proxyUrl": "", "noProxy": "" }
            }),
        ).unwrap();
    }
    let cli_home = data_dir.join("cli-home");
    AppService::new(Some(data_dir)).with_cli_home(cli_home)
}

#[tokio::test]
async fn auto_refresh_interval_loads_legacy_default_and_persists_valid_changes() {
    let temp = TempDir::new().unwrap();
    let data_dir = temp.path().join("data");
    fs::create_dir(&data_dir).unwrap();
    let settings_path = settings_file_path(&data_dir);
    write_json_atomic_0600(
        &settings_path,
        &json!({
            "dataDir": data_dir,
            "agyBinaryPath": temp.path().join("agy"),
            "t3Dir": temp.path().join("t3"),
            "staggerDelayMs": 500,
            "autoRefreshOnEnter": false,
            "globalProxy": { "proxyUrl": "", "noProxy": "" }
        }),
    )
    .unwrap();

    let legacy = load_or_init_settings(&data_dir).unwrap();
    assert_eq!(
        legacy.auto_refresh_interval_minutes,
        DEFAULT_AUTO_REFRESH_INTERVAL_MINUTES
    );
    assert!(!legacy.auto_refresh_on_enter);

    let service = isolated_service(data_dir.clone());
    for minutes in [1, 1440] {
        let updated = service
            .update_settings(UpdateSettingsInput {
                auto_refresh_interval_minutes: Some(minutes),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(updated.auto_refresh_interval_minutes, minutes);
        assert!(!updated.auto_refresh_on_enter);
    }
    for minutes in [0, 1441] {
        assert!(service
            .update_settings(UpdateSettingsInput {
                auto_refresh_interval_minutes: Some(minutes),
                ..Default::default()
            })
            .await
            .is_err());
    }
    for concurrency in [1, 8] {
        let updated = service
            .update_settings(UpdateSettingsInput {
                quota_concurrency: Some(concurrency),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(updated.quota_concurrency, concurrency);
    }
    for concurrency in [0, 9] {
        assert!(service
            .update_settings(UpdateSettingsInput {
                quota_concurrency: Some(concurrency),
                ..Default::default()
            })
            .await
            .is_err());
    }
    for concurrency in [1, 6] {
        let updated = service
            .update_settings(UpdateSettingsInput {
                probe_concurrency: Some(concurrency),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(updated.probe_concurrency, concurrency);
    }
    for concurrency in [0, 7] {
        assert!(service
            .update_settings(UpdateSettingsInput {
                probe_concurrency: Some(concurrency),
                ..Default::default()
            })
            .await
            .is_err());
    }

    let persisted: Value = serde_json::from_slice(&fs::read(settings_path).unwrap()).unwrap();
    assert_eq!(persisted["autoRefreshIntervalMinutes"], 1440);
    assert_eq!(persisted["probeConcurrency"], 6);
    assert_eq!(
        load_or_init_settings(&data_dir)
            .unwrap()
            .auto_refresh_interval_minutes,
        1440
    );
    assert_eq!(load_or_init_settings(&data_dir).unwrap().probe_concurrency, 6);
}

#[test]
fn test_adapters_cpa_cockpit_sub2api_import_and_export() {
    // 1. CPA batch array
    let cpa_json = r#"[
      {
        "type": "antigravity",
        "email": "Alice@Example.com",
        "refresh_token": "1//0example-cpa-refresh-token-1111",
        "access_token": "ya29.example-cpa-access-1111",
        "project_id": "proj-cpa-1",
        "expired": "2026-12-31T23:59:59Z",
        "disabled": false,
        "tier": "pro"
      }
    ]"#;
    let cpa_batch = parse_import_json(cpa_json, None).expect("parse cpa");
    assert_eq!(cpa_batch.detected_format, SourceFormat::Cpa);
    assert_eq!(cpa_batch.accounts.len(), 1);
    assert_eq!(cpa_batch.accounts[0].email, "alice@example.com");
    assert_eq!(cpa_batch.accounts[0].tier, AccountTier::Pro);
    assert_eq!(
        cpa_batch.accounts[0].oauth.project_id.as_deref(),
        Some("proj-cpa-1")
    );

    // 2. Cockpit wrapped export with nested token & epoch ms expiry
    let cockpit_json = r#"{
      "accounts": [
        {
          "id": "cockpit-1",
          "email": "bob@example.com",
          "name": "Bob Work",
          "tier": "free",
          "enabled": true,
          "token": {
            "refresh_token": "1//0example-cockpit-refresh-2222",
            "access_token": "ya29.example-cockpit-access-2222",
            "expiry_timestamp": 1798761599000,
            "project_id": "proj-cockpit-2",
            "client_id": "example-client-id",
            "client_secret": "example-client-secret"
          }
        }
      ]
    }"#;
    let cockpit_batch = parse_import_json(cockpit_json, None).expect("parse cockpit");
    assert_eq!(cockpit_batch.detected_format, SourceFormat::Cockpit);
    assert_eq!(cockpit_batch.accounts.len(), 1);
    assert_eq!(cockpit_batch.accounts[0].email, "bob@example.com");
    assert_eq!(cockpit_batch.accounts[0].alias.as_deref(), Some("Bob Work"));
    assert_eq!(cockpit_batch.accounts[0].tier, AccountTier::Free);
    assert!(!cockpit_batch.accounts[0].disabled);
    assert!(cockpit_batch.accounts[0].oauth.expiry.is_some());
    assert_eq!(
        cockpit_batch.accounts[0].oauth.client_id.as_deref(),
        Some("example-client-id")
    );

    // 3. Sub2API export including unsupported platform filtering
    let sub2api_json = r#"{
      "accounts": [
        {
          "id": "sub-1",
          "name": "team-alpha",
          "email": "carol@example.com",
          "platform": "antigravity",
          "status": "tos_violation",
          "credentials": {
            "refresh_token": "1//0example-sub2api-refresh-3333",
            "access_token": "ya29.example-sub2api-access-3333"
          },
          "extra": {
            "tier": "pro",
            "notes": "flagged account"
          }
        },
        {
          "id": "sub-ignored",
          "name": "other-provider",
          "platform": "anthropic",
          "credentials": {
            "refresh_token": "1//0example-other"
          }
        }
      ]
    }"#;
    let sub_batch = parse_import_json(sub2api_json, None).expect("parse sub2api");
    assert_eq!(sub_batch.detected_format, SourceFormat::Sub2api);
    assert_eq!(sub_batch.accounts.len(), 1);
    assert_eq!(
        sub_batch.accounts[0].health_status,
        AccountHealthStatus::TosViolation
    );
    assert_eq!(sub_batch.warnings.len(), 1);

    // 4. Dedupe Merge vs Skip + Export Redacted vs Full
    let mut pool = PoolFile {
        version: 1,
        accounts: Vec::new(),
        last_auto_quota_refresh_at: None,
    };
    let (added, _, _) = upsert_imported_accounts(&mut pool, cpa_batch.accounts, DedupeStrategy::Merge);
    assert_eq!(added, 1);

    let duplicate_cpa = parse_import_json(
        r#"{"type":"antigravity","email":"alice@example.com","refresh_token":"1//0example-updated-token-9999"}"#,
        Some(SourceFormat::Cpa),
    )
    .unwrap();
    let (_, updated, skipped) = upsert_imported_accounts(
        &mut pool,
        duplicate_cpa.accounts.clone(),
        DedupeStrategy::Skip,
    );
    assert_eq!(updated, 0);
    assert_eq!(skipped, 1);

    let (_, updated2, _) =
        upsert_imported_accounts(&mut pool, duplicate_cpa.accounts, DedupeStrategy::Merge);
    assert_eq!(updated2, 1);
    assert_eq!(
        pool.accounts[0].oauth.refresh_token,
        "1//0example-updated-token-9999"
    );

    // Redacted export must NOT contain raw refresh token
    let redacted_cpa = export_accounts(&pool.accounts, ExportFormat::Cpa, false).unwrap();
    assert!(!redacted_cpa.contains("1//0example-updated-token-9999"));
    assert!(redacted_cpa.contains("[REDACTED:"));

    // Unredacted exports in all 3 formats must round-trip cleanly
    for fmt in [ExportFormat::Cpa, ExportFormat::Cockpit, ExportFormat::Sub2api] {
        let exported = export_accounts(&pool.accounts, fmt, true).unwrap();
        assert!(exported.contains("1//0example-updated-token-9999"));
        let reparsed = parse_import_json(&exported, None).expect("round-trip parse");
        assert_eq!(reparsed.accounts.len(), 1);
        assert_eq!(reparsed.accounts[0].email, "alice@example.com");
    }
}

#[test]
fn test_proxy_normalization_and_env_generation() {
    assert_eq!(normalize_proxy_url("   ").unwrap(), None);
    assert_eq!(
        normalize_proxy_url("127.0.0.1:7890").unwrap().as_deref(),
        Some("http://127.0.0.1:7890")
    );
    assert_eq!(
        normalize_proxy_url("socks5://127.0.0.1:1080/").unwrap().as_deref(),
        Some("socks5://127.0.0.1:1080")
    );
    assert!(normalize_proxy_url("ftp://127.0.0.1:21").is_err());
    assert!(normalize_proxy_url("http://127.0.0.1").is_err());

    assert_eq!(
        mask_proxy_url("http://demoUser:demoPass@127.0.0.1:7890"),
        "http://***:***@127.0.0.1:7890"
    );
    assert_eq!(
        normalize_no_proxy("localhost, 127.0.0.1; LOCALHOST, 192.0.2.0/24"),
        "localhost,127.0.0.1,192.0.2.0/24"
    );

    let global = GlobalProxySettings {
        proxy_url: "http://127.0.0.1:7890".to_string(),
        no_proxy: "localhost,127.0.0.1".to_string(),
    };

    // Inherit
    let inherit = resolve_account_proxy(&global, &AccountProxyConfig::default()).unwrap();
    assert_eq!(inherit.proxy_url.as_deref(), Some("http://127.0.0.1:7890"));
    let entries = build_t3_environment_entries(&inherit);
    assert!(entries
        .iter()
        .any(|e| e.name == "AGY_CLI_FORCE_FILE_TOKEN_STORAGE" && e.value == "1" && !e.sensitive));
    assert!(entries
        .iter()
        .any(|e| e.name == "HTTPS_PROXY" && e.value == "http://127.0.0.1:7890" && !e.sensitive));
    assert!(entries
        .iter()
        .any(|e| e.name == "ALL_PROXY" && e.value == "http://127.0.0.1:7890"));

    // Custom override
    let custom = resolve_account_proxy(
        &global,
        &AccountProxyConfig {
            mode: AccountProxyMode::Custom,
            proxy_url: "socks5://127.0.0.1:10808".to_string(),
            no_proxy: "".to_string(),
        },
    )
    .unwrap();
    assert_eq!(custom.proxy_url.as_deref(), Some("socks5://127.0.0.1:10808"));

    // Direct bypass
    let direct = resolve_account_proxy(
        &global,
        &AccountProxyConfig {
            mode: AccountProxyMode::Direct,
            proxy_url: "".to_string(),
            no_proxy: "".to_string(),
        },
    )
    .unwrap();
    assert_eq!(direct.proxy_url, None);
    let direct_entries = build_t3_environment_entries(&direct);
    assert_eq!(direct_entries.len(), 1);
    assert_eq!(direct_entries[0].name, "AGY_CLI_FORCE_FILE_TOKEN_STORAGE");
}

#[test]
fn test_usage_and_probe_parsing_and_error_classification() {
    let usage_json = r#"{
      "conversation_id": "",
      "status": "SUCCESS",
      "response": "Gemini Models\tWeekly Limit Remaining\t86%\t2026-12-09T08:56:41Z",
      "command": {
        "name": "usage",
        "data": {
          "description": "Usage limits",
          "groups": [
            {
              "name": "Gemini Models",
              "description": "Models within this group: Gemini 4 Hydrogen",
              "buckets": [
                {
                  "id": "gemini-weekly",
                  "name": "Weekly Limit Remaining",
                  "window": "weekly",
                  "remaining_fraction": 0.86,
                  "reset_time": "2026-12-09T08:56:41Z"
                },
                {
                  "id": "gemini-5h",
                  "name": "Five Hour Limit Remaining",
                  "window": "5h",
                  "remaining_fraction": 1.0,
                  "reset_time": "2026-12-05T15:56:00Z"
                }
              ]
            },
            {
              "name": "Claude Models",
              "buckets": [
                {
                  "id": "claude-5h",
                  "name": "Five Hour Limit Remaining",
                  "window": "5h",
                  "remaining_fraction": 0.5,
                  "reset_time": "2026-12-05T15:56:00Z"
                },
                {
                  "id": "claude-weekly",
                  "name": "Weekly Limit Remaining",
                  "window": "weekly",
                  "remaining_fraction": 1.0,
                  "reset_time": "1970-01-01T00:00:00Z"
                }
              ]
            }
          ]
        }
      }
    }"#;

    let snap = parse_usage_json_output(usage_json).expect("parse usage");
    assert_eq!(snap.inferred_tier, None);
    assert_eq!(snap.groups.len(), 2);
    assert_eq!(snap.groups[0].buckets[0].remaining_percent, 86.0);
    assert_eq!(snap.groups[0].buckets[0].used_percent, 14.0);
    assert_eq!(snap.groups[1].buckets[0].remaining_percent, 50.0);
    assert!(snap.groups[1].buckets[0].reset_time.is_some());
    // Protobuf epoch-zero sentinel (1970-01-01T00:00:00Z) must normalize to None
    assert_eq!(snap.groups[1].buckets[1].reset_time, None);

    let ok_probe = parse_probe_json_output(
        r#"{"status":"SUCCESS","response":"OK"}"#,
        "",
        true,
        120,
    );
    assert_eq!(ok_probe.status, AccountHealthStatus::Healthy);
    assert_eq!(ok_probe.reply_preview.as_deref(), Some("OK"));

    let tos_probe = parse_probe_json_output(
        "",
        r#"{"error":"403 Forbidden: TOS_VIOLATION on account"}"#,
        false,
        240,
    );
    assert_eq!(tos_probe.status, AccountHealthStatus::TosViolation);
    assert_eq!(tos_probe.error_code.as_deref(), Some("403_TOS_VIOLATION"));

    let (val_status, val_code, _) = classify_cli_error("", "API error: VALIDATION_REQUIRED");
    assert_eq!(val_status, AccountHealthStatus::ValidationRequired);
    assert_eq!(val_code, "VALIDATION_REQUIRED");

    let (auth_status, _, _) = classify_cli_error("", "UNAUTHENTICATED: invalid_grant");
    assert_eq!(auth_status, AccountHealthStatus::AuthExpired);

    let (rate_status, _, _) = classify_cli_error("", "429 RESOURCE_EXHAUSTED");
    assert_eq!(rate_status, AccountHealthStatus::RateLimited);

    let (proxy_status, _, _) = classify_cli_error("", "proxyconnect tcp: connection refused");
    assert_eq!(proxy_status, AccountHealthStatus::ProxyError);

    // Isolated env strips parent ANTIGRAVITY_* / T3* vars
    let tmp = TempDir::new().unwrap();
    let resolved = resolve_account_proxy(
        &GlobalProxySettings {
            proxy_url: "http://127.0.0.1:7890".into(),
            no_proxy: "localhost,127.0.0.1".into(),
        },
        &AccountProxyConfig::default(),
    )
    .unwrap();
    let env_map = build_isolated_cli_env(tmp.path(), &resolved);
    assert_eq!(
        env_map.get("AGY_CLI_FORCE_FILE_TOKEN_STORAGE").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        env_map.get("HTTPS_PROXY").map(String::as_str),
        Some("http://127.0.0.1:7890")
    );
    assert!(!env_map.contains_key("ANTIGRAVITY_CONVERSATION_ID"));
    assert!(!env_map.contains_key("T3CODE_THREAD_ID"));
}

#[cfg(unix)]
#[tokio::test]
async fn test_t3_sync_backup_permissions_and_mock_agy_runner() {
    let temp_root = TempDir::new().unwrap();
    let data_dir = temp_root.path().join("manager-data");
    let fake_t3 = temp_root.path().join("fake-t3");

    // Pre-populate fake ~/.t3/userdata/settings.json (never touches real ~/.t3!)
    fs::create_dir_all(fake_t3.join("userdata")).unwrap();
    fs::create_dir_all(fake_t3.join("caches")).unwrap();
    let initial_t3_settings = json!({
        "favorites": ["demo"],
        "providerInstances": {
            "codex": {
                "driver": "codex",
                "displayName": "Codex",
                "enabled": true
            },
            "antigravity": {
                "driver": "antigravity",
                "displayName": "Antigravity",
                "enabled": true
            }
        }
    });
    write_json_atomic_0600(&t3_settings_path(&fake_t3), &initial_t3_settings).unwrap();

    // Create mock agy executable script
    let mock_agy = temp_root.path().join("mock-agy.sh");
    #[cfg(unix)]
    {
        let script = r#"#!/usr/bin/env sh
if [ "$1" = "--version" ]; then
  echo "1.5.25-mock"
  exit 0
fi
if [ "$AGY_CLI_FORCE_FILE_TOKEN_STORAGE" != "1" ]; then
  echo "missing AGY_CLI_FORCE_FILE_TOKEN_STORAGE" >&2
  exit 2
fi
if [ ! -f "$HOME/.gemini/antigravity-cli/antigravity-oauth-token" ]; then
  echo "missing isolated oauth file" >&2
  exit 3
fi
if [ "$1" = "usage" ] && [ "$2" = "--json" ]; then
  cat <<'EOF'
{
  "status": "SUCCESS",
  "response": "Gemini Models\tWeekly Limit Remaining\t92%\t2026-12-10T00:00:00Z",
  "command": {
    "name": "usage",
    "data": {
      "groups": [
        {
          "name": "Gemini Models",
          "buckets": [
            {
              "id": "gemini-weekly",
              "name": "Weekly Limit Remaining",
              "window": "weekly",
              "remaining_fraction": 0.92,
              "reset_time": "2026-12-10T00:00:00Z"
            },
            {
              "id": "gemini-5h",
              "name": "Five Hour Limit Remaining",
              "window": "5h",
              "remaining_fraction": 1.0,
              "reset_time": "2026-12-05T18:00:00Z"
            }
          ]
        }
      ]
    }
  }
}
EOF
  exit 0
fi
if [ "$1" = "-p" ]; then
  if [ "$HTTPS_PROXY" = "http://127.0.0.1:7999" ]; then
    echo '{"error":"403 Forbidden: TOS_VIOLATION"}' >&2
    exit 1
  fi
  echo '{"status":"SUCCESS","response":"OK"}'
  exit 0
fi
exit 1
"#;
        fs::write(&mock_agy, script).unwrap();
        fs::set_permissions(&mock_agy, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let service = isolated_service(data_dir.clone());
    service
        .update_settings(UpdateSettingsInput {
            data_dir: Some(data_dir.to_string_lossy().to_string()),
            agy_binary_path: Some(mock_agy.to_string_lossy().to_string()),
            t3_dir: Some(fake_t3.to_string_lossy().to_string()),
            stagger_delay_ms: Some(10),
            quota_concurrency: None,
            probe_concurrency: None,
            auto_refresh_on_enter: None,
            auto_refresh_interval_minutes: None,
            close_to_tray: None,
            t3_apply: None,
            global_proxy: Some(GlobalProxySettings {
                proxy_url: "http://127.0.0.1:7890".to_string(),
                no_proxy: "localhost,127.0.0.1".to_string(),
            }),
            saved_proxies: None,
            default_oauth_client_id: Some("example-default-client-id".to_string()),
            default_oauth_client_secret: Some("example-default-client-secret".to_string()),
            clear_default_oauth_client_secret: None,
            web_server: None,
            ..Default::default()
        })
        .await
        .expect("update settings");

    // Verify 0700 data_dir and 0600 settings.json + masking
    #[cfg(unix)]
    {
        assert_eq!(file_mode(&data_dir), 0o700);
        assert_eq!(file_mode(&data_dir.join("settings.json")), 0o600);
    }

    let import_json = r#"[
      {
        "type": "antigravity",
        "email": "user1@example.com",
        "refresh_token": "1//0example-refresh-secret-1111",
        "access_token": "ya29.example-access-1111"
      },
      {
        "type": "antigravity",
        "email": "user2@example.com",
        "refresh_token": "1//0example-refresh-secret-2222",
        "access_token": "ya29.example-access-2222"
      }
    ]"#;
    let imported = service
        .apply_import(import_json, None, DedupeStrategy::Merge)
        .await
        .expect("import accounts");
    assert_eq!(imported.added, 2);

    // PublicAccount must NEVER expose raw refresh token
    let dash = service.get_dashboard().await.unwrap();
    assert!(dash.environment.agy_detected);
    assert_eq!(dash.environment.agy_version.as_deref(), Some("1.5.25-mock"));
    assert_eq!(dash.accounts.len(), 2);
    let serialized_dash = serde_json::to_string(&dash).unwrap();
    assert!(!serialized_dash.contains("1//0example-refresh-secret-1111"));
    assert!(!serialized_dash.contains("example-default-client-secret"));

    // Export with include_secrets=true MUST fail if confirmed_secret_export=false
    assert!(service
        .export_pool(None, ExportFormat::Cpa, true, false)
        .await
        .is_err());

    // Batch refresh quota via mock agy usage --json
    let batch = service
        .refresh_batch_quota(vec![], |_| {})
        .await
        .expect("batch refresh");
    assert_eq!(batch.total, 2);
    assert_eq!(batch.succeeded, 2);

    // Manual probe healthy
    let acc1_id = dash.accounts[0].id.clone();
    let (_, probe_ok) = service.probe_account_manual(&acc1_id, None, None).await.unwrap();
    assert_eq!(probe_ok.status, AccountHealthStatus::Healthy);

    // Custom proxy triggering simulated 403 TOS_VIOLATION in mock script
    let acc2_id = dash.accounts[1].id.clone();
    service
        .update_account(t3_antigravity_manager_lib::services::UpdateAccountInput {
            id: acc2_id.clone(),
            email: None,
            alias: Some("Tos Test".to_string()),
            accent_color: None,
            label: None,
            notes: None,
            tier: None,
            disabled: None,
            locked: None,
            t3_apply_locked: None,
            proxy: Some(AccountProxyConfig {
                mode: AccountProxyMode::Custom,
                proxy_url: "http://127.0.0.1:7999".to_string(),
                no_proxy: String::new(),
            }),
        })
        .await
        .unwrap();
    let (_, probe_tos) = service.probe_account_manual(&acc2_id, None, None).await.unwrap();
    assert_eq!(probe_tos.status, AccountHealthStatus::TosViolation);

    // Sync acc1 to fake T3 Code with hidden model preference
    let sync_res = service
        .sync_account_to_t3(SyncT3Request {
            account_id: acc1_id.clone(),
            instance_id: None,
            display_name: "Antigravity · User 1".to_string(),
            accent_color: "#10B981".to_string(),
            enabled: true,
            sync_cache: true,
            hidden_models: Some(vec!["gemini-4-hydrogen".to_string()]),
        })
        .await
        .expect("sync to fake T3");
    assert_eq!(
        sync_res.account.t3_live_status.hidden_models,
        vec!["gemini-4-hydrogen".to_string()]
    );
    assert!(Path::new(&sync_res.backup_path).is_file());
    assert!(sync_res.cache_synced);
    assert_eq!(sync_res.enabled_count, 2); // existing "antigravity" + newly synced instance

    // Verify timestamped backup + updated settings.json permissions & schema
    #[cfg(unix)]
    {
        assert_eq!(file_mode(Path::new(&sync_res.backup_path)), 0o600);
        assert_eq!(file_mode(&t3_settings_path(&fake_t3)), 0o600);
    }

    let t3_settings_val: Value =
        serde_json::from_str(&fs::read_to_string(t3_settings_path(&fake_t3)).unwrap()).unwrap();
    // Preserved unrelated provider "codex"
    assert!(t3_settings_val["providerInstances"]["codex"].is_object());

    let inst_id = sync_res
        .account
        .t3_binding
        .as_ref()
        .unwrap()
        .instance_id
        .clone();
    let inst = &t3_settings_val["providerInstances"][&inst_id];
    assert_eq!(inst["driver"], "antigravity");
    assert_eq!(inst["displayName"], "Antigravity · User 1");
    assert_eq!(inst["accentColor"], "#10B981");
    assert_eq!(inst["enabled"], true);
    assert_eq!(inst["usageAccess"], "allowed");
    assert_eq!(inst["config"]["authMethod"], "oauth-personal");

    // Verify T3 sandbox directory matches sha256(instanceId) and has all required 0600 files
    let mut hasher = Sha256::new();
    hasher.update(inst_id.as_bytes());
    let expected_hash = hex::encode(hasher.finalize());
    let expected_sandbox = t3_sandbox_dir(&fake_t3, &inst_id);
    assert!(expected_sandbox.ends_with(&expected_hash));

    for rel in [
        "antigravity-acp/acp_token.json",
        "antigravity-acp/antigravity-oauth-token",
        "antigravity-acp/settings.json",
        "antigravity-acp/cache/acp-auth-state.json",
        "usage-home/.gemini/antigravity-cli/antigravity-oauth-token",
        "t3-runtime-modes.json",
    ] {
        let p = expected_sandbox.join(rel);
        assert!(p.is_file(), "missing sandbox file {rel}");
        #[cfg(unix)]
        assert_eq!(file_mode(&p), 0o600);
    }

    // Verify cache file written with usageLimits
    let cache_val: Value =
        serde_json::from_str(&fs::read_to_string(&sync_res.cache_path).unwrap()).unwrap();
    assert_eq!(cache_val["instanceId"], inst_id);
    assert_eq!(cache_val["accentColor"], "#10B981");
    assert!(cache_val["usageLimits"]["windows"].is_array());

    // Verify client-settings.json wrote providerModelPreferences[inst_id].hiddenModels
    let client_settings_path = fake_t3.join("userdata").join("client-settings.json");
    let client_settings_val: Value =
        serde_json::from_str(&fs::read_to_string(&client_settings_path).unwrap()).unwrap();
    assert_eq!(
        client_settings_val["providerModelPreferences"][&inst_id]["hiddenModels"],
        json!(["gemini-4-hydrogen"])
    );

    // Toggle disabled & remove
    let (_, enabled_after_disable) = service.toggle_t3_enabled(&inst_id, false).await.unwrap();
    assert_eq!(enabled_after_disable, 1);

    let pool_after = load_pool(&data_dir).unwrap();
    let (instances, _, _) = inspect_t3_instances(&fake_t3, &pool_after.accounts).unwrap();
    assert!(instances.iter().any(|i| i.instance_id == inst_id && !i.enabled));

    service.remove_from_t3(&inst_id, true).await.unwrap();
    assert!(!expected_sandbox.exists());
    let client_settings_after: Value =
        serde_json::from_str(&fs::read_to_string(&client_settings_path).unwrap()).unwrap();
    assert!(client_settings_after["providerModelPreferences"][&inst_id].is_null());
}

#[tokio::test]
async fn test_sync_defaults_import_from_t3_and_batch_actions() {
    let temp_root = TempDir::new().unwrap();
    let data_dir = temp_root.path().join("manager-data");
    let fake_t3 = temp_root.path().join("fake-t3");
    let fake_agy = temp_root.path().join("fake-agy");
    fs::write(&fake_agy, "#!/usr/bin/env sh\necho 1.5.25\n").unwrap();

    fs::create_dir_all(fake_t3.join("userdata")).unwrap();
    fs::create_dir_all(fake_t3.join("caches")).unwrap();

    let inst_id = "antigravity_demo0001";
    let t3_settings = json!({
        "providerInstances": {
            "antigravity": {
                "driver": "antigravity",
                "displayName": "Antigravity",
                "enabled": false,
                "config": {
                    "binaryPath": fake_agy.to_string_lossy().to_string()
                },
                "environment": [
                    { "name": "HTTPS_PROXY", "value": "http://127.0.0.1:7890", "sensitive": false },
                    { "name": "NO_PROXY", "value": "localhost,127.0.0.1", "sensitive": false }
                ]
            },
            "antigravity_demo0001": {
                "driver": "antigravity",
                "displayName": "Antigravity · Demo Account",
                "accentColor": "#3B82F6",
                "enabled": true,
                "config": {
                    "authMethod": "oauth-personal",
                    "binaryPath": fake_agy.to_string_lossy().to_string()
                },
                "environment": [
                    { "name": "AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "value": "1", "sensitive": false },
                    { "name": "HTTPS_PROXY", "value": "http://127.0.0.1:7890", "sensitive": false }
                ]
            }
        }
    });
    write_json_atomic_0600(&t3_settings_path(&fake_t3), &t3_settings).unwrap();

    // Populate sandbox files for antigravity_demo0001
    let sdir = t3_sandbox_dir(&fake_t3, inst_id);
    fs::create_dir_all(sdir.join("antigravity-acp")).unwrap();
    write_json_atomic_0600(
        &sdir.join("antigravity-acp/antigravity-oauth-token"),
        &json!({
            "token": {
                "access_token": "ya29.example-demo-access",
                "token_type": "Bearer",
                "refresh_token": "1//0example-demo-refresh",
                "expiry": "2026-12-31T23:59:59Z",
                "expires_in": 3599
            },
            "auth_method": "consumer",
            "id_token_email": "demo-t3@example.com"
        }),
    )
    .unwrap();
    write_json_atomic_0600(
        &sdir.join("antigravity-acp/acp_token.json"),
        &json!({
            "client_id": "example-t3-client-id",
            "client_secret": "example-t3-client-secret",
            "refresh_token": "1//0example-demo-refresh"
        }),
    )
    .unwrap();
    write_json_atomic_0600(
        &fake_t3.join("caches").join(format!("{inst_id}.json")),
        &json!({
            "usageLimits": {
                "checkedAt": "2026-12-05T12:00:00Z",
                "windows": [
                    {
                        "id": "gemini-5h",
                        "kind": "session",
                        "label": "Gemini Models · 5-hour",
                        "usedPercent": 20.0,
                        "resetsAt": "2026-12-05T17:00:00Z"
                    }
                ]
            }
        }),
    )
    .unwrap();

    let service = isolated_service(data_dir.clone());
    service
        .update_settings(UpdateSettingsInput {
            data_dir: None,
            agy_binary_path: None,
            t3_dir: Some(fake_t3.to_string_lossy().to_string()),
            stagger_delay_ms: None,
            quota_concurrency: None,
            probe_concurrency: None,
            auto_refresh_on_enter: None,
            auto_refresh_interval_minutes: None,
            close_to_tray: None,
            t3_apply: None,
            global_proxy: Some(GlobalProxySettings {
                proxy_url: String::new(),
                no_proxy: "localhost,127.0.0.1".to_string(),
            }),
            saved_proxies: None,
            default_oauth_client_id: Some(String::new()),
            default_oauth_client_secret: None,
            clear_default_oauth_client_secret: Some(true),
            web_server: None,
            ..Default::default()
        })
        .await
        .unwrap();

    // 1. Sync defaults from fake T3 Code
    let defaults_res = service.sync_defaults_from_t3().await.expect("sync defaults");
    assert_eq!(
        defaults_res.discovered_proxy_url.as_deref(),
        Some("http://127.0.0.1:7890")
    );
    assert!(defaults_res.discovered_oauth_client);
    assert_eq!(
        defaults_res.settings.global_proxy.proxy_url,
        "http://127.0.0.1:7890"
    );

    // 2. Import existing T3 instances into local pool
    let imported = service.import_from_t3().await.expect("import from T3");
    assert_eq!(imported.added, 1);
    assert_eq!(imported.accounts.len(), 1);
    let acc = &imported.accounts[0];
    assert_eq!(acc.email, "demo-t3@example.com");
    assert_eq!(acc.alias.as_deref(), Some("Demo Account"));
    assert_eq!(
        acc.t3_binding.as_ref().map(|b| b.accent_color.as_str()),
        Some("#3B82F6")
    );
    assert!(acc.quota.is_some());
    assert_eq!(
        acc.quota.as_ref().unwrap().groups[0].buckets[0].remaining_percent,
        80.0
    );

    let paused = service
        .add_manual_account(AddManualAccountInput {
            email: Some("paused@example.com".into()),
            alias: None,
            accent_color: None,
            refresh_token: "1//0example-paused-refresh".into(),
            access_token: None,
            proxy: None,
            tier: None,
            locked: None,
            notes: None,
            sync_to_t3: Some(true),
            on_duplicate: None,
        })
        .await
        .unwrap();
    let paused_instance_id = paused.t3_live_status.instance_id.as_deref().unwrap();
    service
        .toggle_t3_enabled(paused_instance_id, false)
        .await
        .unwrap();
    write_t3_hidden_models(&fake_t3, inst_id, &["example-model".into()]).unwrap();
    let client_settings_path = t3_client_settings_path(&fake_t3);
    let client_settings_before = fs::read(&client_settings_path).unwrap();

    // Pool-level disable shelves accounts, pauses any enabled T3 instance without touching hiddenModels,
    // skips them in "refresh all" batches, and preserves health/T3 state on restore.
    let selected_ids = vec![acc.id.clone(), paused.id.clone()];
    let dis_res = service
        .batch_account_action(selected_ids.clone(), "disable", false)
        .await
        .unwrap();
    assert_eq!(dis_res.affected, 2);
    let dash1 = service.get_dashboard().await.unwrap();
    for account in &dash1.accounts {
        assert!(account.disabled);
        assert!(!account.t3_live_status.enabled);
    }
    assert_eq!(
        fs::read(&client_settings_path).unwrap(),
        client_settings_before
    );
    let batch_when_disabled = service.refresh_batch_quota(vec![], |_| {}).await.unwrap();
    assert_eq!(batch_when_disabled.total, 0);

    let ena_res = service
        .batch_account_action(selected_ids.clone(), "enable", false)
        .await
        .unwrap();
    assert_eq!(ena_res.affected, 2);
    let dash2 = service.get_dashboard().await.unwrap();
    for account in &dash2.accounts {
        assert!(!account.disabled);
        assert!(!account.t3_live_status.enabled);
    }

    let service = isolated_service(data_dir);
    let del_res = service
        .batch_account_action(selected_ids, "delete", true)
        .await
        .unwrap();
    assert_eq!(del_res.affected, 2);
    let dash3 = service.get_dashboard().await.unwrap();
    assert!(dash3.accounts.is_empty());
    assert!(!sdir.exists());
}

fn send_http_request(port: u16, request: &str) -> (u16, String) {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to embedded web server");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    stream.flush().unwrap();

    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    let status_line = response.lines().next().unwrap_or("");
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (code, body)
}

#[tokio::test]
async fn batch_json_import_preserves_formats_and_rejects_invalid_files_before_saving() {
    let temp = TempDir::new().unwrap();
    let data_dir = temp.path().join("data");
    let service = isolated_service(data_dir.clone());
    let created_device = service
        .create_web_device(Some("Batch Import Test".to_string()))
        .await
        .unwrap();
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    service
        .update_web_server_config(
            t3_antigravity_manager_lib::models::WebServerConfig {
                port,
                allow_lan: false,
                bind_host: "127.0.0.1".to_string(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    t3_antigravity_manager_lib::http_bridge::start_embedded_web_server(service.clone(), None)
        .await
        .unwrap();

    let send_import = |action: &str, payload: Value| {
        let body = payload.to_string();
        let (code, response) = send_http_request(
            port,
            &format!(
                "POST /api/import/{action} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                created_device.device_key,
                body.len(),
            ),
        );
        (code, serde_json::from_str::<Value>(&response).unwrap())
    };

    let first = r#"{"type":"antigravity","email":"first@example.com","refresh_token":"example-batch-first"}"#;
    let second = r#"{"format":"cockpit","data":{"accounts":[{"email":"second@example.com","auth":{"refresh_token":"example-batch-second"}},false]}}"#;
    let third = r#"[{"platform":"antigravity","email":"third@example.com","credentials":{"refresh_token":"example-batch-third"}},{"platform":"antigravity","email":"first@example.com","credentials":{"refresh_token":"example-batch-update"}}]"#;
    let files = vec![format!("\u{feff}{first}"), second.to_string(), third.to_string()];
    let payload = json!({ "rawJsonFiles": files, "strategy": "skip" });
    let pool_path = data_dir.join("pool.json");
    let original = fs::read(&pool_path).unwrap();
    let (status, preview) = send_import("preview", payload.clone());
    assert_eq!(status, 200);
    assert_eq!(preview["detectedFormat"], "cpa");
    assert_eq!(preview["items"].as_array().unwrap().len(), 4);
    assert_eq!(preview["items"][0]["sourceFormat"], "cpa");
    assert_eq!(preview["items"][1]["sourceFormat"], "cockpit");
    assert_eq!(preview["items"][2]["sourceFormat"], "sub2api");
    assert_eq!(preview["items"][0]["alreadyExists"], false);
    assert_eq!(preview["items"][3]["alreadyExists"], true);
    assert!(preview["items"][3]["existingAccountId"].is_null());
    assert!(preview["warnings"][0].as_str().unwrap().contains("第 2 个文件"));
    assert_eq!(fs::read(&pool_path).unwrap(), original);

    let invalid_payload = json!({
        "rawJsonFiles": [first, r#"{"platform":"example-sensitive-value","refresh_token":"example-unused"}"#]
    });
    for action in ["preview", "apply"] {
        let (status, error) = send_import(action, invalid_payload.clone());
        assert_eq!(status, 400);
        let message = error["error"].as_str().unwrap();
        assert!(message.contains("第 2 个文件"));
        assert!(!message.contains("example-sensitive-value"));
    }
    assert_eq!(fs::read(&pool_path).unwrap(), original);

    let (status, applied) = send_import("apply", payload);
    assert_eq!(status, 200);
    assert_eq!(applied["added"], 3);
    assert_eq!(applied["updated"], 0);
    assert_eq!(applied["skipped"], 1);

    let (status, duplicate_input) = send_import(
        "apply",
        json!({"rawJson": first, "rawJsonFiles": [first]}),
    );
    assert_eq!(status, 400);
    assert!(duplicate_input.get("error").is_some());

    let (status, single) = send_import("preview", json!({ "rawJson": first }));
    assert_eq!(status, 200);
    assert_eq!(single["items"][0]["alreadyExists"], true);
    assert!(single["items"][0]["existingAccountId"].is_string());

    t3_antigravity_manager_lib::http_bridge::stop_embedded_web_server(&service)
        .await
        .unwrap();
}

#[tokio::test]
async fn desktop_import_reads_files_within_size_limit_without_exposing_paths() {
    use t3_antigravity_manager_lib::commands::read_local_import_file;

    let temp = TempDir::new().unwrap();
    let path = temp.path().join("test-import.json");
    let input = r#"{"refresh_token":"example-batch-first"}"#;
    fs::write(&path, input).unwrap();
    let as_string = path.to_str().unwrap().to_string();
    assert_eq!(read_local_import_file(as_string.clone()).await.unwrap(), input);

    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    assert!(read_local_import_file(as_string.clone())
        .await
        .unwrap_err()
        .contains("8 MiB"));

    fs::remove_file(&path).unwrap();
    let error = read_local_import_file(as_string.clone()).await.unwrap_err();
    assert!(!error.contains(&as_string));
}

#[tokio::test]
async fn agy_cli_default_switch_writes_0600_with_timestamped_backup() {
    let temp = TempDir::new().unwrap();
    let data_dir = temp.path().join("data");
    let fake_cli_home = temp.path().join("cli_home");
    let cli_token_dir = fake_cli_home.join(".gemini").join("antigravity-cli");
    fs::create_dir_all(&cli_token_dir).unwrap();
    let existing_token = cli_token_dir.join("antigravity-oauth-token");
    fs::write(
        &existing_token,
        r#"{"email":"old-default@example.com","refresh_token":"1//0example-old-token"}"#,
    )
    .unwrap();

    let service = isolated_service(data_dir);
    let imported = service
        .apply_import(
            r#"[{"type":"antigravity","email":"new-default@example.com","refresh_token":"1//0example-new-token","access_token":"ya29.example-access"}]"#,
            None,
            DedupeStrategy::Merge,
        )
        .await
        .unwrap();
    let acc_id = imported.accounts[0].id.clone();

    let res = service
        .set_account_as_cli_default(&acc_id, Some(&fake_cli_home))
        .await
        .expect("set cli default");
    assert_eq!(res.email, "new-default@example.com");
    assert!(res.backup_path.is_some());
    assert!(Path::new(res.backup_path.as_ref().unwrap()).is_file());

    let updated_raw = fs::read_to_string(&existing_token).unwrap();
    assert!(updated_raw.contains("new-default@example.com"));
    assert!(updated_raw.contains("1//0example-new-token"));

    #[cfg(unix)]
    assert_eq!(file_mode(&existing_token), 0o600);

    // Disabled or abnormal accounts cannot be set as local agy CLI default.
    service
        .update_account(t3_antigravity_manager_lib::services::UpdateAccountInput {
            id: acc_id.clone(),
            disabled: Some(true),
            ..Default::default()
        })
        .await
        .unwrap();
    let disabled_err = service
        .set_account_as_cli_default(&acc_id, Some(&fake_cli_home))
        .await
        .unwrap_err();
    assert!(disabled_err.contains("已停用"));

    let abnormal = service
        .apply_import(
            r#"[{"type":"antigravity","email":"broken@example.com","refresh_token":"1//0example-broken-token","status":"tos_violation"}]"#,
            None,
            DedupeStrategy::Merge,
        )
        .await
        .unwrap();
    let broken_acc = abnormal
        .accounts
        .iter()
        .find(|a| a.email == "broken@example.com")
        .unwrap();
    let broken_err = service
        .set_account_as_cli_default(&broken_acc.id, Some(&fake_cli_home))
        .await
        .unwrap_err();
    assert!(broken_err.contains("异常"));
}

#[tokio::test]
async fn web_server_auth_session_lifecycle_and_device_revocation() {
    let temp = TempDir::new().unwrap();
    let data_dir = temp.path().join("data");
    let service = isolated_service(data_dir.clone());

    // Defaults must bind to 0.0.0.0:2520 (LAN supported by default) with require_auth and zero shared master key.
    let initial = service.get_web_server_status(None).await.unwrap();
    assert!(!initial.running);
    assert!(initial.auto_start);
    assert!(initial.allow_lan);
    assert_eq!(initial.bind_host, "0.0.0.0");
    assert_eq!(initial.port, 2520);
    assert!(initial.require_auth);
    assert!(initial.devices.is_empty());

    // Validate bind_host / allow_lan / port combinations.
    assert!(service
        .update_web_server_config(
            t3_antigravity_manager_lib::models::WebServerConfig {
                auto_start: false,
                allow_lan: false,
                bind_host: "0.0.0.0".to_string(),
                port: 2520,
                require_auth: true,
            },
            None,
        )
        .await
        .is_err());
    assert!(service
        .update_web_server_config(
            t3_antigravity_manager_lib::models::WebServerConfig {
                auto_start: false,
                allow_lan: true,
                bind_host: "127.0.0.1".to_string(),
                port: 2520,
                require_auth: true,
            },
            None,
        )
        .await
        .is_err());
    assert!(service
        .update_web_server_config(
            t3_antigravity_manager_lib::models::WebServerConfig {
                auto_start: false,
                allow_lan: false,
                bind_host: "not-an-ip".to_string(),
                port: 2520,
                require_auth: true,
            },
            None,
        )
        .await
        .is_err());
    assert!(service
        .update_web_server_config(
            t3_antigravity_manager_lib::models::WebServerConfig {
                auto_start: false,
                allow_lan: false,
                bind_host: "127.0.0.1".to_string(),
                port: 0,
                require_auth: true,
            },
            None,
        )
        .await
        .is_err());

    // Pick a free ephemeral port so the test never collides with a live 2520 instance.
    let free_port = {
        let sock = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        sock.local_addr().unwrap().port()
    };

    service
        .update_web_server_config(
            t3_antigravity_manager_lib::models::WebServerConfig {
                auto_start: false,
                allow_lan: false,
                bind_host: "127.0.0.1".to_string(),
                port: free_port,
                require_auth: false,
            },
            None,
        )
        .await
        .unwrap();

    // Create two independent per-device keys (one key per device).
    let dev_a = service
        .create_web_device(Some("Phone A".to_string()))
        .await
        .unwrap();
    let dev_b = service
        .create_web_device(Some("Laptop B".to_string()))
        .await
        .unwrap();
    assert!(dev_a.device_key.starts_with("ahd_"));
    assert!(dev_b.device_key.starts_with("ahd_"));
    assert_ne!(dev_a.device_key, dev_b.device_key);
    assert_ne!(dev_a.device.device_id, dev_b.device.device_id);
    assert_eq!(dev_b.status.devices.len(), 2);

    // Prepare a tiny static dir to verify browser-native PWA files are served without auth.
    let static_dir = temp.path().join("static");
    fs::create_dir_all(static_dir.join("icons")).unwrap();
    fs::write(
        static_dir.join("manifest.webmanifest"),
        r#"{"name":"Antigravity Hub","id":"/","start_url":"/","display":"standalone"}"#,
    )
    .unwrap();
    fs::write(static_dir.join("sw.js"), "self.addEventListener('fetch', () => {});").unwrap();
    fs::write(static_dir.join("offline.html"), "<!doctype html><title>Offline</title>").unwrap();
    fs::write(static_dir.join("icons/icon-192.png"), b"\x89PNG\r\n\x1a\n").unwrap();

    let started = t3_antigravity_manager_lib::http_bridge::start_embedded_web_server(
        service.clone(),
        Some(static_dir),
    )
    .await
    .expect("start embedded web server");
    assert!(started.running);
    assert_ne!(started.port, 0);
    assert_eq!(started.bind_host, "127.0.0.1");
    assert!(started.require_auth);
    assert_eq!(
        started.local_url.as_deref(),
        Some(format!("http://127.0.0.1:{}/", started.port).as_str())
    );
    assert!(started.lan_url.is_none());

    // 0. Public PWA endpoints must be served without auth and with expected headers.
    {
        use std::io::{Read, Write};
        use std::net::TcpStream;
        for (path, expected_ct, expect_sw_header) in [
            ("/manifest.webmanifest", "application/manifest+json", false),
            ("/sw.js", "application/javascript", true),
            ("/offline.html", "text/html", false),
            ("/icons/icon-192.png", "image/png", false),
        ] {
            let mut stream = TcpStream::connect(("127.0.0.1", started.port)).unwrap();
            stream
                .write_all(
                    format!(
                        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
                        started.port
                    )
                    .as_bytes(),
                )
                .unwrap();
            let mut raw = Vec::new();
            stream.read_to_end(&mut raw).unwrap();
            let text = String::from_utf8_lossy(&raw);
            let headers = text.split("\r\n\r\n").next().unwrap().to_ascii_lowercase();
            assert!(headers.starts_with("http/1.1 200"), "path={path} headers={headers}");
            assert!(headers.contains(expected_ct), "path={path} headers={headers}");
            if expect_sw_header {
                assert!(headers.contains("service-worker-allowed: /"));
                assert!(headers.contains("cache-control: no-cache"));
            }
        }
    }

    // 1. Unauthenticated API call & query token must return 401
    let (code_unauth, _) = send_http_request(
        started.port,
        &format!(
            "GET /api/dashboard HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            started.port
        ),
    );
    assert_eq!(code_unauth, 401);

    let (code_query_key, _) = send_http_request(
        started.port,
        &format!(
            "GET /api/dashboard?token={} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            dev_a.device_key, started.port
        ),
    );
    assert_eq!(code_query_key, 401);

    // 2. Wrong device key login must return 401
    let bad_body = r#"{"deviceKey":"wrong_key"}"#;
    let (code_bad_login, _) = send_http_request(
        started.port,
        &format!(
            "POST /api/auth/login HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            started.port,
            bad_body.len(),
            bad_body
        ),
    );
    assert_eq!(code_bad_login, 401);

    // 3. Valid Device A & Device B logins return independent session tokens bound to each device.
    let login_device = |key: &str, ua: &str| {
        let body = json!({ "deviceKey": key }).to_string();
        let (code, resp) = send_http_request(
            started.port,
            &format!(
                "POST /api/auth/login HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nUser-Agent: {ua}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                started.port,
                body.len(),
            ),
        );
        assert_eq!(code, 200);
        serde_json::from_str::<Value>(&resp).unwrap()
    };
    let parsed_a = login_device(&dev_a.device_key, "Mozilla/5.0 (iPhone)");
    let parsed_b = login_device(&dev_b.device_key, "Mozilla/5.0 (Macintosh) Chrome/130");
    let token_a = parsed_a["sessionToken"].as_str().unwrap().to_string();
    let token_b = parsed_b["sessionToken"].as_str().unwrap().to_string();
    assert_eq!(parsed_a["deviceId"], dev_a.device.device_id);
    assert_eq!(parsed_b["deviceId"], dev_b.device.device_id);

    // Plaintext keys and tokens must NEVER appear in dashboard or on disk.
    let (code_dash, dashboard_json) = send_http_request(
        started.port,
        &format!(
            "GET /api/dashboard HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            started.port, token_a
        ),
    );
    assert_eq!(code_dash, 200);
    let dashboard: Value = serde_json::from_str(&dashboard_json).unwrap();
    assert!(dashboard["webServer"].as_object().is_some_and(|s| !s.contains_key("accessKey")));
    assert!(!dashboard_json.contains(&dev_a.device_key));
    assert!(!dashboard_json.contains(&dev_b.device_key));
    assert!(!dashboard_json.contains(&token_a));
    let on_disk_sessions = fs::read_to_string(data_dir.join("sessions.json")).unwrap();
    assert!(!on_disk_sessions.contains(&dev_a.device_key));
    assert!(!on_disk_sessions.contains(&dev_b.device_key));
    assert!(!on_disk_sessions.contains(&token_a));

    let (preview_unauth, _) = send_http_request(
        started.port,
        &format!(
            "POST /api/t3/apply/preview HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            started.port
        ),
    );
    assert_eq!(preview_unauth, 401);
    let post_t3 = |route: &str, body: &str| {
        send_http_request(
            started.port,
            &format!(
                "POST {route} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                started.port, token_a, body.len()
            ),
        )
    };
    let (preview_code, preview_body) = post_t3("/api/t3/apply/preview", "{}");
    assert_eq!(preview_code, 200);
    let plan: Value = serde_json::from_str(&preview_body).unwrap();
    assert_eq!(plan["selected"], json!([]));
    let (apply_code, apply_body) = post_t3("/api/t3/apply", &preview_body);
    assert_eq!(apply_code, 200);
    let applied: Value = serde_json::from_str(&apply_body).unwrap();
    assert_eq!(applied["removedCount"], 0);

    // 4. Web clients cannot manage devices or mutate bind settings (Desktop host built-in authority only).
    for route in [
        "/api/web-server/rotate-key",
        "/api/web-server/devices/create",
        "/api/web-server/devices/rotate",
        "/api/web-server/devices/rename",
        "/api/web-server/revoke-device",
        "/api/web-server/revoke-all",
    ] {
        let (code, _) = send_http_request(
            started.port,
            &format!(
                "POST {route} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
                started.port, token_a
            ),
        );
        assert_eq!(code, 403, "route {route} must be desktop-only");
    }

    let requested_config = json!({
        "allowLan": true,
        "bindHost": "0.0.0.0",
        "autoStart": false,
        "port": started.port,
        "requireAuth": false
    }).to_string();
    let (config_code, _) = send_http_request(
        started.port,
        &format!(
            "POST /api/web-server/config HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            started.port, token_a, requested_config.len(), requested_config
        ),
    );
    assert_eq!(config_code, 400);
    assert!(!service.get_web_server_status(None).await.unwrap().allow_lan);

    // 5. Persistence failures must NOT mutate in-memory device authorizations.
    let sessions_path = data_dir.join("sessions.json");
    let saved_sessions = data_dir.join("sessions-fixture.json");
    fs::rename(&sessions_path, &saved_sessions).unwrap();
    fs::create_dir(&sessions_path).unwrap();
    assert!(service.revoke_web_device(&dev_a.device.device_id).await.is_err());
    assert!(service.rotate_web_device_key(&dev_a.device.device_id).await.is_err());
    assert_eq!(service.get_web_server_status(None).await.unwrap().devices.len(), 2);
    fs::remove_dir(&sessions_path).unwrap();
    fs::rename(&saved_sessions, &sessions_path).unwrap();

    // 6. Rotating ONLY Device A invalidates Device A's old key & session while Device B stays unaffected.
    let rotated_a = service
        .rotate_web_device_key(&dev_a.device.device_id)
        .await
        .unwrap();
    assert_ne!(rotated_a.device_key, dev_a.device_key);
    assert!(!service.auth_status(Some(&dev_a.device_key), "127.0.0.1", "test").await.unwrap().authenticated);
    assert!(!service.auth_status(Some(&token_a), "127.0.0.1", "test").await.unwrap().authenticated);
    assert!(service.auth_status(Some(&rotated_a.device_key), "127.0.0.1", "test").await.unwrap().authenticated);
    assert!(service.auth_status(Some(&token_b), "127.0.0.1", "test").await.unwrap().authenticated);

    // 7. Revoking ONLY Device A leaves Device B completely unaffected.
    let after_revoke_a = service.revoke_web_device(&dev_a.device.device_id).await.unwrap();
    assert_eq!(after_revoke_a.devices.len(), 1);
    assert_eq!(after_revoke_a.devices[0].device_id, dev_b.device.device_id);
    assert!(!service.auth_status(Some(&rotated_a.device_key), "127.0.0.1", "test").await.unwrap().authenticated);
    let (code_b_still_ok, _) = send_http_request(
        started.port,
        &format!(
            "GET /api/dashboard HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            started.port, token_b
        ),
    );
    assert_eq!(code_b_still_ok, 200);

    // 8. Legacy v1 sessions.json migrates seamlessly on reload.
    let legacy_dir = temp.path().join("legacy-v1-data");
    fs::create_dir_all(&legacy_dir).unwrap();
    let legacy_token = format!("st_{}", "0123456789abcdef".repeat(2));
    let now = chrono::Utc::now().to_rfc3339();
    write_json_atomic_0600(
        &legacy_dir.join("sessions.json"),
        &json!({
            "sessions": [{
                "sessionId": "dev_legacy001",
                "sessionToken": legacy_token,
                "deviceName": "Legacy Browser",
                "remoteIp": "127.0.0.1",
                "userAgent": "Safari",
                "createdAt": now,
                "lastSeenAt": now
            }]
        }),
    )
    .unwrap();
    let migrated_service = isolated_service(legacy_dir);
    let migrated_auth = migrated_service
        .auth_status(Some(&legacy_token), "127.0.0.1", "Safari")
        .await
        .unwrap();
    assert!(migrated_auth.authenticated);
    assert_eq!(migrated_auth.device_name.as_deref(), Some("Legacy Browser"));

    let stopped = t3_antigravity_manager_lib::http_bridge::stop_embedded_web_server(&service)
        .await
        .unwrap();
    assert!(!stopped.running);
}

#[tokio::test]
async fn manual_add_auto_defaults_and_proxy_inheritance_resyncs_t3() {
    let temp = TempDir::new().unwrap();
    let data_dir = temp.path().join("data");
    let fake_t3 = temp.path().join("fake_t3");
    fs::create_dir_all(fake_t3.join("userdata")).unwrap();

    let service = isolated_service(data_dir.clone());
    service
        .update_settings(UpdateSettingsInput {
            data_dir: None,
            agy_binary_path: None,
            t3_dir: Some(fake_t3.to_string_lossy().to_string()),
            stagger_delay_ms: None,
            quota_concurrency: None,
            probe_concurrency: None,
            auto_refresh_on_enter: None,
            auto_refresh_interval_minutes: None,
            close_to_tray: None,
            t3_apply: None,
            global_proxy: Some(GlobalProxySettings {
                proxy_url: "http://127.0.0.1:7890".to_string(),
                no_proxy: "localhost,127.0.0.1".to_string(),
            }),
            saved_proxies: None,
            default_oauth_client_id: None,
            default_oauth_client_secret: None,
            clear_default_oauth_client_secret: None,
            web_server: None,
            ..Default::default()
        })
        .await
        .unwrap();

    // 1. Manual add without alias or accent_color auto-populates both + syncs into T3 Code
    let added = service
        .add_manual_account(t3_antigravity_manager_lib::services::AddManualAccountInput {
            email: Some("alice.work@example.com".to_string()),
            alias: None,
            accent_color: None,
            refresh_token: "1//0example-manual-refresh".to_string(),
            access_token: None,
            proxy: None,
            tier: None,
            locked: None,
            notes: None,
            sync_to_t3: Some(true),
            on_duplicate: None,
        })
        .await
        .expect("manual add");

    assert_eq!(added.alias.as_deref(), Some("alice.work"));
    assert!(added.accent_color.starts_with('#'));
    assert!(added.t3_live_status.injected);
    assert_eq!(
        added.t3_live_status.display_name.as_deref(),
        Some("alice.work")
    );

    // 2. Updating global proxy automatically re-syncs inherited T3 instances
    let updated_settings = service
        .update_settings(UpdateSettingsInput {
            data_dir: None,
            agy_binary_path: None,
            t3_dir: None,
            stagger_delay_ms: None,
            quota_concurrency: None,
            probe_concurrency: None,
            auto_refresh_on_enter: Some(false),
            auto_refresh_interval_minutes: None,
            close_to_tray: Some(false),
            t3_apply: None,
            global_proxy: Some(GlobalProxySettings {
                proxy_url: "http://127.0.0.1:7898".to_string(),
                no_proxy: "localhost,127.0.0.1".to_string(),
            }),
            saved_proxies: None,
            default_oauth_client_id: None,
            default_oauth_client_secret: None,
            clear_default_oauth_client_secret: None,
            web_server: None,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(!updated_settings.auto_refresh_on_enter);
    assert!(updated_settings
        .saved_proxies
        .iter()
        .any(|p| p == "http://127.0.0.1:7898"));

    let t3_raw = fs::read_to_string(fake_t3.join("userdata").join("settings.json")).unwrap();
    assert!(t3_raw.contains("http://127.0.0.1:7898"));

    // 3. Editing account alias + accent_color automatically updates T3 settings.json too
    let edited = service
        .update_account(t3_antigravity_manager_lib::services::UpdateAccountInput {
            id: added.id.clone(),
            email: None,
            alias: Some("Team Main".to_string()),
            accent_color: Some("#6366F1".to_string()),
            label: None,
            notes: None,
            tier: None,
            disabled: None,
            locked: None,
            t3_apply_locked: None,
            proxy: None,
        })
        .await
        .expect("update account");

    assert_eq!(edited.alias.as_deref(), Some("Team Main"));
    assert_eq!(edited.accent_color, "#6366F1");
    assert_eq!(
        edited.t3_live_status.display_name.as_deref(),
        Some("Team Main")
    );
    assert_eq!(
        edited.t3_live_status.accent_color.as_deref(),
        Some("#6366F1")
    );
}

#[tokio::test]
async fn test_models_parsing_ultra_tier_lock_protection_and_applied_targets() {
    // 1. Parse official `agy models` stdout cleanly (filtering banner line)
    let raw_models = "\
Fetching available models...\n\
gemini-4-neon-high\tGemini 4 Neon (High)\n\
claude-opus-5-5-thinking-low\tClaude Opus 5.5 Thinking (Low)\n\
gemini-4-hydrogen-medium\tGemini 4 Hydrogen (Medium)\n";
    let parsed_models = parse_agy_models_output(raw_models);
    assert_eq!(parsed_models.len(), 3);
    assert_eq!(parsed_models[0].id, "gemini-4-neon-high");
    assert_eq!(parsed_models[1].name, "Claude Opus 5.5 Thinking (Low)");

    // 2. The adapter recognizes an explicit Ultra tier.
    let ultra_cpa = r#"[{"type":"antigravity","email":"ultra@example.com","refresh_token":"1//0ultra","tier":"ultra"}]"#;
    let parsed = parse_import_json(ultra_cpa, None).expect("parse ultra");
    assert_eq!(parsed.accounts[0].tier, AccountTier::Ultra);

    // 3. Service lock protection + applied_targets.
    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let fake_t3 = tmp.path().join("t3");
    fs::create_dir_all(fake_t3.join("userdata")).unwrap();
    write_json_atomic_0600(
        &fake_t3.join("userdata").join("settings.json"),
        &json!({ "providerInstances": {} }),
    )
    .unwrap();

    let service = isolated_service(data_dir);
    service
        .update_settings(UpdateSettingsInput {
            data_dir: None,
            agy_binary_path: None,
            t3_dir: Some(fake_t3.to_string_lossy().to_string()),
            stagger_delay_ms: Some(0),
            quota_concurrency: None,
            probe_concurrency: None,
            auto_refresh_on_enter: Some(false),
            auto_refresh_interval_minutes: None,
            close_to_tray: None,
            t3_apply: None,
            global_proxy: None,
            saved_proxies: None,
            default_oauth_client_id: None,
            default_oauth_client_secret: None,
            clear_default_oauth_client_secret: None,
            web_server: None,
            ..Default::default()
        })
        .await
        .unwrap();

    let added = service
        .add_manual_account(t3_antigravity_manager_lib::services::AddManualAccountInput {
            email: Some("locked.user@example.com".to_string()),
            alias: Some("Locked User".to_string()),
            accent_color: None,
            refresh_token: "1//0example-locked-rt".to_string(),
            access_token: None,
            proxy: None,
            tier: Some(AccountTier::Ultra),
            locked: Some(true),
            notes: None,
            sync_to_t3: Some(true),
            on_duplicate: None,
        })
        .await
        .expect("add locked ultra account");

    assert_eq!(added.tier, AccountTier::Ultra);
    assert!(added.locked);
    assert!(!added.capabilities.editable);
    assert!(!added.capabilities.can_delete);
    assert!(added.applied_targets.iter().any(|t| t.kind == "t3" && t.active));

    // Mutating alias while locked must fail
    let err = service
        .update_account(t3_antigravity_manager_lib::services::UpdateAccountInput {
            id: added.id.clone(),
            email: None,
            alias: Some("Blocked".to_string()),
            accent_color: None,
            label: None,
            notes: None,
            tier: None,
            disabled: None,
            locked: None,
            t3_apply_locked: None,
            proxy: None,
        })
        .await
        .expect_err("locked edit should fail");
    assert!(err.contains("锁定"));

    // Deleting while locked must fail
    let del_err = service
        .delete_account(&added.id, false)
        .await
        .expect_err("locked delete should fail");
    assert!(del_err.contains("锁定"));

    // Unlocking + editing succeeds
    let unlocked = service
        .update_account(t3_antigravity_manager_lib::services::UpdateAccountInput {
            id: added.id.clone(),
            email: None,
            alias: Some("Editable Now".to_string()),
            accent_color: None,
            label: None,
            notes: None,
            tier: None,
            disabled: None,
            locked: Some(false),
            t3_apply_locked: None,
            proxy: None,
        })
        .await
        .expect("unlock and update");
    assert!(!unlocked.locked);
    assert!(unlocked.capabilities.editable);
    assert_eq!(unlocked.alias.as_deref(), Some("Editable Now"));

    // Updating an account to an existing email (case-insensitive) is rejected cleanly.
    let second = service
        .add_manual_account(t3_antigravity_manager_lib::services::AddManualAccountInput {
            email: Some("second.user@example.com".to_string()),
            alias: Some("Second User".to_string()),
            accent_color: None,
            refresh_token: "1//0example-second-rt".to_string(),
            access_token: None,
            proxy: None,
            tier: None,
            locked: None,
            notes: None,
            sync_to_t3: Some(false),
            on_duplicate: None,
        })
        .await
        .expect("add second manual account");

    let dup_email_err = service
        .update_account(t3_antigravity_manager_lib::services::UpdateAccountInput {
            id: second.id.clone(),
            email: Some("LOCKED.USER@example.com".to_string()),
            alias: None,
            accent_color: None,
            label: None,
            notes: None,
            tier: None,
            disabled: None,
            locked: None,
            t3_apply_locked: None,
            proxy: None,
        })
        .await
        .expect_err("duplicate email update must fail");
    assert!(dup_email_err.contains("已存在"));

    let renamed = service
        .update_account(t3_antigravity_manager_lib::services::UpdateAccountInput {
            id: second.id.clone(),
            email: Some("renamed.second@example.com".to_string()),
            alias: None,
            accent_color: None,
            label: None,
            notes: None,
            tier: None,
            disabled: None,
            locked: None,
            t3_apply_locked: None,
            proxy: None,
        })
        .await
        .expect("unique email rename should succeed");
    assert_eq!(renamed.email, "renamed.second@example.com");

    // 5. Legacy v2 pool.json with disabled=true auto-migrates cleanly, while v4 preserves disabled + healthStatus.
    let legacy_data_dir = tmp.path().join("legacy-v2-data");
    fs::create_dir_all(&legacy_data_dir).unwrap();
    write_json_atomic_0600(
        &legacy_data_dir.join("pool.json"),
        &json!({
            "version": 2,
            "accounts": [{
                "id": "acc_legacy_disabled",
                "email": "legacy.disabled@example.com",
                "sourceFormat": "manual",
                "tier": "pro",
                "disabled": true,
                "healthStatus": "disabled",
                "oauth": { "refreshToken": "1//0example-legacy-disabled" },
                "createdAt": "2026-01-01T00:00:00Z",
                "updatedAt": "2026-01-01T00:00:00Z"
            }]
        }),
    )
    .unwrap();
    let migrated_pool = t3_antigravity_manager_lib::store::load_pool(&legacy_data_dir).unwrap();
    assert_eq!(migrated_pool.version, 6);
    assert!(!migrated_pool.accounts[0].disabled);
    assert_eq!(migrated_pool.accounts[0].health_status, AccountHealthStatus::Unchecked);

    let v4_data_dir = tmp.path().join("v4-disabled-data");
    fs::create_dir_all(&v4_data_dir).unwrap();
    write_json_atomic_0600(
        &v4_data_dir.join("pool.json"),
        &json!({
            "version": 4,
            "accounts": [{
                "id": "acc_v4_disabled",
                "email": "v4.disabled@example.com",
                "sourceFormat": "manual",
                "tier": "pro",
                "disabled": true,
                "healthStatus": "tos_violation",
                "oauth": { "refreshToken": "1//0example-v4-disabled" },
                "createdAt": "2026-01-01T00:00:00Z",
                "updatedAt": "2026-01-01T00:00:00Z"
            }]
        }),
    )
    .unwrap();
    let v4_pool = t3_antigravity_manager_lib::store::load_pool(&v4_data_dir).unwrap();
    assert!(v4_pool.accounts[0].disabled);
    assert_eq!(v4_pool.accounts[0].health_status, AccountHealthStatus::TosViolation);
}

#[cfg(unix)]
#[tokio::test]
async fn resolve_rt_account_caches_quota_for_add_manual_account() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let fake_t3 = tmp.path().join("t3");
    fs::create_dir_all(fake_t3.join("userdata")).unwrap();
    write_json_atomic_0600(
        &fake_t3.join("userdata").join("settings.json"),
        &json!({ "providerInstances": {} }),
    )
    .unwrap();

    let mock_agy = tmp.path().join("mock-agy");
    let calls_log = tmp.path().join("agy-calls.log");
    let script = format!(
        r#"#!/bin/sh
echo "$1" >> "{log}"
if [ "$1" = "usage" ]; then
  mkdir -p "./usage-home/.gemini/antigravity-cli"
  cat > "./usage-home/.gemini/antigravity-cli/antigravity-oauth-token" <<'EOF'
{{"email":"resolved.cache@example.com","access_token":"example-resolved-token"}}
EOF
  printf '%s\n' '{{"ok":true,"status":"SUCCESS","command":{{"data":{{"groups":[{{"name":"Gemini Models","buckets":[{{"id":"b1","model":"gemini-3.1-pro-high","window":"24h","remainingFraction":0.91,"resetTime":"2026-12-08T00:00:00Z"}}]}},{{"name":"Claude and GPT models","buckets":[{{"id":"b2","model":"claude-opus-4-6-thinking","window":"24h","remainingFraction":0.82}}]}}]}}}}}}'
  exit 0
fi
exit 0
"#,
        log = calls_log.display()
    );
    fs::write(&mock_agy, script).unwrap();
    let mut perms = fs::metadata(&mock_agy).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&mock_agy, perms).unwrap();

    let service = isolated_service(data_dir);
    service
        .update_settings(UpdateSettingsInput {
            data_dir: None,
            agy_binary_path: Some(mock_agy.to_string_lossy().to_string()),
            t3_dir: Some(fake_t3.to_string_lossy().to_string()),
            stagger_delay_ms: Some(0),
            quota_concurrency: None,
            probe_concurrency: None,
            auto_refresh_on_enter: Some(false),
            auto_refresh_interval_minutes: None,
            close_to_tray: None,
            t3_apply: None,
            global_proxy: None,
            saved_proxies: None,
            default_oauth_client_id: None,
            default_oauth_client_secret: None,
            clear_default_oauth_client_secret: None,
            web_server: None,
            ..Default::default()
        })
        .await
        .unwrap();

    let resolved = service
        .resolve_rt_account(t3_antigravity_manager_lib::services::ResolveRtInput {
            refresh_token: "1//0example-cache-rt".to_string(),
            proxy: None,
        })
        .await
        .expect("resolve rt");
    assert!(resolved.resolved);
    assert_eq!(resolved.email.as_deref(), Some("resolved.cache@example.com"));
    assert_eq!(resolved.quota.as_ref().map(|q| q.groups.len()), Some(2));
    assert_eq!(resolved.health_status, AccountHealthStatus::Healthy);

    let added = service
        .add_manual_account(t3_antigravity_manager_lib::services::AddManualAccountInput {
            email: Some("resolved.cache@example.com".to_string()),
            alias: None,
            accent_color: None,
            refresh_token: "1//0example-cache-rt".to_string(),
            access_token: None,
            proxy: None,
            tier: None,
            locked: None,
            notes: None,
            sync_to_t3: Some(false),
            on_duplicate: None,
        })
        .await
        .expect("add manual account reuses resolved cache");
    assert_eq!(added.email, "resolved.cache@example.com");
    assert_eq!(added.quota.as_ref().map(|q| q.groups.len()), Some(2));
    assert_eq!(added.health_status, AccountHealthStatus::Healthy);

    let usage_calls = fs::read_to_string(&calls_log)
        .unwrap()
        .lines()
        .filter(|line| *line == "usage")
        .count();
    assert_eq!(usage_calls, 1, "add_manual_account must reuse resolved_rt_cache without re-running agy usage");
}

#[cfg(unix)]
#[tokio::test]
async fn update_account_allows_manual_tier_editing_and_preserves_during_quota_refresh() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let data_dir = tmp.path().join("data");
    let fake_t3 = tmp.path().join("t3");
    fs::create_dir_all(fake_t3.join("userdata")).unwrap();
    write_json_atomic_0600(
        &fake_t3.join("userdata").join("settings.json"),
        &json!({ "providerInstances": {} }),
    )
    .unwrap();

    let mock_agy = tmp.path().join("mock-agy");
    let script = r#"#!/bin/sh
if [ "$1" = "usage" ]; then
  printf '%s\n' '{"ok":true,"status":"SUCCESS","command":{"data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"b1","window":"5h","remainingFraction":0.95}]}]}}}'
  exit 0
fi
if [ "$1" = "models" ]; then
  printf 'gemini-3.1-pro-high\tGemini 3.1 Pro (High)\n'
  exit 0
fi
exit 0
"#;
    fs::write(&mock_agy, script).unwrap();
    let mut perms = fs::metadata(&mock_agy).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&mock_agy, perms).unwrap();

    let service = isolated_service(data_dir);
    service
        .update_settings(UpdateSettingsInput {
            data_dir: None,
            agy_binary_path: Some(mock_agy.to_string_lossy().to_string()),
            t3_dir: Some(fake_t3.to_string_lossy().to_string()),
            stagger_delay_ms: Some(0),
            quota_concurrency: None,
            probe_concurrency: None,
            auto_refresh_on_enter: Some(false),
            auto_refresh_interval_minutes: None,
            close_to_tray: None,
            t3_apply: None,
            global_proxy: None,
            saved_proxies: None,
            default_oauth_client_id: None,
            default_oauth_client_secret: None,
            clear_default_oauth_client_secret: None,
            web_server: None,
            ..Default::default()
        })
        .await
        .unwrap();

    let added = service
        .add_manual_account(AddManualAccountInput {
            email: Some("tier.edit@example.com".to_string()),
            alias: None,
            accent_color: None,
            refresh_token: "1//0example-tier-edit-rt".to_string(),
            access_token: None,
            proxy: None,
            tier: None,
            locked: Some(false),
            notes: None,
            sync_to_t3: Some(false),
            on_duplicate: None,
        })
        .await
        .unwrap();
    assert_eq!(added.tier, AccountTier::Unknown);
    assert!(added.capabilities.can_edit_tier);

    let updated = service
        .update_account(UpdateAccountInput {
            id: added.id.clone(),
            email: None,
            alias: None,
            accent_color: None,
            label: None,
            notes: None,
            tier: Some(AccountTier::Ultra5),
            disabled: None,
            locked: None,
            t3_apply_locked: None,
            proxy: None,
        })
        .await
        .unwrap();
    assert_eq!(updated.tier, AccountTier::Ultra5);

    let refreshed = service.refresh_single_quota(&added.id).await.unwrap();
    assert_eq!(refreshed.tier, AccountTier::Ultra5);

    // Clearing back to Auto (`Unknown`) restores heuristic tier immediately from cached quota/models.
    let reset_auto = service
        .update_account(UpdateAccountInput {
            id: added.id.clone(),
            email: None,
            alias: None,
            accent_color: None,
            label: None,
            notes: None,
            tier: Some(AccountTier::Unknown),
            disabled: None,
            locked: None,
            t3_apply_locked: None,
            proxy: None,
        })
        .await
        .unwrap();
    assert_eq!(reset_auto.tier, AccountTier::Pro);

    let locked = service
        .update_account(UpdateAccountInput {
            id: added.id.clone(),
            email: None,
            alias: None,
            accent_color: None,
            label: None,
            notes: None,
            tier: None,
            disabled: None,
            locked: Some(true),
            t3_apply_locked: None,
            proxy: None,
        })
        .await
        .unwrap();
    assert!(!locked.capabilities.can_edit_tier);
}

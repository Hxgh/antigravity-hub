use std::fs;
use std::path::Path;

use serde_json::{json, Value};
use t3_antigravity_manager_lib::models::{AccountModelInfo, AccountRecord, AppSettings};
use t3_antigravity_manager_lib::t3_sync::{
    read_t3_hidden_models, remove_t3_instance, sync_account_to_t3, t3_client_settings_path,
    t3_settings_path, toggle_t3_instance_enabled, SyncT3Input,
};

fn fixture() -> (AppSettings, AccountRecord) {
    let settings = serde_json::from_value(json!({
        "dataDir": "",
        "agyBinaryPath": "agy",
        "t3Dir": "",
        "staggerDelayMs": 500,
        "globalProxy": {}
    }))
    .unwrap();
    let account = serde_json::from_value(json!({
        "id": "fixture-account",
        "email": "user@example.com",
        "sourceFormat": "manual",
        "tier": "unknown",
        "healthStatus": "unchecked",
        "oauth": {
            "refreshToken": "example-refresh",
            "accessToken": "example-access",
            "expiry": "2026-01-01T00:00:00Z"
        },
        "createdAt": "2026-01-01T00:00:00Z",
        "updatedAt": "2026-01-01T00:00:00Z"
    }))
    .unwrap();
    (settings, account)
}

fn sync(display_name: &str, accent_color: &str, hidden_models: &[&str]) -> SyncT3Input {
    SyncT3Input {
        instance_id: Some("antigravity-fixture".into()),
        display_name: display_name.into(),
        accent_color: accent_color.into(),
        enabled: true,
        sync_cache: true,
        hidden_models: Some(hidden_models.iter().map(|slug| slug.to_string()).collect()),
    }
}

fn count_settings_backups(t3_dir: &Path, prefix: &str) -> usize {
    fs::read_dir(t3_dir.join("userdata"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(prefix))
        .count()
}

#[test]
fn presentation_and_hidden_models_only_write_their_changed_settings() {
    let temp = tempfile::tempdir().unwrap();
    let t3 = temp.path();
    let (settings, mut account) = fixture();
    let first = sync_account_to_t3(
        t3,
        &settings,
        &mut account,
        sync("Original", "#123456", &["example-a"]),
    )
    .unwrap();
    let token_path = Path::new(&first.sandbox_dir).join("antigravity-acp/antigravity-oauth-token");
    let mut refreshed_token: Value =
        serde_json::from_slice(&fs::read(&token_path).unwrap()).unwrap();
    refreshed_token["token"]["access_token"] = json!("example-refreshed-access");
    refreshed_token["token"]["expiry"] = json!("2026-02-01T00:00:00Z");
    let refreshed = refreshed_token.to_string().into_bytes();
    fs::write(&token_path, &refreshed).unwrap();
    let cache = fs::read(&first.cache_path).unwrap();
    let preferences = fs::read(t3_client_settings_path(t3)).unwrap();
    let old_settings = fs::read(t3_settings_path(t3)).unwrap();

    let renamed = sync_account_to_t3(
        t3,
        &settings,
        &mut account,
        sync("Renamed", "#ABCDEF", &["example-a"]),
    )
    .unwrap();
    assert!(!renamed.cache_synced);
    assert_eq!(fs::read(renamed.backup_path).unwrap(), old_settings);
    assert_eq!(fs::read(&token_path).unwrap(), refreshed);
    assert_eq!(fs::read(&first.cache_path).unwrap(), cache);
    assert_eq!(fs::read(t3_client_settings_path(t3)).unwrap(), preferences);
    assert_eq!(count_settings_backups(t3, "client-settings.json.bak-"), 0);

    let renamed_settings = fs::read(t3_settings_path(t3)).unwrap();
    let mut expected: Value = serde_json::from_slice(&old_settings).unwrap();
    expected["providerInstances"]["antigravity-fixture"]["displayName"] = json!("Renamed");
    expected["providerInstances"]["antigravity-fixture"]["accentColor"] = json!("#ABCDEF");
    assert_eq!(
        serde_json::from_slice::<Value>(&renamed_settings).unwrap(),
        expected
    );

    let updated = sync_account_to_t3(
        t3,
        &settings,
        &mut account,
        sync("Renamed", "#ABCDEF", &["example-b", "example-a"]),
    )
    .unwrap();
    assert!(updated.backup_path.is_empty());
    assert!(!updated.cache_synced);
    assert_eq!(fs::read(t3_settings_path(t3)).unwrap(), renamed_settings);
    assert_eq!(fs::read(&token_path).unwrap(), refreshed);
    assert_eq!(fs::read(&first.cache_path).unwrap(), cache);
    assert_eq!(
        read_t3_hidden_models(t3, "antigravity-fixture"),
        ["example-b", "example-a"]
    );
    assert_eq!(count_settings_backups(t3, "settings.json.bak-"), 1);
    assert_eq!(count_settings_backups(t3, "client-settings.json.bak-"), 1);

    let updated_preferences = fs::read(t3_client_settings_path(t3)).unwrap();
    let repeated = sync_account_to_t3(
        t3,
        &settings,
        &mut account,
        sync("Renamed", "#ABCDEF", &["example-a", "example-b"]),
    )
    .unwrap();
    assert!(repeated.backup_path.is_empty());
    assert!(!repeated.cache_synced);
    assert_eq!(
        fs::read(t3_client_settings_path(t3)).unwrap(),
        updated_preferences
    );
    assert_eq!(count_settings_backups(t3, "client-settings.json.bak-"), 1);
}

#[test]
fn runtime_changes_and_damaged_files_still_sync() {
    let temp = tempfile::tempdir().unwrap();
    let t3 = temp.path();
    let (mut settings, mut account) = fixture();
    let original =
        sync_account_to_t3(t3, &settings, &mut account, sync("Fixture", "#123456", &[])).unwrap();
    let token_path = Path::new(&original.sandbox_dir).join("antigravity-acp/acp_token.json");
    fs::write(&token_path, b"invalid JSON").unwrap();
    settings.global_proxy.proxy_url = "http://127.0.0.1:7890".into();
    account.oauth.refresh_token = "example-replaced-refresh".into();
    let mut input = sync("Fixture", "#123456", &[]);
    input.enabled = false;
    let updated = sync_account_to_t3(t3, &settings, &mut account, input).unwrap();
    assert!(updated.cache_synced);
    assert!(Path::new(&updated.backup_path).is_file());
    let current: Value = serde_json::from_slice(&fs::read(t3_settings_path(t3)).unwrap()).unwrap();
    let provider = &current["providerInstances"]["antigravity-fixture"];
    assert_eq!(provider["enabled"], false);
    assert!(provider["environment"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| { item["name"] == "HTTPS_PROXY" && item["value"] == "http://127.0.0.1:7890" }));
    let token: Value = serde_json::from_slice(&fs::read(token_path).unwrap()).unwrap();
    assert_eq!(token["refresh_token"], "example-replaced-refresh");
    assert!(!t3_client_settings_path(t3).exists());

    account.oauth.refresh_token = "example-refresh-again".into();
    let mut input = sync("Fixture", "#123456", &[]);
    input.enabled = false;
    let updated = sync_account_to_t3(t3, &settings, &mut account, input).unwrap();
    assert!(updated.cache_synced);
    assert!(updated.backup_path.is_empty());
    let token: Value = serde_json::from_slice(
        &fs::read(Path::new(&updated.sandbox_dir).join("antigravity-acp/acp_token.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(token["refresh_token"], "example-refresh-again");
}

#[test]
fn an_enabled_instance_must_keep_one_known_model_visible() {
    let temp = tempfile::tempdir().unwrap();
    let t3 = temp.path();
    let (settings, mut account) = fixture();
    account.available_models.push(AccountModelInfo {
        id: "example-a".into(),
        name: "Example A".into(),
    });
    assert!(sync_account_to_t3(
        t3,
        &settings,
        &mut account,
        sync("Fixture", "#123456", &["example-a"])
    )
    .is_err());
    assert!(!t3_settings_path(t3).exists());
    assert!(!t3_client_settings_path(t3).exists());

    let mut input = sync("Fixture", "#123456", &["example-a"]);
    input.enabled = false;
    sync_account_to_t3(t3, &settings, &mut account, input).unwrap();
    assert!(
        toggle_t3_instance_enabled(t3, "antigravity-fixture", true, Some(&mut account)).is_err()
    );
    assert!(!account.t3_binding.unwrap().enabled);
}

#[test]
fn another_provider_cannot_be_changed_by_antigravity_sync() {
    let temp = tempfile::tempdir().unwrap();
    let t3 = temp.path();
    let (settings, mut account) = fixture();
    let path = t3_settings_path(t3);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let config = json!({"providerInstances": {"existing-provider": {
        "driver": "codex",
        "enabled": true
    }}})
    .to_string();
    fs::write(&path, &config).unwrap();
    let mut input = sync("Fixture", "#123456", &[]);
    input.instance_id = Some("existing-provider".into());
    assert!(sync_account_to_t3(t3, &settings, &mut account, input).is_err());
    assert!(toggle_t3_instance_enabled(t3, "existing-provider", false, None).is_err());
    assert!(remove_t3_instance(t3, "existing-provider", true, None).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), config);
}

#[test]
fn bidirectional_token_sync_pulls_fresher_t3_token_and_updates_matching_cli_default() {
    use t3_antigravity_manager_lib::fs_safe::write_json_atomic_0600;
    use t3_antigravity_manager_lib::t3_sync::{
        agy_cli_token_file_path, set_account_as_agy_cli_default,
        sync_single_account_tokens_with_targets, t3_sandbox_dir,
    };

    let temp = tempfile::tempdir().unwrap();
    let data_dir = temp.path().join("data");
    let t3_dir = temp.path().join("t3");
    let cli_home = temp.path().join("cli-home");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&t3_dir).unwrap();
    fs::create_dir_all(&cli_home).unwrap();

    let (mut settings, mut account) = fixture();
    settings.data_dir = data_dir.to_string_lossy().into_owned();
    settings.t3_dir = t3_dir.to_string_lossy().into_owned();
    account.oauth.refresh_token = "1//0example-initial-rt".into();
    account.oauth.access_token = Some("ya29.example-old-at".into());
    account.oauth.expiry = Some("2026-01-01T01:00:00Z".into());

    sync_account_to_t3(
        &t3_dir,
        &settings,
        &mut account,
        sync("Fixture", "#123456", &[]),
    )
    .unwrap();
    set_account_as_agy_cli_default(&account, Some(&cli_home)).unwrap();
    let settings_before = fs::read_to_string(t3_settings_path(&t3_dir)).unwrap();

    // T3 sandbox refreshes AT (and rotates RT) with a strictly newer expiry.
    let sandbox_dir = t3_sandbox_dir(&t3_dir, "antigravity-fixture");
    let t3_acp_token = sandbox_dir.join("antigravity-acp/antigravity-oauth-token");
    write_json_atomic_0600(
        &t3_acp_token,
        &json!({
            "token": {
                "access_token": "ya29.example-fresher-t3-at",
                "refresh_token": "1//0example-rotated-rt",
                "token_type": "Bearer",
                "expiry": "2026-06-01T12:00:00Z"
            },
            "id_token_email": "user@example.com"
        }),
    )
    .unwrap();

    let changed = sync_single_account_tokens_with_targets(
        &data_dir,
        &settings,
        &mut account,
        &[],
        Some(&cli_home),
    );
    assert!(changed);
    assert_eq!(
        account.oauth.access_token.as_deref(),
        Some("ya29.example-fresher-t3-at")
    );
    assert_eq!(account.oauth.refresh_token, "1//0example-rotated-rt");
    assert_eq!(
        account.oauth.expiry.as_deref(),
        Some("2026-06-01T12:00:00Z")
    );
    // settings.json must not be modified by token sync.
    assert_eq!(
        fs::read_to_string(t3_settings_path(&t3_dir)).unwrap(),
        settings_before
    );

    // Matching active CLI default must receive the fresher token automatically.
    let cli_token_path = agy_cli_token_file_path(Some(&cli_home)).unwrap();
    let cli_val: Value =
        serde_json::from_slice(&fs::read(&cli_token_path).unwrap()).unwrap();
    assert_eq!(cli_val["token"]["access_token"], "ya29.example-fresher-t3-at");
    assert_eq!(cli_val["token"]["refresh_token"], "1//0example-rotated-rt");

    // Writing an OLDER token back into CLI default must NOT downgrade Hub or T3.
    write_json_atomic_0600(
        &cli_token_path,
        &json!({
            "token": {
                "access_token": "ya29.example-stale-at",
                "refresh_token": "1//0example-initial-rt",
                "token_type": "Bearer",
                "expiry": "2026-02-01T00:00:00Z"
            },
            "id_token_email": "user@example.com"
        }),
    )
    .unwrap();
    let second_sync = sync_single_account_tokens_with_targets(
        &data_dir,
        &settings,
        &mut account,
        &[],
        Some(&cli_home),
    );
    assert!(!second_sync);
    assert_eq!(
        account.oauth.access_token.as_deref(),
        Some("ya29.example-fresher-t3-at")
    );
    let repaired_cli: Value =
        serde_json::from_slice(&fs::read(&cli_token_path).unwrap()).unwrap();
    assert_eq!(
        repaired_cli["token"]["access_token"],
        "ya29.example-fresher-t3-at"
    );
}

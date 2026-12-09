use std::fs;
use std::path::Path;

use serde_json::{json, Value};
use t3_antigravity_manager_lib::models::{
    distinct_model_count, AccountModelInfo, AccountRecord, AppSettings,
};
use t3_antigravity_manager_lib::services::{AppService, T3ApplyAccount, UpdateAccountInput, UpdateSettingsInput};
use t3_antigravity_manager_lib::store::{load_pool, save_pool, save_settings, PoolFile};
use t3_antigravity_manager_lib::t3_sync::{
    default_instance_id_for_account, inspect_t3_instances, sync_account_to_t3, t3_sandbox_dir,
    t3_settings_path, SyncT3Input,
};

fn account(id: &str, tier: &str, pinned: bool) -> AccountRecord {
    serde_json::from_value(json!({
        "id": id,
        "email": format!("{id}@example.com"),
        "sourceFormat": "manual",
        "tier": tier,
        "healthStatus": "healthy",
        "t3ApplyLocked": pinned,
        "oauth": {"refreshToken": format!("fixture-refresh-{id}")},
        "createdAt": "2026-01-01T00:00:00Z",
        "updatedAt": "2026-01-01T00:00:00Z"
    }))
    .unwrap()
}

fn setup(root: &Path, limit: usize) -> (AppService, AppSettings) {
    let data_dir = root.join("data");
    let settings = serde_json::from_value(json!({
        "dataDir": data_dir,
        "t3Dir": root.join("t3"),
        "agyBinaryPath": "/fixture/agy",
        "staggerDelayMs": 500,
        "globalProxy": {},
        "t3Apply": {"limit": limit}
    }))
    .unwrap();
    save_settings(&data_dir, &settings).unwrap();
    (AppService::new(Some(data_dir)), settings)
}

fn link(settings: &AppSettings, account: &mut AccountRecord, id: &str, enabled: bool) {
    sync_account_to_t3(
        Path::new(&settings.t3_dir),
        settings,
        account,
        SyncT3Input {
            instance_id: Some(id.into()),
            display_name: format!("Fixture {id}"),
            accent_color: "#123456".into(),
            enabled,
            sync_cache: true,
            hidden_models: None,
        },
    )
    .unwrap();
}

fn save_accounts(settings: &AppSettings, accounts: Vec<AccountRecord>) {
    save_pool(
        Path::new(&settings.data_dir),
        &PoolFile {
            version: 2,
            accounts,
            ..PoolFile::default()
        },
    )
    .unwrap();
}

fn ids(accounts: &[T3ApplyAccount]) -> Vec<&str> {
    accounts.iter().map(|account| account.id.as_str()).collect()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn backup_count(t3_dir: &Path) -> usize {
    fs::read_dir(t3_dir.join("userdata"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("settings.json.bak-"))
        .count()
}

#[tokio::test]
async fn applies_ranked_candidates_and_preserves_pins_and_unmanaged_instances() {
    let temp = tempfile::tempdir().unwrap();
    let (service, settings) = setup(temp.path(), 2);
    let mut active_pin = account("active-pin", "free", true);
    let mut paused_pin = account("paused-pin", "ultra20", true);
    let mut old = account("old", "pro", false);
    let next = account("next", "ultra5", false);
    let next_id = default_instance_id_for_account(&next);
    let mut unmanaged = account("unmanaged", "ultra20", false);
    let mut contested = account("contested", "ultra20", false);
    link(&settings, &mut active_pin, "active-pin", true);
    link(&settings, &mut paused_pin, "paused-pin", false);
    link(&settings, &mut old, "old", true);
    link(&settings, &mut unmanaged, "unmanaged", true);
    link(&settings, &mut contested, "contested", true);
    unmanaged.t3_binding = None;

    let t3 = Path::new(&settings.t3_dir);
    // Keep a known binding but replace its sandbox identity, as T3 may do after reauth.
    let oauth = t3_sandbox_dir(t3, "contested").join("antigravity-acp/antigravity-oauth-token");
    let mut identity = read_json(&oauth);
    identity["id_token_email"] = json!("different@example.com");
    fs::write(&oauth, identity.to_string()).unwrap();
    let settings_path = t3_settings_path(t3);
    let mut before = read_json(&settings_path);
    before["theme"] = json!("dark");
    before["providerInstances"]["another-tool"] = json!({"driver": "other", "enabled": true});
    fs::write(&settings_path, before.to_string()).unwrap();
    let backups = backup_count(t3);

    save_accounts(&settings, vec![active_pin, paused_pin, old, next, unmanaged, contested]);
    let preview = service.preview_t3_apply().await.unwrap();
    assert_eq!(ids(&preview.selected), ["active-pin", "next"]);
    assert_eq!(ids(&preview.enable), ["next"]);
    assert_eq!(ids(&preview.remove), ["old"]);
    assert_eq!(ids(&preview.locked), ["active-pin", "paused-pin"]);
    assert_eq!(preview.active_locked_count, 1);
    assert_eq!(read_json(&settings_path), before);

    let applied = service.apply_t3_selection(preview).await.unwrap();
    assert_eq!(applied.enabled_count, 4);
    assert_eq!(applied.removed_count, 1);
    let after = read_json(&settings_path);
    assert_eq!(after["theme"], before["theme"]);
    for id in ["active-pin", "paused-pin", "unmanaged", "contested", "another-tool"] {
        assert_eq!(after["providerInstances"][id], before["providerInstances"][id]);
    }
    assert_eq!(after["providerInstances"][&next_id]["enabled"], true);
    assert!(after["providerInstances"].get("old").is_none());
    assert!(t3_sandbox_dir(t3, "old").is_dir());
    assert!(t3.join("caches/old.json").is_file());
    assert_eq!(backup_count(t3), backups + 1);
    let pool = load_pool(Path::new(&settings.data_dir)).unwrap();
    assert_eq!(pool.accounts.len(), 6);
    let old = pool.accounts.iter().find(|account| account.id == "old").unwrap();
    assert!(!old.t3_binding.as_ref().unwrap().enabled);
    assert_eq!(old.t3_binding.as_ref().unwrap().display_name, "Fixture old");

    service.update_settings(serde_json::from_value::<UpdateSettingsInput>(json!({
        "globalProxy": {"proxyUrl": "http://127.0.0.1:7890"}
    })).unwrap()).await.unwrap();
    assert!(read_json(&settings_path)["providerInstances"].get("old").is_none());
    service.update_account(serde_json::from_value::<UpdateAccountInput>(json!({
        "id": "old",
        "proxy": {"mode": "direct"}
    })).unwrap()).await.unwrap();
    assert!(read_json(&settings_path)["providerInstances"].get("old").is_none());
}

#[tokio::test]
async fn rejects_changed_plans_and_preserves_existing_config_on_failed_preparation() {
    let temp = tempfile::tempdir().unwrap();
    let (service, settings) = setup(temp.path(), 1);
    let mut old = account("old", "free", false);
    let mut candidate = account("candidate", "ultra20", false);
    link(&settings, &mut old, "old", true);
    save_accounts(&settings, vec![old.clone(), candidate.clone()]);

    let stale = service.preview_t3_apply().await.unwrap();
    candidate.t3_apply_locked = true;
    save_accounts(&settings, vec![old.clone(), candidate.clone()]);
    let t3 = Path::new(&settings.t3_dir);
    let settings_path = t3_settings_path(t3);
    let before = fs::read(&settings_path).unwrap();
    assert!(service.apply_t3_selection(stale).await.is_err());
    assert_eq!(fs::read(&settings_path).unwrap(), before);

    candidate.t3_apply_locked = false;
    candidate.proxy.mode = t3_antigravity_manager_lib::models::AccountProxyMode::Custom;
    candidate.proxy.proxy_url = "fixture invalid URL".into();
    save_accounts(&settings, vec![old.clone(), candidate.clone()]);
    let invalid = service.preview_t3_apply().await.unwrap();
    assert_eq!(ids(&invalid.remove), ["old"]);
    assert!(service.apply_t3_selection(invalid).await.is_err());
    assert_eq!(fs::read(&settings_path).unwrap(), before);

    old.health_status = t3_antigravity_manager_lib::models::AccountHealthStatus::ValidationRequired;
    candidate.t3_apply_locked = true;
    save_accounts(&settings, vec![old, candidate]);
    let empty = service.preview_t3_apply().await.unwrap();
    assert!(empty.selected.is_empty());
    assert!(empty.remove.is_empty());
    assert_eq!(service.apply_t3_selection(empty).await.unwrap().removed_count, 0);
    assert_eq!(fs::read(settings_path).unwrap(), before);
}

#[tokio::test]
async fn enables_paused_instances_without_replacing_their_settings() {
    let temp = tempfile::tempdir().unwrap();
    let (service, settings) = setup(temp.path(), 1);
    let mut paused = account("paused", "pro", false);
    link(&settings, &mut paused, "paused", false);
    save_accounts(&settings, vec![paused]);
    let settings_path = t3_settings_path(Path::new(&settings.t3_dir));
    let mut expected = read_json(&settings_path);
    expected["providerInstances"]["paused"]["displayName"] = json!("Renamed in T3 Code");
    expected["providerInstances"]["paused"]["config"]["customModels"] = json!(["fixture-model"]);
    fs::write(&settings_path, expected.to_string()).unwrap();

    let preview = service.preview_t3_apply().await.unwrap();
    assert_eq!(ids(&preview.enable), ["paused"]);
    assert_eq!(service.apply_t3_selection(preview).await.unwrap().enabled_count, 1);
    expected["providerInstances"]["paused"]["enabled"] = json!(true);
    assert_eq!(read_json(&settings_path), expected);
    let pool = load_pool(Path::new(&settings.data_dir)).unwrap();
    let binding = pool.accounts[0].t3_binding.as_ref().unwrap();
    assert!(binding.enabled);
    assert_eq!(binding.display_name, "Renamed in T3 Code");
}

#[tokio::test]
async fn applying_an_account_writes_its_known_models_to_t3_cache() {
    let temp = tempfile::tempdir().unwrap();
    let (service, settings) = setup(temp.path(), 1);
    let mut candidate = account("models", "pro", false);
    candidate.available_models = vec![
        AccountModelInfo {
            id: "gemini-4-hydrogen-high".into(),
            name: "Gemini 4 Hydrogen (High)".into(),
        },
        AccountModelInfo {
            id: "gemini-4-hydrogen-low".into(),
            name: "Gemini 4 Hydrogen (Low)".into(),
        },
    ];
    let instance_id = default_instance_id_for_account(&candidate);
    save_accounts(&settings, vec![candidate]);
    let preview = service.preview_t3_apply().await.unwrap();
    assert_eq!(preview.selected[0].model_count, 1);
    service.apply_t3_selection(preview).await.unwrap();

    let cache = read_json(&Path::new(&settings.t3_dir).join("caches").join(format!("{instance_id}.json")));
    assert_eq!(cache["enabled"], true);
    assert_eq!(cache["models"][0]["slug"], "gemini-4-hydrogen");
    assert_eq!(cache["models"][0]["isDefault"], true);
    assert_eq!(cache["models"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn skips_unmanaged_native_instance_email_and_unlinked_locked_accounts() {
    let temp = tempfile::tempdir().unwrap();
    let (service, settings) = setup(temp.path(), 2);
    let native_dup = account("native", "ultra20", false);
    let locked_unlinked = account("cli-pinned", "ultra5", true);
    let eligible = account("eligible", "pro", false);

    let t3 = Path::new(&settings.t3_dir);
    fs::create_dir_all(t3.join("userdata")).unwrap();
    let settings_path = t3_settings_path(t3);
    fs::write(
        &settings_path,
        json!({
            "providerInstances": {
                "antigravity": {
                    "driver": "antigravity",
                    "displayName": "Antigravity",
                    "enabled": true
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    let native_log_dir = t3_sandbox_dir(t3, "antigravity").join("antigravity-acp/log");
    fs::create_dir_all(&native_log_dir).unwrap();
    fs::write(
        native_log_dir.join("acp-server-20261207_150000-1.log"),
        "I1207 15:00:00.000000 1 server_oauth.go:221] applyAuthResult: email=native@example.com, authMethod=consumer\n",
    )
    .unwrap();

    let all_accounts = vec![native_dup, locked_unlinked, eligible];
    let (instances, _, _) = inspect_t3_instances(t3, &all_accounts).unwrap();
    assert_eq!(instances.len(), 1);
    assert_eq!(instances[0].external_email.as_deref(), Some("native@example.com"));
    assert!(instances[0].linked_account_id.is_none());

    save_accounts(&settings, all_accounts);
    let preview = service.preview_t3_apply().await.unwrap();
    assert_eq!(ids(&preview.selected), ["eligible"]);
    assert_eq!(ids(&preview.enable), ["eligible"]);
    assert_eq!(ids(&preview.locked), ["cli-pinned"]);
    assert_eq!(preview.active_locked_count, 0);
}

#[tokio::test]
async fn preview_reports_enriched_metadata_standby_and_roundtrips_through_json() {
    let temp = tempfile::tempdir().unwrap();
    let (service, settings) = setup(temp.path(), 1);

    let mut current = account("current", "ultra", false);
    link(&settings, &mut current, "current", true);
    let standby = account("standby", "free", false);
    let locked_unlinked = account("locked", "pro", true);
    save_accounts(&settings, vec![current, standby, locked_unlinked]);

    let preview = service.preview_t3_apply().await.unwrap();
    assert_eq!(ids(&preview.selected), ["current"]);
    assert_eq!(ids(&preview.standby), ["standby"]);
    assert_eq!(ids(&preview.locked), ["locked"]);

    let selected = &preview.selected[0];
    assert!(selected.currently_enabled);
    assert!(selected.currently_linked);
    assert!(!selected.t3_apply_locked);

    let standby_entry = &preview.standby[0];
    assert!(!standby_entry.currently_enabled);
    assert!(!standby_entry.currently_linked);

    let locked_entry = &preview.locked[0];
    assert!(locked_entry.t3_apply_locked);

    // JSON round-trip preserves plan signature cleanly across IPC serialization.
    let round_tripped: t3_antigravity_manager_lib::services::T3ApplyPlan =
        serde_json::from_str(&serde_json::to_string(&preview).unwrap()).unwrap();
    let applied = service.apply_t3_selection(round_tripped).await.unwrap();
    assert_eq!(applied.enabled_count, 1);
    assert_eq!(applied.removed_count, 0);
}

#[tokio::test]
async fn preview_labels_unavailable_reasons_for_excluded_linked_accounts() {
    let temp = tempfile::tempdir().unwrap();
    let (service, settings) = setup(temp.path(), 2);

    let eligible = account("eligible", "pro", false);
    let mut missing_rt = account("no-rt", "ultra", false);
    missing_rt.oauth.refresh_token.clear();
    link(&settings, &mut missing_rt, "no-rt", false);

    let mut rate_limited = account("limited", "ultra", false);
    rate_limited.health_status = t3_antigravity_manager_lib::models::AccountHealthStatus::RateLimited;
    link(&settings, &mut rate_limited, "limited", true);

    save_accounts(&settings, vec![eligible, missing_rt, rate_limited]);
    let preview = service.preview_t3_apply().await.unwrap();
    assert_eq!(ids(&preview.selected), ["eligible"]);
    assert_eq!(ids(&preview.remove), ["no-rt", "limited"]);
    assert_eq!(preview.remove[0].unavailable_reason.as_deref(), Some("missing_rt"));
    assert!(!preview.remove[0].currently_enabled);
    assert_eq!(preview.remove[1].unavailable_reason.as_deref(), Some("health_issue"));
    assert!(preview.remove[1].currently_enabled);
}

#[tokio::test]
async fn soonest_reset_respects_min_quota_floor_and_excludes_exhausted_accounts() {
    use chrono::{Duration, Utc};
    use t3_antigravity_manager_lib::agy_runner::parse_usage_json_output;

    let temp = tempfile::tempdir().unwrap();
    let (service, settings) = setup(temp.path(), 2);

    let now = Utc::now();
    let in_5m = (now + Duration::minutes(5)).to_rfc3339();
    let in_2h = (now + Duration::hours(2)).to_rfc3339();
    let in_4h = (now + Duration::hours(4)).to_rfc3339();
    let past_1h = (now - Duration::hours(1)).to_rfc3339();

    let with_quota = |id: &str, pct: f64, reset: &str| {
        let mut acc = account(id, "pro", false);
        acc.quota = parse_usage_json_output(
            &json!({"command":{"data":{"groups":[{"name":"Gemini","buckets":[
                {"window":"5h","remaining_fraction":pct,"reset_time":reset}
            ]}]}}})
            .to_string(),
        )
        .ok();
        acc
    };

    let low_soon = with_quota("low-soon", 0.05, &in_5m);
    let sufficient_2h = with_quota("suff-2h", 0.70, &in_2h);
    let sufficient_4h = with_quota("suff-4h", 0.90, &in_4h);
    let mut exhausted_active = with_quota("exhausted-active", 0.0, &past_1h);
    link(&settings, &mut exhausted_active, "exhausted-active", true);

    save_accounts(
        &settings,
        vec![low_soon, sufficient_2h, sufficient_4h, exhausted_active],
    );

    service
        .update_settings(
            serde_json::from_value::<UpdateSettingsInput>(json!({
                "t3Apply": { "limit": 2, "strategy": "soonest_reset", "minQuotaPercent": 20 }
            }))
            .unwrap(),
        )
        .await
        .unwrap();

    let preview = service.preview_t3_apply().await.unwrap();
    assert_eq!(preview.min_quota_percent, 20);
    assert_eq!(ids(&preview.selected), ["suff-2h", "suff-4h"]);
    assert_eq!(preview.selected[0].quota_band.as_deref(), Some("sufficient"));
    assert_eq!(ids(&preview.remove), ["exhausted-active"]);
    assert_eq!(preview.remove[0].unavailable_reason.as_deref(), Some("exhausted"));
    assert!(preview.remove[0].quota_stale_reset);
    assert_eq!(ids(&preview.standby), ["low-soon"]);
    assert_eq!(preview.standby[0].quota_band.as_deref(), Some("low"));

    // Raising limit to 3 fills slot #3 with low-soon fallback, while still excluding exhausted-active.
    service
        .update_settings(
            serde_json::from_value::<UpdateSettingsInput>(json!({
                "t3Apply": { "limit": 3, "strategy": "soonest_reset", "minQuotaPercent": 20 }
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let preview_three = service.preview_t3_apply().await.unwrap();
    assert_eq!(ids(&preview_three.selected), ["suff-2h", "suff-4h", "low-soon"]);
    assert_eq!(preview_three.selected[2].quota_band.as_deref(), Some("low"));
    assert_eq!(ids(&preview_three.remove), ["exhausted-active"]);
}

#[test]
fn distinct_model_count_collapses_effort_variants() {
    let single_family = ["low", "medium", "high", "xhigh"]
        .into_iter()
        .map(|effort| AccountModelInfo {
            id: format!("gemini-4-hydrogen-{effort}"),
            name: format!("Gemini 4 Hydrogen ({effort})"),
        })
        .collect::<Vec<_>>();
    assert_eq!(distinct_model_count(&single_family), 1);

    let full_catalog_ids = [
        "gemini-4-neon-high",
        "gemini-4-neon-xhigh",
        "gemini-4-neon-medium",
        "gemini-4-neon-low",
        "gemini-4-carbon-low",
        "gemini-4-carbon-medium",
        "gemini-4-carbon-high",
        "gemini-4-hydrogen-low",
        "gemini-4-hydrogen-medium",
        "gemini-4-hydrogen-high",
        "gemini-4-hydrogen-xhigh",
        "gemini-pro-orchestrator-neon",
        "gemini-pro-orchestrator",
        "gemini-pro-orchestrator-argon",
        "claude-opus-5-5-low",
        "claude-opus-5-5-medium",
        "claude-opus-5-5-high",
        "claude-sonnet-5-5-low",
        "claude-sonnet-5-5-medium",
        "claude-sonnet-5-5-high",
    ];
    let full_catalog = full_catalog_ids
        .into_iter()
        .map(|id| AccountModelInfo {
            id: id.into(),
            name: id.into(),
        })
        .collect::<Vec<_>>();
    assert_eq!(distinct_model_count(&full_catalog), 8);
}

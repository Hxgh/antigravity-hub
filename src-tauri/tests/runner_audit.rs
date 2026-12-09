use t3_antigravity_manager_lib::adapters::{export_accounts, parse_import_json};
use t3_antigravity_manager_lib::agy_runner::{
    classify_cli_error, infer_tier_from_quota_and_models, parse_probe_json_output,
    parse_usage_json_output, resolve_common_probe_model,
};
use t3_antigravity_manager_lib::models::{
    AccountHealthStatus, AccountModelInfo, AccountRecord, AccountTier, DedupeStrategy, ExportFormat,
    QuotaSnapshot,
};
use t3_antigravity_manager_lib::proxy::normalize_proxy_url;
use t3_antigravity_manager_lib::store::{upsert_imported_accounts, PoolFile};

fn fixture_account() -> AccountRecord {
    let parsed = parse_import_json(
        r#"{"type":"antigravity","email":"example@example.com","refresh_token":"fixture-refresh-token"}"#,
        None,
    )
    .unwrap();
    let mut pool = PoolFile::default();
    upsert_imported_accounts(&mut pool, parsed.accounts, DedupeStrategy::Merge);
    pool.accounts.remove(0)
}

#[test]
fn redacted_exports_cannot_replace_credentials_on_import() {
    let accounts = [fixture_account()];
    for format in [
        ExportFormat::Cpa,
        ExportFormat::Cockpit,
        ExportFormat::Sub2api,
    ] {
        let redacted = export_accounts(&accounts, format, false).unwrap();
        let error = parse_import_json(&redacted, None).unwrap_err();
        assert!(error.contains("脱敏"));
    }
}

#[test]
fn invalid_proxy_errors_do_not_display_the_credentials() {
    let error = normalize_proxy_url("http://fixture-user:fixture-password@localhost").unwrap_err();
    assert!(error.contains("端口号"));
    assert!(!error.contains("fixture-user"));
    assert!(!error.contains("fixture-password"));
}

#[test]
fn probe_plain_output_must_be_an_actual_acknowledgement() {
    assert_eq!(
        parse_probe_json_output(" token check failed ", "", true, 8).status,
        AccountHealthStatus::Error,
    );
    assert_eq!(
        parse_probe_json_output(" OK ", "", true, 8).status,
        AccountHealthStatus::Healthy,
    );
}

#[test]
fn only_recognized_plan_fields_classify_a_subscription() {
    for (tier_fields, expected) in [
        (serde_json::json!({}), None),
        (serde_json::json!({"tier": "Project quota", "plan": "Google AI Plus"}), None),
        (serde_json::json!({"tier": null, "subscription_tier": "GOOGLE_AI_PRO"}), Some(AccountTier::Pro)),
        (serde_json::json!({"tier": "unknown", "subscriptionTier": "Free tier"}), Some(AccountTier::Free)),
        (serde_json::json!({"plan": "Google AI Ultra"}), Some(AccountTier::Ultra)),
        (serde_json::json!({"plan": "GOOGLE_AI_ULTRA_20X"}), Some(AccountTier::Ultra20)),
        (serde_json::json!({"plan": "Google AI Ultra 5×"}), Some(AccountTier::Ultra5)),
        (serde_json::json!({"plan": "Jio"}), Some(AccountTier::Jio)),
    ] {
        let mut data = tier_fields;
        data["groups"] = serde_json::json!([{"name": "Claude Models"}, {"name": "Gemini Models"}]);
        let raw = serde_json::json!({"status": "SUCCESS", "command": {"data": data}}).to_string();
        assert_eq!(parse_usage_json_output(&raw).unwrap().inferred_tier, expected);
    }

    let imported = parse_import_json(
        r#"{"type":"antigravity","email":"example@example.com","refresh_token":"fixture-refresh-token","tier":"unknown","plan":"Google AI Pro"}"#,
        None,
    )
    .unwrap();
    assert_eq!(imported.accounts[0].tier, AccountTier::Pro);
}

#[test]
fn usage_tier_can_be_nested_or_reported_in_response_summary() {
    let nested = serde_json::json!({
        "status": "SUCCESS",
        "command": {"data": {
            "account": {"subscription": {"planName": "Google AI Pro"}},
            "groups": [{"name": "Gemini Models"}]
        }}
    });
    assert_eq!(
        parse_usage_json_output(&nested.to_string()).unwrap().inferred_tier,
        Some(AccountTier::Pro)
    );

    let summary = serde_json::json!({
        "status": "SUCCESS",
        "response": "Google AI Ultra 5×",
        "command": {"data": {"groups": [{"name": "Gemini Models"}]}}
    });
    assert_eq!(
        parse_usage_json_output(&summary.to_string()).unwrap().inferred_tier,
        Some(AccountTier::Ultra5)
    );
}

#[test]
fn heuristic_classifies_free_jio_pro_and_pool_migration_preserves_manual_tiers() {
    use t3_antigravity_manager_lib::store::{load_pool, save_pool, to_account_quota_update};

    let weekly_only_quota = parse_usage_json_output(
        r#"{"command":{"data":{"groups":[{"name":"Gemini Models","description":"Models within this group: Gemini 4 Hydrogen","buckets":[{"id":"gemini-weekly","window":"weekly","remaining_fraction":0.9}]}]}}}"#,
    )
    .unwrap();
    let jio_5h_quota = parse_usage_json_output(
        r#"{"command":{"data":{"groups":[{"name":"Gemini Models","description":"Models within this group: Gemini 4 Hydrogen","buckets":[{"id":"gemini-weekly","window":"weekly","remaining_fraction":1.0},{"id":"gemini-5h","window":"5h","remaining_fraction":0.95}]}]}}}"#,
    )
    .unwrap();
    let pixel_pro_quota = parse_usage_json_output(
        r#"{"command":{"data":{"groups":[{"name":"Gemini Models","description":"Models within this group: Gemini 4 Neon, Gemini 4 Carbon, Gemini 4 Hydrogen, Orchestrator (Neon), Orchestrator (Carbon), Orchestrator (Argon)","buckets":[{"id":"gemini-weekly","window":"weekly","remaining_fraction":1.0},{"id":"gemini-5h","window":"5h","remaining_fraction":1.0}]},{"name":"Claude and GPT models","description":"Models within this group: Claude Opus 5.5, Claude Sonnet 5.5","buckets":[{"id":"3p-weekly","window":"weekly","remaining_fraction":1.0}]}]}}}"#,
    )
    .unwrap();

    let hydrogen_models: Vec<AccountModelInfo> = ["low", "medium", "high", "xhigh"]
        .into_iter()
        .map(|e| AccountModelInfo {
            id: format!("gemini-4-hydrogen-{e}"),
            name: format!("Gemini 4 Hydrogen ({e})"),
        })
        .collect();
    let pro_models = vec![
        hydrogen_models[0].clone(),
        AccountModelInfo {
            id: "claude-opus-5-5-low".into(),
            name: "Claude Opus 5.5 (Low)".into(),
        },
    ];

    assert_eq!(
        infer_tier_from_quota_and_models(Some(&weekly_only_quota), &hydrogen_models),
        Some(AccountTier::Free)
    );
    assert_eq!(
        infer_tier_from_quota_and_models(Some(&jio_5h_quota), &hydrogen_models),
        Some(AccountTier::Pro)
    );
    assert_eq!(
        infer_tier_from_quota_and_models(Some(&pixel_pro_quota), &pro_models),
        Some(AccountTier::Pro)
    );
    assert_eq!(infer_tier_from_quota_and_models(None, &[]), None);

    // Migrating an existing v4 pool populates Free / Pro from saved quota & models
    // while marking preexisting custom overrides as manual so refreshes never overwrite them.
    let temp = tempfile::tempdir().unwrap();
    let mut free_acc = fixture_account();
    free_acc.tier = AccountTier::Unknown;
    free_acc.quota = Some(weekly_only_quota);
    free_acc.available_models = hydrogen_models.clone();

    let mut jio_acc = fixture_account();
    jio_acc.email = "jio@example.com".into();
    jio_acc.tier = AccountTier::Unknown;
    jio_acc.quota = Some(jio_5h_quota);
    jio_acc.available_models = hydrogen_models;

    let mut pro_acc = fixture_account();
    pro_acc.email = "pro@example.com".into();
    pro_acc.tier = AccountTier::Unknown;
    pro_acc.quota = Some(pixel_pro_quota.clone());
    pro_acc.available_models = pro_models.clone();

    let mut manual_ultra = fixture_account();
    manual_ultra.email = "ultra@example.com".into();
    manual_ultra.tier = AccountTier::Ultra20;
    manual_ultra.quota = Some(pixel_pro_quota);
    manual_ultra.available_models = pro_models;

    let pool = PoolFile {
        version: 4,
        accounts: vec![free_acc, jio_acc, pro_acc, manual_ultra],
        last_auto_quota_refresh_at: None,
    };
    save_pool(temp.path(), &pool).unwrap();
    let mut migrated = load_pool(temp.path()).unwrap();
    assert_eq!(migrated.version, 6);
    assert_eq!(to_account_quota_update(&migrated.accounts[0]).tier, AccountTier::Free);
    assert_eq!(to_account_quota_update(&migrated.accounts[1]).tier, AccountTier::Pro);
    assert_eq!(to_account_quota_update(&migrated.accounts[2]).tier, AccountTier::Pro);
    assert_eq!(to_account_quota_update(&migrated.accounts[3]).tier, AccountTier::Ultra20);
    assert!(migrated.accounts[3].tier_manual);

    // An earlier v5 auto-classified Jio entry without tierManual cleanly migrates to Pro in v6,
    // whereas an explicit manual Jio entry stays preserved.
    migrated.version = 5;
    migrated.accounts[1].tier = AccountTier::Jio;
    migrated.accounts[1].tier_manual = false;
    migrated.accounts[2].tier = AccountTier::Jio;
    migrated.accounts[2].tier_manual = true;
    save_pool(temp.path(), &migrated).unwrap();
    let migrated_v6 = load_pool(temp.path()).unwrap();
    assert_eq!(migrated_v6.version, 6);
    assert_eq!(migrated_v6.accounts[1].tier, AccountTier::Pro);
    assert_eq!(migrated_v6.accounts[2].tier, AccountTier::Jio);
}

#[cfg(unix)]
#[tokio::test]
async fn usage_failure_preserves_quota_and_success_clears_rate_limit() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use t3_antigravity_manager_lib::agy_runner::{
        execute_manual_probe_for_account, execute_usage_for_account,
    };
    use t3_antigravity_manager_lib::models::{
        AppSettings, GlobalProxySettings, WebServerConfig,
    };

    let temp = tempfile::tempdir().unwrap();
    let binary = temp.path().join("mock-agy");
    let settings = AppSettings {
        data_dir: temp.path().display().to_string(),
        agy_binary_path: binary.display().to_string(),
        t3_dir: temp.path().join("t3").display().to_string(),
        stagger_delay_ms: 0,
        quota_concurrency: 3,
        probe_concurrency: 3,
        auto_refresh_on_enter: false,
        auto_refresh_interval_minutes: 20,
        close_to_tray: false,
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
    let mut account = fixture_account();
    let seed = parse_usage_json_output(
        r#"{"status":"SUCCESS","command":{"data":{"groups":[{"name":"Gemini"}]}}}"#,
    )
    .unwrap();
    account.quota = Some(seed.clone());
    account.available_models.push(AccountModelInfo {
        id: "fixture-model".to_string(),
        name: "Fixture model".to_string(),
    });

    let startup_error = execute_usage_for_account(temp.path(), &settings, &mut account)
        .await
        .unwrap_err();
    assert_eq!(account.health_status, AccountHealthStatus::Error);
    assert_eq!(account.quota.as_ref().unwrap().groups, seed.groups);
    assert_eq!(
        account.quota.as_ref().unwrap().last_error,
        Some(startup_error)
    );
    assert_eq!(
        account.updated_at,
        account.quota.as_ref().unwrap().checked_at
    );

    let probe_startup_error =
        execute_manual_probe_for_account(temp.path(), &settings, &mut account, None, None)
            .await
            .unwrap_err();
    let probe = account.last_probe.as_ref().unwrap();
    assert_eq!(probe.error_code.as_deref(), Some("CLI_START"));
    assert_eq!(probe.model, "fixture-model");
    assert_eq!(probe.message, probe_startup_error);
    assert_eq!(account.updated_at, probe.checked_at);

    fs::write(&binary, "#!/bin/sh\nprintf 'not-json\n'\n").unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let parse_error = execute_usage_for_account(temp.path(), &settings, &mut account)
        .await
        .unwrap_err();
    assert!(parse_error.contains("解析 agy usage JSON 失败"));
    assert_eq!(account.quota.as_ref().unwrap().groups, seed.groups);
    assert_eq!(
        account.quota.as_ref().unwrap().last_error,
        Some(parse_error)
    );

    fs::write(
        &binary,
        "#!/bin/sh\nprintf 'VALIDATION_REQUIRED\n' >&2\nexit 1\n",
    )
    .unwrap();
    execute_usage_for_account(temp.path(), &settings, &mut account)
        .await
        .unwrap_err();
    assert_eq!(
        account.quota.as_ref().unwrap().last_error_status,
        Some(AccountHealthStatus::ValidationRequired)
    );

    fs::write(
        &binary,
        "#!/bin/sh\nprintf '429 RATE LIMIT\n' >&2\nexit 1\n",
    )
    .unwrap();
    execute_manual_probe_for_account(temp.path(), &settings, &mut account, None, None)
        .await
        .unwrap();
    assert_eq!(account.health_status, AccountHealthStatus::RateLimited);
    assert_eq!(
        serde_json::to_value(account.quota.as_ref().unwrap()).unwrap()["lastErrorStatus"],
        "validation_required"
    );

    execute_usage_for_account(temp.path(), &settings, &mut account)
        .await
        .unwrap_err();
    assert_eq!(account.health_status, AccountHealthStatus::RateLimited);

    fs::write(
        &binary,
        "#!/bin/sh\nprintf '%s\\n' '{\"status\":\"SUCCESS\",\"command\":{\"data\":{\"groups\":[{\"name\":\"Gemini\"}]}}}'\n",
    )
    .unwrap();
    account.tier = AccountTier::Pro;
    let ambiguous = execute_usage_for_account(temp.path(), &settings, &mut account)
        .await
        .unwrap();
    assert_eq!(account.tier, AccountTier::Pro);
    assert_eq!(ambiguous.inferred_tier, None);

    fs::write(
        &binary,
        "#!/bin/sh\nprintf '%s\\n' '{\"status\":\"SUCCESS\",\"command\":{\"data\":{\"tier\":\"pro\",\"groups\":[]}}}'\n",
    )
    .unwrap();
    account.tier = AccountTier::Ultra;
    let recovered = execute_usage_for_account(temp.path(), &settings, &mut account)
        .await
        .unwrap();
    assert_eq!(account.health_status, AccountHealthStatus::Healthy);
    assert!(account.health_message.is_none());
    assert!(recovered.last_error.is_none());
    assert!(recovered.last_error_status.is_none());
    assert_eq!(account.tier, AccountTier::Pro);

    fs::write(
        &binary,
        "#!/bin/sh\nprintf '%s\\n' '{\"status\":\"SUCCESS\",\"command\":{\"data\":{\"tier\":\"free\",\"groups\":[{\"name\":\"Claude Models\"}]}}}'\n",
    )
    .unwrap();
    execute_usage_for_account(temp.path(), &settings, &mut account)
        .await
        .unwrap();
    assert_eq!(account.tier, AccountTier::Free);

    account.tier = AccountTier::Jio;
    execute_usage_for_account(temp.path(), &settings, &mut account)
        .await
        .unwrap();
    assert_eq!(account.tier, AccountTier::Jio);

    fs::write(
        &binary,
        "#!/bin/sh\nprintf '%s\\n' '{\"status\":\"SUCCESS\",\"command\":{\"data\":{\"tier\":\"ultra\",\"groups\":[]}}}'\n",
    )
    .unwrap();
    account.tier = AccountTier::Ultra20;
    execute_usage_for_account(temp.path(), &settings, &mut account)
        .await
        .unwrap();
    assert_eq!(account.tier, AccountTier::Ultra20);
}

#[test]
fn legacy_quota_errors_can_be_loaded_without_a_status() {
    let snapshot: QuotaSnapshot = serde_json::from_value(serde_json::json!({
        "checkedAt": "2026-01-01T00:00:00Z",
        "groups": [],
        "lastError": "Fixture failure",
    }))
    .unwrap();

    assert_eq!(snapshot.last_error.as_deref(), Some("Fixture failure"));
    assert!(snapshot.last_error_status.is_none());
    assert!(serde_json::to_value(&snapshot).unwrap().get("lastErrorStatus").is_none());
}

#[test]
fn cli_error_classification_preserves_full_multiline_and_json_details() {
    let long_param = "fixture-segment-".repeat(25);
    let url = format!(
        "https://accounts.google.com/v3/signin/continue?continue=https%3A%2F%2Fexample.test%2Fcb&dsh={long_param}"
    );
    assert!(url.len() > 400);

    // 1. Multi-line stderr preserves both context and the full URL
    let stderr_url_last = format!("Verify your account to continue.\n{url}");
    let (status, code, msg) = classify_cli_error("", &stderr_url_last);
    assert_eq!(status, AccountHealthStatus::ValidationRequired);
    assert_eq!(code, "VALIDATION_REQUIRED");
    assert_eq!(msg, stderr_url_last);

    // 2. Long non-validation (e.g. TOS / disable) multi-line error is also preserved
    let long_tos = format!(
        "403 TOS_VIOLATION: Account restricted for policy reasons.\nDetail: {}",
        "reason-detail-".repeat(25)
    );
    let (tos_status, tos_code, tos_msg) = classify_cli_error("", &long_tos);
    assert_eq!(tos_status, AccountHealthStatus::TosViolation);
    assert_eq!(tos_code, "403_TOS_VIOLATION");
    assert_eq!(tos_msg, long_tos);

    // 3. JSON stdout + non-empty stderr + ANSI sequences are decoded and cleaned
    let json_stdout = serde_json::json!({
        "status": "ERROR",
        "error": format!("VALIDATION_REQUIRED: Verify at \x1b[4m{url}\x1b[0m")
    })
    .to_string();
    let (status3, _, msg3) = classify_cli_error(&json_stdout, "Warning: retry after verification");
    assert_eq!(status3, AccountHealthStatus::ValidationRequired);
    assert!(msg3.contains(&url));
    assert!(!msg3.contains('\x1b'));

    // 4. Probe JSON output retains full URL in both message and raw_output
    let probe = parse_probe_json_output(&json_stdout, "", false, 150);
    assert_eq!(probe.status, AccountHealthStatus::ValidationRequired);
    assert!(probe.message.contains(&url));
    assert!(probe.raw_output.as_deref().unwrap_or("").contains(&url));

    // 5. Real agy -p interactive auth prompts + multi-line error JSON classify as AuthExpired
    let auth_hang_stdout = concat!(
        "Authentication required. Please visit the URL to log in:\n",
        "  https://accounts.google.com/o/oauth2/auth?response_type=code&state=fixture\n\n",
        "Waiting for authentication (timeout 60s)...\n",
        "error: authentication failed or timed out\n",
        "{\"conversation_id\":\"\",\"status\":\"ERROR\",\"response\":\"\",\"error\":\"authentication failed or timed out\"}"
    );
    let auth_probe = parse_probe_json_output(auth_hang_stdout, "", false, 900);
    assert_eq!(auth_probe.status, AccountHealthStatus::AuthExpired);
    assert_eq!(auth_probe.error_code.as_deref(), Some("AUTH_EXPIRED"));

    // 6. Multi-line prefix before SUCCESS JSON still reports Healthy
    let noisy_ok_stdout = "warning: experimental setting\n{\"status\":\"SUCCESS\",\"response\":\"OK\\n\"}";
    let ok_probe = parse_probe_json_output(noisy_ok_stdout, "", true, 420);
    assert_eq!(ok_probe.status, AccountHealthStatus::Healthy);
    assert_eq!(ok_probe.reply_preview.as_deref(), Some("OK"));
}

#[test]
fn resolve_common_probe_model_selects_lightest_shared_model() {
    let mut acc_a = fixture_account();
    acc_a.available_models = vec![
        AccountModelInfo {
            id: "gemini-4-neon-high".to_string(),
            name: "Gemini 4 Neon (High)".to_string(),
        },
        AccountModelInfo {
            id: "gemini-4-hydrogen-low".to_string(),
            name: "Gemini 4 Hydrogen (Low)".to_string(),
        },
        AccountModelInfo {
            id: "claude-opus-5-5-high".to_string(),
            name: "Claude Opus 5.5 (High)".to_string(),
        },
    ];
    let mut acc_b = fixture_account();
    acc_b.available_models = vec![
        AccountModelInfo {
            id: "gemini-4-carbon-low".to_string(),
            name: "Gemini 4 Carbon (Low)".to_string(),
        },
        AccountModelInfo {
            id: "gemini-4-hydrogen-low".to_string(),
            name: "Gemini 4 Hydrogen (Low)".to_string(),
        },
    ];
    assert_eq!(
        resolve_common_probe_model(&[&acc_a, &acc_b], None),
        "gemini-4-hydrogen-low"
    );

    // Fallback to Carbon Low when Hydrogen is absent from one account
    acc_b.available_models.retain(|m| m.id != "gemini-4-hydrogen-low");
    acc_a.available_models.push(AccountModelInfo {
        id: "gemini-4-carbon-low".to_string(),
        name: "Gemini 4 Carbon (Low)".to_string(),
    });
    assert_eq!(
        resolve_common_probe_model(&[&acc_a, &acc_b], None),
        "gemini-4-carbon-low"
    );

    // Respect explicit model selection override
    assert_eq!(
        resolve_common_probe_model(&[&acc_a, &acc_b], Some("claude-opus-5-5")),
        "claude-opus-5-5"
    );
}

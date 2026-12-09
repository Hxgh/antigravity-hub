use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use crate::fs_safe::{
    create_timestamped_backup_0600, ensure_dir_0700, ensure_dir_0755, write_json_atomic_0600,
};
use crate::models::{
    AccountRecord, AppSettings, T3Binding, T3InstanceSummary, T3LiveSyncStatus,
};
use crate::proxy::{build_t3_environment_entries, resolve_account_proxy};
use crate::sandbox::provision_sandbox;

use super::cache::{
    build_t3_model_catalog, ensure_t3_model_visible, read_t3_hidden_models, sync_t3_cache_file,
    update_t3_hidden_models, write_t3_hidden_models,
};
use super::{
    count_enabled_instances, default_display_name, default_instance_id_for_account,
    extract_proxy_summary, pick_default_accent_color, provider_instances, publish_t3_instance,
    read_acp_log_email, read_sandbox_email, read_settings_json_map, t3_cache_file_path,
    t3_caches_dir, t3_providers_antigravity_dir, t3_sandbox_dir, t3_sandbox_hash,
    t3_settings_path, validate_accent_color, validate_t3_instance_id,
};

pub fn inspect_t3_instances(
    t3_dir: &Path,
    accounts: &[AccountRecord],
) -> Result<(Vec<T3InstanceSummary>, usize, usize), String> {
    let settings_path = t3_settings_path(t3_dir);
    let root_map = read_settings_json_map(&settings_path)?;
    let Some(instances_map) = root_map
        .get("providerInstances")
        .and_then(|v| v.as_object())
    else {
        return Ok((Vec::new(), 0, 0));
    };

    let mut summaries = Vec::new();
    let mut enabled_count = 0usize;

    for (instance_id, val) in instances_map {
        if validate_t3_instance_id(instance_id).is_err() {
            continue;
        }
        let Some(obj) = val.as_object() else {
            continue;
        };
        if obj.get("driver").and_then(|v| v.as_str()) != Some("antigravity") {
            continue;
        }
        let enabled = obj.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
        if enabled {
            enabled_count += 1;
        }
        let display_name = obj
            .get("displayName")
            .and_then(|v| v.as_str())
            .unwrap_or(instance_id)
            .to_string();
        let accent_color = obj
            .get("accentColor")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let hash = t3_sandbox_hash(instance_id);
        let sandbox_dir = t3_providers_antigravity_dir(t3_dir).join(&hash);
        let sandbox_exists = sandbox_dir.is_dir();
        let cache_exists = t3_cache_file_path(t3_dir, instance_id).is_file();
        let sandbox_email = if sandbox_exists {
            read_sandbox_email(&sandbox_dir)
        } else {
            None
        };
        let external_email = if sandbox_exists && sandbox_email.is_none() {
            read_acp_log_email(&sandbox_dir)
        } else {
            None
        };

        let linked_account_id = accounts
            .iter()
            .find(|acc| {
                acc.t3_binding
                    .as_ref()
                    .is_some_and(|b| b.instance_id == *instance_id)
                    || sandbox_email
                        .as_ref()
                        .is_some_and(|em| acc.email.eq_ignore_ascii_case(em))
            })
            .map(|a| a.id.clone());

        summaries.push(T3InstanceSummary {
            instance_id: instance_id.clone(),
            display_name,
            accent_color,
            enabled,
            sandbox_hash: hash,
            sandbox_exists,
            cache_exists,
            sandbox_email,
            external_email,
            linked_account_id,
            proxy_summary: extract_proxy_summary(obj),
        });
    }

    let total = summaries.len();
    Ok((summaries, enabled_count, total))
}

pub fn compute_live_status_for_account(
    t3_dir: &Path,
    account: &AccountRecord,
    t3_instances: &[T3InstanceSummary],
) -> T3LiveSyncStatus {
    let matched = account
        .t3_binding
        .as_ref()
        .and_then(|b| t3_instances.iter().find(|i| i.instance_id == b.instance_id))
        .or_else(|| {
            t3_instances
                .iter()
                .find(|i| i.linked_account_id.as_deref() == Some(account.id.as_str()))
        });

    if let Some(inst) = matched {
        let drift_detected = account.t3_binding.as_ref().is_some_and(|b| {
            b.enabled != inst.enabled
                || b.display_name != inst.display_name
                || Some(b.accent_color.as_str()) != inst.accent_color.as_deref()
        });
        let models =
            build_t3_model_catalog(t3_dir, Some(&inst.instance_id), &account.available_models);
        let hidden_models = read_t3_hidden_models(t3_dir, &inst.instance_id);
        return T3LiveSyncStatus {
            injected: true,
            enabled: inst.enabled,
            instance_id: Some(inst.instance_id.clone()),
            display_name: Some(inst.display_name.clone()),
            accent_color: inst.accent_color.clone(),
            sandbox_exists: inst.sandbox_exists,
            cache_exists: inst.cache_exists,
            drift_detected,
            models,
            hidden_models,
        };
    }

    let fallback_id = account
        .t3_binding
        .as_ref()
        .map(|b| b.instance_id.clone());
    let sandbox_exists = fallback_id
        .as_deref()
        .is_some_and(|id| t3_sandbox_dir(t3_dir, id).is_dir());
    let cache_exists = fallback_id
        .as_deref()
        .filter(|id| validate_t3_instance_id(id).is_ok())
        .is_some_and(|id| t3_cache_file_path(t3_dir, id).is_file());
    let models = build_t3_model_catalog(t3_dir, fallback_id.as_deref(), &account.available_models);
    let hidden_models = fallback_id
        .as_deref()
        .map(|id| read_t3_hidden_models(t3_dir, id))
        .unwrap_or_default();

    T3LiveSyncStatus {
        injected: false,
        enabled: false,
        instance_id: fallback_id,
        display_name: None,
        accent_color: None,
        sandbox_exists,
        cache_exists,
        drift_detected: account.t3_binding.is_some(),
        models,
        hidden_models,
    }
}

pub struct SyncT3Input {
    pub instance_id: Option<String>,
    pub display_name: String,
    pub accent_color: String,
    pub enabled: bool,
    pub sync_cache: bool,
    pub hidden_models: Option<Vec<String>>,
}

pub struct SyncT3Outcome {
    pub backup_path: String,
    pub sandbox_dir: String,
    pub cache_path: String,
    pub cache_synced: bool,
    pub cache_notice: String,
    pub enabled_count: usize,
}

pub(super) fn read_json_value(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn t3_sandbox_has_current_credentials(
    sandbox_dir: &Path,
    account: &AccountRecord,
    settings: &AppSettings,
) -> bool {
    let read = |rel| read_json_value(&sandbox_dir.join(rel));

    let Some(acp_token) = read("antigravity-acp/acp_token.json") else {
        return false;
    };
    let material = &account.oauth;
    if acp_token["refresh_token"].as_str() != Some(material.refresh_token.as_str()) {
        return false;
    }
    for (key, expected) in [
        (
            "client_id",
            material
                .client_id
                .as_deref()
                .or(settings.default_oauth_client_id.as_deref()),
        ),
        (
            "client_secret",
            material
                .client_secret
                .as_deref()
                .or(settings.default_oauth_client_secret.as_deref()),
        ),
    ] {
        if let Some(expected) = expected.map(str::trim).filter(|value| !value.is_empty()) {
            if acp_token[key].as_str().map(str::trim) != Some(expected) {
                return false;
            }
        }
    }
    let auth_settings_valid = read("antigravity-acp/settings.json")
        .is_some_and(|v| v["auth"]["type"] == "oauth-personal");
    let auth_state_valid = read("antigravity-acp/cache/acp-auth-state.json")
        .is_some_and(|v| v["methodId"] == "oauth-personal");
    let runtime_modes_valid = read("t3-runtime-modes.json")
        .is_some_and(|v| v["modes"].as_array().is_some_and(|modes| !modes.is_empty()));
    if !(auth_settings_valid && auth_state_valid && runtime_modes_valid) {
        return false;
    }

    [
        "antigravity-acp/antigravity-oauth-token",
        "usage-home/.gemini/antigravity-cli/antigravity-oauth-token",
    ]
    .into_iter()
    .all(|rel| {
        let Some(saved) = read(rel) else {
            return false;
        };
        let token = &saved["token"];
        if token["refresh_token"].as_str() != Some(material.refresh_token.as_str()) {
            return false;
        }
        let known_email = !account.email.trim().is_empty() && !account.email.ends_with("@unknown.local");
        let saved_email = saved["id_token_email"].as_str().or_else(|| saved["email"].as_str());
        if known_email && !saved_email.is_some_and(|email| account.email.eq_ignore_ascii_case(email)) {
            return false;
        }
        let auth_method = material.auth_method.as_deref().unwrap_or("consumer");
        let token_type = material.token_type.as_deref().unwrap_or("Bearer");
        if saved["auth_method"].as_str().unwrap_or("consumer") != auth_method
            || token["token_type"].as_str().unwrap_or("Bearer") != token_type {
            return false;
        }

        let expected_access = material.access_token.as_deref().unwrap_or_default();
        let saved_access = token["access_token"].as_str().unwrap_or_default();
        if expected_access.is_empty() || saved_access == expected_access {
            return true;
        }
        // Both the Hub and T3 can receive a fresh access token from the official CLI.
        // Preserve a later token when both copies belong to the current account.
        let expiry = |value: &str| DateTime::parse_from_rfc3339(value).ok();
        let saved_expiry = token["expiry"].as_str().and_then(expiry);
        let expected_expiry = material.expiry.as_deref().and_then(expiry);
        !saved_access.is_empty() && saved_expiry > expected_expiry
    })
}

struct PreparedT3Instance {
    id: String,
    display_name: String,
    accent_color: String,
    config: Map<String, Value>,
    runtime_changed: bool,
}

fn prepare_t3_instance(
    t3_dir: &Path,
    settings: &AppSettings,
    account: &AccountRecord,
    input: &SyncT3Input,
    instances_map: Option<&Map<String, Value>>,
) -> Result<PreparedT3Instance, String> {
    let display_name = input.display_name.trim().to_string();
    if display_name.is_empty() {
        return Err("T3 Code 实例显示名称不能为空".to_string());
    }
    let accent_color = validate_accent_color(&input.accent_color)?;
    let resolved_proxy = resolve_account_proxy(&settings.global_proxy, &account.proxy)?;
    let env_entries = build_t3_environment_entries(&resolved_proxy);

    let instance_id = input
        .instance_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| default_instance_id_for_account(account));
    validate_t3_instance_id(&instance_id)?;
    if input.enabled {
        let stored_hidden;
        let hidden = match &input.hidden_models {
            Some(hidden) => hidden,
            None => {
                stored_hidden = read_t3_hidden_models(t3_dir, &instance_id);
                &stored_hidden
            }
        };
        ensure_t3_model_visible(t3_dir, &instance_id, &account.available_models, hidden)?;
    }
    let previous_instance = instances_map.and_then(|instances| instances.get(&instance_id));
    let existing_instance = previous_instance.and_then(Value::as_object);

    // Preserve unrelated existing custom env entries (excluding proxy & forced token storage keys)
    let mut final_env_values: Vec<Value> = env_entries
        .into_iter()
        .map(|e| {
            json!({
                "name": e.name,
                "value": e.value,
                "sensitive": e.sensitive
            })
        })
        .collect();

    if let Some(existing_inst) = existing_instance {
        if let Some(old_env) = existing_inst.get("environment").and_then(|v| v.as_array()) {
            let managed_keys = [
                "AGY_CLI_FORCE_FILE_TOKEN_STORAGE",
                "HTTPS_PROXY",
                "HTTP_PROXY",
                "ALL_PROXY",
                "NO_PROXY",
                "https_proxy",
                "http_proxy",
                "all_proxy",
                "no_proxy",
                "COCKPIT_T3_RUNTIME_PATH",
            ];
            for item in old_env {
                if let Some(obj) = item.as_object() {
                    let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    if !name.is_empty()
                        && !managed_keys
                            .iter()
                            .any(|mk| mk.eq_ignore_ascii_case(name))
                    {
                        final_env_values.push(Value::Object(obj.clone()));
                    }
                }
            }
        }
    }

    // Preserve unrelated existing instance/config fields (e.g. customModels).
    if existing_instance
        .and_then(|entry| entry.get("driver"))
        .and_then(Value::as_str)
        .is_some_and(|driver| driver != "antigravity")
    {
        return Err("该实例属于其他供应商".to_string());
    }
    let mut inst_map = existing_instance.cloned().unwrap_or_default();
    let mut cfg_map = inst_map
        .get("config")
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();
    cfg_map.insert("authMethod".into(), json!("oauth-personal"));
    cfg_map.insert("binaryPath".into(), json!(settings.agy_binary_path));

    inst_map.insert("driver".into(), json!("antigravity"));
    inst_map.insert("enabled".into(), json!(input.enabled));
    inst_map.insert("usageAccess".into(), json!("allowed"));
    inst_map.insert("config".into(), Value::Object(cfg_map));
    // Avoid reordering an equivalent list, which T3 would interpret as a runtime change.
    let same_environment = inst_map
        .get("environment")
        .and_then(Value::as_array)
        .is_some_and(|old| {
            old.len() == final_env_values.len()
                && final_env_values.iter().all(|entry| old.contains(entry))
                && old.iter().all(|entry| final_env_values.contains(entry))
        });
    if !same_environment {
        inst_map.insert("environment".into(), Value::Array(final_env_values));
    }
    let runtime_changed = existing_instance != Some(&inst_map);
    inst_map.insert("displayName".into(), json!(display_name));
    inst_map.insert("accentColor".into(), json!(accent_color));
    Ok(PreparedT3Instance {
        id: instance_id,
        display_name,
        accent_color,
        config: inst_map,
        runtime_changed,
    })
}

fn provision_t3_sandbox_if_needed(
    t3_dir: &Path,
    sandbox_dir: &Path,
    account: &AccountRecord,
    settings: &AppSettings,
) -> Result<bool, String> {
    let sandbox_changed = !t3_sandbox_has_current_credentials(sandbox_dir, account, settings);
    if sandbox_changed {
        ensure_dir_0700(&t3_dir.join("userdata"))?;
        ensure_dir_0700(&t3_dir.join("userdata").join("providers"))?;
        ensure_dir_0700(&t3_providers_antigravity_dir(t3_dir))?;
        provision_sandbox(sandbox_dir, account, settings)?;
    }
    Ok(sandbox_changed)
}

fn record_t3_binding(account: &mut AccountRecord, instance: &PreparedT3Instance, enabled: bool) {
    let now = Utc::now().to_rfc3339();
    account.accent_color = Some(instance.accent_color.clone());
    if account.alias.as_deref().map(str::trim).is_none_or(|s| s.is_empty()) {
        account.alias = Some(instance.display_name.clone());
    }
    account.t3_binding = Some(T3Binding {
        instance_id: instance.id.clone(),
        display_name: instance.display_name.clone(),
        accent_color: instance.accent_color.clone(),
        enabled,
        resume_on_pool_enable: !enabled
            && account.t3_binding.as_ref().is_some_and(|binding| {
                binding.instance_id == instance.id && binding.resume_on_pool_enable
            }),
        last_synced_at: Some(now.clone()),
    });
    account.updated_at = now;
}

pub fn sync_account_to_t3(
    t3_dir: &Path,
    settings: &AppSettings,
    account: &mut AccountRecord,
    input: SyncT3Input,
) -> Result<SyncT3Outcome, String> {
    let settings_path = t3_settings_path(t3_dir);
    let root_map = read_settings_json_map(&settings_path)?;
    let instances_map = provider_instances(&root_map)?;
    let prepared = prepare_t3_instance(t3_dir, settings, account, &input, instances_map)?;
    let instance_id = &prepared.id;
    let previous_instance = instances_map.and_then(|instances| instances.get(instance_id));
    let settings_changed = previous_instance.and_then(Value::as_object) != Some(&prepared.config);
    let sandbox_dir = t3_sandbox_dir(t3_dir, instance_id);
    let sandbox_changed = provision_t3_sandbox_if_needed(t3_dir, &sandbox_dir, account, settings)?;

    let cache_path = t3_cache_file_path(t3_dir, instance_id);
    let existing_cache_obj = read_json_value(&cache_path)
        .and_then(|v| v.as_object().cloned());
    let cache_missing_models = existing_cache_obj
        .as_ref()
        .is_some_and(|obj| {
            obj.get("models")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty)
        })
        && !account.available_models.is_empty();
    let cache_synced = input.sync_cache
        && (prepared.runtime_changed
            || sandbox_changed
            || existing_cache_obj.is_none()
            || cache_missing_models);
    if cache_synced {
        ensure_dir_0755(&t3_caches_dir(t3_dir))?;
        sync_t3_cache_file(
            &cache_path,
            instance_id,
            &prepared.display_name,
            &prepared.accent_color,
            input.enabled,
            account.quota.as_ref(),
            &account.available_models,
        )?;
    }

    let models_changed = match &input.hidden_models {
        Some(hidden) => update_t3_hidden_models(t3_dir, instance_id, hidden)?,
        None => false,
    };

    let (backup_path, enabled_count) = if settings_changed {
        ensure_dir_0700(&t3_dir.join("userdata"))?;
        publish_t3_instance(&settings_path, instance_id, previous_instance, prepared.config.clone())?
    } else {
        (String::new(), instances_map.map_or(0, count_enabled_instances))
    };

    record_t3_binding(account, &prepared, input.enabled);

    let cache_notice = if sandbox_changed || prepared.runtime_changed || cache_synced {
        "T3 Code 配置已同步。如需立即重新获取模型和账号访问状态，请在 T3 Code 中刷新供应商状态。"
    } else if models_changed {
        "T3 Code 模型显隐已更新。若选择器尚未生效，请重新打开 T3 Code。"
    } else if settings_changed {
        "T3 Code 实例外观已更新。"
    } else {
        "T3 Code 配置已是最新。"
    }.to_string();

    Ok(SyncT3Outcome {
        backup_path,
        sandbox_dir: sandbox_dir.to_string_lossy().to_string(),
        cache_path: cache_path.to_string_lossy().to_string(),
        cache_synced,
        cache_notice,
        enabled_count,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApplyInstanceState {
    Available,
    Enabled,
    Paused,
    Conflict,
}

pub(crate) struct T3ApplyInventory {
    pub(crate) states: Vec<ApplyInstanceState>,
    instances: Option<Map<String, Value>>,
}

pub(crate) struct T3ApplyPublication {
    previous: T3ApplyInventory,
    updated: Map<String, Value>,
}

fn sandbox_matches_account(sandbox_dir: &Path, account: &AccountRecord) -> bool {
    let known_email = !account.email.trim().is_empty() && !account.email.ends_with("@unknown.local");
    let mut email_matches = false;
    let mut refresh_matches = false;
    for rel in [
        "antigravity-acp/antigravity-oauth-token",
        "usage-home/.gemini/antigravity-cli/antigravity-oauth-token",
    ] {
        let Some(token) = read_json_value(&sandbox_dir.join(rel)) else { continue };
        if known_email {
            if let Some(email) = token["id_token_email"].as_str().or_else(|| token["email"].as_str())
                .map(str::trim).filter(|email| !email.is_empty())
            {
                if !account.email.trim().eq_ignore_ascii_case(email) {
                    return false;
                }
                email_matches = true;
            }
        }
        refresh_matches |= !account.oauth.refresh_token.trim().is_empty()
            && token["token"]["refresh_token"].as_str() == Some(account.oauth.refresh_token.as_str());
    }
    email_matches || refresh_matches
}

impl T3ApplyInventory {
    pub(crate) fn read(t3_dir: &Path, accounts: &[AccountRecord]) -> Result<Self, String> {
        let root = read_settings_json_map(&t3_settings_path(t3_dir))?;
        let instances = provider_instances(&root)?;
        let ids: Vec<_> = accounts.iter().map(default_instance_id_for_account).collect();
        let mut counts = BTreeMap::new();
        for id in &ids {
            *counts.entry(id.as_str()).or_insert(0usize) += 1;
        }

        // An unbound account can appear linked by its email in the dashboard. Reserve
        // that instance for the user to manage explicitly and avoid duplicating it.
        let mut occupied_emails = BTreeSet::new();
        if let Some(instances) = instances {
            for (id, instance) in instances {
                if validate_t3_instance_id(id).is_ok() && instance["driver"] == "antigravity" {
                    let sandbox = t3_sandbox_dir(t3_dir, id);
                    if let Some(email) =
                        read_sandbox_email(&sandbox).or_else(|| read_acp_log_email(&sandbox))
                    {
                        occupied_emails.insert(email);
                    }
                }
            }
        }

        let states = accounts.iter().zip(&ids).map(|(account, id)| {
            use ApplyInstanceState::*;
            if counts[id.as_str()] > 1 || validate_t3_instance_id(id).is_err() {
                return Conflict;
            }
            let sandbox = t3_sandbox_dir(t3_dir, id);
            match instances.and_then(|instances| instances.get(id)) {
                Some(instance) => {
                    let owns_live_instance = account.t3_binding.as_ref()
                        .is_some_and(|binding| binding.instance_id == *id)
                        && instance["driver"] == "antigravity"
                        && sandbox_matches_account(&sandbox, account);
                    if !owns_live_instance {
                        return Conflict;
                    }
                    match instance["enabled"].as_bool() {
                        Some(true) => Enabled,
                        Some(false) => Paused,
                        None => Conflict,
                    }
                }
                None if occupied_emails.contains(&account.email.trim().to_ascii_lowercase()) => Conflict,
                None if sandbox.exists() && !sandbox_matches_account(&sandbox, account) => Conflict,
                None => Available,
            }
        }).collect();

        Ok(Self { states, instances: instances.cloned() })
    }

    pub(crate) fn prepare(
        self,
        t3_dir: &Path,
        settings: &AppSettings,
        accounts: &mut [AccountRecord],
        enable: &[usize],
        remove: &[usize],
    ) -> Result<(usize, Option<T3ApplyPublication>), String> {
        if enable.is_empty() && remove.is_empty() {
            return Ok((self.instances.as_ref().map_or(0, count_enabled_instances), None));
        }
        let mut instances = self.instances.clone().unwrap_or_default();
        let mut prepared = Vec::new();
        for &index in enable {
            let account = &accounts[index];
            let id = default_instance_id_for_account(account);
            let existing = instances.get(&id);
            let display_name = existing.and_then(|instance| instance["displayName"].as_str())
                .map(str::to_owned)
                .or_else(|| account.t3_binding.as_ref().map(|binding| binding.display_name.clone()))
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| default_display_name(account));
            let accent_color = existing.and_then(|instance| instance["accentColor"].as_str())
                .or_else(|| account.t3_binding.as_ref().map(|binding| binding.accent_color.as_str()))
                .or(account.accent_color.as_deref())
                .and_then(|color| validate_accent_color(color).ok())
                .unwrap_or_else(|| pick_default_accent_color(&account.id));

            let instance = if let Some(existing) = existing.and_then(Value::as_object) {
                ensure_t3_model_visible(t3_dir, &id, &account.available_models, &read_t3_hidden_models(t3_dir, &id))?;
                let mut config = existing.clone();
                config.insert("enabled".into(), Value::Bool(true));
                PreparedT3Instance { id, display_name, accent_color, config, runtime_changed: true }
            } else {
                prepare_t3_instance(t3_dir, settings, account, &SyncT3Input {
                    instance_id: Some(id),
                    display_name,
                    accent_color,
                    enabled: true,
                    sync_cache: false,
                    hidden_models: None,
                }, Some(&instances))?
            };
            prepared.push((index, instance));
        }

        // Check the provider and sandbox state again before preparing credentials.
        let current = Self::read(t3_dir, accounts)?;
        if current.instances != self.instances || current.states != self.states {
            return Err("T3 Code 实例已变化，请刷新一键应用预览".to_string());
        }
        for (index, instance) in &prepared {
            if self.states[*index] == ApplyInstanceState::Available {
                let sandbox = t3_sandbox_dir(t3_dir, &instance.id);
                provision_t3_sandbox_if_needed(t3_dir, &sandbox, &accounts[*index], settings)?;
            }
            ensure_dir_0755(&t3_caches_dir(t3_dir))?;
            sync_t3_cache_file(
                &t3_cache_file_path(t3_dir, &instance.id),
                &instance.id,
                &instance.display_name,
                &instance.accent_color,
                true,
                accounts[*index].quota.as_ref(),
                &accounts[*index].available_models,
            )?;
            instances.insert(instance.id.clone(), Value::Object(instance.config.clone()));
        }
        for &index in remove {
            let id = default_instance_id_for_account(&accounts[index]);
            instances.remove(&id);
        }

        let enabled_count = count_enabled_instances(&instances);
        for (index, instance) in prepared {
            record_t3_binding(&mut accounts[index], &instance, true);
        }
        let now = Utc::now().to_rfc3339();
        for &index in remove {
            let account = &mut accounts[index];
            // Keep instance preferences for the next application. Live status still
            // comes exclusively from providerInstances.
            if let Some(binding) = &mut account.t3_binding {
                binding.enabled = false;
                binding.resume_on_pool_enable = false;
                binding.last_synced_at = Some(now.clone());
            }
            account.updated_at = now.clone();
        }
        Ok((enabled_count, Some(T3ApplyPublication { previous: self, updated: instances })))
    }
}

impl T3ApplyPublication {
    pub(crate) fn publish(self, t3_dir: &Path, accounts: &[AccountRecord]) -> Result<(), String> {
        ensure_dir_0700(&t3_dir.join("userdata"))?;
        let settings_path = t3_settings_path(t3_dir);
        let current = T3ApplyInventory::read(t3_dir, accounts)?;
        let mut root = read_settings_json_map(&settings_path)?;
        if current.states != self.previous.states
            || provider_instances(&root)? != self.previous.instances.as_ref()
        {
            return Err("T3 Code 实例已变化，请刷新一键应用预览".to_string());
        }
        root.insert("providerInstances".into(), Value::Object(self.updated));
        create_timestamped_backup_0600(&settings_path)?;
        write_json_atomic_0600(&settings_path, &Value::Object(root))
    }
}

fn update_t3_cache_enabled(t3_dir: &Path, instance_id: &str, enabled: bool) {
    if validate_t3_instance_id(instance_id).is_err() {
        return;
    }
    let cache_path = t3_cache_file_path(t3_dir, instance_id);
    if let Ok(raw) = fs::read_to_string(&cache_path) {
        if let Ok(Value::Object(mut c_map)) = serde_json::from_str::<Value>(&raw) {
            c_map.insert("enabled".into(), Value::Bool(enabled));
            c_map.insert(
                "status".into(),
                Value::String(if enabled { "ready" } else { "disabled" }.into()),
            );
            let _ = write_json_atomic_0600(&cache_path, &Value::Object(c_map));
        }
    }
}

pub fn toggle_t3_instance_enabled(
    t3_dir: &Path,
    instance_id: &str,
    enabled: bool,
    account: Option<&mut AccountRecord>,
) -> Result<(String, usize), String> {
    validate_t3_instance_id(instance_id)?;
    let settings_path = t3_settings_path(t3_dir);
    let mut root_map = read_settings_json_map(&settings_path)?;
    let mut instances_map = root_map
        .get("providerInstances")
        .and_then(|v| v.as_object())
        .cloned()
        .ok_or_else(|| "T3 settings.json 中不存在 providerInstances".to_string())?;

    let inst_val = instances_map
        .get_mut(instance_id)
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| format!("T3 settings.json 中未找到实例 {instance_id}"))?;
    if inst_val.get("driver").and_then(Value::as_str) != Some("antigravity") {
        return Err("该实例不属于 Antigravity".to_string());
    }
    if enabled {
        ensure_t3_model_visible(
            t3_dir,
            instance_id,
            account
                .as_deref()
                .map_or(&[], |account| account.available_models.as_slice()),
            &read_t3_hidden_models(t3_dir, instance_id),
        )?;
    }

    let backup_path = create_timestamped_backup_0600(&settings_path)?
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    inst_val.insert("enabled".into(), Value::Bool(enabled));

    let enabled_count = instances_map
        .values()
        .filter_map(|v| v.as_object())
        .filter(|obj| {
            obj.get("driver").and_then(|d| d.as_str()) == Some("antigravity")
                && obj.get("enabled").and_then(|e| e.as_bool()) == Some(true)
        })
        .count();

    root_map.insert("providerInstances".into(), Value::Object(instances_map));
    write_json_atomic_0600(&settings_path, &Value::Object(root_map))?;

    update_t3_cache_enabled(t3_dir, instance_id, enabled);

    if let Some(acc) = account {
        if let Some(binding) = &mut acc.t3_binding {
            binding.enabled = enabled;
            binding.resume_on_pool_enable = false;
            binding.last_synced_at = Some(Utc::now().to_rfc3339());
        }
        acc.updated_at = Utc::now().to_rfc3339();
    }

    Ok((backup_path, enabled_count))
}

pub fn remove_t3_instance(
    t3_dir: &Path,
    instance_id: &str,
    remove_sandbox_files: bool,
    account: Option<&mut AccountRecord>,
) -> Result<(String, usize), String> {
    validate_t3_instance_id(instance_id)?;
    let settings_path = t3_settings_path(t3_dir);
    let mut root_map = read_settings_json_map(&settings_path)?;
    let mut instances_map = root_map
        .get("providerInstances")
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();

    let backup_path = if let Some(instance) = instances_map.get(instance_id) {
        if instance.get("driver").and_then(Value::as_str) != Some("antigravity") {
            return Err("该实例不属于 Antigravity".to_string());
        }
        let bp = create_timestamped_backup_0600(&settings_path)?
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        instances_map.remove(instance_id);
        root_map.insert("providerInstances".into(), Value::Object(instances_map.clone()));
        write_json_atomic_0600(&settings_path, &Value::Object(root_map))?;
        bp
    } else {
        "未在 settings.json 中找到该实例，跳过修改".to_string()
    };

    let cache_path = t3_cache_file_path(t3_dir, instance_id);
    if cache_path.exists() {
        let _ = fs::remove_file(&cache_path);
    }
    if remove_sandbox_files {
        let sdir = t3_sandbox_dir(t3_dir, instance_id);
        if sdir.exists() {
            let _ = fs::remove_dir_all(&sdir);
        }
    }
    let _ = write_t3_hidden_models(t3_dir, instance_id, &[]);

    let enabled_count = instances_map
        .values()
        .filter_map(|v| v.as_object())
        .filter(|obj| {
            obj.get("driver").and_then(|d| d.as_str()) == Some("antigravity")
                && obj.get("enabled").and_then(|e| e.as_bool()) == Some(true)
        })
        .count();

    if let Some(acc) = account {
        acc.t3_binding = None;
        acc.updated_at = Utc::now().to_rfc3339();
    }

    Ok((backup_path, enabled_count))
}

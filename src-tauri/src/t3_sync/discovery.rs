use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde_json::{Map, Value};

use crate::fs_safe::{
    create_timestamped_backup_0600, ensure_dir_0700, write_json_atomic_0600,
};
use crate::models::{
    emails_match, AccountHealthStatus, AccountProxyConfig, AccountProxyMode, AccountRecord,
    AccountTier, AppSettings, OAuthMaterial, QuotaBucket, QuotaGroup, QuotaSnapshot, SourceFormat,
    T3Binding, T3InstanceSummary,
};
use crate::proxy::{normalize_no_proxy, normalize_proxy_url};
use crate::sandbox::{
    build_oauth_file_payload, is_candidate_oauth_fresher, manager_sandbox_dir,
    merge_fresher_oauth_into_account, parse_oauth_expiry, read_oauth_snapshot_from_file,
    sync_oauth_files_in_existing_sandbox, sync_refreshed_oauth_from_sandbox,
};

use super::{
    pick_default_accent_color, read_settings_json_map, t3_cache_file_path,
    t3_providers_antigravity_dir, t3_sandbox_dir, t3_settings_path, validate_accent_color,
    validate_t3_instance_id,
};

pub fn discover_local_oauth_client_from_t3(t3_dir: &Path) -> Option<(String, String)> {
    let base = t3_providers_antigravity_dir(t3_dir);
    let entries = fs::read_dir(&base).ok()?;
    for entry in entries.flatten() {
        let acp_token = entry.path().join("antigravity-acp").join("acp_token.json");
        if let Ok(raw) = fs::read_to_string(&acp_token) {
            if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) {
                let cid = map
                    .get("client_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let csec = map
                    .get("client_secret")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                if let (Some(id), Some(sec)) = (cid, csec) {
                    return Some((id, sec));
                }
            }
        }
    }
    None
}

pub fn agy_cli_token_file_path(cli_home_override: Option<&Path>) -> Option<PathBuf> {
    if let Some(h) = cli_home_override {
        return Some(
            h.join(".gemini")
                .join("antigravity-cli")
                .join("antigravity-oauth-token"),
        );
    }
    if let Ok(env_home) = std::env::var("AGY_CLI_HOME") {
        let trimmed = env_home.trim();
        if !trimmed.is_empty() {
            return Some(
                PathBuf::from(trimmed)
                    .join(".gemini")
                    .join("antigravity-cli")
                    .join("antigravity-oauth-token"),
            );
        }
    }
    dirs::home_dir().map(|h| {
        h.join(".gemini")
            .join("antigravity-cli")
            .join("antigravity-oauth-token")
    })
}

pub fn read_active_agy_cli_email(cli_home_override: Option<&Path>) -> Option<String> {
    let path = agy_cli_token_file_path(cli_home_override)?;
    let raw = fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    val.get("id_token_email")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
}

pub fn set_account_as_agy_cli_default(
    account: &AccountRecord,
    cli_home_override: Option<&Path>,
) -> Result<(String, Option<String>), String> {
    let target = agy_cli_token_file_path(cli_home_override)
        .ok_or_else(|| "无法定位本地 HOME/.gemini/antigravity-cli 目录".to_string())?;
    if let Some(parent) = target.parent() {
        ensure_dir_0700(parent)?;
    }
    let backup = create_timestamped_backup_0600(&target)?
        .map(|p| p.to_string_lossy().to_string());
    let payload = crate::sandbox::build_oauth_file_payload(account);
    write_json_atomic_0600(&target, &payload)?;
    Ok((target.to_string_lossy().to_string(), backup))
}

pub fn build_instance_lookup_map(
    instances: &[T3InstanceSummary],
) -> BTreeMap<String, T3InstanceSummary> {
    let mut map = BTreeMap::new();
    for inst in instances {
        map.insert(inst.instance_id.clone(), inst.clone());
    }
    map
}

#[derive(Debug, Clone, Default)]
pub struct T3DiscoveredBaseConfig {
    pub proxy_url: Option<String>,
    pub no_proxy: Option<String>,
    pub binary_path: Option<String>,
    pub oauth_client_id: Option<String>,
    pub oauth_client_secret: Option<String>,
    pub source_instance_id: Option<String>,
}

fn extract_env_var(inst_obj: &Map<String, Value>, target: &str) -> Option<String> {
    let env_arr = inst_obj.get("environment").and_then(|v| v.as_array())?;
    for entry in env_arr {
        if let Some(obj) = entry.as_object() {
            let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.eq_ignore_ascii_case(target) {
                if let Some(val) = obj.get("value").and_then(|v| v.as_str()) {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Reads baseline proxy, agy binary path, and optional OAuth client defaults from existing T3 Code settings.
pub fn discover_t3_base_config(t3_dir: &Path) -> T3DiscoveredBaseConfig {
    let mut out = T3DiscoveredBaseConfig::default();

    if let Some((cid, csec)) = discover_local_oauth_client_from_t3(t3_dir) {
        out.oauth_client_id = Some(cid);
        out.oauth_client_secret = Some(csec);
    }

    let settings_path = t3_settings_path(t3_dir);
    let Ok(root_map) = read_settings_json_map(&settings_path) else {
        return out;
    };
    let Some(instances_map) = root_map.get("providerInstances").and_then(|v| v.as_object()) else {
        return out;
    };

    // Prioritize the canonical "antigravity" instance, then any antigravity instance with proxy/binaryPath
    let mut candidates: Vec<(&String, &Map<String, Value>)> = Vec::new();
    if let Some(def_obj) = instances_map.get("antigravity").and_then(|v| v.as_object()) {
        if let Some(k) = instances_map.keys().find(|k| *k == "antigravity") {
            candidates.push((k, def_obj));
        }
    }
    for (id, val) in instances_map {
        if id == "antigravity" {
            continue;
        }
        if let Some(obj) = val.as_object() {
            if obj.get("driver").and_then(|v| v.as_str()) == Some("antigravity") {
                candidates.push((id, obj));
            }
        }
    }

    for (inst_id, obj) in candidates {
        let raw_proxy = extract_env_var(obj, "HTTPS_PROXY")
            .or_else(|| extract_env_var(obj, "HTTP_PROXY"))
            .or_else(|| extract_env_var(obj, "ALL_PROXY"));
        let norm_proxy = raw_proxy
            .as_deref()
            .and_then(|raw| normalize_proxy_url(raw).ok().flatten());
        let no_proxy = extract_env_var(obj, "NO_PROXY").map(|np| normalize_no_proxy(&np));
        let binary_path = obj
            .get("config")
            .and_then(|v| v.as_object())
            .and_then(|c| c.get("binaryPath"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        if out.proxy_url.is_none() && norm_proxy.is_some() {
            out.proxy_url = norm_proxy;
            out.source_instance_id = Some(inst_id.clone());
        }
        if out.no_proxy.is_none() && no_proxy.is_some() {
            out.no_proxy = no_proxy;
        }
        if out.binary_path.is_none() && binary_path.is_some() {
            out.binary_path = binary_path;
        }
        if out.proxy_url.is_some() && out.binary_path.is_some() {
            break;
        }
    }

    out
}

#[derive(Debug, Clone)]
pub struct T3ImportedAccountEntry {
    pub email: String,
    pub alias: Option<String>,
    pub oauth: OAuthMaterial,
    pub proxy: AccountProxyConfig,
    pub binding: T3Binding,
    pub initial_quota: Option<QuotaSnapshot>,
}

/// Scans T3 Code's providerInstances & isolated sandboxes to import existing Antigravity accounts.
pub fn collect_accounts_from_t3(
    t3_dir: &Path,
    global_proxy_url: &str,
) -> Result<(Vec<T3ImportedAccountEntry>, Vec<String>), String> {
    let settings_path = t3_settings_path(t3_dir);
    if !settings_path.is_file() {
        return Err(format!("未找到 T3 Code 配置文件: {}", settings_path.display()));
    }
    let root_map = read_settings_json_map(&settings_path)?;
    let Some(instances_map) = root_map.get("providerInstances").and_then(|v| v.as_object()) else {
        return Err("T3 settings.json 中没有 providerInstances".to_string());
    };

    let mut entries = Vec::new();
    let mut warnings = Vec::new();

    for (instance_id, val) in instances_map {
        let Some(inst_obj) = val.as_object() else {
            continue;
        };
        if inst_obj.get("driver").and_then(|v| v.as_str()) != Some("antigravity") {
            continue;
        }
        if validate_t3_instance_id(instance_id).is_err() {
            warnings.push("发现无效的 T3 Antigravity 实例 ID，已跳过".to_string());
            continue;
        }

        let sandbox_dir = t3_sandbox_dir(t3_dir, instance_id);
        let oauth_paths = [
            sandbox_dir.join("antigravity-acp/antigravity-oauth-token"),
            sandbox_dir.join("usage-home/.gemini/antigravity-cli/antigravity-oauth-token"),
        ];

        let mut oauth_val: Option<Value> = None;
        for p in &oauth_paths {
            if let Ok(raw) = fs::read_to_string(p) {
                if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                    oauth_val = Some(v);
                    break;
                }
            }
        }

        let acp_token_val: Option<Value> =
            fs::read_to_string(sandbox_dir.join("antigravity-acp/acp_token.json"))
                .ok()
                .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());

        let tok_obj = oauth_val
            .as_ref()
            .and_then(|v| v.get("token"))
            .and_then(|v| v.as_object());

        let refresh_token = tok_obj
            .and_then(|t| t.get("refresh_token"))
            .and_then(|v| v.as_str())
            .or_else(|| {
                acp_token_val
                    .as_ref()
                    .and_then(|v| v.get("refresh_token"))
                    .and_then(|v| v.as_str())
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let Some(refresh_token) = refresh_token else {
            warnings.push(format!(
                "T3 实例 {instance_id} 的沙盒中未找到 refresh_token，已跳过"
            ));
            continue;
        };

        let access_token = tok_obj
            .and_then(|t| t.get("access_token"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let token_type = tok_obj
            .and_then(|t| t.get("token_type"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| Some("Bearer".to_string()));
        let expiry = tok_obj
            .and_then(|t| t.get("expiry"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let expires_in = tok_obj
            .and_then(|t| t.get("expires_in"))
            .and_then(|v| v.as_u64());
        let auth_method = oauth_val
            .as_ref()
            .and_then(|v| v.get("auth_method"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| Some("consumer".to_string()));

        let client_id = acp_token_val
            .as_ref()
            .and_then(|v| v.get("client_id"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let client_secret = acp_token_val
            .as_ref()
            .and_then(|v| v.get("client_secret"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let display_name = inst_obj
            .get("displayName")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(instance_id)
            .to_string();

        let raw_email = oauth_val
            .as_ref()
            .and_then(|v| v.get("id_token_email"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());

        let email = raw_email.unwrap_or_else(|| format!("{instance_id}@t3.local"));
        let alias = display_name
            .strip_prefix("Antigravity · ")
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&email))
            .map(str::to_string);

        let accent_color = inst_obj
            .get("accentColor")
            .and_then(|v| v.as_str())
            .and_then(|c| validate_accent_color(c).ok())
            .unwrap_or_else(|| pick_default_accent_color(instance_id));

        let enabled = inst_obj
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let inst_proxy_raw = extract_env_var(inst_obj, "HTTPS_PROXY")
            .or_else(|| extract_env_var(inst_obj, "HTTP_PROXY"))
            .or_else(|| extract_env_var(inst_obj, "ALL_PROXY"));
        let inst_no_proxy = extract_env_var(inst_obj, "NO_PROXY").unwrap_or_default();

        let proxy = match inst_proxy_raw
            .as_deref()
            .and_then(|raw| normalize_proxy_url(raw).ok().flatten())
        {
            Some(norm) => {
                if !global_proxy_url.is_empty() && norm == global_proxy_url {
                    AccountProxyConfig {
                        mode: AccountProxyMode::Inherit,
                        proxy_url: String::new(),
                        no_proxy: String::new(),
                    }
                } else {
                    AccountProxyConfig {
                        mode: AccountProxyMode::Custom,
                        proxy_url: norm,
                        no_proxy: inst_no_proxy,
                    }
                }
            }
            None => AccountProxyConfig::default(),
        };

        let initial_quota = read_initial_quota_from_cache(&t3_cache_file_path(t3_dir, instance_id));

        entries.push(T3ImportedAccountEntry {
            email,
            alias,
            oauth: OAuthMaterial {
                refresh_token,
                access_token,
                token_type,
                expiry,
                expires_in,
                client_id,
                client_secret,
                project_id: None,
                auth_method,
                refreshed_at: None,
            },
            proxy,
            binding: T3Binding {
                instance_id: instance_id.clone(),
                display_name,
                accent_color,
                enabled,
                resume_on_pool_enable: false,
                last_synced_at: Some(Utc::now().to_rfc3339()),
            },
            initial_quota,
        });
    }

    if entries.is_empty() && warnings.is_empty() {
        return Err("T3 Code 中未找到任何可导入的 Antigravity 实例凭据".to_string());
    }

    Ok((entries, warnings))
}

fn read_initial_quota_from_cache(cache_path: &Path) -> Option<QuotaSnapshot> {
    let raw = fs::read_to_string(cache_path).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    let usage_limits = val.get("usageLimits")?.as_object()?;
    let checked_at = usage_limits
        .get("checkedAt")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| Utc::now().to_rfc3339());
    let windows = usage_limits.get("windows")?.as_array()?;

    let mut buckets = Vec::new();
    for w in windows {
        let Some(w_obj) = w.as_object() else { continue };
        let id = w_obj
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        let label = w_obj
            .get("label")
            .and_then(|v| v.as_str())
            .unwrap_or(&id)
            .to_string();
        let kind = w_obj
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("session");
        let window = if kind == "weekly" || id.contains("weekly") {
            "weekly".to_string()
        } else if id.contains("5h") || kind == "session" {
            "5h".to_string()
        } else {
            kind.to_string()
        };
        let used_percent = w_obj
            .get("usedPercent")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .clamp(0.0, 100.0);
        let remaining_percent = ((100.0 - used_percent) * 10.0).round() / 10.0;
        let remaining_fraction = (remaining_percent / 100.0).clamp(0.0, 1.0);
        let reset_time = w_obj
            .get("resetsAt")
            .and_then(|v| v.as_str())
            .map(str::to_string);

        buckets.push(QuotaBucket {
            id,
            name: label,
            window,
            remaining_fraction,
            remaining_percent,
            used_percent: (used_percent * 10.0).round() / 10.0,
            reset_time,
            description: None,
        });
    }

    if buckets.is_empty() {
        return None;
    }

    Some(QuotaSnapshot {
        checked_at,
        groups: vec![QuotaGroup {
            name: "Gemini Models (T3 缓存)".to_string(),
            description: Some("来自 T3 Code 本地 caches 快照，建议点击查额刷新实时数据".to_string()),
            buckets,
        }],
        raw_summary: None,
        inferred_tier: None,
        last_error: None,
        last_error_status: None,
    })
}

pub fn merge_t3_imported_entry(
    accounts: &mut Vec<AccountRecord>,
    mut entry: T3ImportedAccountEntry,
) -> (bool, bool) {
    let now = Utc::now().to_rfc3339();
    if let Some(existing) = accounts.iter_mut().find(|a| {
        a.t3_binding
            .as_ref()
            .is_some_and(|b| b.instance_id == entry.binding.instance_id)
            || (!entry.email.ends_with("@t3.local")
                && emails_match(&a.email, &entry.email))
            || a.oauth.refresh_token == entry.oauth.refresh_token
    }) {
        entry.binding.resume_on_pool_enable = !entry.binding.enabled
            && existing.t3_binding.as_ref().is_some_and(|binding| {
                binding.instance_id == entry.binding.instance_id && binding.resume_on_pool_enable
            });
        existing.t3_binding = Some(entry.binding);
        if existing.alias.is_none() && entry.alias.is_some() {
            existing.alias = entry.alias;
        }
        let token_changed = !entry.oauth.refresh_token.trim().is_empty()
            && existing.oauth.refresh_token != entry.oauth.refresh_token;
        existing.oauth.refresh_token = entry.oauth.refresh_token;
        if entry.oauth.access_token.is_some() {
            existing.oauth.access_token = entry.oauth.access_token;
        }
        if entry.oauth.expiry.is_some() {
            existing.oauth.expiry = entry.oauth.expiry;
        }
        if entry.oauth.client_id.is_some() {
            existing.oauth.client_id = entry.oauth.client_id;
        }
        if entry.oauth.client_secret.is_some() {
            existing.oauth.client_secret = entry.oauth.client_secret;
        }
        if token_changed || existing.health_status == AccountHealthStatus::Disabled {
            existing.disabled = false;
            existing.health_status = AccountHealthStatus::Unchecked;
            existing.health_message = None;
            if let Some(q) = &mut existing.quota {
                q.last_error = None;
                q.last_error_status = None;
            }
        }
        if existing.quota.is_none() && entry.initial_quota.is_some() {
            existing.quota = entry.initial_quota;
        }
        existing.updated_at = now;
        return (false, true);
    }

    let id = crate::store::generate_account_id(&entry.email, &entry.oauth.refresh_token);
    let unique_id = if accounts.iter().any(|a| a.id == id) {
        format!("acc_{}", &uuid::Uuid::new_v4().simple().to_string()[..12])
    } else {
        id
    };

    accounts.push(AccountRecord {
        id: unique_id,
        email: entry.email,
        label: None,
        alias: entry.alias,
        accent_color: Some(entry.binding.accent_color.clone()),
        notes: None,
        source_format: SourceFormat::Manual,
        source_account_id: Some(entry.binding.instance_id.clone()),
        tier: AccountTier::Unknown,
        tier_manual: false,
        disabled: false,
        locked: false,
        t3_apply_locked: false,
        health_status: AccountHealthStatus::Unchecked,
        health_message: None,
        proxy: entry.proxy,
        oauth: entry.oauth,
        quota: entry.initial_quota,
        available_models: Vec::new(),
        last_probe: None,
        t3_binding: Some(entry.binding),
        created_at: now.clone(),
        updated_at: now,
    });
    (true, false)
}

fn is_synthetic_account_email(email: &str) -> bool {
    let norm = email.trim().to_ascii_lowercase();
    norm.is_empty() || norm.ends_with("@unknown.local") || norm.ends_with("@antigravity.local")
}

/// Reconciles an account's OAuth credentials bidirectionally across Hub sandboxes,
/// linked T3 Code sandboxes, and a matching active `agy` CLI default file.
/// Returns `true` if `account` was updated in memory and should be persisted to `pool.json`.
pub fn sync_single_account_tokens_with_targets(
    data_dir: &Path,
    settings: &AppSettings,
    account: &mut AccountRecord,
    t3_instances: &[T3InstanceSummary],
    cli_home_override: Option<&Path>,
) -> bool {
    let t3_dir = PathBuf::from(&settings.t3_dir);
    let mut sandboxes = vec![manager_sandbox_dir(data_dir, &account.id)];
    let mut seen_instances = Vec::new();
    if let Some(ref binding) = account.t3_binding {
        if validate_t3_instance_id(&binding.instance_id).is_ok() {
            seen_instances.push(binding.instance_id.clone());
        }
    }
    for inst in t3_instances {
        if inst.linked_account_id.as_deref() == Some(account.id.as_str())
            && validate_t3_instance_id(&inst.instance_id).is_ok()
            && !seen_instances.iter().any(|id| id == &inst.instance_id)
        {
            seen_instances.push(inst.instance_id.clone());
        }
    }
    for inst_id in seen_instances {
        sandboxes.push(t3_sandbox_dir(&t3_dir, &inst_id));
    }

    let mut pulled_change = false;
    for sandbox_dir in &sandboxes {
        if sandbox_dir.is_dir() && sync_refreshed_oauth_from_sandbox(sandbox_dir, account) {
            pulled_change = true;
        }
    }

    let cli_path = agy_cli_token_file_path(cli_home_override);
    let known_email = !is_synthetic_account_email(&account.email);
    if known_email {
        if let Some(ref path) = cli_path {
            if let Some((cli_oauth, Some(cli_email))) = read_oauth_snapshot_from_file(path) {
                if emails_match(&cli_email, &account.email)
                    && merge_fresher_oauth_into_account(account, &cli_oauth, Some(&cli_email))
                {
                    pulled_change = true;
                }
            }
        }
    }

    if pulled_change {
        account.updated_at = Utc::now().to_rfc3339();
    }

    for sandbox_dir in &sandboxes {
        if sandbox_dir.is_dir() {
            let _ = sync_oauth_files_in_existing_sandbox(sandbox_dir, account, settings);
        }
    }

    if known_email {
        if let Some(ref path) = cli_path {
            if read_active_agy_cli_email(cli_home_override)
                .is_some_and(|active| emails_match(&active, &account.email))
            {
                let should_push = match read_oauth_snapshot_from_file(path) {
                    Some((cli_oauth, _)) => {
                        !is_candidate_oauth_fresher(&account.oauth, &cli_oauth)
                            && (is_candidate_oauth_fresher(&cli_oauth, &account.oauth)
                                || (cli_oauth.refresh_token.trim()
                                    != account.oauth.refresh_token.trim()
                                    && parse_oauth_expiry(account.oauth.expiry.as_deref())
                                        >= parse_oauth_expiry(cli_oauth.expiry.as_deref())))
                    }
                    None => false,
                };
                if should_push {
                    let _ = write_json_atomic_0600(path, &build_oauth_file_payload(account));
                }
            }
        }
    }

    pulled_change
}

pub fn reconcile_pool_oauth_with_targets(
    data_dir: &Path,
    settings: &AppSettings,
    accounts: &mut [AccountRecord],
    t3_instances: &[T3InstanceSummary],
    cli_home_override: Option<&Path>,
) -> bool {
    let mut changed = false;
    for account in accounts {
        if sync_single_account_tokens_with_targets(
            data_dir,
            settings,
            account,
            t3_instances,
            cli_home_override,
        ) {
            changed = true;
        }
    }
    changed
}

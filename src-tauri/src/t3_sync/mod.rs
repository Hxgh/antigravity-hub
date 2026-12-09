mod cache;
mod discovery;
mod instances;

pub use cache::{
    build_t3_model_catalog, read_t3_cache_models, read_t3_hidden_models,
    refresh_linked_t3_cache_after_quota, write_t3_hidden_models,
};
pub use discovery::{
    agy_cli_token_file_path, build_instance_lookup_map, collect_accounts_from_t3,
    discover_local_oauth_client_from_t3, discover_t3_base_config, merge_t3_imported_entry,
    read_active_agy_cli_email, reconcile_pool_oauth_with_targets,
    set_account_as_agy_cli_default, sync_single_account_tokens_with_targets,
    T3DiscoveredBaseConfig, T3ImportedAccountEntry,
};
pub(crate) use instances::{ApplyInstanceState, T3ApplyInventory};
pub use instances::{
    compute_live_status_for_account, inspect_t3_instances, remove_t3_instance, sync_account_to_t3,
    toggle_t3_instance_enabled, SyncT3Input, SyncT3Outcome,
};

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::fs_safe::{create_timestamped_backup_0600, write_json_atomic_0600};
use crate::models::{AccountRecord, ACCENT_PALETTE};
use crate::proxy::mask_proxy_url;

pub fn t3_settings_path(t3_dir: &Path) -> PathBuf {
    t3_dir.join("userdata").join("settings.json")
}

pub fn t3_client_settings_path(t3_dir: &Path) -> PathBuf {
    t3_dir.join("userdata").join("client-settings.json")
}


pub fn t3_providers_antigravity_dir(t3_dir: &Path) -> PathBuf {
    t3_dir
        .join("userdata")
        .join("providers")
        .join("antigravity")
}

pub fn t3_caches_dir(t3_dir: &Path) -> PathBuf {
    t3_dir.join("caches")
}

pub fn t3_sandbox_hash(instance_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(instance_id.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn t3_sandbox_dir(t3_dir: &Path, instance_id: &str) -> PathBuf {
    t3_providers_antigravity_dir(t3_dir).join(t3_sandbox_hash(instance_id))
}

fn t3_cache_file_path(t3_dir: &Path, instance_id: &str) -> PathBuf {
    t3_caches_dir(t3_dir).join(format!("{instance_id}.json"))
}

fn validate_t3_instance_id(instance_id: &str) -> Result<(), String> {
    if instance_id.trim().is_empty()
        || matches!(instance_id, "." | "..")
        || instance_id
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
    {
        return Err("T3 供应商实例 ID 无效".to_string());
    }
    Ok(())
}

pub fn default_instance_id_for_account(account: &AccountRecord) -> String {
    if let Some(binding) = &account.t3_binding {
        if !binding.instance_id.trim().is_empty() {
            return binding.instance_id.clone();
        }
    }
    let seed = if !account.email.trim().is_empty() && !account.email.ends_with("@unknown.local") {
        account.email.trim().to_ascii_lowercase()
    } else {
        account.id.clone()
    };
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    let hex_str = hex::encode(hasher.finalize());
    format!("antigravity_{}", &hex_str[..8])
}

pub fn default_display_name(account: &AccountRecord) -> String {
    if let Some(a) = account.alias.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return a.to_string();
    }
    if let Some(l) = account.label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return l.to_string();
    }
    let local = account.email.split('@').next().unwrap_or(&account.email).trim();
    if local.is_empty() {
        account.email.clone()
    } else {
        local.to_string()
    }
}

pub fn pick_default_accent_color(seed: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    let bytes = hasher.finalize();
    let idx = (bytes[0] as usize) % ACCENT_PALETTE.len();
    ACCENT_PALETTE[idx].to_string()
}

pub fn validate_accent_color(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.len() == 7
        && trimmed.starts_with('#')
        && trimmed[1..].chars().all(|c| c.is_ascii_hexdigit())
    {
        return Ok(trimmed.to_ascii_uppercase());
    }
    Err(format!(
        "无效的 accentColor \"{trimmed}\"，请使用 #RRGGBB 六位十六进制格式"
    ))
}

fn read_settings_json_map(settings_path: &Path) -> Result<Map<String, Value>, String> {
    if !settings_path.exists() {
        return Ok(Map::new());
    }
    let raw = fs::read_to_string(settings_path)
        .map_err(|e| format!("读取 T3 settings.json 失败 ({}): {e}", settings_path.display()))?;
    if raw.trim().is_empty() {
        return Ok(Map::new());
    }
    let val: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("解析 T3 settings.json 失败 ({}): {e}", settings_path.display()))?;
    val.as_object()
        .cloned()
        .ok_or_else(|| "T3 settings.json 根节点不是 JSON 对象".to_string())
}

fn count_enabled_instances(instances: &Map<String, Value>) -> usize {
    instances
        .values()
        .filter(|entry| entry["driver"] == "antigravity" && entry["enabled"] == true)
        .count()
}

fn provider_instances(root: &Map<String, Value>) -> Result<Option<&Map<String, Value>>, String> {
    match root.get("providerInstances") {
        Some(Value::Object(instances)) => Ok(Some(instances)),
        Some(_) => Err("T3 settings.json 的 providerInstances 不是 JSON 对象".to_string()),
        None => Ok(None),
    }
}

fn publish_t3_instance(
    settings_path: &Path,
    instance_id: &str,
    previous_instance: Option<&Value>,
    updated_instance: Map<String, Value>,
) -> Result<(String, usize), String> {
    // T3 may have changed unrelated settings while the instance sandbox was prepared.
    let mut root = read_settings_json_map(settings_path)?;
    let instances = root
        .entry("providerInstances")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| "T3 settings.json 的 providerInstances 不是 JSON 对象".to_string())?;
    if instances.get(instance_id) != previous_instance {
        return Err("T3 Code 中的实例配置已更新，请刷新后重试".to_string());
    }
    instances.insert(instance_id.to_string(), Value::Object(updated_instance));
    let enabled_count = count_enabled_instances(instances);
    let backup = create_timestamped_backup_0600(settings_path)?;
    write_json_atomic_0600(settings_path, &Value::Object(root))?;
    Ok((
        backup
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
        enabled_count,
    ))
}

fn read_sandbox_email(sandbox_dir: &Path) -> Option<String> {
    let paths = [
        sandbox_dir.join("antigravity-acp/antigravity-oauth-token"),
        sandbox_dir.join("usage-home/.gemini/antigravity-cli/antigravity-oauth-token"),
    ];
    for p in paths {
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(email) = val.get("id_token_email").and_then(|v| v.as_str()) {
                    if !email.trim().is_empty() {
                        return Some(email.trim().to_ascii_lowercase());
                    }
                }
            }
        }
    }
    None
}

fn read_acp_log_email(sandbox_dir: &Path) -> Option<String> {
    let log_dir = sandbox_dir.join("antigravity-acp").join("log");
    let entries = fs::read_dir(&log_dir).ok()?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.starts_with("acp-server-") && name.ends_with(".log"))
        })
        .collect();
    files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));

    for path in files.into_iter().take(5) {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        for line in raw.lines().rev() {
            let Some((_, after)) = line.split_once("applyAuthResult:") else {
                continue;
            };
            let Some((_, email_part)) = after.split_once("email=") else {
                continue;
            };
            let email = email_part
                .split([',', ';', ' ', '\t'])
                .next()
                .map(str::trim)
                .unwrap_or("");
            if email.contains('@') && !email.is_empty() {
                return Some(email.to_ascii_lowercase());
            }
        }
    }
    None
}

fn extract_proxy_summary(inst_obj: &Map<String, Value>) -> String {
    let Some(env_arr) = inst_obj.get("environment").and_then(|v| v.as_array()) else {
        return "直连".to_string();
    };
    for entry in env_arr {
        if let Some(obj) = entry.as_object() {
            let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.eq_ignore_ascii_case("HTTPS_PROXY") || name.eq_ignore_ascii_case("ALL_PROXY") {
                if let Some(val) = obj.get("value").and_then(|v| v.as_str()) {
                    if !val.trim().is_empty() {
                        return mask_proxy_url(val);
                    }
                }
            }
        }
    }
    "直连".to_string()
}


#[cfg(test)]
mod tests {
    use super::instances::read_json_value;
    use super::*;
    use serde_json::json;

    #[test]
    fn publishing_preserves_unrelated_changes_and_rejects_same_instance_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let previous = json!({"driver": "antigravity", "enabled": true, "displayName": "Old"});
        let updated = json!({"driver": "antigravity", "enabled": true, "displayName": "New"});
        let external = json!({
            "providerInstances": {
                "current": previous,
                "another": {"driver": "antigravity", "enabled": true}
            },
            "customSetting": "updated externally"
        });
        write_json_atomic_0600(&path, &external).unwrap();
        let (backup, enabled_count) = publish_t3_instance(
            &path,
            "current",
            Some(&previous),
            updated.as_object().unwrap().clone(),
        )
        .unwrap();
        assert_eq!(enabled_count, 2);
        assert_eq!(read_json_value(Path::new(&backup)), Some(external.clone()));
        let mut expected = external;
        expected["providerInstances"]["current"] = updated.clone();
        assert_eq!(read_json_value(&path), Some(expected.clone()));

        let conflict = publish_t3_instance(
            &path,
            "current",
            Some(&previous),
            updated.as_object().unwrap().clone(),
        );
        assert!(conflict.unwrap_err().contains("已更新"));
        assert_eq!(read_json_value(&path), Some(expected));
    }
}

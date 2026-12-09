use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use chrono::Utc;
use serde_json::{json, Map, Value};

use crate::fs_safe::{create_timestamped_backup_0600, ensure_dir_0700, write_json_atomic_0600};
use crate::models::{base_model_slug, AccountModelInfo, AccountRecord, QuotaSnapshot};

use super::{
    read_settings_json_map, t3_cache_file_path, t3_client_settings_path, validate_t3_instance_id,
};

pub(super) fn normalize_agy_model_to_t3_slug(id: &str, name: &str) -> (String, String) {
    let slug = base_model_slug(id);

    let mut clean_name = name.trim().to_string();
    if let Some(idx) = clean_name.rfind('(') {
        if clean_name.ends_with(')') {
            let inside = clean_name[idx + 1..clean_name.len() - 1]
                .trim()
                .to_ascii_lowercase();
            if matches!(inside.as_str(), "low" | "medium" | "high" | "xhigh") {
                clean_name = clean_name[..idx].trim().to_string();
            }
        }
    }
    if let Some(stripped) = clean_name.strip_suffix(" Thinking") {
        clean_name = stripped.trim().to_string();
    }
    if clean_name.is_empty() {
        clean_name = slug.clone();
    }
    (slug, clean_name)
}

pub fn read_t3_cache_models(t3_dir: &Path, instance_id: &str) -> Vec<AccountModelInfo> {
    if validate_t3_instance_id(instance_id).is_err() {
        return Vec::new();
    }
    let path = t3_cache_file_path(t3_dir, instance_id);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let Some(arr) = map.get("models").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let slug = obj
            .get("slug")
            .or_else(|| obj.get("id"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(s) = slug {
            let name = obj
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .unwrap_or(s);
            if !out.iter().any(|m: &AccountModelInfo| m.id == s) {
                out.push(AccountModelInfo {
                    id: s.to_string(),
                    name: name.to_string(),
                });
            }
        }
    }
    out
}

pub fn build_t3_model_catalog(
    t3_dir: &Path,
    instance_id: Option<&str>,
    agy_models: &[AccountModelInfo],
) -> Vec<AccountModelInfo> {
    let mut out = instance_id
        .map(|id| read_t3_cache_models(t3_dir, id))
        .unwrap_or_default();

    if out.is_empty() {
        for m in agy_models {
            let (slug, name) = normalize_agy_model_to_t3_slug(&m.id, &m.name);
            if !slug.is_empty() && !out.iter().any(|x| x.id == slug) {
                out.push(AccountModelInfo { id: slug, name });
            }
        }
    }

    out
}

pub(super) fn ensure_t3_model_visible(
    t3_dir: &Path,
    instance_id: &str,
    agy_models: &[AccountModelInfo],
    hidden_models: &[String],
) -> Result<(), String> {
    if hidden_models.is_empty() {
        return Ok(());
    }
    let catalog = build_t3_model_catalog(t3_dir, Some(instance_id), agy_models);
    if !catalog.is_empty()
        && catalog.iter().all(|model| {
            hidden_models
                .iter()
                .any(|hidden| hidden.trim() == model.id)
        })
    {
        return Err("请为启用的 T3 Code 实例至少保留一个可见模型".to_string());
    }
    Ok(())
}

pub fn read_t3_hidden_models(t3_dir: &Path, instance_id: &str) -> Vec<String> {
    let path = t3_client_settings_path(t3_dir);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let Some(arr) = root
        .get("providerModelPreferences")
        .and_then(|v| v.as_object())
        .and_then(|prefs| prefs.get(instance_id))
        .and_then(|v| v.as_object())
        .and_then(|entry| entry.get("hiddenModels"))
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| v.as_str().map(str::trim))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn write_t3_hidden_models(
    t3_dir: &Path,
    instance_id: &str,
    hidden_models: &[String],
) -> Result<(), String> {
    update_t3_hidden_models(t3_dir, instance_id, hidden_models).map(|_| ())
}

pub(super) fn update_t3_hidden_models(
    t3_dir: &Path,
    instance_id: &str,
    hidden_models: &[String],
) -> Result<bool, String> {
    validate_t3_instance_id(instance_id)?;
    let path = t3_client_settings_path(t3_dir);
    let mut root_map = read_settings_json_map(&path)?;
    let mut prefs_map = root_map
        .get("providerModelPreferences")
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();

    let mut deduped: Vec<String> = Vec::new();
    for slug in hidden_models {
        let s = slug.trim();
        if !s.is_empty() && !deduped.iter().any(|x| x == s) {
            deduped.push(s.to_string());
        }
    }

    let old_entry = prefs_map.get(instance_id).and_then(Value::as_object);
    let old_hidden = old_entry.and_then(|entry| entry.get("hiddenModels"));
    let is_unchanged = match old_hidden {
        None => deduped.is_empty(),
        Some(Value::Array(items)) => {
            let current: BTreeSet<_> = items.iter().filter_map(Value::as_str).collect();
            items.iter().all(Value::is_string)
                && current == deduped.iter().map(String::as_str).collect()
        }
        Some(_) => false,
    };
    if is_unchanged {
        return Ok(false);
    }

    if deduped.is_empty() {
        if let Some(entry_val) = prefs_map.get_mut(instance_id) {
            if let Some(entry_obj) = entry_val.as_object_mut() {
                entry_obj.remove("hiddenModels");
                if entry_obj.is_empty() {
                    prefs_map.remove(instance_id);
                }
            }
        }
    } else {
        let mut entry_obj = prefs_map
            .get(instance_id)
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
        entry_obj.insert(
            "hiddenModels".into(),
            Value::Array(deduped.into_iter().map(Value::String).collect()),
        );
        prefs_map.insert(instance_id.to_string(), Value::Object(entry_obj));
    }

    root_map.insert("providerModelPreferences".into(), Value::Object(prefs_map));
    ensure_dir_0700(&t3_dir.join("userdata"))?;
    create_timestamped_backup_0600(&path)?;
    write_json_atomic_0600(&path, &Value::Object(root_map))?;
    Ok(true)
}

pub(super) fn sync_t3_cache_file(
    cache_path: &Path,
    instance_id: &str,
    display_name: &str,
    accent_color: &str,
    enabled: bool,
    quota: Option<&QuotaSnapshot>,
    agy_models: &[AccountModelInfo],
) -> Result<(), String> {
    let mut map: Map<String, Value> = if cache_path.exists() {
        fs::read_to_string(cache_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    } else {
        Map::new()
    };

    let now = Utc::now().to_rfc3339();
    map.insert("displayName".into(), Value::String(display_name.to_string()));
    map.insert("accentColor".into(), Value::String(accent_color.to_string()));
    map.insert("enabled".into(), Value::Bool(enabled));
    map.insert("installed".into(), Value::Bool(true));
    map.insert(
        "status".into(),
        Value::String(if enabled { "ready" } else { "disabled" }.into()),
    );
    map.insert("instanceId".into(), Value::String(instance_id.to_string()));
    map.insert("driver".into(), Value::String("antigravity".into()));
    map.insert("checkedAt".into(), Value::String(now.clone()));

    map.entry("showInteractionModeToggle".to_string())
        .or_insert(Value::Bool(false));
    map.entry("supportedRuntimeModes".to_string())
        .or_insert_with(|| json!(["approval-required", "auto-accept-edits"]));
    map.entry("supportsConversationRollback".to_string())
        .or_insert(Value::Bool(true));
    map.entry("supportsTextGeneration".to_string())
        .or_insert(Value::Bool(false));
    map.entry("auth".to_string()).or_insert_with(|| {
        json!({
            "status": "authenticated",
            "type": "oauth-personal",
            "label": "Google account"
        })
    });
    map.entry("setup".to_string()).or_insert_with(|| {
        json!({
            "canAuthenticate": true,
            "canInstall": true
        })
    });
    let existing_models_empty = map
        .get("models")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty);
    if existing_models_empty {
        let cache_models = build_t3_cache_models(agy_models);
        if !cache_models.is_empty() {
            map.insert("models".into(), Value::Array(cache_models));
        } else {
            map.entry("models".to_string()).or_insert_with(|| json!([]));
        }
    }
    map.entry("slashCommands".to_string())
        .or_insert_with(|| json!([]));
    map.entry("skills".to_string())
        .or_insert_with(|| json!([]));

    if let Some(usage_limits) = quota.and_then(build_t3_usage_limits) {
        map.insert("usageLimits".into(), usage_limits);
    }

    write_json_atomic_0600(cache_path, &Value::Object(map))
}

pub fn refresh_linked_t3_cache_after_quota(t3_dir: &Path, account: &AccountRecord) {
    let Some(binding) = account.t3_binding.as_ref() else {
        return;
    };
    if !binding.enabled || validate_t3_instance_id(&binding.instance_id).is_err() {
        return;
    }
    let cache_path = t3_cache_file_path(t3_dir, &binding.instance_id);
    let Ok(raw) = fs::read_to_string(&cache_path) else {
        return;
    };
    let Ok(Value::Object(mut map)) = serde_json::from_str::<Value>(&raw) else {
        return;
    };

    let mut changed = false;
    let existing_models_empty = map
        .get("models")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty);
    if existing_models_empty && !account.available_models.is_empty() {
        let cache_models = build_t3_cache_models(&account.available_models);
        if !cache_models.is_empty() {
            map.insert("models".into(), Value::Array(cache_models));
            changed = true;
        }
    }
    if let Some(usage_limits) = account.quota.as_ref().and_then(build_t3_usage_limits) {
        map.insert("usageLimits".into(), usage_limits);
        map.insert("checkedAt".into(), Value::String(Utc::now().to_rfc3339()));
        changed = true;
    }
    if changed {
        let _ = write_json_atomic_0600(&cache_path, &Value::Object(map));
    }
}

fn build_t3_usage_limits(q: &QuotaSnapshot) -> Option<Value> {
    let mut windows = Vec::new();
    for grp in &q.groups {
        for b in &grp.buckets {
            let kind = if b.window.eq_ignore_ascii_case("5h") || b.id.contains("5h") {
                "session"
            } else if b.window.eq_ignore_ascii_case("weekly") || b.id.contains("weekly") {
                "weekly"
            } else {
                "session"
            };
            let mins = if kind == "session" { 300 } else { 10080 };
            let label = format!(
                "{} · {}",
                grp.name,
                if kind == "session" { "5-hour" } else { "Weekly" }
            );
            windows.push(json!({
                "id": b.id,
                "kind": kind,
                "label": label,
                "usedPercent": b.used_percent,
                "resetsAt": b.reset_time,
                "windowDurationMins": mins
            }));
        }
    }
    (!windows.is_empty()).then(|| {
        json!({
            "checkedAt": q.checked_at,
            "windows": windows
        })
    })
}

fn build_t3_cache_models(agy_models: &[AccountModelInfo]) -> Vec<Value> {
    let mut models = Vec::new();
    for model in agy_models {
        let (slug, name) = normalize_agy_model_to_t3_slug(&model.id, &model.name);
        if slug.is_empty() || models.iter().any(|item: &Value| item["slug"] == slug) {
            continue;
        }
        let mut entry = json!({
            "slug": slug,
            "name": name,
            "isCustom": false,
            "isDefault": models.is_empty(),
        });
        if models.is_empty() {
            entry["aliases"] = json!(["antigravity-default"]);
        }
        models.push(entry);
    }
    models
}

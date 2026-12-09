use chrono::{DateTime, TimeZone, Utc};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::models::{
    mask_secret_preview, AccountHealthStatus, AccountProxyConfig, AccountProxyMode, AccountRecord,
    AccountTier, ExportFormat, OAuthMaterial, SourceFormat,
};
use crate::proxy::normalize_proxy_url;

#[derive(Debug, Clone)]
pub struct NormalizedImportAccount {
    pub email: String,
    pub label: Option<String>,
    pub alias: Option<String>,
    pub notes: Option<String>,
    pub source_format: SourceFormat,
    pub source_account_id: Option<String>,
    pub tier: AccountTier,
    pub disabled: bool,
    pub health_status: AccountHealthStatus,
    pub health_message: Option<String>,
    pub proxy: AccountProxyConfig,
    pub oauth: OAuthMaterial,
}

#[derive(Debug, Clone)]
pub struct ParsedImportBatch {
    pub detected_format: SourceFormat,
    pub accounts: Vec<NormalizedImportAccount>,
    pub warnings: Vec<String>,
}

pub(crate) const MAX_IMPORT_BYTES: usize = 8 * 1024 * 1024;

pub(crate) fn parse_import_payload(
    raw_json: Option<&str>,
    raw_json_files: Option<&[String]>,
    explicit_format: Option<SourceFormat>,
) -> Result<ParsedImportBatch, String> {
    let files = match (raw_json, raw_json_files) {
        (Some(raw), None) => {
            if raw.len() > MAX_IMPORT_BYTES {
                return Err("导入内容超过 8 MiB".to_string());
            }
            return parse_import_json(raw, explicit_format);
        }
        (None, Some(files)) if !files.is_empty() => files,
        _ => return Err("请提供 JSON 文本或选择至少一个 JSON 文件".to_string()),
    };

    if files.iter().map(String::len).sum::<usize>() > MAX_IMPORT_BYTES {
        return Err("导入内容超过 8 MiB".to_string());
    }

    let mut batches = files.iter().enumerate().map(|(index, raw)| {
        let file_number = index + 1;
        let mut parsed = parse_import_json(raw, explicit_format)
            .map_err(|error| format!("第 {file_number} 个文件：{error}"))?;
        for warning in &mut parsed.warnings {
            *warning = format!("第 {file_number} 个文件：{warning}");
        }
        Ok::<_, String>(parsed)
    });
    let mut merged = batches.next().expect("nonempty import files")?;
    for batch in batches {
        let batch = batch?;
        merged.accounts.extend(batch.accounts);
        merged.warnings.extend(batch.warnings);
    }
    Ok(merged)
}

pub fn parse_import_json(
    raw: &str,
    explicit_format: Option<SourceFormat>,
) -> Result<ParsedImportBatch, String> {
    let trimmed = raw.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err("导入内容为空，请提供有效的 JSON 文本或文件".to_string());
    }

    let root: Value =
        serde_json::from_str(trimmed).map_err(|e| format!("JSON 解析失败: {e}"))?;

    if root.get("redacted").and_then(Value::as_bool) == Some(true) {
        return Err("脱敏导出不含可用凭据，请使用完整导出文件".to_string());
    }

    let items = extract_item_array(&root)?;
    if items.is_empty() {
        return Err("未在 JSON 中找到任何账号记录".to_string());
    }

    let detected_format = explicit_format.unwrap_or_else(|| detect_format(&root, &items));
    let mut accounts = Vec::new();
    let mut warnings = Vec::new();

    for (idx, item) in items.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            warnings.push(format!("第 {} 项不是 JSON 对象，已跳过", idx + 1));
            continue;
        };

        let item_format = explicit_format.unwrap_or_else(|| detect_object_format(obj, detected_format));
        match normalize_object(obj, item_format) {
            Ok((acc, mut item_warnings)) => {
                warnings.append(&mut item_warnings);
                accounts.push(acc);
            }
            Err(reason) => {
                warnings.push(format!("第 {} 项已跳过: {reason}", idx + 1));
            }
        }
    }

    if accounts.is_empty() {
        let detail = if warnings.is_empty() {
            "没有有效的 Antigravity 账号".to_string()
        } else {
            warnings.join("；")
        };
        return Err(format!("未能导入任何有效账号: {detail}"));
    }

    Ok(ParsedImportBatch {
        detected_format,
        accounts,
        warnings,
    })
}

fn extract_item_array(root: &Value) -> Result<Vec<Value>, String> {
    match root {
        Value::Array(arr) => Ok(arr.clone()),
        Value::Object(map) => {
            for key in ["accounts", "items", "list", "records"] {
                if let Some(Value::Array(arr)) = map.get(key) {
                    return Ok(arr.clone());
                }
            }
            if let Some(data) = map.get("data") {
                match data {
                    Value::Array(arr) => return Ok(arr.clone()),
                    Value::Object(inner) => {
                        for key in ["accounts", "items", "list"] {
                            if let Some(Value::Array(arr)) = inner.get(key) {
                                return Ok(arr.clone());
                            }
                        }
                        return Ok(vec![Value::Object(inner.clone())]);
                    }
                    _ => {}
                }
            }
            Ok(vec![root.clone()])
        }
        _ => Err("JSON 根节点必须是对象或对象数组".to_string()),
    }
}

fn detect_format(root: &Value, items: &[Value]) -> SourceFormat {
    if let Some(obj) = root.as_object() {
        if let Some(fmt) = obj.get("format").and_then(|v| v.as_str()) {
            let lower = fmt.to_ascii_lowercase();
            if lower.contains("cockpit") {
                return SourceFormat::Cockpit;
            }
            if lower.contains("sub2api") {
                return SourceFormat::Sub2api;
            }
            if lower.contains("cpa") || lower.contains("cliproxy") {
                return SourceFormat::Cpa;
            }
        }
    }

    for item in items {
        if let Some(obj) = item.as_object() {
            return detect_object_format(obj, SourceFormat::Cpa);
        }
    }
    SourceFormat::Cpa
}

fn detect_object_format(obj: &Map<String, Value>, fallback: SourceFormat) -> SourceFormat {
    if obj.contains_key("platform") || (obj.contains_key("credentials") && obj.contains_key("status"))
    {
        return SourceFormat::Sub2api;
    }
    if obj.get("type").and_then(|v| v.as_str()) == Some("antigravity")
        || obj.contains_key("expired")
        || (obj.contains_key("refresh_token") && !obj.contains_key("token") && !obj.contains_key("credentials"))
    {
        return SourceFormat::Cpa;
    }
    if obj.contains_key("token") || obj.contains_key("credentials") || obj.contains_key("id_token_email") {
        return SourceFormat::Cockpit;
    }
    fallback
}

fn normalize_object(
    obj: &Map<String, Value>,
    format: SourceFormat,
) -> Result<(NormalizedImportAccount, Vec<String>), String> {
    let mut warnings = Vec::new();

    if let Some(platform) = get_str(obj, &["platform"]) {
        let lower = platform.to_ascii_lowercase();
        if !matches!(
            lower.as_str(),
            "antigravity" | "gemini" | "google" | "google-antigravity" | "agy"
        ) {
            return Err("不支持的 platform 值".to_string());
        }
    }

    // Collect candidate nested credential maps (supports top-level, token, token.token, credentials, auth)
    let mut layers: Vec<&Map<String, Value>> = Vec::new();
    if let Some(creds) = obj.get("credentials").and_then(|v| v.as_object()) {
        layers.push(creds);
        if let Some(inner) = creds.get("token").and_then(|v| v.as_object()) {
            layers.push(inner);
        }
    }
    if let Some(token_obj) = obj.get("token").and_then(|v| v.as_object()) {
        layers.push(token_obj);
        if let Some(inner) = token_obj.get("token").and_then(|v| v.as_object()) {
            layers.push(inner);
        }
    }
    if let Some(auth_obj) = obj.get("auth").and_then(|v| v.as_object()) {
        layers.push(auth_obj);
    }
    layers.push(obj);

    let extra_obj = obj.get("extra").and_then(|v| v.as_object());

    let refresh_token = find_str_in_layers(&layers, &["refresh_token", "refreshToken"])
        .ok_or_else(|| "缺少 refresh_token 字段".to_string())?;
    if refresh_token.trim().is_empty() {
        return Err("refresh_token 为空".to_string());
    }
    if refresh_token.starts_with("[REDACTED:") || refresh_token == "[REDACTED]" {
        return Err("refresh_token 已脱敏，请使用完整凭据".to_string());
    }

    let access_token = find_str_in_layers(&layers, &["access_token", "accessToken"]);
    let token_type = find_str_in_layers(&layers, &["token_type", "tokenType"])
        .or_else(|| Some("Bearer".to_string()));
    let client_id = find_str_in_layers(&layers, &["client_id", "clientId"]);
    let client_secret = find_str_in_layers(&layers, &["client_secret", "clientSecret"]);
    let project_id = find_str_in_layers(&layers, &["project_id", "projectId"])
        .or_else(|| extra_obj.and_then(|m| get_str(m, &["project_id", "projectId"])));
    let auth_method = find_str_in_layers(&layers, &["auth_method", "authMethod"])
        .or_else(|| Some("consumer".to_string()));

    let expires_in = find_u64_in_layers(&layers, &["expires_in", "expiresIn"]);
    let expiry = find_expiry_in_layers(&layers);

    let raw_email = find_str_in_layers(
        &layers,
        &["email", "id_token_email", "account_email", "user_email"],
    )
    .or_else(|| {
        obj.get("user")
            .and_then(|v| v.as_object())
            .and_then(|m| get_str(m, &["email"]))
    })
    .or_else(|| extra_obj.and_then(|m| get_str(m, &["email"])));

    let name_field = get_str(obj, &["name", "alias", "display_name", "displayName", "label"]);

    let email = match raw_email {
        Some(e) if !e.trim().is_empty() => e.trim().to_ascii_lowercase(),
        _ => match &name_field {
            Some(n) if n.contains('@') => n.trim().to_ascii_lowercase(),
            Some(n) if !n.trim().is_empty() => {
                warnings.push("有账号缺少 email 字段，已使用名称作为标识（建议导入后补充邮箱）".to_string());
                n.trim().to_string()
            }
            _ => {
                let fp = short_hash(&refresh_token);
                warnings.push(format!(
                    "有账号缺少 email 与 name 字段，已生成局部标识 account-{fp}"
                ));
                format!("account-{fp}@unknown.local")
            }
        },
    };

    let alias = get_str(obj, &["alias", "displayName", "display_name"]).or_else(|| {
        name_field.as_ref().and_then(|n| {
            if n.eq_ignore_ascii_case(&email) {
                None
            } else {
                Some(n.clone())
            }
        })
    });
    let label = get_str(obj, &["label", "group"])
        .or_else(|| {
            obj.get("tags")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .filter(|s| !s.is_empty())
        })
        .or_else(|| extra_obj.and_then(|m| get_str(m, &["label", "group"])));
    let notes = get_str(obj, &["notes", "note", "remark", "description"])
        .or_else(|| extra_obj.and_then(|m| get_str(m, &["notes", "remark"])));

    let source_account_id = get_str(obj, &["id", "account_id", "accountId", "uuid"]);

    // Status detection (accounts stored in Hub pool are always active in the pool)
    let status_str = get_str(obj, &["status", "state"]).map(|s| s.to_ascii_lowercase());
    let disabled = false;

    let health_status = if matches!(status_str.as_deref(), Some("tos_violation" | "banned")) {
        AccountHealthStatus::TosViolation
    } else if matches!(status_str.as_deref(), Some("validation_required")) {
        AccountHealthStatus::ValidationRequired
    } else if matches!(status_str.as_deref(), Some("expired" | "unauthorized" | "auth_expired")) {
        AccountHealthStatus::AuthExpired
    } else if matches!(status_str.as_deref(), Some("error")) {
        AccountHealthStatus::Error
    } else {
        AccountHealthStatus::Unchecked
    };

    let health_message = get_str(obj, &["error", "error_message", "status_message"]);

    // Tier detection
    let tier = [Some(obj), obj.get("quota").and_then(Value::as_object), extra_obj]
        .into_iter()
        .flatten()
        .flat_map(|fields| {
            ["tier", "plan", "subscription_tier", "subscriptionTier", "subscription"]
                .into_iter()
                .filter_map(|key| fields.get(key).and_then(Value::as_str))
        })
        .find_map(AccountTier::from_plan_label)
        .unwrap_or(AccountTier::Unknown);

    // Optional proxy detection
    let proxy = parse_optional_proxy(obj, extra_obj, &mut warnings);

    Ok((
        NormalizedImportAccount {
            email,
            label,
            alias,
            notes,
            source_format: format,
            source_account_id,
            tier,
            disabled,
            health_status,
            health_message,
            proxy,
            oauth: OAuthMaterial {
                refresh_token,
                access_token,
                token_type,
                expiry,
                expires_in,
                client_id,
                client_secret,
                project_id,
                auth_method,
                refreshed_at: None,
            },
        },
        warnings,
    ))
}

fn parse_optional_proxy(
    obj: &Map<String, Value>,
    extra: Option<&Map<String, Value>>,
    warnings: &mut Vec<String>,
) -> AccountProxyConfig {
    let raw_proxy = get_str(obj, &["proxy_url", "proxyUrl", "proxy"])
        .or_else(|| {
            obj.get("proxy")
                .and_then(|v| v.as_object())
                .and_then(|p| get_str(p, &["url", "proxy_url", "proxyUrl"]))
        })
        .or_else(|| extra.and_then(|m| get_str(m, &["proxy_url", "proxyUrl"])));

    if let Some(raw) = raw_proxy {
        match normalize_proxy_url(&raw) {
            Ok(Some(norm)) => {
                return AccountProxyConfig {
                    mode: AccountProxyMode::Custom,
                    proxy_url: norm,
                    no_proxy: String::new(),
                };
            }
            Ok(None) => {}
            Err(err) => {
                warnings.push(format!("导入项中的代理配置无效已忽略 ({err})"));
            }
        }
    }

    AccountProxyConfig::default()
}

fn tier_to_str(tier: AccountTier) -> &'static str {
    match tier {
        AccountTier::Ultra20 => "ultra20",
        AccountTier::Ultra5 => "ultra5",
        AccountTier::Ultra => "ultra",
        AccountTier::Pro => "pro",
        AccountTier::Free => "free",
        AccountTier::Unknown => "unknown",
        AccountTier::Jio => "jio",
    }
}

pub fn export_accounts(
    accounts: &[AccountRecord],
    format: ExportFormat,
    include_secrets: bool,
) -> Result<String, String> {
    let now = Utc::now().to_rfc3339();
    let payload: Value = match format {
        ExportFormat::Cpa => {
            let items: Vec<Value> = accounts
                .iter()
                .map(|acc| {
                    let refresh = if include_secrets {
                        acc.oauth.refresh_token.clone()
                    } else {
                        redact_value(&acc.oauth.refresh_token)
                    };
                    let access = acc.oauth.access_token.as_ref().map(|t| {
                        if include_secrets {
                            t.clone()
                        } else {
                            redact_value(t)
                        }
                    });
                    let client_secret = acc.oauth.client_secret.as_ref().map(|s| {
                        if include_secrets {
                            s.clone()
                        } else {
                            redact_value(s)
                        }
                    });
                    let mut map = Map::new();
                    map.insert("type".into(), json!("antigravity"));
                    map.insert("email".into(), json!(acc.email));
                    if let Some(alias) = &acc.alias {
                        map.insert("alias".into(), json!(alias));
                    }
                    map.insert("refresh_token".into(), json!(refresh));
                    if let Some(at) = access {
                        map.insert("access_token".into(), json!(at));
                    }
                    if let Some(tt) = &acc.oauth.token_type {
                        map.insert("token_type".into(), json!(tt));
                    }
                    if let Some(pid) = &acc.oauth.project_id {
                        map.insert("project_id".into(), json!(pid));
                    }
                    if let Some(cid) = &acc.oauth.client_id {
                        map.insert("client_id".into(), json!(cid));
                    }
                    if let Some(cs) = client_secret {
                        map.insert("client_secret".into(), json!(cs));
                    }
                    if let Some(exp) = &acc.oauth.expiry {
                        map.insert("expired".into(), json!(exp));
                    }
                    map.insert("disabled".into(), json!(acc.disabled));
                    map.insert("tier".into(), json!(tier_to_str(acc.tier)));
                    Value::Object(map)
                })
                .collect();
            Value::Array(items)
        }
        ExportFormat::Cockpit => {
            let items: Vec<Value> = accounts
                .iter()
                .map(|acc| {
                    let refresh = if include_secrets {
                        acc.oauth.refresh_token.clone()
                    } else {
                        redact_value(&acc.oauth.refresh_token)
                    };
                    let access = acc.oauth.access_token.as_ref().map(|t| {
                        if include_secrets {
                            t.clone()
                        } else {
                            redact_value(t)
                        }
                    });
                    let client_secret = acc.oauth.client_secret.as_ref().map(|s| {
                        if include_secrets {
                            s.clone()
                        } else {
                            redact_value(s)
                        }
                    });

                    let mut item = json!({
                        "id": acc.source_account_id.clone().unwrap_or_else(|| acc.id.clone()),
                        "email": acc.email,
                        "name": acc.alias.clone().or_else(|| acc.label.clone()).unwrap_or_else(|| acc.email.clone()),
                        "disabled": acc.disabled,
                        "tier": tier_to_str(acc.tier),
                        "token": {
                            "access_token": access,
                            "refresh_token": refresh,
                            "token_type": acc.oauth.token_type.clone().unwrap_or_else(|| "Bearer".to_string()),
                            "expiry": acc.oauth.expiry,
                            "expires_in": acc.oauth.expires_in,
                            "project_id": acc.oauth.project_id,
                            "client_id": acc.oauth.client_id,
                            "client_secret": client_secret,
                            "id_token_email": acc.email
                        }
                    });
                    if let Some(notes) = &acc.notes {
                        if !notes.trim().is_empty() {
                            if let Some(obj) = item.as_object_mut() {
                                obj.insert("notes".into(), json!(notes));
                            }
                        }
                    }
                    item
                })
                .collect();

            json!({
                "format": "cockpit-accounts-v1",
                "exported_at": now,
                "redacted": !include_secrets,
                "accounts": items
            })
        }
        ExportFormat::Sub2api => {
            let items: Vec<Value> = accounts
                .iter()
                .map(|acc| {
                    let refresh = if include_secrets {
                        acc.oauth.refresh_token.clone()
                    } else {
                        redact_value(&acc.oauth.refresh_token)
                    };
                    let access = acc.oauth.access_token.as_ref().map(|t| {
                        if include_secrets {
                            t.clone()
                        } else {
                            redact_value(t)
                        }
                    });
                    let client_secret = acc.oauth.client_secret.as_ref().map(|s| {
                        if include_secrets {
                            s.clone()
                        } else {
                            redact_value(s)
                        }
                    });
                    let status = if acc.disabled {
                        "disabled"
                    } else if acc.health_status == AccountHealthStatus::TosViolation {
                        "tos_violation"
                    } else if acc.health_status == AccountHealthStatus::ValidationRequired {
                        "validation_required"
                    } else if acc.health_status == AccountHealthStatus::AuthExpired {
                        "expired"
                    } else {
                        "active"
                    };

                    json!({
                        "id": acc.source_account_id.clone().unwrap_or_else(|| acc.id.clone()),
                        "name": acc.alias.clone().unwrap_or_else(|| acc.email.clone()),
                        "email": acc.email,
                        "platform": "antigravity",
                        "type": "oauth",
                        "status": status,
                        "credentials": {
                            "refresh_token": refresh,
                            "access_token": access,
                            "token_type": acc.oauth.token_type.clone().unwrap_or_else(|| "Bearer".to_string()),
                            "expiry": acc.oauth.expiry,
                            "expires_in": acc.oauth.expires_in,
                            "project_id": acc.oauth.project_id,
                            "client_id": acc.oauth.client_id,
                            "client_secret": client_secret
                        },
                        "extra": {
                            "tier": tier_to_str(acc.tier),
                            "label": acc.label,
                            "notes": acc.notes
                        }
                    })
                })
                .collect();

            json!({
                "format": "sub2api-accounts-v1",
                "exported_at": now,
                "redacted": !include_secrets,
                "accounts": items
            })
        }
    };

    serde_json::to_string_pretty(&payload).map_err(|e| format!("序列化导出 JSON 失败: {e}"))
}

fn redact_value(raw: &str) -> String {
    let preview = mask_secret_preview(raw);
    if preview.is_empty() {
        "[REDACTED]".to_string()
    } else {
        format!("[REDACTED:{preview}]")
    }
}

fn get_str(obj: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(val) = obj.get(*key) {
            if let Some(s) = val.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

fn find_str_in_layers(layers: &[&Map<String, Value>], keys: &[&str]) -> Option<String> {
    for layer in layers {
        if let Some(s) = get_str(layer, keys) {
            return Some(s);
        }
    }
    None
}

fn find_u64_in_layers(layers: &[&Map<String, Value>], keys: &[&str]) -> Option<u64> {
    for layer in layers {
        for key in keys {
            if let Some(val) = layer.get(*key) {
                if let Some(n) = val.as_u64() {
                    return Some(n);
                }
            }
        }
    }
    None
}

fn find_expiry_in_layers(layers: &[&Map<String, Value>]) -> Option<String> {
    let keys = ["expiry", "expired", "expires_at", "expiresAt", "expiry_timestamp", "expiryTimestamp"];
    for layer in layers {
        for key in keys {
            let Some(val) = layer.get(key) else { continue };
            if let Some(s) = val.as_str() {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
                    return Some(dt.with_timezone(&Utc).to_rfc3339());
                }
                if let Ok(num) = trimmed.parse::<i64>() {
                    if let Some(dt) = epoch_to_utc(num) {
                        return Some(dt.to_rfc3339());
                    }
                }
                return Some(trimmed.to_string());
            }
            if let Some(num) = val.as_i64() {
                if let Some(dt) = epoch_to_utc(num) {
                    return Some(dt.to_rfc3339());
                }
            }
        }
    }
    None
}

fn epoch_to_utc(raw: i64) -> Option<DateTime<Utc>> {
    if raw <= 0 {
        return None;
    }
    if raw > 10_000_000_000 {
        Utc.timestamp_millis_opt(raw).single()
    } else {
        Utc.timestamp_opt(raw, 0).single()
    }
}

fn short_hash(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let out = hex::encode(hasher.finalize());
    out.chars().take(8).collect()
}

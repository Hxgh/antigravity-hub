use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::fs_safe::{ensure_dir_0700, write_json_atomic_0600};
use crate::models::{AccountRecord, AppSettings, OAuthMaterial};

pub fn manager_sandbox_dir(data_dir: &Path, account_id: &str) -> PathBuf {
    data_dir.join("sandboxes").join(account_id)
}

pub fn provision_sandbox(
    sandbox_root: &Path,
    account: &AccountRecord,
    settings: &AppSettings,
) -> Result<(), String> {
    ensure_dir_0700(sandbox_root)?;

    let acp_dir = sandbox_root.join("antigravity-acp");
    let acp_cache_dir = acp_dir.join("cache");
    let usage_cli_dir = sandbox_root
        .join("usage-home")
        .join(".gemini")
        .join("antigravity-cli");

    ensure_dir_0700(&acp_dir)?;
    ensure_dir_0700(&acp_cache_dir)?;
    ensure_dir_0700(&sandbox_root.join("usage-home"))?;
    ensure_dir_0700(&sandbox_root.join("usage-home").join(".gemini"))?;
    ensure_dir_0700(&usage_cli_dir)?;

    let token_payload = build_oauth_file_payload(account);
    write_json_atomic_0600(&acp_dir.join("antigravity-oauth-token"), &token_payload)?;
    write_json_atomic_0600(
        &usage_cli_dir.join("antigravity-oauth-token"),
        &token_payload,
    )?;

    let acp_settings = json!({
        "auth": {
            "type": "oauth-personal"
        }
    });
    write_json_atomic_0600(&acp_dir.join("settings.json"), &acp_settings)?;

    let acp_auth_state = json!({
        "methodId": "oauth-personal"
    });
    write_json_atomic_0600(&acp_cache_dir.join("acp-auth-state.json"), &acp_auth_state)?;

    let runtime_modes = json!({
        "authMethod": "oauth-personal",
        "modes": ["approval-required", "auto-accept-edits"]
    });
    write_json_atomic_0600(&sandbox_root.join("t3-runtime-modes.json"), &runtime_modes)?;

    // Build acp_token.json using account-level or global default OAuth client_id/client_secret if configured,
    // or preserving existing client_id/client_secret if present in sandbox already.
    let acp_token_path = acp_dir.join("acp_token.json");
    let (existing_cid, existing_csec) = read_existing_acp_client(&acp_token_path);

    let client_id = account
        .oauth
        .client_id
        .clone()
        .or_else(|| settings.default_oauth_client_id.clone())
        .or(existing_cid);
    let client_secret = account
        .oauth
        .client_secret
        .clone()
        .or_else(|| settings.default_oauth_client_secret.clone())
        .or(existing_csec);

    let mut acp_token_map = Map::new();
    if let Some(cid) = client_id {
        if !cid.trim().is_empty() {
            acp_token_map.insert("client_id".into(), Value::String(cid));
        }
    }
    if let Some(csec) = client_secret {
        if !csec.trim().is_empty() {
            acp_token_map.insert("client_secret".into(), Value::String(csec));
        }
    }
    acp_token_map.insert(
        "refresh_token".into(),
        Value::String(account.oauth.refresh_token.clone()),
    );
    write_json_atomic_0600(&acp_token_path, &Value::Object(acp_token_map))?;

    Ok(())
}

pub fn build_oauth_file_payload(account: &AccountRecord) -> Value {
    let mut token_map = Map::new();
    token_map.insert(
        "access_token".into(),
        Value::String(account.oauth.access_token.clone().unwrap_or_default()),
    );
    token_map.insert(
        "token_type".into(),
        Value::String(
            account
                .oauth
                .token_type
                .clone()
                .unwrap_or_else(|| "Bearer".to_string()),
        ),
    );
    token_map.insert(
        "refresh_token".into(),
        Value::String(account.oauth.refresh_token.clone()),
    );
    if let Some(expiry) = &account.oauth.expiry {
        token_map.insert("expiry".into(), Value::String(expiry.clone()));
    }
    if let Some(expires_in) = account.oauth.expires_in {
        token_map.insert("expires_in".into(), Value::Number(expires_in.into()));
    }

    let mut root = Map::new();
    root.insert("token".into(), Value::Object(token_map));
    root.insert(
        "auth_method".into(),
        Value::String(
            account
                .oauth
                .auth_method
                .clone()
                .unwrap_or_else(|| "consumer".to_string()),
        ),
    );
    if !account.email.trim().is_empty() && !account.email.ends_with("@unknown.local") {
        root.insert("id_token_email".into(), Value::String(account.email.clone()));
    }
    Value::Object(root)
}

fn read_existing_acp_client(path: &Path) -> (Option<String>, Option<String>) {
    let Ok(raw) = fs::read_to_string(path) else {
        return (None, None);
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) else {
        return (None, None);
    };
    let cid = map
        .get("client_id")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let csec = map
        .get("client_secret")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    (cid, csec)
}

fn merge_oauth_json(
    root: &Map<String, Value>,
    oauth: &mut OAuthMaterial,
    email_out: &mut Option<String>,
) -> bool {
    let mut changed = false;
    let tok_obj = match root.get("token") {
        Some(Value::Object(map)) => Some(map),
        _ => None,
    };

    let pick_str = |key: &str| -> Option<String> {
        tok_obj
            .and_then(|t| t.get(key))
            .or_else(|| root.get(key))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let pick_u64 = |key: &str| -> Option<u64> {
        tok_obj
            .and_then(|t| t.get(key))
            .or_else(|| root.get(key))
            .and_then(|v| v.as_u64())
    };

    if let Some(at) = pick_str("access_token") {
        if oauth.access_token.as_deref() != Some(at.as_str()) {
            oauth.access_token = Some(at);
            changed = true;
        }
    }
    if let Some(rt) = pick_str("refresh_token") {
        if oauth.refresh_token != rt {
            oauth.refresh_token = rt;
            changed = true;
        }
    }
    if let Some(tt) = pick_str("token_type") {
        if oauth.token_type.as_deref() != Some(tt.as_str()) {
            oauth.token_type = Some(tt);
            changed = true;
        }
    }
    if let Some(exp) = pick_str("expiry") {
        if oauth.expiry.as_deref() != Some(exp.as_str()) {
            oauth.expiry = Some(exp);
            changed = true;
        }
    }
    if let Some(ei) = pick_u64("expires_in") {
        if oauth.expires_in != Some(ei) {
            oauth.expires_in = Some(ei);
            changed = true;
        }
    }
    if oauth.client_id.is_none() {
        if let Some(cid) = pick_str("client_id") {
            oauth.client_id = Some(cid);
            changed = true;
        }
    }
    if oauth.client_secret.is_none() {
        if let Some(csec) = pick_str("client_secret") {
            oauth.client_secret = Some(csec);
            changed = true;
        }
    }

    if email_out.is_none() {
        if let Some(email) = root
            .get("id_token_email")
            .or_else(|| root.get("email"))
            .or_else(|| tok_obj.and_then(|t| t.get("id_token_email").or_else(|| t.get("email"))))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|e| e.contains('@') && !e.ends_with("@unknown.local"))
        {
            *email_out = Some(email.to_ascii_lowercase());
        }
    }

    changed
}

/// Extract OAuth credentials and optional verified email written inside a sandbox by `agy acp --login`.
pub fn extract_oauth_from_sandbox(sandbox_root: &Path) -> Option<(OAuthMaterial, Option<String>)> {
    let candidates = [
        sandbox_root.join("antigravity-acp").join("antigravity-oauth-token"),
        sandbox_root
            .join("usage-home")
            .join(".gemini")
            .join("antigravity-cli")
            .join("antigravity-oauth-token"),
        sandbox_root
            .join(".gemini")
            .join("antigravity-cli")
            .join("antigravity-oauth-token"),
        sandbox_root
            .join("usage-home")
            .join(".gemini")
            .join("antigravity-oauth-token"),
        sandbox_root.join(".gemini").join("antigravity-oauth-token"),
        sandbox_root.join("antigravity-acp").join("acp_token.json"),
    ];

    let mut oauth = OAuthMaterial::default();
    let mut email: Option<String> = None;
    let mut any_file = false;

    for path in candidates {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        any_file = true;
        let _ = merge_oauth_json(&root, &mut oauth, &mut email);
    }

    if !any_file
        || (oauth.refresh_token.trim().is_empty()
            && oauth.access_token.as_deref().unwrap_or("").trim().is_empty())
    {
        return None;
    }

    if oauth.token_type.is_none() {
        oauth.token_type = Some("Bearer".to_string());
    }
    Some((oauth, email))
}

pub fn sync_refreshed_oauth_from_sandbox(sandbox_root: &Path, account: &mut AccountRecord) -> bool {
    let path = sandbox_root
        .join("usage-home")
        .join(".gemini")
        .join("antigravity-cli")
        .join("antigravity-oauth-token");
    let Ok(raw) = fs::read_to_string(&path) else {
        return false;
    };
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };

    let mut email_hint: Option<String> = None;
    let mut changed = merge_oauth_json(&root, &mut account.oauth, &mut email_hint);
    if let Some(email) = email_hint {
        if account.email.trim().is_empty() || account.email.ends_with("@unknown.local") {
            account.email = email;
            changed = true;
        }
    }
    changed
}

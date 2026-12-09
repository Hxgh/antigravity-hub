use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use crate::fs_safe::{ensure_dir_0700, write_json_atomic_0600};
use crate::models::{emails_match, AccountRecord, AppSettings, OAuthMaterial};

pub fn parse_oauth_expiry(raw: Option<&str>) -> Option<DateTime<Utc>> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn is_candidate_oauth_fresher(current: &OAuthMaterial, candidate: &OAuthMaterial) -> bool {
    let cand_at = candidate
        .access_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let cur_at = current
        .access_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let cand_exp = parse_oauth_expiry(candidate.expiry.as_deref());
    let cur_exp = parse_oauth_expiry(current.expiry.as_deref());

    if let Some(cand_at_val) = cand_at {
        if cur_at.is_none() {
            return true;
        }
        if let Some(ce) = cand_exp {
            if cur_exp.is_none_or(|cur_e| ce > cur_e) {
                return true;
            }
            if Some(ce) == cur_exp {
                return false;
            }
        }
        // Only treat a token without expiry as fresher when current also lacks expiry and AT changed.
        if cand_exp.is_none() && cur_exp.is_none() && cur_at != Some(cand_at_val) {
            return true;
        }
    }

    let cand_rt = candidate.refresh_token.trim();
    if !cand_rt.is_empty()
        && cand_rt != current.refresh_token.trim()
        && cand_exp.is_some()
        && cur_exp.is_none_or(|cur_e| cand_exp.unwrap() > cur_e)
    {
        return true;
    }

    false
}

pub fn read_oauth_snapshot_from_file(path: &Path) -> Option<(OAuthMaterial, Option<String>)> {
    let raw = fs::read_to_string(path).ok()?;
    let Value::Object(root) = serde_json::from_str::<Value>(&raw).ok()? else {
        return None;
    };
    let mut oauth = OAuthMaterial::default();
    let mut email = None;
    let _ = merge_oauth_json(&root, &mut oauth, &mut email);
    if oauth.refresh_token.trim().is_empty()
        && oauth.access_token.as_deref().unwrap_or("").trim().is_empty()
    {
        return None;
    }
    Some((oauth, email))
}

pub fn merge_fresher_oauth_into_account(
    account: &mut AccountRecord,
    candidate: &OAuthMaterial,
    email_hint: Option<&str>,
) -> bool {
    let clean_hint = email_hint
        .map(str::trim)
        .filter(|e| e.contains('@') && !e.ends_with("@unknown.local") && !e.ends_with("@antigravity.local"));
    let account_known_email = !account.email.trim().is_empty()
        && !account.email.ends_with("@unknown.local")
        && !account.email.ends_with("@antigravity.local");

    if let Some(hint) = clean_hint {
        if account_known_email && !emails_match(&account.email, hint) {
            return false;
        }
    }

    let mut changed = false;
    if let Some(hint) = clean_hint {
        if !account_known_email {
            account.email = hint.to_ascii_lowercase();
            changed = true;
        }
    }

    if account.oauth.client_id.is_none() {
        if let Some(cid) = candidate
            .client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            account.oauth.client_id = Some(cid.to_string());
            changed = true;
        }
    }
    if account.oauth.client_secret.is_none() {
        if let Some(csec) = candidate
            .client_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            account.oauth.client_secret = Some(csec.to_string());
            changed = true;
        }
    }

    if is_candidate_oauth_fresher(&account.oauth, candidate) {
        if let Some(at) = candidate
            .access_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            account.oauth.access_token = Some(at.to_string());
        }
        if !candidate.refresh_token.trim().is_empty() {
            account.oauth.refresh_token = candidate.refresh_token.trim().to_string();
        }
        if let Some(tt) = candidate
            .token_type
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            account.oauth.token_type = Some(tt.to_string());
        }
        if candidate.expiry.is_some() {
            account.oauth.expiry = candidate.expiry.clone();
        }
        if candidate.expires_in.is_some() {
            account.oauth.expires_in = candidate.expires_in;
        }
        account.oauth.refreshed_at = Some(Utc::now().to_rfc3339());
        changed = true;
    }

    changed
}

pub fn sync_oauth_files_in_existing_sandbox(
    sandbox_root: &Path,
    account: &AccountRecord,
    settings: &AppSettings,
) -> Result<bool, String> {
    let acp_dir = sandbox_root.join("antigravity-acp");
    let usage_cli_dir = sandbox_root
        .join("usage-home")
        .join(".gemini")
        .join("antigravity-cli");
    if !acp_dir.is_dir() && !usage_cli_dir.is_dir() {
        return Ok(false);
    }

    let token_paths = [
        acp_dir.join("antigravity-oauth-token"),
        usage_cli_dir.join("antigravity-oauth-token"),
    ];
    let mut needs_write = false;
    let mut rt_changed = false;
    let account_known_email = !account.email.trim().is_empty()
        && !account.email.ends_with("@unknown.local")
        && !account.email.ends_with("@antigravity.local");

    for path in &token_paths {
        let Some((existing_oauth, existing_email)) = read_oauth_snapshot_from_file(path) else {
            needs_write = true;
            continue;
        };
        if let Some(ref em) = existing_email {
            if account_known_email && !emails_match(em, &account.email) {
                return Ok(false);
            }
        }
        if existing_oauth.refresh_token.trim() != account.oauth.refresh_token.trim() {
            rt_changed = true;
        }
        if is_candidate_oauth_fresher(&account.oauth, &existing_oauth) {
            return Ok(false);
        }
        let hub_exp = parse_oauth_expiry(account.oauth.expiry.as_deref());
        let sandbox_exp = parse_oauth_expiry(existing_oauth.expiry.as_deref());
        if is_candidate_oauth_fresher(&existing_oauth, &account.oauth)
            || (existing_oauth.refresh_token.trim() != account.oauth.refresh_token.trim()
                && hub_exp >= sandbox_exp)
        {
            needs_write = true;
        }
    }

    if !needs_write {
        return Ok(false);
    }

    if acp_dir.is_dir() {
        let acp_oauth_path = acp_dir.join("antigravity-oauth-token");
        let acp_payload = build_oauth_file_payload_for_path(&acp_oauth_path, account);
        write_json_atomic_0600(&acp_oauth_path, &acp_payload)?;
        if rt_changed {
            let acp_token_path = acp_dir.join("acp_token.json");
            if acp_token_path.is_file() {
                let (existing_cid, existing_csec) = read_existing_acp_client(&acp_token_path);
                let mut acp_token_map = Map::new();
                if let Some(cid) = account
                    .oauth
                    .client_id
                    .clone()
                    .or_else(|| settings.default_oauth_client_id.clone())
                    .or(existing_cid)
                    .filter(|s| !s.trim().is_empty())
                {
                    acp_token_map.insert("client_id".into(), Value::String(cid));
                }
                if let Some(csec) = account
                    .oauth
                    .client_secret
                    .clone()
                    .or_else(|| settings.default_oauth_client_secret.clone())
                    .or(existing_csec)
                    .filter(|s| !s.trim().is_empty())
                {
                    acp_token_map.insert("client_secret".into(), Value::String(csec));
                }
                acp_token_map.insert(
                    "refresh_token".into(),
                    Value::String(account.oauth.refresh_token.clone()),
                );
                write_json_atomic_0600(&acp_token_path, &Value::Object(acp_token_map))?;
            }
        }
    }
    if usage_cli_dir.is_dir() {
        let usage_oauth_path = usage_cli_dir.join("antigravity-oauth-token");
        let usage_payload = build_oauth_file_payload_for_path(&usage_oauth_path, account);
        write_json_atomic_0600(&usage_oauth_path, &usage_payload)?;
    }

    Ok(true)
}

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

    let acp_oauth_path = acp_dir.join("antigravity-oauth-token");
    let usage_oauth_path = usage_cli_dir.join("antigravity-oauth-token");
    if !should_preserve_fresher_sandbox_token(&acp_oauth_path, account) {
        let acp_payload = build_oauth_file_payload_for_path(&acp_oauth_path, account);
        write_json_atomic_0600(&acp_oauth_path, &acp_payload)?;
    }
    if !should_preserve_fresher_sandbox_token(&usage_oauth_path, account) {
        let usage_payload = build_oauth_file_payload_for_path(&usage_oauth_path, account);
        write_json_atomic_0600(&usage_oauth_path, &usage_payload)?;
    }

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

fn should_preserve_fresher_sandbox_token(path: &Path, account: &AccountRecord) -> bool {
    let Some((existing_oauth, existing_email)) = read_oauth_snapshot_from_file(path) else {
        return false;
    };
    let account_known_email = !account.email.trim().is_empty()
        && !account.email.ends_with("@unknown.local")
        && !account.email.ends_with("@antigravity.local");
    if let Some(ref em) = existing_email {
        if account_known_email && !emails_match(em, &account.email) {
            return false;
        }
    }
    existing_oauth.refresh_token.trim() == account.oauth.refresh_token.trim()
        && is_candidate_oauth_fresher(&account.oauth, &existing_oauth)
}

/// Builds the `antigravity-oauth-token` JSON payload while preserving any extra metadata fields
/// written by official `agy` (such as `scopes` or `refresh_token_expires_in`) when the file
/// belongs to the same account and Refresh Token.
pub fn build_oauth_file_payload_for_path(existing_path: &Path, account: &AccountRecord) -> Value {
    let fresh = build_oauth_file_payload(account);
    let Ok(raw) = fs::read_to_string(existing_path) else {
        return fresh;
    };
    let Ok(Value::Object(mut existing_root)) = serde_json::from_str::<Value>(&raw) else {
        return fresh;
    };
    let Some((existing_oauth, existing_email)) = read_oauth_snapshot_from_file(existing_path) else {
        return fresh;
    };
    let account_known_email = !account.email.trim().is_empty()
        && !account.email.ends_with("@unknown.local")
        && !account.email.ends_with("@antigravity.local");
    if let Some(ref em) = existing_email {
        if account_known_email && !emails_match(em, &account.email) {
            return fresh;
        }
    }
    if existing_oauth.refresh_token.trim() != account.oauth.refresh_token.trim() {
        return fresh;
    }

    let Value::Object(fresh_root) = fresh else {
        return Value::Null;
    };
    let mut token_map = match existing_root.get("token") {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    };
    if let Some(Value::Object(fresh_token)) = fresh_root.get("token") {
        for (k, v) in fresh_token {
            token_map.insert(k.clone(), v.clone());
        }
        if account.oauth.expiry.is_none() {
            token_map.remove("expiry");
        }
        if account.oauth.expires_in.is_none() {
            token_map.remove("expires_in");
        }
    }
    existing_root.insert("token".into(), Value::Object(token_map));
    if let Some(auth_method) = fresh_root.get("auth_method") {
        existing_root.insert("auth_method".into(), auth_method.clone());
    }
    if let Some(id_email) = fresh_root.get("id_token_email") {
        existing_root.insert("id_token_email".into(), id_email.clone());
    }
    Value::Object(existing_root)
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
    let paths = [
        sandbox_root
            .join("usage-home")
            .join(".gemini")
            .join("antigravity-cli")
            .join("antigravity-oauth-token"),
        sandbox_root
            .join("antigravity-acp")
            .join("antigravity-oauth-token"),
    ];
    let mut changed = false;
    for path in paths {
        let Some((candidate, email_hint)) = read_oauth_snapshot_from_file(&path) else {
            continue;
        };
        if merge_fresher_oauth_into_account(account, &candidate, email_hint.as_deref()) {
            changed = true;
        }
    }
    changed
}

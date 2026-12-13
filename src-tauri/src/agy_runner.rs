use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex as TokioMutex, Notify};
use url::Url;

use crate::fs_safe::ensure_dir_0700;

use crate::models::{
    base_model_slug, distinct_model_count, AccountHealthStatus, AccountModelInfo, AccountRecord,
    AccountTier, AppSettings, ProbeResult, QuotaBucket, QuotaGroup, QuotaSnapshot,
    DEFAULT_PROBE_MODEL, DEFAULT_PROBE_PROMPT,
};
use crate::proxy::{build_proxy_env_map, resolve_account_proxy, ResolvedProxy};
use crate::sandbox::{manager_sandbox_dir, provision_sandbox, sync_refreshed_oauth_from_sandbox};

const STRIP_ENV_PREFIXES: &[&str] = &[
    "ANTIGRAVITY_",
    "AGY_",
    "GEMINI_",
    "T3CODE_",
    "T3_",
    "COCKPIT_",
];

const STRIP_PROXY_KEYS: &[&str] = &["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"];

pub fn build_isolated_cli_env(
    sandbox_dir: &Path,
    resolved_proxy: &ResolvedProxy,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();

    for (key, val) in std::env::vars_os() {
        let (Ok(key), Ok(val)) = (key.into_string(), val.into_string()) else {
            continue;
        };
        let upper = key.to_ascii_uppercase();
        if STRIP_ENV_PREFIXES.iter().any(|p| upper.starts_with(p)) {
            continue;
        }
        if STRIP_PROXY_KEYS.contains(&upper.as_str()) {
            continue;
        }
        if matches!(
            upper.as_str(),
            "HOME" | "GOOGLE_APPLICATION_CREDENTIALS" | "GOOGLE_API_KEY"
        ) {
            continue;
        }
        env.insert(key, val);
    }

    let usage_home = sandbox_dir.join("usage-home");
    let acp_dir = sandbox_dir.join("antigravity-acp");

    env.insert("HOME".into(), usage_home.to_string_lossy().to_string());
    #[cfg(target_os = "windows")]
    {
        // Node-based CLI builds resolve the home directory from USERPROFILE on Windows.
        env.insert(
            "USERPROFILE".into(),
            usage_home.to_string_lossy().to_string(),
        );
        env.insert(
            "APPDATA".into(),
            sandbox_dir.join("appdata").to_string_lossy().to_string(),
        );
        env.insert(
            "LOCALAPPDATA".into(),
            sandbox_dir.join("localappdata").to_string_lossy().to_string(),
        );
    }
    env.insert(
        "GEMINI_HOME".into(),
        sandbox_dir.to_string_lossy().to_string(),
    );
    env.insert(
        "ANTIGRAVITY_APP_DATA_DIR".into(),
        acp_dir.to_string_lossy().to_string(),
    );
    env.insert("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into());
    env.insert("AGY_ACP_FORCE_FILE_TOKEN_STORAGE".into(), "1".into());
    env.insert("AGY_CLI_DISABLE_AUTO_UPDATE".into(), "true".into());

    for (k, v) in build_proxy_env_map(resolved_proxy) {
        env.insert(k, v);
    }

    env
}

pub async fn detect_agy_version(binary_path: &str) -> Option<String> {
    let mut cmd = Command::new(binary_path);
    cmd.arg("--version")
        .kill_on_drop(true)
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let output = tokio::time::timeout(Duration::from_secs(5), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text.lines().next().unwrap_or(&text).trim().to_string())
    }
}

pub fn parse_usage_json_output(raw_stdout: &str) -> Result<QuotaSnapshot, String> {
    let trimmed = raw_stdout.trim();
    if trimmed.is_empty() {
        return Err("agy usage --json 返回空输出".to_string());
    }

    let root: Value =
        serde_json::from_str(trimmed).map_err(|e| format!("解析 agy usage JSON 失败: {e}"))?;

    if let Some(status) = root.get("status").and_then(|v| v.as_str()) {
        if !status.eq_ignore_ascii_case("SUCCESS") {
            let msg = extract_json_error_from_value(&root).unwrap_or_else(|| status.to_string());
            return Err(format!("agy usage 返回非成功状态 ({status}): {msg}"));
        }
    }

    let usage_data = root
        .get("command")
        .and_then(|c| c.get("data"));
    let groups_val = usage_data
        .and_then(|data| data.get("groups"))
        .and_then(|g| g.as_array())
        .ok_or_else(|| "agy usage JSON 缺少 command.data.groups 字段".to_string())?;

    let mut groups = Vec::new();
    for grp in groups_val {
        let Some(grp_obj) = grp.as_object() else {
            continue;
        };
        let name = grp_obj
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown Group")
            .to_string();
        let description = grp_obj
            .get("description")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let mut buckets = Vec::new();
        if let Some(bucket_arr) = grp_obj.get("buckets").and_then(|v| v.as_array()) {
            for b in bucket_arr {
                let Some(b_obj) = b.as_object() else {
                    continue;
                };
                let id = b_obj
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let b_name = b_obj
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&id)
                    .to_string();
                let window = b_obj
                    .get("window")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let remaining_fraction = b_obj
                    .get("remaining_fraction")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
                let remaining_percent = (remaining_fraction * 1000.0).round() / 10.0;
                let used_percent = ((1.0 - remaining_fraction) * 1000.0).round() / 10.0;
                let reset_time = b_obj
                    .get("reset_time")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .filter(|s| {
                        // Official agy emits Protobuf zero timestamp (1970-01-01T00:00:00Z)
                        // when a full 100% bucket has not started a rolling reset window yet.
                        match chrono::DateTime::parse_from_rfc3339(s) {
                            Ok(dt) => dt.timestamp() > 86_400,
                            Err(_) => true,
                        }
                    })
                    .map(|s| s.to_string());
                let b_desc = b_obj
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());

                buckets.push(QuotaBucket {
                    id,
                    name: b_name,
                    window,
                    remaining_fraction,
                    remaining_percent,
                    used_percent,
                    reset_time,
                    description: b_desc,
                });
            }
        }

        groups.push(QuotaGroup {
            name,
            description,
            buckets,
        });
    }

    let raw_summary = root
        .get("response")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let tier_hint = usage_data
        .and_then(find_tier_hint)
        .or_else(|| {
            root.get("response")
                .and_then(Value::as_str)
                .and_then(AccountTier::from_plan_label)
        });

    Ok(QuotaSnapshot {
        checked_at: Utc::now().to_rfc3339(),
        groups,
        raw_summary,
        inferred_tier: tier_hint,
        last_error: None,
        last_error_status: None,
    })
}

/// Locate an explicit subscription field in the usage payload. The CLI has
/// moved these fields between `command.data`, nested account metadata, and
/// response envelopes across versions, so only values attached to a plan-like
/// key are considered. Quota group names and model names are ignored.
fn find_tier_hint(value: &Value) -> Option<AccountTier> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let is_plan_key = matches!(
                    key.as_str(),
                    "tier" | "plan" | "subscription_tier" | "subscriptionTier" | "subscription" | "planName" | "plan_name"
                );
                if is_plan_key {
                    if let Some(label) = child.as_str().and_then(AccountTier::from_plan_label) {
                        return Some(label);
                    }
                }
                if let Some(label) = find_tier_hint(child) {
                    return Some(label);
                }
            }
            None
        }
        Value::Array(items) => items.iter().find_map(find_tier_hint),
        _ => None,
    }
}

pub fn parse_agy_models_output(raw: &str) -> Vec<AccountModelInfo> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("Fetching")
            || trimmed.starts_with("Available")
            || trimmed.starts_with("---")
        {
            continue;
        }
        let (raw_id, raw_name) = if let Some((left, right)) = trimmed.split_once('\t') {
            (left.trim(), right.trim())
        } else if let Some(idx) = trimmed.find(char::is_whitespace) {
            (trimmed[..idx].trim(), trimmed[idx..].trim())
        } else {
            continue;
        };

        if raw_id.is_empty()
            || raw_id.contains(' ')
            || (!raw_id.contains('-') && !raw_id.contains('_') && !raw_id.contains('.'))
        {
            continue;
        }
        let name = if raw_name.is_empty() {
            raw_id.to_string()
        } else {
            raw_name.to_string()
        };
        if !out.iter().any(|m: &AccountModelInfo| m.id == raw_id) {
            out.push(AccountModelInfo {
                id: raw_id.to_string(),
                name,
            });
        }
    }
    out
}

pub fn classify_cli_error(stdout: &str, stderr: &str) -> (AccountHealthStatus, String, String) {
    let clean_stdout = strip_ansi_sequences(stdout);
    let clean_stderr = strip_ansi_sequences(stderr);
    let combined = match (clean_stdout.trim().is_empty(), clean_stderr.trim().is_empty()) {
        (true, true) => String::new(),
        (false, true) => clean_stdout.clone(),
        (true, false) => clean_stderr.clone(),
        (false, false) => format!("{clean_stdout}\n{clean_stderr}"),
    };
    let upper = combined.to_ascii_uppercase();

    if upper.contains("TOS_VIOLATION")
        || (upper.contains("403")
            && (upper.contains("TOS")
                || upper.contains("TERMS")
                || upper.contains("VIOLATION")
                || upper.contains("SUSPENDED")
                || upper.contains("DISABLED")))
    {
        return (
            AccountHealthStatus::TosViolation,
            "403_TOS_VIOLATION".to_string(),
            extract_error_detail(
                &clean_stdout,
                &clean_stderr,
                "命中 403 TOS_VIOLATION，账号受限",
            ),
        );
    }

    if upper.contains("VALIDATION_REQUIRED")
        || upper.contains("VERIFY YOUR ACCOUNT")
        || upper.contains("ACCOUNTS.GOOGLE.COM/V3/SIGNIN")
        || upper.contains("ACCOUNTS.GOOGLE.COM/SIGNIN")
    {
        return (
            AccountHealthStatus::ValidationRequired,
            "VALIDATION_REQUIRED".to_string(),
            extract_error_detail(
                &clean_stdout,
                &clean_stderr,
                "账号需要人工验证 (VALIDATION_REQUIRED)",
            ),
        );
    }

    if upper.contains("UNAUTHENTICATED")
        || upper.contains("INVALID_GRANT")
        || upper.contains("SIGN IN ONCE")
        || upper.contains("PLEASE SIGN IN TO VIEW ACCOUNT USAGE")
        || upper.contains("LAUNCH THE CLI WITHOUT ARGUMENTS TO SIGN IN")
        || upper.contains("TOKEN HAS BEEN EXPIRED OR REVOKED")
        || upper.contains("OAUTH SESSION EXPIRED OR REVOKED")
        || upper.contains("AUTHENTICATION REQUIRED")
        || upper.contains("PLEASE VISIT THE URL TO LOG IN")
        || upper.contains("WAITING FOR AUTHENTICATION")
        || upper.contains("AUTHENTICATION FAILED")
        || upper.contains("NOT LOGGED INTO ANTIGRAVITY")
        || upper.contains("AUTH_REQUIRED")
        || contains_http_status_code(&upper, "401")
    {
        return (
            AccountHealthStatus::AuthExpired,
            "AUTH_EXPIRED".to_string(),
            extract_error_detail(
                &clean_stdout,
                &clean_stderr,
                "OAuth 凭据已失效或被吊销",
            ),
        );
    }

    if upper.contains("429")
        || upper.contains("RESOURCE_EXHAUSTED")
        || upper.contains("RATE LIMIT")
    {
        return (
            AccountHealthStatus::RateLimited,
            "RATE_LIMITED".to_string(),
            extract_error_detail(
                &clean_stdout,
                &clean_stderr,
                "触发限流或配额耗尽 (429)",
            ),
        );
    }

    if upper.contains("PROXYCONNECT")
        || upper.contains("CONNECTION REFUSED")
        || upper.contains("SOCKS")
        || upper.contains("TIMED OUT")
        || upper.contains("CONTEXT DEADLINE EXCEEDED")
        || upper.contains("NO SUCH HOST")
        || upper.contains("TLS HANDSHAKE")
    {
        return (
            AccountHealthStatus::ProxyError,
            "PROXY_NETWORK_ERROR".to_string(),
            extract_error_detail(&clean_stdout, &clean_stderr, "代理或网络连接异常"),
        );
    }

    (
        AccountHealthStatus::Error,
        "CLI_ERROR".to_string(),
        extract_error_detail(&clean_stdout, &clean_stderr, "agy 命令执行失败"),
    )
}

pub fn classify_cli_error_with_log(
    stdout: &str,
    stderr: &str,
    cli_log_tail: &str,
) -> (AccountHealthStatus, String, String) {
    let (status, code, msg) = classify_cli_error(stdout, stderr);
    let clean_log = strip_ansi_sequences(cli_log_tail);
    let trimmed_log = clean_log.trim();
    if trimmed_log.is_empty()
        || matches!(
            status,
            AccountHealthStatus::ValidationRequired | AccountHealthStatus::TosViolation
        )
    {
        return (status, code, msg);
    }

    let log_upper = clean_log.to_ascii_uppercase();
    let log_has_revoked_token = log_upper.contains("INVALID_GRANT")
        || log_upper.contains("TOKEN HAS BEEN EXPIRED OR REVOKED")
        || log_upper.contains("OAUTH SESSION EXPIRED OR REVOKED")
        || log_upper.contains("SIGN-OUT-MISSING-AICODE-SCOPE")
        || log_upper.contains("REFRESH TOKEN EXPIRED");

    let log_has_network_refresh_failure = log_upper
        .contains("TOKEN REFRESH FAILED DUE TO NETWORK ERROR")
        || log_upper.contains("TOKEN VALIDATION FAILED DUE TO NETWORK ERROR")
        || log_upper.contains("PROXYCONNECT")
        || log_upper.contains("CONNECTION REFUSED")
        || log_upper.contains("SOCKS")
        || log_upper.contains("TIMED OUT")
        || log_upper.contains("CONTEXT DEADLINE EXCEEDED")
        || log_upper.contains("NO SUCH HOST")
        || log_upper.contains("TLS HANDSHAKE")
        || (log_upper.contains("OAUTH")
            && (log_upper.contains("EOF")
                || log_upper.contains("DIAL TCP")
                || log_upper.contains("NETWORK ERROR")));

    // Official agy prints a generic "Please sign in..." or interactive login prompt even when
    // the 1-hour Access Token refresh merely failed due to proxy/network outage.
    // Reclassify to ProxyError whenever cli.log confirms network failure without RT revocation.
    if !log_has_revoked_token
        && log_has_network_refresh_failure
        && matches!(
            status,
            AccountHealthStatus::AuthExpired | AccountHealthStatus::Error
        )
    {
        let combined = match extract_cli_log_diagnostic(
            &clean_log,
            &[
                "token refresh failed",
                "proxyconnect",
                "connection refused",
                "timed out",
                "tls",
                "socks",
                "no such host",
                "dial tcp",
                "token validation failed",
            ],
        ) {
            Some(detail) => format!(
                "代理或网络连接异常（刷新 Access Token 时网络失败，原 Refresh Token 未被吊销）: {detail}"
            ),
            None => msg,
        };
        return (
            AccountHealthStatus::ProxyError,
            "PROXY_NETWORK_ERROR".to_string(),
            combined,
        );
    }

    if status == AccountHealthStatus::AuthExpired && log_has_revoked_token {
        if let Some(detail) = extract_cli_log_diagnostic(
            &clean_log,
            &[
                "invalid_grant",
                "expired or revoked",
                "sign-out-missing-aicode-scope",
                "oauth session",
                "refresh",
            ],
        ) {
            if !msg.contains(&detail) {
                return (status, code, format!("{msg}\n{detail}"));
            }
        }
    }

    (status, code, msg)
}

fn is_transient_verify_without_url(
    health: AccountHealthStatus,
    msg: &str,
    cli_log_tail: &str,
) -> bool {
    if health != AccountHealthStatus::ValidationRequired {
        return false;
    }
    let upper = msg.to_ascii_uppercase();
    !msg.contains("https://accounts.google.com/")
        && !cli_log_tail.contains("https://accounts.google.com/")
        && !upper.contains("ELIGIBILITY CHECK FAILED")
}

fn contains_http_status_code(upper: &str, code: &str) -> bool {
    let bytes = upper.as_bytes();
    let code_bytes = code.as_bytes();
    if code_bytes.is_empty() || bytes.len() < code_bytes.len() {
        return false;
    }
    for (idx, window) in bytes.windows(code_bytes.len()).enumerate() {
        if window != code_bytes {
            continue;
        }
        let prev = (idx > 0).then(|| bytes[idx - 1] as char);
        let next = (idx + code_bytes.len() < bytes.len())
            .then(|| bytes[idx + code_bytes.len()] as char);
        let prev_ok = prev.is_none_or(|c| {
            !c.is_ascii_alphanumeric() && !matches!(c, '.' | '-' | '_')
        });
        let next_ok = next.is_none_or(|c| {
            !c.is_ascii_alphanumeric() && !matches!(c, '.' | '-' | '_')
        });
        if !prev_ok || !next_ok {
            continue;
        }
        let prefix_start = idx.saturating_sub(24);
        let suffix_end = (idx + code_bytes.len() + 24).min(bytes.len());
        let context = &upper[prefix_start..suffix_end];
        if context.contains("HTTP")
            || context.contains("STATUS")
            || context.contains("ERROR")
            || context.contains("CODE")
            || context.contains("UNAUTHORIZED")
            || context.contains("UNAUTH")
            || context.contains(&format!("({code})"))
            || context.contains(&format!("[{code}]"))
        {
            return true;
        }
    }
    false
}

fn extract_cli_log_diagnostic(clean_log: &str, keywords: &[&str]) -> Option<String> {
    keywords.iter().find_map(|kw| {
        clean_log
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty() && line.to_ascii_lowercase().contains(kw))
            .map(|line| truncate_str(line, 400))
    })
}

fn cli_log_path(sandbox_dir: &Path) -> PathBuf {
    sandbox_dir
        .join("usage-home")
        .join(".gemini")
        .join("antigravity-cli")
        .join("cli.log")
}

fn file_byte_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn read_appended_cli_log(path: &Path, offset: u64) -> String {
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return String::new();
    };
    if len == 0 {
        return String::new();
    }
    let start = if offset <= len {
        offset.max(len.saturating_sub(65_536))
    } else {
        len.saturating_sub(65_536)
    };
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    String::from_utf8_lossy(&buf).to_string()
}

fn strip_ansi_sequences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                    continue;
                }
                Some(']') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                    continue;
                }
                _ => continue,
            }
        }
        out.push(ch);
    }
    out
}

fn extract_error_string_field(val: &Value) -> Option<&str> {
    val.as_str().or_else(|| {
        val.get("message")
            .or_else(|| val.get("detail"))
            .or_else(|| val.get("error"))
            .or_else(|| val.get("error_description"))
            .or_else(|| val.get("details"))
            .and_then(Value::as_str)
    })
}

fn extract_json_error_from_value(val: &Value) -> Option<String> {
    let candidates = [
        val.get("error").and_then(extract_error_string_field),
        val.get("error_description").and_then(Value::as_str),
        val.get("message").and_then(Value::as_str),
        val.get("response").and_then(Value::as_str),
        val.get("command").and_then(|c| {
            c.get("error")
                .and_then(extract_error_string_field)
                .or_else(|| c.get("message").and_then(Value::as_str))
        }),
    ];
    candidates
        .into_iter()
        .flatten()
        .map(strip_ansi_sequences)
        .map(|s| s.trim().to_string())
        .find(|s| !s.is_empty())
}

fn extract_json_error_from_streams(stdout: &str, stderr: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in [stdout.trim(), stderr.trim()] {
        if raw.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(raw) {
            if let Some(msg) = extract_json_error_from_value(&val) {
                out.push(msg);
                continue;
            }
        }
        for line in raw.lines().rev() {
            let line = line.trim();
            if line.starts_with('{') && line.ends_with('}') {
                if let Ok(val) = serde_json::from_str::<Value>(line) {
                    if let Some(msg) = extract_json_error_from_value(&val) {
                        out.push(msg);
                        break;
                    }
                }
            }
        }
    }
    out
}

fn is_substantive_plain_error_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("http://")
        || lower.contains("https://")
        || lower.contains("error")
        || lower.contains("failed")
        || lower.contains("eligible")
        || lower.contains("verify")
        || lower.contains("validation")
        || lower.contains("tos_violation")
        || lower.contains("unauthenticated")
        || lower.contains("invalid_grant")
        || lower.contains("401")
        || lower.contains("403")
        || lower.contains("429")
}

fn extract_error_detail(stdout: &str, stderr: &str, fallback: &str) -> String {
    let json_msgs = extract_json_error_from_streams(stdout, stderr);
    let mut plain_lines = Vec::new();
    for stream in [stderr.trim(), stdout.trim()] {
        for line in stream.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with('{')
                && trimmed.ends_with('}')
                && serde_json::from_str::<Value>(trimmed)
                    .ok()
                    .is_some_and(|v| v.is_object())
            {
                continue;
            }
            plain_lines.push(trimmed.to_string());
        }
    }

    if !json_msgs.is_empty() {
        let mut combined = json_msgs.clone();
        for line in plain_lines {
            if !is_substantive_plain_error_line(&line) {
                continue;
            }
            let lower_line = line.to_ascii_lowercase();
            let already_included = combined
                .iter()
                .any(|existing| existing.to_ascii_lowercase().contains(&lower_line));
            if !already_included {
                combined.push(line);
            }
        }
        return truncate_str(&combined.join("\n"), 8192);
    }

    if !plain_lines.is_empty() {
        return truncate_str(&plain_lines.join("\n"), 8192);
    }
    fallback.to_string()
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        s.to_string()
    } else {
        let head: String = chars.into_iter().take(max_chars).collect();
        format!("{head}...")
    }
}

fn extract_probe_json_value(trimmed: &str) -> Option<Value> {
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return Some(val);
    }
    let cleaned = strip_ansi_sequences(trimmed);
    for line in cleaned.lines().rev() {
        let candidate = line.trim();
        if candidate.starts_with('{') && candidate.ends_with('}') {
            if let Ok(val) = serde_json::from_str::<Value>(candidate) {
                return Some(val);
            }
        }
    }
    None
}

fn contains_interactive_auth_prompt(text: &str) -> bool {
    let lower = strip_ansi_sequences(text).to_ascii_lowercase();
    lower.contains("authentication required")
        || lower.contains("please visit the url to log in")
        || lower.contains("waiting for authentication")
        || lower.contains("paste the authorization code here")
}

fn probe_candidate_rank(id: &str) -> (u8, usize, String) {
    let lower = id.trim().to_ascii_lowercase();
    let tier = if lower == "gemini-4-hydrogen-low" {
        0
    } else if lower == "gemini-4-hydrogen" {
        1
    } else if lower == "gemini-4-hydrogen-medium" {
        2
    } else if lower == "gemini-4-carbon-low" || lower == "gemini-4-carbon" {
        3
    } else if lower == "gemini-4-neon-low" || lower == "gemini-4-neon" {
        4
    } else if lower.contains("gemini")
        && lower.ends_with("-low")
        && !lower.contains("orchestrator")
    {
        5
    } else if lower.contains("gemini")
        && !lower.contains("orchestrator")
        && !lower.ends_with("-high")
        && !lower.ends_with("-xhigh")
    {
        6
    } else if !lower.contains("claude") && !lower.contains("orchestrator") {
        7
    } else if lower.ends_with("-low") || (!lower.ends_with("-high") && !lower.ends_with("-xhigh")) {
        8
    } else {
        9
    };
    (tier, lower.len(), lower)
}

/// Picks the lightest model shared across all target accounts (when known), preferring lightweight
/// `gemini-4-hydrogen*` / `-low` variants over heavy reasoning models.
pub fn resolve_common_probe_model(accounts: &[&AccountRecord], preferred: Option<&str>) -> String {
    if let Some(explicit) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        return explicit.to_string();
    }

    let populated: Vec<&Vec<AccountModelInfo>> = accounts
        .iter()
        .map(|acc| &acc.available_models)
        .filter(|models| !models.is_empty())
        .collect();
    let Some(first) = populated.first() else {
        return DEFAULT_PROBE_MODEL.to_string();
    };

    let mut exact_common: Vec<String> = first
        .iter()
        .map(|m| m.id.trim().to_string())
        .filter(|id| !id.is_empty())
        .filter(|id| {
            populated
                .iter()
                .skip(1)
                .all(|others| others.iter().any(|o| o.id.trim().eq_ignore_ascii_case(id)))
        })
        .collect();
    if !exact_common.is_empty() {
        exact_common.sort_by_key(|id| probe_candidate_rank(id));
        return exact_common.into_iter().next().unwrap_or_else(|| DEFAULT_PROBE_MODEL.to_string());
    }

    let first_slugs: Vec<(String, String)> = first
        .iter()
        .filter_map(|m| {
            let trimmed = m.id.trim();
            (!trimmed.is_empty()).then(|| (base_model_slug(trimmed).to_ascii_lowercase(), trimmed.to_string()))
        })
        .collect();
    let mut slug_common: Vec<String> = first_slugs
        .into_iter()
        .filter(|(slug, _)| {
            populated.iter().skip(1).all(|others| {
                others
                    .iter()
                    .any(|o| base_model_slug(&o.id).eq_ignore_ascii_case(slug))
            })
        })
        .map(|(_, id)| id)
        .collect();
    if !slug_common.is_empty() {
        slug_common.sort_by_key(|id| probe_candidate_rank(id));
        return slug_common.into_iter().next().unwrap_or_else(|| DEFAULT_PROBE_MODEL.to_string());
    }

    DEFAULT_PROBE_MODEL.to_string()
}

pub fn parse_probe_json_output_with_request(
    raw_stdout: &str,
    raw_stderr: &str,
    exit_ok: bool,
    latency_ms: u64,
    model: &str,
    prompt: &str,
) -> ProbeResult {
    let checked_at = Utc::now().to_rfc3339();
    let trimmed = raw_stdout.trim();
    let raw_combined = if raw_stderr.trim().is_empty() {
        trimmed.to_string()
    } else if trimmed.is_empty() {
        raw_stderr.trim().to_string()
    } else {
        format!("{trimmed}\n{}", raw_stderr.trim())
    };
    let raw_output = if raw_combined.is_empty() {
        None
    } else {
        Some(truncate_str(&strip_ansi_sequences(&raw_combined), 4096))
    };

    if let Some(val) = extract_probe_json_value(trimmed) {
        let status_str = val.get("status").and_then(|v| v.as_str()).unwrap_or("");
        let response = val
            .get("response")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let err_text = val
            .get("error")
            .and_then(|v| {
                v.as_str().or_else(|| {
                    v.get("message")
                        .or_else(|| v.get("detail"))
                        .or_else(|| v.get("error"))
                        .and_then(Value::as_str)
                })
            })
            .unwrap_or("")
            .trim()
            .to_string();

        if exit_ok && status_str.eq_ignore_ascii_case("SUCCESS") && err_text.is_empty() {
            return ProbeResult {
                checked_at,
                status: AccountHealthStatus::Healthy,
                model: model.to_string(),
                prompt: Some(prompt.to_string()),
                reply_preview: Some(if response.is_empty() {
                    "OK".to_string()
                } else {
                    truncate_str(&response, 240)
                }),
                raw_output,
                error_code: None,
                message: "实测响应正常，账号可用".to_string(),
                latency_ms,
            };
        }

        let (status, code, msg) = classify_cli_error(trimmed, raw_stderr);
        return ProbeResult {
            checked_at,
            status,
            model: model.to_string(),
            prompt: Some(prompt.to_string()),
            reply_preview: if response.is_empty() {
                None
            } else {
                Some(truncate_str(&response, 240))
            },
            raw_output,
            error_code: Some(code),
            message: msg,
            latency_ms,
        };
    }

    if exit_ok && !trimmed.is_empty() {
        // Plain text fallback if JSON wasn't emitted
        let (status, code, msg) = classify_cli_error(trimmed, raw_stderr);
        let clean_plain = strip_ansi_sequences(trimmed).trim().to_string();
        if status == AccountHealthStatus::Error && clean_plain.eq_ignore_ascii_case("OK") {
            return ProbeResult {
                checked_at,
                status: AccountHealthStatus::Healthy,
                model: model.to_string(),
                prompt: Some(prompt.to_string()),
                reply_preview: Some(truncate_str(&clean_plain, 240)),
                raw_output,
                error_code: None,
                message: "实测响应正常，账号可用".to_string(),
                latency_ms,
            };
        }
        return ProbeResult {
            checked_at,
            status,
            model: model.to_string(),
            prompt: Some(prompt.to_string()),
            reply_preview: None,
            raw_output,
            error_code: Some(code),
            message: msg,
            latency_ms,
        };
    }

    let (status, code, msg) = classify_cli_error(raw_stdout, raw_stderr);
    ProbeResult {
        checked_at,
        status,
        model: model.to_string(),
        prompt: Some(prompt.to_string()),
        reply_preview: None,
        raw_output,
        error_code: Some(code),
        message: msg,
        latency_ms,
    }
}

pub fn parse_probe_json_output(
    raw_stdout: &str,
    raw_stderr: &str,
    exit_ok: bool,
    latency_ms: u64,
) -> ProbeResult {
    parse_probe_json_output_with_request(
        raw_stdout,
        raw_stderr,
        exit_ok,
        latency_ms,
        DEFAULT_PROBE_MODEL,
        DEFAULT_PROBE_PROMPT,
    )
}

pub async fn execute_usage_for_account(
    data_dir: &Path,
    settings: &AppSettings,
    account: &mut AccountRecord,
) -> Result<QuotaSnapshot, String> {
    execute_usage_with_progress(data_dir, settings, account, || {}).await
}

fn record_usage_failure(
    account: &mut AccountRecord,
    health: AccountHealthStatus,
    message: String,
) -> String {
    let checked_at = Utc::now().to_rfc3339();
    account.health_status = health;
    account.health_message = Some(message.clone());
    // Retain the last known quota values and mark the latest attempt as failed.
    let quota = account.quota.get_or_insert_with(|| QuotaSnapshot {
        checked_at: checked_at.clone(),
        groups: Vec::new(),
        raw_summary: None,
        inferred_tier: None,
        last_error: None,
        last_error_status: None,
    });
    quota.checked_at = checked_at.clone();
    quota.last_error = Some(message.clone());
    quota.last_error_status = Some(health);
    account.updated_at = checked_at;
    message
}

pub async fn execute_usage_with_progress(
    data_dir: &Path,
    settings: &AppSettings,
    account: &mut AccountRecord,
    on_models: impl FnOnce(),
) -> Result<QuotaSnapshot, String> {
    let resolved_proxy = resolve_account_proxy(&settings.global_proxy, &account.proxy)
        .map_err(|error| record_usage_failure(account, AccountHealthStatus::ProxyError, error))?;
    let sandbox_dir = manager_sandbox_dir(data_dir, &account.id);
    let _ = sync_refreshed_oauth_from_sandbox(&sandbox_dir, account);
    provision_sandbox(&sandbox_dir, account, settings)
        .map_err(|error| record_usage_failure(account, AccountHealthStatus::Error, error))?;

    let log_path = cli_log_path(&sandbox_dir);
    let env_map = build_isolated_cli_env(&sandbox_dir, &resolved_proxy);

    let mut attempt = 0u8;
    let (output, stdout, stderr, cli_log_tail) = loop {
        attempt += 1;
        let log_offset = file_byte_len(&log_path);
        let mut cmd = Command::new(&settings.agy_binary_path);
        cmd.args(["usage", "--json"])
            .kill_on_drop(true)
            .env_clear()
            .envs(&env_map)
            .current_dir(&sandbox_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let output = tokio::time::timeout(Duration::from_secs(35), cmd.output())
            .await
            .map_err(|_| {
                record_usage_failure(
                    account,
                    AccountHealthStatus::ProxyError,
                    "agy usage --json 执行超时 (35s)".to_string(),
                )
            })?
            .map_err(|e| {
                record_usage_failure(
                    account,
                    AccountHealthStatus::Error,
                    format!("启动 agy 失败: {e}"),
                )
            })?;

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();

        // Sync back any refreshed access token / expiry written by agy into sandbox
        let _ = sync_refreshed_oauth_from_sandbox(&sandbox_dir, account);
        let cli_log_tail = read_appended_cli_log(&log_path, log_offset);

        if attempt == 1 && !output.status.success() {
            let (health, _code, msg) = classify_cli_error_with_log(&stdout, &stderr, &cli_log_tail);
            if is_transient_verify_without_url(health, &msg, &cli_log_tail) {
                tokio::time::sleep(Duration::from_millis(2200)).await;
                continue;
            }
        }
        break (output, stdout, stderr, cli_log_tail);
    };

    if !output.status.success() {
        let (health, _code, msg) = classify_cli_error_with_log(&stdout, &stderr, &cli_log_tail);
        return Err(record_usage_failure(account, health, msg));
    }

    match parse_usage_json_output(&stdout) {
        Ok(snapshot) => {
            if account.available_models.is_empty() {
                on_models();
                if let Ok(models) =
                    execute_models_for_sandbox(&settings.agy_binary_path, &sandbox_dir, &env_map)
                        .await
                {
                    if !models.is_empty() {
                        account.available_models = models;
                    }
                }
            }
            if matches!(
                account.health_status,
                AccountHealthStatus::Unchecked
                    | AccountHealthStatus::Healthy
                    | AccountHealthStatus::ProxyError
                    | AccountHealthStatus::AuthExpired
                    | AccountHealthStatus::RateLimited
                    | AccountHealthStatus::Error
            ) {
                account.health_status = AccountHealthStatus::Healthy;
                account.health_message = None;
            }
            account.quota = Some(snapshot.clone());
            apply_usage_tier(account, snapshot.inferred_tier);
            let now = Utc::now().to_rfc3339();
            account.oauth.refreshed_at = Some(now.clone());
            account.updated_at = now;
            Ok(snapshot)
        }
        Err(parse_error) => {
            let (health, code, msg) =
                classify_cli_error_with_log(&stdout, &stderr, &cli_log_tail);
            let message = if code == "CLI_ERROR" {
                parse_error
            } else {
                msg
            };
            Err(record_usage_failure(account, health, message))
        }
    }
}

/// Infers subscription tier from official quota groups, window buckets, and available models
/// when the CLI does not emit explicit plan metadata:
/// - Extra models beyond Gemini 4 Hydrogen (Pixel channel) -> Pro
/// - Only Gemini 4 Hydrogen + `5h` bucket (Jio channel) -> Pro
/// - Only Gemini 4 Hydrogen + `weekly` bucket only -> Free
pub fn infer_tier_from_quota_and_models(
    quota: Option<&QuotaSnapshot>,
    models: &[AccountModelInfo],
) -> Option<AccountTier> {
    let has_extra_model = distinct_model_count(models) > 1
        || models.iter().any(|m| {
            let slug = base_model_slug(&m.id).to_ascii_lowercase();
            let name = m.name.to_ascii_lowercase();
            (!slug.is_empty() && slug != "gemini-4-hydrogen")
                || (!name.is_empty() && !name.contains("hydrogen"))
        });

    let has_extra_group = quota.is_some_and(|q| {
        q.groups.len() > 1
            || q.groups.iter().any(|g| {
                let gn = g.name.to_ascii_lowercase();
                let gd = g.description.as_deref().unwrap_or("").to_ascii_lowercase();
                gn.contains("claude")
                    || gn.contains("gpt")
                    || gd.contains("claude")
                    || gd.contains("gpt")
                    || gd.contains("opus")
                    || gd.contains("sonnet")
                    || gd.contains("neon")
                    || gd.contains("carbon")
                    || gd.contains("argon")
                    || gd.contains("orchestrator")
                    || gd.contains(',')
            })
    });

    if has_extra_model || has_extra_group {
        return Some(AccountTier::Pro);
    }

    let q = quota?;
    if q.groups.is_empty() {
        return None;
    }

    let has_5h = q
        .groups
        .iter()
        .flat_map(|g| &g.buckets)
        .any(|b| b.window.trim().eq_ignore_ascii_case("5h"));
    if has_5h {
        return Some(AccountTier::Pro);
    }

    let has_weekly = q
        .groups
        .iter()
        .flat_map(|g| &g.buckets)
        .any(|b| b.window.trim().eq_ignore_ascii_case("weekly"));
    if has_weekly {
        return Some(AccountTier::Free);
    }

    None
}

/// Applies either an explicit CLI plan field or the model/window heuristic while preserving
/// user manual overrides (`tier_manual`) and higher manual Ultra tiers.
pub fn apply_usage_tier(target: &mut AccountRecord, explicit_tier: Option<AccountTier>) {
    if let Some(reported) = explicit_tier {
        if target.tier_manual
            && matches!(
                target.tier,
                AccountTier::Ultra20 | AccountTier::Ultra5 | AccountTier::Ultra | AccountTier::Jio
            )
        {
            return;
        }
        if !matches!(
            (target.tier, reported),
            (AccountTier::Jio, _)
                | (AccountTier::Ultra20 | AccountTier::Ultra5, AccountTier::Ultra)
        ) {
            target.tier = reported;
        }
        return;
    }

    if target.tier_manual
        || matches!(
            target.tier,
            AccountTier::Ultra20 | AccountTier::Ultra5 | AccountTier::Ultra
        )
    {
        return;
    }

    if let Some(inferred) =
        infer_tier_from_quota_and_models(target.quota.as_ref(), &target.available_models)
    {
        target.tier = inferred;
    }
}

async fn execute_models_for_sandbox(
    agy_binary_path: &str,
    sandbox_dir: &Path,
    env_map: &BTreeMap<String, String>,
) -> Result<Vec<AccountModelInfo>, String> {
    let mut cmd = Command::new(agy_binary_path);
    cmd.arg("models")
        .kill_on_drop(true)
        .env_clear()
        .envs(env_map)
        .current_dir(sandbox_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let output = tokio::time::timeout(Duration::from_secs(20), cmd.output())
        .await
        .map_err(|_| "agy models 超时 (20s)".to_string())?
        .map_err(|e| format!("启动 agy models 失败: {e}"))?;

    if !output.status.success() {
        return Err("agy models 返回非零退出码".to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_agy_models_output(&stdout))
}

fn record_probe_result(account: &mut AccountRecord, result: ProbeResult) {
    account.health_status = result.status;
    account.health_message = Some(result.message.clone());
    account.updated_at = result.checked_at.clone();
    account.last_probe = Some(result);
}

pub async fn execute_manual_probe_for_account(
    data_dir: &Path,
    settings: &AppSettings,
    account: &mut AccountRecord,
    model: Option<&str>,
    prompt: Option<&str>,
) -> Result<ProbeResult, String> {
    let target_model = resolve_common_probe_model(&[&*account], model);
    let target_prompt = prompt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_PROBE_PROMPT);

    let started = Instant::now();
    let failed_result = |status, code: &str, message: &str, raw_output: Option<String>| ProbeResult {
        checked_at: Utc::now().to_rfc3339(),
        status,
        model: target_model.clone(),
        prompt: Some(target_prompt.to_string()),
        reply_preview: None,
        raw_output,
        error_code: Some(code.to_string()),
        message: message.to_string(),
        latency_ms: started.elapsed().as_millis() as u64,
    };
    let resolved_proxy = resolve_account_proxy(&settings.global_proxy, &account.proxy).inspect_err(
        |error| {
            record_probe_result(
                account,
                failed_result(AccountHealthStatus::ProxyError, "PROXY_CONFIG", error, None),
            );
        },
    )?;
    let sandbox_dir = manager_sandbox_dir(data_dir, &account.id);
    let _ = sync_refreshed_oauth_from_sandbox(&sandbox_dir, account);
    provision_sandbox(&sandbox_dir, account, settings).inspect_err(|error| {
        record_probe_result(
            account,
            failed_result(AccountHealthStatus::Error, "SANDBOX_SETUP", error, None),
        );
    })?;

    let log_path = cli_log_path(&sandbox_dir);
    let log_offset = file_byte_len(&log_path);

    let env_map = build_isolated_cli_env(&sandbox_dir, &resolved_proxy);

    let mut cmd = Command::new(&settings.agy_binary_path);
    cmd.args([
        "-p",
        target_prompt,
        "--model",
        &target_model,
        "--output-format",
        "json",
        "--disable-slash-commands",
    ])
    .kill_on_drop(true)
    .env_clear()
    .envs(&env_map)
    .current_dir(&sandbox_dir)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| {
        let message = format!("启动 agy 失败: {e}");
        record_probe_result(
            account,
            failed_result(AccountHealthStatus::Error, "CLI_START", &message, None),
        );
        message
    })?;

    let stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取 agy 测活标准输出".to_string())?;
    let stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取 agy 测活错误输出".to_string())?;

    let buffer = Arc::new(TokioMutex::new(LoginOutputBuffer::default()));
    let notify = Arc::new(Notify::new());
    let stdout_task = spawn_stream_collector(stdout_pipe, buffer.clone(), notify.clone(), true);
    let stderr_task = spawn_stream_collector(stderr_pipe, buffer.clone(), notify.clone(), false);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    let mut exit_status: Option<std::process::ExitStatus> = None;
    let mut timed_out = false;
    let mut auth_aborted = false;

    loop {
        let (has_auth_prompt, both_eof) = {
            let guard = buffer.lock().await;
            let combined = format!("{}\n{}", guard.stdout, guard.stderr);
            (
                contains_interactive_auth_prompt(&combined),
                guard.stdout_eof && guard.stderr_eof,
            )
        };

        if has_auth_prompt {
            auth_aborted = true;
            tokio::time::sleep(Duration::from_millis(250)).await;
            let _ = child.kill().await;
            let _ = child.wait().await;
            break;
        }

        if let Ok(Some(status)) = child.try_wait() {
            exit_status = Some(status);
            if both_eof {
                break;
            }
            // Wait briefly for remaining stream buffers to flush after process exit.
            let _ = tokio::time::timeout(Duration::from_millis(250), async {
                loop {
                    {
                        let g = buffer.lock().await;
                        if g.stdout_eof && g.stderr_eof {
                            break;
                        }
                    }
                    notify.notified().await;
                }
            })
            .await;
            break;
        }

        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            timed_out = true;
            let _ = child.kill().await;
            let _ = child.wait().await;
            break;
        }

        let _ = tokio::time::timeout(remaining.min(Duration::from_millis(120)), notify.notified()).await;
    }

    let _ = tokio::time::timeout(Duration::from_millis(150), stdout_task).await;
    let _ = tokio::time::timeout(Duration::from_millis(150), stderr_task).await;

    let latency_ms = started.elapsed().as_millis() as u64;
    let (stdout, stderr) = {
        let guard = buffer.lock().await;
        (guard.stdout.clone(), guard.stderr.clone())
    };

    let _ = sync_refreshed_oauth_from_sandbox(&sandbox_dir, account);
    let cli_log_tail = read_appended_cli_log(&log_path, log_offset);

    let mut probe = if timed_out && !auth_aborted {
        let trimmed_out = stdout.trim();
        let trimmed_err = stderr.trim();
        let raw_combined = match (trimmed_out.is_empty(), trimmed_err.is_empty()) {
            (true, true) => String::new(),
            (false, true) => trimmed_out.to_string(),
            (true, false) => trimmed_err.to_string(),
            (false, false) => format!("{trimmed_out}\n{trimmed_err}"),
        };
        let raw_output = (!raw_combined.is_empty())
            .then(|| truncate_str(&strip_ansi_sequences(&raw_combined), 4096));
        if raw_combined.is_empty() {
            failed_result(
                AccountHealthStatus::ProxyError,
                "TIMEOUT",
                "agy -p 测活超时 (60s)",
                None,
            )
        } else {
            let (status, code, msg) =
                classify_cli_error_with_log(&stdout, &stderr, &cli_log_tail);
            if status == AccountHealthStatus::Error && code == "CLI_ERROR" {
                failed_result(
                    AccountHealthStatus::ProxyError,
                    "TIMEOUT",
                    "agy -p 测活超时 (60s)",
                    raw_output,
                )
            } else {
                failed_result(status, &code, &msg, raw_output)
            }
        }
    } else {
        parse_probe_json_output_with_request(
            &stdout,
            &stderr,
            !auth_aborted && exit_status.is_some_and(|s| s.success()),
            latency_ms,
            &target_model,
            target_prompt,
        )
    };

    if probe.status != AccountHealthStatus::Healthy && !cli_log_tail.trim().is_empty() {
        let (log_status, log_code, log_msg) =
            classify_cli_error_with_log(&stdout, &stderr, &cli_log_tail);
        if matches!(
            (probe.status, log_status),
            (
                AccountHealthStatus::AuthExpired | AccountHealthStatus::Error,
                AccountHealthStatus::ProxyError
            )
        ) {
            probe.status = AccountHealthStatus::ProxyError;
            probe.error_code = Some(log_code);
            probe.message = log_msg;
        } else if probe.status == AccountHealthStatus::AuthExpired
            && log_status == AccountHealthStatus::AuthExpired
            && log_msg.len() > probe.message.len()
        {
            probe.message = log_msg;
        }
    }

    if probe.status == AccountHealthStatus::Healthy {
        account.oauth.refreshed_at = Some(probe.checked_at.clone());
    }
    record_probe_result(account, probe.clone());
    Ok(probe)
}

#[derive(Default)]
struct LoginOutputBuffer {
    stdout: String,
    stderr: String,
    stdout_eof: bool,
    stderr_eof: bool,
}

pub struct OfficialLoginProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    output: Arc<TokioMutex<LoginOutputBuffer>>,
    stdout_task: tokio::task::JoinHandle<()>,
    stderr_task: tokio::task::JoinHandle<()>,
}

impl OfficialLoginProcess {
    pub async fn kill(mut self) {
        self.stdin.take();
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
        self.stdout_task.abort();
        self.stderr_task.abort();
    }
}

pub fn validate_google_oauth_authorize_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("无效的 Google 登录链接".to_string());
    }
    let parsed = Url::parse(trimmed).map_err(|_| "无效的 Google 登录链接".to_string())?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("accounts.google.com")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
    {
        return Err("仅允许打开官方 accounts.google.com OAuth 授权链接".to_string());
    }
    let path = parsed.path();
    if !(path.starts_with("/o/oauth2/")
        || path.starts_with("/v3/signin")
        || path.starts_with("/signin"))
    {
        return Err("授权链接路径不属于官方 Google 登录入口".to_string());
    }
    Ok(trimmed.to_string())
}

pub fn extract_google_auth_url_from_text(text: &str, stream_eof: bool) -> Option<String> {
    let clean = strip_ansi_sequences(text);
    let prefix = "https://accounts.google.com/";
    let mut search_from = 0;

    while let Some(rel) = clean[search_from..].find(prefix) {
        let start = search_from + rel;
        let rest = &clean[start..];
        let mut end = rest.len();
        let mut terminated = false;
        for (idx, ch) in rest.char_indices() {
            if ch.is_whitespace() || matches!(ch, '"' | '\'' | '<' | '>' | ')' | ']') {
                end = idx;
                terminated = true;
                break;
            }
        }
        // Wait until a whitespace/delimiter or EOF ensures the URL wasn't split mid-chunk.
        if terminated || stream_eof {
            let candidate = &rest[..end];
            if let Ok(valid) = validate_google_oauth_authorize_url(candidate) {
                return Some(valid);
            }
        }
        search_from = start + prefix.len();
    }
    None
}

fn spawn_stream_collector<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
    mut reader: R,
    output: Arc<TokioMutex<LoginOutputBuffer>>,
    notify: Arc<Notify>,
    is_stdout: bool,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) | Err(_) => {
                    let mut guard = output.lock().await;
                    if is_stdout {
                        guard.stdout_eof = true;
                    } else {
                        guard.stderr_eof = true;
                    }
                    notify.notify_waiters();
                    break;
                }
                Ok(n) => {
                    let chunk = String::from_utf8_lossy(&buf[..n]).to_string();
                    let mut guard = output.lock().await;
                    let target = if is_stdout {
                        &mut guard.stdout
                    } else {
                        &mut guard.stderr
                    };
                    if target.len() < 32 * 1024 {
                        target.push_str(&chunk);
                    }
                    notify.notify_waiters();
                }
            }
        }
    })
}

pub async fn spawn_official_login_session(
    sandbox_dir: &Path,
    settings: &AppSettings,
    resolved_proxy: &ResolvedProxy,
) -> Result<(OfficialLoginProcess, String), String> {
    ensure_dir_0700(sandbox_dir)?;
    ensure_dir_0700(&sandbox_dir.join("usage-home"))?;
    ensure_dir_0700(
        &sandbox_dir
            .join("usage-home")
            .join(".gemini")
            .join("antigravity-cli"),
    )?;
    ensure_dir_0700(&sandbox_dir.join("antigravity-acp"))?;

    let env_map = build_isolated_cli_env(sandbox_dir, resolved_proxy);

    let mut cmd = Command::new(&settings.agy_binary_path);
    cmd.args(["acp", "--login"])
        .kill_on_drop(true)
        .env_clear()
        .envs(&env_map)
        // Official agy CLI ignores NO_BROWSER=1 and only skips auto-opening the default browser
        // when an SSH session env var (SSH_CONNECTION / SSH_CLIENT / SSH_TTY) is present.
        .env("NO_BROWSER", "1")
        .env("SSH_CONNECTION", "1")
        .current_dir(sandbox_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 agy acp --login 失败: {e}"))?;

    let stdin = child.stdin.take();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法读取 agy acp --login 标准输出".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "无法读取 agy acp --login 错误输出".to_string())?;

    let output = Arc::new(TokioMutex::new(LoginOutputBuffer::default()));
    let notify = Arc::new(Notify::new());
    let stdout_task = spawn_stream_collector(stdout, output.clone(), notify.clone(), true);
    let stderr_task = spawn_stream_collector(stderr, output.clone(), notify.clone(), false);

    let mut proc_handle = OfficialLoginProcess {
        child,
        stdin,
        output: output.clone(),
        stdout_task,
        stderr_task,
    };

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let notified = notify.notified();
        {
            let guard = output.lock().await;
            if let Some(url) = extract_google_auth_url_from_text(&guard.stdout, guard.stdout_eof)
                .or_else(|| extract_google_auth_url_from_text(&guard.stderr, guard.stderr_eof))
            {
                return Ok((proc_handle, url));
            }
            if guard.stdout_eof && guard.stderr_eof {
                let err_detail = extract_error_detail(
                    &guard.stdout,
                    &guard.stderr,
                    "官方登录未返回 Google 授权链接",
                );
                drop(guard);
                proc_handle.kill().await;
                return Err(err_detail);
            }
        }

        if let Ok(Some(_status)) = proc_handle.child.try_wait() {
            // Brief yield so reader tasks flush trailing bytes before checking buffer.
            tokio::time::sleep(Duration::from_millis(40)).await;
            let guard = output.lock().await;
            if let Some(url) = extract_google_auth_url_from_text(&guard.stdout, true)
                .or_else(|| extract_google_auth_url_from_text(&guard.stderr, true))
            {
                drop(guard);
                return Ok((proc_handle, url));
            }
            let err_detail = extract_error_detail(
                &guard.stdout,
                &guard.stderr,
                "agy acp --login 提前退出，未能获取授权链接",
            );
            drop(guard);
            proc_handle.kill().await;
            return Err(err_detail);
        }

        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            let guard = output.lock().await;
            let err_detail = extract_error_detail(
                &guard.stdout,
                &guard.stderr,
                "等待 agy acp --login 输出授权链接超时 (20s)",
            );
            drop(guard);
            proc_handle.kill().await;
            return Err(err_detail);
        }
    }
}

pub fn normalize_official_login_callback_input(raw_input: &str) -> Result<String, String> {
    let trimmed = raw_input
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim();
    if trimmed.is_empty() {
        return Err("请粘贴 Google 授权码或完整回调 URL".to_string());
    }
    if trimmed.chars().any(|c| c == '\r' || c == '\n' || c.is_control()) {
        return Err("授权码或回调链接包含无效换行或控制字符".to_string());
    }
    Ok(trimmed.to_string())
}

pub async fn submit_official_login_code(
    mut proc_handle: OfficialLoginProcess,
    raw_input: &str,
) -> Result<(String, String), String> {
    let normalized = normalize_official_login_callback_input(raw_input)?;

    let mut stdin = proc_handle
        .stdin
        .take()
        .ok_or_else(|| "官方登录会话标准输入已关闭".to_string())?;

    if let Err(e) = stdin.write_all(normalized.as_bytes()).await {
        proc_handle.kill().await;
        return Err(format!("写入授权码失败: {e}"));
    }
    if let Err(e) = stdin.write_all(b"\n").await {
        proc_handle.kill().await;
        return Err(format!("写入授权码失败: {e}"));
    }
    let _ = stdin.flush().await;
    drop(stdin);

    let wait_res = tokio::time::timeout(Duration::from_secs(45), proc_handle.child.wait()).await;
    let status = match wait_res {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            proc_handle.kill().await;
            return Err(format!("等待官方登录进程退出失败: {e}"));
        }
        Err(_) => {
            let guard = proc_handle.output.lock().await;
            let fallback = extract_error_detail(
                &guard.stdout,
                &guard.stderr,
                "官方登录兑换凭据超时 (45s)，请检查当前代理链路",
            );
            drop(guard);
            proc_handle.kill().await;
            return Err(fallback);
        }
    };

    let _ = tokio::time::timeout(Duration::from_secs(2), proc_handle.stdout_task).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), proc_handle.stderr_task).await;

    let guard = proc_handle.output.lock().await;
    let stdout = guard.stdout.clone();
    let stderr = guard.stderr.clone();
    drop(guard);

    if !status.success() {
        return Err(extract_error_detail(
            &stdout,
            &stderr,
            "官方登录兑换凭据失败，请确认授权码或回调 URL 是否有效且未过期",
        ));
    }

    Ok((stdout, stderr))
}

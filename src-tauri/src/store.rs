use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::adapters::NormalizedImportAccount;
use crate::fs_safe::{ensure_dir_0700, write_json_atomic_0600};
use crate::models::{
    default_account_name, emails_match, mask_secret_preview, random_accent_color,
    AccountCapabilities, AccountHealthStatus, AccountProxyConfig, AccountQuotaUpdate,
    AccountRecord, AccountTier, AppSettings, AppliedTarget, DedupeStrategy, GlobalProxySettings,
    PublicAccount, PublicAppSettings, T3ApplySettings, T3LiveSyncStatus, WebServerConfig,
    ACCENT_PALETTE, AUTO_REFRESH_INTERVAL_MINUTES_RANGE, DEFAULT_AUTO_REFRESH_INTERVAL_MINUTES,
    DEFAULT_PROBE_CONCURRENCY, DEFAULT_QUOTA_CONCURRENCY, DEFAULT_STAGGER_DELAY_MS,
    DEFAULT_TOKEN_KEEP_ALIVE_DAYS, PROBE_CONCURRENCY_RANGE, QUOTA_CONCURRENCY_RANGE,
};
use crate::proxy::resolve_account_proxy;
use crate::web_server::normalize_web_server_config_lossy;

const POOL_VERSION: u32 = 6;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PoolFile {
    pub version: u32,
    pub accounts: Vec<AccountRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_auto_quota_refresh_at: Option<DateTime<Utc>>,
}

pub fn default_data_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("T3_ANTIGRAVITY_MANAGER_DATA_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(home) = dirs::home_dir() {
        return home.join(".t3-antigravity-manager").join("data");
    }
    PathBuf::from("data")
}

pub fn default_t3_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("T3_HOME") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(home) = dirs::home_dir() {
        return home.join(".t3");
    }
    PathBuf::from(".t3")
}

pub fn detect_default_agy_binary() -> String {
    if let Ok(p) = std::env::var("AGY_BINARY_PATH") {
        let trimmed = p.trim();
        if !trimmed.is_empty() && Path::new(trimmed).exists() {
            return trimmed.to_string();
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join(".t3\\bin\\agy.exe"));
            candidates.push(home.join(".t3\\bin\\agy.cmd"));
            candidates.push(home.join(".local\\bin\\agy.exe"));
            candidates.push(home.join(".local\\bin\\agy.cmd"));
            candidates.push(home.join(".t3\\bin\\agy"));
            candidates.push(home.join(".local\\bin\\agy"));
            if let Some(local) = dirs::data_local_dir() {
                candidates.push(local.join("agy\\agy.exe"));
                candidates.push(local.join("Programs\\agy\\agy.exe"));
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join(".local/bin/agy"));
            candidates.push(home.join(".t3/bin/agy"));
        }
        candidates.push(PathBuf::from("/opt/homebrew/bin/agy"));
        candidates.push(PathBuf::from("/usr/local/bin/agy"));
        candidates.push(PathBuf::from("/usr/bin/agy"));
    }

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            #[cfg(target_os = "windows")]
            {
                candidates.push(dir.join("agy.exe"));
                candidates.push(dir.join("agy.cmd"));
                candidates.push(dir.join("agy.bat"));
            }
            #[cfg(not(target_os = "windows"))]
            candidates.push(dir.join("agy"));
        }
    }

    for candidate in candidates {
        if candidate.is_file() {
            return candidate.to_string_lossy().to_string();
        }
    }

    "agy".to_string()
}

pub fn default_app_settings(data_dir: &Path) -> AppSettings {
    let t3_dir_path = default_t3_dir();
    let discovered = crate::t3_sync::discover_t3_base_config(&t3_dir_path);

    let agy_binary_path = discovered
        .binary_path
        .filter(|p| Path::new(p).is_file())
        .unwrap_or_else(detect_default_agy_binary);

    let global_proxy = GlobalProxySettings {
        proxy_url: discovered.proxy_url.unwrap_or_default(),
        no_proxy: discovered
            .no_proxy
            .unwrap_or_else(|| crate::models::DEFAULT_NO_PROXY.to_string()),
    };

    let default_oauth_client_id = std::env::var("ANTIGRAVITY_OAUTH_CLIENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or(discovered.oauth_client_id);
    let default_oauth_client_secret = std::env::var("ANTIGRAVITY_OAUTH_CLIENT_SECRET")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or(discovered.oauth_client_secret);

    let mut saved_proxies = Vec::new();
    if !global_proxy.proxy_url.trim().is_empty() {
        saved_proxies.push(global_proxy.proxy_url.clone());
    }

    AppSettings {
        data_dir: data_dir.to_string_lossy().to_string(),
        agy_binary_path,
        t3_dir: t3_dir_path.to_string_lossy().to_string(),
        stagger_delay_ms: DEFAULT_STAGGER_DELAY_MS,
        quota_concurrency: DEFAULT_QUOTA_CONCURRENCY,
        probe_concurrency: DEFAULT_PROBE_CONCURRENCY,
        auto_refresh_on_enter: true,
        auto_refresh_interval_minutes: DEFAULT_AUTO_REFRESH_INTERVAL_MINUTES,
        close_to_tray: true,
        toggle_shortcut: Some(crate::models::DEFAULT_TOGGLE_SHORTCUT.to_string()),
        auto_resolve_shortcut_conflict: true,
        t3_apply: T3ApplySettings::default(),
        global_proxy,
        saved_proxies,
        default_oauth_client_id,
        default_oauth_client_secret,
        web_server: WebServerConfig::default(),
    }
}

pub fn settings_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join("settings.json")
}

pub fn pool_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join("pool.json")
}

pub fn load_or_init_settings(data_dir: &Path) -> Result<AppSettings, String> {
    ensure_dir_0700(data_dir)?;
    let path = settings_file_path(data_dir);
    if !path.exists() {
        let initial = default_app_settings(data_dir);
        write_json_atomic_0600(&path, &initial)?;
        return Ok(initial);
    }

    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("读取本地配置 {} 失败: {e}", path.display()))?;
    let mut settings: AppSettings = serde_json::from_str(&raw)
        .map_err(|e| format!("解析本地配置 {} 失败: {e}", path.display()))?;
    let normalized_web = normalize_web_server_config_lossy(settings.web_server.clone());
    let needs_web_migration = normalized_web != settings.web_server;
    settings.web_server = normalized_web;
    if !AUTO_REFRESH_INTERVAL_MINUTES_RANGE.contains(&settings.auto_refresh_interval_minutes) {
        settings.auto_refresh_interval_minutes = DEFAULT_AUTO_REFRESH_INTERVAL_MINUTES;
    }
    if !QUOTA_CONCURRENCY_RANGE.contains(&settings.quota_concurrency) {
        settings.quota_concurrency = DEFAULT_QUOTA_CONCURRENCY;
    }
    if !PROBE_CONCURRENCY_RANGE.contains(&settings.probe_concurrency) {
        settings.probe_concurrency = DEFAULT_PROBE_CONCURRENCY;
    }
    if settings.t3_apply.validate().is_err() {
        settings.t3_apply = T3ApplySettings::default();
    }
    if settings.data_dir.trim().is_empty() {
        settings.data_dir = data_dir.to_string_lossy().to_string();
    }
    if settings.agy_binary_path.trim().is_empty() {
        settings.agy_binary_path = detect_default_agy_binary();
    }
    if settings.t3_dir.trim().is_empty() {
        settings.t3_dir = default_t3_dir().to_string_lossy().to_string();
    }
    if needs_web_migration {
        save_settings(data_dir, &settings)?;
    }
    Ok(settings)
}

pub fn save_settings(data_dir: &Path, settings: &AppSettings) -> Result<(), String> {
    ensure_dir_0700(data_dir)?;
    write_json_atomic_0600(&settings_file_path(data_dir), settings)
}

pub fn load_pool(data_dir: &Path) -> Result<PoolFile, String> {
    ensure_dir_0700(data_dir)?;
    let path = pool_file_path(data_dir);
    if !path.exists() {
        let empty = PoolFile {
            version: POOL_VERSION,
            accounts: Vec::new(),
            last_auto_quota_refresh_at: None,
        };
        write_json_atomic_0600(&path, &empty)?;
        return Ok(empty);
    }

    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("读取号池数据 {} 失败: {e}", path.display()))?;
    let mut pool: PoolFile = serde_json::from_str(&raw)
        .map_err(|e| format!("解析号池数据 {} 失败: {e}", path.display()))?;
    if pool.version < 2 {
        for account in &mut pool.accounts {
            if let Some(quota) = &mut account.quota {
                // Legacy quota snapshots mixed guesses with reported plans.
                if quota.inferred_tier.take() == Some(account.tier) {
                    account.tier = AccountTier::Unknown;
                }
            }
        }
    }
    if pool.version < 3 {
        // Legacy v2 pools mixed pool disable flags with health status; migrate those cleanly.
        for account in &mut pool.accounts {
            account.disabled = false;
            if account.health_status == AccountHealthStatus::Disabled {
                account.health_status = AccountHealthStatus::Unchecked;
            }
        }
    } else {
        for account in &mut pool.accounts {
            if account.health_status == AccountHealthStatus::Disabled {
                account.health_status = AccountHealthStatus::Unchecked;
            }
        }
    }
    if pool.version < 6 {
        for account in &mut pool.accounts {
            let inferred = crate::agy_runner::infer_tier_from_quota_and_models(
                account.quota.as_ref(),
                &account.available_models,
            );
            if !account.tier_manual {
                if matches!(account.tier, AccountTier::Unknown | AccountTier::Jio) {
                    if let Some(tier) = inferred {
                        account.tier = tier;
                    }
                } else if inferred != Some(account.tier) {
                    // Preserve any custom/manual label created before tier_manual existed.
                    account.tier_manual = true;
                }
            }
        }
    }
    if pool.version < POOL_VERSION {
        pool.version = POOL_VERSION;
    }
    Ok(pool)
}

pub fn save_pool(data_dir: &Path, pool: &PoolFile) -> Result<(), String> {
    ensure_dir_0700(data_dir)?;
    write_json_atomic_0600(&pool_file_path(data_dir), pool)
}

fn is_synthetic_email(email: &str) -> bool {
    let norm = email.trim().to_ascii_lowercase();
    norm.is_empty()
        || norm.ends_with("@unknown.local")
        || norm.ends_with("@antigravity.local")
}

pub fn generate_account_id(email: &str, refresh_token: &str) -> String {
    let mut hasher = Sha256::new();
    let norm_email = email.trim().to_ascii_lowercase();
    if !is_synthetic_email(&norm_email) {
        hasher.update(norm_email.as_bytes());
    } else {
        hasher.update(refresh_token.trim().as_bytes());
    }
    let hex_str = hex::encode(hasher.finalize());
    format!("acc_{}", &hex_str[..12])
}

pub fn find_matching_account_index(
    accounts: &[AccountRecord],
    incoming: &NormalizedImportAccount,
) -> Option<usize> {
    let incoming_email = incoming.email.trim().to_ascii_lowercase();
    if !is_synthetic_email(&incoming_email) {
        if let Some(pos) = accounts
            .iter()
            .position(|a| emails_match(&a.email, &incoming_email))
        {
            return Some(pos);
        }
    }
    let rt = incoming.oauth.refresh_token.trim();
    if rt.is_empty() {
        return None;
    }
    accounts
        .iter()
        .position(|a| a.oauth.refresh_token.trim() == rt)
}

pub fn upsert_imported_accounts(
    pool: &mut PoolFile,
    incoming_list: Vec<NormalizedImportAccount>,
    strategy: DedupeStrategy,
) -> (usize, usize, usize) {
    upsert_imported_accounts_with_match(pool, incoming_list, strategy, |_, _| {})
}

pub(crate) fn upsert_imported_accounts_with_match(
    pool: &mut PoolFile,
    incoming_list: Vec<NormalizedImportAccount>,
    strategy: DedupeStrategy,
    mut on_match: impl FnMut(&NormalizedImportAccount, Option<&AccountRecord>),
) -> (usize, usize, usize) {
    let mut added = 0usize;
    let mut updated = 0usize;
    let mut skipped = 0usize;
    let now = Utc::now().to_rfc3339();

    for incoming in incoming_list {
        let matched = find_matching_account_index(&pool.accounts, &incoming);
        on_match(&incoming, matched.map(|idx| &pool.accounts[idx]));
        if let Some(idx) = matched {
            if strategy == DedupeStrategy::Skip {
                skipped += 1;
                continue;
            }
            let incoming_email_norm = incoming.email.trim().to_ascii_lowercase();
            let upgrade_email = is_synthetic_email(&pool.accounts[idx].email)
                && !is_synthetic_email(&incoming_email_norm)
                && !pool
                    .accounts
                    .iter()
                    .enumerate()
                    .any(|(i, a)| i != idx && emails_match(&a.email, &incoming_email_norm));

            let old_synthetic_local = if is_synthetic_email(&pool.accounts[idx].email) {
                pool.accounts[idx]
                    .email
                    .split('@')
                    .next()
                    .map(str::to_string)
            } else {
                None
            };
            let existing = &mut pool.accounts[idx];
            if upgrade_email {
                existing.email = incoming_email_norm;
                if let Some(old_local) = old_synthetic_local.as_deref() {
                    if existing
                        .alias
                        .as_deref()
                        .is_some_and(|a| a.trim().eq_ignore_ascii_case(old_local))
                    {
                        existing.alias = None;
                    }
                }
            }
            if !existing.locked {
                existing.source_format = incoming.source_format;
                if incoming.source_account_id.is_some() {
                    existing.source_account_id = incoming.source_account_id;
                }
                if existing.alias.as_deref().map(str::trim).is_none_or(|s| s.is_empty()) {
                    existing.alias = Some(default_account_name(
                        &existing.email,
                        incoming.alias.as_deref().or(incoming.label.as_deref()),
                    ));
                }
                if incoming.label.is_some() {
                    existing.label = incoming.label;
                }
                if existing.notes.is_none() && incoming.notes.is_some() {
                    existing.notes = incoming.notes;
                }
                if incoming.tier != AccountTier::Unknown
                    && !existing.tier_manual
                    && (existing.tier == AccountTier::Unknown || existing.tier != incoming.tier)
                    && !matches!(
                        (existing.tier, incoming.tier),
                        (AccountTier::Jio, _)
                            | (AccountTier::Ultra20 | AccountTier::Ultra5, AccountTier::Ultra)
                    )
                {
                    existing.tier = incoming.tier;
                    if matches!(
                        incoming.tier,
                        AccountTier::Ultra20 | AccountTier::Ultra5 | AccountTier::Ultra
                    ) {
                        existing.tier_manual = true;
                    }
                }
                if incoming.proxy.mode != AccountProxyMode::Inherit {
                    existing.proxy = incoming.proxy;
                }
            } else if existing.alias.as_deref().map(str::trim).is_none_or(|s| s.is_empty()) {
                existing.alias = Some(default_account_name(
                    &existing.email,
                    incoming.alias.as_deref().or(incoming.label.as_deref()),
                ));
            }
            if existing.accent_color.is_none() {
                existing.accent_color = existing
                    .t3_binding
                    .as_ref()
                    .map(|b| b.accent_color.clone())
                    .or_else(|| Some(random_accent_color(&[])));
            }
            let token_changed = !incoming.oauth.refresh_token.trim().is_empty()
                && existing.oauth.refresh_token != incoming.oauth.refresh_token;
            let access_token_refreshed = incoming
                .oauth
                .access_token
                .as_deref()
                .map(str::trim)
                .is_some_and(|at| !at.is_empty() && existing.oauth.access_token.as_deref() != Some(at));
            existing.oauth.refresh_token = incoming.oauth.refresh_token;
            if incoming.oauth.access_token.is_some() {
                existing.oauth.access_token = incoming.oauth.access_token;
            }
            if incoming.oauth.expiry.is_some() {
                existing.oauth.expiry = incoming.oauth.expiry;
            }
            if incoming.oauth.expires_in.is_some() {
                existing.oauth.expires_in = incoming.oauth.expires_in;
            }
            if incoming.oauth.client_id.is_some() {
                existing.oauth.client_id = incoming.oauth.client_id;
            }
            if incoming.oauth.client_secret.is_some() {
                existing.oauth.client_secret = incoming.oauth.client_secret;
            }
            if incoming.oauth.project_id.is_some() {
                existing.oauth.project_id = incoming.oauth.project_id;
            }
            if token_changed
                || (access_token_refreshed
                    && matches!(
                        existing.health_status,
                        AccountHealthStatus::AuthExpired | AccountHealthStatus::ValidationRequired
                    ))
                || existing.health_status == AccountHealthStatus::Disabled
            {
                existing.disabled = false;
                existing.health_status = if incoming.health_status == AccountHealthStatus::Disabled {
                    AccountHealthStatus::Unchecked
                } else {
                    incoming.health_status
                };
                existing.health_message = incoming.health_message;
                if let Some(q) = &mut existing.quota {
                    q.last_error = None;
                    q.last_error_status = None;
                }
            }
            existing.updated_at = now.clone();
            updated += 1;
        } else {
            let mut id = generate_account_id(&incoming.email, &incoming.oauth.refresh_token);
            while pool.accounts.iter().any(|a| a.id == id) {
                id = format!("acc_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
            }
            let used_colors: Vec<String> = pool
                .accounts
                .iter()
                .filter_map(|a| {
                    a.accent_color
                        .clone()
                        .or_else(|| a.t3_binding.as_ref().map(|b| b.accent_color.clone()))
                })
                .collect();
            let auto_alias = default_account_name(
                &incoming.email,
                incoming.alias.as_deref().or(incoming.label.as_deref()),
            );
            let auto_color = random_accent_color(&used_colors);
            pool.accounts.push(AccountRecord {
                id,
                email: incoming.email,
                label: incoming.label,
                alias: Some(auto_alias),
                accent_color: Some(auto_color),
                notes: incoming.notes,
                source_format: incoming.source_format,
                source_account_id: incoming.source_account_id,
                tier: incoming.tier,
                tier_manual: matches!(
                    incoming.tier,
                    AccountTier::Ultra20 | AccountTier::Ultra5 | AccountTier::Ultra
                ),
                disabled: false,
                locked: false,
                t3_apply_locked: false,
                health_status: if incoming.health_status == AccountHealthStatus::Disabled {
                    AccountHealthStatus::Unchecked
                } else {
                    incoming.health_status
                },
                health_message: incoming.health_message,
                proxy: incoming.proxy,
                oauth: incoming.oauth,
                quota: None,
                available_models: Vec::new(),
                last_probe: None,
                t3_binding: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            });
            added += 1;
        }
    }

    (added, updated, skipped)
}

use crate::models::AccountProxyMode;

fn parse_rfc3339_utc(raw: Option<&str>) -> Option<DateTime<Utc>> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

pub fn compute_token_keepalive_status(
    acc: &AccountRecord,
    now: DateTime<Utc>,
) -> (Option<String>, Option<u64>, bool) {
    let expiry_issued = parse_rfc3339_utc(acc.oauth.expiry.as_deref()).map(|exp| {
        let ttl = acc.oauth.expires_in.unwrap_or(3600).min(86_400) as i64;
        let issued = exp - chrono::Duration::seconds(ttl);
        if issued > now {
            now
        } else {
            issued
        }
    });
    let quota_ok = acc
        .quota
        .as_ref()
        .filter(|q| q.last_error.is_none())
        .and_then(|q| parse_rfc3339_utc(Some(&q.checked_at)));
    let probe_ok = acc
        .last_probe
        .as_ref()
        .filter(|p| p.status == AccountHealthStatus::Healthy)
        .and_then(|p| parse_rfc3339_utc(Some(&p.checked_at)));
    let refreshed_at = parse_rfc3339_utc(acc.oauth.refreshed_at.as_deref());

    let last_active = [refreshed_at, quota_ok, probe_ok, expiry_issued]
        .into_iter()
        .flatten()
        .max()
        .or_else(|| parse_rfc3339_utc(Some(&acc.created_at)));

    let Some(last_active) = last_active else {
        return (None, None, false);
    };

    let idle_days = if last_active >= now {
        0
    } else {
        (now - last_active).num_days().max(0) as u64
    };
    let needs_keep_alive = !acc.disabled
        && !acc.oauth.refresh_token.trim().is_empty()
        && !matches!(
            acc.health_status,
            AccountHealthStatus::TosViolation
                | AccountHealthStatus::AuthExpired
                | AccountHealthStatus::ValidationRequired
        )
        && idle_days >= DEFAULT_TOKEN_KEEP_ALIVE_DAYS;

    (
        Some(last_active.to_rfc3339()),
        Some(idle_days),
        needs_keep_alive,
    )
}

pub fn to_account_quota_update(acc: &AccountRecord) -> AccountQuotaUpdate {
    let health_status = if acc.health_status == AccountHealthStatus::Disabled {
        AccountHealthStatus::Unchecked
    } else {
        acc.health_status
    };
    let (last_token_refresh_at, token_idle_days, needs_token_keep_alive) =
        compute_token_keepalive_status(acc, Utc::now());
    AccountQuotaUpdate {
        email: acc.email.clone(),
        tier: acc.tier,
        health_status,
        health_message: if acc.health_message.as_deref() == Some("配额查询成功") {
            None
        } else {
            acc.health_message.clone()
        },
        has_refresh_token: !acc.oauth.refresh_token.trim().is_empty(),
        has_access_token: acc.oauth.access_token.as_ref().is_some_and(|s| !s.trim().is_empty()),
        token_preview: mask_secret_preview(&acc.oauth.refresh_token),
        token_expiry: acc.oauth.expiry.clone(),
        last_token_refresh_at,
        token_idle_days,
        needs_token_keep_alive,
        quota: acc.quota.clone(),
        available_models: acc.available_models.clone(),
        updated_at: acc.updated_at.clone(),
    }
}

pub fn to_public_account(
    acc: &AccountRecord,
    settings: &AppSettings,
    live_status: T3LiveSyncStatus,
    agy_cli_active_email: Option<&str>,
) -> PublicAccount {
    let effective_proxy_display = resolve_account_proxy(&settings.global_proxy, &acc.proxy)
        .map(|r| r.mode_label)
        .unwrap_or_else(|e| format!("代理配置异常: {e}"));

    let has_oauth_client = (acc.oauth.client_id.is_some() && acc.oauth.client_secret.is_some())
        || (settings.default_oauth_client_id.is_some()
            && settings.default_oauth_client_secret.is_some());

    let accent_color = acc
        .accent_color
        .clone()
        .or_else(|| acc.t3_binding.as_ref().map(|b| b.accent_color.clone()))
        .unwrap_or_else(|| ACCENT_PALETTE[acc.email.len() % ACCENT_PALETTE.len()].to_string());

    let mut applied_targets = Vec::new();
    if live_status.injected {
        applied_targets.push(AppliedTarget {
            kind: "t3".to_string(),
            label: "T3 Code".to_string(),
            active: live_status.enabled,
            detail: live_status
                .display_name
                .clone()
                .or_else(|| live_status.instance_id.clone()),
        });
    }
    if agy_cli_active_email.is_some_and(|e| emails_match(e, &acc.email)) {
        applied_targets.push(AppliedTarget {
            kind: "agy_cli".to_string(),
            label: "agy CLI".to_string(),
            active: true,
            detail: Some("默认凭据".to_string()),
        });
    }

    let editable = !acc.locked;
    let capabilities = AccountCapabilities {
        editable,
        locked: acc.locked,
        can_edit_alias: editable,
        can_edit_email: editable,
        can_edit_proxy: editable,
        can_edit_tier: editable,
        can_sync_to_t3: true,
        can_refresh_quota: true,
        can_delete: editable,
        lock_reason: if acc.locked {
            Some("账号已锁定保护，解锁后可修改或删除".to_string())
        } else {
            None
        },
    };

    let quota_update = to_account_quota_update(acc);
    PublicAccount {
        id: acc.id.clone(),
        email: quota_update.email,
        label: acc.label.clone(),
        alias: acc.alias.clone(),
        accent_color,
        notes: acc.notes.clone(),
        source_format: acc.source_format,
        source_account_id: acc.source_account_id.clone(),
        tier: quota_update.tier,
        disabled: acc.disabled,
        health_status: quota_update.health_status,
        health_message: quota_update.health_message,
        proxy: acc.proxy.clone(),
        effective_proxy_display,
        has_refresh_token: quota_update.has_refresh_token,
        has_access_token: quota_update.has_access_token,
        has_oauth_client,
        token_preview: quota_update.token_preview,
        project_id: acc.oauth.project_id.clone(),
        token_expiry: quota_update.token_expiry,
        last_token_refresh_at: quota_update.last_token_refresh_at,
        token_idle_days: quota_update.token_idle_days,
        needs_token_keep_alive: quota_update.needs_token_keep_alive,
        quota: quota_update.quota,
        available_models: quota_update.available_models,
        last_probe: acc.last_probe.clone(),
        t3_binding: acc.t3_binding.clone(),
        t3_live_status: live_status,
        applied_targets,
        locked: acc.locked,
        t3_apply_locked: acc.t3_apply_locked,
        capabilities,
        created_at: acc.created_at.clone(),
        updated_at: quota_update.updated_at,
    }
}

pub fn to_public_settings(settings: &AppSettings) -> PublicAppSettings {
    PublicAppSettings {
        data_dir: settings.data_dir.clone(),
        agy_binary_path: settings.agy_binary_path.clone(),
        t3_dir: settings.t3_dir.clone(),
        stagger_delay_ms: settings.stagger_delay_ms,
        quota_concurrency: settings.quota_concurrency,
        probe_concurrency: settings.probe_concurrency,
        auto_refresh_on_enter: settings.auto_refresh_on_enter,
        auto_refresh_interval_minutes: settings.auto_refresh_interval_minutes,
        close_to_tray: settings.close_to_tray,
        toggle_shortcut: settings.toggle_shortcut.clone(),
        auto_resolve_shortcut_conflict: settings.auto_resolve_shortcut_conflict,
        t3_apply: settings.t3_apply.clone(),
        global_proxy: settings.global_proxy.clone(),
        saved_proxies: settings.saved_proxies.clone(),
        default_oauth_client_id: settings.default_oauth_client_id.clone(),
        has_default_oauth_client_secret: settings
            .default_oauth_client_secret
            .as_ref()
            .is_some_and(|s| !s.trim().is_empty()),
        default_oauth_client_secret_preview: settings
            .default_oauth_client_secret
            .as_deref()
            .map(mask_secret_preview)
            .filter(|s| !s.is_empty()),
        web_server: settings.web_server.clone(),
    }
}

pub fn update_account_proxy(acc: &mut AccountRecord, proxy: AccountProxyConfig) {
    acc.proxy = proxy;
    acc.updated_at = Utc::now().to_rfc3339();
}

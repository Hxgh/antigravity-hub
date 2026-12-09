use serde::{Deserialize, Serialize};

pub const DEFAULT_NO_PROXY: &str = "localhost,127.0.0.1,::1";
pub const DEFAULT_STAGGER_DELAY_MS: u64 = 500;
pub const DEFAULT_QUOTA_CONCURRENCY: usize = 3;
pub const QUOTA_CONCURRENCY_RANGE: std::ops::RangeInclusive<usize> = 1..=8;
pub const DEFAULT_PROBE_CONCURRENCY: usize = 3;
pub const PROBE_CONCURRENCY_RANGE: std::ops::RangeInclusive<usize> = 1..=6;
pub const DEFAULT_AUTO_REFRESH_INTERVAL_MINUTES: u64 = 15;
pub const AUTO_REFRESH_INTERVAL_MINUTES_RANGE: std::ops::RangeInclusive<u64> = 1..=1440;
pub const DEFAULT_PROBE_MODEL: &str = "gemini-4-hydrogen";
pub const DEFAULT_PROBE_PROMPT: &str = "Reply exactly: OK";
pub const DEFAULT_TOKEN_KEEP_ALIVE_DAYS: u64 = 30;
pub const DEFAULT_TOGGLE_SHORTCUT: &str = "CommandOrControl+Option+A";
pub const FALLBACK_TOGGLE_SHORTCUTS: &[&str] = &[
    "CommandOrControl+Option+A",
    "CommandOrControl+Shift+A",
    "Control+Option+A",
    "CommandOrControl+Option+H",
    "CommandOrControl+Shift+H",
    "Control+Option+Space",
    "Option+Shift+A",
    "Control+Shift+A",
];

/// Normalizes variant suffixes (`-xhigh`, `-high`, `-medium`, `-low`, `-thinking`) to a canonical base model slug.
pub fn base_model_slug(id: &str) -> String {
    let mut slug = id.trim().to_string();
    for suffix in ["-xhigh", "-high", "-medium", "-low"] {
        if let Some(stripped) = slug.strip_suffix(suffix) {
            slug = stripped.to_string();
            break;
        }
    }
    if let Some(stripped) = slug.strip_suffix("-thinking") {
        slug = stripped.to_string();
    }
    slug
}

/// Counts distinct base models after collapsing thinking/effort variants (`-low`, `-medium`, `-high`, `-xhigh`, `-thinking`).
pub fn distinct_model_count(models: &[AccountModelInfo]) -> usize {
    let mut slugs = std::collections::HashSet::new();
    for model in models {
        let slug = base_model_slug(&model.id).to_ascii_lowercase();
        if !slug.is_empty() {
            slugs.insert(slug);
        }
    }
    slugs.len()
}

pub const ACCENT_PALETTE: &[&str] = &[
    "#3B82F6", // Azure
    "#6366F1", // Indigo
    "#8B5CF6", // Violet
    "#A855F7", // Purple
    "#D946EF", // Fuchsia
    "#EC4899", // Pink
    "#FB7185", // Coral Rose
    "#0EA5E9", // Sky
    "#06B6D4", // Cyan
    "#14B8A6", // Teal
    "#2DD4BF", // Mint
    "#84CC16", // Lime
    "#65A30D", // Olive Lime
    "#F97316", // Tangerine
    "#FB923C", // Peach
    "#2563EB", // Cobalt
    "#4F46E5", // Royal
    "#7C3AED", // Amethyst
    "#C026D3", // Orchid
    "#DB2777", // Berry
    "#0284C7", // Cerulean
    "#0891B2", // Lagoon
    "#0D9488", // Seafoam
    "#EAB308", // Marigold
    "#EA580C", // Persimmon
    "#818CF8", // Periwinkle
    "#38BDF8", // Glacier
    "#F472B6", // Flamingo
];

/// Canonical comparison key for account emails.
/// Gmail and Googlemail ignore dots in the local-part and share the same mailbox domain,
/// whereas all other providers keep exact local-part matching.
pub fn canonical_email_key(email: &str) -> String {
    let trimmed = email.trim().to_ascii_lowercase();
    let Some((local, domain)) = trimmed.rsplit_once('@') else {
        return trimmed;
    };
    if domain == "gmail.com" || domain == "googlemail.com" {
        let nodot: String = local.chars().filter(|&ch| ch != '.').collect();
        return format!("{nodot}@gmail.com");
    }
    trimmed
}

pub fn emails_match(a: &str, b: &str) -> bool {
    let ka = canonical_email_key(a);
    let kb = canonical_email_key(b);
    !ka.is_empty() && ka == kb
}

pub fn default_account_name(email: &str, preferred: Option<&str>) -> String {
    if let Some(p) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        return p.to_string();
    }
    let local = email.split('@').next().unwrap_or(email).trim();
    if local.is_empty() {
        "Antigravity".to_string()
    } else {
        local.to_string()
    }
}

pub fn random_accent_color(used: &[String]) -> String {
    let available: Vec<&str> = ACCENT_PALETTE
        .iter()
        .copied()
        .filter(|c| !used.iter().any(|u| u.eq_ignore_ascii_case(c)))
        .collect();
    let pool = if available.is_empty() {
        ACCENT_PALETTE
    } else {
        &available[..]
    };
    let rand_byte = uuid::Uuid::new_v4().as_bytes()[0] as usize;
    pool[rand_byte % pool.len()].to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceFormat {
    Cpa,
    Cockpit,
    Sub2api,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Cpa,
    Cockpit,
    Sub2api,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountTier {
    #[serde(rename = "ultra20")]
    Ultra20,
    #[serde(rename = "ultra5")]
    Ultra5,
    Ultra,
    Pro,
    Free,
    Unknown,
    Jio,
}

impl AccountTier {
    pub(crate) fn from_plan_label(label: &str) -> Option<Self> {
        let normalized = label
            .trim()
            .to_ascii_lowercase()
            .replace(['_', '-'], " ")
            .replace('×', "x");
        let words: Vec<_> = normalized.split_whitespace().collect();
        let words = match words.as_slice() {
            ["google", "ai", rest @ ..] | ["google", "one", "ai", rest @ ..] => rest,
            other => other,
        };
        match words {
            ["free"] | ["free", "tier"] => Some(Self::Free),
            ["pro"] | ["pro", "tier"] => Some(Self::Pro),
            ["ultra20"] | ["ultra20x"] | ["ultra", "20" | "20x"] => Some(Self::Ultra20),
            ["ultra5"] | ["ultra5x"] | ["ultra", "5" | "5x"] => Some(Self::Ultra5),
            ["ultra"] | ["ultra", "tier"] => Some(Self::Ultra),
            ["jio"] | ["jio", "tier"] => Some(Self::Jio),
            _ => None,
        }
    }
}

pub const DEFAULT_T3_APPLY_MIN_QUOTA_PERCENT: u8 = 20;

fn default_t3_apply_min_quota_percent() -> u8 {
    DEFAULT_T3_APPLY_MIN_QUOTA_PERCENT
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum T3ApplyStrategy {
    HighestRemaining,
    SoonestReset,
    LowestRemaining,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct T3ApplySettings {
    pub limit: usize,
    pub strategy: T3ApplyStrategy,
    #[serde(default = "default_t3_apply_min_quota_percent")]
    pub min_quota_percent: u8,
}

impl Default for T3ApplySettings {
    fn default() -> Self {
        Self {
            limit: 3,
            strategy: T3ApplyStrategy::HighestRemaining,
            min_quota_percent: DEFAULT_T3_APPLY_MIN_QUOTA_PERCENT,
        }
    }
}

impl T3ApplySettings {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=20).contains(&self.limit) {
            return Err("T3 Code 应用数量必须在 1 到 20 之间".to_string());
        }
        if self.min_quota_percent > 100 {
            return Err("T3 Code 最低可用余量门槛必须在 0% 到 100% 之间".to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountModelInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedTarget {
    pub kind: String,
    pub label: String,
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountCapabilities {
    pub editable: bool,
    pub locked: bool,
    pub can_edit_alias: bool,
    pub can_edit_email: bool,
    pub can_edit_proxy: bool,
    pub can_edit_tier: bool,
    pub can_sync_to_t3: bool,
    pub can_refresh_quota: bool,
    pub can_delete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountHealthStatus {
    Unchecked,
    Healthy,
    TosViolation,
    ValidationRequired,
    AuthExpired,
    RateLimited,
    ProxyError,
    Disabled,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountProxyMode {
    Inherit,
    Custom,
    Direct,
}

impl Default for AccountProxyMode {
    fn default() -> Self {
        Self::Inherit
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountProxyConfig {
    #[serde(default)]
    pub mode: AccountProxyMode,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub no_proxy: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalProxySettings {
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default = "default_no_proxy")]
    pub no_proxy: String,
}

fn default_no_proxy() -> String {
    DEFAULT_NO_PROXY.to_string()
}

impl Default for GlobalProxySettings {
    fn default() -> Self {
        Self {
            proxy_url: String::new(),
            no_proxy: DEFAULT_NO_PROXY.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OAuthMaterial {
    pub refresh_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refreshed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaBucket {
    pub id: String,
    pub name: String,
    pub window: String,
    pub remaining_fraction: f64,
    pub remaining_percent: f64,
    pub used_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaGroup {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub buckets: Vec<QuotaBucket>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaSnapshot {
    pub checked_at: String,
    pub groups: Vec<QuotaGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_summary: Option<String>,
    // The serialized key is retained for compatibility. New snapshots only store explicit plans.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inferred_tier: Option<AccountTier>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error_status: Option<AccountHealthStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    pub checked_at: String,
    pub status: AccountHealthStatus,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    pub message: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3Binding {
    pub instance_id: String,
    pub display_name: String,
    pub accent_color: String,
    pub enabled: bool,
    // Restore the instance only if the pool switch paused it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resume_on_pool_enable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRecord {
    pub id: String,
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub source_format: SourceFormat,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_account_id: Option<String>,
    pub tier: AccountTier,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tier_manual: bool,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub t3_apply_locked: bool,
    pub health_status: AccountHealthStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_message: Option<String>,
    #[serde(default)]
    pub proxy: AccountProxyConfig,
    pub oauth: OAuthMaterial,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota: Option<QuotaSnapshot>,
    #[serde(default)]
    pub available_models: Vec<AccountModelInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_probe: Option<ProbeResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t3_binding: Option<T3Binding>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3LiveSyncStatus {
    pub injected: bool,
    pub enabled: bool,
    pub instance_id: Option<String>,
    pub display_name: Option<String>,
    pub accent_color: Option<String>,
    pub sandbox_exists: bool,
    pub cache_exists: bool,
    pub drift_detected: bool,
    #[serde(default)]
    pub models: Vec<AccountModelInfo>,
    #[serde(default)]
    pub hidden_models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicAccount {
    pub id: String,
    pub email: String,
    pub label: Option<String>,
    pub alias: Option<String>,
    pub accent_color: String,
    pub notes: Option<String>,
    pub source_format: SourceFormat,
    pub source_account_id: Option<String>,
    pub tier: AccountTier,
    pub disabled: bool,
    pub health_status: AccountHealthStatus,
    pub health_message: Option<String>,
    pub proxy: AccountProxyConfig,
    pub effective_proxy_display: String,
    pub has_refresh_token: bool,
    pub has_access_token: bool,
    pub has_oauth_client: bool,
    pub token_preview: String,
    pub project_id: Option<String>,
    pub token_expiry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_token_refresh_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_idle_days: Option<u64>,
    #[serde(default)]
    pub needs_token_keep_alive: bool,
    pub quota: Option<QuotaSnapshot>,
    pub available_models: Vec<AccountModelInfo>,
    pub last_probe: Option<ProbeResult>,
    pub t3_binding: Option<T3Binding>,
    pub t3_live_status: T3LiveSyncStatus,
    pub applied_targets: Vec<AppliedTarget>,
    pub locked: bool,
    #[serde(default)]
    pub t3_apply_locked: bool,
    pub capabilities: AccountCapabilities,
    pub created_at: String,
    pub updated_at: String,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebServerConfig {
    #[serde(default = "default_true")]
    pub auto_start: bool,
    #[serde(default = "default_true")]
    pub allow_lan: bool,
    #[serde(default)]
    pub bind_host: String,
    #[serde(default = "default_web_port")]
    pub port: u16,
    #[serde(default = "default_true")]
    pub require_auth: bool,
}

fn default_web_port() -> u16 {
    2520
}

pub fn generate_device_key() -> String {
    let part1 = uuid::Uuid::new_v4().simple().to_string();
    let part2 = uuid::Uuid::new_v4().simple().to_string();
    format!("ahd_{part1}{}", &part2[..8])
}

impl Default for WebServerConfig {
    fn default() -> Self {
        Self {
            auto_start: true,
            allow_lan: true,
            bind_host: "0.0.0.0".to_string(),
            port: default_web_port(),
            require_auth: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCookieSession {
    pub token_hash: String,
    pub created_at: String,
    pub last_seen_at: String,
    #[serde(default)]
    pub remote_ip: String,
    #[serde(default)]
    pub user_agent: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceAuthRecord {
    pub device_id: String,
    pub device_name: String,
    #[serde(default)]
    pub auto_named: bool,
    #[serde(default)]
    pub key_hash: String,
    #[serde(default)]
    pub key_preview: String,
    #[serde(default)]
    pub sessions: Vec<DeviceCookieSession>,
    #[serde(default)]
    pub remote_ip: String,
    #[serde(default)]
    pub user_agent: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizedDeviceInfo {
    pub device_id: String,
    pub device_name: String,
    pub key_preview: String,
    pub has_key: bool,
    pub active_sessions: usize,
    pub remote_ip: String,
    pub user_agent: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<String>,
    pub is_current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebServerStatus {
    pub running: bool,
    pub auto_start: bool,
    pub allow_lan: bool,
    pub bind_host: String,
    pub port: u16,
    pub require_auth: bool,
    pub lan_ip: Option<String>,
    pub local_url: Option<String>,
    pub lan_url: Option<String>,
    pub devices: Vec<AuthorizedDeviceInfo>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedWebDeviceResult {
    pub device: AuthorizedDeviceInfo,
    pub device_key: String,
    pub status: WebServerStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub data_dir: String,
    pub agy_binary_path: String,
    pub t3_dir: String,
    pub stagger_delay_ms: u64,
    #[serde(default = "default_quota_concurrency")]
    pub quota_concurrency: usize,
    #[serde(default = "default_probe_concurrency")]
    pub probe_concurrency: usize,
    #[serde(default = "default_true")]
    pub auto_refresh_on_enter: bool,
    #[serde(default = "default_auto_refresh_interval_minutes")]
    pub auto_refresh_interval_minutes: u64,
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    #[serde(default = "default_toggle_shortcut")]
    pub toggle_shortcut: Option<String>,
    #[serde(default = "default_true")]
    pub auto_resolve_shortcut_conflict: bool,
    #[serde(default)]
    pub t3_apply: T3ApplySettings,
    pub global_proxy: GlobalProxySettings,
    #[serde(default)]
    pub saved_proxies: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_oauth_client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_oauth_client_secret: Option<String>,
    #[serde(default)]
    pub web_server: WebServerConfig,
}

fn default_toggle_shortcut() -> Option<String> {
    Some(DEFAULT_TOGGLE_SHORTCUT.to_string())
}

fn default_auto_refresh_interval_minutes() -> u64 {
    DEFAULT_AUTO_REFRESH_INTERVAL_MINUTES
}

fn default_quota_concurrency() -> usize {
    DEFAULT_QUOTA_CONCURRENCY
}

fn default_probe_concurrency() -> usize {
    DEFAULT_PROBE_CONCURRENCY
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicAppSettings {
    pub data_dir: String,
    pub agy_binary_path: String,
    pub t3_dir: String,
    pub stagger_delay_ms: u64,
    #[serde(default = "default_quota_concurrency")]
    pub quota_concurrency: usize,
    #[serde(default = "default_probe_concurrency")]
    pub probe_concurrency: usize,
    pub auto_refresh_on_enter: bool,
    pub auto_refresh_interval_minutes: u64,
    pub close_to_tray: bool,
    #[serde(default = "default_toggle_shortcut")]
    pub toggle_shortcut: Option<String>,
    #[serde(default = "default_true")]
    pub auto_resolve_shortcut_conflict: bool,
    #[serde(default)]
    pub t3_apply: T3ApplySettings,
    pub global_proxy: GlobalProxySettings,
    pub saved_proxies: Vec<String>,
    pub default_oauth_client_id: Option<String>,
    pub has_default_oauth_client_secret: bool,
    pub default_oauth_client_secret_preview: Option<String>,
    pub web_server: WebServerConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutCheckResult {
    pub input: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalized: Option<String>,
    pub valid: bool,
    pub available: bool,
    pub conflict: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_shortcut: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ToggleShortcutStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_shortcut: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_shortcut: Option<String>,
    pub enabled: bool,
    pub registered: bool,
    pub auto_resolve_conflict: bool,
    pub paused: bool,
    pub conflict: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_shortcut: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_from_shortcut: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3InstanceSummary {
    pub instance_id: String,
    pub display_name: String,
    pub accent_color: Option<String>,
    pub enabled: bool,
    pub sandbox_hash: String,
    pub sandbox_exists: bool,
    pub cache_exists: bool,
    pub sandbox_email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_email: Option<String>,
    pub linked_account_id: Option<String>,
    pub proxy_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentStatus {
    pub agy_detected: bool,
    pub agy_path: String,
    pub agy_version: Option<String>,
    pub agy_cli_active_email: Option<String>,
    pub t3_dir: String,
    pub t3_dir_exists: bool,
    pub t3_settings_exists: bool,
    pub t3_sandboxes_dir_exists: bool,
    pub t3_caches_dir_exists: bool,
    pub t3_enabled_antigravity_count: usize,
    pub t3_total_antigravity_count: usize,
    pub t3_polling_warning: bool,
    pub t3_instances: Vec<T3InstanceSummary>,
    pub data_dir: String,
    pub accent_palette: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DedupeStrategy {
    Merge,
    Skip,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreviewItem {
    pub email: String,
    pub label: Option<String>,
    pub alias: Option<String>,
    pub source_format: SourceFormat,
    pub tier: AccountTier,
    pub disabled: bool,
    pub has_refresh_token: bool,
    pub has_access_token: bool,
    pub has_oauth_client: bool,
    pub token_preview: String,
    pub already_exists: bool,
    pub existing_account_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreviewResult {
    pub detected_format: SourceFormat,
    pub items: Vec<ImportPreviewItem>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportApplyResult {
    pub detected_format: SourceFormat,
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
    pub warnings: Vec<String>,
    pub accounts: Vec<PublicAccount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub format: ExportFormat,
    pub include_secrets: bool,
    pub account_count: usize,
    pub json: String,
    pub suggested_filename: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchRefreshItemResult {
    pub account_id: String,
    pub email: String,
    pub success: bool,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchRefreshResult {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    pub results: Vec<BatchRefreshItemResult>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "lowercase")]
pub enum BatchRefreshFrame {
    Progress(Box<BatchRefreshProgressEvent>),
    Result(BatchRefreshResult),
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchRefreshProgressEvent {
    pub current: usize,
    pub total: usize,
    pub account_id: String,
    #[serde(flatten)]
    pub state: BatchRefreshState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum BatchRefreshState {
    Queued,
    Running { phase: QuotaRefreshPhase },
    Done { account: AccountQuotaUpdate },
    Error {
        #[serde(skip_serializing_if = "Option::is_none")]
        account: Option<AccountQuotaUpdate>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuotaRefreshPhase {
    Usage,
    Models,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuotaJobScope {
    Single,
    Selected,
    All,
    Enter,
    #[serde(rename = "keep_alive")]
    KeepAlive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuotaAccountProgressStatus {
    Queued,
    Usage,
    Models,
    Done,
    Error,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaJobSnapshot {
    pub job_id: u64,
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<QuotaJobScope>,
    pub current: usize,
    pub total: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_phase: Option<QuotaRefreshPhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<u64>,
    #[serde(default)]
    pub elapsed_ms: u64,
    pub statuses: std::collections::HashMap<String, QuotaAccountProgressStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProbeAccountProgressStatus {
    Queued,
    Probing,
    Done,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeJobItemResult {
    pub account_id: String,
    pub email: String,
    pub status: AccountHealthStatus,
    pub latency_ms: u64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeBatchResult {
    pub model: String,
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub elapsed_ms: u64,
    pub results: Vec<ProbeJobItemResult>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeJobSnapshot {
    pub job_id: u64,
    pub running: bool,
    pub model: String,
    pub current: usize,
    pub total: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<u64>,
    #[serde(default)]
    pub elapsed_ms: u64,
    pub statuses: std::collections::HashMap<String, ProbeAccountProgressStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_result: Option<ProbeBatchResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartProbeBatchResult {
    pub started: bool,
    pub attached: bool,
    pub job: ProbeJobSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeProgressPayload {
    pub job_id: u64,
    pub model: String,
    pub current: usize,
    pub total: usize,
    pub account_id: String,
    pub status: ProbeAccountProgressStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<ProbeResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<PublicAccount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeCompletedPayload {
    pub job_id: u64,
    pub result: ProbeBatchResult,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeFailedPayload {
    pub job_id: u64,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartQuotaRefreshResult {
    pub started: bool,
    pub attached: bool,
    pub job: QuotaJobSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaProgressPayload {
    pub job_id: u64,
    pub scope: QuotaJobScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    #[serde(flatten)]
    pub progress: BatchRefreshProgressEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaCompletedPayload {
    pub job_id: u64,
    pub scope: QuotaJobScope,
    pub result: BatchRefreshResult,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaFailedPayload {
    pub job_id: u64,
    pub scope: QuotaJobScope,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateChangedPayload {
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum HubEvent {
    QuotaStarted(QuotaJobSnapshot),
    QuotaProgress(QuotaProgressPayload),
    QuotaCompleted(QuotaCompletedPayload),
    QuotaFailed(QuotaFailedPayload),
    ProbeStarted(ProbeJobSnapshot),
    ProbeProgress(Box<ProbeProgressPayload>),
    ProbeCompleted(ProbeCompletedPayload),
    ProbeFailed(ProbeFailedPayload),
    StateChanged(StateChangedPayload),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountQuotaUpdate {
    pub email: String,
    pub tier: AccountTier,
    pub health_status: AccountHealthStatus,
    pub health_message: Option<String>,
    pub has_refresh_token: bool,
    pub has_access_token: bool,
    pub token_preview: String,
    pub token_expiry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_token_refresh_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_idle_days: Option<u64>,
    #[serde(default)]
    pub needs_token_keep_alive: bool,
    pub quota: Option<QuotaSnapshot>,
    pub available_models: Vec<AccountModelInfo>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3SyncResponse {
    pub account: PublicAccount,
    pub backup_path: String,
    pub sandbox_dir: String,
    pub cache_path: String,
    pub cache_synced: bool,
    pub cache_notice: String,
    pub enabled_count: usize,
    pub polling_warning: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3ToggleResponse {
    pub backup_path: String,
    pub enabled_count: usize,
    pub polling_warning: bool,
}

impl T3ToggleResponse {
    pub fn new(backup_path: String, enabled_count: usize) -> Self {
        Self {
            backup_path,
            enabled_count,
            polling_warning: enabled_count > 3,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RtResolveResult {
    pub resolved: bool,
    pub email: Option<String>,
    pub suggested_alias: Option<String>,
    #[serde(default)]
    pub already_exists: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_account_id: Option<String>,
    pub tier: AccountTier,
    pub health_status: AccountHealthStatus,
    pub quota: Option<QuotaSnapshot>,
    pub available_models: Vec<AccountModelInfo>,
    pub access_token: Option<String>,
    pub expiry: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialLoginStartResult {
    pub session_id: String,
    pub auth_url: String,
    pub mode: String,
    pub expected_email: Option<String>,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfficialLoginCompleteResult {
    pub mode: String,
    pub outcome: String,
    pub account: PublicAccount,
    pub t3_resynced: bool,
    pub cli_default_updated: bool,
}

pub fn mask_secret_preview(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "*".repeat(chars.len());
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars.iter().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{prefix}...{suffix}")
}

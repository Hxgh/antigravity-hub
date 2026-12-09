use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::models::{
    AccountHealthStatus, AccountProxyConfig, AccountTier, DedupeStrategy, EnvironmentStatus,
    GlobalProxySettings, HubEvent, ProbeAccountProgressStatus, ProbeJobSnapshot, PublicAccount,
    PublicAppSettings, QuotaAccountProgressStatus, QuotaJobSnapshot, T3ApplySettings,
    WebServerConfig, WebServerStatus,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDefaultsFromT3Result {
    pub settings: PublicAppSettings,
    pub discovered_proxy_url: Option<String>,
    pub discovered_no_proxy: Option<String>,
    pub discovered_binary_path: Option<String>,
    pub discovered_oauth_client: bool,
    pub source_instance_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchAccountActionResult {
    pub affected: usize,
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3ApplyQuotaBucketSummary {
    pub group_name: String,
    pub window: String,
    pub remaining_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_time: Option<String>,
}

fn default_unknown_tier() -> AccountTier {
    AccountTier::Unknown
}

fn default_unchecked_health() -> AccountHealthStatus {
    AccountHealthStatus::Unchecked
}

fn default_min_quota_percent() -> u8 {
    crate::models::DEFAULT_T3_APPLY_MIN_QUOTA_PERCENT
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3ApplyAccount {
    pub id: String,
    pub email: String,
    #[serde(default = "default_unknown_tier")]
    pub tier: AccountTier,
    #[serde(default = "default_unchecked_health")]
    pub health_status: AccountHealthStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_band: Option<String>,
    #[serde(default)]
    pub quota_stale_reset: bool,
    #[serde(default)]
    pub currently_enabled: bool,
    #[serde(default)]
    pub currently_linked: bool,
    #[serde(default)]
    pub t3_apply_locked: bool,
    #[serde(default)]
    pub is_cli_default: bool,
    #[serde(default)]
    pub group_count: usize,
    #[serde(default)]
    pub model_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_checked_at: Option<String>,
    #[serde(default)]
    pub quota_buckets: Vec<T3ApplyQuotaBucketSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct T3ApplyPlan {
    pub enable: Vec<T3ApplyAccount>,
    pub remove: Vec<T3ApplyAccount>,
    pub locked: Vec<T3ApplyAccount>,
    pub selected: Vec<T3ApplyAccount>,
    #[serde(default)]
    pub standby: Vec<T3ApplyAccount>,
    pub active_locked_count: usize,
    #[serde(default = "default_min_quota_percent")]
    pub min_quota_percent: u8,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct T3ApplyResult {
    pub enabled_count: usize,
    pub removed_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardSnapshot {
    pub settings: PublicAppSettings,
    pub environment: EnvironmentStatus,
    pub accounts: Vec<PublicAccount>,
    pub web_server: WebServerStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_job: Option<QuotaJobSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_job: Option<ProbeJobSnapshot>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub active_single_quotas: HashMap<String, QuotaAccountProgressStatus>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub active_single_probes: HashMap<String, ProbeAccountProgressStatus>,
    #[serde(default)]
    pub common_probe_model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatusResult {
    pub authenticated: bool,
    pub requires_auth: bool,
    pub device_name: Option<String>,
    pub device_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthLoginResult {
    pub session_token: String,
    pub device_id: String,
    pub device_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebPairingResult {
    pub ticket: String,
    pub expires_in_seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliSyncResponse {
    pub target_path: String,
    pub backup_path: Option<String>,
    pub email: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettingsInput {
    pub data_dir: Option<String>,
    pub agy_binary_path: Option<String>,
    pub t3_dir: Option<String>,
    pub stagger_delay_ms: Option<u64>,
    pub quota_concurrency: Option<usize>,
    pub probe_concurrency: Option<usize>,
    pub auto_refresh_on_enter: Option<bool>,
    pub auto_refresh_interval_minutes: Option<u64>,
    pub close_to_tray: Option<bool>,
    pub toggle_shortcut: Option<String>,
    pub auto_resolve_shortcut_conflict: Option<bool>,
    pub t3_apply: Option<T3ApplySettings>,
    pub global_proxy: Option<GlobalProxySettings>,
    pub saved_proxies: Option<Vec<String>>,
    pub default_oauth_client_id: Option<String>,
    pub default_oauth_client_secret: Option<String>,
    pub clear_default_oauth_client_secret: Option<bool>,
    pub web_server: Option<WebServerConfig>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAccountInput {
    pub id: String,
    pub email: Option<String>,
    pub alias: Option<String>,
    pub accent_color: Option<String>,
    pub label: Option<String>,
    pub notes: Option<String>,
    pub tier: Option<AccountTier>,
    pub disabled: Option<bool>,
    pub locked: Option<bool>,
    pub t3_apply_locked: Option<bool>,
    pub proxy: Option<AccountProxyConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddManualAccountInput {
    pub email: Option<String>,
    pub alias: Option<String>,
    pub accent_color: Option<String>,
    pub refresh_token: String,
    pub access_token: Option<String>,
    pub proxy: Option<AccountProxyConfig>,
    pub tier: Option<AccountTier>,
    pub locked: Option<bool>,
    pub notes: Option<String>,
    pub sync_to_t3: Option<bool>,
    #[serde(default)]
    pub on_duplicate: Option<DedupeStrategy>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveRtInput {
    pub refresh_token: String,
    pub proxy: Option<AccountProxyConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartOfficialLoginInput {
    pub account_id: Option<String>,
    pub proxy: Option<AccountProxyConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompleteOfficialLoginInput {
    pub session_id: String,
    pub callback_input: String,
    pub alias: Option<String>,
    pub accent_color: Option<String>,
    pub notes: Option<String>,
    pub locked: Option<bool>,
    pub sync_to_t3: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelOfficialLoginInput {
    pub session_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncT3Request {
    pub account_id: String,
    pub instance_id: Option<String>,
    pub display_name: String,
    pub accent_color: String,
    pub enabled: bool,
    pub sync_cache: bool,
    #[serde(default)]
    pub hidden_models: Option<Vec<String>>,
}

pub type SettingsUpdatedHook = Arc<dyn Fn(&PublicAppSettings) + Send + Sync>;
pub type HubEventHook = Arc<dyn Fn(&HubEvent) + Send + Sync>;

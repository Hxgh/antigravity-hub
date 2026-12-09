mod accounts;
pub mod error;
mod job_runner;
mod login;
mod probe;
mod quota;
mod t3;
pub mod types;
mod web_auth;

pub use error::ServiceError;
pub use types::*;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

use chrono::Utc;
use tokio::sync::{broadcast, Mutex};

use crate::agy_runner::{detect_agy_version, resolve_common_probe_model};
use crate::models::{
    AccountProxyConfig, AccountProxyMode, AccountRecord, AppSettings, BatchRefreshProgressEvent,
    EnvironmentStatus, GlobalProxySettings, HubEvent, ProbeAccountProgressStatus,
    ProbeJobSnapshot, PublicAccount, PublicAppSettings, QuotaAccountProgressStatus,
    QuotaJobScope, QuotaJobSnapshot, QuotaProgressPayload, StateChangedPayload, ACCENT_PALETTE,
    DEFAULT_PROBE_MODEL,
};
use crate::proxy::{normalize_no_proxy, normalize_proxy_url};
use crate::store::{
    default_data_dir, load_or_init_settings, load_pool, save_pool, save_settings,
    to_public_account, to_public_settings, PoolFile,
};
use crate::t3_sync::{
    compute_live_status_for_account, default_display_name, discover_local_oauth_client_from_t3,
    discover_t3_base_config, inspect_t3_instances, read_active_agy_cli_email,
    reconcile_pool_oauth_with_targets, sync_account_to_t3, t3_caches_dir,
    t3_providers_antigravity_dir, t3_settings_path, toggle_t3_instance_enabled, SyncT3Input,
};
use crate::web_server::{AssetResolverFn, SessionStore, WebServerManager};

use self::job_runner::{compute_elapsed_ms, ActiveSandboxOp};
use self::login::ActiveOfficialLoginSession;

#[derive(Clone)]
struct CachedResolvedRt {
    resolved_at: chrono::DateTime<Utc>,
    proxy: AccountProxyConfig,
    record: AccountRecord,
}

#[derive(Clone)]
pub struct AppService {
    data_dir: Arc<Mutex<PathBuf>>,
    cli_home: Option<PathBuf>,
    op_lock: Arc<Mutex<()>>,
    quota_run_lock: Arc<Mutex<()>>,
    active_sandbox_ops: Arc<std::sync::Mutex<HashMap<String, ActiveSandboxOp>>>,
    single_quota_statuses: Arc<std::sync::Mutex<HashMap<String, (u64, QuotaAccountProgressStatus)>>>,
    quota_job: Arc<std::sync::Mutex<QuotaJobSnapshot>>,
    probe_run_lock: Arc<Mutex<()>>,
    single_probe_statuses: Arc<std::sync::Mutex<HashMap<String, (u64, ProbeAccountProgressStatus)>>>,
    probe_job: Arc<std::sync::Mutex<ProbeJobSnapshot>>,
    next_job_id: Arc<AtomicU64>,
    events_tx: broadcast::Sender<HubEvent>,
    hub_event_hook: Arc<std::sync::Mutex<Option<HubEventHook>>>,
    web_auth_lock: Arc<Mutex<()>>,
    login_sessions: Arc<Mutex<HashMap<String, ActiveOfficialLoginSession>>>,
    resolved_rt_cache: Arc<Mutex<HashMap<String, CachedResolvedRt>>>,
    pub sessions: Arc<SessionStore>,
    pub web_manager: Arc<WebServerManager>,
    settings_hook: Arc<std::sync::Mutex<Option<SettingsUpdatedHook>>>,
}

impl AppService {
    pub fn new(initial_data_dir: Option<PathBuf>) -> Self {
        let dir = initial_data_dir.unwrap_or_else(default_data_dir);
        let sessions = Arc::new(SessionStore::new(dir.clone()));
        let (events_tx, _) = broadcast::channel(256);
        Self {
            data_dir: Arc::new(Mutex::new(dir)),
            cli_home: None,
            op_lock: Arc::new(Mutex::new(())),
            quota_run_lock: Arc::new(Mutex::new(())),
            active_sandbox_ops: Arc::new(std::sync::Mutex::new(HashMap::new())),
            single_quota_statuses: Arc::new(std::sync::Mutex::new(HashMap::new())),
            quota_job: Arc::new(std::sync::Mutex::new(QuotaJobSnapshot::default())),
            probe_run_lock: Arc::new(Mutex::new(())),
            single_probe_statuses: Arc::new(std::sync::Mutex::new(HashMap::new())),
            probe_job: Arc::new(std::sync::Mutex::new(ProbeJobSnapshot::default())),
            next_job_id: Arc::new(AtomicU64::new(0)),
            events_tx,
            hub_event_hook: Arc::new(std::sync::Mutex::new(None)),
            web_auth_lock: Arc::new(Mutex::new(())),
            login_sessions: Arc::new(Mutex::new(HashMap::new())),
            resolved_rt_cache: Arc::new(Mutex::new(HashMap::new())),
            sessions,
            web_manager: Arc::new(WebServerManager::new()),
            settings_hook: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    pub fn with_cli_home(mut self, cli_home: PathBuf) -> Self {
        self.cli_home = Some(cli_home);
        self
    }

    pub fn set_settings_updated_hook(&self, hook: SettingsUpdatedHook) {
        if let Ok(mut guard) = self.settings_hook.lock() {
            *guard = Some(hook);
        }
    }

    pub fn set_hub_event_hook(&self, hook: HubEventHook) {
        if let Ok(mut guard) = self.hub_event_hook.lock() {
            *guard = Some(hook);
        }
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<HubEvent> {
        self.events_tx.subscribe()
    }

    pub fn current_quota_job(&self) -> QuotaJobSnapshot {
        self.quota_job
            .lock()
            .map(|guard| {
                let mut snap = guard.clone();
                snap.elapsed_ms = compute_elapsed_ms(snap.started_at_ms, snap.finished_at_ms);
                snap
            })
            .unwrap_or_default()
    }

    pub fn current_probe_job(&self) -> ProbeJobSnapshot {
        self.probe_job
            .lock()
            .map(|guard| {
                let mut snap = guard.clone();
                snap.elapsed_ms = compute_elapsed_ms(snap.started_at_ms, snap.finished_at_ms);
                snap
            })
            .unwrap_or_default()
    }

    pub fn active_single_quotas(&self) -> HashMap<String, QuotaAccountProgressStatus> {
        self.single_quota_statuses
            .lock()
            .map(|guard| {
                guard
                    .iter()
                    .map(|(id, (_, status))| (id.clone(), *status))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn active_single_probes(&self) -> HashMap<String, ProbeAccountProgressStatus> {
        self.single_probe_statuses
            .lock()
            .map(|guard| {
                guard
                    .iter()
                    .map(|(id, (_, status))| (id.clone(), *status))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn emit_hub_event(&self, event: HubEvent) {
        let _ = self.events_tx.send(event.clone());
        if let Ok(guard) = self.hub_event_hook.lock() {
            if let Some(hook) = guard.as_ref() {
                hook(&event);
            }
        }
    }

    fn emit_quota_progress(
        &self,
        job_id: u64,
        scope: QuotaJobScope,
        progress: BatchRefreshProgressEvent,
    ) {
        let elapsed_ms = if let Ok(mut guard) = self.quota_job.lock() {
            if guard.job_id == job_id {
                guard.elapsed_ms = compute_elapsed_ms(guard.started_at_ms, guard.finished_at_ms);
                Some(guard.elapsed_ms)
            } else {
                None
            }
        } else {
            None
        };
        self.emit_hub_event(HubEvent::QuotaProgress(QuotaProgressPayload {
            job_id,
            scope,
            elapsed_ms,
            progress,
        }));
    }

    fn emit_state_changed(&self, reason: &str) {
        self.emit_hub_event(HubEvent::StateChanged(StateChangedPayload {
            reason: reason.to_string(),
        }));
    }

    pub async fn set_asset_resolver(&self, resolver: AssetResolverFn) {
        self.web_manager.set_asset_resolver(resolver).await;
    }

    async fn current_data_dir(&self) -> PathBuf {
        self.data_dir.lock().await.clone()
    }

    pub async fn load_state(&self) -> Result<(PathBuf, AppSettings, PoolFile), String> {
        let dir = self.current_data_dir().await;
        let settings = load_or_init_settings(&dir)?;
        let effective_dir = if !settings.data_dir.trim().is_empty() {
            PathBuf::from(&settings.data_dir)
        } else {
            dir.clone()
        };
        let pool = load_pool(&effective_dir)?;
        Ok((effective_dir, settings, pool))
    }

    pub async fn get_dashboard(&self) -> Result<DashboardSnapshot, String> {
        self.get_dashboard_for_token(None).await
    }

    pub(super) fn merge_worker_oauth(stored: &mut AccountRecord, worker: &AccountRecord) {
        if crate::sandbox::is_candidate_oauth_fresher(&stored.oauth, &worker.oauth) {
            let mut next = worker.oauth.clone();
            if next.client_id.is_none() {
                next.client_id = stored.oauth.client_id.clone();
            }
            if next.client_secret.is_none() {
                next.client_secret = stored.oauth.client_secret.clone();
            }
            stored.oauth = next;
        } else if worker.oauth.refreshed_at.is_some() {
            stored.oauth.refreshed_at = worker.oauth.refreshed_at.clone();
        }
    }

    pub async fn get_dashboard_for_token(
        &self,
        current_token: Option<&str>,
    ) -> Result<DashboardSnapshot, String> {
        let (dir, settings, pool, t3_instances, enabled_count, total_count) = {
            let _guard = self.op_lock.lock().await;
            let (dir, settings, mut pool) = self.load_state().await?;
            let t3_dir = PathBuf::from(&settings.t3_dir);
            let (t3_instances, enabled_count, total_count) =
                inspect_t3_instances(&t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
            if reconcile_pool_oauth_with_targets(
                &dir,
                &settings,
                &mut pool.accounts,
                &t3_instances,
                self.cli_home.as_deref(),
            ) {
                save_pool(&dir, &pool)?;
            }
            (dir, settings, pool, t3_instances, enabled_count, total_count)
        };
        let t3_dir = PathBuf::from(&settings.t3_dir);

        let agy_version = detect_agy_version(&settings.agy_binary_path).await;
        let agy_detected = agy_version.is_some() || Path::new(&settings.agy_binary_path).is_file();
        let agy_cli_active_email = read_active_agy_cli_email(self.cli_home.as_deref());

        let public_accounts: Vec<PublicAccount> = pool
            .accounts
            .iter()
            .map(|acc| {
                let live = compute_live_status_for_account(&t3_dir, acc, &t3_instances);
                to_public_account(acc, &settings, live, agy_cli_active_email.as_deref())
            })
            .collect();

        let env = EnvironmentStatus {
            agy_detected,
            agy_path: settings.agy_binary_path.clone(),
            agy_version,
            agy_cli_active_email,
            t3_dir: settings.t3_dir.clone(),
            t3_dir_exists: t3_dir.is_dir(),
            t3_settings_exists: t3_settings_path(&t3_dir).is_file(),
            t3_sandboxes_dir_exists: t3_providers_antigravity_dir(&t3_dir).is_dir(),
            t3_caches_dir_exists: t3_caches_dir(&t3_dir).is_dir(),
            t3_enabled_antigravity_count: enabled_count,
            t3_total_antigravity_count: total_count,
            t3_polling_warning: enabled_count > 3,
            t3_instances,
            data_dir: dir.to_string_lossy().to_string(),
            accent_palette: ACCENT_PALETTE.iter().map(|s| s.to_string()).collect(),
        };

        let web_server = self
            .web_manager
            .build_status(&settings.web_server, &self.sessions, current_token)
            .await;

        let enabled_refs: Vec<&AccountRecord> =
            pool.accounts.iter().filter(|a| !a.disabled).collect();
        let all_refs: Vec<&AccountRecord> = pool.accounts.iter().collect();
        let common_probe_model = if !enabled_refs.is_empty() {
            resolve_common_probe_model(&enabled_refs, None)
        } else if !all_refs.is_empty() {
            resolve_common_probe_model(&all_refs, None)
        } else {
            DEFAULT_PROBE_MODEL.to_string()
        };

        let active_job = self.current_quota_job();
        let active_probe_job = self.current_probe_job();
        Ok(DashboardSnapshot {
            settings: to_public_settings(&settings),
            environment: env,
            accounts: public_accounts,
            web_server,
            quota_job: (active_job.running || active_job.finished_at_ms.is_some())
                .then_some(active_job),
            probe_job: (active_probe_job.running || active_probe_job.finished_at_ms.is_some())
                .then_some(active_probe_job),
            active_single_quotas: self.active_single_quotas(),
            active_single_probes: self.active_single_probes(),
            common_probe_model,
        })
    }

    pub async fn update_settings(
        &self,
        input: UpdateSettingsInput,
    ) -> Result<PublicAppSettings, String> {
        if input.web_server.is_some() {
            return Err("请使用 Web 访问设置更新 Web 服务".to_string());
        }
        let _guard = self.op_lock.lock().await;
        let (old_dir, mut settings, mut pool) = self.load_state().await?;
        let old_global_proxy = settings.global_proxy.clone();

        let new_dir = input
            .data_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| old_dir.clone());

        if let Some(agy_path) = input.agy_binary_path {
            let trimmed = agy_path.trim();
            if !trimmed.is_empty() {
                settings.agy_binary_path = trimmed.to_string();
            }
        }
        if let Some(t3_dir) = input.t3_dir {
            let trimmed = t3_dir.trim();
            if !trimmed.is_empty() {
                settings.t3_dir = trimmed.to_string();
            }
        }
        if let Some(delay) = input.stagger_delay_ms {
            settings.stagger_delay_ms = delay.min(30_000);
        }
        if let Some(concurrency) = input.quota_concurrency {
            if !crate::models::QUOTA_CONCURRENCY_RANGE.contains(&concurrency) {
                return Err(format!(
                    "并发查额线程数须为 {} 至 {} 之间的整数",
                    crate::models::QUOTA_CONCURRENCY_RANGE.start(),
                    crate::models::QUOTA_CONCURRENCY_RANGE.end()
                ));
            }
            settings.quota_concurrency = concurrency;
        }
        if let Some(concurrency) = input.probe_concurrency {
            if !crate::models::PROBE_CONCURRENCY_RANGE.contains(&concurrency) {
                return Err(format!(
                    "并发测活线程数须为 {} 至 {} 之间的整数",
                    crate::models::PROBE_CONCURRENCY_RANGE.start(),
                    crate::models::PROBE_CONCURRENCY_RANGE.end()
                ));
            }
            settings.probe_concurrency = concurrency;
        }
        if let Some(auto_refresh) = input.auto_refresh_on_enter {
            settings.auto_refresh_on_enter = auto_refresh;
        }
        if let Some(minutes) = input.auto_refresh_interval_minutes {
            if !crate::models::AUTO_REFRESH_INTERVAL_MINUTES_RANGE.contains(&minutes) {
                return Err("自动查额间隔须为 1 至 1440 分钟".to_string());
            }
            settings.auto_refresh_interval_minutes = minutes;
        }
        if let Some(close_to_tray) = input.close_to_tray {
            settings.close_to_tray = close_to_tray;
        }
        if let Some(raw_shortcut) = input.toggle_shortcut {
            let trimmed = raw_shortcut.trim();
            settings.toggle_shortcut = if trimmed.is_empty() {
                None
            } else {
                Some(crate::shortcuts::normalize_shortcut_string(trimmed)?)
            };
        }
        if let Some(auto_resolve) = input.auto_resolve_shortcut_conflict {
            settings.auto_resolve_shortcut_conflict = auto_resolve;
        }
        if let Some(policy) = input.t3_apply {
            policy.validate()?;
            settings.t3_apply = policy;
        }
        if let Some(gp) = input.global_proxy {
            let norm_url = normalize_proxy_url(&gp.proxy_url)?.unwrap_or_default();
            let norm_no_proxy = normalize_no_proxy(&gp.no_proxy);
            if !norm_url.is_empty()
                && !settings
                    .saved_proxies
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(&norm_url))
            {
                settings.saved_proxies.insert(0, norm_url.clone());
            }
            settings.global_proxy = GlobalProxySettings {
                proxy_url: norm_url,
                no_proxy: norm_no_proxy,
            };
        }
        if let Some(saved_list) = input.saved_proxies {
            let mut next_saved = Vec::new();
            for item in saved_list {
                if let Some(norm) = normalize_proxy_url(&item)? {
                    if !next_saved.iter().any(|p: &String| p.eq_ignore_ascii_case(&norm)) {
                        next_saved.push(norm);
                    }
                }
            }
            settings.saved_proxies = next_saved;
        }
        if let Some(cid) = input.default_oauth_client_id {
            let trimmed = cid.trim();
            settings.default_oauth_client_id = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if input.clear_default_oauth_client_secret == Some(true) {
            settings.default_oauth_client_secret = None;
        } else if let Some(csec) = input.default_oauth_client_secret {
            let trimmed = csec.trim();
            if !trimmed.is_empty() {
                settings.default_oauth_client_secret = Some(trimmed.to_string());
            }
        }
        settings.data_dir = new_dir.to_string_lossy().to_string();
        if new_dir != old_dir {
            let _auth_guard = self.web_auth_lock.lock().await;
            save_pool(&new_dir, &pool)?;
            save_settings(&new_dir, &settings)?;
            *self.data_dir.lock().await = new_dir.clone();
            self.sessions.switch_data_dir(new_dir.clone()).await;
        } else {
            save_settings(&new_dir, &settings)?;
        }

        // Propagate updated software default proxy into T3 instances configured to inherit global proxy.
        if settings.global_proxy != old_global_proxy {
            let t3_dir = PathBuf::from(&settings.t3_dir);
            let (instances, _, _) = inspect_t3_instances(&t3_dir, &pool.accounts).unwrap_or_default();
            let mut synced_any = false;
            for acc in &mut pool.accounts {
                if acc.proxy.mode == AccountProxyMode::Inherit {
                    if let Some(binding) = acc.t3_binding.clone() {
                        let Some(live) = instances.iter().find(|instance| instance.instance_id == binding.instance_id) else {
                            continue;
                        };
                        let color = acc
                            .accent_color
                            .clone()
                            .unwrap_or_else(|| binding.accent_color.clone());
                        let name = acc
                            .alias
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| binding.display_name.clone());
                        if sync_account_to_t3(
                            &t3_dir,
                            &settings,
                            acc,
                            SyncT3Input {
                                instance_id: Some(binding.instance_id),
                                display_name: name,
                                accent_color: color,
                                enabled: live.enabled,
                                sync_cache: false,
                                hidden_models: None,
                            },
                        )
                        .is_ok()
                        {
                            synced_any = true;
                        }
                    }
                }
            }
            if synced_any {
                let _ = save_pool(&new_dir, &pool);
            }
        }
        let public = to_public_settings(&settings);
        if let Ok(guard) = self.settings_hook.lock() {
            if let Some(hook) = guard.as_ref() {
                hook(&public);
            }
        }
        self.emit_state_changed("settings_updated");
        Ok(public)
    }

    pub async fn apply_auto_resolved_toggle_shortcut(
        &self,
        resolved: Option<String>,
    ) -> Result<PublicAppSettings, String> {
        let _guard = self.op_lock.lock().await;
        let (dir, mut settings, _) = self.load_state().await?;
        let normalized = match resolved.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(crate::shortcuts::normalize_shortcut_string(raw)?),
            None => None,
        };
        if settings.toggle_shortcut != normalized {
            settings.toggle_shortcut = normalized;
            save_settings(&dir, &settings)?;
            self.emit_state_changed("settings_updated");
        }
        Ok(to_public_settings(&settings))
    }

    pub async fn discover_oauth_defaults(&self) -> Result<PublicAppSettings, String> {
        let _guard = self.op_lock.lock().await;
        let (dir, mut settings, _) = self.load_state().await?;
        let t3_dir = PathBuf::from(&settings.t3_dir);
        let Some((cid, csec)) = discover_local_oauth_client_from_t3(&t3_dir) else {
            return Err("未在本机 T3 沙盒中找到包含 client_id / client_secret 的 acp_token.json".to_string());
        };
        settings.default_oauth_client_id = Some(cid);
        settings.default_oauth_client_secret = Some(csec);
        save_settings(&dir, &settings)?;
        let public = to_public_settings(&settings);
        if let Ok(guard) = self.settings_hook.lock() {
            if let Some(hook) = guard.as_ref() {
                hook(&public);
            }
        }
        self.emit_state_changed("settings_updated");
        Ok(public)
    }

    pub async fn sync_defaults_from_t3(&self) -> Result<SyncDefaultsFromT3Result, String> {
        let _guard = self.op_lock.lock().await;
        let (dir, mut settings, _) = self.load_state().await?;
        let t3_dir = PathBuf::from(&settings.t3_dir);
        let discovered = discover_t3_base_config(&t3_dir);

        if discovered.proxy_url.is_none()
            && discovered.no_proxy.is_none()
            && discovered.binary_path.is_none()
            && discovered.oauth_client_id.is_none()
        {
            return Err("未在 T3 Code 配置中检测到可复用的代理、agy 路径或 OAuth Client 默认值".to_string());
        }

        if let Some(ref proxy) = discovered.proxy_url {
            settings.global_proxy.proxy_url = proxy.clone();
        }
        if let Some(ref np) = discovered.no_proxy {
            settings.global_proxy.no_proxy = np.clone();
        }
        if let Some(ref bin) = discovered.binary_path {
            settings.agy_binary_path = bin.clone();
        }
        let has_oauth = discovered.oauth_client_id.is_some() && discovered.oauth_client_secret.is_some();
        if let Some(cid) = discovered.oauth_client_id {
            settings.default_oauth_client_id = Some(cid);
        }
        if let Some(csec) = discovered.oauth_client_secret {
            settings.default_oauth_client_secret = Some(csec);
        }

        save_settings(&dir, &settings)?;
        self.emit_state_changed("settings_updated");
        Ok(SyncDefaultsFromT3Result {
            settings: to_public_settings(&settings),
            discovered_proxy_url: discovered.proxy_url,
            discovered_no_proxy: discovered.no_proxy,
            discovered_binary_path: discovered.binary_path,
            discovered_oauth_client: has_oauth,
            source_instance_id: discovered.source_instance_id,
        })
    }

    fn is_synthetic_email(email: &str) -> bool {
        let normalized = email.trim().to_ascii_lowercase();
        normalized.is_empty()
            || normalized.ends_with("@unknown.local")
            || normalized.ends_with("@antigravity.local")
    }

    fn maybe_record_custom_proxy(
        dir: &Path,
        settings: &mut AppSettings,
        proxy: &AccountProxyConfig,
    ) -> Result<(), String> {
        if proxy.mode == AccountProxyMode::Custom {
            if let Some(norm) = normalize_proxy_url(&proxy.proxy_url)? {
                if !settings
                    .saved_proxies
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(&norm))
                {
                    settings.saved_proxies.push(norm);
                    let _ = save_settings(dir, settings);
                }
            }
        }
        Ok(())
    }

    fn resync_existing_t3_binding(
        dir: &Path,
        t3_dir: &Path,
        settings: &mut AppSettings,
        acc: &mut AccountRecord,
        preserve_presentation: bool,
    ) -> Result<bool, String> {
        let Some(binding) = acc.t3_binding.clone() else {
            return Ok(false);
        };
        if settings.default_oauth_client_id.is_none() || settings.default_oauth_client_secret.is_none() {
            if let Some((cid, csec)) = discover_local_oauth_client_from_t3(t3_dir) {
                settings.default_oauth_client_id = Some(cid);
                settings.default_oauth_client_secret = Some(csec);
                let _ = save_settings(dir, settings);
            }
        }
        let (instances, _, _) = inspect_t3_instances(t3_dir, std::slice::from_ref(acc))
            .unwrap_or_else(|_| (Vec::new(), 0, 0));
        let Some(live) = instances
            .iter()
            .find(|instance| instance.instance_id == binding.instance_id)
        else {
            return Ok(false);
        };
        let next_name = if preserve_presentation {
            let live_name = live.display_name.trim();
            if !live_name.is_empty() {
                live_name.to_string()
            } else {
                binding.display_name.clone()
            }
        } else {
            acc.alias
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| default_display_name(acc))
        };
        let next_color = if preserve_presentation {
            live.accent_color
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| binding.accent_color.clone())
        } else {
            acc.accent_color
                .clone()
                .unwrap_or_else(|| binding.accent_color.clone())
        };
        let next_enabled = live.enabled;
        sync_account_to_t3(
            t3_dir,
            settings,
            acc,
            SyncT3Input {
                instance_id: Some(binding.instance_id),
                display_name: next_name,
                accent_color: next_color,
                enabled: next_enabled,
                sync_cache: true,
                hidden_models: None,
            },
        )?;
        Ok(true)
    }

    fn set_account_disabled_state(
        t3_dir: &Path,
        acc: &mut AccountRecord,
        disabled: bool,
    ) -> Result<(), String> {
        acc.disabled = disabled;
        if disabled {
            if let Some(binding) = acc.t3_binding.clone() {
                if t3_settings_path(t3_dir).exists() {
                    let (instances, _, _) = inspect_t3_instances(t3_dir, std::slice::from_ref(acc))
                        .unwrap_or_else(|_| (Vec::new(), 0, 0));
                    if instances
                        .iter()
                        .any(|instance| instance.instance_id == binding.instance_id && instance.enabled)
                    {
                        toggle_t3_instance_enabled(t3_dir, &binding.instance_id, false, Some(acc))?;
                        return Ok(());
                    }
                }
                if let Some(b) = acc.t3_binding.as_mut() {
                    b.enabled = false;
                }
            }
        }
        Ok(())
    }
}

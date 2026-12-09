use std::path::{Path, PathBuf};

use crate::models::{
    distinct_model_count, emails_match, AccountHealthStatus, AccountRecord, AppSettings,
    T3SyncResponse,
};
use crate::store::{save_pool, save_settings, to_public_account};
use crate::t3_sync::{
    compute_live_status_for_account, discover_local_oauth_client_from_t3, inspect_t3_instances,
    read_active_agy_cli_email, reconcile_pool_oauth_with_targets, remove_t3_instance,
    set_account_as_agy_cli_default, sync_account_to_t3, sync_single_account_tokens_with_targets,
    toggle_t3_instance_enabled, ApplyInstanceState, SyncT3Input, T3ApplyInventory,
};

use super::{
    AppService, CliSyncResponse, SyncT3Request, T3ApplyAccount, T3ApplyPlan,
    T3ApplyQuotaBucketSummary, T3ApplyResult,
};

fn build_apply_account(
    account: &AccountRecord,
    state: ApplyInstanceState,
    agy_cli_active_email: Option<&str>,
    min_quota_percent: u8,
    now: chrono::DateTime<chrono::Utc>,
) -> T3ApplyAccount {
    let mut group_count = 0usize;
    let mut quota_buckets = Vec::new();
    let mut quota_checked_at = None;
    if let Some(quota) = account.quota.as_ref().filter(|q| q.last_error.is_none()) {
        quota_checked_at = Some(quota.checked_at.clone());
        for group in &quota.groups {
            if group.buckets.is_empty() {
                continue;
            }
            group_count += 1;
            for bucket in &group.buckets {
                quota_buckets.push(T3ApplyQuotaBucketSummary {
                    group_name: group.name.clone(),
                    window: bucket.window.clone(),
                    remaining_percent: bucket.remaining_percent,
                    reset_time: bucket.reset_time.clone(),
                });
            }
        }
    }
    let metrics = crate::t3_apply::measure_quota(account, min_quota_percent, now);
    let is_cli_default = agy_cli_active_email
        .is_some_and(|cli_email| emails_match(cli_email, &account.email));
    let unavailable_reason = if account.disabled {
        Some("disabled".to_string())
    } else if account.oauth.refresh_token.trim().is_empty() {
        Some("missing_rt".to_string())
    } else if !matches!(
        account.health_status,
        AccountHealthStatus::Healthy | AccountHealthStatus::Unchecked
    ) {
        Some("health_issue".to_string())
    } else if account.quota.as_ref().is_some_and(|q| q.last_error.is_some()) {
        Some("quota_error".to_string())
    } else if metrics.band == crate::t3_apply::AvailabilityBand::Exhausted {
        Some("exhausted".to_string())
    } else {
        None
    };
    T3ApplyAccount {
        id: account.id.clone(),
        email: account.email.clone(),
        tier: account.tier,
        health_status: account.health_status,
        unavailable_reason,
        quota_band: Some(metrics.band.as_str().to_string()),
        quota_stale_reset: metrics.has_expired_reset,
        currently_enabled: state == ApplyInstanceState::Enabled,
        currently_linked: matches!(
            state,
            ApplyInstanceState::Enabled | ApplyInstanceState::Paused
        ),
        t3_apply_locked: account.t3_apply_locked,
        is_cli_default,
        group_count,
        model_count: distinct_model_count(&account.available_models),
        quota_checked_at,
        quota_buckets,
    }
}

#[derive(PartialEq, Eq)]
struct PlanSignature {
    enable: Vec<(String, String)>,
    remove: Vec<(String, String)>,
    locked: Vec<(String, String)>,
    selected: Vec<(String, String)>,
    active_locked_count: usize,
}

fn plan_signature(plan: &T3ApplyPlan) -> PlanSignature {
    let ids = |items: &[T3ApplyAccount]| -> Vec<(String, String)> {
        items
            .iter()
            .map(|a| (a.id.clone(), a.email.clone()))
            .collect()
    };
    PlanSignature {
        enable: ids(&plan.enable),
        remove: ids(&plan.remove),
        locked: ids(&plan.locked),
        selected: ids(&plan.selected),
        active_locked_count: plan.active_locked_count,
    }
}

fn plan_t3_apply(
    accounts: &[AccountRecord],
    settings: &AppSettings,
    inventory: &T3ApplyInventory,
    agy_cli_active_email: Option<&str>,
) -> (T3ApplyPlan, Vec<usize>, Vec<usize>) {
    use crate::t3_apply::{measure_quota, rank_accounts, AvailabilityBand};
    use ApplyInstanceState::{Conflict, Enabled, Paused};

    let now = chrono::Utc::now();
    let min_quota_percent = settings.t3_apply.min_quota_percent;
    let locked: Vec<_> = accounts.iter().enumerate()
        .filter_map(|(index, account)| account.t3_apply_locked.then_some(index))
        .collect();
    let active_locked: Vec<_> = locked.iter().copied()
        .filter(|&index| inventory.states[index] == Enabled)
        .collect();
    let remaining = settings.t3_apply.limit.saturating_sub(active_locked.len());
    let ranked_indices: Vec<usize> = rank_accounts(
        accounts.iter().zip(&inventory.states)
            .filter_map(|(account, state)| (*state != Conflict).then_some(account)),
        &settings.t3_apply,
    )
    .into_iter()
    .filter_map(|chosen| accounts.iter().position(|account| std::ptr::eq(account, chosen)))
    .collect();
    let mut selected = active_locked.clone();
    selected.extend(
        ranked_indices
            .iter()
            .copied()
            .filter(|&index| {
                measure_quota(&accounts[index], min_quota_percent, now).band
                    != AvailabilityBand::Exhausted
            })
            .take(remaining),
    );
    let enable: Vec<_> = selected.iter().copied()
        .filter(|&index| inventory.states[index] != Enabled)
        .collect();
    // An empty policy result may mean there is no usable quota information yet.
    let remove: Vec<_> = if selected.is_empty() {
        Vec::new()
    } else {
        accounts.iter().enumerate().filter_map(|(index, account)| {
            (!account.t3_apply_locked && !selected.contains(&index)
                && matches!(inventory.states[index], Enabled | Paused)).then_some(index)
        }).collect()
    };
    let standby: Vec<_> = ranked_indices
        .iter()
        .copied()
        .filter(|index| !selected.contains(index) && !remove.contains(index))
        .collect();
    let identities = |indices: &[usize]| -> Vec<T3ApplyAccount> {
        indices
            .iter()
            .map(|&index| {
                build_apply_account(
                    &accounts[index],
                    inventory.states[index],
                    agy_cli_active_email,
                    min_quota_percent,
                    now,
                )
            })
            .collect()
    };

    (T3ApplyPlan {
        enable: identities(&enable),
        remove: identities(&remove),
        locked: identities(&locked),
        selected: identities(&selected),
        standby: identities(&standby),
        active_locked_count: active_locked.len(),
        min_quota_percent,
    }, enable, remove)
}

impl AppService {
    pub async fn preview_t3_apply(&self) -> Result<T3ApplyPlan, String> {
        let _guard = self.op_lock.lock().await;
        let (dir, settings, mut pool) = self.load_state().await?;
        settings.t3_apply.validate()?;
        let t3_dir = Path::new(&settings.t3_dir);
        let (t3_instances, _, _) =
            inspect_t3_instances(t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
        if reconcile_pool_oauth_with_targets(
            &dir,
            &settings,
            &mut pool.accounts,
            &t3_instances,
            self.cli_home.as_deref(),
        ) {
            save_pool(&dir, &pool)?;
        }
        let inventory = T3ApplyInventory::read(t3_dir, &pool.accounts)?;
        let agy_cli_active_email = read_active_agy_cli_email(self.cli_home.as_deref());
        Ok(plan_t3_apply(
            &pool.accounts,
            &settings,
            &inventory,
            agy_cli_active_email.as_deref(),
        )
        .0)
    }

    pub async fn apply_t3_selection(&self, expected: T3ApplyPlan) -> Result<T3ApplyResult, String> {
        let _guard = self.op_lock.lock().await;
        let (dir, mut settings, mut pool) = self.load_state().await?;
        settings.t3_apply.validate()?;
        let t3_dir = Path::new(&settings.t3_dir);
        let (t3_instances, _, _) =
            inspect_t3_instances(t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
        if reconcile_pool_oauth_with_targets(
            &dir,
            &settings,
            &mut pool.accounts,
            &t3_instances,
            self.cli_home.as_deref(),
        ) {
            save_pool(&dir, &pool)?;
        }
        let inventory = T3ApplyInventory::read(t3_dir, &pool.accounts)?;
        let agy_cli_active_email = read_active_agy_cli_email(self.cli_home.as_deref());
        let (actual, enable, remove) = plan_t3_apply(
            &pool.accounts,
            &settings,
            &inventory,
            agy_cli_active_email.as_deref(),
        );
        if plan_signature(&actual) != plan_signature(&expected) {
            return Err("账号、用量或 T3 Code 配置已变化，请重新预览后应用".to_string());
        }
        if enable.iter().any(|&index| inventory.states[index] == ApplyInstanceState::Available)
            && (settings.default_oauth_client_id.is_none()
                || settings.default_oauth_client_secret.is_none())
        {
            if let Some((client_id, client_secret)) = discover_local_oauth_client_from_t3(t3_dir) {
                settings.default_oauth_client_id.get_or_insert(client_id);
                settings.default_oauth_client_secret.get_or_insert(client_secret);
            }
        }

        let previous_pool = pool.clone();
        let (enabled_count, publication) =
            inventory.prepare(t3_dir, &settings, &mut pool.accounts, &enable, &remove)?;
        if let Some(publication) = publication {
            save_pool(&dir, &pool)?;
            if let Err(error) = publication.publish(t3_dir, &previous_pool.accounts) {
                save_pool(&dir, &previous_pool).map_err(|rollback_error| {
                    format!("{error}。回退本地账号绑定失败：{rollback_error}")
                })?;
                return Err(error);
            }
            self.emit_state_changed("t3_changed");
        }
        Ok(T3ApplyResult { enabled_count, removed_count: remove.len() })
    }

    pub async fn sync_account_to_t3(&self, req: SyncT3Request) -> Result<T3SyncResponse, String> {
        let _guard = self.op_lock.lock().await;
        let (dir, mut settings, mut pool) = self.load_state().await?;

        let idx = pool
            .accounts
            .iter()
            .position(|a| a.id == req.account_id)
            .ok_or_else(|| format!("未找到账号 {}", req.account_id))?;

        let t3_dir = PathBuf::from(&settings.t3_dir);
        let (t3_instances, _, _) =
            inspect_t3_instances(&t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
        sync_single_account_tokens_with_targets(
            &dir,
            &settings,
            &mut pool.accounts[idx],
            &t3_instances,
            self.cli_home.as_deref(),
        );
        if settings.default_oauth_client_id.is_none()
            || settings.default_oauth_client_secret.is_none()
        {
            if let Some((cid, csec)) = discover_local_oauth_client_from_t3(&t3_dir) {
                settings.default_oauth_client_id = Some(cid);
                settings.default_oauth_client_secret = Some(csec);
                let _ = save_settings(&dir, &settings);
            }
        }
        let mut acc = pool.accounts[idx].clone();
        if acc.disabled && req.enabled {
            return Err("已停用账号不能在 T3 Code 中启用，请先恢复使用".to_string());
        }
        let outcome = sync_account_to_t3(
            &t3_dir,
            &settings,
            &mut acc,
            SyncT3Input {
                instance_id: req.instance_id,
                display_name: req.display_name,
                accent_color: req.accent_color,
                enabled: req.enabled,
                sync_cache: req.sync_cache,
                hidden_models: req.hidden_models,
            },
        )?;

        pool.accounts[idx] = acc.clone();
        save_pool(&dir, &pool)?;
        self.emit_state_changed("t3_changed");

        let (t3_instances, _, _) =
            inspect_t3_instances(&t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
        let live = compute_live_status_for_account(&t3_dir, &acc, &t3_instances);
        let agy_cli_active_email = read_active_agy_cli_email(self.cli_home.as_deref());
        let public_acc = to_public_account(&acc, &settings, live, agy_cli_active_email.as_deref());

        Ok(T3SyncResponse {
            account: public_acc,
            backup_path: outcome.backup_path,
            sandbox_dir: outcome.sandbox_dir,
            cache_path: outcome.cache_path,
            cache_synced: outcome.cache_synced,
            cache_notice: outcome.cache_notice,
            enabled_count: outcome.enabled_count,
            polling_warning: outcome.enabled_count > 3,
        })
    }

    pub async fn toggle_t3_enabled(
        &self,
        instance_id: &str,
        enabled: bool,
    ) -> Result<(String, usize), String> {
        let _guard = self.op_lock.lock().await;
        let (dir, settings, mut pool) = self.load_state().await?;
        let t3_dir = PathBuf::from(&settings.t3_dir);

        let linked_idx = pool.accounts.iter().position(|a| {
            a.t3_binding
                .as_ref()
                .is_some_and(|b| b.instance_id == instance_id)
        });

        let result = if let Some(idx) = linked_idx {
            if pool.accounts[idx].disabled && enabled {
                return Err("已停用账号不能在 T3 Code 中启用，请先恢复使用".to_string());
            }
            let res = toggle_t3_instance_enabled(
                &t3_dir,
                instance_id,
                enabled,
                Some(&mut pool.accounts[idx]),
            )?;
            save_pool(&dir, &pool)?;
            res
        } else {
            toggle_t3_instance_enabled(&t3_dir, instance_id, enabled, None)?
        };

        self.emit_state_changed("t3_changed");
        Ok(result)
    }

    pub async fn remove_from_t3(
        &self,
        instance_id: &str,
        remove_sandbox_files: bool,
    ) -> Result<(String, usize), String> {
        let _guard = self.op_lock.lock().await;
        let (dir, settings, mut pool) = self.load_state().await?;
        let t3_dir = PathBuf::from(&settings.t3_dir);

        let linked_idx = pool.accounts.iter().position(|a| {
            a.t3_binding
                .as_ref()
                .is_some_and(|b| b.instance_id == instance_id)
        });

        let result = if let Some(idx) = linked_idx {
            let res = remove_t3_instance(
                &t3_dir,
                instance_id,
                remove_sandbox_files,
                Some(&mut pool.accounts[idx]),
            )?;
            save_pool(&dir, &pool)?;
            res
        } else {
            remove_t3_instance(&t3_dir, instance_id, remove_sandbox_files, None)?
        };

        self.emit_state_changed("t3_changed");
        Ok(result)
    }

    pub async fn set_account_as_cli_default(
        &self,
        id: &str,
        cli_home_override: Option<&Path>,
    ) -> Result<CliSyncResponse, String> {
        let _guard = self.op_lock.lock().await;
        let (_dir, _settings, pool) = self.load_state().await?;
        let acc = pool
            .accounts
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| "账号不存在".to_string())?;
        if acc.disabled {
            return Err("已停用账号不能设为本地 agy 默认账号，请先恢复使用".to_string());
        }
        if acc.oauth.refresh_token.trim().is_empty() {
            return Err("该账号缺少 refresh_token，无法设为本地 agy 默认账号".to_string());
        }
        if !matches!(
            acc.health_status,
            AccountHealthStatus::Healthy | AccountHealthStatus::Unchecked
        ) {
            return Err("异常账号不可设为本地 agy 默认账号，请先修复或重新登录".to_string());
        }
        let (target_path, backup_path) =
            set_account_as_agy_cli_default(acc, cli_home_override.or(self.cli_home.as_deref()))?;
        self.emit_state_changed("cli_changed");
        Ok(CliSyncResponse {
            target_path,
            backup_path,
            email: acc.email.clone(),
        })
    }
}

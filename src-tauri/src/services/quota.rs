use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use chrono::Utc;

use crate::agy_runner::{apply_usage_tier, execute_usage_with_progress};
use crate::models::{
    AccountRecord, AppSettings, BatchRefreshItemResult, BatchRefreshProgressEvent,
    BatchRefreshResult, BatchRefreshState, HubEvent, PublicAccount, QuotaAccountProgressStatus,
    QuotaCompletedPayload, QuotaFailedPayload, QuotaJobScope, QuotaJobSnapshot,
    QuotaProgressPayload, QuotaRefreshPhase, StartQuotaRefreshResult, QUOTA_CONCURRENCY_RANGE,
};
use crate::store::{
    compute_token_keepalive_status, save_pool, to_account_quota_update, to_public_account,
};
use crate::t3_sync::{
    compute_live_status_for_account, inspect_t3_instances, read_active_agy_cli_email,
    reconcile_pool_oauth_with_targets, refresh_linked_t3_cache_after_quota,
    sync_single_account_tokens_with_targets,
};

use super::job_runner::{
    clamp_worker_concurrency, compute_elapsed_ms, now_unix_ms, spawn_staggered_workers,
    SandboxLeaseGuard, SandboxOpKind, SingleStatusGuard,
};
use super::AppService;

struct ReadyQuotaJob {
    job_id: u64,
    scope: QuotaJobScope,
    dir: PathBuf,
    settings: AppSettings,
    targets: Vec<String>,
    work_items: Vec<(AccountRecord, SandboxLeaseGuard)>,
    missing_ids: Vec<String>,
    snapshot: QuotaJobSnapshot,
}

enum PreparedQuotaJob {
    AlreadyRunning(QuotaJobSnapshot),
    NothingToDo,
    Ready(Box<ReadyQuotaJob>),
}

impl AppService {
    fn merge_account_usage_outcome(
        stored: &mut AccountRecord,
        worker_acc: &AccountRecord,
        succeeded: bool,
    ) {
        if !Self::is_synthetic_email(&worker_acc.email) && Self::is_synthetic_email(&stored.email) {
            stored.email = worker_acc.email.clone();
        }
        Self::merge_worker_oauth(stored, worker_acc);
        if !worker_acc.available_models.is_empty() {
            stored.available_models = worker_acc.available_models.clone();
        }
        stored.health_status = worker_acc.health_status;
        stored.health_message = worker_acc.health_message.clone();
        stored.quota = worker_acc.quota.clone();
        if succeeded {
            let explicit_tier = stored.quota.as_ref().and_then(|q| q.inferred_tier);
            apply_usage_tier(stored, explicit_tier);
        }
        stored.updated_at = worker_acc.updated_at.clone();
    }

    fn emit_single_quota_event(&self, account_id: &str, state: BatchRefreshState) {
        self.emit_hub_event(HubEvent::QuotaProgress(QuotaProgressPayload {
            job_id: 0,
            scope: QuotaJobScope::Single,
            elapsed_ms: None,
            progress: BatchRefreshProgressEvent {
                current: 1,
                total: 1,
                account_id: account_id.to_string(),
                state,
            },
        }));
    }

    pub async fn refresh_single_quota(&self, id: &str) -> Result<PublicAccount, String> {
        let lease = SandboxLeaseGuard::acquire(
            &self.active_sandbox_ops,
            &self.next_job_id,
            id,
            SandboxOpKind::Quota,
        )?;

        let (dir, settings, mut acc) = {
            let _guard = self.op_lock.lock().await;
            let (dir, settings, mut pool) = self.load_state().await?;
            let t3_dir = PathBuf::from(&settings.t3_dir);
            let (t3_instances, _, _) =
                inspect_t3_instances(&t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
            let idx = pool
                .accounts
                .iter()
                .position(|a| a.id == id)
                .ok_or_else(|| format!("未找到账号 {id}"))?;
            if sync_single_account_tokens_with_targets(
                &dir,
                &settings,
                &mut pool.accounts[idx],
                &t3_instances,
                self.cli_home.as_deref(),
            ) {
                save_pool(&dir, &pool)?;
            }
            (dir, settings, pool.accounts[idx].clone())
        };

        let status_guard = SingleStatusGuard::enter(
            &self.single_quota_statuses,
            lease.lease_id(),
            id,
            QuotaAccountProgressStatus::Usage,
        );
        self.emit_single_quota_event(
            id,
            BatchRefreshState::Running {
                phase: QuotaRefreshPhase::Usage,
            },
        );

        let models_status = status_guard.handle();
        let models_svc = self.clone();
        let models_id = id.to_string();
        let res = execute_usage_with_progress(&dir, &settings, &mut acc, move || {
            models_status.update(QuotaAccountProgressStatus::Models);
            models_svc.emit_single_quota_event(
                &models_id,
                BatchRefreshState::Running {
                    phase: QuotaRefreshPhase::Models,
                },
            );
        })
        .await;

        let (updated_acc, account_update, settings, t3_instances, agy_cli_active_email) = {
            let _guard = self.op_lock.lock().await;
            let (cur_dir, cur_settings, mut cur_pool) = self.load_state().await?;
            let idx = cur_pool
                .accounts
                .iter()
                .position(|a| a.id == id)
                .ok_or_else(|| format!("未找到账号 {id}"))?;
            Self::merge_account_usage_outcome(&mut cur_pool.accounts[idx], &acc, res.is_ok());
            let t3_dir = PathBuf::from(&cur_settings.t3_dir);
            let (t3_instances, _, _) = inspect_t3_instances(&t3_dir, &cur_pool.accounts)
                .unwrap_or_else(|_| (Vec::new(), 0, 0));
            if res.is_ok() {
                sync_single_account_tokens_with_targets(
                    &cur_dir,
                    &cur_settings,
                    &mut cur_pool.accounts[idx],
                    &t3_instances,
                    self.cli_home.as_deref(),
                );
                refresh_linked_t3_cache_after_quota(&t3_dir, &cur_pool.accounts[idx]);
            }
            save_pool(&cur_dir, &cur_pool)?;
            let updated_acc = cur_pool.accounts[idx].clone();
            let account_update = to_account_quota_update(&updated_acc);
            let agy_cli_active_email = read_active_agy_cli_email(self.cli_home.as_deref());
            (
                updated_acc,
                account_update,
                cur_settings,
                t3_instances,
                agy_cli_active_email,
            )
        };

        drop(status_guard);
        drop(lease);

        self.emit_single_quota_event(
            id,
            if res.is_ok() {
                BatchRefreshState::Done {
                    account: account_update,
                }
            } else {
                BatchRefreshState::Error {
                    account: Some(account_update),
                }
            },
        );
        self.emit_state_changed("quota_updated");

        res?;

        let t3_dir = PathBuf::from(&settings.t3_dir);
        let live = compute_live_status_for_account(&t3_dir, &updated_acc, &t3_instances);
        Ok(to_public_account(
            &updated_acc,
            &settings,
            live,
            agy_cli_active_email.as_deref(),
        ))
    }

    pub async fn start_quota_refresh(
        &self,
        account_ids: Vec<String>,
        scope: QuotaJobScope,
    ) -> Result<StartQuotaRefreshResult, String> {
        match self.prepare_quota_job(account_ids, scope).await? {
            PreparedQuotaJob::AlreadyRunning(job) => Ok(StartQuotaRefreshResult {
                started: false,
                attached: true,
                job,
            }),
            PreparedQuotaJob::NothingToDo => Ok(StartQuotaRefreshResult {
                started: false,
                attached: false,
                job: self.current_quota_job(),
            }),
            PreparedQuotaJob::Ready(prepared) => {
                let job = prepared.snapshot.clone();
                let service = self.clone();
                tokio::spawn(async move {
                    let _ = service.execute_quota_job(*prepared, |_| {}).await;
                });
                Ok(StartQuotaRefreshResult {
                    started: true,
                    attached: false,
                    job,
                })
            }
        }
    }

    pub async fn refresh_batch_quota<F>(
        &self,
        account_ids: Vec<String>,
        on_progress: F,
    ) -> Result<BatchRefreshResult, String>
    where
        F: FnMut(BatchRefreshProgressEvent),
    {
        let scope = if account_ids.is_empty() {
            QuotaJobScope::All
        } else {
            QuotaJobScope::Selected
        };
        match self.prepare_quota_job(account_ids, scope).await? {
            PreparedQuotaJob::AlreadyRunning(_) => {
                Err("当前已有查额任务正在进行，请稍候".to_string())
            }
            PreparedQuotaJob::NothingToDo => Ok(BatchRefreshResult::default()),
            PreparedQuotaJob::Ready(prepared) => self.execute_quota_job(*prepared, on_progress).await,
        }
    }

    pub async fn refresh_quota_on_enter<F>(&self, on_progress: F) -> Result<BatchRefreshResult, String>
    where
        F: FnMut(BatchRefreshProgressEvent),
    {
        match self
            .prepare_quota_job(Vec::new(), QuotaJobScope::Enter)
            .await?
        {
            PreparedQuotaJob::AlreadyRunning(_) | PreparedQuotaJob::NothingToDo => {
                Ok(BatchRefreshResult::default())
            }
            PreparedQuotaJob::Ready(prepared) => self.execute_quota_job(*prepared, on_progress).await,
        }
    }

    async fn prepare_quota_job(
        &self,
        account_ids: Vec<String>,
        scope: QuotaJobScope,
    ) -> Result<PreparedQuotaJob, String> {
        let _run_guard = self.quota_run_lock.lock().await;
        if let Ok(job_guard) = self.quota_job.lock() {
            if job_guard.running {
                return Ok(PreparedQuotaJob::AlreadyRunning(job_guard.clone()));
            }
        }

        let (dir, settings, targets, work_items, missing_ids) = {
            let _op_guard = self.op_lock.lock().await;
            let (dir, settings, mut pool) = self.load_state().await?;
            let t3_dir = PathBuf::from(&settings.t3_dir);
            let (t3_instances, _, _) =
                inspect_t3_instances(&t3_dir, &pool.accounts).unwrap_or_else(|_| (Vec::new(), 0, 0));
            let mut pool_dirty = reconcile_pool_oauth_with_targets(
                &dir,
                &settings,
                &mut pool.accounts,
                &t3_instances,
                self.cli_home.as_deref(),
            );

            let targets: Vec<String> = match scope {
                QuotaJobScope::Enter => {
                    let now = Utc::now();
                    let interval =
                        chrono::Duration::minutes(settings.auto_refresh_interval_minutes as i64);
                    let is_recent = |at: chrono::DateTime<Utc>| at <= now && now - at < interval;
                    if !settings.auto_refresh_on_enter
                        || pool.last_auto_quota_refresh_at.is_some_and(is_recent)
                    {
                        if pool_dirty {
                            save_pool(&dir, &pool)?;
                        }
                        return Ok(PreparedQuotaJob::NothingToDo);
                    }

                    let stale_ids: Vec<_> = pool
                        .accounts
                        .iter()
                        .filter(|account| {
                            !account.disabled
                                && !account
                                    .quota
                                    .as_ref()
                                    .and_then(|quota| {
                                        quota.checked_at.parse::<chrono::DateTime<Utc>>().ok()
                                    })
                                    .is_some_and(is_recent)
                        })
                        .map(|account| account.id.clone())
                        .collect();
                    if stale_ids.is_empty() {
                        if pool_dirty {
                            save_pool(&dir, &pool)?;
                        }
                        return Ok(PreparedQuotaJob::NothingToDo);
                    }

                    // Persist the start before launching agy so failed or interrupted batches also
                    // honor the interval across browser reloads and application restarts.
                    pool.last_auto_quota_refresh_at = Some(now);
                    pool_dirty = true;
                    stale_ids
                }
                QuotaJobScope::KeepAlive if account_ids.is_empty() => {
                    let now = Utc::now();
                    pool.accounts
                        .iter()
                        .filter(|account| compute_token_keepalive_status(account, now).2)
                        .map(|account| account.id.clone())
                        .collect()
                }
                QuotaJobScope::All if account_ids.is_empty() => pool
                    .accounts
                    .iter()
                    .filter(|a| !a.disabled)
                    .map(|a| a.id.clone())
                    .collect(),
                QuotaJobScope::All | QuotaJobScope::Selected | QuotaJobScope::KeepAlive => {
                    let mut seen = HashSet::new();
                    account_ids
                        .into_iter()
                        .filter(|id| seen.insert(id.clone()))
                        .collect()
                }
                QuotaJobScope::Single => {
                    let id = account_ids
                        .into_iter()
                        .next()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| "账号 ID 不能为空".to_string())?;
                    if !pool.accounts.iter().any(|a| a.id == id) {
                        return Err(format!("未找到账号 {id}"));
                    }
                    vec![id]
                }
            };

            if pool_dirty {
                save_pool(&dir, &pool)?;
            }

            if targets.is_empty() {
                return Ok(PreparedQuotaJob::NothingToDo);
            }

            let mut work_items = Vec::new();
            let mut missing_ids = Vec::new();
            let mut effective_targets = Vec::new();
            for target_id in targets {
                if let Some(acc) = pool.accounts.iter().find(|a| a.id == target_id) {
                    if let Ok(lease) = SandboxLeaseGuard::acquire(
                        &self.active_sandbox_ops,
                        &self.next_job_id,
                        &target_id,
                        SandboxOpKind::Quota,
                    ) {
                        effective_targets.push(target_id);
                        work_items.push((acc.clone(), lease));
                    }
                } else {
                    effective_targets.push(target_id.clone());
                    missing_ids.push(target_id);
                }
            }
            if effective_targets.is_empty() {
                return Ok(PreparedQuotaJob::NothingToDo);
            }
            (dir, settings, effective_targets, work_items, missing_ids)
        };

        let job_id = self.next_job_id.fetch_add(1, Ordering::Relaxed) + 1;
        let started_at_ms = now_unix_ms();
        let statuses: HashMap<String, QuotaAccountProgressStatus> = targets
            .iter()
            .map(|id| (id.clone(), QuotaAccountProgressStatus::Queued))
            .collect();
        let snapshot = QuotaJobSnapshot {
            job_id,
            running: true,
            scope: Some(scope),
            current: 0,
            total: targets.len(),
            active_account_id: None,
            active_phase: None,
            started_at_ms: Some(started_at_ms),
            finished_at_ms: None,
            elapsed_ms: 0,
            statuses,
        };
        if let Ok(mut guard) = self.quota_job.lock() {
            *guard = snapshot.clone();
        }

        Ok(PreparedQuotaJob::Ready(Box::new(ReadyQuotaJob {
            job_id,
            scope,
            dir,
            settings,
            targets,
            work_items,
            missing_ids,
            snapshot,
        })))
    }

    async fn execute_quota_job<F>(
        &self,
        prepared: ReadyQuotaJob,
        mut on_progress: F,
    ) -> Result<BatchRefreshResult, String>
    where
        F: FnMut(BatchRefreshProgressEvent),
    {
        struct QuotaJobGuard {
            service: AppService,
            job_id: u64,
            scope: QuotaJobScope,
            active: bool,
        }
        impl Drop for QuotaJobGuard {
            fn drop(&mut self) {
                if !self.active {
                    return;
                }
                let should_emit = if let Ok(mut guard) = self.service.quota_job.lock() {
                    if guard.job_id == self.job_id && guard.running {
                        let finished_at = now_unix_ms();
                        guard.running = false;
                        guard.active_account_id = None;
                        guard.active_phase = None;
                        guard.finished_at_ms = Some(finished_at);
                        guard.elapsed_ms =
                            compute_elapsed_ms(guard.started_at_ms, guard.finished_at_ms);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if should_emit {
                    self.service.emit_hub_event(HubEvent::QuotaFailed(QuotaFailedPayload {
                        job_id: self.job_id,
                        scope: self.scope,
                        error: "查额任务被中断".to_string(),
                    }));
                }
            }
        }

        let ReadyQuotaJob {
            job_id,
            scope,
            dir,
            settings,
            targets,
            work_items,
            missing_ids,
            snapshot,
        } = prepared;

        let mut job_guard = QuotaJobGuard {
            service: self.clone(),
            job_id,
            scope,
            active: true,
        };

        self.emit_hub_event(HubEvent::QuotaStarted(snapshot));

        let total = targets.len();
        if scope == QuotaJobScope::Enter {
            for account_id in &targets {
                on_progress(BatchRefreshProgressEvent {
                    current: 0,
                    total,
                    account_id: account_id.clone(),
                    state: BatchRefreshState::Queued,
                });
            }
        }

        let mut results = Vec::new();
        let mut succeeded = 0usize;
        let mut failed = 0usize;
        let mut completed = 0usize;

        for target_id in missing_ids {
            failed += 1;
            completed += 1;
            results.push(BatchRefreshItemResult {
                account_id: target_id.clone(),
                email: String::new(),
                success: false,
                message: "账号不存在".to_string(),
                duration_ms: Some(0),
            });
            if let Ok(mut guard) = self.quota_job.lock() {
                if guard.job_id == job_id {
                    guard.current = completed;
                    guard
                        .statuses
                        .insert(target_id.clone(), QuotaAccountProgressStatus::Error);
                }
            }
            let event = BatchRefreshProgressEvent {
                current: completed,
                total,
                account_id: target_id,
                state: BatchRefreshState::Error { account: None },
            };
            on_progress(event.clone());
            self.emit_quota_progress(job_id, scope, event);
        }

        if !work_items.is_empty() {
            enum QuotaWorkerEvent {
                UsageStarted {
                    account_id: String,
                },
                ModelsStarted {
                    account_id: String,
                },
                Finished {
                    account_id: String,
                    acc: Box<AccountRecord>,
                    duration_ms: u64,
                    result: Result<crate::models::QuotaSnapshot, String>,
                    lease: SandboxLeaseGuard,
                },
            }

            let base_concurrency = clamp_worker_concurrency(
                settings.quota_concurrency,
                QUOTA_CONCURRENCY_RANGE,
                work_items.len(),
            );
            let is_background_scope =
                matches!(scope, QuotaJobScope::Enter | QuotaJobScope::KeepAlive);
            // Avoid launching burst storms against a shared proxy on app launch/keep-alive,
            // while honoring stagger_delay_ms == 0 in fast unit tests.
            let concurrency = if is_background_scope && work_items.len() > 3 && settings.stagger_delay_ms > 0 {
                base_concurrency.min(2)
            } else {
                base_concurrency
            };
            let stagger = if is_background_scope && work_items.len() > 3 && settings.stagger_delay_ms > 0 {
                Duration::from_millis(settings.stagger_delay_ms.max(1200))
            } else {
                Duration::from_millis(settings.stagger_delay_ms)
            };
            let worker_dir = dir.clone();
            let worker_settings = settings.clone();
            let (mut rx, workers) = spawn_staggered_workers(
                work_items,
                concurrency,
                stagger,
                move |(mut acc, lease), tx_ref| {
                    let worker_dir = worker_dir.clone();
                    let worker_settings = worker_settings.clone();
                    async move {
                        let account_id = acc.id.clone();
                        let started = std::time::Instant::now();
                        let _ = tx_ref.send(QuotaWorkerEvent::UsageStarted {
                            account_id: account_id.clone(),
                        });
                        let models_id = account_id.clone();
                        let models_tx = tx_ref.clone();
                        let result = execute_usage_with_progress(
                            &worker_dir,
                            &worker_settings,
                            &mut acc,
                            move || {
                                let _ = models_tx.send(QuotaWorkerEvent::ModelsStarted {
                                    account_id: models_id,
                                });
                            },
                        )
                        .await;
                        let duration_ms = started.elapsed().as_millis() as u64;
                        let _ = tx_ref.send(QuotaWorkerEvent::Finished {
                            account_id,
                            acc: Box::new(acc),
                            duration_ms,
                            result,
                            lease,
                        });
                    }
                },
            );

            let mut save_error: Option<String> = None;
            while let Some(ev) = rx.recv().await {
                match ev {
                    QuotaWorkerEvent::UsageStarted { account_id } => {
                        if let Ok(mut guard) = self.quota_job.lock() {
                            if guard.job_id == job_id {
                                guard.active_account_id = Some(account_id.clone());
                                guard.active_phase = Some(QuotaRefreshPhase::Usage);
                                guard
                                    .statuses
                                    .insert(account_id.clone(), QuotaAccountProgressStatus::Usage);
                            }
                        }
                        let event = BatchRefreshProgressEvent {
                            current: (completed + 1).min(total),
                            total,
                            account_id,
                            state: BatchRefreshState::Running {
                                phase: QuotaRefreshPhase::Usage,
                            },
                        };
                        on_progress(event.clone());
                        self.emit_quota_progress(job_id, scope, event);
                    }
                    QuotaWorkerEvent::ModelsStarted { account_id } => {
                        if let Ok(mut guard) = self.quota_job.lock() {
                            if guard.job_id == job_id {
                                guard.active_account_id = Some(account_id.clone());
                                guard.active_phase = Some(QuotaRefreshPhase::Models);
                                guard
                                    .statuses
                                    .insert(account_id.clone(), QuotaAccountProgressStatus::Models);
                            }
                        }
                        let event = BatchRefreshProgressEvent {
                            current: (completed + 1).min(total),
                            total,
                            account_id,
                            state: BatchRefreshState::Running {
                                phase: QuotaRefreshPhase::Models,
                            },
                        };
                        on_progress(event.clone());
                        self.emit_quota_progress(job_id, scope, event);
                    }
                    QuotaWorkerEvent::Finished {
                        account_id,
                        acc,
                        duration_ms,
                        result,
                        lease,
                    } => {
                        let outcome = {
                            let _op_guard = self.op_lock.lock().await;
                            match self.load_state().await {
                                Ok((cur_dir, cur_settings, mut cur_pool)) => {
                                    if let Some(idx) =
                                        cur_pool.accounts.iter().position(|a| a.id == account_id)
                                    {
                                        Self::merge_account_usage_outcome(
                                            &mut cur_pool.accounts[idx],
                                            &acc,
                                            result.is_ok(),
                                        );
                                        if result.is_ok() {
                                            let t3_dir = Path::new(&cur_settings.t3_dir);
                                            let (t3_instances, _, _) =
                                                inspect_t3_instances(t3_dir, &cur_pool.accounts)
                                                    .unwrap_or_else(|_| (Vec::new(), 0, 0));
                                            sync_single_account_tokens_with_targets(
                                                &cur_dir,
                                                &cur_settings,
                                                &mut cur_pool.accounts[idx],
                                                &t3_instances,
                                                self.cli_home.as_deref(),
                                            );
                                            refresh_linked_t3_cache_after_quota(
                                                t3_dir,
                                                &cur_pool.accounts[idx],
                                            );
                                        }
                                        if let Err(err) = save_pool(&cur_dir, &cur_pool) {
                                            Err(err)
                                        } else {
                                            let stored = &cur_pool.accounts[idx];
                                            Ok(Some((
                                                stored.email.clone(),
                                                to_account_quota_update(stored),
                                            )))
                                        }
                                    } else {
                                        Ok(None)
                                    }
                                }
                                Err(err) => Err(err),
                            }
                        };
                        drop(lease);

                        let (stored_email, account_update) = match outcome {
                            Ok(Some((email, update))) => (email, Some(update)),
                            Ok(None) => (acc.email.clone(), None),
                            Err(err) => {
                                save_error = Some(err);
                                break;
                            }
                        };

                        completed += 1;
                        let is_ok = result.is_ok();
                        if let Ok(mut guard) = self.quota_job.lock() {
                            if guard.job_id == job_id {
                                guard.current = completed;
                                if guard.active_account_id.as_deref() == Some(account_id.as_str()) {
                                    guard.active_account_id = None;
                                    guard.active_phase = None;
                                }
                                guard.statuses.insert(
                                    account_id.clone(),
                                    if is_ok {
                                        QuotaAccountProgressStatus::Done
                                    } else {
                                        QuotaAccountProgressStatus::Error
                                    },
                                );
                            }
                        }

                        let (success, message, event) = match (result, account_update) {
                            (Ok(_), Some(update)) => {
                                succeeded += 1;
                                (
                                    true,
                                    "刷新成功".to_string(),
                                    BatchRefreshProgressEvent {
                                        current: completed,
                                        total,
                                        account_id: account_id.clone(),
                                        state: BatchRefreshState::Done { account: update },
                                    },
                                )
                            }
                            (Ok(_), None) => {
                                succeeded += 1;
                                (
                                    true,
                                    "刷新成功".to_string(),
                                    BatchRefreshProgressEvent {
                                        current: completed,
                                        total,
                                        account_id: account_id.clone(),
                                        state: BatchRefreshState::Done {
                                            account: to_account_quota_update(&acc),
                                        },
                                    },
                                )
                            }
                            (Err(err), update) => {
                                failed += 1;
                                (
                                    false,
                                    err,
                                    BatchRefreshProgressEvent {
                                        current: completed,
                                        total,
                                        account_id: account_id.clone(),
                                        state: BatchRefreshState::Error { account: update },
                                    },
                                )
                            }
                        };
                        on_progress(event.clone());
                        self.emit_quota_progress(job_id, scope, event);
                        results.push(BatchRefreshItemResult {
                            account_id,
                            email: stored_email,
                            success,
                            message,
                            duration_ms: Some(duration_ms),
                        });
                    }
                }
            }

            if let Some(err) = save_error {
                for handle in &workers {
                    handle.abort();
                }
                for handle in workers {
                    let _ = handle.await;
                }
                if let Ok(mut guard) = self.quota_job.lock() {
                    if guard.job_id == job_id {
                        let finished_at = now_unix_ms();
                        guard.running = false;
                        guard.active_account_id = None;
                        guard.active_phase = None;
                        guard.finished_at_ms = Some(finished_at);
                        guard.elapsed_ms =
                            compute_elapsed_ms(guard.started_at_ms, guard.finished_at_ms);
                    }
                }
                job_guard.active = false;
                self.emit_hub_event(HubEvent::QuotaFailed(QuotaFailedPayload {
                    job_id,
                    scope,
                    error: err.clone(),
                }));
                return Err(err);
            }
            for handle in workers {
                let _ = handle.await;
            }
        }

        let elapsed_ms = if let Ok(mut guard) = self.quota_job.lock() {
            if guard.job_id == job_id {
                let finished_at = now_unix_ms();
                guard.running = false;
                guard.current = completed;
                guard.active_account_id = None;
                guard.active_phase = None;
                guard.finished_at_ms = Some(finished_at);
                guard.elapsed_ms = compute_elapsed_ms(guard.started_at_ms, guard.finished_at_ms);
                guard.elapsed_ms
            } else {
                0
            }
        } else {
            0
        };
        job_guard.active = false;

        let batch_result = BatchRefreshResult {
            total,
            succeeded,
            failed,
            elapsed_ms: Some(elapsed_ms),
            results,
        };
        self.emit_hub_event(HubEvent::QuotaCompleted(QuotaCompletedPayload {
            job_id,
            scope,
            result: batch_result.clone(),
        }));
        Ok(batch_result)
    }
}

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::agy_runner::{execute_manual_probe_for_account, resolve_common_probe_model};
use crate::models::{
    AccountHealthStatus, AccountRecord, AppSettings, HubEvent, ProbeAccountProgressStatus,
    ProbeBatchResult, ProbeCompletedPayload, ProbeFailedPayload, ProbeJobItemResult,
    ProbeJobSnapshot, ProbeProgressPayload, ProbeResult, PublicAccount, StartProbeBatchResult,
    PROBE_CONCURRENCY_RANGE,
};
use crate::store::{save_pool, to_public_account};
use crate::t3_sync::{
    compute_live_status_for_account, inspect_t3_instances, read_active_agy_cli_email,
    reconcile_pool_oauth_with_targets, sync_single_account_tokens_with_targets,
};

use super::job_runner::{
    clamp_worker_concurrency, compute_elapsed_ms, now_unix_ms, spawn_staggered_workers,
    SandboxLeaseGuard, SandboxOpKind, SingleStatusGuard,
};
use super::AppService;

struct ReadyProbeJob {
    job_id: u64,
    model: String,
    prompt: Option<String>,
    dir: PathBuf,
    settings: AppSettings,
    targets: Vec<String>,
    work_items: Vec<(AccountRecord, SandboxLeaseGuard)>,
    missing_ids: Vec<String>,
    snapshot: ProbeJobSnapshot,
}

enum PreparedProbeJob {
    AlreadyRunning(Box<ProbeJobSnapshot>),
    NothingToDo,
    Ready(Box<ReadyProbeJob>),
}

impl AppService {
    async fn save_probed_account(&self, id: &str, probed: &AccountRecord) -> Result<PublicAccount, String> {
        let _guard = self.op_lock.lock().await;
        let (dir, settings, mut pool) = self.load_state().await?;

        let idx = pool
            .accounts
            .iter()
            .position(|a| a.id == id)
            .ok_or_else(|| format!("未找到账号 {id}"))?;

        let stored = &mut pool.accounts[idx];
        Self::merge_worker_oauth(stored, probed);
        stored.health_status = probed.health_status;
        stored.health_message = probed.health_message.clone();
        stored.last_probe = probed.last_probe.clone();
        stored.updated_at = probed.updated_at.clone();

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
        let saved_acc = pool.accounts[idx].clone();
        save_pool(&dir, &pool)?;

        let live = compute_live_status_for_account(&t3_dir, &saved_acc, &t3_instances);
        let agy_cli_active_email = read_active_agy_cli_email(self.cli_home.as_deref());
        Ok(to_public_account(
            &saved_acc,
            &settings,
            live,
            agy_cli_active_email.as_deref(),
        ))
    }

    async fn execute_and_persist_probe(
        &self,
        dir: &Path,
        settings: &AppSettings,
        acc: &mut AccountRecord,
        model: Option<&str>,
        prompt: Option<&str>,
    ) -> (Result<PublicAccount, String>, Result<ProbeResult, String>) {
        let probe_res = execute_manual_probe_for_account(dir, settings, acc, model, prompt).await;
        let save_res = self.save_probed_account(&acc.id, acc).await;
        (save_res, probe_res)
    }

    pub async fn probe_account_manual(
        &self,
        id: &str,
        model: Option<String>,
        prompt: Option<String>,
    ) -> Result<(PublicAccount, ProbeResult), String> {
        let lease = SandboxLeaseGuard::acquire(
            &self.active_sandbox_ops,
            &self.next_job_id,
            id,
            SandboxOpKind::Probe,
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

        let resolved_model = resolve_common_probe_model(&[&acc], model.as_deref());
        let status_guard = SingleStatusGuard::enter(
            &self.single_probe_statuses,
            lease.lease_id(),
            id,
            ProbeAccountProgressStatus::Probing,
        );
        self.emit_hub_event(HubEvent::ProbeProgress(Box::new(ProbeProgressPayload {
            job_id: 0,
            model: resolved_model.clone(),
            current: 1,
            total: 1,
            account_id: id.to_string(),
            status: ProbeAccountProgressStatus::Probing,
            elapsed_ms: None,
            probe: None,
            account: None,
        })));

        let (save_res, probe_res) = self
            .execute_and_persist_probe(
                &dir,
                &settings,
                &mut acc,
                model.as_deref(),
                prompt.as_deref(),
            )
            .await;

        drop(status_guard);
        drop(lease);

        let public_opt = save_res.as_ref().ok().cloned();
        let probe_opt = probe_res
            .as_ref()
            .ok()
            .cloned()
            .or_else(|| public_opt.as_ref().and_then(|p| p.last_probe.clone()));
        let final_status = match (&save_res, &probe_res) {
            (Ok(_), Ok(probe)) if probe.status == AccountHealthStatus::Healthy => {
                ProbeAccountProgressStatus::Done
            }
            _ => ProbeAccountProgressStatus::Error,
        };
        self.emit_hub_event(HubEvent::ProbeProgress(Box::new(ProbeProgressPayload {
            job_id: 0,
            model: probe_opt
                .as_ref()
                .map(|p| p.model.clone())
                .unwrap_or(resolved_model),
            current: 1,
            total: 1,
            account_id: id.to_string(),
            status: final_status,
            elapsed_ms: probe_opt.as_ref().map(|p| p.latency_ms),
            probe: probe_opt,
            account: public_opt,
        })));

        let public = save_res?;
        self.emit_state_changed("account_probed");

        let probe_result = probe_res?;
        Ok((public, probe_result))
    }

    pub async fn start_probe_batch(
        &self,
        account_ids: Vec<String>,
        model: Option<String>,
        prompt: Option<String>,
    ) -> Result<StartProbeBatchResult, String> {
        match self.prepare_probe_job(account_ids, model, prompt).await? {
            PreparedProbeJob::AlreadyRunning(job) => Ok(StartProbeBatchResult {
                started: false,
                attached: true,
                job: *job,
            }),
            PreparedProbeJob::NothingToDo => Ok(StartProbeBatchResult {
                started: false,
                attached: false,
                job: self.current_probe_job(),
            }),
            PreparedProbeJob::Ready(prepared) => {
                let job = prepared.snapshot.clone();
                let service = self.clone();
                tokio::spawn(async move {
                    let _ = service.execute_probe_job(*prepared).await;
                });
                Ok(StartProbeBatchResult {
                    started: true,
                    attached: false,
                    job,
                })
            }
        }
    }

    async fn prepare_probe_job(
        &self,
        account_ids: Vec<String>,
        model: Option<String>,
        prompt: Option<String>,
    ) -> Result<PreparedProbeJob, String> {
        let _run_guard = self.probe_run_lock.lock().await;
        let running_probe = self.current_probe_job();
        if running_probe.running {
            return Ok(PreparedProbeJob::AlreadyRunning(Box::new(running_probe)));
        }

        let (dir, settings, targets, work_items, missing_ids) = {
            let _op_guard = self.op_lock.lock().await;
            let (dir, settings, mut pool) = self.load_state().await?;
            let t3_dir = PathBuf::from(&settings.t3_dir);
            let (t3_instances, _, _) =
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

            let targets: Vec<String> = if account_ids.is_empty() {
                pool.accounts
                    .iter()
                    .filter(|a| !a.disabled)
                    .map(|a| a.id.clone())
                    .collect()
            } else {
                let mut seen = HashSet::new();
                account_ids
                    .into_iter()
                    .filter(|id| seen.insert(id.clone()))
                    .collect()
            };

            let mut work_items = Vec::new();
            let mut missing_ids = Vec::new();
            let mut effective_targets = Vec::new();
            for target_id in targets {
                if let Some(acc) = pool.accounts.iter().find(|a| a.id == target_id) {
                    if acc.disabled {
                        continue;
                    }
                    if let Ok(lease) = SandboxLeaseGuard::acquire(
                        &self.active_sandbox_ops,
                        &self.next_job_id,
                        &target_id,
                        SandboxOpKind::Probe,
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
                return Ok(PreparedProbeJob::NothingToDo);
            }
            (dir, settings, effective_targets, work_items, missing_ids)
        };

        let refs: Vec<&AccountRecord> = work_items.iter().map(|(acc, _)| acc).collect();
        let resolved_model = resolve_common_probe_model(&refs, model.as_deref());
        let job_id = self.next_job_id.fetch_add(1, Ordering::Relaxed) + 1;
        let started_at_ms = now_unix_ms();
        let statuses: HashMap<String, ProbeAccountProgressStatus> = targets
            .iter()
            .map(|id| (id.clone(), ProbeAccountProgressStatus::Queued))
            .collect();
        let snapshot = ProbeJobSnapshot {
            job_id,
            running: true,
            model: resolved_model.clone(),
            current: 0,
            total: targets.len(),
            active_account_id: None,
            started_at_ms: Some(started_at_ms),
            finished_at_ms: None,
            elapsed_ms: 0,
            statuses,
            last_result: None,
        };
        if let Ok(mut guard) = self.probe_job.lock() {
            *guard = snapshot.clone();
        }

        Ok(PreparedProbeJob::Ready(Box::new(ReadyProbeJob {
            job_id,
            model: resolved_model,
            prompt,
            dir,
            settings,
            targets,
            work_items,
            missing_ids,
            snapshot,
        })))
    }

    async fn execute_probe_job(&self, prepared: ReadyProbeJob) -> Result<ProbeBatchResult, String> {
        struct ProbeJobGuard {
            service: AppService,
            job_id: u64,
            active: bool,
        }
        impl Drop for ProbeJobGuard {
            fn drop(&mut self) {
                if !self.active {
                    return;
                }
                let should_emit = if let Ok(mut guard) = self.service.probe_job.lock() {
                    if guard.job_id == self.job_id && guard.running {
                        let finished_at = now_unix_ms();
                        guard.running = false;
                        guard.active_account_id = None;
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
                    self.service.emit_hub_event(HubEvent::ProbeFailed(ProbeFailedPayload {
                        job_id: self.job_id,
                        error: "批量测活任务被中断".to_string(),
                    }));
                }
            }
        }

        let ReadyProbeJob {
            job_id,
            model,
            prompt,
            dir,
            settings,
            targets,
            work_items,
            missing_ids,
            snapshot,
        } = prepared;

        let mut job_guard = ProbeJobGuard {
            service: self.clone(),
            job_id,
            active: true,
        };

        self.emit_hub_event(HubEvent::ProbeStarted(snapshot));

        let total = targets.len();
        let mut results = Vec::new();
        let mut succeeded = 0usize;
        let mut failed = 0usize;
        let mut completed = 0usize;

        for target_id in missing_ids {
            failed += 1;
            completed += 1;
            results.push(ProbeJobItemResult {
                account_id: target_id.clone(),
                email: String::new(),
                status: AccountHealthStatus::Error,
                latency_ms: 0,
                message: "账号不存在".to_string(),
                error_code: Some("NOT_FOUND".to_string()),
            });
            let elapsed_ms = if let Ok(mut guard) = self.probe_job.lock() {
                if guard.job_id == job_id {
                    guard.current = completed;
                    guard
                        .statuses
                        .insert(target_id.clone(), ProbeAccountProgressStatus::Error);
                    guard.elapsed_ms = compute_elapsed_ms(guard.started_at_ms, None);
                    Some(guard.elapsed_ms)
                } else {
                    None
                }
            } else {
                None
            };
            self.emit_hub_event(HubEvent::ProbeProgress(Box::new(ProbeProgressPayload {
                job_id,
                model: model.clone(),
                current: completed,
                total,
                account_id: target_id,
                status: ProbeAccountProgressStatus::Error,
                elapsed_ms,
                probe: None,
                account: None,
            })));
        }

        if !work_items.is_empty() {
            enum ProbeWorkerEvent {
                Started {
                    account_id: String,
                },
                Finished {
                    account_id: String,
                    acc: Box<AccountRecord>,
                    saved_account: Option<Box<PublicAccount>>,
                    result: Box<Result<ProbeResult, String>>,
                    lease: SandboxLeaseGuard,
                },
            }

            let concurrency = clamp_worker_concurrency(
                settings.probe_concurrency,
                PROBE_CONCURRENCY_RANGE,
                work_items.len(),
            );
            let stagger = Duration::from_millis(settings.stagger_delay_ms);
            let svc = self.clone();
            let worker_dir = dir.clone();
            let worker_settings = settings.clone();
            let worker_model = model.clone();
            let worker_prompt = prompt.clone();
            let (mut rx, workers) = spawn_staggered_workers(
                work_items,
                concurrency,
                stagger,
                move |(mut acc, lease), tx_ref| {
                    let svc = svc.clone();
                    let worker_dir = worker_dir.clone();
                    let worker_settings = worker_settings.clone();
                    let worker_model = worker_model.clone();
                    let worker_prompt = worker_prompt.clone();
                    async move {
                        let account_id = acc.id.clone();
                        let _ = tx_ref.send(ProbeWorkerEvent::Started {
                            account_id: account_id.clone(),
                        });
                        let (save_res, result) = svc
                            .execute_and_persist_probe(
                                &worker_dir,
                                &worker_settings,
                                &mut acc,
                                Some(&worker_model),
                                worker_prompt.as_deref(),
                            )
                            .await;
                        let _ = tx_ref.send(ProbeWorkerEvent::Finished {
                            account_id,
                            acc: Box::new(acc),
                            saved_account: save_res.ok().map(Box::new),
                            result: Box::new(result),
                            lease,
                        });
                    }
                },
            );

            while let Some(ev) = rx.recv().await {
                match ev {
                    ProbeWorkerEvent::Started { account_id } => {
                        let elapsed_ms = if let Ok(mut guard) = self.probe_job.lock() {
                            if guard.job_id == job_id {
                                guard.active_account_id = Some(account_id.clone());
                                guard
                                    .statuses
                                    .insert(account_id.clone(), ProbeAccountProgressStatus::Probing);
                                guard.elapsed_ms = compute_elapsed_ms(guard.started_at_ms, None);
                                Some(guard.elapsed_ms)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        self.emit_hub_event(HubEvent::ProbeProgress(Box::new(
                            ProbeProgressPayload {
                                job_id,
                                model: model.clone(),
                                current: (completed + 1).min(total),
                                total,
                                account_id,
                                status: ProbeAccountProgressStatus::Probing,
                                elapsed_ms,
                                probe: None,
                                account: None,
                            },
                        )));
                    }
                    ProbeWorkerEvent::Finished {
                        account_id,
                        acc,
                        saved_account,
                        result,
                        lease,
                    } => {
                        drop(lease);
                        completed += 1;
                        let (item_res, prog_status, probe_opt) = match *result {
                            Ok(probe) => {
                                let ok = probe.status == AccountHealthStatus::Healthy;
                                if ok {
                                    succeeded += 1;
                                } else {
                                    failed += 1;
                                }
                                let status = if ok {
                                    ProbeAccountProgressStatus::Done
                                } else {
                                    ProbeAccountProgressStatus::Error
                                };
                                (
                                    ProbeJobItemResult {
                                        account_id: account_id.clone(),
                                        email: saved_account
                                            .as_ref()
                                            .map(|a| a.email.clone())
                                            .unwrap_or_else(|| acc.email.clone()),
                                        status: probe.status,
                                        latency_ms: probe.latency_ms,
                                        message: probe.message.clone(),
                                        error_code: probe.error_code.clone(),
                                    },
                                    status,
                                    Some(probe),
                                )
                            }
                            Err(err) => {
                                failed += 1;
                                (
                                    ProbeJobItemResult {
                                        account_id: account_id.clone(),
                                        email: saved_account
                                            .as_ref()
                                            .map(|a| a.email.clone())
                                            .unwrap_or_else(|| acc.email.clone()),
                                        status: acc.health_status,
                                        latency_ms: acc
                                            .last_probe
                                            .as_ref()
                                            .map(|p| p.latency_ms)
                                            .unwrap_or(0),
                                        message: err,
                                        error_code: acc
                                            .last_probe
                                            .as_ref()
                                            .and_then(|p| p.error_code.clone()),
                                    },
                                    ProbeAccountProgressStatus::Error,
                                    acc.last_probe.clone(),
                                )
                            }
                        };

                        results.push(item_res);
                        let elapsed_ms = if let Ok(mut guard) = self.probe_job.lock() {
                            if guard.job_id == job_id {
                                guard.current = completed;
                                if guard.active_account_id.as_deref() == Some(account_id.as_str()) {
                                    guard.active_account_id = None;
                                }
                                guard.statuses.insert(account_id.clone(), prog_status);
                                guard.elapsed_ms = compute_elapsed_ms(guard.started_at_ms, None);
                                Some(guard.elapsed_ms)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        self.emit_hub_event(HubEvent::ProbeProgress(Box::new(
                            ProbeProgressPayload {
                                job_id,
                                model: model.clone(),
                                current: completed,
                                total,
                                account_id,
                                status: prog_status,
                                elapsed_ms,
                            probe: probe_opt,
                            account: saved_account.map(|acc| *acc),
                            },
                        )));
                    }
                }
            }

            for handle in workers {
                let _ = handle.await;
            }
        }

        let elapsed_ms = if let Ok(guard) = self.probe_job.lock() {
            compute_elapsed_ms(guard.started_at_ms, Some(now_unix_ms()))
        } else {
            0
        };
        let batch_result = ProbeBatchResult {
            model: model.clone(),
            total,
            succeeded,
            failed,
            elapsed_ms,
            results,
        };
        if let Ok(mut guard) = self.probe_job.lock() {
            if guard.job_id == job_id {
                let finished_at = now_unix_ms();
                guard.running = false;
                guard.current = completed;
                guard.active_account_id = None;
                guard.finished_at_ms = Some(finished_at);
                guard.elapsed_ms = compute_elapsed_ms(guard.started_at_ms, guard.finished_at_ms);
                guard.last_result = Some(batch_result.clone());
            }
        }
        job_guard.active = false;

        self.emit_hub_event(HubEvent::ProbeCompleted(ProbeCompletedPayload {
            job_id,
            result: batch_result.clone(),
        }));
        Ok(batch_result)
    }
}

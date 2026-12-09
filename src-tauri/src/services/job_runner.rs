use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SandboxOpKind {
    Quota,
    Probe,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ActiveSandboxOp {
    lease_id: u64,
    kind: SandboxOpKind,
}

/// Lease-scoped RAII reservation preventing concurrent `agy` sandbox mutations
/// on the same account ID while allowing independent accounts to run in parallel.
pub(super) struct SandboxLeaseGuard {
    active: Arc<std::sync::Mutex<HashMap<String, ActiveSandboxOp>>>,
    account_id: String,
    lease_id: u64,
}

impl SandboxLeaseGuard {
    pub(super) fn acquire(
        active: &Arc<std::sync::Mutex<HashMap<String, ActiveSandboxOp>>>,
        next_lease_id: &AtomicU64,
        account_id: &str,
        kind: SandboxOpKind,
    ) -> Result<Self, String> {
        let mut map = active
            .lock()
            .map_err(|_| "账号任务状态锁异常".to_string())?;
        if let Some(existing) = map.get(account_id) {
            let msg = match existing.kind {
                SandboxOpKind::Quota => "该账号正在查额中，请稍候",
                SandboxOpKind::Probe => "该账号正在测活中，请稍候",
            };
            return Err(msg.to_string());
        }
        let lease_id = next_lease_id.fetch_add(1, Ordering::Relaxed) + 1;
        map.insert(account_id.to_string(), ActiveSandboxOp { lease_id, kind });
        Ok(Self {
            active: active.clone(),
            account_id: account_id.to_string(),
            lease_id,
        })
    }

    pub(super) fn lease_id(&self) -> u64 {
        self.lease_id
    }
}

impl Drop for SandboxLeaseGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.active.lock() {
            if map
                .get(&self.account_id)
                .is_some_and(|entry| entry.lease_id == self.lease_id)
            {
                map.remove(&self.account_id);
            }
        }
    }
}

pub(super) struct SingleStatusHandle<S: Copy> {
    statuses: Arc<std::sync::Mutex<HashMap<String, (u64, S)>>>,
    account_id: String,
    lease_id: u64,
}

impl<S: Copy> SingleStatusHandle<S> {
    pub(super) fn update(&self, next: S) {
        if let Ok(mut map) = self.statuses.lock() {
            if let Some(entry) = map.get_mut(&self.account_id) {
                if entry.0 == self.lease_id {
                    entry.1 = next;
                }
            }
        }
    }
}

/// Lease-scoped RAII entry in an active single-account status map so reconnect snapshots
/// stay accurate and aborted futures never leak stale entries.
pub(super) struct SingleStatusGuard<S: Copy> {
    handle: SingleStatusHandle<S>,
}

impl<S: Copy> SingleStatusGuard<S> {
    pub(super) fn enter(
        statuses: &Arc<std::sync::Mutex<HashMap<String, (u64, S)>>>,
        lease_id: u64,
        account_id: &str,
        initial: S,
    ) -> Self {
        if let Ok(mut map) = statuses.lock() {
            map.insert(account_id.to_string(), (lease_id, initial));
        }
        Self {
            handle: SingleStatusHandle {
                statuses: statuses.clone(),
                account_id: account_id.to_string(),
                lease_id,
            },
        }
    }

    pub(super) fn handle(&self) -> SingleStatusHandle<S> {
        SingleStatusHandle {
            statuses: self.handle.statuses.clone(),
            account_id: self.handle.account_id.clone(),
            lease_id: self.handle.lease_id,
        }
    }
}

impl<S: Copy> Drop for SingleStatusGuard<S> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.handle.statuses.lock() {
            if map
                .get(&self.handle.account_id)
                .is_some_and(|entry| entry.0 == self.handle.lease_id)
            {
                map.remove(&self.handle.account_id);
            }
        }
    }
}

pub(super) fn now_unix_ms() -> u64 {
    Utc::now().timestamp_millis().max(0) as u64
}

pub(super) fn compute_elapsed_ms(started_at_ms: Option<u64>, finished_at_ms: Option<u64>) -> u64 {
    let Some(start) = started_at_ms else {
        return 0;
    };
    let end = finished_at_ms.unwrap_or_else(now_unix_ms);
    end.saturating_sub(start)
}

pub(super) fn clamp_worker_concurrency(
    requested: usize,
    range: std::ops::RangeInclusive<usize>,
    item_count: usize,
) -> usize {
    requested
        .clamp(*range.start(), *range.end())
        .min(item_count)
        .max(1)
}

pub(super) async fn wait_stagger_slot(
    gate_ref: &Arc<Mutex<Option<tokio::time::Instant>>>,
    stagger: Duration,
) {
    if stagger.is_zero() {
        return;
    }
    let sleep_for = {
        let mut gate = gate_ref.lock().await;
        let now_inst = tokio::time::Instant::now();
        let next_slot = match *gate {
            Some(last) if last + stagger > now_inst => last + stagger,
            _ => now_inst,
        };
        *gate = Some(next_slot);
        next_slot.saturating_duration_since(now_inst)
    };
    if !sleep_for.is_zero() {
        tokio::time::sleep(sleep_for).await;
    }
}

/// Spawns bounded concurrent workers that pull work items from a shared FIFO queue with
/// staggered launch spacing, streaming typed worker events back to the coordinator loop.
pub(super) fn spawn_staggered_workers<T, E, F, Fut>(
    items: Vec<T>,
    concurrency: usize,
    stagger: Duration,
    run_item: F,
) -> (mpsc::UnboundedReceiver<E>, Vec<JoinHandle<()>>)
where
    T: Send + 'static,
    E: Send + 'static,
    F: Fn(T, mpsc::UnboundedSender<E>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let queue = Arc::new(Mutex::new(VecDeque::from(items)));
    let launch_gate = Arc::new(Mutex::new(None::<tokio::time::Instant>));
    let runner = Arc::new(run_item);
    let (tx, rx) = mpsc::unbounded_channel::<E>();

    let mut workers = Vec::with_capacity(concurrency);
    for _ in 0..concurrency {
        let queue_ref = queue.clone();
        let gate_ref = launch_gate.clone();
        let runner_ref = runner.clone();
        let tx_ref = tx.clone();
        workers.push(tokio::spawn(async move {
            loop {
                let item = {
                    let mut q = queue_ref.lock().await;
                    match q.pop_front() {
                        Some(item) => item,
                        None => break,
                    }
                };
                wait_stagger_slot(&gate_ref, stagger).await;
                runner_ref(item, tx_ref.clone()).await;
            }
        }));
    }
    drop(tx);
    (rx, workers)
}

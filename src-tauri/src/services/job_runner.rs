use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

/// RAII reservation that removes an account ID from an active-job set on drop.
pub(super) struct ActiveAccountGuard {
    active: Arc<std::sync::Mutex<HashSet<String>>>,
    account_id: String,
}

impl ActiveAccountGuard {
    pub(super) fn acquire(
        active: &Arc<std::sync::Mutex<HashSet<String>>>,
        account_id: &str,
        lock_err: &str,
        busy_err: &str,
    ) -> Result<Self, String> {
        let mut set = active.lock().map_err(|_| lock_err.to_string())?;
        if !set.insert(account_id.to_string()) {
            return Err(busy_err.to_string());
        }
        Ok(Self {
            active: active.clone(),
            account_id: account_id.to_string(),
        })
    }
}

impl Drop for ActiveAccountGuard {
    fn drop(&mut self) {
        if let Ok(mut set) = self.active.lock() {
            set.remove(&self.account_id);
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

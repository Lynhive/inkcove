//! 启动后台工作流运行任务，并跟踪执行、取消和定时状态。
use super::*;
use std::collections::HashSet;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::{self, Receiver},
    Arc, Mutex,
};
use std::time::Duration;

static NEXT_UI_NOTIFIER: AtomicU64 = AtomicU64::new(1);

#[cfg(test)]
#[derive(Default)]
struct RuntimeCounters {
    scheduler_checks: AtomicU64,
    worker_claims: AtomicU64,
    scheduler_indefinite: AtomicBool,
    worker_indefinite: AtomicBool,
}

struct UiCallbackGate {
    active: AtomicBool,
    in_flight: Mutex<()>,
}

impl UiCallbackGate {
    fn close(&self) {
        self.active.store(false, Ordering::Release);
        let _in_flight = self
            .in_flight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }
}

pub struct Runtime {
    stop: Arc<AtomicBool>,
    ui_gate: Arc<UiCallbackGate>,
    ui_notifier_id: u64,
    store: Store,
    pub events: Receiver<String>,
    #[cfg(test)]
    #[allow(dead_code)]
    counters: Arc<RuntimeCounters>,
}
impl Runtime {
    pub fn start(store: Store, host: Arc<dyn NodeHost>) -> Self {
        Self::start_with_callback(store, host, Arc::new(|| {}))
    }

    pub fn start_with_callback(
        store: Store,
        host: Arc<dyn NodeHost>,
        notify_ui: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let ui_gate = Arc::new(UiCallbackGate {
            active: AtomicBool::new(true),
            in_flight: Mutex::new(()),
        });
        let callback_gate = ui_gate.clone();
        let callback = notify_ui;
        let notify_ui: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _in_flight = callback_gate
                .in_flight
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if callback_gate.active.load(Ordering::Acquire) {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback()));
            }
        });
        let ui_notifier_id = NEXT_UI_NOTIFIER.fetch_add(1, Ordering::Relaxed);
        store.set_ui_notifier(ui_notifier_id, notify_ui.clone());
        #[cfg(test)]
        let counters = Arc::new(RuntimeCounters::default());
        let (tx, events) = mpsc::channel();
        let scheduler_stop = stop.clone();
        let scheduler_store = store.clone();
        let scheduler_tx = tx.clone();
        let scheduler_notify = notify_ui.clone();
        #[cfg(test)]
        let scheduler_counters = counters.clone();
        std::thread::spawn(move || {
            let mut watcher = None;
            let mut watch_error_notified = false;
            loop {
                let generation = scheduler_store.work_generation();
                if scheduler_stop.load(Ordering::Acquire) {
                    break;
                }
                #[cfg(test)]
                scheduler_counters
                    .scheduler_checks
                    .fetch_add(1, Ordering::Relaxed);
                if watcher.as_ref().is_some_and(
                    |(_, failed): &(notify::RecommendedWatcher, Arc<AtomicBool>)| {
                        failed.load(Ordering::Acquire)
                    },
                ) {
                    watcher = None;
                }
                if watcher.is_none() {
                    match scheduler_store.watch_changes() {
                        Ok(changes) => {
                            watcher = Some(changes);
                            watch_error_notified = false;
                        }
                        Err(error) if !watch_error_notified => {
                            let _ = scheduler_tx.send(error);
                            scheduler_notify();
                            watch_error_notified = true;
                        }
                        Err(_) => {}
                    }
                }
                let mut timeout = match schedule_with_deadline(&scheduler_store, now()) {
                    Ok((enqueued, deadline)) => {
                        if enqueued {
                            let _ = scheduler_tx.send("run_scheduled".into());
                            scheduler_notify();
                        }
                        deadline
                            .map(|at| Duration::from_millis(at.saturating_sub(now()).max(0) as u64))
                    }
                    Err(e) => {
                        let _ = scheduler_tx.send(e);
                        scheduler_notify();
                        Some(Duration::from_secs(15))
                    }
                };
                // A failed native watch is an error state: retry registration and
                // reconcile external commits until event delivery has recovered.
                if watcher.is_none() {
                    timeout = Some(
                        timeout
                            .unwrap_or(Duration::from_secs(1))
                            .min(Duration::from_secs(1)),
                    );
                    scheduler_store.wake_worker();
                }
                #[cfg(test)]
                scheduler_counters
                    .scheduler_indefinite
                    .store(timeout.is_none(), Ordering::Release);
                if !scheduler_stop.load(Ordering::Acquire) {
                    scheduler_store.wait_for_work(generation, timeout);
                }
            }
        });
        let worker_store = store.clone();
        let worker_stop = stop.clone();
        let worker_notify = notify_ui;
        let worker_tx = tx;
        #[cfg(test)]
        let worker_counters = counters.clone();
        std::thread::spawn(move || {
            let mut external_data_version = worker_store.data_version().ok();
            let mut external_finish_watermark = now().saturating_sub(1);
            let mut external_finish_ids = HashSet::new();
            let mut external_notices_notified = false;
            loop {
                let generation = worker_store.work_generation();
                if worker_stop.load(Ordering::Acquire) {
                    break;
                }
                #[cfg(test)]
                worker_counters
                    .worker_claims
                    .fetch_add(1, Ordering::Relaxed);
                match worker_store.claim() {
                    Ok(Some(run)) => {
                        let id = run.id.clone();
                        let message = match execute_monitored(
                            &worker_store,
                            run,
                            host.as_ref(),
                            worker_stop.clone(),
                        ) {
                            Ok(_) => id,
                            Err(e) => e,
                        };
                        let _ = worker_tx.send(message);
                        worker_notify();
                    }
                    Ok(None) => {
                        if let Ok(version) = worker_store.data_version() {
                            let changed_externally =
                                external_data_version.is_some_and(|previous| previous != version);
                            external_data_version = Some(version);
                            if changed_externally {
                                // claim() has acquired SQLite's writer lock, so a
                                // filesystem event delivered before commit cannot
                                // leave the scheduler asleep with an old snapshot.
                                worker_store.wake_worker();
                                let mut changed = false;
                                if let Ok(finished) = worker_store
                                    .finished_after(external_finish_watermark.saturating_sub(1))
                                {
                                    for run in finished {
                                        let Some(finished_at) = run.finished_at else {
                                            continue;
                                        };
                                        if finished_at > external_finish_watermark {
                                            external_finish_watermark = finished_at;
                                            external_finish_ids.clear();
                                        }
                                        if finished_at == external_finish_watermark {
                                            changed |= external_finish_ids.insert(run.id);
                                        }
                                    }
                                }
                                let has_notices =
                                    worker_store.has_unconsumed_notices().unwrap_or(false);
                                changed |= has_notices && !external_notices_notified;
                                external_notices_notified = has_notices;
                                if changed {
                                    let _ = worker_tx.send("run_external_update".into());
                                    worker_notify();
                                }
                            }
                        }
                        #[cfg(test)]
                        worker_counters
                            .worker_indefinite
                            .store(true, Ordering::Release);
                        if !worker_stop.load(Ordering::Acquire) {
                            worker_store.wait_for_work(generation, None);
                        }
                    }
                    Err(e) => {
                        let _ = worker_tx.send(e);
                        worker_notify();
                        #[cfg(test)]
                        worker_counters
                            .worker_indefinite
                            .store(false, Ordering::Release);
                        if !worker_stop.load(Ordering::Acquire) {
                            worker_store.wait_for_work(generation, Some(Duration::from_secs(1)));
                        }
                    }
                }
            }
        });
        Self {
            stop,
            ui_gate,
            ui_notifier_id,
            store,
            events,
            #[cfg(test)]
            counters,
        }
    }
}

pub fn execute_monitored(
    store: &Store,
    run: Run,
    host: &dyn NodeHost,
    stop: Arc<AtomicBool>,
) -> Result<Run> {
    let cancel = Arc::new(AtomicBool::new(false));
    let monitor_cancel = cancel.clone();
    let done = Arc::new(AtomicBool::new(false));
    let finished = done.clone();
    let monitor_store = store.clone();
    let id = run.id.clone();
    let monitor = std::thread::spawn(move || {
        let mut beat = 0;
        while !finished.load(Ordering::Relaxed) {
            if stop.load(Ordering::Relaxed) || monitor_store.cancelled(&id) {
                monitor_cancel.store(true, Ordering::Relaxed);
            }
            if now() >= beat {
                let _ = monitor_store.heartbeat(&id);
                beat = now() + 10_000;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        execute(store, run, host, cancel)
    }));
    done.store(true, Ordering::Relaxed);
    let _ = monitor.join();
    outcome.map_err(|_| "工作流执行线程异常，运行记录将在超时后标为中断".to_string())?
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.ui_gate.close();
        self.store.clear_ui_notifier(self.ui_notifier_id);
        self.stop.store(true, Ordering::Release);
        self.store.wake_worker();
    }
}

pub fn schedule(store: &Store, millis: i64) -> Result<()> {
    schedule_with_deadline(store, millis).map(|_| ())
}

fn schedule_with_deadline(store: &Store, millis: i64) -> Result<(bool, Option<i64>)> {
    store.recover_stale()?;
    let mut enqueued = false;
    let mut deadline = store.next_stale_at()?;
    for definition in store.enabled_definitions()? {
        if let Some(next) = super::scheduler::next_due_at(&definition.trigger, millis) {
            deadline = Some(deadline.map_or(next, |current| current.min(next)));
        }
        if let Some(slot) = due_slot(&definition.trigger, millis) {
            enqueued |= store
                .enqueue(
                    &definition.id,
                    serde_json::json!({}),
                    "schedule",
                    Some(&slot),
                )?
                .is_some();
        }
    }
    Ok((enqueued, deadline))
}

#[cfg(test)]
mod tests;

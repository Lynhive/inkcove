//! Bounded, lazily-scaled worker thread pools for interactive and background tasks.
//!
//! - **Lazy spawn**: Zero OS threads are created until a task is actually submitted.
//! - **Idle scale-down**: Workers exit cleanly after `idle_timeout` with no work, keeping idle
//!   thread count near zero.
//! - **EcoQoS lane**: Windows background workers use EcoQoS and below-normal thread priority to reduce contention with the UI thread.
//! - **Panic isolation**: Each task runs inside `catch_unwind` so a panicking job never kills a worker.
use std::collections::VecDeque;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

type BoxedJob = Box<dyn FnOnce() + Send + 'static>;

const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

struct PoolState {
    queue: VecDeque<BoxedJob>,
    live_workers: usize,
    idle_workers: usize,
}

struct PoolInner {
    name: &'static str,
    max_workers: usize,
    eco_qos: bool,
    idle_timeout: Duration,
    next_id: AtomicUsize,
    state: Mutex<PoolState>,
    available: Condvar,
}

pub struct WorkPool {
    inner: Arc<PoolInner>,
}

/// Handle to a task submitted to a [`WorkPool`].
pub struct TaskHandle<T> {
    finished: Arc<AtomicBool>,
    result: Arc<(Mutex<Option<thread::Result<T>>>, Condvar)>,
}

impl<T> TaskHandle<T> {
    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    pub fn join(self) -> thread::Result<T> {
        let (lock, cvar) = &*self.result;
        let mut slot = lock.lock().unwrap_or_else(|e| e.into_inner());
        while slot.is_none() {
            slot = cvar.wait(slot).unwrap_or_else(|e| e.into_inner());
        }
        slot.take().unwrap()
    }
}

#[cfg(windows)]
fn apply_eco_qos() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadInformation, SetThreadPriority, ThreadPowerThrottling,
        THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_BELOW_NORMAL,
    };

    unsafe {
        let handle = GetCurrentThread();
        let _ = SetThreadPriority(handle, THREAD_PRIORITY_BELOW_NORMAL);
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetThreadInformation(
            handle,
            ThreadPowerThrottling,
            (&state as *const THREAD_POWER_THROTTLING_STATE).cast(),
            std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

#[cfg(not(windows))]
fn apply_eco_qos() {}

impl WorkPool {
    fn new(name: &'static str, max_workers: usize, eco_qos: bool, idle_timeout: Duration) -> Self {
        let inner = Arc::new(PoolInner {
            name,
            max_workers: max_workers.max(1),
            eco_qos,
            idle_timeout,
            next_id: AtomicUsize::new(0),
            state: Mutex::new(PoolState {
                queue: VecDeque::new(),
                live_workers: 0,
                idle_workers: 0,
            }),
            available: Condvar::new(),
        });
        Self { inner }
    }

    #[cfg(test)]
    pub(crate) fn live_workers(&self) -> usize {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .live_workers
    }

    fn spawn_worker(shared: Arc<PoolInner>) -> io::Result<()> {
        let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
        let name = format!("mochi-{}-{id}", shared.name);
        thread::Builder::new().name(name).spawn(move || {
            if shared.eco_qos {
                apply_eco_qos();
            }
            loop {
                let job = {
                    let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        if let Some(job) = state.queue.pop_front() {
                            break Some(job);
                        }
                        state.idle_workers += 1;
                        let (next_state, wait_result) = shared
                            .available
                            .wait_timeout(state, shared.idle_timeout)
                            .unwrap_or_else(|e| e.into_inner());
                        state = next_state;
                        state.idle_workers = state.idle_workers.saturating_sub(1);
                        if let Some(job) = state.queue.pop_front() {
                            break Some(job);
                        }
                        if wait_result.timed_out() {
                            state.live_workers = state.live_workers.saturating_sub(1);
                            break None;
                        }
                    }
                };
                match job {
                    Some(job) => job(),
                    None => break,
                }
            }
        })?;
        Ok(())
    }

    pub fn spawn<F, T>(&self, task: F) -> io::Result<TaskHandle<T>>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        let finished = Arc::new(AtomicBool::new(false));
        let result = Arc::new((Mutex::new(None), Condvar::new()));
        let worker_finished = Arc::clone(&finished);
        let worker_result = Arc::clone(&result);
        let job: BoxedJob = Box::new(move || {
            let outcome = panic::catch_unwind(AssertUnwindSafe(task));
            let (lock, cvar) = &*worker_result;
            if let Ok(mut slot) = lock.lock() {
                *slot = Some(outcome);
            }
            worker_finished.store(true, Ordering::Release);
            cvar.notify_all();
        });

        let should_spawn = {
            let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            state.queue.push_back(job);
            if state.idle_workers == 0 && state.live_workers < self.inner.max_workers {
                state.live_workers += 1;
                true
            } else {
                false
            }
        };

        if should_spawn {
            if let Err(error) = Self::spawn_worker(Arc::clone(&self.inner)) {
                let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
                state.live_workers = state.live_workers.saturating_sub(1);
                if state.live_workers == 0 {
                    // Roll back queued job only if no worker exists to run it.
                    let _ = state.queue.pop_back();
                    return Err(error);
                }
            }
        }
        self.inner.available.notify_one();
        Ok(TaskHandle { finished, result })
    }
}

pub fn interactive() -> &'static WorkPool {
    static POOL: OnceLock<WorkPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let workers = thread::available_parallelism()
            .map(|n| n.get().clamp(2, 4))
            .unwrap_or(4);
        WorkPool::new("interactive", workers, false, DEFAULT_IDLE_TIMEOUT)
    })
}

pub fn background() -> &'static WorkPool {
    static POOL: OnceLock<WorkPool> = OnceLock::new();
    POOL.get_or_init(|| WorkPool::new("background", 2, true, DEFAULT_IDLE_TIMEOUT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn pool_caps_concurrency_and_scales_down_when_idle() {
        let pool = WorkPool::new("test-scale", 2, true, Duration::from_millis(60));
        assert_eq!(pool.live_workers(), 0);

        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let active = Arc::clone(&active);
            let peak = Arc::clone(&peak);
            handles.push(
                pool.spawn(move || {
                    let now = active.fetch_add(1, Ordering::AcqRel) + 1;
                    peak.fetch_max(now, Ordering::AcqRel);
                    thread::sleep(Duration::from_millis(15));
                    active.fetch_sub(1, Ordering::AcqRel);
                    42usize
                })
                .expect("spawn"),
            );
        }
        for handle in handles {
            assert_eq!(handle.join().expect("task ok"), 42);
        }
        assert!(peak.load(Ordering::Acquire) <= 2);
        assert!(pool.live_workers() <= 2);

        thread::sleep(Duration::from_millis(180));
        assert_eq!(pool.live_workers(), 0);
    }

    #[test]
    fn panicking_task_is_isolated_and_worker_remains_usable() {
        let pool = WorkPool::new("test-panic", 1, false, Duration::from_secs(5));
        let bad = pool
            .spawn(|| -> usize { panic!("intentional panic") })
            .expect("spawn panic");
        assert!(bad.join().is_err());

        let good = pool.spawn(|| 99usize).expect("spawn recovery");
        assert_eq!(good.join().expect("recovery ok"), 99);
    }
}

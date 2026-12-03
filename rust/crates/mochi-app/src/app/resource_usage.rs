//! CPU 用 GetProcessTimes 差分采样；首次没有基线，返回 None。

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetProcessTimes};

/// 一次采样的结果。每个字段独立可用；某个 API 失败不会用 0 冒充结果。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Snapshot {
    pub(super) cpu_percent: Option<f32>,
    pub(super) working_set_bytes: Option<u64>,
    pub(super) private_bytes: Option<u64>,
    pub(super) thread_count: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
struct CpuSample {
    process_ticks: u64,
    at: Instant,
}

/// 负责给状态栏提供本进程的低频资源快照。
#[derive(Debug)]
pub(super) struct Sampler {
    latest: Option<Snapshot>,
    previous_cpu: Option<CpuSample>,
    logical_processors: u32,
    thread_count: Option<u32>,
    thread_count_rx: Option<Receiver<Option<u32>>>,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub(super) fn new() -> Self {
        let logical_processors = std::thread::available_parallelism()
            .map(|value| value.get() as u32)
            .unwrap_or(1)
            .max(1);
        Self {
            latest: None,
            previous_cpu: None,
            logical_processors,
            thread_count: None,
            thread_count_rx: None,
        }
    }

    /// 读取一次当前进程的资源状态。
    ///
    /// 内存可以在第一次调用时得到；线程数只在线程详情可见时异步读取；
    /// CPU 是累计进程时间的差分，所以第一次成功读取时间后保持未知。
    pub(super) fn sample(&mut self, include_thread_count: bool) -> Snapshot {
        let now = Instant::now();
        // SAFETY: `GetCurrentProcess` 返回当前进程的常量伪句柄，无所有权或并发风险。
        let process = unsafe { GetCurrentProcess() };
        let (working_set_bytes, private_bytes) = process_memory(process);
        let cpu_percent = self.cpu_percent(process, now);
        self.poll_thread_count();
        if include_thread_count {
            self.request_thread_count();
        }
        let snapshot = Snapshot {
            cpu_percent,
            working_set_bytes,
            private_bytes,
            thread_count: self.thread_count,
        };
        self.latest = Some(snapshot);
        snapshot
    }

    pub(super) fn has_sampled(&self) -> bool {
        self.latest.is_some()
    }

    pub(super) fn reset_cpu_baseline(&mut self) {
        self.previous_cpu = None;
    }

    pub(super) fn reset_stale_cpu_baseline(&mut self, max_age: Duration) {
        if self
            .previous_cpu
            .is_some_and(|sample| sample.at.elapsed() > max_age)
        {
            self.previous_cpu = None;
        }
    }

    pub(super) fn request_thread_count(&mut self) {
        if self.thread_count_rx.is_some() {
            return;
        }
        // 线程数只在详情实际显示时读取；Toolhelp 快照在线程池任务中执行。
        let process_id = unsafe { GetCurrentProcessId() };
        let (sender, receiver) = mpsc::channel();
        if mochi_core::foundation::work_pool::interactive()
            .spawn(move || {
                let _ = sender.send(process_thread_count(process_id));
            })
            .is_ok()
        {
            self.thread_count_rx = Some(receiver);
        }
    }

    pub(super) fn snapshot(&self) -> Option<Snapshot> {
        self.latest.filter(|snapshot| {
            snapshot.cpu_percent.is_some()
                || snapshot.working_set_bytes.is_some()
                || snapshot.private_bytes.is_some()
                || snapshot.thread_count.is_some()
        })
    }

    fn cpu_percent(
        &mut self,
        process: windows::Win32::Foundation::HANDLE,
        now: Instant,
    ) -> Option<f32> {
        let process_ticks = process_cpu_ticks(process)?;
        let result = self.previous_cpu.and_then(|previous| {
            let elapsed = now.checked_duration_since(previous.at).unwrap_or_default();
            cpu_percent_from_delta(
                process_ticks.saturating_sub(previous.process_ticks),
                elapsed,
                self.logical_processors,
            )
        });
        // API 成功时更新基线；短暂失败时保留旧基线，让下一次成功采样仍可计算差分。
        self.previous_cpu = Some(CpuSample {
            process_ticks,
            at: now,
        });
        result
    }

    fn poll_thread_count(&mut self) {
        let result = self.thread_count_rx.as_ref().map(Receiver::try_recv);
        match result {
            Some(Ok(thread_count)) => {
                self.thread_count = thread_count;
                self.thread_count_rx = None;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.thread_count = None;
                self.thread_count_rx = None;
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }
    }
}

fn process_memory(process: windows::Win32::Foundation::HANDLE) -> (Option<u64>, Option<u64>) {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: `PROCESS_MEMORY_COUNTERS_EX` 首部与 `PROCESS_MEMORY_COUNTERS` 布局兼容，且 `cb` 与传入字节数一致。
    let ok = unsafe {
        GetProcessMemoryInfo(
            process,
            &mut counters as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
    };
    if ok.is_err() {
        return (None, None);
    }
    (
        Some(counters.WorkingSetSize as u64),
        Some(counters.PrivateUsage as u64),
    )
}

fn process_cpu_ticks(process: windows::Win32::Foundation::HANDLE) -> Option<u64> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: `process` 为当前进程伪句柄，四个输出参数均为栈上独立初始化的 `FILETIME`。
    unsafe {
        GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user).ok()?;
    }
    Some(filetime_ticks(kernel).saturating_add(filetime_ticks(user)))
}

fn filetime_ticks(value: FILETIME) -> u64 {
    (u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime)
}

fn process_thread_count(process_id: u32) -> Option<u32> {
    // SAFETY: 仅创建进程列表快照；线程数从目标进程的 PROCESSENTRY32W 行读取。
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;

    // SAFETY: `snapshot` 为刚创建的有效快照句柄，`entry.dwSize` 已正确初始化，退出前无条件 `CloseHandle`。
    unsafe {
        let result = (|| {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            Process32FirstW(snapshot, &mut entry).ok()?;
            loop {
                if entry.th32ProcessID == process_id {
                    return (entry.cntThreads > 0).then_some(entry.cntThreads);
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
            None
        })();
        let _ = CloseHandle(snapshot);
        result
    }
}

fn cpu_percent_from_delta(
    process_ticks: u64,
    elapsed: Duration,
    logical_processors: u32,
) -> Option<f32> {
    if elapsed.is_zero() || logical_processors == 0 {
        return None;
    }
    // FILETIME 是 100ns 单位；按逻辑处理器数归一化，范围为 0..=100%。
    let process_seconds = process_ticks as f64 / 10_000_000.0;
    let wall_seconds = elapsed.as_secs_f64();
    Some(
        (process_seconds / wall_seconds / f64::from(logical_processors) * 100.0).clamp(0.0, 100.0)
            as f32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_cpu_sample_is_unknown_until_a_delta_exists() {
        assert_eq!(cpu_percent_from_delta(10_000_000, Duration::ZERO, 8), None);
    }

    #[test]
    fn cpu_delta_is_normalized_by_logical_processors() {
        let value = cpu_percent_from_delta(10_000_000, Duration::from_secs(2), 4);
        assert_eq!(value, Some(12.5));
    }

    #[test]
    fn cpu_delta_is_clamped_when_a_short_interval_rounds_up() {
        let value = cpu_percent_from_delta(80_000_000, Duration::from_secs(1), 1);
        assert_eq!(value, Some(100.0));
    }

    #[test]
    fn thread_count_snapshot_is_requested_only_for_visible_details() {
        let mut sampler = Sampler::new();
        sampler.sample(false);
        assert!(sampler.thread_count_rx.is_none());

        sampler.sample(true);
        assert!(sampler.thread_count_rx.is_some());
    }
}

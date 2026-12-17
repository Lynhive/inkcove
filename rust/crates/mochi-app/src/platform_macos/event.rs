//! 后台线程 → 主队列的 `UserEvent` 投递（`03` §2.3）。
//!
//! AppKit 只能在主线程；后台只允许持数据，要改状态就 `post(UserEvent)`。
//! 主队列 FIFO；窗口关闭/退出标志置位后，晚到的 Redraw/Open 事件直接丢弃。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone)]
pub enum UserEvent {
    /// 标脏并请求重画（display link 兜底）。
    Redraw,
    /// 打开一个文件（后台发现的新文件等；阶段 2 只用于将来）。
    OpenPath(PathBuf),
    /// 走 `NSApp.terminate`（会经过 applicationShouldTerminate → prepare_close）。
    Terminate,
}

static QUEUE: Mutex<VecDeque<UserEvent>> = Mutex::new(VecDeque::new());
static SCHEDULED: AtomicBool = AtomicBool::new(false);

/// 任何线程可调：入队 + `dispatch_async(main)`（只调度一次的合并）。
pub fn post(event: UserEvent) {
    if let Ok(mut queue) = QUEUE.lock() {
        queue.push_back(event);
    }
    if !SCHEDULED.swap(true, Ordering::AcqRel) {
        crate::platform_macos::dispatch_main(drain);
    }
}

fn drain() {
    SCHEDULED.store(false, Ordering::Release);
    loop {
        let event = match QUEUE.lock() {
            Ok(mut queue) => queue.pop_front(),
            Err(_) => None,
        };
        let Some(event) = event else { break };
        deliver(event);
    }
    // 若 drain 期间又 post 了且没被调度（竞争窗口），补一次。
    let pending = QUEUE.lock().map(|q| !q.is_empty()).unwrap_or(false);
    if pending && !SCHEDULED.swap(true, Ordering::AcqRel) {
        crate::platform_macos::dispatch_main(drain);
    }
}

/// 主线程上应用一个 UserEvent。
pub fn deliver(event: UserEvent) {
    let (closed, terminating) = crate::platform_macos::with_runtime(|runtime| {
        (runtime.window_closed, runtime.terminating)
    });
    match event {
        UserEvent::Redraw => {
            if !closed && !terminating {
                crate::platform_macos::request_redraw();
            }
        }
        UserEvent::OpenPath(path) => {
            if !closed && !terminating {
                crate::platform_macos::with_runtime(|runtime| runtime.open_path(&path));
                crate::platform_macos::request_redraw();
            }
        }
        UserEvent::Terminate => {
            let _ = terminating;
            crate::platform_macos::app::terminate_application();
        }
    }
}

//! SIGINT / SIGTERM → 主线程走 `NSApp.terminate` → `applicationShouldTerminate`。
//!
//! 信号上下文里**只**置 AtomicBool；真正调用 AppKit 在 display link 的主线程 tick 里。

use std::sync::atomic::{AtomicBool, Ordering};

static REQUESTED: AtomicBool = AtomicBool::new(false);

type SigHandler = extern "C" fn(i32);

extern "C" {
    fn signal(sig: i32, handler: SigHandler) -> SigHandler;
}

extern "C" fn on_signal(_sig: i32) {
    REQUESTED.store(true, Ordering::SeqCst);
}

pub fn install() {
    unsafe {
        signal(2, on_signal); // SIGINT
        signal(15, on_signal); // SIGTERM
    }
}

pub fn take_request() -> bool {
    REQUESTED.swap(false, Ordering::SeqCst)
}

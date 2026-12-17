//! 测试/退出计时器：`NSTimer`（common modes）→ delegate 的 selector。
//!
//! 阶段 2 没有业务层面的动画定时器；`displayLink` 负责帧节拍。
//! 这里的计时器只用于自测钩子（`--test-quit-ms` / `--test-close-ms`），
//! 走完整的 AppKit run loop，不是 UI 自动化框架。

use objc2::runtime::AnyObject;
use objc2::sel;
use objc2_foundation::{NSTimer, NSRunLoop, NSRunLoopCommonModes};

use crate::platform_macos::app::AppDelegate;
use crate::platform_macos::with_runtime;

fn any(object: &AppDelegate) -> &AnyObject {
    unsafe { &*(object as *const AppDelegate as *const AnyObject) }
}

/// 在 main run loop 的 common modes 上安排一个一次性 NSTimer。
pub fn schedule(seconds: f64, selector: objc2::runtime::Sel, delegate: &AppDelegate) {
    let timer = unsafe {
        NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
            seconds,
            any(delegate),
            selector,
            None,
            false,
        )
    };
    unsafe {
        NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
    }
    with_runtime(|runtime| runtime.timers.push(timer));
}

/// 便捷：按启动参数名安排。返回是否找到该参数。
pub fn schedule_flag(args: &[String], name: &str, selector: objc2::runtime::Sel, delegate: &AppDelegate) -> bool {
    // `--name=<ms>`（不占位置参数，避免被 Launch::parse 当文件）或 `--name <ms>`。
    let prefix = format!("{name}=");
    let value = args
        .iter()
        .find_map(|arg| arg.strip_prefix(prefix.as_str()))
        .map(str::to_owned)
        .or_else(|| {
            args.iter()
                .position(|arg| arg == name)
                .and_then(|position| args.get(position + 1).cloned())
        });
    let Some(value) = value else {
        return false;
    };
    let Ok(ms) = value.parse::<f64>() else {
        eprintln!("[inkcove] {name} 缺少数值（毫秒）: {value}");
        return false;
    };
    eprintln!("[inkcove] timer: {name} = {ms}ms");
    schedule(ms / 1000.0, selector, delegate);
    true
}

/// 供测试使用的 selector 单元占位（避免 unused import 警告）。
pub fn _selectors() -> [objc2::runtime::Sel; 2] {
    [sel!(testQuit:), sel!(testClose:)]
}

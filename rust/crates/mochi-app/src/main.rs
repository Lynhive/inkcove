//! `mochi-app` 的可执行入口：Windows 走原 Win32 入口，macOS 走 AppKit 入口。
//!
//! 模块实现都在 `mochi_app` lib 里（`lib.rs`），这里只做平台分发。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#![allow(dead_code, clippy::too_many_arguments)]

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    mochi_app::main_windows::run()
}

#[cfg(target_os = "macos")]
fn main() {
    eprintln!("[inkcove] main: enter");
    mochi_app::main_macos::run();
    eprintln!("[inkcove] main: returned");
}

#[cfg(not(any(windows, target_os = "macos")))]
fn main() {
    eprintln!("mochi-app: unsupported target");
    std::process::exit(1);
}

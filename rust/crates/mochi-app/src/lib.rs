//! Inkcove 桌面应用库（阶段 2 起 `mochi-app` 是 lib + bin 的可编包）。
//!
//! - **Windows**：原来的 Win32 壳/业务整棵树仍按 `#[cfg(windows)]` 编译（待 CI 验证）。
//! - **macOS**：单一代码根上的 `ui::document` 文档渲染管线 + 搬进来的 Skia 后端
//!   (`render`) + 新的 AppKit 壳 (`platform_macos`)；不接 chrome。
#![allow(dead_code, clippy::too_many_arguments)]
#![cfg_attr(
    test,
    allow(clippy::field_reassign_with_default, clippy::items_after_test_module)
)]

// ---------- Windows：原样保留的 Win32 实现 ----------
#[cfg(windows)]
pub mod app;
#[cfg(windows)]
mod deferred_dispatch;
#[cfg(windows)]
pub mod gfx;
#[cfg(windows)]
pub mod platform;
#[cfg(windows)]
pub mod runtimes;
#[cfg(windows)]
pub mod shell;
#[cfg(test)]
mod test_support;
#[cfg(windows)]
pub mod ui;
pub mod view;
#[cfg(windows)]
pub mod window_messages;
#[cfg(windows)]
#[path = "../../../../windows/host/mod.rs"]
pub mod windows_host;

#[cfg(windows)]
pub(crate) use runtimes::{
    agenda_report_runtime, ai_runtime, backlinks_runtime, cloud_sync_runtime, export_requests,
    external_agent_runtime, file_runtime, follow_up_runtime, memory_runtime, ocr_runtime,
};
#[cfg(windows)]
pub(crate) use windows_host::{
    capture_window, desktop_tray, desktop_window, native_key_messages, native_surface_host, pdf,
    window_launch, workspace_layout,
};

// ---------- macOS：文档区 + AppKit 壳 ----------
#[cfg(target_os = "macos")]
pub mod platform_macos;

#[cfg(target_os = "macos")]
pub mod render;

#[cfg(target_os = "macos")]
pub mod ui;

/// 纯 CLI 解析层（`windows/host/window_launch.rs` 原样引用，不是 Windows 实现）。
#[cfg(target_os = "macos")]
#[path = "../../../../windows/host/window_launch.rs"]
pub mod window_launch;

#[cfg(target_os = "macos")]
pub mod main_macos;

#[cfg(windows)]
pub mod main_windows;

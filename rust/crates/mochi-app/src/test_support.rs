//! 测试设置使用独立临时文件，避免 SettingsService 在 Drop 时写回用户偏好。
use std::sync::Arc;

use mochi_core::settings::SettingsService;

pub(crate) struct SettingsFixture {
    root: tempfile::TempDir,
}

impl SettingsFixture {
    pub(crate) fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        Self { root }
    }

    /// 先声明 fixture，再声明设置服务，确保服务完成自动保存后才清理目录。
    pub(crate) fn service(&self) -> Arc<SettingsService> {
        Arc::new(SettingsService::new(Some(
            self.root.path().join("settings.json"),
        )))
    }
}

/// The Rust harness has no single application-main scope. This one test-process
/// owner models the real main's runtime across independent test threads; its
/// lifetime matches windows-rs' process-global activation-factory caches. Normal
/// application/embedding owners are RAII and never use this test-only owner.
#[cfg(windows)]
pub(crate) fn keep_winrt_runtime() {
    static RUNTIME: std::sync::OnceLock<Arc<mochi_platform::com::WinRtRuntime>> =
        std::sync::OnceLock::new();
    RUNTIME
        .get_or_init(|| mochi_platform::com::WinRtRuntime::shared().expect("test WinRT runtime"));
}

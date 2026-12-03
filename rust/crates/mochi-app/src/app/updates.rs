//! 更新检查、下载与通知状态。
use super::*;

#[derive(Default)]
pub(super) struct State {
    /// 更新清单检查只在后台线程执行，结果通过 Win32 自定义消息回 UI 线程。
    pub(super) update_rx:
        Option<Receiver<std::result::Result<Option<mochi_core::updates::UpdateInfo>, String>>>,
    /// 安装包下载与 SHA-256 校验在另一条后台线程完成。
    pub(super) update_download_rx: Option<Receiver<std::result::Result<PathBuf, String>>>,
    pub(super) update_check_manual: bool,
    pub(super) update_available: Option<mochi_core::updates::UpdateInfo>,
}

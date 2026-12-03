//! 副窗口宿主、系统托盘、自绘动态库宿主、PDF 侧车与原生窗口启动协调。

pub(crate) mod capture_window;
pub(crate) mod desktop_tray;
pub(crate) mod desktop_window;
pub(crate) mod legacy;
pub(crate) mod native_key_messages;
pub(crate) mod native_surface_host;
pub(crate) mod pdf;
pub(crate) mod window_launch;
pub(crate) mod workspace_layout;

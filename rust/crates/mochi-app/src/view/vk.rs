//! Windows virtual-key 码（u16 字面值）——可移植，macOS 的输入路由也用同一套。
//!
//! 数值照 `windows::Win32::UI::Input::KeyboardAndMouse::VK_*`；`view` 模块
//! 在 macOS 也要编译，所以不能依赖 `windows` crate。
pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_DELETE: u16 = 0x2E;

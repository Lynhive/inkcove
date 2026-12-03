//! 桌面卡片和登录启动所用的常驻入口及单实例路由。
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, POINT, WPARAM,
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

pub const MESSAGE: u32 = WM_APP + 82;
pub const ACTIVATE: u32 = WM_APP + 83;
const ICON_ID: u32 = 84;
#[derive(Default)]
pub struct Tray {
    hwnd: HWND,
    registered: bool,
    blink_blank: bool,
}

fn payload(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    };
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = MESSAGE;
    // SAFETY: 当前进程模块句柄有效；101 为 `MAKEINTRESOURCEW` 整数资源 ID，系统不会将其按指针解引用。
    data.hIcon = unsafe {
        GetModuleHandleW(None)
            .ok()
            .and_then(|m| LoadIconW(Some(m.into()), PCWSTR(101usize as *const u16)).ok())
            .or_else(|| LoadIconW(None, IDI_APPLICATION).ok())
            .unwrap_or_default()
    };
    let text: Vec<_> = mochi_i18n::text("common.tray.tip").encode_utf16().collect();
    data.szTip[..text.len()].copy_from_slice(&text);
    data
}

impl Tray {
    pub fn ensure(&mut self, hwnd: HWND) -> bool {
        if self.registered && self.hwnd == hwnd {
            return true;
        }
        self.clear();
        self.hwnd = hwnd;
        let mut data = payload(hwnd);
        // SAFETY: `data` 的 `cbSize` 已按 `NOTIFYICONDATAW` 填入，引用在同步调用期间有效。
        self.registered = unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() };
        if self.registered {
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            // SAFETY: 图标刚刚完成注册，`data` 指向有效的栈上 `NOTIFYICONDATAW`。
            unsafe {
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
            }
        }
        self.registered
    }
    pub fn refresh_language(&self) {
        if self.registered {
            // SAFETY: 临时 `NOTIFYICONDATAW` 在本次同步调用返回前保持有效。
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &payload(self.hwnd));
            }
        }
    }
    /// 微信级右下角系统托盘闪烁：在应用图标与全透明空白帧之间切换。
    pub fn set_blink_blank(&mut self, blank: bool) {
        if !self.registered || self.blink_blank == blank {
            return;
        }
        self.blink_blank = blank;
        let mut data = payload(self.hwnd);
        if blank {
            let and_mask = [0xFFu8; 32];
            let xor_mask = [0x00u8; 32];
            // SAFETY: 16x16 单色全透明掩码数组长度（16*16/8=32 字节）完全对齐，句柄在 `NIM_MODIFY` 后立即销毁。
            unsafe {
                if let Ok(empty_icon) =
                    CreateIcon(None, 16, 16, 1, 1, and_mask.as_ptr(), xor_mask.as_ptr())
                {
                    data.hIcon = empty_icon;
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
                    let _ = DestroyIcon(empty_icon);
                    return;
                }
            }
        }
        // SAFETY: `data` 在本次调用期间保持有效。
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }
    pub fn available(&self) -> bool {
        self.registered
    }
    pub fn recover(&mut self, hwnd: HWND) -> bool {
        self.registered = false;
        self.ensure(hwnd)
    }
    fn clear(&mut self) {
        if self.registered {
            // SAFETY: 按已注册的 `(hWnd, uID)` 注销托盘图标，临时参数结构在调用期间有效。
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &payload(self.hwnd));
            }
        }
        self.registered = false;
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        self.clear();
    }
}

pub fn event(lp: LPARAM) -> Option<u32> {
    let v = lp.0 as u32;
    (v >> 16 == ICON_ID).then_some(v & 0xffff)
}
pub fn activation(event: u32) -> bool {
    event == NIN_SELECT || event == (NIN_SELECT | 1) || event == WM_LBUTTONDBLCLK
}

pub fn menu(hwnd: HWND, paused: bool) -> u32 {
    // SAFETY: 弹出菜单在当前栈帧创建并在返回前由 `DestroyMenu` 释放；传入的 `HSTRING` 均为以 NUL 结尾的 UTF-16。
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            1,
            &windows::core::HSTRING::from(mochi_i18n::text("common.tray.open")),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            2,
            &windows::core::HSTRING::from(mochi_i18n::text("common.tray.manage")),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            3,
            &windows::core::HSTRING::from(mochi_i18n::text(if paused {
                "common.tray.resume"
            } else {
                "common.tray.hide"
            })),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            4,
            &windows::core::HSTRING::from(mochi_i18n::text("common.tray.quit")),
        );
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd);
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            p.x,
            p.y,
            Some(0),
            hwnd,
            None,
        )
        .0 as u32;
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        selected
    }
}

pub struct Instance(HANDLE);
impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: `self.0` 由 `CreateMutexW` 成功创建且由 `Instance` 独占所有权，仅在此处关闭一次。
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// 返回 `None` 表示已有实例已接管启动；出错时仍可继续正常启动。
pub fn acquire(autostart: bool) -> windows::core::Result<Option<Instance>> {
    // SAFETY: `w!(...)` 编译期常量均以 NUL 结尾；互斥量句柄要么立即由 `CloseHandle` 释放，要么移交 `Instance` 托管。
    unsafe {
        let store = mochi_core::distribution::is_store();
        let mutex_name = if store {
            w!("Local\\MochiStoreDesktop.Instance")
        } else {
            w!("Local\\MochiNativeDesktop.Instance")
        };
        let class_name = if store {
            w!("MochiStoreWindow")
        } else {
            w!("MochiNativeWindow")
        };
        let mutex = CreateMutexW(None, false, mutex_name)?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(hwnd) = FindWindowW(class_name, None) {
                if !autostart {
                    let _ = PostMessageW(Some(hwnd), ACTIVATE, WPARAM(0), LPARAM(0));
                }
                let _ = CloseHandle(mutex);
                return Ok(None);
            }
            // 首个实例可能还在初始化，避免同时启动第二个写入者。
            let _ = CloseHandle(mutex);
            return Ok(None);
        }
        Ok(Some(Instance(mutex)))
    }
}

pub fn isolated() -> bool {
    cfg!(test)
        || [
            "MOCHI_VERIFY_OFFSCREEN",
            "INKCOVE_SETTINGS_FILE",
            "INKCOVE_SETTINGS_PATH",
            "MOCHI_SETTINGS_FILE",
            "MOCHI_SETTINGS_PATH",
        ]
        .iter()
        .any(|k| std::env::var_os(k).is_some())
}

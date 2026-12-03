//! 透传窗口没有本地鼠标消息；只在输入或前台状态变化时唤醒卡片。
use super::*;
use std::{cell::RefCell, collections::BTreeMap};
use windows::Win32::UI::{
    Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
    Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_LMENU, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RMENU,
        VK_XBUTTON1, VK_XBUTTON2,
    },
};

pub(super) const MESSAGE: u32 = WM_APP + 85;
pub(super) const FALLBACK: usize = 0x4d57_414b;

const LEFT_BUTTON: u8 = 1;
const RIGHT_BUTTON: u8 = 2;
const MIDDLE_BUTTON: u8 = 4;
const X1_BUTTON: u8 = 8;
const X2_BUTTON: u8 = 16;

pub(super) fn async_mouse_buttons() -> u8 {
    let mut buttons = 0;
    // SAFETY: GetAsyncKeyState 只读取当前线程可见的系统按键状态。
    unsafe {
        for (key, mask) in [
            (VK_LBUTTON, LEFT_BUTTON),
            (VK_RBUTTON, RIGHT_BUTTON),
            (VK_MBUTTON, MIDDLE_BUTTON),
            (VK_XBUTTON1, X1_BUTTON),
            (VK_XBUTTON2, X2_BUTTON),
        ] {
            if GetAsyncKeyState(key.0 as i32) < 0 {
                buttons |= mask;
            }
        }
    }
    buttons
}

fn update_buttons(buttons: &mut u8, message: u32, mouse_data: u32) {
    let (mask, down) = match message {
        WM_LBUTTONDOWN => (LEFT_BUTTON, true),
        WM_LBUTTONUP => (LEFT_BUTTON, false),
        WM_RBUTTONDOWN => (RIGHT_BUTTON, true),
        WM_RBUTTONUP => (RIGHT_BUTTON, false),
        WM_MBUTTONDOWN => (MIDDLE_BUTTON, true),
        WM_MBUTTONUP => (MIDDLE_BUTTON, false),
        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let mask = match ((mouse_data >> 16) & 0xffff) as u16 {
                XBUTTON1 => X1_BUTTON,
                XBUTTON2 => X2_BUTTON,
                _ => return,
            };
            (mask, message == WM_XBUTTONDOWN)
        }
        _ => return,
    };
    if down {
        *buttons |= mask;
    } else {
        *buttons &= !mask;
    }
}

struct EdgeProbe {
    edge: dock::Edge,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    work: RECT,
    monitor: RECT,
    scale: f32,
}

struct Watch {
    queued: bool,
    locked: bool,
    floating: bool,
    bounds: RECT,
    edge: Option<EdgeProbe>,
    inside: bool,
    near: bool,
    buttons: u8,
}

impl Watch {
    fn pointer(&mut self, point: POINT, buttons: u8, alt: bool) -> bool {
        let inside = point.x >= self.bounds.left
            && point.x < self.bounds.right
            && point.y >= self.bounds.top
            && point.y < self.bounds.bottom;
        let near = self.edge.as_ref().is_some_and(|e| {
            dock::should_trigger_edge_open(
                point,
                e.edge,
                e.x,
                e.y,
                e.width,
                e.height,
                e.work,
                e.monitor,
                e.scale,
                buttons != 0,
            )
        });
        let changed = (self.locked && alt && self.inside != inside)
            || (self.edge.is_some()
                && (self.inside != inside
                    || self.near != near
                    || (near && self.buttons != buttons)));
        self.inside = inside;
        self.near = near;
        self.buttons = buttons;
        changed
    }

    fn post(&mut self, window: isize) {
        if self.queued {
            return;
        }
        // SAFETY: 仅异步投递消息；无效或已销毁窗口会返回错误。
        self.queued = unsafe {
            PostMessageW(Some(HWND(window as *mut _)), MESSAGE, WPARAM(0), LPARAM(0)).is_ok()
        };
    }
}

#[derive(Default)]
struct Watchers {
    windows: BTreeMap<isize, Watch>,
    mouse: Option<HHOOK>,
    keyboard: Option<HHOOK>,
    events: Vec<HWINEVENTHOOK>,
    alt: bool,
    buttons: u8,
}

thread_local! {
    static WATCHERS: RefCell<Watchers> = RefCell::new(Watchers::default());
}

fn notify() {
    WATCHERS.with(|watchers| {
        let Ok(mut watchers) = watchers.try_borrow_mut() else {
            return;
        };
        for (&window, watch) in &mut watchers.windows {
            watch.post(window);
        }
    });
}

// SAFETY: 系统按 HOOKPROC ABI 回调；不检查或修改输入数据，始终传递钩子链。
unsafe extern "system" fn mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: 系统为低级鼠标钩子提供有效的 MSLLHOOKSTRUCT。
        let (point, mouse_data) = unsafe {
            let data = &*(lp.0 as *const MSLLHOOKSTRUCT);
            (data.pt, data.mouseData)
        };
        WATCHERS.with(|watchers| {
            let Ok(mut watchers) = watchers.try_borrow_mut() else {
                return;
            };
            update_buttons(&mut watchers.buttons, wp.0 as u32, mouse_data);
            let (buttons, alt) = (watchers.buttons, watchers.alt);
            for (&window, watch) in &mut watchers.windows {
                if watch.pointer(point, buttons, alt) {
                    watch.post(window);
                }
            }
        });
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

// SAFETY: 非负 code 的 lp 由系统指向有效的 KBDLLHOOKSTRUCT，仅读取虚拟键码。
unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let key = unsafe { (*(lp.0 as *const KBDLLHOOKSTRUCT)).vkCode };
        if [VK_MENU.0 as u32, VK_LMENU.0 as u32, VK_RMENU.0 as u32].contains(&key) {
            WATCHERS.with(|watchers| {
                let Ok(mut watchers) = watchers.try_borrow_mut() else {
                    return;
                };
                let alt = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
                if watchers.alt != alt {
                    watchers.alt = alt;
                    for (&window, watch) in &mut watchers.windows {
                        if watch.locked && watch.inside {
                            watch.post(window);
                        }
                    }
                }
            });
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

// SAFETY: OUTOFCONTEXT WinEvent 在注册它的 UI 线程分发；只合并投递消息。
unsafe extern "system" fn event(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if event != EVENT_OBJECT_LOCATIONCHANGE
        || (object == 0 && hwnd == unsafe { GetForegroundWindow() })
    {
        notify();
    }
}

pub(super) fn watch(hwnd: HWND) {
    // SAFETY: UI 线程读取状态并缓存几何；钩子中不调用窗口查询或渲染逻辑。
    let next = unsafe {
        state(hwnd).and_then(|s| {
            if s.spec.embedded
                || !(s.spec.locked || s.spec.appearance.edge_dock || s.spec.appearance.pinned)
            {
                return None;
            }
            let mut bounds = RECT::default();
            let _ = GetWindowRect(hwnd, &mut bounds);
            let edge = if s.spec.appearance.edge_dock && !s.dock.suspended {
                let mut info = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let monitor = MonitorFromPoint(
                    POINT {
                        x: s.spec.x,
                        y: s.spec.y,
                    },
                    MONITOR_DEFAULTTONEAREST,
                );
                if GetMonitorInfoW(monitor, &mut info).as_bool() {
                    let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                    let (x, y, edge) = dock::edge_position(&s.spec, info.rcWork, scale, 1.0);
                    Some(EdgeProbe {
                        edge,
                        x,
                        y,
                        width: (s.spec.width as f32 * scale) as i32,
                        height: ((if s.spec.appearance.capsule {
                            44.0
                        } else {
                            s.spec.height as f32
                        }) * scale) as i32,
                        work: info.rcWork,
                        monitor: info.rcMonitor,
                        scale,
                    })
                } else {
                    None
                }
            } else {
                None
            };
            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            let buttons = async_mouse_buttons();
            let alt = GetAsyncKeyState(VK_MENU.0 as i32) < 0;
            let mut watch = Watch {
                queued: false,
                locked: s.spec.locked,
                floating: s.spec.appearance.edge_dock || s.spec.appearance.pinned,
                bounds,
                edge,
                inside: false,
                near: false,
                buttons,
            };
            watch.pointer(point, buttons, alt);
            Some((watch, buttons, alt))
        })
    };
    WATCHERS.with(|watchers| {
        let mut watchers = watchers.borrow_mut();
        if let Some((mut watch, buttons, alt)) = next {
            if let Some(old) = watchers.windows.get(&(hwnd.0 as isize)) {
                watch.queued = old.queued;
            }
            watchers.windows.insert(hwnd.0 as isize, watch);
            watchers.buttons = buttons;
            watchers.alt = alt;
        } else {
            watchers.windows.remove(&(hwnd.0 as isize));
        }
        // SAFETY: 钩子属于当前 UI 线程；最后一个观察窗口移除时逐个卸载。
        unsafe {
            let _ = KillTimer(Some(hwnd), FALLBACK);
            if watchers.windows.is_empty() {
                if let Some(hook) = watchers.mouse.take() {
                    let _ = UnhookWindowsHookEx(hook);
                }
                if let Some(hook) = watchers.keyboard.take() {
                    let _ = UnhookWindowsHookEx(hook);
                }
                for hook in watchers.events.drain(..) {
                    let _ = UnhookWinEvent(hook);
                }
                return;
            }
            let module = GetModuleHandleW(None).ok().map(Into::into);
            let need_mouse = watchers
                .windows
                .values()
                .any(|w| w.locked || w.edge.is_some());
            let need_keyboard = watchers.windows.values().any(|w| w.locked);
            let need_events = watchers.windows.values().any(|w| w.floating);
            if !need_mouse {
                if let Some(hook) = watchers.mouse.take() {
                    let _ = UnhookWindowsHookEx(hook);
                }
            } else if watchers.mouse.is_none() {
                watchers.mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0).ok();
            }
            if !need_keyboard {
                if let Some(hook) = watchers.keyboard.take() {
                    let _ = UnhookWindowsHookEx(hook);
                }
            } else if watchers.keyboard.is_none() {
                watchers.keyboard =
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0).ok();
            }
            if !need_events {
                for hook in watchers.events.drain(..) {
                    let _ = UnhookWinEvent(hook);
                }
            } else if watchers.events.len() != 3 {
                for hook in watchers.events.drain(..) {
                    let _ = UnhookWinEvent(hook);
                }
                for (first, last) in [
                    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
                ] {
                    let hook = SetWinEventHook(
                        first,
                        last,
                        None,
                        Some(event),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT,
                    );
                    if !hook.0.is_null() {
                        watchers.events.push(hook);
                    }
                }
            }
            // 安装失败时保留低频恢复入口；成功路径没有常驻轮询。
            let fallback = watchers
                .windows
                .get(&(hwnd.0 as isize))
                .is_some_and(|watch| {
                    ((watch.locked || watch.edge.is_some()) && watchers.mouse.is_none())
                        || (watch.locked && watchers.keyboard.is_none())
                        || (watch.floating && watchers.events.len() != 3)
                });
            if fallback {
                let _ = SetTimer(Some(hwnd), FALLBACK, 400, None);
            }
        }
    });
}

pub(super) fn consume(hwnd: HWND) {
    WATCHERS.with(|watchers| {
        if let Some(watch) = watchers.borrow_mut().windows.get_mut(&(hwnd.0 as isize)) {
            watch.queued = false;
        }
    });
}

pub(super) fn forget(hwnd: HWND) {
    WATCHERS.with(|watchers| {
        watchers.borrow_mut().windows.remove(&(hwnd.0 as isize));
    });
    // 销毁过程中的 state 不再参与注册；用独立清理防止句柄复用。
    WATCHERS.with(|watchers| {
        let mut watchers = watchers.borrow_mut();
        if watchers.windows.is_empty() {
            unsafe {
                if let Some(hook) = watchers.mouse.take() {
                    let _ = UnhookWindowsHookEx(hook);
                }
                if let Some(hook) = watchers.keyboard.take() {
                    let _ = UnhookWindowsHookEx(hook);
                }
                for hook in watchers.events.drain(..) {
                    let _ = UnhookWinEvent(hook);
                }
            }
        }
    });
}

#[cfg(test)]
pub(super) fn watched(hwnd: HWND) -> bool {
    WATCHERS.with(|w| w.borrow().windows.contains_key(&(hwnd.0 as isize)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watcher() -> Watch {
        Watch {
            queued: false,
            locked: true,
            floating: false,
            bounds: RECT {
                left: 100,
                top: 100,
                right: 300,
                bottom: 300,
            },
            edge: None,
            inside: false,
            near: false,
            buttons: 0,
        }
    }

    #[test]
    fn locked_hover_only_wakes_on_alt_boundary_crossings() {
        let mut watch = watcher();
        assert!(!watch.pointer(POINT { x: 120, y: 120 }, 0, false));
        for x in 121..299 {
            assert!(!watch.pointer(POINT { x, y: 120 }, 0, true));
        }
        assert!(watch.pointer(POINT { x: 300, y: 120 }, 0, true));
        assert!(!watch.pointer(POINT { x: 301, y: 120 }, 0, true));
        assert!(watch.pointer(POINT { x: 200, y: 120 }, 0, true));
    }

    #[test]
    fn dock_hotspot_wakes_on_enter_leave_and_drag_release_without_move_polling() {
        let mut watch = watcher();
        watch.locked = false;
        watch.bounds = RECT {
            left: -392,
            top: 100,
            right: 8,
            bottom: 500,
        };
        watch.edge = Some(EdgeProbe {
            edge: dock::Edge::Left,
            x: 0,
            y: 100,
            width: 400,
            height: 400,
            work: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            },
            monitor: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            scale: 1.0,
        });
        assert!(watch.pointer(POINT { x: 2, y: 300 }, 0, false));
        for y in 280..320 {
            assert!(!watch.pointer(POINT { x: 2, y }, 0, false));
        }
        assert!(watch.pointer(POINT { x: 2, y: 300 }, 1, false));
        assert!(!watch.near);
        assert!(watch.pointer(POINT { x: 2, y: 300 }, 0, false));
        assert!(watch.near);
        assert!(watch.pointer(POINT { x: 20, y: 300 }, 0, false));
        assert!(!watch.pointer(POINT { x: 25, y: 300 }, 0, false));
    }

    #[test]
    fn low_level_hook_tracks_every_mouse_button_and_preserves_other_held_buttons() {
        let buttons = [
            (WM_LBUTTONDOWN, WM_LBUTTONUP, 0, LEFT_BUTTON),
            (WM_RBUTTONDOWN, WM_RBUTTONUP, 0, RIGHT_BUTTON),
            (WM_MBUTTONDOWN, WM_MBUTTONUP, 0, MIDDLE_BUTTON),
            (
                WM_XBUTTONDOWN,
                WM_XBUTTONUP,
                u32::from(XBUTTON1) << 16,
                X1_BUTTON,
            ),
            (
                WM_XBUTTONDOWN,
                WM_XBUTTONUP,
                u32::from(XBUTTON2) << 16,
                X2_BUTTON,
            ),
        ];
        let mut state = 0;
        for (down, _, data, mask) in buttons {
            update_buttons(&mut state, down, data);
            assert_eq!(state & mask, mask);
        }
        assert_eq!(
            state,
            LEFT_BUTTON | RIGHT_BUTTON | MIDDLE_BUTTON | X1_BUTTON | X2_BUTTON
        );

        let mut expected = state;
        for (_, up, data, mask) in buttons {
            update_buttons(&mut state, up, data);
            expected &= !mask;
            assert_eq!(state, expected);
        }
        assert_eq!(state, 0);
    }

    #[test]
    fn every_mouse_button_suppresses_edge_open_until_released() {
        let point = POINT { x: 2, y: 300 };
        for mask in [
            LEFT_BUTTON,
            RIGHT_BUTTON,
            MIDDLE_BUTTON,
            X1_BUTTON,
            X2_BUTTON,
        ] {
            let mut watch = watcher();
            watch.locked = false;
            watch.edge = Some(EdgeProbe {
                edge: dock::Edge::Left,
                x: 0,
                y: 100,
                width: 400,
                height: 400,
                work: RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1040,
                },
                monitor: RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                },
                scale: 1.0,
            });

            assert!(!watch.pointer(point, mask, false));
            assert!(!watch.near);
            assert!(watch.pointer(point, 0, false));
            assert!(watch.near);
        }
    }
}

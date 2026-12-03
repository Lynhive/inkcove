//! 桌面卡片真实窗口互拖时的屏幕级磁吸辅助线浮层（点击穿透、置顶透明图层）。

use crate::ui::desktop_cards::snap::SnapGuide;
use crate::ui::layout::Rect;
use std::cell::RefCell;
use std::sync::Once;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect,
    LineTo, MoveToEx, SelectObject, HBRUSH, PAINTSTRUCT, PS_SOLID,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetLayeredWindowAttributes,
    SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, LWA_ALPHA, LWA_COLORKEY,
    SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_PAINT, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const OVERLAY_CLASS: PCWSTR = w!("MochiDesktopSnapOverlay");
const KEY_COLOR: u32 = 0x00010101;

struct OverlayState {
    hwnd: HWND,
    work: Rect,
    guides: Vec<SnapGuide>,
}

thread_local! {
    static OVERLAY: RefCell<Option<OverlayState>> = const { RefCell::new(None) };
}

fn ensure_class() {
    static REGISTER: Once = Once::new();
    // SAFETY: Once 保证窗口类仅注册一次，类名与窗口过程均为进程生命周期有效的静态项。
    REGISTER.call_once(|| unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(overlay_proc),
            hInstance: instance.into(),
            lpszClassName: OVERLAY_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassW(&class);
    });
}

/// 在屏幕工作区 `work` 上展示磁吸线；当 `guides` 为空时立即隐藏。
pub(super) fn show_guides(work: Rect, guides: &[SnapGuide]) {
    if guides.is_empty() || work.is_empty() {
        hide();
        return;
    }
    ensure_class();
    OVERLAY.with(|cell| {
        let mut guard = cell.borrow_mut();
        if guard.is_none() {
            // SAFETY: 窗口类已注册，在当前 UI 线程创建分层穿透浮层窗口并设置色键透明度。
            unsafe {
                let instance = GetModuleHandleW(None).unwrap_or_default();
                let Ok(hwnd) = CreateWindowExW(
                    WS_EX_LAYERED
                        | WS_EX_TRANSPARENT
                        | WS_EX_TOPMOST
                        | WS_EX_TOOLWINDOW
                        | WS_EX_NOACTIVATE,
                    OVERLAY_CLASS,
                    w!(""),
                    WS_POPUP,
                    work.left as i32,
                    work.top as i32,
                    work.width() as i32,
                    work.height() as i32,
                    None,
                    None,
                    Some(instance.into()),
                    None,
                ) else {
                    return;
                };
                let _ = SetLayeredWindowAttributes(
                    hwnd,
                    COLORREF(KEY_COLOR),
                    235,
                    LWA_COLORKEY | LWA_ALPHA,
                );
                *guard = Some(OverlayState {
                    hwnd,
                    work,
                    guides: Vec::new(),
                });
            }
        }
        if let Some(state) = guard.as_mut() {
            let changed = state.work != work || state.guides != guides;
            state.work = work;
            state.guides.clear();
            state.guides.extend_from_slice(guides);
            // SAFETY: state.hwnd 为当前线程 thread_local 持有的有效浮层窗口句柄。
            unsafe {
                let _ = SetWindowPos(
                    state.hwnd,
                    Some(HWND_TOPMOST),
                    work.left as i32,
                    work.top as i32,
                    work.width() as i32,
                    work.height() as i32,
                    SWP_NOACTIVATE,
                );
                let _ = ShowWindow(state.hwnd, SW_SHOWNOACTIVATE);
                if changed {
                    let _ = InvalidateRect(Some(state.hwnd), None, true);
                }
            }
        }
    });
}

/// 隐藏磁吸辅助线窗口。
pub(super) fn hide() {
    OVERLAY.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            state.guides.clear();
            // SAFETY: state.hwnd 为当前线程持有的有效浮层窗口句柄。
            unsafe {
                let _ = ShowWindow(state.hwnd, SW_HIDE);
            }
        }
    });
}

/// 销毁磁吸辅助线窗口（在卡片管理器销毁全部卡片窗口时清理）。
pub(super) fn destroy() {
    OVERLAY.with(|cell| {
        if let Some(state) = cell.borrow_mut().take() {
            // SAFETY: take 取出状态后仅销毁一次浮层窗口句柄。
            unsafe {
                let _ = DestroyWindow(state.hwnd);
            }
        }
    });
}

/// # Safety
/// 由系统在 UI 线程窗口消息派发中回调，`hwnd` 须为有效的磁吸辅助线窗口句柄。
unsafe extern "system" fn overlay_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            OVERLAY.with(|cell| {
                if let Some(state) = cell.borrow().as_ref() {
                    let clear_brush: HBRUSH = CreateSolidBrush(COLORREF(KEY_COLOR));
                    let bounds = RECT {
                        left: 0,
                        top: 0,
                        right: state.work.width() as i32,
                        bottom: state.work.height() as i32,
                    };
                    let _ = FillRect(hdc, &bounds, clear_brush);
                    let _ = DeleteObject(clear_brush.into());

                    // GDI COLORREF 采用 0x00BBGGRR 字节序：0x3b82f6（蓝）-> 0x00f6823b，0x10b981（绿）-> 0x0081b910。
                    let align_pen = CreatePen(PS_SOLID, 2, COLORREF(0x00f6823b));
                    let gap_pen = CreatePen(PS_SOLID, 2, COLORREF(0x0081b910));
                    let ox = state.work.left;
                    let oy = state.work.top;

                    for g in &state.guides {
                        match *g {
                            SnapGuide::Align {
                                vertical: true,
                                pos,
                                start,
                                end,
                            } => {
                                let old = SelectObject(hdc, align_pen.into());
                                let x = (pos - ox).round() as i32;
                                let y1 = (start - oy - 8.0).round() as i32;
                                let y2 = (end - oy + 8.0).round() as i32;
                                let _ = MoveToEx(hdc, x, y1, None);
                                let _ = LineTo(hdc, x, y2);
                                let _ = SelectObject(hdc, old);
                            }
                            SnapGuide::Align {
                                vertical: false,
                                pos,
                                start,
                                end,
                            } => {
                                let old = SelectObject(hdc, align_pen.into());
                                let y = (pos - oy).round() as i32;
                                let x1 = (start - ox - 8.0).round() as i32;
                                let x2 = (end - ox + 8.0).round() as i32;
                                let _ = MoveToEx(hdc, x1, y, None);
                                let _ = LineTo(hdc, x2, y);
                                let _ = SelectObject(hdc, old);
                            }
                            SnapGuide::EqualGap {
                                horizontal: true,
                                first,
                                second,
                                ..
                            } => {
                                let old = SelectObject(hdc, gap_pen.into());
                                for (l, r, cy) in [first, second] {
                                    let x1 = (l - ox).round() as i32;
                                    let x2 = (r - ox).round() as i32;
                                    let y = (cy - oy).round() as i32;
                                    if x2 > x1 {
                                        let _ = MoveToEx(hdc, x1, y, None);
                                        let _ = LineTo(hdc, x2, y);
                                        let _ = MoveToEx(hdc, x1, y - 6, None);
                                        let _ = LineTo(hdc, x1, y + 6);
                                        let _ = MoveToEx(hdc, x2, y - 6, None);
                                        let _ = LineTo(hdc, x2, y + 6);
                                    }
                                }
                                let _ = SelectObject(hdc, old);
                            }
                            SnapGuide::EqualGap {
                                horizontal: false,
                                first,
                                second,
                                ..
                            } => {
                                let old = SelectObject(hdc, gap_pen.into());
                                for (t, b, cx) in [first, second] {
                                    let y1 = (t - oy).round() as i32;
                                    let y2 = (b - oy).round() as i32;
                                    let x = (cx - ox).round() as i32;
                                    if y2 > y1 {
                                        let _ = MoveToEx(hdc, x, y1, None);
                                        let _ = LineTo(hdc, x, y2);
                                        let _ = MoveToEx(hdc, x - 6, y1, None);
                                        let _ = LineTo(hdc, x + 6, y1);
                                        let _ = MoveToEx(hdc, x - 6, y2, None);
                                        let _ = LineTo(hdc, x + 6, y2);
                                    }
                                }
                                let _ = SelectObject(hdc, old);
                            }
                        }
                    }

                    let _ = DeleteObject(align_pen.into());
                    let _ = DeleteObject(gap_pen.into());
                }
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

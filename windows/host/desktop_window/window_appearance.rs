use super::*;

pub(super) fn apply_opacity(hwnd: HWND, spec: &Spec) {
    // 玻璃卡片上的文字保持不透明：窗口本身没有淡出，DWM 模糊的是
    // 它后面的内容，卡片在上面画一层半透明色调。
    // 当窗口处于鼠标穿透态（锁定或抽屉完全收回）时，Win32 跨进程穿透必须保留
    // `WS_EX_LAYERED | WS_EX_TRANSPARENT`，同时对玻璃卡片保持 `LWA_ALPHA = 255` 与 DWM 背景模糊。
    // SAFETY: 短暂只读查询 `s.passthrough`，借用在语句末尾立即释放。
    let passthrough = unsafe { state(hwnd).is_some_and(|s| s.passthrough) };
    let glass = painting::is_glass(spec) && set_blur_behind(hwnd, true);
    // SAFETY: 先通过 Win32 API 更新分层扩展样式与透明度，最后独立借用 `state(hwnd)` 更新渲染器透明标志。
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let layered = WS_EX_LAYERED.0 as isize;
        let transparent = WS_EX_TRANSPARENT.0 as isize;
        if glass {
            if passthrough {
                let target = style | layered | transparent;
                if target != style {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, target);
                }
                let _ = SetLayeredWindowAttributes(
                    hwnd,
                    windows::Win32::Foundation::COLORREF(0),
                    255,
                    LWA_ALPHA,
                );
            } else {
                let cleared = style & !(layered | transparent);
                if cleared != style {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, cleared);
                }
            }
        } else {
            set_blur_behind(hwnd, false);
            let mut target = style | layered;
            if passthrough {
                target |= transparent;
            } else {
                target &= !transparent;
            }
            if target != style {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, target);
            }
            let alpha = ((spec.appearance.opacity as u32 * 255) / 100) as u8;
            let _ = SetLayeredWindowAttributes(
                hwnd,
                windows::Win32::Foundation::COLORREF(0),
                alpha,
                LWA_ALPHA,
            );
        }
        if let Some(s) = state(hwnd) {
            s.glass = glass;
            s.renderer.set_transparent(glass);
        }
    }
    extend_frame(hwnd, glass);
    apply_frame(hwnd, spec);
}

pub(super) fn should_passthrough_input(
    locked: bool,
    context_active: bool,
    alt_down: bool,
    cursor_inside: bool,
    retracted_dock: bool,
) -> bool {
    if context_active {
        return false;
    }
    if locked {
        return !(alt_down && cursor_inside);
    }
    retracted_dock
}

/// 同步窗口的跨进程鼠标穿透状态（`WS_EX_LAYERED | WS_EX_TRANSPARENT`）：
/// - 锁定位置时默认穿透，不遮挡底下桌面图标；按住 `Alt` 悬停卡片时临时恢复可交互；
/// - 贴边抽屉完全收回时穿透，避免拦截最大化窗口边缘滚动条点击。
pub(super) fn sync_mouse_passthrough(hwnd: HWND) {
    // SAFETY: UI 线程分段借用 `state(hwnd)`，在释放可变借用后再执行 `apply_opacity` 与 `invalidate`。
    unsafe {
        let alt_down = windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(
            windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU.0 as i32,
        ) < 0;
        let inside = cursor_inside_window(hwnd);
        let Some((changed_to, spec, repaint)) = state(hwnd).map(|s| {
            let retracted = s.spec.appearance.edge_dock
                && !s.dock.suspended
                && s.dock.progress < 0.05
                && s.dock.reveal_until.is_none();
            let target = should_passthrough_input(
                s.spec.locked,
                s.context_active,
                alt_down,
                inside,
                retracted,
            );
            let changed = s.passthrough != target;
            s.passthrough = target;
            let mut repaint = false;
            if changed {
                if target {
                    s.window_hover = false;
                    s.hover = None;
                    s.pressed = None;
                    repaint = true;
                } else if s.spec.locked && inside {
                    s.window_hover = true;
                    repaint = true;
                }
            }
            (changed.then_some(target), s.spec.clone(), repaint)
        }) else {
            return;
        };

        if changed_to.is_some() {
            apply_opacity(hwnd, &spec);
            if repaint {
                invalidate(hwnd);
            }
        }
        wake::watch(hwnd);
    }
}

/// 若未将玻璃板边框扩展至客户区，DWM 会忽略渲染目标的 alpha 通道，
/// 导致透明清除后的像素呈实心黑并遮挡底层模糊效果。
pub(super) fn extend_frame(hwnd: HWND, glass: bool) {
    use windows::Win32::{Graphics::Dwm::DwmExtendFrameIntoClientArea, UI::Controls::MARGINS};
    let m = if glass { -1 } else { 0 };
    let margins = MARGINS {
        cxLeftWidth: m,
        cxRightWidth: m,
        cyTopHeight: m,
        cyBottomHeight: m,
    };
    // SAFETY: `margins` 为栈上有效 `MARGINS` 结构，`hwnd` 为卡片窗口句柄。
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

/// 切换 DWM 的「背后模糊」强调效果（`SetWindowCompositionAttribute`，
/// 任务栏和开始菜单用的就是它）。这是未公开 API，因此运行时查找；
/// 返回 `false` 表示系统不支持，卡片保持不透明。
pub(super) fn set_blur_behind(hwnd: HWND, enable: bool) -> bool {
    use windows::{core::s, Win32::System::LibraryLoader::GetProcAddress};
    #[repr(C)]
    struct AccentPolicy {
        state: u32,
        flags: u32,
        gradient: u32,
        animation: u32,
    }
    #[repr(C)]
    struct CompositionData {
        attribute: u32,
        data: *mut std::ffi::c_void,
        size: usize,
    }
    type SetComposition = unsafe extern "system" fn(HWND, *mut CompositionData) -> i32;
    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_DISABLED: u32 = 0;
    const ACCENT_ENABLE_BLURBEHIND: u32 = 3;
    // SAFETY: `user32.dll` 常驻当前进程；符号签名与 `#[repr(C)]` 参数布局符合 Windows 10/11 `SetWindowCompositionAttribute` ABI，`policy` 在同步调用期间有效。
    unsafe {
        let Ok(user32) = GetModuleHandleW(w!("user32.dll")) else {
            return false;
        };
        let Some(proc) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) else {
            return false;
        };
        let set: SetComposition = std::mem::transmute(proc);
        let mut policy = AccentPolicy {
            state: if enable {
                ACCENT_ENABLE_BLURBEHIND
            } else {
                ACCENT_DISABLED
            },
            flags: 0,
            gradient: 0,
            animation: 0,
        };
        let mut data = CompositionData {
            attribute: WCA_ACCENT_POLICY,
            data: (&mut policy as *mut AccentPolicy).cast(),
            size: std::mem::size_of::<AccentPolicy>(),
        };
        set(hwnd, &mut data) != 0
    }
}

/// 在 Windows 11 上为卡片应用系统圆角与阴影以呈现桌面小组件外观；
/// 可选的描边由 DWM 沿圆角轮廓绘制，旧版 Windows 会忽略这两个属性。
pub(super) fn apply_frame(hwnd: HWND, spec: &Spec) {
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_EXCLUDED_FROM_PEEK,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWCP_ROUNDSMALL,
        DWM_WINDOW_CORNER_PREFERENCE,
    };
    let corner = if spec.appearance.capsule {
        DWMWCP_ROUND
    } else {
        match spec.appearance.corner_radius {
            0..=2 => DWMWCP_DONOTROUND,
            3..=6 => DWMWCP_ROUNDSMALL,
            _ => DWMWCP_ROUND,
        }
    };
    let border = if spec.appearance.show_border {
        let c = painting::palette(spec).border;
        ((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff)
    } else {
        DWMWA_COLOR_NONE
    };
    let exclude_peek: i32 = 1;
    // SAFETY: 每个 DWM 属性均传入匹配类型的栈上只读指针及精确 4 字节大小。
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            std::mem::size_of_val(&corner) as u32,
        );
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, (&border as *const u32).cast(), 4);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_EXCLUDED_FROM_PEEK,
            (&exclude_peek as *const i32).cast(),
            4,
        );
    }
}

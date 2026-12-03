use super::*;

pub(super) fn clamp_geometry(x: i32, y: i32, width: i32, height: i32, work: RECT) -> RECT {
    let w = width.max(1).min((work.right - work.left).max(1));
    let h = height.max(1).min((work.bottom - work.top).max(1));
    let x = x.clamp(work.left, (work.right - w).max(work.left));
    let y = y.clamp(work.top, (work.bottom - h).max(work.top));
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

pub(super) fn place(hwnd: HWND, spec: &Spec) {
    // SAFETY: 短暂读取 `s.dock` 状态后在释放借用的情况下调用 `SetWindowPos`（其可能同步触发 `WM_SIZE`）。
    unsafe {
        let monitor = MonitorFromPoint(
            POINT {
                x: spec.x,
                y: spec.y,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let width_px = (spec.width as f32 * scale) as i32;
        let height_px = (if spec.appearance.capsule {
            44.0
        } else {
            spec.height as f32
        } * scale) as i32;
        let r = if spec.appearance.edge_dock && state(hwnd).is_some_and(|s| !s.dock.suspended) {
            let progress = state(hwnd).map_or(1.0, |s| s.dock.progress);
            let (x, y, _) = dock::edge_position(spec, info.rcWork, scale, progress);
            RECT {
                left: x,
                top: y,
                right: x + width_px.max(1),
                bottom: y + height_px.max(1),
            }
        } else {
            clamp_geometry(spec.x, spec.y, width_px, height_px, info.rcWork)
        };
        let _ = SetWindowPos(
            hwnd,
            None,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
}

/// # Safety
/// 仅供 `EnumThreadWindows` 同步回调使用，`lp` 必须指向栈上有效的 `(HWND, Vec<RECT>)`。
pub(super) unsafe extern "system" fn collect_sibling_cards(
    hwnd: HWND,
    lp: LPARAM,
) -> windows::core::BOOL {
    // SAFETY: `EnumThreadWindows` 串行执行，`lp` 指向 `sibling_card_rects` 的栈上 `ctx`。
    unsafe {
        let (self_hwnd, rects) = &mut *(lp.0 as *mut (HWND, Vec<RECT>));
        if hwnd != *self_hwnd && IsWindowVisible(hwnd).as_bool() && is_card_window(hwnd) {
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_ok() && r.right > r.left && r.bottom > r.top {
                rects.push(r);
            }
        }
    }
    true.into()
}

pub(super) fn sibling_card_rects(hwnd: HWND) -> Vec<RECT> {
    let mut ctx = (hwnd, Vec::new());
    // SAFETY: `ctx` 在同步 `EnumThreadWindows` 返回前独占存活。
    unsafe {
        let tid = GetWindowThreadProcessId(hwnd, None);
        if tid != 0 {
            let _ = EnumThreadWindows(
                tid,
                Some(collect_sibling_cards),
                LPARAM(&mut ctx as *mut (HWND, Vec<RECT>) as isize),
            );
        }
    }
    ctx.1
}

pub(super) fn best_snap_delta(candidates: impl IntoIterator<Item = i32>, threshold: i32) -> i32 {
    let mut best: Option<i32> = None;
    for delta in candidates {
        if delta.abs() <= threshold && best.is_none_or(|prev| delta.abs() < prev.abs()) {
            best = Some(delta);
        }
    }
    best.unwrap_or(0)
}

pub(super) fn snap_moving(hwnd: HWND, rect: &mut RECT) {
    // SAFETY: `MONITORINFO::cbSize` 已正确初始化，所有显示器与按键查询仅操作栈上数据。
    unsafe {
        if windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x12) < 0 {
            snap_overlay::hide();
            return;
        }
        let monitor = MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            snap_overlay::hide();
            return;
        }
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let threshold = (10.0 * scale).round();
        let margin = (16.0 * scale).round();
        let work = info.rcWork;
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        let siblings: Vec<Rect> = sibling_card_rects(hwnd)
            .into_iter()
            .map(|r| Rect::new(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32))
            .collect();
        let moving = Rect::new(
            rect.left as f32,
            rect.top as f32,
            rect.right as f32,
            rect.bottom as f32,
        );
        let work_rect = Rect::new(
            work.left as f32,
            work.top as f32,
            work.right as f32,
            work.bottom as f32,
        );
        let inset_work = Rect::new(
            work_rect.left + margin,
            work_rect.top + margin,
            (work_rect.right - margin).max(work_rect.left + margin),
            (work_rect.bottom - margin).max(work_rect.top + margin),
        );
        let mut out = crate::ui::desktop_cards::snap::solve_card_snap(
            moving, &siblings, inset_work, threshold,
        );
        if out.guides.is_empty() {
            out = crate::ui::desktop_cards::snap::solve_card_snap(
                moving, &siblings, work_rect, threshold,
            );
        }
        let clamped = clamp_geometry(
            out.rect.left.round() as i32,
            out.rect.top.round() as i32,
            w,
            h,
            work,
        );
        *rect = clamped;
        if IsWindowVisible(hwnd).as_bool() {
            snap_overlay::show_guides(work_rect, &out.guides);
        }
    }
}

pub(super) fn snap_sizing(hwnd: HWND, edge: u32, rect: &mut RECT) {
    // SAFETY: `MONITORINFO::cbSize` 已正确初始化，仅在栈上读写 `rect` 与显示器矩形。
    unsafe {
        if windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x12) < 0 {
            return;
        }
        let monitor = MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let threshold = (10.0 * scale).round() as i32;
        let margin = (16.0 * scale).round() as i32;
        let gap = (12.0 * scale).round() as i32;
        let min_w = (mochi_core::desktop_cards::MIN_CARD_WIDTH as f32 * scale).round() as i32;
        let min_h = (mochi_core::desktop_cards::MIN_CARD_HEIGHT as f32 * scale).round() as i32;
        let work = info.rcWork;
        let siblings = sibling_card_rects(hwnd);

        let left_active = matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT);
        let right_active = matches!(edge, WMSZ_RIGHT | WMSZ_TOPRIGHT | WMSZ_BOTTOMRIGHT);
        let top_active = matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT);
        let bottom_active = matches!(edge, WMSZ_BOTTOM | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT);

        if left_active {
            let mut targets = vec![work.left - rect.left, (work.left + margin) - rect.left];
            for s in &siblings {
                targets.push(s.left - rect.left);
                targets.push((s.right + gap) - rect.left);
            }
            let dx = best_snap_delta(targets, threshold);
            if rect.right - (rect.left + dx) >= min_w {
                rect.left += dx;
            }
        } else if right_active {
            let mut targets = vec![work.right - rect.right, (work.right - margin) - rect.right];
            for s in &siblings {
                targets.push(s.right - rect.right);
                targets.push((s.left - gap) - rect.right);
            }
            let dx = best_snap_delta(targets, threshold);
            if (rect.right + dx) - rect.left >= min_w {
                rect.right += dx;
            }
        }
        if top_active {
            let mut targets = vec![work.top - rect.top, (work.top + margin) - rect.top];
            for s in &siblings {
                targets.push(s.top - rect.top);
                targets.push((s.bottom + gap) - rect.top);
            }
            let dy = best_snap_delta(targets, threshold);
            if rect.bottom - (rect.top + dy) >= min_h {
                rect.top += dy;
            }
        } else if bottom_active {
            let mut targets = vec![
                work.bottom - rect.bottom,
                (work.bottom - margin) - rect.bottom,
            ];
            for s in &siblings {
                targets.push(s.bottom - rect.bottom);
                targets.push((s.top - gap) - rect.bottom);
            }
            let dy = best_snap_delta(targets, threshold);
            if (rect.bottom + dy) - rect.top >= min_h {
                rect.bottom += dy;
            }
        }
    }
}

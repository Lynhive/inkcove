use super::*;

fn cursor_target_is_self(hwnd: HWND, target: WPARAM) -> bool {
    target.0 == hwnd.0 as usize
}

pub(super) extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: 桌面卡片窗口过程在 UI 线程串行分发：`WM_NCCREATE`/`WM_WINDOWPOSCHANGING`/`WM_MOVING`/`WM_SIZING`/`WM_GETMINMAXINFO`/`WM_DPICHANGED` 的 `lp` 指针由内核保证有效，`WM_NCDESTROY` 清零 `GWLP_USERDATA` 并在 `owned == true` 时唯一释放 `Box<State>`。
    unsafe {
        match msg {
            WM_NCCREATE => {
                let cs = &*(lp.0 as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_NCDESTROY => {
                if let Some(s) = state(hwnd) {
                    if !s.input_font.is_invalid() {
                        let _ = DeleteObject(s.input_font.into());
                    }
                    if !s.input_brush.is_invalid() {
                        let _ = DeleteObject(s.input_brush.into());
                    }
                }
                let _ = KillTimer(Some(hwnd), dock::TIMER_ID);
                let _ = KillTimer(Some(hwnd), LIVE_TIMER);
                let _ = KillTimer(Some(hwnd), wake::FALLBACK);
                wake::forget(hwnd);
                let p = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut State;
                if !p.is_null() && (*p).owned {
                    drop(Box::from_raw(p));
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_NCCALCSIZE => LRESULT(0),
            WM_ERASEBKGND | WM_NCACTIVATE => LRESULT(1),
            WM_NCPAINT => LRESULT(0),
            WM_ACTIVATE => {
                dock::tick(hwnd);
                live::sync(hwnd);
                invalidate(hwnd);
                LRESULT(0)
            }
            shortcut_icon::READY => {
                invalidate(hwnd);
                LRESULT(0)
            }
            tree::READY => {
                if let Some(s) = state(hwnd) {
                    if tree::ready(s, wp.0) {
                        invalidate(hwnd);
                    }
                }
                LRESULT(0)
            }
            WM_TIMER if wp.0 == dock::TIMER_ID => {
                dock::tick(hwnd);
                LRESULT(0)
            }
            wake::MESSAGE => {
                wake::consume(hwnd);
                dock::refresh_visibility(hwnd);
                dock::tick(hwnd);
                sync_mouse_passthrough(hwnd);
                LRESULT(0)
            }
            WM_TIMER if wp.0 == wake::FALLBACK => {
                dock::refresh_visibility(hwnd);
                dock::tick(hwnd);
                sync_mouse_passthrough(hwnd);
                LRESULT(0)
            }
            WM_TIMER if wp.0 == LIVE_TIMER => {
                live::tick(hwnd);
                LRESULT(0)
            }
            WM_TIMECHANGE | WM_SETTINGCHANGE => {
                live::tick(hwnd);
                dock::configure(hwnd);
                LRESULT(0)
            }
            WM_COMMAND => {
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_CONTEXTMENU => {
                context::menu(hwnd);
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(if state(hwnd).is_some_and(|s| {
                widgets::has_chat(&s.view)
                    || folder::enabled(&s.view)
                    || s.active_input != InputMode::None
                    || (!s.spec.appearance.capsule
                        && s.view.module == Some(mochi_core::desktop_cards::Module::Search))
            }) {
                MA_ACTIVATE
            } else {
                MA_NOACTIVATE
            } as isize),
            WM_DROPFILES => {
                widgets::drop_files(hwnd, wp);
                LRESULT(0)
            }
            WM_CTLCOLOREDIT => {
                if let Some(s) = state(hwnd) {
                    let p = painting::palette(&widgets::chat_spec(&s.spec, &s.view));
                    let dc = HDC(wp.0 as *mut _);
                    let rgb = |c: u32| {
                        windows::Win32::Foundation::COLORREF(
                            ((c & 255) << 16) | (c & 0xff00) | ((c >> 16) & 255),
                        )
                    };
                    SetTextColor(dc, rgb(p.foreground));
                    SetBkColor(dc, rgb(p.surface));
                    if !s.input_brush.is_invalid() {
                        let _ = DeleteObject(s.input_brush.into());
                    }
                    s.input_brush = CreateSolidBrush(rgb(p.surface));
                    return LRESULT(s.input_brush.0 as isize);
                }
                LRESULT(0)
            }
            WM_LBUTTONDBLCLK => {
                let (x, y) = platform::mouse_dips(hwnd, lp);
                if let Some(hit @ Hit::Row(..)) = state(hwnd)
                    .filter(|s| folder::enabled(&s.view))
                    .and_then(|s| painting::hit(s, area(hwnd), x, y))
                {
                    folder::pointer_up(hwnd, &hit);
                    folder::send(hwnd, folder::Command::Open);
                    return LRESULT(0);
                }
                if let Some(Hit::Widget(id, _)) =
                    state(hwnd).and_then(|s| painting::hit(s, area(hwnd), x, y))
                {
                    activate(
                        hwnd,
                        Hit::Widget(id, mochi_core::desktop_cards::studio::Trigger::DoubleClick),
                    );
                }
                LRESULT(0)
            }
            WM_SYSCOMMAND if (wp.0 & 0xfff0) == SC_MINIMIZE as usize => LRESULT(0),
            WM_WINDOWPOSCHANGING => {
                if state(hwnd).is_some_and(|s| {
                    !s.allow_z && !s.spec.appearance.edge_dock && !s.spec.appearance.pinned
                }) {
                    (*(lp.0 as *mut WINDOWPOS)).flags |= SWP_NOZORDER;
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_NCHITTEST => {
                let (x, y) = platform::screen_to_client_dips(
                    hwnd,
                    (lp.0 as u16 as i16) as f32,
                    ((lp.0 >> 16) as u16 as i16) as f32,
                );
                let a = area(hwnd);
                if let Some(s) = state(hwnd) {
                    if !s.spec.locked && (!s.spec.appearance.edge_dock || s.dock.progress >= 1.0) {
                        if s.spec.appearance.capsule {
                            return LRESULT(if painting::hit(s, a, x, y).is_none() {
                                HTCAPTION
                            } else {
                                HTCLIENT
                            } as isize);
                        }
                        let edge = 5.0;
                        let l = x < edge;
                        let r = x >= a.right - edge;
                        let t = y < edge;
                        let b = y >= a.bottom - edge;
                        let resize = match (l, r, t, b) {
                            (true, _, true, _) => HTTOPLEFT,
                            (_, true, true, _) => HTTOPRIGHT,
                            (true, _, _, true) => HTBOTTOMLEFT,
                            (_, true, _, true) => HTBOTTOMRIGHT,
                            (true, _, _, _) => HTLEFT,
                            (_, true, _, _) => HTRIGHT,
                            (_, _, true, _) => HTTOP,
                            (_, _, _, true) => HTBOTTOM,
                            _ => 0,
                        };
                        if resize != 0 {
                            return LRESULT(resize as isize);
                        }
                        if y < painting::drag_header_bottom(&s.spec, &s.view, a)
                            && painting::hit(s, a, x, y).is_none()
                        {
                            return LRESULT(HTCAPTION as isize);
                        }
                    }
                }
                LRESULT(HTCLIENT as isize)
            }
            WM_MOVING => {
                snap_moving(hwnd, &mut *(lp.0 as *mut RECT));
                LRESULT(1)
            }
            WM_SIZING => {
                snap_sizing(hwnd, wp.0 as u32, &mut *(lp.0 as *mut RECT));
                LRESULT(1)
            }
            WM_GETMINMAXINFO => {
                let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                let m = &mut *(lp.0 as *mut MINMAXINFO);
                m.ptMinTrackSize = POINT {
                    x: (mochi_core::desktop_cards::MIN_CARD_WIDTH as f32 * scale) as i32,
                    y: (if state(hwnd).is_some_and(|s| s.spec.appearance.capsule) {
                        44.0
                    } else {
                        mochi_core::desktop_cards::MIN_CARD_HEIGHT as f32
                    } * scale) as i32,
                };
                m.ptMaxTrackSize = POINT {
                    x: (mochi_core::desktop_cards::MAX_CARD_WIDTH as f32 * scale) as i32,
                    y: (mochi_core::desktop_cards::MAX_CARD_HEIGHT as f32 * scale) as i32,
                };
                LRESULT(0)
            }
            WM_ENTERSIZEMOVE => {
                if let Some(s) = state(hwnd) {
                    s.dragging = true;
                    s.dock.hold_open();
                }
                dock::tick(hwnd);
                LRESULT(0)
            }
            WM_EXITSIZEMOVE => {
                snap_overlay::hide();
                if let Some(s) = state(hwnd) {
                    s.dragging = false;
                    let inside = cursor_inside_window(hwnd);
                    if s.window_hover != inside {
                        s.window_hover = inside;
                        invalidate(hwnd);
                    }
                }
                emit_geometry(hwnd);
                dock::tick(hwnd);
                sync_mouse_passthrough(hwnd);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                if let Some(s) = state(hwnd) {
                    s.renderer
                        .set_window_dpi((wp.0 & 0xffff) as u32, (wp.0 >> 16) as u32);
                }
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                if state(hwnd).is_some_and(|s| s.spec.appearance.edge_dock && !s.dragging) {
                    dock::tick(hwnd);
                } else {
                    emit_geometry(hwnd);
                }
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_SIZE => {
                widgets::sync_input(hwnd);
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                if let Some(s) = state(hwnd) {
                    s.renderer.resize(
                        (r.right - r.left).max(1) as u32,
                        (r.bottom - r.top).max(1) as u32,
                    );
                }
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                if let Some(spec) = state(hwnd).map(|s| s.spec.clone()) {
                    place(hwnd, &spec);
                }
                if state(hwnd).is_some_and(|s| s.spec.appearance.edge_dock) {
                    dock::tick(hwnd);
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut ps);
                let a = area(hwnd);
                if let Some(s) = state(hwnd) {
                    let dock_edge = dock::retracted_edge(s, hwnd);
                    let spotlight = s
                        .spotlight_until
                        .is_some_and(|until| std::time::Instant::now() < until);
                    s.list.clear();
                    painting::paint_window(
                        &mut s.list,
                        &s.spec,
                        &s.view,
                        a,
                        s.offset,
                        s.hover.as_ref(),
                        s.focused.as_ref(),
                        s.window_hover,
                    );
                    composer::paint(
                        s.composer,
                        &mut s.list,
                        &s.spec,
                        &s.view,
                        a,
                        s.live_runtime.caret_visible,
                    );
                    let p = painting::palette(&s.spec);
                    if s.glass {
                        s.list.translucent_fills(p.surface_muted, 0xffffff, 0.10);
                    }
                    if let Some(edge) = dock_edge {
                        painting::paint_dock_indicator(&mut s.list, a, edge, &p);
                    }
                    if spotlight {
                        painting::paint_spotlight(&mut s.list, a, &p);
                    }
                    let _ = s.renderer.present(hwnd, p.surface, &s.list);
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_NCMOUSEMOVE => {
                dock::tick(hwnd);
                sync_mouse_passthrough(hwnd);
                let changed = state(hwnd).is_some_and(|s| {
                    let prev = s.window_hover;
                    s.window_hover = true;
                    !prev
                });
                let mut t = windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<
                        windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT,
                    >() as u32,
                    dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE
                        | windows::Win32::UI::Input::KeyboardAndMouse::TME_NONCLIENT,
                    hwndTrack: hwnd,
                    ..Default::default()
                };
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent(&mut t);
                if changed {
                    invalidate(hwnd);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            0x02A2 => {
                dock::tick(hwnd);
                sync_mouse_passthrough(hwnd);
                // WM_NCMOUSELEAVE：从 5px 边框滑入客户区时不闪烁悬停栏。
                if !cursor_inside_window(hwnd) {
                    let changed = state(hwnd).is_some_and(|s| std::mem::take(&mut s.window_hover));
                    if changed {
                        invalidate(hwnd);
                    }
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                dock::tick(hwnd);
                sync_mouse_passthrough(hwnd);
                let (x, y) = platform::mouse_dips(hwnd, lp);
                let entered_window = state(hwnd).is_some_and(|s| {
                    let prev = s.window_hover;
                    s.window_hover = true;
                    !prev
                });
                if folder::pointer_move(hwnd, x, y) {
                    if entered_window {
                        invalidate(hwnd);
                    }
                    return LRESULT(0);
                }
                if shortcuts::pointer_move(hwnd, x, y) {
                    if entered_window {
                        invalidate(hwnd);
                    }
                    return LRESULT(0);
                }
                if state(hwnd).is_some_and(|s| s.composer_drag) {
                    composer::pointer(hwnd, x, y, true);
                    if entered_window {
                        invalidate(hwnd);
                    }
                    return LRESULT(0);
                }
                let a = area(hwnd);
                let changed = state(hwnd).is_some_and(|s| {
                    let h = painting::hit(s, a, x, y);
                    let c = s.hover != h;
                    if c {
                        if let Some(Hit::Widget(id, _)) = &s.hover {
                            let _ = s.tx.send(Event {
                                card: s.spec.id.clone(),
                                kind: EventKind::Widget(
                                    id.clone(),
                                    mochi_core::desktop_cards::studio::Trigger::MouseLeave,
                                ),
                            });
                        }
                        if let Some(Hit::Widget(id, _)) = &h {
                            let _ = s.tx.send(Event {
                                card: s.spec.id.clone(),
                                kind: EventKind::Widget(
                                    id.clone(),
                                    mochi_core::desktop_cards::studio::Trigger::MouseEnter,
                                ),
                            });
                        }
                        let _ = PostMessageW(Some(s.owner), MESSAGE, WPARAM(0), LPARAM(0));
                    }
                    s.hover = h;
                    c
                });
                let mut t = windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<
                        windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT,
                    >() as u32,
                    dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE,
                    hwndTrack: hwnd,
                    ..Default::default()
                };
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent(&mut t);
                if changed || entered_window {
                    invalidate(hwnd);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                dock::tick(hwnd);
                sync_mouse_passthrough(hwnd);
                let mut changed = false;
                if let Some(s) = state(hwnd) {
                    if !s.dragging && !cursor_inside_window(hwnd) && s.window_hover {
                        s.window_hover = false;
                        changed = true;
                    }
                    if let Some(hit) = s.hover.take() {
                        changed = true;
                        if let Hit::Widget(id, _) = hit {
                            emit(
                                hwnd,
                                EventKind::Widget(
                                    id,
                                    mochi_core::desktop_cards::studio::Trigger::MouseLeave,
                                ),
                            );
                        }
                    }
                }
                if changed {
                    invalidate(hwnd);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = platform::mouse_dips(hwnd, lp);
                folder::pointer_down(hwnd, x, y);
                shortcuts::pointer_down(hwnd, x, y);
                if composer::pointer(hwnd, x, y, false) {
                    if let Some(s) = state(hwnd) {
                        s.composer_drag = true;
                    }
                    windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
                    return LRESULT(0);
                }
                let a = area(hwnd);
                let cancel_inline = state(hwnd).is_some_and(|s| {
                    matches!(s.active_input, InputMode::AddTask | InputMode::QuickNote)
                        && utility_views::active_inline_box(&s.spec, &s.view, a, s.active_input)
                            .is_none_or(|bar| !bar.contains(x, y))
                        && s.composer
                            .map(composer::value)
                            .unwrap_or_default()
                            .trim()
                            .is_empty()
                });
                if cancel_inline {
                    exit_inline_input(hwnd, true);
                }
                if let Some(s) = state(hwnd) {
                    s.pressed = painting::hit(s, a, x, y);
                }
                windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if shortcuts::pointer_up(hwnd) {
                    return LRESULT(0);
                }
                if state(hwnd).is_some_and(|s| std::mem::take(&mut s.composer_drag)) {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                    return LRESULT(0);
                }
                let (x, y) = platform::mouse_dips(hwnd, lp);
                let a = area(hwnd);
                let h = state(hwnd).and_then(|s| {
                    let h = painting::hit(s, a, x, y);
                    let pressed = s.pressed.take();
                    h.filter(|v| Some(v) == pressed.as_ref())
                });
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                if let Some(h) = h {
                    if !folder::pointer_up(hwnd, &h) {
                        activate(hwnd, h);
                    }
                }
                if let Some(s) = state(hwnd) {
                    s.folder_drag = None;
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                snap_overlay::hide();
                if let Some(s) = state(hwnd) {
                    s.folder_drag = None;
                    s.composer_drag = false;
                    s.pressed = None;
                    s.shortcut_drag = None;
                    s.view.shortcut_insertion = None;
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let delta = ((wp.0 >> 16) & 0xffff) as u16 as i16;
                let a = area(hwnd);
                if msg == WM_MOUSEHWHEEL || wp.0 & 4 != 0 {
                    let mut point = POINT {
                        x: lp.0 as u16 as i16 as i32,
                        y: (lp.0 >> 16) as u16 as i16 as i32,
                    };
                    let _ = ScreenToClient(hwnd, &mut point);
                    let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                    if let Some(s) = state(hwnd) {
                        chat::scroll(
                            &s.spec,
                            &mut s.view,
                            a,
                            s.offset,
                            point.x as f32 / scale,
                            point.y as f32 / scale,
                            delta as f32 / 120.0
                                * 48.0
                                * if msg == WM_MOUSEHWHEEL { 1.0 } else { -1.0 },
                        );
                    }
                    invalidate(hwnd);
                    return LRESULT(0);
                }
                if let Some(s) = state(hwnd) {
                    let max = painting::scroll_max(&s.spec, &s.view, a);
                    s.offset = if delta > 0 {
                        s.offset.saturating_sub(36)
                    } else {
                        (s.offset + 36).min(max)
                    };
                }
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_KEYDOWN => {
                if folder::key(hwnd, wp.0) {
                    return LRESULT(0);
                }
                let a = area(hwnd);
                let mut action = None;
                if let Some(s) = state(hwnd) {
                    match wp.0 {
                        9 | 38 | 40 => {
                            let hits = painting::controls_with_chrome(
                                &s.spec,
                                &s.view,
                                a,
                                s.offset,
                                s.window_hover,
                            );
                            let prev = wp.0 == 38
                                || (wp.0 == 9
                                    && windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(
                                        0x10,
                                    ) < 0);
                            let at = s
                                .focused
                                .as_ref()
                                .and_then(|h| hits.iter().position(|(_, v)| v == h));
                            if !hits.is_empty() {
                                let i = match (at, prev) {
                                    (Some(i), true) => (i + hits.len() - 1) % hits.len(),
                                    (Some(i), false) => (i + 1) % hits.len(),
                                    (None, true) => hits.len() - 1,
                                    _ => 0,
                                };
                                s.focused = Some(hits[i].1.clone());
                            }
                        }
                        13 | 32 => action = s.focused.clone(),
                        27 => s.focused = None,
                        _ => {}
                    }
                }
                if let Some(h) = action {
                    activate(hwnd, h);
                }
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_SETCURSOR if !cursor_target_is_self(hwnd, wp) => LRESULT(0),
            WM_SETCURSOR if lp.0 & 0xffff == HTCLIENT as isize => {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let _ = ScreenToClient(hwnd, &mut p);
                let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                let a = area(hwnd);
                let clickable = state(hwnd).is_some_and(|s| {
                    painting::hit(s, a, p.x as f32 / scale, p.y as f32 / scale).is_some()
                });
                if let Ok(c) = LoadCursorW(None, if clickable { IDC_HAND } else { IDC_ARROW }) {
                    SetCursor(Some(c));
                }
                LRESULT(1)
            }
            WM_CLOSE => {
                emit(hwnd, EventKind::Hide);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_leaves_child_setcursor_messages_to_the_child_window() {
        let parent = HWND(1 as _);
        let child = HWND(2 as _);

        assert!(!cursor_target_is_self(parent, WPARAM(child.0 as usize)));
        assert!(cursor_target_is_self(child, WPARAM(child.0 as usize)));
        assert!(cursor_target_is_self(parent, WPARAM(parent.0 as usize)));
    }
}

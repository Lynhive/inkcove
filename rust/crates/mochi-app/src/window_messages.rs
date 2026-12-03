//! 主窗口的 Win32 消息分发。

use super::*;

pub(super) fn wndproc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: 主窗口过程在 UI 线程串行分发：`WM_NCCALCSIZE`/`WM_NCCREATE`/`WM_DPICHANGED`/`WM_DROPFILES` 的指针与句柄由系统保证有效；
    // `GWLP_USERDATA` 持有 `Rc<WindowApp>`，每次消息处理在栈上克隆 `Rc` 并使用 `try_borrow_mut()` 避免重入可变别名 UB 与销毁期 UAF。
    unsafe {
        match msg {
            // ---------- 无边框窗口 ----------
            //
            // 将非客户区缩为 0 以隐藏原生标题栏和边框，同时保留标准窗口的
            // 阴影、贴靠、Aero Snap 与最大化动画效果。
            // 这是 Electron `titleBarStyle: 'hidden'` 在 Win32 上的等价实现。
            WM_NCCALCSIZE if wparam.0 != 0 => {
                let params = lparam.0 as *mut NCCALCSIZE_PARAMS;
                let rect = &mut (*params).rgrc[0];
                // 最大化时必须把边框让出来，否则内容会被挤到屏幕外
                if IsZoomed(hwnd).as_bool() {
                    let b = frame_border(hwnd);
                    rect.left += b;
                    rect.right -= b;
                    rect.top += b;
                    rect.bottom -= b;
                } else {
                    // 左右下保留 1px 让系统仍画出细边；顶部全吃掉（那才是标题栏）
                    rect.bottom -= 1;
                }
                LRESULT(0)
            }
            WM_NCHITTEST => {
                // 坐标是屏幕坐标
                let (x, y) =
                    screen_to_client_dips(hwnd, lo_word_signed(lparam), hi_word_signed(lparam));
                let (w, h) = client_size_dips(hwnd);
                let dpi = dpi_for_window(hwnd);
                let border = to_dips(frame_border(hwnd) as f32, dpi);

                // 四边/四角的调整区；窗口最大化时禁用拖边调整。
                if !IsZoomed(hwnd).as_bool() {
                    if let Some(zone) = resize_zone(x, y, w, h, border) {
                        return LRESULT(zone as isize);
                    }
                }

                // 标题栏作为拖动区时需排除三个窗口按钮与 AI 开关区域，
                // 避免 HTCAPTION 拦截鼠标点击并将其转为窗口拖拽。
                if y < ui::chrome::configured_layout().title_bar_height {
                    let viewport = Rect::new(0.0, 0.0, w, h);
                    if caption_buttons(viewport).iter().any(|b| b.contains(x, y)) {
                        return LRESULT(HTCLIENT as isize);
                    }
                    if with_app_mut(hwnd, |app| app.hit_is_titlebar_button(x, y)).unwrap_or(false) {
                        return LRESULT(HTCLIENT as isize);
                    }
                    return LRESULT(HTCAPTION as isize);
                }
                LRESULT(HTCLIENT as isize)
            }

            // ---------- 生命周期 ----------
            WM_NCCREATE => {
                // 把 App 所有权从 CreateWindowExW 的 lpParam 转移到 GWLP_USERDATA
                let cs = lparam.0 as *const CREATESTRUCTW;
                if !cs.is_null() && !(*cs).lpCreateParams.is_null() {
                    let params = &mut *((*cs).lpCreateParams as *mut AppCreateParams);
                    if let Some(shared) = params.app.take() {
                        SetWindowLongPtrW(
                            hwnd,
                            GWLP_USERDATA,
                            std::rc::Rc::into_raw(shared) as isize,
                        );
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_CREATE => {
                windows::Win32::UI::Shell::DragAcceptFiles(hwnd, true);
                with_app_mut(hwnd, |app| {
                    let launch = window_launch::current();
                    let deferred = launch.defer_workspace();
                    app.initialize_workspace(hwnd, deferred);
                    app.install_capture(hwnd);
                    if !launch.secondary {
                        app.desktop_initialize(hwnd);
                    }
                    if !deferred {
                        app.start_foreground_services();
                    }
                    apply_timers(hwnd, app);
                });
                LRESULT(0)
            }
            WM_DESTROY => {
                capture_window::release_hotkey(hwnd.0 as isize);
                let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *const WindowApp;
                if !ptr.is_null() {
                    let rc = std::rc::Rc::from_raw(ptr);
                    if let Ok(mut app) = rc.app.try_borrow_mut() {
                        app.shutdown_accessibility();
                    }
                    drop(rc);
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            WM_NCDESTROY => {
                // 兜底回收：若 WM_NCCREATE 已写入 GWLP_USERDATA 但窗口在 WM_DESTROY 前异常终止，仍保证不泄漏。
                let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *const WindowApp;
                if !ptr.is_null() {
                    drop(std::rc::Rc::from_raw(ptr));
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_GETOBJECT => {
                if let Some(Some(result)) =
                    with_app_mut(hwnd, |app| app.handle_wm_getobject(hwnd, wparam, lparam))
                {
                    return result;
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_SETFOCUS => {
                defer_window_input(hwnd, DeferredWindowInput::REFRESH);
                let _ = with_app_mut(hwnd, |_| {});
                redraw(hwnd);
                LRESULT(0)
            }
            WM_KILLFOCUS => {
                let _ = KillTimer(Some(hwnd), CARET_TIMER);
                platform::clear_system_caret();
                defer_window_input(
                    hwnd,
                    DeferredWindowInput::LOST_FOCUS | DeferredWindowInput::CANCEL_POINTER,
                );
                let _ = with_app_mut(hwnd, |_| {});
                redraw(hwnd);
                LRESULT(0)
            }
            WM_ACTIVATE => {
                if wparam.0 & 0xffff != WA_INACTIVE as usize {
                    defer_window_input(
                        hwnd,
                        DeferredWindowInput::ACTIVATE | DeferredWindowInput::REFRESH,
                    );
                } else {
                    defer_window_input(hwnd, DeferredWindowInput::CANCEL_POINTER);
                }
                let _ = with_app_mut(hwnd, |_| {});
                redraw(hwnd);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }

            desktop_window::MESSAGE => {
                if with_app_mut(hwnd, |app| app.desktop_handle_events()).unwrap_or(false) {
                    redraw(hwnd);
                }
                LRESULT(0)
            }
            desktop_window::READY => {
                with_app_mut(hwnd, |app| {
                    app.desktop_take_results();
                });
                redraw(hwnd);
                LRESULT(0)
            }
            desktop_tray::ACTIVATE => {
                with_app_mut(hwnd, |app| {
                    app.desktop_show_main();
                });
                redraw(hwnd);
                LRESULT(0)
            }
            desktop_tray::MESSAGE => {
                if let Some(event) = desktop_tray::event(lparam) {
                    let action = if event == WM_CONTEXTMENU || event == WM_RBUTTONUP {
                        let paused = with_app(hwnd, |a| a.desktop_paused()).unwrap_or(false);
                        desktop_tray::menu(hwnd, paused)
                    } else {
                        0
                    };
                    with_app_mut(hwnd, |app| {
                        app.desktop_tray_action(action);
                    });
                }
                redraw(hwnd);
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                with_app_mut(hwnd, |app| {
                    app.desktop_display_changed();
                });
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            // ---------- 后台线程投回来的消息 ----------
            platform::WM_APP_NOTIFICATION_DELIVER => {
                with_app_mut(hwnd, |app| {
                    app.deliver_native_notification(hwnd);
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            platform::WM_APP_OPEN_NOTIFICATION_CENTER => {
                with_app_mut(hwnd, |app| {
                    app.desktop_show_main();
                    app.open_notification_center();
                    after_input(hwnd, app);
                });
                LRESULT(0)
            }
            WM_APP_HOME_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_home_analytics();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            WM_APP_FILES_CHANGED => {
                with_app_mut(hwnd, |app| {
                    app.on_files_changed();
                    app.desktop_mark_stale();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            WM_COPYDATA => {
                if let Some(payload) = platform::deep_link::decode_copydata_payload(lparam) {
                    let handled = with_app_mut(hwnd, |app| {
                        app.activate_workspace(hwnd);
                        match payload {
                            platform::deep_link::CopyDataPayload::DeepLink(url) => {
                                app.open_link(&url);
                            }
                            platform::deep_link::CopyDataPayload::OpenFiles(paths) => {
                                app.open_external_files_in_tabs(hwnd, &paths);
                            }
                            platform::deep_link::CopyDataPayload::TransferTab(transfer) => {
                                app.receive_transferred_tab(hwnd, transfer);
                            }
                        }
                        redraw(hwnd);
                    })
                    .is_some();
                    if handled {
                        return LRESULT(1);
                    }
                }
                LRESULT(0)
            }
            platform::WM_APP_QUICK_OPEN_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_quick_open_catalog();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            platform::WM_APP_EXTERNAL_AGENT_LOGS_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_external_agent_updates();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            WM_APP_INDEX_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_workspace_index_updates();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            platform::WM_APP_WORKFLOWS_READY => {
                with_app_mut(hwnd, |app| {
                    let changed = app.workflows_timer();
                    apply_timers(hwnd, app);
                    if changed && IsWindowVisible(hwnd).as_bool() {
                        redraw(hwnd);
                    }
                });
                LRESULT(0)
            }
            platform::WM_APP_BASE_AUTOMATION_READY => {
                with_app_mut(hwnd, |app| {
                    let changed = app.automation_ready();
                    apply_timers(hwnd, app);
                    if changed && IsWindowVisible(hwnd).as_bool() {
                        redraw(hwnd);
                    }
                });
                LRESULT(0)
            }
            WM_APP_UPDATE_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_update_result();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            WM_APP_UPDATE_DOWNLOAD_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_update_download_result();
                    redraw(hwnd);
                });
                LRESULT(0)
            }

            // ---------- 绘制与尺寸 ----------
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                let mut painted = false;
                let mut deferred_repaint = false;
                if IsWindowVisible(hwnd).as_bool() && app_rc(hwnd).is_some() {
                    // 首帧缩放会同步触发 WM_SIZE，必须在调用 `scale_window_to_dpi` 前释放借用。
                    let need_initial_scale = with_app_mut(hwnd, |app| {
                        app.activate_workspace(hwnd);
                        app.claim_initial_size()
                    });
                    if need_initial_scale == Some(true) {
                        platform::scale_window_to_dpi(hwnd);
                    }
                    if need_initial_scale.is_some() {
                        painted = with_app_mut(hwnd, |app| {
                            let _ = app.paint(hwnd);
                            app.sync_accessibility(hwnd);
                            apply_timers(hwnd, app);
                            apply_caret_timer(hwnd, app);
                        })
                        .is_some();
                    }
                    deferred_repaint = !painted;
                }
                let _ = EndPaint(hwnd, &ps);
                // 组合串可能让文本换行、滚动或改变 AI 输入框高度。只有这一帧
                // 完成排版后拿到的 caret 才是输入法候选窗的最终坐标。
                if painted {
                    sync_ime_position(hwnd);
                } else if deferred_repaint {
                    // 模态泵可能仍持有外层 App 借用；归还后再失效，避免空绘循环。
                    defer_window_input(hwnd, DeferredWindowInput::REPAINT);
                }
                LRESULT(0)
            }
            WM_SIZE => {
                with_app_mut(hwnd, |app| {
                    app.resize(
                        (lparam.0 & 0xFFFF) as u32,
                        ((lparam.0 >> 16) & 0xFFFF) as u32,
                    );
                    let visible = !IsIconic(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool();
                    app.on_interactive_visibility_change(visible);
                    if !visible {
                        let _ = KillTimer(Some(hwnd), platform::TIMER_INTERACTIVE);
                    }
                    apply_timers(hwnd, app);
                });
                LRESULT(0)
            }
            WM_SHOWWINDOW => {
                with_app_mut(hwnd, |app| {
                    let visible = wparam.0 != 0 && !IsIconic(hwnd).as_bool();
                    app.on_interactive_visibility_change(visible);
                    if !visible {
                        let _ = KillTimer(Some(hwnd), platform::TIMER_INTERACTIVE);
                    }
                    apply_timers(hwnd, app);
                });
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            // 擦除交给 D2D 的 Clear，让系统擦会闪
            WM_ERASEBKGND => LRESULT(1),
            WM_DPICHANGED => {
                // 系统给出建议矩形，照做即可保持逻辑尺寸不跳。下一帧的
                // Renderer::ensure_target 会在构建 Chrome/layout 前把 D2D
                // target DPI 同步到新的窗口 DPI；这里必须主动失效，否则
                // 同尺寸的跨显示器移动可能没有 WM_SIZE/重绘可依赖。
                let dpi_x = (wparam.0 & 0xFFFF) as u32;
                let dpi_y = ((wparam.0 >> 16) & 0xFFFF) as u32;
                with_app_mut(hwnd, |app| {
                    app.on_dpi_changed(dpi_x, dpi_y);
                });
                let rc = lparam.0 as *const RECT;
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    (*rc).left,
                    (*rc).top,
                    (*rc).right - (*rc).left,
                    (*rc).bottom - (*rc).top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                redraw(hwnd);
                LRESULT(0)
            }

            // ---------- 鼠标 ----------
            WM_LBUTTONDOWN => {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
                platform::complete_ime(hwnd);
                let (x, y) = mouse_dips(hwnd, lparam);
                // 先完成状态更新并释放 `RefMut<App>`，再执行可能同步触发 WM_SIZE/WM_ACTIVATE 的 Win32 API。
                if let Some((dragging, caption_action)) = with_app_mut(hwnd, |app| {
                    app.sync_input_window_focus(window_has_input_focus(hwnd));
                    app.on_click(x, y);
                    let dragging = app.is_dragging();
                    let action = app.take_caption_action();
                    after_input(hwnd, app);
                    (dragging, action)
                }) {
                    // 拖动期间指针会移出手柄甚至移出窗口，不捕获就会中途丢掉
                    if dragging {
                        SetCapture(hwnd);
                    }
                    if let Some(action) = caption_action {
                        apply_caption_action(hwnd, action);
                    }
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let mut tracking = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    ..Default::default()
                };
                let _ = TrackMouseEvent(&mut tracking);
                let (x, y) = mouse_dips(hwnd, lparam);
                if with_app_mut(hwnd, |app| app.on_mouse_move(x, y)).unwrap_or(false) {
                    redraw(hwnd);
                }
                LRESULT(0)
            }
            windows::Win32::UI::Controls::WM_MOUSELEAVE => {
                if with_app_mut(hwnd, |app| app.on_pointer_leave()).unwrap_or(false) {
                    redraw(hwnd);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (x, y) = mouse_dips(hwnd, lparam);
                let release_capture = with_app_mut(hwnd, |app| {
                    if app.on_control_pointer_up() {
                        redraw(hwnd);
                    }
                    if app.on_base_pointer_up() {
                        redraw(hwnd);
                    }
                    if app.on_schedule_pointer_up() {
                        redraw(hwnd);
                    }
                    if app.release_command_review(x, y) {
                        after_input(hwnd, app);
                        return false;
                    }
                    if app.is_dragging() {
                        app.end_drag_at(x, y);
                        apply_timers(hwnd, app);
                        redraw(hwnd);
                        return true;
                    }
                    false
                })
                .unwrap_or(false);
                if release_capture {
                    let _ = ReleaseCapture();
                }
                LRESULT(0)
            }
            WM_LBUTTONDBLCLK => {
                platform::complete_ime(hwnd);
                let (x, y) = mouse_dips(hwnd, lparam);
                with_app_mut(hwnd, |app| {
                    app.on_double_click(x, y);
                    after_input(hwnd, app);
                });
                LRESULT(0)
            }
            WM_RBUTTONDOWN => {
                platform::complete_ime(hwnd);
                let (x, y) = mouse_dips(hwnd, lparam);
                let release_capture = with_app_mut(hwnd, |app| {
                    app.on_right_click(x, y);
                    redraw(hwnd);
                    !app.is_dragging()
                        && windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == hwnd
                })
                .unwrap_or(false);
                if release_capture {
                    let _ = ReleaseCapture();
                }
                LRESULT(0)
            }
            WM_MBUTTONUP => {
                platform::complete_ime(hwnd);
                let (x, y) = mouse_dips(hwnd, lparam);
                with_app_mut(hwnd, |app| {
                    if app.on_middle_click(x, y) {
                        after_input(hwnd, app);
                    }
                });
                LRESULT(0)
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                defer_window_input(hwnd, DeferredWindowInput::CANCEL_POINTER);
                let _ = with_app_mut(hwnd, |_| {});
                if msg == WM_CANCELMODE
                    && windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == hwnd
                {
                    let _ = ReleaseCapture();
                }
                redraw(hwnd);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_DROPFILES => {
                use std::os::windows::ffi::OsStringExt;
                use windows::Win32::UI::Shell::{
                    DragFinish, DragQueryFileW, DragQueryPoint, HDROP,
                };
                let drop = HDROP(wparam.0 as *mut _);
                let mut point = windows::Win32::Foundation::POINT::default();
                let client = DragQueryPoint(drop, &mut point).as_bool();
                let count = DragQueryFileW(drop, u32::MAX, None);
                let mut paths = Vec::new();
                if client {
                    for i in 0..count {
                        let length = DragQueryFileW(drop, i, None);
                        if length > 0 && length < 32768 {
                            let mut buffer = vec![0u16; length as usize + 1];
                            let n = DragQueryFileW(drop, i, Some(&mut buffer));
                            paths.push(std::path::PathBuf::from(std::ffi::OsString::from_wide(
                                &buffer[..n as usize],
                            )));
                        }
                    }
                }
                DragFinish(drop);
                if client {
                    with_app_mut(hwnd, |app| {
                        let dpi = dpi_for_window(hwnd);
                        app.on_dropped_files(
                            paths,
                            to_dips(point.x as f32, dpi),
                            to_dips(point.y as f32, dpi),
                        );
                        redraw(hwnd);
                    });
                }
                LRESULT(0)
            }
            WM_MOUSEHWHEEL => {
                let (x, y) =
                    screen_to_client_dips(hwnd, lo_word_signed(lparam), hi_word_signed(lparam));
                if with_app_mut(hwnd, |app| {
                    app.on_horizontal_wheel(x, y, ((wparam.0 >> 16) & 0xffff) as i16)
                })
                .unwrap_or(false)
                {
                    redraw(hwnd);
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_MOUSEWHEEL => {
                // WM_MOUSEWHEEL 携带的是屏幕坐标（其余鼠标消息均为客户区坐标），
                // 必须转换为客户区坐标后才能正确命中窗口内区域。
                let (x, y) =
                    screen_to_client_dips(hwnd, lo_word_signed(lparam), hi_word_signed(lparam));
                with_app_mut(hwnd, |app| {
                    app.on_wheel(x, y, ((wparam.0 >> 16) & 0xFFFF) as i16);
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            WM_SETCURSOR => {
                // 子 EDIT 的消息会先传给父窗口；它的 IBeam 由原生控件维护。
                if wparam.0 != hwnd.0 as usize {
                    return LRESULT(0);
                }
                // 仅处理直接命中主窗口客户区的消息。
                if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                    let (x, y) = cursor_pos_dips(hwnd);
                    if let Some(cursor) = with_app_mut(hwnd, |app| app.cursor_for(x, y)).flatten() {
                        if let Ok(h) = LoadCursorW(None, cursor) {
                            SetCursor(Some(h));
                            return LRESULT(1);
                        }
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }

            // ---------- 键盘 ----------
            WM_SYSKEYDOWN => {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                let handled = with_app_mut(hwnd, |app| {
                    if app.on_key_down(hwnd, wparam.0 as u16, shift, ctrl, true) {
                        after_input(hwnd, app);
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
                if handled {
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_SYSCHAR => {
                if with_app_mut(hwnd, |app| app.take_suppressed_alt_char()).unwrap_or(false) {
                    LRESULT(0)
                } else {
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            }
            WM_KEYDOWN => {
                // VK_PROCESSKEY 必须交给 DefWindowProc，由 IME 处理按键并发送组合消息。
                if wparam.0 as u16 == VK_PROCESSKEY.0 {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                }
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                let key = wparam.0 as u16;
                // 长按 F8 产生的自动连发不得立即关闭刚启动的录音，仅由首次按下触发。
                if key == 0x77
                    && !ctrl
                    && !shift
                    && GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU.0 as i32)
                        >= 0
                    && (lparam.0 as u32) & (1 << 30) != 0
                    && with_app_mut(hwnd, |app| app.should_suppress_voice_key_repeat())
                        .unwrap_or(false)
                {
                    return LRESULT(0);
                }
                if ctrl {
                    platform::complete_ime(hwnd);
                }
                let outcome = with_app_mut(hwnd, |app| {
                    // 顶层作用域先处理；未消费的编辑器按键继续交给窗口。
                    let alt =
                        GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU.0 as i32)
                            < 0;
                    let handled = app.on_key_down(hwnd, key, shift, ctrl, alt);
                    if handled {
                        let release_capture = key == 0x1b
                            && !app.is_dragging()
                            && windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == hwnd;
                        after_input(hwnd, app);
                        Some(release_capture)
                    } else {
                        None
                    }
                })
                .flatten();
                if let Some(release_capture) = outcome {
                    if release_capture {
                        let _ = ReleaseCapture();
                    }
                    return LRESULT(0);
                }
                // 未消费的按键交由系统默认处理，以支持系统快捷键、菜单键与无障碍功能。
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_CHAR => {
                with_app_mut(hwnd, |app| {
                    if app.on_utf16_char(wparam.0 as u16) {
                        after_input(hwnd, app);
                    }
                });
                LRESULT(0)
            }
            WM_UNICHAR => {
                if wparam.0 == 0xffff {
                    return LRESULT(1);
                }
                if let Some(ch) = char::from_u32(wparam.0 as u32) {
                    with_app_mut(hwnd, |app| {
                        if app.on_char(ch) {
                            after_input(hwnd, app);
                        }
                    });
                }
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == desktop_window::TIMER {
                    with_app_mut(hwnd, |app| {
                        app.desktop_tick();
                    });
                    return LRESULT(0);
                }
                if wparam.0 == CARET_TIMER {
                    let _ = KillTimer(Some(hwnd), CARET_TIMER);
                    if with_app_mut(hwnd, |app| {
                        app.sync_input_window_focus(window_has_input_focus(hwnd));
                        app.paint_caret_tick(hwnd);
                        apply_caret_timer(hwnd, app);
                    })
                    .is_none()
                    {
                        // 模态嵌套期间借用仍在外层；下一帧自愈焦点并恢复必要的闪烁计时。
                        defer_window_input(hwnd, DeferredWindowInput::REPAINT);
                    }
                    return LRESULT(0);
                }
                // Borrow conflicts leave the timer armed; its next delivery must
                // still run the one-shot work after the modal App borrow returns.
                with_app_mut(hwnd, |app| {
                    let _ = KillTimer(Some(hwnd), wparam.0);
                    let needs_redraw = app.on_timer(hwnd, wparam.0);
                    apply_timers(hwnd, app);
                    if needs_redraw {
                        redraw(hwnd);
                    }
                });
                LRESULT(0)
            }
            WM_APP_SEARCH_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_search_result();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            WM_APP_AI_EVENT => {
                with_app_mut(hwnd, |app| {
                    let needs_redraw = app.take_ai_events();
                    app.agenda_poll_reports();
                    app.inbox_poll_ai_triage();
                    apply_timers(hwnd, app);
                    if needs_redraw {
                        redraw(hwnd);
                    }
                });
                LRESULT(0)
            }
            platform::WM_APP_LINKS_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_backlinks();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            platform::WM_APP_PEER_READY => {
                with_app_mut(hwnd, |app| {
                    if app.take_peer_worker_events(hwnd) {
                        apply_timers(hwnd, app);
                        redraw(hwnd);
                    }
                });
                LRESULT(0)
            }
            WM_QUERYENDSESSION => {
                LRESULT(with_app_mut(hwnd, |app| app.prepare_close()).unwrap_or(true) as isize)
            }
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    let _ = with_app_mut(hwnd, |app| app.prepare_close());
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let close = with_app_mut(hwnd, |app| {
                    !app.desktop_close_to_tray() && app.prepare_close()
                });
                if close == Some(true) {
                    let _ = DestroyWindow(hwnd);
                } else {
                    redraw(hwnd);
                }
                LRESULT(0)
            }
            crate::capture_window::OPEN_ITEM => {
                with_app_mut(hwnd, |app| {
                    app.open_capture_item();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            WM_HOTKEY if wparam.0 == 1 => {
                platform::complete_ime(hwnd);
                with_app_mut(hwnd, |app| {
                    app.show_capture();
                });
                LRESULT(0)
            }
            platform::WM_APP_MCP_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_mcp_test();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            desktop_window::shortcut_icon::READY => {
                with_app_mut(hwnd, |app| {
                    app.desktop_icons_ready();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            platform::WM_APP_OBJECT_PICKER_READY => {
                with_app_mut(hwnd, |app| {
                    app.poll_object_picker();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            platform::WM_APP_PLUGINS => {
                if with_app_mut(hwnd, |app| app.poll_plugins()).unwrap_or(false) {
                    redraw(hwnd);
                }
                LRESULT(0)
            }
            platform::WM_APP_CLOUD_SYNC => {
                if with_app_mut(hwnd, |app| app.on_cloud_sync_event()).unwrap_or(false) {
                    redraw(hwnd);
                }
                LRESULT(0)
            }
            platform::WM_APP_PROVIDER_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_provider_test();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            platform::WM_APP_PROVIDER_MODELS_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_provider_models();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            platform::WM_APP_FILE_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_file_jobs();
                    if app.take_deferred_close() {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            platform::WM_APP_EDITOR_AI_READY => {
                with_app_mut(hwnd, |app| {
                    app.take_editor_ai();
                    after_input(hwnd, app);
                });
                LRESULT(0)
            }
            WM_APP_PDF_EVENT => {
                with_app_mut(hwnd, |app| {
                    app.on_pdf_event();
                    redraw(hwnd);
                });
                LRESULT(0)
            }

            // ---------- 输入法 ----------
            //
            // IME 组合串由编辑器绘制；候选窗口位置随文本光标更新。
            WM_IME_STARTCOMPOSITION => {
                with_app_mut(hwnd, |app| {
                    app.on_ime_start();
                });
                // 处理组合开始消息，抑制系统默认组合窗口，避免与编辑器重复绘制。
                let _ = windows::Win32::Graphics::Gdi::UpdateWindow(hwnd);
                sync_ime_position(hwnd);
                LRESULT(0)
            }
            WM_IME_COMPOSITION => {
                let flags = lparam.0 as u32;
                with_app_mut(hwnd, |app| {
                    app.input_activity();
                    // 先看有没有提交结果。同一条消息可能既带结果又带新的组合串
                    // （连续上屏时），所以两个分支都要查，不能 else if
                    if flags & GCS_RESULTSTR.0 != 0 {
                        if let Some(text) = platform::ime_string(hwnd, GCS_RESULTSTR.0) {
                            app.on_ime_commit(&text);
                        }
                    }
                    if flags & (GCS_COMPSTR.0 | windows::Win32::UI::Input::Ime::GCS_CURSORPOS.0)
                        != 0
                    {
                        let text = platform::ime_string(hwnd, GCS_COMPSTR.0).unwrap_or_default();
                        let cursor = platform::ime_cursor(hwnd, &text);
                        app.on_ime_composition(&text, cursor);
                    }
                    redraw(hwnd);
                });
                sync_ime_position(hwnd);
                // 返回 0 表示"我处理了"，系统不再画自己的组合窗口
                LRESULT(0)
            }
            WM_IME_ENDCOMPOSITION => {
                with_app_mut(hwnd, |app| {
                    app.on_ime_cancel();
                    redraw(hwnd);
                });
                LRESULT(0)
            }
            WM_IME_SETCONTEXT => {
                // 清除 ISC_SHOWUICOMPOSITIONWINDOW，抑制系统默认组合串窗口，避免与自绘编辑区重复渲染。
                let masked = LPARAM(lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
                DefWindowProcW(hwnd, msg, wparam, masked)
            }
            WM_IME_NOTIFY => {
                use windows::Win32::UI::Input::Ime::{IMN_CHANGECANDIDATE, IMN_OPENCANDIDATE};
                if wparam.0 == IMN_OPENCANDIDATE as usize
                    || wparam.0 == IMN_CHANGECANDIDATE as usize
                {
                    sync_ime_position(hwnd);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_INPUTLANGCHANGE => {
                let result = DefWindowProcW(hwnd, msg, wparam, lparam);
                sync_ime_position(hwnd);
                result
            }

            _ if with_app(hwnd, |a| {
                a.desktop_taskbar_message() != 0 && a.desktop_taskbar_message() == msg
            })
            .unwrap_or(false) =>
            {
                with_app_mut(hwnd, |app| {
                    app.desktop_taskbar_recreated();
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

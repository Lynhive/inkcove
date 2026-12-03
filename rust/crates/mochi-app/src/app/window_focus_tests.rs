use super::*;
use crate::{with_app_mut, WindowApp, CARET_TIMER};
use windows::core::w;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetUpdateRect, InvalidateRect, ValidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;

// Use the real application dispatch after installing App, while keeping startup,
// hotkey registration and quit messages out of these isolated native fixtures.
extern "system" fn fixture_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *const WindowApp;
        if !ptr.is_null() {
            unsafe {
                drop(std::rc::Rc::from_raw(ptr));
            }
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if matches!(msg, WM_NCCREATE | WM_CREATE | WM_DESTROY)
        || unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } == 0
    {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    } else {
        crate::wndproc(hwnd, msg, wparam, lparam)
    }
}

struct NativeApp {
    hwnd: HWND,
    state: crate::SharedApp,
    _settings: crate::test_support::SettingsFixture,
}

impl NativeApp {
    fn new() -> Self {
        static CLASS: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        CLASS.get_or_init(|| unsafe {
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(None).unwrap().into(),
                lpszClassName: w!("MochiFocusRegression"),
                lpfnWndProc: Some(fixture_wndproc),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
        });
        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("MochiFocusRegression"),
                w!("Mochi focus regression"),
                WS_OVERLAPPEDWINDOW,
                -32000,
                -32000,
                640,
                480,
                None,
                None,
                Some(GetModuleHandleW(None).unwrap().into()),
                None,
            )
            .unwrap()
        };
        app.hwnd_raw = hwnd.0 as isize;
        app.initial_sized = true;
        let state = std::rc::Rc::new(WindowApp::new(app));
        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                std::rc::Rc::into_raw(state.clone()) as isize,
            );
        }
        Self {
            hwnd,
            state,
            _settings: settings,
        }
    }

    fn show_and_focus(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetFocus(Some(self.hwnd));
            assert_eq!(GetFocus(), self.hwnd);
        }
    }

    fn seed_caret(&self) {
        let mut app = self.state.app.borrow_mut();
        let caret = Rect::from_size(20.0, 20.0, 1.0, 24.0);
        app.list.caret(caret, 0);
        app.input_feedback
            .geometry(Some(caret), crate::ui::input_feedback::now_ms());
    }
}

impl Drop for NativeApp {
    fn drop(&mut self) {
        unsafe {
            // WM_CLOSE may already have destroyed this fixture and released its window-side Rc.
            if GetWindowLongPtrW(self.hwnd, GWLP_USERDATA)
                == std::rc::Rc::as_ptr(&self.state) as isize
            {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

#[test]
fn painting_without_a_native_window_keeps_the_fixture_focus_state() {
    let settings = crate::test_support::SettingsFixture::new();
    let mut app = App::with_settings(settings.service()).unwrap();
    app.renderer.prepare_snapshot(640, 480, 96.0).unwrap();
    app.input_window_focus(true);
    app.paint(HWND::default()).unwrap();
    assert!(app.input_feedback.is_focused());
}

#[test]
fn native_parent_setcursor_preserves_the_child_edit_ibeam() {
    let window = NativeApp::new();
    window.show_and_focus();
    unsafe {
        let child = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_VISIBLE,
            10,
            10,
            160,
            30,
            Some(window.hwnd),
            None,
            None,
            None,
        )
        .unwrap();
        let ibeam = LoadCursorW(None, IDC_IBEAM).unwrap();
        let previous = SetCursor(Some(ibeam));
        let result = SendMessageW(
            window.hwnd,
            WM_SETCURSOR,
            Some(WPARAM(child.0 as usize)),
            Some(LPARAM(HTCLIENT as isize | ((WM_MOUSEMOVE as isize) << 16))),
        );
        assert_eq!(result, LRESULT(0));
        assert_eq!(GetCursor(), ibeam);
        let _ = SetCursor(Some(LoadCursorW(None, IDC_ARROW).unwrap()));
        let _ = SendMessageW(
            child,
            WM_SETCURSOR,
            Some(WPARAM(child.0 as usize)),
            Some(LPARAM(HTCLIENT as isize | ((WM_MOUSEMOVE as isize) << 16))),
        );
        assert_eq!(GetCursor(), ibeam);
        SetCursor(Some(previous));
        DestroyWindow(child).unwrap();
    }
}

#[test]
fn native_tray_restore_releases_app_before_show_and_focus_messages() {
    let window = NativeApp::new();
    window.seed_caret();
    with_app_mut(window.hwnd, |app| {
        app.desktop_tray_action(1);
        assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
    })
    .unwrap();
    assert!(unsafe { IsWindowVisible(window.hwnd) }.as_bool());
    assert_eq!(unsafe { GetFocus() }, window.hwnd);
    let app = window.state.app.borrow();
    assert!(app.input_feedback.is_focused());
    assert_eq!(window.state.deferred_input.get(), 0);
}

#[test]
fn native_modal_reentry_preserves_focus_loss_capture_cancel_and_one_repaint() {
    let window = NativeApp::new();
    let modal = NativeApp::new();
    window.show_and_focus();
    window.seed_caret();
    with_app_mut(window.hwnd, |app| {
        app.focus = Focus::SidebarSearch;
        app.on_ime_start();
        app.on_ime_composition("未提交", "未提交".len());
        app.window_motion
            .press(Some(Rect::from_size(0.0, 0.0, 20.0, 20.0)));
        unsafe {
            let _ = EnableWindow(window.hwnd, false);
            modal.show_and_focus();
            let _ = SendMessageW(
                window.hwnd,
                WM_CAPTURECHANGED,
                Some(WPARAM(0)),
                Some(LPARAM(modal.hwnd.0 as isize)),
            );
            let _ = InvalidateRect(Some(window.hwnd), None, false);
            let _ = SendMessageW(window.hwnd, WM_PAINT, Some(WPARAM(0)), Some(LPARAM(0)));
            assert!(
                !GetUpdateRect(window.hwnd, None, false).as_bool(),
                "blocked paint must not invalidate itself in the modal pump"
            );
            let _ = SendMessageW(
                window.hwnd,
                WM_TIMER,
                Some(WPARAM(CARET_TIMER)),
                Some(LPARAM(0)),
            );
            assert!(!GetUpdateRect(window.hwnd, None, false).as_bool());
            let _ = EnableWindow(window.hwnd, true);
            let _ = SetFocus(Some(window.hwnd));
        }
        assert!(
            app.side.search.buffer.composition().is_some(),
            "nested messages must wait for the active App borrow"
        );
    })
    .unwrap();
    assert_eq!(window.state.deferred_input.get(), 0);
    let mut app = window.state.app.borrow_mut();
    assert!(app.side.search.buffer.composition().is_none());
    assert!(!app.window_motion.release());
    assert!(app
        .input_feedback
        .visible(crate::ui::input_feedback::now_ms(), None));
    assert!(unsafe { GetUpdateRect(window.hwnd, None, false) }.as_bool());
}

#[test]
fn native_paint_and_click_recover_focus_even_without_a_new_setfocus_message() {
    let window = NativeApp::new();
    window.show_and_focus();
    window.state.app.borrow_mut().input_window_focus(false);
    unsafe {
        let _ = InvalidateRect(Some(window.hwnd), None, false);
        let _ = SendMessageW(window.hwnd, WM_PAINT, Some(WPARAM(0)), Some(LPARAM(0)));
    }
    assert!(!window.state.app.borrow_mut().input_window_focus(true));
    window.state.app.borrow_mut().input_window_focus(false);
    unsafe {
        let _ = SendMessageW(
            window.hwnd,
            WM_LBUTTONDOWN,
            Some(WPARAM(0)),
            Some(LPARAM((4 << 16) | 4)),
        );
        let _ = SendMessageW(
            window.hwnd,
            WM_LBUTTONUP,
            Some(WPARAM(0)),
            Some(LPARAM((4 << 16) | 4)),
        );
    }
    assert!(!window.state.app.borrow_mut().input_window_focus(true));
}

#[test]
fn native_caret_timer_recovers_focus_then_stops_while_owner_is_disabled() {
    let window = NativeApp::new();
    window.show_and_focus();
    window.seed_caret();
    window.state.app.borrow_mut().input_window_focus(false);
    unsafe {
        let _ = SendMessageW(
            window.hwnd,
            WM_TIMER,
            Some(WPARAM(CARET_TIMER)),
            Some(LPARAM(0)),
        );
    }
    assert!(!window.state.app.borrow_mut().input_window_focus(true));
    if crate::platform::caret_blink_period().is_some() {
        assert!(unsafe { KillTimer(Some(window.hwnd), CARET_TIMER) }.is_ok());
    }
    unsafe {
        let _ = EnableWindow(window.hwnd, false);
        let _ = SendMessageW(
            window.hwnd,
            WM_TIMER,
            Some(WPARAM(CARET_TIMER)),
            Some(LPARAM(0)),
        );
    }
    let app = window.state.app.borrow();
    assert!(!app
        .input_feedback
        .visible(crate::ui::input_feedback::now_ms(), None));
    assert_eq!(app.caret_timer_delay(), None);
    assert!(unsafe { KillTimer(Some(window.hwnd), CARET_TIMER) }.is_err());
    let _ = unsafe { ValidateRect(Some(window.hwnd), None) };
}

#[test]
fn native_one_shot_timer_survives_a_borrow_conflict() {
    let window = NativeApp::new();
    with_app_mut(window.hwnd, |app| {
        app.ai.panel.located = Some("pending-locator".into());
        unsafe {
            assert_ne!(
                SetTimer(
                    Some(window.hwnd),
                    crate::platform::TIMER_AI_LOCATOR,
                    60_000,
                    None
                ),
                0
            );
            let _ = SendMessageW(
                window.hwnd,
                WM_TIMER,
                Some(WPARAM(crate::platform::TIMER_AI_LOCATOR)),
                Some(LPARAM(0)),
            );
            assert!(
                KillTimer(Some(window.hwnd), crate::platform::TIMER_AI_LOCATOR).is_ok(),
                "blocked delivery must leave its timer armed"
            );
            assert_ne!(
                SetTimer(
                    Some(window.hwnd),
                    crate::platform::TIMER_AI_LOCATOR,
                    60_000,
                    None
                ),
                0
            );
        }
        assert_eq!(app.ai.panel.located.as_deref(), Some("pending-locator"));
    })
    .unwrap();
    unsafe {
        let _ = SendMessageW(
            window.hwnd,
            WM_TIMER,
            Some(WPARAM(crate::platform::TIMER_AI_LOCATOR)),
            Some(LPARAM(0)),
        );
        assert!(KillTimer(Some(window.hwnd), crate::platform::TIMER_AI_LOCATOR).is_err());
    }
    assert!(window.state.app.borrow().ai.panel.located.is_none());
}

#[test]
fn native_modal_wake_consumes_the_only_file_result_and_restores_tray() {
    const RESULT: &str = "nested-file-result";
    let window = NativeApp::new();
    with_app_mut(window.hwnd, |app| {
        app.file_jobs
            .submit(std::path::PathBuf::new(), window.hwnd.0 as isize, || {
                anyhow::bail!(RESULT)
            });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let mut message = MSG::default();
            if unsafe {
                PeekMessageW(
                    &mut message,
                    Some(window.hwnd),
                    crate::platform::WM_APP_FILE_READY,
                    crate::platform::WM_APP_FILE_READY,
                    PM_REMOVE,
                )
            }
            .as_bool()
            {
                unsafe {
                    DispatchMessageW(&message);
                }
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "file worker did not post its wake"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        unsafe {
            // Duplicate channel wakes merge, while the following activation keeps its place.
            let _ = SendMessageW(
                window.hwnd,
                crate::platform::WM_APP_FILE_READY,
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            );
            let _ = SendMessageW(
                window.hwnd,
                crate::desktop_tray::MESSAGE,
                Some(WPARAM(0)),
                Some(LPARAM(((84 << 16) | WM_LBUTTONDBLCLK) as isize)),
            );
        }
        assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        assert!(!app
            .notifications
            .view
            .history
            .entries
            .iter()
            .any(|notice| notice.message == RESULT));
    })
    .unwrap();
    let app = window.state.app.borrow();
    let notice = app
        .notifications
        .view
        .history
        .entries
        .iter()
        .find(|notice| notice.message == RESULT)
        .unwrap();
    assert_eq!(notice.occurrences, 1);
    assert!(app.file_jobs.take().is_empty());
    assert!(unsafe { IsWindowVisible(window.hwnd) }.as_bool());
    assert_eq!(window.state.deferred_messages.next(), None);
}

#[test]
fn native_shared_borrow_releases_its_deferred_activation() {
    let window = NativeApp::new();
    crate::with_app(window.hwnd, |_| unsafe {
        let _ = SendMessageW(
            window.hwnd,
            crate::desktop_tray::ACTIVATE,
            Some(WPARAM(0)),
            Some(LPARAM(0)),
        );
        assert!(!IsWindowVisible(window.hwnd).as_bool());
    })
    .unwrap();
    assert!(unsafe { IsWindowVisible(window.hwnd) }.as_bool());
    assert_eq!(window.state.deferred_messages.next(), None);
}

#[test]
fn native_notification_click_during_modal_borrow_opens_the_center_on_return() {
    use windows::Win32::UI::Shell::NIN_BALLOONUSERCLICK;
    let window = NativeApp::new();
    with_app_mut(window.hwnd, |app| unsafe {
        let _ = SendMessageW(
            window.hwnd,
            crate::platform::WM_APP_NOTIFICATION_CLICK,
            Some(WPARAM(0)),
            Some(LPARAM(((42 << 16) | NIN_BALLOONUSERCLICK) as isize)),
        );
        assert!(!app.notification_open());
    })
    .unwrap();
    assert!(window.state.app.borrow().notification_open());
    assert!(unsafe { IsWindowVisible(window.hwnd) }.as_bool());
}

#[test]
fn native_deferred_close_commits_the_active_inline_edit_before_destroying() {
    let window = NativeApp::new();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("deferred-close.md");
    std::fs::write(&path, "公式 $x+1$ 结尾\n").unwrap();
    with_app_mut(window.hwnd, |app| {
        app.shell.open_workspace(root.path(), || {}).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        let start = "公式 ".len();
        app.begin_math_edit(start..start + "$x+1$".len(), "x+1", false);
        app.math_editing.as_mut().unwrap().field.set_text("x^2+y^2");
        unsafe {
            let _ = SendMessageW(window.hwnd, WM_CLOSE, Some(WPARAM(0)), Some(LPARAM(0)));
            let _ = SendMessageW(window.hwnd, WM_CLOSE, Some(WPARAM(0)), Some(LPARAM(0)));
            assert!(
                IsWindow(Some(window.hwnd)).as_bool(),
                "nested close must not skip prepare_close while App is borrowed"
            );
        }
        assert!(app.math_editing.is_some());
    })
    .unwrap();
    assert!(!unsafe { IsWindow(Some(window.hwnd)) }.as_bool());
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("$x^2+y^2$"));
    assert_eq!(window.state.deferred_messages.next(), None);
}

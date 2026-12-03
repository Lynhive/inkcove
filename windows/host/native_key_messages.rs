//! 在排队的后续按键切换输入作用域之前，优先派发当前键已翻译出的字符消息。
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, PostQuitMessage, MSG, PM_REMOVE, WM_CHAR, WM_QUIT, WM_SYSCHAR,
};

pub fn dispatch_translated_characters(hwnd: HWND, system_key: bool) {
    // Exact types: the range CHAR..SYSCHAR also includes SYSKEYDOWN/UP.
    // Drain only this key family, preserving independently queued system chars.
    let kind = if system_key { WM_SYSCHAR } else { WM_CHAR };
    {
        let mut character = MSG::default();
        // SAFETY: `character` 为栈上初始化的 `MSG`，仅在同一 UI 线程抽取并派发目标窗口的字符消息。
        unsafe {
            while PeekMessageW(&mut character, Some(hwnd), kind, kind, PM_REMOVE).as_bool() {
                // Windows returns WM_QUIT even when a message-type filter is
                // supplied. Leave it for the outer GetMessage loop to exit.
                if character.message == WM_QUIT {
                    PostQuitMessage(character.wParam.0 as i32);
                    return;
                }
                DispatchMessageW(&character);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use windows::core::w;
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;
    thread_local! { static RECEIVED: RefCell<Vec<(u32, usize)>> = const { RefCell::new(Vec::new()) }; }

    unsafe extern "system" fn receive(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if matches!(message, WM_CHAR | WM_SYSCHAR | WM_KEYDOWN | WM_SYSKEYDOWN) {
            RECEIVED.with(|items| items.borrow_mut().push((message, w.0)));
            LRESULT(0)
        } else {
            // SAFETY: 将未拦截的窗口消息原样委托给 Win32 默认窗口过程。
            unsafe { DefWindowProcW(hwnd, message, w, l) }
        }
    }

    #[test]
    fn translated_characters_precede_later_keys_and_stay_in_their_window() {
        // SAFETY: 测试在当前线程注册独立消息窗口类、收发线程局部消息并在结束前销毁两个消息窗口。
        unsafe {
            let instance = GetModuleHandleW(None).unwrap();
            let class = w!("Mochi.InputScopes.MessageQueue.Test");
            let registration = WNDCLASSW {
                hInstance: instance.into(),
                lpszClassName: class,
                lpfnWndProc: Some(receive),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&registration), 0);
            let create = || {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    class,
                    w!(""),
                    WINDOW_STYLE::default(),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    Some(instance.into()),
                    None,
                )
                .unwrap()
            };
            let first = create();
            let second = create();
            RECEIVED.with(|items| items.borrow_mut().clear());
            PostMessageW(Some(first), WM_KEYDOWN, WPARAM(b'P' as usize), LPARAM(0)).unwrap();
            PostMessageW(Some(first), WM_SYSKEYDOWN, WPARAM(b'Q' as usize), LPARAM(0)).unwrap();
            for unit in [b'a' as usize, 0xd83d, 0xde00] {
                PostMessageW(Some(first), WM_CHAR, WPARAM(unit), LPARAM(0)).unwrap();
            }
            PostMessageW(Some(second), WM_CHAR, WPARAM(b'b' as usize), LPARAM(0)).unwrap();
            dispatch_translated_characters(first, false);
            RECEIVED.with(|items| {
                assert_eq!(
                    *items.borrow(),
                    vec![
                        (WM_CHAR, b'a' as usize),
                        (WM_CHAR, 0xd83d),
                        (WM_CHAR, 0xde00)
                    ]
                )
            });
            let mut message = MSG::default();
            assert!(
                PeekMessageW(&mut message, Some(first), WM_KEYDOWN, WM_KEYDOWN, PM_REMOVE)
                    .as_bool()
            );
            assert!(PeekMessageW(
                &mut message,
                Some(first),
                WM_SYSKEYDOWN,
                WM_SYSKEYDOWN,
                PM_REMOVE
            )
            .as_bool());
            assert!(
                PeekMessageW(&mut message, Some(second), WM_CHAR, WM_CHAR, PM_REMOVE).as_bool()
            );
            // Window creation can leave posted DWM notifications behind even for
            // message-only HWNDs. PostQuitMessage synthesizes WM_QUIT only when
            // the entire posted queue is quiet, so first finish the fixture's
            // non-keyboard notifications as the outer unfiltered pump would.
            let mut drained = 0;
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                assert!(drained < 64, "fixture message queue did not settle");
                assert_ne!(message.message, WM_QUIT, "unexpected earlier quit request");
                assert!(
                    !matches!(
                        message.message,
                        WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_SYSCHAR
                    ),
                    "all queued keyboard messages must already have been accounted for"
                );
                DispatchMessageW(&message);
                drained += 1;
            }
            PostQuitMessage(23);
            dispatch_translated_characters(first, false);
            assert!(PeekMessageW(&mut message, None, WM_QUIT, WM_QUIT, PM_REMOVE).as_bool());
            assert_eq!(message.message, WM_QUIT);
            assert_eq!(message.wParam.0, 23);
            DestroyWindow(first).unwrap();
            DestroyWindow(second).unwrap();
            UnregisterClassW(class, Some(instance.into())).unwrap();
        }
    }
}

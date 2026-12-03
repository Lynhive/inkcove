//! Win32 消息入口；状态和输入交给 App，绘制交给 gfx。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(dead_code, clippy::too_many_arguments)]
#![cfg_attr(
    test,
    allow(clippy::field_reassign_with_default, clippy::items_after_test_module)
)]

mod app;
mod deferred_dispatch;
mod gfx;
mod platform;
mod runtimes;
mod shell;
#[cfg(test)]
mod test_support;
mod ui;
mod view;
mod window_messages;
#[path = "../../../../windows/host/mod.rs"]
mod windows_host;

pub(crate) use runtimes::{
    agenda_report_runtime, ai_runtime, backlinks_runtime, cloud_sync_runtime, export_requests,
    external_agent_runtime, file_runtime, follow_up_runtime, memory_runtime, ocr_runtime,
};
pub(crate) use windows_host::{
    capture_window, desktop_tray, desktop_window, native_key_messages, native_surface_host, pdf,
    window_launch, workspace_layout,
};

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};

use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::Ime::{GCS_COMPSTR, GCS_RESULTSTR, ISC_SHOWUICOMPOSITIONWINDOW};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, IsWindowEnabled, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VK_CONTROL, VK_PROCESSKEY, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::NCCALCSIZE_PARAMS;
use windows::Win32::UI::WindowsAndMessaging::*;

use app::{App, CaptionAction};
use platform::{
    caption_buttons, client_size_dips, cursor_pos_dips, dpi_for_window, frame_border,
    hi_word_signed, lo_word_signed, mouse_dips, screen_to_client_dips, LOGICAL_HEIGHT,
    LOGICAL_WIDTH, WM_APP_AI_EVENT, WM_APP_FILES_CHANGED, WM_APP_HOME_READY, WM_APP_INDEX_READY,
    WM_APP_PDF_EVENT, WM_APP_SEARCH_READY, WM_APP_UPDATE_DOWNLOAD_READY, WM_APP_UPDATE_READY,
};
use ui::layout::{to_dips, Rect};
use window_messages::wndproc_inner;

fn offer_store_settings_import() -> Result<bool> {
    if std::env::args().any(|arg| arg == "--autostart") {
        return Ok(true);
    }
    let Some(source) = mochi_core::settings::store_import_candidate() else {
        return Ok(true);
    };
    let text = mochi_i18n::message(
        "common.import.prompt",
        &[("path", source.display().to_string())],
    );
    let text: Vec<u16> = mochi_platform::utf16::wide_null(&text);
    // SAFETY: `text` 已在末尾补齐 NUL 且在 `MessageBoxW` 返回前保持有效，`HSTRING` 自带 NUL 终止。
    let answer = unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            &windows::core::HSTRING::from(mochi_i18n::text("common.import.title")),
            MB_YESNOCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        )
    };
    if answer != IDYES && answer != IDNO {
        return Ok(false);
    }
    if let Err(error) = mochi_core::settings::finish_store_import(&source, answer == IDYES) {
        let text: Vec<u16> = mochi_platform::utf16::wide_null(&mochi_i18n::message(
            "common.import.failed",
            &[("error", error.to_string())],
        ));
        // SAFETY: `text` 为以 NUL 结尾的 UTF-16 缓冲区，在模态对话框返回前有效。
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(text.as_ptr()),
                &windows::core::HSTRING::from(mochi_i18n::text("common.import.failed_title")),
                MB_OK | MB_ICONERROR,
            );
        }
        return Ok(false);
    }
    if answer == IDYES {
        // SAFETY: `HSTRING` 参数均为有效的以 NUL 结尾 UTF-16 字符串。
        unsafe {
            MessageBoxW(
                None,
                &windows::core::HSTRING::from(mochi_i18n::text("common.import.complete")),
                &windows::core::HSTRING::from(mochi_i18n::text("common.import.complete_title")),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }
    Ok(true)
}

fn main() -> Result<()> {
    if std::env::args().any(|arg| arg == "--distribution-info") {
        println!(
            "{}",
            serde_json::json!({
                "version":env!("CARGO_PKG_VERSION"),
                "channel":if mochi_core::distribution::is_store() {"microsoft-store"} else {"standalone"},
                "packageFamily":mochi_core::distribution::package_family(),
                "storeId":mochi_core::distribution::STORE_ID,
                "compiledUpdatePublicKey":mochi_core::updates::compiled_update_public_key(),
                "sourceCommit":option_env!("MOCHI_BUILD_COMMIT"),
                "sourceSha256":option_env!("MOCHI_BUILD_SOURCE_SHA256"),
                "sourceDirty":option_env!("MOCHI_BUILD_DIRTY").map(|value| value == "true"),
            })
        );
        return Ok(());
    }
    platform::crash_log::install_panic_hook();
    let locale_settings = std::sync::Arc::new(mochi_core::settings::SettingsService::new(
        mochi_core::settings::settings_file_override(),
    ));
    if locale_settings.get("app.general.language").is_none()
        && std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_none()
    {
        locale_settings.set("app.general.language", platform::detect_system_locale());
    }
    mochi_i18n::set_locale(
        &mochi_core::app_settings::AppSettings::new(std::sync::Arc::clone(&locale_settings))
            .language(),
    );
    if std::env::args().any(|arg| arg == "--autostart")
        && mochi_core::settings::store_import_candidate().is_some()
    {
        // 后台静默启动不消费首次运行的迁移选择。
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--connect-web-clipper") && !connect_web_clipper()
    {
        return Ok(());
    }
    if std::env::args().any(|arg| arg == "--register-web-clipper") {
        return mochi_core::web_clipper::native::register(
            &mochi_core::settings::SettingsService::new(None),
        )
        .map_err(|e| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string()));
    }
    if std::env::args().any(|arg| arg == "--register-shell-menu") {
        let settings = std::sync::Arc::new(mochi_core::settings::SettingsService::new(None));
        let app_settings = mochi_core::app_settings::AppSettings::new(settings);
        if let Some(d) = mochi_core::app_settings::descriptor("general.windowsContextMenu") {
            app_settings.write(d, &mochi_core::app_settings::SettingValue::Bool(true));
            let _ = app_settings.flush();
        }
        return platform::shell_integration::sync(true, true)
            .map(|_| ())
            .map_err(|e| {
                windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string())
            });
    }
    // Declare the runtime first so it drops after the main STA and its objects.
    let _runtime;
    // SAFETY: 在主线程尚未创建任何窗口或 COM 对象前初始化进程级 DPI 感知与 STA 套间。
    unsafe {
        // 必须在创建任何窗口前设置每显示器 DPI 感知，避免高 DPI 下发生位图拉伸。
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    // 文件对话框需要 STA 套间；在窗口、App 和所有 COM 对象销毁后释放。
    let _com = mochi_platform::com::ComGuard::sta()?;
    _runtime = mochi_platform::com::WinRtRuntime::shared()?;

    #[cfg(debug_assertions)]
    {
        let args = std::env::args().collect::<Vec<_>>();
        if args.get(1).is_some_and(|a| a == "--snapshot") {
            if args.len() != 4 {
                return Err(windows::core::Error::new(
                    windows::Win32::Foundation::E_FAIL,
                    "Usage: --snapshot <platform-scenario> <output.png>",
                ));
            }
            let scenario = args[2].clone();
            let output = std::path::PathBuf::from(&args[3]);
            // The isolated debug harness constructs a complete App by value;
            // use the same ample stack as native GUI tests, with its own STA.
            return std::thread::Builder::new()
                .name("native-platform-snapshot".into())
                .stack_size(32 * 1024 * 1024)
                .spawn(move || {
                    let _com = mochi_platform::com::ComGuard::sta()?;
                    App::platform_snapshot(&scenario, &output)
                })
                .map_err(|e| {
                    windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string())
                })?
                .join()
                .unwrap_or_else(|_| {
                    Err(windows::core::Error::new(
                        windows::Win32::Foundation::E_FAIL,
                        "native snapshot worker panicked",
                    ))
                });
        }
    }

    if !offer_store_settings_import()? {
        return Ok(());
    }
    // SAFETY: `GetModuleHandleW(None)` 查询当前可执行文件模块基址，无外部指针参数。
    let instance = unsafe { GetModuleHandleW(None)? };
    #[cfg(debug_assertions)]
    {
        let args = std::env::args().collect::<Vec<_>>();
        if args.get(1).is_some_and(|a| a == "--export-pdf") {
            let export = || -> anyhow::Result<()> {
                if args.len() != 4 {
                    anyhow::bail!("用法：--export-pdf <输入.md> <输出.pdf>")
                }
                let source = std::path::Path::new(&args[2]);
                gfx::export_pdf(
                    &std::fs::read_to_string(source)?,
                    std::path::Path::new(&args[3]),
                    source.parent(),
                )
            };
            return export().map_err(|e| {
                windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string())
            });
        }
    }
    let startup_deep_link = platform::deep_link::extract_deep_link_from_args();
    if let Some(url) = startup_deep_link.as_deref() {
        if platform::deep_link::forward_deep_link_to_existing_instance(url) {
            return Ok(());
        }
    }
    let launch = window_launch::current();
    if !launch.secondary
        && !desktop_tray::isolated()
        && !launch.files.is_empty()
        && platform::deep_link::forward_open_files_to_existing_instance(&launch.files)
    {
        return Ok(());
    }
    let autostart_launch = launch.defer_workspace();
    let clipper_launch = std::env::args().any(|a| a == "--web-clipper");
    let silent_background_launch = autostart_launch || clipper_launch;
    let _instance = if !cfg!(debug_assertions)
        && !desktop_tray::isolated()
        && !window_launch::current().secondary
    {
        match desktop_tray::acquire(silent_background_launch)? {
            Some(guard) => Some(guard),
            None => return Ok(()),
        }
    } else {
        None
    };
    let class_name = if mochi_core::distribution::is_store() {
        w!("MochiStoreWindow")
    } else {
        w!("MochiNativeWindow")
    };

    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
        lpfnWndProc: Some(wndproc),
        hInstance: instance.into(),
        // SAFETY: 加载系统预定义光标 `IDC_ARROW`。
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW)? },
        // SAFETY: `instance` 为当前进程有效模块句柄，101 为整数资源 ID（`MAKEINTRESOURCEW`）。
        hIcon: unsafe {
            LoadIconW(Some(instance.into()), PCWSTR(101usize as *const u16))
                .or_else(|_| LoadIconW(None, IDI_APPLICATION))?
        },
        lpszClassName: class_name,
        ..Default::default()
    };
    // SAFETY: `wc` 各字段及编译期 NUL 结尾的 `class_name` 均有效。
    if unsafe { RegisterClassW(&wc) } == 0 {
        return Err(windows::core::Error::from_thread());
    }

    // 配对或导入可能在启动语言设置读入后更新共享设置。
    let _ = locale_settings.reload();
    if !launch.secondary {
        if let Err(error) =
            mochi_core::official_packs::reconcile_official_pack_installations(&locale_settings)
        {
            eprintln!("{error:#}");
        }
    }
    let app = App::with_settings(locale_settings)?;
    // 离屏测试模式仍走真实 HWND 与消息循环，但不覆盖用户桌面或抢占焦点。
    let offscreen = std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_some();

    let (initial_x, initial_y) = if offscreen {
        (-32000, -32000)
    } else if let Some((wx, wy)) = launch.window_pos {
        platform::deep_link::clamp_window_origin(wx, wy)
    } else {
        (CW_USEDEFAULT, CW_USEDEFAULT)
    };

    let mut create_params = AppCreateParams {
        app: Some(std::rc::Rc::new(WindowApp::new(app))),
    };
    // SAFETY: `class_name` 已完成注册；`AppCreateParams` 在 `CreateWindowExW` 同步返回前始终存活。
    // 若 `WM_NCCREATE` 执行则接管 `Rc<WindowApp>` 到 `GWLP_USERDATA`；若 `CreateWindowExW` 在 `WM_NCCREATE` 前失败，`create_params` 离开作用域自动释放 `App`，绝不泄漏。
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            &windows::core::HSTRING::from(mochi_i18n::text("common.app.name")),
            WS_OVERLAPPEDWINDOW,
            initial_x,
            initial_y,
            LOGICAL_WIDTH,
            LOGICAL_HEIGHT,
            None,
            None,
            Some(instance.into()),
            Some((&mut create_params as *mut AppCreateParams).cast::<std::ffi::c_void>()),
        )?
    };

    // SAFETY: 主线程独占运行消息循环，`hwnd` 在 `WM_DESTROY` 投递 `WM_QUIT` 前始终有效。
    unsafe {
        let _ = ShowWindow(
            hwnd,
            if clipper_launch
                || (autostart_launch
                    && startup_deep_link.is_none()
                    && (offscreen || with_app(hwnd, |a| a.desktop_tray_ready()).unwrap_or(false)))
            {
                SW_HIDE
            } else if offscreen {
                SW_SHOWNOACTIVATE
            } else {
                SW_SHOWNORMAL
            },
        );
        if let Some(url) = startup_deep_link {
            with_app_mut(hwnd, |app| {
                app.activate_workspace(hwnd);
                app.open_link(&url);
                redraw(hwnd);
            });
        }
        let mut msg = MSG::default();
        loop {
            let got = GetMessageW(&mut msg, None, 0, 0);
            if got.0 <= 0 {
                break; // 0 = WM_QUIT，-1 = 错误
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if !msg.hwnd.is_invalid() && matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                native_key_messages::dispatch_translated_characters(
                    msg.hwnd,
                    msg.message == WM_SYSKEYDOWN,
                );
            }
        }
    }
    Ok(())
}

// 先处理配对请求，再检查是否已有实例运行，避免浏览器的授权请求被已有实例吞掉。
// 设置会在进程之间同步。
fn connect_web_clipper() -> bool {
    if mochi_core::distribution::is_store() {
        // SAFETY: `HSTRING` 参数在模态 `MessageBoxW` 调用期间保持有效且以 NUL 结尾。
        unsafe {
            MessageBoxW(
                None,
                &windows::core::HSTRING::from(mochi_i18n::text("common.clipper.unavailable_body")),
                &windows::core::HSTRING::from(mochi_i18n::text("common.clipper.unavailable_title")),
                MB_OK | MB_ICONINFORMATION,
            );
        }
        return false;
    }
    use mochi_core::web_clipper::{native, pairing};
    let result = (|| -> anyhow::Result<bool> {
        let args: Vec<String> = std::env::args().collect();
        anyhow::ensure!(
            args.len() == 3,
            mochi_i18n::text("common.clipper.invalid_request")
        );
        let id = pairing::extension_from_url(&args[2])?;
        let text = mochi_i18n::text("common.clipper.connect_body");
        let text: Vec<u16> = mochi_platform::utf16::wide_null(text);
        // SAFETY: `text` 已补齐末尾 NUL 且生命周期覆盖 `MessageBoxW` 调用。
        let answer = unsafe {
            MessageBoxW(
                None,
                PCWSTR(text.as_ptr()),
                &windows::core::HSTRING::from(mochi_i18n::text("common.clipper.connect_title")),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND,
            )
        };
        if answer != IDYES {
            return Ok(false);
        }
        let settings = mochi_core::settings::SettingsService::new(None);
        pairing::approve(&settings, &id)?;
        native::register(&settings)?;
        // 调试版或便携版可能没有正式版的互斥锁，但仍在运行。
        Ok(!native::receiver_running())
    })();
    match result {
        Ok(approved) => approved,
        Err(error) => {
            let text: Vec<u16> = mochi_platform::utf16::wide_null(&mochi_i18n::message(
                "common.clipper.connect_failed",
                &[("error", format!("{error:#}"))],
            ));
            // SAFETY: `text` 已补齐末尾 NUL 且生命周期覆盖 `MessageBoxW` 调用。
            unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(text.as_ptr()),
                    &windows::core::HSTRING::from(mochi_i18n::text("common.clipper.title")),
                    MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
                );
            }
            false
        }
    }
}

/// 请求重画。窗口过程里几乎每个改了状态的分支都要调它一次。
fn redraw(hwnd: HWND) {
    // SAFETY: `hwnd` 为主窗口句柄，标记整窗失效不涉及裸指针解引用。
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// 窗口过程消费 App 的定时器请求；搜索输入每次重置去抖计时。
fn after_input(hwnd: HWND, app: &mut App) {
    app.input_activity();
    apply_timers(hwnd, app);
    // 新输入框的光标要等下一次绘制完成排版和滚动后才能确定位置。
    redraw(hwnd);
}
const CARET_TIMER: usize = 0x4d43_4152;

fn apply_caret_timer(hwnd: HWND, app: &App) {
    // SAFETY: `hwnd` 为有效主窗口句柄，不使用定时器回调函数指针。
    unsafe {
        let _ = KillTimer(Some(hwnd), CARET_TIMER);
        if let Some(ms) = app
            .caret_timer_delay()
            .filter(|_| window_has_input_focus(hwnd))
        {
            SetTimer(Some(hwnd), CARET_TIMER, ms.max(10), None);
        }
    }
}

fn window_has_input_focus(hwnd: HWND) -> bool {
    // SAFETY: 只读查询当前 UI 线程焦点和窗口状态；模态窗口禁用 owner 时不显示其光标。
    unsafe {
        windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == hwnd
            && IsWindowEnabled(hwnd).as_bool()
            && IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
    }
}
fn apply_timers(hwnd: HWND, app: &mut App) {
    for (id, ms) in app.take_timer_requests() {
        // SAFETY: `hwnd` 为有效主窗口句柄，定时器通过 `WM_TIMER` 消息投递而非回调指针。
        unsafe {
            SetTimer(Some(hwnd), id, ms, None);
        }
    }
}

/// 把候选窗钉到当前光标下。没有光标（不在编辑面）就不动。
fn sync_ime_position_for_app(hwnd: HWND, app: &App) {
    // SAFETY: 查询当前 UI 线程键盘焦点窗口句柄，无内存别名风险。
    if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } != hwnd {
        return;
    }
    let caret = app.caret_in_client();
    platform::sync_system_caret(hwnd, caret);
    let Some(caret) = caret else {
        return;
    };
    platform::position_ime(hwnd, caret);
}

fn sync_ime_position(hwnd: HWND) {
    with_app(hwnd, |app| {
        sync_ime_position_for_app(hwnd, app);
    });
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Decode shell callbacks before an active modal loop can defer the action.
    let msg = match msg {
        desktop_tray::MESSAGE
            if desktop_tray::event(lparam).is_some_and(desktop_tray::activation) =>
        {
            desktop_tray::ACTIVATE
        }
        platform::WM_APP_NOTIFICATION_CLICK if platform::notifications::is_activation(lparam) => {
            platform::WM_APP_OPEN_NOTIFICATION_CENTER
        }
        platform::WM_APP_NOTIFICATION_CLICK => return LRESULT(0),
        _ => msg,
    };
    // Keep the owner alive until all synchronous callbacks of this dispatch return.
    let Some(rc) = (unsafe { app_rc(hwnd) }) else {
        return wndproc_inner(hwnd, msg, wparam, lparam);
    };
    rc.deferred_messages.enter();
    let message = deferred_dispatch::DeferredMessage::from_id(msg);
    let result = if let Some(message) = message {
        let borrowed = rc.app.try_borrow_mut().is_err();
        if rc.deferred_messages.should_defer(borrowed) {
            rc.deferred_messages.enqueue(message);
            LRESULT(0)
        } else {
            let previous = rc.deferred_messages.set_active(Some(message));
            let result = wndproc_inner(hwnd, msg, wparam, lparam);
            rc.deferred_messages.set_active(previous);
            result
        }
    } else {
        wndproc_inner(hwnd, msg, wparam, lparam)
    };
    rc.deferred_messages.leave();
    drain_deferred_messages(hwnd, &rc);
    result
}

fn drain_deferred_messages(hwnd: HWND, rc: &SharedApp) {
    if !rc.deferred_messages.begin_drain() {
        return;
    }
    if rc.app.try_borrow_mut().is_err() {
        rc.deferred_messages.end_drain();
        return;
    }
    loop {
        // A close handler may destroy the window; a recycled HWND must not receive
        // notifications which belong to its former WindowApp.
        let current = unsafe {
            IsWindow(Some(hwnd)).as_bool()
                && app_rc(hwnd).is_some_and(|current| std::rc::Rc::ptr_eq(&current, rc))
        };
        if !current {
            rc.deferred_messages.clear();
            break;
        }
        let Some(message) = rc.deferred_messages.next() else {
            break;
        };
        let previous = rc.deferred_messages.set_active(Some(message));
        wndproc_inner(hwnd, message.id(), WPARAM(0), LPARAM(0));
        rc.deferred_messages.set_active(previous);
    }
    rc.deferred_messages.end_drain();
}

/// 指针落在哪条边/哪个角的调整区上。`None` 表示不在任何调整区。
///
/// 抽为纯函数便于对 1 像素精度的边界判定做单元测试。
fn resize_zone(x: f32, y: f32, w: f32, h: f32, border: f32) -> Option<u32> {
    let left = x < border;
    let right = x > w - border;
    let top = y < border;
    let bottom = y > h - border;
    match (top, bottom, left, right) {
        (true, _, true, _) => Some(HTTOPLEFT),
        (true, _, _, true) => Some(HTTOPRIGHT),
        (_, true, true, _) => Some(HTBOTTOMLEFT),
        (_, true, _, true) => Some(HTBOTTOMRIGHT),
        (true, ..) => Some(HTTOP),
        (_, true, ..) => Some(HTBOTTOM),
        (_, _, true, _) => Some(HTLEFT),
        (_, _, _, true) => Some(HTRIGHT),
        _ => None,
    }
}

fn apply_caption_action(hwnd: HWND, action: CaptionAction) {
    // SAFETY: `hwnd` 为当前主窗口有效句柄，关闭动作通过异步 `PostMessageW(WM_CLOSE)` 投递以避免销毁重入。
    unsafe {
        match action {
            CaptionAction::Minimize => {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            }
            CaptionAction::ToggleMaximize => {
                let cmd = if IsZoomed(hwnd).as_bool() {
                    SW_RESTORE
                } else {
                    SW_MAXIMIZE
                };
                let _ = ShowWindow(hwnd, cmd);
            }
            CaptionAction::Close => {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

type SharedApp = std::rc::Rc<WindowApp>;

struct WindowApp {
    app: std::cell::RefCell<App>,
    deferred_input: std::cell::Cell<u8>,
    deferred_messages: deferred_dispatch::DeferredMessages,
}

struct DeferredWindowInput;

impl DeferredWindowInput {
    const REFRESH: u8 = 1;
    const ACTIVATE: u8 = 2;
    const LOST_FOCUS: u8 = 4;
    const CANCEL_POINTER: u8 = 8;
    const REPAINT: u8 = 16;
}

impl WindowApp {
    fn new(app: App) -> Self {
        Self {
            app: std::cell::RefCell::new(app),
            deferred_input: std::cell::Cell::new(0),
            deferred_messages: Default::default(),
        }
    }

    fn apply_deferred_input(&self, hwnd: HWND, app: &mut App) {
        // 模态消息循环可以在 RefMut 尚未归还时投递焦点/捕获通知。
        // 事件保存在 RefCell 之外，下一次可借用时仍须取消旧组合串和拖动。
        let pending = self.deferred_input.replace(0);
        if pending == 0 {
            return;
        }
        if pending & DeferredWindowInput::LOST_FOCUS != 0 {
            app.input_window_focus(false);
        }
        if pending & DeferredWindowInput::CANCEL_POINTER != 0 {
            app.cancel_pointer_interactions();
        }
        if pending & DeferredWindowInput::ACTIVATE != 0
            // SAFETY: 只读查询，过时的激活消息不会把后台会话标成已读。
            && unsafe { GetForegroundWindow() } == hwnd
        {
            app.on_peers_window_activated(hwnd);
        }
        if pending & DeferredWindowInput::REFRESH != 0 {
            app.refresh_shared_settings();
            app.refresh_open_folder_bases();
        }
        // GetFocus 是最终依据：即便借用冲突丢过 WM_SETFOCUS，也能在绘制、
        // 点击和光标计时器进入时恢复；重复查询不会重置闪烁相位。
        app.sync_input_window_focus(window_has_input_focus(hwnd));
        redraw(hwnd);
    }
}

fn defer_window_input(hwnd: HWND, flags: u8) {
    // SAFETY: 仅在创建窗口的 UI 线程处理其消息。
    if let Some(rc) = unsafe { app_rc(hwnd) } {
        rc.deferred_input.set(rc.deferred_input.get() | flags);
    }
}

struct AppCreateParams {
    app: Option<SharedApp>,
}

/// 克隆一份挂在窗口上的 `Rc<WindowApp>`，保证在当前栈帧退出前 `App` 不会被 `WM_DESTROY` 释放。
///
/// # Safety
/// 只能在创建 `hwnd` 的 UI 线程上调用。
unsafe fn app_rc(hwnd: HWND) -> Option<SharedApp> {
    // SAFETY: `GWLP_USERDATA` 仅在 `WM_NCCREATE` 写入 `Rc::into_raw` 并在 `WM_DESTROY`/`WM_NCDESTROY` 置零回收。
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WindowApp;
    if ptr.is_null() {
        None
    } else {
        // SAFETY: 先递增强引用计数再构造 `Rc`，不消耗窗口侧持有的所有权计数。
        unsafe {
            std::rc::Rc::increment_strong_count(ptr);
            Some(std::rc::Rc::from_raw(ptr))
        }
    }
}

fn with_app<R>(hwnd: HWND, f: impl FnOnce(&App) -> R) -> Option<R> {
    let rc = unsafe { app_rc(hwnd) }?;
    let borrow = rc.app.try_borrow().ok()?;
    let result = f(&borrow);
    drop(borrow);
    if rc.deferred_input.get() != 0 {
        let _ = with_app_mut(hwnd, |_| {});
    }
    drain_deferred_messages(hwnd, &rc);
    Some(result)
}

fn with_app_mut<R>(hwnd: HWND, f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let rc = unsafe { app_rc(hwnd) }?;
    let mut borrow = rc.app.try_borrow_mut().ok()?;
    rc.apply_deferred_input(hwnd, &mut borrow);
    let result = f(&mut borrow);
    rc.apply_deferred_input(hwnd, &mut borrow);
    let visibility = borrow.desktop_take_main_window_visibility();
    drop(borrow);
    if let Some(visible) = visibility {
        apply_main_window_visibility(hwnd, visible);
    }
    drain_deferred_messages(hwnd, &rc);
    Some(result)
}

fn apply_main_window_visibility(hwnd: HWND, visible: bool) {
    // SAFETY: App 的 RefMut 已释放，ShowWindow/SetForegroundWindow 同步重入时
    // 焦点、尺寸和捕获消息可以正常借用 App；销毁中的句柄不再执行动作。
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        if visible {
            let _ = ShowWindow(
                hwnd,
                if IsIconic(hwnd).as_bool() {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            let _ = SetForegroundWindow(hwnd);
        } else {
            let _ = KillTimer(Some(hwnd), CARET_TIMER);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 1200.0;
    const H: f32 = 800.0;
    const B: f32 = 8.0;

    #[test]
    fn the_middle_of_the_window_is_not_a_resize_zone() {
        assert_eq!(resize_zone(600.0, 400.0, W, H, B), None);
    }

    #[test]
    fn each_edge_maps_to_its_own_zone() {
        assert_eq!(resize_zone(2.0, 400.0, W, H, B), Some(HTLEFT));
        assert_eq!(resize_zone(1198.0, 400.0, W, H, B), Some(HTRIGHT));
        assert_eq!(resize_zone(600.0, 2.0, W, H, B), Some(HTTOP));
        assert_eq!(resize_zone(600.0, 798.0, W, H, B), Some(HTBOTTOM));
    }

    #[test]
    fn corners_win_over_the_edges_they_touch() {
        // 角落必须比边优先：判成边的话对角拖动就只能改一个方向
        assert_eq!(resize_zone(2.0, 2.0, W, H, B), Some(HTTOPLEFT));
        assert_eq!(resize_zone(1198.0, 2.0, W, H, B), Some(HTTOPRIGHT));
        assert_eq!(resize_zone(2.0, 798.0, W, H, B), Some(HTBOTTOMLEFT));
        assert_eq!(resize_zone(1198.0, 798.0, W, H, B), Some(HTBOTTOMRIGHT));
    }

    #[test]
    fn the_zone_is_exactly_border_wide() {
        // 边界上的像素归属客户区以保证贴边控件可点击，不纳入调整区。
        assert_eq!(resize_zone(B, 400.0, W, H, B), None);
        assert_eq!(resize_zone(B - 0.5, 400.0, W, H, B), Some(HTLEFT));
        assert_eq!(resize_zone(W - B, 400.0, W, H, B), None);
        assert_eq!(resize_zone(W - B + 0.5, 400.0, W, H, B), Some(HTRIGHT));
    }
}

//! macOS 入口：NSApplication + 主菜单 + 一扇标准窗口 + 文档区 + NSApp.run()。

use objc2::runtime::ProtocolObject;
use objc2::{sel, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

use crate::platform_macos::app::AppDelegate;
use crate::platform_macos::{app, signal, start_display_link, state, timers, window, with_runtime, Runtime};

pub fn run() {
    eprintln!("[inkcove] main_macos::run enter");
    std::panic::set_hook(Box::new(|info| {
        eprintln!("[inkcove] PANIC: {info}");
    }));

    // 文档区渲染需要的 UI 侧默认值（与 App::with_settings 的初始化同口径）。
    crate::ui::editor_preferences::set(Default::default());
    crate::ui::settings_values::reset();

    eprintln!("[inkcove] prefs set; creating render backend");
    let session = match state::Session::new() {
        Ok(session) => session,
        Err(error) => {
            eprintln!("[inkcove] render backend init failed: {error:#}");
            std::process::exit(1);
        }
    };
    crate::platform_macos::install_runtime(Runtime::new(session));
    eprintln!("[inkcove] render backend ready; sharedApplication");

    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);

    eprintln!("[inkcove] sharedApplication ok; delegate");
    let delegate = AppDelegate::new();
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    eprintln!("[inkcove] delegate set; build menu");

    let (main_menu, files_menu) = app::build_main_menu(mtm, &delegate);
    app.setMainMenu(Some(&main_menu));

    eprintln!("[inkcove] menu built; create window");
    let (window, view) = window::create_window(mtm, &delegate);
    eprintln!("[inkcove] window created");
    let view_for_link = view.clone();
    with_runtime(|runtime| {
        runtime.delegate = Some(delegate.clone());
        runtime.window = Some(window);
        runtime.view = Some(view);
        runtime.files_menu = Some(files_menu);
    });

    // 启动参数走阶段 1 的纯数据 `window_launch::Launch::parse`（--workspace / --open / 位置文件）。
    eprintln!("[inkcove] window installed; launch parse");
    let launch = crate::window_launch::current();
    eprintln!("[inkcove] launch: ws={:?} doc={:?} files={:?}", launch.workspace, launch.document, launch.files);
    with_runtime(|runtime| {
        // 最近工作区从 macOS 自己的 state.json 读（只给 Welcome 的列表用；不自动恢复）。
        runtime.load_recent_state();
        if let Some(workspace) = &launch.workspace {
            runtime.open_workspace(workspace);
        }
        if let Some(document) = &launch.document {
            runtime.open_path(document);
        } else if !launch.files.is_empty() {
            runtime.open_path(&launch.files[0]);
        }
    });

    eprintln!("[inkcove] launch applied; signal+displaylink");
    signal::install();
    start_display_link(&delegate, &view_for_link);
    eprintln!("[inkcove] display link started");

    // 自测钩子：NSTimer 走真实 run loop → delegate → terminate / performClose。
    let args: Vec<String> = std::env::args().collect();
    timers::schedule_flag(&args, "--test-close-ms", sel!(testClose:), &delegate);
    timers::schedule_flag(&args, "--test-reopen-ms", sel!(testReopen:), &delegate);
    timers::schedule_flag(&args, "--test-resize-ms", sel!(testResize:), &delegate);
    timers::schedule_flag(&args, "--test-quit-ms", sel!(testQuit:), &delegate);

    // C-006 证据驱动（只有设置 INKCOVE_C006_DRIVE 才启用；正常启动不碰）。
    if std::env::var_os("INKCOVE_C006_DRIVE").is_some() {
        crate::platform_macos::c006_drive::start();
    }
    if std::env::var_os("INKCOVE_C007_DRIVE").is_some() {
        crate::platform_macos::c007_drive::start();
    }
    if std::env::var_os("INKCOVE_C008_DRIVE").is_some() {
        crate::platform_macos::c008_drive::start();
    }
    if std::env::var_os("INKCOVE_C009_DRIVE").is_some() {
        crate::platform_macos::c009_drive::start();
    }
    if std::env::var_os("INKCOVE_C010_DRIVE").is_some() {
        crate::platform_macos::c010_drive::start();
    }
    if std::env::var_os("INKCOVE_C012_DRIVE").is_some() {
        crate::platform_macos::c012_drive::start();
    }

    crate::platform_macos::request_redraw();
    unsafe { app.activateIgnoringOtherApps(true) };
    eprintln!("[inkcove] NSApp.run");
    app.run();
    eprintln!("[inkcove] NSApp.run returned");
}

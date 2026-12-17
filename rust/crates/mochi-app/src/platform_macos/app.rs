//! NSApplication delegate + 主菜单（App / File / Edit / Window）+ 退出闸门。
//!
//! `windowShouldClose:` 与 `applicationShouldTerminate:` 共用 [`prepare_close`]；
//! `applicationWillTerminate:` 收尾（停 display link、显式 drop 文档/帧），
//! 之后由 AppKit 的 `exit()` 结束进程。`NSApp.run()` 之后的栈代码不依赖。

use std::path::PathBuf;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, ClassType, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationDelegate, NSApplicationTerminateReply, NSEventModifierFlags,
    NSMenu, NSMenuItem, NSModalResponseOK, NSOpenPanel, NSWindow, NSWindowDelegate,
};
use objc2_foundation::{NSNotification, NSObject, NSString, NSTimer};
use objc2_quartz_core::CADisplayLink;

use crate::platform_macos::view::DocView;
use crate::platform_macos::{
    request_redraw, start_display_link, stop_display_link, with_runtime,
};

pub struct AppDelegateIvars;

fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("AppKit: main thread required")
}

fn any(object: &impl Sized) -> &AnyObject {
    unsafe { &*(object as *const _ as *const AnyObject) }
}

fn make_item(
    title: &str,
    action: Option<objc2::runtime::Sel>,
    key: &str,
    modifiers: NSEventModifierFlags,
    target: Option<&AnyObject>,
) -> Retained<NSMenuItem> {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm()),
            &NSString::from_str(title),
            action,
            &NSString::from_str(key),
        )
    };
    if !key.is_empty() {
        item.setKeyEquivalentModifierMask(modifiers);
    }
    if let Some(target) = target {
        unsafe { item.setTarget(Some(target)) };
    }
    item
}

pub fn build_main_menu(
    mtm: MainThreadMarker,
    delegate: &AppDelegate,
) -> (Retained<NSMenu>, Retained<NSMenu>) {
    let main = NSMenu::new(mtm);
    let target = any(delegate);

    // ---------- App ----------
    let app_item = NSMenuItem::new(mtm);
    app_item.setTitle(&NSString::from_str("Inkcove"));
    let app_menu = NSMenu::new(mtm);
    app_menu.addItem(&make_item(
        "About Inkcove",
        Some(sel!(orderFrontStandardAboutPanel:)),
        "",
        NSEventModifierFlags::empty(),
        None,
    ));
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    app_menu.addItem(&make_item(
        "Hide Inkcove",
        Some(sel!(hide:)),
        "h",
        NSEventModifierFlags::Command,
        None,
    ));
    app_menu.addItem(&make_item(
        "Hide Others",
        Some(sel!(hideOtherApplications:)),
        "h",
        NSEventModifierFlags::Command | NSEventModifierFlags::Option,
        None,
    ));
    app_menu.addItem(&make_item(
        "Show All",
        Some(sel!(unhideAllApplications:)),
        "",
        NSEventModifierFlags::empty(),
        None,
    ));
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    app_menu.addItem(&make_item(
        "Quit Inkcove",
        Some(sel!(terminate:)),
        "q",
        NSEventModifierFlags::Command,
        None,
    ));
    app_item.setSubmenu(Some(&app_menu));
    main.addItem(&app_item);

    // ---------- File ----------
    let file_item = NSMenuItem::new(mtm);
    file_item.setTitle(&NSString::from_str("File"));
    let file_menu = NSMenu::new(mtm);
    file_menu.addItem(&make_item(
        "Open File…",
        Some(sel!(openDocument:)),
        "o",
        NSEventModifierFlags::Command,
        Some(target),
    ));
    file_menu.addItem(&make_item(
        "Open Folder…",
        Some(sel!(openFolder:)),
        "o",
        NSEventModifierFlags::Command | NSEventModifierFlags::Shift,
        Some(target),
    ));
    file_menu.addItem(&make_item(
        "Save",
        Some(sel!(saveDocument:)),
        "s",
        NSEventModifierFlags::Command,
        Some(target),
    ));
    file_menu.addItem(&NSMenuItem::separatorItem(mtm));

    // 工作区文件列表（不用侧栏；切换入口就在 File 菜单里）。
    let files_item = NSMenuItem::new(mtm);
    files_item.setTitle(&NSString::from_str("Workspace Files"));
    let files_menu = NSMenu::new(mtm);
    files_item.setSubmenu(Some(&files_menu));
    file_menu.addItem(&files_item);

    file_menu.addItem(&NSMenuItem::separatorItem(mtm));
    file_menu.addItem(&make_item(
        "Close Window",
        Some(sel!(performClose:)),
        "w",
        NSEventModifierFlags::Command,
        None,
    ));
    file_item.setSubmenu(Some(&file_menu));
    main.addItem(&file_item);

    // ---------- Edit ----------
    let edit_item = NSMenuItem::new(mtm);
    edit_item.setTitle(&NSString::from_str("Edit"));
    let edit_menu = NSMenu::new(mtm);
    edit_menu.addItem(&make_item(
        "Undo",
        Some(sel!(undo:)),
        "z",
        NSEventModifierFlags::Command,
        None,
    ));
    edit_menu.addItem(&make_item(
        "Redo",
        Some(sel!(redo:)),
        "z",
        NSEventModifierFlags::Command | NSEventModifierFlags::Shift,
        None,
    ));
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
    edit_menu.addItem(&make_item(
        "Cut",
        Some(sel!(cut:)),
        "x",
        NSEventModifierFlags::Command,
        None,
    ));
    edit_menu.addItem(&make_item(
        "Copy",
        Some(sel!(copy:)),
        "c",
        NSEventModifierFlags::Command,
        None,
    ));
    edit_menu.addItem(&make_item(
        "Paste",
        Some(sel!(paste:)),
        "v",
        NSEventModifierFlags::Command,
        None,
    ));
    edit_menu.addItem(&make_item(
        "Select All",
        Some(sel!(selectAll:)),
        "a",
        NSEventModifierFlags::Command,
        None,
    ));
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
    edit_menu.addItem(&make_item(
        "Find…",
        Some(sel!(showFind:)),
        "f",
        NSEventModifierFlags::Command,
        Some(target),
    ));
    edit_menu.addItem(&make_item(
        "Find Next",
        Some(sel!(findNext:)),
        "g",
        NSEventModifierFlags::Command,
        Some(target),
    ));
    edit_item.setSubmenu(Some(&edit_menu));
    main.addItem(&edit_item);

    // ---------- View（文档三视图） ----------
    let view_item = NSMenuItem::new(mtm);
    view_item.setTitle(&NSString::from_str("View"));
    let view_menu = NSMenu::new(mtm);
    for (tag, title, key) in [
        (0usize, "文稿 (Manuscript)", "1"),
        (1usize, "导图 (Mind Map)", "2"),
        (2usize, "演示 (Presentation)", "3"),
    ] {
        let item = make_item(
            title,
            Some(sel!(switchLens:)),
            key,
            NSEventModifierFlags::Command,
            Some(target),
        );
        item.setTag(tag as isize);
        view_menu.addItem(&item);
    }
    view_menu.addItem(&NSMenuItem::separatorItem(mtm));
    view_menu.addItem(&make_item(
        "右侧栏",
        Some(sel!(toggleRightSidebar:)),
        "",
        NSEventModifierFlags::empty(),
        Some(target),
    ));
    view_item.setSubmenu(Some(&view_menu));
    main.addItem(&view_item);

    // ---------- Window ----------
    let window_item = NSMenuItem::new(mtm);
    window_item.setTitle(&NSString::from_str("Window"));
    let window_menu = NSMenu::new(mtm);
    window_menu.addItem(&make_item(
        "Minimize",
        Some(sel!(performMiniaturize:)),
        "m",
        NSEventModifierFlags::Command,
        None,
    ));
    window_menu.addItem(&make_item(
        "Zoom",
        Some(sel!(performZoom:)),
        "",
        NSEventModifierFlags::empty(),
        None,
    ));
    window_menu.addItem(&NSMenuItem::separatorItem(mtm));
    window_menu.addItem(&make_item(
        "Bring All to Front",
        Some(sel!(arrangeInFront:)),
        "",
        NSEventModifierFlags::empty(),
        None,
    ));
    window_item.setSubmenu(Some(&window_menu));
    main.addItem(&window_item);

    (main, files_menu)
}

/// 关窗/退出共用的闸门。文档区本轮只读（没有编辑写回、没有后台服务），
/// 这里做的是：清组合串/选择、停 display link；返回 true 放行。
pub fn prepare_close() -> bool {
    eprintln!("[inkcove] prepare_close");
    if !crate::platform_macos::save::confirm_dirty_tabs() {
        eprintln!("[inkcove] prepare_close: cancelled/save-failed -> stay open");
        return false;
    }
    stop_display_link();
    true
}

fn application_terminate() {
    let app = NSApplication::sharedApplication(mtm());
    unsafe { app.terminate(None) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "InkcoveAppDelegate"]
    #[ivars = AppDelegateIvars]
    pub struct AppDelegate;

    impl AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn application_did_finish_launching(&self, _notification: &NSNotification) {
            let app = NSApplication::sharedApplication(mtm());
            unsafe { app.activateIgnoringOtherApps(true) };
            eprintln!("[inkcove] applicationDidFinishLaunching");
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn application_will_terminate(&self, _notification: &NSNotification) {
            with_runtime(|runtime| runtime.terminating = true);
            stop_display_link();
            with_runtime(|runtime| {
                // 显式 drop 文档/帧（大块 Skia 位图 + 排版）。
                runtime.frame = None;
                runtime.tabs.clear();
                runtime.active = None;
                runtime.interactive_page = None;
                runtime.interactive_hover = None;
                runtime.files.clear();
            });
            eprintln!("[inkcove] applicationWillTerminate: clean");
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn application_should_terminate_after_last_window_closed(
            &self,
            _sender: &NSApplication,
        ) -> bool {
            false
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn application_should_handle_reopen(
            &self,
            _sender: &NSApplication,
            _has_visible_windows: bool,
        ) -> bool {
            let (window, view, was_closed) = with_runtime(|runtime| {
                (runtime.window.clone(), runtime.view.clone(), runtime.window_closed)
            });
            if was_closed {
                if let (Some(window), Some(view)) = (window, view) {
                    with_runtime(|runtime| runtime.window_closed = false);
                    window.makeKeyAndOrderFront(None);
                    window.makeFirstResponder(Some(view.as_super().as_super()));
                    start_display_link(self, &view);
                    with_runtime(|runtime| runtime.dirty = true);
                    request_redraw();
                }
            } else if let Some(window) = window {
                window.makeKeyAndOrderFront(None);
            }
            true
        }

        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _sender: &NSWindow) -> bool {
            let already = with_runtime(|runtime| runtime.window_closed);
            if already {
                true
            } else {
                let allow = prepare_close();
                eprintln!("[inkcove] windowShouldClose -> {allow}");
                allow
            }
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            with_runtime(|runtime| runtime.window_closed = true);
            eprintln!("[inkcove] windowWillClose (app stays alive)");
        }

        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _notification: &NSNotification) {
            with_runtime(|runtime| {
                runtime.dirty = true;
            });
            request_redraw();
        }

        #[unsafe(method(windowDidChangeBackingProperties:))]
        fn window_did_change_backing_properties(&self, _notification: &NSNotification) {
            with_runtime(|runtime| runtime.dirty = true);
            request_redraw();
        }

        #[unsafe(method(windowDidBecomeKey:))]
        fn window_did_become_key(&self, _notification: &NSNotification) {
            let view = with_runtime(|runtime| runtime.view.clone());
            let window = with_runtime(|runtime| runtime.window.clone());
            if let (Some(view), Some(window)) = (view, window) {
                use objc2::ClassType;
                window.makeFirstResponder(Some(view.as_super().as_super()));
            }
        }

        // ---------- menu actions ----------
        #[unsafe(method(openDocument:))]
        fn open_document(&self, _sender: Option<&AnyObject>) {
            if let Some(path) = choose_file() {
                let _ = with_runtime(|runtime| runtime.open_path(&path));
                request_redraw();
            }
        }

        #[unsafe(method(saveDocument:))]
        fn save_document(&self, _sender: Option<&AnyObject>) {
            let saved = with_runtime(|runtime| runtime.save_active_tab());
            eprintln!("[inkcove] saveDocument saved={saved}");
            request_redraw();
        }

        #[unsafe(method(toggleRightSidebar:))]
        fn toggle_right_sidebar(&self, _sender: Option<&AnyObject>) {
            let visible = with_runtime(|runtime| {
                runtime.outline_visible = !runtime.outline_visible;
                runtime.dirty = true;
                runtime.outline_visible
            });
            eprintln!("[inkcove] toggleRightSidebar -> outline_visible={visible}");
            request_redraw();
        }

        #[unsafe(method(switchLens:))]
        fn switch_lens(&self, sender: Option<&AnyObject>) {
            let tag = sender
                .and_then(|sender| sender.downcast_ref::<NSMenuItem>())
                .map(|item| item.tag())
                .unwrap_or(0);
            let lens = match tag {
                1 => crate::ui::doc_lens::DocLens::MindMap,
                2 => crate::ui::doc_lens::DocLens::Presentation,
                _ => crate::ui::doc_lens::DocLens::Manuscript,
            };
            let changed = with_runtime(|runtime| runtime.set_lens(lens));
            eprintln!("[inkcove] switchLens tag={tag} changed={changed}");
            if changed {
                request_redraw();
            }
        }

        #[unsafe(method(openFolder:))]
        fn open_folder(&self, _sender: Option<&AnyObject>) {
            if let Some(path) = choose_folder() {
                with_runtime(|runtime| runtime.open_workspace(&path));
                request_redraw();
            }
        }

        #[unsafe(method(openWorkspaceFile:))]
        fn open_workspace_file(&self, sender: Option<&AnyObject>) {
            let index = sender
                .and_then(|sender| sender.downcast_ref::<NSMenuItem>())
                .map(|item| item.tag());
            let Some(index) = index else { return };
            let path = with_runtime(|runtime| runtime.files.get(index as usize).cloned());
            if let Some(path) = path {
                with_runtime(|runtime| runtime.open_path(&path));
                request_redraw();
            }
        }

        #[unsafe(method(showFind:))]
        fn show_find(&self, _sender: Option<&AnyObject>) {
            let view = with_runtime(|runtime| {
                // Windows `editor_find.rs::open_find`（75–78 行）：非「文稿」视图里调用查找，
                // 先切回 Manuscript 再开查找条。
                if runtime.interactive_page.is_none() && runtime.active.is_some() {
                    let lens = runtime.active_tab().map(|tab| tab.lens);
                    if lens != Some(crate::ui::doc_lens::DocLens::Manuscript) {
                        runtime.set_lens(crate::ui::doc_lens::DocLens::Manuscript);
                    }
                    if let Some(tab) = runtime.active_tab_mut() {
                        tab.find.active = true;
                    }
                }
                runtime.dirty = true;
                runtime.view.clone()
            });
            if let Some(view) = view {
                if let Some(window) = view.as_super().window() {
                    window.makeFirstResponder(Some(view.as_super().as_super()));
                }
                request_redraw();
                crate::platform_macos::text_input::refresh_coordinates(&view);
            }
        }

        #[unsafe(method(findNext:))]
        fn find_next(&self, _sender: Option<&AnyObject>) {
            let found = with_runtime(|runtime| runtime.find_next());
            if found {
                request_redraw();
            }
        }

        // ---------- display link tick（主线程） ----------
        #[unsafe(method(displayLinkFired:))]
        fn display_link_fired(&self, _link: &CADisplayLink) {
            if crate::platform_macos::signal::take_request() {
                eprintln!("[inkcove] signal -> NSApp.terminate");
                application_terminate();
                return;
            }
            let dirty = with_runtime(|runtime| {
                runtime.display_ticks += 1;
                if runtime.window_closed || runtime.terminating {
                    return false;
                }
                // 外部变化（≤1s 节流）：干净 → 自动重载；脏 → 冲突不覆盖。
                runtime.poll_external_changes();
                // 到期的互动块计时器 tick（文稿 / 当前 slide / 独立互动页）→ 会置 dirty。
                runtime.tick_embeds();
                runtime.dirty
            });
            if dirty {
                let view = with_runtime(|runtime| runtime.view.clone());
                if let Some(view) = view {
                    use objc2::ClassType;
                    view.as_super().setNeedsDisplay(true);
                }
            }
        }

        // ---------- 自测钩子（无头退出/关窗计时器；不是 UI 自动化） ----------
        #[unsafe(method(testQuit:))]
        fn test_quit(&self, _timer: &NSTimer) {
            eprintln!("[inkcove] test timer -> NSApp.terminate");
            application_terminate();
        }

        #[unsafe(method(testClose:))]
        fn test_close(&self, _timer: &NSTimer) {
            eprintln!("[inkcove] test timer -> performClose");
            let window = with_runtime(|runtime| runtime.window.clone());
            if let Some(window) = window {
                window.performClose(None);
            }
        }

        #[unsafe(method(testResize:))]
        fn test_resize(&self, _timer: &NSTimer) {
            let window = with_runtime(|runtime| runtime.window.clone());
            if let Some(window) = window {
                window.setContentSize(objc2_foundation::NSSize::new(760.0, 520.0));
                eprintln!("[inkcove] test timer -> resize content 760x520");
            }
            request_redraw();
        }

        #[unsafe(method(testReopen:))]
        fn test_reopen(&self, _timer: &NSTimer) {
            let view = with_runtime(|runtime| runtime.view.clone());
            let window = with_runtime(|runtime| runtime.window.clone());
            if let (Some(view), Some(window)) = (view, window) {
                with_runtime(|runtime| runtime.window_closed = false);
                window.makeKeyAndOrderFront(None);
                window.makeFirstResponder(Some(view.as_super().as_super()));
                start_display_link(self, &view);
                request_redraw();
            }
        }
    }

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationShouldTerminate:))]
        fn application_should_terminate(
            &self,
            _sender: &NSApplication,
        ) -> NSApplicationTerminateReply {
            let already = with_runtime(|runtime| runtime.terminating);
            if already {
                return NSApplicationTerminateReply::TerminateNow;
            }
            if prepare_close() {
                with_runtime(|runtime| runtime.terminating = true);
                eprintln!("[inkcove] applicationShouldTerminate -> NSTerminateNow");
                NSApplicationTerminateReply::TerminateNow
            } else {
                eprintln!("[inkcove] applicationShouldTerminate -> NSTerminateCancel");
                NSApplicationTerminateReply::TerminateCancel
            }
        }
    }

    unsafe impl NSWindowDelegate for AppDelegate {}
);


impl AppDelegate {
    pub fn new() -> Retained<Self> {
        let this = Self::alloc(mtm()).set_ivars(AppDelegateIvars);
        let object: Retained<Self> = unsafe { msg_send![super(this), init] };
        object
    }
}

pub fn terminate_application() {
    application_terminate();
}

/// NSOpenPanel：选一个文件（真 App，主线程 runModal）。
pub fn choose_file() -> Option<PathBuf> {
    let panel = NSOpenPanel::openPanel(mtm());
    panel.setCanChooseFiles(true);
    panel.setCanChooseDirectories(false);
    panel.setAllowsMultipleSelection(false);
    panel.setTitle(Some(&NSString::from_str("Open File")));
    let response = panel.runModal();
    if response == NSModalResponseOK {
        if let Some(url) = panel.URL() {
            if let Some(path) = url.path() {
                return Some(PathBuf::from(path.to_string()));
            }
        }
    }
    None
}

/// NSOpenPanel：选一个文件夹（Welcome 的打开本地文件夹 / File → Open Folder）。
pub fn choose_folder() -> Option<PathBuf> {
    let panel = NSOpenPanel::openPanel(mtm());
    panel.setCanChooseFiles(false);
    panel.setCanChooseDirectories(true);
    panel.setAllowsMultipleSelection(false);
    panel.setTitle(Some(&NSString::from_str("Open Folder")));
    let response = panel.runModal();
    if response == NSModalResponseOK {
        if let Some(url) = panel.URL() {
            if let Some(path) = url.path() {
                return Some(PathBuf::from(path.to_string()));
            }
        }
    }
    None
}

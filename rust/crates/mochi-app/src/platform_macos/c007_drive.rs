//! C-007 证据驱动：只在 `INKCOVE_C007_DRIVE` 设置时启用（正常启动完全不碰）。
//!
//! 与 C-006 同款：主线程 `NSTimer`（common / modal / tracking 三个 run loop mode）
//! 调用与 view 事件处理同一批 `Runtime` 入口（pointer_down / edit_key / text_input / save），
//! 窗口截图用 `Runtime.frame.image`（上屏同一个 CGImage）→ NSBitmapImageRep → PNG。

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSModalPanelRunLoopMode,
    NSEventTrackingRunLoopMode,
};
use objc2_foundation::{
    NSDictionary, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer,
};

use crate::platform_macos::tabs::MainView;
use crate::platform_macos::{with_runtime, Runtime};

struct Task {
    due: Instant,
    f: Box<dyn FnOnce()>,
}

thread_local! {
    static TASKS: RefCell<VecDeque<Task>> = RefCell::new(VecDeque::new());
    static TICKER: RefCell<Option<(Retained<Ticker>, Vec<Retained<NSTimer>>)>> = const { RefCell::new(None) };
}

struct TickerIvars;

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "InkcoveC007Ticker"]
    #[ivars = TickerIvars]
    struct Ticker;

    impl Ticker {
        #[unsafe(method(fire:))]
        fn fire(&self, _timer: &NSTimer) {
            run_due();
        }
    }

    unsafe impl NSObjectProtocol for Ticker {}
);

fn any_ref<T: ?Sized>(object: &T) -> &AnyObject {
    unsafe { &*(object as *const T as *const AnyObject) }
}

fn after(ms: u64, f: impl FnOnce() + 'static) {
    TASKS.with(|tasks| {
        tasks.borrow_mut().push_back(Task {
            due: Instant::now() + Duration::from_millis(ms),
            f: Box::new(f),
        });
    });
}

fn run_due() {
    loop {
        let task = TASKS.with(|tasks| {
            let mut queue = tasks.borrow_mut();
            let index = queue.iter().position(|task| task.due <= Instant::now())?;
            Some(queue.remove(index).expect("checked index").f)
        });
        match task {
            Some(f) => f(),
            None => break,
        }
    }
}

fn log(message: &str) {
    eprintln!("[c007] {message}");
}

fn out_dir() -> PathBuf {
    std::env::var_os("INKCOVE_C007_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("artifacts/c007"))
}

fn workspace_dir() -> Option<PathBuf> {
    std::env::var_os("INKCOVE_C007_WS").map(PathBuf::from)
}

pub fn write_rep_png_pub(rep: &NSBitmapImageRep, path: &Path) -> bool {
    write_rep_png(rep, path)
}

fn write_rep_png(rep: &NSBitmapImageRep, path: &Path) -> bool {
    let props: Retained<NSDictionary<objc2_app_kit::NSBitmapImageRepPropertyKey, AnyObject>> =
        NSDictionary::new();
    let Some(data) =
        (unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) })
    else {
        log(&format!("png encode failed for {}", path.display()));
        return false;
    };
    let bytes = data.to_vec();
    match std::fs::write(path, &bytes) {
        Ok(()) => true,
        Err(error) => {
            log(&format!("write {} failed: {error}", path.display()));
            false
        }
    }
}

pub fn dump_frame_png(path: &Path) -> bool {
    let mtm = MainThreadMarker::new().expect("c007: main thread");
    let image = with_runtime(|runtime| runtime.frame.as_ref().map(|frame| frame.image.clone()));
    let Some(image) = image else {
        log("no frame image to dump");
        return false;
    };
    let rep = NSBitmapImageRep::initWithCGImage(mtm.alloc::<NSBitmapImageRep>(), &image);
    write_rep_png(&rep, path)
}

pub fn snapshot(name: &str) -> bool {
    let ok = with_runtime(|runtime| {
        let (width, height) = runtime.viewport_size();
        let scale = runtime.backing_scale();
        runtime.dirty = true;
        runtime.ensure_frame(width, height, scale)
    });
    if !ok {
        log(&format!("ensure_frame FAILED for {name}"));
        return false;
    }
    let path = out_dir().join(name);
    let ok = dump_frame_png(&path);
    log(&format!("snapshot {name}: {}", if ok { "ok" } else { "FAILED" }));
    ok
}

fn finish() {
    log("DONE");
    // 不等 NSApp.terminate（会走脏闸门 runModal）；证据驱动直接退出。
    std::process::exit(0);
}

fn state_summary() -> String {
    with_runtime(|rt| {
        format!(
            "view={:?} workspace={:?} files={} tabs={} active={:?}",
            rt.main_view,
            rt.workspace.as_ref().map(|p| p.display().to_string()),
            rt.files.len(),
            rt.tabs.len(),
            rt.active
        )
    })
}

pub fn start() {
    let Ok(scenario) = std::env::var("INKCOVE_C007_DRIVE") else {
        return;
    };
    let mtm = MainThreadMarker::new().expect("c007: main thread");
    let ticker = Ticker::alloc(mtm).set_ivars(TickerIvars);
    let ticker: Retained<Ticker> = unsafe { msg_send![super(ticker), init] };
    let mut timers = Vec::new();
    for _ in 0..2 {
        let timer = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                0.05,
                any_ref(&*ticker),
                sel!(fire:),
                None,
                true,
            )
        };
        unsafe {
            let run_loop = NSRunLoop::mainRunLoop();
            run_loop.addTimer_forMode(&timer, NSRunLoopCommonModes);
            run_loop.addTimer_forMode(&timer, NSModalPanelRunLoopMode);
            run_loop.addTimer_forMode(&timer, NSEventTrackingRunLoopMode);
        }
        timers.push(timer);
    }
    TICKER.with(|slot| *slot.borrow_mut() = Some((ticker, timers)));

    log(&format!("scenario={scenario}"));
    match scenario.as_str() {
        "smoke" => scenario_smoke(),
        "flow" => scenario_flow(),
        "edit" => scenario_edit(),
        "reload" => scenario_reload(),
        "conflict" => scenario_conflict(),
        "samepath" => scenario_samepath(),
        "gate" => scenario_gate(),
        "lenses" => scenario_lenses(),
        "find" => scenario_find(),
        "embed" => scenario_embed(),
        "gate_save" => scenario_gate_branch(true),
        "gate_dont" => scenario_gate_branch(false),
        "navhome" => scenario_navhome(),
        "theme" => scenario_theme(),
        "reloadauto" => scenario_reloadauto(),
        "statecheck" => scenario_statecheck(),
        "persist" => scenario_persist(),
        "page" => scenario_page(),
        _ => {
            log(&format!("unknown scenario {other}", other = scenario));
            finish();
        }
    }
}

/// smoke: welcome → open_workspace → Home → Home 第一条文档 → Editor。
fn scenario_smoke() {
    after(500, || {
        log(&format!("start {}", state_summary()));
        snapshot("01-welcome.png");
        if let Some(ws) = workspace_dir() {
            after(300, move || {
                with_runtime(|rt| rt.open_workspace(&ws));
                log(&format!("after open_workspace {}", state_summary()));
                after(300, || {
                    snapshot("02-home.png");
                    after(300, || {
                        // Home 的第一个 Action::OpenRecent 可点矩形中心 → pointer_down
                        let center = with_runtime(|rt| -> Option<(f32, f32)> {
                            let (w, h) = rt.viewport_size();
                            let area = rt.editor_area(w, h);
                            let snapshot = rt.home_snapshot.as_ref()?;
                            let layout = crate::ui::home::layout_with_dashboard(
                                Some(&snapshot.analytics),
                                &snapshot.dashboard,
                                area,
                            );
                            for block in 0..400usize {
                                if let Some(crate::ui::home::Action::OpenRecent(_)) = layout.action(block)
                                {
                                    let rect = layout.action_rect(block)?;
                                    return Some(((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5));
                                }
                            }
                            None
                        });
                        if let Some((x, y)) = center {
                            log(&format!("click home OpenRecent at ({x:.1},{y:.1})"));
                            let follow = with_runtime(|rt| {
                                let f = rt.pointer_down(x, y);
                                rt.dirty = true;
                                f.is_some()
                            });
                            log(&format!("pointer_down followup={follow}"));
                            log(&format!("after click {}", state_summary()));
                            with_runtime(|rt| {
                                let (w, h) = rt.viewport_size();
                                let chrome = rt.build_chrome(w, h);
                                log(&format!(
                                    "rects w={w} h={h} nav={:?} sidebar={:?} tab={:?} editor={:?} status={:?} right={:?} root={:?}",
                                    chrome.tree.rect(chrome.navigation),
                                    chrome.tree.rect(chrome.sidebar),
                                    chrome.tree.rect(chrome.tab_bar),
                                    chrome.tree.rect(chrome.editor),
                                    chrome.tree.rect(chrome.status_bar),
                                    chrome.tree.rect(chrome.right_sidebar),
                                    chrome.tree.rect(crate::ui::layout::NodeId::ROOT),
                                ));
                            });
                            after(500, || {
                                snapshot("03-editor.png");
                                finish();
                            });
                        } else {
                            log("no OpenRecent action found");
                            finish();
                        }
                    });
                });
            });
        } else {
            finish();
        }
    });
}


// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn ws_file(rel: &str) -> PathBuf {
    workspace_dir().expect("INKCOVE_C007_WS required").join(rel)
}

fn center(rect: crate::ui::layout::Rect) -> (f32, f32) {
    ((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5)
}

fn sidebar_row_center(name: &str) -> Option<(f32, f32)> {
    with_runtime(|rt| {
        let (w, h) = rt.viewport_size();
        let chrome = rt.build_chrome(w, h);
        let area = chrome.tree.rect(chrome.sidebar);
        let (rows, layout) = rt.sidebar_layout(area)?;
        let index = rows.iter().position(|row| row.name == name)?;
        let rect = layout.rect_of(crate::ui::sidebar::SidebarHit::Row(index))?;
        Some(center(rect))
    })
}

fn tab_center(index: usize) -> Option<(f32, f32)> {
    with_runtime(|rt| {
        let (w, h) = rt.viewport_size();
        let chrome = rt.build_chrome(w, h);
        let area = chrome.tree.rect(chrome.tab_bar);
        let tabs: Vec<crate::ui::tab_bar::Tab> = rt
            .tabs
            .iter()
            .map(|tab| crate::ui::tab_bar::Tab {
                title: tab.title(),
                dirty: tab.buffer.dirty(),
                pinned: false,
                favorite: false,
                preview: false,
            })
            .collect();
        let rects = crate::ui::tab_bar::layout(area, &tabs, false);
        rects.get(index).map(|tr| center(tr.rect))
    })
}

fn tab_close_center(index: usize) -> Option<(f32, f32)> {
    with_runtime(|rt| {
        let (w, h) = rt.viewport_size();
        let chrome = rt.build_chrome(w, h);
        let area = chrome.tree.rect(chrome.tab_bar);
        let tabs: Vec<crate::ui::tab_bar::Tab> = rt
            .tabs
            .iter()
            .map(|tab| crate::ui::tab_bar::Tab {
                title: tab.title(),
                dirty: tab.buffer.dirty(),
                pinned: false,
                favorite: false,
                preview: false,
            })
            .collect();
        let rects = crate::ui::tab_bar::layout(area, &tabs, false);
        rects.get(index).map(|tr| center(tr.close))
    })
}

fn click_xy(x: f32, y: f32) {
    // hover first (tab_bar close 按钮仅在 hover / active tab 上可点)
    with_runtime(|rt| rt.pointer_moved(x, y));
    let follow = with_runtime(|rt| rt.pointer_down(x, y));
    match follow {
        Some(crate::platform_macos::pointer::PointerFollowup::CloseTab(index)) => {
            with_runtime(|rt| {
                rt.close_tab(index);
            });
        }
        Some(crate::platform_macos::pointer::PointerFollowup::OpenEmbedSource {
            from_slide,
            range,
        }) => {
            crate::platform_macos::embed_editor::open_embed_source_dialog(from_slide, range);
        }
        None | Some(crate::platform_macos::pointer::PointerFollowup::ChooseFolder) | Some(crate::platform_macos::pointer::PointerFollowup::ChooseFile) => {}
    }
}

fn active_tab_summary() -> String {
    with_runtime(|rt| match rt.active_tab() {
        Some(tab) => format!(
            "{} dirty={} cursor={} sel={:?} scroll={:.1} text_len={}",
            tab.title(),
            tab.buffer.dirty(),
            tab.buffer.cursor(),
            tab.buffer.selection(),
            tab.scroll,
            tab.buffer.text().len()
        ),
        None => "no active tab".to_owned(),
    })
}

// ---------------------------------------------------------------------------
// flow: Home → 点文档 → Editor → 侧栏点第二篇 → 切 tab → 关 tab → 目录折叠
// ---------------------------------------------------------------------------

fn home_recent_center(name: &str) -> Option<(f32, f32)> {
    with_runtime(|rt| -> Option<(f32, f32)> {
        let (w, h) = rt.viewport_size();
        let area = rt.editor_area(w, h);
        let snapshot = rt.home_snapshot.as_ref()?;
        let layout = crate::ui::home::layout_with_dashboard(
            Some(&snapshot.analytics),
            &snapshot.dashboard,
            area,
        );
        let mut found = None;
        for block in 0..600usize {
            if let Some(crate::ui::home::Action::OpenRecent(index)) = layout.action(block) {
                if let Some(doc) = snapshot.dashboard.recent_documents.get(index) {
                    let matched = doc
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().contains(name))
                        .unwrap_or(false)
                        || doc.title.contains(name);
                    if matched {
                        if let Some(rect) = layout.action_rect(block) {
                            found = Some(center(rect));
                        }
                        break;
                    }
                }
            }
        }
        found
    })
}

fn scenario_flow() {
    after(400, || {
        log(&format!("flow start {}", state_summary()));
        snapshot("02-home.png");
        // Home 的文档条 → pointer_down → Editor（不是直接 open_path）
        match home_recent_center("start.md") {
            Some((x, y)) => {
                log(&format!("click home OpenRecent(start.md) at ({x:.1},{y:.1})"));
                click_xy(x, y);
            }
            None => {
                log("home recent row not found; fallback open_path");
                with_runtime(|rt| {
                    let _ = rt.open_path(&ws_file("start.md"));
                });
            }
        }
        after(400, || {
            snapshot("03-editor.png");
            log(&format!("editor after open: {}", active_tab_summary()));
            // 点侧栏 notes.md → 第二个 tab
            if let Some((x, y)) = sidebar_row_center("notes.md") {
                log(&format!("click sidebar notes at ({x:.1},{y:.1})"));
                click_xy(x, y);
            }
            after(500, || {
                snapshot("08-two-tabs.png");
                log(&format!("after second tab: {}", state_summary()));
                log(&format!("active: {}", active_tab_summary()));
                // 切回 tab 0
                if let Some((x, y)) = tab_center(0) {
                    click_xy(x, y);
                }
                log(&format!("after switch tab0: active={:?} {}", with_runtime(|rt| rt.active), active_tab_summary()));
                after(300, || {
                    // 关 tab 1（notes）→ 用 ×
                    let close = tab_close_center(1);
                    log(&format!("close tab1 at {close:?}"));
                    if let Some((x, y)) = close {
                        click_xy(x, y);
                    }
                    after(300, || {
                        snapshot("09-close-tab.png");
                        log(&format!("after close tab: {}", state_summary()));
                        // 折叠 sub 目录：点它的行（不是 chevron）
                        if let Some((x, y)) = sidebar_row_center("sub") {
                            click_xy(x, y);
                        }
                        after(300, || {
                            snapshot("10-sidebar-toggle.png");
                            log(&format!("after toggle sub: expanded={}", with_runtime(|rt| rt.sidebar_expanded.len())));
                            finish();
                        });
                    });
                });
            });
        });
    });
}

// ---------------------------------------------------------------------------
// edit: 正文插入 → 撤销 → 重做 → 选区 → 复制粘贴 → Enter → IME 组合/上屏
// ---------------------------------------------------------------------------

fn scenario_edit() {
    after(500, || {
        log(&format!("edit start {}", state_summary()));
        let text = with_runtime(|rt| rt.active_tab().map(|tab| tab.buffer.text().to_owned())).unwrap_or_default();
        let anchor = text.find("选一个工作区后到 Home").map(|i| i + "选一个工作区后到 Home".len()).unwrap_or(text.len());
        with_runtime(|rt| {
            if let Some(tab) = rt.active_tab_mut() {
                tab.buffer.cancel_composition();
                tab.buffer.set_cursor(anchor, false);
            }
            rt.scroll_caret_into_view();
            rt.dirty = true;
        });
        crate::platform_macos::text_input::insert_str("【正文已改】");
        log(&format!("after typing: {}", active_tab_summary()));
        snapshot("04-typing.png");

        after(300, || {
            let undone = crate::platform_macos::edit::undo();
            log(&format!("undo={undone} {}", active_tab_summary()));
            snapshot("05-undo.png");
            let redone = crate::platform_macos::edit::redo();
            log(&format!("redo={redone} {}", active_tab_summary()));

            // 选区：中文「窗口里应该有」一段
            with_runtime(|rt| {
                let tab = rt.active_tab_mut().unwrap();
                let start = tab.buffer.text().find("窗口里应该有").unwrap_or(10);
                let end = start + "窗口里应该有导航轨".len();
                tab.buffer.set_cursor(start, false);
                tab.buffer.set_cursor(end, true);
                rt.dirty = true;
            });
            snapshot("06-select.png");
            let copied = crate::platform_macos::edit::copy_selection();
            log(&format!("copy={copied}"));
            with_runtime(|rt| {
                let tab = rt.active_tab_mut().unwrap();
                tab.buffer.set_cursor(tab.buffer.text().len(), false);
                rt.dirty = true;
            });
            let pasted = crate::platform_macos::edit::paste_clipboard();
            log(&format!("paste={pasted} {}", active_tab_summary()));
            snapshot("07-copy-paste.png");

            // Enter 换段
            with_runtime(|rt| {
                let tab = rt.active_tab_mut().unwrap();
                let pos = tab.buffer.text().find("\n\n## 一段正文").map(|i| i + 1).unwrap_or(5);
                tab.buffer.set_cursor(pos, false);
                rt.dirty = true;
            });
            let entered = crate::platform_macos::edit::edit_key(crate::view::vk::VK_RETURN, false, false);
            log(&format!("enter={entered} {}", active_tab_summary()));
            snapshot("07-enter.png");

            // IME：setMarkedText → selected/marked range → firstRect → insertText
            use objc2::runtime::AnyObject;
            use objc2_foundation::{NSRange, NSString};
            let marked = NSString::from_str("zhongwen");
            let any: &AnyObject = unsafe { &*(&*marked as *const NSString as *const AnyObject) };
            with_runtime(|rt| {
                let tab = rt.active_tab_mut().unwrap();
                tab.buffer.set_cursor(0, false);
                rt.dirty = true;
            });
            crate::platform_macos::text_input::set_marked(any, NSRange::new(8, 0));
            log(&format!(
                "ime marked: has={} selected={:?} marked={:?}",
                crate::platform_macos::text_input::has_marked(),
                crate::platform_macos::text_input::selected_range(),
                crate::platform_macos::text_input::marked_range()
            ));
            let view = with_runtime(|rt| rt.view.clone());
            if let Some(view) = &view {
                let _rect = crate::platform_macos::text_input::first_rect(view, NSRange::new(0, 0));
            }
            snapshot("07-ime-marked.png");
            let committed = NSString::from_str("中文");
            let any2: &AnyObject = unsafe { &*(&*committed as *const NSString as *const AnyObject) };
            crate::platform_macos::text_input::insert_text(any2);
            let has_chinese = with_runtime(|rt| rt.active_tab().is_some_and(|tab| tab.buffer.text().contains("中文")));
            log(&format!("ime committed: has_zhongwen={has_chinese} {}", active_tab_summary()));
            snapshot("07-ime.png");
            after(300, finish);
        });
    });
}

// ---------------------------------------------------------------------------
// reload: ⌘S → 干净外部改 → 自动重载
// ---------------------------------------------------------------------------

fn scenario_reload() {
    after(500, || {
        log(&format!("reload start {}", state_summary()));
        let path = ws_file("start.md");
        let before_perm = std::fs::metadata(&path).unwrap().permissions();
        with_runtime(|rt| {
            let tab = rt.active_tab_mut().unwrap();
            tab.buffer.set_cursor(tab.buffer.text().len(), false);
            tab.buffer.insert("\n\n保存测试：SAVED_TOKEN");
            rt.dirty = true;
        });
        let saved = with_runtime(|rt| rt.save_active_tab());
        let disk = std::fs::read_to_string(&path).unwrap();
        let buf = with_runtime(|rt| rt.active_tab().unwrap().buffer.text().to_owned());
        let dirty = with_runtime(|rt| rt.active_tab().unwrap().buffer.dirty());
        let after_perm = std::fs::metadata(&path).unwrap().permissions();
        log(&format!(
            "save={saved} disk_eq_buffer={} dirty={dirty} perm_eq={} bytes={}",
            disk == buf,
            before_perm == after_perm,
            disk.len()
        ));
        snapshot("11-saved.png");
        // 干净状态下外部改文件 → poll → 自动 reload
        let new_text = format!("{disk}\n\n外部改动 RELOAD_TOKEN");
        std::fs::write(&path, &new_text).unwrap();
        with_runtime(|rt| {
            rt.last_external_poll = std::time::Instant::now() - std::time::Duration::from_secs(2);
            rt.poll_external_changes();
            rt.dirty = true;
        });
        let now = with_runtime(|rt| rt.active_tab().unwrap().buffer.text().to_owned());
        log(&format!(
            "external reload: contains_token={} dirty={}",
            now.contains("RELOAD_TOKEN"),
            with_runtime(|rt| rt.active_tab().unwrap().buffer.dirty())
        ));
        snapshot("13-external-reload.png");
        after(300, finish);
    });
}

// ---------------------------------------------------------------------------
// conflict: 脏 + 外部改 → 不覆盖，⌘S 拒写
// ---------------------------------------------------------------------------

fn scenario_conflict() {
    after(500, || {
        let path = ws_file("start.md");
        with_runtime(|rt| {
            let tab = rt.active_tab_mut().unwrap();
            tab.buffer.set_cursor(tab.buffer.text().len(), false);
            tab.buffer.insert("\n\n本地未保存 LOCAL_DIRTY_TOKEN");
            rt.dirty = true;
        });
        let external = format!(
            "{}\n\n外部改动 EXTERNAL_TOKEN",
            std::fs::read_to_string(&path).unwrap()
        );
        std::fs::write(&path, &external).unwrap();
        with_runtime(|rt| {
            rt.last_external_poll = std::time::Instant::now() - std::time::Duration::from_secs(2);
            rt.poll_external_changes();
            rt.dirty = true;
        });
        let (conflict, dirty, has_local) = with_runtime(|rt| {
            let tab = rt.active_tab().unwrap();
            (tab.conflict, tab.buffer.dirty(), tab.buffer.text().contains("LOCAL_DIRTY_TOKEN"))
        });
        log(&format!("after external change while dirty: conflict={conflict} dirty={dirty} local_kept={has_local}"));
        let saved = with_runtime(|rt| rt.save_active_tab());
        let disk = std::fs::read_to_string(&path).unwrap();
        log(&format!(
            "save_while_conflict={saved} disk_has_external={} disk_has_local={} conflict={}",
            disk.contains("EXTERNAL_TOKEN"),
            disk.contains("LOCAL_DIRTY_TOKEN"),
            with_runtime(|rt| rt.active_tab().unwrap().conflict)
        ));
        snapshot("14-conflict.png");
        after(300, finish);
    });
}

fn scenario_samepath() {
    after(500, || {
        let path = ws_file("start.md");
        let before = with_runtime(|rt| (rt.tabs.len(), rt.active));
        let ok = with_runtime(|rt| rt.open_path(&path));
        let after_state = with_runtime(|rt| (rt.tabs.len(), rt.active));
        log(&format!(
            "open same path twice ok={ok} before={before:?} after={after_state:?} (tabs must stay 1)"
        ));
        after(200, finish);
    });
}

fn scenario_lenses() {
    after(500, || {
        let changed = with_runtime(|rt| rt.set_lens(crate::ui::doc_lens::DocLens::Presentation));
        log(&format!("set_lens presentation changed={changed}"));
        with_runtime(|rt| rt.dirty = true);
        after(500, || {
            snapshot("91-lenses.png");
            finish();
        });
    });
}

fn scenario_find() {
    after(500, || {
        with_runtime(|rt| {
            rt.show_find_here();
            if let Some(tab) = rt.active_tab_mut() {
                tab.find.query = "窗口".to_owned();
                tab.find.current = None;
            }
            rt.dirty = true;
        });
        let found = with_runtime(|rt| rt.find_next());
        log(&format!("find next={found} current={:?}", with_runtime(|rt| rt.active_find_current())));
        log(&format!("find: {}", active_tab_summary()));
        after(300, || {
            snapshot("92-find.png");
            finish();
        });
    });
}

fn scenario_gate() {
    after(500, || {
        with_runtime(|rt| {
            let tab = rt.active_tab_mut().unwrap();
            tab.buffer.set_cursor(tab.buffer.text().len(), false);
            tab.buffer.insert("\n\n关闭闸门 DIRTY_TOKEN");
            rt.dirty = true;
        });
        log("about to performClose with dirty tab");
        let window = with_runtime(|rt| rt.window.clone());
        after(500, || {
            // timer 在 NSAlert 的 modal run loop 里跑（两个 timer）
            crate::platform_macos::save::capture_gate_alert_snapshot("12-close-gate.png");
            crate::platform_macos::save::gate_click_cancel();
            after(400, || {
                let closed = with_runtime(|rt| rt.window_closed);
                log(&format!("after cancel: window_closed={closed} (must be false)"));
                finish();
            });
        });
        if let Some(window) = window {
            window.performClose(None);
        }
    });
}


/// C-006 回归：文稿 DocPane 的嵌块「源码」按钮还能开对话框、保存。
fn scenario_embed() {
    after(500, || {
        let found = with_runtime(|rt| -> Option<(f32, f32)> {
            let index = rt.active?;
            let (w, h) = rt.viewport_size();
            let area = rt.editor_area(w, h);
            let tab = &rt.tabs[index];
            let mut y = area.top as i32 + 8;
            while y < area.bottom as i32 {
                let mut x = area.left as i32 + 8;
                while x < area.right as i32 {
                    if let Some(crate::view::EmbedAction::Source(_)) =
                        tab.pane.embed_action(area, tab.scroll, x as f32, y as f32)
                    {
                        return Some((x as f32 + 2.0, y as f32 + 2.0));
                    }
                    x += 8;
                }
                y += 8;
            }
            None
        });
        log(&format!("embed source button scan -> {found:?}"));
        let Some((x, y)) = found else {
            finish();
            return;
        };
        let follow = with_runtime(|rt| rt.pointer_down(x, y));
        match follow {
            Some(crate::platform_macos::pointer::PointerFollowup::OpenEmbedSource {
                from_slide,
                range,
            }) => {
                log(&format!("embed source action from_slide={from_slide} range={:?}", range));
                after(600, || {
                    if let Some(handles) =
                        crate::platform_macos::embed_editor::current_editor_handles()
                    {
                        let text = handles.text_view.string().to_string();
                        log(&format!("embed dialog opened: len={} has_html={}", text.len(), text.contains("<!doctype html>")));
                        capture_alert_content(&handles.alert, "93-embed-source-dialog.png");
                        let before = text.clone();
                        let changed = text.replacen("窗口和 ", "窗口和= ", 1);
                        if changed != before {
                            handles
                                .text_view
                                .setString(&NSString::from_str(&changed));
                            log("embed dialog text modified: 窗口和  -> 窗口和= ");
                        }
                        after(200, move || {
                            if let Some(handles) =
                                crate::platform_macos::embed_editor::current_editor_handles()
                            {
                                unsafe { handles.save_button.performClick(None) };
                                log("embed dialog save button clicked");
                            }
                        });
                    } else {
                        log("embed dialog handles missing");
                    }
                });
                let saved = crate::platform_macos::embed_editor::open_embed_source_dialog(
                    from_slide, range,
                );
                log(&format!("embed source dialog saved={saved}"));
                let disk = std::fs::read_to_string(ws_file("sub/embed-demo.mc")).unwrap_or_default();
                log(&format!(
                    "embed save: disk_has_new={} disk_has_old={}",
                    disk.contains("窗口和= "),
                    disk.contains("窗口和 ")
                ));
                after(200, || {
                    snapshot("93-embed-after.png");
                    finish();
                });
            }
            _ => {
                log("pointer_down did not produce OpenEmbedSource");
                finish();
            }
        }
    });
}

fn capture_alert_content(alert: &objc2_app_kit::NSAlert, name: &str) -> bool {
    let window = alert.window();
    let Some(view) = window.contentView() else { return false };
    let bounds = view.bounds();
    let Some(rep) = view.bitmapImageRepForCachingDisplayInRect(bounds) else {
        return false;
    };
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
    let out = out_dir().join(name);
    let ok = write_rep_png(&rep, &out);
    log(&format!("alert capture {name}: {ok}"));
    ok
}


// ---------------------------------------------------------------------------
// 追加验证：脏闸门的 Save / Don't Save 分支、导航、主题、轮询自动重载、重启持久化、独立互动页。
// ---------------------------------------------------------------------------

fn nav_hit_center(which: &str) -> Option<(f32, f32)> {
    with_runtime(|rt| {
        let (w, h) = rt.viewport_size();
        let chrome = rt.build_chrome(w, h);
        let nav_area = chrome.tree.rect(chrome.navigation);
        let (_parts, layout) = rt.nav_layout(nav_area);
        for (rect, hit) in &layout.entries {
            let ok = match which {
                "home" => matches!(
                    hit,
                    crate::ui::navigation::NavHit::Item(
                        crate::ui::navigation::NavItem::Home
                    )
                ),
                "library0" => matches!(hit, crate::ui::navigation::NavHit::Library(0)),
                _ => false,
            };
            if ok {
                return Some(center(*rect));
            }
        }
        None
    })
}

fn welcome_hit_center(which: &str) -> Option<(f32, f32)> {
    with_runtime(|rt| {
        let (w, h) = rt.viewport_size();
        let area = crate::ui::layout::Rect::from_size(0.0, 0.0, w, h);
        let palette = crate::ui::theme::configured_palette(rt.dark);
        let recent = rt.recent_items();
        let model = crate::ui::welcome::WelcomeModel {
            recent: &recent,
            agents: &[],
            dark: rt.dark,
            hover: rt.welcome_hover,
        };
        let mut list = crate::ui::draw::DrawList::new();
        let layout = crate::ui::welcome::paint(&mut list, area, &model, &palette);
        for (rect, hit) in &layout.hits {
            let ok = match which {
                "dark" => *hit == crate::ui::welcome::WelcomeHit::ThemeDark,
                "light" => *hit == crate::ui::welcome::WelcomeHit::ThemeLight,
                "open" => *hit == crate::ui::welcome::WelcomeHit::OpenFolder,
                _ => false,
            };
            if ok {
                return Some(center(*rect));
            }
        }
        None
    })
}

fn scenario_gate_branch(save: bool) {
    after(500, move || {
        let token: &'static str = if save {
            "SAVE_ON_CLOSE_TOKEN"
        } else {
            "DONT_SAVE_ON_CLOSE_TOKEN"
        };
        with_runtime(|rt| {
            let tab = rt.active_tab_mut().unwrap();
            tab.buffer.set_cursor(tab.buffer.text().len(), false);
            tab.buffer.insert(&format!("\n\n{token}"));
            rt.dirty = true;
        });
        log(&format!(
            "gate branch save={save}: dirty token inserted ({} chars)",
            token.len()
        ));
        let window = with_runtime(|rt| rt.window.clone());
        let shot = if save {
            "12-close-gate-save.png"
        } else {
            "12-close-gate-dont-save.png"
        };
        after(500, move || {
            crate::platform_macos::save::capture_gate_alert_snapshot(shot);
            let clicked = if save {
                crate::platform_macos::save::gate_click_save()
            } else {
                crate::platform_macos::save::gate_click_dont_save()
            };
            log(&format!("gate button clicked={clicked} save={save}"));
            after(700, move || {
                let closed = with_runtime(|rt| rt.window_closed);
                let disk = std::fs::read_to_string(ws_file("start.md")).unwrap_or_default();
                log(&format!(
                    "after gate save={save}: window_closed={closed} disk_has_token={}",
                    disk.contains(token)
                ));
                finish();
            });
        });
        if let Some(window) = window {
            window.performClose(None);
        }
    });
}

fn scenario_navhome() {
    after(500, || {
        log(&format!("navhome start {}", state_summary()));
        match nav_hit_center("home") {
            Some((x, y)) => click_xy(x, y),
            None => {
                log("no NavHit::Home found");
                finish();
                return;
            }
        }
        after(300, || {
            let view = with_runtime(|rt| rt.main_view);
            log(&format!("after nav Home click: view={view:?} (expect Home)"));
            match nav_hit_center("library0") {
                Some((x, y)) => click_xy(x, y),
                None => log("no NavHit::Library(0) found"),
            }
            after(300, || {
                let view = with_runtime(|rt| rt.main_view);
                log(&format!("after nav Library(0) click: view={view:?} (expect Editor)"));
                snapshot("95-nav.png");
                finish();
            });
        });
    });
}

fn scenario_theme() {
    after(500, || {
        log(&format!("theme start dark={}", with_runtime(|rt| rt.dark)));
        match welcome_hit_center("dark") {
            Some((x, y)) => click_xy(x, y),
            None => {
                log("no ThemeDark hit");
                finish();
                return;
            }
        }
        after(300, || {
            log(&format!("after ThemeDark: dark={}", with_runtime(|rt| rt.dark)));
            snapshot("95-welcome-dark.png");
            match welcome_hit_center("light") {
                Some((x, y)) => click_xy(x, y),
                None => log("no ThemeLight hit"),
            }
            after(300, || {
                log(&format!("after ThemeLight: dark={}", with_runtime(|rt| rt.dark)));
                finish();
            });
        });
    });
}

fn scenario_reloadauto() {
    after(500, || {
        let path = ws_file("start.md");
        with_runtime(|rt| {
            let tab = rt.active_tab_mut().unwrap();
            tab.buffer.set_cursor(tab.buffer.text().len(), false);
            tab.buffer.insert("\n\nAUTO_SAVE_TOKEN");
            rt.dirty = true;
        });
        let saved = with_runtime(|rt| rt.save_active_tab());
        let disk = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{disk}\n\n自动轮询外部 AUTORELOAD_TOKEN\n")).unwrap();
        log(&format!(
            "save={saved}; external write done, waiting 1800ms for display-link poll (no manual poll)"
        ));
        after(1800, || {
            let (contains, dirty) = with_runtime(|rt| {
                let tab = rt.active_tab().unwrap();
                (tab.buffer.text().contains("AUTORELOAD_TOKEN"), tab.buffer.dirty())
            });
            log(&format!(
                "after timer wait: auto_reloaded={contains} dirty={dirty}"
            ));
            snapshot("13b-external-reload-auto.png");
            finish();
        });
    });
}

fn scenario_statecheck() {
    after(500, || {
        log(&format!("statecheck {}", state_summary()));
        let (title, len, persist) = with_runtime(|rt| match rt.active_tab() {
            Some(tab) => (
                tab.title(),
                tab.buffer.text().len(),
                tab.buffer.text().contains("PERSIST_TOKEN"),
            ),
            None => (String::new(), 0, false),
        });
        log(&format!(
            "statecheck active={title} len={len} has_PERSIST_TOKEN={persist}"
        ));
        let page = with_runtime(|rt| rt.interactive_page.is_some());
        log(&format!("statecheck interactive_page={page}"));
        snapshot("97-statecheck.png");
        finish();
    });
}

fn scenario_persist() {
    after(500, || {
        with_runtime(|rt| {
            let tab = rt.active_tab_mut().unwrap();
            tab.buffer.set_cursor(tab.buffer.text().len(), false);
            tab.buffer
                .insert("\n\n保存并重启 PERSIST_TOKEN\n");
            rt.dirty = true;
        });
        let saved = with_runtime(|rt| rt.save_active_tab());
        log(&format!("persist saved={saved}"));
        after(200, finish);
    });
}

fn scenario_page() {
    after(600, || {
        log(&format!("page state {}", state_summary()));
        log(&format!(
            "page interactive_page={} title={}",
            with_runtime(|rt| rt.interactive_page.is_some()),
            with_runtime(|rt| rt.document_title())
        ));
        snapshot("96-standalone-page.png");
        let found = with_runtime(|rt| -> Option<(f32, f32)> {
            let page = rt.interactive_page.as_ref()?;
            let elem = page.element_by_id("step")?;
            let area = page.last_area()?;
            let (entries, _, _) = page.layout_entries(area);
            for (rect, hit) in entries {
                if hit
                    == crate::ui::interactive::Hit::Element(
                        elem,
                        crate::ui::interactive::Control::Button,
                    )
                {
                    return Some(((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5));
                }
            }
            None
        });
        log(&format!("standalone page step button center -> {found:?}"));
        if let Some((x, y)) = found {
            with_runtime(|rt| {
                rt.pointer_down(x, y);
            });
            let text = with_runtime(|rt| {
                rt.interactive_page
                    .as_ref()
                    .map(|page| page.dom().text_content())
                    .unwrap_or_default()
            });
            log(&format!(
                "standalone page after pointer click: contains_3={} text={text:?}",
                text.contains("窗口和 3")
            ));
            snapshot("96-standalone-page-step.png");
        }
        finish();
    });
}

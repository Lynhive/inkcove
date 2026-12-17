//! C-008 证据驱动：只在 `INKCOVE_C008_DRIVE` 设置时启用（正常启动完全不碰）。
//!
//! 与 C-007 同款：主线程 `NSTimer` 调 `Runtime` 的同一批入口（pointer_down /
//! pointer_drag / pointer_moved / manuscript_embed_key），截图用 `Runtime.frame.image`。
//! 场景：wiring / pages / resize / hover / embedkey。

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBitmapImageFileType, NSModalPanelRunLoopMode, NSEventTrackingRunLoopMode,
};
use objc2_foundation::{
    NSDictionary, NSRunLoop, NSRunLoopCommonModes, NSTimer,
};

use crate::platform_macos::tabs::PageKind;
use crate::platform_macos::with_runtime;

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
    #[name = "InkcoveC008Ticker"]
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
    eprintln!("[c008] {message}");
}

fn out_dir() -> PathBuf {
    std::env::var_os("INKCOVE_C008_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("artifacts/c008"))
}

fn workspace_dir() -> Option<PathBuf> {
    std::env::var_os("INKCOVE_C008_WS").map(PathBuf::from)
}

fn write_rep_png(rep: &objc2_app_kit::NSBitmapImageRep, path: &std::path::Path) -> bool {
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

fn snapshot(name: &str) -> bool {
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
    let mtm = MainThreadMarker::new().expect("c008: main thread");
    let image = with_runtime(|runtime| runtime.frame.as_ref().map(|frame| frame.image.clone()));
    let Some(image) = image else {
        log("no frame image to dump");
        return false;
    };
    let rep = objc2_app_kit::NSBitmapImageRep::initWithCGImage(
        mtm.alloc::<objc2_app_kit::NSBitmapImageRep>(),
        &image,
    );
    let ok = write_rep_png(&rep, &path);
    log(&format!("snapshot {name}: {}", if ok { "ok" } else { "FAILED" }));
    ok
}

fn finish() {
    log("DONE");
    std::process::exit(0);
}

fn state_summary() -> String {
    with_runtime(|rt| {
        format!(
            "view={:?} tabs={} active={:?} dark={} sidebar_w={:.1} nav_w={:.1} right_w={:.1}",
            rt.main_view,
            rt.tabs.len(),
            rt.active,
            rt.dark,
            rt.sidebar_width,
            rt.navigation_width,
            rt.ai_panel_width
        )
    })
}

fn center(rect: crate::ui::layout::Rect) -> (f32, f32) {
    ((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5)
}

fn click(x: f32, y: f32) -> Option<crate::platform_macos::pointer::PointerFollowup> {
    with_runtime(|rt| rt.pointer_moved(x, y));
    let follow = with_runtime(|rt| rt.pointer_down(x, y));
    let view = with_runtime(|rt| rt.main_view);
    log(&format!("click ({x:.1},{y:.1}) -> view {view:?}"));
    follow
}

fn nav_center_item(item: crate::ui::navigation::NavItem) -> Option<(f32, f32)> {
    with_runtime(|rt| {
        let (w, h) = rt.viewport_size();
        let chrome = rt.build_chrome(w, h);
        let area = chrome.tree.rect(chrome.navigation);
        let (_parts, layout) = rt.nav_layout(area);
        layout.rect_of(crate::ui::navigation::NavHit::Item(item)).map(center)
    })
}

fn nav_center_rect(hit: crate::ui::navigation::NavHit) -> Option<(f32, f32)> {
    with_runtime(|rt| {
        let (w, h) = rt.viewport_size();
        let chrome = rt.build_chrome(w, h);
        let area = chrome.tree.rect(chrome.navigation);
        let (_parts, layout) = rt.nav_layout(area);
        layout.rect_of(hit).map(center)
    })
}

fn sidebar_rect_of(hit: crate::ui::sidebar::SidebarHit) -> Option<crate::ui::layout::Rect> {
    with_runtime(|rt| {
        let (w, h) = rt.viewport_size();
        let chrome = rt.build_chrome(w, h);
        let area = chrome.tree.rect(chrome.sidebar);
        let (_rows, layout) = rt.sidebar_layout(area)?;
        layout.rect_of(hit)
    })
}

/// 在 home 布局里找某个 Action 的矩形中心（扫 blocks）。
fn home_action_center(action: crate::ui::home::Action) -> Option<(f32, f32)> {
    with_runtime(|rt| {
        let (w, h) = rt.viewport_size();
        let chrome = rt.build_chrome(w, h);
        let area = chrome.tree.rect(chrome.editor);
        let snapshot = rt.home_snapshot.as_ref()?;
        let layout = crate::ui::home::layout_with_dashboard(
            Some(&snapshot.analytics),
            &snapshot.dashboard,
            area,
        );
        for i in 0..400usize {
            if layout.action(i) == Some(action.clone()) {
                if let Some(rect) = layout.action_rect(i) {
                    let r = crate::ui::layout::Rect::new(
                        rect.left,
                        rect.top - rt.home_scroll,
                        rect.right,
                        rect.bottom - rt.home_scroll,
                    );
                    if r.bottom < area.top || r.top > area.bottom {
                        continue;
                    }
                    return Some(center(r));
                }
            }
        }
        None
    })
}

pub fn start() {
    let Ok(scenario) = std::env::var("INKCOVE_C008_DRIVE") else {
        return;
    };
    let mtm = MainThreadMarker::new().expect("c008: main thread");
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
        "wiring" => scenario_wiring(),
        "pages" => scenario_pages(),
        "resize" => scenario_resize(),
        "hover" => scenario_hover(),
        "embedkey" => scenario_embedkey(),
        "modal" => scenario_modal(),
        _ => {
            log(&format!("unknown scenario {scenario}"));
            finish();
        }
    }
}

// ---------------------------------------------------------------------------
// wiring: 从 Welcome → Home → 各页 → 返回 → Editor → sidebar / toolbar
// ---------------------------------------------------------------------------

fn goto_home() {
    if let Some(ws) = workspace_dir() {
        with_runtime(|rt| rt.open_workspace(&ws));
    }
    log(&format!("after open_workspace {}", state_summary()));
}

fn scenario_wiring() {
    after(500, || {
        log(&format!("start {}", state_summary()));
        snapshot("20-wiring-welcome.png");
        goto_home();
        after(300, || {
            snapshot("20-wiring-home.png");
            // nav Inbox → page → 返回
            if let Some((x, y)) = nav_center_item(crate::ui::navigation::NavItem::Inbox) {
                click(x, y);
                let page = with_runtime(|rt| rt.main_view);
                log(&format!("expect Page(Inbox): {page:?}"));
                snapshot("40-page-inbox.png");
                with_runtime(|rt| {
                    rt.close_page();
                });
                log(&format!("after close_page {}", state_summary()));
            }
            // 每个 nav 能到的页都点一遍（截图由 pages 场景负责；这里只验 log 与返回）。
            for item in [
                crate::ui::navigation::NavItem::Favorites,
                crate::ui::navigation::NavItem::Schedule,
                crate::ui::navigation::NavItem::Recent,
                crate::ui::navigation::NavItem::Graph,
            ] {
                if let Some((x, y)) = nav_center_item(item) {
                    click(x, y);
                    log(&format!("nav {item:?} -> {:?}", with_runtime(|rt| rt.main_view)));
                    with_runtime(|rt| {
                        rt.close_page();
                    });
                }
            }
            // Settings + 行点击（外观 / 右侧栏）
            if let Some((x, y)) = nav_center_rect(crate::ui::navigation::NavHit::Settings) {
                click(x, y);
                log(&format!("settings -> {:?}", with_runtime(|rt| rt.main_view)));
                snapshot("40-page-settings.png");
                let dark_before = with_runtime(|rt| rt.dark);
                let row0 = with_runtime(|rt| {
                    let (w, h) = rt.viewport_size();
                    let chrome = rt.build_chrome(w, h);
                    let area = chrome.tree.rect(chrome.editor);
                    center(crate::platform_macos::pages::row_rect(area, 0))
                });
                click(row0.0, row0.1);
                log(&format!(
                    "settings row0 click: dark {dark_before} -> {}",
                    with_runtime(|rt| rt.dark)
                ));
                let outline_before = with_runtime(|rt| rt.outline_visible);
                let row1 = with_runtime(|rt| {
                    let (w, h) = rt.viewport_size();
                    let chrome = rt.build_chrome(w, h);
                    let area = chrome.tree.rect(chrome.editor);
                    center(crate::platform_macos::pages::row_rect(area, 1))
                });
                click(row1.0, row1.1);
                log(&format!(
                    "settings row1 click: outline_visible {outline_before} -> {}",
                    with_runtime(|rt| rt.outline_visible)
                ));
                with_runtime(|rt| {
                    rt.outline_visible = true;
                    rt.close_page();
                });
            }
            // 导航轨折叠 / 展开
            let collapse_before = with_runtime(|rt| rt.nav_collapsed_effective());
            if let Some((x, y)) = nav_center_rect(crate::ui::navigation::NavHit::Collapse) {
                click(x, y);
                log(&format!(
                    "collapse: {} -> {}",
                    collapse_before,
                    with_runtime(|rt| rt.nav_collapsed_effective())
                ));
                if let Some((x, y)) = nav_center_rect(crate::ui::navigation::NavHit::Collapse) {
                    click(x, y);
                }
            }
            // 置灰：点墨池 AI 不变
            if let Some((x, y)) = nav_center_item(crate::ui::navigation::NavItem::MochiAi) {
                let before = with_runtime(|rt| rt.main_view);
                click(x, y);
                log(&format!(
                    "disabled MochiAi click: view {} -> {:?}",
                    format_args!("{before:?}"),
                    with_runtime(|rt| rt.main_view)
                ));
                snapshot("21-disabled.png");
            }
            // Search → 命令面板 → 关闭
            if let Some((x, y)) = nav_center_rect(crate::ui::navigation::NavHit::Search) {
                click(x, y);
                log(&format!(
                    "search click -> command open = {}",
                    with_runtime(|rt| rt.command.is_some())
                ));
                snapshot("40-page-command.png");
                with_runtime(|rt| rt.close_command_palette());
            }
            // Home 的「全部」→ 最近页
            if let Some((x, y)) = home_action_center(crate::ui::home::Action::OpenRecentView) {
                click(x, y);
                log(&format!("home 全部 -> {:?}", with_runtime(|rt| rt.main_view)));
                snapshot("40-page-recent.png");
                with_runtime(|rt| {
                    rt.close_page();
                });
            }
            // Editor：打开 start.md 后，页 → 返回仍是 Editor
            if let Some(ws) = workspace_dir() {
                let opened = with_runtime(|rt| rt.open_path(&ws.join("start.md")));
                log(&format!("open start.md = {opened} {}", state_summary()));
                after(200, || {
                    snapshot("20-wiring-editor.png");
                    if let Some((x, y)) = nav_center_item(crate::ui::navigation::NavItem::Graph) {
                        click(x, y);
                        snapshot("40-page-graph.png");
                        with_runtime(|rt| {
                            rt.close_page();
                        });
                        log(&format!(
                            "editor page roundtrip -> {:?}",
                            with_runtime(|rt| rt.main_view)
                        ));
                    }
                    // sidebar ExpandAll / Refresh / Search
                    if let Some(rect) = sidebar_rect_of(crate::ui::sidebar::SidebarHit::ExpandAll)
                    {
                        let (x, y) = center(rect);
                        click(x, y);
                        log(&format!(
                            "expand all -> {}",
                            with_runtime(|rt| rt.sidebar_all_expanded)
                        ));
                        click(x, y);
                        log(&format!(
                            "expand all again -> {}",
                            with_runtime(|rt| rt.sidebar_all_expanded)
                        ));
                    }
                    if let Some(rect) = sidebar_rect_of(crate::ui::sidebar::SidebarHit::Search) {
                        let (x, y) = center(rect);
                        click(x, y);
                        log(&format!(
                            "sidebar search focused -> {}",
                            with_runtime(|rt| rt.sidebar_search_focused)
                        ));
                        with_runtime(|rt| {
                            rt.sidebar_search.set_text("start");
                            rt.sidebar_search_focused = false;
                        });
                        if let Some(rect) =
                            sidebar_rect_of(crate::ui::sidebar::SidebarHit::SearchClear)
                        {
                            let (x, y) = center(rect);
                            click(x, y);
                            log(&format!(
                                "search clear -> focused={} text={:?}",
                                with_runtime(|rt| rt.sidebar_search_focused),
                                with_runtime(|rt| rt.sidebar_search.text().to_owned())
                            ));
                        }
                    }
                    if let Some(rect) = sidebar_rect_of(crate::ui::sidebar::SidebarHit::Refresh) {
                        let (x, y) = center(rect);
                        click(x, y);
                        log(&format!(
                            "refresh -> files={}",
                            with_runtime(|rt| rt.files.len())
                        ));
                    }
                    // 右栏工具条：Outline 可点（切显隐）；Comments 置灰
                    with_runtime(|rt| {
                        rt.outline_visible = true;
                        rt.dirty = true;
                    });
                    let toolbar = with_runtime(|rt| -> Option<(f32, f32, f32, f32)> {
                        let (w, h) = rt.viewport_size();
                        let cs = rt.chrome_state();
                        let chrome = rt.build_chrome(w, h);
                        let outline = chrome.toolbar_button_rect(&cs, crate::ui::chrome::RightPanel::Outline)?;
                        let comments = chrome.toolbar_button_rect(&cs, crate::ui::chrome::RightPanel::Comments)?;
                        let o = center(outline);
                        let c = center(comments);
                        Some((o.0, o.1, c.0, c.1))
                    });
                    if let Some((ox, oy, cx, cy)) = toolbar {
                        let before = with_runtime(|rt| rt.outline_visible);
                        click(cx, cy);
                        log(&format!(
                            "disabled Comments click: outline_visible {} -> {}",
                            before,
                            with_runtime(|rt| rt.outline_visible)
                        ));
                        click(ox, oy);
                        log(&format!(
                            "Outline click: outline_visible {} -> {}",
                            before,
                            with_runtime(|rt| rt.outline_visible)
                        ));
                    }
                    // tab bar + ：应返回 ChooseFile followup（不真弹 panel）。
                    // outline 刚被关掉 → 右栏隐藏，editor 变宽，tab bar 上才有 `+`。
                    let plus = with_runtime(|rt| -> Option<(f32, f32, f32, f32)> {
                        let (w, h) = rt.viewport_size();
                        let chrome = rt.build_chrome(w, h);
                        let area = chrome.tree.rect(chrome.tab_bar);
                        let r = crate::ui::tab_bar::new_tab_button_rect(area);
                        let c = center(r);
                        Some((c.0, c.1, r.width(), r.height()))
                    });
                    if let Some((x, y, rw, rh)) = plus {
                        log(&format!("tab + rect w={rw:.1} h={rh:.1} at ({x:.1},{y:.1})"));
                        if rw > 0.0 && rh > 0.0 {
                            with_runtime(|rt| rt.pointer_moved(x, y));
                            let follow = with_runtime(|rt| rt.pointer_down(x, y));
                            log(&format!(
                                "tab + followup is ChooseFile = {}",
                                matches!(
                                    follow,
                                    Some(crate::platform_macos::pointer::PointerFollowup::ChooseFile)
                                )
                            ));
                        }
                    }
                    after(200, || {
                        snapshot("20-wiring-after.png");
                        log(&format!("wiring done {}", state_summary()));
                        finish();
                    });
                });
            } else {
                after(200, finish);
            }
        });
    });
}

// ---------------------------------------------------------------------------
// pages: 九个页逐页截图 + 进 → 退 + 状态保持
// ---------------------------------------------------------------------------

fn scenario_pages() {
    after(500, || {
        goto_home();
        after(200, || {
            let ids = ["settings", "templates", "schedule", "inbox", "favorites", "recent", "graph"];
            for page in PageKind::ALL {
                with_runtime(|rt| rt.open_page(page));
                let ok = {
                    let mut got = false;
                    with_runtime(|rt| {
                        let (w, h) = rt.viewport_size();
                        rt.dirty = true;
                        got = rt.ensure_frame(w, h, rt.backing_scale());
                    });
                    got
                };
                let rows = with_runtime(|rt| {
                    let (w, h) = rt.viewport_size();
                    let chrome = rt.build_chrome(w, h);
                    let area = chrome.tree.rect(chrome.editor);
                    let rows = crate::platform_macos::pages::rows(rt, page);
                    format!("rows={} area={:?}", rows.len(), area)
                });
                log(&format!("page {} ok={ok} {rows}", page.id()));
                snapshot(&format!("40-page-{}.png", page.id()));
                with_runtime(|rt| {
                    rt.close_page();
                });
            }
            let _ = ids;
            // 状态保持：Editor 未保存改动 → 进页 → 返回。
            if let Some(ws) = workspace_dir() {
                with_runtime(|rt| rt.open_path(&ws.join("start.md")));
                with_runtime(|rt| {
                    if let Some(tab) = rt.tabs.get_mut(0) {
                        tab.buffer.insert("C008");
                        tab.scroll = 24.0;
                    }
                });
                let before = with_runtime(|rt| {
                    let tab = &rt.tabs[0];
                    format!(
                        "text_len={} dirty={} scroll={:.1} lens={:?}",
                        tab.buffer.text().len(),
                        tab.buffer.dirty(),
                        tab.scroll,
                        tab.lens
                    )
                });
                with_runtime(|rt| rt.open_page(PageKind::Settings));
                snapshot("40-page-settings-from-editor.png");
                with_runtime(|rt| rt.close_page());
                let after_state = with_runtime(|rt| {
                    let tab = &rt.tabs[0];
                    format!(
                        "view={:?} text_len={} dirty={} scroll={:.1} lens={:?}",
                        rt.main_view,
                        tab.buffer.text().len(),
                        tab.buffer.dirty(),
                        tab.scroll,
                        tab.lens
                    )
                });
                log(&format!("editor state before: {before}"));
                log(&format!("editor state after: {after_state}"));
            }
            after(200, finish);
        });
    });
}

// ---------------------------------------------------------------------------
// resize: 三边拖宽 + clamp + 不误触选区
// ---------------------------------------------------------------------------

fn scenario_resize() {
    after(500, || {
        goto_home();
        if let Some(ws) = workspace_dir() {
            with_runtime(|rt| rt.open_path(&ws.join("start.md")));
        }
        after(300, || {
            log(&format!("resize start {}", state_summary()));
            // right sidebar（默认宽度：右栏可见）
            let (rx, ry) = with_runtime(|rt| {
                let (w, h) = rt.viewport_size();
                let chrome = rt.build_chrome(w, h);
                let r = chrome.tree.rect(chrome.right_sidebar);
                (r.left - 1.0, (r.top + r.bottom) * 0.5)
            });
            let right_action = with_runtime(|rt| { let (vw, vh) = rt.viewport_size(); rt.chrome_action_at(rx, ry, vw, vh) });
            log(&format!("right resize action = {right_action:?}"));
            log(&format!("{}", with_runtime(|rt| {
                let (w, h) = rt.viewport_size();
                let cs = rt.chrome_state();
                let chrome = rt.build_chrome(w, h);
                format!(
                    "right_hidden={} right_rect={:?} hit={:?} outline_in_ai_sidebar={} ai_w={}",
                    chrome.tree.is_hidden(chrome.right_sidebar),
                    chrome.tree.rect(chrome.right_sidebar),
                    chrome.hit(rx, ry),
                    cs.outline_in_ai_sidebar,
                    cs.ai_panel_width
                )
            })));
            let right_before = with_runtime(|rt| rt.ai_panel_width);
            with_runtime(|rt| {
                if let Some(a) = { let (vw, vh) = rt.viewport_size(); rt.chrome_action_at(rx, ry, vw, vh) } {
                    rt.apply_chrome_action(a);
                }
                rt.pointer_drag(rx + 60.0, ry);
            });
            let right_mid = with_runtime(|rt| rt.ai_panel_width);
            log(&format!("ai_panel width {right_before:.1} -> {right_mid:.1} (drag left edge right)"));
            with_runtime(|rt| rt.pointer_drag(rx - 5000.0, ry));
            log(&format!(
                "ai_panel width clamped = {:.1}",
                with_runtime(|rt| rt.ai_panel_width)
            ));
            with_runtime(|rt| rt.pointer_up(rx - 5000.0, ry));

            // sidebar
            let (sx, sy) = with_runtime(|rt| {
                let (w, h) = rt.viewport_size();
                let chrome = rt.build_chrome(w, h);
                let r = chrome.tree.rect(chrome.sidebar);
                (r.right - 1.0, (r.top + r.bottom) * 0.5)
            });
            let before = with_runtime(|rt| rt.sidebar_width);
            let action = with_runtime(|rt| { let (vw, vh) = rt.viewport_size(); rt.chrome_action_at(sx, sy, vw, vh) });
            log(&format!("sidebar resize action = {action:?}"));
            with_runtime(|rt| {
                if let Some(a) = { let (vw, vh) = rt.viewport_size(); rt.chrome_action_at(sx, sy, vw, vh) } {
                    rt.apply_chrome_action(a);
                }
            });
            with_runtime(|rt| rt.pointer_drag(sx + 80.0, sy));
            let mid = with_runtime(|rt| rt.sidebar_width);
            log(&format!("sidebar width {before:.1} -> {mid:.1}"));
            with_runtime(|rt| rt.pointer_drag(sx + 5000.0, sy));
            let maxed = with_runtime(|rt| rt.sidebar_width);
            log(&format!("sidebar width clamped = {maxed:.1}"));
            with_runtime(|rt| rt.pointer_up(sx + 5000.0, sy));
            log(&format!(
                "resize_drag after up = {}",
                with_runtime(|rt| rt.resize_drag.is_some())
            ));

            // nav：先展开（Editor 默认折叠时 navigation_resize 隐藏）
            with_runtime(|rt| {
                rt.nav_collapsed = Some(false);
                rt.dirty = true;
            });
            let (nx, ny) = with_runtime(|rt| {
                let (w, h) = rt.viewport_size();
                let chrome = rt.build_chrome(w, h);
                let r = chrome.tree.rect(chrome.navigation);
                (r.right - 1.0, (r.top + r.bottom) * 0.5)
            });
            let nav_before = with_runtime(|rt| rt.navigation_width);
            let nav_action = with_runtime(|rt| { let (vw, vh) = rt.viewport_size(); rt.chrome_action_at(nx, ny, vw, vh) });
            log(&format!("nav resize action = {nav_action:?}"));
            with_runtime(|rt| {
                if let Some(a) = { let (vw, vh) = rt.viewport_size(); rt.chrome_action_at(nx, ny, vw, vh) } {
                    rt.apply_chrome_action(a);
                }
                rt.pointer_drag(nx + 40.0, ny);
            });
            log(&format!(
                "navigation width {nav_before:.1} -> {:.1}",
                with_runtime(|rt| rt.navigation_width)
            ));
            with_runtime(|rt| rt.pointer_up(nx + 40.0, ny));
            after(200, || {
                snapshot("50-resize.png");
                log(&format!("resize done {}", state_summary()));
                finish();
            });
        });
    });
}

// ---------------------------------------------------------------------------
// hover: nav / sidebar / toolbar / 互动块 hover + 光标
// ---------------------------------------------------------------------------

fn scenario_hover() {
    after(500, || {
        goto_home();
        if let Some(ws) = workspace_dir() {
            with_runtime(|rt| rt.open_path(&ws.join("sub/embed-demo.mc")));
        }
        after(300, || {
            // nav 项
            if let Some((x, y)) = nav_center_item(crate::ui::navigation::NavItem::Graph) {
                with_runtime(|rt| rt.pointer_moved(x, y));
                log(&format!(
                    "nav hover: {:?} cursor={:?}",
                    with_runtime(|rt| rt.nav_hover),
                    with_runtime(|rt| rt.cursor_kind)
                ));
                snapshot("30-hover-nav.png");
            }
            // sidebar 行
            let row_center = with_runtime(|rt| -> Option<(f32, f32)> {
                let (w, h) = rt.viewport_size();
                let chrome = rt.build_chrome(w, h);
                let area = chrome.tree.rect(chrome.sidebar);
                let (_rows, layout) = rt.sidebar_layout(area)?;
                for (rect, hit) in layout.entries.clone() {
                    if matches!(hit, crate::ui::sidebar::SidebarHit::Row(_)) {
                        return Some(center(rect));
                    }
                }
                None
            });
            if let Some((x, y)) = row_center {
                with_runtime(|rt| rt.pointer_moved(x, y));
                log(&format!(
                    "sidebar row hover: row={:?} cursor={:?}",
                    with_runtime(|rt| rt.sidebar_hover_row),
                    with_runtime(|rt| rt.cursor_kind)
                ));
                snapshot("30-hover-sidebar.png");
            }
            // 右栏工具条
            with_runtime(|rt| {
                rt.outline_visible = true;
                rt.dirty = true;
            });
            let tb = with_runtime(|rt| -> Option<(f32, f32)> {
                let (w, h) = rt.viewport_size();
                let cs = rt.chrome_state();
                let chrome = rt.build_chrome(w, h);
                chrome
                    .toolbar_button_rect(&cs, crate::ui::chrome::RightPanel::Outline)
                    .map(center)
            });
            if let Some((x, y)) = tb {
                with_runtime(|rt| rt.pointer_moved(x, y));
                log(&format!(
                    "toolbar hover: {:?} cursor={:?}",
                    with_runtime(|rt| rt.right_toolbar_hover),
                    with_runtime(|rt| rt.cursor_kind)
                ));
                snapshot("30-hover-toolbar.png");
            }
            // 互动块 hover
            let eb = with_runtime(|rt| -> Option<(f32, f32)> {
                let i = rt.active?;
                let tab = &rt.tabs[i];
                let area = rt.editor_area(rt.viewport_size().0, rt.viewport_size().1);
                for y in (area.top as i32 + 8..area.bottom as i32).step_by(8) {
                    for x in (area.left as i32 + 8..area.right as i32).step_by(8) {
                        if tab.pane.embed_action(area, tab.scroll, x as f32, y as f32).is_some() {
                            return Some((x as f32 + 2.0, y as f32 + 2.0));
                        }
                    }
                }
                None
            });
            if let Some((x, y)) = eb {
                with_runtime(|rt| rt.pointer_moved(x, y));
                snapshot("30-hover-embed.png");
                log("embed hover moved");
            }
            // 置灰项不 hover；resize 边 cursor
            if let Some((x, y)) = nav_center_item(crate::ui::navigation::NavItem::MochiAi) {
                with_runtime(|rt| rt.pointer_moved(x, y));
                log(&format!(
                    "disabled nav hover: {:?} cursor={:?}",
                    with_runtime(|rt| rt.nav_hover),
                    with_runtime(|rt| rt.cursor_kind)
                ));
            }
            let edge = with_runtime(|rt| -> Option<(f32, f32)> {
                let (w, h) = rt.viewport_size();
                let chrome = rt.build_chrome(w, h);
                let r = chrome.tree.rect(chrome.sidebar);
                Some((r.right - 1.0, (r.top + r.bottom) * 0.5))
            });
            if let Some((x, y)) = edge {
                with_runtime(|rt| rt.pointer_moved(x, y));
                log(&format!(
                    "resize edge cursor={:?}",
                    with_runtime(|rt| rt.cursor_kind)
                ));
            }
            after(200, || {
                snapshot("30-hover-after.png");
                finish();
            });
        });
    });
}

// ---------------------------------------------------------------------------
// embedkey: 文稿里的互动块 key_down
// ---------------------------------------------------------------------------

fn embed_dom() -> String {
    with_runtime(|rt| -> String {
        let Some(i) = rt.active else { return String::new() };
        let tab = &rt.tabs[i];
        let mut out = Vec::new();
        for block in &tab.document.parsed.blocks {
            if matches!(block.block, crate::ui::document::Block::Interactive(_)) {
                if let Some(state) = tab.pane.embed_state_at(block.start) {
                    out.push(state.dom().text_content());
                }
            }
        }
        out.join(" | ")
    })
}

fn scenario_embedkey() {
    after(600, || {
        let opened = with_runtime(|rt| {
            if let Some(ws) = workspace_dir() {
                rt.open_path(&ws.join("embed-key.mc"))
            } else {
                false
            }
        });
        log(&format!("opened embed-key.mc={opened} {}", state_summary()));
        after(700, || {
            log(&format!("dom before: {:?}", embed_dom()));
            log(&format!("{}", with_runtime(|rt| {
                let Some(i) = rt.active else { return "no active".to_owned() };
                let tab = &rt.tabs[i];
                let specs = tab.document.embed_specs.iter().flatten().count();
                format!("specs={specs} pool_len={} block_embeds={}", tab.pane.embeds.len(), tab.document.embeds.len())
            })));
            snapshot("32-embed-key-before.png");
            // 按 Windows 口径：key_down 只发给 focused 的嵌入页 —— 先点一下嵌块正文给它焦点。
            let source_point = with_runtime(|rt| -> Option<(f32, f32)> {
                let i = rt.active?;
                let tab = &rt.tabs[i];
                let (w, h) = rt.viewport_size();
                let area = rt.editor_area(w, h);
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
            log(&format!("embed source point: {source_point:?}"));
            if let Some((sx, sy)) = source_point {
                let (cx, cy) = (sx, sy + 60.0);
                with_runtime(|rt| rt.pointer_moved(cx, cy));
                let f = with_runtime(|rt| rt.pointer_down(cx, cy));
                log(&format!("embed body click followup_none={}", f.is_none()));
                log(&format!("dom after focus click: {:?}", embed_dom()));
            }
            let handled_a = with_runtime(|rt| rt.manuscript_embed_key(0x41, false));
            log(&format!("manuscript_embed_key(VK_A) -> {handled_a}"));
            log(&format!("dom after a: {:?}", embed_dom()));
            snapshot("32-embed-key.png");
            let handled_b = with_runtime(|rt| rt.manuscript_embed_key(0x42, false));
            log(&format!("manuscript_embed_key(VK_B) -> {handled_b}"));
            log(&format!("dom after b: {:?}", embed_dom()));
            // 演示仍走原顺序（presentation_key 先）—— 只记录 slide_embed_key 不受影响。
            let handled_p = with_runtime(|rt| rt.slide_embed_key(0x41, false));
            log(&format!("slide_embed_key(VK_A) -> {handled_p}"));
            after(100, finish);
        });
    });
}


// ---------------------------------------------------------------------------
// modal: 真实 NSOpenPanel 的 runModal + display link 重入（P0 回归）
// ---------------------------------------------------------------------------

fn scenario_modal() {
    after(500, || {
        log(&format!("modal start {}", state_summary()));
        // 扫 Welcome 的 OpenFolder 命中点（welcome_hit_at 与 paint 共用 layout）。
        let point = with_runtime(|rt| -> Option<(f32, f32)> {
            let (w, h) = rt.viewport_size();
            let mut y = 0.0;
            while y < h {
                let mut x = 0.0;
                while x < w {
                    if let Some(crate::ui::welcome::WelcomeHit::OpenFolder) =
                        rt.welcome_hit_at(w, h, x, y)
                    {
                        return Some((x + 2.0, y + 2.0));
                    }
                    x += 4.0;
                }
                y += 4.0;
            }
            None
        });
        log(&format!("open-folder hit point: {point:?}"));
        let Some((x, y)) = point else {
            finish();
            return;
        };
        let follow = with_runtime(|rt| rt.pointer_down(x, y));
        log(&format!(
            "pointer_down -> ChooseFolder = {}",
            matches!(
                follow,
                Some(crate::platform_macos::pointer::PointerFollowup::ChooseFolder)
            )
        ));
        // view.rs 现在在 with_runtime 闭包外做这一步。定时 abortModal，让 runModal 的
        // modal loop 里 display link 真的重入 with_runtime（旧代码就是在这里 panic 的）。
        let ticks_before = with_runtime(|rt| rt.display_ticks);
        after(500, || {
            // 复现 display link 回调的 with_runtime 重入（屏幕锁定时 display link 不跑，
            // 所以这里从 modal loop 的 timer 里直接重入一次 —— 旧代码此刻会 panic：
            // RefCell already borrowed @ mod.rs:122）。
            with_runtime(|rt| {
                rt.display_ticks += 1;
                rt.dirty = true;
            });
            log("nested with_runtime inside modal loop (simulated display_link callback) OK");
            let mtm = MainThreadMarker::new().expect("main");
            objc2_app_kit::NSApplication::sharedApplication(mtm).abortModal();
            log("abortModal fired from timer inside the modal loop");
        });
        let chosen = crate::platform_macos::app::choose_folder();
        let ticks_after = with_runtime(|rt| rt.display_ticks);
        log(&format!(
            "choose_folder returned after abort: {chosen:?}; display_link with_runtime reentries during modal = {}",
            ticks_after - ticks_before
        ));
        // 如果上面的 with_runtime 借没还（旧 bug），这里/回调里已经 panic 了。
        if let Some(ws) = workspace_dir() {
            with_runtime(|rt| rt.open_workspace(&ws));
        }
        log(&format!("after modal abort: {}", state_summary()));
        snapshot("10-openpanel-after-abort.png");
        after(100, finish);
    });
}

//! C-009 证据驱动：只在设置了 `INKCOVE_C009_DRIVE` 时启用。
//! 走和键盘 / 指针相同的 Runtime 入口，把真正上屏的 `Runtime.frame.image` 落成 PNG。

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSBitmapImageFileType, NSModalPanelRunLoopMode, NSEventTrackingRunLoopMode,
};
use objc2_foundation::{NSDictionary, NSRunLoop, NSRunLoopCommonModes, NSTimer};

use crate::platform_macos::state::Document;
use crate::platform_macos::{with_runtime, PointerResult, Runtime};
use crate::ui::doc_lens::DocLens;
use crate::ui::interactive::{Control, Hit as InteractiveHit};
use crate::ui::layout::Rect;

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
    #[name = "InkcoveC009Ticker"]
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
    eprintln!("[c009] {message}");
}

fn out_dir() -> PathBuf {
    std::env::var_os("INKCOVE_C009_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("artifacts/c009"))
}

fn any_ref_free<T: ?Sized>(object: &T) -> &AnyObject {
    any_ref(object)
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
    match std::fs::write(path, data.to_vec()) {
        Ok(()) => true,
        Err(error) => {
            log(&format!("write {} failed: {error}", path.display()));
            false
        }
    }
}

fn ensure_now() -> bool {
    with_runtime(|runtime| {
        let (width, height) = runtime.viewport_size();
        let scale = runtime.backing_scale();
        runtime.dirty = true;
        runtime.ensure_frame(width, height, scale)
    })
}

fn snapshot(name: &str) -> bool {
    if !ensure_now() {
        log(&format!("ensure_frame FAILED for {name}"));
        return false;
    }
    let path = out_dir().join(name);
    let mtm = MainThreadMarker::new().expect("c009: main thread");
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

fn center(rect: Rect) -> (f32, f32) {
    ((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5)
}

fn click(x: f32, y: f32) {
    with_runtime(|rt| {
        let _ = rt.pointer_down(x, y);
        let _ = rt.pointer_up(x, y);
    });
}

pub fn start() {
    let Ok(scenario) = std::env::var("INKCOVE_C009_DRIVE") else {
        return;
    };
    let mtm = MainThreadMarker::new().expect("c009: main thread");
    let ticker = Ticker::alloc(mtm).set_ivars(TickerIvars);
    let ticker: Retained<Ticker> = unsafe { msg_send![super(ticker), init] };
    let mut timers = Vec::new();
    for _ in 0..2 {
        let timer = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                0.05,
                any_ref_free(&*ticker),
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
        "conflict" => scenario_conflict(),
        "deck" => scenario_deck(),
        "mindmap" => scenario_mindmap(),
        "find" => scenario_find(),
        "next3" => scenario_next3(),
        "cycle20" => scenario_cycle20(),
        "widget" => scenario_widget(false),
        "chart" => scenario_widget(true),
        _ => {
            log(&format!("unknown scenario {scenario}"));
            finish();
        }
    }
}

fn finish_cleanly() {
    log("DONE clean");
    let mtm = MainThreadMarker::new().expect("c009: main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.terminate(None);
}

// ---------------------------------------------------------------------------------------------
// #36 20-cycle harness helper (each launch opens A, switches to B, checks content, exits clean)
// ---------------------------------------------------------------------------------------------

fn scenario_cycle20() {
    after(500, || {
        let next = std::env::var_os("INKCOVE_C009_NEXT").map(PathBuf::from);
        let summary = with_runtime(|rt| {
            let Some(first) = rt.active_tab().map(|tab| {
                format!(
                    "{:?}|{}",
                    tab.title(),
                    tab.buffer.text().lines().next().unwrap_or("")
                )
            }) else {
                return "no initial tab".to_owned();
            };
            let Some(next) = next.as_ref() else {
                return format!("A={first}; missing INKCOVE_C009_NEXT");
            };
            let opened = rt.open_path(next);
            let second = rt
                .active_tab()
                .map(|tab| (tab.title(), tab.buffer.text().lines().next().unwrap_or("").to_owned()))
                .unwrap_or_default();
            let tabs = rt.tabs.len();
            // A simple title switch exercises the same active-tab path as a tab click.
            rt.switch_tab(0);
            let back_title = rt.active_tab().map(|tab| tab.title()).unwrap_or_default();
            rt.switch_tab(1);
            let final_title = rt.active_tab().map(|tab| tab.title()).unwrap_or_default();
            format!(
                "tabs={tabs} opened_next={opened} A={first} B={second:?} back_to_A={back_title:?} final={final_title:?}"
            )
        });
        log(&format!("cycle: {summary}"));
        after(300, finish_cleanly);
    });
}

// ---------------------------------------------------------------------------------------------
// #42 conflict bar
// ---------------------------------------------------------------------------------------------

fn scenario_conflict() {
    after(700, || {
        let path = with_runtime(|rt| {
            rt.outline_visible = false;
            rt.navigation_width = 60.0;
            rt.sidebar_width = 180.0;
            let Some(index) = rt.active else { return None };
            let path = rt.tabs[index].path.clone();
            {
                let tab = &mut rt.tabs[index];
                tab.buffer.set_cursor(tab.buffer.text().len(), false);
                tab.buffer.insert(" LOCAL_EDIT_42");
            }
            std::fs::write(&path, "FIRST_EXTERNAL_42\n").unwrap();
            rt.last_external_poll = Instant::now() - Duration::from_secs(2);
            rt.poll_external_changes();
            log(&format!(
                "conflict bar prep: conflict={} dirty={} local_has_marker={}",
                rt.tabs[index].conflict,
                rt.tabs[index].buffer.dirty(),
                rt.tabs[index].buffer.text().contains("LOCAL_EDIT_42")
            ));
            Some(path)
        });
        let Some(path) = path else {
            log("no active tab");
            finish();
            return;
        };
        snapshot("30-conflict-bar.png");
        // Further external change after the bar appeared, without a poll: use-disk must read it live.
        std::fs::write(&path, "LATEST_DISK_AT_CLICK_42\n").unwrap();
        let point = with_runtime(|rt| {
            let (w, h) = rt.viewport_size();
            let chrome = rt.build_chrome(w, h);
            let editor = chrome.tree.rect(chrome.editor);
            let layout = crate::platform_macos::conflict_bar::layout(editor)?;
            Some(center(layout.use_disk))
        });
        if let Some((x, y)) = point {
            log(&format!("click use-disk at {x:.1},{y:.1}"));
            click(x, y);
        }
        let state = with_runtime(|rt| {
            let tab = rt.active_tab().unwrap();
            format!(
                "after use-disk: conflict={} dirty={} buffer_is_latest={} disk_is_latest={}",
                tab.conflict,
                tab.buffer.dirty(),
                tab.buffer.text() == "LATEST_DISK_AT_CLICK_42\n",
                std::fs::read_to_string(&tab.path).unwrap_or_default() == "LATEST_DISK_AT_CLICK_42\n"
            )
        });
        log(&state);
        snapshot("30-conflict-use-disk.png");

        // Now local-wins path.
        with_runtime(|rt| {
            let idx = rt.active.unwrap();
            {
                let tab = &mut rt.tabs[idx];
                tab.buffer.set_cursor(tab.buffer.text().len(), false);
                tab.buffer.insert(" LOCAL_KEEP_42");
            }
            let path = rt.tabs[idx].path.clone();
            std::fs::write(&path, "SECOND_EXTERNAL_42\n").unwrap();
            rt.last_external_poll = Instant::now() - Duration::from_secs(2);
            rt.poll_external_changes();
            log(&format!(
                "second conflict: conflict={} dirty={} local_has_keep={}",
                rt.tabs[idx].conflict,
                rt.tabs[idx].buffer.dirty(),
                rt.tabs[idx].buffer.text().contains("LOCAL_KEEP_42")
            ));
        });
        snapshot("30-conflict-bar-local.png");
        let point = with_runtime(|rt| {
            let (w, h) = rt.viewport_size();
            let chrome = rt.build_chrome(w, h);
            let editor = chrome.tree.rect(chrome.editor);
            let layout = crate::platform_macos::conflict_bar::layout(editor)?;
            Some(center(layout.use_local))
        });
        if let Some((x, y)) = point {
            log(&format!("click use-local at {x:.1},{y:.1}"));
            click(x, y);
        }
        let state = with_runtime(|rt| {
            let tab = rt.active_tab().unwrap();
            let disk = std::fs::read_to_string(&tab.path).unwrap_or_default();
            format!(
                "after use-local: conflict={} dirty={} disk_has_keep={} disk_equals_buffer={}",
                tab.conflict,
                tab.buffer.dirty(),
                disk.contains("LOCAL_KEEP_42"),
                disk == tab.buffer.text()
            )
        });
        log(&state);
        snapshot("30-conflict-use-local.png");

        // Fail path UI: missing disk file on use-disk must show the inline error and retain local text.
        with_runtime(|rt| {
            let idx = rt.active.unwrap();
            {
                let tab = &mut rt.tabs[idx];
                tab.buffer.set_cursor(tab.buffer.text().len(), false);
                tab.buffer.insert(" LOCAL_AFTER_DELETE_42");
            }
            let path = rt.tabs[idx].path.clone();
            std::fs::write(&path, "THIRD_EXTERNAL_42\n").unwrap();
            rt.last_external_poll = Instant::now() - Duration::from_secs(2);
            rt.poll_external_changes();
            std::fs::remove_file(&path).unwrap();
            log(&format!(
                "third conflict before delete click: conflict={}",
                rt.tabs[idx].conflict
            ));
        });
        let point = with_runtime(|rt| {
            let (w, h) = rt.viewport_size();
            let chrome = rt.build_chrome(w, h);
            let editor = chrome.tree.rect(chrome.editor);
            let layout = crate::platform_macos::conflict_bar::layout(editor)?;
            Some(center(layout.use_disk))
        });
        if let Some((x, y)) = point {
            click(x, y);
        }
        let state = with_runtime(|rt| {
            let tab = rt.active_tab().unwrap();
            format!(
                "after missing-disk click: conflict={} local_retained={} error={:?}",
                tab.conflict,
                tab.buffer.text().contains("LOCAL_AFTER_DELETE_42"),
                tab.conflict_error
            )
        });
        log(&state);
        snapshot("30-conflict-error.png");
        after(200, finish);
    });
}

// ---------------------------------------------------------------------------------------------
// #37A deck spotlight / laser / theme
// ---------------------------------------------------------------------------------------------

fn deck_point(which: &str) -> Option<(f32, f32)> {
    with_runtime(|rt| {
        let (w, h) = rt.viewport_size();
        let geometry = rt.presentation_geometry(w, h)?;
        let rect = match which {
            "spotlight" => geometry.deck.spotlight_btn,
            "laser" => geometry.deck.laser_btn,
            "theme" => geometry.deck.theme_btn,
            _ => Rect::ZERO,
        };
        if rect.is_empty() {
            None
        } else {
            Some(center(rect))
        }
    })
}

fn scenario_deck() {
    after(700, || {
        with_runtime(|rt| {
            rt.outline_visible = false;
            rt.navigation_width = 60.0;
            rt.sidebar_width = 180.0;
            rt.dark = true; // show the inkstone default so XuanPaper is a visible contrast
            rt.set_lens(DocLens::Presentation);
        });
        let _ = ensure_now();
        snapshot("60-deck-base-inkstone.png");

        // Spotlight: real topbar hit → on, arrow move, real hit → off.
        if let Some((x, y)) = deck_point("spotlight") {
            log(&format!("click spotlight at {x:.1},{y:.1}"));
            click(x, y);
        } else {
            log("spotlight button not visible");
        }
        let s = with_runtime(|rt| {
            format!(
                "after spotlight click: enabled={} target={:?}",
                rt.active_tab().unwrap().spotlight_enabled,
                rt.active_tab().unwrap().spotlight_target
            )
        });
        log(&s);
        snapshot("60-deck-spotlight.png");
        with_runtime(|rt| {
            rt.presentation_key(0x28, false);
            rt.presentation_key(0x28, false);
        });
        log(&format!(
            "spotlight after down-down: target={:?}",
            with_runtime(|rt| rt.active_tab().unwrap().spotlight_target)
        ));
        snapshot("60-deck-spotlight-moved.png");
        if let Some((x, y)) = deck_point("spotlight") {
            click(x, y);
        }
        snapshot("60-deck-spotlight-off.png");
        after(80, || {
            // Laser: click on, move a trail inside the stage, snapshot immediately.
            if let Some((x, y)) = deck_point("laser") {
                log(&format!("click laser at {x:.1},{y:.1}"));
                click(x, y);
            } else {
                log("laser button not visible");
            }
            let content = with_runtime(|rt| rt.presentation_content_rect());
            let y = (content.top + content.bottom) * 0.5;
            for i in 0..8 {
                let x = content.left + 30.0 + (content.width() - 60.0) * i as f32 / 7.0;
                with_runtime(|rt| rt.pointer_moved(x, y + (i as f32 * 4.0) % 18.0));
            }
            log(&format!(
                "laser on: enabled={} trail_points={}",
                with_runtime(|rt| rt.active_tab().unwrap().laser_enabled),
                with_runtime(|rt| rt.active_tab().unwrap().laser_trail.len())
            ));
            snapshot("60-deck-laser.png");
            if let Some((x, y)) = deck_point("laser") {
                click(x, y);
            }
            log(&format!(
                "laser off: enabled={} trail_points={}",
                with_runtime(|rt| rt.active_tab().unwrap().laser_enabled),
                with_runtime(|rt| rt.active_tab().unwrap().laser_trail.len())
            ));
            after(40, || {
                // Theme: one click to XuanPaper; global dark must stay true.
                if let Some((x, y)) = deck_point("theme") {
                    log(&format!("click theme at {x:.1},{y:.1}"));
                    click(x, y);
                } else {
                    log("theme button not visible");
                }
                log(&format!(
                    "after theme click: presentation_theme={:?} global_dark={}",
                    with_runtime(|rt| rt.active_tab().unwrap().presentation_theme),
                    with_runtime(|rt| rt.dark)
                ));
                snapshot("60-deck-theme-paper.png");
                after(200, finish);
            });
        });
    });
}

// ---------------------------------------------------------------------------------------------
// #37B mindmap zoom/pan
// ---------------------------------------------------------------------------------------------

fn scan_mindmap_hit(want_surface: bool) -> Option<(f32, f32)> {
    with_runtime(|rt| {
        let (w, h) = rt.viewport_size();
        let editor = rt.editor_area(w, h);
        let state = rt.tabs.get(rt.active?)?.mindmap.as_ref()?;
        let layout = crate::ui::mindmap_view::layout(state, editor);
        let mut yy = if want_surface { editor.bottom - 10.0 } else { editor.top + 2.0 };
        while if want_surface { yy > editor.top } else { yy < editor.bottom } {
            let mut xx = editor.left + 4.0;
            while xx < editor.right {
                let hit = layout.hit(xx, yy);
                let matches = if want_surface {
                    hit == Some(crate::ui::mindmap_view::Hit::Surface)
                } else {
                    hit == Some(crate::ui::mindmap_view::Hit::ZoomIn)
                };
                if matches {
                    return Some((xx, yy));
                }
                xx += 12.0;
            }
            yy += if want_surface { -16.0 } else { 8.0 };
        }
        None
    })
}

fn scenario_mindmap() {
    after(700, || {
        with_runtime(|rt| {
            rt.outline_visible = false;
            rt.navigation_width = 60.0;
            rt.sidebar_width = 180.0;
            rt.set_lens(DocLens::MindMap);
        });
        let _ = ensure_now();
        let before = with_runtime(|rt| {
            let state = rt.tabs[0].mindmap.as_ref().unwrap();
            (
                state.view.zoom,
                state.view.x,
                state.view.y,
                rt.tabs[0].buffer.text().to_owned(),
                rt.tabs[0].buffer.dirty(),
            )
        });
        log(&format!("mindmap before: zoom={:.3} x={:.1} y={:.1} dirty={}", before.0, before.1, before.2, before.4));
        snapshot("61-mindmap-before.png");
        if let Some((x, y)) = scan_mindmap_hit(false) {
            log(&format!("click ZoomIn at {x:.1},{y:.1}"));
            click(x, y);
        } else {
            log("ZoomIn toolbar hit not found");
        }
        let after_zoom = with_runtime(|rt| rt.tabs[0].mindmap.as_ref().unwrap().view.zoom);
        log(&format!("mindmap after zoom-button: zoom={:.3}", after_zoom));
        snapshot("61-mindmap-zoom.png");
        if let Some((x, y)) = scan_mindmap_hit(true) {
            log(&format!("drag Surface from {x:.1},{y:.1}"));
            with_runtime(|rt| {
                let _ = rt.pointer_down(x, y);
                rt.pointer_drag(x + 48.0, y + 24.0);
                rt.pointer_up(x + 48.0, y + 24.0);
            });
        } else {
            log("Surface hit not found");
        }
        let after_pan = with_runtime(|rt| {
            let state = rt.tabs[0].mindmap.as_ref().unwrap();
            (
                state.view.zoom,
                state.view.x,
                state.view.y,
                rt.tabs[0].buffer.text() == before.3,
                rt.tabs[0].buffer.dirty(),
            )
        });
        log(&format!(
            "mindmap after pan: zoom={:.3} x={:.1} y={:.1} text_same={} dirty={}",
            after_pan.0, after_pan.1, after_pan.2, after_pan.3, after_pan.4
        ));
        snapshot("61-mindmap-pan.png");
        after(200, finish);
    });
}

// ---------------------------------------------------------------------------------------------
// #37C standalone interactive find
// ---------------------------------------------------------------------------------------------

fn scenario_find() {
    after(700, || {
        let _ = ensure_now();
        let before = with_runtime(|rt| {
            rt.interactive_page.as_ref().map(|p| p.dom().text_content()).unwrap_or_default()
        });
        with_runtime(|rt| rt.show_find_here());
        crate::platform_macos::text_input::insert_str("检索词");
        let count = with_runtime(|rt| {
            let (width, height) = rt.viewport_size();
            let area = Rect::from_size(0.0, 0.0, width, height);
            let count = rt.interactive_find_rects(area).len();
            rt.interactive_find.current = if count > 0 { Some(0) } else { None };
            count
        });
        log(&format!(
            "find opened: active={} query={:?} count={}",
            with_runtime(|rt| rt.find_is_active()),
            with_runtime(|rt| rt.interactive_find.query.clone()),
            count
        ));
        snapshot("62-interactive-find.png");
        let step = with_runtime(|rt| {
            rt.find_next();
            rt.interactive_find.current
        });
        log(&format!("after next: current={step:?}"));
        snapshot("62-interactive-find-next.png");
        let before_none = with_runtime(|rt| {
            rt.interactive_find.query = "绝不存在的词".into();
            rt.interactive_find.current = None;
            rt.find_next()
        });
        log(&format!("no-hit find_next returned {before_none}"));
        snapshot("62-interactive-find-none.png");
        let after_dom = with_runtime(|rt| {
            rt.interactive_find.clear();
            rt.interactive_page.as_ref().map(|p| p.dom().text_content()).unwrap_or_default()
        });
        log(&format!("dom unchanged by find={}", before == after_dom));
        snapshot("62-interactive-find-closed.png");
        after(200, finish);
    });
}

// ---------------------------------------------------------------------------------------------
// #36 next-step 3 clicks
// ---------------------------------------------------------------------------------------------

fn element_center_in_doc(doc: &Document, id: &str) -> Option<(f32, f32)> {
    for spec in doc.embed_specs.iter().flatten() {
        if let Some(state) = doc.embeds.get(&spec.key) {
            if let Some(elem) = state.element_by_id(id) {
                if let Some(area) = state.last_area() {
                    for (rect, hit) in state.layout_entries(area).0 {
                        if hit == InteractiveHit::Element(elem, Control::Button) {
                            return Some(center(rect));
                        }
                    }
                }
            }
        }
    }
    None
}

fn step3_texts() -> Vec<String> {
    with_runtime(|rt| {
        let Some(doc) = rt.drive_slide_doc() else {
            return Vec::new();
        };
        doc.embed_specs
            .iter()
            .flatten()
            .filter_map(|spec| {
                doc.embeds
                    .get(&spec.key)
                    .map(|state| state.dom().text_content())
            })
            .collect()
    })
}

fn scenario_next3() {
    after(700, || {
        with_runtime(|rt| {
            rt.set_lens(DocLens::Presentation);
        });
        let _ = ensure_now();
        log(&format!("initial doms={:?}", step3_texts()));
        snapshot("50-next-0.png");
        for step in 1..=3 {
            let center = with_runtime(|rt| {
                let doc = rt.drive_slide_doc()?;
                element_center_in_doc(doc, "step")
            });
            let Some((x, y)) = center else {
                log(&format!("step {step}: button not found"));
                finish();
                return;
            };
            let result = with_runtime(|rt| {
                let down = rt.document_pointer_down(x, y);
                let up = rt.document_pointer_release(x, y);
                let name = match down {
                    PointerResult::Source(_) => "source",
                    PointerResult::Consumed => "consumed",
                    PointerResult::Passed => "passed",
                };
                format!("{name} release={up}")
            });
            log(&format!("step {step} click at {x:.1},{y:.1}: {result}"));
            log(&format!("step {step} doms={:?}", step3_texts()));
            snapshot(&format!("50-next-{step}.png"));
        }
        after(200, finish);
    });
}

// ---------------------------------------------------------------------------------------------
// #33 generative widget / chart
// ---------------------------------------------------------------------------------------------

fn scenario_widget(chart_only: bool) {
    after(800, move || {
        with_runtime(|rt| {
            rt.outline_visible = false;
            rt.navigation_width = 60.0;
            rt.sidebar_width = 180.0;
        });
        let _ = ensure_now();
        after(250, move || {
            let _ = ensure_now();
            if chart_only {
                snapshot("40-chart-initial.png");
                let info = with_runtime(|rt| {
                    let widgets = rt.tabs[0].pane.embeds.widgets();
                    let widget = widgets
                        .iter()
                        .find(|w| w.source().contains("仅为数学情景"))?;
                    let plot = widget.plot_rect()?;
                    Some((center(plot), widget.hovered_point()))
                });
                let Some((point, _)) = info else {
                    log("chart plot_rect not found");
                    finish();
                    return;
                };
                let (x, y) = point;
                with_runtime(|rt| rt.pointer_moved(x, y));
                log(&format!(
                    "chart hover at {x:.1},{y:.1}: hovered_point={:?}",
                    with_runtime(|rt| {
                        rt.tabs[0]
                            .pane
                            .embeds
                            .widgets()
                            .iter()
                            .find(|w| w.source().contains("仅为数学情景"))
                            .and_then(|w| w.hovered_point())
                    })
                ));
                snapshot("40-chart-hover.png");
                after(200, finish);
                return;
            }
            snapshot("40-widget-initial.png");
            let info = with_runtime(|rt| {
                let widget = rt.tabs[0]
                    .pane
                    .embeds
                    .widgets()
                    .into_iter()
                    .find(|w| w.source().contains("纯现金"))?;
                let metrics = widget.metric_values();
                let track = widget.slider_track(0)?;
                let area = widget.last_area()?;
                Some((metrics, track, area))
            });
            let Some((metrics, track, _area)) = info else {
                log("widget not active / slider missing");
                finish();
                return;
            };
            log(&format!("widget initial metrics={metrics:?}"));
            // The widget is taller than the window: bring the first slider into view.
            let new_scroll = with_runtime(|rt| {
                let (w, h) = rt.viewport_size();
                let editor = rt.editor_area(w, h);
                let idx = rt.active?;
                let max = rt.tabs[idx].pane.max_scroll(editor).max(0.0);
                let current = rt.tabs[idx].scroll;
                let target = (current + (track.top - editor.top - 110.0)).clamp(0.0, max);
                rt.tabs[idx].scroll = target;
                rt.dirty = true;
                Some((current, target, max))
            });
            log(&format!("widget scroll to controls: {new_scroll:?}"));
            let _ = ensure_now();
            snapshot("40-widget-controls.png");
            // Coordinates after the scroll moved the widget.
            let track = with_runtime(|rt| {
                rt.tabs[0]
                    .pane
                    .embeds
                    .widgets()
                    .into_iter()
                    .find(|w| w.source().contains("纯现金"))
                    .and_then(|w| w.slider_track(0))
            });
            let Some(track) = track else {
                log("slider track missing after scroll");
                finish();
                return;
            };
            let y = (track.top + track.bottom) * 0.5;
            with_runtime(|rt| {
                let _ = rt.pointer_down(track.left + 2.0, y);
                rt.pointer_drag(track.right + 12.0, y);
                rt.pointer_up(track.right + 12.0, y);
            });
            let _ = ensure_now();
            let after_drag = with_runtime(|rt| {
                rt.tabs[0]
                    .pane
                    .embeds
                    .widgets()
                    .into_iter()
                    .find(|w| w.source().contains("纯现金"))
                    .map(|w| (w.metric_values(), w.is_modified(), w.reset_rect()))
            });
            log(&format!("widget after drag: {:?}", after_drag));
            // Bring the widget's top reset control back into view for a real click.
            with_runtime(|rt| {
                let idx = rt.active.unwrap();
                rt.tabs[idx].scroll = (rt.tabs[idx].scroll - 48.0).max(0.0);
                rt.dirty = true;
            });
            let _ = ensure_now();
            snapshot("40-widget-max.png");
            let reset = with_runtime(|rt| {
                rt.tabs[0]
                    .pane
                    .embeds
                    .widgets()
                    .into_iter()
                    .find(|w| w.source().contains("纯现金"))
                    .and_then(|w| w.reset_rect())
            });
            if let Some(reset) = reset {
                let (x, y) = center(reset);
                click(x, y);
            } else {
                log("widget reset_rect missing");
            }
            let reset_metrics = with_runtime(|rt| {
                rt.tabs[0]
                    .pane
                    .embeds
                    .widgets()
                    .into_iter()
                    .find(|w| w.source().contains("纯现金"))
                    .map(|w| w.metric_values())
            });
            log(&format!("widget after reset metrics={reset_metrics:?}"));
            snapshot("40-widget-reset.png");
            after(200, finish);
        });
    });
}

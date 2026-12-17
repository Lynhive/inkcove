//! C-006 证据驱动：只在设置了 `INKCOVE_C006_DRIVE` 时启用（正常启动完全不碰）。
//!
//! 本机 2026-12-15 19:00 的桌面处于锁屏（`CGSSessionScreenIsLocked=Yes`）→ 不能走
//! OS 级点击 / `screencapture`。这个模块用 app 自己的 `NSTimer`（加到 common modes，
//! modal dialog 里也照常触发）在主线程上调用与 view 事件处理同一批 `Runtime` 方法；
//! 「窗口截图」用 `Runtime.frame.image`（就是上屏那个 CGImage）→ NSBitmapImageRep
//! → PNG，宽高 / 像素与窗口原图一致。对话框截图用 NSAlert 的 contentView
//! `cacheDisplayInRect:toBitmapImageRep:`。

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSModalPanelRunLoopMode,
    NSEventTrackingRunLoopMode,
};
use objc2_foundation::{
    NSDictionary, NSRange, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer,
};

use crate::platform_macos::state::Document;
use crate::platform_macos::{with_runtime, PointerResult};
use crate::ui::doc_lens::DocLens;
use crate::ui::document::{self, Block, Decoration};
use crate::ui::interactive;
use crate::ui::layout::Rect;

// ---------------------------------------------------------------------------
// 主线程任务队列（NSTimer 每 50ms 排一次到期的 task）。
// ---------------------------------------------------------------------------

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
    #[name = "InkcoveC006Ticker"]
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
    eprintln!("[c006] {message}");
}

fn out_dir() -> PathBuf {
    std::env::var_os("INKCOVE_C006_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("artifacts/c006"))
}

fn current_path() -> PathBuf {
    with_runtime(|runtime| {
        runtime.drive_document().map(|doc| doc.path.clone()).unwrap_or_default()
    })
}

fn sha256(path: &Path) -> String {
    let output = Command::new("/usr/bin/shasum")
        .arg("-a")
        .arg("256")
        .arg(path)
        .output();
    match output {
        Ok(output) => String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_owned(),
        Err(_) => String::new(),
    }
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

fn dump_frame_png(path: &Path) -> bool {
    let mtm = MainThreadMarker::new().expect("c006: main thread");
    let image = with_runtime(|runtime| runtime.frame.as_ref().map(|frame| frame.image.clone()));
    let Some(image) = image else {
        log("no frame image to dump");
        return false;
    };
    let rep = NSBitmapImageRep::initWithCGImage(mtm.alloc::<NSBitmapImageRep>(), &image);
    write_rep_png(&rep, path)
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
    let ok = dump_frame_png(&path);
    log(&format!("snapshot {name}: {}", if ok { "ok" } else { "FAILED" }));
    ok
}

fn finish() {
    log("DONE");
    let mtm = MainThreadMarker::new().expect("c006: main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.terminate(None);
}

// ---------------------------------------------------------------------------
// 几何 / runtime 查询（与 view / state 里的同一套公式）。
// ---------------------------------------------------------------------------

fn slide_dom_texts() -> Vec<String> {
    with_runtime(|runtime| {
        let Some(doc) = runtime.drive_slide_doc() else {
            return Vec::new();
        };
        doc.embed_specs
            .iter()
            .flatten()
            .filter_map(|spec| doc.embeds.get(&spec.key).map(|state| state.dom().text_content()))
            .collect()
    })
}

fn manuscript_dom_texts() -> Vec<String> {
    with_runtime(|runtime| {
        let Some(doc) = runtime.drive_document() else {
            return Vec::new();
        };
        doc.embed_specs
            .iter()
            .flatten()
            .filter_map(|spec| doc.embeds.get(&spec.key).map(|state| state.dom().text_content()))
            .collect()
    })
}

fn active_embed_count() -> usize {
    with_runtime(|runtime| {
        runtime.drive_slide_doc().map(|doc| doc.embeds.len()).unwrap_or(0)
    })
}

fn select_button(rect: Rect) -> Rect {
    let width = ((rect.width() - 12.0) * 0.5).clamp(1.0, 66.0);
    Rect::new(
        rect.right - 4.0 - width,
        rect.top + 4.0,
        rect.right - 4.0,
        rect.top + 32.0,
    )
}

fn source_button(rect: Rect) -> Rect {
    let select = select_button(rect);
    Rect::new(
        select.left - 4.0 - select.width(),
        select.top,
        select.left - 4.0,
        select.bottom,
    )
}

fn center(rect: Rect) -> (f32, f32) {
    (
        (rect.left + rect.right) * 0.5,
        (rect.top + rect.bottom) * 0.5,
    )
}

fn slide_cards() -> Vec<Rect> {
    with_runtime(|runtime| {
        let Some(doc) = runtime.drive_slide_doc() else {
            return Vec::new();
        };
        let area = runtime.presentation_content_rect();
        let pad = crate::ui::editor_preferences::current().padding_left;
        doc.layout
            .lines
            .iter()
            .filter(|line| line.decoration == Decoration::Interactive)
            .map(|line| {
                Rect::from_size(
                    area.left + pad + line.x,
                    area.top + line.y - runtime.drive_slide_scroll(),
                    (document::content_width(area) - line.x * 2.0).max(40.0),
                    line.height,
                )
            })
            .collect()
    })
}

fn slide_card_containing(marker: &str) -> Option<Rect> {
    with_runtime(|runtime| {
        let doc = runtime.drive_slide_doc()?;
        let area = runtime.presentation_content_rect();
        let pad = crate::ui::editor_preferences::current().padding_left;
        doc.layout
            .lines
            .iter()
            .filter(|line| line.decoration == Decoration::Interactive)
            .find_map(|line| {
                let block = doc.parsed.blocks.get(line.block)?;
                let Block::Interactive(html) = &block.block else {
                    return None;
                };
                if !html.contains(marker) {
                    return None;
                }
                Some(Rect::from_size(
                    area.left + pad + line.x,
                    area.top + line.y - runtime.drive_slide_scroll(),
                    (document::content_width(area) - line.x * 2.0).max(40.0),
                    line.height,
                ))
            })
    })
}

fn manuscript_card() -> Option<Rect> {
    with_runtime(|runtime| {
        let doc = runtime.drive_document()?;
        let line = doc
            .layout
            .lines
            .iter()
            .find(|line| line.decoration == Decoration::Interactive)?;
        let (width, height) = runtime.viewport_size();
        let area = Rect::new(0.0, 0.0, width, height);
        let pad = crate::ui::editor_preferences::current().padding_left;
        Some(Rect::from_size(
            area.left + pad + line.x,
            area.top + line.y - doc.scroll,
            (document::content_width(area) - line.x * 2.0).max(40.0),
            line.height,
        ))
    })
}

fn element_center_in_doc(doc: &Document, id: &str) -> Option<(f32, f32)> {
    for spec in doc.embed_specs.iter().flatten() {
        if let Some(state) = doc.embeds.get(&spec.key) {
            if let Some(elem) = state.element_by_id(id) {
                if let Some(area) = state.last_area() {
                    let (entries, _, _) = state.layout_entries(area);
                    for (rect, hit) in entries {
                        if hit == interactive::Hit::Element(elem, interactive::Control::Button) {
                            return Some(center(rect));
                        }
                    }
                }
            }
        }
    }
    None
}

fn element_center(id: &str) -> Option<(f32, f32)> {
    with_runtime(|runtime| {
        let doc = runtime.drive_slide_doc()?;
        element_center_in_doc(doc, id)
    })
}

fn element_center_manuscript(id: &str) -> Option<(f32, f32)> {
    with_runtime(|runtime| {
        let doc = runtime.drive_document()?;
        element_center_in_doc(doc, id)
    })
}

fn pointer_click(x: f32, y: f32) -> &'static str {
    let down = with_runtime(|runtime| runtime.document_pointer_down(x, y));
    let up = with_runtime(|runtime| runtime.document_pointer_release(x, y));
    let name = match &down {
        PointerResult::Source(_) => "source",
        PointerResult::Consumed => "consumed",
        PointerResult::Passed => "passed",
    };
    log(&format!(
        "pointer_click ({x:.1},{y:.1}) -> {name} release={up}"
    ));
    name
}

/// 当前 slide 的「源码」按钮 → PointerResult::Source(range)。真的走 document_pointer_down。
fn source_action_for(marker: Option<&str>) -> Option<std::ops::Range<usize>> {
    let card = match marker {
        Some(marker) => slide_card_containing(marker)?,
        None => *slide_cards().first()?,
    };
    let (x, y) = center(source_button(card));
    match with_runtime(|runtime| runtime.document_pointer_down(x, y)) {
        PointerResult::Source(range) => {
            log(&format!(
                "source click at ({x:.1},{y:.1}) -> Source({}..{})",
                range.start, range.end
            ));
            Some(range)
        }
        other => {
            log("source click did not produce Source");
            let _ = other;
            None
        }
    }
}

fn scroll_slide_to_marker(marker: &str) -> Option<f32> {
    let mut result = None;
    with_runtime(|runtime| {
        let Some(doc) = runtime.drive_slide_doc() else {
            return;
        };
        let area = runtime.presentation_content_rect();
        let max_scroll = doc.max_scroll(area.height());
        let Some(line) = doc.layout.lines.iter().find(|line| {
            line.decoration == Decoration::Interactive
                && matches!(
                    doc.parsed.blocks.get(line.block).map(|block| &block.block),
                    Some(Block::Interactive(html)) if html.contains(marker)
                )
        }) else {
            return;
        };
        let target = (line.y - 40.0).clamp(0.0, max_scroll);
        runtime.drive_set_slide_scroll(target);
        runtime.dirty = true;
        log(&format!("slide_scroll -> {target:.1} (max {max_scroll:.1})"));
        result = Some(target);
    });
    result
}

fn scroll_slide_to_marker_bottom(marker: &str) -> Option<f32> {
    let mut result = None;
    with_runtime(|runtime| {
        let Some(doc) = runtime.drive_slide_doc() else {
            return;
        };
        let area = runtime.presentation_content_rect();
        let max_scroll = doc.max_scroll(area.height());
        let Some(line) = doc.layout.lines.iter().find(|line| {
            line.decoration == Decoration::Interactive
                && matches!(
                    doc.parsed.blocks.get(line.block).map(|block| &block.block),
                    Some(Block::Interactive(html)) if html.contains(marker)
                )
        }) else {
            return;
        };
        let target = (line.y + line.height - area.height() + 40.0).clamp(0.0, max_scroll);
        runtime.drive_set_slide_scroll(target);
        runtime.dirty = true;
        log(&format!("slide_scroll bottom-aligned -> {target:.1} (max {max_scroll:.1})"));
        result = Some(target);
    });
    result
}

fn block_info(marker: &str) -> Option<(bool, f32, String)> {
    with_runtime(|runtime| {
        let doc = runtime.drive_slide_doc()?;
        for spec in doc.embed_specs.iter().flatten() {
            if spec.html.contains(marker) {
                let state = doc.embeds.get(&spec.key)?;
                return Some((
                    state.scrollable(),
                    state.scroll_offset(),
                    state.dom().text_content(),
                ));
            }
        }
        None
    })
}

fn click_in_block_body(marker: &str) -> bool {
    // 「页面」而不是标题条：点 body 中央可以拿焦点（Pool::press）。
    let Some(card) = slide_card_containing(marker) else {
        return false;
    };
    let (x, y) = (
        (card.left + card.right) * 0.5,
        card.top + 36.0 + (card.height() - 36.0) * 0.5,
    );
    let down = with_runtime(|runtime| runtime.document_pointer_down(x, y));
    let up = with_runtime(|runtime| runtime.document_pointer_release(x, y));
    log(&format!(
        "click embed body ({x:.1},{y:.1}) release={up} consumed={}",
        matches!(down, PointerResult::Consumed)
    ));
    matches!(down, PointerResult::Consumed)
}


fn scroll_embed_to_bottom(marker: &str) -> bool {
    with_runtime(|runtime| {
        let Some(doc) = runtime.drive_slide_doc() else {
            return false;
        };
        for spec in doc.embed_specs.iter().flatten() {
            if spec.html.contains(marker) {
                if let Some(state) = doc.embeds.get(&spec.key) {
                    let metrics = state.last_area().map(|area| {
                        let (_, body, content_height) = state.layout_entries(area);
                        (body.height(), content_height)
                    });
                    state.scroll_by(-100.0);
                    log(&format!(
                        "scroll_embed_to_bottom: body/content={metrics:?} offset={}",
                        state.scroll_offset()
                    ));
                    return true;
                }
            }
        }
        false
    })
}

fn capture_editor_window(name: &str) -> bool {
    let Some(handles) = crate::platform_macos::embed_editor::current_editor_handles() else {
        log("no editor handles");
        return false;
    };
    let window = handles.alert.window();
    let Some(view) = window.contentView() else {
        log("editor window has no content view");
        return false;
    };
    let bounds = view.bounds();
    let Some(rep) = view.bitmapImageRepForCachingDisplayInRect(bounds) else {
        log("no bitmap rep for editor");
        return false;
    };
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
    let ok = write_rep_png(&rep, &out_dir().join(name));
    log(&format!(
        "editor window capture {name}: {} ({:.0}x{:.0})",
        if ok { "ok" } else { "FAILED" },
        bounds.size.width,
        bounds.size.height
    ));
    ok
}

fn dialog_text() -> String {
    crate::platform_macos::embed_editor::current_editor_handles()
        .map(|handles| handles.text_view.string().to_string())
        .unwrap_or_default()
}

fn click_dialog_button(save: bool) {
    if let Some(handles) = crate::platform_macos::embed_editor::current_editor_handles() {
        let button = if save {
            handles.save_button.clone()
        } else {
            handles.cancel_button.clone()
        };
        log(&format!(
            "dialog button click: {}",
            if save { "save" } else { "cancel" }
        ));
        unsafe { button.performClick(None) };
    } else {
        log("click_dialog_button: no dialog");
    }
}

fn dialog_info() -> (String, String) {
    match crate::platform_macos::embed_editor::current_editor_handles() {
        Some(handles) => (
            handles.alert.messageText().to_string(),
            handles.alert.informativeText().to_string(),
        ),
        None => (String::new(), String::new()),
    }
}

// ---------------------------------------------------------------------------
// 场景入口。
// ---------------------------------------------------------------------------

pub fn start() {
    let Ok(scenario) = std::env::var("INKCOVE_C006_DRIVE") else {
        return;
    };
    let mtm = MainThreadMarker::new().expect("c006: main thread");
    let ticker = Ticker::alloc(mtm).set_ivars(TickerIvars);
    let ticker: Retained<Ticker> = unsafe { msg_send![super(ticker), init] };
    // 两个 timer 同一个 selector：一个 callback 卡在 NSAlert runModal 里时，NSTimer 自己
    // 不会重入同一个 timer 的回调（nested run loop 里还是同一个 timer）；第二个 timer
    // 才能在 modal loop 里继续跑 run_due（对话框自动化）。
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
            // NSAlert 的 runModal 跑 NSModalPanelRunLoopMode —— 显式挂上。
            run_loop.addTimer_forMode(&timer, NSModalPanelRunLoopMode);
            run_loop.addTimer_forMode(&timer, NSEventTrackingRunLoopMode);
        }
        timers.push(timer);
    }
    TICKER.with(|slot| *slot.borrow_mut() = Some((ticker, timers)));

    log(&format!("scenario={scenario}"));
    match scenario.as_str() {
        "render" => scenario_render(),
        "tick" => scenario_tick(),
        "wheel" => scenario_wheel(),
        "key" => scenario_key(),
        "dialog" => scenario_dialog(),
        "reopen" => scenario_reopen(),
        "cancel" => scenario_cancel(),
        "empty" => scenario_empty(),
        "conflict" => scenario_conflict(),
        "textedit" => scenario_textedit(),
        "manuscript" => scenario_manuscript(),
        "lenses" => scenario_lenses(),
        "crlf" => scenario_crlf(),
        "step1" => scenario_step1(),
        other => {
            log(&format!("unknown scenario {other}"));
            finish();
        }
    }
}

fn scenario_render() {
    after(500, || {
        let changed = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        log(&format!("set_lens Presentation changed={changed}"));
        snapshot("10-present-embed.png");
        log(&format!(
            "slides={} index={} active={} doms={:?}",
            with_runtime(|runtime| runtime.drive_slides_len()),
            with_runtime(|runtime| runtime.drive_slide_index()),
            active_embed_count(),
            slide_dom_texts()
        ));
        snapshot("16-header-buttons.png");

        after(300, || {
            let Some((x, y)) = element_center("step") else {
                log("step element missing");
                finish();
                return;
            };
            pointer_click(x, y);
            snapshot("12-present-step1.png");
            log(&format!("after step doms={:?}", slide_dom_texts()));

            after(300, || {
                let Some((x, y)) = element_center("reset") else {
                    log("reset element missing");
                    finish();
                    return;
                };
                pointer_click(x, y);
                snapshot("13-present-reset.png");
                log(&format!("after reset doms={:?}", slide_dom_texts()));

                after(300, || {
                    // 「选中」：只消费点击——不切页、不改盘。
                    let Some(card) = slide_cards().first().copied() else {
                        log("no slide card");
                        finish();
                        return;
                    };
                    let (sx, sy) = center(select_button(card));
                    let action_kind = with_runtime(|runtime| {
                        match runtime.embed_action_at(sx, sy) {
                            Some(crate::platform_macos::state::EmbedAction::Select(_)) => "Select",
                            Some(crate::platform_macos::state::EmbedAction::Source(_)) => "Source",
                            Some(crate::platform_macos::state::EmbedAction::Run(_, _)) => "Run",
                            None => "None",
                        }
                    });
                    let index_before = with_runtime(|runtime| runtime.drive_slide_index());
                    let path = current_path();
                    let sha_before = sha256(&path);
                    pointer_click(sx, sy);
                    log(&format!(
                        "select action={action_kind} index {index_before}->{} sha_same={}",
                        with_runtime(|runtime| runtime.drive_slide_index()),
                        sha_before == sha256(&path)
                    ));

                    after(300, || {
                        // 点右上角停止 → body 回「点击运行」。
                        let stop_center = with_runtime(|runtime| {
                            let doc = runtime.drive_slide_doc()?;
                            for spec in doc.embed_specs.iter().flatten() {
                                if let Some(state) = doc.embeds.get(&spec.key) {
                                    let area = state.last_area()?;
                                    return Some((
                                        area.right - 8.0 - 13.0,
                                        area.top + 8.0 + 13.0,
                                    ));
                                }
                            }
                            None
                        });
                        let Some((x, y)) = stop_center else {
                            log("no active embed to stop");
                            finish();
                            return;
                        };
                        pointer_click(x, y);
                        snapshot("17-stopped.png");
                        log(&format!(
                            "after stop active={} doms={:?}",
                            active_embed_count(),
                            slide_dom_texts()
                        ));

                        after(300, || {
                            let Some(card) = slide_cards().first().copied() else {
                                log("no slide card after stop");
                                finish();
                                return;
                            };
                            let (x, y) = (
                                (card.left + card.right) * 0.5,
                                card.top + 36.0 + (card.height() - 36.0) * 0.5,
                            );
                            let action_kind = with_runtime(|runtime| {
                                match runtime.embed_action_at(x, y) {
                                    Some(crate::platform_macos::state::EmbedAction::Run(_, _)) => {
                                        "Run"
                                    }
                                    _ => "NotRun",
                                }
                            });
                            log(&format!("click-run action={action_kind}"));
                            pointer_click(x, y);
                            snapshot("17-run-again.png");
                            log(&format!(
                                "after run-again active={} doms={:?}",
                                active_embed_count(),
                                slide_dom_texts()
                            ));
                            after(300, finish);
                        });
                    });
                });
            });
        });
    });
}

fn scenario_tick() {
    after(500, || {
        let changed = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        log(&format!("set_lens Presentation changed={changed}"));
        snapshot("11-present-tick-start.png");
        log(&format!("t0 doms={:?}", slide_dom_texts()));
        after(2200, || {
            // 这期间没有任何手动 tick：display link 必须 tick 当前 slide 的 embeds。
            snapshot("11-present-tick.png");
            log(&format!("t+1.8s doms={:?}", slide_dom_texts()));
            after(200, finish);
        });
    });
}

fn scenario_step1() {
    after(500, || {
        with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        snapshot("10-present-embed.png");
        after(300, || {
            let Some((x, y)) = element_center("step") else {
                finish();
                return;
            };
            pointer_click(x, y);
            snapshot("12-present-step1.png");
            log(&format!("after step doms={:?}", slide_dom_texts()));
            after(200, finish);
        });
    });
}

fn scenario_wheel() {
    after(500, || {
        let changed = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        log(&format!(
            "set_lens Presentation changed={changed} slides={}",
            with_runtime(|runtime| runtime.drive_slides_len())
        ));
        snapshot("14-deck-top.png");
        scroll_slide_to_marker("滚动与按键");
        snapshot("14-deck-scrolled.png");
        let Some((scrollable, offset_before, _)) = block_info("滚动与按键") else {
            log("scroll block state missing");
            finish();
            return;
        };
        let Some(card) = slide_card_containing("滚动与按键") else {
            log("scroll block card missing");
            finish();
            return;
        };
        let (x, y) = center(card);
        let index_before = with_runtime(|runtime| runtime.drive_slide_index());
        let slide_scroll_before = with_runtime(|runtime| runtime.drive_slide_scroll());
        // AppKit scrollingDeltaY 往下滚是负 → notches 负；先试一下往上滚（在顶部应不动）。
        let up_handled = with_runtime(|runtime| runtime.slide_wheel(x, y, 1.0));
        let (_, offset_at_top, _) = block_info("滚动与按键").unwrap_or((false, 0.0, String::new()));
        log(&format!(
            "wheel up at top: handled={up_handled} offset={offset_at_top:.1}"
        ));
        let handled = with_runtime(|runtime| runtime.slide_wheel(x, y, -1.0));
        let (_, offset_after, _) = block_info("滚动与按键").unwrap_or((false, 0.0, String::new()));
        let index_after = with_runtime(|runtime| runtime.drive_slide_index());
        let slide_scroll_after = with_runtime(|runtime| runtime.drive_slide_scroll());
        log(&format!(
            "wheel over embed: scrollable={scrollable} handled={handled} offset {offset_before:.1}->{offset_after:.1} slide_index {index_before}->{index_after} slide_scroll {slide_scroll_before:.1}->{slide_scroll_after:.1}"
        ));
        snapshot("14-wheel-after.png");

        after(300, || {
            // 块没吃：用舞台左上角（卡片外）的同一条 slide_wheel，再照 view 走 presentation_scroll。
            let (x, y) = with_runtime(|runtime| {
                let area = runtime.presentation_content_rect();
                (area.left + 2.0, area.top + 2.0)
            });
            let handled = with_runtime(|runtime| runtime.slide_wheel(x, y, 1.0));
            let before = with_runtime(|runtime| runtime.drive_slide_scroll());
            let changed = with_runtime(|runtime| runtime.presentation_scroll(72.0));
            let after_scroll = with_runtime(|runtime| runtime.drive_slide_scroll());
            log(&format!(
                "wheel outside embed: handled={handled} -> presentation_scroll changed={changed} slide_scroll {before:.1}->{after_scroll:.1}"
            ));
            log("drag: fixtures have no draggable control; routing implemented in document_pointer_drag / document_pointer_release (presentation -> current slide_doc.embeds)");
            after(200, finish);
        });
    });
}

fn scenario_key() {
    after(500, || {
        let changed = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        log(&format!("set_lens Presentation changed={changed}"));
        snapshot("15-deck-top.png");
        scroll_slide_to_marker("滚动与按键");
        snapshot("15-present-key-before.png");
        let click_ok = click_in_block_body("滚动与按键");
        log(&format!("focus click consumed={click_ok}"));

        after(300, || {
            let Some((_, _, dom_before)) = block_info("滚动与按键") else {
                log("key block state missing");
                finish();
                return;
            };
            let index_before = with_runtime(|runtime| runtime.drive_slide_index());
            let presentation_handled = with_runtime(|runtime| runtime.presentation_key(0x41, false));
            let embed_handled = with_runtime(|runtime| runtime.slide_embed_key(0x41, false));
            let dom_after = block_info("滚动与按键")
                .map(|(_, _, text)| text)
                .unwrap_or_default();
            let dom_tail: String = dom_after
                .chars()
                .rev()
                .take(20)
                .collect::<Vec<char>>()
                .into_iter()
                .rev()
                .collect();
            log(&format!(
                "key 'a': presentation_key={presentation_handled} embed_key={embed_handled} index {index_before}->{} dom_has_before={} dom_has_after={} dom_tail={:?}",
                with_runtime(|runtime| runtime.drive_slide_index()),
                dom_before.ends_with("尚未按键"),
                dom_after.ends_with("键: a"),
                dom_tail
            ));
            let scrolled = scroll_embed_to_bottom("滚动与按键");
            scroll_slide_to_marker_bottom("滚动与按键");
            log(&format!("scroll embed to bottom for visible #status: {scrolled}"));
            snapshot("15-present-key.png");

            after(300, || {
                // 翻页键先被 presentation_key 吃：不会到 embeds.
                let i0 = with_runtime(|runtime| runtime.drive_slide_index());
                let right = with_runtime(|runtime| runtime.presentation_key(0x27, false));
                let i1 = with_runtime(|runtime| runtime.drive_slide_index());
                with_runtime(|runtime| runtime.slide_goto(0));
                snapshot("15-slide2.png");
                let space = with_runtime(|runtime| runtime.presentation_key(0x20, false));
                let i2 = with_runtime(|runtime| runtime.drive_slide_index());
                with_runtime(|runtime| runtime.slide_goto(0));
                let page_down = with_runtime(|runtime| runtime.presentation_key(0x22, false));
                let i3 = with_runtime(|runtime| runtime.drive_slide_index());
                with_runtime(|runtime| runtime.slide_goto(0));
                log(&format!(
                    "nav keys: Right handled={right} {i0}->{i1}; Space handled={space} 0->{i2}; PageDown handled={page_down} 0->{i3}; back to 0"
                ));
                snapshot("15-back-to-0.png");
                log(&format!(
                    "after switching away and back: slide_docs still has embed state={} dom_tail={:?}",
                    block_info("滚动与按键").is_some(),
                    block_info("滚动与按键").map(|info| {
                        let text = info.2;
                        text.chars().rev().take(12).collect::<Vec<char>>().into_iter().rev().collect::<String>()
                    })
                ));
                after(200, finish);
            });
        });
    });
}

fn scenario_dialog() {
    after(500, || {
        let changed = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        log(&format!("set_lens Presentation changed={changed}"));
        snapshot("10-present-embed.png");
        log(&format!("before dialog doms={:?}", slide_dom_texts()));
        after(200, || {
            let Some(range) = source_action_for(None) else {
                finish();
                return;
            };
            after(700, move || {
                if let Some(handles) = crate::platform_macos::embed_editor::current_editor_handles() {
                    let text = handles.text_view.string().to_string();
                    log(&format!(
                        "dialog title={:?} informative={:?}",
                        handles.alert.messageText().to_string(),
                        handles.alert.informativeText().to_string()
                    ));
                    log(&format!(
                        "dialog text len={} starts={:?}",
                        text.len(),
                        &text[..text.len().min(70)]
                    ));
                    log(&format!(
                        "dialog text has fence line={} has doctype={} has 窗口和 ={}",
                        text.lines().any(|line| line.trim_start().starts_with("```")),
                        text.contains("<!doctype html>"),
                        text.contains("窗口和 ")
                    ));
                    capture_editor_window("20-dialog.png");
                    let next = text.replacen("窗口和 ", "窗口和= ", 1);
                    log(&format!("edit changed={}", next != text));
                    handles.text_view.setString(&NSString::from_str(&next));
                    handles.text_view.didChangeText();
                    handles.text_view.setSelectedRange(NSRange::new(0, 0));
                    after(200, move || click_dialog_button(true));
                } else {
                    log("dialog handles missing at 20-dialog");
                }
            });
            let saved = crate::platform_macos::embed_editor::open_embed_source_dialog(true, range);
            log(&format!("open_embed_source_dialog saved={saved}"));
            after(200, || {
                snapshot("21-after-save.png");
                log(&format!("after save doms={:?}", slide_dom_texts()));
                log(&format!(
                    "memory source has 窗口和= {}",
                    with_runtime(|runtime| runtime
                        .drive_document()
                        .is_some_and(|doc| doc.source.contains("窗口和= ")))
                ));
                log(&format!("after save sha={}", sha256(&current_path())));
                if let Some((x, y)) = element_center("step") {
                    pointer_click(x, y);
                    snapshot("21-after-save-step.png");
                    log(&format!(
                        "after save + step doms={:?}",
                        slide_dom_texts()
                    ));
                } else {
                    log("step element missing after save");
                }
                after(300, finish);
            });
        });
    });
}

fn scenario_reopen() {
    after(500, || {
        let changed = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        log(&format!("set_lens Presentation changed={changed}"));
        snapshot("21-reopen.png");
        log(&format!("reopened doms={:?}", slide_dom_texts()));
        log(&format!("reopened sha={}", sha256(&current_path())));
        after(300, finish);
    });
}

fn scenario_cancel() {
    after(500, || {
        let changed = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        log(&format!("set_lens Presentation changed={changed}"));
        snapshot("22-cancel-before.png");
        let path = current_path();
        let sha_before = sha256(&path);
        after(200, move || {
            let Some(range) = source_action_for(None) else {
                finish();
                return;
            };
            after(700, move || {
                if let Some(handles) = crate::platform_macos::embed_editor::current_editor_handles() {
                    let text = handles.text_view.string().to_string();
                    handles
                        .text_view
                        .setString(&NSString::from_str(&format!("{text}\n<!-- cancel test -->")));
                    log("edited the dialog text before cancel");
                    after(200, move || click_dialog_button(false));
                } else {
                    log("dialog handles missing at cancel");
                }
            });
            let saved = crate::platform_macos::embed_editor::open_embed_source_dialog(true, range);
            log(&format!("open_embed_source_dialog saved={saved} (expect false)"));
            after(200, move || {
                let sha_after = sha256(&current_path());
                log(&format!(
                    "cancel: sha_before={sha_before} sha_after={sha_after} same={}",
                    sha_before == sha_after
                ));
                snapshot("22-cancel-after.png");
                after(200, finish);
            });
        });
    });
}

fn scenario_empty() {
    after(500, || {
        let changed = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        log(&format!("set_lens Presentation changed={changed}"));
        snapshot("23-empty-before.png");
        let path = current_path();
        let sha_before = sha256(&path);
        after(200, move || {
            let Some(range) = source_action_for(None) else {
                finish();
                return;
            };
            after(700, move || {
                if let Some(handles) = crate::platform_macos::embed_editor::current_editor_handles() {
                    handles.text_view.setString(&NSString::from_str("   \n"));
                    handles.text_view.didChangeText();
                    log("set dialog text to '   \\n' (empty after trim)");
                    after(200, move || click_dialog_button(true));
                    after(900, move || {
                        // 保存被拒后：同一个对话框带着 empty_error 再出现，编辑文本还在。
                        if let Some(handles) =
                            crate::platform_macos::embed_editor::current_editor_handles()
                        {
                            let (title, info) = dialog_info();
                            let text = handles.text_view.string().to_string();
                            log(&format!(
                                "empty retry dialog title={title:?} informative={info:?} text={text:?}"
                            ));
                            log(&format!(
                                "contains empty_error={}",
                                info.contains(&mochi_i18n::text("app.document_embeds.empty_error"))
                            ));
                            capture_editor_window("23-empty.png");
                            after(200, move || click_dialog_button(false));
                        } else {
                            log("empty retry dialog not found");
                        }
                    });
                } else {
                    log("dialog handles missing at empty");
                }
            });
            let saved = crate::platform_macos::embed_editor::open_embed_source_dialog(true, range);
            log(&format!("open_embed_source_dialog saved={saved} (expect false)"));
            after(200, move || {
                let sha_after = sha256(&current_path());
                log(&format!(
                    "empty-save: sha_before={sha_before} sha_after={sha_after} same={}",
                    sha_before == sha_after
                ));
                snapshot("23-empty-after.png");
                after(200, finish);
            });
        });
    });
}

fn scenario_conflict() {
    after(500, || {
        let changed = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        log(&format!("set_lens Presentation changed={changed}"));
        let path = current_path();
        let sha_before = sha256(&path);
        after(200, move || {
            let Some(range) = source_action_for(None) else {
                finish();
                return;
            };
            let path_for_dialog = path.clone();
            after(700, move || {
                if let Some(handles) = crate::platform_macos::embed_editor::current_editor_handles() {
                    // 模拟 shell 外部改盘：在对话框开着的时候追加一行。
                    let path = path_for_dialog.clone();
                    let mut disk = std::fs::read_to_string(&path).expect("read conflict file");
                    disk.push_str("\n\n外部改动 24\n");
                    std::fs::write(&path, &disk).expect("external conflict write");
                    let sha_external = sha256(&path);
                    log(&format!(
                        "external disk change: sha {sha_before} -> {sha_external}"
                    ));
                    let text = handles.text_view.string().to_string();
                    handles
                        .text_view
                        .setString(&NSString::from_str(&text.replacen("窗口和 ", "窗口和= ", 1)));
                    log("edited dialog text, then save (must conflict)");
                    after(200, move || click_dialog_button(true));
                    after(900, move || {
                        if let Some(_handles) =
                            crate::platform_macos::embed_editor::current_editor_handles()
                        {
                            let (title, info) = dialog_info();
                            log(&format!(
                                "conflict dialog title={title:?} informative={info:?}"
                            ));
                            log(&format!(
                                "conflict message shown={}",
                                info.contains("文档已变化")
                            ));
                            capture_editor_window("24-conflict.png");
                            after(200, move || click_dialog_button(false));
                        } else {
                            log("conflict dialog not found");
                        }
                    });
                } else {
                    log("dialog handles missing at conflict");
                }
            });
            let saved = crate::platform_macos::embed_editor::open_embed_source_dialog(true, range);
            log(&format!("open_embed_source_dialog saved={saved} (expect false)"));
            let path_after = path.clone();
            after(200, move || {
                let path = path_after.clone();
                let disk_now = std::fs::read_to_string(&path).unwrap_or_default();
                log(&format!(
                    "after conflict: disk sha={} equal_external={} disk_has_external={} memory_has_external={}",
                    sha256(&path),
                    disk_now.trim_end().ends_with("外部改动 24"),
                    disk_now.contains("外部改动 24"),
                    with_runtime(|runtime| runtime
                        .drive_document()
                        .is_some_and(|doc| doc.source.contains("外部改动 24")))
                ));
                // 写完之后重新打开（读盘）→ 第二次保存仍然正常。
                after(100, move || {
                    with_runtime(|runtime| runtime.open_path(&path));
                    let _ = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
                    snapshot("24-conflict-reopened.png");
                    log(&format!("reloaded from disk doms={:?}", slide_dom_texts()));
                    after(200, move || {
                        let Some(range) = source_action_for(None) else {
                            finish();
                            return;
                        };
                        after(700, move || {
                            if let Some(handles) =
                                crate::platform_macos::embed_editor::current_editor_handles()
                            {
                                let text = handles.text_view.string().to_string();
                                handles.text_view.setString(&NSString::from_str(
                                    &text.replacen("窗口和 ", "窗口和= ", 1),
                                ));
                                log("second save after reload: edited");
                                after(200, move || click_dialog_button(true));
                            }
                        });
                        let saved = crate::platform_macos::embed_editor::open_embed_source_dialog(
                            true, range,
                        );
                        log(&format!("second save after reload saved={saved} (expect true)"));
                        after(200, move || {
                            snapshot("24-conflict-resaved.png");
                            log(&format!(
                                "after second save doms={:?} disk_has_equals={}",
                                slide_dom_texts(),
                                std::fs::read_to_string(&path)
                                    .unwrap_or_default()
                                    .contains("窗口和= ")
                            ));
                            after(200, finish);
                        });
                    });
                });
            });
        });
    });
}

#[allow(deprecated)]
fn scenario_textedit() {
    after(500, || {
        let changed = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        log(&format!("set_lens Presentation changed={changed}"));
        let path = current_path();
        let sha_before = sha256(&path);
        after(200, move || {
            let Some(range) = source_action_for(None) else {
                finish();
                return;
            };
            after(700, move || {
                let Some(handles) = crate::platform_macos::embed_editor::current_editor_handles()
                else {
                    log("dialog handles missing at textedit");
                    return;
                };
                let view = &handles.text_view;
                let initial = view.string().to_string();
                log(&format!(
                    "text view: editable={} rich_text={} allows_undo={} multiline_initial={}",
                    view.isEditable(),
                    view.isRichText(),
                    view.allowsUndo(),
                    initial.contains('\n')
                ));

                // 1) 多行输入：在末尾插入带换行的新内容。
                let len = initial.encode_utf16().count();
                view.setSelectedRange(NSRange::new(len, 0));
                let addition = NSString::from_str("\n<!-- second line -->\n");
                unsafe { view.insertText(any_ref(&*addition)) };
                let after_insert = view.string().to_string();
                log(&format!(
                    "multiline insert: len {}->{} has_new_line_comment={}",
                    initial.len(),
                    after_insert.len(),
                    after_insert.contains("<!-- second line -->")
                ));

                // 2) ⌘A 选区替换（selectAll + insertText 覆盖选区）。
                unsafe { view.selectAll(None) };
                let all = view.selectedRange();
                log(&format!(
                    "selectAll: selected length={} equals_text_len={}",
                    all.length,
                    all.length == after_insert.encode_utf16().count()
                ));
                let replacement = NSString::from_str("<!doctype html><p>⌘A replace</p>");
                unsafe { view.insertText(any_ref(&*replacement)) };
                let after_replace = view.string().to_string();
                log(&format!(
                    "select-all replace: {}",
                    after_replace == "<!doctype html><p>⌘A replace</p>"
                ));

                // 3) ⌘C / ⌘V：复制全部 → 移到末尾粘贴 → 文本翻倍。
                unsafe { view.selectAll(None) };
                unsafe { view.copy(None) };
                view.setSelectedRange(NSRange::new(after_replace.encode_utf16().count(), 0));
                unsafe { view.paste(None) };
                let after_paste = view.string().to_string();
                log(&format!(
                    "copy/paste: {} -> {} doubled={}",
                    after_replace.len(),
                    after_paste.len(),
                    after_paste == format!("{after_replace}{after_replace}")
                ));

                // 4) ⌘Z undo：撤销粘贴。
                let undone = match view.undoManager() {
                    Some(manager) => {
                        manager.undo();
                        let after_undo = view.string().to_string();
                        log(&format!(
                            "undo: after len {} -> {} undo_changed={} back_to_earlier_state={}",
                            after_paste.len(),
                            after_undo.len(),
                            after_undo != after_paste,
                            after_undo == initial || after_undo == after_insert || after_undo == after_replace
                        ));
                        true
                    }
                    None => {
                        log("undo: no undoManager");
                        false
                    }
                };
                let _ = undone;
                capture_editor_window("25-textedit.png");
                after(300, move || click_dialog_button(false));
            });
            let saved = crate::platform_macos::embed_editor::open_embed_source_dialog(true, range);
            log(&format!("open_embed_source_dialog saved={saved} (expect false)"));
            after(200, move || {
                let sha_after = sha256(&current_path());
                log(&format!(
                    "textedit cancel: sha_before={sha_before} sha_after={sha_after} same={}",
                    sha_before == sha_after
                ));
                after(200, finish);
            });
        });
    });
}


fn scenario_manuscript() {
    after(500, || {
        snapshot("92-manuscript.png");
        log(&format!("manuscript doms={:?}", manuscript_dom_texts()));
        after(300, || {
            let Some((x, y)) = element_center_manuscript("step") else {
                log("manuscript step element missing");
                finish();
                return;
            };
            pointer_click(x, y);
            snapshot("92-manuscript-step.png");
            log(&format!(
                "manuscript after step doms={:?}",
                manuscript_dom_texts()
            ));
            after(300, || {
                let Some(card) = manuscript_card() else {
                    log("manuscript card missing");
                    finish();
                    return;
                };
                let (x, y) = center(source_button(card));
                match with_runtime(|runtime| runtime.document_pointer_down(x, y)) {
                    PointerResult::Source(range) => {
                        log(&format!(
                            "manuscript source click at ({x:.1},{y:.1}) -> Source({}..{})",
                            range.start, range.end
                        ));
                        after(700, move || {
                            if let Some(handles) =
                                crate::platform_macos::embed_editor::current_editor_handles()
                            {
                                let text = handles.text_view.string().to_string();
                                log(&format!(
                                    "manuscript dialog text has docType={} has fence={}",
                                    text.contains("<!doctype html>"),
                                    text.lines().any(|line| line.trim_start().starts_with("```"))
                                ));
                                capture_editor_window("92-manuscript-dialog.png");
                                after(200, move || click_dialog_button(false));
                            } else {
                                log("manuscript dialog handles missing");
                            }
                        });
                        let saved = crate::platform_macos::embed_editor::open_embed_source_dialog(
                            false, range,
                        );
                        log(&format!("manuscript source dialog saved={saved} (expect false)"));
                        after(200, finish);
                    }
                    other => {
                        log("manuscript source click did not produce Source");
                        let _ = other;
                        finish();
                    }
                }
            });
        });
    });
}

fn scenario_lenses() {
    after(500, || {
        let mut ok = true;
        for (lens, name) in [
            (DocLens::MindMap, "93-mindmap.png"),
            (DocLens::Presentation, "93-presentation.png"),
            (DocLens::Manuscript, "93-manuscript.png"),
        ] {
            let changed = with_runtime(|runtime| runtime.set_lens(lens));
            ok &= snapshot(name);
            log(&format!("lens {} changed={changed} snapshot_ok={ok}", lens.label()));
        }
        // 再走一遍，确认反复切换不崩。
        for lens in [DocLens::Presentation, DocLens::MindMap, DocLens::Manuscript] {
            let changed = with_runtime(|runtime| runtime.set_lens(lens));
            log(&format!("second pass {} changed={changed}", lens.label()));
        }
        log(&format!("lenses sweep ok={ok}"));
        after(200, finish);
    });
}


fn scenario_crlf() {
    after(500, || {
        let changed = with_runtime(|runtime| runtime.set_lens(DocLens::Presentation));
        log(&format!("set_lens Presentation changed={changed}"));
        snapshot("26-crlf-before.png");
        log(&format!("crlf initial doms={:?}", slide_dom_texts()));
        after(200, || {
            let Some(range) = source_action_for(None) else {
                finish();
                return;
            };
            after(700, move || {
                if let Some(handles) = crate::platform_macos::embed_editor::current_editor_handles() {
                    let text = handles.text_view.string().to_string();
                    log(&format!(
                        "crlf dialog text has LF newlines={} has CR={}",
                        text.contains('\n'),
                        text.contains('\r')
                    ));
                    handles
                        .text_view
                        .setString(&NSString::from_str(&text.replacen("窗口和 ", "窗口和= ", 1)));
                    after(200, move || click_dialog_button(true));
                }
            });
            let saved = crate::platform_macos::embed_editor::open_embed_source_dialog(true, range);
            log(&format!("crlf save saved={saved}"));
            after(200, move || {
                let path = current_path();
                let bytes = std::fs::read(&path).unwrap_or_default();
                let lf = bytes.iter().filter(|byte| **byte == b'\n').count();
                let crlf = bytes
                    .windows(2)
                    .filter(|pair| pair == b"\r\n")
                    .count();
                log(&format!(
                    "after crlf save: lf={lf} crlf={crlf} all_newlines_crlf={} has_equals={}",
                    lf == crlf,
                    String::from_utf8_lossy(&bytes).contains("窗口和= ")
                ));
                snapshot("26-crlf-after.png");
                log(&format!("crlf after doms={:?}", slide_dom_texts()));
                after(200, finish);
            });
        });
    });
}

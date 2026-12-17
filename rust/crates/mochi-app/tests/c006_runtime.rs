//! C-006 Runtime 级测试：真走 `Runtime` 的演示帧、点击路由、滚轮 / 键盘优先级、计时器 tick。
//! 不依赖窗口 / AppKit 事件（不需要主线程），构建 `Runtime` 后直接调它的公开方法。
//! 已有的 `c006_embed_editor.rs` 覆盖纯函数（extract/rewrap/定位/命中几何）；这里补的是
//! 这些函数被 `Runtime` 串起来之后的实际路径。

#![cfg(target_os = "macos")]

use std::time::Duration;

use mochi_app::platform_macos::state::{Document, EmbedAction, Session};
use mochi_app::platform_macos::{PointerResult, Runtime};
use mochi_app::ui::doc_lens::DocLens;
use mochi_app::ui::document::{self, Block, Decoration};
use mochi_app::ui::editor_preferences;
use mochi_app::ui::interactive::{Control, Hit};
use mochi_app::ui::layout::Rect;

const FIXTURE: &str = include_str!("fixtures/document-html.mc");


trait RuntimeRef {
    fn runtime_ref(&self) -> &Runtime;
}
impl RuntimeRef for Runtime {
    fn runtime_ref(&self) -> &Runtime {
        self
    }
}
impl<T: RuntimeRef + ?Sized> RuntimeRef for &T {
    fn runtime_ref(&self) -> &Runtime {
        (**self).runtime_ref()
    }
}
impl<T: RuntimeRef + ?Sized> RuntimeRef for &mut T {
    fn runtime_ref(&self) -> &Runtime {
        (**self).runtime_ref()
    }
}

fn tab<R: RuntimeRef + ?Sized>(runtime: &R) -> &mochi_app::platform_macos::tabs::TabState {
    runtime.runtime_ref().active_tab().expect("active tab")
}

fn runtime_with(source: &str, name: &str) -> (Runtime, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, source).unwrap();
    let mut runtime = Runtime::new(Session::new().unwrap());
    assert!(runtime.open_path(&path), "open_path failed for {name}");
    (runtime, dir)
}

fn presentation_runtime(source: &str, name: &str) -> (Runtime, tempfile::TempDir) {
    let (mut runtime, dir) = runtime_with(source, name);
    assert!(runtime.set_lens(DocLens::Presentation));
    assert!(
        runtime.ensure_frame(960.0, 700.0, 1.0),
        "presentation frame should render"
    );
    (runtime, dir)
}

fn center(rect: Rect) -> (f32, f32) {
    ((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5)
}

/// The card rect `Document::paint_embeds` computes for the slide's first / marked block.
fn interactive_card(runtime: &Runtime, index: usize, marker: Option<&str>) -> Rect {
    let doc = tab(&runtime).slide_docs.get(&index).expect("slide document");
    let area = runtime.presentation_content_rect();
    let line = doc
        .layout
        .lines
        .iter()
        .find(|line| {
            line.decoration == Decoration::Interactive
                && match (
                    marker,
                    doc.parsed.blocks.get(line.block).map(|block| &block.block),
                ) {
                    (Some(marker), Some(Block::Interactive(html))) => html.contains(marker),
                    (None, _) => true,
                    _ => false,
                }
        })
        .expect("interactive line");
    let padding_left = editor_preferences::current().padding_left;
    Rect::from_size(
        area.left + padding_left + line.x,
        area.top + line.y - tab(&runtime).slide_scroll,
        (document::content_width(area) - line.x * 2.0).max(40.0),
        line.height,
    )
}

/// Windows `view/document_embeds.rs` 的同款几何（与 `state.rs` 的私有 helper 对齐）。
fn header_buttons(card: Rect) -> (Rect, Rect) {
    let width = ((card.width() - 12.0) * 0.5).clamp(1.0, 66.0);
    let select = Rect::new(
        card.right - 4.0 - width,
        card.top + 4.0,
        card.right - 4.0,
        card.top + 32.0,
    );
    let source = Rect::new(
        select.left - 4.0 - select.width(),
        select.top,
        select.left - 4.0,
        select.bottom,
    );
    (source, select)
}

fn element_center(doc: &Document, id: &str) -> Option<(f32, f32)> {
    for spec in doc.embed_specs.iter().flatten() {
        if let Some(state) = doc.embeds.get(&spec.key) {
            if let Some(elem) = state.element_by_id(id) {
                if let Some(area) = state.last_area() {
                    let (entries, _, _) = state.layout_entries(area);
                    for (rect, hit) in entries {
                        if hit == Hit::Element(elem, Control::Button) {
                            return Some(center(rect));
                        }
                    }
                }
            }
        }
    }
    None
}

fn dom_text(doc: &Document) -> String {
    let mut text = String::new();
    for spec in doc.embed_specs.iter().flatten() {
        if let Some(state) = doc.embeds.get(&spec.key) {
            text.push_str(&state.dom().text_content());
        }
    }
    text
}

fn dom_text_at(runtime: &Runtime, index: usize) -> String {
    dom_text(tab(&runtime).slide_docs.get(&index).expect("slide document"))
}

#[test]
fn presentation_frame_activates_the_current_slide_embed() {
    let (runtime, _dir) = presentation_runtime(FIXTURE, "document-html.mc");
    assert_eq!(tab(&runtime).slides.len(), 1);
    let doc = tab(&runtime).slide_docs.get(&0).expect("slide document");
    assert_eq!(doc.embeds.len(), 1, "the visible embed must auto-activate");
    let text = dom_text(doc);
    assert!(text.contains("窗口和 2"), "initial DOM: {text}");
}

#[test]
fn presentation_pointer_routes_header_buttons_and_the_embed_step_button() {
    let (mut runtime, _dir) = presentation_runtime(FIXTURE, "document-html.mc");
    let card = interactive_card(&runtime, 0, None);
    let (source, select) = header_buttons(card);

    let block_range = {
        let doc = tab(&runtime).slide_docs.get(&0).unwrap();
        let block = doc
            .parsed
            .blocks
            .iter()
            .find(|block| matches!(block.block, Block::Interactive(_)))
            .expect("interactive block");
        block.start..block.end
    };

    // 「源码」→ Source(range)，范围属于当前 slide 的 Document.source。
    let (x, y) = center(source);
    match runtime.document_pointer_down(x, y) {
        PointerResult::Source(range) => assert_eq!(range, block_range),
        _ => panic!("source button did not return PointerResult::Source"),
    }

    // 「选中」在 deck 里只消费：不切页、不滚、不改全文。
    let (x, y) = center(select);
    assert!(matches!(
        runtime.document_pointer_down(x, y),
        PointerResult::Consumed
    ));
    assert_eq!(tab(&runtime).slide_index, 0);
    assert_eq!(tab(&runtime).slide_scroll, 0.0);
    assert_eq!(tab(&runtime).document.source, FIXTURE);

    // 互动块 body 里的按钮：document_pointer_down/release 真能改 DOM。
    let (x, y) = element_center(tab(&runtime).slide_docs.get(&0).unwrap(), "step")
        .expect("step button center");
    assert!(matches!(
        runtime.document_pointer_down(x, y),
        PointerResult::Consumed
    ));
    let _ = runtime.document_pointer_release(x, y);
    let text = dom_text_at(&runtime, 0);
    assert!(text.contains("窗口和 3"), "DOM after clicking step: {text}");
}

#[test]
fn presentation_scroll_shifts_embed_hit_testing_with_the_slide() {
    let mut long = String::from(FIXTURE);
    long.push_str(&"\n\n填充文字。\n".repeat(60));
    let (mut runtime, _dir) = presentation_runtime(&long, "long.mc");

    let top_card = interactive_card(&runtime, 0, None);
    let (x, y) = center(header_buttons(top_card).0);

    // 设定一个合法的 slide_scroll：帧会把它保留（文档够长）。
    runtime.active_tab_mut().unwrap().slide_scroll = 72.0;
    runtime.dirty = true;
    assert!(runtime.ensure_frame(960.0, 700.0, 1.0));
    assert_eq!(tab(&runtime).slide_scroll, 72.0);
    assert!(matches!(
        runtime.embed_action_at(x, y - 72.0),
        Some(EmbedAction::Source(_))
    ));
    assert!(matches!(
        runtime.document_pointer_down(x, y - 72.0),
        PointerResult::Source(_)
    ));
    // 旧坐标（没减 scroll）不再命中同一按钮。
    assert!(!matches!(
        runtime.embed_action_at(x, y),
        Some(EmbedAction::Source(_))
    ));
}

fn key_and_scroll_html() -> String {
    let mut html = String::from(
        "<!doctype html>\n<html><head><meta name=\"mochi-interactive\" content=\"height=240\"></head><body>\n\
         <p id=\"status\">尚未按键</p>\n",
    );
    for index in 0..30 {
        html.push_str(&format!(
            "<p>第 {index} 段：滚轮测试的填充文字。滚轮应该先滚这个互动块，不翻页。</p>\n"
        ));
    }
    html.push_str(
        "<script>\n\
         document.addEventListener('keydown', function (event) {\n\
           document.getElementById('status').textContent = '键: ' + event.key;\n\
         });\n\
         </script>\n</body></html>",
    );
    html
}

fn key_and_scroll_deck() -> String {
    let filler = "填充文字。\n\n".repeat(60);
    format!(
        "## 01\n\n```mochi-interactive\n{}\n```\n\n{filler}\n## 02\n\n普通文字\n",
        key_and_scroll_html()
    )
}

fn keyed_embed(runtime: &Runtime) -> mochi_app::ui::ai_embeds::Key {
    tab(&runtime).slide_docs
        .get(&0)
        .unwrap()
        .embed_specs
        .iter()
        .flatten()
        .next()
        .expect("embed spec")
        .key
        .clone()
}

#[test]
fn presentation_wheel_prefers_the_embed_before_paging() {
    let source = key_and_scroll_deck();
    let (mut runtime, _dir) = presentation_runtime(&source, "deck.mc");
    assert_eq!(tab(&runtime).slides.len(), 2);
    assert_eq!(tab(&runtime).slide_index, 0);

    let key = keyed_embed(&runtime);
    let card = interactive_card(&runtime, 0, Some("status"));
    let (x, y) = center(card);
    let before = tab(&runtime).slide_docs
        .get(&0)
        .unwrap()
        .embeds
        .get(&key)
        .unwrap()
        .scroll_offset();
    assert_eq!(before, 0.0);
    assert!(
        tab(&runtime).slide_docs.get(&0).unwrap().embeds.get(&key).unwrap().scrollable(),
        "the key fixture must be tall enough to scroll inside its 240pt frame"
    );

    assert!(runtime.slide_wheel(x, y, -1.0));
    let after = tab(&runtime).slide_docs
        .get(&0)
        .unwrap()
        .embeds
        .get(&key)
        .unwrap()
        .scroll_offset();
    assert!(after > before, "embed scroll offset {before} -> {after}");
    assert_eq!(tab(&runtime).slide_index, 0, "the embed consumed the wheel; no flip");
    assert_eq!(tab(&runtime).slide_scroll, 0.0);

    // 块没吃（舞台角落）→ 轮到 presentation_scroll。
    let area = runtime.presentation_content_rect();
    assert!(!runtime.slide_wheel(area.left + 2.0, area.top + 2.0, 1.0));
    let before_scroll = tab(&runtime).slide_scroll;
    assert!(runtime.presentation_scroll(72.0));
    assert!(tab(&runtime).slide_scroll > before_scroll);
}

#[test]
fn presentation_key_wins_arrows_and_lets_non_paging_keys_reach_the_embed() {
    let source = key_and_scroll_deck();
    let (mut runtime, _dir) = presentation_runtime(&source, "deck.mc");
    assert_eq!(tab(&runtime).slides.len(), 2);

    // 翻页键由 presentation_key 先吃（VK_RIGHT=0x27 / VK_LEFT=0x25）。
    assert!(runtime.presentation_key(0x27, false));
    assert_eq!(tab(&runtime).slide_index, 1);
    assert!(runtime.presentation_key(0x25, false));
    assert_eq!(tab(&runtime).slide_index, 0);

    // 焦点先给互动块（点 body）。
    let card = interactive_card(&runtime, 0, Some("status"));
    let (x, y) = center(card);
    assert!(matches!(
        runtime.document_pointer_down(x, y),
        PointerResult::Consumed
    ));
    let _ = runtime.document_pointer_release(x, y);

    // 'a' 不吃 → 落到 slide 的 embeds.key_down → DOM 改字。
    assert!(!runtime.presentation_key(0x41, false));
    assert!(runtime.slide_embed_key(0x41, false));
    let text = dom_text_at(&runtime, 0);
    assert!(text.contains("键: a") || text.contains("键: A"), "DOM: {text}");
}

fn timer_html(message: &str) -> String {
    format!(
        "<!doctype html>\n<html><head><meta name=\"mochi-interactive\" content=\"height=120\"></head><body>\n\
         <p id=\"msg\">初始文字</p>\n\
         <script>setTimeout(function(){{document.getElementById('msg').textContent='{message}';}}, 200);</script>\n\
         </body></html>"
    )
}

fn timer_deck() -> String {
    format!(
        "## 01\n\n```mochi-interactive\n{}\n```\n\n## 02\n\n```mochi-interactive\n{}\n```\n",
        timer_html("一秒后变了"),
        timer_html("第二页变了")
    )
}

#[test]
fn display_link_tick_only_advances_the_current_slide_and_marks_dirty() {
    let source = timer_deck();
    let (mut runtime, _dir) = presentation_runtime(&source, "tick.mc");
    assert_eq!(tab(&runtime).slides.len(), 2);
    assert!(dom_text_at(&runtime, 0).contains("初始文字"));
    assert!(!tab(&runtime).slide_docs.contains_key(&1));

    assert!(runtime.slide_step(1));
    runtime.dirty = true;
    assert!(runtime.ensure_frame(960.0, 700.0, 1.0));
    assert!(tab(&runtime).slide_docs.contains_key(&1));
    assert!(dom_text_at(&runtime, 1).contains("初始文字"));

    std::thread::sleep(Duration::from_millis(500));
    assert!(runtime.tick_embeds(), "the due timer on the current slide ticks");
    assert!(runtime.dirty);
    assert!(dom_text_at(&runtime, 1).contains("第二页变了"));
    assert!(
        dom_text_at(&runtime, 0).contains("初始文字"),
        "the other slide's pool must not be ticked while it is not current"
    );

    assert!(runtime.slide_goto(0));
    runtime.dirty = true;
    assert!(runtime.ensure_frame(960.0, 700.0, 1.0));
    assert!(runtime.tick_embeds());
    assert!(dom_text_at(&runtime, 0).contains("一秒后变了"));
}

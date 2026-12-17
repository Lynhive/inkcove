//! C-009 #37：演示三项、导图视角、独立互动页查找的 Runtime 级回归。
#![cfg(target_os = "macos")]

use std::sync::Mutex;

use mochi_app::platform_macos::state::Session;
use mochi_app::platform_macos::Runtime;
use mochi_app::ui::doc_lens::{DocLens, PresentationTheme};
use mochi_app::ui::mindmap_view::Hit;

static SERIAL: Mutex<()> = Mutex::new(());

fn runtime_with(source: &str, name: &str) -> (Runtime, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, source).unwrap();
    let mut runtime = Runtime::new(Session::new().unwrap());
    assert!(runtime.open_path(&path), "open_path failed for {name}");
    (runtime, dir)
}

const DECK: &str = "# 聚光灯测试\n\n```rust\nlet a = 1;\nlet b = 2;\nlet c = 3;\nlet d = 4;\n```\n";

fn presentation_runtime() -> (Runtime, tempfile::TempDir) {
    let (mut rt, dir) = runtime_with(DECK, "deck.mc");
    assert!(rt.set_lens(DocLens::Presentation));
    assert!(rt.ensure_frame(960.0, 700.0, 1.0));
    (rt, dir)
}

#[test]
fn deck_spotlight_laser_and_theme_toggle_through_keys() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, _dir) = presentation_runtime();
    let base_dark = rt.dark;
    let theme0 = rt.active_tab().unwrap().presentation_theme;

    // G/S: on; arrows move among code lines; off clears the target.
    assert!(rt.presentation_key(0x47, false));
    assert!(rt.active_tab().unwrap().spotlight_enabled);
    assert!(rt.presentation_key(0x28, false), "down picks a code-line target");
    let first = rt.active_tab().unwrap().spotlight_target.expect("target");
    assert!(rt.presentation_key(0x28, false));
    let second = rt.active_tab().unwrap().spotlight_target.expect("target");
    assert_ne!(first, second, "down moves to another code line");
    assert!(rt.presentation_key(0x53, false));
    assert!(!rt.active_tab().unwrap().spotlight_enabled);
    assert!(rt.active_tab().unwrap().spotlight_target.is_none());

    // L: on with a trail point in stage; off clears it.
    assert!(rt.presentation_key(0x4C, false));
    assert!(rt.active_tab().unwrap().laser_enabled);
    let content = rt.presentation_content_rect();
    let (x, y) = (
        (content.left + content.right) * 0.5,
        (content.top + content.bottom) * 0.5,
    );
    rt.pointer_moved(x, y);
    assert!(!rt.active_tab().unwrap().laser_trail.is_empty());
    assert!(rt.presentation_key(0x4C, false));
    assert!(rt.active_tab().unwrap().laser_trail.is_empty());

    // T: presentation theme changes, the global app theme does not.
    assert_eq!(theme0, PresentationTheme::Auto);
    assert!(rt.presentation_key(0x54, false));
    assert_eq!(rt.active_tab().unwrap().presentation_theme, PresentationTheme::Inkstone);
    assert_eq!(rt.dark, base_dark);
    assert!(rt.presentation_key(0x54, false));
    assert_eq!(rt.active_tab().unwrap().presentation_theme, PresentationTheme::XuanPaper);
    assert_eq!(rt.dark, base_dark);
}

#[test]
fn mindmap_zoom_buttons_shortcuts_and_drag_pan_do_not_edit_document() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let source = "# 根\n\n## 子节点甲\n\n## 子节点乙\n\n正文一段。\n";
    let (mut rt, _dir) = runtime_with(source, "map.mc");
    assert!(rt.set_lens(DocLens::MindMap));
    assert!(rt.ensure_frame(960.0, 700.0, 1.0));
    let (width, height) = (960.0, 700.0);
    let editor = rt.editor_area(width, height);
    {
        let state = rt.tabs[0].mindmap.as_mut().unwrap();
        state.needs_initial_fit = false;
        state.view.zoom = 1.0;
        state.view.x = 0.0;
        state.view.y = 0.0;
    }
    let before_text = rt.tabs[0].buffer.text().to_owned();
    assert!(!rt.tabs[0].buffer.dirty());

    // ⌘+ / ⌘− / ⌘0.
    assert!(rt.mindmap_shortcut(0xBB, false));
    assert!(rt.tabs[0].mindmap.as_ref().unwrap().view.zoom > 1.0);
    assert!(rt.mindmap_shortcut(0x30, false));
    assert_eq!(rt.tabs[0].mindmap.as_ref().unwrap().view.zoom, 1.0);
    assert!(rt.mindmap_shortcut(0xBD, false));
    assert!(rt.tabs[0].mindmap.as_ref().unwrap().view.zoom < 1.0);
    assert!(rt.mindmap_shortcut(0x30, false));
    let (cx, cy) = ((editor.left + editor.right) * 0.5, (editor.top + editor.bottom) * 0.5);
    assert!(rt.mindmap_wheel(cx, cy, 1.0));
    assert!(rt.tabs[0].mindmap.as_ref().unwrap().view.zoom > 1.0);
    assert!(rt.mindmap_shortcut(0x30, false));

    // Visible ZoomIn toolbar hit is wired.
    let zoom_in = {
        let state = rt.tabs[0].mindmap.as_ref().unwrap();
        let layout = mochi_app::ui::mindmap_view::layout(state, editor);
        let mut found = None;
        let mut yy = editor.top + 2.0;
        while yy < editor.bottom && found.is_none() {
            let mut xx = editor.left + 2.0;
            while xx < editor.right {
                if layout.hit(xx, yy) == Some(Hit::ZoomIn) {
                    found = Some((xx, yy));
                    break;
                }
                xx += 12.0;
            }
            yy += 6.0;
        }
        found.expect("ZoomIn hit should be drawn in the editor toolbar")
    };
    rt.pointer_down(zoom_in.0, zoom_in.1);
    assert!(rt.tabs[0].mindmap.as_ref().unwrap().view.zoom > 1.0);
    assert!(rt.mindmap_shortcut(0x30, false));

    // Drag from a true Surface hit pans the viewport.
    let surface = {
        let state = rt.tabs[0].mindmap.as_ref().unwrap();
        let layout = mochi_app::ui::mindmap_view::layout(state, editor);
        let mut found = None;
        let mut yy = editor.bottom - 8.0;
        while yy > editor.top && found.is_none() {
            let mut xx = editor.left + 8.0;
            while xx < editor.right {
                if layout.hit(xx, yy) == Some(Hit::Surface) {
                    found = Some((xx, yy));
                    break;
                }
                xx += 20.0;
            }
            yy -= 20.0;
        }
        found.expect("a blank canvas point")
    };
    let before = rt.tabs[0].mindmap.as_ref().unwrap().view.x;
    rt.pointer_down(surface.0, surface.1);
    assert!(rt.tabs[0].mindmap.as_ref().unwrap().dragging.is_some());
    rt.pointer_drag(surface.0 + 48.0, surface.1 + 24.0);
    rt.pointer_up(surface.0 + 48.0, surface.1 + 24.0);
    let state = rt.tabs[0].mindmap.as_ref().unwrap();
    assert_ne!(state.view.x, before, "blank drag moved the viewport");
    assert!(state.dragging.is_none(), "drag state cleared on up");

    assert_eq!(rt.tabs[0].buffer.text(), before_text);
    assert!(!rt.tabs[0].buffer.dirty());
}

const PAGE: &str = r##"<!doctype html>
<html lang="zh"><head><meta name="mochi-interactive" content="height=360"><title>查找测试</title></head>
<body><h1>检索词 测试页</h1><p>第一段 检索词 出现一次。</p><p>第二段 检索词 又出现一次。</p>
<button id="step">下一步</button><script>let n=0;</script></body></html>"##;

#[test]
fn standalone_interactive_find_counts_matches_cycles_and_keeps_dom() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, _dir) = runtime_with(PAGE, "page.html");
    assert!(rt.interactive_page.is_some());
    assert!(rt.ensure_frame(960.0, 700.0, 1.0));
    let before = rt.interactive_page.as_ref().unwrap().dom().text_content();

    rt.show_find_here();
    assert!(rt.find_is_active(), "⌘F opens the standalone page find");
    assert_eq!(
        rt.interactive_find.query,
        "",
        "first find starts with an empty query (no manuscript text bleed)"
    );
    rt.interactive_find.query = "检索词".to_owned();
    rt.interactive_find.current = None;
    assert!(rt.ensure_frame(960.0, 700.0, 1.0));

    assert!(rt.find_next());
    assert_eq!(rt.interactive_find.current, Some(0));
    assert!(rt.find_next());
    assert_eq!(rt.interactive_find.current, Some(1));
    assert!(rt.find_next());
    assert_eq!(rt.interactive_find.current, Some(2));
    assert!(rt.find_next());
    assert_eq!(rt.interactive_find.current, Some(0), "wraps to first");
    assert!(rt.find_prev());
    assert_eq!(rt.interactive_find.current, Some(2), "wraps backwards");
    assert!(rt.ensure_frame(960.0, 700.0, 1.0), "highlight overlay paints");

    rt.interactive_find.query = "绝不存在的词".to_owned();
    rt.interactive_find.current = None;
    assert!(!rt.find_next());
    assert!(rt.interactive_find.current.is_none());
    assert!(rt.ensure_frame(960.0, 700.0, 1.0), "0-hit state paints");

    rt.find_state_mut().unwrap().clear();
    assert!(!rt.find_is_active());
    assert!(rt.ensure_frame(960.0, 700.0, 1.0));
    let after = rt.interactive_page.as_ref().unwrap().dom().text_content();
    assert_eq!(before, after, "find never mutates the interactive DOM");
}

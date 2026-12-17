//! C-007 #22 正文编辑自动化：状态机、DocPane 的 click / 键盘 / undo / redo / 每 tab 隔离。
#![cfg(target_os = "macos")]

use std::sync::Mutex;

use mochi_app::platform_macos::state::Session;
use mochi_app::platform_macos::tabs::MainView;
use mochi_app::platform_macos::Runtime;
use mochi_app::ui::doc_lens::DocLens;
use mochi_app::ui::editor::TextBuffer;
use mochi_app::ui::layout::Rect;
use mochi_app::view::vk::*;

static SERIAL: Mutex<()> = Mutex::new(());

fn runtime_with(files: &[(&str, &str)]) -> (Runtime, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    for (name, source) in files {
        let path = dir.path().join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, source).unwrap();
    }
    std::env::set_var("INKCOVE_MACOS_STATE", dir.path().join("state.json"));
    let runtime = Runtime::new(Session::new().unwrap());
    (runtime, dir)
}

fn open(runtime: &mut Runtime, dir: &std::path::Path, names: &[&str]) {
    runtime.open_workspace(dir);
    for name in names {
        assert!(runtime.open_path(&dir.join(name)), "open {name}");
    }
}

fn ensure(runtime: &mut Runtime) {
    runtime.dirty = true;
    assert!(runtime.ensure_frame(960.0, 700.0, 1.0), "frame should render");
}

#[test]
fn state_machine_welcome_home_editor_and_close_last_tab() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n\n正文 A\n"), ("b.md", "# B\n\n正文 B\n")]);
    assert_eq!(rt.main_view, MainView::Welcome, "fresh runtime starts at Welcome");
    rt.open_workspace(dir.path());
    assert_eq!(rt.main_view, MainView::Home, "workspace -> Home (no auto file)");
    assert!(rt.tabs.is_empty(), "open_workspace must not auto-open files[0]");
    open(&mut rt, dir.path(), &["a.md"]);
    assert_eq!(rt.main_view, MainView::Editor);
    assert_eq!(rt.tabs.len(), 1);
    rt.open_path(&dir.path().join("b.md"));
    assert_eq!(rt.tabs.len(), 2);
    assert_eq!(rt.active, Some(1));
    // 单路径锁：同一路径再开 → 切到旧 tab，不新增
    rt.open_path(&dir.path().join("a.md"));
    assert_eq!(rt.tabs.len(), 2);
    assert_eq!(rt.active, Some(0));
    // 关掉最后一个 tab → Home（工作区还在）
    assert!(rt.close_tab(1));
    assert_eq!(rt.tabs.len(), 1);
    assert_eq!(rt.main_view, MainView::Editor);
    assert!(rt.close_tab(0));
    assert!(rt.tabs.is_empty());
    assert_eq!(rt.main_view, MainView::Home);
    assert!(rt.workspace.is_some(), "workspace stays after closing all tabs");
}

#[test]
fn docpane_click_insert_delete_enter_undo_redo() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "alpha\n\nbeta\n")]);
    open(&mut rt, dir.path(), &["a.md"]);
    ensure(&mut rt);
    let area = rt.editor_area(960.0, 700.0);

    // click → 光标位置：用 caret_rect 得到 offset=2 的屏幕点，点它应把光标放回 2。
    {
        let tab = &mut rt.tabs[0];
        tab.buffer.set_cursor(2, false);
        tab.pane.ensure_buffer(area, Some(0), &tab.buffer, Some(2));
        let caret = tab.pane.caret_rect(area, &tab.buffer, tab.scroll).expect("caret for offset 2");
        let (x, y) = ((caret.left + caret.right) / 2.0, (caret.top + caret.bottom) / 2.0);
        tab.pane.click(area, &mut tab.buffer, tab.scroll, x, y, false);
        let clicked = tab.buffer.cursor();
        assert!(clicked == 2 || clicked == 1, "click near offset 2 -> cursor {clicked}");
        tab.buffer.set_cursor(0, false);
    }
    // insert / Enter / delete via DocPane::handle_key (same as view keyDown VK path)
    {
        let tab = &mut rt.tabs[0];
        tab.buffer.insert("X"); // Xalpha
        assert_eq!(tab.buffer.text(), "Xalpha\n\nbeta\n");
        ensure(&mut rt);
    }
    {
        let tab = &mut rt.tabs[0];
        tab.buffer.set_cursor(1, false);
        let outcome = tab.pane.handle_key(&mut tab.buffer, VK_RETURN, false, false);
        assert!(outcome.handled, "Enter handled");
        assert!(tab.buffer.text().starts_with("X\nalpha"), "Enter splits at cursor: {:?}", tab.buffer.text());
        ensure(&mut rt);
    }
    {
        let tab = &mut rt.tabs[0];
        let outcome = tab.pane.handle_key(&mut tab.buffer, VK_BACK, false, false);
        assert!(outcome.handled);
        assert!(tab.buffer.text().starts_with("Xalpha"), "Backspace merges paragraph again: {:?}", tab.buffer.text());
    }
    // undo / redo through TextBuffer
    {
        let tab = &mut rt.tabs[0];
        let before = tab.buffer.text().to_owned();
        assert!(tab.buffer.undo());
        assert_ne!(tab.buffer.text(), before);
        assert!(tab.buffer.redo());
        assert_eq!(tab.buffer.text(), before);
    }
}

#[test]
fn docpane_click_sets_cursor_on_second_line() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "line one\nline two\n")]);
    open(&mut rt, dir.path(), &["a.md"]);
    ensure(&mut rt);
    let area = rt.editor_area(960.0, 700.0);
    let tab = &mut rt.tabs[0];
    let offset = tab.buffer.text().find("two").unwrap() + 1;
    tab.buffer.set_cursor(offset, false);
    tab.pane.ensure_buffer(area, Some(0), &tab.buffer, Some(offset));
    let caret = tab.pane.caret_rect(area, &tab.buffer, tab.scroll).expect("caret");
    let (x, y) = ((caret.left + caret.right) / 2.0, (caret.top + caret.bottom) / 2.0);
    tab.buffer.set_cursor(0, false);
    tab.pane.click(area, &mut tab.buffer, tab.scroll, x, y, false);
    let cursor = tab.buffer.cursor();
    assert!(cursor >= 9, "click on second line moved cursor to {cursor}");
}

#[test]
fn tabs_keep_scroll_lens_and_text_isolated() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut long = String::from("# A\n\n");
    for index in 0..80 {
        long.push_str(&format!("第 {index} 段：这是一段用来撑出滚动空间的文字。\n\n"));
    }
    let (mut rt, dir) = runtime_with(&[("a.md", long.as_str()), ("b.md", "# B\n\n段落二\n")]);
    open(&mut rt, dir.path(), &["a.md"]);
    rt.open_path(&dir.path().join("b.md"));
    assert_eq!(rt.active, Some(1));
    // 在 tab 0 上编辑 + 设滚动 + 切 lens
    rt.switch_tab(0);
    ensure(&mut rt);
    let area = rt.editor_area(960.0, 700.0);
    let max = rt.tabs[0].pane.max_scroll(area);
    assert!(max > 10.0, "long file should be scrollable, max={max}");
    let scroll = (max * 0.5).min(120.0);
    rt.tabs[0].scroll = scroll;
    rt.tabs[0].buffer.insert("AAA");
    rt.set_lens(DocLens::MindMap);
    assert_eq!(rt.tabs[0].lens, DocLens::MindMap);
    // 切到 tab1：它的 lens / 文本 / scroll 各自独立
    rt.switch_tab(1);
    assert_eq!(rt.tabs[1].lens, DocLens::Manuscript);
    assert_eq!(rt.tabs[1].scroll, 0.0);
    assert!(!rt.tabs[1].buffer.text().contains("AAA"));
    rt.switch_tab(0);
    assert_eq!(rt.tabs[0].scroll, scroll, "scroll kept after switching back");
    assert_eq!(rt.tabs[0].lens, DocLens::MindMap);
    assert_eq!(rt.tabs[0].buffer.text(), format!("AAA{}", {
        let mut s = String::from("# A\n\n");
        for index in 0..80 {
            s.push_str(&format!("第 {index} 段：这是一段用来撑出滚动空间的文字。\n\n"));
        }
        s
    }), "edit applies only to tab 0");
}

#[test]
fn ime_composition_commit_and_cancel_on_textbuffer() {
    let mut buffer = TextBuffer::new("hello world");
    buffer.set_cursor(5, false);
    buffer.set_composition("zhongwen", 0);
    assert!(buffer.composition().is_some());
    let (display, range) = buffer.display_text();
    assert!(display.contains("zhongwen"), "display shows marked text");
    assert!(range.is_some());
    buffer.commit_composition("中文");
    assert!(buffer.composition().is_none());
    assert!(buffer.text().contains("中文"), "commit inserts text: {:?}", buffer.text());
    // cancel leaves the source text alone
    buffer.set_cursor(0, false);
    let before = buffer.text().to_owned();
    buffer.set_composition("pinyin", 0);
    buffer.cancel_composition();
    assert_eq!(buffer.text(), before);
    assert!(buffer.composition().is_none());
}

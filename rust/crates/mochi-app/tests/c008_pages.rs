//! C-008：八个整页的真实数据行 / 空态，以及页面行的点击动作。
#![cfg(target_os = "macos")]

use std::sync::Mutex;

use mochi_app::platform_macos::pages::{self, PageRowAction};
use mochi_app::platform_macos::tabs::{MainView, PageKind};
use mochi_app::platform_macos::Runtime;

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
    let runtime = Runtime::new(mochi_app::platform_macos::state::Session::new().unwrap());
    (runtime, dir)
}

fn center(r: mochi_app::ui::layout::Rect) -> (f32, f32) {
    ((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5)
}

#[test]
fn every_page_has_rows_or_a_real_empty_state() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[
        ("a.md", "# A\n\n正文 A\n"),
        ("b.md", "# B\n\n正文 B\n"),
    ]);
    rt.open_workspace(dir.path());
    rt.dirty = true;
    assert!(rt.ensure_frame(960.0, 700.0, 1.0));

    for page in PageKind::ALL {
        let rows = pages::rows(&rt, page);
        assert!(!rows.is_empty(), "page {page:?} must show rows or an empty state");
        assert!(!rows[0].title.is_empty(), "page {page:?} first row title");
    }

    // 最近：来自真实的 recent_documents，并且行是可点的 OpenPath。
    let recent = pages::rows(&rt, PageKind::Recent);
    assert!(recent.iter().any(|row| row.title == "a" || row.title == "b"));
    assert!(recent
        .iter()
        .any(|row| matches!(row.action, Some(PageRowAction::OpenPath(_)))));
    // 设置：头两行是能改状态的动作。
    let settings = pages::rows(&rt, PageKind::Settings);
    assert_eq!(settings[0].action, Some(PageRowAction::ToggleTheme));
    assert_eq!(settings[1].action, Some(PageRowAction::ToggleOutline));
    // 模板：ensure_builtins 后有内置模板（24 条左右）。
    let templates = pages::rows(&rt, PageKind::Templates);
    assert!(templates.len() > 1, "expected builtin templates, got {templates:?}");
    // 插件市场已按用户要求关闭：入口撤掉，Home 的 OpenMarketplace 置灰不可点。
    assert!(mochi_app::platform_macos::actions::home_action_disabled(
        &mochi_app::ui::home::Action::OpenMarketplace
    ));
    // 图谱：有统计行。
    let graph = pages::rows(&rt, PageKind::Graph);
    assert!(graph[0].title.starts_with("笔记"));
}

#[test]
fn settings_rows_toggle_state_via_pointer() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n")]);
    rt.open_workspace(dir.path());
    rt.dirty = true;
    assert!(rt.ensure_frame(960.0, 700.0, 1.0));
    rt.open_page(PageKind::Settings);
    rt.dirty = true;
    assert!(rt.ensure_frame(960.0, 700.0, 1.0));

    let (w, h) = rt.viewport_size();
    let chrome = rt.build_chrome(w, h);
    let area = chrome.tree.rect(chrome.editor);
    let (x, y) = center(pages::row_rect(area, 0));
    let before = rt.dark;
    rt.pointer_down(x, y);
    assert_ne!(rt.dark, before, "row 0 toggles theme");
    assert_eq!(rt.main_view, MainView::Page(PageKind::Settings));

    let (x, y) = center(pages::row_rect(area, 1));
    let before = rt.outline_visible;
    rt.pointer_down(x, y);
    assert_ne!(rt.outline_visible, before, "row 1 toggles outline");

    // 设置 → 模板中心（页内 OpenPage 行动作）。
    let (x, y) = center(pages::row_rect(area, 3));
    rt.pointer_down(x, y);
    assert_eq!(rt.main_view, MainView::Page(PageKind::Templates));
    assert!(rt.close_page());
    assert_eq!(rt.main_view, MainView::Home);
    // 页内返回
    rt.open_page(PageKind::Recent);
    let (w, h) = rt.viewport_size();
    let chrome = rt.build_chrome(w, h);
    let area = chrome.tree.rect(chrome.editor);
    let (x, y) = center(pages::back_rect(area));
    rt.pointer_down(x, y);
    assert_eq!(rt.main_view, MainView::Home);
}

#[test]
fn recent_row_click_opens_the_document() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n\n正文 A\n"), ("b.md", "# B\n")]);
    rt.open_workspace(dir.path());
    rt.dirty = true;
    assert!(rt.ensure_frame(960.0, 700.0, 1.0));
    rt.open_page(PageKind::Recent);
    rt.dirty = true;
    assert!(rt.ensure_frame(960.0, 700.0, 1.0));
    let (w, h) = rt.viewport_size();
    let chrome = rt.build_chrome(w, h);
    let area = chrome.tree.rect(chrome.editor);
    let rows = pages::rows(&rt, PageKind::Recent);
    let index = rows
        .iter()
        .position(|row| matches!(row.action, Some(PageRowAction::OpenPath(_))))
        .expect("a clickable recent row");
    let (x, y) = center(pages::row_rect(area, index));
    rt.pointer_down(x, y);
    assert_eq!(rt.main_view, MainView::Editor);
    assert_eq!(rt.tabs.len(), 1);
}

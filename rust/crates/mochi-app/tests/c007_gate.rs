//! C-007 gate: the Windows UI chrome modules + `view` now compile and lay out on macOS.

use mochi_app::ui::chrome::{Chrome, ChromeState};
use mochi_app::ui::draw::DrawList;
use mochi_app::ui::editor::TextBuffer;
use mochi_app::ui::home::{self, Dashboard};
use mochi_app::ui::layout::Rect;
use mochi_app::ui::theme;
use mochi_app::view::DocPane;

#[test]
fn chrome_builds_and_paints_on_macos() {
    let mut state = ChromeState::default();
    state.view = mochi_app::ui::chrome::WorkspaceView::Editor;
    state.outline_in_ai_sidebar = true;
    state.main_file_open = true;
    let area = Rect::from_size(0.0, 0.0, 1000.0, 760.0);
    let chrome = Chrome::build(&state, area);
    assert!(!chrome.tree.rect(chrome.editor).is_empty());
    let palette = theme::tokens().palette(false);
    let mut list = DrawList::new();
    chrome.paint(&state, &mut list);
    assert!(!list.cmds().is_empty());
    assert!(chrome.hit(500.0, 300.0).is_some());
    let _ = palette;
}

#[test]
fn docpane_textbuffer_roundtrip() {
    let mut buffer = TextBuffer::new("hello");
    buffer.set_cursor(buffer.text().len(), false);
    buffer.insert(" world");
    assert_eq!(buffer.text(), "hello world");
    let mut pane = DocPane::default();
    let area = Rect::from_size(0.0, 0.0, 800.0, 600.0);
    pane.ensure_buffer(area, Some(0), &buffer, Some(buffer.cursor()));
    let palette = theme::tokens().palette(false);
    let mut list = DrawList::new();
    pane.paint(&mut list, area, 0.0, &palette);
    pane.paint_overlay(&mut list, area, &buffer, 0.0, true, true, &palette);
    assert!(pane.caret_rect(area, &buffer, 0.0).is_some());
}

#[test]
fn welcome_paint_produces_layout() {
    let palette = theme::tokens().palette(false);
    let mut list = DrawList::new();
    let model = mochi_app::ui::welcome::WelcomeModel {
        recent: &[],
        agents: &[],
        dark: false,
        hover: None,
    };
    let layout = mochi_app::ui::welcome::paint(
        &mut list,
        Rect::from_size(0.0, 0.0, 1000.0, 760.0),
        &model,
        &palette,
    );
    assert!(!layout.hits.is_empty());
    assert!(layout.hit(
        layout.hits[0].0.left + 4.0,
        layout.hits[0].0.top + 4.0
    ).is_some());
}

#[test]
fn home_layout_does_not_panic() {
    let dashboard = Dashboard::default();
    let area = Rect::from_size(0.0, 0.0, 1000.0, 760.0);
    let page = home::layout_with_dashboard(None, &dashboard, area);
    let palette = theme::tokens().palette(false);
    let mut list = DrawList::new();
    home::paint_interactive(&mut list, area, &page, 0.0, &palette, None, None, None);
    assert!(!list.cmds().is_empty());
}

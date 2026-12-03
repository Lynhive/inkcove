use super::*;

struct TestApp {
    app: App,
    _settings: tempfile::TempDir,
}

impl std::ops::Deref for TestApp {
    type Target = App;

    fn deref(&self) -> &Self::Target {
        &self.app
    }
}

impl std::ops::DerefMut for TestApp {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.app
    }
}

fn app() -> TestApp {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let settings_dir = tempfile::tempdir().unwrap();
    let settings = settings_dir.path().join("fixture.json");
    let cleanup = settings_dir;
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(settings)))).unwrap();
    app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
    TestApp {
        app,
        _settings: cleanup,
    }
}

fn center(rect: Rect) -> (f32, f32) {
    (
        (rect.left + rect.right) * 0.5,
        (rect.top + rect.bottom) * 0.5,
    )
}

#[test]
fn search_controls_repaint_on_hover_and_keep_keyboard_selection() {
    let mut app = app();
    let mut search = crate::ui::search::SearchState::default();
    search.selected = 4;
    app.overlays.search_layout = crate::ui::search::layout(&search, app.renderer.viewport());
    app.overlays.search = Some(search);
    let point = center(
        app.overlays
            .search_layout
            .rect_of(SearchHit::CaseSensitive)
            .unwrap(),
    );
    assert!(app.on_mouse_move_inner(point.0, point.1));
    assert_eq!(
        app.overlays.search.as_ref().unwrap().hover,
        Some(SearchHit::CaseSensitive)
    );
    assert_eq!(app.overlays.search.as_ref().unwrap().selected, 4);
    assert_eq!(app.cursor_for(point.0, point.1), Some(IDC_HAND));
    let disabled = center(
        app.overlays
            .search_layout
            .rect_of(SearchHit::SaveQuery)
            .unwrap(),
    );
    assert!(app.control_feedback_rect(disabled.0, disabled.1).is_none());
    assert_eq!(app.cursor_for(disabled.0, disabled.1), Some(IDC_ARROW));
    app.window_motion.pointer_pos = Some(point);
    let rect = app.control_feedback_rect(point.0, point.1);
    assert!(rect.is_some());
    app.window_motion.press(rect);
    assert!(app.on_control_pointer_up());
    assert!(!app.on_control_pointer_up());
}

#[test]
fn pointer_leave_clears_controls_but_preserves_search_selection() {
    let mut app = app();
    app.side.hover = Some(1);
    app.side.action_hover = Some(SidebarHit::Refresh);
    app.toolbar_hover = Some(toolbar::Hit::Insert);
    app.caption_hover = Some(2);
    app.state.right_toolbar_hover = Some(RightPanel::Comments);
    let mut search = crate::ui::search::SearchState::default();
    search.selected = 3;
    search.hover = Some(SearchHit::Close);
    app.overlays.search = Some(search);
    app.window_motion
        .press(Some(Rect::from_size(0.0, 0.0, 28.0, 28.0)));
    assert!(app.on_pointer_leave());
    assert!(app.side.hover.is_none() && app.side.action_hover.is_none());
    assert!(app.toolbar_hover.is_none() && app.caption_hover.is_none());
    assert!(app.state.right_toolbar_hover.is_none());
    assert!(app.overlays.search.as_ref().unwrap().hover.is_none());
    assert_eq!(app.overlays.search.as_ref().unwrap().selected, 3);
    assert!(!app.on_control_pointer_up());
}

#[test]
fn find_hover_is_connected_and_disabled_actions_stay_inert() {
    let mut app = app();
    app.find = Some(findbar::State::new(true));
    app.find_layout = findbar::layout_ex(app.renderer.viewport(), true, false);
    let point = |app: &App, hit| {
        center(
            app.find_layout
                .entries
                .iter()
                .find(|(_, h)| *h == hit)
                .unwrap()
                .0,
        )
    };
    let tab = point(&app, findbar::Hit::TabReplace);
    assert!(app.on_mouse_move_inner(tab.0, tab.1));
    assert_eq!(
        app.find.as_ref().unwrap().hover,
        Some(findbar::Hit::TabReplace)
    );
    assert_eq!(app.cursor_for(tab.0, tab.1), Some(IDC_HAND));
    let next = point(&app, findbar::Hit::Next);
    app.on_mouse_move_inner(next.0, next.1);
    assert!(app.find.as_ref().unwrap().hover.is_none());
    assert_eq!(app.cursor_for(next.0, next.1), Some(IDC_ARROW));
    app.find.as_mut().unwrap().matches.push((0, 4));
    assert!(app.on_mouse_move_inner(next.0, next.1));
    assert_eq!(app.find.as_ref().unwrap().hover, Some(findbar::Hit::Next));
    assert_eq!(app.cursor_for(next.0, next.1), Some(IDC_HAND));
}

#[test]
fn an_overlay_blocks_feedback_for_underlying_controls() {
    let mut app = app();
    let state = crate::ui::search::SearchState::default();
    app.overlays.search_layout = crate::ui::search::layout(&state, app.renderer.viewport());
    app.overlays.search = Some(state);
    let point = center(
        app.overlays
            .search_layout
            .rect_of(SearchHit::CaseSensitive)
            .unwrap(),
    );
    assert!(app.control_feedback_rect(point.0, point.1).is_some());
    app.overlays.template_picker = Some(crate::ui::template_picker::Picker::new(
        PathBuf::new(),
        Vec::new(),
    ));
    assert!(app.control_feedback_rect(point.0, point.1).is_none());
}

#[test]
fn search_backdrop_hides_cursors_of_covered_text_fields() {
    let mut app = app();
    app.state.view = WorkspaceView::Editor;
    app.state.sidebar_visible = true;
    let chrome = app.build_chrome();
    let sidebar = chrome.tree.rect(chrome.sidebar);
    let field = Rect::from_size(sidebar.left + 12.0, sidebar.top + 12.0, 24.0, 24.0);
    let point = center(field);
    app.side.layout.entries = vec![(field, SidebarHit::Search)];
    assert_eq!(app.cursor_for(point.0, point.1), Some(IDC_IBEAM));
    let search = crate::ui::search::SearchState::default();
    app.overlays.search_layout = crate::ui::search::layout(&search, app.renderer.viewport());
    assert_eq!(
        app.overlays.search_layout.hit(point.0, point.1),
        SearchHit::Backdrop
    );
    app.overlays.search = Some(search);
    assert_eq!(app.cursor_for(point.0, point.1), Some(IDC_ARROW));

    app.side.layout.entries.clear();
    app.state.ai_panel_open = true;
    app.state.right_panel = RightPanel::Assistant;
    app.ai.layout.entries = vec![(field, assistant::Hit::Input)];
    assert_eq!(app.cursor_for(point.0, point.1), Some(IDC_ARROW));
    app.overlays.search = None;
    assert_eq!(app.cursor_for(point.0, point.1), Some(IDC_IBEAM));
}

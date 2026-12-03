//! 右侧边栏随主编辑区可见内容切换的回归测试。
use super::*;

struct TempWorkspace(tempfile::TempDir);

impl TempWorkspace {
    fn new() -> Self {
        let path_dir = tempfile::tempdir().unwrap();
        Self(path_dir)
    }
}

fn with_file_app(run: impl FnOnce(&mut App, &Path)) {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();

    let workspace = TempWorkspace::new();
    std::fs::create_dir_all(workspace.0.path().join(".mochi")).unwrap();
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        workspace.0.path().join("settings.json"),
    ))))
    .unwrap();
    app.shell.open_workspace(workspace.0.path(), || {}).unwrap();

    // Keep the version-history entry deterministic while using isolated settings.
    let history = app_settings::descriptor("git.showVersionHistory").unwrap();
    app.app_settings.write(history, &SettingValue::Bool(true));
    app.load_chrome_settings();

    let file = workspace.0.path().join("note.md");
    std::fs::write(&file, "# Note\n\nA paragraph.\n").unwrap();
    assert!(app.shell.open_file_with_mode(&file, true));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    assert_eq!(app.content(), MainContent::Document);
    app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
    run(&mut app, &file);
}

fn toolbar_buttons(app: &App) -> Vec<RightPanel> {
    Chrome::build(&app.state, Rect::new(0.0, 0.0, 1400.0, 900.0)).toolbar_buttons(&app.state)
}

fn assert_file_context_buttons(app: &App, expected: bool) {
    let buttons = toolbar_buttons(app);
    for panel in [
        RightPanel::Comments,
        RightPanel::DocumentMounts,
        RightPanel::VersionHistory,
    ] {
        assert_eq!(
            buttons.contains(&panel),
            expected,
            "unexpected visibility for {panel:?} in {:?}",
            app.content()
        );
    }
}

#[test]
fn file_context_buttons_follow_the_visible_main_content() {
    with_file_app(|app, file| {
        let file_tab = app.shell.active_tab().unwrap();
        assert_eq!(app.shell.active().and_then(|tab| tab.path()), Some(file));
        assert!(app.state.main_file_open);
        assert_file_context_buttons(app, true);

        for view in [WorkspaceView::Home, WorkspaceView::Schedule] {
            app.state.view = view;
            app.sync_state();

            // The Shell keeps the open file, but it is not the content in the main pane.
            assert_eq!(app.shell.active().and_then(|tab| tab.path()), Some(file));
            assert!(!app.state.main_file_open);
            assert_file_context_buttons(app, false);
        }

        // A Settings tab is Special content. The document remains open in the Shell.
        app.shell.open_special(
            TabKind::Settings {
                tab: "general".into(),
                section: "appearance".into(),
            },
            "Settings",
        );
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        assert_eq!(app.content(), MainContent::Special);
        assert!(app.shell.tabs().iter().any(|tab| tab.path() == Some(file)));
        assert!(!app.state.main_file_open);
        assert_file_context_buttons(app, false);

        app.shell.select_tab(file_tab);
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        assert_eq!(app.content(), MainContent::Document);
        assert!(app.state.main_file_open);
        assert_file_context_buttons(app, true);

        if let Some(TabKind::File { source_mode, .. }) =
            app.shell.active_mut().map(|tab| &mut tab.kind)
        {
            *source_mode = true;
        } else {
            panic!("expected the active document to be a file tab");
        }
        app.sync_state();
        assert_eq!(app.content(), MainContent::Source);
        assert!(app.state.main_file_open);
        assert_file_context_buttons(app, true);
    });
}

#[test]
fn an_ineligible_file_panel_falls_back_and_clears_its_input_focus() {
    with_file_app(|app, _| {
        app.set_right_panel(RightPanel::Comments);
        assert_eq!(app.state.right_panel, RightPanel::Comments);
        app.focus = Focus::CommentCompose;

        app.state.view = WorkspaceView::Home;
        app.sync_state();

        assert_eq!(app.state.right_panel, RightPanel::AgendaInspector);
        assert_eq!(app.focus, Focus::Main);
        assert!(!app.state.main_file_open);
    });
}

#[test]
fn switching_right_tabs_does_not_write_a_panel_opened_notice() {
    with_file_app(|app, _| {
        app.state.status_text = "status sentinel".into();

        app.set_right_panel(RightPanel::Pomodoro);

        assert_eq!(app.state.right_panel, RightPanel::Pomodoro);
        assert_eq!(app.state.status_text, "status sentinel");
    });
}

#[test]
/// 没有插件贡献右侧栏视图时，“插件”页签不可选（有贡献时见 plugin_runtime_tests）。
fn inbox_and_plugin_tabs_cannot_be_selected_or_shown_without_contributions() {
    with_file_app(|app, _| {
        for panel in [RightPanel::AgentInbox, RightPanel::Plugin] {
            assert!(!app.state.right_panel_available(panel));

            app.set_right_panel(panel);

            assert_ne!(app.state.right_panel, panel);
            assert!(!toolbar_buttons(app).contains(&panel));
        }
    });
}

#[test]
fn selecting_the_calendar_tab_outside_schedule_preserves_schedule_placement() {
    with_file_app(|app, _| {
        app.state.view = WorkspaceView::Home;
        app.state.ai_panel_open = true;
        app.sched.view.panel_docked = false;
        app.sched.view.panel_placement_override = Some(false);
        app.sync_state();

        let chrome = app.build_chrome();
        let rect = chrome
            .toolbar_button_rect(&app.state, RightPanel::AgendaInspector)
            .expect("the calendar tab should be available");
        app.on_click(
            (rect.left + rect.right) * 0.5,
            (rect.top + rect.bottom) * 0.5,
        );

        assert_eq!(app.state.right_panel, RightPanel::AgendaInspector);
        assert!(!app.sched.view.panel_docked);
        assert_eq!(app.sched.view.panel_placement_override, Some(false));
    });
}

#[test]
fn document_right_sidebar_excludes_cards_agenda_and_agent_inbox() {
    with_file_app(|app, _| {
        app.state.view = WorkspaceView::Editor;
        app.state.ai_panel_open = true;
        app.state.agent_inbox_pending_count = 2;
        app.sync_state();

        let buttons = toolbar_buttons(app);
        assert!(!buttons.contains(&RightPanel::Cards));
        assert!(!buttons.contains(&RightPanel::AgendaInspector));
        assert!(!buttons.contains(&RightPanel::AgentInbox));
        assert!(buttons.contains(&RightPanel::Assistant));
        assert!(buttons.contains(&RightPanel::Comments));
    });
}

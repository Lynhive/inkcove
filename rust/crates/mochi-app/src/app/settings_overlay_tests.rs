use super::*;
use crate::ui::draw::DrawCmd;
use serde_json::{Map, Value};

#[test]
fn settings_overlay_preserves_base_viewer_route_selection_and_scroll() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let mut document = mochi_core::base::create_base_document();
    let field_id = document.tables[0].fields[0].id.clone();
    for row in 0..80 {
        let mut values = Map::new();
        values.insert(field_id.clone(), Value::String(format!("条目 {row}")));
        document.tables[0]
            .records
            .push(mochi_core::base::BaseRecord {
                id: format!("row-{row}"),
                values,
                ..Default::default()
            });
    }
    let path = root.join("数据.mcb");
    std::fs::write(
        &path,
        mochi_core::base::serialize_base_document(&document).unwrap(),
    )
    .unwrap();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        assert!(app.shell.open_file_with_mode(&path, true));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        assert!(app.base_viewer_open());
        app.viewer_content_mut()
            .and_then(|content| match content {
                viewer::Content::Base(state) => Some(state),
                _ => None,
            })
            .unwrap()
            .selected = Some((12, 0));
        app.viewer_content_mut()
            .and_then(|content| match content {
                viewer::Content::Base(state) => Some(state),
                _ => None,
            })
            .unwrap()
            .scroll_y = 180.0;
        app.shell.set_active_scroll(73.0);
        app.paint(HWND::default()).unwrap();
        let (selection, viewer_scroll) = match app.viewer_tab().unwrap().1 {
            viewer::Content::Base(state) => (state.selected, state.scroll_y),
            _ => unreachable!(),
        };
        let tab = app.shell.active_tab();
        let active_scroll = app.shell.active_scroll();
        assert!(app
            .list
            .cmds()
            .iter()
            .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == "数据表")));

        app.open_settings("general");
        assert_eq!(app.state.view, WorkspaceView::Editor);
        assert_eq!(app.shell.active_tab(), tab);
        app.paint(HWND::default()).unwrap();
        assert!(app.base_viewer_open());
        assert!(app.overlays.settings_overlay.is_some());
        assert!(app
            .list
            .cmds()
            .iter()
            .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == "数据表")));
        let (selection_after_open, scroll_after_open) = match app.viewer_tab().unwrap().1 {
            viewer::Content::Base(state) => (state.selected, state.scroll_y),
            _ => unreachable!(),
        };
        assert_eq!(selection_after_open, selection);
        assert_eq!(scroll_after_open, viewer_scroll);
        assert_eq!(app.shell.active_scroll(), active_scroll);

        app.close_settings();
        app.paint(HWND::default()).unwrap();
        assert_eq!(app.shell.active_tab(), tab);
        let viewer = app.viewer_tab().unwrap().1;
        assert!(matches!(viewer, viewer::Content::Base(_)));
        if let viewer::Content::Base(state) = viewer {
            assert_eq!(state.selected, selection);
            assert_eq!(state.scroll_y, viewer_scroll);
        }
        assert_eq!(app.shell.active_scroll(), active_scroll);
    }
}

#[test]
fn settings_overlay_keeps_canvas_viewer_as_special_background() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let path = root.join("背景.mcanvas");
    std::fs::write(
        &path,
        r#"{"version":2,"viewport":{"x":0,"y":0,"zoom":1},"cards":[],"texts":[{"id":"note-1","x":50,"y":50,"width":360,"height":70,"text":"画布背景仍保持显示","color":0,"fontSize":16}],"strokes":[]}"#,
    )
    .unwrap();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        let tab = app.shell.active_tab();
        assert_eq!(app.content(), MainContent::Special);
        assert!(matches!(
            app.viewer_tab(),
            Some((_, viewer::Content::Canvas(_)))
        ));
        assert!(canvas_text_painted(&app));

        app.open_settings("general");
        app.paint(HWND::default()).unwrap();
        assert!(app.overlays.settings_overlay.is_some());
        assert_eq!(app.shell.active_tab(), tab);
        assert_eq!(app.content(), MainContent::Special);
        assert!(matches!(
            app.viewer_tab(),
            Some((_, viewer::Content::Canvas(_)))
        ));
        assert!(canvas_text_painted(&app));
    }
}

/// 画布里的文字仍在绘制列表中，说明设置页没有把画布内容挡掉。
fn canvas_text_painted(app: &App) -> bool {
    app.list.cmds().iter().any(|cmd| match cmd {
        DrawCmd::Text { text, .. } | DrawCmd::ScaledText { text, .. } => {
            text.contains("画布背景仍保持显示")
        }
        _ => false,
    })
}

#[test]
fn customization_sections_stay_expanded_across_tabs_until_collapsed() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        app.open_settings("customization");
        app.paint(HWND::default()).unwrap();
        let sections = |app: &App| {
            app.prefs
                .nav_layout
                .entries
                .iter()
                .filter(|(_, hit)| matches!(hit, settings::NavHit::Section(_)))
                .count()
        };
        let click = |app: &mut App, target: settings::NavHit| {
            let rect = app
                .prefs
                .nav_layout
                .entries
                .iter()
                .find(|(_, hit)| *hit == target)
                .map(|(rect, _)| *rect)
                .expect("nav entry missing");
            app.on_click(rect.left + 4.0, (rect.top + rect.bottom) / 2.0);
            app.paint(HWND::default()).unwrap();
        };
        assert!(sections(&app) > 0, "entering customization expands it");

        let general = settings::TABS
            .iter()
            .position(|(id, _, _)| *id == "general")
            .unwrap();
        click(&mut app, settings::NavHit::Tab(general));
        assert_eq!(
            app.settings_tab().map(|(tab, _)| tab).as_deref(),
            Some("general")
        );
        assert!(
            sections(&app) > 0,
            "switching tabs keeps the sections expanded"
        );

        click(&mut app, settings::NavHit::ToggleCustomization);
        assert_eq!(sections(&app), 0, "the chevron collapses the sections");
        assert_eq!(
            app.settings_tab().map(|(tab, _)| tab).as_deref(),
            Some("general")
        );
        click(&mut app, settings::NavHit::ToggleCustomization);
        assert!(sections(&app) > 0, "the chevron expands them again");
    }
}

#[test]
fn context_menu_management_hides_items_per_module() {
    use crate::ui::context_menu_preferences::{item_id, Action};
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        std::fs::create_dir_all(root.join("知识库/测试库")).unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let library = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
        let note = library.join("右键.md");
        std::fs::write(&note, "# 右键").unwrap();
        app.shell.refresh_tree();
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.shell.rows().iter().any(|row| row.path == note) {
            assert!(std::time::Instant::now() < deadline);
            app.on_timer(HWND::default(), platform::TIMER_TREE_LOAD);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        // Settings lists the file tree's items under its own module.
        app.open_settings("customization");
        app.overlays.settings_overlay = Some(("customization".into(), "context-menus".into()));
        app.paint(HWND::default()).unwrap();
        let catalog = crate::ui::context_menu_preferences::catalog();
        let tree = &catalog
            .iter()
            .find(|(module, _, _)| *module == "file-tree")
            .expect("file tree module is listed")
            .2;
        if let Some(dir) = std::env::var_os("MOCHI_CONTEXT_MENU_PREVIEW") {
            app.prefs.scroll = app
                .prefs
                .content_layout
                .section_scroll("context-menus")
                .unwrap_or(0.0);
            app.paint(HWND::default()).unwrap();
            let snapshot = app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();
            app.renderer
                .save_snapshot(&snapshot, &PathBuf::from(dir).join("context-menus.png"))
                .unwrap();
        }
        let rename = item_id(&format!("{:?}", MenuAction::Rename(0)));
        assert!(tree.iter().any(|item| item.id == rename));
        app.edit_context_menu_preferences(Action::Toggle("file-tree".into(), rename.clone()));
        app.close_settings();
        app.paint(HWND::default()).unwrap();

        let row = app
            .shell
            .rows()
            .iter()
            .position(|row| row.path == note)
            .unwrap();
        let rect = app
            .side
            .layout
            .rect_of(crate::ui::sidebar::SidebarHit::Row(row))
            .unwrap();
        app.on_right_click(rect.left + 20.0, (rect.top + rect.bottom) / 2.0);
        let menu = app.overlays.menu.as_ref().expect("tree menu opens");
        assert!(!menu
            .items
            .iter()
            .any(|item| matches!(item.action, MenuAction::Rename(_))));
        assert!(menu
            .items
            .iter()
            .any(|item| matches!(item.action, MenuAction::Delete(_))));
        app.overlays.menu = None;

        app.edit_context_menu_preferences(Action::Reset);
        app.on_right_click(rect.left + 20.0, (rect.top + rect.bottom) / 2.0);
        assert!(app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|item| matches!(item.action, MenuAction::Rename(_))));
    }
}

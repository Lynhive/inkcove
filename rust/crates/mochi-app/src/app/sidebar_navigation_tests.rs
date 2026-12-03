use super::*;

#[test]
fn sidebar_navigation_folder_menu_back_and_snapshot() {
    let fixture = crate::test_support::SettingsFixture::new();
    let settings = fixture.service();
    let root = settings.file_path().parent().unwrap().join("workspace");
    let folder = root.join("项目资料");
    std::fs::create_dir_all(folder.join("设计参考")).unwrap();
    std::fs::write(folder.join("产品需求.md"), "# 产品需求").unwrap();
    std::fs::write(root.join("根目录笔记.md"), "# 根目录笔记").unwrap();
    let mut app = App::with_settings(settings).unwrap();
    app.shell.attach_test_workspace(&root).unwrap();
    app.shell.refresh_tree();
    app.state.view = WorkspaceView::Editor;
    let items = App::row_menu_items(0, &folder, true);
    assert!(items
        .iter()
        .any(|item| item.action == MenuAction::EnterTreeFolder(folder.clone())));
    assert!(!App::row_menu_items(0, &folder.join("产品需求.md"), false)
        .iter()
        .any(|item| matches!(item.action, MenuAction::EnterTreeFolder(_))));
    app.run_menu_action(MenuAction::EnterTreeFolder(folder.clone()));
    assert_eq!(app.sidebar_title(), "项目资料");
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let snapshot = app.renderer.prepare_snapshot(1100, 720, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    let back = app
        .side
        .layout
        .rect_of(SidebarHit::Back)
        .expect("focused folder needs a back button");
    assert!(!app
        .shell
        .rows()
        .iter()
        .any(|row| row.name == "根目录笔记.md"));
    app.open_sidebar_scope_menu();
    assert!(app
        .overlays
        .menu
        .as_ref()
        .unwrap()
        .items
        .iter()
        .any(|item| item.action == MenuAction::LeaveTreeFolder));
    app.overlays.menu = None;
    if let Some(output) = std::env::var_os("MOCHI_SIDEBAR_PREVIEW_DIR") {
        let output = PathBuf::from(output);
        std::fs::create_dir_all(&output).unwrap();
        app.renderer
            .save_snapshot(&snapshot, &output.join("focused-tree.png"))
            .unwrap();
    }
    app.on_sidebar_click(back.left + 10.0, back.top + 10.0);
    assert!(app.shell.focused_tree_folder().is_none());
    assert!(app
        .shell
        .rows()
        .iter()
        .any(|row| row.name == "根目录笔记.md"));
}

#[test]
fn sidebar_navigation_grouping_preference_survives_controller_setup() {
    let fixture = crate::test_support::SettingsFixture::new();
    let settings = fixture.service();
    let root = settings.file_path().parent().unwrap().join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let mut app = App::with_settings(settings.clone()).unwrap();
    app.ai.workspace_side = ai_workspace::layout(
        &app.ai.workspace,
        &[],
        Rect::from_size(0.0, 0.0, 320.0, 600.0),
    );
    let rect = app
        .ai
        .workspace_side
        .entries
        .iter()
        .find(|(_, hit)| *hit == ai_workspace::Hit::View(ai_workspace::ViewMode::Project))
        .unwrap()
        .0;
    app.on_ai_workspace_sidebar_click(rect.left + 8.0, rect.top + 8.0);
    assert_eq!(
        settings.get("ai.sidebarGrouping").as_deref(),
        Some("project")
    );
    app.setup_ai_controller(HWND::default(), &root, false);
    assert_eq!(app.ai.workspace.view_mode, ai_workspace::ViewMode::Project);
}

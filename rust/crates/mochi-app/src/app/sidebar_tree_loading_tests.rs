use super::*;

fn folder_focus_temp_root(label: &str) -> (tempfile::TempDir, PathBuf) {
    let root_dir = tempfile::Builder::new()
        .prefix(&format!("mochi-folder-focus-{label}-"))
        .tempdir()
        .unwrap();
    let root = root_dir.path().to_path_buf();
    (root_dir, root)
}

fn prepare_folder_focus_snapshot(app: &mut App) -> crate::gfx::Snapshot {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap()
}

fn wait_for_sidebar_path(app: &mut App, path: &std::path::Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.shell.rows().iter().any(|row| row.path == path) {
        assert!(
            std::time::Instant::now() < deadline,
            "tree path did not load: {path:?}"
        );
        app.on_timer(HWND::default(), platform::TIMER_TREE_LOAD);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn open_new_folder_context_menu(app: &mut App, parent: &std::path::Path) {
    app.paint(HWND::default()).unwrap();
    let row = app
        .shell
        .rows()
        .iter()
        .position(|row| row.path == parent)
        .expect("folder row should be loaded");
    let rect = app
        .side
        .layout
        .rect_of(SidebarHit::Row(row))
        .expect("folder row should be in the current viewport");
    app.on_right_click(
        (rect.left + rect.right) * 0.5,
        (rect.top + rect.bottom) * 0.5,
    );
    fn locate_action(
        menu: &Menu<MenuAction>,
        action: &MenuAction,
        depth: usize,
    ) -> Option<(usize, usize)> {
        if let Some(index) = menu
            .items
            .iter()
            .position(|item| !item.disabled && &item.action == action)
        {
            return Some((depth, index));
        }
        menu.submenu
            .as_deref()
            .and_then(|submenu| locate_action(submenu, action, depth + 1))
    }
    let (depth, index) = locate_action(
        app.overlays
            .menu
            .as_ref()
            .expect("folder context menu should open"),
        &MenuAction::NewFolder(parent.to_path_buf()),
        0,
    )
    .expect("folder context menu should offer new folder");
    app.activate_menu_item(depth, index);
    app.sync_input_scopes();
}

#[test]
fn directory_context_new_folder_focuses_default_and_accepts_input_without_click() {
    let (_temp_dir, root) = folder_focus_temp_root("inline");
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    let _snapshot = prepare_folder_focus_snapshot(&mut app);
    std::fs::create_dir_all(root.join("知识库/测试库")).unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    let library = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
    let parent = library.join("龘_folder_focus_target");
    let nested = parent.join("内部资料");
    std::fs::create_dir_all(&nested).unwrap();
    let existing = parent.join(sidebar::default_new_folder_name());
    std::fs::create_dir_all(&existing).unwrap();
    std::fs::write(existing.join("已有.md"), "existing").unwrap();
    std::fs::write(nested.join("异步加载.md"), "loaded").unwrap();
    for index in 0..28 {
        std::fs::create_dir_all(library.join(format!("00_scroll_{index:02}"))).unwrap();
    }
    let anchor = library.join("folder_focus_anchor.md");
    std::fs::write(&anchor, "anchor").unwrap();
    app.shell.open_file(&anchor);
    app.shell.refresh_tree();
    wait_for_sidebar_path(&mut app, &parent);
    app.shell.collapse_all();
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.paint(HWND::default()).unwrap();
    app.side.scroll = app.side.layout.max_scroll();
    app.paint(HWND::default()).unwrap();

    open_new_folder_context_menu(&mut app, &parent);
    assert_eq!(app.focus, Focus::SidebarEditor);
    let editing = app
        .side
        .editing
        .as_ref()
        .expect("inline editor should open");
    assert!(matches!(&editing.kind, EditKind::NewFolder { parent: p } if p == &parent));
    assert_eq!(editing.field.text(), sidebar::default_new_folder_name());
    assert_eq!(
        editing.field.buffer.selection(),
        (0, sidebar::default_new_folder_name().len()),
        "the default folder name should be selected for replacement"
    );

    // Expanding the target row loads its children asynchronously while the new editor remains focused.
    wait_for_sidebar_path(&mut app, &nested);
    app.sync_input_scopes();
    assert_eq!(app.focus, Focus::SidebarEditor);
    app.paint(HWND::default()).unwrap();
    let field_rect = app
        .side
        .layout
        .editor_field_rect()
        .expect("new-folder field should be laid out");
    assert!(field_rect.top >= app.side.layout.content.top);
    assert!(field_rect.bottom <= app.side.layout.content.bottom);
    let center = (
        (field_rect.left + field_rect.right) * 0.5,
        (field_rect.top + field_rect.bottom) * 0.5,
    );
    assert_eq!(
        app.cursor_for(center.0, center.1),
        Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM)
    );

    let _ = app.on_key_down(HWND::default(), u16::from(b'S'), false, false, false);
    assert!(
        app.on_char('输'),
        "focused editor should accept input without a click"
    );
    assert_eq!(app.side.editing.as_ref().unwrap().field.text(), "输");
    assert!(app.on_key_down(HWND::default(), u16::from(b'A'), false, true, false));
    let long_name = "鼠标点击与输入法定位".repeat(8);
    app.on_ime_start();
    app.on_ime_composition(&long_name, long_name.len());
    assert!(app
        .side
        .editing
        .as_ref()
        .unwrap()
        .field
        .buffer
        .composition()
        .is_some());
    app.on_ime_commit(&long_name);
    assert_eq!(app.side.editing.as_ref().unwrap().field.text(), long_name);

    app.paint(HWND::default()).unwrap();
    let field_rect = app.side.layout.editor_field_rect().unwrap();
    let text_left = app.side.layout.editor_text_left().unwrap();
    let click_x = text_left + 24.0;
    let click_y = (field_rect.top + field_rect.bottom) * 0.5;
    assert_eq!(
        app.cursor_for(click_x, click_y),
        Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM)
    );
    app.on_click(click_x, click_y);
    assert!(
        (app.side.editing.as_ref().unwrap().field.caret_x() - 24.0).abs() < 14.0,
        "click should place the text caret using the visible, horizontally scrolled text"
    );
    app.paint(HWND::default()).unwrap();
    let caret = app
        .caret_in_client()
        .expect("focused inline field should expose its caret");
    assert!(field_rect.contains(caret.left, (caret.top + caret.bottom) * 0.5));

    // Canceling the unsubmitted editor must not create a folder.
    assert!(app.on_key_down(HWND::default(), 0x1b, false, false, false));
    assert!(app.side.editing.is_none());
    assert!(existing.is_dir());
    let mut before_retry = std::fs::read_dir(&parent)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    before_retry.sort();

    open_new_folder_context_menu(&mut app, &parent);
    assert!(app.on_key_down(HWND::default(), 0x0d, false, false, false));
    let editing = app
        .side
        .editing
        .as_ref()
        .expect("name collision should keep editor open");
    assert!(
        !editing.error.is_empty(),
        "duplicate name should be reported in the editor"
    );
    assert_eq!(
        std::fs::read_to_string(existing.join("已有.md")).unwrap(),
        "existing"
    );
    assert!(app.on_key_down(HWND::default(), 0x1b, false, false, false));
    let mut after_retry = std::fs::read_dir(&parent)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    after_retry.sort();
    assert_eq!(
        after_retry, before_retry,
        "canceled retry changed the directory contents"
    );
}

#[test]
fn root_new_folder_dialog_preselects_default_and_reports_collision_before_cancel() {
    let (_temp_dir, root) = folder_focus_temp_root("root-dialog");
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    let _snapshot = prepare_folder_focus_snapshot(&mut app);
    std::fs::create_dir_all(root.join("知识库/测试库")).unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    let library = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
    let existing = library.join(sidebar::default_new_folder_name());
    std::fs::create_dir_all(&existing).unwrap();
    std::fs::write(existing.join("保留.md"), "keep").unwrap();
    let mut entries_before = std::fs::read_dir(&library)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    entries_before.sort();

    app.run_menu_action(MenuAction::NewFolder(PathBuf::new()));
    app.sync_input_scopes();
    app.paint(HWND::default()).unwrap();
    assert_eq!(app.focus, Focus::Dialog);
    let field = app
        .overlays
        .dialog
        .as_ref()
        .unwrap()
        .field
        .as_ref()
        .unwrap();
    assert_eq!(field.text(), sidebar::default_new_folder_name());
    assert_eq!(
        field.buffer.selection(),
        (0, sidebar::default_new_folder_name().len())
    );
    let _ = app.on_key_down(HWND::default(), u16::from(b'L'), false, false, false);
    assert!(
        app.on_char('临'),
        "root dialog should accept typing without a click"
    );
    assert_eq!(
        app.overlays
            .dialog
            .as_ref()
            .unwrap()
            .field
            .as_ref()
            .unwrap()
            .text(),
        "临"
    );
    assert!(app.on_key_down(HWND::default(), 0x1b, false, false, false));
    assert!(app.overlays.dialog.is_none());
    assert!(!library.join("临").exists());

    app.run_menu_action(MenuAction::NewFolder(PathBuf::new()));
    app.sync_input_scopes();
    assert!(app.on_key_down(HWND::default(), 0x0d, false, false, false));
    let dialog = app
        .overlays
        .dialog
        .as_ref()
        .expect("collision should leave dialog open");
    assert!(
        !dialog.error.is_empty(),
        "an existing default name needs visible feedback"
    );
    assert_eq!(
        std::fs::read_to_string(existing.join("保留.md")).unwrap(),
        "keep"
    );
    assert!(app.on_key_down(HWND::default(), 0x1b, false, false, false));
    assert!(app.overlays.dialog.is_none());
    let mut entries_after = std::fs::read_dir(&library)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    entries_after.sort();
    assert_eq!(
        entries_after, entries_before,
        "canceled folder creation changed disk"
    );
}

#[test]
fn show_in_file_tree_finds_a_renamed_document_in_collapsed_ancestors() {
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
        let source = library.join("英语").join("文章").join("旧名称.md");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "# 正文保持不变").unwrap();
        app.shell.open_file(&source);
        let target = app.shell.rename(&source, "文章1.md").unwrap();
        assert_eq!(app.active_file_path(), Some(target.clone()));
        app.shell.collapse_all();

        // 测试已保存的 Windows 路径中混用分隔符的情况。
        let mixed = PathBuf::from(target.to_string_lossy().replacen('\\', "/", 1));
        app.show_in_file_tree(&mixed);
        let row = app
            .shell
            .rows()
            .iter()
            .position(|entry| entry.path == target)
            .unwrap();
        assert_eq!(app.shell.selected(), Some(row));
        assert!(!app.shell.rows().iter().any(|entry| entry.path == source));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "# 正文保持不变");

        let kind = app.shell.workspace().unwrap().libraries[0].kind.clone();
        app.shell.create_library(&kind, "另一个库").unwrap();
        app.show_in_file_tree(&mixed);
        assert_eq!(app.shell.selected_library(), Some(0));
        let row = app
            .shell
            .rows()
            .iter()
            .position(|entry| entry.path == target)
            .unwrap();
        assert_eq!(app.shell.selected(), Some(row));
    }
}

#[test]
fn tree_load_timer_preserves_an_inline_rename_when_rows_are_inserted_above_it() {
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
        let folder = library.join("folder");
        let target = library.join("target.md");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("child.md"), "child").unwrap();
        std::fs::write(&target, "target").unwrap();
        app.shell.refresh_tree();
        let directory_row = app
            .shell
            .rows()
            .iter()
            .position(|r| r.path == folder)
            .unwrap();
        app.shell.toggle(directory_row);
        let before = app
            .shell
            .rows()
            .iter()
            .position(|r| r.path == target)
            .unwrap();
        app.side.editing = Some(sidebar::Editing::new(
            EditKind::Rename { row: before },
            "edited.md",
        ));
        assert!(app
            .take_timer_requests()
            .iter()
            .any(|(id, _)| *id == platform::TIMER_TREE_LOAD));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.shell.tree_loading_pending() {
            assert!(std::time::Instant::now() < deadline);
            app.on_timer(HWND::default(), platform::TIMER_TREE_LOAD);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let editing = app.side.editing.as_ref().unwrap();
        let EditKind::Rename { row } = editing.kind else {
            panic!("rename was lost")
        };
        assert_eq!(row, before + 1);
        assert_eq!(app.shell.rows()[row].path, target);
        assert_eq!(editing.field.text(), "edited.md");
        assert!(!app
            .take_timer_requests()
            .iter()
            .any(|(id, _)| *id == platform::TIMER_TREE_LOAD));
    }
}

#[test]
fn sidebar_folder_counts_fill_asynchronously_and_follow_workspace_switches() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let other_dir = tempfile::tempdir().unwrap();
    let other = other_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        std::fs::create_dir_all(root.join("知识库/测试库")).unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let library = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
        let first = library.join("慢加载计数");
        std::fs::create_dir_all(first.join("子目录")).unwrap();
        std::fs::write(first.join("一.md"), "1").unwrap();
        std::fs::write(first.join("二.md"), "2").unwrap();
        app.shell.refresh_tree();
        app.update_sidebar_folder_counts();
        assert!(app.shell.rows().iter().any(|row| row.path == first));
        assert!(app
            .take_timer_requests()
            .iter()
            .any(|(id, _)| *id == platform::TIMER_TREE_LOAD));
        assert!(app.side.folder_counts.pending_paths().contains(&first));
        assert!(!app.side.folder_counts.values().contains_key(&first));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.side.folder_counts.values().contains_key(&first) {
            assert!(
                std::time::Instant::now() < deadline,
                "folder count timed out"
            );
            app.on_timer(HWND::default(), platform::TIMER_TREE_LOAD);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(app.side.folder_counts.values().get(&first), Some(&3));

        std::fs::create_dir_all(other.join("知识库/测试库")).unwrap();
        app.shell.open_workspace(&other, || {}).unwrap();
        let other_library = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
        let second = other_library.join("新工作区计数");
        std::fs::create_dir_all(&second).unwrap();
        std::fs::write(second.join("唯一.md"), "1").unwrap();
        app.shell.refresh_tree();
        app.update_sidebar_folder_counts();
        assert!(app.side.folder_counts.values().is_empty());
        assert!(!app.side.folder_counts.pending_paths().contains(&first));
        assert!(app.side.folder_counts.pending_paths().contains(&second));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.side.folder_counts.values().contains_key(&second) {
            assert!(
                std::time::Instant::now() < deadline,
                "new workspace count timed out"
            );
            app.on_timer(HWND::default(), platform::TIMER_TREE_LOAD);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(app.side.folder_counts.values().get(&second), Some(&1));
        assert!(!app.side.folder_counts.values().contains_key(&first));
    }
}

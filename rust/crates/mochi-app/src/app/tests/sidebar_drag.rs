//! 指针操作的回归测试；所有文件操作都使用临时工作区。
use super::*;

fn fixture() -> (tempfile::TempDir, App, PathBuf, PathBuf) {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    std::fs::create_dir_all(root.join("知识库/测试库")).unwrap();
    app.open_workspace(HWND::default(), root.clone(), false)
        .unwrap();
    let library = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
    for name in ["a-folder", "b-folder", "c-folder"] {
        let folder = library.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("note.md"), "content").unwrap();
    }
    for i in 0..40 {
        std::fs::write(library.join(format!("note-{i}.md")), "content").unwrap();
    }
    app.shell.set_sort_mode("manual");
    app.shell.refresh_tree();
    app.state.view = WorkspaceView::Editor;
    app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    (root_dir, app, root, library)
}

fn same_native_path(left: &Path, right: &Path) -> bool {
    let left = left.canonicalize().unwrap_or_else(|_| left.to_path_buf());
    let right = right.canonicalize().unwrap_or_else(|_| right.to_path_buf());
    mochi_core::paths::paths_equal(&left, &right)
}

fn rect(app: &App, path: &Path) -> Rect {
    let row = app
        .shell
        .rows()
        .iter()
        .position(|row| row.path == path)
        .unwrap();
    app.side.layout.rect_of(SidebarHit::Row(row)).unwrap()
}
fn mapped_rect(app: &App, path: &Path) -> Rect {
    let row = app
        .shell
        .rows()
        .iter()
        .position(|row| same_native_path(&row.path, path))
        .unwrap();
    app.side.layout.rect_of(SidebarHit::Row(row)).unwrap()
}
fn folders(app: &App) -> Vec<String> {
    app.shell
        .rows()
        .iter()
        .filter(|r| r.depth == 0 && r.is_dir)
        .map(|r| r.name.clone())
        .collect()
}
fn down(app: &mut App, path: &Path) -> (f32, f32) {
    let r = rect(app, path);
    let (x, y) = (r.left + 100.0, (r.top + r.bottom) / 2.0);
    app.on_click(x, y);
    assert!(app.is_dragging());
    (x, y)
}

#[test]
fn folder_drag_changes_order_through_real_click_move_and_release() {
    let (_temp_dir, mut app, _root, lib) = fixture();
    let source = lib.join("c-folder");
    let target = lib.join("a-folder");
    let r = rect(&app, &target);
    down(&mut app, &source);
    assert_eq!(app.shell.rows()[app.shell.selected().unwrap()].path, source);
    app.on_mouse_move(r.left + 100.0, r.top + 1.0);
    assert_eq!(
        app.side
            .tree_drag
            .as_ref()
            .unwrap()
            .drop
            .as_ref()
            .unwrap()
            .kind,
        SidebarTreeDropKind::Before
    );
    app.end_drag_at(r.left + 100.0, r.top + 1.0);
    assert!(!app.is_dragging());
    assert_eq!(folders(&app), ["c-folder", "a-folder", "b-folder"]);
    assert!(source.join("note.md").is_file());
    app.shell.refresh_tree();
    assert_eq!(folders(&app), ["c-folder", "a-folder", "b-folder"]);
    drop(app);
}

#[test]
fn row_gap_is_a_valid_drop_target_and_scrollbar_does_not_steal_tree_drag() {
    let (_temp_dir, mut app, _root, lib) = fixture();
    let target = rect(&app, &lib.join("b-folder"));
    down(&mut app, &lib.join("c-folder"));
    // 树视图仍持有鼠标捕获时，指针经过新显示的浮层。
    let x = app.side.layout.content.right - 4.0;
    app.on_mouse_move(x, target.top - 0.5);
    assert!(!app.scrollbars.interaction.dragging());
    app.end_drag_at(x, target.top - 0.5);
    assert_eq!(folders(&app), ["a-folder", "c-folder", "b-folder"]);
    drop(app);
}

#[test]
fn cancelled_folder_drag_never_reorders_or_toggles_on_release() {
    let (_temp_dir, mut app, _root, lib) = fixture();
    for escape in [true, false] {
        let r = rect(&app, &lib.join("a-folder"));
        down(&mut app, &lib.join("c-folder"));
        app.on_mouse_move(r.left + 100.0, r.top + 1.0);
        if escape {
            assert!(app.on_edit_key(0x1b, false, false));
        } else {
            assert!(app.cancel_sidebar_tree_drag());
        }
        assert!(!app.is_dragging());
        app.end_drag_at(r.left + 100.0, r.top + 1.0);
        assert_eq!(folders(&app), ["a-folder", "b-folder", "c-folder"]);
        assert!(app
            .shell
            .rows()
            .iter()
            .filter(|r| r.is_dir)
            .all(|r| !r.expanded));
    }
    drop(app);
}

#[test]
fn watcher_refresh_does_not_retarget_a_pending_folder_click() {
    let (_temp_dir, mut app, _root, lib) = fixture();
    let source = lib.join("b-folder");
    let (x, y) = down(&mut app, &source);
    let added = lib.join("0-new");
    std::fs::create_dir_all(&added).unwrap();
    std::fs::write(added.join("note.md"), "content").unwrap();
    app.shell.refresh_tree();
    app.end_drag_at(x, y);
    assert!(app
        .shell
        .rows()
        .iter()
        .any(|r| r.path == source && r.expanded));
    assert!(app
        .shell
        .rows()
        .iter()
        .any(|r| r.path == added && !r.expanded));
    drop(app);
}

#[test]
fn watcher_refresh_does_not_retarget_the_painted_drop_row() {
    let (_temp_dir, mut app, _root, lib) = fixture();
    let source = lib.join("c-folder");
    let target = lib.join("a-folder");
    let r = rect(&app, &target);
    down(&mut app, &source);
    app.on_mouse_move(r.left + 100.0, r.top + 1.0);
    std::fs::create_dir_all(lib.join("0-new")).unwrap();
    app.shell.refresh_tree();
    app.end_drag_at(r.left + 100.0, r.top + 1.0);
    assert_eq!(folders(&app), ["0-new", "c-folder", "a-folder", "b-folder"]);
    drop(app);
}

#[test]
fn choosing_manual_sort_stays_manual_and_allows_a_folder_drop() {
    let (_temp_dir, mut app, root, lib) = fixture();
    let notices = app.notifications.view.history.entries.len();
    app.run_menu_action(MenuAction::SetSort("manual".into()));
    let descriptor = app_settings::descriptor("sidebar.sortOrder").unwrap();
    assert_eq!(
        app.app_settings.read(descriptor),
        SettingValue::Text("manual".into())
    );
    app.load_chrome_settings();
    assert_eq!(app.notifications.view.history.entries.len(), notices);
    app.paint(HWND::default()).unwrap();
    let r = rect(&app, &lib.join("a-folder"));
    down(&mut app, &lib.join("c-folder"));
    app.end_drag_at(r.left + 100.0, r.top + 1.0);
    assert_eq!(folders(&app), ["c-folder", "a-folder", "b-folder"]);
    let reopened = AppSettings::new(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))));
    assert_eq!(
        reopened.read(descriptor),
        SettingValue::Text("manual".into())
    );
    drop(app);
}

#[test]
fn fixed_sort_only_notifies_after_an_attempt_to_reorder() {
    let (_temp_dir, mut app, _root, lib) = fixture();
    let notices = app.notifications.view.history.entries.len();
    app.run_menu_action(MenuAction::SetSort("name".into()));
    app.load_chrome_settings();
    app.paint(HWND::default()).unwrap();
    assert_eq!(app.notifications.view.history.entries.len(), notices);
    let target = rect(&app, &lib.join("a-folder"));
    down(&mut app, &lib.join("c-folder"));
    assert_eq!(app.notifications.view.history.entries.len(), notices);
    app.end_drag_at(target.left + 100.0, target.top + 1.0);
    assert_eq!(folders(&app), ["a-folder", "b-folder", "c-folder"]);
    assert!(app.status_bar.toast.message.contains("切换为手动排序"));
    assert_eq!(app.notifications.view.history.entries.len(), notices + 1);
    drop(app);
}

fn add_mapped_folder(root: &Path, library: &Path, name: &str) -> PathBuf {
    let source = root.join(format!("external-{name}"));
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("kept.md"), "external source stays put").unwrap();
    mochi_core::mapped_folders::Service::new(root)
        .add(
            library,
            &source,
            name,
            mochi_core::mapped_folders::MappingRules::default(),
        )
        .unwrap();
    source
}

fn trim_fixture_for_mapped_drag(app: &mut App, library: &Path) {
    for i in 0..40 {
        let _ = std::fs::remove_file(library.join(format!("note-{i}.md")));
    }
    app.shell.refresh_tree();
    app.paint(HWND::default()).unwrap();
}

fn press_mapped(app: &mut App, path: &Path) -> (f32, f32) {
    let r = mapped_rect(app, path);
    let point = (r.left + 100.0, (r.top + r.bottom) / 2.0);
    app.on_click(point.0, point.1);
    assert!(app.side.tree_drag.as_ref().unwrap().source_is_mapped_folder);
    point
}

fn hold_mapped(app: &mut App) {
    app.side.tree_drag.as_mut().unwrap().pressed_at = std::time::Instant::now()
        - std::time::Duration::from_millis(u64::from(MAPPED_FOLDER_HOLD_MS) + 1);
    app.on_timer(HWND::default(), platform::TIMER_SIDEBAR_TREE_DRAG);
    assert!(app.side.tree_drag.as_ref().unwrap().active);
}

#[test]
fn mapped_folder_short_click_still_expands_the_external_tree() {
    let (_temp_dir, mut app, root, library) = fixture();
    trim_fixture_for_mapped_drag(&mut app, &library);
    let source = add_mapped_folder(&root, &library, "外部资料");
    app.shell.refresh_tree();
    app.paint(HWND::default()).unwrap();
    let point = press_mapped(&mut app, &source);
    // Model a short press even if the test thread is descheduled before release.
    app.side.tree_drag.as_mut().unwrap().pressed_at =
        std::time::Instant::now() + std::time::Duration::from_secs(60 * 60);
    assert!(app
        .take_timer_requests()
        .contains(&(platform::TIMER_SIDEBAR_TREE_DRAG, MAPPED_FOLDER_HOLD_MS)));
    app.end_drag_at(point.0, point.1);
    app.shell.wait_for_tree_loads();
    assert!(app
        .shell
        .rows()
        .iter()
        .any(|row| same_native_path(&row.path, &source) && row.expanded));
    assert!(app.shell.rows().iter().any(|row| row.name == "kept.md"));
    drop(app);
}

#[test]
fn mapped_folder_long_press_moves_mount_into_a_real_folder_without_moving_source() {
    let (_temp_dir, mut app, root, library) = fixture();
    trim_fixture_for_mapped_drag(&mut app, &library);
    let source = add_mapped_folder(&root, &library, "外部资料");
    let target = library.join("a-folder");
    app.shell.refresh_tree();
    app.paint(HWND::default()).unwrap();
    press_mapped(&mut app, &source);
    hold_mapped(&mut app);
    let target_rect = rect(&app, &target);
    let destination = (
        target_rect.left + 100.0,
        (target_rect.top + target_rect.bottom) / 2.0,
    );
    app.on_mouse_move(destination.0, destination.1);
    assert_eq!(
        app.side
            .tree_drag
            .as_ref()
            .unwrap()
            .drop
            .as_ref()
            .unwrap()
            .kind,
        SidebarTreeDropKind::Into
    );
    app.end_drag_at(destination.0, destination.1);

    let mounts = mochi_core::mapped_folders::Service::new(&root)
        .for_parent(&target)
        .unwrap();
    assert_eq!(mounts.len(), 1);
    assert!(same_native_path(Path::new(&mounts[0].source), &source));
    assert!(source.join("kept.md").is_file());
    app.shell.expand(&target);
    assert!(app
        .shell
        .rows()
        .iter()
        .any(|row| same_native_path(&row.path, &source) && row.is_mapped_folder));
    assert!(app
        .take_timer_requests()
        .iter()
        .all(|(id, _)| *id != platform::TIMER_SIDEBAR_TREE_DRAG));
    drop(app);
}

#[test]
fn mapped_folder_press_is_discarded_when_the_workspace_changes() {
    let (_temp_dir, mut app, root, library) = fixture();
    trim_fixture_for_mapped_drag(&mut app, &library);
    let source = add_mapped_folder(&root, &library, "外部资料");
    app.shell.refresh_tree();
    app.paint(HWND::default()).unwrap();
    let point = press_mapped(&mut app, &source);
    let other_dir = tempfile::tempdir().unwrap();
    let other = other_dir.path().to_path_buf();
    app.shell.open_workspace(&other, || {}).unwrap();
    app.end_drag_at(point.0, point.1);
    assert!(app.side.tree_drag.is_none());
    assert!(app.side.tree_drag_timer.is_none());
    assert!(mochi_core::mapped_folders::Service::new(&root)
        .for_parent(&library)
        .unwrap()
        .iter()
        .any(|folder| same_native_path(Path::new(&folder.source), &source)));
    drop(app);
}

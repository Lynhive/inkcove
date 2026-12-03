//! 编辑器内容滚动越过裁剪边界时的顶栏标签行点击路由测试。
use super::super::*;

fn fixture() -> (tempfile::TempDir, App, PathBuf) {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();

    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    let table_file = root.join("表格.md");
    let second_file = root.join("另一个文档.md");
    let tail = (0..80)
        .map(|index| format!("\n\n段落 {index}，用于提供足够的滚动范围。\n"))
        .collect::<String>();
    std::fs::write(
        &table_file,
        format!(
            "# 表格\n\n开头内容。\n\n| 名称 | 说明 |\n| --- | --- |\n| 项目 | 可编辑单元格 |\n{tail}"
        ),
    )
    .unwrap();
    std::fs::write(&second_file, "# 另一个文档\n\n正文。\n").unwrap();
    assert!(app.shell.open_file(&table_file));
    assert!(app.shell.open_file(&second_file));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.shell.select_tab(0);
    app.sync_state();
    app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    (root_dir, app, root)
}

fn tab_geometry(app: &mut App) -> (Rect, Vec<tab_bar::TabRect>) {
    let chrome = app.build_chrome();
    let bar = chrome.tree.rect(chrome.tab_bar);
    let tabs = app.tab_projection();
    let layout = tab_bar::layout_with_fixed_width(
        tab_bar::tabs_content_area(bar),
        &tabs,
        app.state.compact_tab_bar,
        app.tab_fixed_width(),
    );
    (bar, layout)
}

fn place_a_table_cell_over_the_tab_row(app: &mut App, target: (f32, f32)) {
    let source = app
        .shell
        .active()
        .and_then(|tab| tab.buffer())
        .unwrap()
        .text()
        .to_owned();
    let cell = app
        .doc
        .table_cells(app.editor_area, &source, app.shell.active_scroll())
        .into_iter()
        .find(|cell| {
            !cell.header
                && cell.rect.left <= target.0
                && target.0 < cell.rect.right
                && app
                    .editor_area
                    .contains(target.0, (cell.rect.top + cell.rect.bottom) * 0.5)
        })
        .expect("a visible table cell overlaps the tab-row target horizontally");

    let cell_point = (
        (cell.rect.left + cell.rect.right) * 0.5,
        (cell.rect.top + cell.rect.bottom) * 0.5,
    );
    app.on_mouse_move(cell_point.0, cell_point.1);
    app.on_click(cell_point.0, cell_point.1);
    app.end_drag_at(cell_point.0, cell_point.1);
    assert!(
        app.table_editing.is_some(),
        "the table cell took real App focus"
    );

    let editing_cell = app.table_editing.as_ref().unwrap().cell.rect;
    let scroll = (editing_cell.top + editing_cell.bottom) * 0.5 - target.1;
    app.shell.set_active_scroll(scroll);
    app.paint(HWND::default()).unwrap();
    let scrolled_cell = app.table_editing.as_ref().unwrap().cell.rect;
    assert!(scrolled_cell.contains(target.0, target.1));
    assert!(!app.editor_area.contains(target.0, target.1));
}

#[test]
fn a_scrolled_table_cell_clipped_by_the_editor_cannot_eat_a_tab_click() {
    let (_temp_dir, mut app, _root) = fixture();
    let (bar, tabs) = tab_geometry(&mut app);
    let target = (
        (tabs[1].rect.left + tabs[1].rect.right) * 0.5,
        (bar.top + bar.bottom) * 0.5,
    );
    assert_eq!(
        app.build_chrome().hit(target.0, target.1),
        Some(NodeKey::TabBar)
    );
    place_a_table_cell_over_the_tab_row(&mut app, target);
    assert_eq!(app.shell.active_tab(), Some(0));

    app.on_mouse_move(target.0, target.1);
    app.on_click(target.0, target.1);

    assert_eq!(
        app.shell.active_tab(),
        Some(1),
        "the visible tab receives the App click despite an editor cell's unclipped rect crossing it"
    );
    assert!(app.table_editing.is_none());
    drop(app);
}

#[test]
fn a_scrolled_table_cell_cannot_capture_an_empty_tab_row_gap() {
    let (_temp_dir, mut app, _root) = fixture();
    // A wider editor gives the empty strip between the second tab and the
    // fixed controls enough room to overlap the table's second cell.
    app.renderer.prepare_snapshot(1800, 850, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    let (bar, tabs) = tab_geometry(&mut app);
    let gap_left = tabs[1].rect.right;
    let gap_right = tab_bar::new_tab_button_rect(bar).left;
    assert!(
        gap_right > gap_left + 8.0,
        "the test needs a visible blank gap"
    );
    let source = app
        .shell
        .active()
        .and_then(|tab| tab.buffer())
        .unwrap()
        .text()
        .to_owned();
    let overlap = app
        .doc
        .table_cells(app.editor_area, &source, app.shell.active_scroll())
        .into_iter()
        .filter(|cell| !cell.header)
        .find_map(|cell| {
            let left = gap_left.max(cell.rect.left);
            let right = gap_right.min(cell.rect.right);
            let x = (left + right) * 0.5;
            let y = (cell.rect.top + cell.rect.bottom) * 0.5;
            (right > left && app.editor_area.contains(x, y)).then_some((x, y))
        })
        .expect("a visible data cell overlaps an empty part of the tab row");
    let target = (overlap.0, (bar.top + bar.bottom) * 0.5);
    assert!(target.0 > gap_left && target.0 < gap_right);
    assert_eq!(
        app.build_chrome().hit(target.0, target.1),
        Some(NodeKey::TabBar)
    );
    place_a_table_cell_over_the_tab_row(&mut app, target);

    app.on_mouse_move(target.0, target.1);
    app.on_click(target.0, target.1);

    assert_eq!(app.shell.active_tab(), Some(0));
    assert!(
        app.table_editing.is_none(),
        "the clipped cell must not consume a click in an empty tab-row area"
    );
    assert_ne!(app.focus, Focus::TableCell);
    drop(app);
}

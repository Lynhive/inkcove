use super::*;
use crate::workspace_layout::{PaneId, SplitDirection};

struct TempRoot(tempfile::TempDir);

impl std::ops::Deref for TempRoot {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        self.0.path()
    }
}

fn temp_root() -> TempRoot {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    std::fs::write(
        root.join("note.md"),
        "# 独立大纲\n\n正文。\n\n## 第二节\n\n正文内容。\n",
    )
    .unwrap();
    TempRoot(root_dir)
}

fn open_fixture(root: &Path) -> App {
    let mut app = open_app(root);
    app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    app
}

fn open_app(root: &Path) -> App {
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.settings.set("app.outline.placement", "editor-right");
    app.settings.set("app.outline.visible", "true");
    app.shell.attach_test_workspace(root).unwrap();
    assert!(app.shell.open_file(&root.join("note.md")));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app
}

fn focus_and_paint(app: &mut App, pane: PaneId) {
    assert!(app.focus_workspace_pane(pane));
    app.paint(HWND::default()).unwrap();
}

fn click_toggle(app: &mut App, rect: Rect) {
    assert!(
        !rect.is_empty(),
        "every document pane must retain an outline toggle"
    );
    app.on_click(
        (rect.left + rect.right) * 0.5,
        (rect.top + rect.bottom) * 0.5,
    );
    app.end_drag();
    app.paint(HWND::default()).unwrap();
}

#[test]
fn narrow_panes_can_open_and_close_their_own_outline_through_inactive_pane_clicks() {
    let root = temp_root();
    let mut app = open_fixture(&root);
    let left = app.split.layout.focused_pane;
    let tab = app.shell.active_tab_id();
    assert!(app.split_workspace(SplitDirection::Right, tab));
    let right = app.split.layout.focused_pane;
    app.paint(HWND::default()).unwrap();
    assert!(
        app.outline.viewport.area.is_empty(),
        "narrow panes start compact"
    );
    let right_toggle = app.outline.viewport.toggle;
    focus_and_paint(&mut app, left);
    assert!(app.outline.viewport.area.is_empty());
    let left_toggle = app.outline.viewport.toggle;

    click_toggle(&mut app, right_toggle);
    assert_eq!(app.split.layout.focused_pane, right);
    assert!(!app.outline.viewport.area.is_empty());
    assert_eq!(app.outline.viewport.visible, Some(true));
    let right_close = app.outline.viewport.toggle;
    assert_eq!(app.split.panes[&left].outline.visible, None);
    let descriptor = app_settings::descriptor("outline.visible").unwrap();
    assert_eq!(app.app_settings.read(descriptor), SettingValue::Bool(true));

    click_toggle(&mut app, left_toggle);
    assert_eq!(app.split.layout.focused_pane, left);
    assert!(!app.outline.viewport.area.is_empty());
    click_toggle(&mut app, right_close);
    assert_eq!(app.split.layout.focused_pane, right);
    assert!(app.outline.viewport.area.is_empty());
    focus_and_paint(&mut app, left);
    assert!(
        !app.outline.viewport.area.is_empty(),
        "background painting must preserve the other pane's outline"
    );

    if let Some(directory) = std::env::var_os("MOCHI_PANE_OUTLINE_PREVIEW_DIR") {
        let directory = PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        let snapshot = app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        app.renderer
            .save_snapshot(&snapshot, &directory.join("independent-outline-light.png"))
            .unwrap();
        app.state.dark = true;
        app.paint(HWND::default()).unwrap();
        app.renderer
            .save_snapshot(&snapshot, &directory.join("independent-outline-dark.png"))
            .unwrap();
    }

    app.renderer.prepare_snapshot(2400, 850, 96.0).unwrap();
    focus_and_paint(&mut app, right);
    assert!(
        app.outline.viewport.area.is_empty(),
        "widening a pane must preserve an explicit collapse"
    );
    focus_and_paint(&mut app, left);
    assert!(!app.outline.viewport.area.is_empty());
    assert_eq!(
        app.shell.active_tab_id(),
        tab,
        "both panes still reference the same document"
    );
    assert!(app.close_split_view());
    assert_eq!(app.split.layout.focused_pane, right);
    app.paint(HWND::default()).unwrap();
    assert!(
        app.outline.viewport.area.is_empty(),
        "closing another pane must retain this pane's choice"
    );
    assert_eq!(app.outline.viewport.visible, Some(false));
    assert!(app.split_workspace(SplitDirection::Right, tab));
    assert_eq!(
        app.outline.viewport.visible, None,
        "new panes begin with the default, not a linked override"
    );
    assert_eq!(app.split.panes[&right].outline.visible, Some(false));
}

#[test]
fn outline_overrides_restore_per_pane_and_old_layouts_keep_the_default() {
    let root = temp_root();
    let mut app = open_fixture(&root);
    let left = app.split.layout.focused_pane;
    let tab = app.shell.active_tab_id();
    assert!(app.split_workspace(SplitDirection::Right, tab));
    let right = app.split.layout.focused_pane;
    app.paint(HWND::default()).unwrap();
    app.toggle_file_area_outline(); // Explicitly open the narrow right pane.
    app.toggle_file_area_outline(); // Rapid repeated actions need no intervening frame.
    assert_eq!(app.outline.viewport.visible, Some(false));
    focus_and_paint(&mut app, left);
    app.toggle_file_area_outline();
    assert_eq!(app.outline.viewport.visible, Some(true));
    app.persist_workspace_layout();
    drop(app);

    let mut restored = open_app(&root);
    restored.restore_workspace_layout();
    restored.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
    focus_and_paint(&mut restored, right);
    assert_eq!(restored.outline.viewport.visible, Some(false));
    assert!(restored.outline.viewport.area.is_empty());
    focus_and_paint(&mut restored, left);
    assert_eq!(restored.outline.viewport.visible, Some(true));
    assert!(!restored.outline.viewport.area.is_empty());
    let snapshot = root.join(".mochi/workspace-layout.json");
    let mut legacy: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&snapshot).unwrap()).unwrap();
    for pane in legacy["panes"].as_array_mut().unwrap() {
        pane.as_object_mut().unwrap().remove("outline_visible");
    }
    drop(restored);
    std::fs::write(&snapshot, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let mut legacy_app = open_app(&root);
    legacy_app.restore_workspace_layout();
    assert_eq!(legacy_app.split.layout.pane_ids().len(), 2);
    assert!(legacy_app
        .split
        .panes
        .values()
        .all(|pane| pane.outline.visible.is_none()));
    assert!(legacy_app.outline_visible_in_file_area());
    legacy_app.outline.viewport.visible = Some(false);
    legacy_app.clear_split_state();
    assert_eq!(legacy_app.outline.viewport.visible, None);
}

#[test]
fn single_pane_settings_changes_and_reload_work_without_resetting_multiple_panes() {
    let root = temp_root();
    let mut app = open_fixture(&root);
    let descriptor = app_settings::descriptor("outline.visible").unwrap();
    app.toggle_file_area_outline();
    assert_eq!(app.outline.viewport.visible, Some(false));
    app.app_settings
        .write(descriptor, &SettingValue::Bool(true));
    app.apply_setting_side_effects("outline.visible");
    app.paint(HWND::default()).unwrap();
    assert!(!app.outline.viewport.area.is_empty());
    app.settings.flush().unwrap();
    let external = SettingsService::new(Some(root.join("settings.json")));
    external.set("app.outline.visible", "false");
    external.flush().unwrap();
    // Another settings read may refresh the shared cache before the window's
    // activation handler runs. Compare against the last applied default.
    app.settings.reload().unwrap();
    assert_eq!(
        app.settings.get("app.outline.visible").as_deref(),
        Some("false")
    );
    assert!(app.refresh_shared_settings());
    app.paint(HWND::default()).unwrap();
    assert_eq!(app.outline.viewport.visible, Some(false));
    assert!(app.outline.viewport.area.is_empty());

    let left = app.split.layout.focused_pane;
    let tab = app.shell.active_tab_id();
    assert!(app.split_workspace(SplitDirection::Right, tab));
    app.paint(HWND::default()).unwrap();
    app.toggle_file_area_outline();
    assert_eq!(app.outline.viewport.visible, Some(true));
    app.app_settings
        .write(descriptor, &SettingValue::Bool(true));
    app.apply_setting_side_effects("outline.visible");
    assert_eq!(app.outline.viewport.visible, Some(true));
    focus_and_paint(&mut app, left);
    assert_eq!(app.outline.viewport.visible, Some(false));
    assert!(app.outline.viewport.area.is_empty());
}

#[test]
fn file_area_outline_has_no_local_graph_and_aligns_paint_hover_and_click_exactly() {
    let root = temp_root();
    let mut app = open_fixture(&root);
    let long_doc = (1..=18)
        .map(|idx| format!("## 章节 {idx}\n\n这是第 {idx} 节的正文内容。\n\n\n\n"))
        .collect::<String>();
    let note_path = root.join("long.md");
    std::fs::write(&note_path, &long_doc).unwrap();
    assert!(app.shell.open_file(&note_path));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.renderer.prepare_snapshot(1280, 900, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();

    assert!(!app.outline.viewport.area.is_empty());
    assert!(
        !app.list.cmds().iter().any(|cmd| matches!(
            cmd,
            crate::ui::draw::DrawCmd::Text { text, .. } if text.contains("局部关系图谱")
        )),
        "local_graph must be completely removed from outline"
    );

    // Painted Y of "章节 5" must match outline::hover_rect and outline::hit at that exact Y
    let row5_text_rect = app
        .list
        .cmds()
        .iter()
        .find_map(|cmd| match cmd {
            crate::ui::draw::DrawCmd::Text { rect, text, .. }
                if text == "章节 5" && app.outline.viewport.area.contains(rect.left, rect.top) =>
            {
                Some(*rect)
            }
            _ => None,
        })
        .expect("章节 5 painted inside outline_area");

    let probe_x = (app.outline.viewport.area.left + app.outline.viewport.area.right) * 0.5;
    let probe_y = (row5_text_rect.top + row5_text_rect.bottom) * 0.5;
    assert_eq!(
        outline::hit(
            app.outline.viewport.area,
            app.doc.headings().len(),
            app.outline.viewport.scroll,
            probe_x,
            probe_y
        ),
        Some(4)
    );
    let hover = outline::hover_rect(
        app.outline.viewport.area,
        app.doc.headings().len(),
        app.outline.viewport.scroll,
        probe_x,
        probe_y,
    )
    .expect("hover_rect matches painted row");
    assert_eq!(hover.top, row5_text_rect.top);
    assert_eq!(hover.bottom, row5_text_rect.bottom);

    app.on_click(probe_x, probe_y);
    app.end_drag();
    app.paint(HWND::default()).unwrap();
    assert_eq!(app.doc.active_heading(app.shell.active_scroll()), Some(4));
}

use super::*;

struct Fixture {
    app: App,
    root: PathBuf,
    _root_dir: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        for name in ["a.md", "b.md", "c.md"] {
            std::fs::write(
                root.join(name),
                format!(
                    "# {name}\n\n{}",
                    "A paragraph with enough lines.\n\n".repeat(60)
                ),
            )
            .unwrap();
        }
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.settings.set("app.tabs.openFileBehavior", "new-tab");
        app.load_chrome_settings();
        app.shell.open_workspace(&root, || {}).unwrap();
        assert!(app.shell.open_file_with_mode(&root.join("a.md"), true));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1600, 1000, 96.0).unwrap();
        Self {
            app,
            root,
            _root_dir: root_dir,
        }
    }
    fn paint(&mut self) {
        self.app.paint(HWND::default()).unwrap();
    }
}
#[test]
fn split_document_keeps_progress_drag_and_task_checkbox_click_across_repaints() {
    use crate::ui::{document_progress, draw::DrawCmd};
    use windows::Win32::UI::WindowsAndMessaging::{IDC_HAND, IDC_IBEAM};

    let mut fixture = Fixture::new();
    let buffer = fixture.app.shell.active_buffer_mut().unwrap();
    let progress = document_progress::markdown(0);
    buffer.replace_range(
        0..buffer.text().len(),
        &format!("Reading {progress}\n\n- [ ] Finish the task"),
    );
    let tab = fixture.app.shell.active_tab_id();
    assert!(fixture.app.split_workspace(SplitDirection::Right, tab));
    fixture.paint();

    let find_text = |app: &App, label: &str| {
        app.list
            .cmds()
            .iter()
            .find_map(|cmd| match cmd {
                DrawCmd::Text { rect, text, .. }
                    if text == label && app.editor_area.contains(rect.left, rect.top) =>
                {
                    Some(*rect)
                }
                _ => None,
            })
            .unwrap()
    };
    let slider = find_text(&fixture.app, "0%");
    let track = document_progress::track(slider);
    let y = (track.top + track.bottom) / 2.0;
    fixture.app.on_click(track.left + 2.0, y);
    fixture.paint();
    assert!(fixture.app.is_dragging());
    fixture.app.on_mouse_move(track.right - 1.0, y);
    fixture.paint();
    find_text(&fixture.app, "100%");
    fixture.app.end_drag_at(track.right - 1.0, y);
    fixture.paint();

    let task = find_text(&fixture.app, "Finish the task");
    let x = task.left + 1.0;
    let y = (task.top + task.bottom) / 2.0;
    assert_eq!(fixture.app.cursor_for(x, y), Some(IDC_IBEAM));
    assert_eq!(
        fixture.app.cursor_for(task.right + 10.0, y),
        Some(IDC_IBEAM)
    );
    fixture.app.on_click(x, y);
    fixture.paint();
    fixture.app.on_mouse_move(task.right - 1.0, y);
    fixture.app.end_drag_at(task.right - 1.0, y);
    assert!(fixture
        .app
        .shell
        .active_buffer_mut()
        .unwrap()
        .has_selection());
    // 点击任务行右侧空白不应切换勾选状态
    fixture.app.on_click(task.right + 10.0, y);
    fixture.paint();
    fixture.app.end_drag_at(task.right + 10.0, y);
    assert!(fixture
        .app
        .shell
        .active_buffer_mut()
        .unwrap()
        .text()
        .contains("- [ ] Finish the task"));

    // 悬停并点击勾选框本身：指针变为手型，且切换完成态
    let checkbox_x =
        fixture.app.editor_area.left + crate::ui::editor_preferences::current().padding_left + 8.0;
    assert_eq!(fixture.app.cursor_for(checkbox_x, y), Some(IDC_HAND));
    fixture.app.on_click(checkbox_x, y);
    fixture.paint();
    fixture.app.on_autosave_timer();
    let saved = std::fs::read_to_string(fixture.root.join("a.md")).unwrap();
    assert!(saved.contains(&document_progress::markdown(100)));
    assert!(saved.contains("- [x] Finish the task"));
}

#[test]
fn split_pane_header_highlights_active_tab_and_dims_inactive_tabs() {
    use crate::ui::draw::DrawCmd;

    let mut f = Fixture::new();
    let first = f.app.shell.active_tab_id().unwrap();
    assert!(f.app.split_workspace(SplitDirection::Right, Some(first)));
    assert!(f.app.open_file_from_ui(&f.root.join("b.md")));
    f.app.sync_state();
    let second = f.app.shell.active_tab_id().unwrap();
    let pane = f.app.split.layout.focused_pane;
    f.paint();

    let p = theme::configured_palette(f.app.state.dark);
    let (_, _, first_rect, _) = f
        .app
        .split
        .tabs
        .iter()
        .copied()
        .find(|&(owner, id, _, _)| owner == pane && id == first)
        .unwrap();
    let (_, _, second_rect, _) = f
        .app
        .split
        .tabs
        .iter()
        .copied()
        .find(|&(owner, id, _, _)| owner == pane && id == second)
        .unwrap();

    // 选中标签有突出的卡片底色与强调色指示条；未选中标签没有卡片底色且标题使用弱化色
    assert!(f.app.list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::RoundedRect { rect, color, .. }
            if rect.intersect(&second_rect) == second_rect && *color == p.surface_elevated
    )));
    assert!(f.app.list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::RoundedRect { rect, color, .. }
            if rect.left >= second_rect.left
                && rect.right <= second_rect.right
                && rect.top >= second_rect.top
                && rect.bottom <= second_rect.bottom
                && *color == p.accent
    )));
    assert!(!f.app.list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::RoundedRect { rect, color, .. }
            if !rect.intersect(&first_rect).is_empty() && *color == p.surface_elevated
    )));
    assert!(f.app.list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Text { rect, color, .. }
            if !rect.intersect(&first_rect).is_empty() && *color == p.muted
    )));
    assert!(f.app.list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Text { rect, color, .. }
            if !rect.intersect(&second_rect).is_empty() && *color == p.foreground
    )));
}

#[test]
fn narrow_pane_reveals_new_active_tab_without_overriding_manual_header_scroll() {
    let mut f = Fixture::new();
    f.app.renderer.prepare_snapshot(960, 800, 96.0).unwrap();
    let tab = f.app.shell.active_tab_id().unwrap();
    f.app.split_workspace(SplitDirection::Right, Some(tab));
    for name in ["b.md", "c.md"] {
        assert!(f.app.shell.open_file_with_mode(&f.root.join(name), true));
        f.app.sync_state();
    }
    f.paint();
    let pane = f.app.split.layout.focused_pane;
    let active = f.app.shell.active_tab_id().unwrap();
    let selected = f
        .app
        .split
        .tabs
        .iter()
        .find(|(p, t, _, _)| *p == pane && *t == active)
        .unwrap();
    assert!(selected.2.width() >= 62.0);
    assert!(!selected.3.is_empty());
    assert!(f.app.split.tab_scroll[&pane] > 0.0);
    let header = f
        .app
        .split
        .headers
        .iter()
        .find(|(p, _)| *p == pane)
        .unwrap()
        .1;
    assert!(f
        .app
        .workspace_header_wheel(header.left + 10.0, header.top + 10.0, 1000.0));
    f.paint();
    assert_eq!(f.app.split.tab_scroll[&pane], 0.0);
    f.app.select_workspace_tab(pane, tab);
    f.paint();
    f.app.select_workspace_tab(pane, active);
    f.paint();
    assert!(f.app.split.tab_scroll[&pane] > 0.0);
}

#[test]
fn floating_ai_receives_pointer_before_the_inactive_pane_beneath_it() {
    let mut f = Fixture::new();
    let left = f.app.split.layout.focused_pane;
    let tab = f.app.shell.active_tab_id().unwrap();
    f.app.split_workspace(SplitDirection::Right, Some(tab));
    let focus = f.app.split.layout.focused_pane;
    f.paint();
    let area = f
        .app
        .split
        .geometry
        .panes
        .iter()
        .find(|p| p.pane == left)
        .unwrap()
        .rect;
    f.app.ai.float = Some(AiFloat {
        x: area.x,
        y: area.y,
        w: 340.0,
        h: 460.0,
        drag: None,
    });
    f.paint();
    f.app.on_click(area.x + 10.0, area.y + 12.0);
    assert_eq!(f.app.split.layout.focused_pane, focus);
    assert!(f.app.ai.float.unwrap().drag.is_some());
    assert!(!f.app.workspace_wheel(area.x + 10.0, area.y + 12.0, -120));
}

#[test]
fn clicking_background_ai_input_routes_typing_without_editing_the_note() {
    let mut f = Fixture::new();
    let left = f.app.split.layout.focused_pane;
    let tab = f.app.shell.active_tab_id().unwrap();
    let before = f
        .app
        .shell
        .active()
        .unwrap()
        .buffer()
        .unwrap()
        .text()
        .to_owned();
    f.app.split_workspace(SplitDirection::Right, Some(tab));
    f.app.split_workspace(SplitDirection::Down, Some(AI_TAB));
    let ai = f.app.split.layout.focused_pane;
    f.paint();
    f.app.focus_workspace_pane(left);
    f.paint();
    let input = f.app.split.panes[&ai]
        .ai
        .rect_of(assistant::Hit::Input)
        .unwrap();
    f.app.on_click(input.left + 20.0, input.top + 12.0);
    assert_eq!(f.app.split.layout.focused_pane, ai);
    assert_eq!(f.app.focus, Focus::AiInput);
    assert!(f.app.on_char('问'));
    assert_eq!(f.app.ai.panel.input.text(), "问");
    let index = f.app.shell.tab_index_by_id(tab).unwrap();
    assert_eq!(f.app.shell.tabs()[index].buffer().unwrap().text(), before);
}

#[test]
fn nested_panes_keep_one_buffer_independent_selection_and_undo() {
    let mut f = Fixture::new();
    let left = f.app.split.layout.focused_pane;
    let tab = f.app.shell.active_tab_id().unwrap();
    f.app
        .shell
        .active_buffer_mut()
        .unwrap()
        .set_cursor(3, false);
    f.app.shell.set_active_scroll(80.0);
    assert!(f.app.split_workspace(SplitDirection::Right, Some(tab)));
    let right = f.app.split.layout.focused_pane;
    f.app
        .shell
        .active_buffer_mut()
        .unwrap()
        .set_cursor(10, false);
    f.app.shell.active_buffer_mut().unwrap().insert("SHARED");
    f.app.shell.set_active_scroll(160.0);
    assert!(f.app.focus_workspace_pane(left));
    assert_eq!(f.app.shell.active().unwrap().buffer().unwrap().cursor(), 3);
    assert_eq!(f.app.shell.active_scroll(), 80.0);
    assert!(f
        .app
        .shell
        .active()
        .unwrap()
        .buffer()
        .unwrap()
        .text()
        .contains("SHARED"));
    f.app.shell.active_buffer_mut().unwrap().undo();
    assert!(f.app.focus_workspace_pane(right));
    assert_eq!(f.app.shell.active_scroll(), 160.0);
    assert!(!f
        .app
        .shell
        .active()
        .unwrap()
        .buffer()
        .unwrap()
        .text()
        .contains("SHARED"));
    f.app.split_workspace_ai();
    f.paint();
    let g = &f.app.split.geometry;
    assert_eq!(g.panes.len(), 3);
    assert_eq!(g.dividers.len(), 2);
    assert!(g.dividers.iter().any(|d| d.axis == Axis::Vertical));
    assert!(g.dividers.iter().any(|d| d.axis == Axis::Horizontal));
    assert_eq!(f.app.shell.tabs().iter().filter(|t| t.id == tab).count(), 1);
    assert_eq!(f.app.state.view, WorkspaceView::MochiAi);
    assert!(f.app.focus_workspace_pane(left));
    f.paint();
    assert_eq!(f.app.shell.active_tab_id(), Some(tab));
    assert_eq!(f.app.split.layout.pane_ids().len(), 3);
}

#[test]
fn painting_background_panes_preserves_typing_undo_and_focus() {
    let mut f = Fixture::new();
    let tab = f.app.shell.active_tab_id();
    f.app.split_workspace(SplitDirection::Right, tab);
    let focus = f.app.split.layout.focused_pane;
    f.app.focus = Focus::Main;
    f.app.editor_engaged = true;
    f.app
        .shell
        .active_buffer_mut()
        .unwrap()
        .set_cursor(0, false);
    // Rendering cost must not count as a deliberate pause between keystrokes.
    f.app
        .shell
        .active_buffer_mut()
        .unwrap()
        .freeze_undo_coalesce_clock();
    f.app.shell.active_buffer_mut().unwrap().insert("x");
    f.paint();
    f.app.shell.active_buffer_mut().unwrap().insert("y");
    f.paint();
    let b = f.app.shell.active_buffer_mut().unwrap();
    b.undo();
    assert!(
        !b.text().starts_with('x'),
        "background painting must not break a typing undo group"
    );
    assert_eq!(f.app.split.layout.focused_pane, focus);
    assert_eq!(f.app.shell.active_tab_id(), tab);
    assert_eq!(f.app.focus, Focus::Main);
}

#[test]
fn nested_layout_restore_remaps_tab_ids_and_missing_files_keep_panes() {
    let mut f = Fixture::new();
    let first_tab = f.app.shell.active_tab_id().unwrap();
    f.app
        .split_workspace(SplitDirection::Right, Some(first_tab));
    assert!(f.app.open_file_from_ui(&f.root.join("b.md")));
    f.app.sync_state();
    let note = f.app.split.layout.focused_pane;
    f.app.shell.set_active_scroll(124.0);
    f.app.split_workspace_ai();
    f.app.persist_workspace_layout();
    let shape = f.app.split.layout.pane_ids();
    let mut restored = App::with_settings(Arc::new(SettingsService::new(Some(
        f.root.join("restored-settings.json"),
    ))))
    .unwrap();
    restored.shell.open_workspace(&f.root, || {}).unwrap();
    restored.restore_workspace_layout();
    assert_eq!(restored.split.layout.pane_ids(), shape);
    assert_eq!(restored.state.view, WorkspaceView::MochiAi);
    assert!(restored.focus_workspace_pane(note));
    assert_eq!(restored.active_file_path(), Some(f.root.join("b.md")));
    assert_eq!(restored.shell.active_scroll(), 124.0);
    assert_ne!(restored.shell.active_tab_id(), Some(first_tab));
    std::fs::remove_file(f.root.join("b.md")).unwrap();
    let mut missing = App::with_settings(Arc::new(SettingsService::new(Some(
        f.root.join("missing-settings.json"),
    ))))
    .unwrap();
    missing.shell.open_workspace(&f.root, || {}).unwrap();
    missing.restore_workspace_layout();
    assert_eq!(missing.split.layout.pane_ids(), shape);
    assert!(missing.split.layout.validate().is_ok());
}

#[test]
fn closing_pane_collapses_tree_and_retains_dirty_tabs() {
    let mut f = Fixture::new();
    f.app
        .split_workspace(SplitDirection::Right, f.app.shell.active_tab_id());
    assert!(f.app.open_file_from_ui(&f.root.join("b.md")));
    f.app.sync_state();
    let b = f.app.shell.active_tab_id().unwrap();
    f.app.shell.active_buffer_mut().unwrap().insert("UNSAVED");
    f.app.split_workspace(SplitDirection::Down, Some(b));
    assert!(f.app.close_split_view());
    assert_eq!(f.app.split.layout.pane_ids().len(), 2);
    assert!(f.app.close_split_view());
    assert_eq!(f.app.split.layout.pane_ids().len(), 1);
    let i = f.app.shell.tab_index_by_id(b).unwrap();
    assert!(f.app.shell.tabs()[i].dirty());
    assert!(f.app.split.layout.panes()[0].tabs().contains(&b));
    assert!(!std::fs::read_to_string(f.root.join("b.md"))
        .unwrap()
        .contains("UNSAVED"));
}

#[test]
fn pdf_zoom_and_scroll_belong_to_each_pane() {
    let mut f = Fixture::new();
    let path = f.root.join("reference.pdf");
    std::fs::write(&path, b"%PDF-1.4\n").unwrap();
    assert!(f.app.shell.open_file_with_mode(&path, true));
    f.app.sync_state();
    let left = f.app.split.layout.focused_pane;
    if let Some(viewer::Content::Pdf(s)) = f.app.viewer_content_mut() {
        s.zoom = 1.5;
        s.scroll = 80.0;
    }
    f.app
        .split_workspace(SplitDirection::Right, f.app.shell.active_tab_id());
    if let Some(viewer::Content::Pdf(s)) = f.app.viewer_content_mut() {
        s.zoom = 2.0;
        s.scroll = 160.0;
    }
    assert!(f.app.focus_workspace_pane(left));
    let Some((_, viewer::Content::Pdf(s))) = f.app.viewer_tab() else {
        panic!("PDF pane missing");
    };
    assert_eq!((s.zoom, s.scroll), (1.5, 80.0));
}

#[test]
fn divider_drag_uses_axis_and_keyboard_cycles_the_nested_tree() {
    let mut f = Fixture::new();
    f.app
        .split_workspace(SplitDirection::Right, f.app.shell.active_tab_id());
    f.app
        .split_workspace(SplitDirection::Down, f.app.shell.active_tab_id());
    f.paint();
    for axis in [Axis::Horizontal, Axis::Vertical] {
        let divider = f
            .app
            .split
            .geometry
            .dividers
            .iter()
            .find(|d| d.axis == axis)
            .copied()
            .unwrap();
        let r = rect(divider.rect);
        f.app
            .on_click((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        assert_eq!(f.app.drag.unwrap().target, DragTarget::Split);
        let parent = rect(divider.parent_rect);
        let (x, y) = if axis == Axis::Horizontal {
            (parent.left + parent.width() * 0.6, r.top + 30.0)
        } else {
            (r.left + 30.0, parent.top + parent.height() * 0.6)
        };
        f.app.on_mouse_move(x, y);
        f.app.end_drag_at(x, y);
        f.paint();
        let moved = f
            .app
            .split
            .geometry
            .dividers
            .iter()
            .find(|d| d.id == divider.id)
            .unwrap();
        assert!(moved.ratio > 0.51);
    }
    let start = f.app.split.layout.focused_pane;
    for _ in 0..3 {
        assert!(f
            .app
            .on_accelerator(HWND::default(), 0x75, false, false, false));
    }
    assert_eq!(f.app.split.layout.focused_pane, start);
}

#[test]
fn tab_drag_transfers_shared_reference_and_mouse_up_can_cross_threshold() {
    let mut f = Fixture::new();
    let tab = f.app.shell.active_tab_id().unwrap();
    let left = f.app.split.layout.focused_pane;
    f.app.split_workspace(SplitDirection::Right, Some(tab));
    let right = f.app.split.layout.focused_pane;
    f.paint();
    let r = f
        .app
        .split
        .tabs
        .iter()
        .find(|(p, t, _, _)| *p == right && *t == tab)
        .unwrap()
        .2;
    f.app.on_click(r.left + 16.0, r.top + 10.0);
    let target = rect(
        f.app
            .split
            .geometry
            .panes
            .iter()
            .find(|g| g.pane == left)
            .unwrap()
            .rect,
    );
    // No WM_MOUSEMOVE: release itself must finish the drag at the actual point.
    f.app.end_drag_at(
        (target.left + target.right) / 2.0,
        (target.top + target.bottom) / 2.0,
    );
    assert_eq!(f.app.split.layout.focused_pane, left);
    assert!(!f
        .app
        .split
        .layout
        .pane(right)
        .unwrap()
        .tabs()
        .contains(&tab));
    assert_eq!(f.app.split.layout.tab_ref_count(tab), 1);
    assert!(f.app.shell.tab_index_by_id(tab).is_some());
}

#[test]
fn closing_a_shared_view_does_not_save_or_drop_the_dirty_buffer() {
    let mut f = Fixture::new();
    let tab = f.app.shell.active_tab_id().unwrap();
    f.app.split_workspace(SplitDirection::Right, Some(tab));
    let pane = f.app.split.layout.focused_pane;
    f.app.shell.active_buffer_mut().unwrap().insert("DIRTY");
    assert!(f.app.close_workspace_tab(pane, tab));
    assert_eq!(f.app.split.layout.tab_ref_count(tab), 1);
    let i = f.app.shell.tab_index_by_id(tab).unwrap();
    assert!(f.app.shell.tabs()[i].dirty());
    assert!(!std::fs::read_to_string(f.root.join("a.md"))
        .unwrap()
        .starts_with("DIRTY"));
}

#[test]
fn malformed_snapshot_is_preserved_and_next_save_recovers() {
    let mut f = Fixture::new();
    let file = f.root.join(".mochi/workspace-layout.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{broken workspace state").unwrap();
    f.app.restore_workspace_layout();
    assert_eq!(f.app.split.layout.pane_ids().len(), 1);
    let backups: Vec<_> = std::fs::read_dir(file.parent().unwrap())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("workspace-layout.invalid-")
        })
        .collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(
        std::fs::read_to_string(backups[0].path()).unwrap(),
        "{broken workspace state"
    );
    f.app.persist_workspace_layout();
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert_eq!(saved["version"], 1);
}

#[test]
fn background_wheel_keeps_focused_selection_and_scroll() {
    let mut f = Fixture::new();
    let tab = f.app.shell.active_tab_id().unwrap();
    let left = f.app.split.layout.focused_pane;
    f.app.split_workspace(SplitDirection::Right, Some(tab));
    let right = f.app.split.layout.focused_pane;
    f.app
        .shell
        .active_buffer_mut()
        .unwrap()
        .set_cursor(12, false);
    f.paint();
    let before = f.app.shell.active_scroll();
    let area = f.app.split.panes[&left].area;
    f.app.on_wheel(area.left + 48.0, area.top + 80.0, -120);
    assert_eq!(f.app.split.layout.focused_pane, right);
    assert_eq!(f.app.shell.active_scroll(), before);
    assert_eq!(f.app.shell.active().unwrap().buffer().unwrap().cursor(), 12);
    assert!(f.app.split.panes[&left].scroll > 0.0);
}

#[test]
fn closing_an_inactive_tab_keeps_the_active_pane_editor_context() {
    let mut f = Fixture::new();
    let first = f.app.shell.active_tab_id().unwrap();
    f.app.split_workspace(SplitDirection::Right, Some(first));
    assert!(f.app.open_file_from_ui(&f.root.join("b.md")));
    f.app.sync_state();
    let second = f.app.shell.active_tab_id().unwrap();
    let pane = f.app.split.layout.focused_pane;
    f.paint();
    let area = f.app.editor_area;
    assert!(f.app.close_workspace_tab(pane, first));
    assert_eq!(f.app.shell.active_tab_id(), Some(second));
    assert_eq!(f.app.editor_area, area);
    assert_eq!(
        f.app.split.layout.pane(pane).unwrap().active_tab(),
        Some(second)
    );
}

use super::*;

#[test]
fn toolbar_clicks_dispatch_while_press_feedback_is_cleared_on_pointer_up() {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let _cleanup = root_dir;
    let path = root.join("test.mcb");
    let document = mochi_core::base::create_base_document();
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
        app.shell.attach_test_workspace(&root).unwrap();
        assert!(app.shell.open_file_with_mode(&path, true));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();

        fn click(app: &mut App, hit: base_view::Hit) {
            app.paint(HWND::default()).unwrap();
            let area = app.base_interaction_area();
            let rect = match app.viewer_tab() {
                Some((_, viewer::Content::Base(state))) => base_view::layout(state, area)
                    .entries
                    .iter()
                    .rev()
                    .find(|(_, entry)| *entry == hit)
                    .map(|(rect, _)| *rect)
                    .unwrap(),
                _ => panic!("base viewer missing"),
            };
            app.on_click(
                (rect.left + rect.right) / 2.0,
                (rect.top + rect.bottom) / 2.0,
            );
            assert!(
                app.on_base_pointer_up(),
                "toolbar press feedback was not cleared"
            );
        }

        assert!(matches!(app.viewer_tab(), Some((_, viewer::Content::Base(s))) if s.editing));
        click(&mut app, base_view::Hit::ToggleEditing);
        assert!(matches!(app.viewer_tab(), Some((_, viewer::Content::Base(s))) if !s.editing));
        click(&mut app, base_view::Hit::ToggleEditing);
        assert!(matches!(app.viewer_tab(), Some((_, viewer::Content::Base(s))) if s.editing));

        let before = match app.viewer_tab() {
            Some((_, viewer::Content::Base(state))) => state.table().records.len(),
            _ => unreachable!(),
        };
        click(&mut app, base_view::Hit::NewRecord);
        let after = match app.viewer_tab() {
            Some((_, viewer::Content::Base(state))) => state.table().records.len(),
            _ => unreachable!(),
        };
        assert_eq!(
            after,
            before + 1,
            "NewRecord click was swallowed by press tracking"
        );

        app.paint(HWND::default()).unwrap();
        let area = app.base_interaction_area();
        let (rect, label) = match app.viewer_tab() {
            Some((_, viewer::Content::Base(state))) => {
                let rect = base_view::layout(state, area)
                    .entries
                    .into_iter()
                    .find(|(_, hit)| *hit == base_view::Hit::MoreToolbar)
                    .unwrap()
                    .0;
                let (_, label) = state
                    .toolbar_tooltip(area, rect.left + 4.0, rect.top + 4.0)
                    .unwrap();
                (rect, label)
            }
            _ => unreachable!(),
        };
        assert!(app.on_mouse_move(rect.left + 4.0, rect.top + 4.0));
        assert_eq!(
            app.cursor_for(rect.left + 4.0, rect.top + 4.0),
            Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND)
        );
        app.paint(HWND::default()).unwrap();
        assert!(app.list.cmds().iter().any(
            |cmd| matches!(cmd, crate::ui::draw::DrawCmd::Text { text, .. } if text == &label)
        ));
        click(&mut app, base_view::Hit::MoreToolbar);
        app.paint(HWND::default()).unwrap();
        assert!(
            matches!(app.viewer_tab(), Some((_, viewer::Content::Base(state))) if base_view::layout(state, area).menu.is_some())
        );
    }
}

#[test]
fn empty_editor_area_keeps_the_text_cursor_for_caret_placement() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let path = root.join("empty.md");
    std::fs::write(&path, "# 标题\n\n").unwrap();

    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.attach_test_workspace(&root).unwrap();
    assert!(app.shell.open_file_with_mode(&path, true));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();

    let x = app.editor_area.left + 24.0;
    let y = app.editor_area.bottom - 16.0;
    assert!(app.editor_area.contains(x, y));
    assert_eq!(
        app.cursor_for(x, y),
        Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM)
    );
}

#[test]
fn base_template_picker_creates_and_reopens_selected_scenario() {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let _cleanup = root_dir;

    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.open_base_dialog(root.clone());
        app.overlays
            .dialog
            .as_mut()
            .unwrap()
            .field
            .as_mut()
            .unwrap()
            .set_text("研发验收");
        app.create_base_from_dialog(&root);

        let picker = app.overlays.dialog.as_ref().expect("template picker");
        assert_eq!(picker.title, "选择多维表格模板");
        assert!(picker.buttons.iter().any(|button| matches!(
            &button.action,
            DialogAction::CreateBaseFromTemplate { template_id, .. }
                if template_id == "product-development"
        )));
        app.create_base_from_template_dialog(&root, "product-development");
        assert!(app.overlays.dialog.is_none());

        let path = root.join("研发验收.mcb");
        let raw = std::fs::read_to_string(&path).unwrap();
        let saved = mochi_core::base::parse_base_document(&raw).unwrap();
        let table = &saved.tables[0];
        assert_eq!(table.name, "产品需求");
        assert!(table.fields.iter().any(|field| field.name == "优先级"));
        assert!(table
            .fields
            .iter()
            .any(|field| { field.field_type == mochi_core::base::FieldType::Progress }));
        assert!(table.views.iter().any(|view| {
            view.name == "研发看板" && view.view_type == mochi_core::base::ViewType::Board
        }));

        let active = app.shell.active_tab().unwrap();
        app.shell.close_tab(active);
        assert!(app.shell.open_file(&path));
        assert!(matches!(
            app.viewer_tab(),
            Some((_, viewer::Content::Base(state)))
                if state.table().name == "产品需求"
                    && state.table().fields.iter().any(|field| field.name == "优先级")
                    && !state.has_unsaved_changes()
        ));
    }
}

#[test]
fn bottom_table_tabs_switch_the_active_table() {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let _cleanup = root_dir;
    let path = root.join("tabs.mcb");
    let mut document = mochi_core::base::create_base_document();
    let mut second = document.tables[0].clone();
    second.id = "second-table".into();
    second.name = "第二张表".into();
    document.tables.push(second);
    std::fs::write(
        &path,
        mochi_core::base::serialize_base_document(&document).unwrap(),
    )
    .unwrap();

    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.attach_test_workspace(&root).unwrap();
    assert!(app.shell.open_file_with_mode(&path, false));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();

    let active = |app: &App| match app.viewer_tab() {
        Some((_, viewer::Content::Base(state))) => state.table_index(),
        _ => panic!("base viewer missing"),
    };
    for expected in [1, 0, 1] {
        app.paint(HWND::default()).unwrap();
        let area = app.base_interaction_area();
        let rect = match app.viewer_tab() {
            Some((_, viewer::Content::Base(state))) => base_view::layout(state, area)
                .entries
                .iter()
                .rev()
                .find(|(_, entry)| *entry == base_view::Hit::Table(expected))
                .map(|(rect, _)| *rect)
                .expect("table tab is not laid out"),
            _ => panic!("base viewer missing"),
        };
        let (x, y) = (
            (rect.left + rect.right) / 2.0,
            (rect.top + rect.bottom) / 2.0,
        );
        app.on_mouse_move(x, y);
        app.on_click(x, y);
        app.on_base_pointer_up();
        assert_eq!(active(&app), expected, "table tab click did not switch");
    }
    if let Some(dir) = std::env::var_os("MOCHI_BASE_TABS_PREVIEW") {
        let snapshot = app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        app.renderer
            .save_snapshot(&snapshot, &PathBuf::from(&dir).join("base-tabs.png"))
            .unwrap();
        app.on_base_click(base_view::Hit::MoreToolbar);
        app.paint(HWND::default()).unwrap();
        app.renderer
            .save_snapshot(&snapshot, &PathBuf::from(&dir).join("base-more.png"))
            .unwrap();
    }
}

#[test]
fn inline_cell_editing_cursor_navigation_plus_controls_and_board_drag_avoid_modals() {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let _cleanup = root_dir;

    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.attach_test_workspace(&root).unwrap();
    let template =
        mochi_core::base_templates::BaseTemplateKind::from_id("product-development").unwrap();
    let path = app
        .shell
        .create_base_file(&root, "inline.mcb", template)
        .unwrap();
    assert!(app.shell.open_file_with_mode(&path, true));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();

    let hit_center = |app: &mut App, expected: base_view::Hit| -> (f32, f32) {
        app.paint(HWND::default()).unwrap();
        let area = app.base_interaction_area();
        let Some((_, viewer::Content::Base(state))) = app.viewer_tab() else {
            panic!("base viewer missing");
        };
        let rect = base_view::layout(state, area)
            .entries
            .iter()
            .rev()
            .find(|(_, entry)| *entry == expected)
            .map(|(rect, _)| *rect)
            .unwrap_or_else(|| panic!("missing hit: {expected:?}"));
        (
            (rect.left + rect.right) / 2.0,
            (rect.top + rect.bottom) / 2.0,
        )
    };

    // 1. Click persistent bottom `+ 点击新建一行` twice -> creates rows 0 and 1 without modals.
    let (ax, ay) = hit_center(&mut app, base_view::Hit::GridAddRow);
    app.on_click(ax, ay);
    app.on_base_pointer_up();
    assert!(app.overlays.dialog.is_none());
    assert_eq!(app.focus, Focus::BaseCell);
    for ch in "第一条需求".chars() {
        app.on_char(ch);
    }
    assert!(app.on_edit_key(0x0d, false, false));

    let (ax, ay) = hit_center(&mut app, base_view::Hit::GridAddRow);
    app.on_click(ax, ay);
    app.on_base_pointer_up();
    assert!(app.overlays.dialog.is_none());
    assert_eq!(app.focus, Focus::BaseCell);
    for ch in "重构看板交互".chars() {
        app.on_char(ch);
    }
    // Tab commits col 0 ("重构看板交互") and steps right to col 1 (SingleSelect) in Focus::Main
    assert!(app.on_edit_key(0x09, false, false));
    assert!(app.overlays.dialog.is_none());
    assert_eq!(app.focus, Focus::Main);

    // Arrow keys roam across cells (Up to row 0 col 1, Left back to row 0 col 0)
    assert!(app.on_edit_key(0x26, false, false));
    assert!(app.on_edit_key(0x25, false, false));

    // Enter on Text cell (row 0, col 0) enters inline edit; Enter inside inline edit commits and steps down to (row 1, col 0).
    assert!(app.on_edit_key(0x0d, false, false));
    assert!(app.overlays.dialog.is_none());
    assert_eq!(app.focus, Focus::BaseCell);
    assert!(app.on_edit_key(0x0d, false, false));
    assert!(app.overlays.dialog.is_none());
    assert_eq!(app.focus, Focus::BaseCell);
    assert!(app.on_edit_key(0x1b, false, false));
    assert_eq!(app.focus, Focus::Main);

    // 2. Roam right across columns and scroll to the right edge to click the persistent `+` GridAddField button.
    for _ in 0..6 {
        assert!(app.on_edit_key(0x27, false, false));
    }
    if let Some(viewer::Content::Base(state)) = app.viewer_content_mut() {
        state.scroll_x = 9999.0;
    }
    let (fx, fy) = hit_center(&mut app, base_view::Hit::GridAddField);
    app.on_click(fx, fy);
    app.on_base_pointer_up();
    assert!(app.overlays.dialog.is_none());
    app.on_base_click(base_view::Hit::Dismiss);

    // 3. Switch to Board view ("研发看板"), add a card in column 0, and drag it to column 1
    let board_view_idx = match app.viewer_tab() {
        Some((_, viewer::Content::Base(state))) => state
            .table()
            .views
            .iter()
            .position(|v| v.view_type == mochi_core::base::ViewType::Board)
            .expect("board view"),
        _ => panic!("base viewer missing"),
    };
    let (vx, vy) = hit_center(&mut app, base_view::Hit::View(board_view_idx));
    app.on_click(vx, vy);
    app.on_base_pointer_up();

    let (bx, by) = hit_center(&mut app, base_view::Hit::BoardAddRecord(Some(0)));
    app.on_click(bx, by);
    app.on_base_pointer_up();
    assert!(app.overlays.dialog.is_none());
    assert_eq!(app.focus, Focus::BaseCell);
    for ch in "支持跨列拖拽".chars() {
        app.on_char(ch);
    }
    app.on_edit_key(0x0d, false, false);

    let (new_idx, group_field_id, target_opt_id) = match app.viewer_tab() {
        Some((_, viewer::Content::Base(state))) => {
            let gf_id = state.view().group_by.clone().expect("group_by");
            let gf = state
                .table()
                .fields
                .iter()
                .find(|f| f.id == gf_id)
                .expect("group field");
            (
                state.table().records.len() - 1,
                gf_id,
                gf.options[1].id.clone(),
            )
        }
        _ => panic!("base viewer missing"),
    };
    let (cx, cy) = hit_center(&mut app, base_view::Hit::BoardCard(new_idx));
    app.on_click(cx, cy);
    assert!(app.on_mouse_move(cx + 280.0, cy + 4.0));
    app.end_drag();
    app.on_base_pointer_up();

    let Some((_, viewer::Content::Base(state))) = app.viewer_tab() else {
        panic!("base viewer missing");
    };
    assert_eq!(
        state.table().records[new_idx]
            .values
            .get(&group_field_id)
            .and_then(|v| v.as_str()),
        Some(target_opt_id.as_str())
    );
}

#[test]
fn formula_timestamps_and_calendar_gallery_views_persist_through_ui_and_save() {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let _cleanup = root_dir;

    let mut doc = mochi_core::base::create_base_document();
    doc.tables[0].fields = vec![
        mochi_core::base::BaseField {
            id: "f_title".into(),
            name: "名称".into(),
            field_type: mochi_core::base::FieldType::Text,
            width: Some(180.0),
            formula: None,
            options: Vec::new(),
            extra: Default::default(),
        },
        mochi_core::base::BaseField {
            id: "f_price".into(),
            name: "单价".into(),
            field_type: mochi_core::base::FieldType::Number,
            width: Some(120.0),
            formula: None,
            options: Vec::new(),
            extra: Default::default(),
        },
        mochi_core::base::BaseField {
            id: "f_qty".into(),
            name: "数量".into(),
            field_type: mochi_core::base::FieldType::Number,
            width: Some(120.0),
            formula: None,
            options: Vec::new(),
            extra: Default::default(),
        },
    ];
    doc.tables[0].records = vec![mochi_core::base::BaseRecord {
        id: "r_1".into(),
        values: serde_json::json!({
            "f_title": "云存储扩容",
            "f_price": 25.0,
            "f_qty": 4.0
        })
        .as_object()
        .unwrap()
        .clone(),
        extra: Default::default(),
    }];
    let path = root.join("budget.mcb");
    std::fs::write(
        &path,
        mochi_core::base::serialize_base_document(&doc).unwrap(),
    )
    .unwrap();

    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.attach_test_workspace(&root).unwrap();
    assert!(app.shell.open_file_with_mode(&path, true));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();

    {
        let Some(viewer::Content::Base(state)) = app.viewer_content_mut() else {
            panic!("base viewer missing");
        };
        state
            .submit(
                base_view::Edit::NewField(mochi_core::base::FieldType::Formula),
                "总价",
            )
            .expect("create formula field");
        let formula_idx = state.table().fields.len() - 1;
        state
            .submit(
                base_view::Edit::FieldFormula(formula_idx),
                "{单价} * {数量}",
            )
            .expect("set formula expression");
        state
            .submit(
                base_view::Edit::NewField(mochi_core::base::FieldType::CreatedTime),
                "创建时间",
            )
            .expect("create createdTime field");
        state
            .submit(
                base_view::Edit::NewField(mochi_core::base::FieldType::UpdatedTime),
                "更新时间",
            )
            .expect("create updatedTime field");
        state
            .submit(
                base_view::Edit::NewView(mochi_core::base::ViewType::Calendar),
                "排期日历",
            )
            .expect("create calendar view");
        state
            .submit(
                base_view::Edit::NewView(mochi_core::base::ViewType::Gallery),
                "预算画廊",
            )
            .expect("create gallery view");
    }

    assert!(
        app.save_active(),
        "saving .mcb with formula and calendar/gallery views failed"
    );
    let saved_raw = std::fs::read_to_string(&path).unwrap();
    let reparsed = mochi_core::base::parse_base_document(&saved_raw).unwrap();
    let table = &reparsed.tables[0];
    let formula_field = table
        .fields
        .iter()
        .find(|f| f.name == "总价")
        .expect("formula field persisted");
    assert_eq!(
        formula_field.field_type,
        mochi_core::base::FieldType::Formula
    );
    assert_eq!(formula_field.formula.as_deref(), Some("{单价} * {数量}"));
    assert_eq!(
        mochi_core::base::resolved_cell_value(table, &table.records[0], formula_field).as_f64(),
        Some(100.0)
    );
    assert!(table
        .views
        .iter()
        .any(|v| v.name == "排期日历" && v.view_type == mochi_core::base::ViewType::Calendar));
    assert!(table
        .views
        .iter()
        .any(|v| v.name == "预算画廊" && v.view_type == mochi_core::base::ViewType::Gallery));
}

#[test]
fn excel_fill_handle_shows_cross_cursor_and_drags_series_auto_fill() {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let _cleanup = root_dir;

    let mut doc = mochi_core::base::create_base_document();
    doc.tables[0].fields = vec![
        mochi_core::base::BaseField {
            id: "f_task".into(),
            name: "任务".into(),
            field_type: mochi_core::base::FieldType::Text,
            width: Some(160.0),
            formula: None,
            options: Vec::new(),
            extra: Default::default(),
        },
        mochi_core::base::BaseField {
            id: "f_num".into(),
            name: "序号".into(),
            field_type: mochi_core::base::FieldType::Number,
            width: Some(120.0),
            formula: None,
            options: Vec::new(),
            extra: Default::default(),
        },
        mochi_core::base::BaseField {
            id: "f_day".into(),
            name: "日期".into(),
            field_type: mochi_core::base::FieldType::Date,
            width: Some(140.0),
            formula: None,
            options: Vec::new(),
            extra: Default::default(),
        },
    ];
    let make_row = |id: &str, task: &str, num: Option<f64>, day: Option<&str>| {
        let mut values = serde_json::Map::new();
        values.insert("f_task".into(), serde_json::json!(task));
        values.insert(
            "f_num".into(),
            num.map_or(serde_json::Value::Null, |n| serde_json::json!(n)),
        );
        values.insert(
            "f_day".into(),
            day.map_or(serde_json::Value::Null, |d| serde_json::json!(d)),
        );
        mochi_core::base::BaseRecord {
            id: id.into(),
            values,
            extra: Default::default(),
        }
    };
    doc.tables[0].records = vec![
        make_row("r0", "迭代 1", Some(10.0), Some("2026-11-15")),
        make_row("r1", "迭代 2", Some(20.0), None),
        make_row("r2", "", None, None),
        make_row("r3", "", None, None),
    ];
    let path = root.join("fill.mcb");
    std::fs::write(
        &path,
        mochi_core::base::serialize_base_document(&doc).unwrap(),
    )
    .unwrap();

    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.attach_test_workspace(&root).unwrap();
    assert!(app.shell.open_file_with_mode(&path, true));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();

    // Select range (0, 0)..=(1, 1) and verify FillHandle hit + IDC_CROSS cursor
    if let Some(viewer::Content::Base(state)) = app.viewer_content_mut() {
        state.selected = Some((0, 0));
        state.selection_end = Some((1, 1));
    }
    app.paint(HWND::default()).unwrap();
    let area = app.base_interaction_area();
    let (handle_rect, row3_rect) = {
        let Some((_, viewer::Content::Base(state))) = app.viewer_tab() else {
            panic!("base viewer missing");
        };
        let lay = base_view::layout(state, area);
        let h = lay
            .entries
            .iter()
            .rev()
            .find(|(_, hit)| *hit == base_view::Hit::FillHandle)
            .map(|(r, _)| *r)
            .expect("FillHandle hit target present in edit mode");
        let r3 = lay
            .entries
            .iter()
            .rev()
            .find(|(_, hit)| *hit == base_view::Hit::Cell(3, 1))
            .map(|(r, _)| *r)
            .expect("row 3 cell");
        (h, r3)
    };
    let hx = (handle_rect.left + handle_rect.right) / 2.0;
    let hy = (handle_rect.top + handle_rect.bottom) / 2.0;
    assert_eq!(
        app.cursor_for(hx, hy),
        Some(windows::Win32::UI::WindowsAndMessaging::IDC_CROSS)
    );

    // Drag FillHandle down to row 3 -> extrapolates both numbered text and arithmetic numbers.
    app.on_click(hx, hy);
    assert!(app.is_dragging());
    assert!(app.on_mouse_move(
        (row3_rect.left + row3_rect.right) / 2.0,
        (row3_rect.top + row3_rect.bottom) / 2.0,
    ));
    app.end_drag();

    // Now select single date cell (0, 2) and drag FillHandle down to row 3
    if let Some(viewer::Content::Base(state)) = app.viewer_content_mut() {
        state.selected = Some((0, 2));
        state.selection_end = None;
    }
    app.paint(HWND::default()).unwrap();
    let (date_handle, date_row3) = {
        let Some((_, viewer::Content::Base(state))) = app.viewer_tab() else {
            panic!("base viewer missing");
        };
        let lay = base_view::layout(state, area);
        let h = lay
            .entries
            .iter()
            .rev()
            .find(|(_, hit)| *hit == base_view::Hit::FillHandle)
            .map(|(r, _)| *r)
            .expect("date FillHandle");
        let r3 = lay
            .entries
            .iter()
            .rev()
            .find(|(_, hit)| *hit == base_view::Hit::Cell(3, 2))
            .map(|(r, _)| *r)
            .expect("date row 3");
        (h, r3)
    };
    app.on_click(
        (date_handle.left + date_handle.right) / 2.0,
        (date_handle.top + date_handle.bottom) / 2.0,
    );
    assert!(app.on_mouse_move(
        (date_row3.left + date_row3.right) / 2.0,
        (date_row3.top + date_row3.bottom) / 2.0,
    ));
    app.end_drag();

    // Read-only mode hides FillHandle so it never misleads users
    if let Some(viewer::Content::Base(state)) = app.viewer_content_mut() {
        state.editing = false;
    }
    let Some((_, viewer::Content::Base(state))) = app.viewer_tab() else {
        panic!("base viewer missing");
    };
    assert!(!base_view::layout(state, area)
        .entries
        .iter()
        .any(|(_, hit)| *hit == base_view::Hit::FillHandle));
    let recs = &state.table().records;
    assert_eq!(
        recs[2].values.get("f_task"),
        Some(&serde_json::json!("迭代 3"))
    );
    assert_eq!(
        recs[3].values.get("f_task"),
        Some(&serde_json::json!("迭代 4"))
    );
    assert_eq!(
        recs[2].values.get("f_num").and_then(|v| v.as_f64()),
        Some(30.0)
    );
    assert_eq!(
        recs[3].values.get("f_num").and_then(|v| v.as_f64()),
        Some(40.0)
    );
    assert_eq!(
        recs[1].values.get("f_day"),
        Some(&serde_json::json!("2026-11-16"))
    );
    assert_eq!(
        recs[2].values.get("f_day"),
        Some(&serde_json::json!("2026-11-17"))
    );
    assert_eq!(
        recs[3].values.get("f_day"),
        Some(&serde_json::json!("2026-11-18"))
    );
}

#[test]
fn linked_base_resolves_per_folder_dispatches_actions_and_syncs_dual_open_tabs() {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let dir_a = root.join("proj-a");
    let dir_b = root.join("proj-b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    let _cleanup = root_dir;

    let make_base = |title_val: &str| {
        let mut doc = mochi_core::base::create_base_document();
        let fid = doc.tables[0].fields[0].id.clone();
        let mut values = serde_json::Map::new();
        values.insert(fid, serde_json::json!(title_val));
        doc.tables[0].records = vec![mochi_core::base::BaseRecord {
            id: "rec_1".into(),
            values,
            extra: Default::default(),
        }];
        mochi_core::base::serialize_base_document(&doc).unwrap()
    };
    let base_a = dir_a.join("任务.mcb");
    let base_b = dir_b.join("任务.mcb");
    std::fs::write(&base_a, make_base("A组初始任务")).unwrap();
    std::fs::write(&base_b, make_base("B组初始任务")).unwrap();

    let note_a = dir_a.join("周报.md");
    let note_b = dir_b.join("周报.md");
    let md_content = "# 周报\n\n:::mochi-base { source: \"任务.mcb\" } :::\n";
    std::fs::write(&note_a, md_content).unwrap();
    std::fs::write(&note_b, md_content).unwrap();

    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.attach_test_workspace(&root).unwrap();
    app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();

    // 1. Open proj-a/周报.md and proj-b/周报.md -> relative "任务.mcb" must not collide.
    assert!(app.shell.open_file_with_mode(&note_a, true));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.paint(HWND::default()).unwrap();
    assert_eq!(app.linked_base.rects.len(), 1);
    let key_a = app.linked_base.rects[0].1.clone();
    let fid_a = app.linked_base.entries[&key_a].state.table().fields[0]
        .id
        .clone();
    assert_eq!(
        app.linked_base.entries[&key_a].state.table().records[0]
            .values
            .get(&fid_a),
        Some(&serde_json::json!("A组初始任务"))
    );

    // Open standalone proj-b/任务.mcb tab and proj-b/周报.md simultaneously (dual-open).
    assert!(app.shell.open_file_with_mode(&base_b, true));
    let base_b_tab_idx = app.shell.active_tab().unwrap();
    assert!(app.shell.open_file_with_mode(&note_b, true));
    let note_b_tab_idx = app.shell.active_tab().unwrap();
    app.sync_state();
    app.paint(HWND::default()).unwrap();
    assert_eq!(app.linked_base.rects.len(), 1);
    let (lb_rect, key_b) = app.linked_base.rects[0].clone();
    assert_ne!(key_a, key_b);
    let fid_b = app.linked_base.entries[&key_b].state.table().fields[0]
        .id
        .clone();
    assert_eq!(
        app.linked_base.entries[&key_b].state.table().records[0]
            .values
            .get(&fid_b),
        Some(&serde_json::json!("B组初始任务"))
    );

    // 2. Click Cell(0, 0) inside embedded LinkedBase -> activates inline edit (not swallowed).
    let cell_rect = base_view::layout(&app.linked_base.entries[&key_b].state, lb_rect)
        .entries
        .iter()
        .rev()
        .find(|(_, hit)| *hit == base_view::Hit::Cell(0, 0))
        .map(|(r, _)| *r)
        .expect("embedded cell(0, 0)");
    app.on_click(
        (cell_rect.left + cell_rect.right) / 2.0,
        (cell_rect.top + cell_rect.bottom) / 2.0,
    );
    assert_eq!(app.focus, Focus::BaseCell);
    app.active_base_inline_field_mut()
        .expect("linked base inline field")
        .set_text("内嵌已改");
    assert!(app.on_edit_key(0x0d, false, false));

    // Click GridAddField (+) button -> opens menu -> click NewField(Formula) -> submits dialog.
    app.paint(HWND::default()).unwrap();
    let lb_rect = app.linked_base.rects[0].0;
    let nf_rect = base_view::layout(&app.linked_base.entries[&key_b].state, lb_rect)
        .entries
        .iter()
        .rev()
        .find(|(_, hit)| *hit == base_view::Hit::GridAddField)
        .map(|(r, _)| *r)
        .expect("embedded GridAddField button");
    app.on_click(
        (nf_rect.left + nf_rect.right) / 2.0,
        (nf_rect.top + nf_rect.bottom) / 2.0,
    );
    app.paint(HWND::default()).unwrap();
    assert!(
        base_view::layout(&app.linked_base.entries[&key_b].state, lb_rect)
            .menu
            .is_some(),
        "embedded NewField popup opened"
    );
    app.on_base_click(base_view::Hit::Menu(14));
    assert_eq!(
        app.linked_base.entries[&key_b].state.table().fields[1].field_type,
        mochi_core::base::FieldType::Formula,
        "QuickAddField(Formula) created formula column in LinkedBase"
    );
    app.on_base_click(base_view::Hit::Field(1));
    app.on_base_click(base_view::Hit::Menu(0));
    assert!(
        app.overlays.dialog.is_some(),
        "RenameField dialog opened from LinkedBase"
    );
    app.overlays
        .dialog
        .as_mut()
        .unwrap()
        .field
        .as_mut()
        .unwrap()
        .set_text("公式汇总");
    let submit_action = app
        .overlays
        .dialog
        .as_ref()
        .unwrap()
        .buttons
        .last()
        .unwrap()
        .action
        .clone();
    app.run_dialog_action(submit_action);
    assert!(app.overlays.dialog.is_none());

    // 3. Switch to standalone proj-b/任务.mcb tab -> already synced & clean, zero conflict.
    app.shell.select_tab(base_b_tab_idx);
    app.sync_state();
    {
        let Some((_, viewer::Content::Base(tab_state))) = app.viewer_tab() else {
            panic!("standalone base tab missing");
        };
        assert!(!tab_state.has_unsaved_changes());
        assert!(!app.shell.has_disk_conflict(&base_b));
        assert_eq!(
            tab_state.table().records[0].values.get(&fid_b),
            Some(&serde_json::json!("内嵌已改"))
        );
        assert!(tab_state.table().fields.iter().any(|f| {
            f.name == "公式汇总" && f.field_type == mochi_core::base::FieldType::Formula
        }));
    }

    // Edit in standalone tab -> switch back to note_b -> LinkedBase adopts tab's live edit too.
    {
        let Some(viewer::Content::Base(tab_state)) = app.viewer_content_mut() else {
            panic!("standalone base tab missing");
        };
        tab_state
            .submit(base_view::Edit::Cell(0, 0), "独立页再改")
            .unwrap();
    }
    assert!(app.save_active());
    app.shell.select_tab(note_b_tab_idx);
    app.sync_state();
    app.paint(HWND::default()).unwrap();
    assert_eq!(
        app.linked_base.entries[&key_b].state.table().records[0]
            .values
            .get(&fid_b),
        Some(&serde_json::json!("独立页再改"))
    );
}

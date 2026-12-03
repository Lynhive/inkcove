use super::*;
use crate::ui::draw::DrawCmd;

fn fixture() -> State {
    let mut document = create_base_document();
    let table = &mut document.tables[0];
    table.name = "产品迭代".into();
    table.fields[0].name = "任务名称".into();
    table.fields[0].width = Some(280.0);
    let mut status = create_base_field(FieldType::SingleSelect, "状态");
    status.options = [
        ("todo", "待开始", OptionColor::Gray),
        ("doing", "进行中", OptionColor::Blue),
        ("done", "已完成", OptionColor::Green),
    ]
    .into_iter()
    .map(|(id, label, color)| BaseOption {
        id: id.into(),
        label: label.into(),
        color,
        ..Default::default()
    })
    .collect();
    table.fields.push(status);
    table
        .fields
        .push(create_base_field(FieldType::Text, "负责人"));
    table
        .fields
        .push(create_base_field(FieldType::Progress, "进度"));
    for (title, status, owner, progress) in [
        ("梳理本周需求", "done", "林同学", 100),
        ("优化工具栏交互", "doing", "陈同学", 65),
        ("验证多栏与深色模式", "doing", "周同学", 40),
        ("整理使用说明", "todo", "林同学", 0),
    ] {
        let mut record = BaseRecord {
            id: create_id("record"),
            ..Default::default()
        };
        for (field, value) in
            table
                .fields
                .iter()
                .zip([json!(title), json!(status), json!(owner), json!(progress)])
        {
            record.values.insert(field.id.clone(), value);
        }
        table.records.push(record);
    }
    table.views[0].name = "全部任务".into();
    let mut state = State::parse(serialize_base_document(&document).unwrap()).unwrap();
    state.editing = true;
    state
        .submit(Edit::NewView(ViewType::Board), "按状态查看")
        .unwrap();
    let status_id = state.table().fields[1].id.clone();
    state.view_mut().group_by = Some(status_id);
    state.activate(Hit::View(0));
    state
}

fn area(width: f32) -> Rect {
    Rect::from_size(24.0, 24.0, width, 540.0)
}

fn more_item(state: &State, hit: Hit) -> usize {
    state
        .menu_items()
        .iter()
        .position(|item| matches!(item.action, Choice::ToolbarAction(action) if action == hit))
        .unwrap_or_else(|| panic!("missing overflow action {hit:?}"))
}

#[test]
fn compact_toolbar_stays_inside_narrow_panes_and_preserves_every_action() {
    for width in [280.0, 360.0, 520.0, 960.0, 1440.0] {
        for editing in [false, true] {
            for view in [0, 1] {
                let mut state = fixture();
                state.editing = editing;
                state.activate(Hit::View(view));
                let area = area(width);
                let layout = layout(&state, area);
                assert!(layout.body.top - area.top <= 80.0);
                let controls: Vec<_> = layout
                    .entries
                    .iter()
                    .filter(|(r, _)| r.bottom <= layout.body.top)
                    .collect();
                for (i, (rect, hit)) in controls.iter().enumerate() {
                    assert!(
                        rect.left >= area.left && rect.right <= area.right,
                        "{width}: {hit:?} escapes pane"
                    );
                    assert_eq!(
                        layout.hit(
                            (rect.left + rect.right) / 2.0,
                            (rect.top + rect.bottom) / 2.0
                        ),
                        Some(*hit)
                    );
                    for (other, other_hit) in controls.iter().skip(i + 1) {
                        assert!(
                            rect.intersect(other).is_empty(),
                            "{width}: {hit:?} overlaps {other_hit:?}"
                        );
                    }
                }
                assert!(layout.rect_of(Hit::ViewsMenu).is_some());
                assert!(layout.rect_of(Hit::View(state.view_index())).is_some());
                assert!(layout.rect_of(Hit::MoreToolbar).is_some());
                let mut required = vec![
                    Hit::Filter,
                    Hit::Sort,
                    Hit::Columns,
                    Hit::ExportXlsx,
                    Hit::Automations,
                    Hit::ToggleEditing,
                ];
                if state.grid() {
                    required.extend([Hit::Freeze, Hit::RowHeight]);
                } else {
                    required.push(Hit::Group);
                }
                if editing {
                    required.extend([Hit::NewRecord, Hit::NewField, Hit::NewTemporaryDocument]);
                }
                state.activate(Hit::MoreToolbar);
                for hit in required {
                    if layout.rect_of(hit).is_none() {
                        more_item(&state, hit);
                    }
                }
            }
        }
    }
}

#[test]
fn overflow_actions_keep_their_anchor_and_obey_edit_and_export_guards() {
    let mut state = fixture();
    let area = area(280.0);
    for (hit, popup) in [
        (Hit::Filter, Popup::Filter),
        (Hit::Columns, Popup::Columns),
        (Hit::Freeze, Popup::Freeze),
    ] {
        state.activate(Hit::MoreToolbar);
        let index = more_item(&state, hit);
        state.activate(Hit::Menu(index));
        assert_eq!(state.popup, Some(popup));
        assert_eq!(state.popup_anchor, Some(Hit::MoreToolbar));
        let layout = layout(&state, area);
        let menu = layout.menu.unwrap();
        assert!(menu.left >= area.left && menu.right <= area.right);
        assert!(menu.top >= area.top && menu.bottom <= area.bottom);
    }
    state.activate(Hit::MoreToolbar);
    let count = state.table().records.len();
    let index = more_item(&state, Hit::NewRecord);
    state.activate(Hit::Menu(index));
    assert_eq!(state.table().records.len(), count + 1);
    state.editing = false;
    state.choose(Choice::ToolbarAction(Hit::NewRecord));
    assert_eq!(state.table().records.len(), count + 1);
    state.exporting = true;
    state.action = None;
    state.choose(Choice::ToolbarAction(Hit::ExportXlsx));
    state.activate(Hit::ExportXlsx);
    state.choose(Choice::ExportXlsx);
    assert_eq!(state.action, None);
}

#[test]
fn icon_hints_follow_hover_and_disappear_under_menus_or_after_leaving() {
    let mut state = fixture();
    let area = area(960.0);
    let layout = layout(&state, area);
    for hit in [
        Hit::Filter,
        Hit::Sort,
        Hit::Columns,
        Hit::Automations,
        Hit::ExportXlsx,
        Hit::ToggleEditing,
    ] {
        let button = layout.rect_of(hit).unwrap();
        let (x, y) = (
            (button.left + button.right) / 2.0,
            (button.top + button.bottom) / 2.0,
        );
        assert!(state.pointer(area, x, y));
        let (anchor, label) = state.toolbar_tooltip(area, x, y).unwrap();
        assert_eq!(anchor, button);
        assert!(!label.is_empty());
        let mut list = DrawList::new();
        paint(
            &mut list,
            area,
            &state,
            &layout,
            theme::tokens().palette(false),
        );
        assert!(list
            .cmds()
            .iter()
            .any(|cmd| matches!(cmd, DrawCmd::Text {text, ..} if text == &label)));
    }
    state.activate(Hit::MoreToolbar);
    let button = layout.rect_of(Hit::Filter).unwrap();
    assert!(state
        .toolbar_tooltip(area, button.left + 4.0, button.top + 4.0)
        .is_none());
    state.activate(Hit::Dismiss);
    state.pointer(area, -1.0, -1.0);
    assert_eq!(state.hover, None);
    state.pointer(area, button.left + 4.0, button.top + 4.0);
    assert!(state.pointer_leave());
    assert_eq!(
        state.hover, None,
        "native mouse leave must dismiss the tooltip"
    );
}

#[test]
fn very_narrow_toolbar_hints_render_without_panicking() {
    let mut state = fixture();
    for width in [80.0, 100.0, 180.0] {
        let area = area(width);
        let layout = layout(&state, area);
        for hit in [Hit::MoreToolbar, Hit::ViewsMenu, Hit::View(0)] {
            state.hover = Some(hit);
            let mut list = DrawList::new();
            paint(
                &mut list,
                area,
                &state,
                &layout,
                theme::tokens().palette(false),
            );
            assert!(list.finish().is_ok());
        }
    }
}

#[test]
fn current_view_remains_visible_when_other_view_names_fill_the_strip() {
    let mut state = fixture();
    let before = layout(&state, area(960.0));
    state.activate(Hit::View(1));
    let after = layout(&state, area(960.0));
    for index in [0, 1] {
        assert_eq!(
            before.rect_of(Hit::View(index)),
            after.rect_of(Hit::View(index)),
            "visible view tabs must not move when selected"
        );
    }
    state.activate(Hit::View(0));
    let mut list = DrawList::new();
    paint(
        &mut list,
        area(960.0),
        &state,
        &before,
        theme::tokens().palette(false),
    );
    for name in ["全部任务", "按状态查看"] {
        assert!(
            list.cmds()
                .iter()
                .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == name)),
            "short view names must fit their measured tabs"
        );
    }
    for index in 0..12 {
        state
            .submit(
                Edit::NewView(ViewType::Grid),
                &format!("非常长的项目视图名称 {index}"),
            )
            .unwrap();
    }
    for width in [280.0, 360.0, 960.0] {
        let layout = layout(&state, area(width));
        assert!(layout.rect_of(Hit::View(state.view_index())).is_some());
        assert!(layout.rect_of(Hit::ViewsMenu).is_some());
    }
}

#[test]
fn toolbar_native_light_dark_and_overflow_preview() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut renderer = crate::gfx::Renderer::new().unwrap();
    for dark in [false, true] {
        for (name, width, board, more) in [
            ("wide", 1060, false, false),
            ("narrow", 420, false, true),
            ("board", 1060, true, false),
        ] {
            let target = renderer.prepare_snapshot(width, 600, 96.0).unwrap();
            let area = Rect::new(16.0, 48.0, width as f32 - 16.0, 584.0);
            let palette = theme::configured_palette(dark);
            let mut state = fixture();
            if board {
                state.activate(Hit::View(1));
            }
            if more {
                state.activate(Hit::MoreToolbar);
            } else {
                state.hover = Some(Hit::Filter);
            }
            let layout = layout(&state, area);
            let mut list = DrawList::new();
            list.rect(renderer.viewport(), palette.background);
            list.text(
                Rect::new(24.0, 8.0, width as f32 - 24.0, 40.0),
                "产品迭代 · 多维表格",
                TextStyle::Title,
                palette.foreground,
            );
            paint(&mut list, area, &state, &layout, &palette);
            assert!(list.finish().is_ok());
            assert!(
                list.cmds()
                    .iter()
                    .filter(|cmd| matches!(cmd, DrawCmd::Icon { .. }))
                    .count()
                    >= 6
            );
            renderer
                .present(
                    windows::Win32::Foundation::HWND::default(),
                    palette.background,
                    &list,
                )
                .unwrap();
            if let Some(output) = std::env::var_os("MOCHI_BASE_TOOLBAR_PREVIEW_DIR") {
                let path = std::path::PathBuf::from(output);
                std::fs::create_dir_all(&path).unwrap();
                renderer
                    .save_snapshot(
                        &target,
                        &path.join(format!(
                            "{name}-{}.png",
                            if dark { "dark" } else { "light" }
                        )),
                    )
                    .unwrap();
            }
        }
    }
}

#[test]
fn table_tabs_keep_document_order_and_show_the_active_table_in_place() {
    let mut s = fixture();
    for name in ["第二张", "第三张"] {
        let mut table = s.document.tables[0].clone();
        table.id = format!("id-{name}");
        table.name = name.into();
        s.document.tables.push(table);
    }
    let area = Rect::new(0.0, 0.0, 1200.0, 800.0);
    let order = |s: &State| {
        layout(s, area)
            .entries
            .iter()
            .filter_map(|(rect, hit)| match hit {
                Hit::Table(i) => Some((rect.left, *i)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let before = order(&s);
    assert_eq!(
        before.iter().map(|(_, i)| *i).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    s.activate(Hit::Table(2));
    assert_eq!(s.table_index(), 2);
    assert_eq!(order(&s), before, "switching must not reshuffle the tabs");
}

#[test]
fn overflowing_table_tabs_slide_to_keep_the_active_table_visible() {
    let widths = [100.0; 10];
    assert_eq!(super::toolbar::first_visible_table(&widths, 0, 350.0), 0);
    assert_eq!(super::toolbar::first_visible_table(&widths, 2, 350.0), 0);
    let first = super::toolbar::first_visible_table(&widths, 8, 350.0);
    assert!(first > 0 && first <= 8);
    let span: f32 = widths[first..=8].iter().map(|w| w + 6.0).sum();
    assert!(span <= 350.0);
}

#[test]
fn rarely_used_tools_move_to_a_grouped_more_menu() {
    let mut state = fixture();
    let area = area(1200.0);
    let layout = layout(&state, area);
    for hit in [Hit::Freeze, Hit::RowHeight, Hit::NewTemporaryDocument] {
        assert!(layout.rect_of(hit).is_none(), "{hit:?} moved into More");
    }
    state.view_mut().filters.push(Default::default());
    let filter = layout_label_widths(&state, area);
    assert!(
        filter > layout_label_widths(&fixture(), area),
        "count widens the label"
    );
    let items = super::toolbar::more_menu_items(&state);
    for hit in [
        Hit::Freeze,
        Hit::RowHeight,
        Hit::Automations,
        Hit::ToggleEditing,
    ] {
        assert!(items
            .iter()
            .any(|item| matches!(item.action, Choice::ToolbarAction(h) if h == hit)));
    }
    assert!(items.iter().all(|item| item.icon.is_some()));
    assert!(items.iter().filter(|item| item.separator_before).count() >= 2);
    assert!(!items[0].separator_before);
}

fn layout_label_widths(state: &State, area: Rect) -> f32 {
    layout(state, area).rect_of(Hit::Filter).unwrap().width()
}

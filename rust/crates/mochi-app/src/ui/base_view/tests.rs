use super::*;
use crate::ui::draw::DrawCmd;
fn state() -> State {
    let mut state =
        State::parse(serialize_base_document(&create_base_document()).unwrap()).unwrap();
    state.editing = true;
    state
}

#[test]
fn browsing_tables_and_views_is_not_an_unsaved_data_edit() {
    let mut state = state();
    state.document.active_table_id = Some("another-table".into());
    state.document.tables[0].active_view_id = Some("another-view".into());
    state.changed();
    assert!(!state.has_unsaved_changes());
    state.document.tables[0].fields[0].name.push_str(" edited");
    assert!(state.has_unsaved_changes());
}

#[test]
fn saved_document_snapshot_ignores_json_formatting_and_detects_real_edits() {
    let document = create_base_document();
    let compact = format!("{}\n", serde_json::to_string(&document).unwrap());
    assert_ne!(
        compact.trim_end(),
        serialize_base_document(&document).unwrap()
    );

    let mut state = State::parse(compact.clone()).unwrap();
    assert_eq!(state.saved_raw, compact);
    assert!(!state.has_unsaved_changes());

    state.document.tables[0].name.push_str(" 已编辑");
    assert!(state.has_unsaved_changes());
}

#[test]
fn duplicate_view_copies_local_configuration_without_automation_identity_and_can_rename() {
    let mut state = state();
    state
        .submit(Edit::NewField(FieldType::SingleSelect), "状态")
        .unwrap();
    state.submit(Edit::NewOption(1), "进行中").unwrap();
    let status_id = state.table().fields[1].id.clone();
    let option_id = state.table().fields[1].options[0].id.clone();
    state.view_mut().group_by = Some(status_id.clone());
    state.view_mut().sorts.push(BaseSort {
        field_id: status_id.clone(),
        direction: SortDirection::Desc,
        ..Default::default()
    });
    state.view_mut().filters.push(BaseFilter {
        field_id: status_id.clone(),
        operator: FilterOperator::Equals,
        value: Some(json!(option_id)),
        ..Default::default()
    });
    state.view_mut().hidden_field_ids.push(status_id);
    state.view_mut().row_height = Some(54.0);
    state
        .view_mut()
        .extra
        .insert("automations".into(), json!([{"id":"rule-1"}]));
    state
        .view_mut()
        .extra
        .insert("automationRuntime".into(), json!({"runs": ["run-1"]}));
    state
        .view_mut()
        .extra
        .insert("customViewSetting".into(), json!("keep"));
    let original = state.view().clone();

    state.activate(Hit::ViewsMenu);
    let duplicate = state
        .menu_items()
        .iter()
        .position(|item| item.label == "复制当前视图")
        .unwrap();
    state.activate(Hit::Menu(duplicate));

    let copied = state.view();
    assert_ne!(copied.id, original.id);
    assert_eq!(copied.name, "表格视图 副本");
    assert_eq!(copied.view_type, original.view_type);
    assert_eq!(copied.group_by, original.group_by);
    assert_eq!(copied.sorts, original.sorts);
    assert_eq!(copied.filters, original.filters);
    assert_eq!(copied.hidden_field_ids, original.hidden_field_ids);
    assert_eq!(copied.row_height, original.row_height);
    assert!(!copied.extra.contains_key("automations"));
    assert!(!copied.extra.contains_key("automationRuntime"));
    assert_eq!(copied.extra["customViewSetting"], json!("keep"));
    state.submit(Edit::ViewName, "研发专用").unwrap();
    assert_eq!(state.view().name, "研发专用");

    // The selected copy and its view-local configuration must survive a save/reopen.
    let copied_id = state.view().id.clone();
    let reopened = State::parse(serialize_base_document(&state.document).unwrap()).unwrap();
    assert_eq!(reopened.view().id, copied_id);
    assert_eq!(reopened.view().name, "研发专用");
    assert_eq!(reopened.view().group_by, original.group_by);
    assert_eq!(reopened.view().sorts, original.sorts);
    assert_eq!(reopened.view().filters, original.filters);
    assert_eq!(reopened.view().hidden_field_ids, original.hidden_field_ids);
    assert_eq!(reopened.view().row_height, original.row_height);
    assert!(!reopened.has_unsaved_changes());
}

#[test]
fn base_toolbar_buttons_track_press_and_release() {
    let state = state();
    let toolbar = layout(&state, Rect::new(0.0, 0.0, 1100.0, 720.0));
    let button = toolbar
        .entries
        .iter()
        .find_map(|(rect, hit)| (*hit == Hit::NewRecord).then_some(*rect))
        .expect("new record button");
    let mut state = state;
    assert!(
        !state.pointer_down(
            Rect::new(0.0, 0.0, 1100.0, 720.0),
            (button.left + button.right) / 2.0,
            (button.top + button.bottom) / 2.0,
        ),
        "button press should track feedback without consuming App click dispatch"
    );
    assert_eq!(state.pressed, Some(Hit::NewRecord));
    assert!(state.pointer_up());
    assert_eq!(state.pressed, None);
}
#[test]
fn default_mode_is_edit_and_view_mode_can_still_be_selected() {
    let mut state =
        State::parse(serialize_base_document(&create_base_document()).unwrap()).unwrap();
    assert!(state.editing);
    state.activate(Hit::ToggleEditing);
    assert!(!state.editing);
}
#[test]
fn right_click_insert_adds_rows_and_columns_next_to_the_cell() {
    let mut state = state();
    state.activate(Hit::NewRecord);
    state.activate(Hit::NewRecord);
    state.submit(Edit::Cell(1, 0), "原记录").unwrap();

    assert!(state.insert_next_to_cell(1, 0, InsertDirection::Above));
    assert_eq!(state.table().records.len(), 3);
    assert_eq!(state.selected, Some((1, 0)));
    assert!(state.table().records[1].values.is_empty());
    assert_eq!(
        format_cell_value(
            &state.table().fields[0],
            &state.table().records[2].values[&state.table().fields[0].id]
        ),
        "原记录"
    );

    assert!(state.insert_next_to_cell(1, 0, InsertDirection::Right));
    assert_eq!(state.table().fields.len(), 2);
    assert_eq!(state.table().fields[1].name, "新字段");
    assert_eq!(state.selected, Some((1, 1)));
    assert!(state.insert_next_to_cell(1, 1, InsertDirection::Left));
    assert_eq!(state.table().fields[1].name, "新字段 2");
    assert_eq!(state.table().fields[2].name, "新字段");

    state.editing = false;
    let before = state.document.clone();
    assert!(!state.insert_next_to_cell(1, 1, InsertDirection::Below));
    assert_eq!(state.document, before);
}
#[test]
fn cell_ai_context_is_a_labelled_record_snapshot() {
    let mut state = state();
    state.activate(Hit::NewRecord);
    state.submit(Edit::Cell(0, 0), "KMP 算法").unwrap();
    let context = state.cell_ai_context(0, 0).unwrap();
    assert!(context.title.contains("名称"));
    assert!(context.title.contains("KMP 算法"));
    assert!(context.content.contains("KMP 算法"));
    assert!(context.content.contains("该记录"));
}
#[test]
fn time_point_picker_defaults_to_now_and_confirms_the_selected_components() {
    let mut state = state();
    state
        .submit(Edit::NewField(FieldType::DateTime), "时间点")
        .unwrap();
    state.activate(Hit::NewRecord);
    state.activate(Hit::Cell(0, 1));
    let initial = state.date_time_picker.unwrap();
    let area = Rect::new(0.0, 0.0, 900.0, 600.0);
    let layout = layout(&state, area);
    assert!(layout
        .entries
        .iter()
        .any(|(_, hit)| *hit == Hit::DateTimeShiftMonth(-1)));
    assert!(layout
        .entries
        .iter()
        .any(|(_, hit)| *hit == Hit::DateTimeConfirm));
    state.activate(Hit::DateTimeConfirm);
    let saved = state.table().records[0].values[&state.table().fields[1].id]
        .as_str()
        .unwrap();
    let expected = initial.display().replace(' ', "T");
    assert_eq!(saved, expected);
    assert!(state.date_time_picker.is_none());

    let raw = serialize_base_document(&state.document).expect("confirmed time serializes");
    let path_dir = tempfile::tempdir().unwrap();
    let path = path_dir.path().join("time-point.mcb");
    std::fs::write(&path, raw).unwrap();
    let reopened_raw = std::fs::read_to_string(&path).unwrap();
    let reopened = State::parse(reopened_raw).expect("saved time reopens without a dirty diff");
    assert!(!reopened.has_unsaved_changes());
    assert_eq!(
        reopened.table().records[0].values[&reopened.table().fields[1].id],
        json!(expected)
    );

    state.activate(Hit::Cell(0, 1));
    state.activate(Hit::DateTimeAdjust(DateTimePart::Year, 1));
    let selected = state.date_time_picker.unwrap();
    assert_eq!(selected.year, initial.year + 1);
    state.activate(Hit::DateTimeConfirm);
    let saved = state.table().records[0].values[&state.table().fields[1].id]
        .as_str()
        .unwrap();
    assert_eq!(saved, selected.display().replace(' ', "T"));
}
#[test]
fn viewing_mode_keeps_cells_read_only() {
    let mut seed = state();
    seed.activate(Hit::NewRecord);
    seed.submit(Edit::Cell(0, 0), "学习主题").unwrap();
    seed.submit(Edit::NewField(FieldType::Checkbox), "完成")
        .unwrap();
    seed.submit(Edit::NewField(FieldType::Reference), "笔记")
        .unwrap();
    seed.submit(Edit::ReferenceLink(0, 2), "inkcove://open?path=note.md")
        .unwrap();
    let mut state = State::parse(serialize_base_document(&seed.document).unwrap()).unwrap();
    state.editing = false;
    let before = state.document.clone();
    assert!(!state.editing);
    assert!(state.activate(Hit::Cell(0, 0)).is_none());
    assert!(state.activate(Hit::Cell(0, 1)).is_none());
    assert!(state.activate(Hit::NewRecord).is_none());
    assert_eq!(state.document, before);
    assert!(!state.dirty);
    state.activate(Hit::Record(0));
    assert_eq!(state.detail, Some(0));
    state.activate(Hit::OpenReference(0, 2, 0));
    assert_eq!(
        state.action.take(),
        Some(Action::Open("inkcove://open?path=note.md".into()))
    );
    state.activate(Hit::ToggleEditing);
    state.activate(Hit::Cell(0, 1));
    assert_eq!(
        state.table().records[0].values[&state.table().fields[1].id],
        json!(true)
    );
}
#[test]
fn resize_drag_persists_width_and_scrollbar_moves_only_horizontal_offset() {
    let mut state = state();
    for index in 0..5 {
        state
            .submit(Edit::NewField(FieldType::Text), &format!("字段{index}"))
            .unwrap();
    }
    let area = Rect::new(0.0, 0.0, 650.0, 500.0);
    let l = layout(&state, area);
    let resize = l
        .entries
        .iter()
        .find(|(_, hit)| *hit == Hit::Resize(0))
        .unwrap()
        .0;
    assert!(state.pointer_down(area, resize.left + 4.0, resize.top + 10.0));
    state.drag_to(area, resize.left + 104.0);
    assert!(state.end_drag());
    assert_eq!(state.table().fields[0].width, Some(280.0));
    let restored = State::parse(serialize_base_document(&state.document).unwrap()).unwrap();
    assert_eq!(restored.table().fields[0].width, Some(280.0));
    let l = layout(&state, area);
    let thumb = l.scroll_thumb.unwrap();
    let track = l.scroll_track.unwrap();
    assert!(state.pointer_down(area, thumb.left + 4.0, thumb.top + 4.0));
    state.drag_to(area, track.right);
    assert!(state.scroll_x > 0.0);
    assert_eq!(state.scroll_y, 0.0);
    assert!(state.scroll_x <= layout(&state, area).max_x);
    state.end_drag();
}
#[test]
fn overlay_scrollbars_keep_cells_fixed_and_scroll_both_axes_without_dirtying_data() {
    let mut state = state();
    for index in 0..5 {
        state
            .submit(Edit::NewField(FieldType::Text), &format!("字段{index}"))
            .unwrap();
    }
    for _ in 0..80 {
        state.activate(Hit::NewRecord);
    }
    state.dirty = false;
    let saved = state.document.clone();
    let area = Rect::new(0.0, 0.0, 650.0, 500.0);
    let l = layout(&state, area);
    assert_eq!(l.scrollbars.len(), 2);
    for (axis, bar) in &l.scrollbars {
        assert!(area.contains(bar.thumb.left, bar.thumb.top));
        assert!(area.contains(bar.thumb.right, bar.thumb.bottom));
        state.pointer(area, bar.thumb.right - 1.0, bar.thumb.top + 2.0);
        let hovered = layout(&state, area);
        assert_eq!(hovered.body, l.body);
        assert_eq!(hovered.entries, l.entries);
        assert_eq!(state.scrollbars.hover, Some(*axis));
    }
    state.pointer(area, 100.0, 200.0);
    assert_eq!(state.scrollbars.hover, None);
    for axis in [Axis::Vertical, Axis::Horizontal] {
        let l = layout(&state, area);
        let b = l.scrollbars.iter().find(|(a, _)| *a == axis).unwrap().1;
        let before = (state.scroll_x, state.scroll_y);
        assert!(state.pointer_down(area, b.thumb.right - 1.0, b.thumb.top + 2.0));
        state.pointer(area, area.right + 100.0, area.bottom + 100.0);
        match axis {
            Axis::Vertical => {
                assert_eq!(state.scroll_y, l.max_y);
                assert_eq!(state.scroll_x, before.0);
            }
            Axis::Horizontal => {
                assert_eq!(state.scroll_x, l.max_x);
                assert_eq!(state.scroll_y, before.1);
            }
        }
        assert!(state.end_drag());
        state.pointer_leave();
        assert_eq!(state.scrollbars.hover, None);
    }
    assert_eq!(state.document, saved);
    assert!(!state.dirty);
    state.popup = Some(Popup::Table);
    assert!(layout(&state, area).scrollbars.is_empty());
    state.popup = None;
    state.detail = Some(0);
    assert!(layout(&state, area).scrollbars.is_empty());
}
#[test]
fn stable_record_reveal_bypasses_filters_without_mutating_saved_view() {
    let mut state = state();
    state.activate(Hit::NewRecord);
    state.activate(Hit::NewRecord);
    state.submit(Edit::Cell(1, 0), "定位记录").unwrap();
    state
        .submit(Edit::Filter(0, FilterOperator::Contains), "不匹配")
        .unwrap();
    assert!(state.visible_records().is_empty());
    let filter = state.view().filters.clone();
    let location = BaseLocation {
        table_id: state.table().id.clone(),
        record_id: Some(state.table().records[1].id.clone()),
        field_id: Some(state.table().fields[0].id.clone()),
    };
    state.editing = false;
    state.dirty = false;
    state.reveal(location).unwrap();
    assert_eq!(state.visible_records(), vec![0, 1]);
    assert_eq!(state.detail, Some(1));
    assert_eq!(state.selected, Some((1, 0)));
    assert_eq!(state.view().filters, filter);
    assert!(!state.dirty);
    state.activate(Hit::ClearLocation);
    assert!(state.visible_records().is_empty());
    assert!(state
        .reveal(BaseLocation {
            table_id: "missing".into(),
            ..Default::default()
        })
        .is_err());
}
#[test]
fn typed_edits_validate_before_changing_document() {
    let mut s = state();
    s.submit(Edit::NewField(FieldType::Progress), "百分比")
        .unwrap();
    s.activate(Hit::NewRecord);
    let f = s.table().fields.len() - 1;
    assert!(s.submit(Edit::Cell(0, f), "120").is_err());
    assert!(s.table().records[0].values.is_empty());
    s.submit(Edit::Cell(0, f), "42").unwrap();
    assert_eq!(
        s.table().records[0].values[&s.table().fields[f].id],
        json!(42.0)
    );
    for input in ["NaN", "inf", "1e999"] {
        assert!(s
            .submit(Edit::Filter(f, FilterOperator::Equals), input)
            .is_err());
    }
    assert!(s.view().filters.is_empty());
}
#[test]
fn removing_select_option_clears_records_and_round_trips() {
    let mut s = state();
    s.submit(Edit::NewField(FieldType::MultiSelect), "标签")
        .unwrap();
    let f = s.table().fields.len() - 1;
    s.submit(Edit::NewOption(f), "自定义标签").unwrap();
    s.activate(Hit::NewRecord);
    s.choose(Choice::ToggleOption(0, f, 0));
    assert!(!s.table().records[0].values.is_empty());
    let field = &s.table().fields[f];
    let field_id = field.id.clone();
    let option_id = field.options[0].id.clone();
    s.view_mut().filters.push(BaseFilter {
        field_id,
        operator: FilterOperator::Equals,
        value: Some(json!([option_id])),
        ..Default::default()
    });
    s.submit(Edit::DeleteOption(f, 0), "").unwrap();
    assert!(s.view().filters.is_empty());
    let raw = serialize_base_document(&s.document).unwrap();
    let restored = State::parse(raw).unwrap();
    assert_eq!(
        restored.table().records[0].values[&restored.table().fields[f].id],
        json!([])
    );
}
#[test]
fn view_filters_and_board_groups_use_option_ids() {
    let mut s = state();
    s.submit(Edit::NewField(FieldType::SingleSelect), "分类")
        .unwrap();
    let f = s.table().fields.len() - 1;
    s.submit(Edit::NewOption(f), "标签").unwrap();
    s.activate(Hit::NewRecord);
    s.activate(Hit::NewRecord);
    s.choose(Choice::ToggleOption(0, f, 0));
    s.submit(Edit::NewView(ViewType::Board), "看板").unwrap();
    assert_eq!(
        s.groups()
            .iter()
            .map(|(_, rows)| rows.len())
            .collect::<Vec<_>>(),
        vec![1, 1]
    );
    s.submit(Edit::Filter(f, FilterOperator::Equals), "标签")
        .unwrap();
    assert_eq!(s.visible_records(), vec![0]);
    s.submit(Edit::DeleteField(f), "").unwrap();
    assert!(s.view().filters.is_empty());
    assert!(s.view().group_by.is_none());
}
#[test]
fn existing_field_type_menu_converts_values_and_previews_destructive_changes() {
    let mut s = state();
    s.activate(Hit::NewRecord);
    s.submit(Edit::Cell(0, 0), "自定标签").unwrap();
    let id = s.table().fields[0].id.clone();
    s.activate(Hit::Field(0));
    let dropdown = s
        .menu_items()
        .iter()
        .position(|item| item.label == "字段类型 · 下拉菜单")
        .unwrap();
    assert!(s.activate(Hit::Menu(dropdown)).is_none());
    assert_eq!(s.table().fields[0].field_type, FieldType::SingleSelect);
    assert_eq!(
        format_cell_value(&s.table().fields[0], &s.table().records[0].values[&id]),
        "自定标签"
    );
    let before = s.document.clone();
    let dirty = s.dirty;
    let prompt = s.choose(Choice::SetType(0, FieldType::DateTime)).unwrap();
    assert!(prompt.description.contains("清空 1 个"));
    assert_eq!(s.document, before);
    assert_eq!(s.dirty, dirty);
    // 取消提示无需回滚：只有确认提交才改动数据。
    s.submit(prompt.edit, "").unwrap();
    assert_eq!(s.table().fields[0].field_type, FieldType::DateTime);
    assert!(s.table().records[0].values[&id].is_null());
    s.submit(Edit::Cell(0, 0), "2026-09-12T09:15").unwrap();
    assert!(s.choose(Choice::SetType(0, FieldType::DateRange)).is_none());
    assert_eq!(
        s.table().records[0].values[&id],
        json!(["2026-09-12T09:15", "2026-09-12T09:15"])
    );
}
#[test]
fn time_cell_dialogs_validate_and_roundtrip_canonical_values() {
    let mut s = state();
    s.submit(Edit::NewField(FieldType::DateTime), "时间点")
        .unwrap();
    s.submit(Edit::NewField(FieldType::DateRange), "时间段")
        .unwrap();
    s.activate(Hit::NewRecord);
    s.submit(Edit::Cell(0, 1), "2026-09-12 09:15").unwrap();
    s.submit(Edit::Cell(0, 2), "2026-09-12 09:15 至 2026-09-13 17:00")
        .unwrap();
    let before = s.document.clone();
    assert!(s
        .submit(Edit::Cell(0, 2), "2026-09-13 17:00 至 2026-09-12 09:15")
        .is_err());
    assert_eq!(s.document, before);
    assert!(s.submit(Edit::Cell(0, 1), "2026-09-12T25:00").is_err());
    assert_eq!(s.document, before);
    s.cell_edit_mode = CellEditMode::Modal;
    let prompt = s.activate(Hit::Cell(0, 2)).unwrap();
    assert_eq!(
        prompt.value.as_deref(),
        Some("2026-09-12 09:15 至 2026-09-13 17:00")
    );
    s.submit(
        Edit::Filter(2, FilterOperator::Equals),
        prompt.value.as_deref().unwrap(),
    )
    .unwrap();
    assert_eq!(s.visible_records(), vec![0]);
    let raw = serialize_base_document(&s.document).unwrap();
    assert_eq!(State::parse(raw).unwrap().document, s.document);
}
#[test]
fn grid_and_board_draw_colored_pills_with_matching_edit_hits() {
    use super::super::draw::DrawCmd;
    let mut s = state();
    s.submit(Edit::NewField(FieldType::SingleSelect), "状态")
        .unwrap();
    let group_f = s.table().fields.len() - 1;
    s.submit(Edit::NewOption(group_f), "进行中").unwrap();
    s.submit(Edit::NewField(FieldType::SingleSelect), "标签")
        .unwrap();
    let f = s.table().fields.len() - 1;
    s.submit(Edit::NewOption(f), "自定内容").unwrap();
    s.activate(Hit::NewRecord);
    s.choose(Choice::ToggleOption(0, group_f, 0));
    s.choose(Choice::ToggleOption(0, f, 0));
    s.submit(Edit::NewView(ViewType::Board), "卡片").unwrap();
    let area = Rect::new(0.0, 0.0, 1000.0, 700.0);
    for dark in [false, true] {
        let palette = super::super::theme::tokens().palette(dark);
        for v in 0..2 {
            s.activate(Hit::View(v));
            let l = layout(&s, area);
            let mut list = DrawList::new();
            paint(&mut list, area, &s, &l, palette);
            assert!(list.cmds().iter().any(|cmd| matches!(
                cmd,
                DrawCmd::Text { text, .. } | DrawCmd::ScaledText { text, .. }
                    if text == "自定内容"
            )));
            let color = theme::mix(option_color(OptionColor::Blue), palette.background, 0.18);
            assert!(list.cmds().iter().any(|cmd| matches!(
                cmd,
                DrawCmd::Surface { color: c, radius, .. }
                    if *c == color && *radius == theme::RADIUS_SMALL
            )));
            let (r, _) = l
                .entries
                .iter()
                .find(|(_, hit)| *hit == Hit::Cell(0, f))
                .unwrap();
            assert_eq!(
                l.hit((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0),
                Some(Hit::Cell(0, f))
            );
            if v == 1 {
                assert!(
                    !l.entries
                        .iter()
                        .any(|(_, hit)| *hit == Hit::Cell(0, group_f)),
                    "board cards should hide the active group_by column tag"
                );
            }
            assert!(!list.cmds().iter().any(|cmd|matches!(cmd,DrawCmd::Text{text,..}if text.contains("mochi-base")||text.contains(&s.table().fields[f].id))));
            list.finish().unwrap();
        }
    }
}
#[test]
fn large_grid_only_draws_visible_records() {
    let mut s = state();
    for _ in 0..10000 {
        s.table_mut().records.push(BaseRecord {
            id: create_id("rec"),
            ..Default::default()
        });
    }
    let area = Rect::new(0.0, 0.0, 1000.0, 700.0);
    let l = layout(&s, area);
    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        &s,
        &l,
        super::super::theme::tokens().palette(false),
    );
    assert!(
        l.entries
            .iter()
            .filter(|(_, hit)| matches!(hit, Hit::Record(_)))
            .count()
            < 20
    );
    assert!(list.cmds().len() < 400);
    list.finish().unwrap();
}
#[test]
fn grid_row_height_is_per_view_persisted_and_drives_layout() {
    let mut s = state();
    for _ in 0..20 {
        s.table_mut().records.push(BaseRecord {
            id: create_id("rec"),
            ..Default::default()
        });
    }
    let area = Rect::new(0.0, 0.0, 900.0, 400.0);
    let default_max = layout(&s, area).max_y;
    s.choose(Choice::SetRowHeight(64.0));
    assert_eq!(s.view().row_height, Some(64.0));
    assert!(layout(&s, area).max_y > default_max);
    let raw = serialize_base_document(&s.document).unwrap();
    let restored = State::parse(raw).unwrap();
    assert_eq!(grid_row_height(&restored), 64.0);
}
#[test]
fn view_tools_remain_usable_above_bottom_table_tabs_without_search_save_or_status_footer() {
    let mut state =
        State::parse(serialize_base_document(&create_base_document()).unwrap()).unwrap();
    state.editing = false;
    let area = Rect::new(0.0, 0.0, 900.0, 600.0);
    let l = layout(&state, area);
    assert!(l.entries.iter().all(|(_, hit)| !matches!(
        hit,
        Hit::Search | Hit::Save | Hit::NewRecord | Hit::NewField
    )));
    assert!(l.body.top <= 80.0);
    assert!((l.body.bottom - 556.0).abs() < 0.1);
    let tables_menu = l.rect_of(Hit::TablesMenu).unwrap();
    let table = l.rect_of(Hit::TablesMenu).unwrap();
    assert!(tables_menu.top > l.body.bottom);
    assert_eq!(tables_menu.top, table.top);
    assert!(table.bottom <= area.bottom);
    assert_eq!(
        l.hit(
            (table.left + table.right) / 2.0,
            (table.top + table.bottom) / 2.0
        ),
        Some(Hit::TablesMenu)
    );
    assert!(l.rect_of(Hit::ViewsMenu).is_some());
    assert!(l.rect_of(Hit::View(0)).is_some());
    let filter = l.rect_of(Hit::Filter).unwrap();
    let sort = l.rect_of(Hit::Sort).unwrap();
    let edit = l.rect_of(Hit::ToggleEditing).unwrap();
    let automation = l.rect_of(Hit::Automations).unwrap();
    assert!(automation.bottom <= l.body.top);
    assert!(automation.intersect(&edit).is_empty());
    assert!(automation.intersect(&sort).is_empty());
    assert!(filter.bottom <= l.body.top);
    assert!(filter.intersect(&sort).is_empty());
    assert!(edit.intersect(&sort).is_empty());
    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        &state,
        &l,
        super::super::theme::tokens().palette(false),
    );
    let texts: Vec<String> = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            super::super::draw::DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    for rect in [edit, filter, sort] {
        assert!(state
            .toolbar_tooltip(area, rect.left + 4.0, rect.top + 4.0)
            .is_some());
    }
    // Frequently used filter and sort controls carry visible labels.
    assert!(texts.iter().any(|text| text == "筛选"));
    assert!(texts.iter().any(|text| text == "排序"));
    assert!(texts.iter().all(|text| {
        !text.contains("条记录") && !text.contains("已保存") && text != "搜索" && text != "编辑表格"
    }));
    state.activate(Hit::ToggleEditing);
    let editing = layout(&state, area);
    assert_eq!(
        editing.body.top, l.body.top,
        "mode changes must not move the grid"
    );
    assert!(editing
        .entries
        .iter()
        .any(|(_, hit)| *hit == Hit::NewRecord));
    state.activate(Hit::Filter);
    let open = layout(&state, area);
    let menu = open.menu.unwrap();
    let filter = open.rect_of(Hit::Filter).unwrap();
    assert!(menu.top >= filter.bottom);
    assert!(menu.left >= area.left && menu.right <= area.right);
}
#[test]
fn search_cells_match_display_text_and_focus_without_opening_details() {
    let mut state = state();
    state.activate(Hit::NewRecord);
    state.submit(Edit::Cell(0, 0), "KMP 算法").unwrap();
    state.activate(Hit::NewRecord);
    state.submit(Edit::Cell(1, 0), "两数之和").unwrap();
    let hits = state.search_cells("kmp");
    assert_eq!(hits, vec![(0, 0, 0)]);
    state.focus_cell(0, 1, 0, Rect::new(0.0, 0.0, 900.0, 600.0));
    assert_eq!(state.selected, Some((1, 0)));
    assert!(state.detail.is_none());
    assert!(state.search_cells("不存在").is_empty());
}

#[test]
fn cell_edit_mode_defaults_to_anchored_and_switches_from_more_menu() {
    use super::super::draw::{DrawCmd, DrawList};
    let mut s = state();
    s.activate(Hit::NewRecord);
    assert_eq!(s.cell_edit_mode, CellEditMode::Anchored);

    let area = Rect::new(0.0, 0.0, 1000.0, 700.0);
    s.activate(Hit::MoreToolbar);
    let open = layout(&s, area);
    assert!(open.edit_mode_bar.is_some());
    for mode in CellEditMode::ALL {
        assert!(
            open.rect_of(Hit::CellEditMode(mode)).is_some(),
            "missing hit for {mode:?}"
        );
    }
    let palette = super::super::theme::tokens().palette(false);
    let mut list = DrawList::new();
    paint(&mut list, area, &s, &open, palette);
    let has_label = list.cmds().iter().any(|cmd| match cmd {
        DrawCmd::Text { text, .. } | DrawCmd::ScaledText { text, .. } => {
            text.contains("编辑形式：")
        }
        _ => false,
    });
    assert!(has_label, "more toolbar menu must show 编辑形式： label");

    // 1. Anchored (default): clicking cell opens anchored inline edit without modal prompt.
    assert!(s.activate(Hit::MoreToolbar).is_none());
    s.activate(Hit::Body);
    assert!(s.activate(Hit::Cell(0, 0)).is_none());
    assert_eq!(
        s.inline_edit.as_ref().map(|e| e.mode),
        Some(CellEditMode::Anchored)
    );
    assert!(layout(&s, area).anchored_edit.is_some());
    s.inline_edit
        .as_mut()
        .unwrap()
        .field_input
        .set_text("吸附编辑");
    assert_eq!(s.commit_inline_edit(), Ok(true));
    assert_eq!(
        s.table().records[0].values.get(&s.table().fields[0].id),
        Some(&json!("吸附编辑"))
    );

    // 2. TopBar: reserves top bar below toolbar and edits in place.
    s.activate(Hit::CellEditMode(CellEditMode::TopBar));
    assert_eq!(s.cell_edit_mode, CellEditMode::TopBar);
    let top_lay = layout(&s, area);
    assert!(top_lay.top_bar.is_some());
    assert!(top_lay.top_bar_input.is_some());
    assert!(s.activate(Hit::Cell(0, 0)).is_none());
    assert_eq!(
        s.inline_edit.as_ref().map(|e| e.mode),
        Some(CellEditMode::TopBar)
    );
    s.inline_edit
        .as_mut()
        .unwrap()
        .field_input
        .set_text("顶部编辑");
    assert_eq!(s.commit_inline_edit(), Ok(true));
    assert_eq!(
        s.table().records[0].values.get(&s.table().fields[0].id),
        Some(&json!("顶部编辑"))
    );

    // 3. RightPanel: emits OpenRightPanelEdit and prepares inline edit for sidebar.
    s.activate(Hit::CellEditMode(CellEditMode::RightPanel));
    assert_eq!(s.cell_edit_mode, CellEditMode::RightPanel);
    assert_eq!(s.action.take(), Some(Action::OpenRightPanelEdit));
    assert!(s.activate(Hit::Cell(0, 0)).is_none());
    assert_eq!(s.action.take(), Some(Action::OpenRightPanelEdit));
    assert_eq!(
        s.inline_edit.as_ref().map(|e| e.mode),
        Some(CellEditMode::RightPanel)
    );

    // 4. Modal: clicking cell returns a dialog prompt.
    s.activate(Hit::CellEditMode(CellEditMode::Modal));
    assert_eq!(s.cell_edit_mode, CellEditMode::Modal);
    let prompt = s.activate(Hit::Cell(0, 0)).unwrap();
    assert_eq!(prompt.value.as_deref(), Some("顶部编辑"));
}

#[test]
fn clicking_blank_space_clears_selected_cell_and_commits_inline_edit() {
    let mut s = state();
    s.activate(Hit::NewRecord);
    assert!(s.activate(Hit::Cell(0, 0)).is_none());
    assert_eq!(s.selected, Some((0, 0)));
    s.inline_edit
        .as_mut()
        .unwrap()
        .field_input
        .set_text("失焦提交");

    s.activate(Hit::Body);
    assert_eq!(s.selected, None);
    assert!(s.inline_edit.is_none());
    assert_eq!(
        s.table().records[0].values.get(&s.table().fields[0].id),
        Some(&json!("失焦提交"))
    );
}

#[test]
fn field_types_are_hidden_by_default_and_toggleable() {
    use super::super::draw::{DrawCmd, DrawList};
    let mut s = state();
    assert!(!s.show_field_types);
    let area = Rect::new(0.0, 0.0, 900.0, 600.0);
    let palette = super::super::theme::tokens().palette(false);

    let mut list = DrawList::new();
    let l = layout(&s, area);
    paint(&mut list, area, &s, &l, palette);
    let texts: Vec<&str> = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Text { text, .. } | DrawCmd::ScaledText { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let first_name = s.table().fields[0].name.clone();
    let first_type = type_name(s.table().fields[0].field_type);
    let expected_hidden = format!("{first_name} ▾");
    let expected_shown = format!("{first_name} · {first_type}");
    assert!(texts.iter().any(|t| *t == expected_hidden));
    assert!(!texts.iter().any(|t| t.contains(&expected_shown)));

    s.choose(Choice::ToggleFieldTypes);
    assert!(s.show_field_types);
    let mut list2 = DrawList::new();
    paint(&mut list2, area, &s, &layout(&s, area), palette);
    let has_type = list2.cmds().iter().any(|cmd| match cmd {
        DrawCmd::Text { text, .. } | DrawCmd::ScaledText { text, .. } => {
            text.contains(&expected_shown)
        }
        _ => false,
    });
    assert!(has_type);
}

#[test]
fn auto_row_height_adapts_to_tallest_cell_and_respects_max_cap() {
    let mut s = state();
    s.activate(Hit::NewRecord);
    s.activate(Hit::NewRecord);
    s.submit(Edit::Cell(0, 0), "短文本").unwrap();
    s.submit(
        Edit::Cell(1, 0),
        "这是一段非常长非常长会自动换行的多行文本内容，用来验证自适应行高会根据当前行最高单元格自动撑开并且受到上限约束。\n第二行内容\n第三行内容\n第四行内容\n第五行内容",
    )
    .unwrap();

    s.choose(Choice::SetAutoRowHeight);
    assert!(s.view().auto_row_height);
    let area = Rect::new(0.0, 0.0, 900.0, 600.0);
    let lay = layout(&s, area);
    let grid = lay.grid.as_ref().unwrap();
    let h0 = grid.rows[0].end - grid.rows[0].start;
    let h1 = grid.rows[1].end - grid.rows[1].start;
    assert!(h1 > h0, "tallest cell should expand row 1 ({h1} > {h0})");
    assert!(h1 <= DEFAULT_AUTO_MAX_ROW_HEIGHT + 0.5);

    s.submit(Edit::MaxRowHeight, "96").unwrap();
    assert_eq!(s.view().max_row_height, Some(96.0));
    let lay_capped = layout(&s, area);
    let grid_capped = lay_capped.grid.as_ref().unwrap();
    let h1_capped = grid_capped.rows[1].end - grid_capped.rows[1].start;
    assert!(h1_capped <= 96.5);

    let raw = serialize_base_document(&s.document).unwrap();
    let restored = State::parse(raw).unwrap();
    assert!(restored.view().auto_row_height);
    assert_eq!(restored.view().max_row_height, Some(96.0));
}

#[test]
fn anchored_inline_edit_grows_multiline_and_suppresses_hover_preview() {
    let mut s = state();
    s.activate(Hit::NewRecord);
    s.submit(Edit::Cell(0, 0), "预览测试文本").unwrap();
    let area = Rect::new(0.0, 0.0, 900.0, 600.0);
    let palette = super::super::theme::tokens().palette(false);

    // 悬停普通单元格但正在内联编辑时，不绘制悬浮预览气泡。
    s.activate(Hit::Cell(0, 0));
    assert!(s.inline_edit.is_some());
    let single_h = layout(&s, area).anchored_edit.unwrap().height();

    s.inline_edit
        .as_mut()
        .unwrap()
        .field_input
        .set_text("第一行\n第二行\n第三行\n第四行");
    let multi_rect = layout(&s, area).anchored_edit.unwrap();
    assert!(
        multi_rect.height() > single_h + 30.0,
        "anchored multiline box should expand downward ({} > {})",
        multi_rect.height(),
        single_h
    );

    s.hover = Some(Hit::Cell(0, 0));
    let mut list = DrawList::new();
    paint(&mut list, area, &s, &layout(&s, area), palette);
    let preview_count = list
        .cmds()
        .iter()
        .filter(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == "预览测试文本"))
        .count();
    assert_eq!(
        preview_count, 0,
        "hover preview tooltip must not overlap active inline editor"
    );
}

#[test]
fn more_toolbar_edit_mode_icons_and_hover_tooltips_work() {
    let mut s = state();
    let area = Rect::new(0.0, 0.0, 900.0, 600.0);
    let palette = super::super::theme::tokens().palette(false);
    s.activate(Hit::MoreToolbar);
    let l = layout(&s, area);
    assert_eq!(l.edit_mode_hits.len(), 4);

    let expected = [
        (CellEditMode::Modal, "弹窗编辑"),
        (CellEditMode::Anchored, "吸附式编辑框"),
        (CellEditMode::TopBar, "顶部编辑栏"),
        (CellEditMode::RightPanel, "右侧编辑栏"),
    ];
    for (idx, (mode, label)) in expected.into_iter().enumerate() {
        let (btn, actual_mode) = l.edit_mode_hits[idx];
        assert_eq!(actual_mode, mode);
        assert_eq!(mode.label(), label);
        let cx = (btn.left + btn.right) * 0.5;
        let cy = (btn.top + btn.bottom) * 0.5;
        assert!(s.pointer(area, cx, cy));
        assert_eq!(s.hover, Some(Hit::CellEditMode(mode)));

        let mut list = DrawList::new();
        paint(&mut list, area, &s, &layout(&s, area), palette);
        assert!(
            list.cmds()
                .iter()
                .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == label)),
            "expected hover tooltip '{label}' for mode {mode:?}"
        );
    }
}

#[test]
fn top_bar_shows_excel_coordinate_and_resizes_vertically_with_range_selection() {
    let mut s = state();
    s.activate(Hit::NewRecord);
    s.activate(Hit::NewRecord);
    s.cell_edit_mode = CellEditMode::TopBar;
    s.selected = Some((1, 0));
    let area = Rect::new(0.0, 0.0, 900.0, 600.0);
    let palette = super::super::theme::tokens().palette(false);

    assert_eq!(cell_coordinate_label(&s, 0, 0), "A1");
    assert_eq!(cell_coordinate_label(&s, 1, 0), "A2");
    assert_eq!(col_letters(25), "Z");
    assert_eq!(col_letters(26), "AA");

    let mut list = DrawList::new();
    let l = layout(&s, area);
    paint(&mut list, area, &s, &l, palette);
    assert!(list
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == "A2")));
    assert!(list
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == "fx")));

    // 拖拽底部边框调整高度
    let resize_rect = l.top_bar_resize.unwrap();
    let rx = (resize_rect.left + resize_rect.right) * 0.5;
    let ry = (resize_rect.top + resize_rect.bottom) * 0.5;
    assert!(s.pointer_down(area, rx, ry));
    assert!(s.top_bar_resizing());
    assert!(s.drag_to_xy(area, rx, ry + 48.0));
    assert!((s.top_bar_height - 80.0).abs() < 1.0);
    s.end_drag();

    // 多选单元格区域
    s.selection_end = Some((0, 0));
    assert_eq!(s.selected_visible_range(), Some((0, 1, 0, 0)));
    s.activate(Hit::Body);
    assert_eq!(s.selected, None);
    assert_eq!(s.selection_end, None);
}

#[test]
fn auto_row_height_virtualizes_1500_records_lazily_within_50ms() {
    let mut doc = create_base_document();
    let desc_field = create_base_field(FieldType::Text, "详情摘要");
    let title_id = doc.tables[0].fields[0].id.clone();
    let desc_id = desc_field.id.clone();
    doc.tables[0].fields.push(desc_field);
    doc.tables[0].views[0].auto_row_height = true;

    let area = Rect::new(0.0, 0.0, 1080.0, 720.0);
    let palette = super::super::theme::tokens().palette(false);

    // Empty table with auto_row_height must also layout cleanly.
    let empty_state = State::parse(serialize_base_document(&doc).unwrap()).unwrap();
    assert_eq!(layout(&empty_state, area).grid.unwrap().rows.len(), 0);

    for i in 0..1500 {
        let mut rec = BaseRecord {
            id: format!("rec_{i}"),
            ..Default::default()
        };
        rec.values
            .insert(title_id.clone(), json!(format!("高频词条 #{i}")));
        rec.values.insert(
            desc_id.clone(),
            json!(format!(
                "第 {i} 条长文本词义解析与真题例句汇总，用于验证自适应行高按视口按需测量与缓存。\n第二行补充说明 {i}。\n第三行搭配用法 {i}。"
            )),
        );
        doc.tables[0].records.push(rec);
    }

    let mut s = State::parse(serialize_base_document(&doc).unwrap()).unwrap();
    // Warm up font shaping cache once before timing steady-state initial viewport layout+paint.
    let _ = text::wrap_source("预热字体排版", TextStyle::Table, 160.0);

    let start = std::time::Instant::now();
    let mut list = DrawList::new();
    let lay = layout(&s, area);
    paint(&mut list, area, &s, &lay, palette);
    let elapsed = start.elapsed();

    let measured_initial = s.measured_auto_row_count();
    assert!(
        measured_initial > 0 && measured_initial < 90,
        "expected only viewport + overscan rows to be measured out of 1500, got {measured_initial}"
    );
    assert!(
        elapsed.as_millis() < 50,
        "layout + paint on 1500 auto-height rows took {elapsed:?} (>= 50ms)"
    );

    // Subsequent pointer move / frame at same scroll position does 0 new row height measurements.
    assert!(s.pointer(area, 220.0, 180.0));
    let lay2 = layout(&s, area);
    let mut list2 = DrawList::new();
    paint(&mut list2, area, &s, &lay2, palette);
    assert_eq!(s.measured_auto_row_count(), measured_initial);
}

#[test]
fn folder_projection_duplicate_record_and_protected_columns_work() {
    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    std::fs::write(dir.join("周会纪要.md"), "---\nstatus: 在读\n---\n\n内容\n").unwrap();
    std::fs::write(dir.join("架构图.png"), b"\x89PNG\r\n\x1a\n").unwrap();

    let (_, doc) = mochi_core::folder_base::ensure_folder_base_sidecar(&dir).unwrap();
    let mut s = State::parse(serialize_base_document(&doc).unwrap()).unwrap();

    // 1. 主标题列与派生列（文件类型、子目录）在列菜单中不提供「删除字段」与「字段类型切换」
    let title_idx = s
        .table()
        .fields
        .iter()
        .position(mochi_core::folder_base::is_file_name_field)
        .unwrap();
    let kind_idx = s
        .table()
        .fields
        .iter()
        .position(|f| {
            mochi_core::folder_base::is_derived_folder_field(f)
                && f.field_type == FieldType::SingleSelect
        })
        .unwrap();
    let sub_idx = s
        .table()
        .fields
        .iter()
        .position(|f| {
            mochi_core::folder_base::is_derived_folder_field(f) && f.field_type == FieldType::Text
        })
        .unwrap();

    for col in [title_idx, kind_idx, sub_idx] {
        s.show(Popup::Field(col));
        let items = s.menu_items();
        assert!(
            !items.iter().any(|it| matches!(
                it.action,
                Choice::Edit(Edit::DeleteField(_)) | Choice::SetType(..)
            )),
            "protected folder column {col} must not expose DeleteField or SetType"
        );
    }

    // 2. 主标题列仍可编辑（用于重命名磁盘文件），派生列只读不可打开伪编辑框
    assert!(s.is_text_editable_cell(0, title_idx));
    assert!(!s.is_text_editable_cell(0, sub_idx));
    assert!(!s.is_text_editable_cell(0, kind_idx));
    s.popup = None;
    assert!(s.activate(Hit::Cell(0, sub_idx)).is_none());
    assert!(s.inline_edit.is_none());
    assert!(s.activate(Hit::Cell(0, kind_idx)).is_none());
    assert!(s.popup.is_none());

    // 3. 复制记录剥离 sourceFile 并追加「 副本」/「 Copy」，同时删除确认提示明确说明移入回收站
    let md_idx = s
        .table()
        .records
        .iter()
        .position(|r| {
            r.extra
                .get(mochi_core::folder_base::SOURCE_FILE_KEY)
                .and_then(Value::as_str)
                == Some("周会纪要.md")
        })
        .unwrap();
    s.choose(Choice::DuplicateRecord(md_idx));
    let dup = s.table().records.last().unwrap();
    assert!(!dup
        .extra
        .contains_key(mochi_core::folder_base::SOURCE_FILE_KEY));
    let dup_title = dup
        .values
        .get(&s.table().fields[title_idx].id)
        .and_then(Value::as_str)
        .unwrap();
    assert!(dup_title.ends_with(" 副本") || dup_title.ends_with(" Copy"));

    let del_prompt = s.prompt(Edit::DeleteRecord(md_idx));
    assert!(
        del_prompt.description.contains("回收站") || del_prompt.description.contains("Recycle Bin")
    );
}

#[test]
fn resolved_formula_and_timestamp_display_and_1500_card_kanban_caching_work() {
    let mut doc = create_base_document();
    let title_id = doc.tables[0].fields[0].id.clone();

    let mut status_field = create_base_field(FieldType::SingleSelect, "状态");
    status_field.options.push(BaseOption {
        id: "opt_todo".into(),
        label: "待办".into(),
        color: OptionColor::Blue,
        extra: Default::default(),
    });
    let status_id = status_field.id.clone();

    let mut formula_field = create_base_field(FieldType::Formula, "计算标签");
    formula_field.formula = Some("\"FX_OK\"".into());
    let created_field = create_base_field(FieldType::CreatedTime, "创建时间");

    // 把首列设成公式列以验证详情抽屉标题也能取到求值结果
    doc.tables[0].fields[0].field_type = FieldType::Formula;
    doc.tables[0].fields[0].formula = Some("\"动态主标题\"".into());
    doc.tables[0].fields.push(status_field);
    doc.tables[0].fields.push(formula_field);
    doc.tables[0].fields.push(created_field);

    let mut board_view = create_base_view("看板", ViewType::Board);
    board_view.group_by = Some(status_id.clone());
    let board_id = board_view.id.clone();
    doc.tables[0].views.push(board_view);

    for i in 0..1500 {
        let mut rec = BaseRecord {
            id: format!("rec_{i}"),
            ..Default::default()
        };
        rec.extra
            .insert("createdAt".into(), json!("2026-11-17T09:30"));
        rec.values.insert(title_id.clone(), Value::Null);
        rec.values.insert(status_id.clone(), json!("opt_todo"));
        doc.tables[0].records.push(rec);
    }

    let mut s = State::parse(serialize_base_document(&doc).unwrap()).unwrap();
    // 1. 搜索与 AI 上下文能命中 Formula 与 CreatedTime 计算结果
    assert!(!s.search_cells("fx_ok").is_empty());
    assert!(!s.search_cells("2026-11-17").is_empty());
    let ctx = s.cell_ai_context(0, 2).unwrap();
    assert!(ctx.title.contains("FX_OK"));
    assert!(ctx.content.contains("2026-11-17"));

    // 2. 详情抽屉标题展示首列公式求值结果
    let area = Rect::new(0.0, 0.0, 1080.0, 720.0);
    let palette = super::super::theme::tokens().palette(false);
    s.detail = Some(0);
    let mut detail_list = DrawList::new();
    paint_modal(&mut detail_list, area, &s, palette);
    assert!(detail_list
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text.contains("动态主标题"))));
    s.detail = None;

    // 3. 切到 1500 行看板视图：首帧仅测量视口附近的卡片，后续鼠标移动 0 次重算
    s.table_mut().active_view_id = Some(board_id);
    let lay = layout(&s, area);
    let mut board_list = DrawList::new();
    paint(&mut board_list, area, &s, &lay, palette);
    let measured = s.measured_board_card_count();
    assert!(
        measured > 0 && measured < 60,
        "expected lazy viewport board measurement (< 60 of 1500), got {measured}"
    );
    assert!(s.pointer(area, 120.0, 180.0));
    let lay2 = layout(&s, area);
    let mut board_list2 = DrawList::new();
    paint(&mut board_list2, area, &s, &lay2, palette);
    assert_eq!(s.measured_board_card_count(), measured);
}

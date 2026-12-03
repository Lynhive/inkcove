//! 多维表格原位编辑、键盘游标、常驻新建行列按钮与看板视图测试。
use super::*;
use crate::ui::draw::DrawCmd;

fn sample_state() -> State {
    let raw = serialize_base_document(&create_base_document()).unwrap();
    let mut s = State::parse(raw).unwrap();
    s.editing = true;
    s
}

#[test]
fn inline_cell_edit_mounts_textfield_without_modal_for_text_number_url_and_progress() {
    let mut s = sample_state();
    s.submit(Edit::NewField(FieldType::Number), "金额").unwrap();
    s.submit(Edit::NewField(FieldType::Url), "网址").unwrap();
    s.submit(Edit::NewField(FieldType::Progress), "进度")
        .unwrap();
    s.activate(Hit::NewRecord);
    s.saved_document = s.document.clone();
    s.dirty = false;

    for f in 0..4 {
        let prompt = if f == 3 {
            s.activate(Hit::ProgressInput(0, f))
        } else {
            s.activate(Hit::Cell(0, f))
        };
        assert!(prompt.is_none(), "field {f} should not open modal dialog");
        assert_eq!(s.action.take(), Some(Action::FocusInlineEdit));
        assert_eq!(
            s.inline_edit.as_ref().map(|e| (e.record, e.field, e.mode)),
            Some((0, f, CellEditMode::Anchored))
        );
        // Unchanged commit should not mark document dirty.
        assert!(!s.commit_inline_edit().unwrap());
        assert!(!s.has_unsaved_changes());
    }

    // Detail drawer also uses Anchored inline edit instead of Modal
    s.activate(Hit::Record(0));
    assert_eq!(s.detail, Some(0));
    assert!(s.activate(Hit::Cell(0, 0)).is_none());
    assert!(s.inline_edit.is_some());
    s.inline_edit
        .as_mut()
        .unwrap()
        .field_input
        .set_text("详情内直改");
    assert!(s.commit_inline_edit().unwrap());
    let f0_id = &s.table().fields[0].id;
    assert_eq!(
        s.table().records[0]
            .values
            .get(f0_id)
            .and_then(Value::as_str),
        Some("详情内直改")
    );
}

#[test]
fn grid_persistent_add_row_and_add_field_buttons_work_without_modals() {
    let mut s = sample_state();
    let area = Rect::new(0.0, 0.0, 960.0, 640.0);
    let l = layout(&s, area);
    let mut list = DrawList::new();
    paint(&mut list, area, &s, &l, theme::tokens().palette(false));

    assert!(l.entries.iter().any(|(_, h)| *h == Hit::GridAddRow));
    assert!(l.entries.iter().any(|(_, h)| *h == Hit::GridAddField));
    assert!(list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Text { text, .. } | DrawCmd::ScaledText { text, .. }
            if text == "+ 点击新建一行"
    )));

    // Click `+ 点击新建一行` -> appends row and activates inline edit on first cell
    assert!(s.activate(Hit::GridAddRow).is_none());
    assert_eq!(s.table().records.len(), 1);
    assert_eq!(s.selected, Some((0, 0)));
    assert!(s.inline_edit.is_some());

    // Click rightmost `+` column button -> opens anchored field menu and quick-adds without modal
    assert!(s.activate(Hit::GridAddField).is_none());
    assert_eq!(s.popup, Some(Popup::NewField));
    assert_eq!(s.popup_anchor, Some(Hit::GridAddField));
    assert!(s.activate(Hit::Menu(1)).is_none()); // FieldType::Number
    assert_eq!(s.table().fields.len(), 2);
    assert_eq!(s.table().fields[1].field_type, FieldType::Number);
    assert_eq!(s.selected, Some((0, 1)));
}

#[test]
fn grid_keyboard_cursor_moves_and_skips_hidden_columns() {
    let mut s = sample_state();
    s.submit(Edit::NewField(FieldType::Text), "隐藏列").unwrap();
    s.submit(Edit::NewField(FieldType::Text), "备注").unwrap();
    let hidden_id = s.table().fields[1].id.clone();
    s.view_mut().hidden_field_ids.push(hidden_id);
    s.activate(Hit::NewRecord);
    s.activate(Hit::NewRecord);

    let area = Rect::new(0.0, 0.0, 960.0, 640.0);
    assert_eq!(s.move_grid_cursor(area, 0, 0, false), Some((0, 0)));
    // Tab skips hidden field 1 and lands on field 2
    assert_eq!(s.step_horizontal_cursor(area, false), Some((0, 2)));
    // Tab at end of row 0 wraps to row 1 col 0
    assert_eq!(s.step_horizontal_cursor(area, false), Some((1, 0)));
    // Arrow keys roam across visible cells
    assert_eq!(s.move_grid_cursor(area, -1, 0, false), Some((0, 0)));
    assert_eq!(s.move_grid_cursor(area, 0, 1, false), Some((0, 2)));
    assert_eq!(s.move_grid_cursor(area, 1, 0, false), Some((1, 2)));
}

#[test]
fn board_promotes_primary_title_hides_group_and_empty_fields_and_drags_across_columns() {
    let mut s = sample_state();
    s.submit(Edit::NewField(FieldType::SingleSelect), "阶段")
        .unwrap();
    let status_f = 1;
    s.submit(Edit::NewOption(status_f), "待办").unwrap();
    s.submit(Edit::NewOption(status_f), "已完成").unwrap();
    s.submit(Edit::NewField(FieldType::Text), "负责人").unwrap();
    s.submit(Edit::NewField(FieldType::Text), "空备注").unwrap();

    s.activate(Hit::NewRecord);
    s.submit(Edit::Cell(0, 0), "重构看板卡片").unwrap();
    s.choose(Choice::ToggleOption(0, status_f, 0));
    s.submit(Edit::Cell(0, 2), "林鹤").unwrap();
    // field 3 ("空备注") intentionally left empty

    s.submit(Edit::NewView(ViewType::Board), "项目看板")
        .unwrap();
    let area = Rect::new(0.0, 0.0, 1080.0, 720.0);
    let l = layout(&s, area);
    let mut list = DrawList::new();
    paint(&mut list, area, &s, &l, theme::tokens().palette(false));

    // 1. Primary key promoted to card title; generic "记录 ···" is omitted.
    assert!(list
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == "重构看板卡片")));
    assert!(!list.cmds().iter().any(
        |cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == mochi_i18n::text("ui.base_view.record.menu"))
    ));

    // 2. Grouping field (status_f = 1) and empty field (3) are hidden on card; non-empty field (2) is shown
    assert!(l.entries.iter().any(|(_, h)| *h == Hit::Cell(0, 0)));
    assert!(!l.entries.iter().any(|(_, h)| *h == Hit::Cell(0, status_f)));
    assert!(l.entries.iter().any(|(_, h)| *h == Hit::Cell(0, 2)));
    assert!(!l.entries.iter().any(|(_, h)| *h == Hit::Cell(0, 3)));

    // 3. Drag card from column 0 ("待办") to column 1 ("已完成")
    let card_rect = l.rect_of(Hit::BoardCard(0)).unwrap();
    let start_x = (card_rect.left + card_rect.right) * 0.5;
    let start_y = (card_rect.top + card_rect.bottom) * 0.5;
    assert!(s.pointer_down(area, start_x, start_y));
    assert!(s.drag_to_xy(area, start_x + 280.0, start_y + 4.0));
    assert!(s.board_card_dragging());
    assert!(s.end_drag());
    let status_id = s.table().fields[status_f].id.clone();
    let done_opt_id = s.table().fields[status_f].options[1].id.clone();
    assert_eq!(
        s.table().records[0]
            .values
            .get(&status_id)
            .and_then(Value::as_str),
        Some(done_opt_id.as_str())
    );

    // 4. Per-column bottom `+ 新建` automatically populates that column's tag and starts inline title edit
    assert!(s.activate(Hit::BoardAddRecord(Some(0))).is_none());
    assert_eq!(s.table().records.len(), 2);
    let todo_opt_id = s.table().fields[status_f].options[0].id.clone();
    assert_eq!(
        s.table().records[1]
            .values
            .get(&status_id)
            .and_then(Value::as_str),
        Some(todo_opt_id.as_str())
    );
    assert_eq!(
        s.inline_edit.as_ref().map(|e| (e.record, e.field)),
        Some((1, 0))
    );
}

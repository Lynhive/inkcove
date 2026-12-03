//! 处理数据表弹出菜单的滚动和选项选择。
use super::*;
use crate::ui::interaction::ScrollState;
use crate::ui::zoom::anchored_pan_f32;

impl State {
    pub fn menu_input_active(&self) -> bool {
        self.popup
            .is_some_and(|popup| !matches!(popup, Popup::DateTime(..)))
    }

    /// Return an enabled action for the host's existing click dispatcher.
    pub fn menu_navigation_key(&mut self, area: Rect, key: u16) -> Option<Hit> {
        if !self.menu_input_active() {
            return None;
        }
        if key == 0x1b {
            self.close_menu();
            self.hover = None;
            return None;
        }
        let mut menu = layout(self, area).popup_menu?;
        match key {
            0x26 | 0x28 => {
                menu.move_selection(if key == 0x26 { -1 } else { 1 });
                self.sync_menu_interaction(&menu);
                self.hover = menu.hover.map(Hit::Menu);
                None
            }
            0x0d | 0x20 => menu
                .hover
                .filter(|index| menu.items.get(*index).is_some_and(|item| !item.disabled))
                .map(Hit::Menu),
            _ => None,
        }
    }

    pub fn zoom_at(&mut self, area: Rect, notches: f32, x: f32, y: f32) -> bool {
        if notches == 0.0 || !self.grid() || self.popup.is_some() || self.detail.is_some() {
            return false;
        }
        let before = layout(self, area);
        if !before.body.contains(x, y) {
            return false;
        }
        let Some(before_grid) = before.grid.as_ref() else {
            return false;
        };
        let old_scale = self.display_scale.clamp(0.65, 1.6);
        let next_scale = (old_scale * 1.12_f32.powf(notches.clamp(-10.0, 10.0))).clamp(0.65, 1.6);
        if (next_scale - old_scale).abs() < 0.001 {
            return false;
        }
        let ratio = next_scale / old_scale;
        let old_scroll_x = self.scroll_x;
        let old_scroll_y = self.scroll_y;
        let old_pan_x = before_grid.frozen_x - old_scroll_x;
        let old_pan_y = before_grid.frozen_y - old_scroll_y;
        self.display_scale = next_scale;
        let after = layout(self, area);
        let Some(after_grid) = after.grid.as_ref() else {
            return false;
        };
        if x > before_grid.frozen_x {
            let pan = anchored_pan_f32(old_pan_x, old_scale, next_scale, x);
            self.scroll_x = ScrollState::from_max(after.max_x).clamp(after_grid.frozen_x - pan);
        } else {
            self.scroll_x = ScrollState::from_max(after.max_x).clamp(old_scroll_x * ratio);
        }
        if y > before_grid.frozen_y {
            let pan = anchored_pan_f32(old_pan_y, old_scale, next_scale, y);
            self.scroll_y = ScrollState::from_max(after.max_y).clamp(after_grid.frozen_y - pan);
        } else {
            self.scroll_y = ScrollState::from_max(after.max_y).clamp(old_scroll_y * ratio);
        }
        true
    }

    pub fn scroll(&mut self, area: Rect, notches: f32, horizontal: bool) {
        let mut l = layout(self, area);
        if let Some(menu) = l.popup_menu.as_mut() {
            menu.scroll_by(notches * 96.0);
            self.sync_menu_interaction(menu);
            self.hover = None;
        } else if self.popup.is_some() {
            // Date/time controls have their own fixed-height picker.
        } else if self.detail.is_some() && !horizontal {
            self.detail_scroll =
                ScrollState::from_max(l.detail_max).clamp(self.detail_scroll - notches * 96.0);
        } else if horizontal {
            self.scroll_x = ScrollState::from_max(l.max_x).clamp(self.scroll_x - notches * 120.0);
        } else {
            self.scroll_y = ScrollState::from_max(l.max_y).clamp(self.scroll_y - notches * 96.0);
        }
    }

    pub fn activate(&mut self, hit: Hit) -> Option<Prompt> {
        if hit == Hit::ExportXlsx && self.exporting {
            return None;
        }
        if !self.editing
            && matches!(
                hit,
                Hit::NewTable
                    | Hit::NewView
                    | Hit::NewField
                    | Hit::NewRecord
                    | Hit::NewTemporaryDocument
                    | Hit::Field(_)
                    | Hit::RemoveReference(..)
                    | Hit::AddReference(..)
                    | Hit::GridAddRow
                    | Hit::GridAddField
                    | Hit::BoardAddRecord(_)
            )
        {
            return None;
        }
        if !matches!(
            hit,
            Hit::AnchoredInput | Hit::TopBarInput | Hit::CellEditMode(_)
        ) {
            let preserve_same_cell = match (hit, &self.inline_edit) {
                (Hit::Cell(r, f) | Hit::ProgressInput(r, f), Some(e)) => {
                    e.record == r && e.field == f
                }
                _ => false,
            };
            if !preserve_same_cell && self.inline_edit.is_some() {
                let _ = self.commit_inline_edit();
            }
        }
        match hit {
            Hit::Columns => self.show(Popup::Columns),
            Hit::Freeze => self.show(Popup::Freeze),
            Hit::ExportXlsx => self.action = Some(Action::ExportXlsx),
            Hit::Automations => {
                self.action = Some(Action::Automations);
            }
            Hit::Body => {
                self.popup = None;
                self.date_time_picker = None;
                let _ = self.commit_inline_edit();
                self.selected = None;
                self.selection_end = None;
            }
            Hit::TopBarResize => {}
            Hit::TopBarExpand => {
                self.top_bar_height = if self.top_bar_height > 40.0 {
                    32.0
                } else {
                    96.0
                };
            }
            Hit::Dismiss => {
                self.popup = None;
                self.date_time_picker = None;
            }
            Hit::CellEditMode(mode) => {
                let _ = self.commit_inline_edit();
                self.cell_edit_mode = mode;
                self.popup = None;
                if let Some((r, f)) = self.selected {
                    if self.editing && self.is_text_editable_cell(r, f) {
                        match mode {
                            CellEditMode::TopBar => {
                                self.begin_inline_edit(r, f, CellEditMode::TopBar);
                            }
                            CellEditMode::RightPanel => {
                                self.begin_inline_edit(r, f, CellEditMode::RightPanel);
                                self.action = Some(Action::OpenRightPanelEdit);
                            }
                            CellEditMode::Anchored | CellEditMode::Modal => {}
                        }
                    } else if mode == CellEditMode::RightPanel {
                        self.action = Some(Action::OpenRightPanelEdit);
                    }
                } else if mode == CellEditMode::RightPanel {
                    self.action = Some(Action::OpenRightPanelEdit);
                }
            }
            Hit::TopBarInput => {
                if self.editing {
                    if self.inline_edit.is_none() {
                        if let Some((r, f)) = self.selected {
                            if self.is_text_editable_cell(r, f) {
                                self.begin_inline_edit(r, f, CellEditMode::TopBar);
                            }
                        }
                    }
                    if self.inline_edit.is_some() {
                        self.action = Some(Action::FocusInlineEdit);
                    }
                }
            }
            Hit::AnchoredInput => {
                if self.editing && self.inline_edit.is_some() {
                    self.action = Some(Action::FocusInlineEdit);
                }
            }
            Hit::Table(i) => {
                if let Some(t) = self.document.tables.get(i) {
                    self.document.active_table_id = Some(t.id.clone());
                    self.scroll_x = 0.0;
                    self.scroll_y = 0.0;
                    self.popup = None;
                    self.detail = None;
                    self.selected = None;
                    self.selection_end = None;
                    self.located = None;
                    if self.editing {
                        self.changed();
                    }
                }
            }
            Hit::View(i) => {
                if let Some(v) = self.table().views.get(i) {
                    let id = v.id.clone();
                    self.table_mut().active_view_id = Some(id);
                    self.scroll_x = 0.0;
                    self.scroll_y = 0.0;
                    self.popup = None;
                    self.selection_end = None;
                    if self.editing {
                        self.changed();
                    }
                }
            }
            Hit::TablesMenu => self.show(Popup::Table),
            Hit::ViewsMenu => self.show(Popup::View),
            Hit::MoreToolbar => self.show(Popup::MoreToolbar),
            Hit::NewTable => return Some(self.prompt(Edit::NewTable)),
            Hit::NewView => self.show(Popup::NewView),
            Hit::NewField => {
                self.popup_anchor = None;
                self.show(Popup::NewField);
            }
            Hit::NewRecord => {
                let mut rec = BaseRecord {
                    id: create_id("rec"),
                    ..Default::default()
                };
                mochi_core::base::touch_record_created(&mut rec);
                self.table_mut().records.push(rec);
                self.changed();
            }
            Hit::GridAddRow => {
                let mut rec = BaseRecord {
                    id: create_id("rec"),
                    ..Default::default()
                };
                mochi_core::base::touch_record_created(&mut rec);
                let new_r = self.table().records.len();
                self.table_mut().records.push(rec);
                self.changed();
                if let Some(&first_f) = self.visible_fields().first() {
                    self.selected = Some((new_r, first_f));
                    self.selection_end = None;
                    if self.is_text_editable_cell(new_r, first_f)
                        && self.cell_edit_mode != CellEditMode::Modal
                    {
                        let mode = self.cell_edit_mode;
                        self.begin_inline_edit(new_r, first_f, mode);
                        self.action = Some(if mode == CellEditMode::RightPanel {
                            Action::OpenRightPanelEdit
                        } else {
                            Action::FocusInlineEdit
                        });
                    }
                }
            }
            Hit::GridAddField => {
                self.popup_anchor = Some(Hit::GridAddField);
                self.show(Popup::NewField);
            }
            Hit::BoardCard(r) => {
                let first_f = self.visible_fields().first().copied().unwrap_or(0);
                self.selected = Some((r, first_f));
                self.selection_end = None;
            }
            Hit::BoardAddRecord(opt_idx) => {
                let mut rec = BaseRecord {
                    id: create_id("rec"),
                    ..Default::default()
                };
                mochi_core::base::touch_record_created(&mut rec);
                if let Some(opt_i) = opt_idx {
                    if let Some((gid, oid)) = self
                        .view()
                        .group_by
                        .as_ref()
                        .and_then(|gid| self.table().fields.iter().find(|f| &f.id == gid))
                        .and_then(|f| f.options.get(opt_i).map(|o| (f.id.clone(), o.id.clone())))
                    {
                        rec.values.insert(gid, json!(oid));
                    }
                }
                let new_r = self.table().records.len();
                self.table_mut().records.push(rec);
                self.changed();
                if !self.table().fields.is_empty() {
                    self.selected = Some((new_r, 0));
                    self.selection_end = None;
                    if self.is_text_editable_cell(new_r, 0)
                        && self.cell_edit_mode != CellEditMode::Modal
                    {
                        self.begin_inline_edit(new_r, 0, CellEditMode::Anchored);
                        self.action = Some(Action::FocusInlineEdit);
                    }
                }
            }
            Hit::NewTemporaryDocument => {
                self.action = Some(Action::CreateTemporaryDocument);
            }
            Hit::Field(i) => self.show(Popup::Field(i)),
            Hit::Record(i) => {
                self.detail = Some(i);
                self.detail_scroll = 0.0;
                self.popup = None;
            }
            Hit::RecordMenu(i) => self.show(Popup::Record(i)),
            Hit::Cell(r, f) => {
                if self
                    .inline_edit
                    .as_ref()
                    .is_some_and(|e| e.record != r || e.field != f)
                {
                    let _ = self.commit_inline_edit();
                }
                let field = self.table().fields.get(f)?;
                let kind = field.field_type;
                let id = field.id.clone();
                self.selected = Some((r, f));
                self.selection_end = None;
                if !self.editing {
                    if matches!(kind, FieldType::Reference | FieldType::Document) {
                        let urls = self
                            .table()
                            .records
                            .get(r)?
                            .values
                            .get(&id)
                            .and_then(Value::as_array);
                        if let Some(url) = urls
                            .filter(|urls| urls.len() == 1)
                            .and_then(|urls| urls[0].as_str())
                        {
                            self.action = Some(Action::Open(url.into()));
                        } else {
                            self.detail = Some(r);
                            self.detail_scroll = 0.0;
                        }
                    } else if kind == FieldType::Url {
                        if let Some(url) = self
                            .table()
                            .records
                            .get(r)?
                            .values
                            .get(&id)
                            .and_then(Value::as_str)
                        {
                            self.action = Some(Action::Open(url.into()));
                        }
                    }
                    return None;
                }
                let is_readonly_folder_col =
                    mochi_core::folder_base::is_folder_projection(&self.document)
                        && self
                            .table()
                            .fields
                            .get(f)
                            .is_some_and(mochi_core::folder_base::is_derived_folder_field);
                if is_readonly_folder_col
                    || matches!(
                        kind,
                        FieldType::CreatedTime | FieldType::UpdatedTime | FieldType::Formula
                    )
                {
                    return None;
                }
                if kind == FieldType::Checkbox {
                    let record = self.table_mut().records.get_mut(r)?;
                    let checked = record
                        .values
                        .get(&id)
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    record.values.insert(id, json!(!checked));
                    mochi_core::base::touch_record_updated(record);
                    self.changed();
                } else if matches!(kind, FieldType::SingleSelect | FieldType::MultiSelect) {
                    self.show(Popup::Select(r, f));
                } else if kind == FieldType::DateTime {
                    // 不要落到通用文本对话框：日期选择器始终提供
                    // 确认过的当前时间戳。
                    self.show(Popup::DateTime(r, f));
                } else if matches!(kind, FieldType::Reference | FieldType::Document) {
                    self.action = Some(Action::LoadReferences(r, f));
                    self.reference_query.clear();
                    self.show(Popup::Reference(r, f));
                } else if self.detail.is_some() {
                    if self.cell_edit_mode == CellEditMode::Modal {
                        return Some(self.prompt(Edit::Cell(r, f)));
                    }
                    self.begin_inline_edit(r, f, CellEditMode::Anchored);
                    self.action = Some(Action::FocusInlineEdit);
                } else {
                    match self.cell_edit_mode {
                        CellEditMode::Modal => return Some(self.prompt(Edit::Cell(r, f))),
                        CellEditMode::Anchored => {
                            self.begin_inline_edit(r, f, CellEditMode::Anchored);
                            self.action = Some(Action::FocusInlineEdit);
                        }
                        CellEditMode::TopBar => {
                            self.begin_inline_edit(r, f, CellEditMode::TopBar);
                            self.action = Some(Action::FocusInlineEdit);
                        }
                        CellEditMode::RightPanel => {
                            self.begin_inline_edit(r, f, CellEditMode::RightPanel);
                            self.action = Some(Action::OpenRightPanelEdit);
                        }
                    }
                }
            }
            Hit::Search => return Some(self.prompt(Edit::Search)),
            Hit::ProgressInput(r, f) => {
                if !self.editing {
                    return None;
                }
                self.selected = Some((r, f));
                self.selection_end = None;
                if self.cell_edit_mode == CellEditMode::Modal {
                    return Some(self.prompt(Edit::Cell(r, f)));
                }
                self.begin_inline_edit(r, f, CellEditMode::Anchored);
                self.action = Some(Action::FocusInlineEdit);
            }
            Hit::Sort => self.show(Popup::Sort),
            Hit::RowHeight if self.grid() => self.show(Popup::RowHeight),
            Hit::RowHeight => {}
            Hit::Filter => self.show(Popup::Filter),
            Hit::Group => self.show(Popup::Group),
            Hit::Save => {}
            Hit::ToggleEditing => {
                self.editing = !self.editing;
                self.popup = None;
            }
            Hit::ClearLocation => {
                self.located = None;
                self.detail = None;
                self.selected = None;
                self.scroll_x = 0.0;
                self.scroll_y = 0.0;
            }
            Hit::ColumnSummary(col) => {
                if let Some(field_id) = self.table().fields.get(col).map(|f| f.id.clone()) {
                    let next = self
                        .view()
                        .summaries
                        .get(&field_id)
                        .copied()
                        .unwrap_or_default()
                        .next();
                    if next == mochi_core::base::SummaryAggregation::None {
                        self.view_mut().summaries.remove(&field_id);
                    } else {
                        self.view_mut().summaries.insert(field_id, next);
                    }
                    self.changed();
                }
            }
            Hit::CalendarPrevMonth => {
                let (y, m) = self.calendar_month;
                self.calendar_month = if m <= 1 { (y - 1, 12) } else { (y, m - 1) };
            }
            Hit::CalendarNextMonth => {
                let (y, m) = self.calendar_month;
                self.calendar_month = if m >= 12 { (y + 1, 1) } else { (y, m + 1) };
            }
            Hit::RecordSubDoc(r) => {
                self.action = Some(Action::OpenRecordSubDoc(r));
            }
            Hit::DetailBodyInput => {
                let _ = self.commit_inline_edit();
                self.popup = None;
                self.action = Some(Action::FocusDetailBody);
            }
            Hit::DateTimeAdjust(part, delta) => {
                if let Some(picker) = self.date_time_picker.as_mut() {
                    picker.commit_input();
                    picker.set_focus(part);
                    picker.adjust(part, delta);
                    picker.reset_input();
                }
            }
            Hit::DateTimeConfirm => {
                let (record, field) = match self.popup {
                    Some(Popup::DateTime(record, field)) => (record, field),
                    _ => return None,
                };
                let picker = self.date_time_picker.as_mut()?;
                picker.commit_input();
                let value = picker.as_base_value();
                return self.choose(Choice::SetDateTime(record, field, value));
            }
            Hit::DateTimeClear => {
                let (record, field) = match self.popup {
                    Some(Popup::DateTime(record, field)) => (record, field),
                    _ => return None,
                };
                return self.choose(Choice::ClearCell(record, field));
            }
            Hit::DateTimeFocus(part) => {
                if let Some(picker) = self.date_time_picker.as_mut() {
                    picker.set_focus(part);
                }
            }
            Hit::DateTimeSelectDay(day) => {
                if let Some(picker) = self.date_time_picker.as_mut() {
                    picker.commit_input();
                    picker.select_day(day);
                }
            }
            Hit::DateTimeShiftMonth(delta) => {
                if let Some(picker) = self.date_time_picker.as_mut() {
                    picker.commit_input();
                    picker.shift_month(delta);
                }
            }
            Hit::DateTimeNow => {
                if let Some(picker) = self.date_time_picker.as_mut() {
                    let focus = picker.focus;
                    *picker = DateTimePicker::now();
                    picker.set_focus(focus);
                }
            }
            Hit::DateTimeBody => {}
            Hit::DateTimeDismiss => {
                self.popup = None;
                self.date_time_picker = None;
            }
            Hit::Resize(_)
            | Hit::ScrollTrack
            | Hit::ScrollThumb
            | Hit::DetailBody
            | Hit::MenuBody => {}
            Hit::CloseDetail | Hit::DetailBackdrop => {
                self.detail = None;
                self.popup = None;
            }
            Hit::CopyRecord(r) => {
                self.action = Some(Action::CopyRecord(
                    r,
                    self.selected
                        .filter(|(selected, _)| *selected == r)
                        .map(|(_, field)| field),
                ))
            }
            Hit::AddReference(r, f) => {
                self.action = Some(Action::LoadReferences(r, f));
                self.reference_query.clear();
                self.show(Popup::Reference(r, f));
            }
            Hit::OpenReference(r, f, i) => {
                let id = &self.table().fields.get(f)?.id;
                let url = self
                    .table()
                    .records
                    .get(r)?
                    .values
                    .get(id)?
                    .as_array()?
                    .get(i)?
                    .as_str()?
                    .to_owned();
                self.action = Some(Action::Open(url));
            }
            Hit::RemoveReference(r, f, i) => {
                let id = self.table().fields.get(f)?.id.clone();
                let record = self.table_mut().records.get_mut(r)?;
                if let Some(urls) = record.values.get_mut(&id).and_then(Value::as_array_mut) {
                    if i < urls.len() {
                        urls.remove(i);
                        mochi_core::base::touch_record_updated(record);
                        self.changed();
                    }
                }
            }
            Hit::Menu(i) => {
                let items = self.menu_items();
                let item = items.get(i).filter(|item| !item.disabled)?;
                return self.choose(item.action.clone());
            }
            Hit::FillHandle => {}
        }
        None
    }

    pub(super) fn choose(&mut self, choice: Choice) -> Option<Prompt> {
        match choice {
            Choice::ExportXlsx => {
                if self.exporting {
                    return None;
                }
                self.popup = None;
                self.action = Some(Action::ExportXlsx);
            }
            Choice::ToolbarAction(hit) => {
                if hit == Hit::ExportXlsx && self.exporting {
                    return None;
                }
                let anchor = self.popup_anchor;
                self.popup = None;
                let prompt = self.activate(hit);
                if self.popup.is_some() && anchor.is_some() {
                    self.popup_anchor = anchor;
                }
                return prompt;
            }
            Choice::ToggleColumn(field) => {
                let id = self.table().fields.get(field)?.id.clone();
                if self.view().hidden_field_ids.contains(&id) {
                    self.view_mut()
                        .hidden_field_ids
                        .retain(|hidden| hidden != &id);
                } else {
                    if visible_field_indices(self.table(), self.view()).len() <= 1 {
                        self.error = mochi_i18n::text("ui.base_view.error.keep_one_column").into();
                        return None;
                    }
                    self.view_mut().hidden_field_ids.push(id);
                }
                self.located = None;
                self.selected = None;
                self.scroll_x = 0.0;
                self.changed();
            }
            Choice::ShowAllColumns => {
                self.view_mut().hidden_field_ids.clear();
                self.changed();
            }
            Choice::ClearFreeze => {
                self.view_mut().frozen_rows = 0;
                self.view_mut().frozen_columns = 0;
                self.scroll_x = 0.0;
                self.scroll_y = 0.0;
                self.popup = None;
                self.changed();
            }
            Choice::Table(i) => return self.activate(Hit::Table(i)),
            Choice::View(i) => return self.activate(Hit::View(i)),
            Choice::Popup(p) => {
                let anchor = self.popup_anchor;
                self.show(p);
                if anchor.is_some() {
                    self.popup_anchor = anchor;
                }
            }
            Choice::Edit(edit) => {
                self.popup = None;
                return Some(self.prompt(edit));
            }
            Choice::QuickAddField(kind) => {
                let base_label = type_name(kind).to_owned();
                let used = self
                    .table()
                    .fields
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<std::collections::HashSet<_>>();
                let name = (1usize..)
                    .map(|idx| {
                        if idx == 1 {
                            base_label.clone()
                        } else {
                            format!("{base_label} {idx}")
                        }
                    })
                    .find(|candidate| !used.contains(candidate.as_str()))
                    .unwrap_or(base_label);
                let new_f = self.table().fields.len();
                self.table_mut().fields.push(create_base_field(kind, &name));
                if let Some((r, _)) = self.selected {
                    self.selected = Some((r, new_f));
                } else if let Some(&first_r) = self.visible_records().first() {
                    self.selected = Some((first_r, new_f));
                }
                self.selection_end = None;
                self.popup = None;
                self.changed();
            }
            Choice::SetType(f, kind) => {
                let field = self.table().fields.get(f)?;
                if mochi_core::folder_base::is_folder_projection(&self.document)
                    && (mochi_core::folder_base::is_file_name_field(field)
                        || mochi_core::folder_base::is_derived_folder_field(field))
                {
                    return None;
                }
                if field.field_type == kind {
                    return None;
                }
                let id = field.id.clone();
                let mut preview = self.table().clone();
                match convert_base_field_type(&mut preview, &id, kind) {
                    Ok(cleared) => {
                        self.popup = None;
                        if cleared > 0 {
                            return Some(Prompt {
                                edit: Edit::FieldType(f, kind),
                                title: mochi_i18n::text("ui.base_view.edit.change_field_type")
                                    .into(),
                                description: mochi_i18n::message(
                                    "ui.base_view.error.convert_clears_values",
                                    &[
                                        ("cleared", cleared.to_string()),
                                        ("field_type", type_name(kind).to_owned()),
                                    ],
                                ),
                                value: None,
                            });
                        }
                        *self.table_mut() = preview;
                        self.changed();
                    }
                    Err(error) => {
                        self.error = mochi_i18n::message(
                            "ui.base_view.error.field_type_conversion_failed",
                            &[("error", error.to_string())],
                        )
                    }
                }
            }
            Choice::SetColor(f, o, color) => {
                self.table_mut()
                    .fields
                    .get_mut(f)?
                    .options
                    .get_mut(o)?
                    .color = color;
                self.changed();
                self.show(Popup::Options(f));
            }
            Choice::ToggleOption(r, f, o) => {
                let field = self.table().fields.get(f)?;
                let id = field.id.clone();
                let option = field.options.get(o)?.id.clone();
                let multi = field.field_type == FieldType::MultiSelect;
                let record = self.table_mut().records.get_mut(r)?;
                if multi {
                    let mut values = record
                        .values
                        .get(&id)
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if let Some(i) = values.iter().position(|v| v.as_str() == Some(&option)) {
                        values.remove(i);
                    } else {
                        values.push(json!(option));
                    }
                    record.values.insert(id, json!(values));
                } else {
                    record.values.insert(id, json!(option));
                }
                mochi_core::base::touch_record_updated(record);
                if !multi {
                    self.popup = None;
                }
                self.changed();
            }
            Choice::SetDateTime(r, f, value) => {
                let id = self.table().fields.get(f)?.id.clone();
                let record = self.table_mut().records.get_mut(r)?;
                record.values.insert(id, json!(value));
                mochi_core::base::touch_record_updated(record);
                self.popup = None;
                self.date_time_picker = None;
                self.changed();
            }
            Choice::ClearCell(r, f) => {
                let id = self.table().fields.get(f)?.id.clone();
                let record = self.table_mut().records.get_mut(r)?;
                record.values.remove(&id);
                mochi_core::base::touch_record_updated(record);
                self.popup = None;
                self.date_time_picker = None;
                self.changed();
            }
            Choice::Sort(f, direction) => {
                let id = self.table().fields.get(f)?.id.clone();
                self.view_mut().sorts = vec![BaseSort {
                    field_id: id,
                    direction,
                    ..Default::default()
                }];
                self.popup = None;
                self.changed();
            }
            Choice::ClearSort => {
                self.view_mut().sorts.clear();
                self.popup = None;
                self.changed();
            }
            Choice::SetRowHeight(height) => {
                let v = self.view_mut();
                v.auto_row_height = false;
                v.row_height = (height != DEFAULT_GRID_ROW_HEIGHT).then_some(height as f64);
                self.popup = None;
                self.scroll_y = 0.0;
                self.changed();
            }
            Choice::SetAutoRowHeight => {
                self.view_mut().auto_row_height = true;
                self.popup = None;
                self.scroll_y = 0.0;
                self.changed();
            }
            Choice::SetMaxRowHeight(cap) => {
                let v = self.view_mut();
                v.auto_row_height = true;
                v.max_row_height = Some(f64::from(cap));
                self.popup = None;
                self.scroll_y = 0.0;
                self.changed();
            }
            Choice::ToggleFieldTypes => {
                self.show_field_types = !self.show_field_types;
                self.popup = None;
            }
            Choice::EmptyFilter(f, operator) => {
                let id = self.table().fields.get(f)?.id.clone();
                self.view_mut().filters.push(BaseFilter {
                    field_id: id,
                    operator,
                    value: None,
                    ..Default::default()
                });
                self.popup = None;
                self.changed();
            }
            Choice::ClearFilter => {
                self.view_mut().filters.clear();
                self.popup = None;
                self.changed();
            }
            Choice::Group(f) => {
                let id = self.table().fields.get(f)?.id.clone();
                self.view_mut().group_by = Some(id);
                self.popup = None;
                self.scroll_x = 0.0;
                self.scroll_y = 0.0;
                self.changed();
            }
            Choice::DuplicateView => {
                let mut duplicate = self.view().clone();
                let base_name = mochi_i18n::message(
                    "ui.base_view.view.copy_name",
                    &[("name", duplicate.name.clone())],
                );
                let names = self
                    .table()
                    .views
                    .iter()
                    .map(|view| view.name.as_str())
                    .collect::<std::collections::HashSet<_>>();
                duplicate.name = (1usize..)
                    .map(|index| {
                        if index == 1 {
                            base_name.clone()
                        } else {
                            format!("{base_name} {index}")
                        }
                    })
                    .find(|name| !names.contains(name.as_str()))
                    .unwrap_or(base_name);
                duplicate.id = create_id("view");
                // Automation rule identifiers and run history are execution state,
                // so a copied view starts without either identity.
                duplicate.extra.remove("automations");
                duplicate.extra.remove("automationRuntime");
                let id = duplicate.id.clone();
                self.table_mut().views.push(duplicate);
                self.table_mut().active_view_id = Some(id);
                self.scroll_x = 0.0;
                self.scroll_y = 0.0;
                self.popup = None;
                self.changed();
            }
            Choice::DuplicateRecord(r) => {
                let mut record = self.table().records.get(r)?.clone();
                record.id = create_id("rec");
                let is_folder_row = mochi_core::folder_base::is_folder_projection(&self.document)
                    || record
                        .extra
                        .contains_key(mochi_core::folder_base::SOURCE_FILE_KEY);
                if is_folder_row {
                    for key in [
                        mochi_core::folder_base::SOURCE_FILE_KEY,
                        mochi_core::folder_base::SELF_FILE_KEY,
                        "filePath",
                        "path",
                        "createdAt",
                        "updatedAt",
                    ] {
                        record.extra.remove(key);
                    }
                    let is_en = mochi_i18n::locale().starts_with("en");
                    let copy_suffix = if is_en { " Copy" } else { " 副本" };
                    let title_idx = self
                        .table()
                        .fields
                        .iter()
                        .position(mochi_core::folder_base::is_file_name_field)
                        .or_else(|| (!self.table().fields.is_empty()).then_some(0));
                    if let Some(t_idx) = title_idx {
                        let title_field = &self.table().fields[t_idx];
                        if title_field.field_type == FieldType::Text {
                            let base_title = record
                                .values
                                .get(&title_field.id)
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .unwrap_or(if is_en { "Untitled" } else { "未命名笔记" });
                            record.values.insert(
                                title_field.id.clone(),
                                Value::String(format!("{base_title}{copy_suffix}")),
                            );
                        }
                    }
                }
                mochi_core::base::touch_record_created(&mut record);
                self.table_mut().records.push(record);
                self.popup = None;
                self.changed();
            }
            Choice::CopyRecord(r) => self.action = Some(Action::CopyRecord(r, None)),
            Choice::ShowRecord(r) => {
                self.detail = Some(r);
                self.detail_scroll = 0.0;
                self.popup = None;
            }
            Choice::ToggleReference(r, f, index) => {
                let url = self.reference_candidates.get(index)?.url.clone();
                let id = self.table().fields.get(f)?.id.clone();
                let record = self.table_mut().records.get_mut(r)?;
                let mut urls = record
                    .values
                    .get(&id)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if let Some(index) = urls.iter().position(|value| value.as_str() == Some(&url)) {
                    urls.remove(index);
                } else {
                    urls.push(json!(url));
                }
                record.values.insert(id, json!(urls));
                mochi_core::base::touch_record_updated(record);
                self.changed();
            }
        }
        None
    }
}

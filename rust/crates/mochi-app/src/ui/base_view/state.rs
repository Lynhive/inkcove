//! 根据当前资料库和视图配置读取数据表界面状态。
use super::*;
use crate::ui::interaction::ScrollState;

impl State {
    pub fn parse(raw: String) -> anyhow::Result<Self> {
        let document = parse_base_document(&raw)?;
        Ok(Self {
            document: document.clone(),
            saved_document: document,
            saved_raw: raw,
            dirty: false,
            scroll_x: 0.0,
            scroll_y: 0.0,
            display_scale: 1.0,
            query: String::new(),
            error: String::new(),
            popup: None,
            popup_anchor: None,
            date_time_picker: None,
            popup_scroll: 0.0,
            popup_scrollbar: Interaction::default(),
            // 新表格默认进入编辑模式，除非共享设置要求视图模式。
            // 这样原生端与 Web 端的默认值保持一致。
            editing: crate::ui::settings_values::text("tables.baseDefaultMode", "edit") != "view",
            selected: None,
            selection_end: None,
            detail: None,
            detail_scroll: 0.0,
            located: None,
            hover: None,
            pressed: None,
            exporting: false,
            reference_candidates: Vec::new(),
            reference_query: String::new(),
            action: None,
            calendar_month: {
                let now = Local::now();
                (now.year(), now.month())
            },
            detail_sub_doc_preview: String::new(),
            detail_body_editor: None,
            detail_body_focused: false,
            drag: None,
            scrollbars: Interaction::default(),
            cell_edit_mode: CellEditMode::default(),
            inline_edit: None,
            top_bar_height: 32.0,
            show_field_types: false,
            deferred_click: None,
            content_revision: models::ContentRevision::default(),
            grid_cache: models::TransientGridCache::default(),
        })
    }

    pub fn take_deferred_board_click(&mut self) -> Option<(Hit, f32, f32)> {
        self.deferred_click.take()
    }

    pub fn begin_inline_edit(&mut self, record: usize, field: usize, mode: CellEditMode) {
        let prompt = self.prompt(Edit::Cell(record, field));
        let original = prompt.value.unwrap_or_default();
        let mut field_input = crate::ui::widgets::TextField::new("").multiline();
        field_input.style = TextStyle::Table;
        if !original.is_empty() {
            field_input.set_text(&original);
        }
        self.error.clear();
        self.inline_edit = Some(InlineCellEdit {
            record,
            field,
            field_input,
            original,
            mode,
        });
    }

    /// 返回当前选中范围在可见行/列中的起止下标 `(r_min, r_max, c_min, c_max)`。
    pub(super) fn selected_visible_range(&self) -> Option<(usize, usize, usize, usize)> {
        let (r0, f0) = self.selected?;
        let (r1, f1) = self.selection_end.unwrap_or((r0, f0));
        let records = self.visible_records();
        let fields = self.visible_fields();
        let rp0 = records.iter().position(|&r| r == r0)?;
        let cp0 = fields.iter().position(|&f| f == f0)?;
        let rp1 = records.iter().position(|&r| r == r1).unwrap_or(rp0);
        let cp1 = fields.iter().position(|&f| f == f1).unwrap_or(cp0);
        Some((rp0.min(rp1), rp0.max(rp1), cp0.min(cp1), cp0.max(cp1)))
    }

    pub fn commit_inline_edit(&mut self) -> Result<bool, String> {
        let Some(edit) = self.inline_edit.take() else {
            return Ok(false);
        };
        let value = edit.field_input.text().to_owned();
        if value == edit.original {
            self.error.clear();
            return Ok(false);
        }
        if let Err(err) = self.submit(Edit::Cell(edit.record, edit.field), &value) {
            self.error = err.clone();
            self.inline_edit = Some(edit);
            return Err(err);
        }
        Ok(true)
    }

    pub fn cancel_inline_edit(&mut self) -> bool {
        self.error.clear();
        self.inline_edit.take().is_some()
    }

    pub fn ensure_cell_visible(&mut self, area: Rect, record: usize, field: usize) {
        let l = layout(self, area);
        let Some(grid) = &l.grid else {
            return;
        };
        let fields = self.visible_fields();
        if let Some(col_pos) = fields.iter().position(|&f| f == field) {
            let is_frozen = grid
                .columns
                .iter()
                .find(|c| c.position == col_pos)
                .is_some_and(|c| c.frozen);
            if !is_frozen {
                let frozen_w = grid.frozen_x - (l.body.left + grid::GUTTER);
                let col_x: f32 = fields
                    .iter()
                    .take(col_pos)
                    .map(|&f| display_width(self, &self.table().fields[f]))
                    .sum();
                let col_w = display_width(self, &self.table().fields[field]);
                let view_w = (l.body.right - grid.frozen_x).max(0.0);
                let rel_x = col_x - frozen_w;
                if rel_x < self.scroll_x {
                    self.scroll_x = ScrollState::from_max(l.max_x).clamp(rel_x);
                } else if view_w > 0.0 && rel_x + col_w > self.scroll_x + view_w {
                    self.scroll_x = ScrollState::from_max(l.max_x).clamp(rel_x + col_w - view_w);
                }
            }
        }
        let records = self.visible_records();
        if let Some(row_pos) = records.iter().position(|&r| r == record) {
            let is_frozen = grid
                .rows
                .iter()
                .find(|r| r.position == row_pos)
                .is_some_and(|r| r.frozen);
            if !is_frozen {
                let frozen_h = grid.frozen_y - (l.body.top + grid::HEADER);
                let (row_y, row_h) = self.cached_row_y_and_height(row_pos);
                let footer_h = if l.body.height() > grid::HEADER + 64.0 {
                    grid::FOOTER
                } else {
                    0.0
                };
                let available_y = (l.body.bottom - footer_h - (l.body.top + grid::HEADER)).max(0.0);
                let max_y = self.cached_max_y(available_y);
                let view_h = (l.body.bottom - footer_h - grid.frozen_y).max(0.0);
                let rel_y = row_y - frozen_h;
                if rel_y < self.scroll_y {
                    self.scroll_y = ScrollState::from_max(max_y).clamp(rel_y);
                } else if view_h > 0.0 && rel_y + row_h > self.scroll_y + view_h {
                    self.scroll_y = ScrollState::from_max(max_y).clamp(rel_y + row_h - view_h);
                }
            }
        }
    }

    pub fn move_grid_cursor(
        &mut self,
        area: Rect,
        d_row: isize,
        d_col: isize,
        extend_selection: bool,
    ) -> Option<(usize, usize)> {
        let records = self.visible_records();
        let fields = self.visible_fields();
        if records.is_empty() || fields.is_empty() {
            return None;
        }
        let Some((anchor_r, anchor_f)) = self.selected else {
            let first = (records[0], fields[0]);
            self.selected = Some(first);
            self.selection_end = None;
            self.ensure_cell_visible(area, first.0, first.1);
            return Some(first);
        };
        let (cur_r, cur_f) = if extend_selection {
            self.selection_end.unwrap_or((anchor_r, anchor_f))
        } else {
            (anchor_r, anchor_f)
        };
        let rp = records.iter().position(|&r| r == cur_r).unwrap_or(0);
        let cp = fields.iter().position(|&f| f == cur_f).unwrap_or(0);
        let next_rp =
            (rp as isize + d_row).clamp(0, records.len().saturating_sub(1) as isize) as usize;
        let next_cp =
            (cp as isize + d_col).clamp(0, fields.len().saturating_sub(1) as isize) as usize;
        let target = (records[next_rp], fields[next_cp]);
        if extend_selection {
            self.selection_end = (target != (anchor_r, anchor_f)).then_some(target);
        } else {
            self.selected = Some(target);
            self.selection_end = None;
        }
        self.ensure_cell_visible(area, target.0, target.1);
        Some(target)
    }

    pub fn step_horizontal_cursor(&mut self, area: Rect, reverse: bool) -> Option<(usize, usize)> {
        let records = self.visible_records();
        let fields = self.visible_fields();
        if records.is_empty() || fields.is_empty() {
            return None;
        }
        let Some((cur_r, cur_f)) = self.selected else {
            let first = (records[0], fields[0]);
            self.selected = Some(first);
            self.selection_end = None;
            self.ensure_cell_visible(area, first.0, first.1);
            return Some(first);
        };
        let rp = records.iter().position(|&r| r == cur_r).unwrap_or(0);
        let cp = fields.iter().position(|&f| f == cur_f).unwrap_or(0);
        let total = records.len() * fields.len();
        let linear = rp * fields.len() + cp;
        let next_linear = if reverse {
            linear.saturating_sub(1)
        } else {
            (linear + 1).min(total.saturating_sub(1))
        };
        let target = (
            records[next_linear / fields.len()],
            fields[next_linear % fields.len()],
        );
        self.selected = Some(target);
        self.selection_end = None;
        self.ensure_cell_visible(area, target.0, target.1);
        Some(target)
    }

    pub fn clear_selected_cells(&mut self) -> bool {
        if !self.editing {
            return false;
        }
        let Some((r_min, r_max, c_min, c_max)) = self.selected_visible_range() else {
            return false;
        };
        let records = self.visible_records();
        let fields = self.visible_fields();
        let mut modified = false;
        for &r in &records[r_min..=r_max] {
            let mut row_modified = false;
            for &f in &fields[c_min..=c_max] {
                let Some(field) = self.table().fields.get(f) else {
                    continue;
                };
                if (mochi_core::folder_base::is_folder_projection(&self.document)
                    && (mochi_core::folder_base::is_derived_folder_field(field)
                        || mochi_core::folder_base::is_file_name_field(field)))
                    || matches!(
                        field.field_type,
                        FieldType::CreatedTime | FieldType::UpdatedTime | FieldType::Formula
                    )
                {
                    continue;
                }
                let id = field.id.clone();
                if let Some(rec) = self.table_mut().records.get_mut(r) {
                    if rec.values.remove(&id).is_some() {
                        row_modified = true;
                        modified = true;
                    }
                }
            }
            if row_modified {
                if let Some(rec) = self.table_mut().records.get_mut(r) {
                    mochi_core::base::touch_record_updated(rec);
                }
            }
        }
        if modified {
            self.changed();
        }
        modified
    }

    pub fn has_popup(&self) -> bool {
        self.popup.is_some()
    }

    pub fn is_grid_view(&self) -> bool {
        self.grid()
    }

    pub fn is_text_editable_cell(&self, record: usize, field: usize) -> bool {
        let Some(f) = self.table().fields.get(field) else {
            return false;
        };
        if self.table().records.get(record).is_none() {
            return false;
        }
        if mochi_core::folder_base::is_folder_projection(&self.document)
            && mochi_core::folder_base::is_derived_folder_field(f)
        {
            return false;
        }
        !matches!(
            f.field_type,
            FieldType::CreatedTime
                | FieldType::UpdatedTime
                | FieldType::Formula
                | FieldType::Checkbox
                | FieldType::SingleSelect
                | FieldType::MultiSelect
                | FieldType::DateTime
                | FieldType::Reference
                | FieldType::Document
        )
    }

    pub fn table_index(&self) -> usize {
        self.document
            .active_table_id
            .as_ref()
            .and_then(|id| self.document.tables.iter().position(|t| &t.id == id))
            .unwrap_or(0)
    }

    pub fn table(&self) -> &BaseTable {
        &self.document.tables[self.table_index()]
    }

    pub(super) fn table_mut(&mut self) -> &mut BaseTable {
        self.content_revision.0 = self.content_revision.0.wrapping_add(1);
        let i = self.table_index();
        &mut self.document.tables[i]
    }

    pub fn view_index(&self) -> usize {
        let t = self.table();
        t.active_view_id
            .as_ref()
            .and_then(|id| t.views.iter().position(|v| &v.id == id))
            .unwrap_or(0)
    }

    pub fn view(&self) -> &BaseView {
        &self.table().views[self.view_index()]
    }

    pub(super) fn view_mut(&mut self) -> &mut BaseView {
        let i = self.view_index();
        &mut self.table_mut().views[i]
    }

    pub(super) fn changed(&mut self) {
        self.content_revision.0 = self.content_revision.0.wrapping_add(1);
        self.dirty = true;
        self.error.clear();
    }

    /// 脏标记以当前可序列化的数据为准。比较磁盘快照能兜住遗漏的交互标记，
    /// 也能在撤销到已保存状态时准确清除未保存状态。
    pub fn has_unsaved_changes(&self) -> bool {
        !mochi_core::base::same_document_content(&self.document, &self.saved_document)
    }

    /// 在单元格相邻位置插入一个空记录或文本字段。
    ///
    /// 行/列的插入只在编辑模式可用，避免右键菜单绕过只读视图。
    pub fn insert_next_to_cell(
        &mut self,
        record: usize,
        field: usize,
        direction: InsertDirection,
    ) -> bool {
        if !self.editing
            || record >= self.table().records.len()
            || field >= self.table().fields.len()
        {
            return false;
        }
        match direction {
            InsertDirection::Above | InsertDirection::Below => {
                let index = record + usize::from(direction == InsertDirection::Below);
                self.table_mut().records.insert(
                    index,
                    BaseRecord {
                        id: create_id("rec"),
                        ..Default::default()
                    },
                );
                self.selected = Some((index, field));
            }
            InsertDirection::Left | InsertDirection::Right => {
                let used = self
                    .table()
                    .fields
                    .iter()
                    .map(|field| field.name.as_str())
                    .collect::<std::collections::HashSet<_>>();
                let name = (1usize..)
                    .map(|index| {
                        if index == 1 {
                            mochi_i18n::text("ui.base_view.default_field").to_owned()
                        } else {
                            mochi_i18n::message(
                                "ui.base_view.default_field_index",
                                &[("index", index.to_string())],
                            )
                        }
                    })
                    .find(|name| !used.contains(name.as_str()))
                    .unwrap_or_else(|| mochi_i18n::text("ui.base_view.default_field").into());
                let index = field + usize::from(direction == InsertDirection::Right);
                self.table_mut()
                    .fields
                    .insert(index, create_base_field(FieldType::Text, &name));
                self.selected = Some((record, index));
            }
        }
        self.popup = None;
        self.changed();
        true
    }

    pub(super) fn show(&mut self, popup: Popup) {
        if popup == Popup::NewField && self.popup_anchor == Some(Hit::GridAddField) {
            // Keep GridAddField anchor so the menu opens below the rightmost `+` column button.
        } else if let Some(anchor) = popup_geometry::origin(popup) {
            self.popup_anchor = Some(anchor);
        } else if self.popup.is_none() {
            self.popup_anchor = None;
        }
        self.popup = Some(popup);
        self.date_time_picker = matches!(popup, Popup::DateTime(..)).then(DateTimePicker::now);
        self.popup_scroll = 0.0;
        self.popup_scrollbar = Interaction::default();
        self.hover = None;
    }

    pub fn close_popup(&mut self) -> bool {
        if self.popup.take().is_some() {
            self.date_time_picker = None;
            self.popup_scrollbar = Interaction::default();
            true
        } else {
            self.detail.take().is_some()
        }
    }

    pub fn close_menu(&mut self) {
        self.popup = None;
        self.date_time_picker = None;
        self.popup_scrollbar = Interaction::default();
    }

    /// 用共享对象选择器确认的 URL 替换引用单元格的内容。宿主只提供
    /// 已持久化的 Mochi 链接；这里再校验一遍，防止过期或跨字段的对话框
    /// 把任意 JSON 写进表格。顺序保持不变，重复链接折叠为首次出现，
    /// 保证保存结果确定。
    pub fn set_reference_urls(
        &mut self,
        record: usize,
        field: usize,
        urls: impl IntoIterator<Item = String>,
    ) -> Result<(), String> {
        let field_kind = self
            .table()
            .fields
            .get(field)
            .ok_or_else(|| mochi_i18n::text("ui.base_view.error.field_missing").to_owned())?
            .field_type;
        if !matches!(field_kind, FieldType::Reference | FieldType::Document) {
            return Err(mochi_i18n::text("ui.base_view.error.field_not_reference").into());
        }
        let field_id = self.table().fields[field].id.clone();
        if record >= self.table().records.len() {
            return Err(mochi_i18n::text("ui.base_view.error.record_missing").into());
        }
        let mut selected = Vec::new();
        for url in urls {
            let reference = ObjectReference::parse(&url).ok_or_else(|| {
                mochi_i18n::text("ui.base_view.error.invalid_reference_links").to_owned()
            })?;
            if field_kind == FieldType::Document && !reference.is_document() {
                return Err(mochi_i18n::text(
                    "ui.base_view.error.document_field_requires_document",
                )
                .into());
            }
            if !selected.iter().any(|value: &String| value == &url) {
                selected.push(url);
            }
        }
        self.table_mut().records[record]
            .values
            .insert(field_id, json!(selected));
        self.popup = None;
        self.changed();
        Ok(())
    }
}

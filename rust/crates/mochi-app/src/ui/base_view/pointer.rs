//! 处理数据表界面的指针移动、点击和滚动条拖动。
use super::*;
use crate::ui::interaction::hit_region;

impl State {
    pub fn dragging(&self) -> bool {
        self.drag.is_some() || self.scrollbar_dragging()
    }

    pub fn top_bar_resizing(&self) -> bool {
        matches!(self.drag, Some(Drag::TopBarResize { .. }))
    }

    pub fn board_card_dragging(&self) -> bool {
        matches!(self.drag, Some(Drag::BoardCard { active: true, .. }))
    }

    pub fn fill_dragging(&self) -> bool {
        matches!(self.drag, Some(Drag::Fill { .. }))
    }

    pub fn cancel_scrollbar_drag(&mut self) -> bool {
        self.scrollbars.end() | self.popup_scrollbar.end()
    }

    pub fn scrollbar_dragging(&self) -> bool {
        self.scrollbars.dragging() || (self.popup.is_some() && self.popup_scrollbar.dragging())
    }

    pub fn pointer_leave(&mut self) -> bool {
        self.hover.take().is_some()
            | self.pressed.take().is_some()
            | self.scrollbars.hover.take().is_some()
            | self.popup_scrollbar.hover.take().is_some()
    }

    pub fn pointer_down(&mut self, area: Rect, x: f32, y: f32) -> bool {
        self.deferred_click = None;
        let mut l = layout(self, area);
        if let Some(menu) = l.popup_menu.as_mut() {
            if menu.begin_scrollbar_drag(x, y) {
                self.sync_menu_interaction(menu);
                self.pressed = None;
                self.hover = Some(Hit::MenuBody);
                return true;
            }
        }
        if let Some((axis, value)) = self.scrollbars.begin(&l.scrollbars, x, y) {
            self.set_scroll_offset(axis, value);
            return true;
        }
        let hit = l.hit(x, y);
        self.pressed = hit.filter(|hit| {
            matches!(
                hit,
                Hit::TablesMenu
                    | Hit::ViewsMenu
                    | Hit::Table(_)
                    | Hit::View(_)
                    | Hit::NewTable
                    | Hit::NewView
                    | Hit::NewRecord
                    | Hit::NewField
                    | Hit::NewTemporaryDocument
                    | Hit::MoreToolbar
                    | Hit::Filter
                    | Hit::Columns
                    | Hit::Freeze
                    | Hit::ExportXlsx
                    | Hit::Automations
                    | Hit::RowHeight
                    | Hit::Sort
                    | Hit::Group
                    | Hit::ToggleEditing
                    | Hit::ClearLocation
                    | Hit::DateTimeFocus(_)
                    | Hit::DateTimeSelectDay(_)
                    | Hit::DateTimeShiftMonth(_)
                    | Hit::DateTimeAdjust(..)
                    | Hit::DateTimeNow
                    | Hit::DateTimeDismiss
                    | Hit::DateTimeConfirm
                    | Hit::DateTimeClear
                    | Hit::TopBarExpand
                    | Hit::GridAddRow
                    | Hit::GridAddField
                    | Hit::BoardAddRecord(_)
            )
        });
        match hit {
            Some(Hit::FillHandle) if self.editing => {
                let _ = self.commit_inline_edit();
                let Some((r0, r1, c0, c1)) = self.selected_visible_range() else {
                    return false;
                };
                self.drag = Some(Drag::Fill {
                    r0,
                    r1,
                    c0,
                    c1,
                    target_r0: r0,
                    target_r1: r1,
                    target_c0: c0,
                    target_c1: c1,
                });
                true
            }
            Some(Hit::TopBarResize) => {
                self.drag = Some(Drag::TopBarResize {
                    start_y: y,
                    height: self.top_bar_height,
                });
                true
            }
            Some(Hit::Resize(field)) => {
                self.drag = Some(Drag::Resize {
                    field,
                    start_x: x,
                    width: display_width(self, &self.table().fields[field]),
                });
                true
            }
            Some(Hit::Cell(record, field))
                if self.editing
                    && self
                        .table()
                        .fields
                        .get(field)
                        .is_some_and(|field| field.field_type == FieldType::Progress) =>
            {
                let Some(rect) = l.rect_of(Hit::Cell(record, field)) else {
                    return false;
                };
                let cell = l
                    .grid
                    .as_ref()
                    .filter(|_| self.detail.is_none())
                    .and_then(|grid| {
                        let column = grid.columns.iter().find(|column| column.index == field)?;
                        let row = grid.rows.iter().find(|row| row.index == record)?;
                        Some(Rect::new(column.start, row.start, column.end, row.end))
                    })
                    .unwrap_or(rect);
                let (bar, _) = progress_regions(cell);
                if x <= bar.right {
                    self.drag = Some(Drag::Progress {
                        record,
                        field,
                        left: bar.left,
                        width: bar.width().max(1.0),
                    });
                    self.drag_to(area, x);
                    true
                } else if !self.grid()
                    && self.view().view_type == ViewType::Board
                    && self.popup.is_none()
                    && self.detail.is_none()
                {
                    self.begin_board_card_drag(&l, record, Hit::Cell(record, field), x, y)
                } else {
                    false
                }
            }
            Some(hit @ (Hit::BoardCard(_) | Hit::Cell(..) | Hit::Record(_)))
                if self.editing
                    && !self.grid()
                    && self.view().view_type == ViewType::Board
                    && self.popup.is_none()
                    && self.detail.is_none() =>
            {
                let record = match hit {
                    Hit::BoardCard(r) | Hit::Cell(r, _) | Hit::Record(r) => r,
                    _ => return false,
                };
                self.begin_board_card_drag(&l, record, hit, x, y)
            }
            // 按钮按下状态只用于视觉反馈；返回 true 表示这次按下已开始拖动，
            // 否则 App 会提前返回而不分发按钮点击。
            _ => false,
        }
    }

    fn begin_board_card_drag(
        &mut self,
        l: &Layout,
        record: usize,
        clicked_hit: Hit,
        x: f32,
        y: f32,
    ) -> bool {
        let Some(card_rect) = l.rect_of(Hit::BoardCard(record)) else {
            return false;
        };
        let Some(origin_group) = self
            .groups()
            .iter()
            .position(|(_, rows)| rows.contains(&record))
        else {
            return false;
        };
        self.drag = Some(Drag::BoardCard {
            record,
            origin_group,
            target_group: origin_group,
            start_x: x,
            start_y: y,
            cursor_x: x,
            cursor_y: y,
            grab_dx: x - card_rect.left,
            grab_dy: y - card_rect.top,
            card_h: card_rect.height(),
            clicked_hit,
            active: false,
        });
        true
    }

    pub fn drag_to(&mut self, area: Rect, x: f32) -> bool {
        self.drag_to_xy(area, x, area.top)
    }

    pub fn drag_to_xy(&mut self, area: Rect, x: f32, y: f32) -> bool {
        if self.scrollbars.dragging() {
            let l = layout(self, area);
            if let Some((axis, value)) = self.scrollbars.drag_to(&l.scrollbars, x, y) {
                return self.set_scroll_offset(axis, value);
            }
        }
        match self.drag.clone() {
            Some(Drag::TopBarResize { start_y, height }) => {
                let next = (height + y - start_y).clamp(28.0, 240.0);
                if (self.top_bar_height - next).abs() < 0.25 {
                    return false;
                }
                self.top_bar_height = next;
                true
            }
            Some(Drag::Resize {
                field,
                start_x,
                width,
            }) => {
                let scale = self.display_scale.max(0.01);
                let next = ((width + x - start_x) / scale).clamp(100.0, 600.0) as f64;
                let Some(field) = self.table_mut().fields.get_mut(field) else {
                    self.drag = None;
                    return false;
                };
                if field.width == Some(next) {
                    return false;
                }
                field.width = Some(next);
                self.changed();
                true
            }
            Some(Drag::Progress {
                record,
                field,
                left,
                width,
            }) => {
                let value = (((x - left) / width) * 100.0).round().clamp(0.0, 100.0);
                let Some(id) = self.table().fields.get(field).map(|field| field.id.clone()) else {
                    self.drag = None;
                    return false;
                };
                let Some(record) = self.table_mut().records.get_mut(record) else {
                    self.drag = None;
                    return false;
                };
                if record.values.get(&id).and_then(Value::as_f64) == Some(value as f64) {
                    return false;
                }
                record.values.insert(id, json!(value));
                self.changed();
                true
            }
            Some(Drag::BoardCard {
                record,
                origin_group,
                start_x,
                start_y,
                grab_dx,
                grab_dy,
                card_h,
                clicked_hit,
                mut active,
                ..
            }) => {
                if !active && (x - start_x).hypot(y - start_y) < 6.0 {
                    return false;
                }
                if !active {
                    let _ = self.commit_inline_edit();
                    active = true;
                }
                let l = layout(self, area);
                let groups_len = self.groups().len();
                let target_group = if groups_len == 0 {
                    origin_group
                } else {
                    let rel_x = (x - (l.body.left + 12.0) + self.scroll_x.min(l.max_x)).max(0.0);
                    ((rel_x / board::COL_STRIDE).floor() as usize).min(groups_len - 1)
                };
                self.drag = Some(Drag::BoardCard {
                    record,
                    origin_group,
                    target_group,
                    start_x,
                    start_y,
                    cursor_x: x,
                    cursor_y: y,
                    grab_dx,
                    grab_dy,
                    card_h,
                    clicked_hit,
                    active,
                });
                true
            }
            Some(Drag::Fill {
                r0,
                r1,
                c0,
                c1,
                target_r0,
                target_r1,
                target_c0,
                target_c1,
            }) => {
                let l = layout(self, area);
                let Some(g) = &l.grid else {
                    return false;
                };
                let hr = g
                    .rows
                    .iter()
                    .find(|r| y >= r.start && y < r.end)
                    .map(|r| r.position)
                    .or_else(|| {
                        if y < g.rows.first()?.start {
                            Some(g.rows.first()?.position)
                        } else {
                            Some(g.rows.last()?.position)
                        }
                    })
                    .unwrap_or(r1);
                let hc = g
                    .columns
                    .iter()
                    .find(|c| x >= c.start && x < c.end)
                    .map(|c| c.position)
                    .or_else(|| {
                        if x < g.columns.first()?.start {
                            Some(g.columns.first()?.position)
                        } else {
                            Some(g.columns.last()?.position)
                        }
                    })
                    .unwrap_or(c1);
                let row_delta = if hr > r1 {
                    hr - r1
                } else {
                    r0.saturating_sub(hr)
                };
                let col_delta = if hc > c1 {
                    hc - c1
                } else {
                    c0.saturating_sub(hc)
                };
                let (nr0, nr1, nc0, nc1) = if row_delta == 0 && col_delta == 0 {
                    (r0, r1, c0, c1)
                } else if row_delta >= col_delta {
                    if hr > r1 {
                        (r0, hr, c0, c1)
                    } else {
                        (hr.min(r0), r1, c0, c1)
                    }
                } else if hc > c1 {
                    (r0, r1, c0, hc)
                } else {
                    (r0, r1, hc.min(c0), c1)
                };
                if (nr0, nr1, nc0, nc1) == (target_r0, target_r1, target_c0, target_c1) {
                    return false;
                }
                self.drag = Some(Drag::Fill {
                    r0,
                    r1,
                    c0,
                    c1,
                    target_r0: nr0,
                    target_r1: nr1,
                    target_c0: nc0,
                    target_c1: nc1,
                });
                true
            }
            None => false,
        }
    }

    pub fn end_drag(&mut self) -> bool {
        let mut changed = self.scrollbars.end() | self.popup_scrollbar.end();
        if let Some(drag) = self.drag.take() {
            changed = true;
            if let Drag::BoardCard {
                record,
                origin_group,
                target_group,
                cursor_x,
                cursor_y,
                clicked_hit,
                active,
                ..
            } = drag
            {
                if active {
                    if target_group != origin_group {
                        if let Some((field_id, opt_id)) = self
                            .view()
                            .group_by
                            .as_ref()
                            .and_then(|gid| self.table().fields.iter().find(|f| &f.id == gid))
                            .map(|f| {
                                (
                                    f.id.clone(),
                                    f.options.get(target_group).map(|o| o.id.clone()),
                                )
                            })
                        {
                            if let Some(rec) = self.table_mut().records.get_mut(record) {
                                match opt_id {
                                    Some(id) => {
                                        rec.values.insert(field_id, json!(id));
                                    }
                                    None => {
                                        rec.values.remove(&field_id);
                                    }
                                }
                                mochi_core::base::touch_record_updated(rec);
                                self.changed();
                            }
                        }
                    }
                } else {
                    self.deferred_click = Some((clicked_hit, cursor_x, cursor_y));
                }
            } else if let Drag::Fill {
                r0,
                r1,
                c0,
                c1,
                target_r0,
                target_r1,
                target_c0,
                target_c1,
            } = drag
            {
                if (target_r0, target_r1, target_c0, target_c1) != (r0, r1, c0, c1) {
                    self.apply_auto_fill(
                        (r0, r1, c0, c1),
                        (target_r0, target_r1, target_c0, target_c1),
                    );
                }
            }
        }
        changed
    }

    fn apply_auto_fill(
        &mut self,
        (r0, r1, c0, c1): (usize, usize, usize, usize),
        (tr0, tr1, tc0, tc1): (usize, usize, usize, usize),
    ) {
        let vis_records = self.visible_records();
        let vis_fields = self.visible_fields();
        if vis_records.is_empty() || vis_fields.is_empty() {
            return;
        }
        let mut candidate = self.clone();
        let table = candidate.table_mut();
        let mut modified = false;

        if tr1 > r1 || tr0 < r0 {
            let src_len = r1 - r0 + 1;
            for cp in c0..=c1 {
                let Some(&f_idx) = vis_fields.get(cp) else {
                    continue;
                };
                let field = table.fields[f_idx].clone();
                if matches!(
                    field.field_type,
                    FieldType::Formula | FieldType::CreatedTime | FieldType::UpdatedTime
                ) {
                    continue;
                }
                let src_vals: Vec<Value> = (r0..=r1)
                    .filter_map(|rp| vis_records.get(rp))
                    .map(|&r_idx| {
                        table.records[r_idx]
                            .values
                            .get(&field.id)
                            .cloned()
                            .unwrap_or(Value::Null)
                    })
                    .collect();
                if src_vals.len() != src_len {
                    continue;
                }
                if tr1 > r1 {
                    for rp in (r1 + 1)..=tr1 {
                        let Some(&dst_r) = vis_records.get(rp) else {
                            continue;
                        };
                        let step = (rp - r1) as i64;
                        let next_val = extrapolate_fill_value(field.field_type, &src_vals, step);
                        write_record_cell(&mut table.records[dst_r], &field.id, next_val);
                        modified = true;
                    }
                }
                if tr0 < r0 {
                    for rp in (tr0..r0).rev() {
                        let Some(&dst_r) = vis_records.get(rp) else {
                            continue;
                        };
                        let step = -((r0 - rp) as i64);
                        let next_val = extrapolate_fill_value(field.field_type, &src_vals, step);
                        write_record_cell(&mut table.records[dst_r], &field.id, next_val);
                        modified = true;
                    }
                }
            }
        } else if tc1 > c1 || tc0 < c0 {
            let src_cols: Vec<usize> = (c0..=c1)
                .filter_map(|cp| vis_fields.get(cp).copied())
                .collect();
            if !src_cols.is_empty() {
                let target_cols: Vec<usize> = if tc1 > c1 {
                    ((c1 + 1)..=tc1).collect()
                } else {
                    (tc0..c0).collect()
                };
                for (k, cp) in target_cols.into_iter().enumerate() {
                    let Some(&dst_f) = vis_fields.get(cp) else {
                        continue;
                    };
                    let src_f = src_cols[k % src_cols.len()];
                    let src_field = table.fields[src_f].clone();
                    let dst_field = table.fields[dst_f].clone();
                    if dst_field.field_type != src_field.field_type
                        || matches!(
                            dst_field.field_type,
                            FieldType::Formula
                                | FieldType::CreatedTime
                                | FieldType::UpdatedTime
                                | FieldType::SingleSelect
                                | FieldType::MultiSelect
                        )
                    {
                        continue;
                    }
                    for rp in r0..=r1 {
                        let Some(&r_idx) = vis_records.get(rp) else {
                            continue;
                        };
                        let v = table.records[r_idx]
                            .values
                            .get(&src_field.id)
                            .cloned()
                            .unwrap_or(Value::Null);
                        write_record_cell(&mut table.records[r_idx], &dst_field.id, v);
                        modified = true;
                    }
                }
            }
        }

        if let (Some(&sr), Some(&sc), Some(&er), Some(&ec)) = (
            vis_records.get(tr0),
            vis_fields.get(tc0),
            vis_records.get(tr1),
            vis_fields.get(tc1),
        ) {
            self.selected = Some((sr, sc));
            self.selection_end = if (sr, sc) == (er, ec) {
                None
            } else {
                Some((er, ec))
            };
        }
        if modified && validate_base_document(&candidate.document).is_ok() {
            self.document = candidate.document;
            self.changed();
        }
    }

    pub(super) fn set_scroll_offset(&mut self, axis: Axis, value: f32) -> bool {
        let offset = match axis {
            Axis::Vertical => &mut self.scroll_y,
            Axis::Horizontal => &mut self.scroll_x,
        };
        let changed = (*offset - value).abs() > 0.01;
        *offset = value;
        changed
    }

    pub fn pointer(&mut self, area: Rect, x: f32, y: f32) -> bool {
        if self
            .popup
            .is_some_and(|popup| !matches!(popup, Popup::DateTime(..)))
        {
            let l = layout(self, area);
            let mode_hit = hit_region(l.edit_mode_hits.iter(), x, y, |(rect, _)| *rect)
                .map(|(_, mode)| Hit::CellEditMode(*mode));
            let Some(mut menu) = l.popup_menu else {
                return false;
            };
            let interaction_changed = menu.pointer_move(x, y);
            self.sync_menu_interaction(&menu);
            let hit = mode_hit
                .or_else(|| menu.hover.map(Hit::Menu))
                .or_else(|| menu.contains_tree(x, y).then_some(Hit::MenuBody))
                .or_else(|| area.contains(x, y).then_some(Hit::Dismiss));
            let hover_changed = self.hover != hit;
            self.hover = hit;
            let pressed_changed = self.pressed.take().is_some();
            return interaction_changed || hover_changed || pressed_changed;
        }
        if self.scrollbars.dragging() {
            let l = layout(self, area);
            self.scrollbars.pointer(&l.scrollbars, x, y);
            if let Some((axis, value)) = self.scrollbars.drag_to(&l.scrollbars, x, y) {
                return self.set_scroll_offset(axis, value);
            }
        }
        if self.dragging() {
            return self.drag_to_xy(area, x, y);
        }
        if !area.contains(x, y) {
            return self.hover.take().is_some() | self.pointer_leave();
        }
        let l = layout(self, area);
        let bar_changed = self.scrollbars.pointer(&l.scrollbars, x, y);
        let hit = if area.contains(x, y) {
            l.hit(x, y)
        } else {
            None
        };
        let changed = self.hover != hit;
        self.hover = hit;
        let pressed_changed = if self.pressed.is_some_and(|pressed| Some(pressed) != hit) {
            self.pressed = None;
            true
        } else {
            false
        };
        changed || bar_changed || pressed_changed
    }

    pub fn pointer_up(&mut self) -> bool {
        self.pressed.take().is_some()
    }

    pub(super) fn sync_menu_interaction(&mut self, menu: &crate::ui::widgets::Menu<Choice>) {
        self.popup_scroll = menu.scroll_offset();
        self.popup_scrollbar = menu.scrollbar_interaction().clone();
    }
}

fn write_record_cell(record: &mut BaseRecord, field_id: &str, value: Value) {
    if value.is_null() {
        record.values.remove(field_id);
    } else {
        record.values.insert(field_id.to_owned(), value);
    }
    mochi_core::base::touch_record_updated(record);
}

fn split_trailing_int(text: &str) -> Option<(&str, i64, usize)> {
    let trimmed = text.trim_end();
    if trimmed.is_empty() {
        return None;
    }
    let digit_start = trimmed
        .char_indices()
        .rev()
        .take_while(|&(_, c)| c.is_ascii_digit())
        .last()
        .map(|(i, _)| i)?;
    let digits = &trimmed[digit_start..];
    let num = digits.parse::<i64>().ok()?;
    Some((&trimmed[..digit_start], num, digits.len()))
}

fn extrapolate_fill_value(field_type: FieldType, src_vals: &[Value], step: i64) -> Value {
    let len = src_vals.len();
    if len == 0 {
        return Value::Null;
    }
    let cyclic_idx = if step > 0 {
        ((step - 1) as usize) % len
    } else {
        (len - ((-step) as usize % len)) % len
    };
    match field_type {
        FieldType::Number | FieldType::Progress => {
            if len >= 2 {
                let nums: Vec<f64> = src_vals.iter().filter_map(Value::as_f64).collect();
                if nums.len() == len {
                    let delta = nums[1] - nums[0];
                    if nums
                        .windows(2)
                        .all(|w| ((w[1] - w[0]) - delta).abs() < 1e-6)
                    {
                        let mut v = if step > 0 {
                            nums[len - 1] + delta * (step as f64)
                        } else {
                            nums[0] + delta * (step as f64)
                        };
                        if field_type == FieldType::Progress {
                            v = v.clamp(0.0, 100.0);
                        }
                        return if (v - v.round()).abs() < 1e-9 {
                            json!(v.round() as i64)
                        } else {
                            json!((v * 10000.0).round() / 10000.0)
                        };
                    }
                }
            }
            src_vals[cyclic_idx].clone()
        }
        FieldType::Date => {
            let dates: Vec<NaiveDate> = src_vals
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
                .collect();
            if dates.len() == len {
                let day_delta = if len == 1 {
                    1
                } else {
                    let d0 = (dates[1] - dates[0]).num_days();
                    if dates.windows(2).all(|w| (w[1] - w[0]).num_days() == d0) {
                        d0
                    } else {
                        return src_vals[cyclic_idx].clone();
                    }
                };
                let base_date = if step > 0 { dates[len - 1] } else { dates[0] };
                if let Some(next_date) =
                    base_date.checked_add_signed(chrono::Duration::days(day_delta * step))
                {
                    return json!(next_date.format("%Y-%m-%d").to_string());
                }
            }
            src_vals[cyclic_idx].clone()
        }
        FieldType::Text => {
            let parsed: Vec<(&str, i64, usize)> = src_vals
                .iter()
                .filter_map(Value::as_str)
                .filter_map(split_trailing_int)
                .collect();
            if parsed.len() == len {
                let prefix = parsed[0].0;
                if parsed.iter().all(|(p, _, _)| *p == prefix) {
                    let num_delta = if len == 1 {
                        1
                    } else {
                        let d0 = parsed[1].1 - parsed[0].1;
                        if parsed.windows(2).all(|w| (w[1].1 - w[0].1) == d0) {
                            d0
                        } else {
                            return src_vals[cyclic_idx].clone();
                        }
                    };
                    let (base_num, pad) = if step > 0 {
                        (parsed[len - 1].1, parsed[len - 1].2)
                    } else {
                        (parsed[0].1, parsed[0].2)
                    };
                    let next_num = base_num + num_delta * step;
                    if next_num >= 0 {
                        let digits = if pad > 1 {
                            format!("{next_num:0pad$}")
                        } else {
                            next_num.to_string()
                        };
                        return json!(format!("{prefix}{digits}"));
                    }
                }
            }
            src_vals[cyclic_idx].clone()
        }
        _ => src_vals[cyclic_idx].clone(),
    }
}

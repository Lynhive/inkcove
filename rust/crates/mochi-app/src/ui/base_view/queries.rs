//! 筛选数据表中可见字段、记录、分组和搜索结果。
use super::*;
use crate::ui::interaction::ScrollState;

impl State {
    fn build_grid_cache_key(&self) -> models::GridViewCacheKey {
        let t = self.table();
        let v = self.view();
        let vis_fields = self.visible_fields();
        let fields_signature = vis_fields
            .iter()
            .filter_map(|&fi| {
                let f = t.fields.get(fi)?;
                Some((
                    fi,
                    f.field_type,
                    display_width(self, f).to_bits(),
                    f.options.len(),
                    f.formula.clone(),
                ))
            })
            .collect();
        models::GridViewCacheKey {
            content_revision: self.content_revision.0,
            table_id: t.id.clone(),
            view_id: v.id.clone(),
            located: self.located.clone(),
            query: self.query.clone(),
            auto_row_height: v.auto_row_height,
            base_height_bits: grid_row_height(self).to_bits(),
            max_row_height_bits: super::geometry::grid_max_row_height(self).to_bits(),
            cell_padding_bits: super::table_cell_padding().to_bits(),
            fields_signature,
            records_ptr: t.records.as_ptr() as usize,
            records_len: t.records.len(),
            filters: v.filters.clone(),
            sorts: v.sorts.clone(),
            group_by: v.group_by.clone(),
        }
    }

    pub(super) fn ensure_grid_cache(&self) {
        let key = self.build_grid_cache_key();
        if self.grid_cache.0.borrow().key.as_ref() == Some(&key) {
            return;
        }
        let base_h = f32::from_bits(key.base_height_bits);
        let vis_fields = self.visible_fields();
        let t = self.table();
        let v = self.view();
        let vis_records: Vec<usize> = if self.located.is_some()
            || (v.filters.is_empty() && v.sorts.is_empty() && self.query.trim().is_empty())
        {
            (0..t.records.len()).collect()
        } else {
            let indices = t
                .records
                .iter()
                .enumerate()
                .map(|(i, r)| (r.id.as_str(), i))
                .collect::<std::collections::HashMap<_, _>>();
            get_view_records(t, v, &self.query)
                .iter()
                .filter_map(|r| indices.get(r.id.as_str()).copied())
                .collect()
        };
        let n = vis_records.len();
        let total_records = t.records.len();
        let prefix_y = (0..=n).map(|i| i as f32 * base_h).collect();
        let mut cache = self.grid_cache.0.borrow_mut();
        cache.key = Some(key);
        cache.visible_fields = vis_fields;
        cache.visible_records = vis_records;
        cache.row_heights = vec![None; n];
        cache.prefix_y = prefix_y;
        cache.measured_count = 0;
        cache.board_card_props = vec![None; total_records];
        cache.board_groups = None;
        cache.board_measured_count = 0;
    }

    pub(super) fn rebuild_prefix_y(
        row_heights: &[Option<f32>],
        base_h: f32,
        prefix_y: &mut Vec<f32>,
    ) {
        prefix_y.clear();
        prefix_y.reserve(row_heights.len() + 1);
        let mut acc = 0.0f32;
        prefix_y.push(0.0);
        for &opt_h in row_heights {
            acc += opt_h.unwrap_or(base_h);
            prefix_y.push(acc);
        }
    }

    pub(super) fn cached_row_y_and_height(&self, row_pos: usize) -> (f32, f32) {
        let base_h = grid_row_height(self);
        if !self.view().auto_row_height {
            return (row_pos as f32 * base_h, base_h);
        }
        self.ensure_grid_cache();
        let need_measure = {
            let cache = self.grid_cache.0.borrow();
            if row_pos >= cache.visible_records.len() {
                return (cache.prefix_y.last().copied().unwrap_or(0.0), base_h);
            }
            cache.row_heights[row_pos]
                .is_none()
                .then(|| (cache.visible_records[row_pos], cache.visible_fields.clone()))
        };
        if let Some((rec_idx, vis_fields)) = need_measure {
            let h = super::geometry::grid_record_row_height(self, rec_idx, &vis_fields);
            let mut cache = self.grid_cache.0.borrow_mut();
            if row_pos < cache.row_heights.len() && cache.row_heights[row_pos].is_none() {
                cache.row_heights[row_pos] = Some(h);
                cache.measured_count += 1;
                if (h - base_h).abs() > 0.01 {
                    let heights = cache.row_heights.clone();
                    Self::rebuild_prefix_y(&heights, base_h, &mut cache.prefix_y);
                }
            }
        }
        let cache = self.grid_cache.0.borrow();
        let y = cache.prefix_y.get(row_pos).copied().unwrap_or(0.0);
        let end_y = cache
            .prefix_y
            .get(row_pos + 1)
            .copied()
            .unwrap_or(y + base_h);
        (y, end_y - y)
    }

    pub(super) fn cached_max_y(&self, available_y: f32) -> f32 {
        let base_h = grid_row_height(self);
        let add_h = if self.editing { base_h } else { 0.0 };
        let records_y = if self.view().auto_row_height {
            self.ensure_grid_cache();
            self.grid_cache
                .0
                .borrow()
                .prefix_y
                .last()
                .copied()
                .unwrap_or(0.0)
        } else {
            self.visible_records().len() as f32 * base_h
        };
        (records_y + add_h - available_y).max(0.0)
    }

    #[cfg(test)]
    pub(super) fn measured_auto_row_count(&self) -> usize {
        self.grid_cache.0.borrow().measured_count
    }

    #[cfg(test)]
    pub(super) fn measured_board_card_count(&self) -> usize {
        self.grid_cache.0.borrow().board_measured_count
    }

    pub(super) fn peek_board_card_height(&self, record_idx: usize) -> Option<f32> {
        self.grid_cache
            .0
            .borrow()
            .board_card_props
            .get(record_idx)
            .and_then(|opt| opt.as_ref().map(|props| board::card_height(props.len())))
    }

    pub(super) fn cached_board_card_fields(&self, record_idx: usize) -> Vec<usize> {
        self.ensure_grid_cache();
        {
            let cache = self.grid_cache.0.borrow();
            if let Some(Some(props)) = cache.board_card_props.get(record_idx) {
                return props.clone();
            }
        }
        let t = self.table();
        let Some(record) = t.records.get(record_idx) else {
            return Vec::new();
        };
        let group_by = self.view().group_by.as_deref();
        let vis_fields = self.grid_cache.0.borrow().visible_fields.clone();
        let props: Vec<usize> = vis_fields
            .into_iter()
            .filter(|&f| {
                if f == 0 {
                    return false;
                }
                let Some(field) = t.fields.get(f) else {
                    return false;
                };
                if Some(field.id.as_str()) == group_by {
                    return false;
                }
                let val = resolved_cell_value(t, record, field);
                !board::is_empty_value(&val)
            })
            .collect();
        let mut cache = self.grid_cache.0.borrow_mut();
        if record_idx < cache.board_card_props.len() {
            if cache.board_card_props[record_idx].is_none() {
                cache.board_measured_count += 1;
            }
            cache.board_card_props[record_idx] = Some(props.clone());
        }
        props
    }

    fn cached_board_groups(&self) -> Vec<(Option<usize>, Vec<usize>)> {
        self.ensure_grid_cache();
        {
            let cache = self.grid_cache.0.borrow();
            if let Some(groups) = &cache.board_groups {
                return groups.clone();
            }
        }
        let rows = self.visible_records();
        let Some(field) = self
            .view()
            .group_by
            .as_ref()
            .and_then(|id| self.table().fields.iter().find(|f| &f.id == id))
        else {
            self.grid_cache.0.borrow_mut().board_groups = Some(Vec::new());
            return Vec::new();
        };
        let mut groups: Vec<(Option<usize>, Vec<usize>)> = (0..field.options.len())
            .map(|oi| (Some(oi), Vec::new()))
            .collect();
        groups.push((None, Vec::new()));
        for r in rows {
            let value = self.table().records[r]
                .values
                .get(&field.id)
                .and_then(Value::as_str);
            let i = field
                .options
                .iter()
                .position(|o| Some(o.id.as_str()) == value)
                .unwrap_or(field.options.len());
            groups[i].1.push(r);
        }
        self.grid_cache.0.borrow_mut().board_groups = Some(groups.clone());
        groups
    }

    pub fn visible_fields(&self) -> Vec<usize> {
        if self.located.is_some() {
            (0..self.table().fields.len()).collect()
        } else {
            visible_field_indices(self.table(), self.view())
        }
    }

    pub(super) fn visible_records(&self) -> Vec<usize> {
        self.ensure_grid_cache();
        self.grid_cache.0.borrow().visible_records.clone()
    }

    pub(super) fn groups(&self) -> Vec<(Option<&BaseOption>, Vec<usize>)> {
        let indexed = self.cached_board_groups();
        if indexed.is_empty() {
            return Vec::new();
        }
        let Some(field) = self
            .view()
            .group_by
            .as_ref()
            .and_then(|id| self.table().fields.iter().find(|f| &f.id == id))
        else {
            return Vec::new();
        };
        indexed
            .into_iter()
            .map(|(opt_idx, rows)| (opt_idx.and_then(|i| field.options.get(i)), rows))
            .collect()
    }

    pub fn grid(&self) -> bool {
        self.located.is_some() || self.view().view_type == ViewType::Grid
    }

    pub fn search_cells(&self, query: &str) -> Vec<(usize, usize, usize)> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        for (table_index, table) in self.document.tables.iter().enumerate() {
            for (record_index, record) in table.records.iter().enumerate() {
                let mut field_index = table.fields.iter().position(|field| {
                    let val = mochi_core::base::resolved_cell_value(table, record, field);
                    format_cell_value(field, &val)
                        .to_lowercase()
                        .contains(&needle)
                });
                if field_index.is_none() && table.name.to_lowercase().contains(&needle) {
                    field_index = Some(0);
                }
                if let Some(field_index) = field_index {
                    hits.push((table_index, record_index, field_index));
                    if hits.len() >= 100 {
                        return hits;
                    }
                }
            }
        }
        hits
    }

    pub fn focus_cell(&mut self, table: usize, record: usize, field: usize, area: Rect) {
        let Some(target) = self.document.tables.get(table) else {
            return;
        };
        let field = field.min(target.fields.len().saturating_sub(1));
        let record = record.min(target.records.len().saturating_sub(1));
        let Some(row) = target.records.get(record) else {
            return;
        };
        let location = BaseLocation {
            table_id: target.id.clone(),
            record_id: Some(row.id.clone()),
            field_id: target.fields.get(field).map(|field| field.id.clone()),
        };
        if self.reveal(location).is_err() {
            return;
        }
        self.detail = None;
        let l = layout(self, area);
        if let Some(grid) = &l.grid {
            let frozen_width = grid.frozen_x - l.body.left - grid::GUTTER;
            let frozen_height = grid.frozen_y - l.body.top - grid::HEADER;
            let x: f32 = self.table().fields.iter().take(field).map(width).sum();
            self.scroll_x = ScrollState::from_max(l.max_x).clamp(x - frozen_width);
            let row_pos = self
                .visible_records()
                .iter()
                .position(|&r| r == record)
                .unwrap_or(record);
            let (offset_y, _) = self.cached_row_y_and_height(row_pos);
            let footer_h = if l.body.height() > grid::HEADER + 64.0 {
                grid::FOOTER
            } else {
                0.0
            };
            let available_y = (l.body.bottom - footer_h - (l.body.top + grid::HEADER)).max(0.0);
            let max_y = self.cached_max_y(available_y);
            self.scroll_y = ScrollState::from_max(max_y).clamp(offset_y - frozen_height);
        }
    }

    /// 给单元格右键菜单用的人类可读、稳定的上下文。带上完整记录，
    /// 相邻字段往往能消歧一个含义模糊的短标签。
    pub fn cell_ai_context(&self, record: usize, field: usize) -> Option<AiCellContext> {
        let table = self.table();
        let record_data = table.records.get(record)?;
        let target = table.fields.get(field)?;
        let target_val = mochi_core::base::resolved_cell_value(table, record_data, target);
        let value = format_cell_value(target, &target_val);
        let fields = table
            .fields
            .iter()
            .map(|field| {
                let resolved = mochi_core::base::resolved_cell_value(table, record_data, field);
                format!("{}：{}", field.name, format_cell_value(field, &resolved))
            })
            .collect::<Vec<_>>()
            .join("；");
        Some(AiCellContext {
            // 小片标题里也保留目标值：点击发送前，用户可以核对
            // 排队交给 AI 的到底是哪个单元格。
            title: format!("{} · {}：{}", table.name, target.name, value),
            content: format!(
                "多维表格「{}」中的单元格。字段：{}；值：{}。该记录：{}",
                table.name, target.name, value, fields,
            ),
        })
    }

    pub fn reveal(&mut self, location: BaseLocation) -> Result<(), String> {
        let table_index = self
            .document
            .tables
            .iter()
            .position(|table| table.id == location.table_id)
            .ok_or(mochi_i18n::text(
                "ui.base_view.error.referenced_table_deleted",
            ))?;
        let table = &self.document.tables[table_index];
        let record = location
            .record_id
            .as_ref()
            .map(|id| {
                table
                    .records
                    .iter()
                    .position(|record| &record.id == id)
                    .ok_or(mochi_i18n::text(
                        "ui.base_view.error.referenced_record_deleted",
                    ))
            })
            .transpose()?;
        let field = location
            .field_id
            .as_ref()
            .map(|id| {
                table
                    .fields
                    .iter()
                    .position(|field| &field.id == id)
                    .ok_or(mochi_i18n::text(
                        "ui.base_view.error.referenced_field_deleted",
                    ))
            })
            .transpose()?;
        let scroll_x = table
            .fields
            .iter()
            .take(field.unwrap_or(0))
            .map(width)
            .sum();
        self.document.active_table_id = Some(table.id.clone());
        self.selected = record.map(|record| (record, field.unwrap_or(0)));
        self.scroll_x = scroll_x;
        self.scroll_y = record.unwrap_or(0) as f32 * 38.0;
        self.detail = record;
        self.detail_scroll = record
            .zip(field)
            .map(|(record, field)| {
                self.table()
                    .fields
                    .iter()
                    .take(field)
                    .map(|field| detail_height(self, record, field))
                    .sum()
            })
            .unwrap_or(0.0);
        self.popup = None;
        self.located = Some(location);
        Ok(())
    }
}

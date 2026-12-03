//! 定义数据表网格的布局结构并提供网格坐标计算。
use super::*;
use crate::ui::interaction::ScrollState;

pub(super) const HEADER: f32 = 36.0;
pub(super) const FOOTER: f32 = 28.0;
pub(super) const GUTTER: f32 = 44.0;

const AUTO_ROW_OVERSCAN: usize = 24;

#[derive(Debug, Clone)]
pub(super) struct Line {
    pub index: usize,
    pub position: usize,
    pub start: f32,
    pub end: f32,
    pub clip_start: f32,
    pub clip_end: f32,
    pub frozen: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Grid {
    pub columns: Vec<Line>,
    pub rows: Vec<Line>,
    pub row_count: usize,
    pub frozen_x: f32,
    pub frozen_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub add_row_rect: Option<Rect>,
    pub add_field_rect: Option<Rect>,
}

pub(super) fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let r = Rect::new(
        a.left.max(b.left),
        a.top.max(b.top),
        a.right.min(b.right),
        a.bottom.min(b.bottom),
    );
    (r.width() > 0.0 && r.height() > 0.0).then_some(r)
}

impl Grid {
    fn measure_missing_in_range(
        s: &State,
        fields: &[usize],
        records: &[usize],
        base_height: f32,
        range: std::ops::Range<usize>,
    ) -> bool {
        if range.is_empty() {
            return false;
        }
        let unmeasured: Vec<(usize, usize)> = {
            let cache = s.grid_cache.0.borrow();
            range
                .filter(|&pos| cache.row_heights.get(pos).is_some_and(Option::is_none))
                .map(|pos| (pos, records[pos]))
                .collect()
        };
        if unmeasured.is_empty() {
            return false;
        }
        let measured: Vec<(usize, f32)> = unmeasured
            .into_iter()
            .map(|(pos, rec_idx)| {
                (
                    pos,
                    super::geometry::grid_record_row_height(s, rec_idx, fields),
                )
            })
            .collect();
        let mut cache = s.grid_cache.0.borrow_mut();
        let mut height_changed = false;
        for (pos, h) in measured {
            if pos < cache.row_heights.len() && cache.row_heights[pos].is_none() {
                cache.row_heights[pos] = Some(h);
                cache.measured_count += 1;
                if (h - base_height).abs() > 0.01 {
                    height_changed = true;
                }
            }
        }
        if height_changed {
            let heights = cache.row_heights.clone();
            State::rebuild_prefix_y(&heights, base_height, &mut cache.prefix_y);
        }
        height_changed
    }

    pub fn new(s: &State, body: Rect) -> Self {
        s.ensure_grid_cache();
        let (fields, records) = {
            let cache = s.grid_cache.0.borrow();
            (cache.visible_fields.clone(), cache.visible_records.clone())
        };
        let n = records.len();
        let base_height = grid_row_height(s);
        let add_row_h = if s.editing { base_height } else { 0.0 };
        let left = (body.left + GUTTER).min(body.right);
        let top = (body.top + HEADER).min(body.bottom);
        let footer = if body.height() > HEADER + 64.0 {
            FOOTER
        } else {
            0.0
        };
        let available_x = (body.right - left).max(0.0);
        let available_y = (body.bottom - footer - top).max(0.0);
        let fields_total_x: f32 = fields
            .iter()
            .map(|&f| super::display_width(s, &s.table().fields[f]))
            .sum();
        let add_field_w = if s.editing {
            (40.0 * s.display_scale).clamp(32.0, 64.0)
        } else {
            0.0
        };
        let total_x = fields_total_x + add_field_w;
        let max_x = ScrollState::new(total_x, available_x).max_offset();
        let mut frozen_columns = 0;
        let mut frozen_width = 0.0;
        let budget = if max_x > 0.0 {
            (available_x - 100.0).max(0.0)
        } else {
            available_x
        };
        for &f in fields.iter().take(s.view().frozen_columns as usize) {
            let w = super::display_width(s, &s.table().fields[f]);
            if frozen_width + w > budget {
                break;
            }
            frozen_width += w;
            frozen_columns += 1;
        }
        let frozen_x = left + frozen_width;
        let sx = ScrollState::from_max(max_x).clamp(s.scroll_x);
        let mut columns = Vec::new();
        let mut x = left;
        for (position, &index) in fields.iter().enumerate() {
            let w = super::display_width(s, &s.table().fields[index]);
            let frozen = position < frozen_columns;
            let start = x - if frozen { 0.0 } else { sx };
            let clip_start = start.max(if frozen { left } else { frozen_x });
            let clip_end = (start + w).min(body.right);
            if clip_end > clip_start {
                columns.push(Line {
                    index,
                    position,
                    start,
                    end: start + w,
                    clip_start,
                    clip_end,
                    frozen,
                });
            }
            x += w;
        }

        let mut rows = Vec::new();
        let (records_total_y, max_y, frozen_rows, frozen_y, sy);
        if !s.view().auto_row_height {
            records_total_y = n as f32 * base_height;
            let total_y = records_total_y + add_row_h;
            max_y = ScrollState::new(total_y, available_y).max_offset();
            let row_budget = if max_y > 0.0 {
                (available_y - base_height).max(0.0)
            } else {
                available_y
            };
            let max_frozen = (s.view().frozen_rows as usize).min(n);
            let mut fr = 0usize;
            let mut fh = 0.0f32;
            while fr < max_frozen && fh + base_height <= row_budget {
                fh += base_height;
                fr += 1;
            }
            frozen_rows = fr;
            frozen_y = top + fh;
            sy = ScrollState::from_max(max_y).clamp(s.scroll_y);

            for (position, &record_index) in records.iter().enumerate().take(frozen_rows) {
                let start = top + position as f32 * base_height;
                let clip_start = start.max(top);
                let clip_end = (start + base_height).min(body.bottom);
                if clip_end > clip_start {
                    rows.push(Line {
                        index: record_index,
                        position,
                        start,
                        end: start + base_height,
                        clip_start,
                        clip_end,
                        frozen: true,
                    });
                }
            }
            let first = if base_height > 0.0 {
                (((sy + fh) / base_height).floor().max(0.0) as usize)
                    .max(frozen_rows)
                    .min(n)
            } else {
                frozen_rows
            };
            for (position, &record_index) in records.iter().enumerate().take(n).skip(first) {
                let start = top + position as f32 * base_height - sy;
                if start >= body.bottom {
                    break;
                }
                let clip_start = start.max(frozen_y);
                let clip_end = (start + base_height).min(body.bottom);
                if clip_end > clip_start {
                    rows.push(Line {
                        index: record_index,
                        position,
                        start,
                        end: start + base_height,
                        clip_start,
                        clip_end,
                        frozen: false,
                    });
                }
            }
        } else {
            let max_cand_frozen = (s.view().frozen_rows as usize)
                .min(n)
                .min((available_y / base_height.max(1.0)).ceil() as usize + 1);
            Self::measure_missing_in_range(s, &fields, &records, base_height, 0..max_cand_frozen);

            let compute_window = |cache: &models::GridViewCacheData| {
                let rec_total = cache.prefix_y.last().copied().unwrap_or(0.0);
                let tot_y = rec_total + add_row_h;
                let my = (tot_y - available_y).max(0.0);
                let r_budget = if my > 0.0 {
                    (available_y - base_height).max(0.0)
                } else {
                    available_y
                };
                let mut fr = 0usize;
                let mut fh = 0.0f32;
                for pos in 0..(s.view().frozen_rows as usize).min(n) {
                    let h = cache.prefix_y[pos + 1] - cache.prefix_y[pos];
                    if fh + h > r_budget {
                        break;
                    }
                    fh += h;
                    fr += 1;
                }
                let clamped_sy = ScrollState::from_max(my).clamp(s.scroll_y);
                let (vis_start, vis_end) = if fr >= n {
                    (n, n)
                } else {
                    let vs = fr
                        + cache.prefix_y[fr + 1..=n]
                            .partition_point(|&end_y| end_y <= clamped_sy + fh);
                    let ve = fr
                        + cache.prefix_y[fr..n]
                            .partition_point(|&start_y| top + start_y - clamped_sy < body.bottom);
                    (vs, ve.max(vs))
                };
                (rec_total, my, fr, fh, clamped_sy, vis_start, vis_end)
            };

            let (_, _, fr0, _, _, vs0, ve0) = compute_window(&s.grid_cache.0.borrow());
            let win_start = vs0.saturating_sub(AUTO_ROW_OVERSCAN).max(fr0);
            let win_end = (ve0 + AUTO_ROW_OVERSCAN).min(n);
            if Self::measure_missing_in_range(s, &fields, &records, base_height, win_start..win_end)
            {
                let (_, _, _, _, _, vs1, ve1) = compute_window(&s.grid_cache.0.borrow());
                Self::measure_missing_in_range(s, &fields, &records, base_height, vs1..ve1.min(n));
            }

            let cache = s.grid_cache.0.borrow();
            let (rec_total, my, fr, fh, clamped_sy, vis_start, vis_end) = compute_window(&cache);
            records_total_y = rec_total;
            max_y = my;
            frozen_rows = fr;
            frozen_y = top + fh;
            sy = clamped_sy;

            for (position, &record_index) in records.iter().enumerate().take(frozen_rows) {
                let start = top + cache.prefix_y[position];
                let h = cache.prefix_y[position + 1] - cache.prefix_y[position];
                let clip_start = start.max(top);
                let clip_end = (start + h).min(body.bottom);
                if clip_end > clip_start {
                    rows.push(Line {
                        index: record_index,
                        position,
                        start,
                        end: start + h,
                        clip_start,
                        clip_end,
                        frozen: true,
                    });
                }
            }
            for (position, &record_index) in records
                .iter()
                .enumerate()
                .take(vis_end.min(n))
                .skip(vis_start)
            {
                let off = cache.prefix_y[position];
                let h = cache.prefix_y[position + 1] - off;
                let start = top + off - sy;
                if start >= body.bottom {
                    break;
                }
                let clip_start = start.max(frozen_y);
                let clip_end = (start + h).min(body.bottom);
                if clip_end > clip_start {
                    rows.push(Line {
                        index: record_index,
                        position,
                        start,
                        end: start + h,
                        clip_start,
                        clip_end,
                        frozen: false,
                    });
                }
            }
        }
        let add_field_rect = if s.editing {
            let col_end = if frozen_columns == fields.len() {
                left + fields_total_x
            } else {
                left + fields_total_x - sx
            };
            let clip_left = col_end.max(frozen_x);
            let clip_right = (col_end + add_field_w).min(body.right);
            let header_bottom = (body.top + HEADER).min(body.bottom);
            (clip_right > clip_left && header_bottom > body.top).then_some(Rect::new(
                clip_left,
                body.top,
                clip_right,
                header_bottom,
            ))
        } else {
            None
        };
        let add_row_rect = if s.editing {
            let start = if frozen_rows == records.len() {
                top + records_total_y
            } else {
                top + records_total_y - sy
            };
            let body_bottom = (body.bottom - footer).max(top);
            let clip_top = start.max(frozen_y);
            let clip_bottom = (start + base_height).min(body_bottom);
            let right_edge = (left + fields_total_x + add_field_w - sx)
                .max(left + 180.0)
                .min(body.right);
            (clip_bottom > clip_top && right_edge > body.left).then_some(Rect::new(
                body.left,
                clip_top,
                right_edge,
                clip_bottom,
            ))
        } else {
            None
        };
        Self {
            columns,
            rows,
            row_count: records.len(),
            frozen_x,
            frozen_y,
            max_x,
            max_y,
            add_row_rect,
            add_field_rect,
        }
    }

    pub fn add_hits(&self, l: &mut Layout, s: &State) {
        let mut resize_entries = Vec::new();
        let footer_top = if l.body.height() > HEADER + 64.0 {
            Some(l.body.bottom - FOOTER)
        } else {
            None
        };
        for column in &self.columns {
            l.entries.push((
                Rect::new(
                    column.clip_start,
                    l.body.top,
                    column.clip_end,
                    l.body.top + HEADER,
                ),
                Hit::Field(column.index),
            ));
            if let Some(ft) = footer_top {
                l.entries.push((
                    Rect::new(column.clip_start, ft, column.clip_end, l.body.bottom),
                    Hit::ColumnSummary(column.index),
                ));
            }
            if column.end >= column.clip_start + 4.0 && column.end <= column.clip_end {
                resize_entries.push((
                    Rect::new(
                        column.end - 4.0,
                        l.body.top,
                        (column.end + 4.0).min(l.body.right),
                        l.body.top + HEADER,
                    ),
                    Hit::Resize(column.index),
                ));
            }
        }
        if let Some(add_field) = self.add_field_rect {
            l.entries.push((add_field, Hit::GridAddField));
        }
        l.entries.extend(resize_entries);
        for row in &self.rows {
            l.entries.push((
                Rect::new(
                    l.body.left,
                    row.clip_start,
                    (l.body.left + GUTTER).min(l.body.right),
                    row.clip_end,
                ),
                Hit::Record(row.index),
            ));
            for column in &self.columns {
                let clip = Rect::new(
                    column.clip_start,
                    row.clip_start,
                    column.clip_end,
                    row.clip_end,
                );
                l.entries.push((clip, Hit::Cell(row.index, column.index)));
                if s.table().fields[column.index].field_type == FieldType::Progress {
                    let cell = Rect::new(column.start, row.start, column.end, row.end);
                    let (_, input) = super::progress_regions(cell);
                    if let Some(input) = intersect(input, clip) {
                        l.entries
                            .push((input, Hit::ProgressInput(row.index, column.index)));
                    }
                }
            }
        }
        if let Some(add_row) = self.add_row_rect {
            l.entries.push((add_row, Hit::GridAddRow));
        }
        let sel_range = s.selected_visible_range();
        let anchored_covers_single = s
            .inline_edit
            .as_ref()
            .is_some_and(|e| e.mode == CellEditMode::Anchored)
            && sel_range.is_some_and(|(r0, r1, c0, c1)| r0 == r1 && c0 == c1);
        if s.editing && s.popup.is_none() && !anchored_covers_single {
            if let Some(range) = sel_range {
                if let Some((_, _, Some((hx, hy)))) =
                    range_box_and_handle(self, l.body, range, true)
                {
                    l.entries.push((
                        Rect::new(hx - 6.0, hy - 6.0, hx + 5.0, hy + 5.0),
                        Hit::FillHandle,
                    ));
                }
            }
        }
    }
}

#[allow(clippy::type_complexity)]
fn range_box_and_handle(
    g: &Grid,
    body: Rect,
    (r_min, r_max, c_min, c_max): (usize, usize, usize, usize),
    allow_handle: bool,
) -> Option<(Rect, Rect, Option<(f32, f32)>)> {
    let footer_h = if body.height() > HEADER + 64.0 {
        FOOTER
    } else {
        0.0
    };
    let data_viewport = Rect::new(
        (body.left + GUTTER).min(body.right),
        (body.top + HEADER).min(body.bottom),
        body.right,
        (body.bottom - footer_h).max(body.top + HEADER),
    );
    let vis_cols: Vec<&Line> = g
        .columns
        .iter()
        .filter(|c| c.position >= c_min && c.position <= c_max)
        .collect();
    let vis_rows: Vec<&Line> = g
        .rows
        .iter()
        .filter(|r| r.position >= r_min && r.position <= r_max)
        .collect();
    let (&first_col, &last_col, &first_row, &last_row) = (
        vis_cols.first()?,
        vis_cols.last()?,
        vis_rows.first()?,
        vis_rows.last()?,
    );
    let box_left = if first_col.position == c_min {
        first_col.start
    } else {
        data_viewport.left - 4.0
    };
    let box_right = if last_col.position == c_max {
        last_col.end
    } else {
        data_viewport.right + 4.0
    };
    let box_top = if first_row.position == r_min {
        first_row.start
    } else {
        data_viewport.top - 4.0
    };
    let box_bottom = if last_row.position == r_max {
        last_row.end
    } else {
        data_viewport.bottom + 4.0
    };
    let handle = (allow_handle
        && last_col.position == c_max
        && last_row.position == r_max
        && box_right >= data_viewport.left
        && box_right <= data_viewport.right + 1.0
        && box_bottom >= data_viewport.top
        && box_bottom <= data_viewport.bottom + 1.0)
        .then_some((box_right, box_bottom));
    Some((
        data_viewport,
        Rect::new(box_left, box_top, box_right, box_bottom),
        handle,
    ))
}

pub(super) fn paint(list: &mut DrawList, s: &State, l: &Layout, g: &Grid, p: &Palette) {
    let text_start = list.len();
    let body = l.body;
    let sel_range = s.selected_visible_range();
    let header_sel_bg = theme::mix(p.accent, p.surface_muted, 0.14);
    let range_fill = theme::mix(p.accent, p.background, 0.10);
    list.rect(
        Rect::new(body.left, body.top, body.right, body.top + HEADER),
        p.surface_muted,
    );
    list.rect(
        Rect::new(
            body.left,
            body.top + HEADER,
            (body.left + GUTTER).min(body.right),
            body.bottom,
        ),
        p.surface_muted,
    );
    for row in &g.rows {
        let row_selected =
            sel_range.is_some_and(|(r0, r1, _, _)| row.position >= r0 && row.position <= r1);
        let gutter_clip = Rect::new(body.left, row.clip_start, body.left + GUTTER, row.clip_end);
        list.push_clip(gutter_clip);
        if row_selected {
            list.rect(
                Rect::new(body.left, row.start, body.left + GUTTER, row.end),
                header_sel_bg,
            );
            list.rect(
                Rect::new(
                    (body.left + GUTTER - 2.0).max(body.left),
                    row.start,
                    (body.left + GUTTER).min(body.right),
                    row.end,
                ),
                p.accent,
            );
        }
        list.text(
            Rect::new(body.left + 10.0, row.start, body.left + 40.0, row.end),
            (row.position + 1).to_string(),
            TextStyle::Caption,
            if row_selected {
                p.accent_text()
            } else {
                p.muted
            },
        );
        list.pop_clip();
        for column in &g.columns {
            let rect = Rect::new(column.start, row.start, column.end, row.end);
            let in_range = sel_range.is_some_and(|(r0, r1, c0, c1)| {
                row.position >= r0
                    && row.position <= r1
                    && column.position >= c0
                    && column.position <= c1
            });
            let is_anchor = s.selected == Some((row.index, column.index));
            list.push_clip(Rect::new(
                column.clip_start,
                row.clip_start,
                column.clip_end,
                row.clip_end,
            ));
            if is_anchor || row.frozen || column.frozen {
                list.rect(rect, p.background);
            }
            if !is_anchor && in_range {
                list.rect(rect, range_fill);
            } else if !in_range && s.hover == Some(Hit::Cell(row.index, column.index)) {
                list.rect(rect, theme::mix(p.surface_muted, p.background, 0.5));
            }
            super::table_border(list, rect, theme::mix(p.border, p.background, 0.35));
            let field = &s.table().fields[column.index];
            let visible_cell = Rect::new(column.clip_start, rect.top, column.clip_end, rect.bottom);
            let resolved = mochi_core::base::resolved_cell_value(
                s.table(),
                &s.table().records[row.index],
                field,
            );
            cell(list, visible_cell, field, &resolved, p);
            list.pop_clip();
        }
    }
    if let Some(add_row) = g.add_row_rect {
        let hovered = s.hover == Some(Hit::GridAddRow);
        list.push_clip(add_row);
        list.rect(
            add_row,
            if hovered {
                theme::mix(p.surface_muted, p.background, 0.65)
            } else {
                theme::mix(p.surface_muted, p.background, 0.25)
            },
        );
        list.hline(
            add_row.left,
            add_row.right,
            add_row.bottom - 1.0,
            theme::mix(p.border, p.background, 0.35),
        );
        list.text(
            Rect::new(
                (body.left + GUTTER + 10.0).min(add_row.right),
                add_row.top,
                add_row.right,
                add_row.bottom,
            ),
            "+ 点击新建一行",
            TextStyle::Caption,
            if hovered { p.foreground } else { p.muted },
        );
        list.pop_clip();
    }
    let anchored_covers_single = s
        .inline_edit
        .as_ref()
        .is_some_and(|e| e.mode == CellEditMode::Anchored)
        && sel_range.is_some_and(|(r0, r1, c0, c1)| r0 == r1 && c0 == c1);
    if let Some(range) = sel_range.filter(|_| !anchored_covers_single) {
        if let Some((data_viewport, sel_box, handle)) =
            range_box_and_handle(g, body, range, s.editing)
        {
            list.push_clip(data_viewport);
            if let Some(Drag::Fill {
                r0,
                r1,
                c0,
                c1,
                target_r0,
                target_r1,
                target_c0,
                target_c1,
            }) = s.drag
            {
                if (target_r0, target_r1, target_c0, target_c1) != (r0, r1, c0, c1) {
                    if let Some((_, fill_box, _)) = range_box_and_handle(
                        g,
                        body,
                        (target_r0, target_r1, target_c0, target_c1),
                        false,
                    ) {
                        list.rect_alpha(fill_box, p.accent, 0.08);
                        super::rect_border_2px(
                            list,
                            fill_box,
                            theme::mix(p.accent, p.border, 0.45),
                        );
                    }
                }
            }
            super::rect_border_2px(list, sel_box, p.accent);
            list.pop_clip();
            if let Some((box_right, box_bottom)) = handle {
                let handle_clip = Rect::new(
                    data_viewport.left,
                    data_viewport.top,
                    body.right,
                    (data_viewport.bottom + 3.0).min(body.bottom),
                );
                list.push_clip(handle_clip);
                list.rect(
                    Rect::new(
                        box_right - 4.0,
                        box_bottom - 4.0,
                        box_right + 3.0,
                        box_bottom + 3.0,
                    ),
                    p.background,
                );
                list.rect(
                    Rect::new(
                        box_right - 3.0,
                        box_bottom - 3.0,
                        box_right + 2.0,
                        box_bottom + 2.0,
                    ),
                    p.accent,
                );
                list.pop_clip();
            }
        }
    }
    for column in &g.columns {
        let field = &s.table().fields[column.index];
        let rect = Rect::new(column.start, body.top, column.end, body.top + HEADER);
        let col_selected =
            sel_range.is_some_and(|(_, _, c0, c1)| column.position >= c0 && column.position <= c1);
        list.push_clip(Rect::new(
            column.clip_start,
            rect.top,
            column.clip_end,
            rect.bottom,
        ));
        if col_selected {
            list.rect(rect, header_sel_bg);
            list.rect(
                Rect::new(rect.left, rect.bottom - 2.0, rect.right, rect.bottom),
                p.accent,
            );
        } else if s
            .located
            .as_ref()
            .and_then(|location| location.field_id.as_deref())
            == Some(field.id.as_str())
        {
            list.rect(rect, p.selection_background_on(p.surface_muted));
        }
        let title_left = (column.clip_start + 10.0).min(column.clip_end);
        let title_right = (column.clip_end - 10.0).max(title_left);
        let header_label = if s.show_field_types {
            format!(
                "{} · {}{}",
                field.name,
                type_name(field.field_type),
                if s.editing { " ▾" } else { "" }
            )
        } else {
            format!("{}{}", field.name, if s.editing { " ▾" } else { "" })
        };
        list.text(
            Rect::new(title_left, rect.top, title_right, rect.bottom),
            text::ellipsize(
                &header_label,
                TextStyle::Caption,
                (column.clip_end - column.clip_start - 20.0).max(0.0),
            ),
            TextStyle::Caption,
            if col_selected {
                p.accent_text()
            } else {
                p.muted
            },
        );
        let border_width = super::table_border_width();
        if border_width > 0.0 {
            list.rect(
                Rect::new(
                    rect.right - border_width,
                    rect.top + 8.0,
                    rect.right,
                    rect.bottom - 8.0,
                ),
                if s.hover == Some(Hit::Resize(column.index)) {
                    p.focus_ring()
                } else {
                    p.border
                },
            );
        }
        list.pop_clip();
    }
    if let Some(add_field) = g.add_field_rect {
        let hovered = s.hover == Some(Hit::GridAddField);
        if hovered {
            list.hover_fill(add_field, theme::RADIUS_SMALL, p);
        }
        list.text_aligned(
            add_field,
            "+",
            TextStyle::Label,
            if hovered { p.foreground } else { p.muted },
            crate::ui::draw::Align::Center,
        );
    }
    let divider = theme::mix(p.foreground, p.border, 0.25);
    if g.frozen_x > body.left + GUTTER {
        list.rect(
            Rect::new(g.frozen_x - 1.0, body.top, g.frozen_x + 1.0, body.bottom),
            divider,
        );
    }
    if g.frozen_y > body.top + HEADER {
        list.hline(body.left, body.right, g.frozen_y, divider);
    }
    if body.height() > HEADER + 64.0 {
        let ft = body.bottom - FOOTER;
        let footer_rect = Rect::new(body.left, ft, body.right, body.bottom);
        list.rect(footer_rect, p.surface_muted);
        list.hline(body.left, body.right, ft, p.border);
        let has_summary = g.columns.iter().any(|column| {
            let field = &s.table().fields[column.index];
            s.view()
                .summaries
                .get(&field.id)
                .copied()
                .unwrap_or_default()
                != SummaryAggregation::None
        });
        let summary_records: Vec<&BaseRecord> = if has_summary {
            s.visible_records()
                .into_iter()
                .filter_map(|i| s.table().records.get(i))
                .collect()
        } else {
            Vec::new()
        };
        for column in &g.columns {
            let field = &s.table().fields[column.index];
            let agg = s
                .view()
                .summaries
                .get(&field.id)
                .copied()
                .unwrap_or_default();
            let text_str = if agg == SummaryAggregation::None {
                String::new()
            } else {
                mochi_core::base::compute_column_summary(s.table(), &summary_records, field, agg)
            };
            let display = if text_str.is_empty() {
                if s.hover == Some(Hit::ColumnSummary(column.index)) {
                    "+ 统计".to_string()
                } else {
                    String::new()
                }
            } else {
                text_str
            };
            if !display.is_empty() {
                let r = Rect::new(
                    (column.clip_start + 8.0).min(column.clip_end),
                    ft,
                    (column.clip_end - 8.0).max(column.clip_start),
                    body.bottom,
                );
                list.text(
                    r,
                    text::ellipsize(&display, TextStyle::Tiny, r.width().max(0.0)),
                    TextStyle::Tiny,
                    p.muted,
                );
            }
        }
    }
    if g.row_count == 0 {
        let hint_top = body.top + if s.editing { 86.0 } else { 65.0 };
        list.text(
            Rect::new(
                body.left + 66.0,
                hint_top,
                body.right - 20.0,
                hint_top + 35.0,
            ),
            if s.table().records.is_empty() {
                mochi_i18n::text("ui.base_view.grid.empty")
            } else {
                mochi_i18n::text("ui.base_view.grid.no_filter_results")
            },
            TextStyle::Label,
            p.muted,
        );
    }
    list.scale_text_since(text_start, s.display_scale);
}

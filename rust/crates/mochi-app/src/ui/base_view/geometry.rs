//! 计算数据表视图的行高、列宽和控件位置。
use super::*;

pub(super) fn grid_row_height(s: &State) -> f32 {
    let minimum = (TextStyle::Table.line_height() + 4.0).clamp(28.0, 96.0);
    let height = s
        .view()
        .row_height
        .unwrap_or(DEFAULT_GRID_ROW_HEIGHT as f64)
        .clamp(minimum as f64, 96.0) as f32
        * s.display_scale;
    height.clamp(minimum * 0.7, 168.0)
}

pub(super) fn grid_max_row_height(s: &State) -> f32 {
    let min_cap = grid_row_height(s).max(48.0 * s.display_scale);
    let cap = s
        .view()
        .max_row_height
        .unwrap_or(DEFAULT_AUTO_MAX_ROW_HEIGHT as f64)
        .clamp(48.0, 480.0) as f32
        * s.display_scale;
    cap.max(min_cap)
}

pub(super) fn truncate_str_safe(s: &str, max_bytes: usize) -> &str {
    mochi_core::text_util::truncate_bytes_boundary(s, max_bytes)
}

pub(super) fn grid_record_row_height(
    s: &State,
    record_index: usize,
    visible_fields: &[usize],
) -> f32 {
    let base = grid_row_height(s);
    if !s.view().auto_row_height {
        return base;
    }
    let Some(record) = s.table().records.get(record_index) else {
        return base;
    };
    let max_h = grid_max_row_height(s);
    let line_h = TextStyle::Table.line_height();
    let pad = super::table_cell_padding();
    let mut tallest = base;
    for &f in visible_fields {
        let Some(field) = s.table().fields.get(f) else {
            continue;
        };
        let inner_w = (display_width(s, field) - pad * 2.0).max(24.0);
        let val = mochi_core::base::resolved_cell_value(s.table(), record, field);
        let cell_h = match field.field_type {
            FieldType::Checkbox | FieldType::Progress => base,
            FieldType::Reference | FieldType::Document => {
                let count = val.as_array().map_or(0, Vec::len).max(1);
                count as f32 * (line_h + 6.0) + 12.0
            }
            FieldType::SingleSelect | FieldType::MultiSelect => {
                let mut lines = 1usize;
                let mut x = 0.0f32;
                for opt in &field.options {
                    let selected = val.as_str() == Some(&opt.id)
                        || val
                            .as_array()
                            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(&opt.id)));
                    if !selected {
                        continue;
                    }
                    let pill_w = (text::measure(&opt.label, TextStyle::Table) + 18.0).min(inner_w);
                    if x > 0.0 && x + pill_w > inner_w {
                        lines += 1;
                        if lines as f32 * (line_h + 6.0) + 12.0 >= max_h {
                            break;
                        }
                        x = 0.0;
                    }
                    x += pill_w + 5.0;
                }
                lines as f32 * (line_h + 6.0) + 12.0
            }
            _ => {
                let raw = format_cell_value(field, &val);
                if raw.is_empty() {
                    base
                } else {
                    let max_lines = ((max_h - 14.0) / line_h).ceil().max(1.0) as usize;
                    let chars_per_line = ((inner_w / 6.0).ceil() as usize).max(24);
                    let mut lines = 0usize;
                    for hard_line in raw.split('\n') {
                        if lines >= max_lines {
                            break;
                        }
                        let hard_line = hard_line.strip_suffix('\r').unwrap_or(hard_line);
                        let byte_cap = chars_per_line
                            .saturating_mul(max_lines.saturating_sub(lines) + 2)
                            .saturating_mul(3);
                        let capped = truncate_str_safe(hard_line, byte_cap);
                        let wrapped = text::wrap_source(capped, TextStyle::Table, inner_w);
                        lines += wrapped.len().max(1);
                    }
                    lines.max(1) as f32 * line_h + 14.0
                }
            }
        };
        tallest = tallest.max(cell_h);
        if tallest >= max_h {
            return max_h;
        }
    }
    tallest.clamp(base, max_h)
}

pub(super) fn type_name(kind: FieldType) -> &'static str {
    TYPES
        .iter()
        .find(|(t, _)| *t == kind)
        .map(|(_, key)| mochi_i18n::text(key))
        .unwrap_or_else(|| mochi_i18n::text("ui.base_view.field_type.text"))
}

pub(super) fn width(field: &BaseField) -> f32 {
    field
        .width
        .unwrap_or(match field.field_type {
            FieldType::DateRange => 330.0,
            FieldType::DateTime => 190.0,
            _ => 180.0,
        })
        .clamp(100.0, 600.0) as f32
}

pub(super) fn display_width(s: &State, field: &BaseField) -> f32 {
    width(field) * s.display_scale
}

pub fn layout(s: &State, area: Rect) -> Layout {
    let top_bar_h = if s.cell_edit_mode == CellEditMode::TopBar {
        s.top_bar_height.clamp(28.0, 240.0)
    } else {
        0.0
    };
    let chrome = toolbar::HEIGHT + top_bar_h;
    let table_tabs_y = area.bottom - 36.0;
    let mut l = Layout {
        body: Rect::new(area.left, area.top + chrome, area.right, table_tabs_y - 8.0),
        ..Default::default()
    };
    l.entries.push((area, Hit::Body));
    toolbar::add_hits(&mut l, s, area, table_tabs_y);
    if top_bar_h > 0.0 {
        let bar = Rect::new(
            area.left,
            area.top + toolbar::HEIGHT,
            area.right,
            area.top + chrome,
        );
        let input = Rect::new(
            (bar.left + 100.0).min(bar.right - 28.0),
            bar.top,
            (bar.right - 28.0).max(bar.left + 100.0),
            (bar.bottom - 1.0).max(bar.top),
        );
        let expand = Rect::new(
            (bar.right - 28.0).max(bar.left),
            bar.top,
            bar.right,
            (bar.top + 31.0).min(bar.bottom),
        );
        let resize = Rect::new(area.left, bar.bottom - 3.0, area.right, bar.bottom + 3.0);
        l.top_bar = Some(bar);
        l.top_bar_input = Some(input);
        l.top_bar_expand = Some(expand);
        l.top_bar_resize = Some(resize);
        if !input.is_empty() {
            l.entries.push((input, Hit::TopBarInput));
        }
        if !expand.is_empty() {
            l.entries.push((expand, Hit::TopBarExpand));
        }
    }
    match s.view().view_type {
        ViewType::Grid => {
            let grid = grid::Grid::new(s, l.body);
            l.max_x = grid.max_x;
            l.max_y = grid.max_y;
            grid.add_hits(&mut l, s);
            l.grid = Some(grid);
        }
        ViewType::Calendar => views::add_calendar_hits(&mut l, s),
        ViewType::Gallery => views::add_gallery_hits(&mut l, s),
        ViewType::Board => board::add_hits(&mut l, s),
    }
    if s.popup.is_none() && s.detail.is_none() && s.date_time_picker.is_none() {
        let body = Rect::new(
            l.body.left,
            l.body.top + if s.grid() { 36.0 } else { 42.0 },
            l.body.right,
            l.body.bottom,
        );
        for (axis, max, offset, other) in [
            (Axis::Horizontal, l.max_x, s.scroll_x, l.max_y > 0.0),
            (Axis::Vertical, l.max_y, s.scroll_y, l.max_x > 0.0),
        ] {
            let body = if let Some(grid) = &l.grid {
                Rect::new(
                    if axis == Axis::Horizontal {
                        grid.frozen_x
                    } else {
                        body.left
                    },
                    if axis == Axis::Vertical {
                        grid.frozen_y
                    } else {
                        body.top
                    },
                    body.right,
                    body.bottom,
                )
            } else {
                body
            };
            if let Some(bar) = Bar::new(body, axis, max, offset, other) {
                if axis == Axis::Horizontal {
                    l.scroll_track = Some(bar.track);
                    l.scroll_thumb = Some(bar.thumb);
                }
                l.entries.push((bar.hotzone, Hit::ScrollTrack));
                l.entries.push((bar.thumb, Hit::ScrollThumb));
                l.scrollbars.push((axis, bar));
            }
        }
        if let Some(resize) = l.top_bar_resize {
            l.entries.push((resize, Hit::TopBarResize));
        }
    }
    if let Some(record) = s.detail.filter(|record| *record < s.table().records.len()) {
        let total = s
            .table()
            .fields
            .iter()
            .map(|field| detail_height(s, record, field))
            .sum::<f32>();
        let is_folder = mochi_core::folder_base::is_folder_base(&s.document);
        let is_folder_md = mochi_core::folder_base::is_folder_markdown_record(&s.document, record);
        let max_w: f32 = if is_folder { 720.0 } else { 600.0 };
        let width = max_w.min((area.width() - 64.0).max(160.0));
        let height = if is_folder_md {
            (area.height() - 64.0).clamp(260.0, 680.0)
        } else {
            (total + 206.0).min((area.height() - 80.0).max(180.0))
        };
        let left = area.left + (area.width() - width) / 2.0;
        let top = area.top + (area.height() - height) / 2.0;
        let panel = Rect::new(left, top, left + width, top + height);
        l.detail = Some(panel);
        l.entries.push((area, Hit::DetailBackdrop));
        l.entries.push((panel, Hit::DetailBody));
        l.entries.push((
            Rect::new(
                panel.right - 40.0,
                panel.top + 10.0,
                panel.right - 10.0,
                panel.top + 40.0,
            ),
            Hit::CloseDetail,
        ));
        l.entries.push((
            Rect::new(
                panel.left + 16.0,
                panel.top + 52.0,
                panel.left + 136.0,
                panel.top + 82.0,
            ),
            Hit::CopyRecord(record),
        ));
        l.entries.push((
            Rect::new(
                panel.right - 148.0,
                panel.top + 52.0,
                panel.right - 24.0,
                panel.top + 82.0,
            ),
            Hit::ToggleEditing,
        ));
        if s.editing {
            l.entries.push((
                Rect::new(
                    panel.left + 144.0,
                    panel.top + 52.0,
                    panel.left + 190.0,
                    panel.top + 82.0,
                ),
                Hit::RecordMenu(record),
            ));
        }
        let split_y = is_folder_md.then(|| {
            let body_total = panel.bottom - (panel.top + 98.0);
            let props_pref = (total + 8.0).min(body_total * 0.52).max(110.0);
            (panel.top + 98.0 + props_pref).min((panel.bottom - 180.0).max(panel.top + 130.0))
        });
        l.detail_split_y = split_y;
        let content = Rect::new(
            panel.left + 16.0,
            panel.top + 98.0,
            panel.right - 16.0,
            split_y.map_or(panel.bottom - 12.0, |sy| sy - 8.0),
        );
        l.detail_max = if is_folder_md {
            (total - content.height()).max(0.0)
        } else {
            (total + 128.0 - content.height()).max(0.0)
        };
        let mut y = content.top - s.detail_scroll.min(l.detail_max);
        for (field_index, field) in s.table().fields.iter().enumerate() {
            let h = detail_height(s, record, field);
            let mut add = |rect: Rect, hit: Hit| {
                let rect = Rect::new(
                    rect.left,
                    rect.top.max(content.top),
                    rect.right,
                    rect.bottom.min(content.bottom),
                );
                if rect.height() > 0.0 {
                    l.entries.push((rect, hit));
                }
            };
            if matches!(field.field_type, FieldType::Reference | FieldType::Document) {
                let urls = s.table().records[record]
                    .values
                    .get(&field.id)
                    .and_then(Value::as_array);
                for index in 0..urls.map_or(0, Vec::len) {
                    let top = y + 22.0 + index as f32 * 34.0;
                    add(
                        Rect::new(
                            content.left,
                            top,
                            content.right - if s.editing { 34.0 } else { 0.0 },
                            top + 30.0,
                        ),
                        Hit::OpenReference(record, field_index, index),
                    );
                    if s.editing {
                        add(
                            Rect::new(content.right - 30.0, top, content.right, top + 30.0),
                            Hit::RemoveReference(record, field_index, index),
                        );
                    }
                }
                if s.editing {
                    let top = y + 22.0 + urls.map_or(0, Vec::len) as f32 * 34.0;
                    add(
                        Rect::new(content.left, top, content.right, top + 30.0),
                        Hit::AddReference(record, field_index),
                    );
                }
            } else {
                add(
                    Rect::new(content.left, y + 22.0, content.right, y + h - 12.0),
                    Hit::Cell(record, field_index),
                );
            }
            y += h;
        }
        if let Some(sy) = split_y {
            let open_btn = Rect::new(
                (panel.right - 154.0).max(panel.left + 16.0),
                sy + 6.0,
                panel.right - 16.0,
                sy + 34.0,
            );
            l.entries.push((open_btn, Hit::RecordSubDoc(record)));
            let body_input = Rect::new(
                panel.left + 16.0,
                (sy + 40.0).min(panel.bottom - 14.0),
                panel.right - 16.0,
                panel.bottom - 14.0,
            );
            if body_input.height() > 24.0 {
                l.detail_body_input = Some(body_input);
                l.entries.push((body_input, Hit::DetailBodyInput));
            }
        } else {
            let sub_top = (y + 38.0).max(content.top);
            let sub_bottom = (y + 72.0).min(content.bottom);
            if sub_bottom > sub_top {
                l.entries.push((
                    Rect::new(content.left, sub_top, content.right, sub_bottom),
                    Hit::RecordSubDoc(record),
                ));
            }
        }
    }
    if let Some(Popup::DateTime(record, field)) = s.popup {
        let anchor = l.rect_of(Hit::Cell(record, field));
        let menu = popup_geometry::place_fixed(
            area,
            anchor,
            date_time_picker::WIDTH,
            date_time_picker::HEIGHT,
        );
        l.menu = Some(menu);
        l.entries.push((area, Hit::Dismiss));
        date_time_picker::layout(s, menu, &mut l);
    } else if s.popup.is_some() {
        let items = s.menu_items();
        let mut menu = match s.popup_anchor.and_then(|hit| l.rect_of(hit)) {
            Some(anchor) => crate::ui::widgets::Menu::open_anchored(items, anchor, area),
            None => crate::ui::widgets::Menu::open_at(items, area.left, area.top, area),
        };
        menu.set_scroll_offset(s.popup_scroll);
        menu.set_scrollbar_interaction(s.popup_scrollbar.clone());
        menu.hover = match s.hover {
            Some(Hit::Menu(index)) if menu.items.get(index).is_some_and(|item| !item.disabled) => {
                Some(index)
            }
            _ => None,
        };
        l.menu = Some(menu.rect);
        l.menu_max = menu.max_scroll();
        l.entries.push((area, Hit::Dismiss));
        for index in 0..menu.items.len() {
            if let Some(rect) = menu
                .item_rect(index)
                .map(|rect| rect.intersect(&menu.list_rect()))
                .filter(|rect| !rect.is_empty())
            {
                l.entries.push((rect, Hit::Menu(index)));
            }
        }
        if s.popup == Some(Popup::MoreToolbar) {
            let strip_h = 38.0;
            let min_width = 236.0f32;
            if menu.rect.width() < min_width {
                let extra = min_width - menu.rect.width();
                menu.rect.left = (menu.rect.left - extra).max(area.left + 8.0);
                if menu.rect.width() < min_width {
                    menu.rect.right = (menu.rect.left + min_width).min(area.right - 8.0);
                }
            }
            if menu.rect.bottom + strip_h <= area.bottom - 8.0 {
                menu.rect.bottom += strip_h;
            } else {
                let shift = (menu.rect.bottom + strip_h - (area.bottom - 8.0)).max(0.0);
                menu.rect.top = (menu.rect.top - shift).max(area.top + 8.0);
                menu.rect.bottom = (menu.rect.bottom + strip_h - shift).min(area.bottom - 8.0);
            }
            let bar = Rect::new(
                menu.rect.left,
                (menu.rect.bottom - strip_h).max(menu.rect.top),
                menu.rect.right,
                menu.rect.bottom,
            );
            let btn_w = 26.0;
            let btn_h = 26.0;
            let gap = 4.0;
            let total_btns_w =
                CellEditMode::ALL.len() as f32 * btn_w + (CellEditMode::ALL.len() - 1) as f32 * gap;
            let mut x = (bar.right - 10.0 - total_btns_w).max(bar.left + 82.0);
            let y = bar.top + (bar.height() - btn_h) / 2.0;
            for mode in CellEditMode::ALL {
                let btn = Rect::new(x, y, x + btn_w, y + btn_h);
                l.edit_mode_hits.push((btn, mode));
                l.entries.push((btn, Hit::CellEditMode(mode)));
                x += btn_w + gap;
            }
            l.edit_mode_bar = Some(bar);
            l.menu = Some(menu.rect);
        }
        l.popup_menu = Some(menu);
    }
    if let Some(edit) = s
        .inline_edit
        .as_ref()
        .filter(|e| e.mode == CellEditMode::Anchored)
    {
        let cell_rect = l
            .rect_of(Hit::Cell(edit.record, edit.field))
            .or_else(|| l.rect_of(Hit::ProgressInput(edit.record, edit.field)));
        if let Some(cell_rect) = cell_rect {
            let bounds = l.detail.unwrap_or(l.body);
            let w = cell_rect
                .width()
                .max(120.0)
                .min((bounds.width() - 4.0).max(120.0));
            let min_h = cell_rect.height().max(32.0);
            let left = cell_rect
                .left
                .clamp(bounds.left, (bounds.right - w).max(bounds.left));
            let top = cell_rect
                .top
                .clamp(bounds.top, (bounds.bottom - min_h).max(bounds.top));
            let max_h = (bounds.bottom - top - 2.0).max(min_h);
            let natural_h = edit.field_input.multiline_height(w) + 4.0;
            let h = natural_h.max(cell_rect.height()).clamp(min_h, max_h);
            let anchored = Rect::new(left, top, left + w, top + h);
            l.anchored_edit = Some(anchored);
            l.entries.push((anchored, Hit::AnchoredInput));
        }
    }
    l
}

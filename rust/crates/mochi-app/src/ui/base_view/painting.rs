//! 绘制数据表网格、单元格、弹窗和菜单。
use super::*;

pub(super) fn option_color(color: OptionColor) -> u32 {
    match color {
        OptionColor::Gray => 0x64748b,
        OptionColor::Red => 0xef4444,
        OptionColor::Orange => 0xf97316,
        OptionColor::Yellow => 0xca8a04,
        OptionColor::Green => 0x16a34a,
        OptionColor::Blue => 0x3b82f6,
        OptionColor::Purple => 0xa855f7,
        OptionColor::Pink => 0xec4899,
    }
}

pub(super) fn pill(
    list: &mut DrawList,
    r: Rect,
    label: &str,
    color: OptionColor,
    p: &Palette,
) -> f32 {
    let w = (text::measure(label, TextStyle::Table) + 18.0)
        .min(r.width())
        .max(0.0);
    let color = option_color(color);
    let vertical = ((r.height() - TextStyle::Table.line_height()).max(0.0) * 0.4).max(0.0);
    let rect = Rect::new(r.left, r.top + vertical, r.left + w, r.bottom - vertical);
    list.rounded_surface(
        rect,
        theme::RADIUS_SMALL,
        theme::mix(color, p.background, 0.18),
    );
    list.text(
        Rect::new(rect.left + 8.0, rect.top, rect.right - 6.0, rect.bottom),
        text::ellipsize(label, TextStyle::Table, (w - 14.0).max(0.0)),
        TextStyle::Table,
        theme::mix(color, p.foreground, 0.78),
    );
    w
}

pub(super) fn cell(list: &mut DrawList, r: Rect, field: &BaseField, value: &Value, p: &Palette) {
    list.push_clip(r);
    let padding = table_cell_padding().min(r.width().max(0.0) / 2.0);
    let inner = Rect::new(r.left + padding, r.top, r.right - padding, r.bottom);
    match field.field_type {
        FieldType::Reference | FieldType::Document => {
            let urls = value.as_array().map(Vec::as_slice).unwrap_or_default();
            let mut x = inner.left;
            for url in urls.iter().filter_map(Value::as_str) {
                if x >= inner.right {
                    break;
                }
                x += pill(
                    list,
                    Rect::new(x, r.top, inner.right, r.bottom),
                    &format!("↗ {}", format_base_reference(url)),
                    OptionColor::Blue,
                    p,
                ) + 5.0;
            }
        }
        FieldType::SingleSelect | FieldType::MultiSelect => {
            let mut x = inner.left;
            for option in &field.options {
                if value.as_str() == Some(&option.id)
                    || value
                        .as_array()
                        .is_some_and(|v| v.iter().any(|v| v.as_str() == Some(&option.id)))
                {
                    if x >= inner.right {
                        break;
                    }
                    x += pill(
                        list,
                        Rect::new(x, r.top, inner.right, r.bottom),
                        &option.label,
                        option.color,
                        p,
                    ) + 5.0;
                }
            }
        }
        FieldType::Checkbox => {
            let size = TextStyle::Table.font_size().clamp(16.0, 24.0);
            let top = r.top + (r.height() - size).max(0.0) / 2.0;
            let rect = Rect::new(inner.left, top, inner.left + size, top + size);
            list.rounded_border(rect, theme::RADIUS_SMALL, p.border_strong());
            if value.as_bool() == Some(true) {
                list.rounded_rect(rect, theme::RADIUS_SMALL, p.accent_subtle());
                list.rounded_border(rect, theme::RADIUS_SMALL, p.border_strong());
                list.text(rect, "✓", TextStyle::Table, p.accent_text());
            }
        }
        FieldType::Progress => {
            if let Some(n) = value.as_f64() {
                // 数值放在一个小输入框里，与可拖动的轨道分开。
                // 绘制、命中和拖动共用 progress_regions 的位置。
                let (bar, input) = super::progress_regions(r);
                list.rounded_rect(bar, theme::RADIUS_SMALL, p.surface_muted);
                list.rounded_rect(
                    Rect::new(
                        bar.left,
                        bar.top,
                        bar.left + bar.width() * (n / 100.0) as f32,
                        bar.bottom,
                    ),
                    theme::RADIUS_SMALL,
                    p.accent,
                );
                list.rounded_rect(input, theme::RADIUS_SMALL, p.surface_elevated);
                list.rounded_border(input, theme::RADIUS_SMALL, p.border);
                list.text(input, format!("{n:.0}%"), TextStyle::Table, p.muted);
            }
        }
        _ => {
            let raw = format_cell_value(field, value);
            let color = if field.field_type == FieldType::Url {
                p.accent_text()
            } else {
                p.foreground
            };
            let line_h = TextStyle::Table.line_height();
            let avail_w = inner.width().max(0.0);
            if inner.height() >= (line_h * 2.1).max(44.0) && !raw.is_empty() && avail_w > 12.0 {
                let max_lines = ((inner.height() - 6.0) / line_h).ceil().max(1.0) as usize;
                let chars_per_line = ((avail_w / 6.0).ceil() as usize).max(24);
                let mut lines_drawn = 0usize;
                let mut y = inner.top + 6.0;
                for hard_line in raw.split('\n') {
                    if y + line_h > inner.bottom || lines_drawn >= max_lines {
                        break;
                    }
                    let hard_line = hard_line.strip_suffix('\r').unwrap_or(hard_line);
                    let byte_cap = chars_per_line
                        .saturating_mul(max_lines.saturating_sub(lines_drawn) + 2)
                        .saturating_mul(3);
                    let capped = super::geometry::truncate_str_safe(hard_line, byte_cap);
                    for runs in text::wrap_source(capped, TextStyle::Table, avail_w) {
                        if y + line_h > inner.bottom || lines_drawn >= max_lines {
                            break;
                        }
                        let line_text =
                            runs.iter().map(|run| run.text.as_str()).collect::<String>();
                        list.text(
                            Rect::new(inner.left, y, inner.right, y + line_h),
                            line_text,
                            TextStyle::Table,
                            color,
                        );
                        y += line_h;
                        lines_drawn += 1;
                    }
                }
            } else {
                let capped_raw = super::geometry::truncate_str_safe(&raw, 1024);
                list.text(
                    inner,
                    text::ellipsize(capped_raw, TextStyle::Table, avail_w),
                    TextStyle::Table,
                    color,
                );
            }
        }
    }
    list.pop_clip();
}

pub fn paint(list: &mut DrawList, area: Rect, s: &State, l: &Layout, p: &Palette) {
    list.push_clip(area);
    // 两个编辑器共用宿主绘制的文档背景/卡片配置。
    // 这里若整面填充不透明底色，会盖掉宿主设置的不透明度。
    list.hline(area.left, area.right, area.top + 41.0, p.border);
    list.hline(area.left, area.right, area.top + toolbar::HEIGHT, p.border);
    if l.body.top > area.top + toolbar::HEIGHT + 0.5 {
        list.hline(area.left, area.right, l.body.top, p.border);
    }
    let table_tabs_top = l.body.bottom + 4.0;
    list.rect(
        Rect::new(area.left, table_tabs_top, area.right, area.bottom),
        p.surface_muted,
    );
    list.hline(area.left, area.right, table_tabs_top, p.border);
    toolbar::paint(list, s, l, area, p);
    if let Some(bar) = l.top_bar {
        paint_top_edit_bar(list, s, l, bar, p);
    }
    list.push_clip(l.body);
    if let Some(grid) = &l.grid {
        grid::paint(list, s, l, grid, p);
    } else if s.view().view_type == ViewType::Calendar {
        views::paint_calendar(list, s, l, p);
    } else if s.view().view_type == ViewType::Gallery {
        views::paint_gallery(list, s, l, p);
    } else {
        board::paint(list, s, l, p);
    }
    list.pop_clip();
    s.scrollbars.paint(list, &l.scrollbars, p);
    if s.popup.is_none() && s.detail.is_none() && s.inline_edit.is_none() {
        if let Some(Hit::Cell(r, f)) = s.hover {
            if let Some(cell_rect) = l.rect_of(Hit::Cell(r, f)) {
                if let (Some(record), Some(field)) =
                    (s.table().records.get(r), s.table().fields.get(f))
                {
                    let value = mochi_core::base::resolved_cell_value(s.table(), record, field);
                    let label = format_cell_value(field, &value);
                    if !label.is_empty() {
                        let max_wrap_width: f32 = 400.0;
                        let wrap_w: f32 = max_wrap_width - 24.0;
                        let table_line_height = TextStyle::Table.line_height();
                        let max_lines = 20usize;
                        let chars_per_line = ((wrap_w / 6.0).ceil() as usize).max(24);
                        let mut lines = Vec::new();
                        for hard_line in label.split('\n') {
                            if lines.len() > max_lines {
                                break;
                            }
                            let hard_line = hard_line.strip_suffix('\r').unwrap_or(hard_line);
                            let byte_cap = chars_per_line
                                .saturating_mul(max_lines.saturating_sub(lines.len()) + 3)
                                .saturating_mul(3);
                            let capped = super::geometry::truncate_str_safe(hard_line, byte_cap);
                            for runs in text::wrap_source(capped, TextStyle::Table, wrap_w) {
                                let line_text =
                                    runs.iter().map(|run| run.text.as_str()).collect::<String>();
                                lines.push(line_text);
                                if lines.len() > max_lines {
                                    break;
                                }
                            }
                        }
                        if lines.is_empty() {
                            lines.push(String::new());
                        }

                        let truncated = lines.len() > max_lines;
                        if truncated {
                            lines.truncate(max_lines);
                            if let Some(last) = lines.last_mut() {
                                last.push('…');
                            }
                        }

                        let text_width = lines
                            .iter()
                            .map(|l| text::measure(l, TextStyle::Table))
                            .fold(0.0, f32::max)
                            + 24.0;
                        let text_width = text_width.clamp(60.0, max_wrap_width);
                        let text_height = (lines.len() as f32 * table_line_height + 8.0).max(28.0);

                        let left = (cell_rect.left + 16.0).clamp(
                            area.left + 4.0,
                            (area.right - text_width - 4.0).max(area.left + 4.0),
                        );
                        let top = if cell_rect.bottom + text_height + 4.0 <= area.bottom {
                            cell_rect.bottom + 4.0
                        } else if cell_rect.top - text_height - 4.0 >= area.top {
                            cell_rect.top - text_height - 4.0
                        } else {
                            area.top + 4.0
                        };

                        let tooltip_rect =
                            Rect::new(left, top, left + text_width, top + text_height);
                        list.rounded_rect(tooltip_rect, theme::RADIUS_CONTROL, p.surface_elevated);
                        list.rounded_border(tooltip_rect, theme::RADIUS_CONTROL, p.border);

                        let mut line_y = tooltip_rect.top + 4.0;
                        for line in lines {
                            list.text(
                                Rect::new(
                                    tooltip_rect.left + 12.0,
                                    line_y,
                                    tooltip_rect.right - 12.0,
                                    line_y + table_line_height,
                                ),
                                &line,
                                TextStyle::Table,
                                p.foreground,
                            );
                            line_y += table_line_height;
                        }
                    }
                }
            }
        }
    }
    toolbar::paint_tooltip_overlay(list, s, l, area, p);
    if s.detail.is_none() {
        paint_anchored_edit(list, area, s, l, p);
        paint_popup(list, s, l, p);
    }
    list.pop_clip();
}

pub fn paint_modal(list: &mut DrawList, viewport: Rect, s: &State, p: &Palette) {
    if s.detail.is_none() {
        return;
    }
    let l = layout(s, viewport);
    list.rect_alpha(viewport, 0x000000, 0.28);
    paint_detail(list, s, &l, p);
    paint_anchored_edit(list, viewport, s, &l, p);
    paint_popup(list, s, &l, p);
}

fn paint_anchored_edit(list: &mut DrawList, area: Rect, s: &State, l: &Layout, p: &Palette) {
    let Some((anchored, edit)) = l.anchored_edit.zip(
        s.inline_edit
            .as_ref()
            .filter(|e| e.mode == CellEditMode::Anchored),
    ) else {
        return;
    };
    let border_color = if s.error.is_empty() {
        p.accent
    } else {
        p.danger
    };
    list.rect(anchored, p.background);
    let mut field = edit.field_input.clone();
    field.paint_multiline_with_look(
        list,
        anchored,
        s.popup.is_none(),
        p,
        crate::ui::widgets::FieldLook::bare(),
    );
    super::rect_border_2px(list, anchored, border_color);
    list.rect(
        Rect::new(
            (anchored.right - 6.0).max(anchored.left),
            (anchored.bottom - 6.0).max(anchored.top),
            (anchored.right - 2.0).max(anchored.left),
            (anchored.bottom - 2.0).max(anchored.top),
        ),
        border_color,
    );
    if !s.error.is_empty() {
        let msg_w = (text::measure(&s.error, TextStyle::Tiny) + 16.0).clamp(120.0, 320.0);
        let msg_h = 24.0;
        let left = anchored.left.clamp(
            area.left + 4.0,
            (area.right - msg_w - 4.0).max(area.left + 4.0),
        );
        let top = if anchored.bottom + msg_h + 4.0 <= area.bottom {
            anchored.bottom + 3.0
        } else {
            (anchored.top - msg_h - 3.0).max(area.top + 4.0)
        };
        let tip = Rect::new(left, top, left + msg_w, top + msg_h);
        list.rounded_rect(tip, 4.0, p.surface_elevated);
        list.rounded_border(tip, 4.0, p.danger);
        list.text(
            Rect::new(tip.left + 8.0, tip.top, tip.right - 8.0, tip.bottom),
            text::ellipsize(&s.error, TextStyle::Tiny, (msg_w - 16.0).max(0.0)),
            TextStyle::Tiny,
            p.danger,
        );
    }
}

fn paint_popup(list: &mut DrawList, s: &State, l: &Layout, p: &Palette) {
    if matches!(s.popup, Some(Popup::DateTime(..))) {
        if let Some(menu) = l.menu {
            date_time_picker::paint(list, s, menu, p);
        }
        return;
    }
    if let Some(menu) = &l.popup_menu {
        menu.paint(list, p);
        if let Some(bar) = l.edit_mode_bar {
            list.hline(bar.left + 10.0, bar.right - 10.0, bar.top, p.border);
            list.text(
                Rect::new(bar.left + 14.0, bar.top, bar.left + 84.0, bar.bottom),
                "编辑形式：",
                TextStyle::Caption,
                p.muted,
            );
            for (btn, mode) in &l.edit_mode_hits {
                let active = s.cell_edit_mode == *mode;
                let hovered = s.hover == Some(Hit::CellEditMode(*mode));
                if active {
                    list.rounded_rect(*btn, theme::RADIUS_CONTROL, p.selection_background());
                    list.rounded_border(*btn, theme::RADIUS_CONTROL, p.accent);
                } else if hovered {
                    list.hover_fill(*btn, theme::RADIUS_CONTROL, p);
                }
                let color = if active {
                    p.accent
                } else if hovered {
                    p.foreground
                } else {
                    p.muted
                };
                let icon = match mode {
                    CellEditMode::Modal => crate::ui::icons::Icon::APP_WINDOW,
                    CellEditMode::Anchored => crate::ui::icons::Icon::EDIT2,
                    CellEditMode::TopBar => crate::ui::icons::Icon::PANEL_TOP,
                    CellEditMode::RightPanel => crate::ui::icons::Icon::PANEL_RIGHT,
                };
                list.icon(
                    btn.inset(crate::ui::layout::Edges::xy(5.0, 5.0)),
                    icon,
                    color,
                );
            }
            if let Some(Hit::CellEditMode(mode)) = s.hover {
                if let Some((btn, _)) = l.edit_mode_hits.iter().find(|(_, m)| *m == mode) {
                    let label = mode.label();
                    let w = text::measure(label, TextStyle::Caption) + 16.0;
                    let cx = (btn.left + btn.right) * 0.5;
                    let tip = Rect::new(
                        (cx - w * 0.5).max(bar.left),
                        btn.top - 28.0,
                        (cx + w * 0.5).max(bar.left + w),
                        btn.top - 4.0,
                    );
                    list.popover_surface(tip, theme::RADIUS_CONTROL, p);
                    list.text_aligned(
                        tip,
                        label,
                        TextStyle::Caption,
                        p.foreground,
                        crate::ui::draw::Align::Center,
                    );
                }
            }
        }
    }
}

fn paint_top_edit_bar(list: &mut DrawList, s: &State, l: &Layout, bar: Rect, p: &Palette) {
    list.rect(bar, p.background);
    let name_right = (bar.left + 72.0).min(bar.right);
    let fx_right = (bar.left + 100.0).min(bar.right);
    let header_bottom = (bar.top + 32.0).min(bar.bottom);
    let name_box = Rect::new(bar.left, bar.top, name_right, bar.bottom);
    let fx_box = Rect::new(name_right, bar.top, fx_right, bar.bottom);
    list.rect(name_box, p.surface_muted);
    list.rect(fx_box, p.surface_muted);
    list.vline(name_right, bar.top, bar.bottom, p.border);
    list.vline(fx_right, bar.top, bar.bottom, p.border);
    let coord_label = match (s.selected, s.selection_end) {
        (Some((r0, f0)), Some((r1, f1))) if (r0, f0) != (r1, f1) => format!(
            "{}:{}",
            super::cell_coordinate_label(s, r0, f0),
            super::cell_coordinate_label(s, r1, f1)
        ),
        (Some((r, f)), _) => super::cell_coordinate_label(s, r, f),
        (None, _) => "—".to_owned(),
    };
    list.text_aligned(
        Rect::new(
            name_box.left + 4.0,
            bar.top,
            name_box.right - 4.0,
            header_bottom,
        ),
        text::ellipsize(
            &coord_label,
            TextStyle::Caption,
            (name_box.width() - 8.0).max(12.0),
        ),
        TextStyle::Caption,
        if s.selected.is_some() {
            p.foreground
        } else {
            p.muted
        },
        crate::ui::draw::Align::Center,
    );
    list.text_aligned(
        Rect::new(fx_box.left, bar.top, fx_box.right, header_bottom),
        "fx",
        TextStyle::Caption,
        p.muted,
        crate::ui::draw::Align::Center,
    );
    if let Some(expand) = l.top_bar_expand {
        list.rect(
            Rect::new(expand.left, bar.top, bar.right, bar.bottom),
            p.surface_muted,
        );
        list.vline(expand.left, bar.top, bar.bottom, p.border);
        if s.hover == Some(Hit::TopBarExpand) {
            list.hover_fill(expand, theme::RADIUS_SMALL, p);
        }
        let icon = if s.top_bar_height > 40.0 {
            crate::ui::icons::Icon::CHEVRON_UP
        } else {
            crate::ui::icons::Icon::CHEVRON_DOWN
        };
        list.icon_centered(expand, icon, 14.0, p.muted);
    }
    if let Some(input_rect) = l.top_bar_input {
        if let Some(edit) = s
            .inline_edit
            .as_ref()
            .filter(|e| e.mode == CellEditMode::TopBar)
        {
            let mut field = edit.field_input.clone();
            field.paint_multiline_with_look(
                list,
                input_rect,
                s.popup.is_none() && s.detail.is_none(),
                p,
                crate::ui::widgets::FieldLook::bare(),
            );
        } else {
            let preview = s.selected.and_then(|(r, f)| {
                let t = s.table();
                let field = t.fields.get(f)?;
                let record = t.records.get(r)?;
                let val = mochi_core::base::resolved_cell_value(t, record, field);
                Some(mochi_core::base::format_cell_value(field, &val))
            });
            let (text_str, color) = match preview.as_deref() {
                Some(txt) if !txt.is_empty() => (txt, p.foreground),
                _ => ("点击单元格以在此编辑…", p.muted),
            };
            list.push_clip(input_rect);
            let avail_w = (input_rect.width() - 16.0).max(20.0);
            let line_h = TextStyle::Table.line_height();
            if input_rect.height() >= 44.0 {
                let mut y = input_rect.top + 6.0;
                for hard_line in text_str.split('\n') {
                    let hard_line = hard_line.strip_suffix('\r').unwrap_or(hard_line);
                    for runs in text::wrap_source(hard_line, TextStyle::Table, avail_w) {
                        if y + line_h > input_rect.bottom {
                            break;
                        }
                        let line_text =
                            runs.iter().map(|run| run.text.as_str()).collect::<String>();
                        list.text(
                            Rect::new(input_rect.left + 8.0, y, input_rect.right - 8.0, y + line_h),
                            line_text,
                            TextStyle::Table,
                            color,
                        );
                        y += line_h;
                    }
                }
            } else {
                let single_line = text_str.replace('\n', " ");
                list.text(
                    input_rect.inset(crate::ui::layout::Edges::xy(8.0, 0.0)),
                    text::ellipsize(&single_line, TextStyle::Table, avail_w),
                    TextStyle::Table,
                    color,
                );
            }
            list.pop_clip();
        }
    }
    let resizing =
        s.hover == Some(Hit::TopBarResize) || matches!(s.drag, Some(Drag::TopBarResize { .. }));
    if resizing {
        list.rect(
            Rect::new(bar.left, bar.bottom - 1.0, bar.right, bar.bottom + 1.0),
            p.accent,
        );
    } else {
        list.hline(bar.left, bar.right, bar.bottom, p.border);
    }
}

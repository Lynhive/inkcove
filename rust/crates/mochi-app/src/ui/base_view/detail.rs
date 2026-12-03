//! 计算并绘制数据表记录的详情视图。
use super::*;
use crate::ui::interaction::ScrollState;

pub(super) fn detail_height(s: &State, record: usize, field: &BaseField) -> f32 {
    if matches!(field.field_type, FieldType::Reference | FieldType::Document) {
        let count = s.table().records[record]
            .values
            .get(&field.id)
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        34.0 + (count + usize::from(s.editing)).max(1) as f32 * table_reference_row_height()
    } else {
        72.0
    }
}

pub(super) fn paint_detail(list: &mut DrawList, s: &State, l: &Layout, p: &Palette) {
    let (Some(panel), Some(record_index)) = (l.detail, s.detail) else {
        return;
    };
    let Some(record) = s.table().records.get(record_index) else {
        return;
    };
    list.rounded_rect_alpha(
        Rect::new(
            panel.left - 6.0,
            panel.top + 5.0,
            panel.right + 6.0,
            panel.bottom + 10.0,
        ),
        16.0,
        0x000000,
        0.12,
    );
    list.rounded_rect(panel, 14.0, p.surface_elevated);
    list.rounded_border(panel, 14.0, p.border);
    let title = s
        .table()
        .fields
        .first()
        .map(|field| {
            let value = mochi_core::base::resolved_cell_value(s.table(), record, field);
            format_cell_value(field, &value)
        })
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| mochi_i18n::text("ui.base_view.detail.title").into());
    list.text(
        Rect::new(
            panel.left + 18.0,
            panel.top + 10.0,
            panel.right - 46.0,
            panel.top + 42.0,
        ),
        text::ellipsize(&title, TextStyle::Large, panel.width() - 66.0),
        TextStyle::Large,
        p.foreground,
    );
    for (rect, hit) in &l.entries {
        if rect.left < panel.left
            || rect.right > panel.right
            || rect.top < panel.top
            || rect.bottom > panel.bottom
        {
            continue;
        }
        let label = match hit {
            Hit::CloseDetail => "×",
            Hit::CopyRecord(_) => mochi_i18n::text("ui.base_view.detail.copy_record_link"),
            Hit::RecordMenu(_) => "···",
            Hit::ToggleEditing => {
                if s.editing {
                    mochi_i18n::text("ui.base_view.detail.finish_editing")
                } else {
                    mochi_i18n::text("ui.base_view.detail.edit_record")
                }
            }
            _ => continue,
        };
        if s.hover == Some(*hit) {
            list.hover_fill(*rect, 6.0, p);
        }
        if matches!(hit, Hit::CopyRecord(_)) {
            list.rounded_border(*rect, 6.0, p.border);
        }
        if *hit == Hit::ToggleEditing {
            list.rounded_rect(*rect, 6.0, p.selection_background_on(p.background));
            list.rounded_border(*rect, 6.0, p.focus_ring());
        }
        list.text(
            Rect::new(rect.left + 8.0, rect.top, rect.right - 6.0, rect.bottom),
            label,
            TextStyle::Caption,
            if *hit == Hit::ToggleEditing {
                p.accent_text()
            } else {
                p.muted
            },
        );
    }
    list.hline(
        panel.left + 16.0,
        panel.right - 16.0,
        panel.top + 90.0,
        p.border,
    );
    let content = Rect::new(
        panel.left + 16.0,
        panel.top + 98.0,
        panel.right - 16.0,
        l.detail_split_y.map_or(panel.bottom - 12.0, |sy| sy - 8.0),
    );
    list.push_clip(content);
    let mut y = content.top - s.detail_scroll.min(l.detail_max);
    for (field_index, field) in s.table().fields.iter().enumerate() {
        let height = detail_height(s, record_index, field);
        let value = record.values.get(&field.id).unwrap_or(&Value::Null);
        list.text(
            Rect::new(content.left, y, content.right, y + 22.0),
            &field.name,
            TextStyle::Tiny,
            p.muted,
        );
        if matches!(field.field_type, FieldType::Reference | FieldType::Document) {
            let row_height = table_reference_row_height();
            let values = value.as_array();
            for (index, url) in values
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .enumerate()
            {
                let top = y + 22.0 + index as f32 * row_height;
                let rect = Rect::new(
                    content.left,
                    top,
                    content.right - if s.editing { 34.0 } else { 0.0 },
                    top + row_height - 4.0,
                );
                list.rounded_rect(
                    rect,
                    6.0,
                    theme::mix(
                        p.foreground,
                        p.background,
                        if s.hover == Some(Hit::OpenReference(record_index, field_index, index)) {
                            0.12
                        } else {
                            0.06
                        },
                    ),
                );
                list.text(
                    Rect::new(rect.left + 9.0, rect.top, rect.right - 8.0, rect.bottom),
                    text::ellipsize(
                        &format!("↗ {}", format_base_reference(url)),
                        TextStyle::Table,
                        rect.width() - 17.0,
                    ),
                    TextStyle::Table,
                    p.accent_text(),
                );
                if s.editing {
                    list.text(
                        Rect::new(content.right - 26.0, top, content.right, top + 30.0),
                        "×",
                        TextStyle::Caption,
                        p.muted,
                    );
                }
            }
            let count = values.map_or(0, Vec::len);
            if s.editing {
                let top = y + 22.0 + count as f32 * row_height;
                list.text(
                    Rect::new(
                        content.left + 8.0,
                        top,
                        content.right,
                        top + row_height - 4.0,
                    ),
                    mochi_i18n::text("ui.base_view.detail.add_reference"),
                    TextStyle::Table,
                    p.accent_text(),
                );
            } else if count == 0 {
                list.text(
                    Rect::new(content.left + 9.0, y + 22.0, content.right, y + 52.0),
                    mochi_i18n::text("ui.base_view.detail.unlinked"),
                    TextStyle::Caption,
                    p.muted,
                );
            }
        } else {
            let rect = Rect::new(content.left, y + 22.0, content.right, y + height - 12.0);
            list.rounded_rect(rect, 6.0, p.surface_muted);
            if s.selected == Some((record_index, field_index)) {
                list.rounded_border(rect, 6.0, p.focus_ring());
            }
            let resolved = mochi_core::base::resolved_cell_value(s.table(), record, field);
            cell(list, rect, field, &resolved, p);
        }
        y += height;
    }
    if l.detail_split_y.is_none() {
        let is_folder_item = mochi_core::folder_base::is_folder_base(&s.document);
        let section_label = if is_folder_item {
            record
                .extra
                .get(mochi_core::folder_base::SOURCE_FILE_KEY)
                .and_then(Value::as_str)
                .filter(|src| !src.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| mochi_i18n::text("ui.base_view.detail.subdoc_label").into())
        } else {
            mochi_i18n::text("ui.base_view.detail.subdoc_label").into()
        };
        let open_label = if is_folder_item {
            mochi_i18n::text("ui.base_view.detail.open_full_note")
        } else {
            mochi_i18n::text("ui.base_view.detail.open_subdoc")
        };
        list.hline(content.left, content.right, y + 6.0, p.border);
        list.text(
            Rect::new(content.left, y + 14.0, content.right, y + 34.0),
            &section_label,
            TextStyle::Tiny,
            p.muted,
        );
        let btn = Rect::new(content.left, y + 38.0, content.right, y + 72.0);
        list.rounded_rect(
            btn,
            6.0,
            if s.hover == Some(Hit::RecordSubDoc(record_index)) {
                p.accent_subtle()
            } else {
                p.surface_muted
            },
        );
        list.rounded_border(btn, 6.0, p.border);
        list.text(
            Rect::new(btn.left + 12.0, btn.top, btn.right - 12.0, btn.bottom),
            open_label,
            TextStyle::Caption,
            p.accent_text(),
        );
        if !s.detail_sub_doc_preview.is_empty() {
            list.text(
                Rect::new(content.left, y + 80.0, content.right, y + 120.0),
                text::ellipsize(
                    &s.detail_sub_doc_preview,
                    TextStyle::Caption,
                    content.width(),
                ),
                TextStyle::Caption,
                p.muted,
            );
        }
    }
    list.pop_clip();
    if let Some(sy) = l.detail_split_y {
        list.hline(panel.left + 16.0, panel.right - 16.0, sy, p.border);
        let src_file = record
            .extra
            .get(mochi_core::folder_base::SOURCE_FILE_KEY)
            .and_then(Value::as_str)
            .unwrap_or("");
        let label_text = mochi_i18n::message(
            "ui.base_view.detail.folder_body_label",
            &[("file", src_file.to_owned())],
        );
        let open_btn = Rect::new(
            (panel.right - 154.0).max(panel.left + 16.0),
            sy + 6.0,
            panel.right - 16.0,
            sy + 34.0,
        );
        list.text(
            Rect::new(panel.left + 16.0, sy + 8.0, open_btn.left - 8.0, sy + 32.0),
            text::ellipsize(
                &label_text,
                TextStyle::Tiny,
                (open_btn.left - panel.left - 28.0).max(40.0),
            ),
            TextStyle::Tiny,
            p.muted,
        );
        list.rounded_rect(
            open_btn,
            6.0,
            if s.hover == Some(Hit::RecordSubDoc(record_index)) {
                p.accent_subtle()
            } else {
                p.surface_muted
            },
        );
        list.rounded_border(open_btn, 6.0, p.border);
        list.text_aligned(
            open_btn,
            mochi_i18n::text("ui.base_view.detail.open_full_note"),
            TextStyle::Caption,
            p.accent_text(),
            crate::ui::draw::Align::Center,
        );
        if let Some(body_rect) = l.detail_body_input {
            if let Some(mut editor) = s.detail_body_editor.clone() {
                editor.input.paint_multiline_with_look(
                    list,
                    body_rect,
                    s.detail_body_focused,
                    p,
                    crate::ui::widgets::FieldLook::dialog(p),
                );
            } else {
                list.rounded_rect(body_rect, 6.0, p.background);
                list.rounded_border(body_rect, 6.0, p.border);
            }
        }
    }
    if l.detail_max > 0.0 {
        let track = Rect::new(
            panel.right - 9.0,
            content.top,
            panel.right - 5.0,
            content.bottom,
        );
        let height =
            (track.height() * content.height() / (content.height() + l.detail_max)).max(26.0);
        let top = track.top
            + (track.height() - height)
                * ScrollState::from_max(l.detail_max).clamp(s.detail_scroll)
                / l.detail_max;
        list.rounded_rect(
            Rect::new(track.left, top, track.right, top + height),
            2.0,
            theme::mix(p.muted, p.background, 0.4),
        );
    }
}

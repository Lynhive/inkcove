use super::*;

pub fn paint(list: &mut DrawList, s: &mut State, body: Rect, p: &Palette) {
    use crate::ui::{text, theme};
    let r = canvas(s, body);
    let i = inspector(s, body);
    let zone = canvas_zone(s, body);
    let background = s
        .selected_card_ref()
        .and_then(|c| c.appearance.background_color)
        .unwrap_or(p.surface);
    let foreground = s
        .selected_card_ref()
        .and_then(|c| c.appearance.font_color)
        .unwrap_or_else(|| {
            if ((background >> 16) & 255) * 299
                + ((background >> 8) & 255) * 587
                + (background & 255) * 114
                < 145000
            {
                0xf0f2f4
            } else {
                0x252b32
            }
        });
    if show_canvas(s, body) {
        let component_label_width = (zone.width()
            - if selected(s).is_some_and(|node| node.kind == Kind::Data) {
                CONTROL_SIZE + 8.0
            } else {
                0.0
            })
        .max(0.0);
        list.text(
            Rect::from_size(
                body.left,
                body.top + component_heading_top(body),
                component_label_width,
                22.0,
            ),
            mochi_i18n::text("ui.desktop_cards.studio.components"),
            TextStyle::Caption,
            p.muted,
        );
        list.rounded_rect(
            Rect::new(
                body.left - 4.0,
                r.top - 4.0,
                zone.right + 4.0,
                (r.bottom + 4.0).min(body.bottom),
            ),
            10.0,
            p.surface_muted,
        );
        list.rounded_rect(r, 8.0, background);
        list.rounded_border(r, 8.0, p.border);
        list.push_clip(r);
        if let Some(page) = s.selected_page_ref() {
            if page.studio.snap > 0 {
                for x in (500..10000).step_by(500) {
                    for y in (500..10000).step_by(500) {
                        list.rounded_rect(
                            Rect::from_size(
                                r.left + r.width() * x as f32 / 10000.0,
                                r.top + r.height() * y as f32 / 10000.0,
                                1.3,
                                1.3,
                            ),
                            0.65,
                            theme::mix(foreground, background, 0.12),
                        );
                    }
                }
            }
            for (index, n) in page.studio.nodes.iter().enumerate() {
                let nr = crate::desktop_window::widgets::node_rect(n, r);
                let mut preview = n.clone();
                preview.font_size = (n.font_size as f32 * r.width() / design_size(s).0)
                    .round()
                    .max(1.0) as u16;
                if n.kind == Kind::Data {
                    crate::desktop_window::data_widget::paint_preview(
                        list, &preview, nr, foreground, p,
                    );
                    if s.studio_editor.selected == Some(index) {
                        list.rounded_border(nr, 4.0, p.muted);
                        let handle = Rect::from_size(nr.right - 4.0, nr.bottom - 4.0, 8.0, 8.0);
                        list.rounded_rect(handle, 2.0, p.surface);
                        list.rounded_border(handle, 2.0, p.foreground);
                    }
                    continue;
                }
                crate::desktop_window::widgets::paint_node(
                    list,
                    &preview,
                    nr,
                    foreground,
                    p.border,
                    &crate::desktop_window::widgets::Live {
                        now: chrono::Local::now().timestamp(),
                        timer: "25:00".into(),
                        ..Default::default()
                    },
                    &s.icon_workspace,
                    false,
                );
                if s.studio_editor.selected == Some(index) {
                    list.rounded_border(nr, 4.0, p.muted);
                    let handle = Rect::from_size(nr.right - 4.0, nr.bottom - 4.0, 8.0, 8.0);
                    list.rounded_rect(handle, 2.0, p.surface);
                    list.rounded_border(handle, 2.0, p.foreground);
                }
            }
            if page.studio.nodes.is_empty() {
                list.text_aligned(
                    r,
                    mochi_i18n::text("ui.desktop_cards.studio.select_component"),
                    TextStyle::Label,
                    p.muted,
                    Align::Center,
                );
            }
        }
        list.pop_clip();
    }
    if show_inspector(s, body) {
        list.rounded_rect(i, 10.0, theme::mix(p.surface_muted, p.surface, 0.35));
        list.rounded_border(i, 10.0, p.border);
        list.push_clip(i);
        list.text(
            Rect::from_size(i.left + 12.0, i.top + 8.0, i.width() - 24.0, 22.0),
            selected(s)
                .map(|n| n.kind.label())
                .unwrap_or(mochi_i18n::text(
                    "ui.desktop_cards.studio.component_properties",
                )),
            TextStyle::Title,
            p.foreground,
        );
        if selected(s).is_none() {
            list.text_aligned(
                Rect::new(i.left + 20.0, i.top + 64.0, i.right - 20.0, i.top + 160.0),
                mochi_i18n::text("ui.desktop_cards.studio.select_canvas_component"),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        }
        list.push_clip(Rect::new(
            i.left,
            (i.top + 32.0).min(i.bottom),
            i.right,
            i.bottom,
        ));
        if let Some(rows) = data_rows(s, body) {
            for (row, key) in rows.iter().zip(DATA_ROW_LABELS) {
                list.text(
                    Rect::from_size(row.left, row.top - 17.0, row.width(), 17.0),
                    mochi_i18n::text(key),
                    TextStyle::Caption,
                    p.muted,
                );
            }
        }
        for (field, prop, title) in fields(s, body) {
            list.text(
                Rect::from_size(field.left, field.top - 17.0, field.width(), 17.0),
                title,
                TextStyle::Caption,
                p.muted,
            );
            if matches!(prop, Property::Foreground | Property::Background) {
                list.rounded_rect(field, 6.0, p.surface);
                list.rounded_border(field, 6.0, p.border);
                let color = selected(s).and_then(|n| {
                    if prop == Property::Background {
                        n.background
                    } else {
                        n.foreground
                    }
                });
                let swatch = Rect::from_size(
                    field.left + 7.0,
                    field.top + (field.height() - 16.0).max(0.0) / 2.0,
                    16.0,
                    16.0,
                );
                list.rounded_rect(
                    swatch,
                    4.0,
                    color.unwrap_or(if prop == Property::Background {
                        background
                    } else {
                        foreground
                    }),
                );
                list.rounded_border(swatch, 4.0, p.border);
                list.text(
                    Rect::new(
                        field.left + 32.0,
                        field.top,
                        field.right - CONTROL_SIZE - 2.0,
                        field.bottom,
                    ),
                    color.map(|c| format!("#{c:06X}")).unwrap_or_else(|| {
                        mochi_i18n::text("ui.desktop_cards.studio.follow_card").into()
                    }),
                    TextStyle::Caption,
                    p.foreground,
                );
                list.icon_centered(
                    Rect::from_size(
                        field.right - CONTROL_SIZE,
                        field.top,
                        CONTROL_SIZE,
                        field.height(),
                    ),
                    Icon::ROTATE_CCW,
                    12.0,
                    p.muted,
                );
            } else if s.focus_field == Some(Field::Studio(prop)) {
                s.preference_text
                    .paint(list, field, true, p, FieldLook::dialog(p));
            } else {
                list.rounded_rect(field, 6.0, p.surface);
                list.rounded_border(field, 6.0, p.border);
                let has_target_picker = prop == Property::EventTarget && !targets(s).is_empty();
                let text_right = if has_target_picker {
                    field.right - CONTROL_SIZE - 4.0
                } else {
                    field.right
                };
                let text_rect = Rect::new(field.left + 8.0, field.top, text_right, field.bottom);
                list.text(
                    text_rect,
                    text::ellipsize(&value(s, prop), TextStyle::Caption, text_rect.width() - 8.0),
                    TextStyle::Caption,
                    p.foreground,
                );
            }
        }
        list.pop_clip();
        list.pop_clip();
    }
    if s.studio_editor.picker.is_none() {
        for group in 0..4 {
            list.rounded_rect(
                Rect::from_size(
                    body.left + group as f32 * 76.0,
                    body.top + STUDIO_TOOLBAR_TOP - 2.0,
                    72.0,
                    36.0,
                ),
                8.0,
                p.surface_muted,
            );
        }
    }
    // 选择器覆盖其上时，常规控件仍照常绘制。
    let picker = s.studio_editor.picker.take();
    let base = controls(s, body);
    s.studio_editor.picker = picker;
    for (r, h) in base {
        let Hit::Studio(c) = h else { continue };
        if matches!(
            c,
            Command::Select(_) | Command::Resize(_) | Command::Color(_) | Command::ResetColor(_)
        ) {
            continue;
        }
        let inside = r.left >= i.left && r.top >= i.top;
        if inside {
            list.push_clip(Rect::new(
                i.left,
                (i.top + 32.0).min(i.bottom),
                i.right,
                i.bottom,
            ));
        }
        let active = command_active(s, c);
        list.rounded_rect(
            r,
            6.0,
            if s.hover == Some(h) || active {
                p.surface_muted
            } else {
                p.surface
            },
        );
        list.rounded_border(r, 6.0, if active { p.foreground } else { p.border });
        let is_picker_label = matches!(
            c,
            Command::Trigger
                | Command::Action
                | Command::EventNext
                | Command::DataModule
                | Command::Objects
        );
        if is_icon_button(c) {
            if let Some(icon) = command_icon(c) {
                list.icon_centered(r, icon, 16.0, p.foreground);
            }
            if active {
                list.icon_centered(
                    Rect::from_size(r.right - 11.0, r.bottom - 11.0, 10.0, 10.0),
                    Icon::CHECK,
                    8.0,
                    p.foreground,
                );
            }
        } else {
            let text_label = label(s, c);
            if !is_picker_label && r.width() >= 56.0 {
                if let Some(icon) = command_icon(c) {
                    list.icon_centered(
                        Rect::from_size(r.left + 6.0, r.top, 16.0, r.height()),
                        icon,
                        13.0,
                        p.foreground,
                    );
                    let tr = Rect::new(r.left + 24.0, r.top, r.right - 6.0, r.bottom);
                    list.text_aligned(
                        tr,
                        text::ellipsize(&text_label, TextStyle::Caption, tr.width().max(1.0)),
                        TextStyle::Caption,
                        p.foreground,
                        Align::Leading,
                    );
                } else {
                    list.text_aligned(
                        r,
                        text::ellipsize(
                            &text_label,
                            TextStyle::Caption,
                            (r.width() - 4.0).max(1.0),
                        ),
                        TextStyle::Caption,
                        p.foreground,
                        Align::Center,
                    );
                }
            } else {
                let tr = if is_picker_label {
                    Rect::new(r.left + 8.0, r.top, r.right - 22.0, r.bottom)
                } else {
                    r
                };
                list.text_aligned(
                    tr,
                    text::ellipsize(&text_label, TextStyle::Caption, (tr.width() - 4.0).max(1.0)),
                    TextStyle::Caption,
                    p.foreground,
                    if is_picker_label {
                        Align::Leading
                    } else {
                        Align::Center
                    },
                );
            }
            if is_picker_label {
                list.icon_centered(
                    Rect::from_size(r.right - 21.0, r.top, 18.0, r.height()),
                    Icon::CHEVRON_DOWN,
                    12.0,
                    p.muted,
                );
            }
        }
        if inside {
            list.pop_clip();
        }
    }
    if s.studio_editor.picker.is_some() {
        let r = popup(s, body);
        list.rounded_rect_alpha(
            Rect::new(r.left - 3.0, r.top + 3.0, r.right + 3.0, r.bottom + 6.0),
            10.0,
            0,
            0.12,
        );
        list.rounded_rect(r, 10.0, p.surface);
        list.rounded_border(r, 10.0, p.border);
        list.text(
            Rect::from_size(r.left + 12.0, r.top + 6.0, r.width() - 24.0, 24.0),
            mochi_i18n::text("ui.desktop_cards.studio.select_option"),
            TextStyle::Title,
            p.foreground,
        );
        list.push_clip(r);
        for (index, (label, c)) in choices(s)
            .into_iter()
            .skip(s.studio_editor.picker_scroll)
            .enumerate()
        {
            let rr = Rect::from_size(
                r.left + 8.0,
                r.top + 36.0 + index as f32 * 32.0,
                r.width() - 16.0,
                CONTROL_SIZE,
            );
            if s.hover == Some(Hit::Studio(c)) || s.focused == Some(Hit::Studio(c)) {
                list.hover_fill(rr, 6.0, p);
            }
            if chosen(s, c) {
                list.icon_centered(
                    Rect::from_size(rr.right - 24.0, rr.top, 22.0, rr.height()),
                    Icon::CHECK,
                    13.0,
                    p.foreground,
                );
            }
            list.text(
                Rect::new(rr.left + 8.0, rr.top, rr.right - 26.0, rr.bottom),
                text::ellipsize(&label, TextStyle::Caption, rr.width() - 34.0),
                TextStyle::Caption,
                p.foreground,
            );
        }
        list.pop_clip();
    }
}

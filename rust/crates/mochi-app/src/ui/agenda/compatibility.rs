//! 日程兼容模式的常驻只读提示条与未支持字段详情视图。

use super::*;

fn clipped_button(
    list: &mut DrawList,
    lay: &mut Layout,
    rect: Rect,
    clip: Rect,
    label: &str,
    hit: Hit,
    p: &Palette,
) {
    if rect.intersect(&clip).is_empty() {
        return;
    }
    let label = text::ellipsize(label, TextStyle::Small, (rect.width() - 20.0).max(0.0));
    button(list, lay, rect, &label, None, Btn::Ghost, hit.clone(), p);
    lay.entries.pop();
    lay.push_clipped(rect, clip, hit);
}

/// The banner stays outside the main viewport, so scrolling cannot hide read-only protection.
pub(super) fn paint_banner(
    list: &mut DrawList,
    lay: &mut Layout,
    area: Rect,
    st: &State,
    p: &Palette,
) -> Rect {
    if !st.is_read_only() || area.is_empty() {
        return area;
    }
    let margin = 12.0_f32.min(area.width() / 8.0);
    let left = area.left + margin;
    let right = area.right - margin;
    let padding = 12.0_f32.min((right - left) / 8.0);
    let label = tr("ui.agenda.compatibility.banner");
    let action = tr("ui.agenda.compatibility.details");
    let action_width = button_width(action, None).min((right - left - padding * 2.0).max(0.0));
    let stacked = right - left < 480.0;
    let icon_width = if right - left >= 120.0 { 26.0 } else { 0.0 };
    let text_left = left + padding + icon_width;
    let text_right = if stacked {
        right - padding
    } else {
        right - padding - action_width - 16.0
    };
    let lines = wrap_plain(label, TextStyle::Small, (text_right - text_left).max(1.0));
    let line_height = TextStyle::Small.line_height();
    let copy_height = lines.len() as f32 * line_height;
    let height = padding * 2.0
        + if stacked {
            copy_height + 8.0 + 32.0
        } else {
            copy_height.max(32.0)
        };
    let top = (area.top + 8.0).min(area.bottom);
    let banner = Rect::new(left, top, right, (top + height).min(area.bottom));
    list.push_clip(area);
    list.rounded_rect(banner, 8.0, theme::mix(p.warning, p.surface, 0.08));
    list.rounded_border(banner, 8.0, theme::mix(p.warning, p.border, 0.35));
    lay.push_clipped(banner, area, Hit::CompatibilityDetails);
    if icon_width > 0.0 {
        list.icon_centered(
            Rect::new(
                left + padding,
                top + padding,
                text_left - 6.0,
                top + padding + line_height,
            ),
            Icon::INFO,
            15.0,
            p.foreground,
        );
    }
    for (index, line) in lines.iter().enumerate() {
        let y = top + padding + index as f32 * line_height;
        list.text(
            Rect::new(text_left, y, text_right, y + line_height),
            line,
            TextStyle::Small,
            p.foreground,
        );
    }
    let button_top = if stacked {
        top + padding + copy_height + 8.0
    } else {
        top + (height - 32.0) / 2.0
    };
    let action_rect = Rect::new(
        right - padding - action_width,
        button_top,
        right - padding,
        button_top + 32.0,
    );
    clipped_button(
        list,
        lay,
        action_rect,
        banner,
        action,
        Hit::CompatibilityDetails,
        p,
    );
    list.pop_clip();
    Rect::new(
        area.left,
        (banner.bottom + 8.0).min(area.bottom),
        area.right,
        area.bottom,
    )
}

struct Content<'a> {
    list: &'a mut DrawList,
    viewport: Rect,
    left: f32,
    right: f32,
    y: f32,
}

impl Content<'_> {
    fn paragraph(&mut self, value: &str, style: TextStyle, color: u32) {
        let height = style.line_height();
        for line in wrap_plain(value, style, (self.right - self.left).max(1.0)) {
            let rect = Rect::new(self.left, self.y, self.right, self.y + height);
            if !rect.intersect(&self.viewport).is_empty() {
                self.list.text(rect, line, style, color);
            }
            self.y += height;
        }
    }

    fn gap(&mut self, amount: f32) {
        self.y += amount;
    }

    fn raw(&mut self, raw: &serde_json::Value, p: &Palette) {
        self.paragraph(
            tr("ui.agenda.compatibility.raw"),
            TextStyle::Caption,
            p.muted,
        );
        self.gap(4.0);
        // The original values are printed directly. In particular, unknown status strings are
        // never deserialized into a supported enum or replaced by a default lifecycle label.
        self.paragraph(
            &serde_json::to_string_pretty(raw).unwrap_or_else(|_| raw.to_string()),
            TextStyle::Mono,
            p.foreground,
        );
    }

    fn separator(&mut self, p: &Palette) {
        self.gap(16.0);
        let rect = Rect::new(self.left, self.y, self.right, self.y + 1.0);
        if !rect.intersect(&self.viewport).is_empty() {
            self.list.rect(rect, p.border);
        }
        self.gap(17.0);
    }
}

pub(super) fn paint_details(
    list: &mut DrawList,
    lay: &mut Layout,
    area: Rect,
    st: &State,
    p: &Palette,
) {
    lay.viewport = area;
    lay.content_height = 0.0;
    if area.is_empty() {
        return;
    }
    let padding = 24.0_f32.min(area.width() / 8.0);
    let left = area.left + padding;
    let right = area.right - padding;
    let close = tr("ui.agenda.compatibility.close");
    let close_width = button_width(close, None).min((right - left).max(0.0));
    let stacked = right - left < 280.0;
    let title_right = if stacked {
        right
    } else {
        right - close_width - 16.0
    };
    let title = tr("ui.agenda.compatibility.title");
    let title_lines = wrap_plain(title, TextStyle::Body16, (title_right - left).max(1.0));
    let title_height = title_lines.len() as f32 * TextStyle::Body16.line_height();
    let top = area.top + 12.0;
    let header_height = if stacked {
        title_height + 8.0 + 32.0
    } else {
        title_height.max(32.0)
    };
    let header_bottom = (top + header_height + 12.0).min(area.bottom);
    list.push_clip(area);
    for (index, line) in title_lines.iter().enumerate() {
        let y = top + index as f32 * TextStyle::Body16.line_height();
        list.text(
            Rect::new(left, y, title_right, y + TextStyle::Body16.line_height()),
            line,
            TextStyle::Body16,
            p.foreground,
        );
    }
    let close_top = if stacked {
        top + title_height + 8.0
    } else {
        top
    };
    clipped_button(
        list,
        lay,
        Rect::new(right - close_width, close_top, right, close_top + 32.0),
        area,
        close,
        Hit::CompatibilityClose,
        p,
    );
    let viewport = Rect::new(area.left, header_bottom, area.right, area.bottom);
    list.push_clip(viewport);
    let scroll = if st.scroll.is_finite() {
        st.scroll.max(0.0)
    } else {
        0.0
    };
    let mut content = Content {
        list,
        viewport,
        left,
        right: right.min(left + 960.0),
        y: viewport.top + 12.0 - scroll,
    };
    if let Some((title, raw)) = &st.compatibility_record {
        content.paragraph(
            tr("ui.agenda.compatibility.known_record"),
            TextStyle::Caption,
            p.muted,
        );
        content.gap(6.0);
        content.paragraph(title, TextStyle::Label, p.foreground);
        content.gap(12.0);
        content.raw(raw, p);
    } else {
        content.paragraph(
            tr("ui.agenda.compatibility.reason"),
            TextStyle::Caption,
            p.muted,
        );
        content.gap(6.0);
        for reason in &st.compatibility.reasons {
            content.paragraph(&format!("• {reason}"), TextStyle::Small, p.foreground);
            content.gap(6.0);
        }
        content.separator(p);
        content.paragraph(
            &msg(
                "ui.agenda.compatibility.unsupported",
                &[("count", st.unsupported_records.len().to_string())],
            ),
            TextStyle::Label,
            p.foreground,
        );
        content.gap(12.0);
        if st.unsupported_records.is_empty() {
            content.paragraph(
                tr("ui.agenda.compatibility.empty"),
                TextStyle::Small,
                p.muted,
            );
        }
        for (index, record) in st.unsupported_records.iter().enumerate() {
            if index > 0 {
                content.separator(p);
            }
            content.paragraph(
                &format!("{} · {}", record.kind.label(), record.title),
                TextStyle::Label,
                p.foreground,
            );
            content.paragraph(&record.id, TextStyle::Small, p.muted);
            content.gap(6.0);
            let state = ["status", "priority", "schedule_type"]
                .into_iter()
                .filter_map(|key| record.raw.get(key).map(|value| format!("{key}: {value}")))
                .collect::<Vec<_>>()
                .join(" · ");
            if !state.is_empty() {
                content.paragraph(&state, TextStyle::Small, p.foreground);
                content.gap(6.0);
            }
            content.paragraph(&record.reason, TextStyle::Small, p.muted);
            content.gap(12.0);
            content.raw(&record.raw, p);
        }
        if let Some(raw) = &st.compatibility_raw_document {
            content.separator(p);
            content.paragraph(
                tr("ui.agenda.compatibility.raw_document"),
                TextStyle::Label,
                p.foreground,
            );
            content.gap(8.0);
            content.paragraph(
                &serde_json::to_string_pretty(raw).unwrap_or_else(|_| raw.to_string()),
                TextStyle::Mono,
                p.foreground,
            );
        }
    }
    let content_height = content.y + scroll - viewport.top + 24.0;
    content.list.pop_clip();
    content.list.pop_clip();
    lay.viewport = viewport;
    lay.content_height = content_height;
}

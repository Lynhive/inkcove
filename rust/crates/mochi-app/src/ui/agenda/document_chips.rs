//! 日程关联文档与文档反向引用共用的自适应流式胶囊组件。
use crate::ui::{
    draw::{DrawList, TextStyle},
    layout::Rect,
    text,
    theme::Palette,
};
use mochi_core::agenda::Kind;

#[derive(Debug, Clone, PartialEq)]
pub struct Chip {
    /// Document relative path in attachment panels, item ID in backlink panels.
    pub key: String,
    pub title: String,
    pub kind: Kind,
    pub missing: bool,
    pub automatic: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Open(String),
    Detach(String),
}

/// Returned height includes wrapping, so all selected attachments remain reachable.
pub fn paint(
    list: &mut DrawList,
    area: Rect,
    chips: &[Chip],
    p: &Palette,
    hover: Option<&Hit>,
) -> (f32, Vec<(Rect, Hit)>) {
    let mut x = area.left;
    let mut y = area.top;
    let mut hits = vec![];
    for chip in chips {
        let label = format!(
            "{}{}{}",
            if chip.missing { "! " } else { "" },
            chip.title,
            if chip.automatic { " ↳" } else { "" }
        );
        let width =
            (text::measure(&label, TextStyle::Tiny) + 34.0).clamp(60.0, area.width().max(60.0));
        if x > area.left && x + width > area.right {
            x = area.left;
            y += 31.0;
        }
        let rect = Rect::new(x, y, (x + width).min(area.right), y + 25.0);
        let remove = Rect::new(
            (rect.right - 24.0).max(rect.left),
            rect.top,
            rect.right,
            rect.bottom,
        );
        let open = Hit::Open(chip.key.clone());
        let detach = Hit::Detach(chip.key.clone());
        let color = if chip.missing {
            p.muted
        } else if chip.kind == Kind::Project {
            p.accent
        } else {
            super::visual::kind_color(&super::visual::colors(p), chip.kind)
        };
        list.rounded_rect_alpha(
            rect,
            6.0,
            color,
            if hover == Some(&open) { 0.23 } else { 0.13 },
        );
        list.rounded_border(rect, 6.0, color);
        list.text(
            Rect::new(rect.left + 8.0, rect.top, remove.left, rect.bottom),
            text::ellipsize(&label, TextStyle::Tiny, (rect.width() - 34.0).max(0.0)),
            TextStyle::Tiny,
            if chip.missing { p.muted } else { p.foreground },
        );
        if hover == Some(&detach) {
            list.hover_fill(remove, 5.0, p);
        }
        list.text(remove, "×", TextStyle::Tiny, p.muted);
        hits.push((rect, open));
        hits.push((remove, detach));
        x = rect.right + 6.0;
    }
    (
        if chips.is_empty() {
            0.0
        } else {
            y - area.top + 31.0
        },
        hits,
    )
}

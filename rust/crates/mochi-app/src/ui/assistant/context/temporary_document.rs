//! 临时文档卡片布局与绘制。正式文件操作仍通过相邻的审批卡完成。

use super::super::models::{Hit, TemporaryDocumentCard};
use super::super::{theme, tr, Palette, Rect};
use super::super::{Align, TextStyle};
use super::super::{DrawList, Icon};

pub fn temporary_document_height(card: &TemporaryDocumentCard, _width: f32) -> f32 {
    if card.status == "draft" {
        144.0
    } else {
        112.0
    }
}

pub fn temporary_document_action_rects(
    card: &TemporaryDocumentCard,
    index: usize,
    rect: Rect,
) -> Vec<(Rect, Hit)> {
    let inner_left = rect.left + 10.0;
    let inner_right = rect.right - 10.0;
    let open = Rect::new(inner_left, rect.top + 76.0, inner_right, rect.top + 104.0);
    let mut actions = Vec::new();
    if card.status != "discarded" {
        actions.push((open, Hit::TemporaryDocumentOpen(index)));
    }
    if card.status == "draft" {
        let gap = 8.0;
        let half = ((inner_right - inner_left - gap) / 2.0).max(1.0);
        actions.push((
            Rect::new(
                inner_left,
                rect.top + 110.0,
                inner_left + half,
                rect.top + 138.0,
            ),
            Hit::TemporaryDocumentAdopt(index),
        ));
        actions.push((
            Rect::new(
                inner_left + half + gap,
                rect.top + 110.0,
                inner_right,
                rect.top + 138.0,
            ),
            Hit::TemporaryDocumentDiscard(index),
        ));
    }
    actions
}

pub fn paint_temporary_document(
    list: &mut DrawList,
    rect: Rect,
    card: &TemporaryDocumentCard,
    index: usize,
    hover: Option<Hit>,
    palette: &Palette,
) {
    let radius = 8.0;
    list.rounded_rect(
        rect,
        radius,
        theme::mix(palette.surface_muted, palette.surface, 0.52),
    );
    list.rounded_border(rect, radius, palette.border);
    list.icon_centered(
        Rect::new(
            rect.left + 10.0,
            rect.top + 9.0,
            rect.left + 27.0,
            rect.top + 26.0,
        ),
        Icon::FILE_TEXT,
        14.0,
        palette.accent,
    );
    list.text(
        Rect::new(
            rect.left + 32.0,
            rect.top + 7.0,
            rect.right - 12.0,
            rect.top + 27.0,
        ),
        &card.title,
        TextStyle::Label,
        palette.foreground,
    );
    let status = match card.status.as_str() {
        "pending" => tr("ui.assistant.temporary_document.status.pending"),
        "adopted" => tr("ui.assistant.temporary_document.status.adopted"),
        "discarded" => tr("ui.assistant.temporary_document.status.discarded"),
        "superseded" => tr("ui.assistant.temporary_document.status.superseded"),
        "conflict" => tr("ui.assistant.temporary_document.status.conflict"),
        "error" => tr("ui.assistant.temporary_document.status.error"),
        _ => tr("ui.assistant.temporary_document.status.draft"),
    };
    list.text(
        Rect::new(
            rect.left + 10.0,
            rect.top + 29.0,
            rect.right - 10.0,
            rect.top + 47.0,
        ),
        status,
        TextStyle::Tiny,
        palette.muted,
    );
    let preview = super::single_line_preview(&card.preview, TextStyle::Small, rect.width() - 24.0);
    list.text(
        Rect::new(
            rect.left + 12.0,
            rect.top + 50.0,
            rect.right - 12.0,
            rect.top + 72.0,
        ),
        if preview.is_empty() {
            tr("ui.assistant.temporary_document.preview_empty")
        } else {
            &preview
        },
        TextStyle::Small,
        palette.foreground,
    );

    for (button, hit) in temporary_document_action_rects(card, index, rect) {
        let is_open = hit == Hit::TemporaryDocumentOpen(index);
        let is_adopt = hit == Hit::TemporaryDocumentAdopt(index);
        if is_open || is_adopt {
            list.glass_button(button, 5.0, palette, hover == Some(hit));
        } else {
            list.rounded_rect(
                button,
                5.0,
                if hover == Some(hit) {
                    theme::mix(palette.surface_muted, palette.background, 0.7)
                } else {
                    palette.background
                },
            );
        }
        let label = if is_open {
            tr("ui.assistant.temporary_document.action.open")
        } else if is_adopt {
            tr("ui.assistant.temporary_document.action.adopt")
        } else {
            tr("ui.assistant.temporary_document.action.discard")
        };
        list.text_aligned(
            button,
            label,
            TextStyle::Small,
            if is_open || is_adopt {
                palette.button_foreground()
            } else {
                palette.foreground
            },
            Align::Center,
        );
    }
}

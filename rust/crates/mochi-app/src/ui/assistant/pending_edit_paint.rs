use super::*;

pub(super) fn paint_pending_edit_group(
    list: &mut DrawList,
    card: Rect,
    group: &context::PendingEditGroup,
    expanded: bool,
    buttons: &[(Rect, Hit)],
    hover_hit: Option<Hit>,
    p: &Palette,
) {
    let radius = super::card_radius();
    list.rounded_rect(card, radius, theme::mix(p.surface_muted, p.surface, 0.5));
    list.rounded_border(card, radius, p.border);
    list.icon_centered(
        Rect::new(
            card.left + 10.0,
            card.top + 9.0,
            card.left + 26.0,
            card.top + 25.0,
        ),
        Icon::PENCIL_LINE,
        13.0,
        p.muted,
    );

    let approve_rect = buttons
        .iter()
        .find(|(_, hit)| matches!(hit, Hit::PendingEditApproveGroup(_)))
        .map(|(rect, _)| *rect);
    let title_right = approve_rect.map_or(card.right - 12.0, |rect| rect.left - 8.0);
    let title_rect = Rect::new(
        card.left + 32.0,
        card.top + 6.0,
        title_right,
        card.top + 27.0,
    );
    let (title, compact_title) = if group.items.len() > 1 {
        (
            tr("ui.assistant.pending_edit.group.title_plural"),
            tr("ui.assistant.pending_edit.group.title_plural_short"),
        )
    } else {
        (
            tr("ui.assistant.pending_edit.group.title"),
            tr("ui.assistant.pending_edit.group.title_short"),
        )
    };
    list.text(
        title_rect,
        if text::measure(title, TextStyle::Label) <= title_rect.width() {
            title
        } else {
            compact_title
        },
        TextStyle::Label,
        p.foreground,
    );

    let items: &[context::PendingEditGroupItem] = &group.items;
    let paths = items
        .iter()
        .map(context::PendingEditGroupItem::path)
        .collect::<std::collections::HashSet<_>>();
    let mut status = Vec::new();
    if group.applied_count() > 0 {
        status.push((
            msg(
                "ui.assistant.pending_edit.group.applied_count",
                &[("count", group.applied_count().to_string())],
            ),
            msg(
                "ui.assistant.pending_edit.group.applied_count_short",
                &[("count", group.applied_count().to_string())],
            ),
        ));
    }
    if group.failed_count() > 0 {
        status.push((
            msg(
                "ui.assistant.pending_edit.group.failed_count",
                &[("count", group.failed_count().to_string())],
            ),
            msg(
                "ui.assistant.pending_edit.group.failed_count_short",
                &[("count", group.failed_count().to_string())],
            ),
        ));
    }
    if group.rejected_count() > 0 {
        status.push((
            msg(
                "ui.assistant.pending_edit.group.rejected_count",
                &[("count", group.rejected_count().to_string())],
            ),
            msg(
                "ui.assistant.pending_edit.group.rejected_count_short",
                &[("count", group.rejected_count().to_string())],
            ),
        ));
    }
    // The approve button already shows the exact pending count. Keep terminal
    // outcomes first so narrow cards never ellipsize away a failure or success.
    if status.is_empty() && group.pending_count() > 0 {
        status.push((
            msg(
                "ui.assistant.pending_edit.group.pending_count",
                &[("count", group.pending_count().to_string())],
            ),
            msg(
                "ui.assistant.pending_edit.group.pending_count_short",
                &[("count", group.pending_count().to_string())],
            ),
        ));
    }
    if status.is_empty() {
        status.push((
            msg(
                "ui.assistant.pending_edit.group.suggestion_count",
                &[("count", group.items.len().to_string())],
            ),
            msg(
                "ui.assistant.pending_edit.group.suggestion_count_short",
                &[("count", group.items.len().to_string())],
            ),
        ));
    }
    let compact_status = status.len() > 2;
    let status = status
        .into_iter()
        .map(|(full, short)| if compact_status { short } else { full })
        .collect::<Vec<_>>();

    let overview = msg(
        "ui.assistant.pending_edit.group.overview",
        &[
            ("changes", group.items.len().to_string()),
            ("documents", paths.len().to_string()),
        ],
    );
    list.text(
        Rect::new(
            card.left + 12.0,
            card.top + 29.0,
            card.right - 12.0,
            card.top + 47.0,
        ),
        context::single_line_preview(&overview, TextStyle::Small, card.width() - 24.0),
        TextStyle::Small,
        p.muted,
    );
    let status_left = card.left + 12.0;
    let status_width =
        (card.width() - 24.0 - (status.len().saturating_sub(1) as f32 * 8.0)) / status.len() as f32;
    for (index, label) in status.iter().enumerate() {
        let left = status_left + index as f32 * (status_width + 8.0);
        list.text(
            Rect::new(left, card.top + 47.0, left + status_width, card.top + 65.0),
            context::single_line_preview(label, TextStyle::Small, status_width),
            TextStyle::Small,
            p.muted,
        );
    }

    let preview_count = if expanded {
        items.len()
    } else {
        items.len().min(2)
    };
    for (index, item) in items.iter().take(preview_count).enumerate() {
        let range = match (item.start_line(), item.end_line()) {
            (Some(start), Some(end)) => format!("L{start}-{end}"),
            (Some(start), None) => format!("L{start}"),
            _ => String::new(),
        };
        let short_state = match item.status() {
            "pending" => tr("ui.assistant.pending_edit.status.pending_short"),
            "applied" => tr("ui.assistant.pending_edit.status.applied"),
            "rejected" => tr("ui.assistant.pending_edit.status.rejected_short"),
            "conflict" => tr("ui.assistant.pending_edit.status.conflict"),
            "error" => tr("ui.assistant.pending_edit.status.error"),
            other => other,
        };
        let path = item
            .path()
            .rsplit(['/', '\\'])
            .find(|name| !name.is_empty())
            .unwrap_or(item.path());
        let detail_width = (card.width() - 24.0).max(1.0);
        let short_path = context::single_line_preview(path, TextStyle::Small, detail_width * 0.38);
        let separator = " · ";
        let fixed_width = text::measure(&short_path, TextStyle::Small)
            + text::measure(&range, TextStyle::Small)
            + text::measure(short_state, TextStyle::Small)
            + text::measure(separator, TextStyle::Small) * 3.0;
        let short_summary = context::single_line_preview(
            item.summary(),
            TextStyle::Small,
            (detail_width - fixed_width).max(1.0),
        );
        let line = msg(
            "ui.assistant.pending_edit.group.item",
            &[
                ("path", short_path),
                ("range", range),
                ("status", short_state.to_owned()),
                ("summary", short_summary),
            ],
        );
        let row_top = card.top + 68.0 + index as f32 * 18.0;
        list.text(
            Rect::new(card.left + 12.0, row_top, card.right - 12.0, row_top + 17.0),
            context::single_line_preview(&line, TextStyle::Small, card.width() - 24.0),
            TextStyle::Small,
            if matches!(item.status(), "error" | "conflict") {
                p.accent_text()
            } else {
                p.foreground
            },
        );
    }
    if !expanded && items.len() > 2 {
        let count = items.len() - 2;
        list.text(
            Rect::new(
                card.left + 12.0,
                card.top + 104.0,
                card.right - 12.0,
                card.top + 122.0,
            ),
            msg(
                "ui.assistant.pending_edit.group.more",
                &[("count", count.to_string())],
            ),
            TextStyle::Small,
            p.accent_text(),
        );
    }

    if let Some(error) = group.first_error() {
        let error_top = if expanded {
            card.bottom - 51.0
        } else {
            card.top + 124.0
        };
        list.text(
            Rect::new(
                card.left + 12.0,
                error_top,
                card.right - 12.0,
                error_top + 18.0,
            ),
            context::single_line_preview(
                &msg(
                    "ui.assistant.pending_edit.group.error_reason",
                    &[("error", error.to_owned())],
                ),
                TextStyle::Small,
                card.width() - 24.0,
            ),
            TextStyle::Small,
            p.accent_text(),
        );
    }

    for (button, hit) in buttons {
        match hit {
            Hit::PendingEditApproveGroup(_) => {
                list.glass_button(*button, 5.0, p, hover_hit == Some(*hit));
                let label = if group.items.len() > 1 {
                    msg(
                        "ui.assistant.pending_edit.group.approve_remaining",
                        &[("count", group.pending_count().to_string())],
                    )
                } else {
                    tr("ui.assistant.pending_edit.approve").into()
                };
                list.text_aligned(
                    *button,
                    label,
                    TextStyle::Small,
                    p.button_foreground(),
                    Align::Center,
                );
            }
            Hit::PendingEditRejectGroup(_) => {
                list.rounded_rect(*button, 5.0, p.background);
                list.text_aligned(
                    *button,
                    if group.items.len() > 1 {
                        msg(
                            "ui.assistant.pending_edit.group.reject_remaining",
                            &[("count", group.pending_count().to_string())],
                        )
                    } else {
                        tr("ui.common.reject").to_owned()
                    },
                    TextStyle::Small,
                    p.foreground,
                    Align::Center,
                );
            }
            Hit::PendingEditGroupToggle(_) if expanded => {
                list.text_aligned(
                    *button,
                    tr("ui.assistant.pending_edit.group.collapse"),
                    TextStyle::Small,
                    p.accent_text(),
                    Align::Center,
                );
            }
            _ => {}
        }
    }
}

//! 只读的统一差异视图；所有操作都基于评审时的磁盘快照。
use super::*;
use crate::ui::interaction::ScrollState;
use mochi_core::ai::agent_config::updates::AgentUpdate;

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    update: &AgentUpdate,
    diff: &str,
    upstream: bool,
    error: Option<&str>,
    scroll: &mut f32,
    p: &Palette,
) -> Layout {
    let mut layout = Layout::default();
    let left = area.left + 16.0;
    let right = area.right - 16.0;
    list.rect(area, p.surface);
    list.text(
        Rect::new(left, area.top + 8.0, right, area.top + 40.0),
        mochi_i18n::message(
            "ui.agent_update.title",
            &[(
                "path",
                update
                    .relative_path
                    .trim_start_matches("Agents/")
                    .to_owned(),
            )],
        ),
        TextStyle::Label,
        p.foreground,
    );
    let mut buttons = vec![
        (mochi_i18n::text("ui.agent_update.back"), Hit::UpdateBack),
        (
            mochi_i18n::text("ui.agent_update.previous"),
            Hit::UpdatePrevious,
        ),
        (mochi_i18n::text("ui.agent_update.next"), Hit::UpdateNext),
    ];
    if update.baseline.is_some() {
        buttons.push((
            if upstream {
                mochi_i18n::text("ui.agent_update.view_app_diff")
            } else {
                mochi_i18n::text("ui.agent_update.view_upstream_changes")
            },
            Hit::UpdateDiffMode,
        ));
    }
    buttons.push((mochi_i18n::text("ui.agent_update.skip"), Hit::UpdateSkip));
    buttons.push((
        if upstream {
            mochi_i18n::text("ui.agent_update.update_from_app_diff")
        } else {
            mochi_i18n::text("ui.agent_update.backup_and_update")
        },
        Hit::UpdateApply,
    ));
    let (mut x, mut y) = (left, area.top + 46.0);
    for (label, hit) in buttons {
        let width = (text::measure(label, TextStyle::Caption) + 24.0).min((right - left).max(1.0));
        if x > left && x + width > right {
            x = left;
            y += 40.0;
        }
        let rect = Rect::new(x, y, x + width, y + 32.0);
        list.rounded_rect(
            rect,
            5.0,
            if hit == Hit::UpdateApply {
                p.button_background(false)
            } else {
                p.surface_muted
            },
        );
        list.text_aligned(
            rect,
            label,
            TextStyle::Caption,
            if hit == Hit::UpdateApply {
                p.button_foreground()
            } else {
                p.foreground
            },
            Align::Center,
        );
        layout.entries.push((rect, hit));
        x += width + 8.0;
    }
    layout.body = Rect::new(area.left, y + 42.0, area.right, area.bottom);
    let old = update
        .previous_revision()
        .map(|s| s[..12].to_owned())
        .unwrap_or_else(|| mochi_i18n::text("ui.agent_update.unknown_old_workspace").into());
    let mut lines = vec![(
        mochi_i18n::message(
            "ui.agent_update.revision",
            &[
                ("old", old),
                ("new", update.revision[..12].to_owned()),
                (
                    "skipped",
                    if update.skipped {
                        mochi_i18n::text("ui.agent_update.skipped_suffix")
                    } else {
                        ""
                    }
                    .to_owned(),
                ),
            ],
        ),
        p.muted,
    )];
    lines.push((
        if upstream {
            mochi_i18n::text("ui.agent_update.upstream_description").into()
        } else {
            mochi_i18n::text("ui.agent_update.app_diff_description").into()
        },
        p.foreground,
    ));
    if update.baseline.is_none() {
        lines.push((
            mochi_i18n::text("ui.agent_update.no_baseline_warning").into(),
            p.danger,
        ));
    } else if update.locally_modified() {
        lines.push((
            mochi_i18n::text("ui.agent_update.local_changes_warning").into(),
            p.danger,
        ));
    }
    if let Some(error) = error {
        lines.push((error.into(), p.danger));
    }
    lines.push((String::new(), p.muted));
    let green = if theme::is_dark(p) {
        0x86efac
    } else {
        0x166534
    };
    for line in diff.lines() {
        let color = if line.starts_with('+') {
            green
        } else if line.starts_with('-') {
            p.danger
        } else if line.starts_with("@@") {
            p.accent
        } else {
            p.foreground
        };
        lines.push((line.to_owned(), color));
    }
    if diff.is_empty() {
        lines.push((
            mochi_i18n::text("ui.agent_update.no_text_diff").into(),
            p.muted,
        ));
    }
    let rows: Vec<_> = lines
        .into_iter()
        .flat_map(|(line, color)| {
            if line.is_empty() {
                return vec![(String::new(), color)];
            }
            text::wrap_source(&line, TextStyle::Mono, (right - left).max(1.0))
                .into_iter()
                .map(|runs| {
                    (
                        runs.iter().map(|run| run.text.as_str()).collect::<String>(),
                        color,
                    )
                })
                .collect()
        })
        .collect();
    layout.content_height = rows.len() as f32 * 22.0 + 24.0;
    *scroll = ScrollState::from_max(layout.max_scroll()).clamp(*scroll);
    list.push_clip(layout.body);
    for (i, (line, color)) in rows.into_iter().enumerate() {
        let top = layout.body.top + 8.0 + i as f32 * 22.0 - *scroll;
        if top + 22.0 < layout.body.top || top > layout.body.bottom {
            continue;
        }
        if color == green || color == p.danger {
            list.rect(
                Rect::new(left - 4.0, top, right + 4.0, top + 22.0),
                theme::mix(color, p.surface, 0.08),
            );
        }
        list.text(
            Rect::new(left, top, right, top + 22.0),
            line,
            TextStyle::Mono,
            color,
        );
    }
    list.pop_clip();
    layout
}

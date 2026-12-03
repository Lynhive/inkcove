//! 绘制工作流编辑器的标题、分区和按钮外观。
use super::*;
use crate::ui::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    text,
    theme::Palette,
};

pub(super) fn icon_button(
    list: &mut DrawList,
    s: &mut State,
    r: Rect,
    icon: Icon,
    label: &str,
    hit: Hit,
    p: &Palette,
) {
    if s.hover.as_ref() == Some(&hit) {
        list.hover_fill(r, 7., p);
    }
    list.icon_centered(r, icon, 17., p.foreground);
    s.tooltips.push((r, label.into()));
    s.hits.push((r, hit));
}

pub(super) fn header(list: &mut DrawList, area: Rect, s: &mut State, p: &Palette) -> f32 {
    let snapshot = s.run.is_some();
    let active = s
        .run
        .as_ref()
        .is_some_and(|r| matches!(r.status.as_str(), "queued" | "running"));
    let mut actions = if snapshot {
        vec![
            (
                Icon::FILE_TEXT,
                mochi_i18n::text("ui.workflows.chrome.run_result"),
                Hit::ResultOverview,
            ),
            (
                Icon::HISTORY,
                mochi_i18n::text("ui.workflows.chrome.run_history"),
                Hit::History,
            ),
            (
                Icon::MAXIMIZE2,
                mochi_i18n::text("ui.workflows.chrome.fit_workflow"),
                Hit::Fit,
            ),
        ]
    } else {
        vec![
            (
                Icon::ROTATE_CCW,
                mochi_i18n::text("ui.workflows.chrome.undo"),
                Hit::Undo,
            ),
            (
                Icon::ROTATE_CW,
                mochi_i18n::text("ui.workflows.chrome.redo"),
                Hit::Redo,
            ),
            (
                Icon::NETWORK,
                mochi_i18n::text("ui.workflows.chrome.auto_layout"),
                Hit::AutoLayout,
            ),
            (
                Icon::SAVE,
                mochi_i18n::text("ui.workflows.chrome.save"),
                Hit::Save,
            ),
            (
                Icon::CHECK_CIRCLE2,
                mochi_i18n::text("ui.workflows.chrome.validate"),
                Hit::Validate,
            ),
            (
                Icon::HISTORY,
                mochi_i18n::text("ui.workflows.chrome.run_history"),
                Hit::History,
            ),
            (
                Icon::MORE_HORIZONTAL,
                mochi_i18n::text("ui.workflows.chrome.more_actions"),
                Hit::More,
            ),
        ]
    };
    if active {
        actions.push((
            Icon::SQUARE,
            mochi_i18n::text("ui.workflows.chrome.stop_run"),
            Hit::CancelRun,
        ));
    }
    let action_width = actions.len() as f32 * 36. + if snapshot { 0. } else { 84. };
    let narrow = area.width() < action_width + 310.;
    let height = if narrow { 108. } else { 64. };
    list.rect(
        Rect::from_size(area.left, area.top, area.width(), height),
        p.surface,
    );
    // 标题栏在工作流页已有返回箭头（← 墨池），仅在运行快照预览时保留内嵌返回按钮，避免双返回键。
    let title_left = if snapshot {
        let back = Rect::from_size(area.left + 14., area.top + 14., 36., 36.);
        list.rounded_border(back, 8., p.border);
        icon_button(
            list,
            s,
            back,
            Icon::ARROW_LEFT,
            mochi_i18n::text("ui.workflows.chrome.back_to_editor"),
            Hit::CloseRun,
            p,
        );
        area.left + 64.
    } else {
        area.left + 20.
    };
    let title_right = if narrow {
        area.right - 20.
    } else {
        area.right - action_width - 32.
    };
    let title = s
        .graph()
        .map(|g| g.name.as_str())
        .unwrap_or(mochi_i18n::text("ui.workflows.common.workflow"));
    list.text(
        Rect::new(title_left, area.top + 10., title_right, area.top + 34.),
        text::ellipsize(title, TextStyle::Title, (title_right - title_left).max(0.0)),
        TextStyle::Title,
        p.foreground,
    );
    let subtitle = if let Some(run) = &s.run {
        mochi_i18n::message(
            "ui.workflows.chrome.run_subtitle",
            &[
                (
                    "source",
                    super::results::source_label(&run.source).to_owned(),
                ),
                ("status", super::painting::status(&run.status).to_owned()),
            ],
        )
    } else if s.dirty {
        mochi_i18n::text("ui.workflows.chrome.unsaved_changes").into()
    } else if s.selected.as_ref().is_some_and(|s| s.enabled) {
        mochi_i18n::text("ui.workflows.chrome.schedule_enabled").into()
    } else {
        mochi_i18n::text("ui.workflows.chrome.editor").into()
    };
    list.text(
        Rect::new(area.left + 64., area.top + 34., title_right, area.top + 54.),
        subtitle,
        TextStyle::Tiny,
        p.muted,
    );
    let mut x = if narrow {
        area.left + 14.
    } else {
        area.right - action_width - 16.
    };
    let y = area.top + if narrow { 64. } else { 14. };
    for (icon, label, hit) in actions {
        icon_button(
            list,
            s,
            Rect::from_size(x, y, 32., 36.),
            icon,
            label,
            hit,
            p,
        );
        x += 36.;
    }
    if !snapshot {
        let r = Rect::from_size(x + 8., y, 76., 36.);
        list.glass_button(r, 8., p, s.hover == Some(Hit::Run));
        list.icon_centered(
            Rect::from_size(r.left + 10., y, 20., 36.),
            Icon::PLAY,
            15.,
            p.button_foreground(),
        );
        list.text(
            Rect::from_size(r.left + 35., y, 35., 36.),
            mochi_i18n::text("ui.workflows.common.run"),
            TextStyle::Caption,
            p.button_foreground(),
        );
        s.hits.push((r, Hit::Run));
    }
    list.hline(area.left, area.right, area.top + height, p.border);
    area.top + height
}

pub(super) fn tooltip(list: &mut DrawList, s: &State, p: &Palette) {
    if s.drag.is_some() {
        return;
    }
    if let Some((r, label)) = s
        .tooltips
        .iter()
        .rev()
        .find(|(r, _)| r.contains(s.pointer.0, s.pointer.1))
    {
        let w = text::measure(label, TextStyle::Caption) + 24.;
        let x = r.left.clamp(
            s.area.left + 8.,
            (s.area.right - w - 8.).max(s.area.left + 8.),
        );
        let y = if r.bottom + 42. < s.area.bottom {
            r.bottom + 6.
        } else {
            r.top - 38.
        };
        let rect = Rect::from_size(x, y, w, 30.);
        list.popover_surface(rect, 6., p);
        list.text_aligned(rect, label, TextStyle::Caption, p.foreground, Align::Center);
    }
}

pub(super) fn panel_header(
    list: &mut DrawList,
    s: &mut State,
    icon: Icon,
    title: &str,
    p: &Palette,
) {
    let r = s.inspector;
    list.icon_centered(
        Rect::from_size(r.left + 16., r.top + 16., 24., 24.),
        icon,
        17.,
        p.muted,
    );
    list.text(
        Rect::new(r.left + 50., r.top + 14., r.right - 88., r.top + 42.),
        text::ellipsize(title, TextStyle::Title, r.width() - 138.),
        TextStyle::Title,
        p.foreground,
    );
    icon_button(
        list,
        s,
        Rect::from_size(r.right - 44., r.top + 12., 32., 32.),
        Icon::X,
        mochi_i18n::text("ui.workflows.chrome.close_panel"),
        Hit::ClosePanel,
        p,
    );
    list.hline(r.left, r.right, r.top + 56., p.border);
}

pub(super) fn row(
    list: &mut DrawList,
    s: &mut State,
    r: Rect,
    icon: Icon,
    title: &str,
    detail: &str,
    hit: Hit,
    danger: bool,
    p: &Palette,
) {
    let color = if danger { p.danger } else { p.foreground };
    if s.hover.as_ref() == Some(&hit) {
        list.hover_fill(r, 8., p);
    }
    list.icon_centered(
        Rect::from_size(r.left + 10., r.top + 14., 24., 24.),
        icon,
        17.,
        color,
    );
    list.text(
        Rect::new(r.left + 46., r.top + 7., r.right - 30., r.top + 30.),
        text::ellipsize(title, TextStyle::Label, r.width() - 80.),
        TextStyle::Label,
        color,
    );
    list.text(
        Rect::new(r.left + 46., r.top + 31., r.right - 30., r.top + 49.),
        text::ellipsize(detail, TextStyle::Tiny, r.width() - 80.),
        TextStyle::Tiny,
        p.muted,
    );
    list.icon_centered(
        Rect::from_size(r.right - 26., r.top + 16., 20., 20.),
        Icon::CHEVRON_RIGHT,
        14.,
        p.muted,
    );
    s.hits.push((r.intersect(&s.panel_body), hit));
}

pub(super) fn settings(list: &mut DrawList, s: &mut State, p: &Palette) {
    panel_header(
        list,
        s,
        Icon::SETTINGS2,
        mochi_i18n::text("ui.workflows.chrome.settings"),
        p,
    );
    let r = s.inspector;
    s.panel_body = Rect::new(r.left, r.top + 57., r.right, r.bottom);
    let enabled = s.selected.as_ref().is_some_and(|v| v.enabled);
    let rows = [
        (
            Icon::PENCIL_LINE,
            mochi_i18n::text("ui.workflows.chrome.name_description"),
            mochi_i18n::text("ui.workflows.chrome.edit_workflow_info"),
            Hit::Rename,
            false,
        ),
        (
            Icon::CLOCK,
            mochi_i18n::text("ui.workflows.chrome.scheduled_trigger"),
            mochi_i18n::text("ui.workflows.chrome.schedule_frequency"),
            Hit::Trigger,
            false,
        ),
        (
            if enabled { Icon::PAUSE } else { Icon::PLAY },
            if enabled {
                mochi_i18n::text("ui.workflows.chrome.pause_schedule")
            } else {
                mochi_i18n::text("ui.workflows.chrome.enable_schedule")
            },
            mochi_i18n::text("ui.workflows.chrome.schedule_scope"),
            if enabled { Hit::Pause } else { Hit::Authorize },
            false,
        ),
        (
            Icon::CODE,
            mochi_i18n::text("ui.workflows.chrome.workflow_json"),
            mochi_i18n::text("ui.workflows.chrome.view_edit_definition"),
            Hit::Definition,
            false,
        ),
        (
            Icon::FILE_DOWN,
            mochi_i18n::text("ui.workflows.chrome.export_workflow"),
            mochi_i18n::text("ui.workflows.chrome.export_zip_description"),
            Hit::Export,
            false,
        ),
        (
            Icon::TRASH2,
            mochi_i18n::text("ui.workflows.chrome.delete_workflow"),
            mochi_i18n::text("ui.workflows.chrome.delete_workflow_description"),
            Hit::DeleteFlow,
            true,
        ),
    ];
    s.panel_height = rows.len() as f32 * 64. + 24.;
    s.panel_scroll = s
        .panel_scroll
        .clamp(0., (s.panel_height - s.panel_body.height()).max(0.));
    list.push_clip(s.panel_body);
    for (i, (icon, title, detail, hit, danger)) in rows.into_iter().enumerate() {
        let row_rect = Rect::from_size(
            r.left + 10.,
            s.panel_body.top + 10. + i as f32 * 64. - s.panel_scroll,
            r.width() - 20.,
            58.,
        );
        row(list, s, row_rect, icon, title, detail, hit, danger, p);
    }
    list.pop_clip();
}

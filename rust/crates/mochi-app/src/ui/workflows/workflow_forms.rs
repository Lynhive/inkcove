//! 将工作流参数配置渲染为独立表单字段而非原始 JSON 文本。
use super::*;
use crate::ui::{
    draw::{DrawList, TextStyle},
    icons::Icon,
    text,
    theme::Palette,
    widgets::FieldLook,
};
use serde_json::Value;

pub(super) fn paint(list: &mut DrawList, s: &mut State, focused: bool, p: &Palette) {
    let Some(draft) = s.draft.as_ref() else {
        return;
    };
    let rename = s.editor == Some(Editor::Rename);
    let mut rows = Vec::new();
    if rename {
        rows.push((
            "/workflow/name".to_owned(),
            "ui.workflows.field.workflow_name",
            Value::String(draft.name.clone()),
        ));
        rows.push((
            "/workflow/description".to_owned(),
            "ui.workflows.field.workflow_description",
            Value::String(draft.description.clone()),
        ));
    } else {
        let trigger = serde_json::to_value(&draft.trigger).unwrap_or_default();
        for (key, label) in [
            ("type", "ui.workflows.field.trigger_type"),
            ("time", "ui.workflows.field.run_time"),
            ("minutes", "ui.workflows.field.interval_minutes"),
            ("weekdays", "ui.workflows.field.weekdays"),
            (
                "utc_offset_minutes",
                "ui.workflows.field.utc_offset_minutes",
            ),
        ] {
            if let Some(value) = trigger.get(key) {
                rows.push((format!("/workflow/trigger/{key}"), label, value.clone()));
            }
        }
    }
    let r = s.inspector;
    list.text(
        Rect::new(r.left + 16., r.top + 15., r.right - 50., r.top + 42.),
        mochi_i18n::text(if rename {
            "ui.workflows.chrome.name_description"
        } else {
            "ui.workflows.field.trigger_rule"
        }),
        TextStyle::Label,
        p.foreground,
    );
    super::chrome::icon_button(
        list,
        s,
        Rect::from_size(r.right - 42., r.top + 9., 32., 32.),
        Icon::X,
        mochi_i18n::text("ui.workflows.form.close_node_config"),
        Hit::CloseEditor,
        p,
    );
    // Keep the same body height as the node form so wheel scrolling shares its bounds.
    let body = Rect::new(r.left, r.top + 70., r.right, r.bottom - 132.);
    let mut y = body.top - s.form_scroll;
    list.push_clip(body);
    for (path, label, value) in rows {
        let weekdays = path.ends_with("/weekdays");
        let height = if path.ends_with("/description") {
            116.
        } else if weekdays {
            78.
        } else {
            40.
        };
        let field = Rect::from_size(r.left + 16., y + 24., r.width() - 32., height);
        list.text(
            Rect::new(field.left, y, field.right, y + 22.),
            mochi_i18n::text(label),
            TextStyle::Caption,
            p.foreground,
        );
        let content = if s.parameter == path {
            s.field.text().to_owned()
        } else {
            value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string())
        };
        if weekdays {
            let selected: Vec<u8> = serde_json::from_value(value).unwrap_or_default();
            for (i, day) in [
                "monday",
                "tuesday",
                "wednesday",
                "thursday",
                "friday",
                "saturday",
                "sunday",
            ]
            .iter()
            .enumerate()
            {
                let number = i as u8 + 1;
                let cell = Rect::from_size(
                    field.left + (i % 4) as f32 * (field.width() / 4.),
                    field.top + (i / 4) as f32 * 40.,
                    field.width() / 4. - 6.,
                    34.,
                );
                let on = selected.contains(&number);
                if on {
                    list.rounded_rect(cell, 6., p.surface_muted);
                }
                list.rounded_border(cell, 6., if on { p.focus_ring() } else { p.border });
                list.text(
                    Rect::new(cell.left + 6., cell.top, cell.right - 4., cell.bottom),
                    mochi_i18n::text(&format!("app.date.weekday.short.{day}")),
                    TextStyle::Caption,
                    p.foreground,
                );
                let mut next = selected.clone();
                if on {
                    next.retain(|v| *v != number);
                } else {
                    next.push(number);
                    next.sort_unstable();
                }
                let hit = cell.intersect(&body);
                if !hit.is_empty() && !next.is_empty() {
                    s.hits.push((
                        hit,
                        Hit::Choice(
                            path.clone(),
                            serde_json::to_string(&next).unwrap_or_default(),
                        ),
                    ));
                }
            }
        } else if !parameter_choices(&path).is_empty() {
            let choices = parameter_choices(&path);
            let label = choices
                .iter()
                .find(|(key, _)| *key == content)
                .map(|(_, label)| *label)
                .unwrap_or(&content);
            list.rounded_rect(field, 8., p.surface_elevated);
            list.rounded_border(field, 8., p.border);
            list.text(
                Rect::new(field.left + 10., field.top, field.right - 30., field.bottom),
                label,
                TextStyle::Body,
                p.foreground,
            );
            list.icon_centered(
                Rect::from_size(field.right - 28., field.top, 20., 40.),
                Icon::CHEVRON_DOWN,
                15.,
                p.muted,
            );
            let hit = field.intersect(&body);
            if !hit.is_empty() {
                s.hits.push((hit, Hit::Parameter(path)));
            }
        } else if s.parameter == path && field.top >= body.top && field.bottom <= body.bottom {
            s.field_rect = field;
            s.field
                .paint_multiline_with_look(list, field, focused, p, FieldLook::dialog(p));
        } else {
            let mut preview = TextField::localized("ui.workflows.form.click_to_fill");
            preview.set_text(&content);
            preview.paint_multiline_with_look(list, field, false, p, FieldLook::dialog(p));
            let hit = field.intersect(&body);
            if !hit.is_empty() {
                s.hits.push((hit, Hit::Parameter(path)));
            }
        }
        y += height + 40.;
    }
    s.form_height = (y + s.form_scroll - body.top).max(0.);
    list.pop_clip();
    if s.form_height > body.height() && body.height() > 0. {
        let height = (body.height() * body.height() / s.form_height).max(24.);
        let top =
            body.top + (body.height() - height) * s.form_scroll / (s.form_height - body.height());
        list.rounded_rect(
            Rect::from_size(r.right - 6., top, 3., height),
            1.5,
            p.border,
        );
    }
    let note = Rect::new(r.left + 16., r.bottom - 90., r.right - 16., r.bottom - 58.);
    let message = if s.error.is_empty() {
        mochi_i18n::text("ui.workflows.form.apply_hint")
    } else {
        &s.error
    };
    list.text(
        note,
        text::ellipsize(message, TextStyle::Tiny, note.width()),
        TextStyle::Tiny,
        if s.error.is_empty() {
            p.muted
        } else {
            p.danger
        },
    );
    if !s.error.is_empty() {
        s.tooltips.push((note, s.error.clone()));
    }
    super::forms::action_button(
        list,
        s,
        Rect::from_size(r.left + 16., r.bottom - 48., 96., 34.),
        Icon::CHECK,
        mochi_i18n::text("ui.workflows.common.apply"),
        Hit::Apply,
        p,
        true,
    );
}

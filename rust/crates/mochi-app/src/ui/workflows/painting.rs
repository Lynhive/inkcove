//! 绘制工作流画布、节点、检查器和运行状态。
use super::*;
use crate::ui::{
    draw::{Align, DrawList, TextStyle},
    theme::Palette,
};

pub(super) fn button(
    list: &mut DrawList,
    s: &mut State,
    r: Rect,
    label: &str,
    hit: Hit,
    p: &Palette,
    primary: bool,
) {
    if primary {
        list.glass_button(r, 8., p, s.hover.as_ref() == Some(&hit));
    } else if s.hover.as_ref() == Some(&hit) {
        list.rounded_rect(r, 8., p.surface_muted);
    }
    list.text_aligned(
        r,
        label,
        TextStyle::Caption,
        if primary {
            p.button_foreground()
        } else {
            p.foreground
        },
        Align::Center,
    );
    s.hits.push((r, hit));
}
pub fn paint(list: &mut DrawList, area: Rect, s: &mut State, focused: bool, p: &Palette) {
    let neutral = super::super::theme::workflow_palette(p);
    let p = &neutral;
    s.area = area;
    s.hits.clear();
    s.canvas = Rect::ZERO;
    s.field_rect = Rect::ZERO;
    s.search_rect = Rect::ZERO;
    if s.needs_fit && area.width() < 1100. {
        s.palette = false;
    }
    list.surface(area, p.area_main_default);
    list.push_clip(area);
    s.tooltips.clear();
    s.panel_body = Rect::ZERO;
    if s.draft.is_none() {
        list.text(
            Rect::from_size(area.left + 24., area.top + 12., 240., 28.),
            mochi_i18n::text("ui.workflows.library.title"),
            TextStyle::Title,
            p.foreground,
        );
        library(list, area, s, p);
        list.pop_clip();
        return;
    }
    let top = super::chrome::header(list, area, s, p) - 42.;
    let width = if s.editor == Some(Editor::Definition) || s.editor == Some(Editor::Import) {
        (area.width() * 0.52).max(320.)
    } else {
        s.panel_width
    }
    .min((area.width() - 240.).max(220.));
    let show_panel = s.editor.is_some()
        || s.history_open
        || s.settings_open
        || (s.run.is_some() && !s.result_hidden);
    s.inspector = if show_panel {
        Rect::new(area.right - width, top + 43., area.right, area.bottom - 32.)
    } else {
        Rect::ZERO
    };
    let docked = s.palette && area.width() >= 1100.;
    s.palette_rect = if docked {
        Rect::new(area.left, top + 43., area.left + 238., area.bottom - 32.)
    } else {
        Rect::ZERO
    };
    s.canvas = Rect::new(
        if docked {
            s.palette_rect.right
        } else {
            area.left
        },
        top + 43.,
        if show_panel {
            s.inspector.left
        } else {
            area.right
        },
        area.bottom - 32.,
    );
    if s.needs_fit {
        s.fit();
        if s.zoom < 0.55 {
            if let Some(bounds) = s.bounds() {
                s.zoom = 0.65;
                s.pan = (
                    36. - bounds.left * s.zoom,
                    (s.canvas.height() - bounds.height() * s.zoom).max(80.) * 0.5
                        - bounds.top * s.zoom,
                );
                s.minimap = true;
            }
        }
        s.needs_fit = false;
    }
    super::modern::graph(list, s, p);
    if show_panel {
        inspector(list, s, focused, p);
        s.hits.push((
            Rect::new(
                s.inspector.left - 3.,
                s.inspector.top,
                s.inspector.left + 3.,
                s.inspector.bottom,
            ),
            Hit::Resize,
        ));
    }
    if s.palette {
        super::forms::palette(list, s, p);
    } else {
        let r = Rect::from_size(s.canvas.left + 14., s.canvas.top + 14., 36., 36.);
        list.rounded_rect(r, 8., p.surface_elevated);
        list.rounded_border(r, 8., p.border);
        super::chrome::icon_button(
            list,
            s,
            r,
            crate::ui::icons::Icon::BOXES,
            mochi_i18n::text("ui.workflows.canvas.open_node_library"),
            Hit::Add,
            p,
        );
    }
    if let Some(Drag::Template(i, sx, sy)) = s.drag {
        if (s.pointer.0 - sx).abs() + (s.pointer.1 - sy).abs() > 6. {
            if let Some(kind) = mochi_core::workflows::catalog::KINDS.get(i) {
                let r = Rect::from_size(s.pointer.0 + 14., s.pointer.1 + 12., 150., 38.);
                list.rounded_rect(r, 8., p.surface_elevated);
                list.rounded_border(r, 8., p.accent);
                list.text_aligned(
                    r,
                    mochi_core::workflows::catalog::label(kind),
                    TextStyle::Label,
                    p.foreground,
                    Align::Center,
                );
            }
        }
    }
    let note = mochi_i18n::message(
        "ui.workflows.canvas.shortcut_help",
        &[
            ("nodes", s.graph().map_or(0, |g| g.nodes.len()).to_string()),
            ("edges", s.graph().map_or(0, |g| g.edges.len()).to_string()),
        ],
    );
    list.text(
        Rect::new(
            area.left + 20.,
            area.bottom - 30.,
            area.right - 15.,
            area.bottom - 3.,
        ),
        &note,
        TextStyle::Caption,
        p.muted,
    );
    super::chrome::tooltip(list, s, p);
    list.pop_clip();
}
fn library(list: &mut DrawList, area: Rect, s: &mut State, p: &Palette) {
    super::library::paint(list, area, s, p);
    if s.editor == Some(Editor::Import) {
        s.inspector = Rect::new(
            area.left + 24.,
            area.top + 92.,
            area.right - 24.,
            area.bottom - 35.,
        );
        inspector(list, s, true, p);
    }
}
fn inspector(list: &mut DrawList, s: &mut State, focused: bool, p: &Palette) {
    let r = s.inspector;
    list.rect(r, p.surface);
    list.border_left(r, p.border);
    list.push_clip(r);
    if matches!(s.editor, Some(Editor::Rename | Editor::Trigger))
        && s.run.is_none()
        && !s.history_open
    {
        super::workflow_forms::paint(list, s, focused, p);
        list.pop_clip();
        return;
    }
    if matches!(s.editor, Some(Editor::Node | Editor::Parameter))
        && !s.advanced
        && s.run.is_none()
        && !s.history_open
    {
        super::forms::inspector(list, s, focused, p);
        list.pop_clip();
        return;
    }
    if s.history_open {
        super::results::history(list, s, p);
    } else if s.run.is_some() {
        super::results::paint(list, s, p);
    } else if let Some(editor) = s.editor {
        if editor == Editor::Node && s.advanced {
            advanced_node_editor(list, s, focused, p);
            list.pop_clip();
            return;
        }
        let label = match editor {
            Editor::Folder => mochi_i18n::text("ui.workflows.field.folder_name"),
            Editor::Node | Editor::Parameter => {
                mochi_i18n::text("ui.workflows.form.node_parameters")
            }
            Editor::Definition => mochi_i18n::text("ui.workflows.common.workflow_json"),
            Editor::Import => mochi_i18n::text("ui.workflows.canvas.import_workflow"),
            Editor::Trigger => mochi_i18n::text("ui.workflows.field.trigger_rule"),
            Editor::RunInput => mochi_i18n::text("ui.workflows.run.inputs"),
            Editor::Rename => mochi_i18n::text("ui.workflows.chrome.name_description"),
            Editor::Result => mochi_i18n::text("ui.workflows.run.node_results"),
        };
        list.text(
            Rect::new(r.left + 16., r.top + 15., r.right - 50., r.top + 42.),
            label,
            TextStyle::Label,
            p.foreground,
        );
        super::chrome::icon_button(
            list,
            s,
            Rect::from_size(r.right - 42., r.top + 9., 32., 32.),
            crate::ui::icons::Icon::X,
            mochi_i18n::text("ui.workflows.form.close_node_config"),
            Hit::CloseEditor,
            p,
        );
        s.field_rect = Rect::new(r.left + 12., r.top + 54., r.right - 12., r.bottom - 66.);
        s.field
            .paint_multiline(list, s.field_rect, focused && editor != Editor::Result, p);
        if editor != Editor::Result {
            button(
                list,
                s,
                Rect::from_size(
                    r.left + 12.,
                    r.bottom - 52.,
                    if editor == Editor::Node {
                        (r.width() - 40.) / 3.
                    } else {
                        76.
                    },
                    34.,
                ),
                if editor == Editor::RunInput {
                    mochi_i18n::text("ui.workflows.common.run")
                } else {
                    mochi_i18n::text("ui.workflows.common.apply")
                },
                Hit::Apply,
                p,
                true,
            );
        } else {
            button(
                list,
                s,
                Rect::from_size(r.left + 12., r.bottom - 52., 84., 34.),
                mochi_i18n::text("ui.workflows.run.copy_result"),
                Hit::CopyResult,
                p,
                false,
            );
        }
        if editor == Editor::Node {
            button(
                list,
                s,
                Rect::from_size(
                    r.left + 20. + (r.width() - 40.) / 3.,
                    r.bottom - 52.,
                    (r.width() - 40.) / 3.,
                    34.,
                ),
                mochi_i18n::text("ui.workflows.common.reference_object"),
                Hit::PickObject,
                p,
                false,
            );
            button(
                list,
                s,
                Rect::from_size(
                    r.right - 12. - (r.width() - 40.) / 3.,
                    r.bottom - 52.,
                    (r.width() - 40.) / 3.,
                    34.,
                ),
                mochi_i18n::text("ui.workflows.common.delete"),
                Hit::Delete,
                p,
                false,
            );
        }
        if editor == Editor::Import {
            button(
                list,
                s,
                Rect::from_size(r.left + 104., r.bottom - 52., 108., 34.),
                mochi_i18n::text("ui.workflows.run.read_from_file"),
                Hit::ImportFile,
                p,
                false,
            );
        }
        if editor == Editor::Result && s.result_text.chars().count() > 8000 {
            let count = s.result_text.chars().count().div_ceil(8000);
            button(
                list,
                s,
                Rect::from_size(r.left + 102., r.bottom - 52., 28., 34.),
                "‹",
                Hit::ResultPage(false),
                p,
                false,
            );
            list.text_aligned(
                Rect::from_size(r.left + 132., r.bottom - 52., 44., 34.),
                format!("{}/{}", s.result_page + 1, count),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
            button(
                list,
                s,
                Rect::from_size(r.left + 178., r.bottom - 52., 28., 34.),
                "›",
                Hit::ResultPage(true),
                p,
                false,
            );
        }
    } else {
        super::chrome::settings(list, s, p);
    }
    list.pop_clip();
}
fn advanced_node_editor(list: &mut DrawList, s: &mut State, focused: bool, p: &Palette) {
    use crate::ui::{icons::Icon, text, theme, widgets::FieldLook};
    let r = s.inspector;
    let back_label = mochi_i18n::text("ui.workflows.form.back_to_form");
    let back_width = (text::measure(back_label, TextStyle::Caption) + 44.).min(r.width() - 104.);
    super::forms::action_button(
        list,
        s,
        Rect::from_size(r.left + 16., r.top + 12., back_width, 32.),
        Icon::ARROW_LEFT,
        back_label,
        Hit::BackToForm,
        p,
        false,
    );
    for (right, icon, label, hit) in [
        (
            78.,
            Icon::MORE_HORIZONTAL,
            mochi_i18n::text("ui.workflows.form.node_actions"),
            Hit::NodeActions,
        ),
        (
            42.,
            Icon::X,
            mochi_i18n::text("ui.workflows.form.close_node_config"),
            Hit::CloseEditor,
        ),
    ] {
        super::chrome::icon_button(
            list,
            s,
            Rect::from_size(r.right - right, r.top + 12., 32., 32.),
            icon,
            label,
            hit,
            p,
        );
    }
    list.text(
        Rect::new(r.left + 16., r.top + 58., r.right - 16., r.top + 86.),
        mochi_i18n::text("ui.workflows.form.advanced_json"),
        TextStyle::Label,
        p.foreground,
    );
    let hint = Rect::new(r.left + 16., r.top + 87., r.right - 16., r.top + 111.);
    let hint_text = mochi_i18n::text("ui.workflows.form.json_return_hint");
    list.text(
        hint,
        text::ellipsize(hint_text, TextStyle::Tiny, hint.width()),
        TextStyle::Tiny,
        p.muted,
    );
    s.tooltips.push((hint, hint_text.into()));
    let has_error = !s.error.is_empty();
    s.field_rect = Rect::new(
        r.left + 16.,
        r.top + 120.,
        r.right - 16.,
        r.bottom - if has_error { 142. } else { 82. },
    );
    s.field.paint_multiline_with_look(
        list,
        s.field_rect,
        focused,
        p,
        FieldLook {
            radius: 8.,
            background: Some(p.surface_elevated),
            border: Some(if has_error { p.danger } else { p.border }),
            ..FieldLook::dialog(p)
        },
    );
    if has_error {
        let error = Rect::new(r.left + 16., r.bottom - 130., r.right - 16., r.bottom - 78.);
        list.rounded_rect(error, 8., theme::mix(p.danger, p.surface, 0.08));
        list.icon_centered(
            Rect::from_size(error.left + 10., error.top + 10., 16., 16.),
            Icon::ALERT_CIRCLE,
            16.,
            p.danger,
        );
        list.text(
            Rect::new(
                error.left + 34.,
                error.top + 4.,
                error.right - 10.,
                error.top + 27.,
            ),
            text::ellipsize(
                mochi_i18n::text("ui.workflows.form.json_draft_retained"),
                TextStyle::Caption,
                error.width() - 44.,
            ),
            TextStyle::Caption,
            p.danger,
        );
        list.text(
            Rect::new(
                error.left + 34.,
                error.top + 26.,
                error.right - 10.,
                error.bottom - 3.,
            ),
            text::ellipsize(&s.error, TextStyle::Tiny, error.width() - 44.),
            TextStyle::Tiny,
            p.danger,
        );
        s.tooltips.push((error, s.error.clone()));
    }
    list.hline(r.left, r.right, r.bottom - 64., p.border);
    super::forms::action_button(
        list,
        s,
        Rect::new(r.left + 16., r.bottom - 50., r.right - 16., r.bottom - 14.),
        Icon::CHECK,
        mochi_i18n::text("ui.workflows.form.apply_and_return"),
        Hit::BackToForm,
        p,
        true,
    );
}
pub(super) fn status(value: &str) -> &str {
    match value {
        "queued" => mochi_i18n::text("ui.workflows.status.queued"),
        "pending" => mochi_i18n::text("ui.workflows.status.waiting"),
        "running" => mochi_i18n::text("ui.workflows.status.running"),
        "succeeded" => mochi_i18n::text("ui.workflows.status.succeeded"),
        "failed" => mochi_i18n::text("ui.workflows.status.failed"),
        "skipped" => mochi_i18n::text("ui.workflows.status.skipped"),
        "cancelled" => mochi_i18n::text("ui.workflows.status.cancelled"),
        "interrupted" => mochi_i18n::text("ui.workflows.status.interrupted"),
        "partial" => mochi_i18n::text("ui.workflows.status.partial_failure"),
        _ => value,
    }
}

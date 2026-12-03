use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_confirmation_dialog(
    list: &mut DrawList,
    state: &State,
    layout: &Layout,
    base_p: &Palette,
    p: &Palette,
    is_danger: bool,
    badge_icon: Icon,
    title: &str,
    body: &str,
    cancel_label: &str,
    cancel_hit: Hit,
    confirm_icon: Icon,
    confirm_label: &str,
    confirm_hit: Hit,
) {
    const DIALOG_RADIUS: f32 = 14.0;
    let dark = theme::is_dark(base_p);
    let wallpaper = crate::ui::settings_values::boolean("background.enabled", false);
    let (scrim_color, scrim_alpha) = if dark {
        (0x05080f, if wallpaper { 0.56 } else { 0.62 })
    } else {
        (0x0f172a, if wallpaper { 0.27 } else { 0.31 })
    };
    list.rect_alpha(layout.frame, scrim_color, scrim_alpha);

    let (dialog, cancel, confirm) = super::super::geometry::confirmation_rects(layout.frame);
    let close = super::super::geometry::confirmation_close_rect(dialog);
    list.elevation(dialog, DIALOG_RADIUS, Elevation::Dialog, base_p);

    let surface_fill = if dark {
        theme::mix(0xffffff, base_p.surface_elevated, 0.04)
    } else {
        theme::mix(base_p.surface_elevated, base_p.background, 0.85)
    };
    let surface_alpha = if wallpaper {
        if dark {
            0.94
        } else {
            0.96
        }
    } else if dark {
        0.97
    } else {
        0.98
    };
    list.rounded_rect_alpha(dialog, DIALOG_RADIUS, surface_fill, surface_alpha);

    let footer_top = dialog.bottom - 54.0;
    list.push_clip(Rect::new(
        dialog.left + 1.0,
        footer_top,
        dialog.right - 1.0,
        dialog.bottom - 1.0,
    ));
    list.rounded_rect_alpha(
        dialog.inset(Edges::xy(1.0, 1.0)),
        DIALOG_RADIUS - 1.0,
        if dark {
            0x000000
        } else {
            theme::mix(base_p.foreground, base_p.surface_muted, 0.04)
        },
        if dark { 0.22 } else { 0.58 },
    );
    list.pop_clip();
    list.rect_alpha(
        Rect::new(
            dialog.left + 1.0,
            footer_top,
            dialog.right - 1.0,
            footer_top + 1.0,
        ),
        base_p.foreground,
        if dark { 0.10 } else { 0.07 },
    );

    if dark {
        list.rect_alpha(
            Rect::new(
                dialog.left + 14.0,
                dialog.top + 1.0,
                dialog.right - 14.0,
                dialog.top + 2.0,
            ),
            0xffffff,
            0.08,
        );
    } else {
        list.rounded_border(
            dialog.inset(Edges::xy(1.0, 1.0)),
            DIALOG_RADIUS - 1.0,
            0xffffff,
        );
    }
    list.rounded_border(dialog, DIALOG_RADIUS, chrome::card_border_color(p));

    let badge_color = if is_danger {
        p.danger
    } else if dark {
        base_p.warning
    } else {
        theme::mix(0xf59e0b, base_p.warning, 0.58)
    };
    let badge = Rect::from_size(dialog.left + 22.0, dialog.top + 20.0, 40.0, 40.0);
    list.rounded_rect_alpha(badge, 10.0, badge_color, if dark { 0.16 } else { 0.12 });
    list.rounded_border(badge, 10.0, theme::mix(badge_color, p.border, 0.40));
    list.icon_centered(badge, badge_icon, 19.0, badge_color);

    let close_hovered = state.is_hovered(cancel_hit, close);
    if close_hovered {
        list.rounded_rect_alpha(
            close,
            CONTROL_RADIUS,
            p.foreground,
            if dark { 0.12 } else { 0.07 },
        );
    }
    list.icon_centered(
        close,
        Icon::X,
        15.0,
        if close_hovered { p.foreground } else { p.muted },
    );

    let title_left = badge.right + 14.0;
    let title_right = (close.left - 8.0).max(title_left + 10.0);
    list.text_run(
        Rect::new(
            title_left,
            dialog.top + 18.0,
            title_right,
            dialog.top + 44.0,
        ),
        text::ellipsize(title, TextStyle::Large, title_right - title_left),
        TextStyle::Large,
        p.foreground,
        Align::Leading,
        text::Emphasis::Bold,
    );

    let body_right = (dialog.right - 22.0).max(title_left + 10.0);
    let body_width = body_right - title_left;
    let lines = text::wrap_runs(&[text::Run::plain(body)], TextStyle::Caption, body_width);
    for (idx, line_runs) in lines.into_iter().take(2).enumerate() {
        let top = dialog.top + 48.0 + idx as f32 * 20.0;
        if top + 18.0 > footer_top - 6.0 {
            break;
        }
        let line: String = line_runs.into_iter().map(|r| r.text).collect();
        list.text(
            Rect::new(title_left, top, body_right, top + 20.0),
            line,
            TextStyle::Caption,
            p.muted,
        );
    }

    if cancel.left - dialog.left >= 112.0 {
        let kbd_y = footer_top + (54.0 - 20.0) * 0.5;
        let kbd = Rect::from_size(dialog.left + 22.0, kbd_y, 32.0, 20.0);
        list.rounded_rect_alpha(kbd, 4.0, p.surface_elevated, if dark { 0.72 } else { 0.88 });
        list.rounded_border(kbd, 4.0, chrome::control_border_color(p, false));
        list.text_aligned(
            kbd,
            "Esc",
            TextStyle::Tiny,
            theme::mix(p.muted, p.surface, 0.85),
            Align::Center,
        );
        let hint_rect = Rect::new(
            kbd.right + 7.0,
            footer_top,
            cancel.left - 8.0,
            dialog.bottom,
        );
        list.text(
            hint_rect,
            text::ellipsize(
                mochi_i18n::text("ui.desktop_cards.common.cancel"),
                TextStyle::Tiny,
                hint_rect.width(),
            ),
            TextStyle::Tiny,
            theme::mix(p.muted, p.surface, 0.78),
        );
    }

    chrome::button(
        list,
        cancel,
        None,
        cancel_label,
        ButtonTone::Secondary,
        state.is_hovered(cancel_hit, cancel),
        state.focused == Some(cancel_hit),
        p,
    );
    chrome::button(
        list,
        confirm,
        Some(confirm_icon),
        confirm_label,
        ButtonTone::DangerSoft,
        state.is_hovered(confirm_hit, confirm),
        state.focused == Some(confirm_hit),
        p,
    );
}

pub(super) fn paint_delete_confirmation(
    list: &mut DrawList,
    state: &State,
    target: DeleteTarget,
    layout: &Layout,
    base_p: &Palette,
    p: &Palette,
) {
    let (title, target_name) = match target {
        DeleteTarget::Card(idx) => (
            mochi_i18n::text("ui.desktop_cards.manager.delete_card_confirm"),
            state
                .config
                .cards
                .get(idx)
                .map(|c| c.title.trim())
                .filter(|s| !s.is_empty()),
        ),
        DeleteTarget::Page(idx) => (
            mochi_i18n::text("ui.desktop_cards.manager.delete_page_confirm"),
            state
                .selected_card_ref()
                .and_then(|c| c.pages.get(idx))
                .map(|pg| pg.title.trim())
                .filter(|s| !s.is_empty()),
        ),
    };
    let note = mochi_i18n::text("ui.desktop_cards.manager.delete_content_note");
    let body = match target_name {
        Some(name) => format!("{name} · {note}"),
        None => note.to_owned(),
    };
    paint_confirmation_dialog(
        list,
        state,
        layout,
        base_p,
        p,
        true,
        Icon::TRASH2,
        title,
        &body,
        mochi_i18n::text("ui.desktop_cards.manager.keep"),
        Hit::CancelDelete,
        Icon::TRASH2,
        mochi_i18n::text("ui.desktop_cards.common.delete"),
        Hit::ConfirmDelete,
    );
}

pub(super) fn paint_cancel_confirmation(
    list: &mut DrawList,
    state: &State,
    layout: &Layout,
    base_p: &Palette,
    p: &Palette,
) {
    paint_confirmation_dialog(
        list,
        state,
        layout,
        base_p,
        p,
        false,
        Icon::ALERT_TRIANGLE,
        mochi_i18n::text("ui.desktop_cards.manager.discard_confirm"),
        mochi_i18n::text("ui.desktop_cards.manager.discard_warning"),
        mochi_i18n::text("ui.desktop_cards.manager.continue_editing"),
        Hit::DismissCancel,
        Icon::ROTATE_CCW,
        mochi_i18n::text("ui.desktop_cards.manager.discard_changes"),
        Hit::ConfirmCancel,
    );
}

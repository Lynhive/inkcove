use super::*;

pub(super) fn paint_update_card(
    list: &mut DrawList,
    x0: f32,
    x1: f32,
    y: f32,
    button: Rect,
    pointer: Option<(f32, f32)>,
    p: &Palette,
) {
    let card = Rect::new(x0, y, x1, y + UPDATE_CARD_H);
    section_card(list, card, 0.0, p);
    let icon_box = Rect::from_size(x0 + 18.0, y + (UPDATE_CARD_H - 42.0) * 0.5, 42.0, 42.0);
    list.rounded_rect(icon_box, theme::RADIUS_CONTROL, p.selection_background());
    list.rounded_border(icon_box, theme::RADIUS_CONTROL, p.selection_border());
    list.icon_centered(icon_box, Icon::SPARKLES, 19.0, p.accent_text());

    let text_left = icon_box.right + 14.0;
    let text_right = (button.left - 16.0).max(text_left + 1.0);
    let title = mochi_i18n::text("settings.update.title");
    list.text_run(
        Rect::new(text_left, y + 17.0, text_right, y + 39.0),
        title,
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    let ver = format!("v{}", env!("CARGO_PKG_VERSION"));
    let title_w = text::measure(title, TextStyle::Label);
    let badge_w = text::measure(&ver, TextStyle::Small) + 14.0;
    let badge_left = text_left + title_w + 8.0;
    if badge_left + badge_w <= text_right {
        let ver_pill = Rect::from_size(badge_left, y + 19.0, badge_w, 18.0);
        list.rounded_rect(ver_pill, theme::RADIUS_SMALL, p.selection_background());
        list.rounded_border(ver_pill, theme::RADIUS_SMALL, p.selection_border());
        list.text_aligned(
            ver_pill,
            ver,
            TextStyle::Small,
            p.accent_text(),
            Align::Center,
        );
    }

    let description = mochi_i18n::message(
        if mochi_core::distribution::is_store() {
            "settings.update.storeVersion"
        } else {
            "settings.update.nativeVersion"
        },
        &[("version", env!("CARGO_PKG_VERSION").to_owned())],
    );
    list.text(
        Rect::new(text_left, y + 42.0, text_right, y + 64.0),
        text::ellipsize(
            &description,
            TextStyle::Caption,
            (text_right - text_left).max(1.0),
        ),
        TextStyle::Caption,
        p.muted,
    );

    let hovered = pointer.is_some_and(|(px, py)| button.contains(px, py));
    paint_pill_button(
        list,
        button,
        Some(Icon::REFRESH_CW),
        mochi_i18n::text("settings.update.check"),
        true,
        hovered,
        p,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_shell_integration_card(
    list: &mut DrawList,
    x0: f32,
    x1: f32,
    y: f32,
    menu_button: Rect,
    default_apps_button: Rect,
    pointer: Option<(f32, f32)>,
    p: &Palette,
) {
    let card = Rect::new(x0, y, x1, y + UPDATE_CARD_H);
    section_card(list, card, 0.0, p);
    let icon_box = Rect::from_size(x0 + 18.0, y + (UPDATE_CARD_H - 42.0) * 0.5, 42.0, 42.0);
    list.rounded_rect(icon_box, theme::RADIUS_CONTROL, p.selection_background());
    list.rounded_border(icon_box, theme::RADIUS_CONTROL, p.selection_border());
    list.icon_centered(icon_box, Icon::FOLDER_COG, 19.0, p.accent_text());

    let enabled = crate::ui::settings_values::boolean("general.windowsContextMenu", false);
    let text_left = icon_box.right + 14.0;
    let right_anchor = if !menu_button.is_empty() {
        menu_button.left
    } else {
        default_apps_button.left
    };
    let text_right = (right_anchor - 16.0).max(text_left + 1.0);
    let title = mochi_i18n::text("settings.shell_integration.card_title");
    list.text_run(
        Rect::new(text_left, y + 17.0, text_right, y + 39.0),
        text::ellipsize(title, TextStyle::Label, (text_right - text_left).max(1.0)),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );

    let badge = mochi_i18n::text(if enabled {
        "settings.shell_integration.badge_enabled"
    } else {
        "settings.shell_integration.badge_disabled"
    });
    let title_w = text::measure(title, TextStyle::Label);
    let badge_w = text::measure(badge, TextStyle::Small) + 14.0;
    let badge_left = text_left + title_w + 8.0;
    if badge_left + badge_w <= text_right {
        let pill = Rect::from_size(badge_left, y + 19.0, badge_w, 18.0);
        if enabled {
            list.rounded_rect(pill, theme::RADIUS_SMALL, p.selection_background());
            list.rounded_border(pill, theme::RADIUS_SMALL, p.selection_border());
            list.text_aligned(
                pill,
                badge,
                TextStyle::Small,
                p.accent_text(),
                Align::Center,
            );
        } else {
            list.rounded_rect(pill, theme::RADIUS_SMALL, p.surface_muted);
            list.rounded_border(pill, theme::RADIUS_SMALL, p.border);
            list.text_aligned(pill, badge, TextStyle::Small, p.muted, Align::Center);
        }
    }

    let description = mochi_i18n::text("settings.shell_integration.card_description");
    list.text(
        Rect::new(text_left, y + 42.0, text_right, y + 64.0),
        text::ellipsize(
            description,
            TextStyle::Caption,
            (text_right - text_left).max(1.0),
        ),
        TextStyle::Caption,
        p.muted,
    );

    let menu_hovered = pointer.is_some_and(|(px, py)| menu_button.contains(px, py));
    paint_pill_button(
        list,
        menu_button,
        Some(if enabled { Icon::CHECK } else { Icon::PLUS }),
        mochi_i18n::text(if enabled {
            "settings.shell_integration.disable_menu"
        } else {
            "settings.shell_integration.enable_menu"
        }),
        !enabled,
        menu_hovered,
        p,
    );

    let default_hovered = pointer.is_some_and(|(px, py)| default_apps_button.contains(px, py));
    paint_pill_button(
        list,
        default_apps_button,
        Some(Icon::EXTERNAL_LINK),
        mochi_i18n::text("settings.shell_integration.open_default_apps"),
        false,
        default_hovered,
        p,
    );
}

pub(super) fn paint_web_clipper_extension_card(
    list: &mut DrawList,
    x0: f32,
    x1: f32,
    y: f32,
    open_folder_button: Rect,
    pointer: Option<(f32, f32)>,
    p: &Palette,
) {
    let card = Rect::new(x0, y, x1, y + UPDATE_CARD_H);
    section_card(list, card, 0.0, p);
    let icon_box = Rect::from_size(x0 + 18.0, y + (UPDATE_CARD_H - 42.0) * 0.5, 42.0, 42.0);
    list.rounded_rect(icon_box, theme::RADIUS_CONTROL, p.selection_background());
    list.rounded_border(icon_box, theme::RADIUS_CONTROL, p.selection_border());
    list.icon_centered(icon_box, Icon::BOOK_OPEN, 19.0, p.accent_text());

    let text_left = icon_box.right + 14.0;
    let text_right = (open_folder_button.left - 16.0).max(text_left + 1.0);
    let title = mochi_i18n::text("settings.web_clipper_ext.card_title");
    list.text_run(
        Rect::new(text_left, y + 17.0, text_right, y + 39.0),
        text::ellipsize(title, TextStyle::Label, (text_right - text_left).max(1.0)),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );

    let description = mochi_i18n::text("settings.web_clipper_ext.card_description");
    list.text(
        Rect::new(text_left, y + 42.0, text_right, y + 64.0),
        text::ellipsize(
            description,
            TextStyle::Caption,
            (text_right - text_left).max(1.0),
        ),
        TextStyle::Caption,
        p.muted,
    );

    let hovered = pointer.is_some_and(|(px, py)| open_folder_button.contains(px, py));
    paint_pill_button(
        list,
        open_folder_button,
        Some(Icon::FOLDER_OPEN),
        mochi_i18n::text("settings.web_clipper_ext.open_folder"),
        true,
        hovered,
        p,
    );
}

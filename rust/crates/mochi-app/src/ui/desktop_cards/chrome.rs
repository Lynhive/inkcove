//! 桌面卡片控制台统一组件视觉原语：通用磨砂材质层上提至 [`crate::ui::surfaces`]，
//! 本模块保留桌面卡片专属的步进器、下拉胶囊、多选胶囊与集成方式选择卡。

use crate::ui::{
    draw::{Align, DrawList, Elevation, TextStyle},
    icons::Icon,
    layout::{Edges, Rect},
    text,
    theme::{self, Palette},
};

#[allow(unused_imports)]
pub(super) use crate::ui::surfaces::{
    bare_field_look, button, card_border_color, control_border_color, input_well, list_card,
    material_palette, on_accent_color, prefixed_input, section_card, segmented_item,
    segmented_track, ButtonTone, CARD_PAD_X, CONTROL_RADIUS, SECTION_RADIUS, TRACK_RADIUS,
};

/// 减号按钮、当前数值和加号按钮共用一个步进器外框。
#[allow(clippy::too_many_arguments)]
pub(super) fn stepper(
    list: &mut DrawList,
    capsule: Rect,
    minus: Rect,
    plus: Rect,
    value: &str,
    minus_hot: bool,
    plus_hot: bool,
    p: &Palette,
) {
    if capsule.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    let bg = if dark { p.surface_elevated } else { 0xffffff };
    list.rounded_rect_alpha(capsule, CONTROL_RADIUS, bg, if dark { 0.86 } else { 0.92 });
    for (btn, hot, icon) in [
        (minus, minus_hot, Icon::MINUS),
        (plus, plus_hot, Icon::PLUS),
    ] {
        if !btn.is_empty() {
            list.rounded_rect_alpha(
                btn.inset(Edges::xy(1.0, 1.0)),
                (CONTROL_RADIUS - 1.0).max(2.0),
                p.foreground,
                if hot {
                    if dark {
                        0.16
                    } else {
                        0.10
                    }
                } else if dark {
                    0.07
                } else {
                    0.04
                },
            );
            list.icon_centered(btn, icon, 12.0, if hot { p.accent } else { p.foreground });
        }
    }
    list.vline(
        minus.right,
        capsule.top + 4.0,
        capsule.bottom - 4.0,
        theme::mix(p.foreground, p.border, 0.14),
    );
    list.vline(
        plus.left,
        capsule.top + 4.0,
        capsule.bottom - 4.0,
        theme::mix(p.foreground, p.border, 0.14),
    );
    list.rounded_border(
        capsule,
        CONTROL_RADIUS,
        control_border_color(p, minus_hot || plus_hot),
    );
    let center = Rect::new(
        minus.right + 4.0,
        capsule.top,
        (plus.left - 4.0).max(minus.right + 5.0),
        capsule.bottom,
    );
    list.text_aligned(
        center,
        text::ellipsize(value, TextStyle::Caption, center.width()),
        TextStyle::Caption,
        p.foreground,
        Align::Center,
    );
}

/// 下拉/循环切换胶囊 `[ 当前值  ▾ ]`，为列表设置项提供清晰的控件外框。
pub(super) fn select_pill(
    list: &mut DrawList,
    rect: Rect,
    value: &str,
    hovered: bool,
    focused: bool,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    let bg = if hovered {
        theme::mix(
            p.foreground,
            if dark { p.surface_elevated } else { 0xffffff },
            0.06,
        )
    } else if dark {
        p.surface_elevated
    } else {
        0xffffff
    };
    list.rounded_rect_alpha(rect, CONTROL_RADIUS, bg, if dark { 0.86 } else { 0.92 });
    list.rounded_border(
        rect,
        CONTROL_RADIUS,
        if focused {
            p.accent
        } else {
            control_border_color(p, hovered)
        },
    );
    let chevron_x = (rect.right - 22.0).max(rect.left + 4.0);
    list.vline(
        chevron_x - 2.0,
        rect.top + 5.0,
        rect.bottom - 5.0,
        theme::mix(p.foreground, p.border, 0.12),
    );
    let text_rect = Rect::new(
        rect.left + 8.0,
        rect.top,
        (chevron_x - 4.0).max(rect.left + 9.0),
        rect.bottom,
    );
    list.text_aligned(
        text_rect,
        text::ellipsize(value, TextStyle::Caption, text_rect.width()),
        TextStyle::Caption,
        p.foreground,
        Align::Center,
    );
    list.icon_centered(
        Rect::new(chevron_x, rect.top, rect.right - 3.0, rect.bottom),
        Icon::CHEVRON_DOWN,
        12.0,
        if hovered { p.accent } else { p.muted },
    );
}

/// 紧凑多选开关胶囊 `[☑ 详情]`，整块胶囊具有清晰可点击边界。
pub(super) fn check_pill(
    list: &mut DrawList,
    rect: Rect,
    label: &str,
    checked: bool,
    hovered: bool,
    focused: bool,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    let fill = if checked {
        theme::mix(
            p.accent,
            if dark { p.surface_elevated } else { 0xffffff },
            0.12,
        )
    } else if hovered {
        theme::mix(
            p.foreground,
            if dark { p.surface_elevated } else { 0xffffff },
            0.05,
        )
    } else if dark {
        p.surface_elevated
    } else {
        0xffffff
    };
    list.rounded_rect_alpha(rect, CONTROL_RADIUS, fill, if dark { 0.86 } else { 0.92 });
    list.rounded_border(
        rect,
        CONTROL_RADIUS,
        if focused {
            p.accent
        } else if checked {
            theme::mix(p.accent, p.border, 0.50)
        } else {
            control_border_color(p, hovered)
        },
    );
    let box_y = rect.top + (rect.height() - 15.0) * 0.5;
    let check = Rect::from_size(rect.left + 7.0, box_y, 15.0, 15.0);
    if checked {
        list.rounded_rect(check, 4.0, p.accent);
        list.icon_centered(check, Icon::CHECK, 10.0, on_accent_color(p));
    } else {
        list.rounded_rect_alpha(check, 4.0, p.foreground, 0.04);
        list.rounded_border(check, 4.0, control_border_color(p, hovered));
    }
    list.text(
        Rect::new(
            check.right + 6.0,
            rect.top,
            (rect.right - 4.0).max(check.right + 7.0),
            rect.bottom,
        ),
        text::ellipsize(
            label,
            TextStyle::Caption,
            (rect.right - check.right - 10.0).max(1.0),
        ),
        TextStyle::Caption,
        if checked { p.foreground } else { p.muted },
    );
}

/// 桌面集成方式选择卡（带单选圆点指示、模式图标与高亮边框）。
pub(super) fn mode_card(
    list: &mut DrawList,
    rect: Rect,
    icon: Icon,
    label: &str,
    selected: bool,
    hovered: bool,
    focused: bool,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    let fill = if selected {
        theme::mix(
            p.accent,
            if dark { p.surface_elevated } else { 0xffffff },
            0.14,
        )
    } else if hovered {
        theme::mix(
            p.foreground,
            if dark { p.surface_elevated } else { 0xffffff },
            0.05,
        )
    } else if dark {
        p.surface_elevated
    } else {
        0xffffff
    };
    if selected {
        list.elevation(rect, 8.0, Elevation::Card, p);
    }
    list.rounded_rect_alpha(rect, 8.0, fill, if dark { 0.88 } else { 0.94 });
    list.rounded_border(
        rect,
        8.0,
        if selected || focused {
            p.accent
        } else {
            control_border_color(p, hovered)
        },
    );
    if selected {
        list.rounded_border(
            rect.inset(Edges::xy(1.0, 1.0)),
            7.0,
            theme::mix(p.accent, p.surface, 0.45),
        );
    }
    let fg = if selected {
        p.accent_text()
    } else {
        p.foreground
    };
    if rect.width() >= 92.0 {
        let badge = Rect::from_size(
            rect.left + 8.0,
            rect.top + (rect.height() - 22.0) * 0.5,
            22.0,
            22.0,
        );
        list.rounded_rect_alpha(
            badge,
            6.0,
            if selected { p.accent } else { p.foreground },
            if selected { 0.16 } else { 0.06 },
        );
        list.icon_centered(badge, icon, 13.0, if selected { p.accent } else { p.muted });
        let radio_r = 7.0;
        let show_radio = rect.width() >= 122.0;
        let text_right = if show_radio {
            let dot_box = Rect::from_size(
                rect.right - 20.0,
                rect.top + (rect.height() - radio_r * 2.0) * 0.5,
                radio_r * 2.0,
                radio_r * 2.0,
            );
            if selected {
                list.rounded_rect(dot_box, radio_r, p.accent);
                list.icon_centered(dot_box, Icon::CHECK, 9.0, on_accent_color(p));
            } else {
                list.rounded_border(dot_box, radio_r, control_border_color(p, hovered));
            }
            dot_box.left - 4.0
        } else {
            rect.right - 6.0
        };
        list.text(
            Rect::new(
                badge.right + 7.0,
                rect.top,
                text_right.max(badge.right + 8.0),
                rect.bottom,
            ),
            text::ellipsize(
                label,
                TextStyle::Caption,
                (text_right - badge.right - 7.0).max(1.0),
            ),
            TextStyle::Caption,
            fg,
        );
    } else {
        list.text_aligned(
            rect,
            text::ellipsize(label, TextStyle::Caption, (rect.width() - 8.0).max(1.0)),
            TextStyle::Caption,
            fg,
            Align::Center,
        );
    }
}

//! 全局防壁纸穿透材质原语层（`ui::surfaces`）。
//!
//! 统一封装分组磨砂卡片（`section_card` / `card_box` / `solid_card`）、凹槽分段开关（`segmented_track` /
//! `segmented_item` / `segmented_tab`）、带顶部内阴影与焦点光晕的输入框底槽（`input_well` / `bare_field_look`）、
//! 壁纸对比度自适应调色板（`material_palette`）以及解决 `#3b82f6` 黑字对比度缺陷的 `on_accent_color`。
//!
//! 半透明表面使用 `DrawList::rounded_rect_alpha` 绘制，`ui::background::apply` 会保留这些绘制指令。

use super::{
    draw::{Align, DrawList, Elevation, TextStyle},
    icons::Icon,
    layout::{Edges, Rect},
    settings_values, text,
    theme::{self, Palette},
    widgets::FieldLook,
};

pub const SECTION_RADIUS: f32 = 9.0;
pub const CONTROL_RADIUS: f32 = 6.0;
pub const TRACK_RADIUS: f32 = 7.5;
pub const CARD_PAD_X: f32 = 14.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonTone {
    /// 实心强调色主操作按钮（底色 `p.accent`，前景强制走 `on_accent_color` 保持高对比度白/深字）。
    SolidAccent,
    /// 柔和强调色主按钮（带高饱和度微透强调底与 `accent_text` 前景，用于检查器/工具栏主动作）。
    Primary,
    /// 浅强调色胶囊动作按钮。
    AccentSoft,
    /// 防壁纸穿透的次级实体按钮。
    Secondary,
    /// 柔和危险态按钮。
    DangerSoft,
    /// 禁用/弱化按钮。
    Muted,
}

/// 实心强调色底块（主按钮、勾选框、单选点、徽章等）上的高对比度前景色。
/// `design-tokens.json` 中默认 `#3b82f6` 的 WCAG 相对亮度约 `0.213 > 0.179`，直接取 `accent_foreground`
/// 会得到发闷难辨的纯黑 `#000000`；以 `0.42` 为感知亮度阈值可确保中蓝/靛紫/翠绿均用纯白文字，亮黄/浅青自动切深色。
pub fn on_accent_color(p: &Palette) -> u32 {
    if theme::luminance(p.accent) < 0.42 {
        0xffffff
    } else {
        0x090d16
    }
}

/// 在壁纸开启时适度增强次要文字与边框对比度，防止高明度或高饱和度壁纸吞没边界与辅助说明。
pub fn material_palette(base: &Palette) -> Palette {
    let mut p = *base;
    if settings_values::boolean("background.enabled", false) {
        p.muted = theme::mix(base.foreground, base.muted, 0.28);
        p.border = theme::mix(base.foreground, base.border, 0.16);
    } else {
        p.muted = theme::mix(base.foreground, base.muted, 0.10);
        p.border = theme::mix(base.foreground, base.border, 0.08);
    }
    p
}

pub fn card_border_color(p: &Palette) -> u32 {
    theme::mix(
        p.foreground,
        p.border,
        if theme::is_dark(p) { 0.16 } else { 0.12 },
    )
}

pub fn control_border_color(p: &Palette, hovered: bool) -> u32 {
    theme::mix(
        p.foreground,
        p.border,
        if hovered {
            0.34
        } else if theme::is_dark(p) {
            0.24
        } else {
            0.20
        },
    )
}

/// 通用防壁纸穿透磨砂卡片底板（支持悬停与选中态增强描边）。
pub fn card_box(
    list: &mut DrawList,
    rect: Rect,
    radius: f32,
    hovered: bool,
    active: bool,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    list.elevation(
        rect,
        radius,
        if hovered {
            Elevation::Popover
        } else {
            Elevation::Card
        },
        p,
    );
    let fill = if active {
        theme::mix(
            p.accent,
            if dark { p.surface_elevated } else { 0xffffff },
            if dark { 0.14 } else { 0.07 },
        )
    } else if dark {
        theme::mix(p.surface_elevated, p.surface, 0.45)
    } else {
        0xffffff
    };
    let alpha = if active || hovered {
        if dark {
            0.82
        } else {
            0.90
        }
    } else if dark {
        0.74
    } else {
        0.84
    };
    let border = if active {
        p.accent
    } else if hovered {
        theme::mix(p.accent, card_border_color(p), 0.48)
    } else {
        card_border_color(p)
    };
    list.rounded_rect_alpha(rect, radius, fill, alpha);
    list.rounded_border(rect, radius, border);
}

/// 高不透明度防穿透浮层/设置分组卡片（用于设置页、下拉弹层、悬浮提示等需要强遮蔽的场景）。
pub fn solid_card(list: &mut DrawList, rect: Rect, radius: f32, p: &Palette) {
    if rect.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    list.elevation(rect, radius, Elevation::Card, p);
    let (fill, alpha) = if dark {
        (p.surface_elevated, 0.96)
    } else {
        (0xffffff, 0.98)
    };
    list.rounded_rect_alpha(rect, radius, fill, alpha);
    list.rounded_border(rect, radius, card_border_color(p));
}

/// 分组面板卡片底板：带柔和微投影、磨砂底色与可选标题栏分割线。
pub fn section_card(
    list: &mut DrawList,
    rect: Rect,
    title: Option<&str>,
    right_reserve: f32,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    list.elevation(rect, SECTION_RADIUS, Elevation::Card, p);
    let fill = if dark {
        theme::mix(p.surface_elevated, p.surface, 0.45)
    } else {
        0xffffff
    };
    list.rounded_rect_alpha(rect, SECTION_RADIUS, fill, if dark { 0.74 } else { 0.84 });
    list.rounded_border(rect, SECTION_RADIUS, card_border_color(p));

    if let Some(title) = title.filter(|s| !s.is_empty()) {
        let title_right =
            (rect.right - CARD_PAD_X - right_reserve).max(rect.left + CARD_PAD_X + 1.0);
        list.text_run(
            Rect::new(
                rect.left + CARD_PAD_X,
                rect.top + 9.0,
                title_right,
                rect.top + 33.0,
            ),
            text::ellipsize(
                title,
                TextStyle::Label,
                (title_right - rect.left - CARD_PAD_X).max(1.0),
            ),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            text::Emphasis::Bold,
        );
        if rect.height() > 42.0 {
            list.hline(
                rect.left + 1.0,
                rect.right - 1.0,
                rect.top + 38.0,
                theme::mix(p.border, p.surface, 0.35),
            );
        }
    }
}

/// 列表型分组卡片容器（无内置标题，供多行列表与键值设置项共用）。
pub fn list_card(list: &mut DrawList, rect: Rect, p: &Palette) {
    section_card(list, rect, None, 0.0, p);
}

/// 单选和标签切换组共用的分段选择器轨道。
pub fn segmented_track(list: &mut DrawList, rect: Rect, p: &Palette) {
    if rect.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    list.rounded_rect_alpha(
        rect,
        TRACK_RADIUS,
        if dark { 0x000000 } else { p.foreground },
        if dark { 0.30 } else { 0.055 },
    );
}

/// 凹槽分段选择器子项：选中项呈轻盈凸起白/亮片（无重框嵌套），未选中项悬停有柔和底色。
#[allow(clippy::too_many_arguments)]
pub fn segmented_item(
    list: &mut DrawList,
    rect: Rect,
    icon: Option<Icon>,
    label: &str,
    selected: bool,
    hovered: bool,
    focused: bool,
    style: TextStyle,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    let inner = rect.inset(Edges::xy(2.0, 2.0));
    let radius = (TRACK_RADIUS - 2.0).max(4.0);
    let dark = theme::is_dark(p);
    if selected {
        list.elevation(inner, radius, Elevation::Card, p);
        list.rounded_rect_alpha(
            inner,
            radius,
            if dark {
                theme::mix(p.accent, p.surface_elevated, 0.16)
            } else {
                0xffffff
            },
            if dark { 0.94 } else { 0.98 },
        );
        if focused {
            list.rounded_border(inner, radius, p.accent);
        } else {
            list.rounded_border(
                inner,
                radius,
                theme::mix(p.foreground, p.border, if dark { 0.14 } else { 0.06 }),
            );
        }
    } else if hovered {
        list.rounded_rect_alpha(inner, radius, p.foreground, if dark { 0.09 } else { 0.055 });
    }
    if focused && !selected {
        list.rounded_border(inner, radius, p.accent);
    }
    let fg = if selected {
        p.accent_text()
    } else if hovered {
        p.foreground
    } else {
        p.muted
    };
    if let Some(icon) = icon {
        if rect.width() >= 68.0 {
            let text_w = text::measure(label, style).min((rect.width() - 28.0).max(1.0));
            let total_w = 18.0 + text_w;
            let start_x = rect.left + ((rect.width() - total_w) * 0.5).max(4.0);
            list.icon_centered(
                Rect::from_size(start_x, rect.top + (rect.height() - 16.0) * 0.5, 15.0, 16.0),
                icon,
                13.0,
                if selected { p.accent } else { fg },
            );
            list.text(
                Rect::new(start_x + 18.0, rect.top, rect.right - 4.0, rect.bottom),
                text::ellipsize(label, style, (rect.right - start_x - 22.0).max(1.0)),
                style,
                fg,
            );
            return;
        }
    }
    list.text_aligned(
        rect,
        text::ellipsize(label, style, (rect.width() - 8.0).max(1.0)),
        style,
        fg,
        Align::Center,
    );
}

/// 页面级分段标签项（默认使用 `TextStyle::Label` 字号）。
pub fn segmented_tab(
    list: &mut DrawList,
    rect: Rect,
    label: &str,
    selected: bool,
    hovered: bool,
    p: &Palette,
) {
    segmented_item(
        list,
        rect,
        None,
        label,
        selected,
        hovered,
        false,
        TextStyle::Label,
        p,
    );
}

/// 高对比度可编辑输入框底槽（带顶部内高光/微阴影与聚焦外发光环，绝不触发壁纸镂空）。
pub fn input_well(list: &mut DrawList, rect: Rect, focused: bool, hovered: bool, p: &Palette) {
    if rect.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    let bg = if dark {
        theme::mix(0x000000, p.surface, 0.35)
    } else {
        0xffffff
    };
    list.rounded_rect_alpha(rect, CONTROL_RADIUS, bg, if dark { 0.88 } else { 0.94 });
    if !focused && rect.height() >= 20.0 {
        let pad_x = (theme::effective_radius(CONTROL_RADIUS, rect) * 0.65).max(1.0);
        if rect.width() > pad_x * 2.0 + 4.0 {
            list.rounded_rect_alpha(
                Rect::new(
                    rect.left + pad_x,
                    rect.top + 1.0,
                    rect.right - pad_x,
                    (rect.top + 2.5).min(rect.bottom - 1.0),
                ),
                1.0,
                if dark { 0xffffff } else { 0x000000 },
                0.035,
            );
        }
    }
    let border = if focused {
        p.accent
    } else if hovered {
        theme::mix(p.accent, control_border_color(p, true), 0.45)
    } else {
        control_border_color(p, false)
    };
    list.rounded_border(rect, CONTROL_RADIUS, border);
    if focused {
        list.rounded_rect_alpha(
            rect.inset(Edges::xy(-2.0, -2.0)),
            CONTROL_RADIUS + 2.0,
            p.accent,
            if dark { 0.18 } else { 0.12 },
        );
        list.rounded_border(
            rect.inset(Edges::xy(-1.0, -1.0)),
            CONTROL_RADIUS + 1.0,
            theme::mix(p.accent, p.surface, 0.45),
        );
    }
}

/// 配合 `input_well` 使用的无底板 `FieldLook`，避免 `TextField` 自绘 `rounded_surface` 被壁纸系统替换。
pub fn bare_field_look(
    padding_left: f32,
    padding_right: f32,
    leading_icon: Option<Icon>,
) -> FieldLook {
    FieldLook {
        radius: CONTROL_RADIUS,
        background: None,
        border: None,
        focus_ring: None,
        padding_left,
        padding_right,
        leading_icon,
    }
}

/// 带左侧属性前缀铭牌与右侧单位的紧凑数值编辑框。
#[allow(clippy::too_many_arguments)]
pub fn prefixed_input(
    list: &mut DrawList,
    rect: Rect,
    prefix: &str,
    unit: &str,
    focused: bool,
    hovered: bool,
    p: &Palette,
) -> Rect {
    input_well(list, rect, focused, hovered, p);
    let cap_w = 24.0_f32.min((rect.width() * 0.30).max(16.0));
    let cap = Rect::new(
        rect.left + 1.0,
        rect.top + 1.0,
        rect.left + cap_w,
        rect.bottom - 1.0,
    );
    list.rounded_rect_alpha(
        cap,
        (CONTROL_RADIUS - 1.0).max(2.0),
        p.foreground,
        if theme::is_dark(p) { 0.10 } else { 0.055 },
    );
    list.vline(
        cap.right,
        rect.top + 4.0,
        rect.bottom - 4.0,
        theme::mix(p.foreground, p.border, 0.14),
    );
    list.text_aligned(
        cap,
        prefix,
        TextStyle::Caption,
        if focused { p.accent_text() } else { p.muted },
        Align::Center,
    );
    let unit_w = if rect.width() >= 86.0 {
        (text::measure(unit, TextStyle::Tiny) + 8.0).min(28.0)
    } else {
        0.0
    };
    if unit_w > 0.0 {
        list.text_aligned(
            Rect::new(
                rect.right - unit_w - 3.0,
                rect.top,
                rect.right - 5.0,
                rect.bottom,
            ),
            unit,
            TextStyle::Tiny,
            p.muted,
            Align::Trailing,
        );
    }
    Rect::new(
        cap.right + 5.0,
        rect.top + 2.0,
        (rect.right - unit_w - 5.0).max(cap.right + 6.0),
        rect.bottom - 2.0,
    )
}

#[allow(clippy::too_many_arguments)]
fn paint_styled_button(
    list: &mut DrawList,
    rect: Rect,
    icon: Option<Icon>,
    label: &str,
    tone: ButtonTone,
    style: TextStyle,
    hovered: bool,
    focused: bool,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    let icon_only = label.is_empty();
    let (fill, alpha, border, fg) = match tone {
        ButtonTone::SolidAccent => (
            if hovered {
                theme::mix(0xffffff, p.accent, 0.10)
            } else {
                p.accent
            },
            if hovered { 1.0 } else { 0.96 },
            theme::mix(0x000000, p.accent, 0.14),
            on_accent_color(p),
        ),
        ButtonTone::Primary => (
            theme::mix(
                p.accent,
                if dark { p.surface_elevated } else { 0xffffff },
                if hovered { 0.26 } else { 0.16 },
            ),
            if dark { 0.92 } else { 0.96 },
            if hovered || focused {
                p.accent
            } else {
                theme::mix(p.accent, p.border, 0.68)
            },
            p.accent_text(),
        ),
        ButtonTone::AccentSoft => (
            theme::mix(
                p.accent,
                if dark { p.surface_elevated } else { 0xffffff },
                if hovered { 0.22 } else { 0.13 },
            ),
            if dark { 0.90 } else { 0.94 },
            if hovered || focused {
                p.accent
            } else {
                theme::mix(p.accent, p.border, 0.50)
            },
            p.accent_text(),
        ),
        ButtonTone::DangerSoft => (
            if hovered {
                theme::mix(
                    p.danger,
                    if dark { p.surface_elevated } else { 0xffffff },
                    0.20,
                )
            } else if icon_only {
                if dark {
                    p.surface_elevated
                } else {
                    0xffffff
                }
            } else {
                theme::mix(
                    p.danger,
                    if dark { p.surface_elevated } else { 0xffffff },
                    0.10,
                )
            },
            if dark { 0.90 } else { 0.94 },
            if hovered || focused {
                p.danger
            } else if icon_only {
                control_border_color(p, false)
            } else {
                theme::mix(p.danger, p.border, 0.50)
            },
            if hovered || !icon_only {
                p.danger
            } else {
                theme::mix(p.danger, p.muted, 0.45)
            },
        ),
        ButtonTone::Secondary => (
            if hovered {
                theme::mix(
                    p.foreground,
                    if dark { p.surface_elevated } else { 0xffffff },
                    0.06,
                )
            } else if dark {
                p.surface_elevated
            } else {
                0xffffff
            },
            if dark { 0.84 } else { 0.92 },
            if focused {
                theme::mix(p.accent, p.border, 0.65)
            } else {
                control_border_color(p, hovered)
            },
            p.foreground,
        ),
        ButtonTone::Muted => (
            if dark { p.surface_elevated } else { 0xffffff },
            if dark { 0.44 } else { 0.52 },
            theme::mix(p.border, p.surface, 0.40),
            theme::mix(p.muted, p.surface, 0.35),
        ),
    };
    if matches!(tone, ButtonTone::SolidAccent | ButtonTone::Primary) {
        list.elevation(rect, CONTROL_RADIUS, Elevation::Card, p);
    }
    if focused && !matches!(tone, ButtonTone::Muted) {
        let focus_tint = if matches!(tone, ButtonTone::DangerSoft) {
            p.danger
        } else {
            p.accent
        };
        list.rounded_rect_alpha(
            rect.inset(Edges::xy(-2.0, -2.0)),
            CONTROL_RADIUS + 2.0,
            focus_tint,
            if dark { 0.20 } else { 0.13 },
        );
    }
    list.rounded_rect_alpha(rect, CONTROL_RADIUS, fill, alpha);
    if matches!(tone, ButtonTone::SolidAccent) && rect.height() >= 22.0 {
        let pad_x = (theme::effective_radius(CONTROL_RADIUS, rect) * 0.65).max(1.0);
        if rect.width() > pad_x * 2.0 + 4.0 {
            list.rounded_rect_alpha(
                Rect::new(
                    rect.left + pad_x,
                    rect.top + 1.0,
                    rect.right - pad_x,
                    rect.top + 2.5,
                ),
                1.0,
                0xffffff,
                0.18,
            );
        }
    }
    list.rounded_border(rect, CONTROL_RADIUS, border);

    if label.is_empty() {
        if let Some(icon) = icon {
            let icon_sz = if style == TextStyle::Label {
                16.0
            } else {
                15.0
            };
            list.icon_centered(
                rect,
                icon,
                icon_sz,
                if matches!(tone, ButtonTone::Secondary) && !hovered {
                    theme::mix(p.foreground, p.muted, 0.55)
                } else {
                    fg
                },
            );
        }
        return;
    }

    let is_label = style == TextStyle::Label;
    let icon_advance = if is_label { 19.0 } else { 17.0 };
    let icon_sz = if is_label { 15.0 } else { 13.0 };
    if let Some(icon) = icon {
        if rect.width() >= 52.0 {
            let text_w =
                text::measure(label, style).min((rect.width() - icon_advance - 11.0).max(1.0));
            let total_w = icon_advance + text_w;
            let start_x = rect.left + ((rect.width() - total_w) * 0.5).max(6.0);
            list.icon_centered(
                Rect::from_size(start_x, rect.top + (rect.height() - 16.0) * 0.5, 15.0, 16.0),
                icon,
                icon_sz,
                fg,
            );
            list.text(
                Rect::new(
                    start_x + icon_advance,
                    rect.top,
                    rect.right - 5.0,
                    rect.bottom,
                ),
                text::ellipsize(
                    label,
                    style,
                    (rect.right - start_x - icon_advance - 5.0).max(1.0),
                ),
                style,
                fg,
            );
        } else {
            list.icon_centered(rect, icon, icon_sz, fg);
        }
    } else {
        list.text_aligned(
            rect,
            text::ellipsize(label, style, (rect.width() - 10.0).max(1.0)),
            style,
            fg,
            Align::Center,
        );
    }
}

/// 紧凑实体按钮（`TextStyle::Caption`，用于检查器、行内操作胶囊与紧凑工具条）。
#[allow(clippy::too_many_arguments)]
pub fn button(
    list: &mut DrawList,
    rect: Rect,
    icon: Option<Icon>,
    label: &str,
    tone: ButtonTone,
    hovered: bool,
    focused: bool,
    p: &Palette,
) {
    paint_styled_button(
        list,
        rect,
        icon,
        label,
        tone,
        TextStyle::Caption,
        hovered,
        focused,
        p,
    );
}

/// 页面级实体按钮（`TextStyle::Label`，用于首页、收件箱、模板中心、市场与 Agent 配置页头部/卡片主按钮）。
#[allow(clippy::too_many_arguments)]
pub fn page_button(
    list: &mut DrawList,
    rect: Rect,
    icon: Option<Icon>,
    label: &str,
    tone: ButtonTone,
    hovered: bool,
    focused: bool,
    p: &Palette,
) {
    paint_styled_button(
        list,
        rect,
        icon,
        label,
        tone,
        TextStyle::Label,
        hovered,
        focused,
        p,
    );
}

/// 防壁纸穿透的强调色复选框（勾选态使用 `p.accent` + `on_accent_color`，未勾选态为半透明抗穿透方框）。
pub fn accent_checkbox(list: &mut DrawList, rect: Rect, checked: bool, hovered: bool, p: &Palette) {
    if rect.is_empty() {
        return;
    }
    let radius = 4.0_f32.min(rect.height() * 0.3);
    if checked {
        list.rounded_rect_alpha(rect, radius, p.accent, 0.98);
        list.rounded_border(rect, radius, theme::mix(0x000000, p.accent, 0.14));
        list.icon_centered(
            rect,
            Icon::CHECK,
            (rect.height() - 5.0).clamp(9.0, 13.0),
            on_accent_color(p),
        );
    } else {
        let dark = theme::is_dark(p);
        list.rounded_rect_alpha(
            rect,
            radius,
            if dark { 0x000000 } else { 0xffffff },
            if dark { 0.28 } else { 0.88 },
        );
        list.rounded_border(
            rect,
            radius,
            if hovered {
                p.accent
            } else {
                control_border_color(p, false)
            },
        );
    }
}

/// 水平调节滑块（轨道 + 默认刻度 + 强调色填充 + 抗锯齿圆形手柄）。
#[allow(clippy::too_many_arguments)]
pub fn setting_slider(
    list: &mut DrawList,
    rect: Rect,
    value: f32,
    min: f32,
    max: f32,
    default_val: Option<f32>,
    hovered: bool,
    p: &Palette,
) {
    if rect.width() < 24.0 || rect.height() < 12.0 || max <= min {
        return;
    }
    let dark = theme::is_dark(p);
    let pad_x = 8.0;
    let track_l = rect.left + pad_x;
    let track_r = (rect.right - pad_x).max(track_l + 4.0);
    let track_w = track_r - track_l;
    let cy = (rect.top + rect.bottom) * 0.5;
    let track = Rect::new(track_l, cy - 2.0, track_r, cy + 2.0);
    list.rounded_rect_alpha(track, 2.0, p.foreground, if dark { 0.24 } else { 0.14 });
    if let Some(def) = default_val {
        let dt = ((def - min) / (max - min)).clamp(0.0, 1.0);
        let dx = track_l + track_w * dt;
        list.rounded_rect_alpha(
            Rect::new(dx - 1.0, cy + 5.0, dx + 1.0, cy + 9.0),
            1.0,
            p.muted,
            0.55,
        );
    }
    let t = ((value - min) / (max - min)).clamp(0.0, 1.0);
    let knob_x = track_l + track_w * t;
    if knob_x > track_l + 1.0 {
        list.rounded_rect(
            Rect::new(track_l, track.top, knob_x, track.bottom),
            2.0,
            p.accent,
        );
    }
    let ring = if hovered {
        p.accent
    } else {
        control_border_color(p, false)
    };
    list.circle(
        knob_x,
        cy + 0.8,
        7.6,
        theme::mix(0x000000, p.background, if dark { 0.35 } else { 0.10 }),
    );
    list.circle(knob_x, cy, 7.2, ring);
    list.circle(knob_x, cy, 6.0, 0xffffff);
    if hovered {
        list.circle(knob_x, cy, 2.2, p.accent);
    }
}

#[cfg(test)]
mod tests;

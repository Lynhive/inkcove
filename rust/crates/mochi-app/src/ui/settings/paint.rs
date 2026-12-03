//! 绘制设置页的分组卡片、说明文字和设置控件。

use mochi_core::app_settings::{self, SettingDescriptor, SettingValue, SettingValueType};

use crate::ui::draw::{Align, DrawList, TextStyle};
use crate::ui::icons::Icon;
use crate::ui::layout::{Edges, Rect};
use crate::ui::surfaces;
use crate::ui::text::{self, Emphasis};
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::{FieldLook, TextField};

use super::{
    close_rect, content_column, custom_section_head_height, description_lines,
    descriptor_group_head_height, descriptor_index, is_action_summary_setting,
    is_font_family_setting, large_title_height, matching_descriptors, matching_descriptors_for,
    reset_rect, row_height_for, setting_label_height, shortcut_section_head_height, tab_label,
    value_label, ContentLayout, ContentModel, EditingField, NavHit, NavLayout,
    BACKGROUND_PANEL_BOTTOM_GAP, BACKGROUND_PANEL_HEIGHT, BACKGROUND_PANEL_TOP_GAP,
    CUSTOMIZATION_SECTIONS, CUSTOM_SECTION_GAP, EDITOR_SHORTCUTS, EMPTY_SECTION_H,
    GLOBAL_SHORTCUTS, SECTION_GAP, TABS, UPDATE_CARD_H,
};

fn control_border(p: &Palette, hovered: bool) -> u32 {
    surfaces::control_border_color(p, hovered)
}

fn divider_color(p: &Palette) -> u32 {
    p.border
}

pub(super) fn section_card(list: &mut DrawList, rect: Rect, _radius: f32, p: &Palette) {
    surfaces::solid_card(list, rect, surfaces::SECTION_RADIUS, p);
}

fn bare_field_look(pad_x: f32) -> FieldLook {
    surfaces::bare_field_look(pad_x, pad_x, None)
}

fn paint_input_box(list: &mut DrawList, rect: Rect, focused: bool, hovered: bool, p: &Palette) {
    surfaces::input_well(list, rect, focused, hovered, p);
}

fn paint_pill_button(
    list: &mut DrawList,
    rect: Rect,
    icon: Option<Icon>,
    label: &str,
    accent: bool,
    hovered: bool,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    let (fill, border, fg) = if accent {
        (
            if hovered {
                theme::mix(p.accent, p.surface, 0.16)
            } else {
                p.selection_background()
            },
            if hovered {
                p.accent
            } else {
                p.selection_border()
            },
            p.accent_text(),
        )
    } else {
        (
            if hovered {
                p.hover_background()
            } else {
                p.surface
            },
            control_border(p, hovered),
            p.foreground,
        )
    };
    list.rounded_rect(rect, theme::RADIUS_CONTROL, fill);
    list.rounded_border(rect, theme::RADIUS_CONTROL, border);
    match (icon, !label.is_empty()) {
        (Some(ic), false) => list.icon_centered(rect, ic, 14.0, fg),
        (None, true) => list.text_aligned(
            Rect::new(rect.left + 8.0, rect.top, rect.right - 8.0, rect.bottom),
            text::ellipsize(label, TextStyle::Label, (rect.width() - 16.0).max(1.0)),
            TextStyle::Label,
            fg,
            Align::Center,
        ),
        (Some(ic), true) => {
            let text_str = text::ellipsize(label, TextStyle::Label, (rect.width() - 36.0).max(1.0));
            let total_w = 15.0 + 6.0 + text::measure(&text_str, TextStyle::Label);
            let start_x = (rect.left + (rect.width() - total_w) * 0.5).max(rect.left + 8.0);
            list.icon_centered(
                Rect::new(start_x, rect.top, start_x + 15.0, rect.bottom),
                ic,
                14.0,
                fg,
            );
            list.text(
                Rect::new(
                    start_x + 21.0,
                    rect.top,
                    (rect.right - 6.0).max(start_x + 22.0),
                    rect.bottom,
                ),
                text_str,
                TextStyle::Label,
                fg,
            );
        }
        (None, false) => {}
    }
}

/// 渲染右上角模态关闭按钮（含悬停态）。
pub fn paint_close_button(
    list: &mut DrawList,
    modal: Rect,
    pointer: Option<(f32, f32)>,
    p: &Palette,
) {
    let rect = close_rect(modal);
    let hovered = pointer.is_some_and(|(x, y)| rect.contains(x, y));
    if hovered {
        list.rounded_rect(rect, theme::RADIUS_CONTROL, p.hover_background());
    }
    list.icon_centered(
        rect,
        Icon::X,
        17.0,
        if hovered { p.foreground } else { p.muted },
    );
}

/// 为子页面（AI 配置、云同步、插件）绘制与主设置页一致的 60px 顶栏。
pub fn paint_subpage_header(list: &mut DrawList, content: Rect, title: &str, p: &Palette) -> Rect {
    let header_bottom = (content.top + super::HEADER_H).min(content.bottom);
    let head = Rect::new(content.left, content.top, content.right, header_bottom);
    list.push_clip(head);
    list.rounded_rect(
        Rect::new(head.left - 48.0, head.top, head.right, head.bottom + 48.0),
        theme::RADIUS_DIALOG,
        p.surface_elevated,
    );
    let (x0, _) = content_column(content);
    list.text_run(
        Rect::new(
            x0,
            head.top + 16.0,
            (close_rect(content).left - 12.0).max(x0 + 1.0),
            head.top + 16.0 + large_title_height(),
        ),
        title,
        TextStyle::Large,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    list.hline(head.left, head.right, head.bottom - 1.0, divider_color(p));
    list.pop_clip();
    Rect::new(content.left, header_bottom, content.right, content.bottom)
}

/// 统一绘制顶部搜索框（含搜索图标、聚焦光环与一键清空按钮）。
pub fn paint_search_bar(
    list: &mut DrawList,
    lay: &ContentLayout,
    search: &TextField,
    focused: bool,
    pointer: Option<(f32, f32)>,
    p: &Palette,
) {
    let rect = lay.search_rect;
    if rect.is_empty() {
        return;
    }
    let hovered = pointer.is_some_and(|(x, y)| rect.contains(x, y));
    paint_input_box(list, rect, focused, hovered, p);
    list.icon_centered(
        Rect::new(rect.left + 8.0, rect.top, rect.left + 28.0, rect.bottom),
        Icon::SEARCH,
        14.0,
        if focused { p.accent } else { p.muted },
    );
    let right_limit = if !lay.search_clear_rect.is_empty() && !search.text().is_empty() {
        lay.search_clear_rect.left - 2.0
    } else {
        rect.right - 8.0
    };
    let field_rect = Rect::new(
        (rect.left + 28.0).min(right_limit),
        rect.top,
        right_limit.max(rect.left + 29.0),
        rect.bottom,
    );
    let mut clone = search.clone();
    clone.paint(list, field_rect, focused, p, bare_field_look(4.0));

    if !lay.search_clear_rect.is_empty() && !search.text().is_empty() {
        let clear = lay.search_clear_rect;
        let clear_hover = pointer.is_some_and(|(x, y)| clear.contains(x, y));
        if clear_hover {
            list.rounded_rect(clear, theme::RADIUS_CONTROL, p.hover_background());
        }
        list.icon_centered(
            clear,
            Icon::X,
            13.0,
            if clear_hover { p.foreground } else { p.muted },
        );
    }
}

pub fn paint_nav(
    list: &mut DrawList,
    area: Rect,
    lay: &NavLayout,
    active_tab: &str,
    active_section: &str,
    pointer: Option<(f32, f32)>,
    p: &Palette,
) {
    let expanded = lay
        .entries
        .iter()
        .any(|(_, hit)| matches!(hit, NavHit::Section(_)));
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    list.rounded_rect(
        Rect::new(area.left, area.top, area.right + 48.0, area.bottom),
        theme::RADIUS_DIALOG,
        p.surface_muted,
    );
    list.border_right(area, divider_color(p));

    // 侧栏顶部标题栏（与右侧 60px 顶栏水平对齐）
    let badge = Rect::from_size(area.left + 14.0, area.top + 16.0, 28.0, 28.0);
    list.rounded_rect(badge, theme::RADIUS_CONTROL, p.selection_background());
    list.rounded_border(badge, theme::RADIUS_CONTROL, p.selection_border());
    list.icon_centered(badge, Icon::SETTINGS, 15.0, p.accent_text());
    list.text_run(
        Rect::new(
            badge.right + 10.0,
            area.top + 16.0,
            (area.right - 12.0).max(badge.right + 11.0),
            area.top + 44.0,
        ),
        mochi_i18n::text("settings.title"),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    list.hline(
        area.left,
        area.right,
        area.top + super::HEADER_H - 1.0,
        divider_color(p),
    );

    list.push_clip(lay.scroll_area);
    // 为展开的「自定义设置」子菜单绘制左侧垂直引导线。
    if expanded {
        if let (Some(first_sec), Some(last_sec)) = (
            lay.entries
                .iter()
                .find_map(|(r, h)| matches!(h, NavHit::Section(_)).then_some(*r)),
            lay.entries
                .iter()
                .rev()
                .find_map(|(r, h)| matches!(h, NavHit::Section(_)).then_some(*r)),
        ) {
            let rail_x = area.left + 24.0;
            list.vline(
                rail_x,
                first_sec.top + 4.0,
                (last_sec.bottom - 4.0).max(first_sec.top + 5.0),
                divider_color(p),
            );
        }
    }

    for (r, hit) in &lay.entries {
        match hit {
            NavHit::Tab(i) => {
                let (id, label_key, icon) = TABS[*i];
                let label = mochi_i18n::text(label_key);
                let active = id == active_tab;
                let toggle = Rect::new(r.right - 30.0, r.top, r.right, r.bottom);
                let toggle_hover = id == "customization"
                    && pointer.is_some_and(|(x, y)| {
                        lay.scroll_area.contains(x, y) && toggle.contains(x, y)
                    });
                let row_hover = pointer
                    .is_some_and(|(x, y)| lay.scroll_area.contains(x, y) && r.contains(x, y))
                    && !toggle_hover;

                if active {
                    list.rounded_rect(*r, theme::RADIUS_CONTROL, p.selection_background());
                    list.rounded_border(*r, theme::RADIUS_CONTROL, p.selection_border());
                    list.rounded_rect(
                        Rect::new(r.left + 3.0, r.top + 8.0, r.left + 6.0, r.bottom - 8.0),
                        1.5,
                        p.accent,
                    );
                } else if row_hover {
                    list.rounded_rect(*r, theme::RADIUS_CONTROL, p.hover_background());
                }

                let icon_color = if active {
                    p.accent_text()
                } else if row_hover {
                    p.foreground
                } else {
                    p.muted
                };
                let text_color = if active || row_hover {
                    p.foreground
                } else {
                    theme::mix(p.foreground, p.muted, 0.35)
                };
                list.icon_centered(
                    Rect::new(r.left + 11.0, r.top, r.left + 27.0, r.bottom),
                    icon,
                    16.0,
                    icon_color,
                );
                let label_right = if id == "customization" {
                    r.right - 28.0
                } else {
                    r.right - 10.0
                };
                list.text_run(
                    Rect::new(
                        r.left + 35.0,
                        r.top,
                        label_right.max(r.left + 36.0),
                        r.bottom,
                    ),
                    text::ellipsize(
                        label,
                        TextStyle::Label,
                        (label_right - r.left - 35.0).max(1.0),
                    ),
                    TextStyle::Label,
                    text_color,
                    Align::Leading,
                    if active {
                        Emphasis::Bold
                    } else {
                        Emphasis::None
                    },
                );
                if id == "customization" {
                    if toggle_hover {
                        list.rounded_rect(
                            Rect::new(
                                toggle.left + 3.0,
                                r.top + 4.0,
                                toggle.right - 3.0,
                                r.bottom - 4.0,
                            ),
                            theme::RADIUS_CONTROL,
                            p.hover_background(),
                        );
                    }
                    let chevron = if expanded {
                        Icon::CHEVRON_DOWN
                    } else {
                        Icon::CHEVRON_RIGHT
                    };
                    list.icon_centered(
                        Rect::new(r.right - 23.0, r.top, r.right - 7.0, r.bottom),
                        chevron,
                        14.0,
                        if toggle_hover || active {
                            p.foreground
                        } else {
                            p.muted
                        },
                    );
                }
            }
            NavHit::Section(si) => {
                let (id, label_key) = CUSTOMIZATION_SECTIONS[*si];
                let label = mochi_i18n::text(label_key);
                let active = active_tab == "customization" && id == active_section;
                let hovered = pointer
                    .is_some_and(|(x, y)| lay.scroll_area.contains(x, y) && r.contains(x, y));
                let item_rect = Rect::new(r.left + 18.0, r.top, r.right, r.bottom);
                if active {
                    list.rounded_rect(item_rect, theme::RADIUS_CONTROL, p.selection_background());
                    list.rect(
                        Rect::new(
                            area.left + 23.0,
                            r.top + 4.0,
                            area.left + 26.0,
                            r.bottom - 4.0,
                        ),
                        p.accent,
                    );
                } else if hovered {
                    list.rounded_rect(item_rect, theme::RADIUS_CONTROL, p.hover_background());
                }
                let color = if active {
                    p.accent_text()
                } else if hovered {
                    p.foreground
                } else {
                    p.muted
                };
                list.text_run(
                    Rect::new(item_rect.left + 12.0, r.top, r.right - 8.0, r.bottom),
                    text::ellipsize(
                        label,
                        TextStyle::Caption,
                        (r.right - item_rect.left - 20.0).max(1.0),
                    ),
                    TextStyle::Caption,
                    color,
                    Align::Leading,
                    if active {
                        Emphasis::Bold
                    } else {
                        Emphasis::None
                    },
                );
            }
            NavHit::ToggleCustomization | NavHit::Scrollbar => {}
        }
    }
    list.pop_clip();
    if let Some(bar) = lay.scrollbar.filter(|bar| {
        crate::ui::settings_values::boolean("scrollbar.alwaysVisible", false)
            || pointer.is_some_and(|(x, y)| bar.hotzone.contains(x, y))
    }) {
        list.push_clip(bar.hotzone);
        list.rect_alpha(bar.track, p.foreground, 0.06);
        list.rect_alpha(
            bar.thumb,
            crate::ui::settings_values::color("scrollbar.color", p.foreground),
            crate::ui::settings_values::number("scrollbar.opacity", 38.0) / 100.0,
        );
        list.pop_clip();
    }
    list.pop_clip();
}

pub fn paint_content(
    list: &mut DrawList,
    area: Rect,
    lay: &ContentLayout,
    model: &ContentModel,
    scroll: f32,
    p: &Palette,
) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    list.rounded_rect(
        Rect::new(area.left - 48.0, area.top, area.right, area.bottom),
        theme::RADIUS_DIALOG,
        p.surface,
    );

    let head = Rect::new(area.left, area.top, area.right, lay.body.top);
    list.push_clip(head);
    list.rounded_rect(
        Rect::new(head.left - 48.0, head.top, head.right, head.bottom + 48.0),
        theme::RADIUS_DIALOG,
        p.surface_elevated,
    );
    list.pop_clip();
    let (x0, x1) = content_column(lay.body);
    let title_right = if lay.search_rect.is_empty() || lay.search_rect.top >= area.top + 60.0 {
        close_rect(area).left - 12.0
    } else {
        lay.search_rect.left - 16.0
    };
    let searching = !model.query.trim().is_empty();
    let header_title = if !searching {
        if model.tab == "ai" && model.section == Some("agent-logs") {
            mochi_i18n::text("settings.categories.external-agent-logs")
        } else {
            tab_label(model.tab)
        }
    } else {
        mochi_i18n::text("settings.search.results")
    };
    list.text(
        Rect::new(
            x0,
            head.top + 16.0,
            title_right.max(x0 + 1.0),
            head.top + 16.0 + large_title_height(),
        ),
        header_title,
        TextStyle::Large,
        p.foreground,
    );
    if searching {
        let count: usize = matching_descriptors(model.query)
            .iter()
            .map(|(_, items)| items.len())
            .sum();
        let title_w = text::measure(header_title, TextStyle::Large);
        let badge_left = (x0 + title_w + 12.0).min(title_right);
        if title_right - badge_left >= 60.0 {
            let summary = mochi_i18n::message(
                "settings.search.matchCount",
                &[("count", count.to_string())],
            );
            list.text(
                Rect::new(badge_left, head.top + 20.0, title_right, head.top + 42.0),
                text::ellipsize(
                    &summary,
                    TextStyle::Caption,
                    (title_right - badge_left).max(1.0),
                ),
                TextStyle::Caption,
                p.muted,
            );
        }
    }
    list.hline(head.left, head.right, head.bottom - 1.0, divider_color(p));

    let body = lay.body;
    list.push_clip(body);
    let mut y = body.top + 24.0 - scroll;

    if searching {
        let groups = matching_descriptors(model.query);
        if groups.is_empty() {
            let empty_card = Rect::new(x0, y + 8.0, x1, y + 104.0);
            section_card(list, empty_card, 0.0, p);
            let ic = Rect::from_size(
                (empty_card.left + empty_card.right) * 0.5 - 16.0,
                empty_card.top + 18.0,
                32.0,
                32.0,
            );
            list.rounded_rect(ic, theme::RADIUS_CONTROL, p.surface_muted);
            list.icon_centered(ic, Icon::SEARCH, 16.0, p.muted);
            list.text_aligned(
                Rect::new(
                    empty_card.left + 16.0,
                    empty_card.top + 56.0,
                    empty_card.right - 16.0,
                    empty_card.bottom - 14.0,
                ),
                mochi_i18n::text("settings.search.noMatches"),
                TextStyle::Label,
                p.muted,
                Align::Center,
            );
        } else {
            paint_descriptor_groups(list, x0, x1, y, &groups, lay, model, false, p);
        }
    } else {
        match model.tab {
            "web-clipper" if mochi_core::distribution::is_store() => {
                let card = Rect::new(x0, y, x1, y + 88.0);
                section_card(list, card, 12.0, p);
                list.text_run(
                    Rect::new(x0 + 18.0, y + 16.0, x1 - 18.0, y + 40.0),
                    mochi_i18n::text("settings.store.webClipper.unsupported"),
                    TextStyle::Label,
                    p.foreground,
                    Align::Leading,
                    Emphasis::Bold,
                );
                list.text(
                    Rect::new(x0 + 18.0, y + 44.0, x1 - 18.0, y + 72.0),
                    mochi_i18n::text("settings.store.webClipper.unchanged"),
                    TextStyle::Caption,
                    p.muted,
                );
            }
            "shortcuts" => {
                let keys = GLOBAL_SHORTCUTS
                    .iter()
                    .map(|(key, description, category)| {
                        (
                            crate::ui::shortcuts::binding(key),
                            mochi_i18n::text(description),
                            mochi_i18n::text(category),
                        )
                    })
                    .collect::<Vec<_>>();
                y = paint_shortcut_section(
                    list,
                    x0,
                    x1,
                    y,
                    mochi_i18n::text("settings.shortcuts.globalTitle"),
                    keys.iter()
                        .enumerate()
                        .map(|(idx, (k, d, c))| (k.as_str(), *d, Some(*c), Some(idx))),
                    lay,
                    model.pointer,
                    p,
                );
                y += SECTION_GAP;
                paint_shortcut_section(
                    list,
                    x0,
                    x1,
                    y,
                    mochi_i18n::text("settings.shortcuts.editorTitle"),
                    EDITOR_SHORTCUTS
                        .iter()
                        .map(|(k, key)| (*k, mochi_i18n::text(key), None, None)),
                    lay,
                    model.pointer,
                    p,
                );
            }
            "plugins" => {
                list.text(
                    Rect::new(x0, y, x1, y + large_title_height()),
                    mochi_i18n::text("settings.tabs.plugins"),
                    TextStyle::Large,
                    p.foreground,
                );
            }
            _ => {
                if model.tab == "customization" {
                    let mut shown_sections = 0usize;
                    for (section_id, section_label) in CUSTOMIZATION_SECTIONS {
                        let groups = matching_descriptors_for(
                            "customization",
                            Some(section_id),
                            model.query,
                        );
                        if !model.query.trim().is_empty() && groups.is_empty() {
                            continue;
                        }
                        if shown_sections > 0 {
                            y += CUSTOM_SECTION_GAP;
                        }
                        shown_sections += 1;
                        let bar = Rect::new(x0, y + 5.0, x0 + 3.0, y + large_title_height() - 5.0);
                        list.rounded_rect(bar, 1.5, p.accent);
                        list.text_run(
                            Rect::new(x0 + 10.0, y, x1, y + large_title_height()),
                            mochi_i18n::text(section_label),
                            TextStyle::Large,
                            p.foreground,
                            Align::Leading,
                            Emphasis::Bold,
                        );
                        if *section_id == "area-backgrounds" {
                            paint_background_panel(list, lay, model, p);
                        }
                        y += custom_section_head_height();
                        if *section_id == "area-backgrounds" {
                            y += BACKGROUND_PANEL_TOP_GAP
                                + BACKGROUND_PANEL_HEIGHT
                                + BACKGROUND_PANEL_BOTTOM_GAP;
                        }

                        if *section_id == "navigation" && model.query.trim().is_empty() {
                            crate::ui::navigation_preferences::paint(list, &lay.navigation, p);
                            y += crate::ui::navigation_preferences::height();
                        }
                        let custom_panel = *section_id == "context-menus";
                        if custom_panel && model.query.trim().is_empty() {
                            crate::ui::context_menu_preferences::paint(list, &lay.context_menus, p);
                            y += crate::ui::context_menu_preferences::height();
                        }
                        if groups.is_empty() && !custom_panel {
                            list.text(
                                Rect::new(x0 + 16.0, y, x1 - 16.0, y + 32.0),
                                mochi_i18n::text("settings.sections.empty"),
                                TextStyle::Label,
                                p.muted,
                            );
                            y += EMPTY_SECTION_H;
                        } else {
                            y = paint_descriptor_groups(
                                list, x0, x1, y, &groups, lay, model, true, p,
                            );
                        }
                        y += 24.0;
                    }
                } else {
                    let groups = matching_descriptors_for(model.tab, model.section, model.query);
                    if groups.is_empty() && !model.query.trim().is_empty() {
                        list.text(
                            Rect::new(x0, y + 12.0, x1, y + 36.0),
                            mochi_i18n::text("settings.search.noMatches"),
                            TextStyle::Label,
                            p.muted,
                        );
                    } else {
                        if model.tab == "general" {
                            paint_update_card(
                                list,
                                x0,
                                x1,
                                y,
                                lay.update_check_rect,
                                model.pointer,
                                p,
                            );
                            y += UPDATE_CARD_H + SECTION_GAP;
                            if model.query.trim().is_empty()
                                && !mochi_core::distribution::is_store()
                            {
                                paint_shell_integration_card(
                                    list,
                                    x0,
                                    x1,
                                    y,
                                    lay.shell_menu_rect,
                                    lay.default_apps_rect,
                                    model.pointer,
                                    p,
                                );
                                y += UPDATE_CARD_H + SECTION_GAP;
                            }
                        } else if model.tab == "web-clipper"
                            && model.query.trim().is_empty()
                            && !mochi_core::distribution::is_store()
                        {
                            paint_web_clipper_extension_card(
                                list,
                                x0,
                                x1,
                                y,
                                lay.clipper_ext_folder_rect,
                                model.pointer,
                                p,
                            );
                            y += UPDATE_CARD_H + SECTION_GAP;
                        }
                        paint_descriptor_groups(list, x0, x1, y, &groups, lay, model, false, p);
                    }
                }
            }
        }
    }
    if !lay.scrollbar_track.is_empty() {
        let bar_hovered = model
            .pointer
            .is_some_and(|(px, py)| lay.scrollbar_hotzone().contains(px, py));
        list.rect_alpha(
            lay.scrollbar_track,
            p.foreground,
            if bar_hovered { 0.10 } else { 0.06 },
        );
        list.rect_alpha(
            lay.scrollbar_thumb,
            if bar_hovered { p.foreground } else { p.muted },
            if bar_hovered { 0.72 } else { 0.55 },
        );
    }
    list.pop_clip();
    list.pop_clip();
}

mod integration_cards;
use integration_cards::*;
fn paint_background_panel(
    list: &mut DrawList,
    lay: &ContentLayout,
    model: &ContentModel,
    p: &Palette,
) {
    let panel = lay.background_panel;
    if panel.is_empty() {
        return;
    }
    section_card(list, panel, 12.0, p);

    let Some(descriptor) = app_settings::descriptor("background.enabled") else {
        return;
    };
    let Some(control) = lay.control_rect(descriptor_index(descriptor)) else {
        return;
    };
    let reset = reset_rect(control);
    let value = (model.read)(descriptor);
    let modified = value != descriptor.default_value;
    let text_right =
        (if modified { reset.left } else { control.left } - 12.0).max(panel.left + 16.0);
    list.text_run(
        Rect::new(
            panel.left + 18.0,
            panel.top + 12.0,
            text_right,
            panel.top + 34.0,
        ),
        text::ellipsize(
            app_settings::label(descriptor),
            TextStyle::Label,
            (text_right - panel.left - 18.0).max(0.0),
        ),
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    if let Some(desc) = app_settings::description(descriptor).filter(|s| !s.trim().is_empty()) {
        if panel.width() >= 420.0 {
            list.text(
                Rect::new(
                    panel.left + 18.0,
                    panel.top + 33.0,
                    text_right,
                    panel.top + 52.0,
                ),
                text::ellipsize(
                    desc,
                    TextStyle::Caption,
                    (text_right - panel.left - 18.0).max(1.0),
                ),
                TextStyle::Caption,
                p.muted,
            );
        }
    }
    if modified {
        let reset_hover = model
            .pointer
            .is_some_and(|(px, py)| lay.body.contains(px, py) && reset.contains(px, py));
        paint_reset_button(list, reset, reset_hover, p);
    }
    let ctrl_hover = model
        .pointer
        .is_some_and(|(px, py)| lay.body.contains(px, py) && control.contains(px, py));
    paint_control(list, control, descriptor, &value, None, ctrl_hover, p);
    for (idx, (rect, label)) in lay.background_buttons.iter().enumerate() {
        let hovered = model
            .pointer
            .is_some_and(|(px, py)| lay.body.contains(px, py) && rect.contains(px, py));
        let icon = if idx == 0 {
            Some(Icon::IMAGE)
        } else {
            Some(Icon::TRASH2)
        };
        paint_pill_button(
            list,
            *rect,
            icon,
            mochi_i18n::text(label),
            idx == 0,
            hovered,
            p,
        );
    }
}

fn paint_reset_button(list: &mut DrawList, reset: Rect, hovered: bool, p: &Palette) {
    let pill = Rect::from_size(
        (reset.left + reset.right) * 0.5 - 14.0,
        (reset.top + reset.bottom) * 0.5 - 13.0,
        28.0,
        26.0,
    );
    list.rounded_rect(
        pill,
        theme::RADIUS_CONTROL,
        if hovered {
            theme::mix(p.accent, p.surface, 0.18)
        } else {
            p.selection_background()
        },
    );
    list.rounded_border(
        pill,
        theme::RADIUS_CONTROL,
        if hovered {
            p.accent
        } else {
            p.selection_border()
        },
    );
    list.icon_centered(pill, Icon::ROTATE_CCW, 13.0, p.accent_text());
}

fn paint_descriptor_groups(
    list: &mut DrawList,
    x0: f32,
    x1: f32,
    mut y: f32,
    groups: &[(&'static str, Vec<&'static SettingDescriptor>)],
    lay: &ContentLayout,
    model: &ContentModel,
    in_customization: bool,
    p: &Palette,
) -> f32 {
    let card_w = (x1 - x0).max(1.0);
    let show_headers = !in_customization || groups.len() > 1;
    for (gi, (category, items)) in groups.iter().enumerate() {
        if gi > 0 {
            y += SECTION_GAP;
        }
        if show_headers {
            // 避免「通用」顶栏下再次重复大字号「通用」标题，改为更语义化的「基础偏好」。
            let raw_label = app_settings::category_label(category).unwrap_or(category);
            let group_title = if !in_customization
                && model.query.trim().is_empty()
                && model.tab == "general"
                && *category == "general"
            {
                mochi_i18n::text("settings.sections.basic")
            } else {
                raw_label
            };

            if in_customization {
                list.text_run(
                    Rect::new(
                        x0 + 2.0,
                        y + 2.0,
                        x1,
                        y + descriptor_group_head_height() - 4.0,
                    ),
                    group_title,
                    TextStyle::Label,
                    p.muted,
                    Align::Leading,
                    Emphasis::Bold,
                );
            } else {
                list.text_run(
                    Rect::new(x0 + 2.0, y, x1, y + large_title_height()),
                    group_title,
                    TextStyle::Large,
                    p.foreground,
                    Align::Leading,
                    Emphasis::Bold,
                );
            }
            y += descriptor_group_head_height();
        }

        let card_h: f32 = items
            .iter()
            .map(|d| row_height_for(d, card_w) + 1.0)
            .sum::<f32>()
            + 1.0;
        let card = Rect::new(x0, y, x1, y + card_h);
        section_card(list, card, 12.0, p);
        y += 1.0;

        for (ri, d) in items.iter().enumerate() {
            let h = row_height_for(d, card_w);
            let row_rect = Rect::new(card.left + 1.0, y, card.right - 1.0, y + h);
            if ri > 0 {
                list.hline(
                    card.left + 18.0,
                    card.right - 18.0,
                    y - 1.0,
                    divider_color(p),
                );
            }
            let row_hovered = model
                .pointer
                .is_some_and(|(px, py)| lay.body.contains(px, py) && row_rect.contains(px, py));
            if row_hovered {
                list.rect_alpha(
                    row_rect.inset(Edges::xy(1.0, 1.0)),
                    p.foreground,
                    if theme::is_dark(p) { 0.04 } else { 0.022 },
                );
            }

            let index = descriptor_index(d);
            let control = lay.control_rect(index).unwrap_or(Rect::ZERO);
            let value = (model.read)(d);
            let modified = value != d.default_value;
            let reset = reset_rect(control);

            let text_right = if control.is_empty() {
                x1 - 18.0
            } else if modified {
                reset.left - 12.0
            } else {
                control.left - 16.0
            };
            let label = app_settings::label(d);
            let available = (text_right - (x0 + 18.0)).max(0.0);
            let desc_lines = description_lines(d, card_w);
            let label_h = setting_label_height();
            let label_top = if desc_lines.is_empty() {
                y + (h - label_h) * 0.5
            } else {
                y + 11.0
            };
            let label_str = text::ellipsize(label, TextStyle::Label, available.max(1.0));
            list.text_run(
                Rect::new(
                    x0 + 18.0,
                    label_top,
                    text_right.max(x0 + 19.0),
                    label_top + label_h,
                ),
                label_str.clone(),
                TextStyle::Label,
                p.foreground,
                Align::Leading,
                Emphasis::Bold,
            );
            // 已修改的设置项：在标题右侧点亮一枚小巧的主题色方块标记，配合右侧 [↺] 恢复默认按钮。
            if modified {
                let lw = text::measure(&label_str, TextStyle::Label);
                let dot_x = x0 + 18.0 + lw + 7.0;
                if dot_x + 6.0 <= text_right {
                    let dot = Rect::from_size(dot_x, label_top + label_h * 0.5 - 3.0, 6.0, 6.0);
                    list.rounded_rect(dot, 3.0, p.accent);
                }
            }

            for (li, line_text) in desc_lines.iter().enumerate() {
                let line_top = label_top + label_h + 3.0 + li as f32 * 18.0;
                list.text(
                    Rect::new(
                        x0 + 18.0,
                        line_top,
                        text_right.max(x0 + 19.0),
                        line_top + 18.0,
                    ),
                    text::ellipsize(line_text, TextStyle::Caption, available.max(1.0)),
                    TextStyle::Caption,
                    p.muted,
                );
            }

            if modified && !control.is_empty() {
                let reset_hover = model
                    .pointer
                    .is_some_and(|(px, py)| lay.body.contains(px, py) && reset.contains(px, py));
                paint_reset_button(list, reset, reset_hover, p);
            }

            let ctrl_hover = model
                .pointer
                .is_some_and(|(px, py)| lay.body.contains(px, py) && control.contains(px, py));
            paint_control(
                list,
                control,
                d,
                &value,
                model.editing.filter(|e| e.index == index),
                ctrl_hover,
                p,
            );
            y += h + 1.0;
        }
    }
    y
}

fn paint_shortcut_section<'a>(
    list: &mut DrawList,
    x0: f32,
    x1: f32,
    mut y: f32,
    title: &str,
    rows: impl Iterator<Item = (&'a str, &'a str, Option<&'a str>, Option<usize>)>,
    lay: &ContentLayout,
    pointer: Option<(f32, f32)>,
    p: &Palette,
) -> f32 {
    list.text_run(
        Rect::new(x0 + 2.0, y, x1, y + large_title_height()),
        title,
        TextStyle::Large,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    y += shortcut_section_head_height();
    let rows: Vec<_> = rows.collect();
    let card = Rect::new(x0, y, x1, y + rows.len() as f32 * 45.0 + 1.0);
    section_card(list, card, 12.0, p);
    y += 1.0;
    let dark = theme::is_dark(p);
    for (i, (key, d, cat, editable_idx)) in rows.iter().enumerate() {
        let row_rect = Rect::new(card.left + 1.0, y, card.right - 1.0, y + 44.0);
        if i > 0 {
            list.hline(
                card.left + 18.0,
                card.right - 18.0,
                y - 1.0,
                divider_color(p),
            );
        }
        let hovered = editable_idx.is_some()
            && pointer
                .is_some_and(|(px, py)| lay.body.contains(px, py) && row_rect.contains(px, py));
        if hovered {
            list.rect_alpha(
                row_rect.inset(Edges::xy(1.0, 1.0)),
                p.accent,
                if dark { 0.10 } else { 0.05 },
            );
        }

        let w = (text::measure(key, TextStyle::Mono) + 20.0).max(40.0);
        let kbd = Rect::new(x1 - 18.0 - w, y + 9.0, x1 - 18.0, y + 35.0);
        let mut meta_right = kbd.left - 12.0;

        if hovered && meta_right - x0 > 180.0 {
            let edit_hint = mochi_i18n::text("settings.shortcuts.clickToEdit");
            let hint_w = text::measure(edit_hint, TextStyle::Small) + 14.0;
            let hint_rect = Rect::new(meta_right - hint_w, y + 13.0, meta_right, y + 31.0);
            list.rounded_rect(hint_rect, theme::RADIUS_SMALL, p.selection_background());
            list.rounded_border(hint_rect, theme::RADIUS_SMALL, p.selection_border());
            list.text_aligned(
                hint_rect,
                edit_hint,
                TextStyle::Small,
                p.accent_text(),
                Align::Center,
            );
            meta_right = hint_rect.left - 8.0;
        } else if let Some(c) = cat {
            let cat_w = (text::measure(c, TextStyle::Small) + 16.0).min(96.0);
            if meta_right - cat_w > x0 + 100.0 {
                let pill = Rect::new(meta_right - cat_w, y + 12.0, meta_right, y + 32.0);
                list.rounded_rect(pill, theme::RADIUS_SMALL, p.surface_muted);
                list.rounded_border(pill, theme::RADIUS_SMALL, p.border);
                list.text_aligned(pill, *c, TextStyle::Small, p.muted, Align::Center);
                meta_right = pill.left - 10.0;
            }
        }

        list.text(
            Rect::new(x0 + 18.0, y, meta_right.max(x0 + 19.0), y + 44.0),
            text::ellipsize(d, TextStyle::Label, (meta_right - x0 - 18.0).max(0.0)),
            TextStyle::Label,
            p.foreground,
        );

        list.rounded_rect(kbd, theme::RADIUS_CONTROL, p.surface_muted);
        list.rounded_border(kbd, theme::RADIUS_CONTROL, control_border(p, hovered));
        list.text_aligned(
            kbd,
            *key,
            TextStyle::Mono,
            if hovered {
                p.accent_text()
            } else {
                p.foreground
            },
            Align::Center,
        );
        y += 45.0;
    }
    y
}

pub(super) fn paint_control(
    list: &mut DrawList,
    r: Rect,
    d: &SettingDescriptor,
    value: &SettingValue,
    editing: Option<&EditingField>,
    hovered: bool,
    p: &Palette,
) {
    if r.is_empty() {
        return;
    }
    match d.value_type {
        SettingValueType::Boolean => {
            let on = matches!(value, SettingValue::Bool(true));
            list.toggle_switch(r, on, p);
        }
        SettingValueType::Enum => {
            paint_input_box(list, r, false, hovered, p);
            let div_x = (r.right - 26.0).max(r.left + 12.0);
            list.vline(
                div_x,
                r.top + 1.0,
                (r.bottom - 1.0).max(r.top + 2.0),
                divider_color(p),
            );
            let text_rect = Rect::new(
                r.left + 10.0,
                r.top,
                (div_x - 6.0).max(r.left + 11.0),
                r.bottom,
            );
            list.push_clip(text_rect);
            list.text(
                text_rect,
                text::ellipsize(
                    &value_label(d, value),
                    TextStyle::Label,
                    text_rect.width().max(1.0),
                ),
                TextStyle::Label,
                p.foreground,
            );
            list.pop_clip();
            list.icon_centered(
                Rect::new(div_x, r.top, r.right, r.bottom),
                Icon::CHEVRON_DOWN,
                14.0,
                if hovered { p.foreground } else { p.muted },
            );
        }
        SettingValueType::Number => {
            let r = if super::is_slider_setting(&d.key) && r.width() >= 150.0 {
                let (slider_r, num_r) = super::slider_split(r);
                let cur = match value {
                    SettingValue::Number(n) => *n as f32,
                    _ => theme::DEFAULT_CORNER_RADIUS,
                };
                let def = match &d.default_value {
                    SettingValue::Number(n) => Some(*n as f32),
                    _ => None,
                };
                surfaces::setting_slider(
                    list,
                    slider_r,
                    cur,
                    d.min.unwrap_or(0.0) as f32,
                    d.max.unwrap_or(theme::MAX_CORNER_RADIUS as f64) as f32,
                    def,
                    hovered,
                    p,
                );
                num_r
            } else {
                r
            };
            let unit_label = d.unit.as_ref().map(|u| app_settings::unit(u).into_owned());
            let unit_cap_w = unit_label
                .as_deref()
                .map(|u| (text::measure(u, TextStyle::Caption) + 18.0).max(34.0))
                .unwrap_or(0.0)
                .min((r.width() * 0.45).max(0.0));
            let focused = editing.is_some();
            paint_input_box(list, r, focused, hovered, p);
            let field = Rect::new(
                r.left,
                r.top,
                (r.right - unit_cap_w).max(r.left + 1.0),
                r.bottom,
            );
            if unit_cap_w > 0.0 {
                let cap = Rect::new(
                    field.right + 1.0,
                    r.top + 1.0,
                    r.right - 1.0,
                    r.bottom - 1.0,
                );
                let cap_r = (theme::RADIUS_CONTROL - 1.0).max(0.0);
                list.push_clip(cap);
                list.rounded_rect(
                    Rect::new(cap.left - 24.0, cap.top, cap.right, cap.bottom),
                    cap_r,
                    p.surface_muted,
                );
                list.pop_clip();
                list.vline(
                    field.right,
                    r.top + 1.0,
                    (r.bottom - 1.0).max(r.top + 2.0),
                    divider_color(p),
                );
                if let Some(u) = unit_label {
                    list.text_aligned(cap, u, TextStyle::Caption, p.muted, Align::Center);
                }
            }
            match editing {
                Some(e) => {
                    let mut f = e.field.clone();
                    f.paint(list, field, true, p, bare_field_look(10.0));
                }
                None => {
                    let text_rect = Rect::new(
                        field.left + 10.0,
                        field.top,
                        (field.right - 10.0).max(field.left + 11.0),
                        field.bottom,
                    );
                    let display = text::ellipsize(
                        &value_label(d, value),
                        TextStyle::Label,
                        text_rect.width().max(1.0),
                    );
                    list.push_clip(text_rect);
                    list.text_aligned(
                        text_rect,
                        display,
                        TextStyle::Label,
                        p.foreground,
                        Align::Trailing,
                    );
                    list.pop_clip();
                }
            }
        }
        SettingValueType::String | SettingValueType::Color => {
            if is_font_family_setting(&d.key) {
                let raw = match value {
                    SettingValue::Text(s) => s.as_str(),
                    _ => "",
                };
                let display = crate::gfx::fonts::catalog().display_for_setting(&d.key, raw);
                paint_input_box(list, r, false, hovered, p);
                let div_x = (r.right - 26.0).max(r.left + 12.0);
                list.vline(
                    div_x,
                    r.top + 1.0,
                    (r.bottom - 1.0).max(r.top + 2.0),
                    divider_color(p),
                );
                let text_rect = Rect::new(
                    r.left + 10.0,
                    r.top,
                    (div_x - 6.0).max(r.left + 11.0),
                    r.bottom,
                );
                list.push_clip(text_rect);
                list.font_text(
                    text_rect,
                    text::ellipsize(&display.label, TextStyle::Label, text_rect.width().max(1.0)),
                    &display.preview_family,
                    TextStyle::Label.font_size(),
                    if display.missing {
                        p.muted
                    } else {
                        p.foreground
                    },
                    Align::Leading,
                );
                list.pop_clip();
                list.icon_centered(
                    Rect::new(div_x, r.top, r.right, r.bottom),
                    Icon::CHEVRON_DOWN,
                    14.0,
                    if hovered { p.foreground } else { p.muted },
                );
                return;
            }
            if is_action_summary_setting(&d.key) {
                let summary = value_label(d, value);
                paint_input_box(list, r, false, hovered, p);
                let text_rect = Rect::new(
                    r.left + 10.0,
                    r.top,
                    (r.right - 26.0).max(r.left + 11.0),
                    r.bottom,
                );
                list.push_clip(text_rect);
                list.text(
                    text_rect,
                    text::ellipsize(&summary, TextStyle::Label, text_rect.width().max(1.0)),
                    TextStyle::Label,
                    p.foreground,
                );
                list.pop_clip();
                list.icon_centered(
                    Rect::new(r.right - 24.0, r.top, r.right - 6.0, r.bottom),
                    Icon::CHEVRON_RIGHT,
                    14.0,
                    if hovered { p.foreground } else { p.muted },
                );
                return;
            }
            let focused = editing.is_some();
            paint_input_box(list, r, focused, hovered, p);
            match editing {
                Some(e) => {
                    let mut f = e.field.clone();
                    if d.key == "ai.voice.api_key" {
                        f.paint_masked(list, r, true, p, bare_field_look(10.0));
                    } else {
                        f.paint(list, r, true, p, bare_field_look(10.0));
                    }
                }
                None => {
                    let mut text_left = r.left + 10.0;
                    if d.value_type == SettingValueType::Color {
                        let swatch = Rect::from_size(
                            r.left + 8.0,
                            (r.top + r.bottom) * 0.5 - 9.0,
                            18.0,
                            18.0,
                        );
                        let color = match value {
                            SettingValue::Text(s) => crate::ui::styles::color(s)
                                .unwrap_or_else(|| default_color_swatch(&d.key, p)),
                            _ => default_color_swatch(&d.key, p),
                        };
                        list.rounded_rect(swatch, theme::RADIUS_SMALL, color);
                        list.rounded_border(swatch, theme::RADIUS_SMALL, control_border(p, false));
                        list.vline(
                            r.left + 33.0,
                            r.top + 1.0,
                            (r.bottom - 1.0).max(r.top + 2.0),
                            divider_color(p),
                        );
                        text_left = r.left + 41.0;
                    }
                    let text_right = (r.right - 10.0).max(text_left + 1.0);
                    let is_theme_default = d.value_type == SettingValueType::Color
                        && matches!(value, SettingValue::Text(s) if {
                            let t = s.trim();
                            t.is_empty() || t.eq_ignore_ascii_case("auto") || t.starts_with("var(")
                        });
                    let text_rect = Rect::new(text_left, r.top, text_right, r.bottom);
                    let raw_display = value_label(d, value);
                    let (display_text, muted_placeholder) = if raw_display.trim().is_empty() {
                        if let Some(kind) =
                            mochi_core::ai::external_logs::ExternalAgentKind::from_setting_key(
                                &d.key,
                            )
                        {
                            (format!("自动检测（{}）", kind.default_path_hint()), true)
                        } else {
                            (raw_display, is_theme_default)
                        }
                    } else {
                        (raw_display, is_theme_default)
                    };
                    list.push_clip(text_rect);
                    list.text(
                        text_rect,
                        text::ellipsize(
                            &display_text,
                            TextStyle::Label,
                            (text_right - text_left).max(1.0),
                        ),
                        TextStyle::Label,
                        if muted_placeholder {
                            p.muted
                        } else {
                            p.foreground
                        },
                    );
                    list.pop_clip();
                }
            }
        }
    }
}

mod swatches;
use swatches::default_color_swatch;

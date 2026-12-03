//! 绘制桌面卡片、标题栏和卡片编辑界面。
use super::{
    chrome::{self, ButtonTone, CARD_PAD_X, CONTROL_RADIUS},
    model::{fields_for, route_label, ModuleKind, PageExt, ROUTES},
    DeleteTarget, Hit, Layout, State,
};
mod tooltip;

use crate::ui::{
    draw::{Align, DrawList, Elevation, TextStyle},
    icons::Icon,
    layout::{Edges, Rect},
    text,
    theme::{self, Palette},
};

pub fn paint(
    list: &mut DrawList,
    state: &mut State,
    layout: &Layout,
    viewport: Rect,
    base_p: &Palette,
) {
    if viewport.is_empty() {
        return;
    }
    state.preview_dark = ((base_p.surface >> 16) & 255) * 299
        + ((base_p.surface >> 8) & 255) * 587
        + (base_p.surface & 255) * 114
        < 128000;
    let mp = chrome::material_palette(base_p);
    let p = &mp;

    if !state.embedded {
        list.modal_overlay(viewport, base_p);
    }
    let r = layout.frame;
    if !state.embedded {
        list.rounded_rect_alpha(
            Rect::new(r.left - 2.0, r.top + 4.0, r.right + 2.0, r.bottom + 8.0),
            12.0,
            0x000000,
            0.14,
        );
        list.rounded_rect(r, 12.0, base_p.surface);
        list.rounded_border(r, 12.0, p.border);
    } else {
        list.rect(r, base_p.area_main_default);
    }
    list.push_clip(r);

    paint_header(list, state, layout, base_p, p);
    paint_cards(list, state, layout, base_p, p);
    list.push_clip(layout.right_body);
    paint_editor(list, state, layout, base_p, p);
    list.pop_clip();
    super::preview::paint_pane(list, state, layout.preview_pane, base_p);
    paint_footer(list, state, layout, p);

    if let Some(target) = state.confirm_delete {
        paint_delete_confirmation(list, state, target, layout, base_p, p);
    } else if state.confirm_cancel {
        paint_cancel_confirmation(list, state, layout, base_p, p);
    }
    list.pop_clip();

    if !state.confirm_cancel && state.confirm_delete.is_none() {
        state.scrollbar.paint(list, &layout.bars(state), p);
        tooltip::paint(list, state, layout, p);
    }
}

fn paint_header(
    list: &mut DrawList,
    state: &State,
    layout: &Layout,
    base_p: &Palette,
    p: &Palette,
) {
    let r = layout.header;
    if state.embedded {
        list.rounded_rect_alpha(
            r,
            0.0,
            if theme::is_dark(p) {
                base_p.surface_elevated
            } else {
                0xffffff
            },
            if theme::is_dark(p) { 0.42 } else { 0.55 },
        );
    }
    let toolbar_left = layout
        .paint_controls
        .iter()
        .filter(|(rect, hit)| {
            rect.top >= r.top
                && rect.bottom <= r.bottom
                && matches!(
                    hit,
                    Hit::NewCard | Hit::Import | Hit::ExportAll | Hit::Close
                )
        })
        .map(|(rect, _)| rect.left)
        .reduce(f32::min)
        .unwrap_or(r.right);
    let badge = Rect::from_size(r.left + 16.0, (r.top + r.bottom - 26.0) * 0.5, 26.0, 26.0);
    list.rounded_rect(badge, CONTROL_RADIUS, p.selection_background());
    list.rounded_border(badge, CONTROL_RADIUS, p.selection_border());
    list.icon_centered(badge, Icon::LAYOUT_GRID, 14.0, p.accent_text());
    let title_rect = Rect::new(
        badge.right + 10.0,
        r.top,
        (toolbar_left - 16.0).max(badge.right + 11.0),
        r.bottom,
    );
    list.text_run(
        title_rect,
        text::ellipsize(
            mochi_i18n::text("ui.desktop_cards.manager.title"),
            TextStyle::Title,
            title_rect.width(),
        ),
        TextStyle::Title,
        p.foreground,
        Align::Leading,
        text::Emphasis::Bold,
    );
    list.hline(r.left, r.right, r.bottom, p.border);
    for (rect, hit) in &layout.paint_controls {
        if rect.top < r.top || rect.bottom > r.bottom {
            continue;
        }
        let (icon, label, tone) = match hit {
            Hit::NewCard => {
                let wide = rect.width() > 48.0;
                (
                    Icon::PLUS,
                    if wide {
                        mochi_i18n::text("ui.desktop_cards.console.new_card_short")
                    } else {
                        ""
                    },
                    ButtonTone::Primary,
                )
            }
            Hit::Import => (Icon::UPLOAD, "", ButtonTone::Secondary),
            Hit::ExportAll => (Icon::DOWNLOAD, "", ButtonTone::Secondary),
            Hit::Close => (Icon::X, "", ButtonTone::Secondary),
            _ => continue,
        };
        chrome::button(
            list,
            *rect,
            Some(icon),
            label,
            tone,
            state.is_hovered(*hit, *rect),
            state.focused == Some(*hit),
            p,
        );
    }
}

fn paint_cards(list: &mut DrawList, state: &State, layout: &Layout, base_p: &Palette, p: &Palette) {
    let pane = layout.cards_pane;
    let dark = theme::is_dark(p);
    list.rect(pane, base_p.area_sidebar_default);
    list.vline(pane.right, pane.top, pane.bottom, p.border);
    list.text(
        Rect::new(
            pane.left + 14.0,
            pane.top + 14.0,
            pane.right - 14.0,
            pane.top + 38.0,
        ),
        mochi_i18n::text("ui.desktop_cards.manager.my_cards"),
        TextStyle::Title,
        p.foreground,
    );
    if !state.config.cards.is_empty() {
        let count_text = mochi_i18n::message(
            "ui.desktop_cards.console.cards_count",
            &[("count", state.config.cards.len().to_string())],
        );
        list.text_aligned(
            Rect::new(
                pane.left + 96.0,
                pane.top + 14.0,
                pane.right - 14.0,
                pane.top + 38.0,
            ),
            &count_text,
            TextStyle::Caption,
            p.muted,
            Align::Trailing,
        );
    }

    if state.config.cards.is_empty() {
        let center = Rect::new(
            pane.left + 16.0,
            pane.top + 120.0,
            pane.right - 16.0,
            pane.bottom - 110.0,
        );
        list.icon_centered(
            Rect::from_size(center.left, center.top, center.width(), 30.0),
            Icon::LAYOUT_GRID,
            26.0,
            p.muted,
        );
        list.text_aligned(
            Rect::new(
                center.left,
                center.top + 42.0,
                center.right,
                center.top + 66.0,
            ),
            mochi_i18n::text("ui.desktop_cards.manager.empty"),
            TextStyle::Label,
            p.foreground,
            Align::Center,
        );
        list.text_aligned(
            Rect::new(
                center.left,
                center.top + 68.0,
                center.right,
                center.top + 92.0,
            ),
            mochi_i18n::text("ui.desktop_cards.manager.empty_line_one"),
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
        list.text_aligned(
            Rect::new(
                center.left,
                center.top + 88.0,
                center.right,
                center.top + 112.0,
            ),
            mochi_i18n::text("ui.desktop_cards.manager.empty_line_two"),
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
        return;
    }

    list.push_clip(layout.cards_body);
    for (row, index) in &layout.card_rows {
        let Some(card) = state.config.cards.get(*index) else {
            continue;
        };
        let selected = state.selected_card == Some(*index);
        let hovered_card = is_hovering_card(state, *index);
        if selected {
            list.elevation(*row, 8.0, Elevation::Card, p);
        }
        let card_bg = if selected {
            theme::mix(
                p.accent,
                if dark { p.surface_elevated } else { 0xffffff },
                0.08,
            )
        } else if dark {
            p.surface_elevated
        } else {
            0xffffff
        };
        let card_alpha = if selected {
            if dark {
                0.90
            } else {
                0.96
            }
        } else if hovered_card {
            if dark {
                0.80
            } else {
                0.88
            }
        } else if dark {
            0.66
        } else {
            0.76
        };
        list.rounded_rect_alpha(*row, 8.0, card_bg, card_alpha);
        list.rounded_border(
            *row,
            8.0,
            if selected {
                p.accent
            } else if hovered_card {
                chrome::control_border_color(p, true)
            } else {
                chrome::card_border_color(p)
            },
        );
        if selected {
            list.rounded_rect(
                Rect::from_size(row.left + 2.0, row.top + 12.0, 3.0, row.height() - 24.0),
                1.5,
                p.accent,
            );
        }

        let active_mod = card
            .active_page()
            .map(|pg| pg.module)
            .unwrap_or(ModuleKind::Home);
        let icon_rect = Rect::from_size(row.left + 10.0, row.top + 10.0, 26.0, 26.0);
        list.rounded_rect_alpha(
            icon_rect,
            6.0,
            if selected { p.accent } else { p.foreground },
            if selected { 0.16 } else { 0.06 },
        );
        list.icon_centered(
            icon_rect,
            module_icon(active_mod),
            14.0,
            if selected { p.accent } else { p.muted },
        );
        let geometry = super::geometry::card_row_layout(*row, *index);
        list.text_run(
            geometry.title,
            text::ellipsize(
                &card.title,
                TextStyle::Label,
                geometry.title.width().max(1.0),
            ),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            if selected {
                text::Emphasis::Bold
            } else {
                text::Emphasis::None
            },
        );
        let status = mochi_i18n::message(
            "ui.desktop_cards.manager.card_status",
            &[
                ("count", card.pages.len().to_string()),
                (
                    "status",
                    if card.enabled {
                        super::preview::mode_label(super::preview::desktop_mode(card)).to_owned()
                    } else {
                        mochi_i18n::text("ui.desktop_cards.manager.hidden").to_owned()
                    },
                ),
            ],
        );
        list.text(
            geometry.status,
            text::ellipsize(
                &status,
                TextStyle::Caption,
                geometry.status.width().max(1.0),
            ),
            TextStyle::Caption,
            p.muted,
        );

        for (rect, hit) in &geometry.controls {
            let icon = match hit {
                Hit::CardLock(_) => {
                    if card.locked {
                        Icon::LOCK
                    } else {
                        Icon::LOCK_OPEN
                    }
                }
                Hit::CardVisible(_) => {
                    if card.enabled {
                        Icon::EYE
                    } else {
                        Icon::EYE_OFF
                    }
                }
                _ => continue,
            };
            let btn_hovered = state.hover == Some(*hit) || state.focused == Some(*hit);
            if btn_hovered {
                list.rounded_rect_alpha(*rect, 5.0, p.foreground, if dark { 0.12 } else { 0.07 });
            }
            let color = match hit {
                Hit::CardLock(_) if card.locked => p.accent,
                Hit::CardVisible(_) if card.enabled => p.accent,
                _ => p.muted,
            };
            if state.focused == Some(*hit) {
                list.rounded_border(*rect, 5.0, p.accent);
            }
            list.icon_centered(*rect, icon, 15.0, color);
        }

        if state.card_toolbar_visible(*index) {
            list.hline(
                row.left + 8.0,
                row.right - 8.0,
                row.bottom - 41.0,
                theme::mix(p.border, p.surface, 0.42),
            );
            for (rect, hit) in &geometry.controls {
                let icon = match hit {
                    Hit::CardLocate(_) => Icon::CROSSHAIR,
                    Hit::CardExport(_) => Icon::DOWNLOAD,
                    Hit::CardDuplicate(_) => Icon::COPY,
                    Hit::CardUp(_) => Icon::ARROW_UP,
                    Hit::CardDown(_) => Icon::ARROW_DOWN,
                    Hit::CardDelete(_) => Icon::TRASH2,
                    _ => continue,
                };
                let btn_hovered = state.hover == Some(*hit) || state.focused == Some(*hit);
                if btn_hovered {
                    list.rounded_rect_alpha(
                        *rect,
                        5.0,
                        if matches!(hit, Hit::CardDelete(_)) {
                            p.danger
                        } else {
                            p.foreground
                        },
                        if dark { 0.14 } else { 0.08 },
                    );
                }
                let color = if btn_hovered && matches!(hit, Hit::CardDelete(_)) {
                    p.danger
                } else if btn_hovered {
                    p.foreground
                } else {
                    p.muted
                };
                if state.focused == Some(*hit) {
                    list.rounded_border(*rect, 5.0, p.accent);
                }
                list.icon_centered(*rect, icon, 15.0, color);
            }
        }
    }
    list.pop_clip();
    if let Some((hide, hit)) = layout
        .paint_controls
        .iter()
        .find(|(_, hit)| *hit == Hit::HideAll)
    {
        chrome::button(
            list,
            *hide,
            Some(Icon::EYE_OFF),
            mochi_i18n::text("ui.desktop_cards.manager.hide_all"),
            ButtonTone::Secondary,
            state.is_hovered(*hit, *hide),
            state.focused == Some(*hit),
            p,
        );
    }
}

mod editor;
use editor::paint_editor;
fn paint_templates(list: &mut DrawList, state: &State, layout: &Layout, p: &Palette) {
    let dark = theme::is_dark(p);
    list.push_clip(layout.modules_body);
    for (rect, module) in &layout.module_rows {
        let hit = Hit::Module(*module);
        let hot = state.is_hovered(hit, *rect) || state.focused == Some(hit);
        if hot {
            list.elevation(*rect, 8.0, Elevation::Card, p);
        }
        list.rounded_rect_alpha(
            *rect,
            8.0,
            if hot {
                theme::mix(
                    p.accent,
                    if dark { p.surface_elevated } else { 0xffffff },
                    0.08,
                )
            } else if dark {
                p.surface_elevated
            } else {
                0xffffff
            },
            if hot { 0.94 } else { 0.84 },
        );
        list.rounded_border(
            *rect,
            8.0,
            if hot {
                p.accent
            } else {
                chrome::card_border_color(p)
            },
        );
        let badge = Rect::from_size(rect.left + 12.0, rect.top + 12.0, 28.0, 28.0);
        list.rounded_rect_alpha(
            badge,
            7.0,
            if hot { p.accent } else { p.foreground },
            if hot { 0.16 } else { 0.06 },
        );
        list.icon_centered(
            badge,
            module_icon(*module),
            15.0,
            if hot { p.accent } else { p.muted },
        );
        list.text_run(
            Rect::new(
                badge.right + 10.0,
                rect.top + 8.0,
                rect.right - 8.0,
                rect.top + 28.0,
            ),
            module.label(),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            text::Emphasis::Bold,
        );
        list.text(
            Rect::new(
                badge.right + 10.0,
                rect.top + 29.0,
                rect.right - 8.0,
                rect.bottom - 6.0,
            ),
            text::ellipsize(
                module.description(),
                TextStyle::Caption,
                (rect.right - badge.right - 18.0).max(1.0),
            ),
            TextStyle::Caption,
            p.muted,
        );
    }
    list.pop_clip();
}

fn paint_options(
    list: &mut DrawList,
    state: &mut State,
    layout: &Layout,
    base_p: &Palette,
    p: &Palette,
) {
    let body = layout.options_body;
    let Some(page) = state.selected_page_ref().cloned() else {
        list.text(
            body,
            mochi_i18n::text("ui.desktop_cards.manager.add_first_page"),
            TextStyle::Caption,
            p.muted,
        );
        return;
    };
    list.push_clip(body);

    // 1. 二级工具条：左侧「展示内容 | 显示设置」凹槽分段开关，右侧「当前模块 · 更换 ▾」胶囊按钮。
    let (track, tab0, tab1, switcher_btn) = super::geometry::options_toolbar_rects(body);
    chrome::segmented_track(list, track, p);
    for (r, mode, label) in [
        (
            tab0,
            false,
            mochi_i18n::text("ui.desktop_cards.manager.content_tab"),
        ),
        (
            tab1,
            true,
            mochi_i18n::text("ui.desktop_cards.manager.display_settings_tab"),
        ),
    ] {
        let hit = Hit::PreferencesTab(mode);
        chrome::segmented_item(
            list,
            r,
            None,
            label,
            state.preferences_mode == mode && !state.module_switcher_open,
            state.is_hovered(hit, r),
            state.focused == Some(hit),
            TextStyle::Caption,
            p,
        );
    }

    if let Some(btn) = switcher_btn {
        let hit = Hit::ToggleModuleSwitcher;
        let hovered = state.is_hovered(hit, btn);
        let focused = state.focused == Some(hit);
        paint_module_switcher_button(
            list,
            btn,
            page.module,
            state.module_switcher_open,
            hovered,
            focused,
            p,
        );
    }

    // 当前分页的模块选择面板默认收起。
    if state.module_switcher_open {
        paint_page_module_switcher(list, state, body, page.module, p);
        list.pop_clip();
        return;
    }

    // 3. 交互型小组件说明卡
    if super::model::interactive(page.module) && !state.preferences_mode {
        let help = match page.module {
            ModuleKind::Ai => mochi_i18n::text("ui.desktop_cards.manager.help_ai"),
            ModuleKind::Pomodoro => mochi_i18n::text("ui.desktop_cards.manager.help_timer"),
            ModuleKind::Shortcuts => mochi_i18n::text("ui.desktop_cards.manager.help_shortcuts"),
            _ => mochi_i18n::text("ui.desktop_cards.manager.help_custom"),
        };
        let card_box = Rect::new(body.left, body.top + 38.0, body.right, body.top + 116.0);
        chrome::list_card(list, card_box, p);
        let icon_box = Rect::from_size(card_box.left + 14.0, card_box.top + 16.0, 34.0, 34.0);
        list.rounded_rect_alpha(icon_box, 8.0, p.accent, 0.14);
        list.icon_centered(icon_box, module_icon(page.module), 18.0, p.accent);
        list.text_run(
            Rect::new(
                card_box.left + 58.0,
                card_box.top + 12.0,
                card_box.right - 14.0,
                card_box.top + 34.0,
            ),
            page.module.label(),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            text::Emphasis::Bold,
        );
        list.text(
            Rect::new(
                card_box.left + 58.0,
                card_box.top + 36.0,
                card_box.right - 14.0,
                card_box.bottom - 10.0,
            ),
            text::ellipsize(help, TextStyle::Caption, (card_box.width() - 72.0).max(1.0)),
            TextStyle::Caption,
            p.muted,
        );
        list.pop_clip();
        return;
    }
    if page.module == ModuleKind::Shortcuts && !state.preferences_mode {
        super::shortcuts::paint(list, state, layout.options_view, p);
        list.pop_clip();
        return;
    }
    if super::utility::enabled(page.module) && !state.preferences_mode {
        super::utility::paint(list, state, layout.options_view, p);
        list.pop_clip();
        return;
    }
    if page.module == ModuleKind::Folder && !state.preferences_mode {
        super::folder::paint(list, state, layout.options_view, p);
        list.pop_clip();
        return;
    }

    // 4. 展示内容复选卡片 / 显示设置分组列表卡片
    let mut rows_clip = layout.options_view;
    if state.preferences_mode {
        if let (Some((first, _)), Some((last, _))) =
            (layout.option_rows.first(), layout.option_rows.last())
        {
            let card_top = (first.top - 6.0).max(layout.options_view.top);
            let max_bottom = (layout.options_view.bottom - 4.0).max(card_top);
            let card_bottom = (last.bottom + 14.0).min(max_bottom).max(card_top);
            if card_bottom > card_top + 4.0 {
                let card_rect = Rect::new(body.left, card_top, body.right, card_bottom);
                chrome::list_card(list, card_rect, p);
                rows_clip = Rect::new(
                    card_rect.left + 1.0,
                    card_rect.top + 2.0,
                    (card_rect.right - 1.0).max(card_rect.left + 2.0),
                    (card_rect.bottom - 2.0).max(card_rect.top + 3.0),
                );
            }
        }
    }
    list.push_clip(rows_clip);
    let dark = theme::is_dark(p);
    for (rect, index) in &layout.option_rows {
        if state.preferences_mode {
            super::preferences::paint(list, state, *rect, *index, base_p);
            continue;
        }
        let fields = fields_for(page.module);
        let Some(field) = fields.get(*index) else {
            super::preferences::paint(list, state, *rect, *index - fields.len(), base_p);
            continue;
        };
        let selected = page.selected(&field.key);
        let hovered = state.hover == Some(Hit::Option(*index));
        let fill = if selected {
            theme::mix(
                p.accent,
                if dark { p.surface_elevated } else { 0xffffff },
                0.08,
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
        list.rounded_rect_alpha(*rect, 8.0, fill, if dark { 0.84 } else { 0.90 });
        list.rounded_border(
            *rect,
            8.0,
            if state.focused == Some(Hit::Option(*index)) {
                p.accent
            } else if selected {
                theme::mix(p.accent, p.border, 0.48)
            } else {
                chrome::card_border_color(p)
            },
        );
        let box_ = Rect::from_size(rect.left + 12.0, rect.top + 14.0, 18.0, 18.0);
        if selected {
            list.rounded_rect(box_, 4.0, p.accent);
            list.icon_centered(box_, Icon::CHECK, 12.0, chrome::on_accent_color(p));
        } else {
            list.rounded_rect_alpha(box_, 4.0, p.foreground, 0.05);
            list.rounded_border(box_, 4.0, chrome::control_border_color(p, hovered));
        }
        list.text_run(
            Rect::new(
                rect.left + 38.0,
                rect.top + 5.0,
                rect.right - 10.0,
                rect.top + 25.0,
            ),
            &field.label,
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            text::Emphasis::Bold,
        );
        list.text(
            Rect::new(
                rect.left + 38.0,
                rect.top + 25.0,
                rect.right - 10.0,
                rect.bottom - 4.0,
            ),
            text::ellipsize(
                &field.description,
                TextStyle::Caption,
                (rect.width() - 48.0).max(1.0),
            ),
            TextStyle::Caption,
            p.muted,
        );
    }
    list.pop_clip();

    if page.module == ModuleKind::Shortcuts || super::model::interactive(page.module) {
        list.pop_clip();
        return;
    }

    // 将数据范围与点击行为放在同一组。
    let scope = super::geometry::scope_footer_layout(
        body,
        layout.options_footer_top,
        page.has_source(),
        page.module == ModuleKind::Folder,
    );
    chrome::list_card(list, scope.card, p);
    let left = scope.card.left + scope.pad;
    let right = (scope.card.right - scope.pad).max(left + 1.0);

    // 5.1 显示数量行
    let limit_label_right = (scope.limit_all.left - 8.0).max(left + 1.0);
    list.text(
        Rect::new(
            left,
            scope.limit_row_top,
            limit_label_right,
            scope.limit_row_top + 28.0,
        ),
        text::ellipsize(
            mochi_i18n::text("ui.desktop_cards.console.limit_label"),
            TextStyle::Caption,
            (limit_label_right - left).max(1.0),
        ),
        TextStyle::Caption,
        p.foreground,
    );
    chrome::button(
        list,
        scope.limit_all,
        None,
        mochi_i18n::text("ui.desktop_cards.manager.all"),
        if page.limit == 0 {
            ButtonTone::AccentSoft
        } else {
            ButtonTone::Secondary
        },
        state.is_hovered(Hit::LimitAll, scope.limit_all),
        state.focused == Some(Hit::LimitAll),
        p,
    );
    let limit_val = if page.limit == 0 {
        mochi_i18n::text("ui.desktop_cards.console.limit_unlimited").to_owned()
    } else {
        page.limit.to_string()
    };
    chrome::stepper(
        list,
        scope.limit_capsule,
        scope.limit_minus,
        scope.limit_plus,
        &limit_val,
        state.is_hovered(Hit::LimitDown, scope.limit_minus)
            || state.focused == Some(Hit::LimitDown),
        state.is_hovered(Hit::LimitUp, scope.limit_plus) || state.focused == Some(Hit::LimitUp),
        p,
    );
    if state.focus_field == Some(super::Field::Limit) {
        chrome::input_well(list, scope.limit_value, true, false, p);
        state.preference_text.paint(
            list,
            scope.limit_value,
            true,
            p,
            chrome::bare_field_look(6.0, 6.0, None),
        );
    }

    if let Some(hint_rect) = scope.folder_hint {
        list.hline(
            left,
            right,
            scope.limit_row_top + 33.0,
            theme::mix(p.border, p.surface, 0.35),
        );
        list.text(
            hint_rect,
            text::ellipsize(
                mochi_i18n::text("ui.desktop_cards.manager.folder_hint"),
                TextStyle::Caption,
                hint_rect.width().max(1.0),
            ),
            TextStyle::Caption,
            p.muted,
        );
        list.pop_clip();
        return;
    }

    // 5.2 数据来源筛选行（如有）
    if let (Some(s_top), Some(source_box), Some(source_clear)) =
        (scope.source_row_top, scope.source_box, scope.source_clear)
    {
        list.hline(
            left,
            right,
            s_top - 6.0,
            theme::mix(p.border, p.surface, 0.35),
        );
        if source_box.left > left + 16.0 {
            list.text(
                Rect::new(left, s_top, source_box.left - 6.0, s_top + 30.0),
                text::ellipsize(
                    mochi_i18n::text("ui.desktop_cards.console.source_label"),
                    TextStyle::Caption,
                    (source_box.left - left - 6.0).max(1.0),
                ),
                TextStyle::Caption,
                p.foreground,
            );
        }
        let source_hot = state.is_hovered(Hit::Source, source_box);
        chrome::input_well(
            list,
            source_box,
            state.focused == Some(Hit::Source),
            source_hot,
            p,
        );
        list.icon_centered(
            Rect::from_size(source_box.left + 6.0, source_box.top + 5.0, 20.0, 20.0),
            Icon::FOLDER_OPEN,
            13.0,
            if source_hot { p.accent } else { p.muted },
        );
        let summary = if page.sources.is_empty() {
            page.source.clone().unwrap_or(
                mochi_i18n::text("ui.desktop_cards.manager.all_content_select_source").into(),
            )
        } else {
            mochi_i18n::message(
                "ui.desktop_cards.manager.source_summary",
                &[
                    ("count", page.sources.len().to_string()),
                    (
                        "sources",
                        page.sources.join(if mochi_i18n::locale() == "en" {
                            ", "
                        } else {
                            "、"
                        }),
                    ),
                ],
            )
        };
        list.text(
            Rect::new(
                source_box.left + 28.0,
                source_box.top,
                (source_box.right - 8.0).max(source_box.left + 29.0),
                source_box.bottom,
            ),
            text::ellipsize(
                &summary,
                TextStyle::Caption,
                (source_box.width() - 36.0).max(1.0),
            ),
            TextStyle::Caption,
            if page.source.is_some() || !page.sources.is_empty() {
                p.foreground
            } else {
                p.muted
            },
        );
        chrome::button(
            list,
            source_clear,
            Some(Icon::X),
            "",
            ButtonTone::Secondary,
            state.is_hovered(Hit::ClearSources, source_clear),
            state.focused == Some(Hit::ClearSources),
            p,
        );
    }

    // 5.3 点击行为行
    if let (Some(r_top), Some(route_track)) = (scope.route_row_top, scope.route_track) {
        list.hline(
            left,
            right,
            r_top - 6.0,
            theme::mix(p.border, p.surface, 0.35),
        );
        if route_track.left > left + 16.0 {
            list.text(
                Rect::new(left, r_top, route_track.left - 6.0, r_top + 28.0),
                text::ellipsize(
                    mochi_i18n::text("ui.desktop_cards.manager.click_behavior"),
                    TextStyle::Caption,
                    (route_track.left - left - 6.0).max(1.0),
                ),
                TextStyle::Caption,
                p.foreground,
            );
        }
        chrome::segmented_track(list, route_track, p);
        for (route, rect_opt) in ROUTES.iter().copied().zip(scope.route_items) {
            let Some(rect) = rect_opt else {
                continue;
            };
            let hit = Hit::Route(route);
            chrome::segmented_item(
                list,
                rect,
                None,
                route_label(route),
                page.interaction == route,
                state.is_hovered(hit, rect),
                state.focused == Some(hit),
                TextStyle::Caption,
                p,
            );
        }
    }

    list.pop_clip();
}

fn paint_module_switcher_button(
    list: &mut DrawList,
    rect: Rect,
    module: ModuleKind,
    open: bool,
    hovered: bool,
    focused: bool,
    p: &Palette,
) {
    let dark = theme::is_dark(p);
    let fill = if open {
        theme::mix(
            p.accent,
            if dark { p.surface_elevated } else { 0xffffff },
            0.14,
        )
    } else if hovered {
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
    list.rounded_rect_alpha(rect, CONTROL_RADIUS, fill, if dark { 0.86 } else { 0.92 });
    list.rounded_border(
        rect,
        CONTROL_RADIUS,
        if open || focused {
            p.accent
        } else {
            chrome::control_border_color(p, hovered)
        },
    );
    let icon_rect = Rect::from_size(rect.left + 8.0, rect.top + 7.0, 15.0, 16.0);
    list.icon_centered(icon_rect, module_icon(module), 13.0, p.accent);
    let chevron_x = (rect.right - 22.0).max(icon_rect.right + 2.0);
    list.vline(
        chevron_x - 2.0,
        rect.top + 5.0,
        rect.bottom - 5.0,
        theme::mix(p.foreground, p.border, 0.12),
    );
    let label = if open {
        mochi_i18n::text("ui.desktop_cards.console.collapse_modules")
    } else {
        module.label()
    };
    let text_rect = Rect::new(
        icon_rect.right + 5.0,
        rect.top,
        (chevron_x - 4.0).max(icon_rect.right + 6.0),
        rect.bottom,
    );
    list.text(
        text_rect,
        text::ellipsize(label, TextStyle::Caption, text_rect.width()),
        TextStyle::Caption,
        if open { p.accent_text() } else { p.foreground },
    );
    list.icon_centered(
        Rect::new(chevron_x, rect.top, rect.right - 3.0, rect.bottom),
        if open {
            Icon::CHEVRON_UP
        } else {
            Icon::CHEVRON_DOWN
        },
        12.0,
        if open || hovered { p.accent } else { p.muted },
    );
}

fn paint_page_module_switcher(
    list: &mut DrawList,
    state: &State,
    body: Rect,
    current_module: ModuleKind,
    p: &Palette,
) {
    let (card, clip, _, chips) = super::geometry::module_switcher_chips(body, state.options_scroll);
    let hint = mochi_i18n::text("ui.desktop_cards.console.switch_page_module_hint");
    let show_hint = card.width() >= 340.0;
    let hint_w = if show_hint {
        text::measure(hint, TextStyle::Tiny).min(card.width() * 0.55) + 8.0
    } else {
        0.0
    };
    chrome::section_card(
        list,
        card,
        Some(mochi_i18n::text(
            "ui.desktop_cards.console.switch_page_module",
        )),
        hint_w,
        p,
    );
    if show_hint {
        list.text_aligned(
            Rect::new(
                card.right - CARD_PAD_X - hint_w,
                card.top + 9.0,
                card.right - CARD_PAD_X,
                card.top + 33.0,
            ),
            text::ellipsize(hint, TextStyle::Tiny, hint_w),
            TextStyle::Tiny,
            p.muted,
            Align::Trailing,
        );
    }
    list.push_clip(clip);
    for (rect, module) in chips {
        let hit = Hit::PageModule(module);
        let selected = module == current_module;
        let hovered = state.is_hovered(hit, rect);
        let focused = state.focused == Some(hit);
        chrome::button(
            list,
            rect,
            Some(module_icon(module)),
            module.label(),
            if selected {
                ButtonTone::AccentSoft
            } else {
                ButtonTone::Secondary
            },
            hovered,
            focused,
            p,
        );
    }
    list.pop_clip();
}

fn paint_footer(list: &mut DrawList, state: &State, layout: &Layout, p: &Palette) {
    let r = layout.footer;
    if state.embedded {
        list.rounded_rect_alpha(
            r,
            0.0,
            p.surface_elevated,
            if theme::is_dark(p) { 0.42 } else { 0.55 },
        );
    }
    list.hline(r.left, r.right, r.top, p.border);
    let controls: Vec<_> = layout
        .paint_controls
        .iter()
        .filter(|(rect, hit)| {
            rect.top >= r.top && matches!(hit, Hit::Cancel | Hit::Save | Hit::SaveKeepOpen)
        })
        .collect();
    let controls_left = controls
        .iter()
        .map(|(rect, _)| rect.left)
        .reduce(f32::min)
        .unwrap_or(r.right);
    let show_dirty_dot = state.error.is_none() && state.dirty;
    let message = state.error.as_deref().unwrap_or(if state.dirty {
        mochi_i18n::text("ui.desktop_cards.manager.unsaved_changes")
    } else if state.embedded {
        ""
    } else {
        mochi_i18n::text("ui.desktop_cards.manager.save_or_apply_help")
    });
    let text_left = if show_dirty_dot {
        let dot_color = if theme::is_dark(p) {
            p.warning
        } else {
            theme::mix(0xf59e0b, p.warning, 0.58)
        };
        list.rounded_rect(
            Rect::from_size(r.left + 18.0, r.top + (r.height() - 6.0) * 0.5, 6.0, 6.0),
            3.0,
            dot_color,
        );
        r.left + 30.0
    } else {
        r.left + 18.0
    };
    let message_rect = Rect::new(
        text_left,
        r.top,
        (controls_left - 16.0).max(text_left + 1.0),
        r.bottom,
    );
    list.text(
        message_rect,
        text::ellipsize(message, TextStyle::Caption, message_rect.width()),
        TextStyle::Caption,
        if state.error.is_some() {
            p.danger
        } else if state.dirty {
            theme::mix(p.foreground, p.muted, 0.55)
        } else {
            p.muted
        },
    );
    let reset_disabled = state.embedded && !state.dirty;
    for (rect, hit) in controls {
        let (icon, label, tone, interactive) = match hit {
            Hit::Cancel => (
                Icon::ROTATE_CCW,
                if rect.width() > 48.0 {
                    mochi_i18n::text("ui.desktop_cards.console.reset_short")
                } else {
                    ""
                },
                if reset_disabled {
                    ButtonTone::Muted
                } else {
                    ButtonTone::Secondary
                },
                !reset_disabled,
            ),
            Hit::Save => (
                Icon::CHECK,
                if rect.width() > 48.0 {
                    mochi_i18n::text("ui.desktop_cards.console.apply_close_short")
                } else {
                    ""
                },
                ButtonTone::AccentSoft,
                true,
            ),
            Hit::SaveKeepOpen => (
                Icon::SAVE,
                if rect.width() > 40.0 {
                    mochi_i18n::text("ui.desktop_cards.common.save")
                } else {
                    ""
                },
                if state.embedded && !state.dirty {
                    ButtonTone::AccentSoft
                } else {
                    ButtonTone::Primary
                },
                true,
            ),
            _ => continue,
        };
        chrome::button(
            list,
            *rect,
            Some(icon),
            label,
            tone,
            interactive && state.is_hovered(*hit, *rect),
            interactive && state.focused == Some(*hit),
            p,
        );
    }
}

mod dialogs;
use dialogs::{paint_cancel_confirmation, paint_delete_confirmation};

fn is_hovering_card(state: &State, index: usize) -> bool {
    state.hovered_card == Some(index)
}

pub(super) fn module_icon(module: ModuleKind) -> Icon {
    match module {
        ModuleKind::Home => Icon::HOME,
        ModuleKind::Schedule => Icon::CALENDAR_DAYS,
        ModuleKind::Inbox => Icon::INBOX,
        ModuleKind::QuickNote => Icon::PENCIL_LINE,
        ModuleKind::Recent => Icon::HISTORY,
        ModuleKind::Favorites => Icon::STAR,
        ModuleKind::Knowledge => Icon::BOOK_OPEN,
        ModuleKind::Document => Icon::FILE_TEXT,
        ModuleKind::Base => Icon::TABLE,
        ModuleKind::Canvas => Icon::LAYOUT_GRID,
        ModuleKind::QuickNav => Icon::LINK2,
        ModuleKind::Exam => Icon::FILE_TEXT,
        ModuleKind::Ai => Icon::BOT,
        ModuleKind::Templates => Icon::FILE_PLUS,
        ModuleKind::Automations => Icon::GIT_BRANCH,
        ModuleKind::Pomodoro => Icon::TIMER,
        ModuleKind::AgentConfig => Icon::SETTINGS2,
        ModuleKind::Custom | ModuleKind::Shortcuts => Icon::LAYOUT_GRID,
        ModuleKind::Clock => Icon::CLOCK,
        ModuleKind::Folder => Icon::FOLDER_OPEN,
        ModuleKind::Search => Icon::SEARCH,
    }
}

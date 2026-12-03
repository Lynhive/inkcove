use super::*;

pub(super) fn paint_editor(
    list: &mut DrawList,
    state: &mut State,
    layout: &Layout,
    base_p: &Palette,
    p: &Palette,
) {
    let body = layout.right_body;
    if state.creating.is_some() {
        list.text(
            Rect::new(body.left, body.top + 4.0, body.right, body.top + 34.0),
            mochi_i18n::text("ui.desktop_cards.manager.select_module"),
            TextStyle::Large,
            p.foreground,
        );
        paint_templates(list, state, layout, p);
        return;
    }
    let Some(card) = state.selected_card_ref() else {
        list.text(
            Rect::new(body.left, body.top + 30.0, body.right, body.top + 62.0),
            mochi_i18n::text("ui.desktop_cards.manager.select_card"),
            TextStyle::Large,
            p.foreground,
        );
        list.text(
            Rect::new(body.left, body.top + 68.0, body.right, body.top + 102.0),
            mochi_i18n::text("ui.desktop_cards.manager.pages_help"),
            TextStyle::Caption,
            p.muted,
        );
        return;
    };
    let card_enabled = card.enabled;
    let card_locked = card.locked;
    let pages = card.pages.clone();

    // 1. 紧凑卡片名称输入框 + 状态胶囊
    let name_focused = state.focus_field == Some(crate::ui::desktop_cards::Field::CardName);
    let name_hovered = state.is_hovered(Hit::CardName, layout.card_name);
    chrome::input_well(list, layout.card_name, name_focused, name_hovered, p);
    let name_right_pad = if !name_focused && layout.card_name.width() >= 96.0 {
        26.0
    } else {
        10.0
    };
    state.card_name.paint(
        list,
        layout.card_name,
        name_focused,
        p,
        chrome::bare_field_look(10.0, name_right_pad, None),
    );
    if !name_focused && layout.card_name.width() >= 96.0 {
        list.icon_centered(
            Rect::new(
                layout.card_name.right - 24.0,
                layout.card_name.top,
                layout.card_name.right - 4.0,
                layout.card_name.bottom,
            ),
            Icon::PENCIL_LINE,
            12.0,
            if name_hovered { p.accent } else { p.muted },
        );
    }

    if let Some(index) = state.selected_card {
        for (rect, hit) in crate::ui::desktop_cards::geometry::editor_status_rects(body, index) {
            let wide = rect.width() >= 56.0;
            let (icon, label, tone) = match hit {
                Hit::CardVisible(_) => (
                    if card_enabled {
                        Icon::EYE
                    } else {
                        Icon::EYE_OFF
                    },
                    if wide {
                        mochi_i18n::text(if card_enabled {
                            "ui.desktop_cards.console.card_shown"
                        } else {
                            "ui.desktop_cards.console.card_hidden"
                        })
                    } else {
                        ""
                    },
                    if card_enabled {
                        ButtonTone::AccentSoft
                    } else {
                        ButtonTone::Secondary
                    },
                ),
                Hit::CardLock(_) => (
                    if card_locked {
                        Icon::LOCK
                    } else {
                        Icon::LOCK_OPEN
                    },
                    if wide {
                        mochi_i18n::text(if card_locked {
                            "ui.desktop_cards.console.card_locked_short"
                        } else {
                            "ui.desktop_cards.console.card_unlocked_short"
                        })
                    } else {
                        ""
                    },
                    if card_locked {
                        ButtonTone::AccentSoft
                    } else {
                        ButtonTone::Secondary
                    },
                ),
                _ => continue,
            };
            chrome::button(
                list,
                rect,
                Some(icon),
                label,
                tone,
                state.is_hovered(hit, rect),
                state.focused == Some(hit),
                p,
            );
        }
    }

    // 一级页签包括外观、分页和设计工作台，底部指示线标出当前页签。
    let tab_count = if crate::ui::desktop_cards::studio::enabled(state) {
        3
    } else {
        2
    };
    let _bar = crate::ui::desktop_cards::geometry::editor_tabs_bar(body, tab_count);
    let dark = theme::is_dark(p);
    for (i, (icon, label)) in [
        (
            Icon::PALETTE,
            mochi_i18n::text("ui.desktop_cards.manager.appearance"),
        ),
        (
            Icon::LAYOUT_GRID,
            mochi_i18n::text("ui.desktop_cards.manager.pages"),
        ),
        (
            Icon::SETTINGS2,
            mochi_i18n::text("ui.desktop_cards.manager.design_studio"),
        ),
    ]
    .into_iter()
    .enumerate()
    .filter(|(i, _)| *i < 2 || crate::ui::desktop_cards::studio::enabled(state))
    {
        let r = crate::ui::desktop_cards::geometry::editor_tab_rect(body, i, tab_count);
        let hit = Hit::EditorTab(i as u8);
        let selected = state.editor_tab == i as u8;
        let hovered = state.is_hovered(hit, r);
        if hovered && !selected {
            list.rounded_rect_alpha(
                r.inset(Edges::xy(2.0, 2.0)),
                CONTROL_RADIUS,
                p.foreground,
                if dark { 0.08 } else { 0.045 },
            );
        }
        if state.focused == Some(hit) {
            list.rounded_border(r.inset(Edges::xy(2.0, 2.0)), CONTROL_RADIUS, p.accent);
        }
        let fg = if selected {
            p.accent_text()
        } else if hovered {
            p.foreground
        } else {
            p.muted
        };
        let text_w = text::measure(label, TextStyle::Label).min((r.width() - 28.0).max(1.0));
        let start_x = r.left + ((r.width() - (18.0 + text_w)) * 0.5).max(6.0);
        list.icon_centered(
            Rect::from_size(start_x, r.top + (r.height() - 16.0) * 0.5, 15.0, 16.0),
            icon,
            13.5,
            if selected { p.accent } else { fg },
        );
        list.text_run(
            Rect::new(start_x + 18.0, r.top, r.right - 4.0, r.bottom),
            text::ellipsize(label, TextStyle::Label, (r.right - start_x - 22.0).max(1.0)),
            TextStyle::Label,
            fg,
            Align::Leading,
            if selected {
                text::Emphasis::Bold
            } else {
                text::Emphasis::None
            },
        );
        if selected {
            list.rounded_rect(
                Rect::new(
                    r.left + 8.0,
                    body.top + 76.5,
                    r.right - 8.0,
                    body.top + 79.0,
                ),
                1.25,
                p.accent,
            );
        }
    }
    list.hline(
        body.left,
        body.right,
        body.top + 79.0,
        theme::mix(p.border, p.surface, 0.35),
    );

    if state.editor_tab == 2 {
        crate::ui::desktop_cards::studio::paint(list, state, body, p);
        return;
    }

    // 3A. 外观页签：三张清晰分组卡片（位置与尺寸 / 外观 / 版式与交互细节）
    if layout.appearance_open {
        list.push_clip(layout.options_view);
        crate::ui::desktop_cards::appearance::paint(
            list,
            state,
            layout.appearance_body,
            layout.preview_pane.is_empty(),
            base_p,
        );
        if let (Some((first, _)), Some((last, _))) =
            (layout.option_rows.first(), layout.option_rows.last())
        {
            let pref_card = Rect::new(
                layout.options_body.left,
                first.top - crate::ui::desktop_cards::geometry::APPEARANCE_PREF_HEADER_H,
                layout.options_body.right,
                last.bottom + 6.0,
            );
            chrome::section_card(
                list,
                pref_card,
                Some(mochi_i18n::text("ui.desktop_cards.console.layout_section")),
                0.0,
                p,
            );
            for (rect, index) in &layout.option_rows {
                crate::ui::desktop_cards::preferences::paint(list, state, *rect, *index, base_p);
            }
        }
        list.pop_clip();
        return;
    }

    // 3B. 分页页签：轻量扁平分页条（去除外层重框，仅保留单层页签卡片）
    let tabs_rail = Rect::new(
        layout.page_tabs.left,
        layout.page_tabs.top,
        (layout.page_tabs.right - 106.0).max(layout.page_tabs.left + 1.0),
        layout.page_tabs.bottom,
    );
    list.push_clip(tabs_rail.inset(Edges::xy(2.0, 0.0)));
    if pages.is_empty() {
        list.text(
            tabs_rail.inset(Edges::xy(10.0, 0.0)),
            mochi_i18n::text("ui.desktop_cards.manager.no_pages"),
            TextStyle::Caption,
            p.muted,
        );
    }
    let mut max_tab_right = tabs_rail.left;
    for (rect, index) in &layout.page_rows {
        let Some(page) = pages.get(*index) else {
            continue;
        };
        max_tab_right = max_tab_right.max(rect.right);
        let selected = state.selected_page == Some(*index);
        let hovered = state.is_hovered(Hit::Page(*index), *rect);
        let inner = rect.inset(Edges::xy(1.0, 1.0));
        if selected {
            list.rounded_rect_alpha(
                inner,
                CONTROL_RADIUS,
                if dark {
                    theme::mix(p.accent, p.surface_elevated, 0.22)
                } else {
                    p.selection_background()
                },
                0.96,
            );
            list.rounded_border(
                inner,
                CONTROL_RADIUS,
                if state.focused == Some(Hit::Page(*index)) {
                    p.accent
                } else {
                    p.selection_border()
                },
            );
        } else if hovered {
            list.rounded_rect_alpha(
                inner,
                CONTROL_RADIUS,
                p.foreground,
                if dark { 0.09 } else { 0.055 },
            );
        } else {
            list.rounded_rect_alpha(
                inner,
                CONTROL_RADIUS,
                p.foreground,
                if dark { 0.04 } else { 0.025 },
            );
        }
        list.icon_centered(
            Rect::from_size(rect.left + 7.0, rect.top + 8.0, 15.0, 16.0),
            module_icon(page.module),
            12.0,
            if selected { p.accent } else { p.muted },
        );
        let title_left = rect.left + 25.0;
        let title_right = (rect.right - 28.0).max(title_left + 1.0);
        list.text(
            Rect::new(title_left, rect.top, title_right, rect.bottom),
            text::ellipsize(
                &page.title,
                TextStyle::Caption,
                (title_right - title_left).max(1.0),
            ),
            TextStyle::Caption,
            if selected {
                p.accent_text()
            } else {
                p.foreground
            },
        );
        if let Some((delete, hit)) = layout
            .paint_controls
            .iter()
            .find(|(_, hit)| *hit == Hit::PageDelete(*index))
        {
            let del_hot = state.is_hovered(*hit, *delete) || state.focused == Some(*hit);
            if del_hot {
                list.rounded_rect_alpha(*delete, 5.0, p.danger, 0.14);
            }
            list.icon_centered(
                *delete,
                Icon::X,
                11.0,
                if del_hot { p.danger } else { p.muted },
            );
        }
    }
    if !pages.is_empty() && tabs_rail.right - max_tab_right >= 124.0 {
        list.text_aligned(
            Rect::new(
                max_tab_right + 8.0,
                tabs_rail.top,
                tabs_rail.right - 10.0,
                tabs_rail.bottom,
            ),
            mochi_i18n::text("ui.desktop_cards.manager.rename_tab_hint"),
            TextStyle::Tiny,
            p.muted,
            Align::Trailing,
        );
    }
    list.pop_clip();

    for (rect, hit) in &layout.paint_controls {
        let (icon, tone) = match hit {
            Hit::AddPage => (Icon::PLUS, ButtonTone::AccentSoft),
            Hit::PageUp(_) | Hit::PageScroll(-1) => (Icon::CHEVRON_LEFT, ButtonTone::Secondary),
            Hit::PageDown(_) | Hit::PageScroll(1) => (Icon::CHEVRON_RIGHT, ButtonTone::Secondary),
            _ => continue,
        };
        chrome::button(
            list,
            *rect,
            Some(icon),
            "",
            tone,
            state.is_hovered(*hit, *rect),
            state.focused == Some(*hit),
            p,
        );
    }
    if state.focus_field == Some(crate::ui::desktop_cards::Field::PageName) {
        chrome::input_well(list, layout.page_name, true, false, p);
        state.page_name.paint(
            list,
            layout.page_name,
            true,
            p,
            chrome::bare_field_look(8.0, 8.0, None),
        );
    }
    paint_options(list, state, layout, base_p, p);
}

//! 独立的整理器编辑器，不依赖组合画布。
use super::{
    chrome::{self, ButtonTone},
    *,
};
use crate::ui::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Edges,
    theme::{self, Palette},
};
fn button_columns(area: Rect) -> usize {
    (area.width() / 76.0).floor().clamp(1.0, 7.0) as usize
}
fn header_height(area: Rect) -> f32 {
    160.0 + (7usize.div_ceil(button_columns(area)) - 1) as f32 * 34.0
}
fn tiles(state: &State, area: Rect) -> Vec<(Rect, usize)> {
    let Some(page) = state.selected_page_ref() else {
        return vec![];
    };
    let columns = page.presentation.columns.max(1) as usize;
    let height = page.presentation.grid_height.max(48) as f32;
    page.studio
        .nodes
        .iter()
        .enumerate()
        .map(|(i, _)| {
            (
                Rect::from_size(
                    area.left + (i % columns) as f32 * area.width() / columns as f32,
                    area.top + header_height(area) + (i / columns) as f32 * height
                        - state.options_scroll,
                    area.width() / columns as f32,
                    height,
                ),
                i,
            )
        })
        .collect()
}
pub(super) fn height(state: &State, area: Rect) -> f32 {
    state.selected_page_ref().map_or(header_height(area), |p| {
        header_height(area)
            + p.studio
                .nodes
                .len()
                .div_ceil(p.presentation.columns.max(1) as usize) as f32
                * p.presentation.grid_height.max(48) as f32
    })
}
pub(super) fn controls(state: &State, area: Rect) -> Vec<(Rect, Hit)> {
    let mut hits = tiles(state, area)
        .into_iter()
        .map(|(r, i)| (r, Hit::ShortcutSelect(i)))
        .collect::<Vec<_>>();
    let top = area.top - state.options_scroll;
    if let Some(i) = state.studio_editor.selected.filter(|&i| {
        state
            .selected_page_ref()
            .is_some_and(|p| i < p.studio.nodes.len())
    }) {
        hits.extend([
            (
                Rect::new(area.left + 50.0, top + 5.0, area.right - 4.0, top + 37.0),
                Hit::EditPreference(Field::ShortcutName(i)),
            ),
            (
                Rect::new(area.left + 50.0, top + 46.0, area.right - 4.0, top + 78.0),
                Hit::EditPreference(Field::ShortcutTarget(i)),
            ),
        ]);
        for (n, h) in [
            Hit::ShortcutMove(-1),
            Hit::ShortcutMove(1),
            Hit::ShortcutDelete,
            Hit::ItemColor(false, Some(i)),
            Hit::ItemColor(true, Some(i)),
            Hit::ResetItemColor(false, Some(i)),
            Hit::ResetItemColor(true, Some(i)),
        ]
        .into_iter()
        .enumerate()
        {
            hits.push((
                Rect::from_size(
                    area.left + (n % button_columns(area)) as f32 * 76.0,
                    top + 90.0 + (n / button_columns(area)) as f32 * 34.0,
                    70.0,
                    30.0,
                ),
                h,
            ));
        }
    }
    hits
}
pub(super) fn paint(list: &mut DrawList, state: &mut State, area: Rect, p: &Palette) {
    let Some(page) = state.selected_page_ref().cloned() else {
        return;
    };
    list.push_clip(area);
    let top = area.top - state.options_scroll;
    let controls = controls(state, area);
    if state.studio_editor.selected.is_none() {
        list.text(
            Rect::new(area.left + 4.0, top + 20.0, area.right - 4.0, top + 62.0),
            mochi_i18n::text("ui.desktop_cards.shortcuts.help"),
            TextStyle::Label,
            p.foreground,
        );
    }
    list.text(
        Rect::new(
            area.left + 4.0,
            top + header_height(area) - 34.0,
            area.right - 4.0,
            top + header_height(area) - 10.0,
        ),
        mochi_i18n::text("ui.desktop_cards.shortcuts.instructions"),
        TextStyle::Caption,
        p.muted,
    );
    for (r, hit) in controls {
        match hit {
            Hit::ShortcutSelect(i) => {
                let n = &page.studio.nodes[i];
                let r = r.inset(Edges::xy(4.0, 4.0));
                let style = page
                    .item_styles
                    .get(&format!("node:{}", n.id))
                    .cloned()
                    .unwrap_or_default()
                    .over(&mochi_core::desktop_cards::ItemStyle {
                        foreground: page.presentation.item_foreground,
                        background: page.presentation.item_background,
                    });
                let bg = style.background.unwrap_or(p.surface);
                let fg = style.foreground.unwrap_or_else(|| {
                    if style.background.is_some() {
                        if ((bg >> 16) & 255) * 299 + ((bg >> 8) & 255) * 587 + (bg & 255) * 114
                            < 145000
                        {
                            0xf0f2f4
                        } else {
                            0x252b32
                        }
                    } else {
                        p.foreground
                    }
                });
                if style.background.is_some() {
                    list.rounded_rect(r, 7.0, bg);
                } else {
                    list.rounded_rect_alpha(
                        r,
                        7.0,
                        if theme::is_dark(p) {
                            p.surface_elevated
                        } else {
                            0xffffff
                        },
                        0.84,
                    );
                }
                if state.studio_editor.selected == Some(i) || state.hover == Some(hit) {
                    list.rounded_rect_alpha(r, 7.0, p.accent, 0.10);
                }
                if page.presentation.grid_lines || state.studio_editor.selected == Some(i) {
                    list.rounded_border(
                        r,
                        7.0,
                        if state.studio_editor.selected == Some(i) {
                            p.accent
                        } else {
                            chrome::card_border_color(p)
                        },
                    );
                }
                let y = r.top + (r.height() - 60.0).max(0.0) / 2.0;
                if page.presentation.show_icons {
                    if let Some(path) =
                        crate::desktop_window::shortcut_icon::path(&state.icon_workspace, &n.target)
                    {
                        list.image(
                            Rect::from_size((r.left + r.right) / 2.0 - 15.0, y, 30.0, 30.0),
                            path,
                            &n.title,
                        );
                    } else {
                        list.icon_centered(
                            Rect::from_size(r.left, y, r.width(), 30.0),
                            Icon::FILE_TEXT,
                            26.0,
                            fg,
                        );
                    }
                }
                if page.presentation.show_names {
                    list.text_aligned(
                        Rect::new(
                            r.left + 5.0,
                            if page.presentation.show_icons {
                                y + 34.0
                            } else {
                                r.top
                            },
                            r.right - 5.0,
                            if page.presentation.show_icons {
                                y + 60.0
                            } else {
                                r.bottom
                            },
                        ),
                        crate::ui::text::ellipsize(&n.title, TextStyle::Label, r.width() - 10.0),
                        TextStyle::Label,
                        fg,
                        Align::Center,
                    );
                }
            }
            Hit::EditPreference(field) => {
                let (label, value) = match field {
                    Field::ShortcutName(i) => (
                        mochi_i18n::text("ui.desktop_cards.shortcuts.name"),
                        page.studio.nodes[i].title.as_str(),
                    ),
                    Field::ShortcutTarget(i) => (
                        mochi_i18n::text("ui.desktop_cards.shortcuts.path"),
                        page.studio.nodes[i].target.as_str(),
                    ),
                    _ => continue,
                };
                list.text(
                    Rect::new(area.left, r.top, r.left - 6.0, r.bottom),
                    label,
                    TextStyle::Caption,
                    p.muted,
                );
                let focused = state.focus_field == Some(field);
                let hovered = state.hover == Some(hit);
                chrome::input_well(list, r, focused, hovered, p);
                if focused {
                    state.preference_text.paint(
                        list,
                        r,
                        true,
                        p,
                        chrome::bare_field_look(8.0, 8.0, None),
                    );
                } else {
                    list.text(
                        Rect::new(r.left + 8.0, r.top, r.right - 8.0, r.bottom),
                        crate::ui::text::ellipsize(value, TextStyle::Label, r.width() - 16.0),
                        TextStyle::Label,
                        p.foreground,
                    );
                }
            }
            _ => {
                let (label, tone) = match hit {
                    Hit::ShortcutMove(-1) => (
                        mochi_i18n::text("ui.desktop_cards.shortcuts.move_up"),
                        ButtonTone::Secondary,
                    ),
                    Hit::ShortcutMove(_) => (
                        mochi_i18n::text("ui.desktop_cards.shortcuts.move_down"),
                        ButtonTone::Secondary,
                    ),
                    Hit::ShortcutDelete => (
                        mochi_i18n::text("ui.desktop_cards.common.delete"),
                        ButtonTone::DangerSoft,
                    ),
                    Hit::ItemColor(false, _) => (
                        mochi_i18n::text("ui.desktop_cards.shortcuts.text_color"),
                        ButtonTone::Secondary,
                    ),
                    Hit::ItemColor(true, _) => (
                        mochi_i18n::text("ui.desktop_cards.shortcuts.background_color"),
                        ButtonTone::Secondary,
                    ),
                    Hit::ResetItemColor(false, _) => (
                        mochi_i18n::text("ui.desktop_cards.shortcuts.reset_text_color"),
                        ButtonTone::Secondary,
                    ),
                    Hit::ResetItemColor(true, _) => (
                        mochi_i18n::text("ui.desktop_cards.shortcuts.reset_background_color"),
                        ButtonTone::Secondary,
                    ),
                    _ => ("", ButtonTone::Secondary),
                };
                chrome::button(
                    list,
                    r,
                    None,
                    label,
                    tone,
                    state.hover == Some(hit),
                    state.focused == Some(hit),
                    p,
                );
            }
        }
    }
    list.pop_clip();
}

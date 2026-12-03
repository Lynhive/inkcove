//! 搜索、待办与速记的行内输入栏。

use super::painting::{content_rect, is_glass, palette, scaled};
use super::{Hit, InputMode, Spec, View};
use crate::ui::draw::{Align, DrawList};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::theme;
use mochi_core::desktop_cards::{Interaction, Module};

pub(super) const SEARCH_BAR_OFFSET: f32 = 42.0;
pub(super) const SEARCH_SUBTITLE_OFFSET: f32 = 22.0;
pub(super) const QUICK_NOTE_BAR_OFFSET: f32 = 40.0;
pub(super) const SCHEDULE_ADD_BAR_OFFSET: f32 = 38.0;

pub(super) fn has_search_bar(spec: &Spec, view: &View) -> bool {
    !spec.appearance.capsule && view.module == Some(Module::Search)
}

pub(super) fn has_quick_note_bar(spec: &Spec, view: &View) -> bool {
    !spec.appearance.capsule
        && view.interaction == Interaction::Smart
        && matches!(view.module, Some(Module::QuickNote | Module::Inbox))
}

pub(super) fn has_schedule_add_bar(spec: &Spec, view: &View) -> bool {
    !spec.appearance.capsule
        && view.interaction == Interaction::Smart
        && view.module == Some(Module::Schedule)
}

pub(super) fn search_bar_rect(spec: &Spec, view: &View, a: Rect) -> Rect {
    let b = content_rect(spec, view, a);
    Rect::from_size(b.left, b.top + 2.0, b.width().max(0.0), 34.0)
}

pub(super) fn quick_note_bar_rect(spec: &Spec, view: &View, a: Rect) -> Rect {
    let b = content_rect(spec, view, a);
    Rect::from_size(b.left, b.top + 2.0, b.width().max(0.0), 32.0)
}

pub(super) fn schedule_add_bar_rect(spec: &Spec, view: &View, a: Rect) -> Rect {
    let b = content_rect(spec, view, a);
    Rect::new(
        b.left,
        (b.bottom - 32.0).max(b.top),
        b.right.max(b.left),
        b.bottom.max(b.top),
    )
}

/// 当前激活的行内输入框矩形（供 Win32 `EDIT` 定位与 `composer` 绘制使用）。
pub(super) fn active_inline_box(
    spec: &Spec,
    view: &View,
    a: Rect,
    mode: InputMode,
) -> Option<Rect> {
    match mode {
        InputMode::Search if has_search_bar(spec, view) => Some(search_bar_rect(spec, view, a)),
        InputMode::QuickNote if has_quick_note_bar(spec, view) => {
            Some(quick_note_bar_rect(spec, view, a))
        }
        InputMode::AddTask if has_schedule_add_bar(spec, view) => {
            Some(schedule_add_bar_rect(spec, view, a))
        }
        _ => None,
    }
}

/// 输入文字的内部绘制区（避开左侧搜索/加号图标与右侧清空按钮）。
pub(super) fn inline_text_inner(box_rect: Rect, mode: InputMode, has_clear: bool) -> Rect {
    let left_pad = match mode {
        InputMode::Search => 30.0,
        InputMode::AddTask | InputMode::QuickNote => 28.0,
        _ => 10.0,
    };
    let right_pad = if mode == InputMode::Search && has_clear {
        28.0
    } else {
        10.0
    };
    Rect::new(
        (box_rect.left + left_pad).min(box_rect.right),
        box_rect.top + 4.0,
        (box_rect.right - right_pad).max(box_rect.left),
        (box_rect.bottom - 4.0).max(box_rect.top + 4.0),
    )
}

fn header_bottom(_spec: &Spec, _view: &View, b: Rect) -> f32 {
    b.top + 2.0
}

/// 附加在列表页上的固定热区（搜索框、日程底部新建、小记行内速记）。
pub(super) fn inline_controls(spec: &Spec, view: &View, a: Rect) -> Vec<(Rect, Hit)> {
    let mut hits = Vec::new();
    if has_search_bar(spec, view) {
        let bar = search_bar_rect(spec, view, a);
        if !view.search_query.is_empty() && bar.width() >= 64.0 {
            let clear = Rect::from_size(bar.right - 26.0, bar.top + 4.0, 22.0, 26.0);
            hits.push((clear, Hit::SearchClear));
            hits.push((
                Rect::new(bar.left, bar.top, clear.left, bar.bottom),
                Hit::InlineInput(InputMode::Search),
            ));
        } else {
            hits.push((bar, Hit::InlineInput(InputMode::Search)));
        }
    }
    if has_quick_note_bar(spec, view) {
        hits.push((
            quick_note_bar_rect(spec, view, a),
            Hit::InlineInput(InputMode::QuickNote),
        ));
    }
    if has_schedule_add_bar(spec, view) {
        hits.push((
            schedule_add_bar_rect(spec, view, a),
            Hit::InlineInput(InputMode::AddTask),
        ));
    }
    hits
}

pub(super) fn paint_inline_bars(
    list: &mut DrawList,
    spec: &Spec,
    view: &View,
    a: Rect,
    hover: Option<&Hit>,
) {
    let p = palette(spec);
    let glass = is_glass(spec);
    if has_search_bar(spec, view) {
        let bar = search_bar_rect(spec, view, a);
        let active = view.active_input == InputMode::Search;
        let hovered = hover == Some(&Hit::InlineInput(InputMode::Search));
        paint_input_shell(list, bar, active, hovered, glass, &p);
        list.icon_centered(
            Rect::from_size(bar.left + 6.0, bar.top, 22.0, bar.height()),
            Icon::SEARCH,
            14.0,
            if active { p.accent } else { p.muted },
        );
        if !active {
            let inner = inline_text_inner(bar, InputMode::Search, !view.search_query.is_empty());
            let (label, color) = if view.search_query.is_empty() {
                (
                    mochi_i18n::text("ui.desktop_cards.console.search_placeholder"),
                    p.muted,
                )
            } else {
                (view.search_query.as_str(), p.foreground)
            };
            scaled(list, inner, label, 13.0, color, Align::Leading);
        }
        if !view.search_query.is_empty() && bar.width() >= 64.0 {
            let clear = Rect::from_size(bar.right - 26.0, bar.top + 4.0, 22.0, 26.0);
            if hover == Some(&Hit::SearchClear) {
                list.rounded_rect_alpha(clear, 6.0, p.foreground, 0.08);
            }
            list.icon_centered(clear, Icon::X, 12.0, p.muted);
        }
        if !view.subtitle.trim().is_empty() {
            scaled(
                list,
                Rect::from_size(bar.left + 2.0, bar.bottom + 4.0, bar.width().max(1.0), 18.0),
                &view.subtitle,
                11.5,
                p.muted,
                Align::Leading,
            );
        }
    }

    if has_quick_note_bar(spec, view) {
        let bar = quick_note_bar_rect(spec, view, a);
        let active = view.active_input == InputMode::QuickNote;
        let hovered = hover == Some(&Hit::InlineInput(InputMode::QuickNote));
        paint_input_shell(list, bar, active, hovered, glass, &p);
        list.icon_centered(
            Rect::from_size(bar.left + 5.0, bar.top, 22.0, bar.height()),
            Icon::PENCIL_LINE,
            13.5,
            if active { p.accent } else { p.muted },
        );
        if !active {
            let inner = inline_text_inner(bar, InputMode::QuickNote, false);
            scaled(
                list,
                inner,
                mochi_i18n::text("ui.desktop_cards.console.inline_quick_note"),
                13.0,
                p.muted,
                Align::Leading,
            );
        }
    }

    if has_schedule_add_bar(spec, view) {
        let bar = schedule_add_bar_rect(spec, view, a);
        let active = view.active_input == InputMode::AddTask;
        let hovered = hover == Some(&Hit::InlineInput(InputMode::AddTask));
        paint_input_shell(list, bar, active, hovered, glass, &p);
        list.icon_centered(
            Rect::from_size(bar.left + 5.0, bar.top, 22.0, bar.height()),
            Icon::PLUS,
            14.0,
            if active || hovered { p.accent } else { p.muted },
        );
        if !active {
            let inner = inline_text_inner(bar, InputMode::AddTask, false);
            scaled(
                list,
                inner,
                mochi_i18n::text("ui.desktop_cards.console.inline_add_task"),
                13.0,
                if hovered { p.foreground } else { p.muted },
                Align::Leading,
            );
        }
    }
}

fn paint_input_shell(
    list: &mut DrawList,
    bar: Rect,
    active: bool,
    hovered: bool,
    glass: bool,
    p: &theme::Palette,
) {
    let fill_alpha = if active {
        if glass {
            0.14
        } else {
            0.08
        }
    } else if hovered {
        if glass {
            0.10
        } else {
            0.06
        }
    } else if glass {
        0.07
    } else {
        0.04
    };
    list.rounded_rect_alpha(bar, 8.0, p.foreground, fill_alpha);
    list.rounded_border(
        bar,
        8.0,
        if active {
            p.accent
        } else if hovered {
            theme::mix(p.accent, p.border, 0.35)
        } else {
            p.border
        },
    );
}

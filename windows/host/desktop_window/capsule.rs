//! 桌面卡片胶囊布局与番茄钟倒计时。

use super::painting::{is_glass, palette, scaled};
use super::{Hit, Spec, View};
use crate::ui::draw::{Align, DrawList, TextStyle};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use mochi_core::desktop_cards::Module;

pub(super) fn controls(
    _spec: &Spec,
    view: &View,
    a: Rect,
    reveal_chrome: bool,
) -> Vec<(Rect, Hit)> {
    let mut hits = Vec::new();
    let right_reserved = if reveal_chrome { 96.0 } else { 38.0 };
    let action_x = a.right - right_reserved - 26.0;
    if action_x <= a.left + 92.0 {
        return hits;
    }
    let btn = Rect::from_size(action_x, a.top + (a.height() - 24.0) * 0.5, 24.0, 24.0);
    if let Some(Module::Pomodoro) = view.module {
        hits.push((btn, Hit::Timer(false)));
    }
    hits
}

pub(super) fn paint(
    list: &mut DrawList,
    spec: &Spec,
    view: &View,
    a: Rect,
    hover: Option<&Hit>,
    reveal_chrome: bool,
) {
    let p = palette(spec);
    let glass = is_glass(spec);
    let right_reserved = if reveal_chrome { 96.0 } else { 38.0 };
    let quick_btn = controls(spec, view, a, reveal_chrome).into_iter().next();
    let content_right = quick_btn
        .as_ref()
        .map_or(a.right - right_reserved, |(r, _)| r.left - 6.0);

    match view.module {
        Some(Module::Pomodoro) => {
            let timer_text = if view.live.timer.trim().is_empty() {
                "25:00"
            } else {
                view.live.timer.trim()
            };
            let badge =
                Rect::from_size(a.left + 10.0, a.top + (a.height() - 22.0) * 0.5, 22.0, 22.0);
            list.rounded_rect_alpha(
                badge,
                11.0,
                0xef4444,
                if view.live.running { 0.20 } else { 0.12 },
            );
            list.text_aligned(badge, "🍅", TextStyle::Body, p.foreground, Align::Center);

            let time_rect = Rect::new(
                badge.right + 6.0,
                a.top,
                (badge.right + 68.0).min(content_right),
                a.bottom,
            );
            list.text_aligned(
                time_rect,
                timer_text,
                TextStyle::Body16,
                if view.live.running {
                    p.accent
                } else {
                    p.foreground
                },
                Align::Leading,
            );

            let sub_left = time_rect.right + 4.0;
            if content_right - sub_left >= 36.0 {
                let phase = view
                    .rows
                    .iter()
                    .find(|r| r.id == "pomodoro:status")
                    .map(|r| r.title.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(if view.live.running {
                        "专注中"
                    } else {
                        "番茄钟"
                    });
                scaled(
                    list,
                    Rect::new(sub_left, a.top, content_right, a.bottom),
                    phase,
                    12.0,
                    p.muted,
                    Align::Leading,
                );
            }
        }
        _ => {
            let icon = view
                .module
                .map(super::module_icon_glyph)
                .unwrap_or(Icon::LAYOUT_GRID);
            list.icon_centered(
                Rect::from_size(a.left + 10.0, a.top, 24.0, a.height()),
                icon,
                16.0,
                p.accent,
            );
            let count = view.rows.len();
            let count_w = if count > 0 { 32.0 } else { 0.0 };
            let title_right = (content_right - count_w).max(a.left + 38.0);
            scaled(
                list,
                Rect::new(a.left + 38.0, a.top, title_right, a.bottom),
                &spec.title,
                14.0,
                p.foreground,
                Align::Leading,
            );
            if count > 0 && content_right - title_right >= 24.0 {
                let pill = Rect::from_size(
                    content_right - 26.0,
                    a.top + (a.height() - 18.0) * 0.5,
                    24.0,
                    18.0,
                );
                list.rounded_rect_alpha(pill, 9.0, p.foreground, if glass { 0.08 } else { 0.06 });
                scaled(list, pill, &count.to_string(), 11.0, p.muted, Align::Center);
            }
        }
    }

    if let Some((btn_rect, btn_hit)) = quick_btn {
        let hovered = hover == Some(&btn_hit);
        list.rounded_rect_alpha(
            btn_rect,
            12.0,
            if hovered { p.accent } else { p.foreground },
            if hovered { 0.20 } else { 0.08 },
        );
        let icon = match btn_hit {
            Hit::Timer(_) => {
                if view.live.running {
                    Icon::PAUSE
                } else {
                    Icon::PLAY
                }
            }
            _ => Icon::PLAY,
        };
        list.icon_centered(btn_rect, icon, 12.0, p.foreground);
    }
}

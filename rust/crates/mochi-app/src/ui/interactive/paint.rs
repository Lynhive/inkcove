//! 互动页面绘制：工具栏、错误提示与原生页面元素。
use std::collections::HashMap;
use std::sync::Arc;

use super::layout::{Control, Item, PageLayout, Tone};
use super::runtime::Halt;
use super::scene::{Paint, Scene};
use super::validate::Issue;
use super::Hit;
use crate::ui::draw::{Align, DrawList, TextStyle};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::text::{self, Emphasis};
use crate::ui::theme::{self, Palette};

const BUTTON: f32 = 32.0;
const BANNER_H: f32 = 32.0;
const ISSUE_ROW_H: f32 = 28.0;
const PANEL_W: f32 = 360.0;

pub struct View<'a> {
    pub frame_area: Rect,
    pub body: Rect,
    pub origin: (f32, f32),
    pub title: String,
    pub embedded: bool,
    pub layout: &'a PageLayout,
    pub scenes: &'a HashMap<u32, Arc<Scene>>,
    pub backgrounds: &'a HashMap<u32, Paint>,
    pub default_background: Option<Paint>,
    pub issues: &'a [Issue],
    pub show_issues: bool,
    pub error: Option<&'a str>,
    pub error_count: usize,
    pub halted: Option<Halt>,
    pub scroll: f32,
    pub content_height: f32,
    pub pressed: Option<u32>,
}

fn toolbar_buttons(area: Rect) -> (Rect, Rect) {
    let top = area.top + 8.0;
    let open = Rect::new(
        area.right - 8.0 - BUTTON,
        top,
        area.right - 8.0,
        top + BUTTON,
    );
    let rerun = Rect::new(open.left - 4.0 - BUTTON, top, open.left - 4.0, top + BUTTON);
    (rerun, open)
}

fn issues_badge(area: Rect, count: usize) -> Rect {
    let (rerun, _) = toolbar_buttons(area);
    let label = issues_label(count);
    let w = text::measure(&label, TextStyle::Caption) + 36.0;
    Rect::new(
        rerun.left - 8.0 - w,
        rerun.top,
        rerun.left - 8.0,
        rerun.bottom,
    )
}

fn issues_label(count: usize) -> String {
    mochi_i18n::message(
        "surfaces.interactive.issues",
        &[("count", count.to_string())],
    )
}

pub fn issues_panel_rect(area: Rect, count: usize) -> Rect {
    let badge = issues_badge(area, count);
    let h = 44.0 + count as f32 * ISSUE_ROW_H + 12.0;
    let right = badge.right.max(area.left + PANEL_W);
    Rect::new(
        right - PANEL_W,
        badge.bottom + 6.0,
        right,
        badge.bottom + 6.0 + h,
    )
}

pub fn toolbar_hits(area: Rect, issue_count: usize) -> Vec<(Rect, Hit)> {
    let (rerun, open) = toolbar_buttons(area);
    let mut out = vec![(rerun, Hit::Rerun), (open, Hit::OpenExternal)];
    if issue_count > 0 {
        out.push((issues_badge(area, issue_count), Hit::Issues));
    }
    out
}

pub fn paint(list: &mut DrawList, v: &View<'_>, hover: Option<Hit>, p: &Palette) {
    let area = v.frame_area;
    list.push_clip(area);
    if v.embedded {
        list.rect(area, p.background);
        paint_body(list, v, hover, p);
        list.rounded_border(area, 0.0, p.border);
        list.pop_clip();
        return;
    }
    list.rect(area, p.background);
    paint_body(list, v, hover, p);
    paint_toolbar(list, v, hover, p);
    if v.show_issues && !v.issues.is_empty() {
        paint_issues(list, v, p);
    }
    list.pop_clip();
}

fn paint_toolbar(list: &mut DrawList, v: &View<'_>, hover: Option<Hit>, p: &Palette) {
    let area = v.frame_area;
    let bar = Rect::new(area.left, area.top, area.right, area.top + 48.0);
    list.rect(bar, p.background);
    let (rerun, open) = toolbar_buttons(area);
    let mut right_edge = rerun.left - 8.0;
    if !v.issues.is_empty() {
        let badge = issues_badge(area, v.issues.len());
        if hover == Some(Hit::Issues) || v.show_issues {
            list.hover_fill(badge, theme::RADIUS_CONTROL, p);
        }
        list.icon_centered(
            Rect::new(badge.left + 8.0, badge.top, badge.left + 24.0, badge.bottom),
            Icon::ALERT_TRIANGLE,
            14.0,
            p.warning,
        );
        list.text(
            Rect::new(
                badge.left + 28.0,
                badge.top,
                badge.right - 8.0,
                badge.bottom,
            ),
            issues_label(v.issues.len()),
            TextStyle::Caption,
            p.muted,
        );
        right_edge = badge.left - 8.0;
    }
    list.icon_centered(
        Rect::new(area.left + 16.0, bar.top, area.left + 34.0, bar.bottom),
        Icon::PLAY,
        16.0,
        p.muted,
    );
    let title_rect = Rect::new(
        area.left + 42.0,
        bar.top,
        right_edge.max(area.left + 42.0),
        bar.bottom,
    );
    list.text(
        title_rect,
        text::ellipsize(&v.title, TextStyle::Label, title_rect.width().max(0.0)),
        TextStyle::Label,
        p.foreground,
    );
    for (rect, icon, hit) in [
        (rerun, Icon::ROTATE_CW, Hit::Rerun),
        (open, Icon::EXTERNAL_LINK, Hit::OpenExternal),
    ] {
        if hover == Some(hit) {
            list.hover_fill(rect, theme::RADIUS_CONTROL, p);
        }
        list.icon_centered(rect, icon, 16.0, p.muted);
    }
    list.hline(area.left, area.right, area.top + 48.0, p.border);
}

fn paint_issues(list: &mut DrawList, v: &View<'_>, p: &Palette) {
    let rect = issues_panel_rect(v.frame_area, v.issues.len());
    list.popover_surface(rect, theme::RADIUS_DIALOG, p);
    list.text(
        Rect::new(
            rect.left + 16.0,
            rect.top + 8.0,
            rect.right - 16.0,
            rect.top + 36.0,
        ),
        mochi_i18n::text("surfaces.interactive.issues_title"),
        TextStyle::Label,
        p.foreground,
    );
    for (i, issue) in v.issues.iter().enumerate() {
        let top = rect.top + 44.0 + i as f32 * ISSUE_ROW_H;
        let line = mochi_i18n::message(
            &format!("surfaces.interactive.issue.{}", issue.kind),
            &[("detail", issue.detail.clone())],
        );
        list.text(
            Rect::new(rect.left + 16.0, top, rect.right - 16.0, top + ISSUE_ROW_H),
            text::ellipsize(&line, TextStyle::Caption, rect.width() - 32.0),
            TextStyle::Caption,
            p.muted,
        );
    }
}

fn paint_body(list: &mut DrawList, v: &View<'_>, hover: Option<Hit>, p: &Palette) {
    let body = v.body;
    list.push_clip(body);
    let (ox, oy) = v.origin;
    let shift = |r: &Rect| Rect::new(r.left + ox, r.top + oy, r.right + ox, r.bottom + oy);
    let hovered = |id: u32, control: Control| hover == Some(Hit::Element(id, control));
    for item in &v.layout.items {
        let rect = match item {
            Item::Run { rect, .. }
            | Item::Rule { rect }
            | Item::Code { rect }
            | Item::Quote { rect }
            | Item::Button { rect, .. }
            | Item::Range { rect, .. }
            | Item::Check { rect, .. }
            | Item::Select { rect, .. }
            | Item::Chip { rect, .. }
            | Item::Field { rect, .. }
            | Item::Meter { rect, .. }
            | Item::Canvas { rect, .. }
            | Item::Placeholder { rect, .. } => shift(rect),
        };
        if rect.bottom < body.top || rect.top > body.bottom {
            continue;
        }
        match item {
            Item::Run {
                text,
                style,
                emphasis,
                tone,
                ..
            } => {
                let color = match (tone, emphasis.base()) {
                    (_, Emphasis::Link) => p.accent_text(),
                    (Tone::Muted, _) => p.muted,
                    (Tone::Normal, _) => p.foreground,
                };
                list.text_run(rect, text.clone(), *style, color, Align::Leading, *emphasis);
            }
            Item::Rule { .. } | Item::Quote { .. } => list.rect(rect, p.border),
            Item::Code { .. } => list.rect(rect, p.surface_muted),
            Item::Button {
                id,
                label,
                disabled,
                ..
            } => {
                let start = list.len();
                let active =
                    !*disabled && (hovered(*id, Control::Button) || v.pressed == Some(*id));
                list.rect(rect, p.button_background(active));
                list.text_aligned(
                    rect,
                    text::ellipsize(label, TextStyle::Body, rect.width() - 16.0),
                    TextStyle::Body,
                    p.button_foreground(),
                    Align::Center,
                );
                if *disabled {
                    list.fade_since(start, rect, 0.45);
                }
            }
            Item::Range {
                id,
                fraction,
                disabled,
                ..
            } => {
                let start = list.len();
                let cy = (rect.top + rect.bottom) / 2.0;
                let track = Rect::new(rect.left + 8.0, cy - 2.0, rect.right - 8.0, cy + 2.0);
                list.rect(track, p.border);
                let x = track.left + track.width() * fraction;
                list.rect(Rect::new(track.left, track.top, x, track.bottom), p.accent);
                let r = if hovered(*id, Control::Range) || v.pressed == Some(*id) {
                    8.0
                } else {
                    7.0
                };
                list.circle(x, cy, r, p.accent);
                list.circle(x, cy, r * 0.42, crate::ui::surfaces::on_accent_color(p));
                if *disabled {
                    list.fade_since(start, rect, 0.45);
                }
            }
            Item::Check {
                checked,
                radio,
                disabled,
                ..
            } => {
                let start = list.len();
                if *radio {
                    list.rounded_border(
                        rect,
                        rect.width() / 2.0,
                        if *checked {
                            p.accent
                        } else {
                            p.border_strong()
                        },
                    );
                    if *checked {
                        let inner = Rect::new(
                            rect.left + 5.0,
                            rect.top + 5.0,
                            rect.right - 5.0,
                            rect.bottom - 5.0,
                        );
                        list.rounded_rect(inner, inner.width() / 2.0, p.accent);
                    }
                } else {
                    list.checkbox(rect, *checked, p);
                }
                if *disabled {
                    list.fade_since(start, rect, 0.45);
                }
            }
            Item::Select {
                id,
                label,
                disabled,
                ..
            } => {
                let start = list.len();
                list.rect(rect, p.surface);
                list.rounded_border(
                    rect,
                    0.0,
                    if hovered(*id, Control::Select) {
                        p.border_strong()
                    } else {
                        p.border
                    },
                );
                list.text(
                    Rect::new(rect.left + 12.0, rect.top, rect.right - 28.0, rect.bottom),
                    text::ellipsize(label, TextStyle::Body, rect.width() - 40.0),
                    TextStyle::Body,
                    p.foreground,
                );
                list.icon_centered(
                    Rect::new(rect.right - 26.0, rect.top, rect.right - 8.0, rect.bottom),
                    Icon::CHEVRONS_UP_DOWN,
                    14.0,
                    p.muted,
                );
                if *disabled {
                    list.fade_since(start, rect, 0.45);
                }
            }
            Item::Chip {
                text: label,
                accent,
                ..
            } => {
                list.rect(rect, if *accent { p.accent } else { p.surface_muted });
                list.text_aligned(
                    rect,
                    label.clone(),
                    TextStyle::Small,
                    if *accent {
                        p.accent_foreground
                    } else {
                        p.foreground
                    },
                    Align::Center,
                );
            }
            Item::Field { text: value, .. } => {
                list.rounded_border(rect, 0.0, p.border);
                list.text(
                    Rect::new(rect.left + 10.0, rect.top, rect.right - 10.0, rect.bottom),
                    text::ellipsize(value, TextStyle::Body, rect.width() - 20.0),
                    TextStyle::Body,
                    p.muted,
                );
            }
            Item::Meter { fraction, .. } => {
                list.rect(rect, p.surface_muted);
                let fill = Rect::new(
                    rect.left,
                    rect.top,
                    rect.left + rect.width() * fraction,
                    rect.bottom,
                );
                list.rect(fill, p.accent);
            }
            Item::Canvas { id, size, .. } => {
                let backdrop = v.backgrounds.get(id).copied().or(v.default_background);
                let scene = v.scenes.get(id).cloned().unwrap_or_default();
                let clear = backdrop
                    .filter(|b| b.alpha >= 0.99)
                    .map_or(p.background, |b| b.rgb);
                list.canvas(
                    rect,
                    *size,
                    scene,
                    backdrop.map(|b| (b.rgb, b.alpha)),
                    clear,
                );
            }
            Item::Placeholder { label, .. } => {
                list.rect(rect, p.surface_muted);
                list.text_aligned(
                    rect,
                    mochi_i18n::message(
                        "surfaces.interactive.unsupported_element",
                        &[("element", label.clone())],
                    ),
                    TextStyle::Small,
                    p.muted,
                    Align::Center,
                );
            }
        }
    }
    paint_scrollbar(list, v, p);
    paint_banner(list, v, p);
    list.pop_clip();
}

fn paint_scrollbar(list: &mut DrawList, v: &View<'_>, p: &Palette) {
    let body = v.body;
    if v.content_height <= body.height() + 0.5 {
        return;
    }
    let ratio = body.height() / v.content_height;
    let h = (body.height() * ratio).max(24.0);
    let max = v.content_height - body.height();
    let top = body.top + (body.height() - h) * (v.scroll / max).clamp(0.0, 1.0);
    list.rect(
        Rect::new(body.right - 7.0, top + 2.0, body.right - 3.0, top + h - 2.0),
        p.border,
    );
}

fn paint_banner(list: &mut DrawList, v: &View<'_>, p: &Palette) {
    let message = match (v.halted, v.error) {
        (Some(Halt::Timeout), _) => {
            mochi_i18n::text("surfaces.interactive.halted_timeout").to_owned()
        }
        (Some(Halt::Memory), _) => {
            mochi_i18n::text("surfaces.interactive.halted_memory").to_owned()
        }
        (None, Some(error)) => {
            let first = error.lines().next().unwrap_or_default();
            if v.error_count > 1 {
                mochi_i18n::message(
                    "surfaces.interactive.errors",
                    &[
                        ("count", v.error_count.to_string()),
                        ("message", first.to_owned()),
                    ],
                )
            } else {
                mochi_i18n::message(
                    "surfaces.interactive.error",
                    &[("message", first.to_owned())],
                )
            }
        }
        (None, None) => return,
    };
    let body = v.body;
    let rect = Rect::new(body.left, body.bottom - BANNER_H, body.right, body.bottom);
    list.rect(rect, p.surface_elevated);
    list.hline(rect.left, rect.right, rect.top, p.border);
    list.icon_centered(
        Rect::new(rect.left + 16.0, rect.top, rect.left + 32.0, rect.bottom),
        Icon::ALERT_CIRCLE,
        14.0,
        p.danger,
    );
    list.text(
        Rect::new(rect.left + 40.0, rect.top, rect.right - 16.0, rect.bottom),
        text::ellipsize(&message, TextStyle::Caption, (rect.width() - 56.0).max(0.0)),
        TextStyle::Caption,
        p.danger,
    );
}

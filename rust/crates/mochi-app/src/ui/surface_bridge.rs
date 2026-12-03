//! 将 `mochi-ui-kit` 的跨动态库纯数据绘制指令安全回放到宿主的 Direct2D `DrawList`。
//!
//! 回放时强制配平插件内部的 `PushClip/PopClip` 与 `BeginOpacity/EndOpacity`，
//! 并将全部绘制严格钳制在宿主分配的插槽矩形内，防止越界绘制污染宿主外框。

use mochi_ui_kit::{
    SurfaceAlign, SurfaceDrawCmd, SurfaceDrawList, SurfacePalette, SurfaceRect, SurfaceTextStyle,
};

use super::draw::{Align, DrawCmd, DrawList, TextStyle};
use super::icons::{self, Icon};
use super::layout::Rect;
use super::theme::{self, Palette};

pub fn to_surface_rect(rect: Rect) -> SurfaceRect {
    SurfaceRect::new(rect.left, rect.top, rect.right, rect.bottom)
}

pub fn from_surface_rect(rect: SurfaceRect) -> Rect {
    Rect::new(rect.left, rect.top, rect.right, rect.bottom)
}

pub fn to_surface_palette(p: &Palette) -> SurfacePalette {
    SurfacePalette {
        dark: theme::is_dark(p),
        background: p.background,
        foreground: p.foreground,
        muted: p.muted,
        surface: p.surface,
        surface_elevated: p.surface_elevated,
        surface_muted: p.surface_muted,
        border: p.border,
        accent: p.accent,
        accent_hover: p.accent_hover,
        accent_foreground: p.accent_foreground,
        danger: p.danger,
        warning: p.warning,
    }
}

pub fn map_text_style(style: SurfaceTextStyle) -> TextStyle {
    match style {
        SurfaceTextStyle::Tiny => TextStyle::Tiny,
        SurfaceTextStyle::Small => TextStyle::Small,
        SurfaceTextStyle::Caption => TextStyle::Caption,
        SurfaceTextStyle::Body => TextStyle::Body,
        SurfaceTextStyle::Label => TextStyle::Label,
        SurfaceTextStyle::Body16 => TextStyle::Body16,
        SurfaceTextStyle::Title => TextStyle::Title,
        SurfaceTextStyle::Large => TextStyle::Large,
        SurfaceTextStyle::Display => TextStyle::Display,
        SurfaceTextStyle::Metric => TextStyle::Metric,
        SurfaceTextStyle::Mono => TextStyle::Mono,
        SurfaceTextStyle::Clock => TextStyle::Clock,
        SurfaceTextStyle::Heading1 => TextStyle::Heading1,
        SurfaceTextStyle::Heading2 => TextStyle::Heading2,
        SurfaceTextStyle::Heading3 => TextStyle::Heading3,
    }
}

fn map_align(align: SurfaceAlign) -> Align {
    match align {
        SurfaceAlign::Leading => Align::Leading,
        SurfaceAlign::Center => Align::Center,
        SurfaceAlign::Trailing => Align::Trailing,
    }
}

/// 将自绘指令流在宿主 `viewport` 裁剪保护下回放至 `DrawList`。
pub fn replay_surface_draw_list(list: &mut DrawList, viewport: Rect, surface: &SurfaceDrawList) {
    if viewport.is_empty() {
        return;
    }
    list.push_clip(viewport);
    let mut extra_clips = 0usize;
    let mut open_opacities = 0usize;

    for cmd in &surface.commands {
        match cmd {
            SurfaceDrawCmd::Rect { rect, color } => {
                list.rect(from_surface_rect(*rect), *color);
            }
            SurfaceDrawCmd::RectAlpha { rect, color, alpha } => {
                list.rect_alpha(from_surface_rect(*rect), *color, *alpha);
            }
            SurfaceDrawCmd::RoundedRect {
                rect,
                radius,
                color,
            } => {
                list.rounded_rect(from_surface_rect(*rect), *radius, *color);
            }
            SurfaceDrawCmd::RoundedRectAlpha {
                rect,
                radius,
                color,
                alpha,
            } => {
                list.rounded_rect_alpha(from_surface_rect(*rect), *radius, *color, *alpha);
            }
            SurfaceDrawCmd::RoundedBorder {
                rect,
                radius,
                color,
            } => {
                list.rounded_border(from_surface_rect(*rect), *radius, *color);
            }
            SurfaceDrawCmd::Line {
                from,
                to,
                color,
                width,
            } => {
                list.line_seg(*from, *to, *color, *width);
            }
            SurfaceDrawCmd::PatternedLine {
                rect,
                color,
                alpha,
                dash,
                gap,
            } => {
                list.patterned_line(from_surface_rect(*rect), *color, *alpha, *dash, *gap);
            }
            SurfaceDrawCmd::Polyline {
                points,
                color,
                width,
            } => {
                list.polyline(points.clone(), *color, *width);
            }
            SurfaceDrawCmd::Circle {
                center,
                radius,
                color,
            } => {
                list.circle(center.0, center.1, *radius, *color);
            }
            SurfaceDrawCmd::CubicBezier {
                from,
                control1,
                control2,
                to,
                color,
                width,
            } => {
                list.cubic_bezier(*from, *control1, *control2, *to, *color, *width);
            }
            SurfaceDrawCmd::Text {
                rect,
                text,
                style,
                color,
                align,
            } => {
                list.text_aligned(
                    from_surface_rect(*rect),
                    text.clone(),
                    map_text_style(*style),
                    *color,
                    map_align(*align),
                );
            }
            SurfaceDrawCmd::Icon {
                rect,
                name,
                size,
                color,
            } => {
                let icon = icons::named(name).unwrap_or(Icon::PUZZLE);
                list.icon_centered(from_surface_rect(*rect), icon, *size, *color);
            }
            SurfaceDrawCmd::Caret { rect, color } => {
                list.caret(from_surface_rect(*rect), *color);
            }
            SurfaceDrawCmd::PushClip { rect } => {
                if extra_clips < 16 {
                    list.push_clip(from_surface_rect(*rect).intersect(&viewport));
                    extra_clips += 1;
                }
            }
            SurfaceDrawCmd::PopClip => {
                if extra_clips > 0 {
                    list.pop_clip();
                    extra_clips -= 1;
                }
            }
            SurfaceDrawCmd::BeginOpacity { rect, opacity } => {
                if open_opacities < 8 {
                    list.commands_mut().push(DrawCmd::BeginOpacity {
                        rect: from_surface_rect(*rect).intersect(&viewport),
                        opacity: opacity.clamp(0.0, 1.0),
                    });
                    open_opacities += 1;
                }
            }
            SurfaceDrawCmd::EndOpacity => {
                if open_opacities > 0 {
                    list.commands_mut().push(DrawCmd::EndOpacity);
                    open_opacities -= 1;
                }
            }
        }
    }

    while open_opacities > 0 {
        list.commands_mut().push(DrawCmd::EndOpacity);
        open_opacities -= 1;
    }
    while extra_clips > 0 {
        list.pop_clip();
        extra_clips -= 1;
    }
    list.pop_clip();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_replay_balances_unclosed_clips_and_opacities() {
        let mut surface = SurfaceDrawList::new();
        surface.push_clip(SurfaceRect::new(10.0, 10.0, 100.0, 100.0));
        surface.commands.push(SurfaceDrawCmd::BeginOpacity {
            rect: SurfaceRect::new(10.0, 10.0, 80.0, 80.0),
            opacity: 0.5,
        });
        surface.cubic_bezier(
            (12.0, 14.0),
            (30.0, 14.0),
            (30.0, 60.0),
            (70.0, 60.0),
            0x2563EB,
            2.0,
        );

        let mut host = DrawList::new();
        replay_surface_draw_list(&mut host, Rect::new(0.0, 0.0, 200.0, 200.0), &surface);
        assert_eq!(host.clip_rect(), None);
        let begins = host
            .cmds()
            .iter()
            .filter(|c| matches!(c, DrawCmd::BeginOpacity { .. }))
            .count();
        let ends = host
            .cmds()
            .iter()
            .filter(|c| matches!(c, DrawCmd::EndOpacity))
            .count();
        assert_eq!(begins, 1);
        assert_eq!(ends, 1);
    }
}

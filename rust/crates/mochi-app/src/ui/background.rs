//! 窗口对齐的壁纸材质合成层，确保嵌套表面不会叠加背景不透明度。
use super::{
    draw::{DrawCmd, DrawList},
    layout::Rect,
    settings_values as values,
    theme::Palette,
};
pub fn cover(area: Rect, size: (u32, u32), scale: f32, x: f32, y: f32) -> Rect {
    let ratio = (area.width() / size.0.max(1) as f32).max(area.height() / size.1.max(1) as f32);
    let w = size.0 as f32 * ratio;
    let h = size.1 as f32 * ratio;
    let left = area.left + (area.width() - w) * x.clamp(0.0, 1.0);
    let top = area.top + (area.height() - h) * y.clamp(0.0, 1.0);
    let cx = (area.left + area.right) / 2.0;
    let cy = (area.top + area.bottom) / 2.0;
    let scale = scale.clamp(0.2, 4.0);
    let left = cx + (left - cx) * scale;
    let top = cy + (top - cy) * scale;
    Rect::new(left, top, left + w * scale, top + h * scale)
}
pub fn apply(list: &mut DrawList, src: &str, size: (u32, u32), area: Rect, p: &Palette) {
    let dest = cover(
        area,
        size,
        values::number("background.scale", 100.0) / 100.0,
        values::number("background.positionX", 50.0) / 100.0,
        values::number("background.positionY", 50.0) / 100.0,
    );
    let opacity = (1.0 - values::number("background.imageOpacity", 30.0) / 100.0).clamp(0.0, 1.0);
    let alpha = |color: u32| {
        if [
            p.background,
            p.surface,
            p.surface_elevated,
            p.surface_muted,
            p.area_navigation_default,
            p.area_sidebar_default,
            p.area_main_default,
            p.area_assistant_default,
        ]
        .contains(&color)
        {
            Some(opacity)
        } else {
            None
        }
    };
    let old = std::mem::take(list.commands_mut());
    let material = |rect, radius, color| DrawCmd::WallpaperSurface {
        rect,
        radius,
        color,
        alpha: opacity,
        src: src.into(),
        image_rect: dest,
    };
    let mut commands = vec![
        DrawCmd::PushClip { rect: area },
        DrawCmd::Image {
            rect: dest,
            src: src.into(),
            alt: String::new(),
            rotation: 0,
            fill: true,
            thumbnail: false,
        },
        DrawCmd::PopClip,
    ];
    for (i, command) in old.into_iter().enumerate() {
        commands.push(match command {
            DrawCmd::Rect { rect, .. } if i == 0 && rect == area => continue,
            DrawCmd::Surface {
                rect,
                radius,
                color,
            } => material(rect, radius, color),
            DrawCmd::Rect { rect, color } => {
                if alpha(color).is_some() {
                    material(rect, 0.0, color)
                } else {
                    DrawCmd::Rect { rect, color }
                }
            }
            DrawCmd::RoundedRect {
                rect,
                radius,
                color,
            } => {
                if alpha(color).is_some() {
                    material(rect, radius, color)
                } else {
                    DrawCmd::RoundedRect {
                        rect,
                        radius,
                        color,
                    }
                }
            }
            other => other,
        });
    }
    *list.commands_mut() = commands;
}
/// 返回背景图片操作按钮区域。通过 `top` 指定垂直位置，便于设置面板将按钮对齐到对应分区标题上。
pub fn buttons_at(area: Rect, top: f32) -> [(Rect, &'static str); 2] {
    [
        (
            Rect::new(
                area.right - 244.0,
                top + 14.0,
                area.right - 136.0,
                top + 46.0,
            ),
            "settings.background.chooseImage",
        ),
        (
            Rect::new(
                area.right - 124.0,
                top + 14.0,
                area.right - 16.0,
                top + 46.0,
            ),
            "settings.background.removeImage",
        ),
    ]
}

#[allow(dead_code)]
pub fn buttons(area: Rect) -> [(Rect, &'static str); 2] {
    buttons_at(area, area.top)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme;
    #[test]
    fn wallpaper_materials_follow_opacity_without_fading_content() {
        use mochi_core::app_settings::SettingValue;
        let area = Rect::from_size(0.0, 0.0, 800.0, 600.0);
        let control = Rect::from_size(20.0, 20.0, 200.0, 100.0);
        for dark in [false, true] {
            for image_opacity in [0.0, 30.0, 80.0, 100.0] {
                values::reset();
                values::override_for_preview(&[(
                    "background.imageOpacity",
                    SettingValue::Number(image_opacity),
                )]);
                let p = theme::tokens().palette(dark);
                let tint = theme::mix(p.accent, p.surface_muted, 0.12);
                let mut list = DrawList::new();
                list.rect(area, p.background);
                list.rect(control, p.surface_muted);
                list.rounded_surface(control, 10.0, tint);
                list.text(
                    control,
                    "Content",
                    super::super::draw::TextStyle::Body,
                    p.foreground,
                );
                list.rect(control, p.accent);
                list.rounded_rect_alpha(control, 4.0, 0x000000, 0.08);
                apply(&mut list, "wallpaper.png", (800, 600), area, p);
                let expected = 1.0 - image_opacity as f32 / 100.0;
                assert!(list.cmds().iter().any(|cmd| matches!(cmd,
                    DrawCmd::WallpaperSurface { color, alpha, src, image_rect, .. }
                        if *color == p.surface_muted && (*alpha-expected).abs()<0.001 && src == "wallpaper.png" && *image_rect == area)));
                assert!(list.cmds().iter().any(|cmd| matches!(cmd,
                    DrawCmd::WallpaperSurface { color, alpha, src, image_rect, .. }
                        if *color == tint && (*alpha-expected).abs()<0.001 && src == "wallpaper.png" && *image_rect == area)));
                assert!(list.cmds().iter().any(|cmd| matches!(cmd,
                    DrawCmd::Text { color, text, .. } if *color == p.foreground && text == "Content")));
                assert!(list.cmds().iter().any(|cmd| matches!(cmd,
                    DrawCmd::Rect { color, .. } if *color == p.accent)));
                assert!(list.cmds().iter().any(|cmd| matches!(cmd,
                    DrawCmd::RoundedRectAlpha { color: 0x000000, alpha, .. } if *alpha == 0.08)));
            }
        }
        values::reset();
    }
    #[test]
    fn wallpaper_preserves_primary_buttons_even_when_accent_matches_a_surface() {
        let mut p = *theme::tokens().palette(false);
        p.accent = p.surface;
        let area = Rect::from_size(0.0, 0.0, 800.0, 600.0);
        let button = Rect::from_size(20.0, 20.0, 100.0, 32.0);
        let mut list = DrawList::new();
        list.rect(area, p.background);
        list.rounded_rect(area, theme::RADIUS_DIALOG, p.surface);
        list.glass_button(button, theme::RADIUS_CONTROL, &p, false);
        apply(&mut list, "wallpaper.png", (800, 600), area, &p);
        assert!(list.cmds().iter().any(|cmd| matches!(
            cmd, DrawCmd::WallpaperSurface { rect, alpha, .. }
                if *rect == area && *alpha < 1.0
        )));
        assert!(list.cmds().iter().any(|cmd| matches!(
            cmd, DrawCmd::SolidButton { rect, color, .. }
                if *rect == button && *color == p.button_background(false)
        )));
    }

    #[test]
    fn cover_and_zoom_preserve_aspect_ratio() {
        let a = Rect::new(0.0, 0.0, 800.0, 600.0);
        let r = cover(a, (1600, 800), 1.0, 0.5, 0.5);
        assert_eq!(r, Rect::new(-200.0, 0.0, 1000.0, 600.0));
        let r = cover(a, (1600, 800), 2.0, 0.5, 0.5);
        assert_eq!(r.width() / r.height(), 2.0);
        assert_eq!((r.left + r.right) / 2.0, 400.0);
    }
}

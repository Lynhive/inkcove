use super::*;
use crate::ui::background;
use crate::ui::draw::DrawCmd;

#[test]
fn on_accent_color_keeps_default_blue_white_and_bright_yellow_dark() {
    for dark in [false, true] {
        let mut blue = *theme::tokens().palette(dark);
        blue.accent = 0x3b82f6;
        assert_eq!(on_accent_color(&blue), 0xffffff);

        let mut indigo = *theme::tokens().palette(dark);
        indigo.accent = 0x6366f1;
        assert_eq!(on_accent_color(&indigo), 0xffffff);

        let mut bright = *theme::tokens().palette(dark);
        bright.accent = 0xfacc15;
        assert_eq!(on_accent_color(&bright), 0x090d16);
    }
}

#[test]
fn surfaces_primitives_never_rewritten_to_wallpaper_holes() {
    for dark in [false, true] {
        let mut base = *theme::tokens().palette(dark);
        base.accent = 0x3b82f6;
        let p = material_palette(&base);
        let viewport = Rect::from_size(0.0, 0.0, 960.0, 640.0);
        let mut list = DrawList::new();

        // Root page surface SHOULD become a single WallpaperSurface.
        list.surface(viewport, base.area_main_default);

        // Child surfaces and controls MUST remain layered alpha overlays.
        section_card(
            &mut list,
            Rect::from_size(24.0, 24.0, 420.0, 180.0),
            Some("分组卡片"),
            0.0,
            &p,
        );
        card_box(
            &mut list,
            Rect::from_size(460.0, 24.0, 420.0, 180.0),
            SECTION_RADIUS,
            true,
            false,
            &p,
        );
        let track = Rect::from_size(24.0, 220.0, 240.0, 36.0);
        segmented_track(&mut list, track, &p);
        segmented_tab(
            &mut list,
            Rect::from_size(26.0, 222.0, 116.0, 32.0),
            "全部",
            true,
            false,
            &p,
        );
        segmented_tab(
            &mut list,
            Rect::from_size(144.0, 222.0, 118.0, 32.0),
            "已归档",
            false,
            true,
            &p,
        );
        input_well(
            &mut list,
            Rect::from_size(24.0, 272.0, 320.0, 36.0),
            true,
            false,
            &p,
        );
        page_button(
            &mut list,
            Rect::from_size(360.0, 272.0, 112.0, 36.0),
            Some(Icon::PLUS),
            "一键安装",
            ButtonTone::SolidAccent,
            false,
            false,
            &p,
        );
        page_button(
            &mut list,
            Rect::from_size(484.0, 272.0, 96.0, 36.0),
            Some(Icon::REFRESH_CW),
            "刷新",
            ButtonTone::Secondary,
            true,
            false,
            &p,
        );
        accent_checkbox(
            &mut list,
            Rect::from_size(600.0, 280.0, 18.0, 18.0),
            true,
            false,
            &p,
        );

        background::apply(&mut list, "wall.jpg", (1920, 1080), viewport, &base);

        let wallpaper_surfaces = list
            .cmds()
            .iter()
            .filter(|cmd| matches!(cmd, DrawCmd::WallpaperSurface { .. }))
            .count();
        assert_eq!(
            wallpaper_surfaces, 1,
            "dark={dark}: child surfaces must not punch extra WallpaperSurface holes"
        );
        assert!(list.finish().is_ok());
    }
}

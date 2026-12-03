use super::*;
use crate::ui::draw::DrawCmd;

#[test]
fn home_keyboard_navigation_reveals_every_destination_and_hover_clears_on_scroll() {
    let area = Rect::from_size(0.0, 0.0, 620.0, 220.0);
    let mut pane = HomePane::default();
    pane.set_dashboard(home::Dashboard::default());
    pane.set_analytics(mochi_core::analytics::empty_snapshot(
        365,
        chrono::Local::now(),
    ));
    assert!(pane.navigate(area, false));
    assert_eq!(pane.focused_action(), Some(home::Action::NewNote));
    let first = pane.keyboard_focus.unwrap();
    for _ in 0..100 {
        let page = pane.page.as_ref().unwrap();
        let rect = page.action_rect(pane.keyboard_focus.unwrap()).unwrap();
        assert!(rect.top - pane.scroll >= area.top);
        assert!(rect.bottom - pane.scroll <= area.bottom);
        pane.set_hover(area, rect.left + 2.0, rect.top - pane.scroll + 2.0);
        assert!(pane.hover.is_some());
        pane.scroll_by(area, -16.0);
        assert!(pane.hover.is_none());
        assert!(pane.navigate(area, false));
        if pane.keyboard_focus == Some(first) {
            break;
        }
    }
    assert_eq!(pane.keyboard_focus, Some(first));
    assert!(pane.clear_keyboard_focus());
    assert!(pane.focused_action().is_none());
    assert!(pane.navigate(area, true));
    pane.reset();
    assert!(pane.focused_action().is_none());
    assert!(pane.hover.is_none());
}

#[test]
fn home_uses_one_wallpaper_and_the_same_surface_opacity_as_documents() {
    use mochi_core::app_settings::SettingValue;
    let viewport = Rect::from_size(0.0, 0.0, 1920.0, 1080.0);
    let area = Rect::new(360.0, 72.0, 1480.0, 972.0);
    for dark in [false, true] {
        for opacity in [0.0, 30.0, 80.0, 100.0] {
            crate::ui::settings_values::reset();
            crate::ui::settings_values::override_for_preview(&[
                ("background.enabled", SettingValue::Bool(true)),
                ("background.imageOpacity", SettingValue::Number(opacity)),
            ]);
            let palette = theme::tokens().palette(dark);
            let mut pane = HomePane::default();
            pane.set_dashboard(home::Dashboard::default());
            pane.set_analytics(mochi_core::analytics::empty_snapshot(
                365,
                chrono::Local::now(),
            ));
            let mut list = DrawList::new();
            list.rect(viewport, palette.background);
            list.rect(area, palette.area_main_default);
            pane.paint_with_wallpaper(
                &mut list,
                area,
                palette,
                Some(("fixture:wallpaper", (3000, 1435), viewport)),
            );
            crate::ui::background::apply(
                &mut list,
                "fixture:wallpaper",
                (3000, 1435),
                viewport,
                palette,
            );
            assert!(list.finish().is_ok());
            assert_eq!(list.cmds().iter().filter(|command|
                matches!(command, DrawCmd::Image { src, .. } if src == "fixture:wallpaper")
            ).count(), 1, "Home must not paint a brighter second wallpaper over the shell");
            let fills: Vec<_> = list
                .cmds()
                .iter()
                .filter_map(|command| match command {
                    DrawCmd::RectAlpha { rect, alpha, .. }
                    | DrawCmd::RoundedRectAlpha { rect, alpha, .. }
                    | DrawCmd::WallpaperSurface { rect, alpha, .. }
                        if *rect == area =>
                    {
                        Some(*alpha)
                    }
                    _ => None,
                })
                .collect();
            assert!(
                fills.len() >= 2,
                "shell and home surfaces must both be present"
            );
            assert!(fills
                .iter()
                .all(|alpha| (*alpha - (1.0 - opacity as f32 / 100.0)).abs() < 0.001));
            assert!(!list.cmds().iter().any(|command| matches!(command,
                DrawCmd::Rect { rect, .. } | DrawCmd::RoundedRect { rect, .. }
                | DrawCmd::Surface { rect, .. } if *rect == area)));
        }
    }
    crate::ui::settings_values::reset();
}

use super::*;
use crate::ui::{background, draw::DrawCmd, settings_values, theme};
use mochi_core::app_settings::SettingValue;

#[test]
fn workflow_library_and_canvas_share_the_window_wallpaper_material() {
    let viewport = Rect::from_size(0., 0., 1400., 900.);
    let area = Rect::new(200., 40., 1100., 900.);
    for dark in [false, true] {
        settings_values::reset();
        settings_values::override_for_preview(&[(
            "background.imageOpacity",
            SettingValue::Number(40.),
        )]);
        let mut p = *theme::tokens().palette(dark);
        p.area_main_default = if dark { 0x232936 } else { 0xf2f7ff };
        for library in [false, true] {
            let mut state = State::default();
            if !library {
                state.open(SavedWorkflow {
                    definition: Workflow::blank(),
                    revision: 1,
                    approved: true,
                    enabled: false,
                    updated_at: 0,
                });
            }
            let mut list = DrawList::new();
            list.rect(viewport, p.background);
            super::super::paint(&mut list, area, &mut state, false, &p);
            let target = if library { area } else { state.canvas };
            background::apply(
                &mut list,
                "workflow-wallpaper.png",
                (1400, 900),
                viewport,
                &p,
            );
            assert!(
                list.cmds().iter().any(|cmd| matches!(cmd,
                    DrawCmd::WallpaperSurface { rect, color, alpha, image_rect, .. }
                    if *rect == target && *color == p.area_main_default
                        && (*alpha - 0.6).abs() < 0.001 && *image_rect == viewport
                )),
                "library={library}, dark={dark}"
            );
            assert!(!list.cmds().iter().any(|cmd| matches!(cmd,
                DrawCmd::Rect { rect, .. } if *rect == target
            )));
        }
    }
    settings_values::reset();
}

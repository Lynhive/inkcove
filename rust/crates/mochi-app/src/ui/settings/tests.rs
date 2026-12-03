use super::*;
use crate::ui::draw::{DrawCmd, DrawList};
use crate::ui::theme;

const NAV: Rect = Rect {
    left: 220.0,
    top: 32.0,
    right: 480.0,
    bottom: 800.0,
};
const MAIN: Rect = Rect {
    left: 480.0,
    top: 69.0,
    right: 1200.0,
    bottom: 776.0,
};

#[test]
fn every_descriptor_lands_on_exactly_one_tab_that_the_navigation_can_show() {
    let tabs: Vec<&str> = TABS.iter().map(|(id, _, _)| *id).collect();
    for d in app_settings::descriptors() {
        assert!(
            tabs.contains(&d.ui_tab.as_str()),
            "{} 的 uiTab={} 不在导航里",
            d.key,
            d.ui_tab
        );
    }
    let sections: Vec<&str> = CUSTOMIZATION_SECTIONS.iter().map(|(id, _)| *id).collect();
    for d in app_settings::descriptors()
        .iter()
        .filter(|d| d.ui_tab == "customization")
    {
        let s = d.ui_section.as_deref().unwrap_or("");
        assert!(
            sections.contains(&s),
            "{} 的 uiSection={s} 不在分区表里",
            d.key
        );
    }
}

#[test]
fn the_general_tab_groups_by_category_in_table_order() {
    let groups = descriptors_for("general", None);
    assert!(!groups.is_empty());
    let total: usize = groups.iter().map(|(_, v)| v.len()).sum();
    assert_eq!(
        total,
        app_settings::descriptors()
            .iter()
            .filter(|d| d.ui_tab == "general")
            .count()
    );
    let mut seen = std::collections::HashSet::new();
    for (c, _) in &groups {
        assert!(seen.insert(*c), "{c} 重复分组");
    }
}

#[test]
fn schedule_panel_placement_options_have_chinese_labels() {
    let descriptor = app_settings::descriptor("schedule.panelPlacement").unwrap();
    assert_eq!(enum_option_label(descriptor, "inline"), "日程页内");
    assert_eq!(enum_option_label(descriptor, "sidebar"), "右侧栏");
}

#[test]
fn search_filters_settings_by_key_and_enum_label() {
    let by_key = matching_descriptors_for("customization", Some("editor-layout"), "liveLineSource");
    assert_eq!(
        by_key
            .iter()
            .flat_map(|(_, descriptors)| descriptors.iter())
            .map(|descriptor| descriptor.key.as_str())
            .collect::<Vec<_>>(),
        vec!["editorLayout.liveLineSource"]
    );

    let by_enum_label = matching_descriptors_for("customization", Some("appearance"), "跟随系统");
    assert!(by_enum_label
        .iter()
        .flat_map(|(_, descriptors)| descriptors.iter())
        .any(|descriptor| descriptor.key == "appearance.themeMode"));

    let global = content_layout_filtered(MAIN, "general", None, 0.0, "themeMode");
    let theme_index = descriptor_index(app_settings::descriptor("appearance.themeMode").unwrap());
    assert!(global
        .controls
        .iter()
        .any(|(_, index)| *index == theme_index));
    assert!(!global.search_clear_rect.is_empty());

    assert!(matching_descriptors("background.enabled")
        .iter()
        .flat_map(|(_, descriptors)| descriptors.iter())
        .any(|descriptor| descriptor.key == "background.enabled"));

    let no_results = content_layout_filtered(
        MAIN,
        "customization",
        Some("appearance"),
        0.0,
        "this-setting-does-not-exist",
    );
    assert!(no_results.controls.is_empty());
    assert!(!no_results.search_rect.is_empty());
}

#[test]
fn customization_filters_by_section() {
    let appearance = descriptors_for("customization", Some("appearance"));
    assert!(appearance
        .iter()
        .flat_map(|(_, v)| v)
        .all(|d| d.ui_section.as_deref() == Some("appearance")));
    let backgrounds = descriptors_for("customization", Some("area-backgrounds"));
    let background_keys: Vec<_> = backgrounds
        .iter()
        .flat_map(|(_, values)| values)
        .map(|d| d.key.as_str())
        .collect();
    assert!(background_keys.contains(&"appearance.navigationBackground"));
    assert!(!background_keys.contains(&"background.enabled"));
    assert!(background_keys.contains(&"background.imageOpacity"));
    assert!(background_keys.contains(&"background.positionY"));
    let sidebar = descriptors_for("customization", Some("sidebar"));
    assert!(sidebar
        .iter()
        .flat_map(|(_, v)| v)
        .any(|d| d.key == "sidebar.fileTreeItemSize"));
}

#[test]
fn customization_is_one_continuous_layout_with_anchors_and_a_scrollbar() {
    let groups = customization_groups();
    assert_eq!(groups.len(), CUSTOMIZATION_SECTIONS.len());
    assert!(groups
        .iter()
        .find(|(section, _)| *section == "area-backgrounds")
        .is_some_and(|(_, groups)| !groups.is_empty()));

    let layout = content_layout(MAIN, "customization", Some("appearance"), 0.0);
    let expected_controls: usize = groups
        .iter()
        .flat_map(|(_, section_groups)| section_groups.iter())
        .map(|(_, values)| values.len())
        .sum();
    let background_enabled =
        descriptor_index(app_settings::descriptor("background.enabled").unwrap());
    assert_eq!(layout.controls.len(), expected_controls + 1);
    assert_eq!(layout.section_anchors.len(), CUSTOMIZATION_SECTIONS.len());
    assert!(layout
        .section_anchors
        .windows(2)
        .all(|pair| pair[0].1 < pair[1].1));
    assert!(layout.section_scroll("sidebar").unwrap() > 0.0);
    assert!(!layout.scrollbar_track.is_empty());
    assert!(!layout.scrollbar_thumb.is_empty());
    assert_eq!(layout.background_buttons.len(), 2);

    let area_background_scroll = layout.section_scroll("area-backgrounds").unwrap();
    let visible = content_layout(
        MAIN,
        "customization",
        Some("area-backgrounds"),
        area_background_scroll,
    );
    let background_toggle = visible.control_rect(background_enabled).unwrap();
    let reset = reset_rect(background_toggle);
    assert!(visible
        .background_panel
        .contains(background_toggle.left, background_toggle.top));
    assert!(visible
        .body
        .contains(visible.background_panel.left, visible.background_panel.top));
    assert!(visible.body.contains(
        visible.background_panel.right - 1.0,
        visible.background_panel.bottom - 1.0
    ));
    assert!(visible.background_buttons.iter().all(|(rect, _)| {
        visible.background_panel.contains(rect.left, rect.top)
            && visible
                .background_panel
                .contains(rect.right - 1.0, rect.bottom - 1.0)
            && visible.body.contains(rect.left, rect.top)
            && visible.body.contains(rect.right - 1.0, rect.bottom - 1.0)
    }));
    assert!(visible.background_panel.contains(reset.left, reset.top));
    assert!(visible
        .background_panel
        .contains(reset.right - 1.0, reset.bottom - 1.0));
    assert_eq!(
        visible.hit(
            background_toggle.left + background_toggle.width() / 2.0,
            background_toggle.top + background_toggle.height() / 2.0,
        ),
        Some(background_enabled)
    );
    assert_eq!(
        visible.reset_hit(
            reset.left + reset.width() / 2.0,
            reset.top + reset.height() / 2.0,
        ),
        Some(background_enabled)
    );

    let compact_area = Rect::from_size(0.0, 0.0, 344.0, 720.0);
    let compact_top = content_layout(compact_area, "customization", Some("area-backgrounds"), 0.0);
    let compact_scroll = compact_top.section_scroll("area-backgrounds").unwrap();
    let compact = content_layout(
        compact_area,
        "customization",
        Some("area-backgrounds"),
        compact_scroll,
    );
    let compact_toggle = compact.control_rect(background_enabled).unwrap();
    let compact_reset = reset_rect(compact_toggle);
    assert!(compact.background_panel.width() > 0.0);
    assert!(compact
        .body
        .contains(compact.background_panel.left, compact.background_panel.top));
    assert!(compact.body.contains(
        compact.background_panel.right - 1.0,
        compact.background_panel.bottom - 1.0,
    ));
    assert!(compact.background_buttons.iter().all(|(rect, _)| compact
        .background_panel
        .contains(rect.left, rect.top)
        && compact
            .background_panel
            .contains(rect.right - 1.0, rect.bottom - 1.0)
        && compact.body.contains(rect.left, rect.top)
        && compact.body.contains(rect.right - 1.0, rect.bottom - 1.0)));
    assert!(compact
        .background_panel
        .contains(compact_toggle.left, compact_toggle.top));
    assert!(compact
        .background_panel
        .contains(compact_reset.left, compact_reset.top));
    assert!(compact
        .body
        .contains(compact_reset.right - 1.0, compact_reset.bottom - 1.0,));
    assert_eq!(
        compact.hit(
            compact_toggle.left + compact_toggle.width() / 2.0,
            compact_toggle.top + compact_toggle.height() / 2.0,
        ),
        Some(background_enabled)
    );
    assert_eq!(
        compact.reset_hit(
            compact_reset.left + compact_reset.width() / 2.0,
            compact_reset.top + compact_reset.height() / 2.0,
        ),
        Some(background_enabled)
    );
}

#[test]
fn saved_settings_scroll_is_restored_and_clamped_to_new_content() {
    assert_eq!(restore_scroll(Some("120"), 80.0), 80.0);
    assert_eq!(restore_scroll(Some("-4"), 80.0), 0.0);
    assert_eq!(restore_scroll(Some("not-a-number"), 80.0), 0.0);
    assert_eq!(restore_scroll(Some("120"), 0.0), 0.0);
    assert_eq!(restore_scroll(Some("NaN"), 80.0), 0.0);
}

#[test]
fn the_navigation_lists_all_tabs_and_expands_sections_only_under_customization() {
    let lay = nav_layout(NAV, "general", 0.0);
    assert_eq!(
        lay.entries
            .iter()
            .filter(|(_, h)| matches!(h, NavHit::Tab(_)))
            .count(),
        TABS.len()
    );
    assert!(lay
        .entries
        .iter()
        .all(|(_, h)| !matches!(h, NavHit::Section(_))));
    let lay = nav_layout(NAV, "customization", 0.0);
    assert_eq!(
        lay.entries
            .iter()
            .filter(|(_, h)| matches!(h, NavHit::Section(_)))
            .count(),
        CUSTOMIZATION_SECTIONS.len()
    );
    let custom_index = TABS
        .iter()
        .position(|(id, _, _)| *id == "customization")
        .unwrap();
    let ai_index = TABS.iter().position(|(id, _, _)| *id == "ai").unwrap();
    let custom = lay.rect_of(NavHit::Tab(custom_index)).unwrap();
    let first = lay.rect_of(NavHit::Section(0)).unwrap();
    let ai = lay.rect_of(NavHit::Tab(ai_index)).unwrap();
    assert!(first.top > custom.bottom && first.bottom < ai.top);
    assert_eq!(
        lay.hit(300.0, custom.top + 5.0),
        Some(NavHit::Tab(custom_index))
    );
}

#[test]
fn expanded_customization_navigation_scrolls_and_clips_hit_targets() {
    let top = nav_layout(NAV, "customization", 0.0);
    assert_eq!(top.scroll, 0.0);
    assert!(top.max_scroll() > 0.0);
    assert!(top.scrollbar.is_some());

    let last_section = top
        .rect_of(NavHit::Section(CUSTOMIZATION_SECTIONS.len() - 1))
        .unwrap();
    assert!(last_section.bottom > top.scroll_area.bottom);
    assert_eq!(
        top.hit(last_section.left + 4.0, last_section.top + 4.0),
        None,
        "被视口裁掉的分区不能命中"
    );

    let bottom = nav_layout(NAV, "customization", top.max_scroll());
    assert_eq!(bottom.scroll, bottom.max_scroll());
    assert!(bottom.scrollbar.unwrap().thumb.top > top.scrollbar.unwrap().thumb.top);
    let last_section = bottom
        .rect_of(NavHit::Section(CUSTOMIZATION_SECTIONS.len() - 1))
        .unwrap();
    assert!(bottom.scroll_area.contains(
        (last_section.left + last_section.right) / 2.0,
        (last_section.top + last_section.bottom) / 2.0
    ));
    assert_eq!(
        bottom.hit(
            (last_section.left + last_section.right) / 2.0,
            (last_section.top + last_section.bottom) / 2.0
        ),
        Some(NavHit::Section(CUSTOMIZATION_SECTIONS.len() - 1))
    );
    let plugin = bottom.rect_of(NavHit::Tab(TABS.len() - 1)).unwrap();
    assert!(bottom.scroll_area.contains(
        (plugin.left + plugin.right) / 2.0,
        (plugin.top + plugin.bottom) / 2.0
    ));
    assert_eq!(
        bottom.hit(
            bottom.scrollbar.unwrap().thumb.left + 1.0,
            bottom.scrollbar.unwrap().thumb.top + 1.0
        ),
        Some(NavHit::Scrollbar)
    );
}

#[test]
fn every_setting_row_gets_a_control_rect_inside_the_card() {
    let lay = content_layout(MAIN, "general", None, 0.0);
    let n: usize = descriptors_for("general", None)
        .iter()
        .map(|(_, v)| v.len())
        .sum();
    assert_eq!(lay.controls.len(), n);
    for (r, _) in &lay.controls {
        assert!(r.right <= MAIN.right - 24.0 - 16.0 + 0.01);
        assert!(r.width() > 0.0);
    }
    assert!(lay.content_height > 0.0);
}

#[test]
fn a_boolean_paints_a_switch_and_an_enum_paints_a_select() {
    let read = |d: &SettingDescriptor| d.default_value.clone();
    let model = ContentModel {
        tab: "general",
        section: None,
        query: "",
        read: &read,
        editing: None,
        pointer: None,
    };
    let lay = content_layout(MAIN, "general", None, 0.0);
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint_content(&mut list, MAIN, &lay, &model, 0.0, &p);
    let on_knob = crate::ui::surfaces::on_accent_color(&p);
    assert!(list.cmds().iter().any(|c| matches!(
        c,
        DrawCmd::RoundedRect { color, .. }
            if *color == p.accent || *color == p.switch_track(false)
    )));
    assert!(list.cmds().iter().any(|c| matches!(
        c,
        DrawCmd::RoundedRect { color, .. }
            if *color == on_knob || *color == p.switch_thumb()
    )));
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::RoundedRectAlpha { color, .. } if *color == 0xFFFFFF)));
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Icon { icon, .. } if *icon == Icon::CHEVRON_DOWN)));
    assert!(
        !list
            .cmds()
            .iter()
            .any(|c| matches!(c, DrawCmd::Icon { icon, .. } if *icon == Icon::ROTATE_CCW)),
        "未修改的设置项不应渲染重置按钮"
    );
    assert!(list.cmds().iter().any(
        |c| matches!(c, DrawCmd::Text { text, style: TextStyle::Large, .. } if text == "通用")
    ));
    assert!(list.finish().is_ok());

    let modified_read = |d: &SettingDescriptor| {
        if d.key == "general.toastDuration" {
            SettingValue::Number(1000.0)
        } else {
            d.default_value.clone()
        }
    };
    let modified_model = ContentModel {
        read: &modified_read,
        ..model
    };
    let mut modified_list = DrawList::new();
    paint_content(&mut modified_list, MAIN, &lay, &modified_model, 0.0, &p);
    assert!(
        modified_list
            .cmds()
            .iter()
            .any(|c| matches!(c, DrawCmd::Icon { icon, .. } if *icon == Icon::ROTATE_CCW)),
        "已修改的设置项应渲染恢复默认按钮"
    );
}

#[test]
fn neutral_switch_keeps_both_states_and_the_light_knob_distinct() {
    let descriptor = app_settings::descriptor("background.enabled").unwrap();
    let rect = Rect::new(10.0, 10.0, 54.0, 34.0);
    for dark in [false, true] {
        for accent in [0x3b82f6, 0x22c55e, 0xa855f7, 0xfacc15] {
            let p = theme::with_accent(*theme::tokens().palette(dark), accent, dark);
            assert!(theme::luminance(p.switch_thumb()) > 0.85);
            assert_eq!(p.switch_track(true), p.accent);
            assert_ne!(p.switch_track(true), p.switch_track(false));
            for on in [false, true] {
                let expected_track = p.switch_track(on);
                let expected_track_border = if on {
                    theme::mix(0x000000, p.accent, 0.16)
                } else {
                    p.border_strong()
                };
                let knob_x = if on { 34.0 } else { 14.0 };
                let expected_knob = Rect::new(knob_x, 14.0, knob_x + 16.0, 30.0);
                let expected_knob_fill = if on {
                    crate::ui::surfaces::on_accent_color(&p)
                } else {
                    p.switch_thumb()
                };
                let expected_knob_border = if on {
                    theme::mix(0x000000, p.accent, 0.22)
                } else {
                    p.border_strong()
                };
                assert_ne!(expected_track, expected_knob_fill);
                let mut list = DrawList::new();
                paint::paint_control(
                    &mut list,
                    rect,
                    descriptor,
                    &SettingValue::Bool(on),
                    None,
                    false,
                    &p,
                );
                assert!(list.cmds().iter().any(|command| matches!(
                    command,
                    DrawCmd::RoundedRect { rect: painted, color, .. }
                        if *painted == rect && *color == expected_track
                )));
                assert!(list.cmds().iter().any(|command| matches!(
                    command,
                    DrawCmd::RoundedBorder { rect: painted, color, .. }
                        if *painted == rect && *color == expected_track_border
                )));
                assert!(list.cmds().iter().any(|command| matches!(
                    command,
                    DrawCmd::RoundedRect { rect: painted, color, .. }
                        if *painted == expected_knob && *color == expected_knob_fill
                )));
                assert!(list.cmds().iter().any(|command| matches!(
                    command,
                    DrawCmd::RoundedBorder { rect: painted, color, .. }
                        if *painted == expected_knob && *color == expected_knob_border
                )));
            }
            let mut disabled_list = DrawList::new();
            disabled_list.toggle_switch_enabled(rect, true, false, &p);
            assert!(disabled_list.cmds().iter().any(|command| matches!(
                command,
                DrawCmd::BeginOpacity { rect: painted, opacity }
                    if *painted == rect && (*opacity - 0.42).abs() < 1e-5
            )));
            assert!(disabled_list.cmds().iter().any(|command| matches!(
                command,
                DrawCmd::RoundedRect { rect: painted, color, .. }
                    if *painted == rect && *color == p.switch_track(false)
            )));
        }
    }
}

#[test]
fn the_shortcuts_tab_lists_every_shortcut_as_a_kbd() {
    let read = |d: &SettingDescriptor| d.default_value.clone();
    let model = ContentModel {
        tab: "shortcuts",
        section: None,
        query: "",
        read: &read,
        editing: None,
        pointer: None,
    };
    let tall = Rect::new(480.0, 69.0, 1200.0, 3000.0);
    let lay = content_layout(tall, "shortcuts", None, 0.0);
    let mut list = DrawList::new();
    paint_content(
        &mut list,
        tall,
        &lay,
        &model,
        0.0,
        theme::tokens().palette(false),
    );
    let texts: Vec<String> = list
        .cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    for (k, _, _) in GLOBAL_SHORTCUTS {
        assert!(texts.contains(&(*k).to_owned()), "缺 {k}");
    }
    assert!(texts.contains(&"Ctrl+Shift+Z".to_owned()));
}

#[test]
fn scrolling_moves_the_controls_up() {
    let a = content_layout(MAIN, "customization", Some("sidebar"), 0.0);
    let b = content_layout(MAIN, "customization", Some("sidebar"), 40.0);
    assert_eq!(a.controls[0].0.top - b.controls[0].0.top, 40.0);
    assert_eq!(a.content_height, b.content_height);
}

#[test]
fn format_setting_number_rounds_dpi_float_noise_and_keeps_fractional_steps() {
    let nav_w = app_settings::descriptor("navigation.width").unwrap();
    assert_eq!(format_setting_number(nav_w, 209.3333282470703), "209");
    assert_eq!(
        value_label(nav_w, &SettingValue::Number(209.3333282470703)),
        "209"
    );

    let line_h = app_settings::descriptor("typography.lineHeight").unwrap();
    assert_eq!(format_setting_number(line_h, 1.75), "1.75");
    assert_eq!(format_setting_number(line_h, 1.600000023841858), "1.6");
}

#[test]
fn content_scrollbar_hotzone_and_pointer_drag_cover_full_scroll_range() {
    let short_area = Rect::new(280.0, 40.0, 960.0, 320.0);
    let lay = content_layout(short_area, "customization", None, 0.0);
    assert!(!lay.scrollbar_thumb.is_empty());
    assert!(lay.scrollbar_hotzone().contains(
        (lay.scrollbar_thumb.left + lay.scrollbar_thumb.right) * 0.5,
        (lay.scrollbar_thumb.top + lay.scrollbar_thumb.bottom) * 0.5,
    ));
    let grab = lay.scrollbar_thumb.height() * 0.5;
    let at_top = scrollbar_scroll_from_pointer(
        lay.scrollbar_track,
        lay.scrollbar_thumb,
        lay.max_scroll(),
        lay.scrollbar_track.top,
        grab,
    );
    let at_bottom = scrollbar_scroll_from_pointer(
        lay.scrollbar_track,
        lay.scrollbar_thumb,
        lay.max_scroll(),
        lay.scrollbar_track.bottom,
        grab,
    );
    assert_eq!(at_top, 0.0);
    assert!((at_bottom - lay.max_scroll()).abs() < 0.01);
}

#[test]
fn font_family_settings_paint_as_dropdown_with_live_font_preview() {
    let p = theme::tokens().palette(false);
    let rect = Rect::from_size(500.0, 100.0, 228.0, 34.0);
    for key in [
        "appearance.uiFontFamily",
        "typography.fontFamily",
        "code.fontFamily",
        "assistant.codeFontFamily",
    ] {
        let d = app_settings::descriptor(key).unwrap();
        assert!(is_font_family_setting(&d.key));
        let mut list = DrawList::new();
        paint::paint_control(&mut list, rect, d, &d.default_value, None, false, p);
        assert!(
            list.cmds()
                .iter()
                .any(|c| matches!(c, DrawCmd::FontText { .. })),
            "{key} should render preview text using DrawCmd::FontText"
        );
        assert!(
            list.cmds()
                .iter()
                .any(|c| matches!(c, DrawCmd::Icon { icon, .. } if *icon == Icon::CHEVRON_DOWN)),
            "{key} should paint dropdown chevron"
        );
    }
}

#[test]
fn corner_radius_setting_renders_slider_and_snaps_across_range() {
    let d = app_settings::descriptor(theme::CORNER_RADIUS_SETTING_KEY)
        .expect("appearance.cornerRadius descriptor must exist");
    assert_eq!(d.ui_tab, "customization");
    assert_eq!(d.ui_section.as_deref(), Some("appearance"));
    assert_eq!(d.default_value, SettingValue::Number(6.0));
    assert_eq!(d.min, Some(0.0));
    assert_eq!(d.max, Some(16.0));
    assert!(is_slider_setting(&d.key));

    let rect = Rect::from_size(400.0, 100.0, control_width(d), 32.0);
    let (slider_r, num_r) = slider_split(rect);
    assert!(slider_r.width() >= 120.0);
    assert!(num_r.width() >= 64.0);
    assert_eq!(slider_value_from_x(d, slider_r, slider_r.left), 0.0);
    assert_eq!(
        slider_value_from_x(d, slider_r, (slider_r.left + slider_r.right) * 0.5),
        8.0
    );
    assert_eq!(slider_value_from_x(d, slider_r, slider_r.right), 16.0);

    let p = theme::tokens().palette(false);
    let mut list = DrawList::new();
    paint::paint_control(
        &mut list,
        rect,
        d,
        &SettingValue::Number(3.0),
        None,
        false,
        p,
    );
    assert!(
        list.cmds()
            .iter()
            .any(|c| matches!(c, DrawCmd::Circle { .. })),
        "corner radius slider should render circular thumb"
    );
    assert!(
        list.cmds()
            .iter()
            .any(|c| matches!(c, DrawCmd::Text { text, .. } if text == "3")),
        "corner radius control should display current numeric value"
    );
}

use super::*;
use crate::ui::draw::DrawCmd;

fn sample_data() -> Data {
    let mut d = Data {
        sections: vec![Vec::new(); 5],
    };
    d.sections[0].push(Card {
        name: "研究员".into(),
        description: "查资料".into(),
        source_path: "D:/ws/Agent配置/Agents/研究员.md".into(),
        read_only: false,
        fields: vec![
            text_field("Skill Routing", "explicit"),
            list_field("Tools", vec!["file_read".into(), "content_search".into()]),
            list_field("MCPs", vec![]),
        ],
    });
    d
}

fn texts(list: &DrawList) -> Vec<String> {
    list.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_nav_lists_every_section_with_its_items_indented() {
    let data = sample_data();
    let area = Rect::new(0.0, 0.0, 260.0, 800.0);
    let lay = nav_layout(area, &data, 0.0);
    let sections = lay
        .entries
        .iter()
        .filter(|(_, h)| matches!(h, NavHit::Section(_)))
        .count();
    assert_eq!(sections, 5);
    let (item_rect, _) = lay
        .entries
        .iter()
        .find(|(_, h)| *h == NavHit::Item(0, 0))
        .unwrap();
    let (sec_rect, _) = lay
        .entries
        .iter()
        .find(|(_, h)| *h == NavHit::Section(0))
        .unwrap();
    assert_eq!(item_rect.left, sec_rect.left + 24.0, "ml-6");
    assert_eq!(item_rect.top, sec_rect.bottom + 6.0);
    assert_eq!(sec_rect.height(), 38.0);
    assert_eq!(item_rect.height(), 30.0);
    let mut list = DrawList::new();
    paint_nav(
        &mut list,
        area,
        &lay,
        &data,
        0,
        None,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(
        t.contains(&"AI 定义".to_owned())
            && t.contains(&"研究员".to_owned())
            && t.contains(&"快捷 AI 功能块".to_owned())
    );
    assert!(list.finish().is_ok());
}

#[test]
fn the_content_has_five_section_cards_and_one_definition_card() {
    let data = sample_data();
    let area = Rect::new(300.0, 68.0, 1200.0, 800.0);
    let lay = layout(area, &data, 0, 0.0);
    assert_eq!(
        lay.entries
            .iter()
            .filter(|(_, h)| matches!(h, Hit::SectionCard(_)))
            .count(),
        5
    );
    assert_eq!(lay.cards.len(), 1);
    assert_eq!(lay.fields.len(), 3);
    // 新建在最右，刷新在它左边
    let (new_r, _) = lay.entries.iter().find(|(_, h)| *h == Hit::New).unwrap();
    let (ref_r, _) = lay
        .entries
        .iter()
        .find(|(_, h)| *h == Hit::Refresh)
        .unwrap();
    assert_eq!(new_r.right, area.right - PAD);
    assert!(ref_r.right < new_r.left);
    // 中等窗口三列，让配置内容尽早出现在首屏。
    let narrow = layout(Rect::new(0.0, 0.0, 800.0, 800.0), &data, 0, 0.0);
    let tops: std::collections::BTreeSet<i32> = narrow
        .entries
        .iter()
        .filter(|(_, h)| matches!(h, Hit::SectionCard(_)))
        .map(|(r, _)| r.top as i32)
        .collect();
    assert_eq!(tops.len(), 2, "五张卡三列排两行");
    let mut list = DrawList::new();
    let model = Model {
        data: &data,
        section: 0,
        loading: false,
        error: None,
        hover: None,
    };
    paint(
        &mut list,
        area,
        &lay,
        &model,
        0.0,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    for expected in [
        "Agents",
        "刷新",
        "新建",
        "研究员",
        "本页编辑",
        "file_read",
        "未定义",
    ] {
        assert!(t.iter().any(|s| s == expected), "缺 {expected}: {t:?}");
    }
    assert!(list.finish().is_ok());
}

#[test]
fn an_empty_section_shows_the_dashed_empty_state() {
    let data = sample_data();
    let area = Rect::new(300.0, 68.0, 1200.0, 800.0);
    let lay = layout(area, &data, 2, 0.0);
    assert_eq!(lay.cards.len(), 1, "空态框占一个位置");
    let mut list = DrawList::new();
    let model = Model {
        data: &data,
        section: 2,
        loading: false,
        error: Some("读取失败"),
        hover: None,
    };
    paint(
        &mut list,
        area,
        &lay,
        &model,
        0.0,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(t.contains(&"暂无定义。".to_owned()));
    assert!(t.contains(&"读取失败".to_owned()));
    assert!(t.contains(&"Tools".to_owned()));
}

#[test]
fn templates_cover_every_section_and_carry_the_placeholder() {
    for i in 0..5 {
        let (path, body) = template(i);
        assert!(path.contains("{n}"), "{path}");
        assert!(body.starts_with("---\n"));
    }
    assert_eq!(section_index("mcps"), 3);
    assert_eq!(section_index("nope"), 0);
}

#[test]
fn long_lists_wrap_without_dropping_values_or_overlapping_the_next_row() {
    let mut data = sample_data();
    let values: Vec<_> = (0..18)
        .map(|i| format!("workspace_capability_{i}"))
        .collect();
    data.sections[0][0].fields[1] = list_field("Tools", values.clone());
    for width in [520.0, 1000.0, 1600.0] {
        let lay = layout(Rect::from_size(0.0, 0.0, width, 900.0), &data, 0, 0.0);
        let field = lay.fields.iter().find(|(_, fi, _)| *fi == 1).unwrap().2;
        let tokens = badges(&values, field.width());
        assert_eq!(tokens.len(), values.len());
        assert!(tokens.last().unwrap().0.bottom > FIELD_BOX_H);
        assert!(tokens.iter().all(|(rect, _)| rect.right <= field.width()
            && rect.bottom + FIELD_LABEL_H <= field.height()));
        let next = lay.fields.iter().find(|(_, fi, _)| *fi == 2).unwrap().2;
        assert!(next.top >= field.bottom + 20.0);
    }
}

#[test]
fn scrolled_sidebar_rows_cannot_steal_clicks_from_its_pinned_header() {
    let data = sample_data();
    let area = Rect::from_size(0.0, 0.0, 260.0, 240.0);
    let lay = nav_layout(area, &data, 70.0);
    assert!(lay.max_scroll() > 0.0);
    assert_eq!(lay.hit(40.0, 30.0), Some(NavHit::Back));
    assert_eq!(lay.hit(40.0, 70.0), None);
}

#[test]
fn agent_config_nav_and_cards_never_bleed_wallpaper_holes() {
    use mochi_core::app_settings::SettingValue;
    let viewport = Rect::from_size(0.0, 0.0, 1440.0, 900.0);
    let nav_area = Rect::new(0.0, 48.0, 260.0, 900.0);
    let main_area = Rect::new(260.0, 48.0, 1440.0, 900.0);
    let mut data = sample_data();
    data.sections[3].push(Card {
        name: "Mochi MCP".into(),
        description: "MCP 服务".into(),
        source_path: "D:/ws/Agent配置/MCPs/mochi/MCP.md".into(),
        read_only: false,
        fields: vec![text_field("ui.agent_config.field.transport", "stdio")],
    });

    for dark in [false, true] {
        crate::ui::settings_values::reset();
        crate::ui::settings_values::override_for_preview(&[
            ("background.enabled", SettingValue::Bool(true)),
            ("background.imageOpacity", SettingValue::Number(35.0)),
        ]);
        let p = theme::tokens().palette(dark);

        for (section, err, hover) in [
            (0, None, Some(Hit::OpenSource(0))),
            (2, Some("测试错误横幅"), Some(Hit::SectionCard(1))),
            (3, None, Some(Hit::InstallMcpClients)),
        ] {
            let nav_lay = nav_layout(nav_area, &data, 0.0);
            let lay = layout(main_area, &data, section, 0.0);
            let model = Model {
                data: &data,
                section,
                loading: false,
                error: err,
                hover,
            };
            let mut list = DrawList::new();
            list.rect(viewport, p.background);
            paint_nav(
                &mut list,
                nav_area,
                &nav_lay,
                &data,
                section,
                Some(NavHit::Back),
                p,
            );
            paint(&mut list, main_area, &lay, &model, 0.0, p);
            crate::ui::background::apply(&mut list, "wallpaper.png", (1920, 1080), viewport, p);
            assert!(list.finish().is_ok());
            let surfaces: Vec<Rect> = list
                .cmds()
                .iter()
                .filter_map(|cmd| match cmd {
                    DrawCmd::WallpaperSurface { rect, .. } => Some(*rect),
                    _ => None,
                })
                .collect();
            assert_eq!(
                surfaces,
                vec![nav_area, main_area],
                "dark={dark} section={section}: child cards/inputs leaked wallpaper holes: {surfaces:?}"
            );
        }

        let mut source_list = DrawList::new();
        source_list.rect(main_area, p.area_main_default);
        let mp = crate::ui::surfaces::material_palette(p);
        let mut field = TextField::new("# Agent\nprompt: hello\n");
        let source_rect = Rect::new(260.0, 64.0, 1200.0, 740.0);
        paint_source_field(&mut field, &mut source_list, source_rect, true, &mp);
        crate::ui::background::apply(
            &mut source_list,
            "wallpaper.png",
            (1920, 1080),
            main_area,
            p,
        );
        assert!(source_list.finish().is_ok());
        assert_eq!(
            source_list
                .cmds()
                .iter()
                .filter(|cmd| matches!(cmd, DrawCmd::WallpaperSurface { .. }))
                .count(),
            0,
            "dark={dark}: source editor field leaked WallpaperSurface"
        );
    }
    crate::ui::settings_values::reset();
}

use super::*;
use crate::ui::draw::DrawCmd;

const AREA: Rect = Rect {
    left: 0.0,
    top: 32.0,
    right: 220.0,
    bottom: 800.0,
};

fn types() -> Vec<(String, String)> {
    vec![
        ("knowledge-base".into(), "知识库".into()),
        ("ai-prompts".into(), "AI 提示词".into()),
        ("problem-set".into(), "刷题库".into()),
    ]
}

fn libraries() -> Vec<(String, String)> {
    vec![
        ("knowledge-base".into(), "计算机通识".into()),
        ("knowledge-base".into(), "面试经历".into()),
        ("ai-prompts".into(), "提示词".into()),
        ("problem-set".into(), "LeetCode".into()),
    ]
}

fn expanded() -> HashSet<String> {
    [DEFAULT_EXPANDED_TYPE.to_owned()].into_iter().collect()
}

fn model<'a>(
    types: &'a [(String, String)],
    libs: &'a [(String, String)],
    exp: &'a HashSet<String>,
    collapsed: bool,
) -> NavModel<'a> {
    NavModel {
        types,
        libraries: libs,
        library_ids: &[],
        expanded_types: exp,
        creating: None,
        inbox_count: 0,
        peers_unread: 0,
        collapsed,
        active_item: Some(NavItem::Home),
        plugin_entries: &[],
        active_plugin: None,
        selected_library: Some(0),
        hidden_libraries: HashSet::new(),
        hover: None,
        disabled: &[],
    }
}

fn texts(list: &DrawList) -> Vec<String> {
    list.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } | DrawCmd::ScaledText { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn hidden_library_rows_preserve_original_indices_and_do_not_leave_gaps() {
    let types = vec![("knowledge-base".into(), "知识库".into())];
    let libraries = vec![
        ("knowledge-base".into(), "隐藏".into()),
        ("knowledge-base".into(), "可见".into()),
    ];
    let expanded = ["knowledge-base".into()].into_iter().collect();
    let mut model = model(&types, &libraries, &expanded, false);
    let area = Rect::new(0.0, 0.0, 220.0, 800.0);
    let before = layout(&model, area, 0.0);
    model.hidden_libraries.insert(0);
    let after = layout(&model, area, 0.0);
    assert!(after.rect_of(NavHit::Library(0)).is_none());
    assert_eq!(
        after.rect_of(NavHit::Library(1)).unwrap().top,
        before.rect_of(NavHit::Library(0)).unwrap().top
    );
    assert_eq!(
        after.hit(20.0, after.rect_of(NavHit::Library(1)).unwrap().top + 4.0),
        Some(NavHit::Library(1))
    );
}

#[test]
fn promoted_libraries_interleave_once_and_leave_an_empty_group() {
    use mochi_core::app_settings::{self, AppSettings, SettingValue};
    let fixture = crate::test_support::SettingsFixture::new();
    let settings = AppSettings::new(fixture.service());
    settings.write(
        app_settings::descriptor(super::super::navigation_preferences::ORDER_KEY).unwrap(),
        &SettingValue::Text(
            "home,inbox,favorites,schedule,library:one,library:two,mochi-ai,notes,recent".into(),
        ),
    );
    super::super::settings_values::load(&settings);
    super::super::settings_values::set_installed_packs(
        mochi_core::official_packs::InstalledPacks::ALL,
    );
    let (types, libraries, expanded) = (types(), libraries(), expanded());
    let ids = vec![
        "one".into(),
        "two".into(),
        "prompts".into(),
        "problems".into(),
    ];
    let mut model = model(&types, &libraries, &expanded, false);
    model.library_ids = &ids;
    let layout = layout(&model, AREA, 0.0);
    let schedule = layout.rect_of(NavHit::Item(NavItem::Schedule)).unwrap();
    let first = layout.rect_of(NavHit::Library(0)).unwrap();
    let second = layout.rect_of(NavHit::Library(1)).unwrap();
    let ai = layout.rect_of(NavHit::Item(NavItem::MochiAi)).unwrap();
    assert!(schedule.bottom < first.top && first.bottom < second.top && second.bottom < ai.top);
    for index in [0, 1] {
        assert_eq!(
            layout
                .entries
                .iter()
                .filter(|(_, hit)| *hit == NavHit::Library(index))
                .count(),
            1
        );
        assert!(layout.promoted_libraries.contains(&index));
    }
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &model,
        &layout,
        0.0,
        theme::tokens().palette(false),
    );
    assert!(texts(&list)
        .iter()
        .any(|text| text == mochi_i18n::text("ui.navigation.empty_type")));
    super::super::settings_values::reset();
}

fn icons(list: &DrawList) -> Vec<Icon> {
    list.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Icon { icon, .. } => Some(*icon),
            _ => None,
        })
        .collect()
}

#[test]
fn hiding_all_entries_removes_library_group_spacing() {
    use mochi_core::app_settings::{self, AppSettings, SettingValue};
    let fixture = crate::test_support::SettingsFixture::new();
    let settings = AppSettings::new(fixture.service());
    settings.write(
        app_settings::descriptor(super::super::navigation_preferences::HIDDEN_KEY).unwrap(),
        &SettingValue::Text(NavItem::ALL.map(NavItem::id).join(",")),
    );
    super::super::settings_values::load(&settings);
    let (t, l, e) = (types(), libraries(), expanded());
    for collapsed in [false, true] {
        let lay = layout(&model(&t, &l, &e, collapsed), AREA, 0.0);
        let hit = if collapsed {
            NavHit::TypeIcon(0)
        } else {
            NavHit::TypeHeader(0)
        };
        assert_eq!(lay.rect_of(hit).unwrap().top, lay.scroll_area.top + 4.0);
    }
    super::super::settings_values::reset();
}

#[test]
fn available_primary_entries_remain_after_workspace_tools_move_to_titlebar() {
    let (t, l, e) = (types(), libraries(), expanded());
    let lay = layout(&model(&t, &l, &e, false), AREA, 0.0);
    let items: Vec<NavItem> = lay
        .entries
        .iter()
        .filter_map(|(_, h)| match h {
            NavHit::Item(i) => Some(*i),
            _ => None,
        })
        .collect();
    assert_eq!(
        items,
        vec![
            NavItem::Home,
            NavItem::Inbox,
            NavItem::Favorites,
            NavItem::Schedule,
            NavItem::MochiAi,
            NavItem::QuickNote,
            NavItem::Recent,
            NavItem::Graph,
        ]
    );
    assert!(lay.rect_of(NavHit::Item(NavItem::Peers)).is_none());
    assert!(lay.rect_of(NavHit::Item(NavItem::Templates)).is_none());
    assert!(lay.rect_of(NavHit::Item(NavItem::Automations)).is_none());
}

#[test]
fn entries_use_inherited_line_height_with_a_1px_gap_below_the_header() {
    let (t, l, e) = (types(), libraries(), expanded());
    let lay = layout(&model(&t, &l, &e, false), AREA, 0.0);
    let home = lay.rect_of(NavHit::Item(NavItem::Home)).unwrap();
    let inbox = lay.rect_of(NavHit::Item(NavItem::Inbox)).unwrap();
    let header = 16.0 + LOGO + 12.0 + ITEM_HEIGHT + 8.0;
    assert!((home.top - (AREA.top + header + 4.0)).abs() < 0.01);
    assert!((home.height() - ITEM_HEIGHT).abs() < 0.01);
    assert_eq!(inbox.top - home.bottom, 1.0);
    // px-2
    assert_eq!(home.left, AREA.left + 8.0);
    assert_eq!(home.right, AREA.right - 8.0);
}

#[test]
fn only_the_default_expanded_type_lists_its_libraries() {
    let (t, l, e) = (types(), libraries(), expanded());
    let lay = layout(&model(&t, &l, &e, false), AREA, 0.0);
    let libs: Vec<usize> = lay
        .entries
        .iter()
        .filter_map(|(_, h)| match h {
            NavHit::Library(i) => Some(*i),
            _ => None,
        })
        .collect();
    // 知识库展开：0、1；刷题库折叠：LeetCode(3) 不出现；ai-prompts 永不出现
    assert_eq!(libs, vec![0, 1]);
    let headers: Vec<usize> = lay
        .entries
        .iter()
        .filter_map(|(_, h)| match h {
            NavHit::TypeHeader(i) => Some(*i),
            _ => None,
        })
        .collect();
    assert_eq!(headers, vec![0, 2], "ai-prompts 类型不该列出");
}

#[test]
fn a_library_row_keeps_the_original_index() {
    let (t, l) = (types(), libraries());
    let e: HashSet<String> = ["problem-set".to_owned()].into_iter().collect();
    let lay = layout(&model(&t, &l, &e, false), AREA, 0.0);
    let libs: Vec<usize> = lay
        .entries
        .iter()
        .filter_map(|(_, h)| match h {
            NavHit::Library(i) => Some(*i),
            _ => None,
        })
        .collect();
    assert_eq!(libs, vec![3], "过滤掉 ai-prompts 后下标不能跟着挪");
}

#[test]
fn library_rows_use_label_line_height_and_type_headers_have_a_plus_on_the_right() {
    let (t, l, e) = (types(), libraries(), expanded());
    let lay = layout(&model(&t, &l, &e, false), AREA, 0.0);
    let row = lay.rect_of(NavHit::Library(0)).unwrap();
    assert!((row.height() - LIBRARY_ROW_HEIGHT).abs() < 0.01);
    let header = lay.rect_of(NavHit::TypeHeader(0)).unwrap();
    let plus = lay.rect_of(NavHit::TypeAdd(0)).unwrap();
    assert_eq!(plus.right, header.right);
    // 点击「+」区域应优先命中 TypeAdd（盖在 TypeHeader 上方）
    assert_eq!(
        lay.hit(plus.left + 4.0, plus.top + 4.0),
        Some(NavHit::TypeAdd(0))
    );
    assert_eq!(
        lay.hit(header.left + 4.0, header.top + 4.0),
        Some(NavHit::TypeHeader(0))
    );
}

#[test]
fn collapsed_shows_only_icons_and_type_icons() {
    let (t, l, e) = (types(), libraries(), expanded());
    let m = model(&t, &l, &e, true);
    let lay = layout(&m, Rect::new(0.0, 32.0, 60.0, 800.0), 0.0);
    assert!(lay
        .entries
        .iter()
        .all(|(_, h)| !matches!(h, NavHit::Library(_) | NavHit::TypeHeader(_))));
    let type_icons = lay
        .entries
        .iter()
        .filter(|(_, h)| matches!(h, NavHit::TypeIcon(_)))
        .count();
    assert_eq!(type_icons, 2);
    let home = lay.rect_of(NavHit::Item(NavItem::Home)).unwrap();
    assert_eq!(home.height(), 40.0, "折叠态 p-2.5 + 20 图标");

    let mut list = DrawList::new();
    paint(
        &mut list,
        Rect::new(0.0, 32.0, 60.0, 800.0),
        &m,
        &lay,
        0.0,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(
        !t.iter().any(|s| {
            s == mochi_i18n::text("ui.chrome.app_name")
                || s == mochi_i18n::text("ui.navigation.search")
                || s == NavItem::Home.label()
        }),
        "折叠时不画文字: {t:?}"
    );
    assert!(icons(&list).contains(&Icon::HOME));
    assert!(list.finish().is_ok());
}

#[test]
fn the_active_entry_uses_neutral_selection_and_selected_library_gets_the_background_color() {
    let (t, l, e) = (types(), libraries(), expanded());
    let m = model(&t, &l, &e, false);
    let lay = layout(&m, AREA, 0.0);
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(&mut list, AREA, &m, &lay, 0.0, &p);

    let tint = p.selection_background_on(p.area_navigation_default);
    let tinted: Vec<Rect> = list
        .cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::RoundedRect { rect, color, .. } if *color == tint => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(tinted.len(), 1);
    assert_eq!(tinted[0], lay.rect_of(NavHit::Item(NavItem::Home)).unwrap());

    let selected: Vec<Rect> = list
        .cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::RoundedRect { rect, color, .. } if *color == p.background => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(selected, vec![lay.rect_of(NavHit::Library(0)).unwrap()]);
    assert!(list.finish().is_ok());
}

#[test]
fn every_entry_paints_its_lucide_icon_and_label() {
    let (t, l, e) = (types(), libraries(), expanded());
    let m = model(&t, &l, &e, false);
    let lay = layout(&m, AREA, 0.0);
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &m,
        &lay,
        0.0,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    let ic = icons(&list);
    for item in [
        NavItem::Home,
        NavItem::Inbox,
        NavItem::Favorites,
        NavItem::Schedule,
        NavItem::MochiAi,
        NavItem::QuickNote,
        NavItem::Recent,
    ] {
        assert!(
            t.iter().any(|text| text == item.label()),
            "缺 {}",
            item.label()
        );
        assert!(ic.contains(&item.icon()), "缺图标 {:?}", item.icon());
    }
    assert!(!t.contains(&mochi_i18n::text("ui.navigation.item.templates").to_owned()));
    assert!(!t.contains(&mochi_i18n::text("ui.navigation.item.automations").to_owned()));
    assert!(t.contains(&mochi_i18n::text("ui.common.settings").to_owned()));
    assert!(!t.contains(&"第三方库".to_owned()));
    assert_eq!(
        lay.scroll_area.bottom,
        lay.rect_of(NavHit::Settings).unwrap().top - 8.0
    );
    assert!(t.contains(&mochi_i18n::text("ui.navigation.search").to_owned()));
    assert!(ic.contains(&Icon::SETTINGS) && ic.contains(&Icon::SEARCH) && ic.contains(&Icon::PLUS));
}

#[test]
fn the_inbox_badge_shows_the_count_and_caps_at_99_plus() {
    let (t, l, e) = (types(), libraries(), expanded());
    let mut m = model(&t, &l, &e, false);
    m.inbox_count = 7;
    let lay = layout(&m, AREA, 0.0);
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &m,
        &lay,
        0.0,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).contains(&"7".to_owned()));

    m.inbox_count = 150;
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &m,
        &lay,
        0.0,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).contains(&"99+".to_owned()));
}

#[test]
fn an_expanded_type_without_libraries_says_none() {
    let t = vec![("empty".to_owned(), "空类型".to_owned())];
    let e: HashSet<String> = ["empty".to_owned()].into_iter().collect();
    let m = model(&t, &[], &e, false);
    let lay = layout(&m, AREA, 0.0);
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &m,
        &lay,
        0.0,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).contains(&mochi_i18n::text("ui.navigation.empty_type").to_owned()));
}

#[test]
fn the_new_library_field_replaces_the_none_row_and_shows_errors_below() {
    let t = vec![("empty".to_owned(), "空类型".to_owned())];
    let e: HashSet<String> = ["empty".to_owned()].into_iter().collect();
    let field = TextField::localized("ui.navigation.placeholder.library_name");
    let mut m = model(&t, &[], &e, false);
    m.creating = Some(("empty", &field, "名称不能为空"));
    let lay = layout(&m, AREA, 0.0);
    assert!(lay.rect_of(NavHit::NewLibraryField).is_some());
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &m,
        &lay,
        0.0,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(!t.contains(&mochi_i18n::text("ui.navigation.empty_type").to_owned()));
    assert!(
        t.contains(&mochi_i18n::text("ui.navigation.placeholder.library_name").to_owned()),
        "占位文字"
    );
    assert!(t.contains(&"名称不能为空".to_owned()));
}

#[test]
fn the_settings_button_is_pinned_to_the_bottom_regardless_of_scroll() {
    let (t, l, e) = (types(), libraries(), expanded());
    let m = model(&t, &l, &e, false);
    let a = layout(&m, AREA, 0.0).rect_of(NavHit::Settings).unwrap();
    let b = layout(&m, AREA, 500.0).rect_of(NavHit::Settings).unwrap();
    assert_eq!(a, b);
    // px-2 py-2：距底 8
    assert_eq!(a.bottom, AREA.bottom - 8.0);
    assert!((a.height() - ITEM_HEIGHT).abs() < 0.01);
}

#[test]
fn scrolling_moves_the_list_but_not_the_header() {
    let (t, l, e) = (types(), libraries(), expanded());
    let m = model(&t, &l, &e, false);
    let a = layout(&m, AREA, 0.0);
    let b = layout(&m, AREA, 10.0);
    assert_eq!(a.rect_of(NavHit::Search), b.rect_of(NavHit::Search));
    let ha = a.rect_of(NavHit::Item(NavItem::Home)).unwrap();
    let hb = b.rect_of(NavHit::Item(NavItem::Home)).unwrap();
    assert_eq!(ha.top - hb.top, 10.0);
}

#[test]
fn rows_scrolled_out_of_the_list_area_cannot_be_hit() {
    // 把窗口压得很矮，让库行滚到设置按钮底下
    let (t, l, e) = (types(), libraries(), expanded());
    let m = model(&t, &l, &e, false);
    let short = Rect::new(0.0, 32.0, 220.0, 300.0);
    let lay = layout(&m, short, 0.0);
    assert!(
        lay.rect_of(NavHit::Library(1)).is_none(),
        "被设置块盖住的行不该能点"
    );
    assert!(lay.max_scroll() > 0.0);
}

#[test]
fn clipped_portion_of_a_row_cannot_capture_header_or_footer_clicks() {
    let (t, l, e) = (types(), libraries(), expanded());
    let lay = layout(&model(&t, &l, &e, false), AREA, 10.0);
    let row = lay.rect_of(NavHit::Item(NavItem::Home)).unwrap();
    assert!(row.top < lay.scroll_area.top);
    assert_eq!(lay.hit(row.left + 20.0, lay.scroll_area.top - 2.0), None);
    assert_eq!(
        lay.hit(row.left + 20.0, lay.scroll_area.top + 2.0),
        Some(NavHit::Item(NavItem::Home))
    );
}

#[test]
fn a_zero_sized_rail_produces_nothing() {
    let (t, l, e) = (types(), libraries(), expanded());
    let m = model(&t, &l, &e, false);
    let lay = layout(&m, Rect::ZERO, 0.0);
    assert!(lay.entries.is_empty());
    let mut list = DrawList::new();
    paint(
        &mut list,
        Rect::ZERO,
        &m,
        &lay,
        0.0,
        theme::tokens().palette(false),
    );
    assert!(list.is_empty());
}

#[test]
fn library_icons_default_to_balanced_20px_and_respect_custom_icon_size_setting() {
    use mochi_core::app_settings::{self, AppSettings, SettingValue};
    let fixture = crate::test_support::SettingsFixture::new();
    let settings = AppSettings::new(fixture.service());
    super::super::settings_values::load(&settings);

    let types = vec![("knowledge-base".into(), "知识库".into())];
    let libraries = vec![
        ("knowledge-base".into(), "打印机库".into()),
        ("knowledge-base".into(), "Emoji库".into()),
        ("knowledge-base".into(), "失效图标库".into()),
    ];
    let expanded = ["knowledge-base".into()].into_iter().collect();
    let model = model(&types, &libraries, &expanded, false);
    let lay = layout(&model, AREA, 0.0);
    let appearances = vec![
        Some(LibraryAppearance {
            icon: Some("FluentPrinter"),
            palette: None,
            background: None,
        }),
        Some(LibraryAppearance {
            icon: Some("📚"),
            palette: None,
            background: None,
        }),
        Some(LibraryAppearance {
            icon: Some("UnknownLegacyIconIdentifier"),
            palette: None,
            background: None,
        }),
    ];

    let mut list = DrawList::new();
    paint_with_library_appearances(
        &mut list,
        AREA,
        &model,
        &lay,
        0.0,
        theme::tokens().palette(false),
        Some(&appearances),
    );

    let first_row = lay.rect_of(NavHit::Library(0)).unwrap();
    let printer = super::super::icons::named("FluentPrinter").unwrap();
    let printer_rect = list
        .cmds()
        .iter()
        .find_map(|cmd| match cmd {
            DrawCmd::Icon { rect, icon, .. } if *icon == printer => Some(*rect),
            _ => None,
        })
        .expect("FluentPrinter should be drawn");
    assert!((printer_rect.width() - 20.0).abs() < 0.01);
    assert!((printer_rect.height() - 20.0).abs() < 0.01);
    assert!(printer_rect.left >= first_row.left && printer_rect.right <= first_row.right);
    assert!(texts(&list).contains(&"📚".to_owned()));
    assert!(!texts(&list).contains(&"UnknownLegacyIconIdentifier".to_owned()));

    let third_row = lay.rect_of(NavHit::Library(2)).unwrap();
    assert!(
        list.cmds().iter().any(|cmd| matches!(
            cmd,
            DrawCmd::Icon { rect, icon, .. }
                if *icon == Icon::FOLDER
                    && rect.top >= third_row.top
                    && rect.bottom <= third_row.bottom
        )),
        "unrecognized custom icon identifiers should fall back to Icon::FOLDER"
    );

    settings.write(
        app_settings::descriptor("navigation.libraryIconSize").unwrap(),
        &SettingValue::Number(24.0),
    );
    super::super::settings_values::load(&settings);
    let mut resized_list = DrawList::new();
    paint_with_library_appearances(
        &mut resized_list,
        AREA,
        &model,
        &lay,
        0.0,
        theme::tokens().palette(false),
        Some(&appearances),
    );
    let resized_rect = resized_list
        .cmds()
        .iter()
        .find_map(|cmd| match cmd {
            DrawCmd::Icon { rect, icon, .. } if *icon == printer => Some(*rect),
            _ => None,
        })
        .unwrap();
    assert!((resized_rect.width() - 24.0).abs() < 0.01);
    let label_rect = resized_list
        .cmds()
        .iter()
        .find_map(|cmd| match cmd {
            DrawCmd::Text { rect, text, .. } | DrawCmd::ScaledText { rect, text, .. }
                if text == "打印机库" =>
            {
                Some(*rect)
            }
            _ => None,
        })
        .unwrap();
    assert!(
        label_rect.left >= resized_rect.right + 7.5,
        "library label should shift right cleanly so larger icons never overlap text"
    );

    super::super::settings_values::reset();
}

use super::*;
use crate::ui::chrome::{Chrome, ChromeState, WorkspaceView};
use crate::ui::draw::DrawCmd;
use mochi_core::marketplace::{InstalledRecord, PackageStatus};
use std::path::PathBuf;

fn painted_texts(state: &State, area: Rect) -> Vec<String> {
    let lay = layout(state, area);
    let mut list = DrawList::new();
    paint(&mut list, state, &lay, theme::tokens().palette(false));
    assert!(list.finish().is_ok());
    list.cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn release_link_appears_after_loading_a_published_catalog() {
    let mut state = State::default();
    let area = Rect::from_size(0.0, 0.0, 900.0, 640.0);
    let empty = layout(&state, area);
    assert!(empty.rect_of(Hit::Releases).is_none());
    assert!(empty.rect_of(Hit::Refresh).is_some());
    state.catalog.release = "v1".into();
    assert!(layout(&state, area).rect_of(Hit::Releases).is_some());
}

#[test]
fn marketplace_entry_is_immediately_left_of_desktop_control_and_not_draggable() {
    let chrome = Chrome::build(
        &ChromeState::default(),
        Rect::from_size(0.0, 0.0, 1200.0, 800.0),
    );
    let market = chrome.tree.rect(chrome.marketplace_toggle);
    assert_eq!(market.right, chrome.tree.rect(chrome.desktop_toggle).left);
    assert_eq!(
        chrome.hit(market.left + 12.0, market.top + 12.0),
        Some(crate::ui::layout::NodeKey::TitleBarMarketplace)
    );
    let state = ChromeState {
        view: WorkspaceView::Marketplace,
        ..Default::default()
    };
    assert!(state.view.hides_left_panel());
    assert_eq!(
        crate::view::MainContent::resolve(&state, false, None),
        crate::view::MainContent::Standalone(WorkspaceView::Marketplace)
    );
}

#[test]
fn marketplace_pagination_and_all_eight_filters_select_real_items() {
    let mut state = State {
        catalog: fixtures::catalog(),
        ..Default::default()
    };
    let area = Rect::from_size(0.0, 0.0, 1000.0, 800.0);
    assert_eq!(state.pages(), 2);
    for (page, count) in [(0, 12), (1, 8)] {
        state.page = page;
        let lay = layout(&state, area);
        let items: Vec<_> = lay
            .entries
            .iter()
            .filter_map(|(_, h)| if let Hit::Item(i) = h { Some(*i) } else { None })
            .collect();
        assert_eq!(items.len(), count);
        assert_eq!(items[0], page * PAGE_SIZE);
        assert_eq!(
            lay.entries.iter().any(|(_, h)| *h == Hit::Previous),
            page > 0
        );
        assert_eq!(lay.entries.iter().any(|(_, h)| *h == Hit::Next), page < 1);
    }
    for category in Category::ALL {
        state.category = Some(category);
        state.page = 0;
        assert!(state
            .filtered()
            .iter()
            .all(|i| state.catalog.packages[*i].category == category));
        assert!(!state.filtered().is_empty());
    }
}

#[test]
fn marketplace_responsive_grid_and_search_bar_never_overlap_or_intercept_controls() {
    let mut state = State {
        catalog: fixtures::catalog(),
        ..Default::default()
    };
    state.query.set_text("手记");
    for width in [320.0, 360.0, 460.0, 620.0, 960.0, 1200.0, 1440.0] {
        let area = Rect::from_size(16.0, 40.0, width, 740.0);
        for scroll in [0.0, 9999.0] {
            state.scroll = scroll;
            let lay = layout(&state, area);
            assert!(lay.rect_of(Hit::Query).is_some(), "{width}: missing Query");
            assert!(
                lay.rect_of(Hit::ClearQuery).is_some(),
                "{width}: missing ClearQuery"
            );
            let header_and_tabs: Vec<_> = lay
                .entries
                .iter()
                .filter(|(_, h)| {
                    matches!(
                        h,
                        Hit::Query
                            | Hit::ClearQuery
                            | Hit::Refresh
                            | Hit::Releases
                            | Hit::Category(_)
                    )
                })
                .collect();
            for (idx, (r, h)) in header_and_tabs.iter().enumerate() {
                for (other_r, other_h) in header_and_tabs.iter().skip(idx + 1) {
                    assert!(
                        r.intersect(other_r).is_empty(),
                        "{width}: {h:?} overlaps {other_h:?}"
                    );
                }
            }
            for (rect, hit) in &lay.entries {
                assert!(
                    rect.left >= lay.content.left && rect.right <= lay.content.right + 0.1,
                    "{width}: {hit:?}"
                );
                if !matches!(hit, Hit::Item(_)) {
                    assert_eq!(
                        lay.hit(rect.left + 3.0, rect.top + 3.0),
                        Some(*hit),
                        "{width}: {hit:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn marketplace_search_filters_across_metadata_and_renders_empty_state() {
    let mut state = State {
        catalog: fixtures::catalog(),
        ..Default::default()
    };
    let area = Rect::from_size(0.0, 0.0, 960.0, 760.0);

    // ClearQuery hidden when query is empty
    assert!(layout(&state, area).rect_of(Hit::ClearQuery).is_none());

    // Filter by case-insensitive title/kind/id/author
    state.query.set_text("github");
    let matched = state.filtered();
    assert!(!matched.is_empty());
    assert!(matched
        .iter()
        .all(|&idx| state.catalog.packages[idx].title.contains("GitHub")));
    assert!(layout(&state, area).rect_of(Hit::ClearQuery).is_some());

    state.query.set_text("sample-7");
    assert_eq!(state.filtered(), vec![7]);

    state.query.set_text("Community workflow");
    let community_wf = state.filtered();
    assert!(!community_wf.is_empty());
    assert!(community_wf.iter().all(|&idx| {
        let p = &state.catalog.packages[idx];
        p.author == "Community" && p.kind == "workflow"
    }));

    // Empty search result displays localized empty copy
    state.query.set_text("nonexistent-xyz-999");
    assert!(state.filtered().is_empty());
    let texts = painted_texts(&state, area);
    assert!(texts
        .iter()
        .any(|t| t.contains(mochi_i18n::text("ui.marketplace.search_empty"))));
}

#[test]
fn marketplace_install_open_and_update_transitions_work_on_grid_and_detail_views() {
    let mut state = State {
        catalog: fixtures::catalog(),
        ..Default::default()
    };
    let grid_area = Rect::from_size(0.0, 0.0, 1000.0, 800.0);
    let detail_area = Rect::from_size(0.0, 0.0, 520.0, 640.0);
    let key0 = state.catalog.packages[0].key();
    let record0 = InstalledRecord {
        id: state.catalog.packages[0].id.clone(),
        kind: state.catalog.packages[0].kind.clone(),
        version: "1.0.0".into(),
        installed_at_ms: 100,
        target_path: PathBuf::from("D:/ws/.mochi/templates/sample-0"),
        record_id: None,
    };

    // 1. NotInstalled -> Install(0) hits before Item(0) on grid, and visible on detail
    let grid_lay = layout(&state, grid_area);
    let install_btn = grid_lay.rect_of(Hit::Install(0)).expect("grid Install(0)");
    assert_eq!(
        grid_lay.hit(install_btn.left + 4.0, install_btn.top + 4.0),
        Some(Hit::Install(0))
    );
    state.selected = Some(0);
    let detail_lay = layout(&state, detail_area);
    assert!(detail_lay.max_scroll > 0.0);
    let detail_install = detail_lay
        .rect_of(Hit::Install(0))
        .expect("detail Install(0)");
    assert!(detail_install.top > detail_lay.body.bottom);
    assert_eq!(
        detail_lay.hit(detail_install.left + 5.0, detail_install.top + 5.0),
        Some(Hit::Install(0))
    );

    // 2. Installing -> action buttons & Refresh suppressed, installing pill rendered
    state.installing.insert(key0.clone());
    state.selected = None;
    let grid_installing = layout(&state, grid_area);
    assert!(grid_installing.rect_of(Hit::Install(0)).is_none());
    assert!(grid_installing.rect_of(Hit::Refresh).is_none());
    assert!(painted_texts(&state, grid_area)
        .iter()
        .any(|t| t.contains(mochi_i18n::text("ui.marketplace.installing"))));

    state.selected = Some(0);
    let detail_installing = layout(&state, detail_area);
    assert!(detail_installing.rect_of(Hit::Install(0)).is_none());
    assert!(painted_texts(&state, detail_area)
        .iter()
        .any(|t| t.contains(mochi_i18n::text("ui.marketplace.installing"))));

    // 3. Installed -> badge + OpenInstalled(0) on both Grid & Detail
    state.installing.clear();
    state
        .installed
        .insert(key0.clone(), PackageStatus::Installed(record0.clone()));
    state.selected = None;
    let grid_installed = layout(&state, grid_area);
    let open_grid = grid_installed
        .rect_of(Hit::OpenInstalled(0))
        .expect("grid OpenInstalled(0)");
    assert!(grid_installed.rect_of(Hit::Install(0)).is_none());
    assert_eq!(
        grid_installed.hit(open_grid.left + 4.0, open_grid.top + 4.0),
        Some(Hit::OpenInstalled(0))
    );
    let grid_texts = painted_texts(&state, grid_area);
    assert!(grid_texts
        .iter()
        .any(|t| t.contains(mochi_i18n::text("ui.marketplace.installed_badge"))));

    state.selected = Some(0);
    let detail_installed = layout(&state, detail_area);
    assert!(detail_installed.rect_of(Hit::OpenInstalled(0)).is_some());
    assert!(detail_installed.rect_of(Hit::Update(0)).is_none());

    // 4. UpdateAvailable -> badge + OpenInstalled(0) + Update(0), non-overlapping
    state.installed.insert(
        key0,
        PackageStatus::UpdateAvailable {
            installed: record0,
            latest_version: "2.1.0".into(),
        },
    );
    state.selected = None;
    let grid_upd = layout(&state, grid_area);
    let g_open = grid_upd
        .rect_of(Hit::OpenInstalled(0))
        .expect("grid open on update");
    let g_upd = grid_upd
        .rect_of(Hit::Update(0))
        .expect("grid update button");
    assert!(g_open.intersect(&g_upd).is_empty());
    assert_eq!(
        grid_upd.hit(g_upd.left + 4.0, g_upd.top + 4.0),
        Some(Hit::Update(0))
    );

    state.selected = Some(0);
    let detail_upd = layout(&state, detail_area);
    let d_open = detail_upd
        .rect_of(Hit::OpenInstalled(0))
        .expect("detail open on update");
    let d_upd = detail_upd
        .rect_of(Hit::Update(0))
        .expect("detail update button");
    assert!(d_open.intersect(&d_upd).is_empty());
    assert!(painted_texts(&state, detail_area)
        .iter()
        .any(|t| t.contains("2.1.0")));
}

#[test]
fn workspace_tools_remain_distinct_and_ordered_in_the_titlebar() {
    use crate::ui::layout::NodeKey;
    for width in [760.0, 1200.0, 1800.0] {
        let chrome = Chrome::build(
            &ChromeState::default(),
            Rect::from_size(0.0, 0.0, width, 800.0),
        );
        let tools = [
            (chrome.automations_toggle, NodeKey::TitleBarAutomations),
            (chrome.templates_toggle, NodeKey::TitleBarTemplates),
            (chrome.marketplace_toggle, NodeKey::TitleBarMarketplace),
            (chrome.desktop_toggle, NodeKey::TitleBarDesktop),
        ];
        let mut right = 0.0;
        for (node, key) in tools {
            let rect = chrome.tree.rect(node);
            assert!(rect.left >= right);
            assert_eq!(chrome.hit(rect.left + 10.0, rect.top + 10.0), Some(key));
            right = rect.right;
        }
        let state = ChromeState {
            view: WorkspaceView::DesktopCards,
            ..Default::default()
        };
        assert_eq!(
            crate::view::MainContent::resolve(&state, false, None),
            crate::view::MainContent::Standalone(WorkspaceView::DesktopCards)
        );
    }
}

#[test]
fn marketplace_search_cards_detail_and_tooltips_never_bleed_wallpaper_holes() {
    use mochi_core::app_settings::SettingValue;
    let viewport = Rect::from_size(0.0, 0.0, 1440.0, 900.0);
    let area = Rect::from_size(40.0, 48.0, 1280.0, 800.0);
    for dark in [false, true] {
        crate::ui::settings_values::reset();
        crate::ui::settings_values::override_for_preview(&[
            ("background.enabled", SettingValue::Bool(true)),
            ("background.imageOpacity", SettingValue::Number(35.0)),
        ]);
        let p = theme::tokens().palette(dark);

        // 1. Grid view with search query, hover tooltip, installed & update states
        let mut state = State {
            catalog: fixtures::catalog(),
            query_focused: true,
            hover: Some(Hit::Refresh),
            ..Default::default()
        };
        let key0 = state.catalog.packages[0].key();
        let key1 = state.catalog.packages[1].key();
        let rec = InstalledRecord {
            id: state.catalog.packages[0].id.clone(),
            kind: state.catalog.packages[0].kind.clone(),
            version: "1.0.0".into(),
            installed_at_ms: 1,
            target_path: PathBuf::from("D:/ws/.mochi/pkg"),
            record_id: None,
        };
        state
            .installed
            .insert(key0, PackageStatus::Installed(rec.clone()));
        state.installed.insert(
            key1,
            PackageStatus::UpdateAvailable {
                installed: rec,
                latest_version: "2.0.0".into(),
            },
        );
        state.installing.insert(state.catalog.packages[2].key());
        let grid_lay = layout(&state, area);
        let mut grid_list = DrawList::new();
        grid_list.rect(viewport, p.background);
        paint(&mut grid_list, &state, &grid_lay, p);
        crate::ui::background::apply(&mut grid_list, "wallpaper.png", (1920, 1080), viewport, p);
        assert!(grid_list.finish().is_ok());
        let grid_surfaces: Vec<Rect> = grid_list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::WallpaperSurface { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect();
        assert_eq!(
            grid_surfaces,
            vec![area],
            "dark={dark} marketplace grid leaked wallpaper holes: {grid_surfaces:?}"
        );

        // 2. Detail view
        state.selected = Some(1);
        state.hover = Some(Hit::Back);
        let detail_lay = layout(&state, area);
        let mut detail_list = DrawList::new();
        detail_list.rect(viewport, p.background);
        paint(&mut detail_list, &state, &detail_lay, p);
        crate::ui::background::apply(&mut detail_list, "wallpaper.png", (1920, 1080), viewport, p);
        assert!(detail_list.finish().is_ok());
        let detail_surfaces: Vec<Rect> = detail_list
            .cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::WallpaperSurface { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect();
        assert_eq!(
            detail_surfaces,
            vec![area],
            "dark={dark} marketplace detail leaked wallpaper holes: {detail_surfaces:?}"
        );
    }
    crate::ui::settings_values::reset();
}

#[test]
fn official_packs_are_pinned_at_top_offline_and_filterable_by_query() {
    let mut state = State::default();
    let area = Rect::new(0.0, 0.0, 1200.0, 900.0);
    let lay = layout(&state, area);
    assert_eq!(lay.official_cards.len(), OfficialPackId::AVAILABLE.len());
    for pack in OfficialPackId::AVAILABLE {
        assert!(
            lay.rect_of(Hit::OfficialPackToggle(pack)).is_some(),
            "expected pinned toggle hit for {pack:?}"
        );
    }

    assert!(lay
        .rect_of(Hit::OfficialPackToggle(OfficialPackId::Peers))
        .is_none());
    for mainline in [OfficialPackId::MochiAi, OfficialPackId::Agenda] {
        assert!(lay.rect_of(Hit::OfficialPackToggle(mainline)).is_none());
    }
    state.query.set_text("peers");
    assert!(layout(&state, area).official_cards.is_empty());

    // Searching by pack id filters official packs cleanly.
    state.query.set_text("pomodoro");
    let filtered = layout(&state, area);
    assert_eq!(filtered.official_cards.len(), 1);
    assert_eq!(filtered.official_cards[0].0, OfficialPackId::Pomodoro);
    assert!(!painted_texts(&state, area)
        .iter()
        .any(|text| text == mochi_i18n::text("ui.marketplace.search_empty")));

    // An out-of-range page is laid out as the last valid page, so the pinned
    // packs should follow that same effective page.
    state.page = 1;
    assert_eq!(layout(&state, area).official_cards.len(), 1);

    // Non-plugin category hides official packs section.
    state.page = 0;
    state.query.clear();
    state.category = Some(Category::Template);
    let templates = layout(&state, area);
    assert!(templates.official_cards.is_empty());
}

#[test]
fn official_pack_toggle_hits_follow_scroll_and_body_boundaries() {
    let mut state = State::default();
    let area = Rect::from_size(0.0, 0.0, 320.0, 600.0);
    let top = layout(&state, area);
    assert!(top.max_scroll > 0.0);

    let pack = OfficialPackId::AVAILABLE[0];
    let button = top
        .rect_of(Hit::OfficialPackToggle(pack))
        .expect("visible official pack toggle");
    let center = (
        (button.left + button.right) * 0.5,
        (button.top + button.bottom) * 0.5,
    );
    assert!(top.body.contains(center.0, center.1));
    assert_eq!(
        top.hit(center.0, center.1),
        Some(Hit::OfficialPackToggle(pack))
    );

    for point in [
        (center.0, top.body.top - 0.1),
        (center.0, top.body.bottom),
        (top.body.left - 0.1, center.1),
        (top.body.right, center.1),
    ] {
        assert_ne!(
            top.hit(point.0, point.1),
            Some(Hit::OfficialPackToggle(pack))
        );
    }

    state.scroll = top.max_scroll;
    let bottom = layout(&state, area);
    assert!(bottom.rect_of(Hit::OfficialPackToggle(pack)).is_none());

    let last_pack = *OfficialPackId::AVAILABLE.last().unwrap();
    let last_button = bottom
        .rect_of(Hit::OfficialPackToggle(last_pack))
        .expect("last official pack remains reachable at the scroll boundary");
    let last_center = (
        (last_button.left + last_button.right) * 0.5,
        (last_button.top + last_button.bottom) * 0.5,
    );
    assert!(bottom.body.contains(last_center.0, last_center.1));
    assert_eq!(
        bottom.hit(last_center.0, last_center.1),
        Some(Hit::OfficialPackToggle(last_pack))
    );
}

//! C-010 #45：独立页里的导航轨点击，以及它不能破坏的返回 / 页面行动作。
#![cfg(target_os = "macos")]

use std::sync::Mutex;

use mochi_app::platform_macos::pages::{self, PageRowAction};
use mochi_app::platform_macos::tabs::{MainView, PageKind};
use mochi_app::platform_macos::Runtime;
use mochi_app::ui::navigation::{NavHit, NavItem};

static SERIAL: Mutex<()> = Mutex::new(());

fn runtime_with(files: &[(&str, &str)]) -> (Runtime, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    for (name, source) in files {
        let path = dir.path().join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, source).unwrap();
    }
    std::env::set_var("INKCOVE_MACOS_STATE", dir.path().join("state.json"));
    let runtime = Runtime::new(mochi_app::platform_macos::state::Session::new().unwrap());
    (runtime, dir)
}

fn center(rect: mochi_app::ui::layout::Rect) -> (f32, f32) {
    ((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5)
}

fn nav_center(rt: &Runtime, hit: NavHit) -> (f32, f32) {
    let rect = nav_rect(rt, hit).expect("navigation hit has a visible rectangle");
    center(rect)
}

fn nav_rect(rt: &Runtime, hit: NavHit) -> Option<mochi_app::ui::layout::Rect> {
    let chrome = rt.build_chrome(960.0, 700.0);
    let area = chrome.tree.rect(chrome.navigation);
    let (_parts, layout) = rt.nav_layout(area);
    layout.rect_of(hit)
}

fn document_runtime() -> (Runtime, tempfile::TempDir) {
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n\n正文 A\n")]);
    rt.open_workspace(dir.path());
    rt.open_path(&dir.path().join("a.md"));
    assert_eq!(rt.main_view, MainView::Editor);
    assert!(rt.active.is_some());
    (rt, dir)
}

/// 从任何 Page 出发，可用的导航（含设置 / 搜索 / 折叠）都要真的生效。
#[test]
fn every_page_can_use_enabled_navigation() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, _dir) = document_runtime();

    // 文档 tab 已存在，所以 Knowledge 回 Editor；其余目的地由各自的动作定义。
    let destinations = vec![
        (NavHit::Item(NavItem::Home), MainView::Home),
        (NavHit::Item(NavItem::Inbox), MainView::Page(PageKind::Inbox)),
        (NavHit::Item(NavItem::Favorites), MainView::Page(PageKind::Favorites)),
        (NavHit::Item(NavItem::Schedule), MainView::Page(PageKind::Schedule)),
        (NavHit::Item(NavItem::Recent), MainView::Page(PageKind::Recent)),
        (NavHit::Item(NavItem::Templates), MainView::Page(PageKind::Templates)),
        (NavHit::Item(NavItem::Graph), MainView::Page(PageKind::Graph)),
        (NavHit::Settings, MainView::Page(PageKind::Settings)),
        (NavHit::Item(NavItem::Knowledge), MainView::Editor),
    ];

    for page in PageKind::ALL {
        let mut visible_destinations = 0;
        for (hit, expected) in destinations.iter().copied() {
            rt.open_page(page);
            assert_eq!(rt.main_view, MainView::Page(page));
            let before_tabs = rt.tabs.len();
            // 导航模型随视图变化：Settings 等页不画所有入口。本测试只点
            // 真正画出来、用户能点的那些；不要求设计上不存在的项。
            let Some(rect) = nav_rect(&rt, hit) else { continue };
            visible_destinations += 1;
            let (x, y) = center(rect);
            rt.pointer_down(x, y);
            assert_eq!(
                rt.main_view, expected,
                "from {page:?}, navigation {hit:?} must reach {expected:?}"
            );
            assert_eq!(rt.tabs.len(), before_tabs, "navigation must not drop tabs");
        }
        assert!(visible_destinations > 0, "{page:?} must render at least one navigation destination");

        // Search 是命令面板而不是整页；折叠不离开当前页。两者也从 Page 出发验证。
        rt.open_page(page);
        let (x, y) = nav_center(&rt, NavHit::Search);
        rt.pointer_down(x, y);
        assert!(rt.command.is_some(), "from {page:?}, Search must open the command palette");
        rt.close_command_palette();
        assert_eq!(rt.main_view, MainView::Page(page));

        rt.nav_collapsed = None;
        rt.open_page(page);
        let before = rt.nav_collapsed_effective();
        let (x, y) = nav_center(&rt, NavHit::Collapse);
        rt.pointer_down(x, y);
        assert_ne!(rt.nav_collapsed_effective(), before, "Collapse toggles from {page:?}");
        assert_eq!(rt.main_view, MainView::Page(page), "Collapse stays on the page");
        rt.nav_collapsed = None;
    }
}

/// 置灰项和本来就是当前页的目标都不能造成错误跳转或丢 tab。
#[test]
fn page_navigation_keeps_disabled_items_inert() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, _dir) = document_runtime();

    let disabled = [
        NavItem::MochiAi,
        NavItem::QuickNote,
        NavItem::Peers,
        NavItem::AgentConfig,
        NavItem::Automations,
    ];
    for page in PageKind::ALL {
        rt.open_page(page);
        let tabs_before = rt.tabs.len();
        for item in disabled {
            let hit = NavHit::Item(item);
            if !mochi_app::platform_macos::actions::nav_hit_disabled(&hit) {
                continue;
            }
            let chrome = rt.build_chrome(960.0, 700.0);
            let area = chrome.tree.rect(chrome.navigation);
            let (_parts, layout) = rt.nav_layout(area);
            // 有些入口在独立页的导航模型里根本不画；只有画出来的置灰项才有点击要验。
            if let Some(rect) = layout.rect_of(hit) {
                let (x, y) = center(rect);
                rt.pointer_down(x, y);
                assert_eq!(rt.main_view, MainView::Page(page), "disabled {item:?} changes nothing");
                assert_eq!(rt.tabs.len(), tabs_before);
            }
        }
        // 导航到当前所在页不是错误，也不改变 tab。
        let hit = NavHit::Settings;
        if matches!(page, PageKind::Settings) {
            let (x, y) = nav_center(&rt, hit);
            rt.pointer_down(x, y);
            assert_eq!(rt.main_view, MainView::Page(page));
            assert_eq!(rt.tabs.len(), tabs_before);
        }
    }

    // 从 Page 搜索后又关闭，仍在原 Page。
    rt.open_page(PageKind::Inbox);
    let (x, y) = nav_center(&rt, NavHit::Search);
    rt.pointer_down(x, y);
    assert!(rt.command.is_some());
    rt.close_command_palette();
    assert_eq!(rt.main_view, MainView::Page(PageKind::Inbox));
}

/// 修 #45 的同一分支后，Back、行点击和未保存正文的 tab 仍走原路。
#[test]
fn page_nav_fix_does_not_break_page_rows_back_or_tabs() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, _dir) = document_runtime();
    let idx = rt.active.expect("active document");
    rt.tabs[idx].buffer.insert(" 未保存标记");
    let text_before = rt.tabs[idx].buffer.text().to_string();
    let tabs_before = rt.tabs.len();

    // Editor → Inbox 是原有 chrome 动作；Inbox → Favorites 是本次要补的 Page 导航。
    let (x, y) = nav_center(&rt, NavHit::Item(NavItem::Inbox));
    rt.pointer_down(x, y);
    assert_eq!(rt.main_view, MainView::Page(PageKind::Inbox));
    let (x, y) = nav_center(&rt, NavHit::Item(NavItem::Favorites));
    rt.pointer_down(x, y);
    assert_eq!(rt.main_view, MainView::Page(PageKind::Favorites));

    // Back 必须回到进入 Page 前的 Editor，而不是卡在 Inbox。
    let chrome = rt.build_chrome(960.0, 700.0);
    let area = chrome.tree.rect(chrome.editor);
    let (x, y) = center(pages::back_rect(area));
    rt.pointer_down(x, y);
    assert_eq!(rt.main_view, MainView::Editor);
    assert_eq!(rt.tabs.len(), tabs_before);
    assert_eq!(rt.tabs[idx].buffer.text(), text_before);

    // 页面行自己仍能工作：从 Settings 的导航进入，再点 ToggleTheme 行。
    let (x, y) = nav_center(&rt, NavHit::Settings);
    rt.pointer_down(x, y);
    assert_eq!(rt.main_view, MainView::Page(PageKind::Settings));
    let chrome = rt.build_chrome(960.0, 700.0);
    let area = chrome.tree.rect(chrome.editor);
    let rows = pages::rows(&rt, PageKind::Settings);
    let row = rows
        .iter()
        .position(|row| matches!(row.action, Some(PageRowAction::ToggleTheme)))
        .expect("Settings has a theme row");
    let before_dark = rt.dark;
    let (x, y) = center(pages::row_rect(area, row));
    rt.pointer_down(x, y);
    assert_ne!(rt.dark, before_dark, "page row still toggles the theme");
    assert_eq!(rt.main_view, MainView::Page(PageKind::Settings));
    assert_eq!(rt.tabs.len(), tabs_before);
    assert_eq!(rt.tabs[idx].buffer.text(), text_before);
}

//! C-008：命中分类表 + chrome 交互接线的运行时状态机（独立页 / 返回 / resize / hover）。
#![cfg(target_os = "macos")]

use std::sync::Mutex;

use mochi_app::platform_macos::actions::{
    self, ChromeAction,
};
use mochi_app::platform_macos::tabs::{MainView, PageKind};
use mochi_app::platform_macos::Runtime;
use mochi_app::ui::chrome::RightPanel;
use mochi_app::ui::command::CommandAction;
use mochi_app::ui::navigation::{NavHit, NavItem};
use mochi_app::ui::sidebar::SidebarHit;
use mochi_app::ui::tab_bar;
use mochi_app::ui::welcome::WelcomeHit;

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

fn ensure(rt: &mut Runtime) -> bool {
    rt.dirty = true;
    rt.ensure_frame(960.0, 700.0, 1.0)
}

fn center(rect: mochi_app::ui::layout::Rect) -> (f32, f32) {
    ((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5)
}

// ---------------------------------------------------------------------------
// 1) 分类表：每个 hit 变体要么映射到 action，要么是明确 disabled。
// ---------------------------------------------------------------------------

#[test]
fn all_welcome_hits_are_wired() {
    for hit in [
        WelcomeHit::NewWorkspace,
        WelcomeHit::OpenFolder,
        WelcomeHit::OpenSample,
        WelcomeHit::RecentWorkspace(0),
        WelcomeHit::ThemeLight,
        WelcomeHit::ThemeDark,
        WelcomeHit::RefreshAgents,
    ] {
        assert!(
            actions::welcome_action(hit).is_some(),
            "welcome hit {hit:?} must be wired"
        );
    }
}

#[test]
fn nav_hits_are_wired_or_explicitly_disabled() {
    let disabled = [
        NavItem::MochiAi,
        NavItem::QuickNote,
        NavItem::Peers,
        NavItem::AgentConfig,
        NavItem::Automations,
    ];
    for item in [
        NavItem::Home,
        NavItem::Inbox,
        NavItem::Knowledge,
        NavItem::Favorites,
        NavItem::Peers,
        NavItem::Schedule,
        NavItem::MochiAi,
        NavItem::QuickNote,
        NavItem::Recent,
        NavItem::Templates,
        NavItem::AgentConfig,
        NavItem::Automations,
        NavItem::Graph,
    ] {
        let mapped = actions::nav_action(NavHit::Item(item));
        if disabled.contains(&item) {
            assert!(mapped.is_none(), "{item:?} should be disabled");
            assert!(actions::nav_item_disabled(item));
        } else {
            assert!(mapped.is_some(), "{item:?} should be wired");
        }
    }
    // 非 Item 的 NavHit 变体。
    for hit in [
        NavHit::Collapse,
        NavHit::Search,
        NavHit::TypeHeader(0),
        NavHit::TypeIcon(0),
        NavHit::Library(0),
        NavHit::Settings,
    ] {
        assert!(actions::nav_action(hit).is_some(), "{hit:?} must be wired");
    }
    for hit in [
        NavHit::TypeAdd(0),
        NavHit::NewLibraryField,
        NavHit::PluginEntry(0),
    ] {
        assert!(actions::nav_action(hit).is_none(), "{hit:?} should be disabled");
    }
}

#[test]
fn sidebar_tab_toolbar_home_command_classification() {
    for hit in [
        SidebarHit::Title,
        SidebarHit::ExpandAll,
        SidebarHit::Refresh,
        SidebarHit::Search,
        SidebarHit::SearchClear,
        SidebarHit::Row(0),
        SidebarHit::RowChevron(0),
        SidebarHit::Blank,
    ] {
        assert!(actions::sidebar_action(hit).is_some(), "{hit:?} must be wired");
    }
    // 现在不画的两个变体，不接。
    assert!(actions::sidebar_action(SidebarHit::Back).is_none());
    assert!(actions::sidebar_action(SidebarHit::Editor).is_none());

    assert!(actions::tab_action(tab_bar::Hit::Select(0)).is_some());
    assert!(actions::tab_action(tab_bar::Hit::Close(0)).is_some());
    assert!(actions::tab_action(tab_bar::Hit::Unpin(0)).is_none());

    assert!(actions::right_panel_hit(RightPanel::Outline).is_some());
    for panel in actions::DISABLED_RIGHT_PANELS {
        assert!(actions::right_panel_disabled(*panel));
        assert!(actions::right_panel_hit(*panel).is_none());
    }

    // Home：置灰表 + 其余有动作。
    use mochi_app::ui::home::Action as H;
    let disabled = [
        H::OpenAi,
        H::OpenAiSession("s".into()),
        H::OpenMarketplace,
        H::OpenPomodoro,
        H::OpenScheduleItem("i".into()),
        H::ToggleScheduleItem("i".into()),
        H::OpenAutomations,
        H::OpenDesktopCards,
    ];
    for action in &disabled {
        assert!(actions::home_action_disabled(action));
        assert!(actions::home_action(action.clone()).is_none());
    }
    for action in [
        H::NewNote,
        H::NewJournal,
        H::ImportFile,
        H::Capture,
        H::OpenRecentView,
        H::OpenFavoritesView,
        H::OpenInbox,
        H::OpenSchedule,
        H::OpenJournal,
        H::OpenDailyNote("2026-12-16".into()),
        H::OpenRecent(0),
        H::OpenFavorite(0),
        H::OpenLibraries,
        H::OpenLibrary(0),
        H::OpenGraphNode(0),
        H::OpenIsolatedGraph,
        H::OpenTemplates,
    ] {
        assert!(!actions::home_action_disabled(&action));
        assert!(actions::home_action(action).is_some());
    }

    // 命令面板：只有本机真能执行的命令是 enabled。
    for action in [
        CommandAction::NewFile,
        CommandAction::ToggleTheme,
        CommandAction::GoHome,
        CommandAction::GoSchedule,
        CommandAction::GoInbox,
        CommandAction::GoGraph,
        CommandAction::GoTemplates,
        CommandAction::Settings,
    ] {
        assert!(actions::command_action_enabled(action), "{action:?}");
    }
    for action in [
        CommandAction::NewFolder,
        CommandAction::SplitRight,
        CommandAction::PaneAi,
        CommandAction::QuickOpen,
        CommandAction::GlobalSearch,
        CommandAction::ToggleAiPanel,
        CommandAction::VersionHistory,
        CommandAction::GoPomodoro,
        CommandAction::GoWorkflows,
        CommandAction::ExportPdf,
        CommandAction::ImportExternalFiles,
    ] {
        assert!(!actions::command_action_enabled(action), "{action:?}");
    }
}

// ---------------------------------------------------------------------------
// 2) 运行时：nav → 页 → 返回；状态保持。
// ---------------------------------------------------------------------------

fn nav_center(rt: &Runtime, hit: NavHit) -> (f32, f32) {
    let chrome = rt.build_chrome(960.0, 700.0);
    let area = chrome.tree.rect(chrome.navigation);
    let (_parts, layout) = rt.nav_layout(area);
    center(layout.rect_of(hit).expect("nav hit rect"))
}

#[test]
fn nav_item_click_opens_page_and_back_returns() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n\n正文 A\n")]);
    rt.open_workspace(dir.path());
    assert_eq!(rt.main_view, MainView::Home);
    ensure(&mut rt);

    let (x, y) = nav_center(&rt, NavHit::Item(NavItem::Inbox));
    let action = rt.chrome_action_at(x, y, 960.0, 700.0).unwrap();
    assert_eq!(
        action,
        ChromeAction::Nav(NavHit::Item(NavItem::Inbox))
    );
    rt.apply_chrome_action(action);
    assert_eq!(rt.main_view, MainView::Page(PageKind::Inbox));
    assert!(ensure(&mut rt));
    // 返回前状态：Home。
    assert!(rt.close_page());
    assert_eq!(rt.main_view, MainView::Home);

    // 每个整页都能进、能画。
    for page in PageKind::ALL {
        rt.open_page(page);
        assert_eq!(rt.main_view, MainView::Page(page));
        assert!(ensure(&mut rt), "page {page:?} must render");
        assert!(rt.chrome_action_at(10.0, 10.0, 960.0, 700.0).is_none());
        // 页头 ← 的点击 → 回 Home。
        let chrome = rt.build_chrome(960.0, 700.0);
        let area = chrome.tree.rect(chrome.editor);
        let (bx, by) = center(mochi_app::platform_macos::pages::back_rect(area));
        rt.pointer_down(bx, by);
        assert_eq!(rt.main_view, MainView::Home, "back from {page:?}");
    }
}

#[test]
fn page_roundtrip_preserves_editor_buffer_lens_scroll() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n\n正文 A\n")]);
    rt.open_workspace(dir.path());
    rt.open_path(&dir.path().join("a.md"));
    ensure(&mut rt);
    rt.tabs[0].buffer.insert("改动");
    rt.tabs[0].scroll = 42.0;
    let text = rt.tabs[0].buffer.text().to_owned();
    let dirty = rt.tabs[0].buffer.dirty();
    assert!(dirty);

    rt.open_page(PageKind::Graph);
    assert_eq!(rt.main_view, MainView::Page(PageKind::Graph));
    ensure(&mut rt);
    // 从页里直接点 nav 的另一个页。
    rt.apply_chrome_action(ChromeAction::Nav(NavHit::Item(NavItem::Recent)));
    assert_eq!(rt.main_view, MainView::Page(PageKind::Recent));
    assert!(rt.close_page());
    assert_eq!(rt.main_view, MainView::Editor);
    assert_eq!(rt.tabs[0].buffer.text(), text);
    assert!(rt.tabs[0].buffer.dirty());
    assert!((rt.tabs[0].scroll - 42.0).abs() < 0.01);
}

#[test]
fn disabled_hits_produce_no_action() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n\n正文 A\n")]);
    rt.open_workspace(dir.path());
    ensure(&mut rt);
    let (x, y) = nav_center(&rt, NavHit::Item(NavItem::MochiAi));
    assert!(
        rt.chrome_action_at(x, y, 960.0, 700.0).is_none(),
        "disabled nav item must not classify to an action"
    );
    let before = rt.main_view;
    rt.pointer_moved(x, y);
    assert_eq!(rt.nav_hover, None, "disabled item must not hover");
    rt.pointer_down(x, y);
    assert_eq!(rt.main_view, before, "disabled click must do nothing");
}

#[test]
fn resize_drag_changes_widths_with_clamp() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n\n正文 A\n")]);
    rt.open_workspace(dir.path());
    rt.open_path(&dir.path().join("a.md"));
    ensure(&mut rt);

    // sidebar 右缘中点。
    let chrome = rt.build_chrome(960.0, 700.0);
    let sidebar = chrome.tree.rect(chrome.sidebar);
    let y = (sidebar.top + sidebar.bottom) * 0.5;
    let x = sidebar.right - 1.0;
    let action = rt.chrome_action_at(x, y, 960.0, 700.0).expect("resize hit");
    match action {
        ChromeAction::Resize { key, .. } => assert_eq!(key, mochi_app::ui::layout::NodeKey::SidebarResize),
        other => panic!("expected resize, got {other:?}"),
    }
    let sel_before = rt.tabs[0].buffer.selection();
    rt.apply_chrome_action(action);
    assert!(rt.resize_drag.is_some());
    let before = rt.sidebar_width;
    let before_chrome = rt.build_chrome(960.0, 700.0);
    let right_before = before_chrome
        .tree
        .rect(before_chrome.right_sidebar)
        .width();
    rt.pointer_drag(x + 80.0, y);
    // C-010 #46：右栏还开着时 960 宽已经没有空间；这次拖动不能靠把右栏
    // 挤掉来让侧栏变宽。先关掉右栏，再验证真正有空间时能长到自己的上限。
    assert!(
        rt.sidebar_width <= before + 0.01,
        "no room while the right sidebar is visible: {} -> {}",
        before,
        rt.sidebar_width
    );
    let after_blocked = rt.build_chrome(960.0, 700.0);
    assert!(
        (after_blocked.tree.rect(after_blocked.right_sidebar).width() - right_before).abs()
            < 0.01,
        "a blocked sidebar drag must not squeeze the right sidebar"
    );
    assert!(after_blocked.tree.rect(after_blocked.editor).width() >= 300.0);
    rt.pointer_up(x + 80.0, y);

    rt.outline_visible = false;
    let chrome = rt.build_chrome(960.0, 700.0);
    let sidebar = chrome.tree.rect(chrome.sidebar);
    let y = (sidebar.top + sidebar.bottom) * 0.5;
    let x = sidebar.right - 1.0;
    let action = rt.chrome_action_at(x, y, 960.0, 700.0).expect("resize hit without right panel");
    rt.apply_chrome_action(action);
    let before = rt.sidebar_width;
    rt.pointer_drag(x + 5000.0, y);
    assert!(rt.sidebar_width > before + 40.0, "with room sidebar grows: {} -> {}", before, rt.sidebar_width);
    assert!(rt.sidebar_width <= 600.0 + 0.01);
    rt.pointer_up(x + 5000.0, y);
    assert!(rt.resize_drag.is_none());
    // 拖动没碰正文选区。
    assert_eq!(rt.tabs[0].buffer.selection(), sel_before);

    // navigation 边（Editor 默认折叠 → 先展开才有手柄）+ 右栏边也存在 Resize 命中。
    rt.nav_collapsed = Some(false);
    let chrome = rt.build_chrome(960.0, 700.0);
    let nav = chrome.tree.rect(chrome.navigation);
    let nav_action = rt
        .chrome_action_at(nav.right - 1.0, (nav.top + nav.bottom) * 0.5, 960.0, 700.0)
        .expect("nav resize");
    assert!(matches!(nav_action, ChromeAction::Resize { .. }));
}

#[test]
fn hover_marks_enabled_chrome_targets_and_cursor() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n\n正文 A\n")]);
    rt.open_workspace(dir.path());
    rt.open_path(&dir.path().join("a.md"));
    ensure(&mut rt);

    let (x, y) = nav_center(&rt, NavHit::Item(NavItem::Graph));
    rt.pointer_moved(x, y);
    assert_eq!(rt.nav_hover, Some(NavHit::Item(NavItem::Graph)));
    assert_eq!(rt.cursor_kind, mochi_app::platform_macos::CursorKind::Pointing);

    rt.nav_collapsed = Some(false);
    let chrome = rt.build_chrome(960.0, 700.0);
    let nav = chrome.tree.rect(chrome.navigation);
    rt.pointer_moved(nav.right - 1.0, (nav.top + nav.bottom) * 0.5);
    assert_eq!(
        rt.cursor_kind,
        mochi_app::platform_macos::CursorKind::ResizeHorizontal
    );

    // sidebar 行 hover。
    if let Some((_rows, layout)) = rt.sidebar_layout(chrome.tree.rect(chrome.sidebar)) {
        let entries: Vec<_> = layout.entries.clone();
        for (rect, hit) in entries {
            if let SidebarHit::Row(i) = hit {
                let (cx, cy) = center(rect);
                rt.pointer_moved(cx, cy);
                assert_eq!(rt.sidebar_hover_row, Some(i));
                break;
            }
        }
    }
}

#[test]
fn sidebar_expand_all_and_search_clear() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[
        ("a.md", "# A\n"),
        ("sub/b.md", "# B\n"),
    ]);
    rt.open_workspace(dir.path());
    ensure(&mut rt);
    assert!(!rt.sidebar_all_expanded);
    rt.apply_chrome_action(ChromeAction::Sidebar(SidebarHit::ExpandAll));
    assert!(rt.sidebar_all_expanded);
    rt.apply_chrome_action(ChromeAction::Sidebar(SidebarHit::ExpandAll));
    assert!(!rt.sidebar_all_expanded);

    rt.apply_chrome_action(ChromeAction::Sidebar(SidebarHit::Search));
    assert!(rt.sidebar_search_focused);
    rt.sidebar_search.set_text("a");
    rt.apply_chrome_action(ChromeAction::Sidebar(SidebarHit::SearchClear));
    assert!(rt.sidebar_search.is_empty());
    assert!(!rt.sidebar_search_focused);
}

#[test]
fn command_palette_opens_filters_runs_and_closes() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n\n正文 A\n")]);
    rt.open_workspace(dir.path());
    ensure(&mut rt);
    rt.open_command_palette();
    assert!(rt.command.is_some());
    assert!(ensure(&mut rt));
    // 输入 "gh" 之类的查询：用 set_text 模拟。
    if let Some(state) = rt.command.as_mut() {
        state.query.set_text("graph");
        state.query_changed();
    }
    // GoGraph 应该是 enabled；回车打开知识图谱页。
    rt.command_run_selected();
    assert!(rt.command.is_none());
    assert_eq!(rt.main_view, MainView::Page(PageKind::Graph));
    rt.close_page();
    assert_eq!(rt.main_view, MainView::Home);

    // 置灰命令（例如 VersionHistory）不可执行。
    rt.open_command_palette();
    if let Some(state) = rt.command.as_mut() {
        state.query.set_text("version");
        state.query_changed();
    }
    let before = rt.main_view;
    rt.command_run_selected();
    assert_eq!(rt.main_view, before);
    assert!(rt.command.is_some(), "disabled command keeps palette open");
    rt.close_command_palette();
    assert!(rt.command.is_none());
}

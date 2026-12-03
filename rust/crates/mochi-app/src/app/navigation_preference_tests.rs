use super::*;

#[test]
fn navigation_collapse_preference_initializes_workspace_and_tracks_manual_toggle() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let settings_path = root.join("settings.json");
    {
        let settings = Arc::new(SettingsService::new(Some(settings_path.clone())));
        settings.set("app.navigation.collapsed", "true");
        settings.flush().unwrap();
        let mut app = App::with_settings(Arc::clone(&settings)).unwrap();
        app.load_chrome_settings();
        assert!(
            app.state.navigation_collapsed,
            "startup reads the global default"
        );

        // Simulate entering a workspace after the current window was manually expanded.
        app.state.navigation_collapsed = false;
        app.open_workspace(HWND::default(), root.clone(), false)
            .unwrap();
        assert!(
            app.state.navigation_collapsed,
            "workspace entry reapplies the saved default"
        );

        app.nav_layout
            .entries
            .push((Rect::from_size(0.0, 0.0, 24.0, 24.0), NavHit::Collapse));
        app.on_navigation_click(12.0, 12.0);
        assert!(!app.state.navigation_collapsed);
        assert_eq!(
            SettingsService::new(Some(settings_path.clone()))
                .get("app.navigation.collapsed")
                .as_deref(),
            Some("false")
        );
    }
    let mut restarted =
        App::with_settings(Arc::new(SettingsService::new(Some(settings_path.clone())))).unwrap();
    restarted.load_chrome_settings();
    assert!(!restarted.state.navigation_collapsed);
    drop(restarted);
}

#[test]
fn type_entry_restores_current_tree_before_resetting_to_all_and_badge_omits_zero_footprint() {
    let badge = mochi_i18n::text("settings.official_packs.not_installed_badge");
    assert!(!badge.contains("零占用") && !badge.contains("0 footprint"));
    assert!(matches!(badge, "未安装" | "Not installed"));

    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let settings_path = root.join("settings.json");
    {
        let settings = Arc::new(SettingsService::new(Some(settings_path)));
        let mut app = App::with_settings(settings).unwrap();
        app.open_workspace(HWND::default(), root.clone(), false)
            .unwrap();
        let english = app
            .shell
            .create_library("knowledge-base", "英语")
            .expect("create english library");
        let _math = app
            .shell
            .create_library("knowledge-base", "数学")
            .expect("create math library");

        app.shell.select_library(english);
        app.state.view = WorkspaceView::Editor;
        app.state.sidebar_visible = true;
        assert_eq!(app.shell.selected_library(), Some(english));

        let target_rect = Rect::from_size(8.0, 120.0, 44.0, 40.0);
        let set_nav_hit = |app: &mut App, hit: NavHit| {
            app.nav_layout.scroll_area = Rect::from_size(0.0, 80.0, 220.0, 500.0);
            app.nav_layout.entries = vec![(target_rect, hit)];
        };

        // 1. 从其他页面（如首页）点击折叠文件夹图标：第一次回到当前「英语」目录树，第二次才回到全部目录树
        app.state.view = WorkspaceView::Home;
        set_nav_hit(&mut app, NavHit::TypeIcon(0));
        app.on_navigation_click(20.0, 136.0);
        assert_eq!(app.state.view, WorkspaceView::Editor);
        assert_eq!(app.shell.selected_library(), Some(english));

        set_nav_hit(&mut app, NavHit::TypeIcon(0));
        app.on_navigation_click(20.0, 136.0);
        assert_eq!(app.state.view, WorkspaceView::Editor);
        assert_eq!(app.shell.selected_library(), None);
        assert_eq!(app.shell.scope_type_id(), Some("knowledge-base"));

        // 2. 从「收藏」切回时同样先恢复「英语」目录树，再点一次才切到全部目录树
        app.shell.select_library(english);
        app.open_favorites();
        assert!(app.shell.favorites_selected());
        set_nav_hit(&mut app, NavHit::TypeIcon(0));
        app.on_navigation_click(20.0, 136.0);
        assert!(!app.shell.favorites_selected());
        assert_eq!(app.state.view, WorkspaceView::Editor);
        assert_eq!(app.shell.selected_library(), Some(english));

        set_nav_hit(&mut app, NavHit::TypeIcon(0));
        app.on_navigation_click(20.0, 136.0);
        assert_eq!(app.shell.selected_library(), None);

        // 3. 展开态下的类型标题保持一致的两段式行为
        app.shell.select_library(english);
        app.state.view = WorkspaceView::Schedule;
        set_nav_hit(&mut app, NavHit::TypeHeader(0));
        app.on_navigation_click(20.0, 136.0);
        assert_eq!(app.state.view, WorkspaceView::Editor);
        assert_eq!(app.shell.selected_library(), Some(english));

        set_nav_hit(&mut app, NavHit::TypeHeader(0));
        app.on_navigation_click(20.0, 136.0);
        assert_eq!(app.shell.selected_library(), None);
    }
}

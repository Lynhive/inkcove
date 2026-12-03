use super::*;

struct TestApp {
    app: App,
    _root: tempfile::TempDir,
}

impl std::ops::Deref for TestApp {
    type Target = App;

    fn deref(&self) -> &Self::Target {
        &self.app
    }
}

impl std::ops::DerefMut for TestApp {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.app
    }
}

fn app() -> TestApp {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let cleanup = root_dir;
    let app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    TestApp {
        app,
        _root: cleanup,
    }
}

#[test]
fn disabled_pomodoro_filters_runtime_cards_and_timer_widgets_without_changing_saved_layout() {
    use mochi_core::official_packs::INSTALLED_PACKS_KEY;
    let mut app = app();
    let focus = model::Card::new("专注", Module::Pomodoro);
    let mut mixed = model::Card::new("日程", Module::Schedule);
    mixed.pages.push(model::Page::new(Module::Pomodoro));
    let mut custom = model::Card::new("时钟", Module::Custom);
    custom.pages[0]
        .studio
        .nodes
        .push(model::studio::Node::new(model::studio::Kind::Timer));
    app.desktop.config.cards = vec![focus, mixed, custom];
    let saved = app.desktop.config.clone();

    app.settings
        .set(INSTALLED_PACKS_KEY, r#"["desktop-cards"]"#);
    let effective = app.desktop_effective_cards();
    assert_eq!(effective.len(), 2);
    assert!(effective
        .iter()
        .flat_map(|card| &card.pages)
        .all(|page| page.module != Module::Pomodoro
            && page
                .studio
                .nodes
                .iter()
                .all(|node| node.kind != model::studio::Kind::Timer)));
    assert_eq!(app.desktop.config, saved);
    app.settings
        .set(INSTALLED_PACKS_KEY, r#"["desktop-cards","pomodoro"]"#);
    assert_eq!(app.desktop_effective_cards(), saved.cards);
    assert_eq!(app.desktop.config, saved);
}

#[test]
fn desktop_agent_update_persists_then_acknowledges_and_refreshes_live_state() {
    use mochi_core::ai::tools::host::ToolHost;
    let root_dir = tempfile::tempdir().unwrap();
    let mut app = app();
    let root = root_dir.path().to_path_buf();
    let host = Arc::new(crate::ai_runtime::AppHost::new(
        &root,
        Arc::new(std::sync::Mutex::new(Default::default())),
        Arc::new(mochi_core::ai::permission::AiPermissionService::new(&root)),
        || {},
    ));
    app.ai.host = Some(host.clone());
    app.desktop.root = Some(root.clone());
    app.desktop.loaded = true;
    let mut args = mochi_core::ai::tools::desktop_tools::snapshot(&app.desktop.config);
    let mut card = model::Card::new("Agent 卡片", Module::Inbox);
    card.enabled = false;
    args["config"]["cards"] = serde_json::json!([card]);
    let thread = std::thread::spawn(move || host.desktop_cards("desktop_cards_update", &args));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !thread.is_finished() && Instant::now() < deadline {
        app.desktop_agent_requests();
        app.desktop_take_results();
        std::thread::sleep(Duration::from_millis(10));
    }
    let result = thread.join().unwrap().unwrap();
    assert_eq!(result["config"]["cards"][0]["title"], "Agent 卡片");
    assert_eq!(app.desktop.config.cards[0].title, "Agent 卡片");
    assert_eq!(DesktopConfig::load(&root).unwrap(), app.desktop.config);
    assert!(!app.desktop.saving_editor);
    let host = app.ai.host.as_ref().unwrap().clone();
    let args = serde_json::json!({"revision":result["revision"],"operations":[
        {"op":"update","id":result["config"]["cards"][0]["id"],"changes":{"title":"批量修改的卡片","appearance":{"opacity":70}}}
    ]});
    let thread = std::thread::spawn(move || host.desktop_cards("desktop_cards_batch", &args));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !thread.is_finished() && Instant::now() < deadline {
        app.desktop_agent_requests();
        app.desktop_take_results();
        std::thread::sleep(Duration::from_millis(10));
    }
    let updated = thread.join().unwrap().unwrap();
    assert_eq!(updated["config"]["cards"][0]["title"], "批量修改的卡片");
    assert_eq!(app.desktop.config.cards[0].appearance.opacity, 70);
    assert_eq!(DesktopConfig::load(&root).unwrap(), app.desktop.config);
    let before = app.desktop.config.clone();
    app.open_desktop_manager();
    let host = app.ai.host.as_ref().unwrap().clone();
    let args = serde_json::json!({"revision":updated["revision"],"operations":[{"op":"delete","id":updated["config"]["cards"][0]["id"]}]});
    let thread = std::thread::spawn(move || host.desktop_cards("desktop_cards_batch", &args));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !thread.is_finished() && Instant::now() < deadline {
        app.desktop_agent_requests();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(thread.join().unwrap().unwrap_err().contains("正在编辑"));
    assert_eq!(DesktopConfig::load(&root).unwrap(), before);
}

#[test]
fn desktop_manager_draft_does_not_mutate_live_cards() {
    let mut app = app();
    app.desktop
        .config
        .cards
        .push(model::Card::new("原卡片", Module::Schedule));
    app.open_desktop_manager();
    app.desktop.panel.as_mut().unwrap().config.cards[0].title = "草稿改名".into();
    assert_eq!(app.desktop.config.cards[0].title, "原卡片");
    assert!(app.desktop.windows.is_empty());
}

#[test]
fn desktop_manager_saves_explicit_new_card_coordinates_without_repositioning() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let _cleanup = root_dir;
    let mut app = app();
    app.desktop.root = Some(root.clone());
    app.desktop.loaded = true;
    app.open_desktop_manager();
    let mut config = DesktopConfig::default();
    for (x, y) in [(0, 0), (24, 24), (-1280, -100)] {
        let mut card = model::Card::new("精确位置", Module::Clock);
        card.enabled = false;
        (card.x, card.y, card.width, card.height) = (x, y, 1280, 960);
        config.cards.push(card);
    }
    app.desktop.panel.as_mut().unwrap().config = config.clone();
    app.desktop.panel.as_mut().unwrap().dirty = true;
    assert!(app.desktop_manager_key(b'S' as u16, false, true, false));
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.desktop.job.is_some() && Instant::now() < deadline {
        app.desktop_take_results();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.desktop.job.is_none());
    assert_eq!(DesktopConfig::load(&root).unwrap(), config);
    assert_eq!(app.desktop.config, config);
}

#[test]
fn desktop_save_stays_open_and_apply_closes_without_global_notice() {
    let mut app = app();
    let mut card = model::Card::new("编辑", Module::Home);
    card.enabled = false;
    app.desktop.config.cards.push(card);
    app.desktop.panel = Some(ui::State::new(&app.desktop.config));
    let notice = app.status_bar.toast.message.clone();
    for keep in [true, false] {
        app.desktop.keep_editor_open = keep;
        app.desktop.saving_editor = true;
        let mut config = app.desktop.config.clone();
        config.cards[0].title = "已保存的名称".into();
        let (tx, rx) = channel();
        app.desktop.job = Some(rx);
        tx.send(runtime::Output::saved_for_test(
            app.desktop.epoch,
            config.clone(),
        ))
        .unwrap();
        app.desktop_take_results();
        assert_eq!(app.desktop.config, config);
        assert_eq!(app.desktop.panel.is_some(), keep);
        if keep {
            assert_eq!(app.focus, Focus::Dialog);
            assert!(!app.desktop.panel.as_ref().unwrap().dirty);
            assert_eq!(app.desktop.editing_base, Some(config));
        } else {
            assert_eq!(app.focus, Focus::Main);
        }
        assert!(!app.desktop.saving_editor);
        assert_eq!(app.status_bar.toast.message, notice);
    }
}

#[test]
fn desktop_titlebar_entry_is_directly_left_of_notifications() {
    let chrome = Chrome::build(&ChromeState::default(), Rect::new(0.0, 0.0, 1200.0, 800.0));
    let card = chrome.tree.rect(chrome.desktop_toggle);
    let bell = chrome.tree.rect(chrome.notifications_toggle);
    assert!((card.right - bell.left).abs() < 0.1);
    assert_eq!(
        chrome.hit((card.left + card.right) / 2.0, card.top + 12.0),
        Some(NodeKey::TitleBarDesktop)
    );
}

#[test]
fn stale_workspace_job_cannot_replace_current_config() {
    let mut app = app();
    app.desktop.epoch = 5;
    let (tx, rx) = channel();
    app.desktop.job = Some(rx);
    let mut old = DesktopConfig::default();
    old.cards.push(model::Card::new("旧工作区", Module::Home));
    tx.send(runtime::Output::loaded_for_test(4, old)).unwrap();
    app.desktop_take_results();
    assert!(app.desktop.config.cards.is_empty());
    assert!(!app.desktop.loaded);
}

#[test]
fn disabled_cards_have_no_refresh_job() {
    let mut app = app();
    let mut card = model::Card::new("隐藏", Module::Home);
    card.enabled = false;
    app.desktop.config.cards.push(card);
    app.desktop.root = Some(PathBuf::from("never-read"));
    app.desktop.loaded = true;
    app.desktop_refresh();
    assert!(app.desktop.job.is_none());
    assert!(app.desktop.pending.is_empty());
}

#[test]
fn refresh_requests_coalesce_while_io_is_running() {
    let mut app = app();
    let (_tx, rx) = channel();
    app.desktop.job = Some(rx);
    for _ in 0..50 {
        app.desktop_enqueue(runtime::Job::Snapshot(
            PathBuf::from("never-read"),
            DesktopConfig::default(),
        ));
    }
    assert!(app.desktop.pending.is_empty());
    assert!(app.desktop.refresh_needed);
}

#[test]
fn desktop_live_pomodoro_uses_runtime_state_without_a_disk_read() {
    let mut app = app();
    let card = model::Card::new("专注", Module::Pomodoro);
    let page = card.active_page().unwrap();
    let key = model::page_key(&card.id, &page.id);
    let mut snap = model::PageSnapshot::empty(page);
    snap.rows.push(model::Row {
        id: "pomodoro:status".into(),
        ..Default::default()
    });
    app.desktop.snapshot.pages.insert(key.clone(), snap);
    app.desktop.config.cards.push(card);
    app.panels.pomodoro.start();
    assert!(app.desktop_update_live());
    assert_eq!(app.desktop.snapshot.pages[&key].rows[0].title, "专注中");
    app.panels.pomodoro.remaining = 120;
    app.panels.pomodoro.running = false;
    app.panels.pomodoro.end_at = None;
    assert!(app.desktop_update_live());
    assert_eq!(app.desktop.snapshot.pages[&key].rows[0].title, "已暂停");
    assert!(app.desktop.snapshot.pages[&key].rows[0]
        .detail
        .starts_with("02:00"));
    assert!(!app.desktop_update_live());
    assert!(app.desktop.job.is_none());
}

#[test]
fn desktop_library_route_accepts_canonical_windows_paths() {
    let root_dir = tempfile::tempdir().unwrap();
    let mut app = app();
    let root = root_dir.path().to_path_buf();
    app.shell.open_workspace(&root, || {}).unwrap();
    let index = app
        .shell
        .create_library("knowledge-base", "目标知识库")
        .unwrap();
    let path = PathBuf::from(&app.shell.workspace().unwrap().libraries[index].path);
    let doc = path.join("文档.md");
    std::fs::write(&doc, "文档").unwrap();
    app.shell.open_file(&doc);
    app.desktop_open_folder(&path.canonicalize().unwrap());
    assert_eq!(app.shell.selected_library(), Some(index));
    assert!(matches!(
        app.shell.active().unwrap().kind,
        crate::shell::TabKind::Library { .. }
    ));

    drop(app);
}

#[test]
fn desktop_widget_event_chains_are_bounded_and_interval_bindings_are_independent() {
    use model::studio::{Action, Binding, Kind, Node, Trigger};
    let mut app = app();
    let mut card = model::Card::new("事件", Module::Custom);
    let mut label = Node::new(Kind::Text);
    label.id = "label".into();
    label.title = "原文".into();
    let mut button = Node::new(Kind::Button);
    button.id = "button".into();
    button.events = vec![
        Binding {
            trigger: Trigger::Interval,
            action: Action::SetText,
            target: "label".into(),
            value: "一分钟".into(),
            seconds: 60,
            ..Default::default()
        },
        Binding {
            trigger: Trigger::Interval,
            action: Action::SetText,
            target: "label".into(),
            value: "一小时".into(),
            seconds: 3600,
            ..Default::default()
        },
        Binding {
            trigger: Trigger::Click,
            action: Action::Emit,
            target: "loop".into(),
            ..Default::default()
        },
        Binding {
            trigger: Trigger::Custom,
            action: Action::Emit,
            target: "loop".into(),
            name: "loop".into(),
            ..Default::default()
        },
    ];
    card.pages[0].studio.nodes = vec![label, button];
    app.desktop.config.cards.push(card);
    app.desktop.widget_second = 60;
    app.desktop_widget_event(0, "button", Trigger::Interval);
    assert_eq!(
        app.desktop.config.cards[0].pages[0].studio.nodes[0].title,
        "一分钟"
    );
    app.desktop_widget_event(0, "button", Trigger::Click);
    assert_eq!(app.desktop.config.cards[0].pages[0].studio.nodes.len(), 2);
}

#[test]
fn desktop_context_settings_selects_the_target_card_and_page() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().unwrap();
    let mut app = app();
    let _target = app.renderer.prepare_snapshot(760, 600, 96.0).unwrap();
    let mut first = model::Card::new("A", Module::Home);
    first.enabled = false;
    let mut target = model::Card::new("B", Module::Inbox);
    target.enabled = false;
    target.pages.push(model::Page::new(Module::Shortcuts));
    for _ in 0..18 {
        target.pages.push(model::Page::new(Module::Recent));
    }
    let card = target.id.clone();
    let page = target.pages.last().unwrap().id.clone();
    app.desktop.config.cards = vec![first, target];
    app.desktop_manage_page(&card, &page);
    let panel = app.desktop.panel.as_ref().unwrap();
    assert_eq!(panel.selected_card_ref().unwrap().id, card);
    assert_eq!(panel.selected_page_ref().unwrap().id, page);
    assert_eq!(panel.editor_tab, 1);
    let layout = panel.layout(app.desktop_manager_area());
    let selected = layout
        .page_rows
        .iter()
        .find(|(_, i)| Some(*i) == panel.selected_page)
        .unwrap()
        .0;
    assert!(selected.left >= layout.page_tabs.left - 0.1);
    assert!(selected.right <= layout.page_tabs.right - 102.0 + 0.1);
}

#[test]
fn desktop_workspace_draft_survives_titlebar_navigation_without_capturing_other_pages() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().unwrap();
    let mut app = app();
    let _snapshot = app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
    app.desktop.loaded = true;
    let mut card = model::Card::new("原卡片", Module::Inbox);
    card.enabled = false;
    app.desktop.config.cards.push(card);
    app.open_desktop_manager();
    assert_eq!(app.state.view, WorkspaceView::DesktopCards);
    assert!(app.desktop.panel.as_ref().unwrap().embedded);
    let area = app.desktop_manager_area();
    assert!(area.left > 0.0 && area.top > 0.0);
    assert!(app.desktop_manager_captures_pointer(area.left + 20.0, area.top + 20.0));
    let panel = app.desktop.panel.as_mut().unwrap();
    panel.config.cards[0].title = "保留草稿".into();
    panel.dirty = true;
    panel.focus_field = Some(ui::Field::CardName);
    app.focus = Focus::AiInput;
    assert!(!app.desktop_manager_input_active());
    assert!(app.on_char('问'));
    assert_eq!(app.ai.panel.input.text(), "问");
    app.focus = Focus::Main;
    let chrome = app.build_chrome();
    let target = chrome.tree.rect(chrome.templates_toggle);
    assert!(!app.desktop_manager_captures_pointer(target.left + 10.0, target.top + 10.0));

    app.on_click(target.left + 10.0, target.top + 10.0);
    assert_eq!(app.state.view, WorkspaceView::Templates);
    assert!(!app.desktop_manager_active());
    app.focus = Focus::AiInput;
    assert!(app.on_char('好'));
    assert_eq!(app.ai.panel.input.text(), "问好");
    app.open_desktop_manager();
    assert_eq!(
        app.desktop.panel.as_ref().unwrap().config.cards[0].title,
        "保留草稿"
    );
    assert!(app.desktop.panel.as_ref().unwrap().dirty);
    assert_eq!(app.desktop.config.cards[0].title, "原卡片");
}

#[test]
fn desktop_workspace_save_keeps_page_and_does_not_steal_focus_after_navigation() {
    let mut app = app();
    app.desktop.loaded = true;
    let mut card = model::Card::new("卡片", Module::Inbox);
    card.enabled = false;
    app.desktop.config.cards.push(card);
    app.open_desktop_manager();
    for hidden in [false, true] {
        app.desktop.keep_editor_open = true;
        app.desktop.saving_editor = true;
        let mut config = app.desktop.config.clone();
        config.cards[0].title = "已保存".into();
        if hidden {
            app.state.view = WorkspaceView::Home;
            app.focus = Focus::AiInput;
        }
        let (tx, rx) = channel();
        app.desktop.job = Some(rx);
        tx.send(runtime::Output::saved_for_test(
            app.desktop.epoch,
            config.clone(),
        ))
        .unwrap();
        app.desktop_take_results();
        assert_eq!(app.desktop.config, config);
        let panel = app.desktop.panel.as_ref().unwrap();
        assert!(panel.embedded && !panel.dirty);
        assert_eq!(app.focus, if hidden { Focus::AiInput } else { Focus::Main });
        assert_eq!(
            app.state.view,
            if hidden {
                WorkspaceView::Home
            } else {
                WorkspaceView::DesktopCards
            }
        );
    }
}

#[test]
fn desktop_live_preview_syncs_draft_and_rolls_back_on_cancel_or_navigation() {
    let mut app = app();
    app.desktop.loaded = true;
    let mut card = model::Card::new("实时预览卡片", Module::Schedule);
    card.enabled = false;
    app.desktop.config.cards.push(card);
    app.open_desktop_manager();

    // 在工作台草稿中调透明度、圆角与背景色并触发实时上屏：真实卡片有效配置立即反映草稿，而磁盘正式配置保持不变。
    let base_opacity = app.desktop.config.cards[0].appearance.opacity;
    {
        let panel = app.desktop.panel.as_mut().unwrap();
        panel.config.cards[0].appearance.opacity = 65;
        panel.config.cards[0].appearance.corner_radius = 18;
        panel.config.cards[0].appearance.background_color = Some(0xd6e5ee);
        panel.dirty = true;
    }
    app.desktop_sync_live_preview();
    assert!(app.desktop.previewing_draft);
    let effective = app.desktop_effective_cards();
    assert_eq!(effective[0].appearance.opacity, 65);
    assert_eq!(effective[0].appearance.corner_radius, 18);
    assert_eq!(effective[0].appearance.background_color, Some(0xd6e5ee));
    assert_eq!(app.desktop.config.cards[0].appearance.opacity, base_opacity);
    assert_eq!(app.desktop.config.cards[0].appearance.corner_radius, 10);

    // 切走工作区视图时，实时上屏自动回滚，不把未保存草稿留在桌面上。
    app.state.view = WorkspaceView::Home;
    app.desktop_sync_live_preview();
    assert!(!app.desktop.previewing_draft);
    assert_eq!(
        app.desktop_effective_cards()[0].appearance.opacity,
        base_opacity
    );

    // 回到桌面卡片工作台后再次恢复草稿上屏；点击取消放弃修改则彻底重置并回滚到正式配置。
    app.open_desktop_manager();
    assert!(app.desktop.previewing_draft);
    app.desktop_manager_action(Some(ui::Action::Cancel));
    assert!(!app.desktop.previewing_draft);
    let rolled_back = app.desktop_effective_cards();
    assert_eq!(rolled_back[0].appearance.opacity, base_opacity);
    assert_eq!(rolled_back[0].appearance.corner_radius, 10);
    assert_eq!(
        rolled_back[0].appearance.background_color,
        app.desktop.config.cards[0].appearance.background_color
    );
}

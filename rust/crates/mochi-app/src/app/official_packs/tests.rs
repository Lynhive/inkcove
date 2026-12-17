use mochi_core::official_packs::{write_installed_packs, InstalledPacks, OfficialPackId};

use super::*;
use crate::app::slash_menu::SlashAiKind;

struct MainlineCleanup(tempfile::TempDir);

impl Drop for MainlineCleanup {
    fn drop(&mut self) {
        crate::ui::settings_values::reset();
    }
}

fn app_without_optional_packs() -> (MainlineCleanup, App) {
    // SAFETY: 测试线程幂等初始化 STA COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let ws = root.join("workspace");
    std::fs::create_dir_all(ws.join(".mochi")).unwrap();
    std::fs::write(ws.join("welcome.md"), "# 工作区\n\n记录今天的想法。\n").unwrap();

    let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
    // 空列表只关闭可选插件，AI 和日程仍随主程序可用。
    write_installed_packs(&settings, InstalledPacks::EMPTY);

    let mut app = App::with_settings(settings).unwrap();
    app.open_workspace(HWND::default(), ws, false).unwrap();
    (MainlineCleanup(root_dir), app)
}

fn slash_actions() -> Vec<MenuAction> {
    App::slash_catalog_items()
        .into_iter()
        .filter(|item| !item.hint)
        .map(|item| item.action)
        .collect()
}

#[cfg(all(debug_assertions, not(feature = "microsoft-store")))]
fn pack_test_sources(
    root: &std::path::Path,
) -> mochi_core::official_packs::DevelopmentPackDirectories {
    mochi_core::official_packs::use_development_pack_directories(
        root.join("official-packs"),
        root.join("extensions"),
    )
}

#[cfg(all(debug_assertions, not(feature = "microsoft-store")))]
fn seed_official_pack_archives(root: &std::path::Path) {
    use sha2::{Digest, Sha256};
    use std::io::Write;

    let source = root.join("official-packs");
    std::fs::create_dir(&source).unwrap();
    let mut entries = Vec::new();
    for pack in OfficialPackId::AVAILABLE {
        let manifest = serde_json::to_vec(&serde_json::json!({
            "id": pack.id(), "version": env!("CARGO_PKG_VERSION"),
            "binaries": pack.payload_binaries(),
        }))
        .unwrap();
        let mut files = std::collections::BTreeMap::from([("manifest.json".to_owned(), manifest)]);
        for binary in pack.payload_binaries() {
            files.insert((*binary).to_owned(), b"trusted test payload".to_vec());
        }
        let archive = source.join(pack.archive_file_name());
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        for (name, bytes) in &files {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
        let hashes: std::collections::BTreeMap<_, _> = files
            .iter()
            .map(|(name, bytes)| (name, format!("{:x}", Sha256::digest(bytes))))
            .collect();
        entries.push(serde_json::json!({
            "id": pack.id(), "version": env!("CARGO_PKG_VERSION"), "archive": pack.archive_file_name(),
            "sizeBytes": std::fs::metadata(&archive).unwrap().len(),
            "sha256": format!("{:x}", Sha256::digest(std::fs::read(&archive).unwrap())), "files": hashes,
        }));
    }
    std::fs::write(
        source.join("packs-manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"), "packs": entries,
        }))
        .unwrap(),
    )
    .unwrap();
}

#[test]
fn empty_pack_configuration_keeps_ai_and_agenda_available() {
    let (_cleanup, mut app) = app_without_optional_packs();

    assert_eq!(app.installed_packs(), InstalledPacks::EMPTY);
    assert!(app.has_mochi_ai());
    assert!(app.has_agenda());
    assert!(app.has_llm_providers());
    assert!(app.agenda_store().is_some());
    for pack in OfficialPackId::ALL {
        assert!(!app.installed_packs().is_installed(pack));
    }
    for pack in OfficialPackId::AVAILABLE {
        assert!(!app.has_pack(pack));
    }
    assert!(!app.has_peers());
    assert!(app.peers.store.is_none());
    assert!(app.peers_timer_delay().is_none());

    // 主线可以使用日程和 AI 定时器；未安装插件不能启动后台轮询。
    for (timer_id, delay) in app.take_timer_requests() {
        if matches!(
            timer_id,
            platform::TIMER_PEERS
                | platform::TIMER_WORKFLOW_EDITOR
                | platform::TIMER_BASE_AUTOMATION
        ) {
            assert_eq!(delay, 0, "未安装插件不应启动定时器 {timer_id}");
        }
    }
}

#[test]
fn empty_pack_configuration_keeps_mainline_navigation_and_panels() {
    let (_cleanup, app) = app_without_optional_packs();
    let empty_expanded = HashSet::new();
    let nav_model = navigation::NavModel {
        types: &[],
        libraries: &[],
        library_ids: &[],
        expanded_types: &empty_expanded,
        creating: None,
        inbox_count: 0,
        peers_unread: 0,
        collapsed: false,
        active_item: None,
        plugin_entries: &[],
        active_plugin: None,
        selected_library: None,
        hidden_libraries: HashSet::new(),
        hover: None,
        disabled: &[],
    }
    let nav_layout = navigation::layout(&nav_model, Rect::from_size(0.0, 0.0, 220.0, 760.0), 0.0);
    for item in [
        NavItem::Home,
        NavItem::QuickNote,
        NavItem::MochiAi,
        NavItem::Schedule,
    ] {
        assert!(
            nav_layout.rect_of(NavHit::Item(item)).is_some(),
            "主线导航应显示 {item:?}"
        );
    }
    for item in [NavItem::Peers, NavItem::Automations] {
        assert!(nav_layout.rect_of(NavHit::Item(item)).is_none());
    }

    let mut chrome_state = app.state.clone();
    chrome_state.main_file_open = true;
    chrome_state.view = WorkspaceView::Home;
    chrome_state.agent_inbox_pending_count = 3;
    for panel in [
        RightPanel::Assistant,
        RightPanel::AgentInbox,
        RightPanel::DocumentMounts,
        RightPanel::AgendaInspector,
    ] {
        assert!(
            chrome_state.right_panel_available(panel),
            "主线面板应可用 {panel:?}"
        );
    }
    assert!(!chrome_state.right_panel_available(RightPanel::Cards));
    let chrome = Chrome::build(&chrome_state, Rect::from_size(0.0, 0.0, 1280.0, 800.0));
    assert!(!chrome.tree.rect(chrome.ai_toggle).is_empty());
    assert!(chrome.tree.rect(chrome.desktop_toggle).is_empty());
    assert!(chrome.tree.rect(chrome.automations_toggle).is_empty());
}

#[test]
fn empty_pack_configuration_keeps_mainline_editor_settings_and_home_actions() {
    let (_cleanup, mut app) = app_without_optional_packs();
    let slash = slash_actions();
    for kind in [
        SlashAiKind::Continue,
        SlashAiKind::Summarize,
        SlashAiKind::Brainstorm,
    ] {
        assert!(slash.contains(&MenuAction::SlashAi(kind)));
    }
    for action in [
        MenuAction::Format(Format::Table),
        MenuAction::Format(Format::TaskList),
        MenuAction::Format(Format::Link),
        MenuAction::InsertObject,
    ] {
        assert!(slash.contains(&action));
    }

    let commands: Vec<_> = crate::ui::command::filter_commands("")
        .into_iter()
        .map(|idx| crate::ui::command::COMMANDS[idx].action)
        .collect();
    for action in [
        CommandAction::PaneAi,
        CommandAction::ToggleAiPanel,
        CommandAction::GoSchedule,
    ] {
        assert!(commands.contains(&action));
    }
    assert!(!commands.contains(&CommandAction::GoWorkflows));
    let ai_tab_idx = crate::ui::settings::TABS
        .iter()
        .position(|(id, _, _)| *id == "ai")
        .unwrap();
    let settings_nav =
        crate::ui::settings::nav_layout(Rect::from_size(0.0, 0.0, 220.0, 760.0), "general", 0.0);
    assert!(settings_nav
        .rect_of(crate::ui::settings::NavHit::Tab(ai_tab_idx))
        .is_some());

    app.reload_home_dashboard();
    let page = crate::ui::home::layout_with_dashboard(
        app.home.analytics(),
        app.home.dashboard(),
        Rect::from_size(0.0, 0.0, 1280.0, 800.0),
    );
    let mut cursor = None;
    let mut seen_indices = HashSet::new();
    let mut actions = Vec::new();
    while let Some(idx) = page.next_action(cursor, false) {
        if !seen_indices.insert(idx) {
            break;
        }
        if let Some(action) = page.action(idx) {
            actions.push(action);
        }
        cursor = Some(idx);
    }
    for action in [
        crate::ui::home::Action::OpenAi,
        crate::ui::home::Action::OpenSchedule,
    ] {
        assert!(actions.contains(&action));
    }
    for action in [
        crate::ui::home::Action::OpenAutomations,
        crate::ui::home::Action::OpenDesktopCards,
    ] {
        assert!(!actions.contains(&action));
    }
}

#[test]
fn unset_pack_configuration_keeps_mainline_and_rejects_legacy_peers_entry() {
    let (_cleanup, mut app) = app_without_optional_packs();
    app.settings
        .remove(mochi_core::official_packs::INSTALLED_PACKS_KEY);
    assert_eq!(
        mochi_core::official_packs::read_installed_packs(&app.settings),
        InstalledPacks::EMPTY
    );
    assert!(app.has_mochi_ai());
    assert!(app.has_agenda());
    assert!(app.has_llm_providers());
    assert!(app.agenda_store().is_some());
    assert!(!app.has_peers());
    assert!(app.peers_timer_delay().is_none());
    assert!(!app.on_timer(HWND::default(), platform::TIMER_PEERS));

    let initial_view = app.state.view;
    app.install_official_pack_action(OfficialPackId::Peers);
    app.open_official_pack_action(OfficialPackId::Peers);
    assert_eq!(app.state.view, initial_view);
    assert!(app.peers.store.is_none());
    assert!(app
        .settings
        .get(mochi_core::official_packs::INSTALLED_PACKS_KEY)
        .is_none());

    app.state.view = WorkspaceView::Editor;
    app.open_link("inkcove://agenda");
    assert_eq!(app.state.view, WorkspaceView::Schedule);
    app.state.view = WorkspaceView::Editor;
    app.open_link("inkcove://page?name=ai");
    assert_eq!(app.state.view, WorkspaceView::MochiAi);
}

#[test]
fn mainline_install_and_uninstall_actions_preserve_ai_and_agenda_data() {
    let (_cleanup, mut app) = app_without_optional_packs();
    let store = app.agenda_store().expect("主线日程存储应可用");
    let (task_id, _) = store
        .mutate(mochi_core::agenda::Source::User, |ed| {
            ed.create_task(mochi_core::agenda::TaskDraft {
                title: "保留主线日程任务".into(),
                ..Default::default()
            })
        })
        .unwrap();
    app.reload_schedule();
    let original_setting = app
        .settings
        .get(mochi_core::official_packs::INSTALLED_PACKS_KEY);

    app.open_official_pack_action(OfficialPackId::MochiAi);
    app.toggle_ai_panel();
    assert_eq!(app.state.view, WorkspaceView::MochiAi);
    assert!(app.state.ai_panel_open);
    app.install_official_pack_action(OfficialPackId::MochiAi);
    app.uninstall_official_pack_action(OfficialPackId::MochiAi);
    assert!(app.has_mochi_ai());
    assert!(app.state.ai_panel_open);
    assert_eq!(app.state.right_panel, RightPanel::Assistant);
    assert_eq!(app.state.view, WorkspaceView::MochiAi);

    app.open_official_pack_action(OfficialPackId::Agenda);
    assert_eq!(app.state.view, WorkspaceView::Schedule);
    app.install_official_pack_action(OfficialPackId::Agenda);
    app.uninstall_official_pack_action(OfficialPackId::Agenda);
    assert!(app.has_agenda());
    assert_eq!(app.state.view, WorkspaceView::Schedule);
    assert!(app
        .sched
        .view
        .data
        .as_ref()
        .unwrap()
        .task(&task_id)
        .is_some());
    assert!(app
        .agenda_store()
        .unwrap()
        .load()
        .unwrap()
        .task(&task_id)
        .is_some());
    assert_eq!(app.installed_packs(), InstalledPacks::EMPTY);
    assert_eq!(
        app.settings
            .get(mochi_core::official_packs::INSTALLED_PACKS_KEY),
        original_setting
    );
}

#[test]
#[cfg(all(debug_assertions, not(feature = "microsoft-store")))]
fn hot_install_and_uninstall_plugins_preserves_mainline_capabilities() {
    let (cleanup, mut app) = app_without_optional_packs();
    seed_official_pack_archives(cleanup.0.path());
    let _paths = pack_test_sources(cleanup.0.path());
    let mainline_slash = slash_actions();

    for pack in OfficialPackId::AVAILABLE {
        app.install_official_pack_action(pack);
        assert!(app.installed_packs().is_installed(pack), "{pack:?}");
        assert!(app.has_pack(pack));
        assert!(app.has_mochi_ai());
        assert!(app.has_agenda());
    }
    assert_eq!(app.installed_packs(), InstalledPacks::ALL);
    assert!(!app.has_peers());
    assert_eq!(slash_actions(), mainline_slash);

    for pack in OfficialPackId::AVAILABLE.into_iter().rev() {
        app.uninstall_official_pack_action(pack);
        assert!(!app.installed_packs().is_installed(pack), "{pack:?}");
        assert!(!app.has_pack(pack));
        assert!(app.has_mochi_ai());
        assert!(app.has_agenda());
        assert!(app.has_llm_providers());
        assert!(app.agenda_store().is_some());
    }
    assert_eq!(app.installed_packs(), InstalledPacks::EMPTY);
    assert_eq!(slash_actions(), mainline_slash);
}

#[test]
#[cfg(all(debug_assertions, not(feature = "microsoft-store")))]
fn missing_plugin_archives_leave_plugins_disabled_and_mainline_available() {
    let (cleanup, mut app) = app_without_optional_packs();
    let _paths = pack_test_sources(cleanup.0.path());
    for pack in OfficialPackId::AVAILABLE {
        app.install_official_pack_action(pack);
        assert!(!app.has_pack(pack), "{pack:?}");
        assert!(!cleanup.0.path().join("extensions").join(pack.id()).exists());
        assert_eq!(app.installed_packs(), InstalledPacks::EMPTY);
    }
    assert!(app.has_mochi_ai());
    assert!(app.has_agenda());
    assert_eq!(
        app.settings
            .get(mochi_core::official_packs::INSTALLED_PACKS_KEY)
            .as_deref(),
        Some("[]")
    );
}

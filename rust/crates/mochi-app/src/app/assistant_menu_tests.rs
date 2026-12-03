use super::*;

fn center(rect: Rect) -> (f32, f32) {
    (
        (rect.left + rect.right) / 2.0,
        (rect.top + rect.bottom) / 2.0,
    )
}

fn assistant_rect(app: &App, hit: assistant::Hit) -> Rect {
    app.ai
        .layout
        .rect_of(hit)
        .unwrap_or_else(|| panic!("assistant hit {hit:?} is not laid out"))
}

fn click_assistant(app: &mut App, hit: assistant::Hit) {
    let (x, y) = center(assistant_rect(app, hit));
    app.on_click(x, y);
    app.paint(HWND::default()).unwrap();
}

fn root_action_index(app: &App, action: &MenuAction) -> usize {
    app.overlays
        .menu
        .as_ref()
        .expect("assistant provider menu should be open")
        .items
        .iter()
        .position(|item| !item.disabled && &item.action == action)
        .unwrap_or_else(|| panic!("provider menu is missing {action:?}"))
}

// Both arguments must already be canonicalized. Windows can spell the same
// resolved path with a DOS or verbatim prefix; neither spelling permits a
// sibling directory, the root itself, or an unresolved parent component.
fn canonical_test_workspace_child(root: &std::path::Path, path: &std::path::Path) -> bool {
    use std::path::{Component, Path, Prefix};

    fn component_eq(left: Component<'_>, right: Component<'_>) -> bool {
        match (left, right) {
            (Component::Prefix(left), Component::Prefix(right)) => {
                match (left.kind(), right.kind()) {
                    (
                        Prefix::Disk(left) | Prefix::VerbatimDisk(left),
                        Prefix::Disk(right) | Prefix::VerbatimDisk(right),
                    ) => left.eq_ignore_ascii_case(&right),
                    (
                        Prefix::UNC(left_server, left_share)
                        | Prefix::VerbatimUNC(left_server, left_share),
                        Prefix::UNC(right_server, right_share)
                        | Prefix::VerbatimUNC(right_server, right_share),
                    ) => {
                        mochi_core::paths::paths_equal(
                            Path::new(left_server),
                            Path::new(right_server),
                        ) && mochi_core::paths::paths_equal(
                            Path::new(left_share),
                            Path::new(right_share),
                        )
                    }
                    _ => false,
                }
            }
            (Component::RootDir, Component::RootDir) => true,
            (Component::Normal(left), Component::Normal(right)) => {
                mochi_core::paths::paths_equal(Path::new(left), Path::new(right))
            }
            _ => false,
        }
    }

    if !root.is_absolute() || !path.is_absolute() {
        return false;
    }
    let mut components = path.components();
    if !root.components().all(|root_component| {
        components
            .next()
            .is_some_and(|component| component_eq(root_component, component))
    }) {
        return false;
    }
    let mut descendants = components.peekable();
    descendants.peek().is_some()
        && descendants.all(|component| matches!(component, Component::Normal(_)))
}

#[cfg(windows)]
#[test]
fn test_workspace_cleanup_path_guard_accepts_windows_aliases_but_rejects_escapes() {
    use std::path::Path;

    for (root, child) in [
        (
            r"D:\Task\Workspace",
            r"\\?\d:\task\workspace\cache\index.db",
        ),
        (
            r"\\?\D:\Task\Workspace",
            r"d:\task\workspace\cache\index.db",
        ),
        (
            r"\\Server\Share\Task",
            r"\\?\UNC\server\share\task\cache\index.db",
        ),
        (
            r"\\?\UNC\Server\Share\Task",
            r"\\server\share\task\cache\index.db",
        ),
    ] {
        assert!(
            canonical_test_workspace_child(Path::new(root), Path::new(child)),
            "{root:?} -> {child:?}"
        );
    }
    for (root, child) in [
        (r"D:\Task\Workspace", r"\\?\d:\task\workspace"),
        (r"D:\Task\Workspace", r"D:\Task\Workspace-old\index.db"),
        (r"D:\Task\Workspace", r"D:\Task\Outside\index.db"),
        (
            r"D:\Task\Workspace",
            r"D:\Task\Workspace\..\Outside\index.db",
        ),
        (r"D:\Task\Workspace", r"E:\Task\Workspace\index.db"),
        (r"D:\Task\Workspace", r"Task\Workspace\index.db"),
        (
            r"\\Server\Share\Task",
            r"\\?\UNC\Server\OtherShare\Task\index.db",
        ),
        (
            r"\\Server\Share\Task",
            r"\\?\UNC\OtherServer\Share\Task\index.db",
        ),
        (r"D:\Task\Workspace", r"\\.\D:\Task\Workspace\index.db"),
    ] {
        assert!(
            !canonical_test_workspace_child(Path::new(root), Path::new(child)),
            "{root:?} -> {child:?}"
        );
    }
}

fn catalog_model(
    id: &str,
    name: &str,
    is_default: bool,
    efforts: &[&str],
    tiers: &[&str],
) -> mochi_core::ai::codex::CodexModel {
    mochi_core::ai::codex::CodexModel {
        id: id.into(),
        display_name: name.into(),
        default_reasoning_effort: efforts.first().copied().unwrap_or_default().into(),
        supported_reasoning_efforts: efforts.iter().map(|value| (*value).into()).collect(),
        supported_service_tiers: tiers.iter().map(|value| (*value).into()).collect(),
        is_default,
    }
}

#[test]
fn assistant_provider_submenus_keep_the_gear_parent_reachable() {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();

    let parent_dir = tempfile::tempdir().unwrap();
    let parent = parent_dir.path().to_path_buf();
    let parent = parent.canonicalize().unwrap();
    let _cleanup = parent_dir;
    assert!(canonical_test_workspace_child(
        &std::env::temp_dir().canonicalize().unwrap(),
        &parent,
    ));
    let artifact_dir = std::env::var_os("MOCHI_MENU_TEST_ARTIFACTS").map(PathBuf::from);

    for width in [1200, 760] {
        let settings_path = parent.join(format!("settings-{width}.json"));
        let settings = Arc::new(SettingsService::new(Some(settings_path.clone())));
        let mut app = App::with_settings(settings.clone()).unwrap();
        let workspace = parent.join(format!("workspace-{width}"));
        std::fs::create_dir(&workspace).unwrap();
        app.shell.open_workspace(&workspace, || {}).unwrap();
        let provider = mochi_core::ai::models::AiProvider {
            id: "assistant-menu-codex".into(),
            name: "Codex fixture".into(),
            base_url: "codex.exe".into(),
            model: "codex-menu-default".into(),
            protocol: providers::CODEX_PROTOCOL.into(),
            stream: true,
            ..Default::default()
        };
        mochi_core::ai::providers::save(&settings, provider.clone()).unwrap();
        mochi_core::ai::providers::select(&settings, &provider.id).unwrap();
        app.seed_codex_catalog_for_snapshot(
            &provider,
            mochi_core::ai::codex::CodexStatus {
                logged_in: true,
                plan_type: Some("Plus".into()),
                models: vec![
                    catalog_model(
                        "codex-menu-default",
                        "Codex Default",
                        true,
                        &["low", "medium", "high"],
                        &["default", "fast"],
                    ),
                    catalog_model(
                        "codex-build-fast",
                        "Codex Build Fast",
                        false,
                        &["low", "medium", "high"],
                        &["default", "fast"],
                    ),
                    catalog_model(
                        "codex-build-safe",
                        "Codex Build Safe",
                        false,
                        &["low", "medium", "high"],
                        &["default", "fast"],
                    ),
                ],
            },
        );
        app.state.view = WorkspaceView::MochiAi;
        app.state.ai_panel_open = true;
        app.state.right_panel = RightPanel::Assistant;
        // The gear belongs to the companion, including when the AI page is also visible.
        app.ai_activate_surface(ai_surfaces::Surface::Page);
        app.ai_focus_surface(ai_surfaces::Surface::Companion);
        let snapshot = app.renderer.prepare_snapshot(width, 820, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();

        // Follow the real parent UI path: gear button, then its provider row.
        click_assistant(&mut app, assistant::Hit::Settings);
        assert!(app.ai.panel.show_gear, "gear should open at width {width}");
        let (x, y) = center(assistant_rect(&app, assistant::Hit::ProviderSettings));
        app.on_mouse_move(x, y);
        assert!(app.overlays.menu.is_none(), "hover waits before opening");
        app.on_timer(HWND::default(), platform::TIMER_MENU_HOVER);
        app.paint(HWND::default()).unwrap();
        assert!(
            app.ai.panel.show_gear,
            "opening provider settings must leave the gear visible at width {width}"
        );
        let gear_rect = app
            .ai
            .layout
            .gear_menu
            .expect("gear parent should be laid out");
        let provider_rect = app
            .overlays
            .menu
            .as_ref()
            .expect("provider menu should open")
            .rect;
        assert!(
            gear_rect.intersect(&provider_rect).is_empty(),
            "provider menu must sit beside the gear at width {width}: gear={gear_rect:?}, provider={provider_rect:?}"
        );
        // 帧绘制与菜单悬停临时切到Page时，也必须读取真实Companion父层。
        let previous = app.ai_current_surface();
        let keyboard_focus = app.focus;
        app.ai_activate_surface(ai_surfaces::Surface::Page);
        assert_eq!(app.assistant_menu_gear_rect(), Some(gear_rect));
        assert_eq!(app.ai_current_surface(), ai_surfaces::Surface::Page);
        assert_eq!(app.ai_surfaces.focused, ai_surfaces::Surface::Companion);
        assert_eq!(app.focus, keyboard_focus);
        app.ai_activate_surface(previous);

        if let Some(output) = artifact_dir.as_ref() {
            std::fs::create_dir_all(output).unwrap();
            app.renderer
                .save_snapshot(
                    &snapshot,
                    &output.join(format!("assistant-menu-{width}-provider.png")),
                )
                .unwrap();
        }

        let model_index = root_action_index(&app, &MenuAction::OpenCodexModelMenu);
        let root_labels = app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .map(|item| item.label.clone())
            .collect::<Vec<_>>();
        let provider_root_rect = app.overlays.menu.as_ref().unwrap().rect;
        let (x, y) = center(
            app.overlays
                .menu
                .as_ref()
                .unwrap()
                .item_rect(model_index)
                .unwrap(),
        );
        app.on_mouse_move(x, y);
        assert!(app.overlays.menu.as_ref().unwrap().submenu.is_none());
        app.on_timer(HWND::default(), platform::TIMER_MENU_HOVER);
        app.paint(HWND::default()).unwrap();
        // 再绘制一次会重新执行通用视口约束，助手的齿轮避让必须持续生效。
        app.paint(HWND::default()).unwrap();
        let menu = app.overlays.menu.as_ref().unwrap();
        assert!(
            menu.submenu.is_some(),
            "model choices should be a child menu"
        );
        assert!(
            menu.submenu
                .as_ref()
                .unwrap()
                .rect
                .intersect(&gear_rect)
                .is_empty(),
            "model submenu must not cover the gear parent after repaint at width {width}: gear={gear_rect:?}, child={:?}",
            menu.submenu.as_ref().unwrap().rect
        );
        assert_eq!(
            menu.rect, provider_root_rect,
            "provider root must remain in place"
        );
        assert_eq!(
            menu.items
                .iter()
                .map(|item| item.label.clone())
                .collect::<Vec<_>>(),
            root_labels,
            "opening a model menu must preserve the provider root"
        );
        if let Some(output) = artifact_dir.as_ref() {
            app.renderer
                .save_snapshot(
                    &snapshot,
                    &output.join(format!("assistant-menu-{width}-model.png")),
                )
                .unwrap();
        }

        // Search and vertical navigation continue to target the deepest menu.
        for ch in "build".chars() {
            assert!(app.on_char(ch));
        }
        let child = app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .submenu
            .as_ref()
            .unwrap();
        assert_eq!(child.search.as_ref().unwrap().text(), "build");
        let fast_index = child
            .items
            .iter()
            .position(|item| item.action == MenuAction::SelectCodexModel("codex-build-fast".into()))
            .unwrap();
        let safe_index = child
            .items
            .iter()
            .position(|item| item.action == MenuAction::SelectCodexModel("codex-build-safe".into()))
            .unwrap();
        assert!(child.item_rect(fast_index).is_some());
        assert!(child.item_rect(safe_index).is_some());
        assert!(
            child.item_rect(0).is_none(),
            "search should filter the default row"
        );

        app.on_key_down(HWND::default(), 0x28, false, false, false);
        let child = app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .submenu
            .as_ref()
            .unwrap();
        assert_eq!(
            child.items[child.hover.unwrap()].action,
            MenuAction::SelectCodexModel("codex-build-fast".into())
        );
        app.on_key_down(HWND::default(), 0x28, false, false, false);
        let child = app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .submenu
            .as_ref()
            .unwrap();
        assert_eq!(
            child.items[child.hover.unwrap()].action,
            MenuAction::SelectCodexModel("codex-build-safe".into())
        );
        app.on_key_down(HWND::default(), 0x26, false, false, false);
        let child = app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .submenu
            .as_ref()
            .unwrap();
        assert_eq!(
            child.items[child.hover.unwrap()].action,
            MenuAction::SelectCodexModel("codex-build-fast".into())
        );

        // Escape closes only the model submenu. The provider root remains.
        app.on_key_down(HWND::default(), 0x1b, false, false, false);
        assert!(app.ai.panel.show_gear);
        assert!(app.overlays.menu.as_ref().unwrap().submenu.is_none());

        // Right opens the model child, while Enter opens the speed child.
        let model_index = root_action_index(&app, &MenuAction::OpenCodexModelMenu);
        let (x, y) = center(
            app.overlays
                .menu
                .as_ref()
                .unwrap()
                .item_rect(model_index)
                .unwrap(),
        );
        app.overlays.menu.as_mut().unwrap().set_hover(x, y);
        app.on_key_down(HWND::default(), 0x27, false, false, false);
        assert!(app.overlays.menu.as_ref().unwrap().submenu.is_some());
        app.on_key_down(HWND::default(), 0x1b, false, false, false);
        assert!(app.overlays.menu.as_ref().unwrap().submenu.is_none());

        let speed_index = root_action_index(&app, &MenuAction::OpenCodexServiceTierMenu);
        let (x, y) = center(
            app.overlays
                .menu
                .as_ref()
                .unwrap()
                .item_rect(speed_index)
                .unwrap(),
        );
        app.overlays.menu.as_mut().unwrap().set_hover(x, y);
        app.on_key_down(HWND::default(), 0x0d, false, false, false);
        assert!(app.overlays.menu.as_ref().unwrap().submenu.is_some());
        app.on_key_down(HWND::default(), 0x25, false, false, false);
        assert!(app.overlays.menu.as_ref().unwrap().submenu.is_none());

        // Esc returns from the provider menu to the gear, and the next Esc
        // closes the gear itself.
        app.on_key_down(HWND::default(), 0x1b, false, false, false);
        assert!(app.ai.panel.show_gear);
        assert!(app.overlays.menu.is_none());
        app.on_key_down(HWND::default(), 0x1b, false, false, false);
        assert!(!app.ai.panel.show_gear);

        // A parent gear action remains clickable while a provider menu is open.
        click_assistant(&mut app, assistant::Hit::Settings);
        click_assistant(&mut app, assistant::Hit::ProviderSettings);
        click_assistant(&mut app, assistant::Hit::AgentPicker);
        assert!(app.ai.panel.show_gear);
        assert!(app.overlays.menu.as_ref().is_some_and(|menu| {
            menu.items.iter().any(|item| {
                matches!(
                    item.action,
                    MenuAction::SelectAgent(_) | MenuAction::OpenAgentDefinitions
                )
            })
        }));

        // GearSettings is reachable directly through AgentPicker in one click.
        click_assistant(&mut app, assistant::Hit::GearSettings);
        assert!(!app.ai.panel.show_gear);
        assert_eq!(
            app.overlays
                .settings_overlay
                .as_ref()
                .map(|(tab, _)| tab.as_str()),
            Some("ai")
        );

        drop(app);
        drop(settings);
    }
}

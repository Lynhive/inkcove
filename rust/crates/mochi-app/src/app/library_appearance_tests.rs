//! 知识库根目录在导航栏与目录树标题处的外观回归测试。
use super::*;
use crate::ui::{
    draw::{DrawCmd, DrawList},
    icons,
    tree_preferences::{self, ColorTarget, Styles},
};

fn find_menu_action(
    menu: &Menu<MenuAction>,
    predicate: &impl Fn(&MenuAction) -> bool,
    depth: usize,
) -> Option<(usize, usize)> {
    if let Some(index) = menu
        .items
        .iter()
        .position(|item| !item.disabled && predicate(&item.action))
    {
        return Some((depth, index));
    }
    menu.submenu
        .as_deref()
        .and_then(|submenu| find_menu_action(submenu, predicate, depth + 1))
}

fn activate_menu_action(app: &mut App, predicate: impl Fn(&MenuAction) -> bool) {
    let (depth, index) = find_menu_action(app.overlays.menu.as_ref().unwrap(), &predicate, 0)
        .expect("requested action is missing from the open context menu");
    app.activate_menu_item(depth, index);
}

fn choose_named_icon_from_open_menu(app: &mut App, root: &Path, id: &str) {
    activate_menu_action(
        app,
        |action| matches!(action, MenuAction::FileIcon(path) if path == root),
    );
    let menu = app
        .overlays
        .menu
        .as_mut()
        .expect("icon picker did not open");
    menu.search_mut()
        .expect("icon picker search field is missing")
        .set_text(id);
    menu.search_changed();
    let matching = menu
        .submenu
        .as_ref()
        .expect("icon picker submenu is missing")
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            matches!(
                &item.action,
                MenuAction::SetFileIcon(path, Some(icon)) if path == root && icon == id
            )
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    assert_eq!(matching.len(), 1, "icon picker did not find {id}");
    app.activate_menu_item(1, matching[0]);
}

fn library_index(app: &App, id: &str) -> usize {
    app.shell
        .workspace()
        .unwrap()
        .libraries
        .iter()
        .position(|library| library.id == id)
        .expect("library id disappeared")
}

fn nav_library_rect(app: &App, id: &str) -> Rect {
    let painted = app
        .nav
        .painted_libraries
        .iter()
        .position(|painted| painted == id)
        .expect("library id is absent from the last painted navigation");
    app.nav_layout
        .rect_of(NavHit::Library(painted))
        .expect("library row is not visible")
}

fn nav_context_menu(app: &mut App, id: &str) {
    app.paint(HWND::default()).unwrap();
    let rect = nav_library_rect(app, id);
    app.on_right_click(
        (rect.left + rect.right) * 0.5,
        (rect.top + rect.bottom) * 0.5,
    );
    assert!(
        app.overlays.menu.is_some(),
        "navigation context menu did not open"
    );
}

fn rect_contains(outer: Rect, inner: Rect) -> bool {
    inner.left >= outer.left - 0.5
        && inner.top >= outer.top - 0.5
        && inner.right <= outer.right + 0.5
        && inner.bottom <= outer.bottom + 0.5
}

fn has_icon_in(list: &DrawList, bounds: Rect, icon: crate::ui::icons::Icon) -> bool {
    list.cmds().iter().any(|command| {
        matches!(command, DrawCmd::Icon { rect, icon: drawn, .. }
            if *drawn == icon && rect_contains(bounds, *rect))
    })
}

fn has_text_in(list: &DrawList, bounds: Rect, value: &str) -> bool {
    list.cmds().iter().any(|command| match command {
        DrawCmd::Text { rect, text, .. } | DrawCmd::ScaledText { rect, text, .. } => {
            text == value && rect_contains(bounds, *rect)
        }
        _ => false,
    })
}

fn has_background_in(list: &DrawList, bounds: Rect, color: u32) -> bool {
    list.cmds().iter().any(|command| {
        matches!(command, DrawCmd::RoundedRect { rect, color: drawn, .. }
            if *drawn == color && rect_contains(bounds, *rect))
    })
}

fn text_color_in(list: &DrawList, bounds: Rect, label: &str) -> Option<u32> {
    list.cmds().iter().find_map(|command| match command {
        DrawCmd::Text {
            rect, text, color, ..
        }
        | DrawCmd::ScaledText {
            rect, text, color, ..
        } if text == label && rect_contains(bounds, *rect) => Some(*color),
        _ => None,
    })
}

fn wait_for_tree_path(app: &mut App, path: &Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.shell.rows().iter().any(|row| row.path == path) {
        assert!(
            std::time::Instant::now() < deadline,
            "tree path did not load: {path:?}"
        );
        app.on_timer(HWND::default(), platform::TIMER_TREE_LOAD);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn assert_root_context_actions(app: &App, root: &Path) {
    let menu = app
        .overlays
        .menu
        .as_ref()
        .expect("root context menu is not open");
    assert!(menu
        .items
        .iter()
        .any(|item| matches!(&item.action, MenuAction::FileIcon(path) if path == root)));
    assert!(menu.items.iter().any(|item| matches!(
        &item.action,
        MenuAction::TreeColorMenu(path, ColorTarget::Background) if path == root
    )));
    assert!(menu.items.iter().any(|item| matches!(
        &item.action,
        MenuAction::TreeColorMenu(path, ColorTarget::Text) if path == root
    )));
    assert!(menu
        .items
        .iter()
        .any(|item| matches!(&item.action, MenuAction::TreeBackgroundScope(path) if path == root)));
}

/// Navigation library entries share the root's icon but keep their own colors.
fn assert_nav_context_actions(app: &App, root: &Path) {
    let menu = app
        .overlays
        .menu
        .as_ref()
        .expect("navigation context menu is not open");
    let colors = tree_preferences::navigation_path(root);
    assert!(menu
        .items
        .iter()
        .any(|item| matches!(&item.action, MenuAction::FileIcon(path) if path == root)));
    for target in [ColorTarget::Background, ColorTarget::Text] {
        assert!(menu.items.iter().any(|item| matches!(
            &item.action,
            MenuAction::TreeColorMenu(path, t) if path == &colors && *t == target
        )));
    }
    assert!(!menu
        .items
        .iter()
        .any(|item| matches!(&item.action, MenuAction::TreeBackgroundScope(_))));
}

#[test]
fn library_root_icon_is_shared_while_navigation_colors_stay_independent() {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();

    let workspace_root_dir = tempfile::tempdir().unwrap();
    let workspace_root = workspace_root_dir.path().to_path_buf();
    let _cleanup = workspace_root_dir;
    let settings_path = workspace_root.join(".settings.json");
    let mut app =
        App::with_settings(Arc::new(SettingsService::new(Some(settings_path.clone())))).unwrap();
    std::fs::create_dir_all(workspace_root.join("知识库/测试库")).unwrap();
    app.shell.open_workspace(&workspace_root, || {}).unwrap();

    let original = app.shell.workspace().unwrap().libraries[0].clone();
    app.shell
        .create_library("knowledge-base", "外观目标库")
        .unwrap();
    let target = app
        .shell
        .workspace()
        .unwrap()
        .libraries
        .iter()
        .find(|library| library.name == "外观目标库")
        .unwrap()
        .clone();
    app.shell
        .create_library("knowledge-base", "用于重排的库")
        .unwrap();
    let mover = app
        .shell
        .workspace()
        .unwrap()
        .libraries
        .iter()
        .find(|library| library.name == "用于重排的库")
        .unwrap()
        .clone();
    let root = PathBuf::from(&target.path);
    let icon_key = format!("file.icon:{}", root.to_string_lossy());
    let child_folder = root.join("继承底色的文件夹");
    let child_file = root.join("继承底色的笔记.md");
    std::fs::create_dir_all(&child_folder).unwrap();
    std::fs::write(&child_file, "# library root appearance\n").unwrap();

    // Right-clicking a non-selected library uses the stable ID from the last paint.
    // Reordering after that paint moves the target's current index, while the pointer
    // coordinates still describe the previously painted target row.
    app.shell.select_library(0);
    app.state.view = WorkspaceView::Editor;
    let snapshot = app.renderer.prepare_snapshot(1400, 1000, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    let stale_target_rect = nav_library_rect(&app, &target.id);
    assert_eq!(
        app.nav_layout.hit(
            (stale_target_rect.left + stale_target_rect.right) * 0.5,
            (stale_target_rect.top + stale_target_rect.bottom) * 0.5,
        ),
        app.nav
            .painted_libraries
            .iter()
            .position(|id| id == &target.id)
            .map(NavHit::Library)
    );
    assert!(app
        .shell
        .reorder_library(&mover.id, &target.id, false)
        .unwrap());
    assert_eq!(library_index(&app, &target.id), 2);
    assert_eq!(
        app.shell
            .selected_library()
            .map(|index| app.shell.workspace().unwrap().libraries[index].id.as_str()),
        Some(original.id.as_str()),
        "reordering and right-clicking must preserve the selected library"
    );
    app.on_right_click(
        (stale_target_rect.left + stale_target_rect.right) * 0.5,
        (stale_target_rect.top + stale_target_rect.bottom) * 0.5,
    );
    assert_nav_context_actions(&app, &root);
    assert_eq!(
        app.shell
            .selected_library()
            .map(|index| app.shell.workspace().unwrap().libraries[index].id.as_str()),
        Some(original.id.as_str()),
        "right-clicking another library must not select it"
    );

    // Activate the navigation entry's background color through its real context menu.
    let nav_path = tree_preferences::navigation_path(&root);
    activate_menu_action(&mut app, |action| {
        matches!(
            action,
            MenuAction::TreeColorMenu(path, ColorTarget::Background) if path == &nav_path
        )
    });
    activate_menu_action(&mut app, |action| {
        matches!(
            action,
            MenuAction::SetTreeColor(path, ColorTarget::Background, Some(0xD5E6F6))
                if path == &nav_path
        )
    });
    assert_eq!(
        Styles::read().style(&root),
        Default::default(),
        "navigation colors must not leak into the directory tree root"
    );
    // The tree root gets its own background so descendants can inherit it.
    app.run_menu_action(MenuAction::SetTreeColor(
        root.clone(),
        ColorTarget::Background,
        Some(0xD5E6F6),
    ));

    // The icon stays shared with the root and uses path-based persistence.
    nav_context_menu(&mut app, &target.id);
    assert_nav_context_actions(&app, &root);
    choose_named_icon_from_open_menu(&mut app, &root, "FluentBooks");
    assert_eq!(
        SettingsService::new(Some(workspace_root.join(".settings.json")))
            .get(&icon_key)
            .as_deref(),
        Some("FluentBooks")
    );
    app.run_menu_action(MenuAction::SetTreeColor(
        root.clone(),
        ColorTarget::Text,
        Some(0x8056B3),
    ));
    app.run_menu_action(MenuAction::ToggleTreeBackgroundScope(root.clone(), true));
    app.run_menu_action(MenuAction::ToggleTreeBackgroundScope(root.clone(), false));

    // The selected-library title resolves to that exact library root and shares its
    // icon/color menu. Its left-click scope dropdown remains available.
    let selected_index = library_index(&app, &target.id);
    app.shell.select_library(selected_index);
    app.shell.refresh_tree();
    wait_for_tree_path(&mut app, &child_folder);
    wait_for_tree_path(&mut app, &child_file);
    app.paint(HWND::default()).unwrap();
    assert_eq!(app.side.layout.root_path.as_deref(), Some(root.as_path()));
    let title = app
        .side
        .layout
        .rect_of(SidebarHit::Title)
        .expect("selected-library title is not visible");
    app.on_right_click(
        (title.left + title.right) * 0.5,
        (title.top + title.bottom) * 0.5,
    );
    assert_root_context_actions(&app, &root);
    activate_menu_action(&mut app, |action| {
        matches!(
            action,
            MenuAction::TreeColorMenu(path, ColorTarget::Text) if path == &root
        )
    });
    activate_menu_action(&mut app, |action| {
        matches!(
            action,
            MenuAction::SetTreeColor(path, ColorTarget::Text, Some(0x25804C))
                if path == &root
        )
    });
    assert!(
        Styles::read().style(&nav_path).text.is_none(),
        "tree text colors must not leak into the navigation entry"
    );
    app.on_right_click(
        (title.left + title.right) * 0.5,
        (title.top + title.bottom) * 0.5,
    );
    assert_root_context_actions(&app, &root);
    activate_menu_action(&mut app, |action| {
        matches!(
            action,
            MenuAction::TreeBackgroundScope(path) if path == &root
        )
    });
    assert!(app
        .overlays
        .menu
        .as_ref()
        .unwrap()
        .submenu
        .as_ref()
        .is_some_and(|menu| {
            menu.items.iter().any(|item| {
                matches!(
                    &item.action,
                    MenuAction::ToggleTreeBackgroundScope(path, true) if path == &root
                )
            }) && menu.items.iter().any(|item| {
                matches!(
                    &item.action,
                    MenuAction::ToggleTreeBackgroundScope(path, false) if path == &root
                )
            })
        }));

    // Selecting the title still opens the library-scope menu.
    app.overlays.menu = None;
    app.on_click(
        (title.left + title.right) * 0.5,
        (title.top + title.bottom) * 0.5,
    );
    assert!(app.overlays.menu.as_ref().is_some_and(|menu| {
        menu.items.iter().any(|item| {
            matches!(
                &item.action,
                MenuAction::LibraryScope(Some(index), kind)
                    if *index == selected_index && kind.as_str() == "knowledge-base"
            )
        })
    }));
    app.overlays.menu = None;

    // Root and child rows draw the same icon/text/background rules, including scope
    // inheritance to descendant folders and files.
    app.paint(HWND::default()).unwrap();
    let nav_bounds = nav_library_rect(&app, &target.id);
    let title_bounds = app
        .side
        .layout
        .rect_of(SidebarHit::Title)
        .expect("selected-library title disappeared");
    let custom_icon = icons::named("FluentBooks").unwrap();
    assert!(has_icon_in(&app.list, nav_bounds, custom_icon));
    assert!(has_icon_in(&app.list, title_bounds, custom_icon));

    let expected_text_color = Styles::read()
        .palette(
            &root,
            true,
            &crate::ui::theme::configured_palette(app.state.dark),
        )
        .0
        .foreground;
    let nav_palette = Styles::read().palette(
        &nav_path,
        true,
        &crate::ui::theme::configured_palette(app.state.dark),
    );
    assert_ne!(nav_palette.0.foreground, expected_text_color);
    assert_eq!(
        text_color_in(&app.list, nav_bounds, &target.name),
        Some(nav_palette.0.foreground),
        "navigation library label should use its own colors, not the tree root's"
    );
    assert_eq!(
        text_color_in(&app.list, title_bounds, &target.name),
        Some(expected_text_color),
        "selected-library title should use the same root text color"
    );
    assert!(has_background_in(
        &app.list,
        nav_bounds,
        nav_palette.0.surface_muted
    ));
    assert!(has_background_in(&app.list, title_bounds, 0xD5E6F6));

    if let Some(preview_dir) = std::env::var_os("MOCHI_LIBRARY_APPEARANCE_PREVIEW_DIR") {
        let preview_dir = PathBuf::from(preview_dir);
        app.renderer
            .save_snapshot(&snapshot, &preview_dir.join("library-light.png"))
            .unwrap();
        app.state.dark = true;
        app.paint(HWND::default()).unwrap();
        app.renderer
            .save_snapshot(&snapshot, &preview_dir.join("library-dark.png"))
            .unwrap();
        app.state.dark = false;
    }

    // Legacy text pictograms use the same path-based root appearance as named icons.
    app.run_menu_action(MenuAction::SetFileIcon(root.clone(), Some("📚".to_owned())));
    app.paint(HWND::default()).unwrap();
    let nav_bounds = nav_library_rect(&app, &target.id);
    let title_bounds = app.side.layout.rect_of(SidebarHit::Title).unwrap();
    assert!(has_text_in(&app.list, nav_bounds, "📚"));
    assert!(has_text_in(&app.list, title_bounds, "📚"));

    let styles = Styles::read();
    assert_eq!(
        styles.resolved(&child_folder, true).0,
        Some(0xD5E6F6),
        "library root background should inherit to child folders"
    );
    assert_eq!(
        styles.resolved(&child_file, false).0,
        Some(0xD5E6F6),
        "library root background should inherit to child files"
    );
    for path in [&child_folder, &child_file] {
        let row_index = app
            .shell
            .rows()
            .iter()
            .position(|row| row.path == *path)
            .unwrap();
        let row_bounds = app.side.layout.rect_of(SidebarHit::Row(row_index)).unwrap();
        assert!(has_background_in(&app.list, row_bounds, 0xD5E6F6));
    }

    let persisted = SettingsService::new(Some(workspace_root.join(".settings.json")));
    assert_eq!(persisted.get(&icon_key).as_deref(), Some("📚"));
    let persisted_styles = Styles::parse(
        &persisted
            .get(&format!("app.{}", tree_preferences::STYLES_KEY))
            .unwrap_or_default(),
    );
    assert_eq!(persisted_styles.style(&root), styles.style(&root));

    // In the aggregate tree the library itself is a real parent-folder row.
    app.shell.select_type("knowledge-base");
    wait_for_tree_path(&mut app, &root);
    app.paint(HWND::default()).unwrap();
    assert!(app.side.layout.root_path.is_none());
    let root_index = app
        .shell
        .rows()
        .iter()
        .position(|row| row.path == root)
        .unwrap();
    let root_bounds = app
        .side
        .layout
        .rect_of(SidebarHit::Row(root_index))
        .unwrap();
    let nav_bounds = nav_library_rect(&app, &target.id);
    assert!(has_text_in(&app.list, root_bounds, "📚"));
    assert!(has_background_in(&app.list, root_bounds, 0xD5E6F6));
    assert!(has_background_in(&app.list, nav_bounds, 0xD5E6F6));
    assert_eq!(
        text_color_in(&app.list, root_bounds, &target.name),
        Some(expected_text_color)
    );
    app.on_right_click(
        (root_bounds.left + root_bounds.right) * 0.5,
        (root_bounds.top + root_bounds.bottom) * 0.5,
    );
    assert_root_context_actions(&app, &root);
    app.overlays.menu = None;
    app.shell.select_library(selected_index);
    wait_for_tree_path(&mut app, &child_folder);

    // Restore the root's defaults and confirm the custom appearance leaves both
    // navigation and the title on their normal folder treatment.
    app.run_menu_action(MenuAction::SetFileIcon(root.clone(), None));
    app.run_menu_action(MenuAction::SetTreeColor(
        root.clone(),
        ColorTarget::Background,
        None,
    ));
    app.run_menu_action(MenuAction::SetTreeColor(
        root.clone(),
        ColorTarget::Text,
        None,
    ));
    app.run_menu_action(MenuAction::SetTreeColor(
        nav_path.clone(),
        ColorTarget::Background,
        None,
    ));
    app.run_menu_action(MenuAction::ToggleTreeBackgroundScope(root.clone(), true));
    app.run_menu_action(MenuAction::ToggleTreeBackgroundScope(root.clone(), false));
    assert_eq!(Styles::read().style(&root), Default::default());
    assert_eq!(Styles::read().resolved(&child_folder, true).0, None);
    assert_eq!(Styles::read().resolved(&child_file, false).0, None);
    assert!(!app.file_icons.contains_key(&root));
    let persisted = SettingsService::new(Some(workspace_root.join(".settings.json")));
    assert_eq!(persisted.get(&icon_key), None);
    assert_eq!(
        Styles::parse(
            &persisted
                .get(&format!("app.{}", tree_preferences::STYLES_KEY))
                .unwrap_or_default()
        )
        .style(&root),
        Default::default()
    );
    app.paint(HWND::default()).unwrap();
    let nav_bounds = nav_library_rect(&app, &target.id);
    let title_bounds = app.side.layout.rect_of(SidebarHit::Title).unwrap();
    assert!(!has_icon_in(&app.list, nav_bounds, custom_icon));
    assert!(!has_icon_in(&app.list, title_bounds, custom_icon));
    assert!(!has_text_in(&app.list, nav_bounds, "📚"));
    assert!(!has_text_in(&app.list, title_bounds, "📚"));
    assert!(!has_background_in(&app.list, nav_bounds, 0xD5E6F6));
    assert!(!has_background_in(&app.list, title_bounds, 0xD5E6F6));
}

#[test]
fn renamed_folder_keeps_its_tree_colors() {
    let workspace_root_dir = tempfile::tempdir().unwrap();
    let workspace_root = workspace_root_dir.path().to_path_buf();
    let _cleanup = workspace_root_dir;
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        workspace_root.join(".settings.json"),
    ))))
    .unwrap();
    std::fs::create_dir_all(workspace_root.join("知识库/测试库")).unwrap();
    app.shell.open_workspace(&workspace_root, || {}).unwrap();
    let library = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
    let folder = library.join("着色目录");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("子笔记.md"), "x").unwrap();
    app.run_menu_action(MenuAction::SetTreeColor(
        folder.clone(),
        ColorTarget::Background,
        Some(0xD5E6F6),
    ));
    app.run_menu_action(MenuAction::ToggleTreeBackgroundScope(folder.clone(), false));

    let renamed = app.shell.rename(&folder, "改名后的目录").unwrap();
    app.sync_tree_style_remaps();

    let styles = Styles::read();
    assert_eq!(styles.style(&renamed).background, Some(0xD5E6F6));
    assert!(styles.style(&renamed).include_files);
    assert_eq!(
        styles.resolved(&renamed.join("子笔记.md"), false).0,
        Some(0xD5E6F6)
    );
    assert_eq!(styles.style(&folder), Default::default());
}

use super::*;

#[test]
fn favorite_documents_follow_folder_moves_deletion_and_workspace_switches() {
    let (ws, mut shell) = opened("favorites-lifecycle");
    let folder = ws.path.join("知识库/计算机通识/网络");
    let file = folder.join("TCP.md");
    assert!(shell.toggle_favorite(&file).unwrap());
    assert!(shell.is_favorite(&file));
    let moved = shell.rename(&folder, "协议").unwrap().join("TCP.md");
    assert!(shell.is_favorite(&moved));
    assert!(!shell.is_favorite(&file));
    shell.open_workspace(&ws.path, || {}).unwrap();
    assert!(shell.is_favorite(&moved), "重启后保留收藏");
    let other = TempWs::new("favorites-other");
    shell.open_workspace(&other.path, || {}).unwrap();
    assert!(shell.favorite_paths().is_empty());
    shell.open_workspace(&ws.path, || {}).unwrap();
    shell.delete(&moved).unwrap();
    shell.reload_favorites();
    assert!(shell.favorite_paths().is_empty());
}

#[test]
fn favorites_follow_confirmed_external_changes_and_preserve_corrupt_storage() {
    let (ws, mut shell) = opened("favorites-external");
    let from = ws.path.join("知识库/计算机通识/操作系统.md");
    let to = from.with_file_name("系统.md");
    shell.toggle_favorite(&from).unwrap();
    fs::rename(&from, &to).unwrap();
    shell.accept_external_rename(&from, &to);
    assert!(shell.is_favorite(&to));
    fs::remove_file(&to).unwrap();
    shell.accept_external_delete(&to);
    assert!(shell.favorite_paths().is_empty());
    let store = ws.path.join(".mochi/favorites.json");
    fs::write(&store, "{broken").unwrap();
    let other = ws.path.join("知识库/计算机通识/索引.md");
    assert!(shell.toggle_favorite(&other).is_err());
    assert_eq!(fs::read_to_string(store).unwrap(), "{broken");
}

#[test]
fn favorites_tree_contains_only_files_with_their_ancestors_and_defaults_open() {
    let (ws, mut shell) = opened("favorites-tree");
    let operating_system = ws.path.join("知识库/计算机通识/操作系统.md");
    let tcp = ws.path.join("知识库/计算机通识/网络/TCP.md");
    shell.toggle_favorite(&operating_system).unwrap();
    shell.toggle_favorite(&tcp).unwrap();

    // 本测试专门覆盖需要用户选择启用的旧版树形结构。默认显示方式
    // 是平铺的收藏视图（见下方测试）。
    shell.set_favorite_show_parents(true);
    shell.select_favorites();

    assert!(shell.favorites_selected());
    assert_eq!(shell.selected_library(), None);
    assert_eq!(shell.scope_type_id(), None);
    assert_eq!(
        shell.tree_root(),
        Some(shell.workspace().unwrap().root.clone())
    );
    assert!(shell.rows().iter().any(|row| row.name == "操作系统.md"));
    assert!(shell.rows().iter().any(|row| row.name == "TCP.md"));
    assert!(!shell.rows().iter().any(|row| row.name == "索引.md"));
    assert!(shell
        .rows()
        .iter()
        .filter(|row| row.is_dir)
        .all(|row| row.expanded));
}

#[test]
fn favorites_tree_spans_libraries_and_workspace_root_files() {
    let (ws, mut shell) = opened("favorites-multi-library");
    let root_file = ws.path.join("根收藏.md");
    fs::write(&root_file, "根").unwrap();
    let second_index = shell.create_library("knowledge-base", "第二库").unwrap();
    let second_root = PathBuf::from(&shell.workspace().unwrap().libraries[second_index].path);
    let second_file = second_root.join("第二收藏.md");
    fs::write(&second_file, "第二").unwrap();

    shell.toggle_favorite(&root_file).unwrap();
    shell.toggle_favorite(&second_file).unwrap();
    shell.set_favorite_show_parents(true);
    shell.select_favorites();

    let names = shell
        .rows()
        .iter()
        .map(|row| row.name.as_str())
        .collect::<Vec<_>>();
    assert!(names.contains(&"根收藏.md"));
    assert!(names.contains(&"第二库"));
    assert!(names.contains(&"第二收藏.md"));
    assert!(!names.contains(&"操作系统.md"));
}

#[test]
fn favorites_default_to_flat_files_and_keep_same_names_from_different_paths() {
    let (ws, mut shell) = opened("favorites-flat-default");
    let first = ws.path.join("知识库/计算机通识/同名.md");
    let second = ws.path.join("知识库/计算机通识/网络/同名.md");
    fs::write(&first, "第一份").unwrap();
    fs::write(&second, "第二份").unwrap();

    shell.toggle_favorite(&first).unwrap();
    shell.toggle_favorite(&second).unwrap();
    shell.select_favorites();

    assert!(!shell.show_favorite_parents());
    assert!(!shell.rows().iter().any(|row| row.is_dir));
    assert!(shell.rows().iter().all(|row| row.depth == 0));
    let same_name = shell
        .rows()
        .iter()
        .filter(|row| row.name == "同名.md")
        .collect::<Vec<_>>();
    assert_eq!(same_name.len(), 2);
    assert_ne!(same_name[0].path, same_name[1].path);
}

#[test]
fn toggling_favorite_parent_display_rebuilds_rows_without_changing_tabs_or_expansion() {
    let (ws, mut shell) = opened("favorites-flat-toggle");
    let operating_system = ws.path.join("知识库/计算机通识/操作系统.md");
    let tcp = ws.path.join("知识库/计算机通识/网络/TCP.md");
    shell.toggle_favorite(&operating_system).unwrap();
    shell.toggle_favorite(&tcp).unwrap();
    assert!(shell.open_file(&operating_system));
    let active_tab = shell.active_tab();
    let tab_count = shell.tabs().len();

    shell.select_favorites();
    assert!(shell.rows().iter().all(|row| !row.is_dir && row.depth == 0));

    shell.set_favorite_show_parents(true);
    assert!(shell.show_favorite_parents());
    assert!(shell
        .rows()
        .iter()
        .any(|row| row.name == "网络" && row.is_dir));
    assert!(shell.rows().iter().any(|row| row.name == "TCP.md"));
    assert!(shell
        .rows()
        .iter()
        .filter(|row| row.is_dir)
        .all(|row| row.expanded));
    assert_eq!(shell.active_tab(), active_tab);
    assert_eq!(shell.tabs().len(), tab_count);

    let network = shell
        .rows()
        .iter()
        .position(|row| row.name == "网络")
        .unwrap();
    shell.toggle_loaded(network);
    assert!(!shell.rows().iter().any(|row| row.name == "TCP.md"));
    shell.set_favorite_show_parents(false);
    assert!(!shell.show_favorite_parents());
    assert!(shell.rows().iter().all(|row| !row.is_dir && row.depth == 0));

    shell.set_favorite_show_parents(true);
    let network = shell.rows().iter().find(|row| row.name == "网络").unwrap();
    assert!(!network.expanded, "切换显示方式不应重置收藏目录的展开状态");
    assert!(!shell.rows().iter().any(|row| row.name == "TCP.md"));
    assert_eq!(shell.active_tab(), active_tab);
    assert_eq!(shell.tabs().len(), tab_count);
}

#[test]
fn favorites_expansion_refresh_cancellation_and_scope_switch_round_trip() {
    let (ws, mut shell) = opened("favorites-expansion");
    let tcp = ws.path.join("知识库/计算机通识/网络/TCP.md");
    shell.toggle_favorite(&tcp).unwrap();
    shell.set_favorite_show_parents(true);
    shell.select_favorites();
    let network = shell
        .rows()
        .iter()
        .position(|row| row.name == "网络")
        .unwrap();
    shell.toggle_loaded(network);
    assert!(!shell.rows().iter().any(|row| row.name == "TCP.md"));

    shell.refresh_tree();
    assert!(!shell.rows().iter().any(|row| row.name == "TCP.md"));
    shell.toggle_favorite(&tcp).unwrap();
    assert!(shell.rows().is_empty());

    shell.leave_favorites();
    assert!(!shell.favorites_selected());
    assert_eq!(shell.selected_library(), Some(0));
    assert!(shell.rows().iter().any(|row| row.name == "操作系统.md"));
}

#[test]
fn renaming_a_favorite_updates_the_visible_favorites_tree() {
    let (ws, mut shell) = opened("favorites-rename-tree");
    let old = ws.path.join("知识库/计算机通识/网络/TCP.md");
    shell.toggle_favorite(&old).unwrap();
    shell.select_favorites();
    let new = shell.rename(&old, "TCP-v2.md").unwrap();

    assert!(shell.is_favorite(&new));
    assert!(!shell.is_favorite(&old));
    assert!(shell.rows().iter().any(|row| row.name == "TCP-v2.md"));
    assert!(!shell.rows().iter().any(|row| row.name == "TCP.md"));
}

#[test]
fn adding_to_an_empty_favorites_tree_reveals_the_new_document() {
    let (ws, mut shell) = opened("favorites-empty-add");
    shell.select_favorites();
    assert!(shell.rows().is_empty());
    let tcp = ws.path.join("知识库/计算机通识/网络/TCP.md");
    assert!(shell.toggle_favorite(&tcp).unwrap());
    assert!(shell.rows().iter().any(|row| row.path == tcp));
    shell.reload_favorites();
    assert!(shell.rows().iter().any(|row| row.path == tcp));
}

#[test]
fn closing_the_last_file_keeps_favorites_available_beside_the_empty_file_area() {
    let (ws, mut shell) = opened("favorites-close-file");
    shell.open_special(
        TabKind::Settings {
            tab: "general".into(),
            section: "appearance".into(),
        },
        "设置",
    );
    let path = ws.path.join("知识库/计算机通识/操作系统.md");
    assert!(shell.open_file(&path));
    shell.toggle_favorite(&path).unwrap();
    shell.select_favorites();
    shell.close_tab(shell.active_tab().unwrap());
    assert!(shell.favorites_selected());
    assert!(shell.active().is_none());
    assert!(shell.rows().iter().any(|row| row.path == path));
    shell.select_tab(0);
    assert!(!shell.favorites_selected());
    assert!(matches!(
        shell.active().unwrap().kind,
        TabKind::Settings { .. }
    ));
}

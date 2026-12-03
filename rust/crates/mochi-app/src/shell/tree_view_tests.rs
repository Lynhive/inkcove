use super::*;

#[test]
fn reselecting_tree_scope_keeps_nested_rows_selection_and_scroll_immediately() {
    let (ws, mut shell) = opened("tree-scope-reselect");
    ws.write("知识库/计算机通识/网络/协议/deep.md", "deep");
    shell.refresh_tree();
    let kind = shell.scope_type_id().unwrap().to_owned();
    for scope in [TreeScope::Library(0), TreeScope::Type(kind)] {
        shell.set_scope(scope.clone());
        shell.expand_all();
        shell.wait_for_tree_loads();
        let selected = shell
            .rows()
            .iter()
            .position(|row| row.name == "deep.md")
            .unwrap();
        shell.select(selected);
        shell.tree_view_timer_request(96.0);
        let rows = shell
            .rows()
            .iter()
            .map(|row| (row.path.clone(), row.depth, row.expanded))
            .collect::<Vec<_>>();
        shell.open_special(
            TabKind::Settings {
                tab: "general".into(),
                section: "appearance".into(),
            },
            "设置",
        );

        match &scope {
            TreeScope::Library(index) => shell.select_library(*index),
            TreeScope::Type(kind) => shell.select_type(kind),
        }
        assert_eq!(
            shell
                .rows()
                .iter()
                .map(|row| (row.path.clone(), row.depth, row.expanded))
                .collect::<Vec<_>>(),
            rows
        );
        assert!(
            !shell.tree_loading_pending(),
            "reselection must reuse loaded children"
        );
        assert_eq!(shell.selected(), Some(selected));
        assert_eq!(shell.tree_view_scroll(), 96.0);
        assert!(shell.active().is_none_or(|tab| tab.path().is_some()));
    }
}

#[test]
fn selecting_current_library_from_focused_folder_still_returns_to_root() {
    let (ws, mut shell) = opened("tree-scope-focus-reselect");
    shell.select_library(0);
    let folder = ws.path.join("知识库/计算机通识/网络");
    shell.enter_tree_folder(&folder).unwrap();
    shell.select_library(0);
    assert!(shell.focused_tree_folder().is_none());
    assert!(shell.rows().iter().any(|row| row.name == "操作系统.md"));
}

#[test]
fn tree_view_restores_nested_expansion_scope_selection_and_scroll() {
    let (ws, mut shell) = opened("tree-view-persistence");
    ws.write("知识库/计算机通识/网络/协议/deep.md", "deep");
    shell.refresh_tree();
    let row = shell
        .rows()
        .iter()
        .position(|row| row.name == "网络")
        .unwrap();
    shell.toggle_loaded(row);
    let row = shell
        .rows()
        .iter()
        .position(|row| row.name == "协议")
        .unwrap();
    shell.toggle_loaded(row);
    let row = shell
        .rows()
        .iter()
        .position(|row| row.name == "deep.md")
        .unwrap();
    shell.select(row);
    assert!(shell.tree_view_timer_request(96.0));
    shell.persist_tree_view();
    let saved = fs::read_to_string(ws.path.join(".mochi/sidebar-tree.json")).unwrap();
    assert!(
        !saved.contains(&ws.path.to_string_lossy().replace('\\', "\\\\")),
        "local paths should be relative"
    );
    drop(shell);
    let mut restored = Shell::new();
    restored.open_workspace(&ws.path, || {}).unwrap();
    restored.wait_for_tree_loads();
    assert_eq!(restored.tree_view_scroll(), 96.0);
    assert_eq!(
        restored.rows()[restored.selected().unwrap()].name,
        "deep.md"
    );
    for name in ["网络", "协议"] {
        assert!(
            restored
                .rows()
                .iter()
                .find(|row| row.name == name)
                .unwrap()
                .expanded
        );
    }
    restored.collapse_all();
    restored.persist_tree_view();
    drop(restored);
    let mut collapsed = Shell::new();
    collapsed.open_workspace(&ws.path, || {}).unwrap();
    assert!(collapsed.rows().iter().all(|row| !row.expanded));
}

#[test]
fn tree_view_focus_survives_reopen_and_back_keeps_documents_and_expansion() {
    let (ws, mut shell) = opened("tree-view-focus");
    let folder = ws.path.join("知识库/计算机通识/网络");
    let document = folder.join("TCP.md");
    assert!(shell.open_file(&document));
    let row = shell
        .rows()
        .iter()
        .position(|row| row.path == folder)
        .unwrap();
    shell.toggle_loaded(row);
    shell.enter_tree_folder(&folder).unwrap();
    assert!(shell.rows().iter().all(|row| row.path.starts_with(&folder)));
    assert_eq!(shell.tree_root().as_deref(), Some(folder.as_path()));
    assert_eq!(
        shell.active().and_then(OpenTab::path),
        Some(document.as_path())
    );
    shell.persist_tree_view();
    drop(shell);
    let mut restored = Shell::new();
    restored.open_workspace(&ws.path, || {}).unwrap();
    assert_eq!(restored.focused_tree_folder(), Some(folder.as_path()));
    restored.leave_tree_folder();
    restored.wait_for_tree_loads();
    assert!(restored.focused_tree_folder().is_none());
    assert!(restored.rows().iter().any(|row| row.name == "操作系统.md"));
    assert!(
        restored
            .rows()
            .iter()
            .find(|row| row.path == folder)
            .unwrap()
            .expanded
    );
    assert!(restored.enter_tree_folder(&document).is_err());
}

#[test]
fn tree_view_missing_focus_falls_back_and_scopes_do_not_erase_expansion() {
    let (ws, mut shell) = opened("tree-view-missing");
    let folder = ws.path.join("知识库/计算机通识/网络");
    let row = shell
        .rows()
        .iter()
        .position(|row| row.path == folder)
        .unwrap();
    shell.toggle_loaded(row);
    let kind = shell.scope_type_id().unwrap().to_owned();
    shell.select_type(&kind);
    shell.select_library(0);
    shell.wait_for_tree_loads();
    assert!(
        shell
            .rows()
            .iter()
            .find(|row| row.path == folder)
            .unwrap()
            .expanded
    );
    shell.enter_tree_folder(&folder).unwrap();
    shell.persist_tree_view();
    drop(shell);
    fs::rename(&folder, folder.with_file_name("renamed")).unwrap();
    let mut restored = Shell::new();
    restored.open_workspace(&ws.path, || {}).unwrap();
    assert!(restored.focused_tree_folder().is_none());
    assert!(restored.rows().iter().any(|row| row.name == "renamed"));
}

#[test]
fn tree_view_does_not_restore_focus_inside_a_hidden_library() {
    let (ws, mut shell) = opened("tree-view-hidden-focus");
    let library = shell.workspace().unwrap().libraries[0].clone();
    let folder = ws.path.join("知识库/计算机通识/网络");
    shell.enter_tree_folder(&folder).unwrap();
    shell.persist_tree_view();
    drop(shell);
    let mut restored = Shell::new();
    restored.set_hidden_libraries(HashSet::from([library.id]));
    restored.open_workspace(&ws.path, || {}).unwrap();
    assert!(restored.focused_tree_folder().is_none());
    assert!(!restored
        .rows()
        .iter()
        .any(|row| row.path.starts_with(&folder)));
}

use super::*;

#[test]
fn hidden_library_ids_filter_the_type_tree_and_restore_without_closing_open_documents() {
    let (ws, mut shell) = opened("hidden-library-tree-sync");
    let first = shell.workspace().unwrap().libraries[0].clone();
    let kind = first.kind.clone();
    let first_root = PathBuf::from(&first.path);
    let second_index = shell.create_library(&kind, "第二库").unwrap();
    let second = shell.workspace().unwrap().libraries[second_index].clone();
    let second_root = PathBuf::from(&second.path);
    let first_document = first_root.join("操作系统.md");

    shell.select_type(&kind);
    assert!(shell.rows().iter().any(|row| row.path == first_root));
    assert!(shell.rows().iter().any(|row| row.path == second_root));
    assert!(shell.open_file(&first_document));
    shell
        .active_buffer_mut()
        .unwrap()
        .insert("仍保留在打开的标签中\n");
    let active_tab = shell.active_tab_id();
    let active_text = shell.active_buffer().unwrap().text().to_owned();

    shell.select_library(0);
    shell.set_hidden_libraries(HashSet::from([first.id.clone()]));
    assert_eq!(shell.selected_library(), None);
    assert_eq!(shell.scope_type_id(), Some(kind.as_str()));
    assert!(!shell.rows().iter().any(|row| row.path == first_root));
    assert!(!shell.rows().iter().any(|row| row.path == first_document));
    assert!(shell.rows().iter().any(|row| row.path == second_root));
    shell.refresh_tree();
    assert!(!shell.rows().iter().any(|row| row.path == first_root));
    assert_eq!(shell.active_tab_id(), active_tab);
    assert_eq!(shell.active_buffer().unwrap().text(), active_text);

    let mut reopened = Shell::new();
    reopened.set_hidden_libraries(HashSet::from([first.id.clone()]));
    reopened.open_workspace(&ws.path, || {}).unwrap();
    assert_eq!(reopened.selected_library(), None);
    assert_eq!(reopened.scope_type_id(), Some(kind.as_str()));
    assert!(!reopened.rows().iter().any(|row| row.path == first_root));
    assert!(reopened.rows().iter().any(|row| row.path == second_root));
    reopened.set_hidden_libraries(HashSet::new());
    assert!(reopened.rows().iter().any(|row| row.path == first_root));

    shell.set_hidden_libraries(HashSet::new());
    assert!(shell.rows().iter().any(|row| row.path == first_root));
    // Type-scope library rows start collapsed. Select the restored library
    // before asserting one of its child documents is present in the flat rows.
    shell.select_library(0);
    assert!(shell.rows().iter().any(|row| row.path == first_document));
    shell.refresh_tree();
    // Library scope renders the library's contents rather than a root row;
    // refreshing should keep that scope and its restored document visible.
    assert_eq!(shell.selected_library(), Some(0));
    assert!(shell.rows().iter().any(|row| row.path == first_document));
    assert_eq!(shell.active_tab_id(), active_tab);
    assert_eq!(shell.active_buffer().unwrap().text(), active_text);
    assert!(ws.path.join(".mochi/libraries.json").is_file());
}

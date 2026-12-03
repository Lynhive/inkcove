use super::super::{
    navigation::History, next_open_tab_id, same_native_path, OpenTab, Shell, TabKind,
};
use crate::ui::viewer;
use std::fs;
use std::path::{Path, PathBuf};

struct Workspace {
    path: PathBuf,
    _directory: tempfile::TempDir,
}

impl Workspace {
    fn new() -> Self {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        fs::create_dir_all(root.join(".mochi")).unwrap();
        fs::write(root.join(".mochi/libraries.json"), "[]").unwrap();
        fs::create_dir_all(root.join("知识库/计算机通识")).unwrap();
        Self {
            path: root,
            _directory: root_dir,
        }
    }
}

fn opened() -> (Workspace, Shell) {
    let workspace = Workspace::new();
    let mut shell = Shell::new();
    shell.open_workspace(&workspace.path, || {}).unwrap();
    (workspace, shell)
}

fn rename_root(shell: &mut Shell, title: &str) -> mochi_core::mindmap::MindMapDocument {
    let Some(TabKind::Viewer {
        content: viewer::Content::MindMap(state),
        ..
    }) = shell.active_mut().map(|tab| &mut tab.kind)
    else {
        panic!("expected mind map viewer");
    };
    state.select(0);
    assert!(state.rename_selected(title.to_owned()).unwrap());
    state.document.clone()
}

fn document(shell: &Shell) -> &mochi_core::mindmap::MindMapDocument {
    let Some(TabKind::Viewer {
        content: viewer::Content::MindMap(state),
        ..
    }) = shell.active().map(|tab| &tab.kind)
    else {
        panic!("expected mind map viewer");
    };
    &state.document
}

#[test]
fn mindmap_files_are_created_from_freemind_templates_and_open_in_their_viewer() {
    let (workspace, mut shell) = opened();
    let parent = workspace.path.join("知识库/计算机通识");
    let library_index = shell
        .workspace()
        .unwrap()
        .libraries
        .iter()
        .position(|library| same_native_path(Path::new(&library.path), &parent))
        .expect("fixture library should be registered");
    shell.select_library(library_index);

    let path = shell.create_file(&parent, "项目规划.mm").unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        mochi_core::mindmap::template("项目规划")
    );
    shell.wait_for_tree_loads();
    assert!(
        shell
            .rows()
            .iter()
            .any(|row| same_native_path(&row.path, &path)),
        "新建思维导图应出现在文件树中；scope={:?}, root={:?}, rows={:?}",
        shell.workspace().map(|workspace| &workspace.scope),
        shell.tree_root(),
        shell
            .rows()
            .iter()
            .map(|row| row.path.clone())
            .collect::<Vec<_>>()
    );
    assert!(shell.open_file(&path));
    assert!(matches!(
        &shell.active().unwrap().kind,
        TabKind::Viewer {
            content: viewer::Content::MindMap(_),
            ..
        }
    ));

    assert!(shell.create_mindmap(&parent, "错误扩展名.md").is_err());
    let uppercase_extension = shell.create_mindmap(&parent, "会议记录.MM").unwrap();
    assert_eq!(
        fs::read_to_string(uppercase_extension).unwrap(),
        mochi_core::mindmap::template("会议记录")
    );
}

#[test]
fn mindmap_edit_save_reopen_and_rename_preserve_the_draft_and_sync_clean_tabs() {
    let (workspace, mut shell) = opened();
    let parent = workspace.path.join("知识库/计算机通识");
    let path = shell.create_mindmap(&parent, "规划.mm").unwrap();
    assert!(shell.open_file(&path));

    let copy = OpenTab {
        id: next_open_tab_id(),
        kind: TabKind::Viewer {
            path: path.clone(),
            content: viewer::load(&path, &viewer::detect(&path)),
        },
        title: "规划.mm".into(),
        pinned: false,
        preview: false,
        scroll: 0.0,
        history: History::default(),
        navigation_chunk: None,
    };
    shell.tabs.push(copy);

    let expected = rename_root(&mut shell, "本地草稿");
    assert!(shell.active().unwrap().dirty());
    let renamed = shell.rename(&path, "已重命名.mm").unwrap();
    assert!(shell.active().unwrap().dirty());
    assert_eq!(document(&shell), &expected);

    assert!(shell.save_active());
    assert!(!shell.active().unwrap().dirty());
    let saved = fs::read_to_string(&renamed).unwrap();
    assert_eq!(mochi_core::mindmap::parse(&saved).unwrap(), expected);
    assert!(matches!(
        &shell.tabs[1].kind,
        TabKind::Viewer {
            content: viewer::Content::MindMap(state),
            ..
        } if state.document == expected && !state.has_unsaved_changes()
    ));

    let mut reopened = Shell::new();
    reopened.open_workspace(&workspace.path, || {}).unwrap();
    assert!(reopened.open_file(&renamed));
    assert_eq!(document(&reopened), &expected);
    assert!(!reopened.active().unwrap().dirty());
}

#[test]
fn mindmap_conflicts_preserve_local_edits_until_force_save() {
    let (workspace, mut shell) = opened();
    let parent = workspace.path.join("知识库/计算机通识");
    let path = shell.create_mindmap(&parent, "冲突.mm").unwrap();
    assert!(shell.open_file(&path));
    let local = rename_root(&mut shell, "本地版本");
    let external_raw = mochi_core::mindmap::template("磁盘版本");
    fs::write(&path, &external_raw).unwrap();

    assert!(!shell.save_active());
    assert!(shell.has_disk_conflict(&path));
    assert_eq!(fs::read_to_string(&path).unwrap(), external_raw);
    assert_eq!(document(&shell), &local);
    assert!(shell.active().unwrap().dirty());

    assert!(shell.force_save_file(&path));
    assert_eq!(
        mochi_core::mindmap::parse(&fs::read_to_string(&path).unwrap()).unwrap(),
        local
    );
    assert!(!shell.active().unwrap().dirty());
}

#[test]
fn saving_a_mindmap_does_not_recreate_a_file_deleted_externally() {
    let (workspace, mut shell) = opened();
    let parent = workspace.path.join("知识库/计算机通识");
    let path = shell.create_mindmap(&parent, "已删除.mm").unwrap();
    assert!(shell.open_file(&path));
    let local = rename_root(&mut shell, "未保存草稿");
    fs::remove_file(&path).unwrap();

    assert!(!shell.save_active());
    assert!(!path.exists());
    assert_eq!(document(&shell), &local);
    assert!(shell.active().unwrap().dirty());
}

#[test]
fn a_clean_mindmap_tab_reloads_an_external_write() {
    let (workspace, mut shell) = opened();
    let parent = workspace.path.join("知识库/计算机通识");
    let path = shell.create_mindmap(&parent, "刷新.mm").unwrap();
    assert!(shell.open_file(&path));
    let external_raw = mochi_core::mindmap::template("磁盘新版本");
    let expected = mochi_core::mindmap::parse(&external_raw).unwrap();
    fs::write(&path, external_raw).unwrap();

    assert!(!shell.reload_written_file(&path));
    assert_eq!(document(&shell), &expected);
    assert!(!shell.active().unwrap().dirty());
}

#[test]
fn accept_written_mindmap_refreshes_matching_tabs_and_marks_them_clean() {
    let (workspace, mut shell) = opened();
    let parent = workspace.path.join("知识库/计算机通识");
    let path = shell.create_mindmap(&parent, "审批.mm").unwrap();
    assert!(shell.open_file(&path));

    let duplicate = OpenTab {
        id: next_open_tab_id(),
        kind: TabKind::Viewer {
            path: path.clone(),
            content: viewer::load(&path, &viewer::detect(&path)),
        },
        title: "审批.mm".into(),
        pinned: false,
        preview: false,
        scroll: 0.0,
        history: History::default(),
        navigation_chunk: None,
    };
    shell.tabs.push(duplicate);

    let raw = mochi_core::mindmap::template("已批准版本");
    let expected = mochi_core::mindmap::parse(&raw).unwrap();
    fs::write(&path, &raw).unwrap();
    shell.accept_written_text(&path, &raw);

    assert_eq!(document(&shell), &expected);
    for tab in shell.tabs() {
        assert!(!tab.dirty());
        assert!(matches!(
            &tab.kind,
            TabKind::Viewer {
                content: viewer::Content::MindMap(state),
                ..
            } if state.document == expected && state.raw == raw
        ));
    }
}

#[test]
fn accept_written_invalid_mindmap_keeps_the_open_draft_and_reports_validation_error() {
    let (workspace, mut shell) = opened();
    let parent = workspace.path.join("知识库/计算机通识");
    let path = shell.create_mindmap(&parent, "无效审批.mm").unwrap();
    assert!(shell.open_file(&path));
    let local = rename_root(&mut shell, "本地未保存版本");
    let invalid = "<map><node";

    fs::write(&path, invalid).unwrap();
    shell.accept_written_text(&path, invalid);

    assert_eq!(document(&shell), &local);
    assert!(shell.active().unwrap().dirty());
    assert!(shell.status().contains("思维导图校验失败"));
    assert_eq!(fs::read_to_string(path).unwrap(), invalid);
}

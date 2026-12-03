use super::*;
use std::time::{Duration, Instant};

fn pump_until(app: &mut App, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        app.on_files_changed();
        if done(app) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "native file event did not reach App"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn native_directory_move_updates_all_panes_and_app_path_references() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let workspace_dir = tempfile::tempdir().unwrap();
    let workspace_root = workspace_dir.path();
    let root = workspace_root.join("知识库/file-events");
    std::fs::create_dir_all(root.join("before")).unwrap();
    let root = root.canonicalize().unwrap();
    let before = root.join("before/note.md");
    let after = root.join("after/note.md");
    std::fs::write(&before, "# shared note\n").unwrap();
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        workspace_root.join(".settings.json"),
    ))))
    .unwrap();
    app.shell.open_workspace(workspace_root, || {}).unwrap();
    std::fs::write(root.join("watch-ready.md"), "# ready\n").unwrap();
    pump_until(&mut app, |app| {
        app.shell
            .workspace()
            .unwrap()
            .index
            .list_indexed_files()
            .iter()
            .any(|file| file.path.ends_with("watch-ready.md"))
    });
    assert!(app.shell.open_file(&before));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.split_to_right(before.clone());
    assert!(
        app.active_file_path()
            .is_some_and(|active| mochi_core::paths::paths_equal(active, &before)),
        "split must select the existing document"
    );
    let panes = app.split.layout.pane_ids();
    app.ai.panel.pending_files.push(before.clone());
    app.file_icons.insert(before.clone(), "📄".into());
    app.panels.comments.source = Some(before.clone());
    app.panels.version.source = Some(before.clone());
    std::fs::rename(root.join("before"), root.join("after")).unwrap();
    pump_until(&mut app, |app| {
        app.active_file_path()
            .is_some_and(|path| path.ends_with("after/note.md"))
    });
    assert_eq!(app.split.layout.pane_ids(), panes);
    let resolved = after.canonicalize().unwrap();
    assert!(app
        .visible_workspace_paths()
        .iter()
        .all(|path| path.canonicalize().ok().as_ref() == Some(&resolved)));
    assert_eq!(app.ai.panel.pending_files.len(), 1);
    assert_eq!(
        app.ai.panel.pending_files[0].canonicalize().unwrap(),
        resolved
    );
    assert!(app
        .file_icons
        .keys()
        .any(|path| path.canonicalize().ok().as_ref() == Some(&resolved)));
    assert!(app.panels.version.source.as_ref().is_some_and(|path| path
        .canonicalize()
        .ok()
        .as_ref()
        == Some(&resolved)));
}

use super::*;
use std::{
    fs,
    time::{Duration, Instant},
};

struct Fixture {
    shell: Shell,
    root: PathBuf,
    _directory: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        crate::ui::settings_values::reset();
        let workspace_dir = tempfile::tempdir().unwrap();
        let workspace_root = workspace_dir.path();
        // Seed under the knowledge-library root so workspace migration does not
        // relocate the fixture before the watcher starts.
        let root = workspace_root.join("知识库/file-events");
        fs::create_dir_all(root.join("folder")).unwrap();
        let root = root.canonicalize().unwrap();
        fs::write(root.join("folder/note.md"), "# Note\n\noriginal\n").unwrap();
        fs::write(root.join("folder/other.md"), "# Other\n").unwrap();
        fs::write(root.join("ref.md"), "[[note]]\n").unwrap();
        let mut shell = Shell::new();
        shell.open_workspace(workspace_root, || {}).unwrap();
        shell.workspace().unwrap().index.run_full_index().unwrap();
        let mut result = Self {
            shell,
            root,
            _directory: workspace_dir,
        };
        // A real native event after opening confirms that initialization and the
        // asynchronous dispatch bridge are ready, without relying on a fixed delay.
        fs::write(result.root.join("watch-ready.md"), "# ready\n").unwrap();
        result.until(|shell| {
            shell
                .workspace()
                .unwrap()
                .index
                .list_indexed_files()
                .iter()
                .any(|file| file.path.ends_with("watch-ready.md"))
        });
        result
    }

    fn until(&mut self, predicate: impl Fn(&Shell) -> bool) -> bool {
        let until = Instant::now() + Duration::from_secs(12);
        let mut conflict = false;
        loop {
            let outcome = self.shell.consume_file_events();
            assert!(
                outcome.index_errors.is_empty(),
                "{:?}",
                outcome.index_errors
            );
            conflict |= outcome.conflict;
            if predicate(&self.shell) {
                return conflict;
            }
            assert!(
                Instant::now() < until,
                "file event did not reach all consumers: {}",
                self.shell.status()
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

#[test]
fn native_directory_rename_preserves_draft_identity_favorites_mru_and_index_links() {
    let mut f = Fixture::new();
    let old = f.root.join("folder/note.md");
    let next = f.root.join("renamed/note.md");
    assert!(f.shell.open_file(&old));
    f.shell.toggle_favorite(&old).unwrap();
    let id = f.shell.active_tab_id();
    f.shell.active_buffer_mut().unwrap().insert("draft ");
    let draft = f.shell.active_buffer().unwrap().text().to_owned();
    fs::rename(f.root.join("folder"), f.root.join("renamed")).unwrap();
    let conflict = f.until(|shell| {
        shell
            .active()
            .and_then(OpenTab::path)
            .is_some_and(|path| same_native_path(path, &next))
    });
    assert!(
        !conflict,
        "moving an unchanged saved version must not report a content conflict"
    );
    assert_eq!(f.shell.active_tab_id(), id);
    assert_eq!(f.shell.active_buffer().unwrap().text(), draft);
    assert!(f.shell.active_buffer().unwrap().dirty());
    assert!(f.shell.is_favorite(&next));
    assert!(!f.shell.is_favorite(&old));
    assert!(f
        .shell
        .recent_files()
        .iter()
        .any(|path| same_native_path(path, &next)));
    let index = &f.shell.workspace().unwrap().index;
    assert!(!index
        .list_indexed_files()
        .iter()
        .any(|file| mochi_core::paths::to_forward_slashes(&file.path).contains("/folder/")));
    assert_eq!(index.get_backlinks(&next).unwrap().len(), 1);
    assert!(!f.shell.take_document_format_changes().is_empty());
}

#[test]
fn atomic_replacement_keeps_tab_and_dirty_text_while_index_observes_disk() {
    let mut f = Fixture::new();
    let path = f.root.join("folder/note.md");
    assert!(f.shell.open_file(&path));
    let id = f.shell.active_tab_id();
    FileService::new()
        .write_file_safe(&path, "# Externally replaced\n")
        .unwrap();
    f.until(|shell| {
        shell
            .active_buffer()
            .is_some_and(|buffer| buffer.text() == "# Externally replaced\n")
    });
    assert_eq!(f.shell.active_tab_id(), id);
    f.shell.active_buffer_mut().unwrap().insert("local draft ");
    let draft = f.shell.active_buffer().unwrap().text().to_owned();
    FileService::new()
        .write_file_safe(&path, "# Remote latest\n")
        .unwrap();
    f.until(|shell| shell.status().contains("本地未保存") || shell.status().contains("本地编辑"));
    assert_eq!(f.shell.active_buffer().unwrap().text(), draft);
    assert_eq!(f.shell.active_tab_id(), id);
    assert_eq!(fs::read_to_string(&path).unwrap(), "# Remote latest\n");
    assert!(
        f.shell
            .workspace()
            .unwrap()
            .index
            .find_fts_candidates(&["Remote".into()], 10)
            .unwrap()
            .len()
            == 1
    );
}

#[test]
fn native_directory_delete_removes_clean_tabs_and_index_but_keeps_dirty_buffer() {
    let mut f = Fixture::new();
    let dirty = f.root.join("folder/note.md");
    let clean = f.root.join("folder/other.md");
    assert!(f.shell.open_file_with_mode(&clean, true));
    assert!(f.shell.open_file_with_mode(&dirty, true));
    f.shell.active_buffer_mut().unwrap().insert("retain me ");
    let id = f.shell.active_tab_id();
    let draft = f.shell.active_buffer().unwrap().text().to_owned();
    f.shell.toggle_favorite(&clean).unwrap();
    // Use the fixture files to simulate workspace deletion events.
    fs::remove_file(&dirty).unwrap();
    fs::remove_file(&clean).unwrap();
    fs::remove_dir(f.root.join("folder")).unwrap();
    f.until(|shell| {
        !shell.tabs().iter().any(|tab| {
            tab.path()
                .is_some_and(|path| same_native_path(path, &clean))
        })
    });
    assert_eq!(f.shell.active_tab_id(), id);
    assert_eq!(f.shell.active_buffer().unwrap().text(), draft);
    assert!(f.shell.favorite_paths().is_empty());
    assert!(!f
        .shell
        .recent_files()
        .iter()
        .any(|path| native_path_is_same_or_under(path, &f.root.join("folder"))));
    assert!(!f
        .shell
        .workspace()
        .unwrap()
        .index
        .list_indexed_files()
        .iter()
        .any(|file| mochi_core::paths::to_forward_slashes(&file.path).contains("/folder/")));
}

#[test]
fn ai_hints_and_native_echo_use_same_dispatcher_including_subdocuments() {
    let mut f = Fixture::new();
    let old = f.root.join("folder/note.md");
    let next = f.root.join("folder/agent-renamed.md");
    assert!(f.shell.open_file(&old));
    let id = f.shell.active_tab_id();
    fs::rename(&old, &next).unwrap();
    f.shell
        .reconcile_file_events(vec![WatchEvent::renamed(&old, &next, false)]);
    f.until(|shell| {
        shell
            .active()
            .and_then(OpenTab::path)
            .is_some_and(|path| same_native_path(path, &next))
    });
    assert_eq!(f.shell.active_tab_id(), id);
    let side = PathBuf::from(mochi_core::sub_documents::sidecar_path(
        &next.to_string_lossy(),
    ));
    fs::create_dir_all(&side).unwrap();
    let child = side.join("child.md");
    fs::write(&child, "# Subdocument\n").unwrap();
    f.shell
        .reconcile_file_events(vec![WatchEvent::new(WatchChangeType::Add, &child)]);
    f.until(|shell| {
        shell
            .workspace()
            .unwrap()
            .index
            .find_fts_candidates(&["Subdocument".into()], 10)
            .unwrap()
            .len()
            == 1
    });
    assert_eq!(f.shell.tabs().len(), 1);
}

#[test]
fn echoed_saved_content_does_not_clear_editor_undo() {
    let mut f = Fixture::new();
    let path = f.root.join("folder/note.md");
    assert!(f.shell.open_file(&path));
    let original = f.shell.active_buffer().unwrap().text().to_owned();
    let buffer = f.shell.active_buffer_mut().unwrap();
    buffer.insert("saved edit ");
    let saved = buffer.text().to_owned();
    fs::write(&path, &saved).unwrap();
    buffer.mark_saved();
    assert!(!f.shell.reload_written_file(&path));
    assert_eq!(f.shell.active_buffer().unwrap().text(), saved);
    f.shell.active_buffer_mut().unwrap().undo();
    assert_eq!(f.shell.active_buffer().unwrap().text(), original);
}

#[test]
fn fallback_dispatches_successive_moves_in_order_and_recovers_superseded_targets() {
    let mut f = Fixture::new();
    f.shell.workspace.as_mut().unwrap()._watcher.take();
    let old = f.root.join("folder/note.md");
    let middle = f.root.join("folder/middle.md");
    let final_path = f.root.join("folder/final.md");
    assert!(f.shell.open_file(&old));
    let id = f.shell.active_tab_id();
    fs::rename(&old, &middle).unwrap();
    fs::rename(&middle, &final_path).unwrap();
    // Both changes have already happened when the dispatcher sees the first
    // hint. The vanished intermediate target must not poison the retry queue.
    f.shell
        .reconcile_file_events(vec![WatchEvent::renamed(&old, &middle, false)]);
    f.shell
        .reconcile_file_events(vec![WatchEvent::renamed(&middle, &final_path, false)]);
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        f.shell.consume_file_events();
        let ui_ready = f
            .shell
            .active()
            .and_then(OpenTab::path)
            .is_some_and(|path| same_native_path(path, &final_path));
        let indexed = f.shell.workspace().unwrap().index.list_indexed_files();
        if ui_ready && indexed.iter().any(|file| file.path.ends_with("final.md")) {
            assert!(!indexed
                .iter()
                .any(|file| file.path.ends_with("note.md") || file.path.ends_with("middle.md")));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "fallback did not reach the final path"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(f.shell.active_tab_id(), id);
}

#[test]
fn rapid_native_rename_chain_preserves_the_original_tab() {
    let mut f = Fixture::new();
    let old = f.root.join("folder/note.md");
    let middle = f.root.join("folder/intermediate.md");
    let final_path = f.root.join("folder/final.md");
    assert!(f.shell.open_file(&old));
    let id = f.shell.active_tab_id();
    fs::rename(&old, &middle).unwrap();
    fs::rename(&middle, &final_path).unwrap();
    f.until(|shell| {
        shell
            .active()
            .and_then(OpenTab::path)
            .is_some_and(|path| same_native_path(path, &final_path))
    });
    assert_eq!(f.shell.active_tab_id(), id);
    assert_eq!(f.shell.tabs().len(), 1);
}

#[cfg(windows)]
#[test]
fn failed_index_batch_is_retained_and_retried_with_the_next_native_event() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut f = Fixture::new();
    let old = f.root.join("folder/note.md");
    let next = f.root.join("folder/locked-renamed.md");
    assert!(f.shell.open_file(&old));
    fs::rename(&old, &next).unwrap();
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&next)
        .unwrap();
    f.shell
        .reconcile_file_events(vec![WatchEvent::renamed(&old, &next, false)]);
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let outcome = f.shell.consume_file_events();
        if !outcome.index_errors.is_empty() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "expected a visible index error for the locked target"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(
        f.shell
            .workspace()
            .unwrap()
            .index
            .list_indexed_files()
            .iter()
            .any(|file| mochi_core::paths::to_forward_slashes(&file.path)
                .ends_with("/folder/note.md"))
    );
    drop(locked);
    fs::write(f.root.join("retry-trigger.md"), "# retry\n").unwrap();
    f.until(|shell| {
        shell
            .workspace()
            .unwrap()
            .index
            .list_indexed_files()
            .iter()
            .any(|file| {
                mochi_core::paths::to_forward_slashes(&file.path)
                    .ends_with("/folder/locked-renamed.md")
            })
    });
    assert!(
        !f.shell
            .workspace()
            .unwrap()
            .index
            .list_indexed_files()
            .iter()
            .any(|file| mochi_core::paths::to_forward_slashes(&file.path)
                .ends_with("/folder/note.md"))
    );
}

#[test]
fn dispatcher_drop_waits_for_inflight_callback_and_releases_index_with_sender_clones() {
    let directory = tempfile::tempdir().unwrap();
    let index = Arc::new(MetadataIndexService::new(directory.path()));
    index.open().unwrap();
    let index_weak = Arc::downgrade(&index);
    let (entered, entered_rx) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let notify = Arc::new(move || {
        entered.send(()).unwrap();
        release_rx.lock().unwrap().recv().unwrap();
    });
    let dispatcher = start_dispatcher(index, Queue::default(), notify).unwrap();
    let sender = dispatcher.sender();
    sender.send(Vec::new()).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    let (closing, closing_rx) = std::sync::mpsc::channel();
    let (closed, closed_rx) = std::sync::mpsc::channel();
    let owner = std::thread::spawn(move || {
        closing.send(()).unwrap();
        drop(dispatcher);
        closed.send(()).unwrap();
    });
    closing_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    let wait_result = closed_rx.recv_timeout(Duration::from_millis(50));
    let index_was_owned = index_weak.upgrade().is_some();
    // Release the blocked callback before asserting, including a failing case.
    release.send(()).unwrap();
    closed_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    owner.join().unwrap();
    assert!(matches!(
        wait_result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));
    assert!(index_was_owned);
    assert!(index_weak.upgrade().is_none());
    assert!(sender.send(Vec::new()).is_err());
}

#[test]
fn workspace_drop_closes_index_held_by_a_stale_background_task() {
    let directory = tempfile::tempdir().unwrap();
    let mut shell = Shell::new();
    shell.attach_test_workspace(directory.path()).unwrap();
    let index = Arc::clone(&shell.workspace().unwrap().index);
    assert!(index.quick_open_files().is_ok());
    drop(shell);
    assert!(
        index.quick_open_files().is_err(),
        "closed workspace index is still usable"
    );
    directory
        .close()
        .expect("closed workspace still has open database handles");
}

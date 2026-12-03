use super::*;
use mochi_core::recovery::RecoverySettings;

fn fixture(tag: &str) -> (TempWs, Shell, PathBuf) {
    crate::ui::settings_values::reset();
    let (ws, mut shell) = opened(&format!("recovery-{tag}"));
    let path = ws.path.join("note.mc");
    fs::write(&path, "initial").unwrap();
    let git = shell.git().unwrap();
    git.stop_auto_commit();
    let mut settings = git.settings();
    settings.version_history_enabled = false;
    git.set_settings(settings);
    assert!(shell.open_file(&path));
    (ws, shell, path)
}

fn edit(shell: &mut Shell, text: &str) {
    let buffer = shell.active_buffer_mut().unwrap();
    let len = buffer.text().len();
    buffer.replace_range(0..len, text);
}

fn contents(shell: &Shell, path: &Path) -> Vec<String> {
    let store = shell.recovery().unwrap();
    store
        .history(path, 100)
        .unwrap()
        .into_iter()
        .map(|s| store.read_text(s.id).unwrap())
        .collect()
}

#[test]
fn recovery_records_every_small_save_with_git_disabled_and_survives_reopen() {
    let (_ws, mut shell, path) = fixture("save");
    for text in ["first", "second", "third"] {
        edit(&mut shell, text);
        assert!(shell.save_active());
    }
    assert_eq!(
        contents(&shell, &path),
        ["third", "second", "first", "initial"]
    );
    assert!(shell.save_active());
    assert_eq!(contents(&shell, &path).len(), 4);
    let root = shell.workspace().unwrap().root.clone();
    drop(shell);
    let reopened = mochi_core::recovery::RecoveryService::new(root).unwrap();
    assert_eq!(reopened.history(&path, 100).unwrap().len(), 4);
}

#[test]
fn recovery_keeps_unsaved_text_on_disk_conflict_without_clearing_dirty() {
    let (_ws, mut shell, path) = fixture("conflict");
    edit(&mut shell, "local unsaved");
    fs::write(&path, "external edit").unwrap();
    assert!(!shell.save_active());
    assert!(shell.active().unwrap().dirty());
    assert_eq!(fs::read_to_string(&path).unwrap(), "external edit");
    assert_eq!(
        contents(&shell, &path),
        ["local unsaved", "external edit", "initial"]
    );
    assert!(shell.status().contains("磁盘文件已变化"));
    for _ in 0..12 {
        assert!(!shell.save_active());
    }
    assert_eq!(
        contents(&shell, &path),
        ["local unsaved", "external edit", "initial"],
        "repeated conflicts must not churn identical snapshots and evict useful history"
    );
}

#[test]
fn recovery_restore_backs_up_disk_and_dirty_buffer_even_when_snapshots_disabled() {
    let (_ws, mut shell, path) = fixture("restore");
    let service = shell.recovery().unwrap();
    let original = service.history(&path, 1).unwrap()[0].id;
    edit(&mut shell, "unsaved work");
    fs::write(&path, "external version").unwrap();
    service
        .set_settings(RecoverySettings {
            enabled: false,
            ..service.settings()
        })
        .unwrap();
    shell.restore_recovery_snapshot(&path, original).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "initial");
    assert_eq!(shell.active().unwrap().buffer().unwrap().text(), "initial");
    assert!(!shell.active().unwrap().dirty());
    let all = contents(&shell, &path);
    assert!(all.contains(&"external version".into()));
    assert!(all.contains(&"unsaved work".into()));
}

#[test]
fn recovery_restore_rejects_wrong_file_and_unbackable_current_content() {
    let (_ws, mut shell, path) = fixture("reject");
    let service = shell.recovery().unwrap();
    let id = service.history(&path, 1).unwrap()[0].id;
    let other = path.with_file_name("other.mc");
    fs::write(&other, "other content").unwrap();
    assert!(shell.restore_recovery_snapshot(&other, id).is_err());
    assert_eq!(fs::read_to_string(&other).unwrap(), "other content");
    edit(&mut shell, "valuable unsaved content");
    service
        .set_settings(RecoverySettings {
            max_file_size_bytes: 8,
            ..service.settings()
        })
        .unwrap();
    assert!(shell.restore_recovery_snapshot(&path, id).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "initial");
    assert!(shell.active().unwrap().dirty());
}

#[test]
fn recovery_periodic_capture_does_not_save_and_respects_interval() {
    let (_ws, mut shell, path) = fixture("periodic");
    let service = shell.recovery().unwrap();
    service
        .set_settings(RecoverySettings {
            interval_seconds: 0,
            ..service.settings()
        })
        .unwrap();
    edit(&mut shell, "periodic text");
    assert_eq!(shell.capture_periodic_recovery(), 1);
    assert_eq!(fs::read_to_string(&path).unwrap(), "initial");
    service
        .set_settings(RecoverySettings {
            interval_seconds: 600,
            ..service.settings()
        })
        .unwrap();
    edit(&mut shell, "later text");
    assert_eq!(shell.capture_periodic_recovery(), 0);
    assert!(shell.save_active());
    assert_eq!(contents(&shell, &path)[0], "later text");
}

#[test]
fn recovery_follows_renamed_notes_and_small_notes_ignore_large_file_limit() {
    let (_ws, mut shell, path) = fixture("rename");
    let next = path.with_file_name("renamed.mc");
    shell.move_path(&path, &next).unwrap();
    assert_eq!(contents(&shell, &next), ["initial"]);
    assert!(contents(&shell, &path).is_empty());
    let service = shell.recovery().unwrap();
    service
        .set_settings(RecoverySettings {
            max_file_size_bytes: 32,
            ..service.settings()
        })
        .unwrap();
    edit(&mut shell, &"x".repeat(64));
    assert!(shell.save_active());
    assert_eq!(fs::metadata(&next).unwrap().len(), 64);
    edit(&mut shell, "small again");
    assert!(shell.save_active());
    assert_eq!(contents(&shell, &next)[0], "small again");
}

#[test]
fn recovery_flushes_pending_git_before_workspace_switch() {
    let (_ws, mut shell, path) = fixture("flush");
    let git = shell.git().unwrap();
    git.set_settings(mochi_core::git::GitSettings {
        max_file_size_bytes: 32,
        ..mochi_core::git::GitSettings::default()
    });
    edit(&mut shell, "save before switch");
    assert!(shell.save_active());
    let oversized = path.with_file_name("large.md");
    fs::write(&oversized, "x".repeat(64)).unwrap();
    git.mark_write(oversized);
    let next = TempWs::new("recovery-next-workspace");
    shell.open_workspace(&next.path, || {}).unwrap();
    assert!(shell.status().contains("上个工作区"));
    assert!(shell.status().contains("large.md"));
    let history = git
        .get_history_filtered(10, Some(&path.to_string_lossy()), None)
        .unwrap();
    assert!(!history.is_empty());
    assert_eq!(
        git.file_at_commit(&history[0].oid, &path.to_string_lossy())
            .unwrap(),
        "save before switch"
    );
    drop(shell); // Release the new workspace's SQLite/watcher handles before its fixture.
}

#[test]
fn recovery_workspace_switch_keeps_git_commit_failure_visible() {
    let (ws, mut shell, _path) = fixture("flush-failed");
    let git = shell.git().unwrap();
    git.set_settings(mochi_core::git::GitSettings::default());
    edit(&mut shell, "save before blocked commit");
    assert!(shell.save_active());
    fs::write(ws.path.join(".mochi/git/index.lock"), "test-owned lock").unwrap();
    let next = TempWs::new("recovery-next-after-git-error");
    shell.open_workspace(&next.path, || {}).unwrap();
    assert!(shell.status().contains("上个工作区"));
    assert!(shell.status().contains("Git 历史提交失败"));
    drop(shell);
}

#[test]
fn recovery_database_failure_is_visible_but_does_not_block_file_saving() {
    let ws = TempWs::new("recovery-unavailable");
    fs::create_dir_all(ws.path.join(".mochi/recovery.sqlite3")).unwrap();
    let mut shell = Shell::new();
    shell.open_workspace(&ws.path, || {}).unwrap();
    let path = ws.path.join("note.mc");
    fs::write(&path, "original").unwrap();
    assert!(shell.open_file(&path));
    edit(&mut shell, "saved despite unavailable snapshots");
    assert!(shell.save_active());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "saved despite unavailable snapshots"
    );
    assert!(!shell.recovery_error().is_empty());
    assert!(shell.recovery().is_none());
}

#[test]
fn recovery_still_opens_and_saves_when_git_cannot_initialize() {
    let ws = TempWs::new("recovery-broken-git");
    ws.write(".mochi/git", "this path blocks Git initialization");
    let mut shell = Shell::new();
    shell.open_workspace(&ws.path, || {}).unwrap();
    let path = ws.path.join("note.mc");
    fs::write(&path, "before").unwrap();
    assert!(shell.open_file(&path));
    edit(&mut shell, "after");
    assert!(shell.save_active());
    assert_eq!(contents(&shell, &path), ["after", "before"]);
    assert!(shell.git().unwrap().last_error().is_some());
}

#[test]
fn recovery_git_restore_keeps_unsaved_buffer_as_an_independent_backup() {
    let (_ws, mut shell, path) = fixture("git-restore");
    let git = shell.git().unwrap();
    git.set_settings(mochi_core::git::GitSettings::default());
    git.mark_write(path.clone());
    let oid = git.commit("baseline", "manual").unwrap().unwrap();
    edit(&mut shell, "unsaved before Git restore");
    shell.restore_git_version(&path, &oid).unwrap();
    assert_eq!(shell.active().unwrap().buffer().unwrap().text(), "initial");
    assert!(contents(&shell, &path).contains(&"unsaved before Git restore".into()));
}

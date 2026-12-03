use super::*;
use anyhow::ensure;
use mochi_core::time_machine::TimelineSource;

impl App {
    fn settle_recovery_history(&mut self) -> anyhow::Result<()> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while self.panels.version.loading && std::time::Instant::now() < deadline {
            self.take_version_history_result();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        ensure!(!self.panels.version.loading, "history did not load");
        ensure!(
            self.panels.version.visible_error().is_empty(),
            "history load error: {}",
            self.panels.version.visible_error()
        );
        Ok(())
    }
}

#[test]
fn recovery_history_rejects_results_for_another_file_or_scope() {
    let settings = crate::test_support::SettingsFixture::new();
    let mut app = App::with_settings(settings.service()).unwrap();
    let current = PathBuf::from("current.mc");
    app.panels.version.source = Some(current.clone());
    app.panels.version.workspace_scope = false;
    app.panels.version.generation = 7;

    for (generation, source, workspace_scope) in [
        (6, Some(current.clone()), false),
        (7, Some(PathBuf::from("previous.mc")), false),
        (7, Some(current.clone()), true),
    ] {
        let (tx, rx) = channel();
        app.panels.version_rx = Some(rx);
        tx.send(version::LoadResult {
            generation,
            source,
            workspace_scope,
            result: Err("stale result must not replace current state".into()),
            recovery_enabled: false,
            git_enabled: false,
            recovery_error: "stale status".into(),
            git_error: "stale git".into(),
            recovery_max_file_size_bytes: 1,
            git_max_file_size_bytes: 1,
        })
        .unwrap();
        app.take_version_history_result();
        assert!(app.panels.version.error.is_empty());
        assert!(app.panels.version.recovery_error.is_empty());
        assert!(app.panels.version.git_error.is_empty());
        assert_eq!(app.panels.version.source, Some(current.clone()));
        assert!(app.panels.version.recovery_enabled);
    }
}

#[test]
fn time_machine_merges_four_sources_diffs_natively_and_restores_deleted_file() {
    let ws_root_dir = tempfile::tempdir().unwrap();
    let ws_root = ws_root_dir.path().to_path_buf();
    let settings = crate::test_support::SettingsFixture::new();
    let mut app = App::with_settings(settings.service()).unwrap();
    app.open_workspace(HWND::default(), ws_root.clone(), false)
        .unwrap();

    let note = ws_root.join("架构方案.mc");
    let v1 = "# 架构方案\n\n第一版草稿。\n";
    std::fs::write(&note, v1).unwrap();
    assert!(app.shell.open_file(&note));

    // 1. Git commit
    if let Some(git) = app.shell.git() {
        git.mark_write(note.clone());
        let _ = git.commit("manual: 初版架构", "manual").unwrap();
    }

    // 2. AI Backup
    mochi_core::document_backup::DocumentBackupService::new(&ws_root)
        .unwrap()
        .backup(&note, v1)
        .unwrap();

    // 3. Recovery snapshot (via save)
    let v2 = "# 架构方案\n\n第二版定稿。\n";
    let buf = app.shell.active_buffer_mut().unwrap();
    let len = buf.text().len();
    buf.replace_range(0..len, v2);
    assert!(app.shell.save_active());

    // 4. Trash / Deleted file
    let deleted_note = ws_root.join("灵感速记.mc");
    let deleted_body = "# 灵感速记\n\n被误删的重要段落。\n";
    std::fs::write(&deleted_note, deleted_body).unwrap();
    let archived =
        mochi_core::time_machine::archive_to_workspace_trash(&ws_root, &deleted_note).unwrap();
    assert!(archived.is_some());
    std::fs::remove_file(&deleted_note).unwrap();
    assert!(!deleted_note.exists());

    app.panels.version.workspace_scope = true;
    app.load_version_history(Some(note.clone()));
    app.settle_recovery_history().unwrap();

    let sources: std::collections::HashSet<TimelineSource> = app
        .panels
        .version
        .entries
        .iter()
        .map(|e| e.source)
        .collect();
    assert!(sources.contains(&TimelineSource::Recovery));
    assert!(sources.contains(&TimelineSource::Git));
    assert!(sources.contains(&TimelineSource::AiBackup));
    assert!(sources.contains(&TimelineSource::ConflictTrash));

    let trash_idx = app
        .panels
        .version
        .entries
        .iter()
        .position(|e| e.source == TimelineSource::ConflictTrash)
        .unwrap();

    app.open_time_machine_diff(trash_idx, false);
    assert!(app.has_time_machine_diff());
    assert!(!ws_root.join(".mochi/history-previews").exists());

    let trash_entry = app.panels.version.entries[trash_idx].clone();
    app.restore_time_machine_entry(trash_entry.target_path, trash_entry.locator);
    assert!(app.panels.version.error.is_empty());
    assert!(!app.has_time_machine_diff());
    assert_eq!(
        std::fs::read_to_string(&deleted_note).unwrap(),
        deleted_body
    );
    drop(app);
}

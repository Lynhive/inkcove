use super::*;
use std::sync::{Arc, Barrier};

struct TestWorkspace(crate::test_support::TempWorkspace);

impl TestWorkspace {
    fn new() -> Self {
        Self(crate::test_support::TempWorkspace::new("mochi-recovery-"))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

fn capture(
    service: &RecoveryService,
    path: &str,
    text: &str,
    reason: RecoveryReason,
) -> Option<RecoverySnapshot> {
    service
        .capture(path, text, reason)
        .expect("capture recovery text")
}

fn blob_count(service: &RecoveryService) -> i64 {
    service
        .connection()
        .expect("lock recovery database")
        .query_row("SELECT COUNT(*) FROM recovery_blobs", [], |row| row.get(0))
        .expect("count recovery blobs")
}

#[test]
fn identical_text_is_deduplicated_and_blobs_are_shared() {
    let workspace = TestWorkspace::new();
    let service = RecoveryService::new(workspace.path()).expect("open recovery store");

    let first = capture(
        &service,
        "notes/a.md",
        "same text",
        RecoveryReason::BeforeSave,
    )
    .expect("first snapshot");
    assert!(capture(
        &service,
        "notes/a.md",
        "same text",
        RecoveryReason::SaveFailed
    )
    .is_none());
    let other_file = capture(
        &service,
        "notes/b.md",
        "same text",
        RecoveryReason::BeforeSave,
    )
    .expect("snapshot for second file");

    assert_eq!(first.content_hash, other_file.content_hash);
    assert_eq!(blob_count(&service), 1);
    assert_eq!(service.history("notes/a.md", 10).unwrap().len(), 1);
    assert_eq!(service.read_text(first.id).unwrap(), "same text");
}

#[test]
fn periodic_interval_skips_but_forced_save_snapshot_does_not() {
    let workspace = TestWorkspace::new();
    let service = RecoveryService::new(workspace.path()).expect("open recovery store");
    service
        .set_settings(RecoverySettings {
            interval_seconds: 3_600,
            ..RecoverySettings::default()
        })
        .unwrap();

    assert!(capture(&service, "note.md", "one", RecoveryReason::Periodic).is_some());
    assert!(capture(&service, "note.md", "two", RecoveryReason::Periodic).is_none());
    assert!(capture(&service, "note.md", "two", RecoveryReason::BeforeSave).is_some());
    assert_eq!(service.history("note.md", 10).unwrap().len(), 2);
}

#[test]
fn snapshots_and_settings_survive_reopening_the_service() {
    let workspace = TestWorkspace::new();
    let first_id;
    {
        let service = RecoveryService::new(workspace.path()).expect("open recovery store");
        let snapshot = capture(&service, "note.md", "saved", RecoveryReason::Baseline)
            .expect("baseline snapshot");
        first_id = snapshot.id;
        service
            .set_settings(RecoverySettings {
                enabled: false,
                max_file_size_bytes: 0,
                ..RecoverySettings::default()
            })
            .unwrap();
    }

    let reopened = RecoveryService::new(workspace.path()).expect("reopen recovery store");
    assert!(!reopened.settings().enabled);
    assert_eq!(reopened.read_text(first_id).unwrap(), "saved");
    assert!(capture(&reopened, "note.md", "manual", RecoveryReason::Manual).is_none());
    assert!(capture(
        &reopened,
        "note.md",
        "before restore",
        RecoveryReason::BeforeRestore
    )
    .is_some());
}

#[test]
fn before_restore_capture_remains_available_when_recovery_is_disabled() {
    let workspace = TestWorkspace::new();
    let service = RecoveryService::new(workspace.path()).expect("open recovery store");
    service
        .set_settings(RecoverySettings {
            enabled: false,
            max_file_size_bytes: 0,
            ..RecoverySettings::default()
        })
        .unwrap();

    let snapshot = capture(
        &service,
        "note.md",
        "current before restore",
        RecoveryReason::BeforeRestore,
    )
    .expect("restore must keep its safety backup");
    assert_eq!(
        service.read_text(snapshot.id).unwrap(),
        "current before restore"
    );
}

#[test]
fn retention_keeps_the_latest_snapshot_and_collects_unreferenced_blobs() {
    let workspace = TestWorkspace::new();
    let service = RecoveryService::new(workspace.path()).expect("open recovery store");
    service
        .set_settings(RecoverySettings {
            max_snapshots_per_file: 2,
            ..RecoverySettings::default()
        })
        .unwrap();
    for version in 0..5 {
        capture(
            &service,
            "note.md",
            &format!("version {version}"),
            RecoveryReason::BeforeSave,
        );
    }

    let history = service.history("note.md", 20).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(service.read_text(history[0].id).unwrap(), "version 4");
    assert_eq!(blob_count(&service), 2);
}

#[test]
fn size_limit_uses_utf8_bytes_and_zero_means_unlimited() {
    let workspace = TestWorkspace::new();
    let service = RecoveryService::new(workspace.path()).expect("open recovery store");
    service
        .set_settings(RecoverySettings {
            max_file_size_bytes: 3,
            ..RecoverySettings::default()
        })
        .unwrap();

    assert!(capture(&service, "note.md", "four", RecoveryReason::Manual).is_none());
    assert!(capture(&service, "note.md", "éé", RecoveryReason::Manual).is_none());
    assert!(capture(&service, "note.md", "abc", RecoveryReason::Manual).is_some());
    service
        .set_settings(RecoverySettings {
            max_file_size_bytes: 0,
            ..RecoverySettings::default()
        })
        .unwrap();
    assert!(capture(&service, "note.md", "larger text", RecoveryReason::Manual).is_some());
}

#[test]
fn different_texts_at_adjacent_milliseconds_remain_distinct() {
    let workspace = TestWorkspace::new();
    let service = RecoveryService::new(workspace.path()).expect("open recovery store");
    let first =
        capture(&service, "note.md", "first", RecoveryReason::BeforeSave).expect("first snapshot");
    let second = capture(&service, "note.md", "second", RecoveryReason::BeforeSave)
        .expect("second snapshot");
    {
        let connection = service.connection().unwrap();
        connection
            .execute(
                "UPDATE recovery_snapshots SET timestamp_ms = 1000 WHERE id = ?1",
                [first.id],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE recovery_snapshots SET timestamp_ms = 1001 WHERE id = ?1",
                [second.id],
            )
            .unwrap();
    }

    let history = service.history("note.md", 10).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].timestamp_ms, 1001);
    assert_eq!(history[1].timestamp_ms, 1000);
    assert_eq!(service.read_text(history[0].id).unwrap(), "second");
    assert_eq!(service.read_text(history[1].id).unwrap(), "first");
}

#[test]
fn directory_remap_updates_descendant_history_and_snapshot_paths() {
    let workspace = TestWorkspace::new();
    let service = RecoveryService::new(workspace.path()).expect("open recovery store");
    let snapshot = capture(
        &service,
        "folder/nested/note.md",
        "text",
        RecoveryReason::Baseline,
    )
    .expect("baseline snapshot");

    service.remap_path("folder", "renamed").unwrap();

    assert!(service
        .history("folder/nested/note.md", 10)
        .unwrap()
        .is_empty());
    let history = service.history("renamed/nested/note.md", 10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, snapshot.id);
    assert_eq!(history[0].path, "renamed/nested/note.md");
    assert_eq!(
        service.snapshot(snapshot.id).unwrap().unwrap().path,
        "renamed/nested/note.md"
    );
    assert!(service
        .snapshot_matches_path(snapshot.id, "renamed/nested/note.md")
        .unwrap());
    assert!(!service
        .snapshot_matches_path(snapshot.id, "other.md")
        .unwrap());
}

#[test]
fn expired_history_is_removed_but_the_latest_snapshot_is_kept() {
    let workspace = TestWorkspace::new();
    let service = RecoveryService::new(workspace.path()).expect("open recovery store");
    let first = capture(&service, "note.md", "old", RecoveryReason::BeforeSave).unwrap();
    let latest = capture(&service, "note.md", "new", RecoveryReason::BeforeSave).unwrap();
    {
        let connection = service.connection().unwrap();
        connection
            .execute(
                "UPDATE recovery_snapshots SET timestamp_ms = 1 WHERE id = ?1",
                [first.id],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE recovery_snapshots SET timestamp_ms = 2 WHERE id = ?1",
                [latest.id],
            )
            .unwrap();
    }

    let report = service.cleanup().unwrap();
    let history = service.history("note.md", 10).unwrap();
    assert_eq!(report.expired_removed, 1);
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, latest.id);
    assert_eq!(blob_count(&service), 1);
}

#[test]
fn physical_rename_and_delete_preserve_snapshot_identity() {
    let workspace = TestWorkspace::new();
    let old_directory = workspace.path().join("original");
    let new_directory = workspace.path().join("renamed");
    fs::create_dir_all(&old_directory).unwrap();
    let old_path = old_directory.join("note.md");
    fs::write(&old_path, "before rename").unwrap();
    let service = RecoveryService::new(workspace.path()).unwrap();
    let snapshot = service
        .capture(&old_path, "before rename", RecoveryReason::Baseline)
        .unwrap()
        .unwrap();
    fs::rename(&old_directory, &new_directory).unwrap();
    service.remap_path(&old_directory, &new_directory).unwrap();
    let new_path = new_directory.join("note.md");
    assert!(service.history(&old_path, 10).unwrap().is_empty());
    assert_eq!(service.history(&new_path, 10).unwrap()[0].id, snapshot.id);
    assert!(service
        .snapshot_matches_path(snapshot.id, &new_path)
        .unwrap());
    fs::remove_file(&new_path).unwrap();
    assert_eq!(service.history(&new_path, 10).unwrap()[0].id, snapshot.id);
    assert!(service
        .snapshot_matches_path(snapshot.id, &new_path)
        .unwrap());
}

#[cfg(windows)]
#[test]
fn case_only_rename_updates_snapshot_display_without_changing_history_identity() {
    let workspace = TestWorkspace::new();
    let old_directory = workspace.path().join("Notes");
    let new_directory = workspace.path().join("notes");
    fs::create_dir_all(&new_directory).unwrap();
    let new_path = new_directory.join("note.md");
    fs::write(&new_path, "saved text").unwrap();
    let service = RecoveryService::new(workspace.path()).unwrap();
    let snapshot = service
        .capture(&new_path, "saved text", RecoveryReason::Baseline)
        .unwrap()
        .unwrap();
    service
        .connection()
        .unwrap()
        .execute(
            "UPDATE recovery_snapshots SET path = ?1 WHERE id = ?2",
            params!["Notes/note.md", snapshot.id],
        )
        .unwrap();

    service.remap_path(&old_directory, &new_directory).unwrap();

    let history = service.history(&new_path, 10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, snapshot.id);
    assert_eq!(history[0].path, "notes/note.md");
    assert_eq!(service.read_text(snapshot.id).unwrap(), "saved text");
    assert_eq!(
        service.snapshot(snapshot.id).unwrap().unwrap().path,
        "notes/note.md"
    );
    let path_key: String = service
        .connection()
        .unwrap()
        .query_row(
            "SELECT path_key FROM recovery_snapshots WHERE id = ?1",
            [snapshot.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        path_key,
        path_identity(workspace.path(), &new_path).unwrap().key
    );
}

#[test]
fn corrupted_latest_blob_cannot_pass_before_restore_deduplication() {
    let workspace = TestWorkspace::new();
    let service = RecoveryService::new(workspace.path()).expect("open recovery store");
    let snapshot = capture(&service, "note.md", "recover me", RecoveryReason::Manual).unwrap();
    service
        .connection()
        .unwrap()
        .execute(
            "UPDATE recovery_blobs SET compressed = x'010203' WHERE content_hash = ?1",
            [&snapshot.content_hash],
        )
        .unwrap();

    assert!(service.read_text(snapshot.id).is_err());
    assert!(service
        .capture("note.md", "recover me", RecoveryReason::BeforeRestore)
        .is_err());
}

#[test]
fn expired_duplicates_are_protected_before_restore_or_overwrite() {
    for reason in [RecoveryReason::BeforeRestore, RecoveryReason::BeforeSave] {
        let workspace = TestWorkspace::new();
        let service = RecoveryService::new(workspace.path()).unwrap();
        service
            .set_settings(RecoverySettings {
                max_snapshots_per_file: 3,
                ..RecoverySettings::default()
            })
            .unwrap();
        let old = capture(&service, "note.md", "disk", RecoveryReason::Baseline).unwrap();
        service
            .connection()
            .unwrap()
            .execute(
                "UPDATE recovery_snapshots SET timestamp_ms = 1 WHERE id = ?1",
                [old.id],
            )
            .unwrap();
        let safety = capture(&service, "note.md", "disk", reason).expect("fresh safety record");
        if reason == RecoveryReason::BeforeRestore {
            capture(
                &service,
                "note.md",
                "unsaved",
                RecoveryReason::BeforeRestore,
            )
            .unwrap();
        }
        capture(
            &service,
            "note.md",
            "replacement",
            RecoveryReason::AfterSave,
        )
        .unwrap();
        assert_eq!(service.read_text(safety.id).unwrap(), "disk");
        let texts: Vec<_> = service
            .history("note.md", 10)
            .unwrap()
            .into_iter()
            .map(|snapshot| service.read_text(snapshot.id).unwrap())
            .collect();
        assert!(texts.iter().any(|s| s == "disk"));
        assert!(texts.iter().any(|s| s == "replacement"));
        if reason == RecoveryReason::BeforeRestore {
            assert!(texts.iter().any(|s| s == "unsaved"));
        }
    }
}

#[test]
fn separate_service_connections_serialize_concurrent_writes() {
    let workspace = TestWorkspace::new();
    let first_service = RecoveryService::new(workspace.path()).expect("open first recovery store");
    let second_service =
        RecoveryService::new(workspace.path()).expect("open second recovery store");
    let barrier = Arc::new(Barrier::new(2));
    let first_barrier = Arc::clone(&barrier);
    let second_barrier = Arc::clone(&barrier);

    let first = std::thread::spawn(move || {
        first_barrier.wait();
        first_service.capture("note.md", "same text", RecoveryReason::BeforeSave)
    });
    let second = std::thread::spawn(move || {
        second_barrier.wait();
        second_service.capture("note.md", "same text", RecoveryReason::BeforeSave)
    });

    let first_result = first.join().expect("first writer thread").unwrap();
    let second_result = second.join().expect("second writer thread").unwrap();
    assert_ne!(first_result.is_some(), second_result.is_some());

    let reopened = RecoveryService::new(workspace.path()).expect("reopen recovery store");
    assert_eq!(reopened.history("note.md", 10).unwrap().len(), 1);
    assert_eq!(
        reopened
            .read_text(reopened.history("note.md", 1).unwrap()[0].id)
            .unwrap(),
        "same text"
    );
}

#[test]
fn capture_reads_enabled_setting_persisted_by_another_service() {
    let workspace = TestWorkspace::new();
    let settings_service = RecoveryService::new(workspace.path()).expect("open settings service");
    let capture_service = RecoveryService::new(workspace.path()).expect("open capture service");

    settings_service
        .set_settings(RecoverySettings {
            enabled: false,
            ..RecoverySettings::default()
        })
        .unwrap();

    assert!(capture_service
        .capture("note.md", "normal snapshot", RecoveryReason::Manual)
        .unwrap()
        .is_none());
    assert!(capture_service
        .capture("note.md", "restore safety", RecoveryReason::BeforeRestore)
        .unwrap()
        .is_some());
    assert!(!capture_service.settings().enabled);
}

#[test]
fn capture_reads_size_limit_persisted_by_another_service() {
    let workspace = TestWorkspace::new();
    let settings_service = RecoveryService::new(workspace.path()).expect("open settings service");
    let capture_service = RecoveryService::new(workspace.path()).expect("open capture service");

    settings_service
        .set_settings(RecoverySettings {
            max_file_size_bytes: 4,
            ..RecoverySettings::default()
        })
        .unwrap();

    assert!(capture_service
        .capture("note.md", "oversized", RecoveryReason::Manual)
        .unwrap()
        .is_none());
    assert!(capture_service
        .capture("note.md", "oversized", RecoveryReason::BeforeRestore)
        .is_err());
    assert!(capture_service
        .capture("note.md", "tiny", RecoveryReason::Manual)
        .unwrap()
        .is_some());
    assert_eq!(capture_service.settings().max_file_size_bytes, 4);
}

#[test]
fn damaged_database_is_reported_and_left_untouched() {
    let workspace = TestWorkspace::new();
    let database_directory = workspace.path().join(DATABASE_DIRECTORY);
    fs::create_dir_all(&database_directory).unwrap();
    let database_path = database_directory.join(DATABASE_FILE);
    let original = b"not a sqlite database";
    fs::write(&database_path, original).unwrap();

    assert!(RecoveryService::new(workspace.path()).is_err());
    assert_eq!(fs::read(database_path).unwrap().as_slice(), original);
}

#[test]
fn relative_traversal_is_rejected_and_absolute_external_paths_keep_a_separate_identity() {
    let workspace = TestWorkspace::new();
    let service = RecoveryService::new(workspace.path()).expect("open recovery store");
    assert!(service
        .capture("../outside.md", "unsafe", RecoveryReason::Manual)
        .is_err());

    let external = workspace.path().parent().unwrap().join("mapped-note.md");
    let external_snapshot = capture(
        &service,
        external.to_str().unwrap(),
        "external",
        RecoveryReason::Manual,
    )
    .unwrap();
    assert!(Path::new(&external_snapshot.path).is_absolute());
    assert!(service.history("mapped-note.md", 10).unwrap().is_empty());
    assert_eq!(service.read_text(external_snapshot.id).unwrap(), "external");
}

#[cfg(windows)]
#[test]
fn windows_path_identity_ignores_case_and_slash_style() {
    let workspace = TestWorkspace::new();
    let external = workspace
        .path()
        .parent()
        .unwrap()
        .join("mapped")
        .join("Note.md");
    let first = path_identity(workspace.path(), &external).unwrap();
    let variant = external.to_string_lossy().replace('/', "\\").to_uppercase();
    let second = path_identity(workspace.path(), Path::new(&variant)).unwrap();
    assert_eq!(first.key, second.key);
}

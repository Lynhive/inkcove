use super::*;

fn fixture_root(label: &str) -> crate::test_support::TempWorkspace {
    crate::test_support::TempWorkspace::new(label)
}

fn hint(event: WatchEvent) -> RawMessage {
    RawMessage::hints(vec![event])
}

fn native_rename(root: &Path, from: &Path, to: &Path) -> RawMessage {
    RawMessage::notify(
        root,
        Ok(
            Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
                .add_path(from.to_path_buf())
                .add_path(to.to_path_buf()),
        ),
    )
    .expect("visible native rename should be queued")
}

fn setup(root: &Path) -> Reconciler {
    let mut reconciler = Reconciler::new(root.to_path_buf());
    reconciler.initialize().unwrap();
    reconciler
}

#[test]
fn file_move_is_one_rename_with_both_paths() {
    let root = fixture_root("file-rename");
    let old = root.join("old.md");
    let new = root.join("new.md");
    fs::write(&old, "body").unwrap();
    let mut reconciler = setup(&root);
    fs::rename(&old, &new).unwrap();

    let changes = reconciler.reconcile(vec![hint(WatchEvent::renamed(&old, &new, false))]);
    assert_eq!(changes, vec![WatchEvent::renamed(&old, &new, false)]);
}

#[test]
fn create_then_delete_hints_do_not_publish_a_phantom_file() {
    let root = fixture_root("ephemeral-tool-file");
    let file = root.join("ephemeral.md");
    let mut reconciler = setup(&root);
    fs::write(&file, "temporary content").unwrap();
    fs::remove_file(&file).unwrap();
    let changes = reconciler.reconcile(vec![RawMessage::hints(vec![
        WatchEvent::new(WatchChangeType::Add, &file),
        WatchEvent::new(WatchChangeType::Unlink, &file),
    ])]);
    assert!(changes.is_empty(), "{changes:?}");
}

#[test]
fn two_native_file_rename_pairs_collapse_to_the_original_and_final_paths() {
    let root = fixture_root("native-file-chain");
    let first = root.join("A.md");
    let middle = root.join("B.md");
    let final_path = root.join("C.md");
    fs::write(&first, "body").unwrap();
    let mut reconciler = setup(&root);

    fs::rename(&first, &middle).unwrap();
    fs::rename(&middle, &final_path).unwrap();
    let changes = reconciler.reconcile(vec![
        native_rename(&root, &first, &middle),
        native_rename(&root, &middle, &final_path),
    ]);

    assert_eq!(
        changes,
        vec![WatchEvent::renamed(&first, &final_path, false)]
    );
}

#[test]
fn confirmed_rename_followed_by_atomic_replacement_keeps_move_and_change() {
    let root = fixture_root("native-rename-replaced");
    let first = root.join("A.md");
    let middle = root.join("B.md");
    let temp = root.join("replacement-stage");
    fs::write(&first, "original").unwrap();
    let mut reconciler = setup(&root);

    fs::rename(&first, &middle).unwrap();
    fs::remove_file(&middle).unwrap();
    fs::write(&temp, "replacement").unwrap();
    fs::rename(&temp, &middle).unwrap();
    let changes = reconciler.reconcile(vec![native_rename(&root, &first, &middle)]);

    assert!(changes.contains(&WatchEvent::renamed(&first, &middle, false)));
    assert!(changes.contains(&WatchEvent::new(WatchChangeType::Change, &middle)));
}

#[test]
fn tracker_from_to_halves_100ms_apart_are_reconciled_as_one_rename() {
    use notify::event::RenameMode;

    let root = fixture_root("tracker-rename");
    let old = root.join("old.md");
    let new = root.join("new.md");
    fs::write(&old, "body").unwrap();
    let mut reconciler = setup(&root);
    fs::rename(&old, &new).unwrap();

    let received_at = Instant::now() + std::time::Duration::from_millis(1);
    let from = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::From)))
        .add_path(old.clone())
        .set_tracker(812);
    let to = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::To)))
        .add_path(new.clone())
        .set_tracker(812);
    let from_message = RawMessage {
        received_at,
        kind: RawMessageKind::Notify(Ok(from)),
    };
    let to_message = RawMessage {
        received_at: received_at + std::time::Duration::from_millis(100),
        kind: RawMessageKind::Notify(Ok(to)),
    };

    let changes = reconciler.reconcile(vec![from_message, to_message]);
    assert_eq!(changes, vec![WatchEvent::renamed(&old, &new, false)]);
}

#[test]
fn confirmed_pair_can_prove_a_move_when_file_ids_are_unavailable() {
    assert!(identities_confirm_move(None, None, true));
    assert!(identities_confirm_move(
        Some(FileIdentity(1, 2)),
        None,
        true
    ));
    assert!(!identities_confirm_move(None, None, false));
    assert!(!identities_confirm_move(
        Some(FileIdentity(1, 2)),
        Some(FileIdentity(1, 3)),
        true
    ));
}

#[test]
fn remove_and_create_100ms_apart_at_same_path_is_one_change() {
    use notify::event::{CreateKind, RemoveKind};

    let root = fixture_root("replace-100ms");
    let target = root.join("note.md");
    fs::write(&target, "old").unwrap();
    let mut reconciler = setup(&root);
    fs::remove_file(&target).unwrap();
    fs::write(&target, "new").unwrap();

    let received_at = Instant::now() + std::time::Duration::from_millis(1);
    let removed = Event::new(EventKind::Remove(RemoveKind::File)).add_path(target.clone());
    let created = Event::new(EventKind::Create(CreateKind::File)).add_path(target.clone());
    let messages = vec![
        RawMessage {
            received_at,
            kind: RawMessageKind::Notify(Ok(removed)),
        },
        RawMessage {
            received_at: received_at + std::time::Duration::from_millis(100),
            kind: RawMessageKind::Notify(Ok(created)),
        },
    ];

    let changes = reconciler.reconcile(messages);
    assert_eq!(
        changes,
        vec![WatchEvent::new(WatchChangeType::Change, &target)]
    );
}

#[test]
fn directory_move_emits_only_top_level_rename_dir() {
    let root = fixture_root("dir-rename");
    let old = root.join("old");
    let new = root.join("new");
    fs::create_dir_all(old.join("nested")).unwrap();
    fs::write(old.join("nested/note.md"), "body").unwrap();
    let mut reconciler = setup(&root);
    fs::rename(&old, &new).unwrap();

    let changes = reconciler.reconcile(vec![hint(WatchEvent::renamed(&old, &new, true))]);
    assert_eq!(changes, vec![WatchEvent::renamed(&old, &new, true)]);
}

#[test]
fn two_native_directory_rename_pairs_collapse_to_one_directory_move() {
    let root = fixture_root("native-directory-chain");
    let first = root.join("A");
    let middle = root.join("B");
    let final_path = root.join("C");
    fs::create_dir_all(&first).unwrap();
    fs::write(first.join("note.md"), "body").unwrap();
    let mut reconciler = setup(&root);

    fs::rename(&first, &middle).unwrap();
    fs::rename(&middle, &final_path).unwrap();
    let changes = reconciler.reconcile(vec![
        native_rename(&root, &first, &middle),
        native_rename(&root, &middle, &final_path),
    ]);

    assert_eq!(
        changes,
        vec![WatchEvent::renamed(&first, &final_path, true)]
    );
}

#[test]
fn confirmed_directory_swap_through_a_stage_preserves_both_moves() {
    let root = fixture_root("native-directory-swap");
    let left = root.join("A");
    let right = root.join("B");
    let stage = root.join("stage");
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(&right).unwrap();
    fs::write(left.join("left.md"), "left").unwrap();
    fs::write(right.join("right.md"), "right").unwrap();
    let mut reconciler = setup(&root);

    fs::rename(&left, &stage).unwrap();
    fs::rename(&right, &left).unwrap();
    fs::rename(&stage, &right).unwrap();
    let changes = reconciler.reconcile(vec![
        native_rename(&root, &left, &stage),
        native_rename(&root, &right, &left),
        native_rename(&root, &stage, &right),
    ]);

    assert!(changes.contains(&WatchEvent::renamed(&left, &right, true)));
    assert!(changes.contains(&WatchEvent::renamed(&right, &left, true)));
    assert_eq!(
        changes
            .iter()
            .filter(|event| event.kind == WatchChangeType::RenameDir)
            .count(),
        2,
        "same-relative-path descendants should be covered by the two directory moves"
    );
}

#[test]
fn case_only_then_regular_native_rename_collapses_to_one_move() {
    let root = fixture_root("native-case-chain");
    let first = root.join("A.md");
    let case_only = root.join("a.md");
    let final_path = root.join("final.md");
    fs::write(&first, "body").unwrap();
    let mut reconciler = setup(&root);

    fs::rename(&first, &case_only).unwrap();
    fs::rename(&case_only, &final_path).unwrap();
    let changes = reconciler.reconcile(vec![
        native_rename(&root, &first, &case_only),
        native_rename(&root, &case_only, &final_path),
    ]);

    assert_eq!(
        changes,
        vec![WatchEvent::renamed(&first, &final_path, false)]
    );
}

#[test]
fn directory_move_preserves_child_rename_and_delete_semantics() {
    let root = fixture_root("dir-child-changes");
    let old = root.join("A");
    let new = root.join("B");
    fs::create_dir_all(&old).unwrap();
    let child_old = old.join("x.md");
    let child_new = new.join("y.md");
    let child_deleted = old.join("delete.md");
    fs::write(&child_old, "rename me").unwrap();
    fs::write(old.join("keep.md"), "keep").unwrap();
    fs::write(&child_deleted, "delete me").unwrap();
    let mut reconciler = setup(&root);

    fs::rename(&old, &new).unwrap();
    fs::rename(new.join("x.md"), &child_new).unwrap();
    fs::remove_file(new.join("delete.md")).unwrap();

    let changes = reconciler.reconcile(vec![hint(WatchEvent::renamed(&old, &new, true))]);
    assert!(changes.contains(&WatchEvent::renamed(&child_old, &child_new, false)));
    assert!(changes.contains(&WatchEvent::new(WatchChangeType::Unlink, &child_deleted)));
    assert!(changes.contains(&WatchEvent::renamed(&old, &new, true)));
    assert_eq!(
        changes.first(),
        Some(&WatchEvent::renamed(&child_old, &child_new, false)),
        "child path remapping must be applied before the containing directory move"
    );
    assert!(
        changes.iter().position(|event| event.path == child_deleted)
            < changes
                .iter()
                .position(|event| event.kind == WatchChangeType::RenameDir)
    );
}

#[test]
fn deleting_a_directory_uses_inventory_to_remove_child_files() {
    let root = fixture_root("dir-delete");
    let folder = root.join("folder");
    fs::create_dir_all(folder.join("nested")).unwrap();
    fs::write(folder.join("nested/note.md"), "body").unwrap();
    let mut reconciler = setup(&root);
    fs::remove_file(folder.join("nested/note.md")).unwrap();
    fs::remove_dir(folder.join("nested")).unwrap();
    fs::remove_dir(&folder).unwrap();

    let changes = reconciler.reconcile(vec![hint(WatchEvent::new(
        WatchChangeType::UnlinkDir,
        &folder,
    ))]);
    assert!(changes.contains(&WatchEvent::new(WatchChangeType::UnlinkDir, &folder)));
    assert!(changes.contains(&WatchEvent::new(
        WatchChangeType::Unlink,
        folder.join("nested/note.md")
    )));
}

#[test]
fn ignored_temp_rename_over_existing_file_is_change() {
    let root = fixture_root("atomic-temp-replace");
    let target = root.join("note.md");
    let temp = root.join(".note.md.tmp");
    fs::write(&target, "old").unwrap();
    let mut reconciler = setup(&root);
    fs::write(&temp, "new").unwrap();
    fs::rename(&temp, &target).unwrap();

    let changes = reconciler.reconcile(vec![hint(WatchEvent::renamed(&temp, &target, false))]);
    assert!(changes.contains(&WatchEvent::new(WatchChangeType::Change, &target)));
    assert!(!changes
        .iter()
        .any(|event| event.kind == WatchChangeType::Rename));
    assert!(!changes.iter().any(|event| event.path == temp));
}

#[test]
fn create_during_inventory_is_preserved_as_a_semantic_add() {
    let root = fixture_root("baseline-race");
    let file = root.join("during-scan.md");
    let mut reconciler = Reconciler::new(root.clone());
    // A trusted create hint is authoritative even if the worker's baseline already saw it.
    fs::write(&file, "content").unwrap();
    let raw = RawMessage::hints(vec![WatchEvent::new(WatchChangeType::Add, &file)]);
    reconciler.initialize().unwrap();

    let changes = reconciler.reconcile(vec![raw]);
    assert!(changes
        .iter()
        .any(|event| { event.kind == WatchChangeType::Add && event.path == file }));
}

#[test]
fn subdocument_paths_are_scanned_but_mochi_paths_are_ignored() {
    let root = fixture_root("subdocument-ignore");
    let sub = root.join(".parent.sub");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("child.md"), "note").unwrap();
    let mochi = root.join(".mochi");
    fs::create_dir_all(&mochi).unwrap();
    fs::write(mochi.join("index.db"), "state").unwrap();
    let reconciler = setup(&root);

    assert!(reconciler
        .inventory
        .contains_key(&path_key(sub.join("child.md"))));
    assert!(!reconciler
        .inventory
        .contains_key(&path_key(mochi.join("index.db"))));
}

#[cfg(unix)]
#[test]
fn scanner_does_not_follow_directory_symlinks() {
    let root = fixture_root("symlink-root");
    let outside = fixture_root("symlink-target");
    let external_file = outside.join("external.md");
    let link = root.join("linked-folder");
    fs::write(&external_file, "outside").unwrap();
    std::os::unix::fs::symlink(&outside, &link).unwrap();

    let reconciler = setup(&root);
    assert!(!reconciler.inventory.contains_key(&path_key(&external_file)));
    assert!(!reconciler.inventory.contains_key(&path_key(&link)));
}

#[cfg(unix)]
#[test]
fn path_identity_is_case_sensitive_on_unix() {
    assert_ne!(
        path_key(Path::new("/workspace/A.md")),
        path_key(Path::new("/workspace/a.md"))
    );
}

#[test]
fn paths_normalize_dot_and_parent_components_and_keep_unc_roots() {
    assert_eq!(
        normalize_path(Path::new("a/./b/../c")),
        PathBuf::from("a/c")
    );
    assert_eq!(
        normalize_path(Path::new("\\\\server\\share\\folder\\..\\note.md")),
        PathBuf::from("\\\\server\\share\\note.md")
    );
}

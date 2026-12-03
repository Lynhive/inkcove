use super::*;

#[test]
fn transient_names_are_recognized() {
    assert!(is_transient(".~mochi-sync-abcd.tmp"));
    assert!(is_transient(".~mochi-atomic-123-456-7.tmp"));
    assert!(is_transient("note.md.tmp-1234-7"));
    assert!(is_transient("note.md.backup"));
    assert!(!is_transient("note.md"));
    assert!(!is_transient("plan.tmp-notes.md"));
    assert!(!is_transient("a.tmp-1-2-3"));
}

#[test]
fn labels_keep_the_extension() {
    let path = RelPath::parse("笔记/plan.md").unwrap();
    assert_eq!(
        with_label(&path, "2").unwrap().as_string(),
        "笔记/plan (2).md"
    );
    let dotfile = RelPath::parse(".env").unwrap();
    assert_eq!(with_label(&dotfile, "2").unwrap().as_string(), ".env (2)");
    let folder = RelPath::parse("a/Folder").unwrap();
    assert_eq!(
        with_label(&folder, "x").unwrap().as_string(),
        "a/Folder (x)"
    );
}

#[test]
fn paths_resolve_through_folders_and_reject_cycles() {
    let folder = FileId::random();
    let file = FileId::random();
    let make = |id, parent, name: &str, kind| RevisionData {
        format: 1,
        file_id: id,
        parent_id: parent,
        name: name.into(),
        kind,
        deleted: false,
        size: 0,
        digest: String::new(),
        chunks: Vec::new(),
        mtime_ms: 0,
        author_device: String::new(),
        created_ms: 0,
        extra: Default::default(),
    };
    let mut tree = HashMap::new();
    tree.insert(folder, make(folder, FileId::ROOT, "docs", Kind::Folder));
    tree.insert(file, make(file, folder, "a.md", Kind::File));
    assert_eq!(resolve(&tree, file).unwrap().as_string(), "docs/a.md");
    // A file cannot be a parent.
    let child = FileId::random();
    tree.insert(child, make(child, file, "x", Kind::File));
    assert!(resolve(&tree, child).is_none());
    // Cycles never resolve.
    tree.insert(folder, make(folder, file, "docs", Kind::Folder));
    tree.insert(file, make(file, folder, "loop", Kind::Folder));
    assert!(resolve(&tree, file).is_none());
    // Unknown parents do not resolve.
    let orphan = FileId::random();
    tree.insert(orphan, make(orphan, FileId::random(), "o", Kind::File));
    assert!(resolve(&tree, orphan).is_none());
}

#[test]
fn case_only_remote_rename_preserves_file_identity() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("Foo.md");
    fs::write(&source, b"source note").unwrap();
    let Some(source_id) = fs_id::file_id_of(&source) else {
        return;
    };

    let entry = apply_case_only_remote_rename(dir.path());

    assert_eq!(entry.path.as_deref(), Some("foo.md"));
    assert_eq!(entry.fs_id.as_ref(), Some(&source_id));
    assert_eq!(fs::read(dir.path().join("foo.md")).unwrap(), b"source note");
    let names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|item| item.unwrap().file_name())
        .filter(|name| name != ".mochi")
        .collect();
    assert_eq!(names, [std::ffi::OsString::from("foo.md")]);
}

#[test]
fn case_only_remote_rename_keeps_a_distinct_destination() {
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("Foo.md");
    let destination = dir.path().join("foo.md");
    fs::write(&source, b"source note").unwrap();
    let Some(source_id) = fs_id::file_id_of(&source) else {
        return;
    };
    let mut destination_file = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return,
        Err(error) => panic!("cannot create a case-distinct destination: {error}"),
    };
    destination_file.write_all(b"other note").unwrap();
    drop(destination_file);
    let destination_id = fs_id::file_id_of(&destination).unwrap();
    assert_ne!(source_id, destination_id);

    let entry = apply_case_only_remote_rename(dir.path());

    assert_eq!(entry.path.as_deref(), Some("foo (2).md"));
    assert_eq!(entry.fs_id.as_ref(), Some(&source_id));
    assert_eq!(fs::read(&destination).unwrap(), b"other note");
    assert_eq!(fs_id::file_id_of(&destination), Some(destination_id));
    assert_eq!(
        fs::read(dir.path().join("foo (2).md")).unwrap(),
        b"source note"
    );
    assert!(!source.exists());
}

fn apply_case_only_remote_rename(root: &Path) -> Entry {
    let source = root.join("Foo.md");
    let bytes = fs::read(&source).unwrap();
    let keyring = Keyring::generate();
    let chunks = [chunker::chunk_id(&keyring, &bytes)];
    let file_id = FileId::random();
    let mut data = RevisionData {
        format: REVISION_FORMAT,
        file_id,
        parent_id: FileId::ROOT,
        name: "Foo.md".into(),
        kind: Kind::File,
        deleted: false,
        size: bytes.len() as u64,
        digest: crypto::hex(&objects::content_digest(&keyring, &chunks)),
        chunks: chunks.iter().map(|chunk| crypto::hex(chunk)).collect(),
        mtime_ms: 0,
        author_device: "remote".into(),
        created_ms: 0,
        extra: Default::default(),
    };
    let mut state = State::open(root).unwrap();
    state
        .put_entry(&Entry {
            file_id,
            rev: [1; 32],
            data: data.clone(),
            path: Some("Foo.md".into()),
            fingerprint: Some(fingerprint(&fs::metadata(&source).unwrap())),
            fs_id: fs_id::file_id_of(&source),
        })
        .unwrap();
    data.name = "foo.md".into();
    state
        .store_page(
            &[Remote {
                file_id,
                rev: [2; 32],
                data,
                seq: 1,
            }],
            1,
        )
        .unwrap();
    let client = Client::new("http://127.0.0.1:9").unwrap();
    let limits = Limits::default();
    let options = Options {
        device_id: "local".into(),
        device_name: "Test".into(),
        max_file_bytes: 1024,
        excluded: Vec::new(),
        quiet_period: Duration::ZERO,
    };
    let cancel = AtomicBool::new(false);
    let ctx = Run {
        root,
        client: &client,
        vault: VaultId::random(),
        keyring: &keyring,
        limits: &limits,
        options: &options,
        cancel: &cancel,
    };
    let mut progress = |_| {};
    let mut session = Session {
        ctx: &ctx,
        vault_hex: ctx.vault.hex(),
        state: &mut state,
        progress: &mut progress,
        report: Report::default(),
        trash_dir: None,
        merged_ready: HashSet::new(),
    };
    session.apply_remote().unwrap();
    assert!(session.state.remotes().unwrap().is_empty());
    let mut entries = session.state.entries().unwrap();
    assert_eq!(entries.len(), 1);
    let entry = entries.pop().unwrap();
    assert_eq!(entry.file_id, file_id);
    assert_eq!(entry.rev, [2; 32]);
    entry
}

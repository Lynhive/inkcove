use super::*;

struct Workspace(tempfile::TempDir);

impl Workspace {
    fn path(&self) -> &Path {
        self.0.path()
    }
}

fn workspace() -> Workspace {
    let dir = Workspace(tempfile::tempdir().unwrap());
    for folder in [
        "notes/a",
        "notes/b",
        "notes/c/deep",
        "media",
        ".mochi/sync",
        ".git",
    ] {
        std::fs::create_dir_all(dir.path().join(folder)).unwrap();
    }
    std::fs::write(dir.path().join("notes/readme.md"), "x").unwrap();
    dir
}

#[test]
fn the_tree_hides_internal_folders_and_expands_on_request() {
    let dir = workspace();
    let rows = folder_rows(dir.path(), &[], &HashSet::new());
    let names: Vec<_> = rows.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(names, ["media", "notes"]);
    let expanded = HashSet::from(["notes".to_owned()]);
    let rows = folder_rows(dir.path(), &[], &expanded);
    let names: Vec<_> = rows.iter().map(|r| (r.path.as_str(), r.depth)).collect();
    assert_eq!(
        names,
        [
            ("media", 0),
            ("notes", 0),
            ("notes/a", 1),
            ("notes/b", 1),
            ("notes/c", 1)
        ]
    );
    assert!(rows.iter().all(|r| r.state == Tri::Checked));
}

#[test]
fn toggling_keeps_a_minimal_exclusion_list_with_tri_state() {
    let dir = workspace();
    let mut excluded = Vec::new();
    toggle_folder(dir.path(), &mut excluded, "notes/b");
    assert_eq!(excluded, ["notes/b"]);
    let parsed = parse_all(&excluded);
    assert_eq!(
        tri_state(&RelPath::parse("notes").unwrap(), &parsed),
        Tri::Partial
    );
    // Excluding the parent absorbs the child exclusion.
    toggle_folder(dir.path(), &mut excluded, "notes");
    assert_eq!(excluded, ["notes"]);
    // Re-including one child keeps its siblings (and the loose file) excluded.
    toggle_folder(dir.path(), &mut excluded, "notes/c/deep");
    assert_eq!(excluded, ["notes/a", "notes/b", "notes/readme.md"]);
    let parsed = parse_all(&excluded);
    assert_eq!(
        tri_state(&RelPath::parse("notes/c/deep").unwrap(), &parsed),
        Tri::Checked
    );
    assert_eq!(
        tri_state(&RelPath::parse("notes").unwrap(), &parsed),
        Tri::Partial
    );
    // Including a directly excluded folder just removes it.
    toggle_folder(dir.path(), &mut excluded, "notes/a");
    assert_eq!(excluded, ["notes/b", "notes/readme.md"]);
}

#[test]
fn export_recovery_card_writes_both_txt_and_png_cards() {
    let dir = workspace();
    let words: String = (1..=24)
        .map(|i| format!("seed{i:02}"))
        .collect::<Vec<_>>()
        .join(" ");
    let meta = cloud_sync::RecoveryCardMeta {
        workspace: "我的知识库",
        server_url: "https://sync.example.com",
        device_name: "Surface",
        created_at: "2026-11-16 17:30",
    };
    let txt_path = dir.path().join("Inkcove 应急恢复密钥卡.txt");
    export_recovery_card_to_path(&txt_path, &words, &meta).unwrap();
    let txt = std::fs::read_to_string(&txt_path).unwrap();
    assert!(txt.contains("我的知识库"));
    assert!(txt.contains("https://sync.example.com"));
    assert!(txt.contains("24. seed24"));

    let png_path = dir.path().join("Inkcove 应急恢复密钥卡.png");
    export_recovery_card_to_path(&png_path, &words, &meta).unwrap();
    let png = std::fs::read(&png_path).unwrap();
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(png.len() > 2048);
}

#[test]
fn manual_sync_flushes_dirty_editor_buffers_to_disk_first() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let dir = Workspace(tempfile::tempdir().unwrap());
    let settings_path = dir.path().join("test-settings.json");

    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(settings_path)))).unwrap();
    std::fs::create_dir_all(dir.path().join("知识库/测试库")).unwrap();
    app.shell.open_workspace(dir.path(), || {}).unwrap();
    let lib_dir = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
    std::fs::create_dir_all(&lib_dir).unwrap();
    let note = lib_dir.join("draft.md");
    std::fs::write(&note, "# 旧内容\n").unwrap();
    assert!(app.shell.open_file_with_mode(&note, true));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();

    let len = app.shell.active_buffer().unwrap().text().len();
    app.shell
        .active_buffer_mut()
        .unwrap()
        .replace_range(0..len, "# 刚写完还没触发自动保存的新正文\n");
    assert!(app.shell.active_buffer().unwrap().dirty());
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "# 旧内容\n");

    assert!(app.flush_dirty_before_manual_sync());
    assert!(!app.shell.active_buffer().unwrap().dirty());
    assert_eq!(
        std::fs::read_to_string(&note).unwrap(),
        "# 刚写完还没触发自动保存的新正文\n"
    );
}

#[test]
fn appdata_mirror_is_hidden_from_folder_tree_and_toggle() {
    let dir = workspace();
    std::fs::create_dir_all(dir.path().join(".mochi-appdata/templates")).unwrap();
    let rows = folder_rows(dir.path(), &[], &HashSet::new());
    assert!(
        !rows
            .iter()
            .any(|r| r.path == mochi_core::sync_appdata::MIRROR_DIR),
        ".mochi-appdata must stay hidden from selective sync"
    );
    let mut excluded = vec!["notes".to_owned()];
    toggle_folder(dir.path(), &mut excluded, "notes/a");
    assert!(!excluded
        .iter()
        .any(|p| p.starts_with(mochi_core::sync_appdata::MIRROR_DIR)));
}

#[test]
fn recovery_export_avoids_cloud_synced_desktop_and_conflict_preview_builds_diff() {
    let onedrive_desktop = PathBuf::from(r"C:\Users\Alice\OneDrive\Desktop");
    let ws_parent = PathBuf::from(r"D:\Knowledge");
    assert!(is_cloud_synced_path(&onedrive_desktop));
    assert!(!is_cloud_synced_path(&ws_parent));
    assert_eq!(
        default_recovery_export_dir(Some(onedrive_desktop.clone()), Some(ws_parent.clone())),
        Some(ws_parent)
    );
    let local_desktop = PathBuf::from(r"C:\Users\Alice\Desktop");
    assert_eq!(
        default_recovery_export_dir(Some(local_desktop.clone()), None),
        Some(local_desktop)
    );

    let dir = workspace();
    std::fs::write(dir.path().join("doc.md"), "# Title\nline a\nline b\n").unwrap();
    std::fs::write(
        dir.path().join("doc (conflict).md"),
        "# Title\nline a\nline c\n",
    )
    .unwrap();
    let preview = build_conflict_preview(
        dir.path(),
        &mochi_sync::state::Conflict {
            id: 1,
            created_ms: 0,
            path: "doc.md".into(),
            copy_path: "doc (conflict).md".into(),
            reason: "conflict".into(),
        },
    );
    assert!(preview
        .lines
        .iter()
        .any(|(k, l)| *k == mochi_core::text_diff::DiffLineKind::Removed && l == "-line b"));
    assert!(preview
        .lines
        .iter()
        .any(|(k, l)| *k == mochi_core::text_diff::DiffLineKind::Added && l == "+line c"));
}

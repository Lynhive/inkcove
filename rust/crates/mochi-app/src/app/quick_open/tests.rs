use super::*;

struct Fixture {
    app: App,
    root: PathBuf,
    _cleanup: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self {
        // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let base_dir = tempfile::tempdir().unwrap();
        let base = base_dir.path().to_path_buf();
        let root = base.join("workspace");
        std::fs::create_dir_all(&root).unwrap();
        let root = mochi_core::paths::normalize_native_path(&root.canonicalize().unwrap());
        let cleanup = base_dir;
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join(".settings.json"),
        ))))
        .unwrap();
        app.settings.set("app.tabs.openFileBehavior", "replace");
        app.load_chrome_settings();
        app.shell.open_workspace(&root, || {}).unwrap();
        for name in ["alpha.md", "beta.md", "gamma.md"] {
            std::fs::write(root.join(name), format!("# {name}\n")).unwrap();
        }
        assert!(app.shell.open_file(&root.join("alpha.md")));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        Self {
            app,
            root,
            _cleanup: cleanup,
        }
    }
    fn query(&mut self, query: &str) {
        self.app.close_command();
        self.app.toggle_command(command::Mode::Files);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while self.app.quick_open.rx.is_some() {
            self.app.take_quick_open_catalog();
            assert!(
                std::time::Instant::now() < deadline,
                "catalog worker stalled"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let state = self.app.overlays.command.as_mut().unwrap();
        state.query.set_text(query);
        state.query_changed();
    }
    fn enter(&mut self, shift: bool, ctrl: bool) {
        assert!(self
            .app
            .on_key_down(HWND::default(), 0x0d, shift, ctrl, false));
    }
}

#[test]
fn explicit_ctrl_enter_overrides_replace_preference_and_plain_enter_obeys_it() {
    let mut f = Fixture::new();
    f.query("beta.md");
    f.enter(false, true);
    assert_eq!(f.app.shell.tabs().len(), 2);
    assert!(f
        .app
        .shell
        .tabs()
        .iter()
        .any(|t| t.path() == Some(f.root.join("alpha.md").as_path())));
    f.query("gamma.md");
    f.enter(false, false);
    assert_eq!(f.app.shell.tabs().len(), 2);
    assert!(f.app.active_file_path().unwrap().ends_with("gamma.md"));
    assert!(f.app.overlays.command.is_none());
}

#[test]
fn modified_enter_opens_right_pane_and_preserves_left_document() {
    let mut f = Fixture::new();
    let left = f.app.split.layout.focused_pane;
    let left_tab = f.app.shell.active_tab_id();
    f.query("beta.md");
    f.enter(true, true);
    assert_eq!(f.app.split.layout.pane_ids().len(), 2);
    assert_ne!(left, f.app.split.layout.focused_pane);
    assert_eq!(
        f.app.split.layout.pane(left).unwrap().active_tab(),
        left_tab
    );
    assert!(f.app.active_file_path().unwrap().ends_with("beta.md"));
    let recent = f.app.shell.recent_files().to_vec();
    f.app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
    f.app.paint(HWND::default()).unwrap();
    assert_eq!(recent, f.app.shell.recent_files());
    assert!(f.app.focus_workspace_pane(left));
    assert!(f.app.shell.recent_files()[0].ends_with("alpha.md"));
}

#[test]
fn create_candidate_respects_library_format_and_never_overwrites_a_racing_file() {
    let mut f = Fixture::new();
    f.app.settings.set("app.editor.simpleDocumentMode", "false");
    f.app.load_chrome_settings();
    f.query("专题/新笔记");
    let result = f
        .app
        .overlays
        .command
        .as_ref()
        .unwrap()
        .file_results()
        .into_iter()
        .find(|r| r.kind == command::FileResultKind::Create)
        .unwrap();
    assert!(result.file.path.ends_with("专题/新笔记.mc"));
    f.enter(false, true);
    assert_eq!(
        std::fs::read_to_string(&result.file.path).unwrap(),
        "# 新笔记\n\n"
    );
    assert_eq!(f.app.active_file_path(), Some(result.file.path));

    f.query("竞态测试");
    let path = f.app.overlays.command.as_ref().unwrap().file_results()[0]
        .file
        .path
        .clone();
    std::fs::write(&path, "不可覆盖").unwrap();
    f.enter(false, false);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "不可覆盖");
    assert!(f.app.overlays.command.as_ref().unwrap().error.is_some());
}

#[test]
fn indexed_alias_and_binary_inventory_are_available_without_repeated_scanning() {
    let mut f = Fixture::new();
    std::fs::write(
        f.root.join("alpha.md"),
        "---\naliases: [阿尔法, first]\n---\n# Alpha\n",
    )
    .unwrap();
    std::fs::write(f.root.join("attachment.pdf"), b"%PDF-1.4").unwrap();
    f.app
        .shell
        .workspace()
        .unwrap()
        .index
        .index_single_file(f.root.join("alpha.md"))
        .unwrap();
    f.query("阿尔法");
    let result = f.app.overlays.command.as_ref().unwrap().file_results()[0].clone();
    assert!(matches!(result.kind, command::FileResultKind::Alias(_)));
    assert!(result.file.path.ends_with("alpha.md"));
    f.enter(false, false);
    f.query("attachment.pdf");
    assert_eq!(
        f.app.overlays.command.as_ref().unwrap().file_results()[0].kind,
        command::FileResultKind::Existing
    );
    assert!(f.app.quick_open.rx.is_none());
    // New disk contents are only included after explicit watcher invalidation.
    std::fs::write(f.root.join("newly-added.md"), "# new").unwrap();
    f.app.invalidate_quick_open_catalog();
    f.query("newly-added.md");
    assert_eq!(
        f.app.overlays.command.as_ref().unwrap().file_results()[0].kind,
        command::FileResultKind::Existing
    );
}

#[test]
fn restored_workspace_layout_does_not_reorder_persisted_recent_files() {
    let mut f = Fixture::new();
    assert!(f
        .app
        .shell
        .open_file_with_mode(&f.root.join("beta.md"), true));
    assert!(f
        .app
        .shell
        .open_file_with_mode(&f.root.join("gamma.md"), true));
    f.app.shell.select_tab(0);
    f.app.sync_state();
    f.app.persist_workspace_layout();
    let recent = f.app.shell.recent_files().to_vec();
    f.app.restore_workspace_layout();
    assert_eq!(recent, f.app.shell.recent_files());
}

#[test]
fn closed_recent_files_remain_ordered_by_visit_and_deleted_files_disappear() {
    let mut f = Fixture::new();
    assert!(f
        .app
        .shell
        .open_file_with_mode(&f.root.join("beta.md"), true));
    f.app.shell.select_tab(0);
    f.app.shell.close_tab(1); // closing a background tab does not count as a visit
    f.query("");
    let results = f.app.overlays.command.as_ref().unwrap().file_results();
    assert!(results[0].file.path.ends_with("alpha.md"));
    assert!(results[1].file.path.ends_with("beta.md"));
    std::fs::remove_file(f.root.join("beta.md")).unwrap(); // exact fixture-owned file
    f.app.invalidate_quick_open_catalog();
    f.query("");
    assert!(!f
        .app
        .overlays
        .command
        .as_ref()
        .unwrap()
        .file_results()
        .iter()
        .any(|r| r.file.path.ends_with("beta.md")));
}

#[test]
fn catalog_refresh_preserves_recent_external_documents_and_can_retry_disconnected_worker() {
    let mut f = Fixture::new();
    let external = f.root.parent().unwrap().join(format!(
        "external-{}.md",
        mochi_core::paths::random_base36(12)
    ));
    std::fs::write(&external, "# External note\n").unwrap();
    assert!(f.app.shell.open_file_with_mode(&external, true));
    f.query("");
    assert_eq!(
        f.app.overlays.command.as_ref().unwrap().file_results()[0]
            .file
            .path,
        external
    );
    // After a successfully cached inventory, a failed refresh must remain retryable.
    let (tx, rx) = channel::<CatalogResult>();
    drop(tx);
    f.app.quick_open.rx = Some(rx);
    f.app.take_quick_open_catalog();
    assert!(f.app.quick_open.dirty);
    f.query("");
    assert!(!f.app.quick_open.dirty);
    assert_eq!(
        f.app.overlays.command.as_ref().unwrap().file_results()[0]
            .file
            .path,
        external
    );
}

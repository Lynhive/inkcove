//! C-015: file-row context menu continuations — duplicate (创建副本), delete
//! (移至废纸篓 / 永久删除), and add-to-tab-bar (添加到标签栏).
//!
//! Every test uses only files it creates in its own tempdir. Trash tests clean
//! up only the one item they moved to the system Trash.

use std::path::PathBuf;
use std::sync::Mutex;

use mochi_app::platform_macos::file_actions::{
    delete_mode_for_response, DeleteMode, FileMenuEntry, FILE_ROW_CONTEXT_MENU,
};
use mochi_app::platform_macos::tabs::MainView;
use mochi_app::platform_macos::Runtime;
use mochi_app::ui::sidebar::SidebarHit;
use objc2_app_kit::{
    NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertThirdButtonReturn,
};

static SERIAL: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn runtime_with(files: &[(&str, &str)]) -> (Runtime, tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    for (name, source) in files {
        let path = dir.path().join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, source).unwrap();
    }
    std::env::set_var("INKCOVE_MACOS_STATE", dir.path().join("state.json"));
    let runtime = Runtime::new(mochi_app::platform_macos::state::Session::new().unwrap());
    let root = dir.path().canonicalize().unwrap();
    (runtime, dir, root)
}

fn center(rect: mochi_app::ui::layout::Rect) -> (f32, f32) {
    ((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5)
}

#[test]
fn duplicate_uses_source_numbering_and_copies_only_the_file() {
    let _guard = lock();
    let (mut rt, dir, root) = runtime_with(&[
        ("A.md", "alpha\n"),
        ("B.md", "beta\n"),
        ("README", "readme\n"),
        (".hidden", "hidden\n"),
    ]);
    rt.open_workspace(&root);
    let a = root.join("A.md");
    let b = root.join("B.md");
    rt.open_path(&b);
    rt.open_path(&a);
    assert_eq!(rt.active, Some(1), "A is the active tab");
    let tabs_before = rt.tabs.len();
    let view_before = rt.main_view;

    // An unsaved edit must survive a duplicate untouched.
    rt.tabs[1].buffer.insert(" UNSAVED-DUPLICATE-CHECK");
    let text_before = rt.tabs[1].buffer.text().to_string();
    assert!(rt.tabs[1].buffer.dirty());

    // Companion data exists for the original and must not be copied.
    let companion = root.join("A.md.blocks-backup");
    std::fs::write(&companion, "companion-data").unwrap();

    rt.rebuild_home_snapshot();
    assert!(rt.home_snapshot.is_some());
    rt.workspace_graph.loaded = true;

    let first = rt.duplicate_workspace_file(&a).expect("first duplicate");
    assert_eq!(first, root.join("A 1.md"));
    assert_eq!(std::fs::read(&first).unwrap(), b"alpha\n");
    assert_eq!(std::fs::read(&a).unwrap(), b"alpha\n", "original untouched");
    assert_eq!(rt.tabs.len(), tabs_before, "duplicate must not open a tab");
    assert_eq!(rt.active, Some(1), "duplicate must not switch the active tab");
    assert_eq!(rt.main_view, view_before);
    assert_eq!(rt.tabs[1].path, a);
    assert_eq!(rt.tabs[1].buffer.text(), text_before);
    assert!(rt.tabs[1].buffer.dirty(), "duplicate must not save the buffer");
    assert!(rt.files.contains(&first), "new path is in Runtime.files");
    assert!(rt.files.windows(2).all(|pair| pair[0] <= pair[1]), "files stay sorted");
    assert!(
        rt.sidebar_rows().iter().any(|row| row.path == first && !row.is_dir && row.name == "A 1.md"),
        "new path appears in the sidebar model"
    );
    assert!(rt.home_snapshot.is_none(), "home snapshot invalidated");
    assert!(!rt.workspace_graph.loaded, "graph invalidated");
    assert!(!root.join("A 1.md.blocks-backup").exists(), "companions are not copied");
    assert!(companion.exists());

    // The next duplicate takes the next free number.
    let second = rt.duplicate_workspace_file(&a).expect("second duplicate");
    assert_eq!(second, root.join("A 2.md"));
    assert!(second.is_file());

    // README has no extension: the whole name is the stem.
    let readme = root.join("README");
    let readme_copy = rt.duplicate_workspace_file(&readme).expect("README duplicate");
    assert_eq!(readme_copy, root.join("README 1"));
    assert_eq!(std::fs::read(&readme_copy).unwrap(), b"readme\n");
    let readme_copy2 = rt.duplicate_workspace_file(&readme).expect("README duplicate again");
    assert_eq!(readme_copy2, root.join("README 2"));

    // A dot at position 0 is not an extension separator.
    let hidden = root.join(".hidden");
    let hidden_copy = rt.duplicate_workspace_file(&hidden).expect("hidden duplicate");
    assert_eq!(hidden_copy, root.join(".hidden 1"));
    assert_eq!(std::fs::read(&hidden_copy).unwrap(), b"hidden\n");

    // Rejections: directory, outside workspace, missing file.
    let before_reject: Vec<PathBuf> = rt.files.clone();
    let tabs_now = rt.tabs.len();
    let sub = root.join("sub");
    std::fs::create_dir(&sub).unwrap();
    assert!(rt.duplicate_workspace_file(&sub).is_err(), "directories cannot be duplicated");
    let outside_dir = tempfile::tempdir().unwrap();
    let outside: PathBuf = outside_dir.path().canonicalize().unwrap().join("out.md");
    std::fs::write(&outside, "outside").unwrap();
    assert!(rt.duplicate_workspace_file(&outside).is_err(), "outside workspace is rejected");
    assert!(rt.duplicate_workspace_file(&root.join("missing.md")).is_err());
    assert!(rt.duplicate_workspace_file(&root).is_err(), "the workspace root is not a file");
    assert_eq!(rt.files, before_reject, "failed duplicates leave files alone");
    assert_eq!(rt.tabs.len(), tabs_now);
    assert!(outside.is_file());
    drop(dir);
}

#[test]
fn duplicate_exhausts_all_1000_slots_without_overwriting() {
    let _guard = lock();
    let (mut rt, dir, root) = runtime_with(&[("full.md", "original")]);
    rt.open_workspace(&root);
    for n in 1..=1000 {
        std::fs::write(root.join(format!("full {n}.md")), format!("slot {n}")).unwrap();
    }
    let before: Vec<Vec<u8>> = (1..=1000)
        .map(|n| std::fs::read(root.join(format!("full {n}.md"))).unwrap())
        .collect();
    let result = rt.duplicate_workspace_file(&root.join("full.md"));
    assert!(result.is_err(), "all 1000 names taken -> error, no overwrite");
    assert_eq!(std::fs::read(root.join("full.md")).unwrap(), b"original");
    for n in 1..=1000 {
        assert_eq!(
            std::fs::read(root.join(format!("full {n}.md"))).unwrap(),
            before[n - 1],
            "existing slot {n} must be untouched"
        );
    }
    let mut names: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".md"))
        .collect();
    names.sort();
    assert_eq!(names.len(), 1001);
    drop(dir);
}

#[test]
fn permanent_delete_saves_dirty_tab_then_removes_file_tabs_and_files() {
    let _guard = lock();
    let (mut rt, dir, root) = runtime_with(&[
        ("a.md", "alpha body\n"),
        ("b.md", "beta body\n"),
        ("c.md", "gamma body\n"),
        ("d.md", "delta body\n"),
    ]);
    rt.open_workspace(&root);
    let a = root.join("a.md");
    let b = root.join("b.md");
    let c = root.join("c.md");
    let d = root.join("d.md");
    rt.open_path(&a);
    rt.tabs[0].buffer.insert(" UNSAVED-DELETE-CHECK");
    let dirty_text = rt.tabs[0].buffer.text().to_string();
    assert!(rt.tabs[0].buffer.dirty());
    rt.open_path(&b);
    rt.switch_tab(0);
    assert_eq!(rt.active, Some(0));
    assert_eq!(rt.tabs.len(), 2);

    rt.rebuild_home_snapshot();
    assert!(rt.home_snapshot.is_some());
    rt.workspace_graph.loaded = true;
    rt.context_menu_path = Some(a.clone());

    // Cancel / Esc / close / unknown responses map to no operation at all.
    assert_eq!(delete_mode_for_response(NSAlertSecondButtonReturn), None);
    assert_eq!(delete_mode_for_response(0), None);
    assert_eq!(delete_mode_for_response(-1), None);
    assert_eq!(delete_mode_for_response(4242), None);
    assert_eq!(delete_mode_for_response(NSAlertFirstButtonReturn), Some(DeleteMode::Trash));
    assert_eq!(delete_mode_for_response(NSAlertThirdButtonReturn), Some(DeleteMode::Permanent));
    assert!(a.is_file());
    assert_eq!(rt.tabs.len(), 2);
    assert_eq!(rt.active, Some(0));
    assert!(rt.tabs[0].buffer.dirty());
    assert_eq!(rt.context_menu_path.as_deref(), Some(a.as_path()));

    // Invalid targets return an error before any state or disk change.
    let files_before = rt.files.clone();
    let sub = root.join("sub");
    std::fs::create_dir(&sub).unwrap();
    assert!(rt.delete_workspace_file(&sub, DeleteMode::Permanent).is_err(), "directory rejected");
    assert!(rt.delete_workspace_file(&root, DeleteMode::Permanent).is_err(), "root rejected");
    assert!(rt.delete_workspace_file(&root.join("missing.md"), DeleteMode::Permanent).is_err());
    let outside_dir = tempfile::tempdir().unwrap();
    let outside = outside_dir.path().canonicalize().unwrap().join("outside.md");
    std::fs::write(&outside, "outside keeps").unwrap();
    assert!(rt.delete_workspace_file(&outside, DeleteMode::Permanent).is_err(), "outside rejected");
    assert!(outside.is_file());
    assert!(sub.is_dir());
    assert_eq!(rt.files, files_before, "rejected deletes do not refresh files");
    assert_eq!(rt.tabs.len(), 2);
    assert_eq!(rt.active, Some(0));
    assert_eq!(rt.tabs[0].buffer.text(), dirty_text);
    assert!(rt.tabs[0].buffer.dirty());
    assert_eq!(std::fs::read(&a).unwrap(), b"alpha body\n", "rejected delete did not save");

    // Explicit permanent delete: the dirty buffer is saved first, then the file
    // is removed, then the tab is closed (a still-dirty tab would hit the save
    // gate in Runtime::close_tab, which this path must never reach).
    let outcome = rt
        .delete_workspace_file(&a, DeleteMode::Permanent)
        .expect("permanent delete succeeds");
    assert!(outcome.is_none(), "permanent delete reports no trashed URL");
    assert!(!a.exists(), "original file removed");
    assert_eq!(rt.tabs.len(), 1, "the deleted file's tab is closed");
    assert_eq!(rt.tabs[0].path, b);
    assert_eq!(rt.active, Some(0));
    assert_eq!(rt.document_title(), "b.md", "title follows close_tab semantics");
    assert!(rt.active_tab().is_some_and(|tab| tab.path == b && tab.title() == "b.md"));
    assert!(!rt.files.contains(&a), "deleted path left Runtime.files");
    assert!(!rt.sidebar_rows().iter().any(|row| row.path == a), "deleted row left the sidebar");
    assert!(rt.context_menu_path.is_none(), "matching context_menu_path cleared");
    assert!(rt.home_snapshot.is_none(), "home snapshot invalidated");
    assert!(!rt.workspace_graph.loaded, "graph invalidated");
    assert!(rt.dirty, "frame must be redrawn");

    // A clean open tab can be deleted too (no extra save gate).
    rt.open_path(&c);
    assert_eq!(rt.tabs.len(), 2);
    assert!(!rt.tabs[1].buffer.dirty());
    rt.delete_workspace_file(&c, DeleteMode::Permanent).expect("clean tab delete");
    assert!(!c.exists());
    assert_eq!(rt.tabs.len(), 1);
    assert_eq!(rt.active, Some(0));

    // A file with no open tab can be deleted too.
    assert!(rt.files.contains(&d), "d is listed in files but not open");
    assert!(rt.tabs.iter().all(|tab| tab.path != d));
    rt.delete_workspace_file(&d, DeleteMode::Permanent).expect("no-tab delete");
    assert!(!d.exists());
    assert!(!rt.files.contains(&d));

    // Deleting the last remaining tab returns to Home like close_tab does.
    rt.delete_workspace_file(&b, DeleteMode::Permanent).expect("last tab delete");
    assert!(rt.tabs.is_empty());
    assert_eq!(rt.active, None);
    assert_eq!(rt.main_view, MainView::Home);
    assert!(!b.exists());
    drop(dir);
}

#[test]
fn delete_aborts_when_dirty_tab_cannot_be_saved() {
    let _guard = lock();
    let (mut rt, dir, root) = runtime_with(&[("a.md", "original body\n"), ("b.md", "keep\n")]);
    rt.open_workspace(&root);
    let a = root.join("a.md");
    rt.open_path(&a);
    rt.tabs[0].buffer.insert(" LOCAL EDIT");
    assert!(rt.tabs[0].buffer.dirty());

    // External change: save_tab's snapshot check refuses to overwrite the disk.
    std::fs::write(&a, "changed by someone else\n").unwrap();
    let edit = rt.tabs[0].buffer.text().to_string();
    let result = rt.delete_workspace_file(&a, DeleteMode::Permanent);
    assert!(result.is_err(), "failed save aborts the delete");
    assert!(a.is_file(), "file is not deleted when the save failed");
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "changed by someone else\n");
    assert_eq!(rt.tabs.len(), 1, "tab is not closed");
    assert_eq!(rt.tabs[0].path, a);
    assert_eq!(rt.tabs[0].buffer.text(), edit, "local edit is kept");
    assert!(rt.tabs[0].buffer.dirty());
    assert!(rt.files.contains(&a));

    // Conflicted state also blocks delete of the dirty target.
    assert!(rt.tabs[0].conflict);
    assert!(rt.delete_workspace_file(&a, DeleteMode::Permanent).is_err());
    assert!(a.is_file());
    assert_eq!(rt.tabs.len(), 1);
    drop(dir);
}

#[test]
fn move_to_trash_uses_native_trash_and_cleans_state() {
    let _guard = lock();
    let (mut rt, dir, root) = runtime_with(&[
        ("trash-me.md", "trash body\n"),
        ("keep.md", "keep body\n"),
    ]);
    rt.open_workspace(&root);
    let target = root.join("trash-me.md");
    let keep = root.join("keep.md");
    rt.open_path(&target);
    assert_eq!(rt.tabs.len(), 1);
    rt.context_menu_path = Some(target.clone());
    rt.workspace_graph.loaded = true;
    rt.rebuild_home_snapshot();
    assert!(rt.home_snapshot.is_some());

    let outcome = match rt.delete_workspace_file(&target, DeleteMode::Trash) {
        Ok(outcome) => outcome,
        Err(error) => panic!("native trash is unavailable in this test host: {error}"),
    };
    assert!(!target.exists(), "original path is gone after the move");
    assert!(keep.is_file(), "other workspace files are untouched");
    assert!(rt.tabs.is_empty(), "the trashed file's tab is closed");
    assert_eq!(rt.active, None);
    assert_eq!(rt.main_view, MainView::Home);
    assert!(!rt.files.contains(&target));
    assert!(!rt.sidebar_rows().iter().any(|row| row.path == target));
    assert!(rt.context_menu_path.is_none());
    assert!(rt.home_snapshot.is_none());
    assert!(!rt.workspace_graph.loaded);

    let trashed = outcome.expect("NSFileManager returns resultingItemURL for a trash move");
    assert!(trashed.is_file(), "the item exists at the resulting trash URL: {}", trashed.display());
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    assert!(
        trashed.starts_with(home.join(".Trash")),
        "resulting URL is in this user's Trash: {}",
        trashed.display()
    );
    // Remove only the single item this test moved; never sweep the user's Trash.
    std::fs::remove_file(&trashed).unwrap();
    assert!(!trashed.exists());
    assert!(keep.is_file());
    drop(dir);
}

#[test]
fn add_to_tab_bar_uses_existing_single_path_lock() {
    let _guard = lock();
    let (mut rt, dir, root) = runtime_with(&[
        ("A.md", "alpha\n"),
        ("deep/nested/B.md", "beta\n"),
    ]);
    rt.open_workspace(&root);
    let a = root.join("A.md");
    let b = root.join("deep/nested/B.md");
    rt.open_path(&a);
    assert_eq!(rt.tabs.len(), 1);
    rt.tabs[0].buffer.insert(" A EDIT");
    let a_text = rt.tabs[0].buffer.text().to_string();
    assert!(rt.tabs[0].buffer.dirty());

    // B is not open yet: one new tab, active B, A's dirty buffer is preserved.
    rt.context_menu_path = Some(b.clone());
    assert!(rt.add_context_menu_target_to_tab_bar());
    assert_eq!(rt.tabs.len(), 2);
    assert_eq!(rt.active, Some(1));
    assert_eq!(rt.tabs[1].path, b);
    assert_eq!(rt.main_view, MainView::Editor);
    assert_eq!(rt.tabs[0].path, a);
    assert_eq!(rt.tabs[0].buffer.text(), a_text);
    assert!(rt.tabs[0].buffer.dirty(), "A keeps its unsaved buffer");
    assert!(rt.sidebar_expanded.contains(&root.join("deep/nested")), "ancestors expanded");

    // Switching away then invoking the action again must not add a tab.
    rt.switch_tab(0);
    assert_eq!(rt.active, Some(0));
    rt.context_menu_path = Some(b.clone());
    assert!(rt.add_context_menu_target_to_tab_bar());
    assert_eq!(rt.tabs.len(), 2, "single path lock: no duplicate tab");
    assert_eq!(rt.active, Some(1));

    // B with unsaved edits must not be reloaded when re-activated.
    rt.tabs[1].buffer.insert(" B EDIT");
    let b_text = rt.tabs[1].buffer.text().to_string();
    assert!(rt.tabs[1].buffer.dirty());
    rt.switch_tab(0);
    rt.context_menu_path = Some(b.clone());
    assert!(rt.add_context_menu_target_to_tab_bar());
    assert_eq!(rt.tabs.len(), 2);
    assert_eq!(rt.active, Some(1));
    assert_eq!(rt.tabs[1].buffer.text(), b_text, "existing dirty buffer is preserved");
    assert!(rt.tabs[1].buffer.dirty());

    // A missing / invalid target is a no-op.
    let tabs_now = rt.tabs.len();
    let active_now = rt.active;
    rt.context_menu_path = Some(root.join("missing.md"));
    assert!(!rt.add_context_menu_target_to_tab_bar());
    rt.context_menu_path = Some(root.join("deep"));
    assert!(!rt.add_context_menu_target_to_tab_bar(), "directories are not valid targets");
    rt.context_menu_path = None;
    assert!(!rt.add_context_menu_target_to_tab_bar());
    assert_eq!(rt.tabs.len(), tabs_now);
    assert_eq!(rt.active, active_now);
    drop(dir);
}

#[test]
fn file_menu_actions_remain_file_only_and_inline_rename_still_works() {
    let _guard = lock();
    let (mut rt, dir, root) = runtime_with(&[
        ("a.md", "# A\n"),
        ("sub/b.md", "# B\n"),
    ]);
    rt.open_workspace(&root);
    rt.open_path(&root.join("a.md"));
    assert_eq!(rt.main_view, MainView::Editor);
    rt.dirty = true;
    assert!(rt.ensure_frame(1000.0, 700.0, 1.0));

    let chrome = rt.build_chrome(1000.0, 700.0);
    let area = chrome.tree.rect(chrome.sidebar);
    assert!(!chrome.tree.is_hidden(chrome.sidebar));
    let (_rows, layout) = rt.sidebar_layout(area).expect("sidebar layout");

    // Every rendered file row resolves through the real geometry.
    let file_rows: Vec<(PathBuf, mochi_app::ui::layout::Rect)> = layout
        .entries
        .iter()
        .filter_map(|(rect, hit)| match hit {
            SidebarHit::Row(i) => layout
                .row_path(*i)
                .filter(|path| path.is_file())
                .map(|path| (path.to_path_buf(), *rect)),
            _ => None,
        })
        .collect();
    assert!(file_rows.iter().any(|(path, _)| path == &root.join("a.md")));
    for (path, rect) in &file_rows {
        let (x, y) = center(*rect);
        assert_eq!(rt.context_menu_target_at(x, y), Some(path.clone()));
    }
    // Folder rows and blank/tree-title area do not offer the file menu.
    for (rect, hit) in &layout.entries {
        if let SidebarHit::Row(i) = hit {
            if let Some(path) = layout.row_path(*i) {
                if path.is_dir() {
                    let (x, y) = center(*rect);
                    assert!(rt.context_menu_target_at(x, y).is_none(), "directory row has no menu");
                }
            }
        }
    }
    assert!(rt.context_menu_target_at(area.left + 2.0, area.top + 2.0).is_none());

    // The menu's static descriptor is the single source show_context_menu uses.
    let titles: Vec<&str> = FILE_ROW_CONTEXT_MENU
        .iter()
        .filter_map(|entry| match entry {
            FileMenuEntry::Action { title, .. } => Some(*title),
            FileMenuEntry::Separator => None,
        })
        .collect();
    assert_eq!(
        titles,
        vec!["重命名", "创建副本", "删除", "复制路径", "在访达中显示", "添加到标签栏"]
    );
    assert!(matches!(FILE_ROW_CONTEXT_MENU[3], FileMenuEntry::Separator));
    assert!(matches!(FILE_ROW_CONTEXT_MENU[6], FileMenuEntry::Separator));
    let selectors: Vec<&str> = FILE_ROW_CONTEXT_MENU
        .iter()
        .filter_map(|entry| match entry {
            FileMenuEntry::Action { selector, .. } => Some(*selector),
            FileMenuEntry::Separator => None,
        })
        .collect();
    assert_eq!(
        selectors,
        vec![
            "contextRename:",
            "contextDuplicateFile:",
            "contextDeleteFile:",
            "contextCopyPath:",
            "contextRevealPath:",
            "contextAddToTabBar:"
        ]
    );

    // C-014's inline rename is untouched: same row, same inline field, Enter commit.
    let a = root.join("a.md");
    assert!(rt.begin_sidebar_rename(&a));
    let edit = rt.sidebar_edit.as_ref().expect("inline editing state");
    assert!(matches!(edit.kind, mochi_app::ui::sidebar::EditKind::Rename { .. }));
    assert_eq!(edit.field.text(), "a.md");
    if let Some(edit) = rt.sidebar_edit.as_mut() {
        edit.field.set_text("renamed");
    }
    assert!(rt.commit_sidebar_rename());
    assert!(rt.sidebar_edit.is_none());
    assert!(root.join("renamed.md").is_file());
    assert!(!a.exists());
    assert_eq!(rt.active_tab().unwrap().path, root.join("renamed.md"));
    drop(dir);
}

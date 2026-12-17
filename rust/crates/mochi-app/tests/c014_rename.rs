//! C-014: document rename keeps the open buffer/identity coherent; context-menu
//! target is resolved from the real sidebar geometry.

use std::sync::Mutex;

use mochi_app::platform_macos::file_actions::renamed_target;
use mochi_app::platform_macos::tabs::MainView;
use mochi_app::platform_macos::Runtime;
use mochi_app::ui::sidebar::{EditKind, SidebarHit};

static SERIAL: Mutex<()> = Mutex::new(());

fn runtime_with(files: &[(&str, &str)]) -> (Runtime, tempfile::TempDir) {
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
    (runtime, dir)
}

fn center(rect: mochi_app::ui::layout::Rect) -> (f32, f32) {
    ((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5)
}

#[test]
fn rename_changes_disk_name_and_keeps_the_open_buffer_then_saves_to_new_path() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[
        ("a.md", "# A\n\n正文 A\n"),
        ("b.md", "# B\n"),
        ("c.md", "See [[a]] and [A](a.md).\n"),
    ]);
    rt.open_workspace(dir.path());
    let old = dir.path().join("a.md").canonicalize().unwrap();
    rt.open_path(&old);
    assert_eq!(rt.main_view, MainView::Editor);
    let idx = rt.active.expect("active document");
    rt.tabs[idx].buffer.insert(" 未保存的改动");
    let text_before = rt.tabs[idx].buffer.text().to_string();

    // The edit is deliberately unsaved. It must move with the tab, not be lost.
    assert!(rt.tabs[idx].buffer.dirty());
    let new = rt.rename_document(&old, "renamed").expect("rename to fresh name");
    assert_eq!(new, old.with_file_name("renamed.md"));
    assert!(!old.exists());
    assert!(new.is_file());
    assert_eq!(rt.tabs[idx].path, new);
    assert_eq!(rt.tabs[idx].document.path, new);
    assert_eq!(rt.tabs[idx].title(), "renamed.md");
    assert_eq!(rt.tabs[idx].buffer.text(), text_before);
    assert!(rt.tabs[idx].buffer.dirty());
    assert!(rt.files.contains(&new));
    assert!(!rt.files.contains(&old));

    assert!(rt.save_active_tab(), "save after rename must succeed through the new path");
    assert!(std::fs::read_to_string(&new).unwrap().contains("未保存的改动"));
    assert!(!old.exists(), "save must not resurrect the old path");
    assert!(!rt.tabs[idx].buffer.dirty());
    // Obsidian-like rename keeps existing links working, across wiki and
    // relative Markdown link forms.
    let backlink = std::fs::read_to_string(dir.path().join("c.md")).unwrap();
    assert!(backlink.contains("[[renamed]]"), "wiki link follows rename: {backlink}");
    assert!(backlink.contains("(renamed.md)"), "markdown link follows rename: {backlink}");
}

#[test]
fn rename_preserves_extension_and_rejects_dangerous_or_existing_names() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("note.md");
    std::fs::write(&old, "note").unwrap();
    assert_eq!(renamed_target(&old, "new").unwrap(), dir.path().join("new.md"));
    assert_eq!(renamed_target(&old, "new.md").unwrap(), dir.path().join("new.md"));
    assert_eq!(renamed_target(&old, " new ").unwrap(), dir.path().join("new.md"));
    for bad in ["", "   ", ".", "..", "a/b", "a\\b", "a:b", "a\nb"] {
        assert!(renamed_target(&old, bad).is_err(), "must reject {bad:?}");
    }

    let (mut rt, ws) = runtime_with(&[("a.md", "A"), ("b.md", "B")]);
    rt.open_workspace(ws.path());
    rt.open_path(&ws.path().join("a.md"));
    let old = ws.path().join("a.md");
    let existing = ws.path().join("b.md");
    assert!(rt.rename_document(&old, "b").is_err(), "must not overwrite existing file");
    assert_eq!(std::fs::read_to_string(&existing).unwrap(), "B");
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "A");
    assert_eq!(rt.tabs[0].path, old, "failed rename leaves the open tab path alone");
    assert!(rt.rename_document(&old, "../escape").is_err());
    assert!(rt.rename_document(&old, "a/b").is_err());
    assert!(old.is_file());
}

#[test]
fn context_menu_target_uses_real_sidebar_geometry_and_is_file_only() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[
        ("a.md", "# A\n"),
        ("sub/b.md", "# B\n"),
    ]);
    rt.open_workspace(dir.path());
    rt.open_path(&dir.path().join("a.md"));
    assert_eq!(rt.main_view, MainView::Editor);
    rt.dirty = true;
    assert!(rt.ensure_frame(1000.0, 700.0, 1.0));
    let chrome = rt.build_chrome(1000.0, 700.0);
    let area = chrome.tree.rect(chrome.sidebar);
    assert!(!chrome.tree.is_hidden(chrome.sidebar));
    let (_rows, layout) = rt.sidebar_layout(area).expect("sidebar layout");
    let (hit, rect) = layout
        .entries
        .iter()
        .find_map(|(rect, hit)| match hit {
            SidebarHit::Row(i) => layout
                .row_path(*i)
                .filter(|path| path.ends_with("a.md"))
                .map(|path| (path.to_path_buf(), *rect)),
            _ => None,
        })
        .expect("rendered a.md row");
    let (x, y) = center(rect);
    assert_eq!(rt.context_menu_target_at(x, y), Some(hit.clone()));
    assert_eq!(rt.open_context_menu_at(x, y), Some(hit.clone()));
    assert_eq!(rt.context_menu_path.as_deref(), Some(hit.as_path()));

    // Right-clicking the title/blank area or a folder does not offer rename.
    assert!(rt.context_menu_target_at(area.left + 2.0, area.top + 2.0).is_none());
    let dir_row = layout.entries.iter().find_map(|(rect, hit)| {
        let SidebarHit::Row(i) = hit else { return None };
        let path = layout.row_path(*i)?.to_path_buf();
        path.is_dir().then_some(*rect)
    });
    if let Some(dir_rect) = dir_row {
        let (x, y) = center(dir_rect);
        assert!(rt.context_menu_target_at(x, y).is_none(), "folder is not a document rename target");
    }
}

#[test]
fn inline_rename_starts_on_the_file_row_and_commits_with_enter_semantics() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "A"), ("b.md", "B")]);
    rt.open_workspace(dir.path());
    let a = rt.files.iter().find(|p| p.ends_with("a.md")).unwrap().clone();
    rt.open_path(&a);
    assert!(rt.ensure_frame(1000.0, 700.0, 1.0));

    assert!(rt.begin_sidebar_rename(&a), "row must enter inline edit mode");
    let edit = rt.sidebar_edit.as_ref().expect("inline editing state");
    assert!(matches!(edit.kind, EditKind::Rename { .. }));
    assert_eq!(edit.field.text(), "a.md", "whole filename is prefilled");
    let (start, end) = edit.field.buffer.selection();
    assert_eq!((start, end), (0, 1), "only the stem before .md is selected");

    // Typing into the shared TextField replaces the selection; the inline
    // confirmation is the same commit function Enter calls.
    if let Some(edit) = rt.sidebar_edit.as_mut() {
        edit.field.set_text("renamed");
    }
    assert!(rt.commit_sidebar_rename(), "non-empty fresh name commits");
    assert!(rt.sidebar_edit.is_none());
    let renamed = a.with_file_name("renamed.md");
    assert!(renamed.is_file());
    assert_eq!(rt.active_tab().unwrap().path, renamed);
    assert_eq!(rt.sidebar_rows().iter().filter(|r| r.path == renamed).count(), 1);

    // Existing name: keep the inline editor open and expose the error.
    let renamed_now = rt.files.iter().find(|p| p.ends_with("renamed.md")).unwrap().clone();
    assert!(rt.begin_sidebar_rename(&renamed_now));
    if let Some(edit) = rt.sidebar_edit.as_mut() {
        edit.field.set_text("b.md");
    }
    assert!(!rt.commit_sidebar_rename());
    let edit = rt.sidebar_edit.as_ref().expect("error keeps editor open");
    assert!(edit.error.contains("同名"), "visible error: {:?}", edit.error);
    assert!(renamed_now.is_file(), "failed inline rename leaves file untouched");
    rt.cancel_sidebar_rename();
    assert!(rt.sidebar_edit.is_none());
}

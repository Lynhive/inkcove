//! C-016: the document's top filename-title (source app/title.rs) is an inline
//! editor; changing it renames the real file, preserves the Markdown body and
//! keeps old-name links working. Unlike the body H1 it never rewrites Markdown.

use std::sync::Mutex;

use mochi_app::platform_macos::tabs::MainView;
use mochi_app::platform_macos::Runtime;

static SERIAL: Mutex<()> = Mutex::new(());

fn runtime_with(files: &[(&str, &str)]) -> (Runtime, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    for (name, source) in files {
        std::fs::write(dir.path().join(name), source).unwrap();
    }
    std::env::set_var("INKCOVE_MACOS_STATE", dir.path().join("state.json"));
    let runtime = Runtime::new(mochi_app::platform_macos::state::Session::new().unwrap());
    (runtime, dir)
}

fn center(rect: mochi_app::ui::layout::Rect) -> (f32, f32) {
    ((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5)
}

fn click_title(rt: &mut Runtime) -> (f32, f32) {
    let chrome = rt.build_chrome(1000.0, 760.0);
    let editor = chrome.tree.rect(chrome.editor);
    let (rect, scroll) = {
        let tab = rt.active_tab().expect("active tab");
        (tab.pane.title_rect(editor, tab.scroll), tab.scroll)
    };
    let _ = scroll;
    assert!(!rect.is_empty(), "filename title is laid out above the body");
    let (x, y) = center(rect);
    rt.pointer_down(x, y);
    (x, y)
}

#[test]
fn save_active_commits_title_first_so_cmd_s_saves_the_new_path() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let raw = "# 哈吉米\n\nintent\n\noriginal body stays\n";
    let (mut rt, dir) = runtime_with(&[("new.md", raw), ("other.md", "See [[new]].\n")]);
    rt.open_workspace(dir.path());
    rt.open_path(&dir.path().join("new.md"));
    assert!(rt.ensure_frame(1000.0, 760.0, 1.0));
    click_title(&mut rt);
    rt.title_edit.as_mut().unwrap().field.set_text("After-Command+S");
    // ⌘S is also a native menu key equivalent, so this API is reached without
    // the view key handler: save_active must commit the new filename first.
    assert!(rt.save_active_tab());
    let renamed = dir.path().join("After-Command+S.md");
    assert!(renamed.is_file());
    assert!(!dir.path().join("new.md").exists());
    assert_eq!(std::fs::read_to_string(&renamed).unwrap(), raw);
    assert_eq!(
        rt.active_tab().unwrap().path.canonicalize().unwrap(),
        renamed.canonicalize().unwrap()
    );
    assert!(rt.title_edit.is_none());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("other.md")).unwrap(),
        "See [[After-Command+S]].\n"
    );
}

#[test]
fn clicking_the_top_filename_title_edits_it_inline_and_renames_without_touching_markdown() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let raw = "# 正文标题不变\n\n**原始格式** keep me\n";
    let (mut rt, dir) = runtime_with(&[("old.md", raw), ("peer.md", "See [[old]].\n")]);
    rt.open_workspace(dir.path());
    let old = dir.path().join("old.md").canonicalize().unwrap();
    rt.open_path(&old);
    assert_eq!(rt.main_view, MainView::Editor);
    assert!(rt.ensure_frame(1000.0, 760.0, 1.0));

    click_title(&mut rt);
    let edit = rt.title_edit.as_ref().expect("top title click enters inline edit");
    assert_eq!(edit.path, old);
    assert_eq!(edit.field.text(), "old", "file stem is prefilled (no extension)");
    let (start, end) = edit.field.buffer.selection();
    assert_eq!((start, end), (0, 3), "whole title is selected for replacement");

    rt.title_edit.as_mut().unwrap().field.set_text("新文件标题");
    assert!(rt.commit_title_edit(), "Enter/commit renames the file");
    let renamed = dir.path().join("新文件标题.md");
    assert!(!old.exists());
    assert_eq!(std::fs::read_to_string(&renamed).unwrap(), raw, "Markdown body unchanged");
    assert_eq!(rt.active_tab().unwrap().buffer.text(), raw, "buffer content unchanged");
    assert_eq!(rt.active_tab().unwrap().path.canonicalize().unwrap(), renamed.canonicalize().unwrap());
    assert_eq!(rt.active_tab().unwrap().title(), "新文件标题.md");
    assert!(rt.title_edit.is_none());
    assert!(!rt.active_tab().unwrap().buffer.dirty(), "editing filename doesn't dirty Markdown");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("peer.md")).unwrap(),
        "See [[新文件标题]].\n",
        "old-name links follow the new note id"
    );
}

#[test]
fn title_name_collision_keeps_editor_open_with_error_then_escape_cancel_preserves_everything() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n"), ("b.md", "# B\n")]);
    rt.open_workspace(dir.path());
    let a = dir.path().join("a.md").canonicalize().unwrap();
    rt.open_path(&a);
    assert!(rt.ensure_frame(1000.0, 760.0, 1.0));
    assert!(rt.begin_title_edit());
    rt.title_edit.as_mut().unwrap().field.set_text("b");
    assert!(!rt.commit_title_edit());
    let edit = rt.title_edit.as_ref().expect("collision keeps the inline editor open");
    assert!(edit.error.contains("同名"), "visible error: {:?}", edit.error);
    assert!(a.exists(), "failed title rename leaves original untouched");
    assert_eq!(rt.active_tab().unwrap().path, a);
    rt.cancel_title_edit();
    assert!(rt.title_edit.is_none());
    assert_eq!(rt.active_tab().unwrap().path, a);
    assert!(a.exists());
    assert!(dir.path().join("b.md").exists());
}

#[test]
fn click_outside_the_title_commits_it_and_empty_title_cancels_without_renaming() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("origin.md", "# Body\n")]);
    rt.open_workspace(dir.path());
    let old = dir.path().join("origin.md").canonicalize().unwrap();
    rt.open_path(&old);
    assert!(rt.ensure_frame(1000.0, 760.0, 1.0));

    assert!(rt.begin_title_edit());
    rt.title_edit.as_mut().unwrap().field.set_text("clicked-away");
    // A click in the body is outside the title: commit first, then process it.
    let chrome = rt.build_chrome(1000.0, 760.0);
    let editor = chrome.tree.rect(chrome.editor);
    rt.pointer_down(editor.left + 180.0, editor.top + 360.0);
    assert!(rt.title_edit.is_none(), "outside click commits the title");
    let renamed = dir.path().join("clicked-away.md");
    assert!(renamed.is_file());
    assert_eq!(rt.active_tab().unwrap().path.canonicalize().unwrap(), renamed.canonicalize().unwrap());

    assert!(rt.begin_title_edit());
    rt.title_edit.as_mut().unwrap().field.set_text("   ");
    assert!(rt.commit_title_edit(), "empty title cancels");
    assert!(renamed.is_file());
    assert!(rt.title_edit.is_none());
}

#[test]
fn title_edit_only_applies_to_an_open_manuscript_and_keeps_existing_sidebar_rename() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("a.md", "# A\n")]);
    assert!(!rt.begin_title_edit(), "no active document: no title editor");
    rt.open_workspace(dir.path());
    let a = dir.path().join("a.md").canonicalize().unwrap();
    rt.open_path(&a);
    assert!(rt.begin_title_edit());
    assert!(rt.title_edit.is_some());
    // Existing C-014 file-tree inline editor remains separate and functional.
    assert!(rt.begin_sidebar_rename(&a));
    assert!(rt.title_edit.is_none(), "sidebar rename clears competing title edit");
    assert!(matches!(
        rt.sidebar_edit.as_ref().map(|edit| &edit.kind),
        Some(mochi_app::ui::sidebar::EditKind::Rename { .. })
    ));
    rt.cancel_sidebar_rename();
    assert!(rt.sidebar_edit.is_none());
}

#[test]
fn title_rename_is_reversible_with_undo_and_redo_when_no_newer_text_edit_exists() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = runtime_with(&[("new.md", "# 哈吉米\n"), ("peer.md", "See [[new]].\n")]);
    rt.open_workspace(dir.path());
    rt.open_path(&dir.path().join("new.md"));
    assert!(rt.ensure_frame(1000.0, 760.0, 1.0));
    assert!(rt.begin_title_edit());
    rt.title_edit.as_mut().unwrap().field.set_text("renamed-title");
    assert!(rt.commit_title_edit());
    assert!(dir.path().join("renamed-title.md").is_file());
    assert_eq!(std::fs::read_to_string(dir.path().join("peer.md")).unwrap(), "See [[renamed-title]].\n");

    assert!(rt.undo_title_rename());
    assert!(dir.path().join("new.md").is_file(), "⌘Z puts the original filename back");
    assert!(!dir.path().join("renamed-title.md").exists());
    assert_eq!(std::fs::read_to_string(dir.path().join("peer.md")).unwrap(), "See [[new]].\n");
    assert_eq!(rt.active_tab().unwrap().path.canonicalize().unwrap(), dir.path().join("new.md").canonicalize().unwrap());

    assert!(rt.redo_title_rename());
    assert!(dir.path().join("renamed-title.md").is_file(), "⇧⌘Z reapplies the title rename");
    assert!(!dir.path().join("new.md").exists());
}

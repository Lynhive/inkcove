//! C-016: inline editing of the document's *file-name title*, ported from the
//! source app's `app/title.rs` + `ui/file_title.rs` click path. Editing this
//! field renames the file; it never rewrites the Markdown body or its H1.

use std::path::PathBuf;

use crate::platform_macos::Runtime;
use crate::ui::draw::TextStyle;
use crate::ui::widgets::TextField;

#[derive(Clone)]
pub struct TitleEditing {
    pub path: PathBuf,
    pub field: TextField,
    pub error: String,
}

impl Runtime {
    /// Clicking the document's top filename title enters inline title editing.
    /// Source `App::begin_title_edit` uses the file stem, selects it, and puts
    /// the field in the DocumentTitle style.
    pub fn begin_title_edit(&mut self) -> bool {
        if self.main_view != crate::platform_macos::tabs::MainView::Editor
            || self.interactive_page.is_some()
        {
            return false;
        }
        let Some(tab) = self.active_tab() else {
            return false;
        };
        if tab.lens != crate::ui::doc_lens::DocLens::Manuscript {
            return false;
        }
        let path = tab.path.clone();
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut field = TextField::new("");
        field.style = TextStyle::DocumentTitle;
        field.set_text(&stem);
        field.select_all();
        self.sidebar_edit = None;
        eprintln!("[inkcove] title edit started for {}", path.display());
        self.title_edit = Some(TitleEditing {
            path,
            field,
            error: String::new(),
        });
        self.dirty = true;
        true
    }

    pub fn cancel_title_edit(&mut self) {
        if self.title_edit.take().is_some() {
            self.dirty = true;
        }
    }

    /// Enter / Cmd+S / clicking outside the title:
    /// - empty input cancels without touching disk (source behavior);
    /// - otherwise rename the active file via the same `rename_document`
    ///   (extension preserved, open buffer untouched, old-name links rewritten);
    /// - a bad/colliding name keeps the editor open and stores the error.
    pub fn commit_title_edit(&mut self) -> bool {
        let Some(edit) = self.title_edit.clone() else {
            return true;
        };
        let value = edit.field.text().trim();
        if value.is_empty() {
            self.title_edit = None;
            self.dirty = true;
            return true;
        }
        match self.rename_document(&edit.path, value) {
            Ok(target) => {
                eprintln!("[inkcove] title edit committed: {value:?}");
                if target != edit.path {
                    self.title_rename_undo.push((edit.path.clone(), target));
                    self.title_rename_redo.clear();
                }
                self.title_edit = None;
                self.dirty = true;
                true
            }
            Err(message) => {
                if let Some(active) = self.title_edit.as_mut() {
                    active.error = message;
                }
                self.dirty = true;
                false
            }
        }
    }

    /// Source/Obsidian-like undo for the title edit: after a title-driven
    /// rename, ⌘Z with no newer document edit renames the file back.
    pub fn undo_title_rename(&mut self) -> bool {
        let Some((old, new)) = self.title_rename_undo.last().cloned() else {
            return false;
        };
        if self.active_tab().map(|tab| tab.canonical.clone()) != Some(crate::platform_macos::tabs::canonical_key(&new)) {
            return false;
        }
        let Some(name) = old.file_name().map(|name| name.to_string_lossy().into_owned()) else {
            return false;
        };
        match self.rename_document(&new, &name) {
            Ok(_) => {
                self.title_rename_undo.pop();
                self.title_rename_redo.push((old, new));
                true
            }
            Err(message) => {
                eprintln!("[inkcove] title rename undo failed: {message}");
                false
            }
        }
    }

    pub fn redo_title_rename(&mut self) -> bool {
        let Some((old, new)) = self.title_rename_redo.last().cloned() else {
            return false;
        };
        if self.active_tab().map(|tab| tab.canonical.clone()) != Some(crate::platform_macos::tabs::canonical_key(&old)) {
            return false;
        }
        let Some(name) = new.file_name().map(|name| name.to_string_lossy().into_owned()) else {
            return false;
        };
        match self.rename_document(&old, &name) {
            Ok(_) => {
                self.title_rename_redo.pop();
                self.title_rename_undo.push((old, new));
                true
            }
            Err(message) => {
                eprintln!("[inkcove] title rename redo failed: {message}");
                false
            }
        }
    }
}

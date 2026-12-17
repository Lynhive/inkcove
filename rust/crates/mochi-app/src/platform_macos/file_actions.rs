//! C-014: file-tree context menu (right click / secondary click) + document rename.
//!
//! The context menu is a native NSMenu so right-click and trackpad secondary
//! click behave like normal macOS apps. Rename preserves the extension and
//! updates the workspace file list, open tabs, recent mode and graph snapshot:
//! the note's displayed identity follows the new file name.

use std::path::{Path, PathBuf};

use objc2::runtime::AnyObject;
use objc2::{sel, MainThreadMarker};
use objc2_app_kit::{
    NSAlert, NSMenu, NSMenuItem, NSPasteboard, NSPasteboardTypeString, NSWorkspace,
};
use objc2_foundation::{NSArray, NSFileManager, NSString, NSURL};

use crate::platform_macos::{with_runtime, Runtime};

fn trimmed_name(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("文件名不能为空".to_owned());
    }
    if trimmed == "." || trimmed == ".." {
        return Err("文件名无效".to_owned());
    }
    if trimmed
        .chars()
        .any(|ch| ch == '/' || ch == '\\' || ch == ':' || ch.is_control())
    {
        return Err("文件名不能包含 / \\ : 或控制字符".to_owned());
    }
    Ok(trimmed)
}

/// Pure target calculation used by both the UI and unit tests. The original
/// extension is preserved; typing it in the field is accepted without
/// duplicating it ("new.md" for a .md note -> new.md, not new.md.md).
pub fn renamed_target(old: &Path, raw: &str) -> Result<PathBuf, String> {
    let raw = trimmed_name(raw)?;
    let extension = old
        .extension()
        .map(|ext| format!(".{}", ext.to_string_lossy()))
        .unwrap_or_default();
    let stem = if !extension.is_empty()
        && raw.len() > extension.len()
        && raw[raw.len() - extension.len()..].eq_ignore_ascii_case(&extension)
    {
        raw[..raw.len() - extension.len()].trim_end()
    } else {
        raw
    };
    let stem = trimmed_name(stem)?;
    let file_name = format!("{stem}{extension}");
    Ok(old.with_file_name(file_name))
}

impl Runtime {
    /// Rename a document from the file tree. The source buffer is the source of
    /// truth, so the document content/dirty state survives; only its disk path
    /// and identity-bearing caches are updated. Existing targets are never
    /// overwritten.
    pub fn rename_document(&mut self, old: &Path, raw_name: &str) -> Result<PathBuf, String> {
        // Workspace files are canonicalized by open_workspace; callers holding
        // the lexical temp path (/var vs /private/var) still target the same
        // document. Resolve the actual file-list entry for the target so the
        // identity update cannot silently miss it.
        let old_key = crate::platform_macos::tabs::canonical_key(old);
        let actual_old = self
            .files
            .iter()
            .find(|file| crate::platform_macos::tabs::canonical_key(file) == old_key)
            .cloned()
            .unwrap_or_else(|| old.to_path_buf());
        if !actual_old.is_file() {
            return Err("只能重命名已存在的文档".to_owned());
        }
        let target = renamed_target(&actual_old, raw_name)?;
        if target == actual_old {
            return Ok(target);
        }
        if target.exists() {
            let same_file = target.canonicalize().ok() == actual_old.canonicalize().ok();
            if !same_file {
                return Err("同名文件已存在".to_owned());
            }
        }
        std::fs::rename(&actual_old, &target).map_err(|error| format!("重命名失败：{error}"))?;

        // Obsidian-like rename keeps the vault's links working: rewrite links
        // that point at the old name in other notes. The shared core helper
        // understands [[wiki]] / Markdown / embeds / encoded paths and returns
        // byte-range edits. A dirty open tab is not rewritten on disk (that
        // would silently save the user's edit); its later save keeps priority.
        let mut link_rewrites = 0usize;
        let mut skipped_dirty = 0usize;
        if let Some(root) = self.workspace.clone() {
            let others: Vec<PathBuf> = self
                .files
                .iter()
                .filter(|file| **file != actual_old)
                .filter(|file| {
                    matches!(
                        file.extension()
                            .and_then(|ext| ext.to_str())
                            .map(|ext| ext.to_ascii_lowercase())
                            .as_deref(),
                        Some("md" | "mc" | "markdown")
                    )
                })
                .cloned()
                .collect();
            for path in others {
                let open_index = self.tabs.iter().position(|tab| tab.path == path);
                if open_index.is_some_and(|idx| self.tabs[idx].buffer.dirty()) {
                    skipped_dirty += 1;
                    continue;
                }
                let Ok(source) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let edits = mochi_core::rename_links::edits_for_move(
                    &path,
                    &source,
                    &[],
                    &actual_old,
                    &target,
                    &root,
                );
                if edits.is_empty() {
                    continue;
                }
                let rewritten = mochi_core::rename_links::apply(&source, &edits);
                let wrote =
                    crate::platform_macos::save::write_atomic_preserving_mode(&path, &rewritten);
                if let Err(error) = wrote {
                    eprintln!(
                        "[inkcove] rename link rewrite failed for {}: {error}",
                        path.display()
                    );
                    continue;
                }
                link_rewrites += edits.len();
                if let Some(idx) = open_index {
                    let backend = self.session.backend.clone();
                    let tab = &mut self.tabs[idx];
                    tab.disk_text = rewritten.clone();
                    tab.buffer.reload_from_disk(&rewritten);
                    crate::platform_macos::save::sync_tab_source(tab, &backend);
                }
            }
        }

        for tab in &mut self.tabs {
            if tab.path == actual_old || tab.canonical == old_key {
                tab.path = target.clone();
                tab.canonical = crate::platform_macos::tabs::canonical_key(&target);
                tab.document.path = target.clone();
                // The extension is preserved, so syntax/base dir is stable; the
                // document path is still refreshed for images / relative links.
                tab.pane.set_code_document(&target);
            }
        }
        for file in &mut self.files {
            if crate::platform_macos::tabs::canonical_key(file) == old_key {
                *file = target.clone();
            }
        }
        self.files.sort();
        self.files.dedup();
        self.rebuild_files_menu();
        // The graph and Home snapshot are derived from the file list; rebuild
        // lazily with the new path (also updates node links).
        self.home_snapshot = None;
        self.workspace_graph.loaded = false;
        self.dirty = true;
        self.update_title();
        eprintln!(
            "[inkcove] rename document: {} -> {} (link edits: {}, skipped dirty tabs: {})",
            actual_old.display(),
            target.display(),
            link_rewrites,
            skipped_dirty
        );
        Ok(target)
    }

    /// Resolve the file-tree row under the pointer for a context menu. Folders
    /// and blank area have no rename menu (rename here is for documents).
    pub fn context_menu_target_at(&self, x: f32, y: f32) -> Option<PathBuf> {
        if !matches!(
            self.main_view,
            crate::platform_macos::tabs::MainView::Home
                | crate::platform_macos::tabs::MainView::Editor
        ) {
            return None;
        }
        let (width, height) = self.viewport_size();
        let chrome = self.build_chrome(width, height);
        let area = chrome.tree.rect(chrome.sidebar);
        if chrome.tree.is_hidden(chrome.sidebar) || !area.contains(x, y) {
            return None;
        }
        let (_rows, layout) = self.sidebar_layout(area)?;
        match layout.hit(x, y)? {
            crate::ui::sidebar::SidebarHit::Row(index)
            | crate::ui::sidebar::SidebarHit::RowChevron(index) => {
                let path = layout.row_path(index)?.to_path_buf();
                path.is_file().then_some(path)
            }
            _ => None,
        }
    }

    /// Called from the native NSView rightMouseDown callback. Stores the target
    /// for the menu action and returns it so the view can build/show the menu.
    pub fn open_context_menu_at(&mut self, x: f32, y: f32) -> Option<PathBuf> {
        let path = self.context_menu_target_at(x, y)?;
        self.context_menu_path = Some(path.clone());
        Some(path)
    }

    /// Start Obsidian-style inline rename: the clicked row's label becomes an
    /// editable field in the shared sidebar (same `Editing` renderer as
    /// Windows/macOS would use), with the stem selected and the extension kept.
    pub fn begin_sidebar_rename(&mut self, path: &Path) -> bool {
        let rows = self.sidebar_rows();
        let Some(row) = rows.iter().position(|row| row.path == path && !row.is_dir) else {
            return false;
        };
        let name = rows[row].name.clone();
        self.context_menu_path = None;
        self.title_edit = None;
        self.sidebar_edit = Some(crate::ui::sidebar::Editing::new(
            crate::ui::sidebar::EditKind::Rename { row },
            &name,
        ));
        self.dirty = true;
        true
    }

    pub fn cancel_sidebar_rename(&mut self) {
        self.sidebar_edit = None;
        self.dirty = true;
    }

    /// Enter in the inline field. Keep the editor open with a visible error if
    /// validation fails; on success clear it and return true.
    pub fn commit_sidebar_rename(&mut self) -> bool {
        let Some(edit) = self.sidebar_edit.clone() else {
            return true;
        };
        let crate::ui::sidebar::EditKind::Rename { row } = edit.kind else {
            self.sidebar_edit = None;
            return true;
        };
        let Some(path) = self.sidebar_rows().get(row).map(|row| row.path.clone()) else {
            self.sidebar_edit = None;
            self.dirty = true;
            return true;
        };
        match self.rename_document(&path, edit.field.text()) {
            Ok(_) => {
                self.sidebar_edit = None;
                self.dirty = true;
                true
            }
            Err(message) => {
                if let Some(active) = self.sidebar_edit.as_mut() {
                    active.error = message;
                }
                self.dirty = true;
                false
            }
        }
    }
}

/// Context-menu Rename starts the inline sidebar editor (as the source app's
/// `MenuAction::Rename(row)` -> `start_sidebar_edit(EditKind::Rename)` does).
pub fn rename_context_target() -> bool {
    let Some(path) = with_runtime(|rt| rt.context_menu_path.take()) else {
        return false;
    };
    let started = with_runtime(|rt| rt.begin_sidebar_rename(&path));
    if started {
        crate::platform_macos::request_redraw();
    }
    started
}

/// Source `CopyPath`: put the clicked file's absolute path on the pasteboard.
pub fn copy_context_path() -> bool {
    let Some(path) = with_runtime(|rt| rt.context_menu_path.clone()) else {
        return false;
    };
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    pasteboard.setString_forType(
        &NSString::from_str(&path.to_string_lossy()),
        unsafe { NSPasteboardTypeString },
    );
    true
}

/// Source `ShowInExplorer`: reveal the clicked file in Finder.
pub fn reveal_context_path() -> bool {
    let Some(path) = with_runtime(|rt| rt.context_menu_path.clone()) else {
        return false;
    };
    if !path.exists() {
        return false;
    }
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let urls = NSArray::from_slice(&[url.as_ref()]);
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
    true
}

/// Build and pop up the native row menu for a right-click/secondary-click.
/// Called by the view's `rightMouseDown:` with a real AppKit event.
pub fn show_context_menu(view: &objc2_app_kit::NSView, event: &objc2_app_kit::NSEvent) {
    // C-015 evidence-only route: the CUA harness cannot select a native NSMenu
    // item, so a right click on a real file row can drive the very same action
    // function the menu item calls. Debug builds only; release has no branch.
    #[cfg(debug_assertions)]
    if let Some(action) = std::env::var_os("INKCOVE_C015_RIGHT_CLICK_ACTION") {
        let action = action.to_string_lossy().into_owned();
        let handled = match action.as_str() {
            "duplicate" => duplicate_context_target(),
            "delete" => delete_context_target(),
            "add-tab-bar" => add_context_target_to_tab_bar(),
            _ => false,
        };
        eprintln!("[inkcove] C-015 debug right-click action {action}: {handled}");
        return;
    }
    // Evidence-only route: the native NSMenu is driven by real mouse events,
    // which the headless CUA harness cannot select; this lets the same action
    // (same prompt + rename_document) be exercised directly in that harness.
    #[cfg(debug_assertions)]
    if std::env::var_os("INKCOVE_C014_PROMPT_ON_RIGHT_CLICK").is_some() {
        let _ = rename_context_target();
        return;
    }
    let mtm = MainThreadMarker::new().expect("context menu: main thread");
    let menu = NSMenu::new(mtm);
    let target = unsafe { &*(view as *const _ as *const AnyObject) };
    // Source relative order (context_menus.rs file-row branch): Rename,
    // DuplicateFile, Delete, CopyPath, ShowInExplorer, OpenTab. Only the
    // actions whose macOS implementations exist are shown; unavailable source
    // actions (new file / export / assist / properties ...) are not faked.
    for entry in FILE_ROW_CONTEXT_MENU {
        match entry {
            FileMenuEntry::Separator => {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            FileMenuEntry::Action { title, selector } => {
                let item = NSMenuItem::new(mtm);
                item.setTitle(&NSString::from_str(title));
                unsafe {
                    item.setAction(Some(file_menu_selector(selector)));
                    item.setTarget(Some(target));
                }
                menu.addItem(&item);
            }
        }
    }
    NSMenu::popUpContextMenu_withEvent_forView(&menu, event, view);
}

/// Resolve one of the static selector names in `FILE_ROW_CONTEXT_MENU` to the
/// Objective-C selector wired on `DocView` in view.rs.
fn file_menu_selector(name: &str) -> objc2::runtime::Sel {
    match name {
        "contextRename:" => sel!(contextRename:),
        "contextDuplicateFile:" => sel!(contextDuplicateFile:),
        "contextDeleteFile:" => sel!(contextDeleteFile:),
        "contextCopyPath:" => sel!(contextCopyPath:),
        "contextRevealPath:" => sel!(contextRevealPath:),
        "contextAddToTabBar:" => sel!(contextAddToTabBar:),
        other => unreachable!("unknown file menu selector: {other}"),
    }
}

// ---------------------------------------------------------------------------
// C-015
// ---------------------------------------------------------------------------

/// C-015: how an explicitly confirmed delete is carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteMode {
    Trash,
    Permanent,
}

/// C-015: one entry in the native file-row NSMenu, in source relative order.
/// `show_context_menu` consumes this array, so the menu and the wiring test
/// cannot drift apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileMenuEntry {
    Action { title: &'static str, selector: &'static str },
    Separator,
}

pub const FILE_ROW_CONTEXT_MENU: [FileMenuEntry; 8] = [
    FileMenuEntry::Action { title: "重命名", selector: "contextRename:" },
    FileMenuEntry::Action { title: "创建副本", selector: "contextDuplicateFile:" },
    FileMenuEntry::Action { title: "删除", selector: "contextDeleteFile:" },
    FileMenuEntry::Separator,
    FileMenuEntry::Action { title: "复制路径", selector: "contextCopyPath:" },
    FileMenuEntry::Action { title: "在访达中显示", selector: "contextRevealPath:" },
    FileMenuEntry::Separator,
    FileMenuEntry::Action { title: "添加到标签栏", selector: "contextAddToTabBar:" },
];

/// Map the NSAlert modal response to a delete mode. Only the two explicit
/// action buttons have a meaning; Cancel/Esc/window close/anything else is
/// `None` and must never touch the disk.
pub fn delete_mode_for_response(response: isize) -> Option<DeleteMode> {
    if response == objc2_app_kit::NSAlertFirstButtonReturn {
        Some(DeleteMode::Trash)
    } else if response == objc2_app_kit::NSAlertThirdButtonReturn {
        Some(DeleteMode::Permanent)
    } else {
        None
    }
}

/// Native error report for the C-015 file actions. Never called inside a
/// `with_runtime` closure: `runModal` spins its own run loop.
fn show_error_alert(message: &str, reason: &str) {
    let mtm = MainThreadMarker::new().expect("file action error alert: main thread");
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(message));
    alert.setInformativeText(&NSString::from_str(reason));
    let _ = alert.addButtonWithTitle(&NSString::from_str("好"));
    alert.runModal();
}

/// #51 action: duplicate the remembered file-row target. The modal error
/// alert stays outside `with_runtime`.
pub fn duplicate_context_target() -> bool {
    let Some(path) = with_runtime(|rt| rt.context_menu_path.clone()) else {
        return false;
    };
    if !path.is_file() {
        return false;
    }
    match with_runtime(|rt| rt.duplicate_workspace_file(&path)) {
        Ok(new_path) => {
            eprintln!("[inkcove] context duplicate -> {}", new_path.display());
            crate::platform_macos::request_redraw();
            true
        }
        Err(reason) => {
            eprintln!("[inkcove] context duplicate failed: {reason}");
            show_error_alert("创建副本失败", &reason);
            false
        }
    }
}

/// #52 confirmation: native NSAlert with the exact source button semantics.
/// Returns `None` for Cancel / Esc / closing the alert / any unknown response.
fn confirm_context_delete(path: &Path) -> Option<DeleteMode> {
    let mtm = MainThreadMarker::new().expect("delete alert: main thread");
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str("确定要删除此文件吗？"));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    alert.setInformativeText(&NSString::from_str(&format!(
        "「{name}」可以移至系统废纸篓，也可以永久删除（永久删除无法恢复）。请选择操作。"
    )));
    let trash = alert.addButtonWithTitle(&NSString::from_str("移至废纸篓"));
    let cancel = alert.addButtonWithTitle(&NSString::from_str("取消"));
    let _permanent = alert.addButtonWithTitle(&NSString::from_str("永久删除"));
    // First added button is NSAlertFirstButtonReturn (Trash): make it the
    // default Return button. Cancel is Escape. Permanent has no key equivalent.
    trash.setKeyEquivalent(&NSString::from_str("\r"));
    cancel.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    delete_mode_for_response(alert.runModal())
}

/// #52 action: confirm, then save dirty tabs and delete. Validation happens
/// before the confirmation alert (no operation buttons for illegal targets).
pub fn delete_context_target() -> bool {
    let Some(path) = with_runtime(|rt| rt.context_menu_path.clone()) else {
        return false;
    };
    if !path.is_file() {
        return false;
    }
    if let Err(reason) = with_runtime(|rt| rt.validate_workspace_file_target(&path)) {
        eprintln!("[inkcove] context delete rejected: {reason}");
        show_error_alert("删除失败", &reason);
        return false;
    }
    let Some(mode) = confirm_context_delete(&path) else {
        eprintln!("[inkcove] context delete cancelled: no state touched");
        return false;
    };
    eprintln!("[inkcove] context delete choice: {mode:?}");
    match with_runtime(|rt| rt.delete_workspace_file(&path, mode)) {
        Ok(_) => {
            crate::platform_macos::request_redraw();
            true
        }
        Err(reason) => {
            eprintln!("[inkcove] context delete failed: {reason}");
            show_error_alert("删除失败", &reason);
            false
        }
    }
}

/// #53 action: add the remembered file to the tab bar by reusing `open_path`
/// (the existing single-path lock — no second tab logic).
pub fn add_context_target_to_tab_bar() -> bool {
    let opened = with_runtime(|rt| rt.add_context_menu_target_to_tab_bar());
    if opened {
        crate::platform_macos::request_redraw();
    }
    opened
}

impl Runtime {
    /// C-015: canonicalize workspace root and target, require a regular file
    /// strictly inside the root (source `path_is_within` semantics).
    pub fn validate_workspace_file_target(&self, path: &Path) -> Result<PathBuf, String> {
        let Some(root) = self.workspace.as_ref() else {
            return Err("尚未打开工作区".to_owned());
        };
        let metadata = std::fs::metadata(path).map_err(|error| format!("文件不存在：{error}"))?;
        if !metadata.is_file() {
            return Err("只能对普通文件执行此操作".to_owned());
        }
        let root = root
            .canonicalize()
            .map_err(|error| format!("无法解析工作区路径：{error}"))?;
        let target = path
            .canonicalize()
            .map_err(|error| format!("无法解析目标路径：{error}"))?;
        if target == root || !target.starts_with(&root) {
            return Err("目标不在当前工作区内".to_owned());
        }
        Ok(target)
    }

    /// #51 创建副本 — source `shell/file_operations.rs::duplicate_file`:
    /// same directory, name split at `rfind('.')` only when dot > 0, first
    /// free `{stem} {n}{ext}` for n=1..=1000, copy raw bytes, no companions,
    /// no tab open/switch. Only the two derived-state caches are invalidated
    /// via the existing `refresh_workspace_files`.
    pub fn duplicate_workspace_file(&mut self, source: &Path) -> Result<PathBuf, String> {
        let source = self.validate_workspace_file_target(source)?;
        let parent = source
            .parent()
            .ok_or_else(|| "源文件没有父目录".to_owned())?;
        let name = source
            .file_name()
            .ok_or_else(|| "源文件没有文件名".to_owned())?
            .to_string_lossy()
            .into_owned();
        let (stem, extension) = match name.rfind('.') {
            Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
            _ => (name.as_str(), ""),
        };
        let target = (1..=1000)
            .map(|number| parent.join(format!("{stem} {number}{extension}")))
            .find(|candidate| !candidate.exists())
            .ok_or_else(|| "同目录下同名副本已达 1000 个".to_owned())?;
        if let Err(error) = std::fs::copy(&source, &target) {
            // Best-effort cleanup of a partially written new target.
            let _ = std::fs::remove_file(&target);
            return Err(format!("复制文件失败：{error}"));
        }
        self.refresh_workspace_files();
        self.update_title();
        eprintln!(
            "[inkcove] duplicated {} -> {}",
            source.display(),
            target.display()
        );
        Ok(target)
    }

    /// #52 删除 — validate, save every dirty tab on the target (abort on any
    /// save failure or remaining dirt/conflict), perform the filesystem
    /// operation, and only after success close matching tabs and invalidate
    /// files/tree/menu/caches/title.
    pub fn delete_workspace_file(
        &mut self,
        path: &Path,
        mode: DeleteMode,
    ) -> Result<Option<PathBuf>, String> {
        let target = self.validate_workspace_file_target(path)?;
        let indices: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| tab.canonical == target || tab.canonical.starts_with(&target))
            .map(|(index, _)| index)
            .collect();
        for index in &indices {
            let index = *index;
            if self.tabs[index].buffer.dirty() {
                let name = self.tabs[index].path.display().to_string();
                if !crate::platform_macos::save::save_tab(self, index) {
                    return Err(format!("保存 {name} 失败，删除已中止"));
                }
            }
            let tab = &self.tabs[index];
            if tab.buffer.dirty() || tab.conflict {
                return Err(format!(
                    "{} 仍有未保存的更改，删除已中止",
                    tab.path.display()
                ));
            }
        }
        let trashed_to = match mode {
            DeleteMode::Trash => {
                let url = NSURL::fileURLWithPath(&NSString::from_str(&target.to_string_lossy()));
                let manager = NSFileManager::defaultManager();
                let mut resulting: Option<objc2::rc::Retained<NSURL>> = None;
                match manager.trashItemAtURL_resultingItemURL_error(&url, Some(&mut resulting)) {
                    Ok(()) => resulting
                        .and_then(|url| url.path())
                        .map(|path| PathBuf::from(path.to_string())),
                    Err(error) => {
                        return Err(format!("移至废纸篓失败：{}", error.localizedDescription()))
                    }
                }
            }
            DeleteMode::Permanent => {
                std::fs::remove_file(&target)
                    .map_err(|error| format!("永久删除失败：{error}"))?;
                None
            }
        };
        // Filesystem success only from here on. Dirty tabs were saved above,
        // so Runtime::close_tab cannot hit its save gate.
        loop {
            let Some(index) = self
                .tabs
                .iter()
                .position(|tab| tab.canonical == target || tab.canonical.starts_with(&target))
            else {
                break;
            };
            if !self.close_tab(index) {
                break;
            }
        }
        // A stale inline-rename row index would point at the wrong row.
        self.sidebar_edit = None;
        self.refresh_workspace_files();
        if let Some(menu_path) = self.context_menu_path.as_ref() {
            let menu_key = crate::platform_macos::tabs::canonical_key(menu_path);
            if menu_key == target || menu_key.starts_with(&target) {
                self.context_menu_path = None;
            }
        }
        self.home_snapshot = None;
        self.workspace_graph.loaded = false;
        self.update_title();
        self.dirty = true;
        eprintln!("[inkcove] deleted {} ({mode:?})", target.display());
        Ok(trashed_to)
    }

    /// #53 添加到标签栏: reuse `open_path`'s existing single-path lock (new tab
    /// when absent, switch-only when the canonical path is already open).
    pub fn add_context_menu_target_to_tab_bar(&mut self) -> bool {
        let Some(path) = self.context_menu_path.clone() else {
            return false;
        };
        if !path.is_file() {
            return false;
        }
        self.open_path(&path)
    }
}

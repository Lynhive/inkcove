//! 响应外部文件变更，并刷新或重载受影响的标签页。
use super::file_event_paths::{
    remap_path_order_map, remap_path_set, remap_path_through_events, remove_path_order_map_under,
    remove_path_set_under,
};
use super::*;

impl Shell {
    pub fn forget_tabs_under(&mut self, path: &Path) {
        self.close_tabs_under(path);
    }

    pub fn accept_external_rename(&mut self, from: &Path, to: &Path) {
        self.accept_file_event_rename(from, to);
        self.refresh_tree();
    }

    /// Apply the persisted and in-memory consequences of a confirmed rename.
    /// The watcher owns the physical operation, so this method never moves
    /// companion files and deliberately leaves ordinary Markdown links alone.
    pub(super) fn accept_file_event_rename(&mut self, from: &Path, to: &Path) {
        let Some(root) = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.root.clone())
        else {
            return;
        };
        let remaps = vec![(from.to_path_buf(), to.to_path_buf())];
        self.path_remaps
            .push((from.to_path_buf(), to.to_path_buf()));

        // `selected` is an index into the old rows. Tree/favorites refreshes
        // preserve selection by reading the selected row's path before they
        // rebuild, so remap the cached rows before any refresh can run.
        for row in &mut self.rows {
            if let Some(next) = remap_path_through_events(&row.path, &remaps) {
                row.path = next;
            }
        }

        self.remap_recent_files(from, to);

        let mut warnings = Vec::new();
        if let Some(warning) = self.remap_workspace_libraries(from, to) {
            warnings.push(warning);
        }
        if to.is_dir() {
            let library = self.library_root_for_path(to).or_else(|| {
                to.parent()
                    .and_then(|parent| self.library_root_for_path(parent))
            });
            if let Err(error) = mochi_core::mapped_folders::Service::new(&root).move_mounts(
                from,
                to,
                library.as_deref(),
            ) {
                warnings.push(mochi_i18n::message(
                    "runtime.files.moved_mapping",
                    &[("error", (error).to_string())],
                ));
            }
        }
        if let Err(error) = mochi_core::sub_documents::remap_external_paths(&root, &remaps) {
            warnings.push(mochi_i18n::message(
                "runtime.files.moved_index",
                &[("error", (error).to_string())],
            ));
        }
        if let Err(error) =
            mochi_core::agenda::documents::AgendaDocumentService::new(&root).remap_path(from, to)
        {
            warnings.push(mochi_i18n::message(
                "agenda_documents.path_sync_failed",
                &[("error", error.to_string())],
            ));
        }
        if let Err(error) = mochi_core::document_unread::Store::new(&root).relocate(from, to) {
            warnings.push(mochi_i18n::message(
                "runtime.files.moved_unread",
                &[("error", (error).to_string())],
            ));
        }
        if let Some(service) = self.recovery() {
            if let Err(error) = service.remap_path(from, to) {
                let warning = mochi_i18n::message(
                    "runtime.files.moved_history",
                    &[("error", (error).to_string())],
                );
                if let Some(workspace) = &mut self.workspace {
                    workspace.recovery_error = warning.clone();
                }
                warnings.push(warning);
            }
        }

        for tab in &mut self.tabs {
            tab.history.remap_paths(&remaps);
            let Some(path) = tab.path() else { continue };
            if let Some(next) = remap_path_through_events(path, &remaps) {
                tab.title = next
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                match &mut tab.kind {
                    TabKind::File { path, .. } => *path = next,
                    TabKind::Viewer { path, .. } => *path = next,
                    _ => {}
                }
            }
        }

        remap_path_set(&mut self.expanded, &remaps);
        remap_path_set(&mut self.favorites_expanded, &remaps);
        for (from, to) in &remaps {
            self.remap_tree_view(from, to);
        }
        for path in &mut self.protected_view_paths {
            if let Some(next) = remap_path_through_events(path, &remaps) {
                *path = next;
            }
        }
        let orders_changed = remap_path_order_map(&mut self.manual_sort_orders, &remaps);
        if orders_changed {
            if let Err(error) = self.write_manual_sort_orders() {
                warnings.push(mochi_i18n::message(
                    "runtime.files.moved_sort",
                    &[("error", (error).to_string())],
                ));
            }
        }

        if let Some(warning) = self.update_base_references_for_rename(from, to) {
            warnings.push(warning);
        }
        if let Some(warning) = self.remap_favorites_for_event(from, to) {
            warnings.push(warning);
        }
        if !warnings.is_empty() {
            self.status = warnings.join("；");
        }
    }

    pub fn accept_external_delete(&mut self, path: &Path) {
        self.accept_file_event_delete(path);
        self.refresh_tree();
    }

    /// Clear derived workspace metadata for an observed deletion. Dirty text,
    /// IME composition, and an active canvas interaction stay open for recovery.
    pub(super) fn accept_file_event_delete(&mut self, path: &Path) {
        let Some(root) = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.root.clone())
        else {
            return;
        };
        self.remove_recent_files_under(path);
        self.remove_favorites_under(path);
        remove_path_set_under(&mut self.expanded, path);
        remove_path_set_under(&mut self.favorites_expanded, path);
        self.remove_tree_view_under(path);
        if let Err(error) = mochi_core::sub_documents::remove_external_path(&root, path) {
            self.append_recent_files_warning(mochi_i18n::message(
                "runtime.files.deleted_index",
                &[("error", (error).to_string())],
            ));
        }
        if let Err(error) = mochi_core::document_unread::Store::new(&root).remove_tree(path) {
            self.append_recent_files_warning(mochi_i18n::message(
                "runtime.files.deleted_unread",
                &[("error", (error).to_string())],
            ));
        }
        if remove_path_order_map_under(&mut self.manual_sort_orders, path) {
            if let Err(error) = self.write_manual_sort_orders() {
                self.append_recent_files_warning(mochi_i18n::message(
                    "runtime.files.deleted_sort",
                    &[("error", (error).to_string())],
                ));
            }
        }
        let mut i = 0;
        while i < self.tabs.len() {
            let tab = &self.tabs[i];
            let affected = tab
                .path()
                .is_some_and(|open| native_path_is_same_or_under(open, path));
            if affected && !tab_needs_external_preservation(tab) {
                self.discard_tab(i);
            } else {
                i += 1;
            }
        }
        let remaining_tab_paths = self
            .tabs
            .iter()
            .filter_map(|tab| tab.path().map(Path::to_path_buf))
            .collect::<Vec<_>>();
        self.protected_view_paths.retain(|protected| {
            !native_path_is_same_or_under(protected, path)
                || remaining_tab_paths
                    .iter()
                    .any(|open| same_native_path(open, protected))
        });
    }

    fn remap_workspace_libraries(&mut self, from: &Path, to: &Path) -> Option<String> {
        let (root, mut libraries) = self
            .workspace
            .as_ref()
            .map(|workspace| (workspace.root.clone(), workspace.libraries.clone()))?;
        let mut changed = false;
        for library in &mut libraries {
            let path = PathBuf::from(&library.path);
            if let Some(next) = super::file_event_paths::remap_event_path(&path, from, to) {
                if next != path {
                    library.path = next.to_string_lossy().into_owned();
                    changed = true;
                }
            }
        }
        if !changed {
            return None;
        }

        let write_result = mochi_core::json2::serialize(&libraries).and_then(|json| {
            mochi_core::files::FileService::new()
                .write_file_safe(mochi_core::paths::libraries_file(&root), &json)
        });
        if let Some(workspace) = &mut self.workspace {
            workspace.libraries = libraries;
        }
        write_result.err().map(|error| {
            mochi_i18n::message(
                "runtime.files.moved_library",
                &[("error", (error).to_string())],
            )
        })
    }

    fn remap_favorites_for_event(&mut self, from: &Path, to: &Path) -> Option<String> {
        self.reload_favorites();
        if !self.favorites_error.is_empty() {
            return Some(self.favorites_error.clone());
        }
        let result = self
            .favorites
            .as_mut()
            .map(|store| store.remap_path(from, to))
            .unwrap_or(Ok(()));
        if let Err(error) = result {
            return Some(mochi_i18n::message(
                "runtime.files.moved_favorites",
                &[("error", (error).to_string())],
            ));
        }
        if self.favorites_selected {
            self.rebuild_favorite_tree();
        }
        None
    }

    pub fn git(&self) -> Option<Arc<GitService>> {
        self.workspace.as_ref().map(|ws| Arc::clone(&ws.git))
    }

    pub fn refresh_visible_files(&mut self, other: Option<&Path>) -> bool {
        let active = self.active_tab;
        let mut changed = false;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if Some(i) != active
                && !tab
                    .path()
                    .zip(other)
                    .is_some_and(|(open, changed)| same_native_path(open, changed))
            {
                continue;
            }
            if let TabKind::Viewer {
                path,
                content: crate::ui::viewer::Content::MindMap(state),
            } = &mut tab.kind
            {
                if let Ok(raw) = std::fs::read_to_string(&*path) {
                    if raw != state.raw {
                        match crate::ui::mindmap_view::State::parse(&raw) {
                            Ok(next) if next.document == state.document => {
                                state.raw = raw;
                                state.saved_document = state.document.clone();
                                changed = true;
                            }
                            Ok(_) if state.has_unsaved_changes() || state.dragging.is_some() => {
                                self.status =
                                    mochi_i18n::text("runtime.files.mindmap_new_version").into();
                            }
                            Ok(next) => {
                                *state = next;
                                changed = true;
                            }
                            Err(error) => {
                                self.status = mochi_i18n::message(
                                    "runtime.files.mindmap_invalid",
                                    &[("error", (error).to_string())],
                                )
                            }
                        }
                    }
                }
                continue;
            }
            if let TabKind::Viewer {
                path,
                content: crate::ui::viewer::Content::Base(state),
            } = &mut tab.kind
            {
                if let Ok(raw) = std::fs::read_to_string(&*path) {
                    if raw != state.saved_raw {
                        match crate::ui::base_view::State::parse(raw.clone()) {
                            Ok(next) if next.document == state.document => {
                                state.saved_raw = raw;
                                state.saved_document = next.document;
                                state.dirty = false;
                                state.error.clear();
                                changed = true;
                            }
                            Ok(next) if state.has_unsaved_changes() => {
                                self.status =
                                    mochi_i18n::text("runtime.files.base_new_version").into();
                                let _ = next;
                            }
                            Ok(next) => {
                                *state = next;
                                changed = true;
                            }
                            Err(error) => {
                                state.error = mochi_i18n::message(
                                    "runtime.files.disk_invalid",
                                    &[("error", (error).to_string())],
                                );
                            }
                        }
                    }
                }
                continue;
            }
            let TabKind::File { path, buffer, .. } = &mut tab.kind else {
                continue;
            };
            let Ok(disk) = std::fs::read_to_string(&*path) else {
                continue;
            };
            if buffer.matches_saved(&disk) {
                continue;
            }
            if buffer.dirty() || buffer.composition().is_some() {
                self.status = mochi_i18n::text("runtime.files.save_new_version").into();
                continue;
            }
            buffer.reload_from_disk(&disk);
            changed = true;
        }
        changed
    }

    /// Explicitly restore an open path from disk. Unlike watcher notifications,
    /// the conflict-reload action is allowed to discard a local draft.
    pub fn reload_file(&mut self, path: &Path) {
        if let Some(message) = self.force_reload_open_path_from_disk(path) {
            self.status = message;
        }
    }

    /// Refresh open tabs after an external write. Identical semantic documents keep
    /// their editor state and undo history; conflicting local drafts remain intact.
    pub fn reload_written_file(&mut self, path: &Path) -> bool {
        let conflict = self.reload_open_path_from_disk(path);
        if !conflict {
            return false;
        }
        self.status = external_edit_conflict_message();
        for tab in &mut self.tabs {
            if !tab.path().is_some_and(|open| same_native_path(open, path)) {
                continue;
            }
            if let TabKind::Viewer {
                content: crate::ui::viewer::Content::Base(state),
                ..
            } = &mut tab.kind
            {
                if state.has_unsaved_changes() || !state.error.is_empty() {
                    state.error = self.status.clone();
                }
            }
        }
        true
    }

    fn reload_open_path_from_disk(&mut self, path: &Path) -> bool {
        let Ok(content) = std::fs::read_to_string(path) else {
            return false;
        };
        let mut conflict = false;
        let mut diagnostics = Vec::new();
        for tab in &mut self.tabs {
            if !tab.path().is_some_and(|open| same_native_path(open, path)) {
                continue;
            }
            match &mut tab.kind {
                TabKind::File { buffer, .. } => {
                    if buffer.matches_saved(&content) {
                        continue;
                    }
                    if buffer.composition().is_some() {
                        conflict = true;
                        continue;
                    }
                    if buffer.text() == content {
                        // The external writer saved the editor's current text.
                        // Mark it clean without replacing the buffer or its undo stack.
                        buffer.mark_saved();
                        continue;
                    }
                    if buffer.dirty() {
                        conflict = true;
                        continue;
                    }
                    buffer.reload_from_disk(&content);
                }
                TabKind::Viewer {
                    content: crate::ui::viewer::Content::MindMap(state),
                    ..
                } => {
                    if content == state.raw {
                        continue;
                    }
                    match crate::ui::mindmap_view::State::parse(&content) {
                        Ok(next) if next.document == state.document => {
                            state.raw = content.clone();
                            state.saved_document = state.document.clone();
                        }
                        Ok(_next) if state.has_unsaved_changes() || state.dragging.is_some() => {
                            conflict = true;
                        }
                        Ok(next) => *state = next,
                        Err(error) => diagnostics.push(mochi_i18n::message(
                            "runtime.files.mindmap_invalid",
                            &[("error", (error).to_string())],
                        )),
                    }
                }
                TabKind::Viewer {
                    content: crate::ui::viewer::Content::Base(state),
                    ..
                } => {
                    if content == state.saved_raw {
                        continue;
                    }
                    match crate::ui::base_view::State::parse(content.clone()) {
                        Ok(next) if next.document == state.document => {
                            state.saved_raw = content.clone();
                            state.saved_document = next.document;
                            state.dirty = false;
                            state.error.clear();
                        }
                        Ok(_next) if state.has_unsaved_changes() => {
                            conflict = true;
                        }
                        Ok(next) => *state = next,
                        Err(error) => {
                            let message = mochi_i18n::message(
                                "runtime.files.file_invalid",
                                &[("error", (error).to_string())],
                            );
                            state.error = message.clone();
                            diagnostics.push(message);
                        }
                    }
                }
                TabKind::Viewer {
                    content: crate::ui::viewer::Content::Canvas(state),
                    ..
                } => match crate::ui::canvas_view::State::parse(&content) {
                    Ok(next) if next.document == state.document => {
                        // Preserve selection, viewport, editor, gesture and undo state.
                    }
                    Ok(next) if !state.ai_edit_ready() => {
                        let _ = next;
                        conflict = true;
                    }
                    Ok(next) => *state = next,
                    Err(error) => diagnostics.push(mochi_i18n::message(
                        "runtime.files.canvas_invalid",
                        &[("error", (error).to_string())],
                    )),
                },
                _ => {}
            }
        }
        if conflict {
            diagnostics.push(external_edit_conflict_message());
        }
        if !diagnostics.is_empty() {
            self.status = diagnostics.join("；");
        }
        conflict
    }

    fn force_reload_open_path_from_disk(&mut self, path: &Path) -> Option<String> {
        let Ok(content) = std::fs::read_to_string(path) else {
            return None;
        };
        let mut diagnostics = Vec::new();
        for tab in &mut self.tabs {
            if !tab.path().is_some_and(|open| same_native_path(open, path)) {
                continue;
            }
            match &mut tab.kind {
                TabKind::File { buffer, .. } => {
                    if buffer.text() == content {
                        // The user explicitly reloaded, so cancel an in-progress IME
                        // preview and accept the current text as saved. Keep its undo
                        // history when the disk already contains the same text.
                        buffer.cancel_composition();
                        buffer.mark_saved();
                        continue;
                    }
                    buffer.reload_from_disk(&content);
                }
                TabKind::Viewer {
                    content: crate::ui::viewer::Content::MindMap(state),
                    ..
                } => match crate::ui::mindmap_view::State::parse(&content) {
                    Ok(next) if next.document == state.document => {
                        // A semantic no-op must not reset selection, viewport or undo.
                        state.raw = content.clone();
                        state.saved_document = state.document.clone();
                    }
                    Ok(next) => *state = next,
                    Err(error) => diagnostics.push(mochi_i18n::message(
                        "runtime.files.mindmap_invalid",
                        &[("error", (error).to_string())],
                    )),
                },
                TabKind::Viewer {
                    content: crate::ui::viewer::Content::Base(state),
                    ..
                } => match crate::ui::base_view::State::parse(content.clone()) {
                    Ok(next) if next.document == state.document => {
                        // Keep the live view state while advancing the saved baseline.
                        state.saved_raw = content.clone();
                        state.saved_document = state.document.clone();
                        state.dirty = false;
                        state.error.clear();
                    }
                    Ok(next) => *state = next,
                    Err(error) => diagnostics.push(mochi_i18n::message(
                        "runtime.files.base_invalid",
                        &[("error", (error).to_string())],
                    )),
                },
                TabKind::Viewer {
                    content: crate::ui::viewer::Content::Canvas(state),
                    ..
                } => match crate::ui::canvas_view::State::parse(&content) {
                    Ok(next) if next.document == state.document => {
                        // The same document keeps selection, editor, gesture and undo.
                    }
                    Ok(next) => *state = next,
                    Err(error) => diagnostics.push(mochi_i18n::message(
                        "runtime.files.canvas_invalid",
                        &[("error", (error).to_string())],
                    )),
                },
                _ => {}
            }
        }
        (!diagnostics.is_empty()).then(|| diagnostics.join("；"))
    }
}

fn tab_needs_external_preservation(tab: &OpenTab) -> bool {
    tab.dirty()
        || tab
            .buffer()
            .is_some_and(|buffer| buffer.composition().is_some())
        || matches!(
            &tab.kind,
            TabKind::Viewer {
                content: crate::ui::viewer::Content::MindMap(state),
                ..
            } if state.dragging.is_some()
        )
        || matches!(
            &tab.kind,
            TabKind::Viewer {
                content: crate::ui::viewer::Content::Canvas(state),
                ..
            } if !state.ai_edit_ready()
        )
}

fn external_edit_conflict_message() -> String {
    mochi_i18n::text("runtime.files.unsaved_new_version").into()
}

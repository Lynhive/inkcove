//! 文档内嵌多维表格链接视图（:::mochi-base { source, viewId } :::）的加载、渲染、交互与双开实时同步。
use super::*;

pub(crate) struct LinkedBaseEntry {
    pub path: PathBuf,
    pub view_id: Option<String>,
    pub last_rect: Rect,
    pub disk_mtime: Option<std::time::SystemTime>,
    pub state: crate::ui::base_view::State,
}

/// 所有文档内嵌多维表格的状态与当前布局。
#[derive(Default)]
pub(super) struct State {
    pub(super) entries: HashMap<String, LinkedBaseEntry>,
    pub(super) rects: Vec<(Rect, String)>,
    active: Option<String>,
}

impl State {
    pub(super) fn active_key(&self) -> Option<&str> {
        self.active.as_deref()
    }

    pub(super) fn take_active(&mut self) -> Option<String> {
        self.active.take()
    }

    pub(super) fn set_active(&mut self, key: Option<String>) {
        self.active = key;
    }
}

pub(crate) fn canonical_base_path_key(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    mochi_core::paths::path_key(&resolved)
}

fn clamp_state_indices(state: &mut base_view::State) {
    let field_len = state.table().fields.len();
    let record_len = state.table().records.len();
    if let Some((r, f)) = state.selected {
        if r >= record_len || f >= field_len {
            state.selected = None;
            state.selection_end = None;
        }
    }
    if let Some((r, f)) = state.selection_end {
        if r >= record_len || f >= field_len {
            state.selection_end = None;
        }
    }
    if let Some(d) = state.detail {
        if d >= record_len {
            state.detail = None;
        }
    }
}

fn key_belongs_to_host_doc(key: &str, host_path: &Path) -> bool {
    let prefix = format!("{}::", canonical_base_path_key(host_path));
    key.starts_with(&prefix)
}

fn apply_document_preserving_navigation(
    state: &mut base_view::State,
    next_doc: &mochi_core::base::BaseDocument,
    preferred_view_id: Option<&str>,
) {
    let prev_active_table = state.document.active_table_id.clone();
    let prev_views: HashMap<String, Option<String>> = state
        .document
        .tables
        .iter()
        .map(|t| (t.id.clone(), t.active_view_id.clone()))
        .collect();
    state.document = next_doc.clone();
    let mut restored_table = false;
    if let Some(tid) = prev_active_table {
        if state.document.tables.iter().any(|t| t.id == tid) {
            state.document.active_table_id = Some(tid);
            restored_table = true;
        }
    }
    for table in &mut state.document.tables {
        if let Some(Some(vid)) = prev_views.get(&table.id) {
            if table.views.iter().any(|v| &v.id == vid) {
                table.active_view_id = Some(vid.clone());
                continue;
            }
        }
        if let Some(vid) = preferred_view_id {
            if table.views.iter().any(|v| v.id == vid) {
                table.active_view_id = Some(vid.to_string());
                if !restored_table {
                    state.document.active_table_id = Some(table.id.clone());
                }
            }
        }
    }
    clamp_state_indices(state);
}

impl App {
    pub(super) fn active_linked_base_key(&self) -> Option<&str> {
        let key = self.linked_base.active_key()?;
        let active_path = self.active_file_path()?;
        (self.state.view == WorkspaceView::Editor
            && self.content() == MainContent::Document
            && key_belongs_to_host_doc(key, &active_path)
            && self.linked_base.entries.contains_key(key))
        .then_some(key)
    }

    pub(super) fn deactivate_active_linked_base(&mut self) {
        if let Some(active_key) = self.linked_base.take_active() {
            self.close_inactive_linked_base_key(&active_key);
        }
        if matches!(self.focus, Focus::BaseCell | Focus::BaseDetailBody) {
            self.focus = Focus::Main;
        }
    }

    pub(super) fn active_base_target(&self) -> Option<(&Path, &base_view::State, Rect)> {
        if self.state.view == WorkspaceView::Editor {
            if let Some((path, viewer::Content::Base(state))) = self.viewer_tab() {
                let area = if state.detail.is_some() {
                    self.renderer.viewport()
                } else {
                    self.editor_area
                };
                return Some((path, state, area));
            }
        }
        let key = self.active_linked_base_key()?;
        let entry = self.linked_base.entries.get(key)?;
        let rect = self
            .linked_base
            .rects
            .iter()
            .find(|(_, k)| k == key)
            .map(|(r, _)| *r)
            .unwrap_or(entry.last_rect);
        let area = if entry.state.detail.is_some() {
            self.renderer.viewport()
        } else {
            rect
        };
        Some((entry.path.as_path(), &entry.state, area))
    }

    pub(super) fn active_base_state(&self) -> Option<&base_view::State> {
        self.active_base_target().map(|(_, state, _)| state)
    }

    pub(super) fn active_base_path_and_state(&self) -> Option<(&Path, &base_view::State)> {
        self.active_base_target()
            .map(|(path, state, _)| (path, state))
    }

    pub(super) fn active_base_state_mut(&mut self) -> Option<&mut base_view::State> {
        if self.state.view == WorkspaceView::Editor
            && matches!(
                self.shell.active().map(|t| &t.kind),
                Some(TabKind::Viewer {
                    content: viewer::Content::Base(_),
                    ..
                })
            )
        {
            return match self.viewer_content_mut() {
                Some(viewer::Content::Base(state)) => Some(state),
                _ => None,
            };
        }
        if let Some(key) = self.active_linked_base_key().map(str::to_owned) {
            return self
                .linked_base
                .entries
                .get_mut(&key)
                .map(|entry| &mut entry.state);
        }
        None
    }

    pub(super) fn base_date_time_open(&self) -> bool {
        self.active_base_state()
            .is_some_and(|state| state.date_time_input_active())
    }

    pub(super) fn base_menu_open(&self) -> bool {
        self.state.view == WorkspaceView::Editor
            && self
                .active_base_state()
                .is_some_and(|state| state.menu_input_active())
    }

    pub(super) fn after_active_base_mutation(&mut self) {
        if self.state.view == WorkspaceView::Editor {
            if let Some((path, viewer::Content::Base(_))) = self.viewer_tab() {
                let path = path.to_path_buf();
                if self.sync_folder_base_mutations(&path) {
                    self.sync_linked_bases_from_open_tab(&path);
                    return;
                }
                self.sync_linked_bases_from_open_tab(&path);
                self.schedule_autosave();
                return;
            }
        }
        if let Some(key) = self.active_linked_base_key().map(str::to_owned) {
            if let Some(path) = self.linked_base.entries.get(&key).map(|e| e.path.clone()) {
                let _ = self.sync_folder_base_mutations(&path);
            }
        }
        self.persist_active_linked_base();
    }

    pub(super) fn sync_linked_bases_from_open_tab(&mut self, target_path: &Path) {
        let target_key = canonical_base_path_key(target_path);
        let snapshot = self.shell.tabs().iter().find_map(|tab| match &tab.kind {
            TabKind::Viewer {
                path,
                content: viewer::Content::Base(state),
            } if canonical_base_path_key(path) == target_key => Some((
                state.document.clone(),
                state.saved_document.clone(),
                state.saved_raw.clone(),
            )),
            _ => None,
        });
        let Some((doc, saved_doc, saved_raw)) = snapshot else {
            return;
        };
        let mtime = std::fs::metadata(target_path)
            .and_then(|m| m.modified())
            .ok();
        for entry in self.linked_base.entries.values_mut() {
            if canonical_base_path_key(&entry.path) == target_key {
                apply_document_preserving_navigation(
                    &mut entry.state,
                    &doc,
                    entry.view_id.as_deref(),
                );
                entry.state.saved_document = saved_doc.clone();
                entry.state.saved_raw = saved_raw.clone();
                entry.state.dirty = false;
                entry.state.error.clear();
                if mtime.is_some() {
                    entry.disk_mtime = mtime;
                }
            }
        }
    }

    pub(super) fn sync_linked_bases_with_open_tabs(&mut self) {
        if self.linked_base.entries.is_empty() {
            return;
        }
        let open_paths: Vec<PathBuf> = self
            .shell
            .tabs()
            .iter()
            .filter_map(|tab| match &tab.kind {
                TabKind::Viewer {
                    path,
                    content: viewer::Content::Base(_),
                } => Some(path.clone()),
                _ => None,
            })
            .collect();
        for path in open_paths {
            self.sync_linked_bases_from_open_tab(&path);
        }
    }

    pub(super) fn persist_active_linked_base(&mut self) {
        let Some(key) = self.linked_base.active_key().map(str::to_owned) else {
            return;
        };
        let needs_write = self
            .linked_base
            .entries
            .get(&key)
            .is_some_and(|entry| entry.state.dirty || entry.state.has_unsaved_changes());
        if needs_write {
            let _ = self.persist_linked_base(&key);
        }
    }

    pub(super) fn persist_linked_base_by_path(&mut self, target_path: &Path) -> bool {
        let target_key = canonical_base_path_key(target_path);
        if let Some(active_key) = self.linked_base.active_key().map(str::to_owned) {
            if self
                .linked_base
                .entries
                .get(&active_key)
                .is_some_and(|entry| canonical_base_path_key(&entry.path) == target_key)
            {
                return self.persist_linked_base(&active_key);
            }
        }
        let found = self
            .linked_base
            .entries
            .iter()
            .find(|(_, entry)| canonical_base_path_key(&entry.path) == target_key)
            .map(|(k, _)| k.clone());
        found.is_some_and(|k| self.persist_linked_base(&k))
    }

    pub(super) fn persist_linked_base(&mut self, key: &str) -> bool {
        let Some((path, doc)) = self
            .linked_base
            .entries
            .get(key)
            .map(|entry| (entry.path.clone(), entry.state.document.clone()))
        else {
            return false;
        };
        let raw = match mochi_core::base::serialize_base_document(&doc) {
            Ok(raw) => raw,
            Err(error) => {
                if let Some(entry) = self.linked_base.entries.get_mut(key) {
                    entry.state.error = error.to_string();
                }
                return false;
            }
        };
        if let Err(error) = mochi_core::files::FileService::new().write_file_safe(&path, &raw) {
            if let Some(entry) = self.linked_base.entries.get_mut(key) {
                entry.state.error = error.to_string();
            }
            return false;
        }
        if let Some(ws) = self.shell.workspace() {
            ws.git.mark_write(path.clone());
        }
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let target_canon = canonical_base_path_key(&path);
        for (entry_key, entry) in &mut self.linked_base.entries {
            if canonical_base_path_key(&entry.path) != target_canon {
                continue;
            }
            if entry_key != key {
                apply_document_preserving_navigation(
                    &mut entry.state,
                    &doc,
                    entry.view_id.as_deref(),
                );
            }
            entry.state.saved_document = doc.clone();
            entry.state.saved_raw = raw.clone();
            entry.state.dirty = false;
            entry.state.error.clear();
            entry.disk_mtime = mtime;
        }
        for tab in self.shell.tabs_mut() {
            if let TabKind::Viewer {
                path: tab_path,
                content: viewer::Content::Base(tab_state),
            } = &mut tab.kind
            {
                if canonical_base_path_key(tab_path) == target_canon {
                    apply_document_preserving_navigation(tab_state, &doc, None);
                    tab_state.saved_document = doc.clone();
                    tab_state.saved_raw = raw.clone();
                    tab_state.dirty = false;
                    tab_state.error.clear();
                }
            }
        }
        self.invalidate_main();
        true
    }

    fn refresh_linked_base_entry(&mut self, key: &str) {
        let Some(path) = self.linked_base.entries.get(key).map(|e| e.path.clone()) else {
            return;
        };
        let target_canon = canonical_base_path_key(&path);
        let open_tab_snapshot = self.shell.tabs().iter().find_map(|tab| match &tab.kind {
            TabKind::Viewer {
                path: tab_path,
                content: viewer::Content::Base(tab_state),
            } if canonical_base_path_key(tab_path) == target_canon => Some((
                tab_state.document.clone(),
                tab_state.saved_document.clone(),
                tab_state.saved_raw.clone(),
            )),
            _ => None,
        });
        let Some(entry) = self.linked_base.entries.get_mut(key) else {
            return;
        };
        if entry.state.inline_edit.is_some() || entry.state.dirty {
            return;
        }
        if let Some((tab_doc, tab_saved_doc, tab_saved_raw)) = open_tab_snapshot {
            if !mochi_core::base::same_document_content(&entry.state.document, &tab_doc) {
                apply_document_preserving_navigation(
                    &mut entry.state,
                    &tab_doc,
                    entry.view_id.as_deref(),
                );
            }
            entry.state.saved_document = tab_saved_doc;
            entry.state.saved_raw = tab_saved_raw;
            return;
        }
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if mtime.is_some() && mtime != entry.disk_mtime {
            entry.disk_mtime = mtime;
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if raw != entry.state.saved_raw {
                    if let Ok(mut parsed) = mochi_core::base::parse_base_document(&raw) {
                        let mut synced_raw = raw.clone();
                        if let Some(folder) =
                            mochi_core::folder_base::bound_folder_path(&path, &parsed)
                        {
                            let before = parsed.clone();
                            mochi_core::folder_base::set_folder_base_self_file(&path, &mut parsed);
                            let synced = mochi_core::folder_base::sync_folder_to_base_dir(
                                &folder,
                                &mut parsed,
                                |_| None,
                            );
                            if synced || !mochi_core::base::same_document_content(&before, &parsed)
                            {
                                if let Ok(r) = mochi_core::base::serialize_base_document(&parsed) {
                                    if r != raw {
                                        let _ = mochi_core::files::FileService::new()
                                            .write_file_safe(&path, &r)
                                            .or_else(|_| std::fs::write(&path, &r));
                                        entry.disk_mtime = std::fs::metadata(&path)
                                            .and_then(|m| m.modified())
                                            .ok();
                                    }
                                    synced_raw = r;
                                }
                            }
                        }
                        apply_document_preserving_navigation(
                            &mut entry.state,
                            &parsed,
                            entry.view_id.as_deref(),
                        );
                        entry.state.saved_document = parsed;
                        entry.state.saved_raw = synced_raw;
                        entry.state.dirty = false;
                        entry.state.error.clear();
                    }
                }
            }
        }
    }

    pub(super) fn paint_linked_bases(&mut self, area: Rect, scroll: f32, p: &Palette) {
        self.linked_base.rects.clear();
        let pad_left = crate::ui::editor_preferences::current().padding_left;
        let width_total = crate::ui::document::content_width(area);
        let mut items = Vec::new();
        for line in self.doc.layout_lines() {
            if line.decoration != crate::ui::document::Decoration::LinkedBase {
                continue;
            }
            let rect = Rect::from_size(
                area.left + pad_left + line.x,
                area.top + line.y - scroll,
                (width_total - line.x * 2.0).max(40.0),
                line.height,
            );
            let source = line
                .runs
                .first()
                .map(|r| r.text.as_str())
                .unwrap_or("")
                .to_string();
            let view_id = line
                .runs
                .get(1)
                .map(|r| r.text.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if !source.is_empty() {
                items.push((rect, source, view_id));
            }
        }
        if items.is_empty() {
            return;
        }
        let host_doc_key = self
            .active_file_path()
            .map(|path| canonical_base_path_key(&path))
            .unwrap_or_default();
        let mut occurrence_counts: HashMap<(String, String), usize> = HashMap::new();
        self.list.push_clip(area);
        for (rect, source, view_id) in items {
            let Some(resolved) = self.resolve_linked_base_path(&source) else {
                continue;
            };
            let resolved_canon = canonical_base_path_key(&resolved);
            let view_tag = view_id.clone().unwrap_or_default();
            let occ = occurrence_counts
                .entry((resolved_canon.clone(), view_tag.clone()))
                .and_modify(|n| *n += 1)
                .or_insert(0);
            let key = format!("{host_doc_key}::{resolved_canon}::{view_tag}#{occ}");
            if rect.intersect(&area).is_empty() {
                if let Some(entry) = self.linked_base.entries.get_mut(&key) {
                    entry.last_rect = rect;
                }
                continue;
            }
            if !self.linked_base.entries.contains_key(&key) {
                let open_tab_raw = self.shell.tabs().iter().find_map(|tab| match &tab.kind {
                    TabKind::Viewer {
                        path: tab_path,
                        content: viewer::Content::Base(tab_state),
                    } if canonical_base_path_key(tab_path) == resolved_canon => Some((
                        tab_state.document.clone(),
                        tab_state.saved_document.clone(),
                        tab_state.saved_raw.clone(),
                    )),
                    _ => None,
                });
                let mtime = std::fs::metadata(&resolved).and_then(|m| m.modified()).ok();
                let loaded_state = if let Some((doc, saved_doc, saved_raw)) = open_tab_raw {
                    crate::ui::base_view::State::parse(saved_raw.clone())
                        .or_else(|_| {
                            mochi_core::base::serialize_base_document(&doc)
                                .and_then(crate::ui::base_view::State::parse)
                        })
                        .ok()
                        .map(|mut s| {
                            s.document = doc;
                            s.saved_document = saved_doc;
                            s.saved_raw = saved_raw;
                            (s, false)
                        })
                } else {
                    let mut synced_on_load = false;
                    let loaded = std::fs::read_to_string(&resolved)
                        .ok()
                        .and_then(|raw| crate::ui::base_view::State::parse(raw).ok())
                        .map(|mut state| {
                            if let Some(folder) = mochi_core::folder_base::bound_folder_path(
                                &resolved,
                                &state.document,
                            ) {
                                let before = state.document.clone();
                                mochi_core::folder_base::set_folder_base_self_file(
                                    &resolved,
                                    &mut state.document,
                                );
                                let synced = mochi_core::folder_base::sync_folder_to_base_dir(
                                    &folder,
                                    &mut state.document,
                                    |_| None,
                                );
                                if synced
                                    || !mochi_core::base::same_document_content(
                                        &before,
                                        &state.document,
                                    )
                                {
                                    state.saved_document = state.document.clone();
                                    if let Ok(synced_raw) =
                                        mochi_core::base::serialize_base_document(&state.document)
                                    {
                                        if synced_raw != state.saved_raw {
                                            let _ = mochi_core::files::FileService::new()
                                                .write_file_safe(&resolved, &synced_raw)
                                                .or_else(|_| {
                                                    std::fs::write(&resolved, &synced_raw)
                                                });
                                            synced_on_load = true;
                                        }
                                        state.saved_raw = synced_raw;
                                    }
                                }
                            }
                            state
                        });
                    loaded.map(|s| (s, synced_on_load))
                };
                if let Some((mut state, synced_on_load)) = loaded_state {
                    let final_mtime = if synced_on_load {
                        std::fs::metadata(&resolved).and_then(|m| m.modified()).ok()
                    } else {
                        mtime
                    };
                    if let Some(vid) = view_id.as_deref() {
                        if let Some(table) = state
                            .document
                            .tables
                            .iter_mut()
                            .find(|t| t.views.iter().any(|v| v.id == vid))
                        {
                            table.active_view_id = Some(vid.to_string());
                            state.document.active_table_id = Some(table.id.clone());
                        }
                    }
                    self.linked_base.entries.insert(
                        key.clone(),
                        LinkedBaseEntry {
                            path: resolved,
                            view_id,
                            last_rect: rect,
                            disk_mtime: final_mtime,
                            state,
                        },
                    );
                }
            } else {
                self.refresh_linked_base_entry(&key);
            }
            if let Some(entry) = self.linked_base.entries.get_mut(&key) {
                entry.last_rect = rect;
                let lay = crate::ui::base_view::layout(&entry.state, rect);
                crate::ui::base_view::paint(&mut self.list, rect, &entry.state, &lay, p);
                self.linked_base.rects.push((rect, key));
            }
        }
        self.list.pop_clip();
    }

    pub(super) fn linked_base_contains(&self, x: f32, y: f32) -> bool {
        self.editor_area.contains(x, y)
            && self
                .linked_base
                .rects
                .iter()
                .any(|(rect, _)| rect.contains(x, y))
    }

    fn close_inactive_linked_base_key(&mut self, key: &str) {
        if let Some(entry) = self.linked_base.entries.get_mut(key) {
            let _ = entry.state.commit_inline_edit();
            entry.state.close_popup();
        }
        let needs_write = self
            .linked_base
            .entries
            .get(key)
            .is_some_and(|e| e.state.dirty || e.state.has_unsaved_changes());
        if needs_write {
            let _ = self.persist_linked_base(key);
        }
    }

    pub(super) fn activate_linked_base_at(&mut self, x: f32, y: f32) -> bool {
        if self.state.view != WorkspaceView::Editor
            || self.content() != MainContent::Document
            || !self.editor_area.contains(x, y)
        {
            return false;
        }
        let Some((rect, key)) = self
            .linked_base
            .rects
            .iter()
            .find(|(r, _)| r.contains(x, y))
            .cloned()
        else {
            return false;
        };
        if let Some(prev) = self
            .linked_base
            .active_key()
            .map(str::to_owned)
            .filter(|prev| prev != &key)
        {
            self.close_inactive_linked_base_key(&prev);
        }
        if let Some(entry) = self.linked_base.entries.get_mut(&key) {
            entry.last_rect = rect;
        }
        self.linked_base.set_active(Some(key));
        true
    }

    pub(super) fn deactivate_linked_base_if_outside(&mut self, x: f32, y: f32) {
        let Some(active_key) = self.linked_base.active_key().map(str::to_owned) else {
            return;
        };
        if self.base_detail_open() {
            return;
        }
        if self.editor_area.contains(x, y)
            && self
                .linked_base
                .rects
                .iter()
                .any(|(r, k)| k == &active_key && r.contains(x, y))
        {
            return;
        }
        if self.state.right_sidebar_visible()
            && self.state.right_panel == RightPanel::BaseCellEditor
        {
            let chrome = self.build_chrome();
            if chrome.tree.rect(chrome.right_sidebar_body).contains(x, y) {
                return;
            }
        }
        self.close_inactive_linked_base_key(&active_key);
        self.linked_base.set_active(None);
        if self.focus == Focus::BaseCell {
            self.focus = Focus::Main;
        }
        self.invalidate_main();
    }

    pub(super) fn on_linked_base_click(&mut self, x: f32, y: f32) -> bool {
        if !self.activate_linked_base_at(x, y) {
            return false;
        }
        let Some(key) = self.linked_base.active_key().map(str::to_owned) else {
            return false;
        };
        let (captured, rect, hit, needs_persist) = {
            let Some(entry) = self.linked_base.entries.get_mut(&key) else {
                return false;
            };
            let rect = entry.last_rect;
            let captured = entry.state.pointer_down(rect, x, y);
            let hit = if captured {
                None
            } else {
                crate::ui::base_view::layout(&entry.state, rect).hit(x, y)
            };
            let needs_persist = entry.state.dirty || entry.state.has_unsaved_changes();
            (captured, rect, hit, needs_persist)
        };
        let _ = rect;
        if needs_persist {
            let _ = self.persist_linked_base(&key);
        }
        if captured {
            self.invalidate_main();
            return true;
        }
        if let Some(hit) = hit {
            self.on_base_click_at(hit, x, y);
        } else if self.focus == Focus::BaseCell {
            self.focus = Focus::Main;
        }
        if let Some(entry) = self.linked_base.entries.get_mut(&key) {
            if !entry.state.dragging() {
                let _ = entry.state.pointer_up();
            }
        }
        self.invalidate_main();
        true
    }

    pub(super) fn on_linked_base_pointer(&mut self, x: f32, y: f32) -> bool {
        if self.state.view != WorkspaceView::Editor
            || self.content() != MainContent::Document
            || self.overlays.dialog.is_some()
            || self.overlays.menu.is_some()
            || self.overlays.search.is_some()
            || self.overlays.command.is_some()
        {
            return false;
        }
        if let Some(key) = self.active_linked_base_key().map(str::to_owned) {
            let is_dragging_or_detail = self
                .linked_base
                .entries
                .get(&key)
                .is_some_and(|e| e.state.dragging() || e.state.detail.is_some());
            if is_dragging_or_detail {
                let viewport = self.renderer.viewport();
                return self.linked_base.entries.get_mut(&key).is_some_and(|entry| {
                    let area = if entry.state.detail.is_some() {
                        viewport
                    } else {
                        entry.last_rect
                    };
                    entry.state.pointer(area, x, y)
                });
            }
        }
        let hovered_key = if self.editor_area.contains(x, y) {
            self.linked_base
                .rects
                .iter()
                .find(|(r, _)| r.contains(x, y))
                .cloned()
        } else {
            None
        };
        let mut changed = false;
        let target_key = hovered_key.as_ref().map(|(_, k)| k.as_str());
        for (k, entry) in &mut self.linked_base.entries {
            if Some(k.as_str()) != target_key {
                changed |= entry.state.pointer_leave();
            }
        }
        if let Some((rect, key)) = hovered_key {
            if let Some(entry) = self.linked_base.entries.get_mut(&key) {
                entry.last_rect = rect;
                changed |= entry.state.pointer(rect, x, y);
            }
        }
        changed
    }

    pub(super) fn linked_base_dragging(&self) -> bool {
        self.active_linked_base_key()
            .and_then(|key| self.linked_base.entries.get(key))
            .is_some_and(|entry| entry.state.dragging())
    }

    pub(super) fn end_linked_base_drag(&mut self) -> Option<(base_view::Hit, f32, f32)> {
        let key = self.active_linked_base_key().map(str::to_owned)?;
        let (saved, deferred) = {
            let entry = self.linked_base.entries.get_mut(&key)?;
            let saved = entry.state.end_drag();
            let _ = entry.state.pointer_up();
            let deferred = entry.state.take_deferred_board_click();
            let needs_persist = saved || entry.state.dirty || entry.state.has_unsaved_changes();
            (needs_persist, deferred)
        };
        if saved {
            if let Some(path) = self.linked_base.entries.get(&key).map(|e| e.path.clone()) {
                let _ = self.sync_folder_base_mutations(&path);
            }
            let _ = self.persist_linked_base(&key);
        }
        deferred
    }

    pub(super) fn on_linked_base_wheel(&mut self, x: f32, y: f32, notches: f32) -> bool {
        if !self.editor_area.contains(x, y) {
            return false;
        }
        let Some((rect, key)) = self
            .linked_base
            .rects
            .iter()
            .find(|(r, _)| r.contains(x, y))
            .cloned()
        else {
            return false;
        };
        let shift = shift_down();
        let Some(entry) = self.linked_base.entries.get_mut(&key) else {
            return false;
        };
        entry.last_rect = rect;
        if entry.state.has_popup() {
            entry.state.scroll(rect, notches, shift);
            self.invalidate_main();
            return true;
        }
        let before_x = entry.state.scroll_x;
        let before_y = entry.state.scroll_y;
        entry.state.scroll(rect, notches, shift);
        let moved = (entry.state.scroll_x - before_x).abs() > 0.01
            || (entry.state.scroll_y - before_y).abs() > 0.01;
        if moved {
            self.invalidate_main();
        }
        moved
    }

    pub(super) fn base_cursor_for_state(
        state: &base_view::State,
        area: Rect,
        x: f32,
        y: f32,
    ) -> Option<windows::core::PCWSTR> {
        let hit = base_view::layout(state, area).hit(x, y);
        if state.scrollbar_dragging()
            || matches!(
                hit,
                Some(base_view::Hit::ScrollTrack | base_view::Hit::ScrollThumb)
            )
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_ARROW);
        }
        if state.fill_dragging() || matches!(hit, Some(base_view::Hit::FillHandle)) {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_CROSS);
        }
        if state.top_bar_resizing() || matches!(hit, Some(base_view::Hit::TopBarResize)) {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_SIZENS);
        }
        if state.board_card_dragging() {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_SIZEALL);
        }
        if state.dragging() || matches!(hit, Some(base_view::Hit::Resize(_))) {
            return Some(platform::CURSOR_RESIZE_HORIZONTAL);
        }
        if matches!(
            hit,
            Some(base_view::Hit::AnchoredInput | base_view::Hit::TopBarInput)
        ) {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
        }
        if matches!(hit, Some(base_view::Hit::ExportXlsx)) && state.exporting {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_ARROW);
        }
        if matches!(
            hit,
            Some(
                base_view::Hit::Menu(_)
                    | base_view::Hit::TopBarExpand
                    | base_view::Hit::CellEditMode(_)
                    | base_view::Hit::GridAddRow
                    | base_view::Hit::GridAddField
                    | base_view::Hit::BoardAddRecord(_)
                    | base_view::Hit::Record(_)
            )
        ) || state.toolbar_tooltip(area, x, y).is_some()
        {
            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
        }
        None
    }

    pub(super) fn linked_base_cursor(&self, x: f32, y: f32) -> Option<windows::core::PCWSTR> {
        if let Some(key) = self.active_linked_base_key() {
            if let Some(entry) = self.linked_base.entries.get(key) {
                if entry.state.dragging() {
                    return Self::base_cursor_for_state(&entry.state, entry.last_rect, x, y)
                        .or(Some(windows::Win32::UI::WindowsAndMessaging::IDC_ARROW));
                }
            }
        }
        if !self.editor_area.contains(x, y) {
            return None;
        }
        let (rect, key) = self
            .linked_base
            .rects
            .iter()
            .find(|(r, _)| r.contains(x, y))?;
        let entry = self.linked_base.entries.get(key)?;
        Self::base_cursor_for_state(&entry.state, *rect, x, y)
            .or(Some(windows::Win32::UI::WindowsAndMessaging::IDC_ARROW))
    }

    pub(super) fn resolve_linked_base_path(&self, source: &str) -> Option<PathBuf> {
        if let Some(reference) = mochi_core::object_reference::ObjectReference::parse(source) {
            let root = self.shell.workspace().map(|ws| ws.root.as_path());
            if let Some(resolved) = reference.resolve_path(root) {
                if resolved.exists() {
                    return Some(resolved);
                }
            }
        }
        let p = PathBuf::from(source);
        if p.is_absolute() && p.exists() {
            return Some(p);
        }
        if let Some(active) = self.shell.active() {
            if let Some(parent) = active.path().and_then(|p| p.parent()) {
                let rel = parent.join(source);
                if rel.exists() {
                    return Some(rel);
                }
            }
        }
        if let Some(ws) = self.shell.workspace() {
            let rel = ws.root.join(source);
            if rel.exists() {
                return Some(rel);
            }
        }
        None
    }
}

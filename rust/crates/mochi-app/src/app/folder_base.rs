//! 文件夹即多维表格（Folder-as-Base）在宿主层的打开、双向写回、外部变更刷新与详情下半屏正文直编。
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::*;

impl App {
    /// 右键任意目录 →「以多维表格视图打开」：初始化/同步 `<folder>/.folder.mcb` 并在主视图打开。
    pub(super) fn open_folder_as_base(&mut self, folder: &Path) {
        if !folder.is_dir() {
            return;
        }
        let _ = self.shell.save_dirty_tabs();
        match mochi_core::folder_base::ensure_folder_base_sidecar(folder) {
            Ok((sidecar_path, _)) => {
                self.open_file_from_ui(&sidecar_path);
                self.state.view = WorkspaceView::Editor;
                self.refresh_open_folder_bases();
                self.invalidate_main();
                self.sync_state();
            }
            Err(error) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    error.to_string(),
                );
            }
        }
    }

    /// 新建 `.mcb` 时选择「绑定本地文件夹」数据源模板。
    pub(super) fn create_folder_projection_base_from_dialog(&mut self, parent: &Path, name: &str) {
        let target = parent.join(name);
        if target.exists() {
            if let Some(d) = self.overlays.dialog.as_mut() {
                d.error = mochi_i18n::message(
                    "runtime.save.target_exists",
                    &[("arg1", target.display().to_string())],
                );
            }
            return;
        }
        #[cfg(test)]
        let picked = Some(parent.to_path_buf());
        #[cfg(not(test))]
        let picked = crate::platform::pick_folder(HWND(self.hwnd_raw as *mut _));
        let Some(bound_folder) = picked else {
            return;
        };
        self.create_folder_projection_base_for_folder(parent, name, &bound_folder);
    }

    pub(super) fn create_folder_projection_base_for_folder(
        &mut self,
        parent: &Path,
        name: &str,
        bound_folder: &Path,
    ) {
        let _ = self.shell.save_dirty_tabs();
        let target = parent.join(name);
        if target.exists() {
            if let Some(d) = self.overlays.dialog.as_mut() {
                d.error = mochi_i18n::message(
                    "runtime.save.target_exists",
                    &[("arg1", target.display().to_string())],
                );
            }
            return;
        }
        let doc =
            match mochi_core::folder_base::build_folder_base_document_for(parent, bound_folder) {
                Ok(mut doc) => {
                    mochi_core::folder_base::set_folder_base_self_file(&target, &mut doc);
                    if let Some(stem) = Path::new(name).file_stem().and_then(|s| s.to_str()) {
                        if let Some(first_table) = doc.tables.first_mut() {
                            first_table.name = stem.to_owned();
                        }
                    }
                    doc
                }
                Err(error) => {
                    if let Some(d) = self.overlays.dialog.as_mut() {
                        d.error = error.to_string();
                    }
                    return;
                }
            };
        let raw = match mochi_core::base::serialize_base_document(&doc) {
            Ok(raw) => raw,
            Err(error) => {
                if let Some(d) = self.overlays.dialog.as_mut() {
                    d.error = error.to_string();
                }
                return;
            }
        };
        if let Err(error) = mochi_core::files::FileService::new().write_file_safe(&target, &raw) {
            if let Some(d) = self.overlays.dialog.as_mut() {
                d.error = error.to_string();
            }
            return;
        }
        if let Some(git) = self.shell.git() {
            git.mark_write(target.clone());
        }
        self.shell.expand(parent);
        self.shell.refresh_tree();
        self.close_dialog();
        self.open_file_from_ui(&target);
        self.state.view = WorkspaceView::Editor;
        self.invalidate_main();
        self.sync_state();
    }

    fn collect_open_note_buffers(&self) -> HashMap<String, String> {
        let mut map = HashMap::new();
        for tab in self.shell.tabs() {
            if let TabKind::File { path, buffer, .. } = &tab.kind {
                map.insert(
                    linked_base::canonical_base_path_key(path),
                    buffer.text().to_owned(),
                );
            }
        }
        map
    }

    /// 当用户在多维表格（或内嵌链接视图）中修改了绑定文件夹的表数据（看板拖拽、单元格编辑、增删行、改文件名）时，
    /// 立即把差异同步回文件夹内对应的 `.md / .mc` 文件与已打开标签页。
    pub(super) fn sync_folder_base_mutations(&mut self, base_path: &Path) -> bool {
        let target_key = linked_base::canonical_base_path_key(base_path);
        let snapshot = self
            .shell
            .tabs()
            .iter()
            .find_map(|tab| match &tab.kind {
                TabKind::Viewer {
                    path,
                    content: viewer::Content::Base(state),
                } if linked_base::canonical_base_path_key(path) == target_key => {
                    Some((state.saved_document.clone(), state.document.clone()))
                }
                _ => None,
            })
            .or_else(|| {
                self.linked_base
                    .entries
                    .values()
                    .find(|e| linked_base::canonical_base_path_key(&e.path) == target_key)
                    .map(|e| (e.state.saved_document.clone(), e.state.document.clone()))
            });

        let Some((prev_doc, mut next_doc)) = snapshot else {
            return false;
        };
        let Some(folder) = mochi_core::folder_base::bound_folder_path(base_path, &next_doc) else {
            return false;
        };

        // 先把详情下半屏尚未落盘的正文修改刷盘，避免随后改写 Frontmatter 时读到旧正文
        let _ = self.commit_active_base_detail_body();

        let live_buffers = self.collect_open_note_buffers();
        let plan = mochi_core::folder_base::plan_base_mutations_to_folder(
            &folder,
            &prev_doc,
            &mut next_doc,
            |p| {
                live_buffers
                    .get(&linked_base::canonical_base_path_key(p))
                    .cloned()
            },
        );

        let mut tree_dirty = plan.tree_structure_changed();
        for del_path in &plan.deletes {
            if let Some(ws_root) = self.shell.workspace().map(|ws| ws.root.clone()) {
                let _ = mochi_core::time_machine::archive_to_workspace_trash(&ws_root, del_path);
            }
            let moved_to_recycle_bin = if self.hwnd_raw != 0 {
                crate::platform::move_to_trash(HWND(self.hwnd_raw as *mut _), del_path).is_ok()
            } else {
                false
            };
            if !moved_to_recycle_bin && del_path.exists() {
                let _ = std::fs::remove_file(del_path);
            }
            self.shell.accept_external_delete(del_path);
        }
        for (from, to) in &plan.renames {
            if !from.exists() || from == to {
                continue;
            }
            let is_case_only = from
                .to_string_lossy()
                .eq_ignore_ascii_case(&to.to_string_lossy());
            if is_case_only {
                let ext = to
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| format!(".{e}"))
                    .unwrap_or_default();
                let tmp = from.with_file_name(format!(
                    ".mochi-case-rename-{}{}",
                    mochi_core::paths::random_base36(6),
                    ext
                ));
                if self.shell.move_path(from, &tmp).is_ok() {
                    if self.shell.move_path(&tmp, to).is_err() {
                        let _ = std::fs::rename(&tmp, to);
                    }
                } else {
                    let _ = std::fs::rename(from, &tmp).and_then(|_| std::fs::rename(&tmp, to));
                }
            } else if self.shell.move_path(from, to).is_err() {
                let _ = std::fs::rename(from, to);
            }
        }
        for (target_path, content) in &plan.writes {
            let existed = target_path.exists();
            if mochi_core::files::FileService::new()
                .write_file_safe(target_path, content)
                .is_ok()
            {
                self.shell.accept_written_text(target_path, content);
                if !existed {
                    tree_dirty = true;
                }
            }
        }

        let Ok(raw) = mochi_core::base::serialize_base_document(&next_doc) else {
            return false;
        };
        let _ = mochi_core::files::FileService::new().write_file_safe(base_path, &raw);
        if let Some(git) = self.shell.git() {
            git.mark_write(base_path.to_path_buf());
        }

        for tab in self.shell.tabs_mut() {
            if let TabKind::Viewer {
                path,
                content: viewer::Content::Base(state),
            } = &mut tab.kind
            {
                if linked_base::canonical_base_path_key(path) == target_key {
                    state.document = next_doc.clone();
                    state.saved_document = next_doc.clone();
                    state.saved_raw = raw.clone();
                    state.dirty = false;
                    state.error.clear();
                }
            }
        }
        for entry in self.linked_base.entries.values_mut() {
            if linked_base::canonical_base_path_key(&entry.path) == target_key {
                entry.state.document = next_doc.clone();
                entry.state.saved_document = next_doc.clone();
                entry.state.saved_raw = raw.clone();
                entry.state.dirty = false;
                entry.state.error.clear();
                entry.disk_mtime = std::fs::metadata(base_path).and_then(|m| m.modified()).ok();
            }
        }

        if tree_dirty {
            self.shell.refresh_tree();
        }
        self.sync_active_base_detail_body();
        true
    }

    /// 当磁盘文件夹内增删改 `.md / .mc`（如 VS Code 丢入新文件、编辑器保存 Frontmatter）时，
    /// 自动刷新所有已打开的 Folder-as-Base 标签页与内嵌视图。
    pub(crate) fn refresh_open_folder_bases(&mut self) {
        let live_buffers = self.collect_open_note_buffers();
        let mut updated_paths: Vec<PathBuf> = Vec::new();

        for tab in self.shell.tabs_mut() {
            let TabKind::Viewer {
                path,
                content: viewer::Content::Base(state),
            } = &mut tab.kind
            else {
                continue;
            };
            if state.inline_edit.is_some() {
                continue;
            }
            let Some(folder) = mochi_core::folder_base::bound_folder_path(path, &state.document)
            else {
                continue;
            };
            mochi_core::folder_base::set_folder_base_self_file(path, &mut state.document);
            if mochi_core::folder_base::sync_folder_to_base_dir(&folder, &mut state.document, |p| {
                live_buffers
                    .get(&linked_base::canonical_base_path_key(p))
                    .cloned()
            }) {
                if let Some(d) = state.detail {
                    if d >= state.table().records.len() {
                        state.detail = None;
                    }
                }
                if let Ok(raw) = mochi_core::base::serialize_base_document(&state.document) {
                    let _ = mochi_core::files::FileService::new().write_file_safe(&*path, &raw);
                    state.saved_document = state.document.clone();
                    state.saved_raw = raw;
                    state.dirty = false;
                }
                updated_paths.push(path.clone());
            }
        }

        for entry in self.linked_base.entries.values_mut() {
            if entry.state.inline_edit.is_some() {
                continue;
            }
            let Some(folder) =
                mochi_core::folder_base::bound_folder_path(&entry.path, &entry.state.document)
            else {
                continue;
            };
            mochi_core::folder_base::set_folder_base_self_file(
                &entry.path,
                &mut entry.state.document,
            );
            if mochi_core::folder_base::sync_folder_to_base_dir(
                &folder,
                &mut entry.state.document,
                |p| {
                    live_buffers
                        .get(&linked_base::canonical_base_path_key(p))
                        .cloned()
                },
            ) {
                if let Ok(raw) = mochi_core::base::serialize_base_document(&entry.state.document) {
                    let _ =
                        mochi_core::files::FileService::new().write_file_safe(&entry.path, &raw);
                    entry.state.saved_document = entry.state.document.clone();
                    entry.state.saved_raw = raw;
                    entry.state.dirty = false;
                    entry.disk_mtime = std::fs::metadata(&entry.path)
                        .and_then(|m| m.modified())
                        .ok();
                }
                updated_paths.push(entry.path.clone());
            }
        }

        if !updated_paths.is_empty() {
            for p in &updated_paths {
                self.sync_linked_bases_from_open_tab(p);
            }
            self.sync_active_base_detail_body();
            self.invalidate_main();
        }
    }

    // ------------------------------------ Detail Modal Lower-Half Markdown Body Editor

    pub(super) fn base_detail_body_rect(&self) -> Option<Rect> {
        let (_, state, area) = self.active_base_target()?;
        state.detail?;
        base_view::layout(state, area).detail_body_input
    }

    pub(super) fn active_base_detail_body_field_mut(&mut self) -> Option<&mut TextField> {
        self.active_base_state_mut()?
            .detail_body_editor
            .as_mut()
            .map(|e| &mut e.input)
    }

    pub(super) fn mark_active_base_detail_body_dirty_and_flush(&mut self) {
        if let Some(editor) = self
            .active_base_state_mut()
            .and_then(|s| s.detail_body_editor.as_mut())
        {
            editor.dirty = true;
        }
        let _ = self.commit_active_base_detail_body();
    }

    pub(super) fn commit_active_base_detail_body(&mut self) -> bool {
        let pending = self.active_base_state_mut().and_then(|s| {
            let editor = s.detail_body_editor.as_mut()?;
            if !editor.dirty {
                return None;
            }
            editor.dirty = false;
            Some((editor.path.clone(), editor.input.text().to_owned()))
        });
        let Some((note_path, body_text)) = pending else {
            return false;
        };
        if !mochi_core::folder_base::is_markdown_note_path(&note_path) {
            return false;
        }
        let live_buffers = self.collect_open_note_buffers();
        let existing_raw = live_buffers
            .get(&linked_base::canonical_base_path_key(&note_path))
            .cloned()
            .or_else(|| std::fs::read_to_string(&note_path).ok())
            .unwrap_or_default();
        let merged = mochi_core::folder_base::replace_markdown_body_preserving_frontmatter(
            &existing_raw,
            &body_text,
        );
        if merged == existing_raw {
            return false;
        }
        if mochi_core::files::FileService::new()
            .write_file_safe(&note_path, &merged)
            .is_ok()
        {
            self.shell.accept_written_text(&note_path, &merged);
            return true;
        }
        false
    }

    pub(super) fn sync_active_base_detail_body(&mut self) {
        let focused = self.focus == Focus::BaseDetailBody;
        let info = self
            .active_base_path_and_state()
            .and_then(|(base_path, s)| {
                let record_idx = s.detail?;
                let note_path =
                    mochi_core::folder_base::record_note_path(base_path, &s.document, record_idx)?;
                if !mochi_core::folder_base::is_markdown_note_path(&note_path) {
                    return None;
                }
                let record = s.table().records.get(record_idx)?;
                let file_name = record
                    .extra
                    .get(mochi_core::folder_base::SOURCE_FILE_KEY)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                Some((record.id.clone(), file_name, note_path))
            });

        let Some((record_id, file_name, note_path)) = info else {
            let _ = self.commit_active_base_detail_body();
            if let Some(s) = self.active_base_state_mut() {
                s.detail_body_focused = false;
                s.detail_body_editor = None;
            }
            if self.focus == Focus::BaseDetailBody {
                self.focus = Focus::Main;
            }
            return;
        };

        let needs_reload = self
            .active_base_state()
            .is_none_or(|s| match &s.detail_body_editor {
                None => true,
                Some(ed) => {
                    ed.record_id != record_id || ed.path != note_path || (!focused && !ed.dirty)
                }
            });

        if !needs_reload {
            if let Some(s) = self.active_base_state_mut() {
                s.detail_body_focused = focused;
            }
            return;
        }

        // 若正切换至另一条记录，先把上一条记录未提交的正文落盘
        let switching_record = self
            .active_base_state()
            .and_then(|s| s.detail_body_editor.as_ref())
            .is_some_and(|ed| ed.record_id != record_id || ed.path != note_path);
        if switching_record {
            let _ = self.commit_active_base_detail_body();
        }

        let live_buffers = self.collect_open_note_buffers();
        let raw = live_buffers
            .get(&linked_base::canonical_base_path_key(&note_path))
            .cloned()
            .or_else(|| std::fs::read_to_string(&note_path).ok())
            .unwrap_or_default();
        let (_, body) = mochi_core::folder_base::split_frontmatter_and_body(&raw);

        if let Some(s) = self.active_base_state_mut() {
            s.detail_body_focused = focused;
            let same_text = s.detail_body_editor.as_ref().is_some_and(|ed| {
                ed.record_id == record_id && ed.path == note_path && ed.input.text() == body
            });
            if !same_text {
                let mut input =
                    TextField::localized("ui.base_view.detail.folder_body_placeholder").multiline();
                input.style = TextStyle::Body;
                if !body.is_empty() {
                    input.set_text(&body);
                }
                s.detail_body_editor = Some(base_view::DetailBodyEditor {
                    record_id,
                    file_name,
                    path: note_path,
                    input,
                    dirty: false,
                });
            }
        }
    }

    pub(super) fn drag_base_detail_body_selection(&mut self, x: f32, y: f32) -> bool {
        let Some(rect) = self.base_detail_body_rect() else {
            return false;
        };
        let Some(field) = self.active_base_detail_body_field_mut() else {
            return false;
        };
        field.multiline_select(rect, x, y, true);
        field.sync_multiline_scroll(rect);
        true
    }

    pub(super) fn base_detail_body_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if key == 0x1b {
            let _ = self.commit_active_base_detail_body();
            self.focus = Focus::Main;
            if let Some(s) = self.active_base_state_mut() {
                s.detail_body_focused = false;
            }
            self.sync_input_scopes();
            return true;
        }
        let rect = self.base_detail_body_rect().unwrap_or_default();
        if key == 13 {
            if let Some(f) = self.active_base_detail_body_field_mut() {
                f.buffer.insert("\n");
                if !rect.is_empty() {
                    f.sync_multiline_scroll(rect);
                }
            }
            self.mark_active_base_detail_body_dirty_and_flush();
            return true;
        }
        let before = self
            .active_base_state()
            .and_then(|s| s.detail_body_editor.as_ref())
            .map(|e| e.input.text().to_owned());
        let handled = self.active_base_detail_body_field_mut().is_some_and(|f| {
            let used = !matches!(
                f.multiline_key(rect, key, shift, ctrl),
                crate::ui::widgets::FieldKey::Ignored
            );
            if used && !rect.is_empty() {
                f.sync_multiline_scroll(rect);
            }
            used
        });
        let after_changed = self
            .active_base_state()
            .and_then(|s| s.detail_body_editor.as_ref())
            .is_some_and(|e| Some(e.input.text()) != before.as_deref());
        if after_changed {
            self.mark_active_base_detail_body_dirty_and_flush();
        }
        handled
    }

    pub(super) fn base_detail_body_char(&mut self, ch: char) -> bool {
        let rect = self.base_detail_body_rect().unwrap_or_default();
        let changed = self.active_base_detail_body_field_mut().is_some_and(|f| {
            let edited = f.char(ch);
            if edited && !rect.is_empty() {
                f.sync_multiline_scroll(rect);
            }
            edited
        });
        if changed {
            self.mark_active_base_detail_body_dirty_and_flush();
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_as_base_ui_roundtrips_context_menu_kanban_drag_vscode_drop_and_detail_body_edit() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let settings_path = root.join("settings.json");

        {
            let mut app =
                App::with_settings(Arc::new(SettingsService::new(Some(settings_path)))).unwrap();
            std::fs::create_dir_all(root.join("知识库/测试库")).unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.renderer.prepare_snapshot(1280, 840, 96.0).unwrap();

            let lib_dir = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
            let papers_dir = lib_dir.join("论文精读");
            std::fs::create_dir_all(&papers_dir).unwrap();
            let attention_md = papers_dir.join("Attention精读.md");
            std::fs::write(
                &attention_md,
                "---\nstatus: 在读\nrating: 5\n---\n\n原始笔记正文第一段。\n",
            )
            .unwrap();
            app.shell.refresh_tree();

            // 1. 左侧目录树文件夹右键菜单包含「以多维表格视图打开」
            let folder_row = app
                .shell
                .rows()
                .iter()
                .position(|r| r.is_dir && r.name == "论文精读")
                .expect("folder row in sidebar");
            let menu_items = App::row_menu_items(folder_row, &papers_dir, true);
            assert!(menu_items
                .iter()
                .any(|item| item.action == MenuAction::OpenFolderAsBase(papers_dir.clone())));

            // 2. 点击「以多维表格视图打开」，验证标题为文件夹名，且自动加载笔记行
            app.open_folder_as_base(&papers_dir);
            app.paint(HWND::default()).unwrap();
            assert_eq!(app.shell.active().unwrap().display_title(), "论文精读");

            // 3. 切到「看板视图」，将《Attention精读.md》从「在读」拖到「已读完」列，原文件 YAML status 随之更新。
            app.on_base_click(base_view::Hit::View(1));
            app.paint(HWND::default()).unwrap();
            let area = app.base_interaction_area();
            let (card_rect, done_x) = {
                let s = app.active_base_state().unwrap();
                let lay = base_view::layout(s, area);
                let card = lay
                    .entries
                    .iter()
                    .find_map(|(r, h)| (*h == base_view::Hit::BoardCard(0)).then_some(*r))
                    .expect("board card 0");
                // 第 0 列待读、第 1 列在读、第 2 列已读完
                let add_done = lay
                    .entries
                    .iter()
                    .find_map(|(r, h)| {
                        (*h == base_view::Hit::BoardAddRecord(Some(2))).then_some(*r)
                    })
                    .expect("done column add btn");
                (card, (add_done.left + add_done.right) * 0.5)
            };
            let start_x = (card_rect.left + card_rect.right) * 0.5;
            let start_y = (card_rect.top + card_rect.bottom) * 0.5;
            app.on_mouse_move(start_x, start_y);
            app.on_click(start_x, start_y);
            app.on_mouse_move(done_x, start_y + 6.0);
            app.end_drag();
            app.on_base_pointer_up();
            app.paint(HWND::default()).unwrap();

            let after_drag_md = std::fs::read_to_string(&attention_md).unwrap();
            assert!(
                after_drag_md.contains("status: 已读完"),
                "dragging card on kanban must immediately rewrite YAML status: {after_drag_md}"
            );

            // 4. 在外部向该文件夹新增一篇 `.md`，刷新后表格自动加入第 2 行。
            std::fs::write(
                papers_dir.join("ScalingLaws笔记.md"),
                "---\nstatus: 待读\nrating: 4.5\n---\n\n幂律缩放公式推导。\n",
            )
            .unwrap();
            app.refresh_open_folder_bases();
            assert_eq!(app.active_base_state().unwrap().table().records.len(), 2);

            // 5. 切回表格视图展开第 0 行详情，在下半屏直接编辑 `.md` 原文，验证正文落盘且顶部 YAML 属性保留。
            app.on_base_click(base_view::Hit::View(0));
            app.paint(HWND::default()).unwrap();
            if let Some(s) = app.active_base_state_mut() {
                s.detail = Some(0);
            }
            app.paint(HWND::default()).unwrap();
            let body_rect = app
                .base_detail_body_rect()
                .expect("split-screen detail markdown body editor rect");
            app.on_click(body_rect.left + 20.0, body_rect.top + 20.0);
            app.end_drag();
            assert_eq!(app.focus, Focus::BaseDetailBody);
            app.on_key_down(HWND::default(), 0x41, false, true, false); // Ctrl+A
            for ch in "下半屏直编更新后的论文总结。".chars() {
                app.on_char(ch);
            }
            let after_body_md = std::fs::read_to_string(&attention_md).unwrap();
            assert!(after_body_md.contains("status: 已读完"));
            assert!(after_body_md.contains("rating: 5"));
            assert!(after_body_md.contains("下半屏直编更新后的论文总结。"));
        }
    }

    #[test]
    fn folder_base_ctrl_s_and_mapped_folder_and_linked_base_and_tabs_regression_suite() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let ext_dir_dir = tempfile::tempdir().unwrap();
        let ext_dir = ext_dir_dir.path().to_path_buf();
        std::fs::write(ext_dir.join("外部资料.md"), "# 外部资料\n").unwrap();
        let settings_path = root.join("settings.json");

        {
            let mut app =
                App::with_settings(Arc::new(SettingsService::new(Some(settings_path)))).unwrap();
            std::fs::create_dir_all(root.join("知识库/测试库")).unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.renderer.prepare_snapshot(1280, 840, 96.0).unwrap();

            let lib_dir = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);

            // 1) Folder-as-Base Ctrl+S 绝不回退抹除磁盘新增同步行
            let notes_dir = lib_dir.join("周报目录");
            std::fs::create_dir_all(&notes_dir).unwrap();
            std::fs::write(notes_dir.join("第一周.md"), "# 第一周\n").unwrap();
            let (sidecar, _) =
                mochi_core::folder_base::ensure_folder_base_sidecar(&notes_dir).unwrap();
            // 外部新增第二篇笔记但尚未改写 .folder.mcb，随后打开 .folder.mcb 并按 Ctrl+S
            std::fs::write(notes_dir.join("第二周.md"), "# 第二周\n").unwrap();
            app.state.view = WorkspaceView::Editor;
            app.open_file_from_ui(&sidecar);
            app.sync_state();
            app.paint(HWND::default()).unwrap();
            assert_eq!(app.active_base_state().unwrap().table().records.len(), 2);
            app.on_shortcut(HWND::default(), b'S' as u16, false, true);
            assert_eq!(
                app.active_base_state().unwrap().table().records.len(),
                2,
                "Ctrl+S must never revert synced Folder-as-Base rows to stale disk JSON"
            );

            // 2) 映射文件夹右键菜单不含危险删除/物理重命名，且删除动作只取消映射不删源目录
            mochi_core::mapped_folders::Service::new(&root)
                .add(
                    &lib_dir,
                    &ext_dir,
                    "外部挂载库",
                    mochi_core::mapped_folders::MappingRules::default(),
                )
                .unwrap();
            app.shell.refresh_tree();
            let mapped_items = App::mapped_folder_menu_items(&ext_dir);
            assert!(!mapped_items
                .iter()
                .any(|it| matches!(it.action, MenuAction::Delete(_) | MenuAction::Rename(_))));
            assert!(app.unmap_mapped_folder_if_root(&ext_dir));
            assert!(
                ext_dir.join("外部资料.md").is_file(),
                "unmapping must preserve external directory and files"
            );

            // 3) 侧栏重命名 `.link.json` 保留完整复合后缀
            let link_path = lib_dir.join("GitHub.link.json");
            std::fs::write(&link_path, r#"{"url":"https://github.com"}"#).unwrap();
            app.shell.refresh_tree();
            let link_row = app
                .shell
                .rows()
                .iter()
                .position(|r| mochi_core::paths::paths_equal(&r.path, &link_path))
                .unwrap();
            app.start_sidebar_edit(
                sidebar::EditKind::Rename { row: link_row },
                "GitHub.link.json",
            );
            app.side.editing.as_mut().unwrap().field.set_text("GitLab");
            assert!(app.confirm_sidebar_edit());
            assert!(lib_dir.join("GitLab.link.json").is_file());

            // 4) 内嵌 `:::mochi-base` 标签页作用域隔离 + 多表 viewId 匹配
            let mut multi_doc = mochi_core::base::create_base_document();
            let mut tbl2 = mochi_core::base::create_base_table("第二张表");
            let tbl2_id = tbl2.id.clone();
            let view2 =
                mochi_core::base::create_base_view("专属看板", mochi_core::base::ViewType::Board);
            let view2_id = view2.id.clone();
            tbl2.views.push(view2);
            multi_doc.tables.push(tbl2);
            let mcb_path = lib_dir.join("多表测试.mcb");
            std::fs::write(
                &mcb_path,
                mochi_core::base::serialize_base_document(&multi_doc).unwrap(),
            )
            .unwrap();
            let host_a = lib_dir.join("宿主A.md");
            let host_b = lib_dir.join("宿主B.md");
            std::fs::write(
                &host_a,
                format!(":::mochi-base\nsource: 多表测试.mcb\nviewId: {view2_id}\n:::\n"),
            )
            .unwrap();
            std::fs::write(&host_b, "# 宿主B普通文档\n").unwrap();
            app.open_file_from_ui(&host_a);
            app.paint(HWND::default()).unwrap();
            let (_, lb_key) = app.linked_base.rects.first().cloned().unwrap();
            assert_eq!(
                app.linked_base.entries[&lb_key]
                    .state
                    .document
                    .active_table_id
                    .as_deref(),
                Some(tbl2_id.as_str())
            );
            app.linked_base.set_active(Some(lb_key));
            assert!(app.active_linked_base_key().is_some());
            // 切换到宿主B后，active_linked_base_key 绝不可命中后台宿主A的内嵌表
            app.open_file_from_ui(&host_b);
            assert!(app.active_linked_base_key().is_none());

            // 5) 固定标签页免疫单栏 Ctrl+W，以及 `.mcb` 记录子文档在目录树中展开并定位可见行
            let active_idx = app.shell.active_tab().unwrap();
            app.shell.toggle_pin_tab(active_idx);
            let pinned_idx = app.shell.tabs().iter().position(|t| t.pinned).unwrap();
            app.shell.select_tab(pinned_idx);
            let count_before_w = app.shell.tabs().len();
            app.on_shortcut(HWND::default(), b'W' as u16, false, true);
            assert_eq!(
                app.shell.tabs().len(),
                count_before_w,
                "Ctrl+W in single-pane mode must not close a pinned tab"
            );

            // 为 `.mcb` 创建一条记录子文档并在侧边栏定位可见挂载节点
            let sub_created = PathBuf::from(
                mochi_core::sub_documents::create(
                    &root,
                    &mcb_path.to_string_lossy(),
                    "rec_demo.md",
                    "# 记录子文档\n\n",
                )
                .unwrap(),
            );
            assert!(app.reveal_path_in_file_tree(&sub_created, false));
            let selected_idx = app.shell.selected().unwrap();
            let vis = sidebar::visible_rows(app.shell.rows(), "");
            assert!(
                vis.contains(&selected_idx),
                "revealed .mcb sub-document row must be visible in sidebar"
            );
        }
    }
}

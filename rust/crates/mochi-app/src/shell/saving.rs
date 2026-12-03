//! 保存当前标签页内容，并处理磁盘冲突和写入后的状态更新。
use super::*;

impl Shell {
    /// 安装文本文档写盘前的内容变换（插件拦截器）。
    pub fn set_save_filter(&mut self, filter: Option<super::SaveFilter>) {
        self.save_filter = filter;
    }

    /// 取走自上次调用以来成功写盘的文档路径。
    pub fn take_saved_paths(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.saved_paths)
    }

    /// 将当前标签内容写回磁盘；仅当写入成功后清除脏标记，防止写盘失败时误报已保存。
    pub fn save_active(&mut self) -> bool {
        let Some(index) = self.active_tab else {
            return false;
        };
        self.save_tab(index)
    }

    pub fn save_tab(&mut self, index: usize) -> bool {
        self.save_tab_inner(index, false)
    }

    pub fn preferred_tab_index_for_path(&self, path: &Path) -> Option<usize> {
        if let Some(active) = self.active_tab {
            if self
                .tabs
                .get(active)
                .and_then(OpenTab::path)
                .is_some_and(|open| same_native_path(open, path))
            {
                return Some(active);
            }
        }
        self.tabs
            .iter()
            .position(|t| t.dirty() && t.path().is_some_and(|open| same_native_path(open, path)))
            .or_else(|| {
                self.tabs
                    .iter()
                    .position(|t| t.path().is_some_and(|open| same_native_path(open, path)))
            })
    }

    pub fn force_save_file(&mut self, path: &Path) -> bool {
        let Some(index) = self.preferred_tab_index_for_path(path) else {
            return false;
        };
        self.save_tab_inner(index, true)
    }

    pub fn has_disk_conflict(&self, path: &Path) -> bool {
        self.preferred_tab_index_for_path(path)
            .and_then(|index| self.tabs.get(index))
            .is_some_and(|t| match &t.kind {
                TabKind::Viewer {
                    content: crate::ui::viewer::Content::MindMap(s),
                    ..
                } => std::fs::read_to_string(path).map_or(true, |raw| {
                    raw != s.raw
                        && mochi_core::mindmap::parse(&raw).map_or(true, |disk| disk != s.document)
                }),
                TabKind::Viewer {
                    content: crate::ui::viewer::Content::Base(s),
                    ..
                } => std::fs::read_to_string(path).map_or(true, |raw| {
                    if raw == s.saved_raw {
                        return false;
                    }
                    mochi_core::base::parse_base_document(&raw)
                        .map(|disk| !mochi_core::base::same_document_content(&disk, &s.document))
                        .unwrap_or(true)
                }),
                _ => t.buffer().is_some_and(|b| {
                    std::fs::read_to_string(path)
                        .map(|s| !b.matches_saved(&s))
                        .unwrap_or(true)
                }),
            })
    }

    pub(super) fn save_tab_inner(&mut self, index: usize, force: bool) -> bool {
        let saved = self.save_tab_content(index, force, true);
        if saved {
            if let Some(tab) = self.tabs.get_mut(index) {
                tab.preview = false;
            }
        }
        saved
    }

    pub(super) fn update_file_buffer_after_write(&mut self, index: usize, content: &str) {
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        if let TabKind::File { buffer, .. } = &mut tab.kind {
            if buffer.text() != content {
                let cursor = buffer.cursor().min(content.len());
                let length = buffer.text().len();
                buffer.replace_range(0..length, content);
                buffer.set_cursor(cursor, false);
            }
            buffer.mark_saved();
        }
        self.sync_clean_navigation_copies(index, content);
    }

    // 内链维护保留被引用文档原有的格式。
    // 用户保存可以触发格式升级；重命名则不能递归改掉其他文件。
    pub(super) fn save_tab_content(
        &mut self,
        index: usize,
        force: bool,
        upgrade_format: bool,
    ) -> bool {
        use mochi_core::recovery::RecoveryReason;
        let settings = self.recovery().map(|s| s.settings());
        let snapshot_text = |tab: &OpenTab| {
            let settings = settings.filter(|s| s.enabled)?;
            let text = tab.buffer()?.text();
            if settings.max_file_size_bytes > 0 && text.len() as u64 > settings.max_file_size_bytes
            {
                return None;
            }
            Some((tab.path()?.to_path_buf(), text.to_owned()))
        };
        let original = self.tabs.get(index).and_then(snapshot_text);
        let path = self
            .tabs
            .get(index)
            .filter(|t| t.buffer().is_some())
            .and_then(|t| t.path().map(Path::to_path_buf));
        let in_workspace = path
            .as_deref()
            .is_some_and(|file_path| self.is_workspace_path(file_path));
        if in_workspace {
            if let Some(path) = &path {
                self.capture_disk_recovery(path, RecoveryReason::BeforeSave);
            }
        }
        let saved = self.write_tab_content(index, force, upgrade_format && in_workspace);
        if saved && in_workspace {
            let anchors = self.tabs.get(index).and_then(|tab| {
                Some(super::outline_colors::refresh_anchors(
                    tab.path()?,
                    tab.buffer()?.text(),
                ))
            });
            if let Some(Err(error)) = anchors {
                self.status = mochi_i18n::message(
                    "app.outline.colors_save_failed",
                    &[("error", error.to_string())],
                );
            }
        }
        let snapshot = if !in_workspace {
            None
        } else if saved {
            self.tabs.get(index).and_then(snapshot_text)
        } else {
            original
        };
        if let Some((path, text)) = snapshot {
            let save_status = self.status.clone();
            self.capture_recovery(
                &path,
                &text,
                if saved {
                    RecoveryReason::AfterSave
                } else {
                    RecoveryReason::SaveFailed
                },
            );
            if !saved {
                self.status = save_status;
            }
        }
        saved
    }

    fn write_tab_content(&mut self, index: usize, force: bool, upgrade_format: bool) -> bool {
        if matches!(
            self.tabs.get(index).map(|t| &t.kind),
            Some(TabKind::Viewer {
                content: crate::ui::viewer::Content::MindMap(_),
                ..
            })
        ) {
            return self.save_mindmap_tab(index, force);
        }
        let git = self.workspace.as_ref().map(|ws| Arc::clone(&ws.git));
        let Some(tab) = self.tabs.get_mut(index) else {
            return false;
        };
        if let TabKind::Viewer {
            path,
            content: crate::ui::viewer::Content::Base(state),
        } = &mut tab.kind
        {
            if !force {
                match std::fs::read_to_string(&*path) {
                    Ok(raw) if raw != state.saved_raw => {
                        match crate::ui::base_view::State::parse(raw.clone()) {
                            Ok(disk)
                                if mochi_core::base::same_document_content(
                                    &disk.document,
                                    &state.document,
                                ) =>
                            {
                                // The external writer may have persisted this exact
                                // structure with different JSON formatting. Adopt
                                // that disk baseline instead of reporting a conflict.
                                state.saved_raw = raw;
                                state.saved_document = disk.document;
                                state.dirty = false;
                                state.error.clear();
                                return true;
                            }
                            Ok(_) => {}
                            Err(error) => {
                                self.status = mochi_i18n::message(
                                    "runtime.save.base_disk_invalid",
                                    &[("error", (error).to_string())],
                                );
                                return false;
                            }
                        }
                        if state.has_unsaved_changes() {
                            self.status = mochi_i18n::text("runtime.save.base_conflict").into();
                            return false;
                        }
                        match crate::ui::base_view::State::parse(raw) {
                            Ok(mut next) => {
                                if let Some(folder) = mochi_core::folder_base::bound_folder_path(
                                    &*path,
                                    &next.document,
                                ) {
                                    mochi_core::folder_base::set_folder_base_self_file(
                                        &*path,
                                        &mut next.document,
                                    );
                                    let _ = mochi_core::folder_base::sync_folder_to_base_dir(
                                        &folder,
                                        &mut next.document,
                                        |_| None,
                                    );
                                    *state = next;
                                } else {
                                    *state = next;
                                    return true;
                                }
                            }
                            Err(error) => {
                                self.status = mochi_i18n::message(
                                    "runtime.save.base_disk_invalid",
                                    &[("error", (error).to_string())],
                                );
                                return false;
                            }
                        }
                    }
                    Err(error) => {
                        self.status = mochi_i18n::message(
                            "runtime.save.unavailable",
                            &[("error", (error).to_string())],
                        );
                        return false;
                    }
                    _ => {}
                }
            }
            let raw = match mochi_core::base::serialize_base_document(&state.document) {
                Ok(raw) => raw,
                Err(error) => {
                    self.status = mochi_i18n::message(
                        "runtime.save.base_invalid",
                        &[("error", (error).to_string())],
                    );
                    return false;
                }
            };
            match FileService::new().write_file_safe(&*path, &raw) {
                Ok(()) => {
                    state.saved_raw = raw.clone();
                    state.saved_document = state.document.clone();
                    state.dirty = false;
                    state.error.clear();
                    if let Some(git) = git {
                        git.mark_write(path.clone());
                    }
                    self.sync_clean_navigation_copies(index, &raw);
                    return true;
                }
                Err(error) => {
                    state.error = mochi_i18n::message(
                        "runtime.save.failed",
                        &[("error", (error).to_string())],
                    );
                    self.status = state.error.clone();
                    return false;
                }
            }
        }

        let TabKind::File { path, buffer, .. } = &mut tab.kind else {
            return false;
        };
        if !force {
            match std::fs::read_to_string(&*path) {
                Ok(disk) if !buffer.matches_saved(&disk) => {
                    if buffer.dirty() || buffer.composition().is_some() {
                        self.status = mochi_i18n::text("runtime.save.conflict").into();
                        return false;
                    }
                    buffer.reload_from_disk(&disk);
                    return true;
                }
                Err(error) => {
                    self.status = mochi_i18n::message(
                        "runtime.save.unavailable_hint",
                        &[("error", (error).to_string())],
                    );
                    return false;
                }
                _ => {}
            }
        }

        // 在调用 move_path 之前把路径和文本先拷出来。该操作会更新所有
        // 打开的页签、还可能保存干净的引用页签，因此必须在本页签
        // 可变借用结束之后执行。
        //
        // 文档源码总是原样保存。块身份过去曾持久化为
        // `<!-- mochi:block ... -->` 注释，既污染用户的 Markdown，
        // 又可能被一次无关的保存重新写进去。
        let path = path.clone();
        let mut content = buffer.text().to_owned();
        // 插件拦截器在输入法组合结束后才可改写内容；改写结果同时写回编辑器缓冲，
        // 保证磁盘与界面一致，且仍可撤销。
        if buffer.composition().is_none() {
            if let Some(filtered) = self
                .save_filter
                .as_ref()
                .and_then(|filter| filter(&path, &content))
                .filter(|filtered| *filtered != content)
            {
                let cursor = buffer.cursor().min(filtered.len());
                let cursor = (0..=cursor)
                    .rev()
                    .find(|i| filtered.is_char_boundary(*i))
                    .unwrap_or(0);
                let length = buffer.text().len();
                buffer.replace_range(0..length, &filtered);
                buffer.set_cursor(cursor, false);
                content = filtered;
            }
        }
        let should_upgrade = upgrade_format
            && path.extension().is_some_and(|extension| {
                extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("txt")
            })
            && mochi_core::document_format::requires_mochi_format(&content);

        if should_upgrade {
            let mut upgraded_path = path.clone();
            upgraded_path.set_extension("mc");

            // 写源文件之前先做这个检查。已存在的目标绝不覆盖，
            // 编辑器缓冲保持脏状态。
            if upgraded_path.exists() {
                self.status = mochi_i18n::message(
                    "runtime.save.target_exists",
                    &[("arg1", (upgraded_path.display()).to_string())],
                );
                return false;
            }
            if let Some(conflict) = companion_target_conflict(&path, &upgraded_path) {
                self.status = mochi_i18n::message(
                    "runtime.save.sidecar_exists",
                    &[("arg1", (conflict.display()).to_string())],
                );
                return false;
            }

            if let Err(error) = FileService::new().write_file_safe(&path, &content) {
                self.status =
                    mochi_i18n::message("runtime.save.failed", &[("error", (error).to_string())]);
                return false;
            }
            self.update_file_buffer_after_write(index, &content);
            if let Some(buffer) = self.tabs.get_mut(index).and_then(OpenTab::buffer_mut) {
                buffer.mark_written_pending_migration();
            }

            if let Err(error) = self.move_path(&path, &upgraded_path) {
                // 源文件写入成功，但路径迁移没有；保持缓冲为脏，
                // 用户可以重试或自行处理。
                self.status = mochi_i18n::message(
                    "runtime.save.upgrade_failed",
                    &[("error", (error).to_string())],
                );
                return false;
            }

            self.document_format_changes.push((path, upgraded_path));
            // 重命名可能更新了缓冲里的自链接或子引用。
            // 在清除脏状态之前，先把最终文字持久化到新路径。
            return self.save_tab_content(index, false, false);
        }

        match FileService::new().write_file_safe(&path, &content) {
            Ok(()) => {
                self.saved_paths.push(path.clone());
                self.update_file_buffer_after_write(index, &content);
                // 登记到版本历史的待提交队列；真正的提交由自动提交或「记录版本」完成
                if let Some(git) = git {
                    git.mark_write(path);
                }
                true
            }
            Err(error) => {
                self.status =
                    mochi_i18n::message("runtime.save.failed", &[("error", (error).to_string())]);
                false
            }
        }
    }

    pub fn accept_written_text(&mut self, path: &Path, content: &str) {
        for tab in &mut self.tabs {
            if let TabKind::Viewer {
                path: open,
                content: crate::ui::viewer::Content::MindMap(state),
            } = &mut tab.kind
            {
                if same_native_path(open, path) {
                    match crate::ui::mindmap_view::State::parse(content) {
                        Ok(next) => *state = next,
                        Err(error) => {
                            self.status = mochi_i18n::message(
                                "runtime.files.mindmap_invalid",
                                &[("error", (error).to_string())],
                            )
                        }
                    }
                }
                continue;
            }
            if let TabKind::Viewer {
                path: open,
                content: crate::ui::viewer::Content::Base(state),
            } = &mut tab.kind
            {
                if same_native_path(open, path) {
                    match crate::ui::base_view::State::parse(content.to_owned()) {
                        Ok(next) => *state = next,
                        Err(error) => {
                            state.error = mochi_i18n::message(
                                "runtime.files.file_invalid",
                                &[("error", (error).to_string())],
                            )
                        }
                    }
                }
                continue;
            }
            if let TabKind::File {
                path: open, buffer, ..
            } = &mut tab.kind
            {
                if same_native_path(open, path) {
                    let cursor = buffer.cursor();
                    let length = buffer.text().len();
                    buffer.replace_range(0..length, content);
                    buffer.set_cursor(cursor, false);
                    buffer.mark_saved();
                }
            }
        }
        if let Some(git) = self.git() {
            git.mark_write(path.to_path_buf());
        }
    }

    /// 自动保存：把所有有未保存修改的文件标签写盘。任一失败即返回错误（其余仍会尝试）。
    pub fn save_dirty_tabs(&mut self) -> std::io::Result<()> {
        let mut first_err = None;
        let indices = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.dirty())
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        for i in indices {
            if !self.save_tab(i) {
                first_err.get_or_insert(std::io::Error::other(self.status.clone()));
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

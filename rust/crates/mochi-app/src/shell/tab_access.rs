//! 提供当前标签页和活动标签页的访问接口。
use super::*;

impl Shell {
    pub fn open_library_landing(&mut self, index: usize) {
        let Some(library) = self
            .workspace
            .as_ref()
            .and_then(|w| w.libraries.get(index))
            .cloned()
        else {
            return;
        };
        self.select_library(index);
        self.open_special(
            TabKind::Library {
                path: mochi_core::paths::normalize_native_path(Path::new(&library.path)),
            },
            &library.name,
        );
        self.selected = None;
    }

    pub fn tabs_mut(&mut self) -> &mut [OpenTab] {
        &mut self.tabs
    }

    pub fn tabs(&self) -> &[OpenTab] {
        &self.tabs
    }

    pub fn active_tab(&self) -> Option<usize> {
        self.active_tab
    }

    pub fn tab_index_by_id(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    pub fn active_tab_id(&self) -> Option<u64> {
        self.active_tab
            .and_then(|index| self.tabs.get(index))
            .map(|tab| tab.id)
    }

    pub fn select_tab_id(&mut self, id: u64) -> bool {
        let Some(index) = self.tab_index_by_id(id) else {
            return false;
        };
        self.select_tab(index);
        self.active_tab_id() == Some(id)
    }

    /// Layout painting may temporarily activate a different visible tab. This deliberately
    /// avoids selection side effects such as saving shared pages or refreshing the file tree.
    pub fn set_active_tab_for_layout(&mut self, index: Option<usize>) {
        self.active_tab = index.filter(|&index| index < self.tabs.len());
    }

    pub fn active(&self) -> Option<&OpenTab> {
        self.tabs.get(self.active_tab?)
    }

    pub fn active_mut(&mut self) -> Option<&mut OpenTab> {
        let i = self.active_tab?;
        self.tabs.get_mut(i)
    }

    #[cfg(test)]
    pub fn active_buffer(&self) -> Option<&crate::ui::editor::TextBuffer> {
        self.active()?.buffer()
    }

    /// 当前标签的可编辑缓冲区（非文件标签为 `None`）。
    pub fn active_buffer_mut(&mut self) -> Option<&mut crate::ui::editor::TextBuffer> {
        self.active_mut()?.buffer_mut()
    }

    /// 打开或切换到指定的非文件标签；同类标签全局仅保留一个实例。
    pub fn open_special(&mut self, kind: TabKind, title: &str) {
        if !self.save_shared_page_before_switch() {
            return;
        }
        self.leave_favorites();
        let same = |t: &OpenTab| match (&t.kind, &kind) {
            (TabKind::Settings { .. }, TabKind::Settings { .. })
            | (TabKind::AgentConfig { .. }, TabKind::AgentConfig { .. }) => true,
            (TabKind::Library { path: existing }, TabKind::Library { path: target }) => {
                same_native_path(existing, target)
            }
            _ => false,
        };
        if let Some(i) = self.tabs.iter().position(same) {
            // 切过去并更新分区（点了不同的入口）
            let changed = match (&self.tabs[i].kind, &kind) {
                (
                    TabKind::Settings { tab: a, section: b },
                    TabKind::Settings { tab: c, section: d },
                ) => a != c || b != d,
                (TabKind::AgentConfig { section: a }, TabKind::AgentConfig { section: b }) => {
                    a != b
                }
                (TabKind::Library { path: a }, TabKind::Library { path: b }) => {
                    !same_native_path(a, b)
                }
                _ => true,
            };
            if changed {
                self.tabs[i].remember_page();
            }
            if matches!(kind, TabKind::Library { .. }) {
                self.tabs[i].title = title.to_owned();
            }
            self.tabs[i].kind = kind;
            self.active_tab = Some(i);
            return;
        }
        self.tabs.push(OpenTab {
            id: next_open_tab_id(),
            kind,
            title: title.to_owned(),
            pinned: false,
            preview: false,
            scroll: 0.0,
            history: navigation::History::default(),
            navigation_chunk: None,
        });
        self.active_tab = Some(self.tabs.len() - 1);
    }

    pub fn active_scroll(&self) -> f32 {
        self.active_tab
            .and_then(|i| self.tabs.get(i))
            .map(|t| t.scroll)
            .unwrap_or(0.0)
    }

    pub fn set_active_scroll(&mut self, scroll: f32) {
        if let Some(tab) = self.active_tab.and_then(|i| self.tabs.get_mut(i)) {
            tab.scroll = scroll;
        }
    }

    /// 打开指定文件；若该文件已在标签页中打开则直接切换过去，避免重复开启多个标签页。
    ///
    /// 读盘失败（权限、正被独占、二进制文件）返回 `false` 并且不建标签：
    /// 开一个空白标签会让人以为文件真的是空的。
    pub fn open_file(&mut self, path: &Path) -> bool {
        self.open_file_with_mode(path, false)
    }

    /// 使用修饰键点击时会绕过替换操作，但不会修改已保存的偏好设置。
    pub fn open_file_with_mode(&mut self, path: &Path, force_append: bool) -> bool {
        if !self.save_shared_page_before_switch() {
            return false;
        }
        if let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.path().is_some_and(|open| same_native_path(open, path)))
        {
            self.select_tab(index);
            self.refresh_visible_files(None);
            return self.active_tab == Some(index);
        }
        let path_buf = mochi_core::paths::normalize_native_path(path);
        let title = mochi_core::folder_base::display_title_for_base_path(&path_buf)
            .or_else(|| {
                path_buf
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| path_buf.to_string_lossy().into_owned());
        // 不是 Markdown / 纯文本：交给查看器
        let kind = crate::ui::viewer::detect(&path_buf);
        if kind != crate::ui::viewer::Kind::Text {
            if !path_buf.is_file() {
                return false;
            }
            let content = if kind == crate::ui::viewer::Kind::Html
                && !crate::ui::interactive::is_interactive_file(&path_buf)
            {
                match crate::ui::viewer::load_universal(&path_buf) {
                    Some(crate::ui::viewer::UniversalLoad::Viewer(c)) => c,
                    _ => crate::ui::viewer::load(&path_buf, &kind),
                }
            } else {
                crate::ui::viewer::load(&path_buf, &kind)
            };
            self.insert_file_tab(
                OpenTab {
                    id: next_open_tab_id(),
                    kind: TabKind::Viewer {
                        path: path_buf,
                        content,
                    },
                    title,
                    pinned: false,
                    preview: false,
                    scroll: 0.0,
                    history: navigation::History::default(),
                    navigation_chunk: None,
                },
                force_append,
            );
            self.record_active_file_visit();
            return true;
        }
        let Ok(content) = std::fs::read_to_string(&path_buf) else {
            return false;
        };
        let in_workspace = self.is_workspace_path(&path_buf);
        let content = if in_workspace {
            self.migrate_outline_color_source(&path_buf, content)
        } else {
            content
        };
        if in_workspace {
            self.capture_recovery(
                &path_buf,
                &content,
                mochi_core::recovery::RecoveryReason::Baseline,
            );
        }
        self.insert_file_tab(
            OpenTab {
                id: next_open_tab_id(),
                kind: TabKind::File {
                    path: path_buf,
                    buffer: crate::ui::editor::TextBuffer::new(content),
                    source_mode: false,
                },
                title,
                pinned: false,
                preview: false,
                scroll: 0.0,
                history: navigation::History::default(),
                navigation_chunk: None,
            },
            force_append,
        );
        self.record_active_file_visit();
        true
    }

    /// 以类 VS Code 的临时预览标签打开任意文件（供系统右键菜单、默认打开方式与标签栏拖入使用）。
    /// 未修改的临时预览标签会被下一个临时预览文件原地复用；一旦编辑、固定或双击即转为持久标签。
    pub fn open_external_preview_file(&mut self, path: &Path) -> bool {
        if !self.save_shared_page_before_switch() {
            return false;
        }
        if let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.path().is_some_and(|open| same_native_path(open, path)))
        {
            self.select_tab(index);
            self.refresh_visible_files(None);
            return self.active_tab == Some(index);
        }
        let path_buf = mochi_core::paths::normalize_native_path(path);
        let Some(loaded) = crate::ui::viewer::load_universal(&path_buf) else {
            return false;
        };
        let title = mochi_core::folder_base::display_title_for_base_path(&path_buf)
            .or_else(|| {
                path_buf
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| path_buf.to_string_lossy().into_owned());
        let in_workspace = self.is_workspace_path(&path_buf);
        let kind = match loaded {
            crate::ui::viewer::UniversalLoad::EditableText {
                content,
                source_mode,
            } => {
                let content = if in_workspace {
                    self.migrate_outline_color_source(&path_buf, content)
                } else {
                    content
                };
                if in_workspace {
                    self.capture_recovery(
                        &path_buf,
                        &content,
                        mochi_core::recovery::RecoveryReason::Baseline,
                    );
                }
                TabKind::File {
                    path: path_buf,
                    buffer: crate::ui::editor::TextBuffer::new(content),
                    source_mode,
                }
            }
            crate::ui::viewer::UniversalLoad::Viewer(content) => TabKind::Viewer {
                path: path_buf,
                content,
            },
        };
        self.insert_file_tab(
            OpenTab {
                id: next_open_tab_id(),
                kind,
                title,
                pinned: false,
                preview: true,
                scroll: 0.0,
                history: navigation::History::default(),
                navigation_chunk: None,
            },
            false,
        );
        if in_workspace {
            self.record_active_file_visit();
        }
        true
    }

    pub fn is_workspace_path(&self, path: &Path) -> bool {
        let Some(ws) = self.workspace.as_ref() else {
            return false;
        };
        native_path_is_same_or_under(path, &ws.root)
            || ws
                .libraries
                .iter()
                .any(|lib| native_path_is_same_or_under(path, Path::new(&lib.path)))
    }

    pub fn promote_tab(&mut self, index: usize) -> bool {
        let Some(tab) = self.tabs.get_mut(index) else {
            return false;
        };
        if !tab.preview {
            return false;
        }
        tab.preview = false;
        true
    }

    pub fn promote_active_tab(&mut self) -> bool {
        let Some(index) = self.active_tab else {
            return false;
        };
        self.promote_tab(index)
    }

    pub fn set_protected_view_path(&mut self, path: Option<PathBuf>) {
        self.set_protected_view_paths(path.into_iter().collect());
    }

    pub fn set_protected_view_paths(&mut self, paths: Vec<PathBuf>) {
        self.protected_view_paths = paths;
    }

    pub(super) fn insert_file_tab(&mut self, mut tab: OpenTab, force_append: bool) {
        use crate::ui::settings_values::text;
        let is_replaceable = |candidate: &OpenTab, protected_paths: &[PathBuf]| {
            !candidate.pinned
                && !candidate.dirty()
                && candidate.path().is_some_and(|path| {
                    !protected_paths
                        .iter()
                        .any(|protected| same_native_path(protected, path))
                })
        };
        if !force_append && tab.preview {
            let preview_slot = self
                .active_tab
                .filter(|&i| {
                    self.tabs
                        .get(i)
                        .is_some_and(|t| t.preview && is_replaceable(t, &self.protected_view_paths))
                })
                .or_else(|| {
                    self.tabs
                        .iter()
                        .position(|t| t.preview && is_replaceable(t, &self.protected_view_paths))
                });
            if let Some(i) = preview_slot {
                self.tabs[i].remember_page();
                tab.history = std::mem::take(&mut self.tabs[i].history);
                tab.id = self.tabs[i].id;
                self.tabs[i] = tab;
                self.active_tab = Some(i);
                return;
            }
        } else if !force_append && text("tabs.openFileBehavior", "new-tab") == "replace" {
            if let Some(i) = self.active_tab.filter(|i| {
                self.tabs
                    .get(*i)
                    .is_some_and(|t| is_replaceable(t, &self.protected_view_paths))
            }) {
                self.tabs[i].remember_page();
                tab.history = std::mem::take(&mut self.tabs[i].history);
                tab.id = self.tabs[i].id;
                self.tabs[i] = tab;
                return;
            }
        }
        let pinned_count = self.tabs.iter().filter(|t| t.pinned).count();
        let i = if text("tabs.newTabPosition", "end") == "after-active" {
            self.active_tab
                .map(|i| i + 1)
                .unwrap_or(self.tabs.len())
                .min(self.tabs.len())
        } else {
            self.tabs.len()
        }
        .max(pinned_count);
        self.tabs.insert(i, tab);
        self.active_tab = Some(i);
    }

    /// 拖动重排标签顺序，严格保持固定标签区（`0..pinned_count`）与非固定标签区分界。
    pub fn move_tab(&mut self, from: usize, mut to: usize) -> bool {
        if from >= self.tabs.len() {
            return false;
        }
        let pinned_count = self.tabs.iter().filter(|t| t.pinned).count();
        if self.tabs[from].pinned {
            to = to.min(pinned_count.max(1) - 1);
        } else {
            to = to.clamp(pinned_count, self.tabs.len().saturating_sub(1));
        }
        if from == to {
            return false;
        }
        let active_id = self.active_tab.and_then(|i| self.tabs.get(i).map(|t| t.id));
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active_tab = active_id.and_then(|id| self.tab_index_by_id(id));
        true
    }

    /// 切换标签固定状态：新固定的标签自动移到第 0 位；取消固定的标签移出固定区首槽。
    pub fn toggle_pin_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        let active_id = self.active_tab.and_then(|i| self.tabs.get(i).map(|t| t.id));
        let was_pinned = self.tabs[index].pinned;
        if !was_pinned {
            self.tabs[index].pinned = true;
            self.tabs[index].preview = false;
            if index > 0 {
                let tab = self.tabs.remove(index);
                self.tabs.insert(0, tab);
            }
        } else {
            self.tabs[index].pinned = false;
            let new_pinned_count = self.tabs.iter().filter(|t| t.pinned).count();
            let tab = self.tabs.remove(index);
            let insert_at = new_pinned_count.min(self.tabs.len());
            self.tabs.insert(insert_at, tab);
        }
        self.active_tab = active_id.and_then(|id| self.tab_index_by_id(id));
        true
    }

    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            if self.active_tab != Some(index) && !self.save_shared_page_before_switch() {
                return;
            }
            if self.tabs[index].path().is_none() {
                self.leave_favorites();
            }
            let library = match &self.tabs[index].kind {
                TabKind::Library { path } => self.workspace.as_ref().and_then(|w| {
                    w.libraries
                        .iter()
                        .position(|lib| mochi_core::paths::paths_equal(Path::new(&lib.path), path))
                }),
                _ => None,
            };
            if let Some(library) = library {
                self.select_library(library);
            }
            self.active_tab = Some(index);
            self.refresh_visible_files(None);
            self.refresh_selected_folder_base_tab(index);
            self.record_active_file_visit();
        }
    }

    fn refresh_selected_folder_base_tab(&mut self, index: usize) {
        let live_buffers: std::collections::HashMap<PathBuf, String> = self
            .tabs
            .iter()
            .filter_map(|t| match &t.kind {
                TabKind::File { path, buffer, .. } => Some((
                    mochi_core::paths::normalize_native_path(path),
                    buffer.text().to_owned(),
                )),
                _ => None,
            })
            .collect();
        let Some(tab) = self.tabs.get_mut(index) else {
            return;
        };
        let TabKind::Viewer {
            path,
            content: crate::ui::viewer::Content::Base(state),
        } = &mut tab.kind
        else {
            return;
        };
        if state.inline_edit.is_some() || state.has_unsaved_changes() {
            return;
        }
        let Some(folder) = mochi_core::folder_base::bound_folder_path(path, &state.document) else {
            return;
        };
        mochi_core::folder_base::set_folder_base_self_file(path, &mut state.document);
        if mochi_core::folder_base::sync_folder_to_base_dir(&folder, &mut state.document, |p| {
            let norm = mochi_core::paths::normalize_native_path(p);
            live_buffers.get(&norm).cloned()
        }) {
            if let Some(d) = state.detail {
                if d >= state.table().records.len() {
                    state.detail = None;
                }
            }
            state.saved_document = state.document.clone();
            if let Ok(raw) = mochi_core::base::serialize_base_document(&state.document) {
                let _ = mochi_core::files::FileService::new()
                    .write_file_safe(&*path, &raw)
                    .or_else(|_| std::fs::write(&*path, &raw));
                state.saved_raw = raw;
                state.dirty = false;
            }
        }
    }

    /// 关闭指定标签。若关闭的恰好是当前激活标签，则激活其左侧相邻标签（与 VS Code 一致），
    /// 避免连续关闭标签时焦点不断向右偏移。
    pub fn close_tab(&mut self, index: usize) {
        let _ = self.try_close_tab(index);
    }

    /// 尝试保存并关闭指定标签；若标签越界或脏内容因冲突/I/O 保存失败则返回 `false`。
    pub fn try_close_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        if self.tabs[index].dirty() && !self.save_tab(index) {
            return false;
        }
        self.discard_tab(index);
        true
    }

    pub(super) fn discard_tab(&mut self, index: usize) {
        let was_active = self.active_tab == Some(index);
        self.tabs.remove(index);
        self.active_tab = match self.active_tab {
            _ if self.tabs.is_empty() => None,
            Some(active) if active > index => Some(active - 1),
            Some(active) if active == index => Some(index.saturating_sub(1)),
            other => other,
        };
        if self.favorites_selected && self.active().is_some_and(|tab| tab.path().is_none()) {
            self.active_tab = self.tabs.iter().rposition(|tab| tab.path().is_some());
        }
        if was_active {
            self.record_active_file_visit();
        }
    }
}

impl OpenTab {
    /// Resolve built-in tab labels at presentation time so they follow locale changes.
    /// File and library titles are user data and remain exactly as stored.
    pub fn display_title(&self) -> String {
        match &self.kind {
            TabKind::Settings { .. } => mochi_i18n::text("app.tab.settings").into(),
            TabKind::AgentConfig { .. } => mochi_i18n::text("app.tab.agent_config").into(),
            _ => self.title.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_special_deduplicates_library_tabs_by_normalized_path() {
        let mut shell = Shell::new();
        let path_a = PathBuf::from("C:/workspace/Notes");
        let path_b = PathBuf::from(r"C:\workspace\Notes");
        shell.open_special(TabKind::Library { path: path_a }, "Notes");
        shell.open_special(TabKind::Library { path: path_b }, "Notes");
        assert_eq!(shell.tabs().len(), 1);
        assert_eq!(shell.active_tab(), Some(0));
    }
}

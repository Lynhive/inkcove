//! 管理标签页导航、当前文件路由和导航位置恢复。
use super::*;

#[derive(Default)]
pub(super) struct TabStrip {
    pub scroll: f32,
    last_active: Option<(usize, String)>,
    /// Stable tab identity captured by a press on its close button.
    pub pressed_close: Option<u64>,
    /// Tab to close after a pending save conflict has been resolved.
    pub close_after_conflict: Option<u64>,
}

impl TabStrip {
    pub(super) fn reveal_active(
        &mut self,
        area: Rect,
        tabs: &[tab_bar::Tab],
        index: Option<usize>,
        compact: bool,
        fixed_width: bool,
    ) {
        let active = index.and_then(|i| tabs.get(i).map(|t| (i, t.title.clone())));
        if self.last_active != active {
            if let Some((i, _)) = &active {
                if let Some(tab) =
                    tab_bar::layout_with_fixed_width(area, tabs, compact, fixed_width).get(*i)
                {
                    if tab.rect.left < area.left + self.scroll {
                        self.scroll = (tab.rect.left - area.left).max(0.0);
                    } else if tab.rect.right > area.right + self.scroll {
                        self.scroll = tab.rect.right - area.right;
                    }
                }
            }
            self.last_active = active;
        }
        self.scroll = self.scroll.min(tab_bar::max_scroll_with_fixed_width(
            area,
            tabs,
            compact,
            fixed_width,
        ));
    }
}

impl App {
    pub(super) fn paint_navigation(&mut self, chrome: &Chrome, p: &Palette) {
        self.sync_hidden_libraries_to_shell();
        let area = chrome.tree.rect(chrome.navigation);
        let peers_unread = self.peers_unread_badge();
        let types_and_libs = self.nav_types();
        let (types, libs) = types_and_libs;
        let active = self.nav_active();
        let selected = self.shell.selected_library();
        let plugin_entries = self.combined_navigation_plugin_entries();
        let active_plugin = self.plugins.workspace_id().and_then(|id| {
            plugin_entries
                .iter()
                .position(|(plugin_id, _)| plugin_id == id)
        });
        let creating = self
            .nav
            .creating
            .as_ref()
            .map(|c| (c.type_id.as_str(), &c.field, c.error.as_str()));
        let library_ids = self
            .shell
            .workspace()
            .map(|ws| {
                ws.libraries
                    .iter()
                    .map(|library| library.id.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let model = NavModel {
            types: &types,
            libraries: &libs,
            library_ids: &library_ids,
            expanded_types: &self.nav.expanded_types,
            creating,
            inbox_count: self.nav.inbox_count,
            peers_unread,
            collapsed: self.state.navigation_collapsed
                || chrome.agenda_responsive_compact_navigation,
            active_item: active,
            plugin_entries: &plugin_entries,
            active_plugin,
            selected_library: selected,
            hidden_libraries: self.hidden_library_indices(),
            hover: None,
            disabled: &[],
        };
        let styles = crate::ui::tree_preferences::Styles::read();
        let library_appearances = self
            .shell
            .workspace()
            .map(|ws| {
                ws.libraries
                    .iter()
                    .map(|library| {
                        // Shell 的 Type 树也用 PathBuf::from(library.path) 作为库根，
                        // 因而图标与路径样式会命中同一个文件树节点。
                        let path = PathBuf::from(&library.path);
                        let icon = self.file_icons.get(&path).map(String::as_str);
                        // 颜色使用导航栏专属的键，与文件树根节点互不同步。
                        let style_path = crate::ui::tree_preferences::navigation_path(&path);
                        let (background, text) = styles.resolved(&style_path, true);
                        let palette = (background.is_some() || text.is_some())
                            .then(|| styles.palette(&style_path, true, p).0);
                        (icon.is_some() || palette.is_some()).then_some(
                            navigation::LibraryAppearance {
                                icon,
                                palette,
                                background,
                            },
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let layout = navigation::layout(&model, area, self.nav.scroll);
        // 内容变短后滚动可能越界，绘制前夹一次
        let max = layout.max_scroll();
        let mut layout = if self.nav.scroll > max {
            self.nav.scroll = max;
            navigation::layout(&model, area, max)
        } else {
            layout
        };
        // The temporary compact rail cannot be expanded until the inspector is
        // undocked or the window grows; hide the toggle to avoid a no-op click
        // that would otherwise persist a confusing navigation preference.
        if chrome.agenda_responsive_compact_navigation {
            layout
                .entries
                .retain(|(_, hit)| *hit != navigation::NavHit::Collapse);
        }
        navigation::paint_with_library_appearances(
            &mut self.list,
            area,
            &model,
            &layout,
            self.nav.scroll,
            p,
            Some(&library_appearances),
        );
        drop(library_appearances);
        self.nav_layout = layout;
        self.nav.painted_libraries = library_ids;
        self.paint_navigation_library_drag(p);
    }

    /// 侧栏标题：当前库名，或按类型显示时的类型名。
    pub(super) fn sidebar_title(&self) -> String {
        if self.shell.favorites_selected() {
            return mochi_i18n::text("app.sidebar.favorites").to_owned();
        }
        if let Some(path) = self.shell.focused_tree_folder() {
            return path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
        }
        let Some(ws) = self.shell.workspace() else {
            return String::new();
        };
        match self.shell.selected_library() {
            Some(i) => ws
                .libraries
                .get(i)
                .map(|l| l.name.clone())
                .unwrap_or_default(),
            None => {
                let type_id = self.shell.scope_type_id().unwrap_or_default();
                ws.library_types
                    .iter()
                    .find(|t| t.id == type_id)
                    .map(|t| t.name.clone())
                    .unwrap_or_default()
            }
        }
    }

    pub(super) fn active_file_path(&self) -> Option<PathBuf> {
        self.shell
            .active()
            .and_then(|t| t.path())
            .map(|p| p.to_path_buf())
    }

    pub(super) fn open_file_from_ui(&mut self, path: &Path) -> bool {
        self.capture_tab_navigation_position();
        let force_append =
            // SAFETY: GetKeyState 仅读取当前线程消息队列的虚拟键状态，无内存安全前提。
            unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0 };
        self.protect_workspace_tabs();
        let opened = self.shell.open_file_with_mode(path, force_append);
        if opened {
            self.remember_split_active();
        }
        opened
    }

    /// 打开一个或多个外部文件（右键菜单「通过墨池打开」、默认打开方式或标签栏拖入），
    /// 以类 VS Code 的临时预览标签插入标签栏并切到编辑区展示。
    pub fn open_external_files_in_tabs(&mut self, hwnd: HWND, paths: &[PathBuf]) -> bool {
        let mut any_opened = false;
        for path in paths {
            if path.is_dir() {
                if (!self.shell.has_workspace() || mochi_core::paths::mochi_dir(path).is_dir())
                    && self.open_workspace(hwnd, path.clone(), false).is_ok()
                {
                    any_opened = true;
                }
                continue;
            }
            if !path.is_file() {
                continue;
            }
            let _ = self.commit_title();
            let _ = self.commit_table_cell();
            let _ = self.commit_property_chip();
            self.deactivate_active_linked_base();
            self.capture_tab_navigation_position();
            self.protect_workspace_tabs();
            if self.shell.open_external_preview_file(path) {
                any_opened = true;
                self.state.view = WorkspaceView::Editor;
                if !self.shell.has_workspace() {
                    self.state.sidebar_visible = false;
                }
                self.focus = Focus::Main;
                self.find = None;
                self.remember_split_active();
                self.sync_state();
                self.invalidate_main();
            }
        }
        any_opened
    }

    pub(super) fn tab_navigation_enabled(&self, direction: NavigationDirection) -> bool {
        !self.state.view.is_standalone() && self.shell.can_navigate(direction)
    }

    pub(super) fn capture_tab_navigation_position(&mut self) {
        if self.content() == MainContent::Document {
            if let Some(path) = self.active_file_path() {
                self.shell
                    .set_navigation_chunk(self.doc.navigation_chunk_for(&path));
            }
        }
    }

    pub(super) fn navigate_tab(&mut self, direction: NavigationDirection) -> bool {
        if self.overlays.dialog.is_some()
            || self.overlays.settings_overlay.is_some()
            || self.overlays.menu.is_some()
            || self.overlays.search.is_some()
            || self.overlays.command.is_some()
            || self.overlays.image_preview.is_some()
            || self.base_detail_open()
            || self.overlays.table_picker.is_some()
            || self.overlays.table_borders_popup.is_some()
            || self.overlays.mapped_folder.is_some()
            || !self.tab_navigation_enabled(direction)
        {
            return false;
        }
        if !self.commit_title() || !self.commit_table_cell() {
            return true;
        }
        self.capture_tab_navigation_position();
        self.protect_workspace_tabs();
        if self.shell.navigate(direction) {
            self.state.view = WorkspaceView::Editor;
            self.focus = Focus::Main;
            self.find = None;
            self.remember_split_active();
            self.invalidate_main();
            self.sync_state();
            if let (Some(path), Some(chunk)) =
                (self.active_file_path(), self.shell.navigation_chunk())
            {
                self.doc.restore_navigation_chunk(&path, chunk);
            }
        } else {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                self.shell.status().to_owned(),
            );
        }
        true
    }

    pub(super) fn open_link_file_from_ui(&mut self, path: &Path) -> bool {
        self.capture_tab_navigation_position();
        // SAFETY: GetKeyState 仅读取当前线程消息队列的虚拟键状态，无内存安全前提。
        let new_tab = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0 };
        if new_tab {
            return self.open_file_from_ui(path);
        }
        if !self.commit_title() || !self.commit_table_cell() {
            return false;
        }
        self.protect_workspace_tabs();
        let opened = self.shell.navigate_file(path);
        if opened {
            self.remember_split_active();
        } else {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                self.shell.status().to_owned(),
            );
        }
        opened
    }

    /// 当前是不是设置标签。是的话返回 (分页, 分区)。
    pub(super) fn settings_tab(&self) -> Option<(String, String)> {
        if let Some(settings) = &self.overlays.settings_overlay {
            return Some(settings.clone());
        }
        if self.state.view != WorkspaceView::Editor {
            return None;
        }
        match self.shell.active().map(|t| &t.kind) {
            Some(TabKind::Settings { tab, section }) => Some((tab.clone(), section.clone())),
            _ => None,
        }
    }

    pub(super) fn viewer_tab(&self) -> Option<(&Path, &viewer::Content)> {
        match self.shell.active().map(|t| &t.kind) {
            Some(TabKind::Viewer { path, content }) => Some((path.as_path(), content)),
            _ => None,
        }
    }

    pub(super) fn viewer_content_mut(&mut self) -> Option<&mut viewer::Content> {
        match self.shell.active_mut().map(|t| &mut t.kind) {
            Some(TabKind::Viewer { content, .. }) => Some(content),
            _ => None,
        }
    }
}

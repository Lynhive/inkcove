//! 处理页面导航、返回操作和新建资料库流程。
use super::*;

impl App {
    pub(super) fn open_auxiliary_page(&mut self, view: WorkspaceView) {
        if self.state.view != view {
            if !self.state.view.is_auxiliary_page() {
                self.page_history.clear();
            }
            self.page_history.push(self.state.view);
            self.state.view = view;
        }
        self.focus = Focus::Main;
        self.invalidate_main();
    }

    pub(super) fn return_from_auxiliary_page(&mut self) {
        if !self.state.view.is_auxiliary_page() {
            return;
        }
        self.state.view = self.page_history.pop().unwrap_or(WorkspaceView::Home);
        self.focus = Focus::Main;
        self.invalidate_main();
    }

    /// 导航轨的点击。
    pub(super) fn on_navigation_click(&mut self, x: f32, y: f32) {
        let Some(hit) = self.nav_layout.hit(x, y) else {
            return;
        };
        self.focus = Focus::Main;
        match hit {
            NavHit::Collapse => {
                self.state.navigation_collapsed = !self.state.navigation_collapsed;
                self.persist_chrome_setting(
                    "navigation.collapsed",
                    SettingValue::Bool(self.state.navigation_collapsed),
                );
                self.invalidate_main();
            }
            NavHit::Search => self.open_search(),
            NavHit::Settings => self.open_settings("general"),
            NavHit::PluginEntry(index) => {
                let plugin_id = self
                    .combined_navigation_plugin_entries()
                    .into_iter()
                    .nth(index)
                    .map(|(id, _)| id);
                if let Some(plugin_id) = plugin_id {
                    self.plugins.set_workspace(plugin_id);
                    self.state.view = WorkspaceView::Plugin;
                    self.invalidate_main();
                }
            }
            NavHit::Item(item) => {
                if let Some(pack) = item.required_pack() {
                    if !self.has_pack(pack) {
                        self.notify_pack_required(pack);
                        return;
                    }
                }
                match item {
                    NavItem::Home => {
                        self.state.view = WorkspaceView::Home;
                        self.reload_home_dashboard();
                    }
                    NavItem::Automations => self.workflows_open(),
                    NavItem::Graph => self.open_workspace_graph(false),
                    NavItem::Inbox => self.state.view = WorkspaceView::Inbox,
                    NavItem::Knowledge => self.open_knowledge(),
                    NavItem::Favorites => self.open_favorites(),
                    NavItem::Peers => {
                        self.state.view = WorkspaceView::Peers;
                        self.acknowledge_active_peer_chat();
                        self.invalidate_main();
                    }
                    NavItem::Schedule => self.state.view = WorkspaceView::Schedule,
                    NavItem::MochiAi => {
                        self.ai_focus_surface(ai_surfaces::Surface::Page);
                        if !self.focus_workspace_ai() {
                            self.state.view = WorkspaceView::MochiAi;
                        }
                    }
                    NavItem::QuickNote => {
                        if self.ensure_quick_note_tab() {
                            self.state.view = WorkspaceView::QuickNote;
                            self.editor_engaged = false;
                            self.invalidate_main();
                        }
                    }
                    NavItem::Recent => self.state.view = WorkspaceView::Recent,
                    NavItem::Templates => self.open_auxiliary_page(WorkspaceView::Templates),
                    NavItem::AgentConfig => {
                        self.agent.section = 0;
                        self.state.view = WorkspaceView::AgentConfig;
                        self.invalidate_main();
                    }
                }
            }
            NavHit::TypeHeader(ti) => {
                let Some(type_id) = self.type_id_at(ti) else {
                    return;
                };
                self.finish_sidebar_edit();
                if !self.is_in_type_directory_tree(&type_id) {
                    if self.shell.favorites_selected() {
                        self.side = SidebarState::default();
                        self.shell.leave_favorites();
                    }
                    self.outline.sidebar_active = false;
                    self.state.sidebar_visible = true;
                    self.state.view = WorkspaceView::Editor;
                    self.shell.show_file_tab();
                    if self.shell.scope_type_id() != Some(type_id.as_str()) {
                        self.side = SidebarState::default();
                        self.shell.select_type(&type_id);
                    }
                    self.nav.expanded_types.insert(type_id);
                    self.sync_state();
                    self.invalidate_main();
                } else if self.shell.selected_library().is_some()
                    || self.shell.focused_tree_folder().is_some()
                {
                    self.side = SidebarState::default();
                    self.shell.select_type(&type_id);
                    self.nav.expanded_types.insert(type_id);
                    self.sync_state();
                    self.invalidate_main();
                } else {
                    if !self.nav.expanded_types.remove(&type_id) {
                        self.nav.expanded_types.insert(type_id);
                    }
                    self.invalidate_main();
                }
            }
            NavHit::TypeIcon(ti) => {
                // 收起状态下点库类型图标：从其他页面进入时优先回到当前的目录树；
                // 已处于该目录树页面时再次点击，才回到全部的目录树。
                let Some(type_id) = self.type_id_at(ti) else {
                    return;
                };
                self.finish_sidebar_edit();
                if !self.is_in_type_directory_tree(&type_id) {
                    if self.shell.favorites_selected() {
                        self.side = SidebarState::default();
                        self.shell.leave_favorites();
                    }
                    self.outline.sidebar_active = false;
                    self.state.sidebar_visible = true;
                    self.state.view = WorkspaceView::Editor;
                    self.shell.show_file_tab();
                    if self.shell.scope_type_id() != Some(type_id.as_str()) {
                        self.side = SidebarState::default();
                        self.shell.select_type(&type_id);
                    }
                } else {
                    if self.shell.selected_library().is_some()
                        || self.shell.focused_tree_folder().is_some()
                    {
                        self.side = SidebarState::default();
                    }
                    self.shell.select_type(&type_id);
                }
                self.sync_state();
                self.invalidate_main();
            }
            NavHit::TypeAdd(ti) => {
                let Some(type_id) = self.type_id_at(ti) else {
                    return;
                };
                self.nav.expanded_types.insert(type_id.clone());
                self.nav.creating = Some(CreatingLibrary {
                    type_id,
                    field: TextField::localized("app.navigation.library_name_placeholder"),
                    error: String::new(),
                });
                self.focus = Focus::NavNewLibrary;
            }
            NavHit::Library(li) => {
                if self.begin_navigation_library_drag(li, x, y) {
                    return;
                }
                let Some(li) = self.nav.painted_libraries.get(li).and_then(|id| {
                    self.shell
                        .workspace()?
                        .libraries
                        .iter()
                        .position(|library| &library.id == id)
                }) else {
                    return;
                };
                if self.shell.favorites_selected() {
                    self.side = SidebarState::default();
                }
                self.shell.select_library(li);
                self.state.view = WorkspaceView::Editor;
                self.invalidate_main();
            }
            NavHit::NewLibraryField => {
                self.focus = Focus::NavNewLibrary;
                if let (Some(c), Some(r)) = (
                    self.nav.creating.as_mut(),
                    self.nav_layout.rect_of(NavHit::NewLibraryField),
                ) {
                    c.field
                        .click(x - navigation::new_library_field_text_left(r), false);
                }
            }
        }
    }

    pub(super) fn is_in_directory_tree_page(&self) -> bool {
        self.state.view == WorkspaceView::Editor
            && !self.shell.favorites_selected()
            && self.state.sidebar_visible
            && !self.outline.sidebar_active
            && !matches!(
                self.shell.active().map(|t| &t.kind),
                Some(TabKind::Settings { .. } | TabKind::AgentConfig { .. })
            )
    }

    fn is_in_type_directory_tree(&self, type_id: &str) -> bool {
        self.is_in_directory_tree_page() && self.shell.scope_type_id() == Some(type_id)
    }

    pub(super) fn type_id_at(&self, index: usize) -> Option<String> {
        self.shell
            .workspace()?
            .library_types
            .get(index)
            .map(|t| t.id.clone())
    }

    /// 校验并提交新建库。
    /// 返回 `true` 表示输入框应关闭（成功或取消），`false` 表示留着显示错误。
    pub(super) fn confirm_new_library(&mut self) -> bool {
        let Some(c) = self.nav.creating.as_mut() else {
            return true;
        };
        let name = c.field.text().trim().to_owned();
        let error = if name.is_empty() {
            Some(mochi_i18n::text("app.navigation.library_name_empty"))
        } else if name
            .chars()
            .any(|ch| matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        {
            Some(mochi_i18n::text("app.navigation.library_name_invalid"))
        } else if self
            .shell
            .workspace()
            .map(|ws| {
                ws.libraries
                    .iter()
                    .any(|l| l.kind == c.type_id && l.name == name)
            })
            .unwrap_or(false)
        {
            Some(mochi_i18n::text("app.navigation.library_name_exists"))
        } else {
            None
        };
        if let Some(e) = error {
            c.error = e.to_owned();
            return false;
        }
        let type_id = c.type_id.clone();
        match self.shell.create_library(&type_id, &name) {
            Ok(_) => {
                self.nav.creating = None;
                self.focus = Focus::Main;
                self.state.view = WorkspaceView::Editor;
                self.invalidate_main();
                true
            }
            Err(_) => {
                if let Some(c) = self.nav.creating.as_mut() {
                    c.error = mochi_i18n::text("app.navigation.library_create_failed").to_owned();
                }
                false
            }
        }
    }

    /// 失焦时有内容就确认，否则取消。
    pub(super) fn finish_new_library(&mut self) {
        let has_text = self
            .nav
            .creating
            .as_ref()
            .map(|c| !c.field.text().trim().is_empty())
            .unwrap_or(false);
        if !has_text || !self.confirm_new_library() {
            // 校验失败也直接收起：失焦表示用户已经离开输入框
            self.nav.creating = None;
            self.focus = Focus::Main;
        }
    }
}

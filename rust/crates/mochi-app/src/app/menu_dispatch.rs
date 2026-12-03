//! 处理菜单输入，并将菜单项分派为具体操作。
use super::*;
mod file_icons;

impl App {
    /// 分派页面输入前，先匹配与帧绘制一致的覆盖层顺序。
    pub(super) fn menu_input_active(&self) -> bool {
        self.overlays.menu.is_some() && self.menu_overlay_unobstructed()
    }

    pub(super) fn menu_overlay_unobstructed(&self) -> bool {
        !self.has_modal_above(ScopeKind::Menu)
    }

    pub(super) fn menu_click(&mut self, x: f32, y: f32) {
        self.cancel_menu_hover();
        let gear_parent = self.assistant_gear_parent_hit(x, y);
        let gear_child = self.assistant_gear_child_open();
        let viewport = self.renderer.viewport();
        let Some(mut menu) = self.overlays.menu.take() else {
            return;
        };
        if menu.begin_scrollbar_drag(x, y) || menu.input_click_in(x, y, viewport) {
            self.overlays.menu = Some(menu);
        } else if let Some((depth, index)) = menu.hit_path(x, y) {
            self.overlays.menu = Some(menu);
            self.activate_menu_item(depth, index);
        } else if menu.contains_tree(x, y) {
            self.overlays.menu = Some(menu);
        } else if gear_parent {
            self.on_assistant_click(HWND(self.hwnd_raw as *mut _), x, y);
        } else {
            if gear_child {
                self.ai.panel.show_gear = false;
            }
            self.toolbar_menu = None;
            self.overlays.slash_trigger = None;
        }
    }

    pub(super) fn menu_key(&mut self, key: u16, shift: bool, ctrl: bool) {
        self.cancel_menu_hover();
        if key == 0x1b {
            if self
                .overlays
                .menu
                .as_mut()
                .is_some_and(Menu::close_deepest_submenu)
            {
                return;
            }
            self.overlays.menu = None;
            self.toolbar_menu = None;
            self.overlays.slash_trigger = None;
            return;
        }
        if self.overlays.slash_trigger.is_some() && !ctrl && !shift && self.slash_query_is_empty() {
            let index = match key {
                0x31..=0x39 => Some((key - 0x31) as usize),
                0x30 => Some(9),
                _ => None,
            };
            if let Some(index) = index {
                if self
                    .overlays
                    .menu
                    .as_ref()
                    .and_then(|menu| menu.items.get(index))
                    .is_some_and(|item| !item.disabled && item.shortcut.is_some())
                {
                    self.activate_menu_item(0, index);
                }
                return;
            }
        }
        let slash_open = self.overlays.slash_trigger.is_some();
        let viewport = self.renderer.viewport();
        let Some(menu) = self.overlays.menu.as_mut() else {
            return;
        };
        if menu.color_palette_key_in(key, shift, ctrl, viewport) {
            return;
        }
        // Preserve cursor movement while typing in a searchable child.
        let editing_query = menu
            .search_mut()
            .is_some_and(|search| !search.text().is_empty());
        if key == 0x25 && !ctrl && !editing_query {
            if !menu.close_deepest_submenu() && self.assistant_gear_child_open() {
                self.overlays.menu = None;
            }
            return;
        }
        if key == 38 || key == 40 {
            menu.move_selection(if key == 38 { -1 } else { 1 });
        } else if key == 13 || (key == 0x27 && !ctrl && !editing_query) {
            if key == 13
                && menu.hover.is_none()
                && (slash_open
                    || menu.items.first().is_some_and(|item| {
                        matches!(
                            item.action,
                            MenuAction::CodeLanguage(..) | MenuAction::SetFontFamily(..)
                        )
                    }))
            {
                menu.move_selection(1);
            }
            let mut depth = 0;
            let mut selected = &*menu;
            while let Some(child) = selected.submenu.as_deref() {
                selected = child;
                depth += 1;
            }
            if let Some(index) = selected.hover {
                if key == 13
                    || selected
                        .items
                        .get(index)
                        .is_some_and(|item| Self::menu_action_opens_submenu(&item.action))
                {
                    self.activate_menu_item(depth, index);
                }
            }
        } else if let Some(search) = menu.search_mut() {
            let before = search.text().to_owned();
            let _ = search.key(key, shift, ctrl);
            if before != search.text() {
                menu.search_changed();
            }
        }
    }

    pub(super) fn remove_slash_trigger(&mut self) {
        let Some((path, offset)) = self.overlays.slash_trigger.take() else {
            return;
        };
        if self.active_file_path().as_ref() != Some(&path) {
            return;
        }
        let removed = self
            .shell
            .active_buffer_mut()
            .is_some_and(|buffer| Self::remove_slash_at(buffer, offset));
        if removed {
            self.after_doc_edit(false);
        }
    }

    pub(super) fn activate_menu_item(&mut self, depth: usize, index: usize) {
        self.cancel_menu_hover();
        let action = self
            .overlays
            .menu
            .as_ref()
            .and_then(|menu| Self::menu_action_at(menu, depth, index))
            .filter(|item| !item.disabled)
            .map(|item| item.action.clone());
        if let Some(action) = action {
            if Self::menu_action_opens_submenu(&action) {
                self.overlays.menu_submenu_target = Some((depth, index));
                self.run_menu_action(action);
                self.overlays.menu_submenu_target = None;
                return;
            }
            self.overlays.menu = None;
            self.overlays.menu_submenu_target = None;
            self.toolbar_menu = None;
            self.remove_slash_trigger();
            self.sync_input_scopes();
            self.run_menu_action(action);
        }
    }

    pub(super) fn menu_action_at(
        menu: &Menu<MenuAction>,
        depth: usize,
        index: usize,
    ) -> Option<&MenuItem<MenuAction>> {
        if depth == 0 {
            return menu.items.get(index);
        }
        menu.submenu
            .as_deref()
            .and_then(|submenu| Self::menu_action_at(submenu, depth - 1, index))
    }

    pub(super) fn menu_action_opens_submenu(action: &MenuAction) -> bool {
        if matches!(
            action,
            MenuAction::TreeColorMenu(..) | MenuAction::TreeBackgroundScope(_)
        ) {
            return true;
        }
        match action {
            MenuAction::BlockParagraphMenu
            | MenuAction::BlockFormatMenu
            | MenuAction::BlockAiMenu
            | MenuAction::BlockColorMenu(_)
            | MenuAction::TableRowsMenu(_)
            | MenuAction::TableColumnsMenu(_)
            | MenuAction::TableParagraphMenu(_)
            | MenuAction::FileIcon(_)
            | MenuAction::SortFiles
            | MenuAction::AiPermission(_)
            | MenuAction::MoveTabToWindowMenu(_)
            | MenuAction::MoveActiveTabToWindowMenu
            | MenuAction::SwitchWindowMenu
            | MenuAction::OpenCodexModelMenu
            | MenuAction::OpenCodexServiceTierMenu
            | MenuAction::OpenCodexReasoningMenu
            | MenuAction::AiSession(
                _,
                ai_sessions::SessionAction::Projects | ai_sessions::SessionAction::Colors,
            )
            | MenuAction::AiMessage(_, _, assistant::MessageAction::Mount) => true,
            MenuAction::ExportFile(path) => path.extension().is_some_and(|ext| {
                ["md", "mc", "markdown", "txt"]
                    .iter()
                    .any(|candidate| ext.eq_ignore_ascii_case(candidate))
            }),
            MenuAction::ToolbarAction(crate::ui::toolbar::Hit::MoreFormatting) => true,
            _ => false,
        }
    }

    pub(super) fn open_menu_submenu(&mut self, items: Vec<MenuItem<MenuAction>>) {
        let Some((depth, index)) = self.overlays.menu_submenu_target else {
            return;
        };
        if let Some(menu) = self.overlays.menu.as_mut() {
            menu.open_submenu_at(depth, index, items, self.renderer.viewport());
        }
    }

    pub(super) fn open_searchable_menu_submenu(
        &mut self,
        items: Vec<MenuItem<MenuAction>>,
        placeholder: &str,
    ) {
        let Some((depth, index)) = self.overlays.menu_submenu_target else {
            return;
        };
        if let Some(menu) = self.overlays.menu.as_mut() {
            menu.open_searchable_submenu_at(
                depth,
                index,
                items,
                self.renderer.viewport(),
                placeholder,
            );
        }
    }

    pub(super) fn run_menu_action(&mut self, action: MenuAction) {
        match action {
            MenuAction::PeerMenu(cmd) => self.run_peer_menu_cmd(cmd),
            MenuAction::SelectDocLens(lens) => self.set_active_doc_lens(lens),
            MenuAction::DeckAction(hit) => self.run_deck_hit(hit),
            MenuAction::PluginCommand(command, args) => {
                self.run_plugin_menu_command(&command, &args)
            }
            MenuAction::PluginPick(ticket, index) => {
                self.plugin_resolve_prompt(ticket, serde_json::json!(index))
            }
            MenuAction::PluginSelect(index) => self.plugin_select_option(index),
            MenuAction::PluginManage(id, action) => {
                if !action.is_empty() {
                    self.run_plugin_manage(&id, &action);
                }
            }
            MenuAction::AgendaAttachDocument(path) => self.agenda_attach_document(path),
            MenuAction::SetLibraryHidden(id, hidden) => self.set_library_hidden(&id, hidden),
            MenuAction::ManageHiddenLibraries => {
                self.open_settings("customization");
                self.overlays.settings_overlay =
                    Some(("customization".into(), "navigation".into()));
                self.paint(HWND::default()).ok();
                self.prefs.scroll = self
                    .prefs
                    .content_layout
                    .section_scroll("navigation")
                    .unwrap_or(0.0);
                self.invalidate_main();
            }
            MenuAction::SetTreeModuleIcons(module, visible) => {
                self.set_tree_module_icons(&module, visible)
            }
            MenuAction::TreeColorMenu(path, target) => {
                let current = Self::tree_current_color(&path, target);
                self.open_color_menu_submenu(Self::tree_color_items(&path, target), current)
            }
            MenuAction::SetTreeColor(path, target, color) => {
                if let Some(c) = color {
                    self.record_custom_color(c);
                }
                self.set_tree_color(&path, target, color)
            }
            MenuAction::AgendaColor(color) => {
                if let Some(c) = color.as_deref().and_then(crate::ui::styles::color) {
                    self.record_custom_color(c);
                }
                self.agenda_panel_hit(crate::ui::agenda::panel::Hit::Color(color), 0.0, 0.0)
            }
            MenuAction::TreeBackgroundScope(path) => {
                self.open_menu_submenu(Self::tree_scope_items(&path))
            }
            MenuAction::ToggleTreeBackgroundScope(path, folders) => {
                self.toggle_tree_background_scope(&path, folders)
            }
            MenuAction::SetScriptTrust(path, trusted) => {
                self.set_document_script_trust(&path, trusted)
            }
            MenuAction::ScriptSecuritySettings => self.open_document_script_security_settings(),
            MenuAction::HideTitleBarEntry(key) => {
                if let Some(descriptor) = app_settings::descriptor(key) {
                    self.app_settings
                        .write(descriptor, &SettingValue::Bool(false));
                    if let Err(error) = self.app_settings.flush() {
                        self.show_global_error_in(
                            crate::ui::notifications::Category::System,
                            mochi_i18n::message(
                                "app.menu_dispatch.title_bar_save_failed",
                                &[("error", error.to_string())],
                            ),
                        );
                    }
                    self.apply_setting_side_effects(key);
                }
            }
            MenuAction::HideNavigation(item) => {
                use crate::ui::navigation_preferences::{Action, Preferences};
                if !Preferences::read().hidden.contains(&item) {
                    self.edit_navigation_preferences(Action::Toggle(item));
                }
            }
            MenuAction::AiSession(id, action) => self.ai_session_action(&id, action),
            MenuAction::SelectAiWorkspaceAgentSource(kind) => {
                self.select_ai_workspace_agent_source(kind)
            }
            MenuAction::RefreshExternalAgentLogs => self.refresh_external_agent_logs(),
            MenuAction::OpenExternalAgentLogSettings => self.open_external_agent_log_settings(),
            MenuAction::AiPrompt(project_id) => self.ai_edit_prompt(project_id.as_deref()),
            MenuAction::ToggleFavorite(path) => self.toggle_favorite(&path),
            MenuAction::AiMessage(sid, mid, action) => {
                self.ai_message_action(&sid, &mid, action, 800.0, 220.0)
            }
            MenuAction::MountAiMessage(sid, mid, path) => {
                self.ai_toggle_mount_message(&sid, &mid, &path)
            }
            MenuAction::PickAiMessageDocuments(sid, mid) => {
                self.ai_activate_session_surface(&sid);
                self.open_object_picker(object_picker_host::Purpose::Message(sid, mid))
            }
            MenuAction::SelectAgent(id) => self.ai_select_agent(&id),
            MenuAction::SetAgentFollowUpFrequency(freq) => {
                if let Some(ws) = self.shell.workspace() {
                    let agent_id = self
                        .ai
                        .panel
                        .selected_agent_id
                        .as_deref()
                        .unwrap_or(mochi_core::ai::agent_config::GENERAL_ASSISTANT_ID);
                    let svc = mochi_core::ai::agent_config::AgentConfigService::new(&ws.root);
                    // 插件 Agent 的追问频率只在本次会话内生效（没有工作区配置可写）。
                    let saved = if agent_id.starts_with("plugin:") {
                        Ok(())
                    } else {
                        svc.update_agent_frequency(agent_id, freq)
                    };
                    if let Err(e) = saved {
                        self.show_global_error_in(
                            crate::ui::notifications::Category::Assistant,
                            mochi_i18n::message(
                                "app.menu_dispatch.setting_save_failed",
                                &[("error", e.to_string())],
                            ),
                        );
                    } else {
                        self.ai.panel.follow_up_frequency = freq;
                        if freq == mochi_core::ai::FollowUpFrequency::Never {
                            self.cancel_follow_up_jobs();
                        }
                        self.invalidate_main();
                    }
                }
            }
            MenuAction::OpenAgentDefinitions => {
                self.agent.section = 0;
                self.state.view = WorkspaceView::AgentConfig;
                self.invalidate_main();
                self.sync_state();
            }
            MenuAction::MountAiSession(path) => self.ai_toggle_mount_session(&path),
            MenuAction::PickAiMountDocument => {
                self.ai_activate_surface(self.ai_surfaces.focused);
                if let Some(id) = self.ai.panel.active.as_ref().map(|c| c.id.clone()) {
                    self.open_object_picker(object_picker_host::Purpose::Session(id));
                }
            }
            MenuAction::LibraryScope(index, kind) => {
                if let Some(index) = index {
                    self.shell.select_library(index);
                } else {
                    self.shell.select_type(&kind);
                }
                self.side.search.clear();
                self.side.scroll = 0.0;
                self.state.view = WorkspaceView::Editor;
                self.invalidate_main();
                self.sync_state();
            }
            MenuAction::EnterTreeFolder(path) => {
                self.finish_sidebar_edit();
                match self.shell.enter_tree_folder(&path) {
                    Ok(()) => {
                        self.side.search.clear();
                        self.side.scroll = 0.0;
                        self.side.layout = SidebarLayout::default();
                    }
                    Err(error) => self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        error.to_string(),
                    ),
                }
                self.invalidate_main();
                self.sync_state();
            }
            MenuAction::LeaveTreeFolder => {
                self.shell.leave_tree_folder();
                self.side.search.clear();
                self.side.scroll = 0.0;
                self.side.layout = SidebarLayout::default();
                self.invalidate_main();
                self.sync_state();
            }
            MenuAction::CloseTabs(index, mode) => {
                if self.workspace_panes_visible() {
                    let selected = self.shell.tabs().get(index).map(|t| t.id);
                    let l = &self.split.layout;
                    let pane = selected
                        .and_then(|id| {
                            std::iter::once(l.focused_pane)
                                .chain(l.pane_ids())
                                .find(|&p| l.pane(p).is_some_and(|lp| lp.tabs().contains(&id)))
                        })
                        .unwrap_or(l.focused_pane);
                    let tabs = l.pane(pane).map(|p| p.tabs().to_vec()).unwrap_or_default();
                    let position = tabs
                        .iter()
                        .position(|id| Some(*id) == selected)
                        .unwrap_or(0);
                    for (i, id) in tabs.into_iter().enumerate().rev() {
                        if (mode != "others" || Some(id) != selected)
                            && (mode != "right" || i > position)
                            && !self.close_workspace_tab(pane, id)
                        {
                            break;
                        }
                    }
                    return;
                }
                let closing = self
                    .shell
                    .tabs()
                    .iter()
                    .enumerate()
                    .filter(|(i, t)| {
                        !t.pinned
                            && match mode {
                                "others" => *i != index,
                                "right" => *i > index,
                                _ => true,
                            }
                    })
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>();
                for i in closing.into_iter().rev() {
                    if !self.close_tab_with_conflict_ui(i) {
                        break;
                    }
                }
                self.invalidate_main();
                self.sync_state();
            }
            MenuAction::ExportDocument(source, format) => {
                self.overlays.export_form =
                    Some(crate::ui::export_dialog::State::new(source, format));
                self.focus = Focus::Dialog;
            }
            MenuAction::SaveAsTemplate(path) => {
                let content = self
                    .shell
                    .tabs()
                    .iter()
                    .find(|tab| tab.path() == Some(path.as_path()))
                    .and_then(|tab| tab.buffer())
                    .map(|buffer| buffer.text().to_owned())
                    .or_else(|| std::fs::read_to_string(&path).ok());
                match content {
                    Some(content) => self.open_template_dialog(content),
                    None => self.show_global_notice(mochi_i18n::text(
                        "app.menu_dispatch.template_requires_text",
                    )),
                }
            }
            MenuAction::FileIcon(path) => {
                self.open_searchable_menu_submenu(
                    file_icons::items(&path),
                    mochi_i18n::text("app.menu_dispatch.file_icon_search_placeholder"),
                );
            }
            MenuAction::SetFileIcon(path, value) => {
                self.save_file_icon(path, value);
            }
            MenuAction::SortFiles => {
                let items = [
                    (mochi_i18n::text("app.menu_dispatch.sort.custom"), "manual"),
                    (mochi_i18n::text("app.menu_dispatch.sort.name_asc"), "name"),
                    (
                        mochi_i18n::text("app.menu_dispatch.sort.name_desc"),
                        "name-desc",
                    ),
                ]
                .into_iter()
                .map(|(name, value)| MenuItem::new(name, MenuAction::SetSort(value.into())))
                .collect();
                self.open_menu_submenu(items);
            }
            MenuAction::SetSort(mode) => {
                self.shell.set_sort_mode(&mode);
                self.persist_chrome_setting("sidebar.sortOrder", SettingValue::Text(mode));
                self.apply_setting_side_effects("sidebar.sortOrder");
            }
            MenuAction::ImportFiles(parent) => {
                let parent = if parent.as_os_str().is_empty() {
                    self.shell.tree_root()
                } else {
                    Some(parent)
                };
                if let (Some(parent), Some(sources)) = (
                    parent,
                    platform::pick_import_files(HWND(self.hwnd_raw as *mut _)),
                ) {
                    if sources.is_empty() {
                        return;
                    }
                    if self.shell.library_root_for_path(&parent).is_some() {
                        self.request_external_import(&sources, parent);
                    } else if let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) {
                        self.file_jobs
                            .submit(parent.clone(), self.hwnd_raw, move || {
                                let report =
                                    mochi_core::external_import::copy_paths(&sources, &parent);
                                Ok(crate::file_runtime::Payload::Imported {
                                    root,
                                    target: parent,
                                    report,
                                })
                            });
                    }
                }
            }
            MenuAction::ExportFile(source) => {
                if source.extension().is_some_and(|ext| {
                    ["md", "mc", "markdown", "txt"]
                        .iter()
                        .any(|e| ext.eq_ignore_ascii_case(e))
                }) {
                    let items = [("PDF", "pdf"), ("HTML", "html"), ("Markdown", "markdown")]
                        .into_iter()
                        .map(|(label, format)| {
                            MenuItem::new(
                                label,
                                MenuAction::ExportDocument(source.clone(), format.into()),
                            )
                        })
                        .collect();
                    self.open_menu_submenu(items);
                    return;
                }
                if let Some(target) = platform::save_file(
                    HWND(self.hwnd_raw as *mut _),
                    &source.file_name().unwrap_or_default().to_string_lossy(),
                ) {
                    if !mochi_core::paths::paths_equal(&source, &target) {
                        match std::fs::copy(source, &target) {
                            Ok(_) => self.show_export_completed_toast(&target),
                            Err(e) => self.show_global_error_in(
                                crate::ui::notifications::Category::Document,
                                mochi_i18n::message(
                                    "app.menu_dispatch.copy_file_failed",
                                    &[("error", e.to_string())],
                                ),
                            ),
                        }
                    }
                }
            }
            MenuAction::NewSubdocument(parent) => {
                self.overlays.dialog = Some(Dialog::prompt(
                    mochi_i18n::text("app.menu_dispatch.subdocument.title"),
                    parent
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    TextField::localized("app.menu_dispatch.subdocument.name_placeholder"),
                    vec![
                        DialogButton {
                            label: mochi_i18n::text("app.common.cancel").into(),
                            kind: ButtonKind::Ghost,
                            action: DialogAction::Dismiss,
                        },
                        DialogButton {
                            label: mochi_i18n::text("app.common.create").into(),
                            kind: ButtonKind::Primary,
                            action: DialogAction::CreateSubdocument(parent),
                        },
                    ],
                    DialogAction::Dismiss,
                ));
                self.focus = Focus::Dialog;
            }
            MenuAction::Properties(path) => {
                let description = match std::fs::metadata(&path) {
                    Ok(m) => mochi_i18n::message(
                        "app.menu_dispatch.properties.description",
                        &[
                            (
                                "path",
                                mochi_core::paths::to_native_separators(&path.to_string_lossy()),
                            ),
                            ("size", viewer::format_size(m.len())),
                            (
                                "kind",
                                mochi_i18n::text(if m.is_dir() {
                                    "app.menu_dispatch.properties.folder"
                                } else {
                                    "app.menu_dispatch.properties.file"
                                })
                                .to_owned(),
                            ),
                        ],
                    ),
                    Err(e) => e.to_string(),
                };
                self.overlays.dialog = Some(Dialog::confirm(
                    mochi_i18n::text("app.menu_dispatch.properties.title"),
                    description,
                    None,
                    vec![DialogButton {
                        label: mochi_i18n::text("app.menu_dispatch.properties.close").into(),
                        kind: ButtonKind::Primary,
                        action: DialogAction::Dismiss,
                    }],
                    DialogAction::Dismiss,
                ));
                self.focus = Focus::Dialog;
            }
            MenuAction::AiPermission(path) => {
                let items = [
                    (
                        mochi_i18n::text("app.menu_dispatch.ai_permission.inherit"),
                        "inherit",
                    ),
                    (
                        mochi_i18n::text("app.menu_dispatch.ai_permission.invisible"),
                        "invisible",
                    ),
                    (
                        mochi_i18n::text("app.menu_dispatch.ai_permission.readonly"),
                        "readonly",
                    ),
                    (
                        mochi_i18n::text("app.menu_dispatch.ai_permission.suggest"),
                        "suggest",
                    ),
                    (
                        mochi_i18n::text("app.menu_dispatch.ai_permission.modify"),
                        "modify",
                    ),
                ]
                .into_iter()
                .map(|(label, level)| {
                    MenuItem::new(
                        label,
                        MenuAction::SetAiPermission(path.clone(), level.into()),
                    )
                })
                .collect();
                self.open_menu_submenu(items);
            }
            MenuAction::SetAiPermission(path, level) => {
                if let Some(svc) = &self.ai.permissions {
                    let result = if level == "inherit" {
                        svc.remove_folder_permission(&path.to_string_lossy())
                    } else {
                        svc.set_folder_permission(
                            &path.to_string_lossy(),
                            mochi_core::ai::permission::AiPermissionLevel::from_wire(&level),
                        )
                    };
                    match result {
                        Ok(()) => {
                            self.state.status_text =
                                mochi_i18n::text("app.menu_dispatch.ai_permission.updated").into();
                        }
                        Err(error) => self.show_global_error_in(
                            crate::ui::notifications::Category::Assistant,
                            error.to_string(),
                        ),
                    }
                }
            }
            MenuAction::FileToAssistant(path) => {
                self.ai_focus_surface(ai_surfaces::Surface::Companion);
                self.add_ai_attachments(vec![path]);
                self.state.ai_panel_open = true;
                self.set_right_panel(RightPanel::Assistant);
                self.focus = Focus::AiInput;
            }
            MenuAction::BaseCellToAssistant(path, context) => {
                self.ai_focus_surface(ai_surfaces::Surface::Companion);
                let content = context.content;
                let selection = assistant::context::SelectionContext {
                    path: mochi_core::paths::forward_slash_path(&path),
                    title: Some(context.title),
                    start_line: 1,
                    end_line: 1,
                    from: 0,
                    to: content.len(),
                    text: content.clone(),
                    original_hash: assistant::context::hash_text(&content),
                    blocks: Vec::new(),
                }
                .to_value();
                assistant::context::add_pending_selection(
                    &mut self.ai.panel.pending_selections,
                    selection,
                );
                self.state.ai_panel_open = true;
                self.set_right_panel(RightPanel::Assistant);
                self.focus = Focus::AiInput;
            }
            MenuAction::BaseCellInsert(record, field, direction) => {
                let inserted = match self.active_base_state_mut() {
                    Some(state) => state.insert_next_to_cell(record, field, direction),
                    None => false,
                };
                if inserted {
                    self.after_active_base_mutation();
                    self.state.status_text =
                        mochi_i18n::text("app.menu_dispatch.base_cell_inserted").into();
                }
                self.sync_state();
            }
            MenuAction::MindMapNode(action) => self.run_mindmap_menu_action(action),
            MenuAction::SelectionAi(template, append) => {
                self.focus = Focus::Main;
                self.editor_engaged = true;
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    if !buffer.has_selection() {
                        let (ls, le) =
                            crate::ui::format::line_range(buffer.text(), buffer.cursor());
                        if ls < le {
                            buffer.set_cursor(ls, false);
                            buffer.set_cursor(le, true);
                        }
                    }
                }
                if let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) {
                    let text = buffer.selected_text();
                    let language = if text.chars().any(|c| ('\u{4e00}'..='\u{9fa5}').contains(&c)) {
                        "英文"
                    } else {
                        "中文"
                    };
                    self.start_selection_ai(
                        template
                            .replace("{{selection}}", text)
                            .replace("{{targetLanguage}}", language),
                        append,
                    );
                }
            }
            MenuAction::QuoteSelectionToCanvas => self.quote_selection_to_canvas(),
            MenuAction::SelectionToAssistant => {
                if !self.has_mochi_ai() {
                    return;
                }
                let selection = self.ai_current_selection();
                self.ai_focus_surface(ai_surfaces::Surface::Companion);
                if let Some(selection) = selection {
                    assistant::context::add_pending_selection(
                        &mut self.ai.panel.pending_selections,
                        selection,
                    );
                }
                self.state.ai_panel_open = true;
                self.set_right_panel(RightPanel::Assistant);
                self.focus = Focus::AiInput;
            }
            MenuAction::SplitRight(path) => self.split_to_right(path),
            MenuAction::WorkspaceSplit(direction) => {
                self.split_workspace(direction, self.workspace_current_tab());
            }
            MenuAction::WorkspaceAi => {
                if self.has_mochi_ai() {
                    self.split_workspace_ai();
                }
            }
            MenuAction::WorkspaceClose => {
                self.close_split_view();
            }
            MenuAction::WorkspaceNext => {
                self.focus_next_workspace_pane(false);
            }
            MenuAction::WorkspaceMoveTab => {
                self.move_workspace_tab_next();
            }
            MenuAction::PinTab(i) => {
                self.toggle_tab_pin_and_sync(i);
            }
            MenuAction::CloseTab(i) => {
                if self.workspace_panes_visible() {
                    if let Some(id) = self.shell.tabs().get(i).map(|t| t.id) {
                        self.close_workspace_tab(self.split.layout.focused_pane, id);
                    }
                    return;
                }
                if self.close_tab_with_conflict_ui(i) {
                    self.invalidate_main();
                    self.sync_state();
                }
            }
            MenuAction::NewWindow(path, ai) => self.open_new_window(path.as_deref(), ai),
            MenuAction::MoveTabToNewWindow(index) => self.move_tab_to_new_window(index),
            MenuAction::MoveTabToWindowMenu(index) => {
                self.open_menu_submenu(self.move_tab_to_window_submenu_items(index))
            }
            MenuAction::MoveTabToWindow(index, target_hwnd) => {
                self.move_tab_to_existing_window(index, target_hwnd)
            }
            MenuAction::MoveActiveTabToNewWindow => self.move_active_tab_to_new_window(),
            MenuAction::MoveActiveTabToWindowMenu => {
                self.open_menu_submenu(self.move_active_tab_to_window_submenu_items())
            }
            MenuAction::SwitchWindowMenu => {
                self.open_menu_submenu(self.switch_window_submenu_items())
            }
            MenuAction::ActivateWindow(target_hwnd) => self.switch_to_mochi_window(target_hwnd),
            MenuAction::InsertScriptButton => self.insert_script_button(),
            MenuAction::NewLink(parent) => self.open_link_dialog(parent),
            MenuAction::OpenFolderAsBase(folder) => {
                let folder = if folder.as_os_str().is_empty() {
                    self.shell.tree_root()
                } else {
                    Some(folder)
                };
                if let Some(folder) = folder {
                    self.open_folder_as_base(&mochi_core::paths::normalize_native_path(&folder));
                }
            }
            MenuAction::NewBase(parent) => {
                let parent = if parent.as_os_str().is_empty() {
                    self.shell.tree_root()
                } else {
                    Some(parent)
                };
                if let Some(parent) = parent {
                    self.open_base_dialog(parent);
                }
            }
            MenuAction::NewCanvas(parent) => {
                let parent = if parent.as_os_str().is_empty() {
                    self.shell.tree_root()
                } else {
                    Some(parent)
                };
                if let Some(parent) = parent {
                    self.create_default_canvas(parent);
                }
            }
            MenuAction::NewMindMap(parent) => {
                let parent = if parent.as_os_str().is_empty() {
                    self.shell.tree_root()
                } else {
                    Some(parent)
                };
                if let Some(parent) = parent {
                    self.create_default_mindmap(parent);
                }
            }
            MenuAction::AgendaPick(slot, value) => self.agenda_pick(slot, value),
            MenuAction::NewFile(parent) => {
                let parent = if parent.as_os_str().is_empty() {
                    self.shell.tree_root()
                } else {
                    Some(parent)
                };
                if let Some(parent) = parent {
                    self.open_template_picker(parent);
                }
            }
            MenuAction::NewFolder(parent) if parent.as_os_str().is_empty() => {
                let Some(root) = self.shell.tree_root() else {
                    return;
                };
                self.open_create_dialog(root, true);
            }
            MenuAction::NewFolder(parent) => {
                self.start_sidebar_edit(EditKind::NewFolder { parent }, "")
            }
            MenuAction::NewMappedFolder(parent) => {
                let parent = if parent.as_os_str().is_empty() {
                    self.shell.tree_root()
                } else {
                    Some(parent)
                };
                let Some(parent) = parent else {
                    return;
                };
                let Some(library) = self.shell.library_root_for_path(&parent) else {
                    self.show_global_notice(mochi_i18n::text(
                        "app.menu_dispatch.mapped_folder.requires_library",
                    ));
                    return;
                };
                self.open_mapped_folder_dialog(library);
            }
            MenuAction::DuplicateFile(source) => match self.shell.duplicate_file(&source) {
                Ok(copy) => {
                    self.set_local_status(mochi_i18n::message(
                        "app.menu_dispatch.duplicate.created",
                        &[(
                            "name",
                            copy.file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                        )],
                    ));
                    self.sync_state();
                }
                Err(error) => self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message(
                        "app.menu_dispatch.duplicate.failed",
                        &[("error", error.to_string())],
                    ),
                ),
            },
            MenuAction::RenamePath(path) => self.open_rename_dialog(path),
            MenuAction::DeletePath(path) => self.open_delete_dialog(path),
            MenuAction::OpenQuickOpen => self.toggle_command(command::Mode::Files),
            MenuAction::Refresh => {
                self.shell.refresh_tree();
                self.sync_state();
            }
            MenuAction::RefreshTab(path) => {
                if path.is_file() {
                    self.shell.reload_file(&path);
                }
                self.refresh_open_folder_bases();
                self.invalidate_main();
                self.sync_state();
            }
            MenuAction::Rename(row) => {
                let Some(name) = self.shell.rows().get(row).map(|r| r.name.clone()) else {
                    return;
                };
                self.start_sidebar_edit(EditKind::Rename { row }, &name);
            }
            MenuAction::Delete(row) => {
                let Some(path) = self.shell.rows().get(row).map(|row| row.path.clone()) else {
                    return;
                };
                self.open_delete_dialog(path);
            }
            MenuAction::CopyPath(p) => {
                let normalized = mochi_core::paths::to_native_separators(&p.to_string_lossy());
                let copied = platform::copy_to_clipboard(&normalized);
                self.show_global_feedback_in(
                    crate::ui::notifications::Category::Document,
                    if copied {
                        status::NoticeKind::Silent
                    } else {
                        status::NoticeKind::Error
                    },
                    if copied {
                        mochi_i18n::text("app.menu_dispatch.copy.path")
                    } else {
                        mochi_i18n::text("app.common.copy_failed")
                    },
                );
            }
            MenuAction::CopyRelativePath(path) => {
                let relative = self
                    .shell
                    .workspace()
                    .and_then(|workspace| workspace_relative_forward_path(&workspace.root, &path));
                let copied = relative.as_deref().is_some_and(platform::copy_to_clipboard);
                self.show_global_feedback_in(
                    crate::ui::notifications::Category::Document,
                    if copied {
                        status::NoticeKind::Silent
                    } else {
                        status::NoticeKind::Error
                    },
                    if copied {
                        mochi_i18n::text("app.menu_dispatch.copy.relative_path")
                    } else {
                        mochi_i18n::text("app.menu_dispatch.copy.relative_path_outside_workspace")
                    },
                );
            }
            MenuAction::CopyMochiUrl(p, is_dir) => {
                let kind = if is_dir {
                    ResourceKind::Directory
                } else {
                    ResourceKind::File
                };
                let root = self.shell.workspace().map(|ws| ws.root.clone());
                let copied = platform::copy_to_clipboard(&build_mochi_resource_url(
                    &p,
                    kind,
                    root.as_deref(),
                ));
                self.show_global_feedback_in(
                    crate::ui::notifications::Category::Document,
                    if copied {
                        status::NoticeKind::Silent
                    } else {
                        status::NoticeKind::Error
                    },
                    if copied {
                        mochi_i18n::text("app.menu_dispatch.copy.mochi_link")
                    } else {
                        mochi_i18n::text("app.common.copy_failed")
                    },
                );
            }
            MenuAction::ObjectPresentation(start, text) => {
                self.set_object_presentation(start, text)
            }
            MenuAction::CopyObjectLink(url) => {
                let copied = platform::copy_to_clipboard(&url);
                self.show_global_feedback_in(
                    crate::ui::notifications::Category::Document,
                    if copied {
                        status::NoticeKind::Silent
                    } else {
                        status::NoticeKind::Error
                    },
                    if copied {
                        mochi_i18n::text("app.common.copied")
                    } else {
                        mochi_i18n::text("app.common.copy_failed")
                    },
                );
            }
            MenuAction::InsertObject => {
                self.open_object_picker(object_picker_host::Purpose::Insert)
            }
            MenuAction::ShowInExplorer(p) => {
                platform::show_in_explorer(&mochi_core::paths::normalize_native_path(&p))
            }
            MenuAction::ShowInFileTree(path) => self.show_in_file_tree(&path),
            MenuAction::PickInboxLibrary(i) => self.views.inbox.target_library = i,
            MenuAction::SetEnum(index, value) => {
                if let Some(d) = app_settings::descriptors().get(index) {
                    if d.key == "ai.editApplyMode" && value == "auto" {
                        self.overlays.dialog = Some(Dialog::confirm(
                            mochi_i18n::text("app.menu_dispatch.auto_apply.title"),
                            mochi_i18n::text("app.menu_dispatch.auto_apply.description"),
                            Some(mochi_i18n::text("app.menu_dispatch.auto_apply.note").into()),
                            vec![
                                DialogButton {
                                    label: mochi_i18n::text("app.common.cancel").into(),
                                    kind: ButtonKind::Ghost,
                                    action: DialogAction::Dismiss,
                                },
                                DialogButton {
                                    label: mochi_i18n::text("app.menu_dispatch.auto_apply.confirm")
                                        .into(),
                                    kind: ButtonKind::Danger,
                                    action: DialogAction::EnableAutomaticAiEdits,
                                },
                            ],
                            DialogAction::Dismiss,
                        ));
                        self.focus = Focus::Dialog;
                        return;
                    }
                    self.app_settings.write(d, &SettingValue::Text(value));
                    let _ = self.app_settings.flush();
                    let key = d.key.clone();
                    self.apply_setting_side_effects(&key);
                }
            }
            MenuAction::SetFontFamily(index, value) => {
                self.apply_font_family_setting(index, value);
            }
            MenuAction::CodeLanguage(start, lang) => {
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    if let Some(range) = code_blocks::language_range(buffer.text(), start) {
                        let language = if lang == "plaintext" { "" } else { &lang };
                        if buffer.text().get(range.clone()) != Some(language) {
                            buffer.replace_range(range, language);
                            self.after_doc_edit(false);
                        }
                        self.editor_engaged = false;
                    }
                }
            }
            MenuAction::OpenTab(p) => {
                if self.open_file_from_ui(&p) {
                    self.invalidate_main();
                    self.sync_state();
                }
            }
            MenuAction::Format(f) => self.apply_format(f),
            MenuAction::ToolbarAction(hit) => self.on_toolbar_click(hit),
            MenuAction::SelectProviderModel(provider_id, model) => {
                if let Some(form) = self
                    .prefs
                    .providers
                    .form
                    .as_mut()
                    .filter(|form| form.id == provider_id)
                {
                    form.fields[2].set_text(&model);
                    form.focus = 2;
                    let provider = form.value();
                    self.prefs.providers.status = if model.is_empty() && provider.is_cli_backend() {
                        mochi_i18n::message(
                            "app.menu_dispatch.provider.cli_default_model_selected",
                            &[("provider", provider.cli_display_name().to_owned())],
                        )
                    } else {
                        mochi_i18n::message(
                            "app.menu_dispatch.provider.model_selected",
                            &[("model", model)],
                        )
                    };
                }
            }
            MenuAction::SelectProviderProtocol(provider_id, protocol) => {
                // 模型列表或连接测试都属于上一个协议。应用本次修改前先取消；
                // 自定义端点可以在协议变化时保持不变，所以模型响应守卫里的
                // 端点检查不足以拦下过期结果。
                self.cancel_provider_models();
                self.cancel_provider_test();
                if let Some(form) = self
                    .prefs
                    .providers
                    .form
                    .as_mut()
                    .filter(|form| form.id == provider_id)
                {
                    if form.apply_protocol(&protocol) {
                        self.prefs.providers.status = if providers::is_cli_protocol(&protocol) {
                            mochi_i18n::message(
                                "app.menu_dispatch.provider.cli_protocol_selected",
                                &[("protocol", providers::protocol_label(&protocol).to_owned())],
                            )
                        } else {
                            mochi_i18n::message(
                                "app.menu_dispatch.provider.protocol_selected",
                                &[("protocol", providers::protocol_label(&protocol).to_owned())],
                            )
                        };
                        self.focus = Focus::ProviderField;
                    }
                }
            }
            MenuAction::SelectProviderPreset(provider_id, index) => {
                if self
                    .prefs
                    .providers
                    .form
                    .as_ref()
                    .is_some_and(|form| form.id == provider_id)
                {
                    self.cancel_provider_models();
                    self.cancel_provider_test();
                    if self
                        .prefs
                        .providers
                        .form
                        .as_mut()
                        .unwrap()
                        .apply_preset(index)
                    {
                        self.prefs.providers.status = if index.is_some() {
                            mochi_i18n::text("app.menu_dispatch.provider.preset_filled").into()
                        } else {
                            mochi_i18n::text("app.menu_dispatch.provider.preset_custom").into()
                        };
                        self.focus = Focus::ProviderField;
                    }
                }
            }
            MenuAction::SelectChatProvider(provider_id) => {
                self.select_chat_provider(&provider_id);
            }
            MenuAction::AddCodexProvider => self.add_codex_provider_from_chat(),
            MenuAction::AddCliProvider(protocol) => self.add_cli_provider_from_chat(&protocol),
            MenuAction::OpenCodexProviderSettings => self.open_codex_provider_settings(),
            MenuAction::OpenCodexModelMenu => self.open_codex_model_menu(),
            MenuAction::OpenCodexServiceTierMenu => self.open_codex_service_tier_menu(),
            MenuAction::OpenCodexReasoningMenu => self.open_codex_reasoning_menu(),
            MenuAction::RefreshCodexCatalog => self.refresh_codex_catalog(),
            MenuAction::CancelCodexProbe => self.cancel_codex_probe(),
            MenuAction::SelectCodexModel(model) => self.select_codex_model(&model),
            MenuAction::SelectCodexServiceTier(tier) => self.select_codex_service_tier(&tier),
            MenuAction::SelectCodexReasoningEffort(effort) => {
                self.select_codex_reasoning_effort(&effort)
            }
            MenuAction::WorkflowProvider(node_id, value) => {
                let v = &self.workflows.view;
                if v.run.is_none()
                    && v.selected_node
                        .and_then(|i| v.draft.as_ref()?.nodes.get(i))
                        .is_some_and(|n| n.id == node_id)
                {
                    let result = self.workflows.view.edit_parameter("/config/provider_id");
                    match result {
                        Ok(()) => {
                            if let Some(value) = value {
                                self.workflows.view.field.set_text(&value);
                                if let Err(error) = self.workflows.view.apply_node() {
                                    self.workflows.view.error = error;
                                }
                            }
                            self.focus = Focus::Workflow;
                        }
                        Err(error) => self.workflows.view.error = error,
                    }
                }
            }
            MenuAction::WorkflowReference(node_id, path, reference) => {
                let v = &mut self.workflows.view;
                if v.run.is_none()
                    && v.editor == Some(crate::ui::workflows::Editor::Parameter)
                    && v.parameter == path
                    && v.selected_node
                        .and_then(|i| v.draft.as_ref()?.nodes.get(i))
                        .is_some_and(|n| n.id == node_id)
                {
                    v.field.buffer.insert(&format!("{{{{ {reference} }}}}"));
                    self.focus = Focus::Workflow;
                }
            }
            MenuAction::WorkflowAction(hit) => {
                if let Err(error) = self.workflows_action(hit) {
                    self.workflows.view.error = error;
                }
            }
            MenuAction::InsertMath => self.insert_editor_math(),
            MenuAction::InsertMermaid => self.insert_mermaid_block(),
            MenuAction::SlashAi(kind) => self.run_slash_ai(kind),
            MenuAction::PropertyPresetAdd(key) => self.apply_property_preset_action(&key, None),
            MenuAction::PropertySetStatus(key, val) => {
                self.apply_property_preset_action(&key, Some(&val))
            }
            MenuAction::PropertyBeginEdit(target) => self.begin_property_chip_edit(target),
            MenuAction::PropertyCustomNew => {
                if let Some(path) = self.active_file_path() {
                    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
                    if let Some(b) = self.shell.active_buffer_mut() {
                        let body_start = crate::ui::document::parse_ranged(b.text()).body_start;
                        if body_start == 0 {
                            let next = crate::ui::properties_header::ensure_frontmatter(
                                b.text(),
                                0,
                                &today,
                            );
                            let len = b.text().len();
                            b.replace_range_select(0..len, &next, 0..0);
                            self.after_doc_edit(true);
                        }
                    }
                    self.doc.set_props_collapsed(&path, false);
                    self.begin_property_chip_edit(
                        crate::ui::properties_header::EditTarget::NewProperty,
                    );
                }
            }
            MenuAction::ToggleHeadingFold(start) => {
                if let Some(path) = self.active_file_path() {
                    self.doc.toggle_heading_fold(&path, start);
                    self.invalidate_main();
                }
            }
            MenuAction::InsertHtmlDemo => self.insert_html_demo(),
            MenuAction::ImageWidth(start) => self.open_image_width(start),
            MenuAction::PreviewEditorImage(start) => {
                self.overlays.image_preview = self.editor_image_source(start);
            }
            MenuAction::CopyEditorImage(start) => self.copy_editor_image(start),
            MenuAction::CommentSelection => self.begin_selection_comment(),
            MenuAction::BlockParagraphMenu => self.open_block_paragraph_menu(),
            MenuAction::BlockFormatMenu => self.open_block_format_menu(),
            MenuAction::BlockAiMenu => self.open_block_ai_menu(),
            MenuAction::BlockAlign(alignment) => self.apply_block_alignment(alignment),
            MenuAction::BlockIndent(outdent) => self.apply_block_indent(outdent),
            MenuAction::BlockColorMenu(highlight) => self.open_block_color_menu(highlight),
            MenuAction::TableRowsMenu(at) => self.open_table_rows_menu(at),
            MenuAction::TableBlankRow(at, below) => self.insert_blank_table_row(at, below),
            MenuAction::TableColumnsMenu(at) => self.open_table_columns_menu(at),
            MenuAction::TableParagraphMenu(at) => self.open_table_paragraph_menu(at),
            MenuAction::TableBorders(at) => self.open_table_borders_popup(at),
            MenuAction::Block(start, action) => {
                if self.commit_table_cell() {
                    self.edit_block(start, action);
                }
            }
            MenuAction::OutlineColor { heading, color } => {
                if let Some(c) = color {
                    self.record_custom_color(c);
                }
                self.set_outline_color(heading, color)
            }
            MenuAction::Container(start, action) => self.container_action(start, action),
            MenuAction::Table(at, action) => {
                if !self.commit_table_cell() {
                    return;
                }
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    let prev_pos = table_edit::grid_position(buffer.text(), at);
                    if table_edit::apply(buffer, at, action) {
                        let keep_cell = matches!(
                            action,
                            table_edit::Action::RowBefore
                                | table_edit::Action::RowAfter
                                | table_edit::Action::ColumnBefore
                                | table_edit::Action::ColumnAfter
                        );
                        let target_cell = keep_cell.then(|| {
                            prev_pos
                                .and_then(|pos| {
                                    let (r, c) = match action {
                                        table_edit::Action::RowBefore => (pos.row, pos.col),
                                        table_edit::Action::RowAfter => (pos.row + 1, pos.col),
                                        table_edit::Action::ColumnBefore => (pos.row, pos.col),
                                        table_edit::Action::ColumnAfter => (pos.row, pos.col + 1),
                                        _ => return None,
                                    };
                                    table_edit::cell_offset_at(buffer.text(), pos.table_start, r, c)
                                })
                                .unwrap_or(at)
                        });
                        self.after_doc_edit(true);
                        self.focus = Focus::Main;
                        self.editor_engaged = keep_cell
                            || matches!(
                                action,
                                table_edit::Action::ParagraphBefore
                                    | table_edit::Action::ParagraphAfter
                            );
                        if let Some(cell_offset) = target_cell {
                            self.pending_table_cell = Some(cell_offset);
                            self.invalidate_main();
                        }
                    }
                }
            }
            MenuAction::EditorCopy => {
                self.clipboard_copy(false);
            }
            MenuAction::EditorCut => {
                self.clipboard_copy(true);
            }
            MenuAction::EditorPaste => {
                if !matches!(self.focus, Focus::TableCell | Focus::AiInput) {
                    self.focus = Focus::Main;
                    self.editor_engaged = true;
                }
                self.clipboard_paste();
            }
            MenuAction::EditorPastePlain => {
                if !matches!(self.focus, Focus::TableCell | Focus::AiInput) {
                    self.focus = Focus::Main;
                    self.editor_engaged = true;
                }
                self.clipboard_paste_mode(true);
            }
            MenuAction::EditorSelectAll => {
                let rendered_document = self.content() == MainContent::Document;
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    if rendered_document {
                        self.doc.select_current_block_or_all(buffer);
                    } else {
                        buffer.select_all();
                    }
                    self.focus = Focus::Main;
                    self.editor_engaged = true;
                    self.after_doc_selection_change(true);
                }
            }
            MenuAction::ClearTextColor(highlight) => {
                if self
                    .shell
                    .active_buffer_mut()
                    .is_some_and(|buffer| crate::ui::rich::clear_color(buffer, highlight))
                {
                    self.after_doc_edit(false);
                }
            }
            MenuAction::TextColor(highlight, color) => {
                self.record_custom_color(color);
                self.settings.set(
                    if highlight {
                        "mochi:last-highlight-color"
                    } else {
                        "mochi:last-text-color"
                    },
                    &format!("#{color:06X}"),
                );
                let _ = self.settings.flush();
                self.apply_text_color(highlight, color);
            }
            MenuAction::SetColorSetting(index, value) => {
                if let Some(c) = crate::ui::styles::color(&value) {
                    self.record_custom_color(c);
                }
                if let Some(descriptor) = app_settings::descriptors().get(index) {
                    self.app_settings
                        .write(descriptor, &SettingValue::Text(value));
                    let _ = self.app_settings.flush();
                    self.apply_setting_side_effects(&descriptor.key);
                }
            }
            MenuAction::PickSystemColor(template, current) => {
                let mut slots = [0xFFFFFFu32; 16];
                for (slot, color) in slots.iter_mut().zip(self.recent_custom_colors()) {
                    *slot = color;
                }
                if let Some(color) = platform::pick_color(
                    HWND(self.hwnd_raw as *mut _),
                    current.unwrap_or(color_picker::DEFAULT_TEXT_COLOR),
                    &mut slots,
                ) {
                    self.record_custom_color(color);
                    let next = Self::color_picker_action(&template, color);
                    self.run_menu_action(next);
                }
            }
        }
    }
}

fn workspace_relative_forward_path(root: &Path, target: &Path) -> Option<String> {
    let root = mochi_core::paths::normalize_native_path(root);
    let target = mochi_core::paths::normalize_native_path(target);
    if !mochi_core::paths::path_is_within(&root, &target) {
        return None;
    }
    let rest: PathBuf = target
        .components()
        .skip(root.components().count())
        .collect();
    (!rest.as_os_str().is_empty())
        .then(|| mochi_core::paths::to_forward_slashes(&rest.to_string_lossy()))
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn copy_relative_path_handles_case_differences_verbatim_prefixes_and_sibling_roots() {
        assert_eq!(
            workspace_relative_forward_path(
                Path::new(r"D:\Workspace"),
                Path::new(r"\\?\d:\workspace\LibA/SubDir\Note.md"),
            ),
            Some("LibA/SubDir/Note.md".into())
        );
        assert_eq!(
            workspace_relative_forward_path(
                Path::new(r"D:\Workspace"),
                Path::new(r"D:\Workspace-Backup\Note.md"),
            ),
            None
        );
        assert_eq!(
            workspace_relative_forward_path(Path::new(r"D:\Workspace"), Path::new(r"d:\workspace")),
            None
        );
    }
}

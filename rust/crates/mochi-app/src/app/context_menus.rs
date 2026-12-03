//! 生成并处理右键菜单和标签页菜单。
use super::*;

impl App {
    /// 根据实际绘制的导航和内容位置处理右键菜单，再按「右键菜单管理」隐藏用户关闭的项。
    pub fn on_right_click(&mut self, x: f32, y: f32) {
        if self.toast_overlay_blocks_pointer(x, y) {
            return;
        }
        if self.has_modal_above(ScopeKind::Menu)
            || matches!(
                self.top_overlay_layer(),
                Some(overlays::Layer::Automation | overlays::Layer::AgendaRead)
            )
        {
            return;
        }
        if self.state.view == WorkspaceView::Peers && self.on_peers_right_click(x, y) {
            self.sync_input_scopes();
            return;
        }
        let _ = self.commit_property_chip();
        let module = self.context_menu_module(x, y);
        let signature = |menu: &Option<Menu<MenuAction>>| {
            menu.as_ref().map(|menu| {
                (
                    menu.rect.left.to_bits(),
                    menu.rect.top.to_bits(),
                    menu.items
                        .iter()
                        .map(|item| item.label.clone())
                        .collect::<Vec<_>>(),
                )
            })
        };
        let before = signature(&self.overlays.menu);
        self.open_context_menu(x, y);
        if signature(&self.overlays.menu) == before {
            self.sync_input_scopes();
            return;
        }
        if let Some(mut menu) = self.overlays.menu.take() {
            let hidden = crate::ui::context_menu_preferences::Hidden::read();
            let items = std::mem::take(&mut menu.items);
            let items = crate::ui::context_menu_preferences::filter(module, items, &hidden);
            if !items.is_empty() {
                menu.replace_items(items, self.renderer.viewport());
                self.overlays.menu = Some(menu);
            }
        }
        self.sync_input_scopes();
    }

    /// 右键位置所属的功能模块，对应「右键菜单管理」中的分组。
    fn context_menu_module(&mut self, x: f32, y: f32) -> &'static str {
        if self.ai_surface_at(x, y).is_some() {
            return "assistant";
        }
        match self.build_chrome().hit(x, y) {
            Some(
                NodeKey::TitleBar
                | NodeKey::TitleBarThemeToggle
                | NodeKey::TitleBarBack
                | NodeKey::TitleBarAiToggle
                | NodeKey::TitleBarNotifications
                | NodeKey::TitleBarDesktop
                | NodeKey::TitleBarMarketplace
                | NodeKey::TitleBarTemplates
                | NodeKey::TitleBarAutomations
                | NodeKey::TitleBarNewWindow,
            ) => "title-bar",
            Some(NodeKey::Navigation) => match self.nav_layout.hit(x, y) {
                Some(NavHit::Library(_)) => "navigation-library",
                _ => "navigation",
            },
            Some(NodeKey::Sidebar) if self.state.view == WorkspaceView::MochiAi => "assistant",
            Some(NodeKey::Sidebar) => "file-tree",
            Some(NodeKey::TabBar) => "tabs",
            Some(
                NodeKey::RightSidebar | NodeKey::RightSidebarBody | NodeKey::RightSidebarToolbar,
            ) if self.state.right_panel == RightPanel::Assistant => "assistant",
            Some(NodeKey::Editor | NodeKey::EditorColumn)
                if self.state.view == WorkspaceView::MochiAi =>
            {
                "assistant"
            }
            Some(NodeKey::Editor | NodeKey::EditorColumn) => "file-area",
            _ => "other",
        }
    }

    /// 预先登记各模块的菜单项，让「右键菜单管理」在菜单打开之前就能列出它们。
    pub(super) fn seed_context_menu_catalog(&self) {
        use crate::ui::context_menu_preferences::observe;
        observe(
            "navigation",
            &[MenuItem::new(
                mochi_i18n::text("app.menu.hide"),
                MenuAction::HideNavigation(NavItem::Home),
            )],
        );
        observe(
            "navigation-library",
            &Self::navigation_library_menu_items(Path::new("library"), String::new()),
        );
        let mut tree = Self::row_menu_items(0, Path::new("note.md"), false);
        tree.insert(0, self.favorite_menu_item(Path::new("note.md")));
        tree.extend(Self::row_menu_items(0, Path::new("folder"), true));
        tree.extend(Self::blank_menu_items());
        observe("file-tree", &tree);
        if !self.shell.tabs().is_empty() {
            observe("tabs", &self.tab_context_menu_items(0));
        }
        let mut file_area = Self::clipboard_menu_items();
        if self.has_mochi_ai() {
            file_area.push(MenuItem::new(
                mochi_i18n::text("app.menu.send_selection_to_assistant"),
                MenuAction::SelectionToAssistant,
            ));
        }
        file_area.extend([
            MenuItem::new(
                mochi_i18n::text("app.menu.comment_selection"),
                MenuAction::CommentSelection,
            ),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.quote_selection_to_canvas"),
                MenuAction::QuoteSelectionToCanvas,
            ),
        ]);
        file_area.extend(Self::editor_block_items(0));
        file_area.extend(Self::table_context_menu_items(0));
        file_area.extend(Self::mindmap_catalog_menu_items());
        observe("file-area", &file_area);
        observe(
            "title-bar",
            &[MenuItem::new(
                mochi_i18n::text("app.menu.hide"),
                MenuAction::HideTitleBarEntry("navigation.titleBar.assistant"),
            )],
        );
        observe(
            "assistant",
            &Self::ai_message_menu_items(String::new(), String::new(), false, false),
        );
    }

    pub(super) fn navigation_library_menu_items(
        path: &Path,
        id: String,
    ) -> Vec<MenuItem<MenuAction>> {
        let mut items = vec![MenuItem::new(
            mochi_i18n::text("app.menu.open_folder_as_base"),
            MenuAction::OpenFolderAsBase(mochi_core::paths::normalize_native_path(path)),
        )
        .icon(Icon::TABLE)];
        let mut appearance = Self::navigation_appearance_menu_items(path);
        if let Some(first) = appearance.first_mut() {
            first.separator_before = true;
        }
        items.extend(appearance);
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.menu.hide_library"),
                MenuAction::SetLibraryHidden(id, true),
            )
            .separated(),
        );
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.menu.manage_hidden_libraries"),
                MenuAction::ManageHiddenLibraries,
            )
            .icon(Icon::EYE),
        );
        items
    }

    fn open_context_menu(&mut self, x: f32, y: f32) {
        if self.agenda_read_popup_active() {
            return;
        }
        if self.ai_scroll_enabled() && !self.notification_open() && self.automation.panel.is_none()
        {
            if let Some(surface) = self.ai_surface_at(x, y) {
                self.ai_focus_surface(surface);
            }
        }
        self.sync_input_scopes();
        if self.overlays.global_import.is_some() {
            return;
        }
        if self.desktop_manager_captures_pointer(x, y) {
            return;
        }
        if self.notification_open() {
            return;
        }
        if self.automation.panel.is_some() {
            return;
        }
        if self.overlays.object_picker.is_some() {
            return;
        }
        if self.overlays.image_preview.is_some() {
            return;
        }
        if self.overlays.export_form.is_some() {
            return;
        }
        if self.commands.review.is_some() {
            return;
        }
        if self.overlays.dialog.is_some() || self.overlays.search.is_some() {
            return;
        }
        if self.overlays.settings_overlay.is_some() {
            return;
        }
        if self.ai_surface_at(x, y).is_some()
            && self.ai.layout.hit(x, y) == Some(assistant::Hit::Input)
        {
            self.focus = Focus::AiInput;
            let mut items = vec![
                MenuItem::new(mochi_i18n::text("app.menu.copy"), MenuAction::EditorCopy)
                    .icon(Icon::COPY),
                MenuItem::new(mochi_i18n::text("app.menu.cut"), MenuAction::EditorCut),
            ];
            items.extend(Self::clipboard_menu_items());
            self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
            return;
        }
        if self.click_script_button(x, y, true) {
            return;
        }
        if self.content() == MainContent::Document && self.outline.viewport.area.contains(x, y) {
            if let Some(heading) = outline::hit(
                self.outline.viewport.area,
                self.doc.headings().len(),
                self.outline.viewport.scroll,
                x,
                y,
            ) {
                let current = self
                    .doc
                    .headings()
                    .get(heading)
                    .and_then(|heading| heading.color);
                let mut items = Self::outline_color_menu_items(heading);
                for item in &mut items {
                    item.checked = item.color == current;
                }
                let config = self.color_palette_config_for(&items, current);
                let viewport = self.renderer.viewport();
                self.overlays.menu = Some(
                    Menu::open_at(items, x, y, viewport).with_color_palette_config(
                        current,
                        Self::color_picker_action,
                        config,
                        viewport,
                    ),
                );
                return;
            }
        }
        self.cancel_navigation_library_drag();
        self.cancel_menu_hover();
        let chrome_hit = self.build_chrome().hit(x, y);
        if chrome_hit == Some(NodeKey::TitleBarNewWindow) {
            self.overlays.menu = Some(Menu::open_at(
                self.title_bar_new_window_menu_items(),
                x,
                y,
                self.renderer.viewport(),
            ));
            return;
        }
        let title_bar_setting = match chrome_hit {
            Some(NodeKey::TitleBarAiToggle) => Some("navigation.titleBar.assistant"),
            Some(NodeKey::TitleBarNotifications) => Some("navigation.titleBar.notifications"),
            Some(NodeKey::TitleBarDesktop) => Some("navigation.titleBar.desktop"),
            Some(NodeKey::TitleBarMarketplace) => Some("navigation.titleBar.marketplace"),
            Some(NodeKey::TitleBarTemplates) => Some("navigation.titleBar.templates"),
            Some(NodeKey::TitleBarAutomations) => Some("navigation.titleBar.automations"),
            _ => None,
        };
        if let Some(key) = title_bar_setting {
            self.overlays.menu = Some(Menu::open_at(
                vec![MenuItem::new(
                    mochi_i18n::text("app.menu.hide"),
                    MenuAction::HideTitleBarEntry(key),
                )],
                x,
                y,
                self.renderer.viewport(),
            ));
            return;
        }
        if self.workflows_active() && self.workflows.view.area.contains(x, y) {
            self.workflows_context_menu(x, y);
            return;
        }
        if self.build_chrome().hit(x, y) == Some(NodeKey::Navigation) {
            self.overlays.menu = self.nav_layout.hit(x, y).and_then(|hit| match hit {
                NavHit::Item(item) => Some(Menu::open_at(
                    vec![MenuItem::new(
                        mochi_i18n::text("app.menu.hide"),
                        MenuAction::HideNavigation(item),
                    )],
                    x,
                    y,
                    self.renderer.viewport(),
                )),
                NavHit::Library(index) => {
                    let id = self.nav.painted_libraries.get(index)?;
                    let library = self
                        .shell
                        .workspace()?
                        .libraries
                        .iter()
                        .find(|library| &library.id == id)?;
                    let items =
                        Self::navigation_library_menu_items(Path::new(&library.path), id.clone());
                    Some(Menu::open_at(items, x, y, self.renderer.viewport()))
                }
                _ => None,
            });
            return;
        }
        // 按实际绘制布局定位 .mcb 单元格，避免菜单指向视口外或被裁切的单元格；
        // 发送至 AI 的选区快照将以带来源标识的上下文标签形式展示。
        let _ = self.activate_linked_base_at(x, y);
        if let Some((path, state, area)) = self.active_base_target() {
            if let Some(base_view::Hit::Cell(record, field)) =
                base_view::layout(state, area).hit(x, y)
            {
                if let Some(context) = state.cell_ai_context(record, field) {
                    let mut items = Vec::new();
                    if state.editing {
                        items.extend([
                            MenuItem::new(
                                mochi_i18n::text("app.menu.insert_record_above"),
                                MenuAction::BaseCellInsert(
                                    record,
                                    field,
                                    base_view::InsertDirection::Above,
                                ),
                            )
                            .icon(Icon::ARROW_UP),
                            MenuItem::new(
                                mochi_i18n::text("app.menu.insert_record_below"),
                                MenuAction::BaseCellInsert(
                                    record,
                                    field,
                                    base_view::InsertDirection::Below,
                                ),
                            )
                            .icon(Icon::ARROW_DOWN),
                            MenuItem::new(
                                mochi_i18n::text("app.menu.insert_field_left"),
                                MenuAction::BaseCellInsert(
                                    record,
                                    field,
                                    base_view::InsertDirection::Left,
                                ),
                            )
                            .icon(Icon::ARROW_LEFT),
                            MenuItem::new(
                                mochi_i18n::text("app.menu.insert_field_right"),
                                MenuAction::BaseCellInsert(
                                    record,
                                    field,
                                    base_view::InsertDirection::Right,
                                ),
                            )
                            .icon(Icon::ARROW_RIGHT),
                        ]);
                    }
                    items.push(
                        MenuItem::new(
                            mochi_i18n::text("app.menu.send_to_assistant"),
                            MenuAction::BaseCellToAssistant(path.to_path_buf(), context),
                        )
                        .icon(Icon::BOT),
                    );
                    self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
                    return;
                }
            }
        }
        if self.open_mindmap_context_menu(x, y) {
            return;
        }
        if self.ai_selection_contains(x, y) {
            if let Some(text) = self.ai_selected_text() {
                self.overlays.menu = Some(Menu::open_at(
                    vec![MenuItem::new(
                        mochi_i18n::text("app.menu.copy"),
                        MenuAction::CopyObjectLink(text),
                    )],
                    x,
                    y,
                    self.renderer.viewport(),
                ));
                return;
            }
        }
        if let Some(url) = self.schedule_link_at(x, y) {
            self.overlays.menu = Some(Menu::open_at(
                vec![MenuItem::new(
                    mochi_i18n::text("app.menu.copy_mochi_link"),
                    MenuAction::CopyObjectLink(url),
                )
                .icon(Icon::LINK2)],
                x,
                y,
                self.renderer.viewport(),
            ));
            return;
        }
        if self.ai_message_context(x, y) {
            return;
        }
        if self.ai_session_context(x, y) {
            return;
        }
        self.overlays.menu = None;
        if self.workspace_context_menu(x, y) {
            return;
        }
        let chrome = self.build_chrome();
        if chrome.hit(x, y) == Some(NodeKey::Editor) && self.state.view == WorkspaceView::Recent {
            self.on_document_list_context(x, y);
            return;
        }
        if self.overlays.settings_overlay.is_some() {
            return;
        }
        if chrome.hit(x, y) == Some(NodeKey::Editor) && self.state.view == WorkspaceView::Home {
            return;
        }
        if chrome.hit(x, y) == Some(NodeKey::Editor)
            && matches!(self.content(), MainContent::Document | MainContent::Source)
        {
            if self
                .drag
                .is_some_and(|d| d.target == DragTarget::EditorSelect)
            {
                self.drag = None;
                self.editor_pointer.select_pointer = None;
            }
            self.focus = Focus::Main;
            self.editor_engaged = true;
            self.sync_input_scopes();
        }
        if chrome.hit(x, y) == Some(NodeKey::Editor) && self.content() == MainContent::Document {
            if !self.commit_table_cell() {
                return;
            }
            let selected = self
                .shell
                .active()
                .and_then(|tab| tab.buffer())
                .is_some_and(|buffer| buffer.has_selection());
            if !selected {
                if let Some(start) =
                    self.doc
                        .image_at(self.editor_area, self.shell.active_scroll(), x, y)
                {
                    self.open_block_menu(start, false, x, y);
                    return;
                }
            }
            if let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) {
                if let Some(cell) = self
                    .doc
                    .table_cells(self.editor_area, buffer.text(), self.shell.active_scroll())
                    .into_iter()
                    .find(|c| c.rect.contains(x, y))
                {
                    let items = Self::table_context_menu_items(cell.range.start);
                    self.begin_table_cell_at(cell, x, y);
                    self.sync_input_scopes();
                    self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
                    return;
                }
            }
            if !selected {
                if let Some((start, _)) =
                    self.doc
                        .container_at(self.editor_area, self.shell.active_scroll(), x, y)
                {
                    self.open_container_menu(start, x, y);
                    return;
                }
                if let Some((_, start, false)) =
                    self.doc
                        .block_handle(self.editor_area, self.shell.active_scroll(), x, y)
                {
                    let functional = self
                        .shell
                        .active()
                        .and_then(|tab| tab.buffer())
                        .is_some_and(|buffer| {
                            crate::ui::document::parse_ranged(buffer.text())
                                .blocks
                                .iter()
                                .any(|block| {
                                    block.start == start
                                        && matches!(
                                            block.block,
                                            crate::ui::document::Block::Code { .. }
                                                | crate::ui::document::Block::Math(_)
                                                | crate::ui::document::Block::Table { .. }
                                                | crate::ui::document::Block::Divider
                                                | crate::ui::document::Block::ObjectReference(_)
                                                | crate::ui::document::Block::AiLocator(_)
                                                | crate::ui::document::Block::LinkedBase { .. }
                                                | crate::ui::document::Block::Interactive(_)
                                        )
                                })
                        });
                    if functional {
                        self.open_block_menu(start, false, x, y);
                        return;
                    }
                }
            }
        }
        if chrome.hit(x, y) == Some(NodeKey::Editor)
            && self
                .shell
                .active()
                .and_then(|t| t.buffer())
                .is_some_and(|b| b.has_selection())
        {
            let mut items = vec![
                MenuItem::new(mochi_i18n::text("app.menu.copy"), MenuAction::EditorCopy)
                    .icon(Icon::COPY),
                MenuItem::new(mochi_i18n::text("app.menu.cut"), MenuAction::EditorCut),
                MenuItem::new(mochi_i18n::text("app.menu.paste"), MenuAction::EditorPaste),
                MenuItem::new(
                    mochi_i18n::text("app.menu.paste_plain_text"),
                    MenuAction::EditorPastePlain,
                ),
                MenuItem::new(
                    mochi_i18n::text("app.menu.select_all"),
                    MenuAction::EditorSelectAll,
                )
                .separated(),
            ];
            let has_ai = self.has_mochi_ai();
            if self.content() == MainContent::Document {
                items.extend([
                    MenuItem::new(
                        mochi_i18n::text("app.editor_blocks.change_format"),
                        MenuAction::BlockFormatMenu,
                    )
                    .separated(),
                    MenuItem::new(
                        mochi_i18n::text("app.editor_blocks.change_paragraph_type"),
                        MenuAction::BlockParagraphMenu,
                    ),
                ]);
                if has_ai {
                    items.push(
                        MenuItem::new(
                            mochi_i18n::text("app.editor_blocks.ai_actions"),
                            MenuAction::BlockAiMenu,
                        )
                        .icon(Icon::SPARKLES),
                    );
                }
            } else if has_ai {
                items.push(
                    MenuItem::new(
                        mochi_i18n::text("app.editor_blocks.ai_actions"),
                        MenuAction::BlockAiMenu,
                    )
                    .icon(Icon::SPARKLES)
                    .separated(),
                );
            }
            if has_ai {
                items.push(
                    MenuItem::new(
                        mochi_i18n::text("app.menu.send_selection_to_assistant"),
                        MenuAction::SelectionToAssistant,
                    )
                    .icon(Icon::BOT),
                );
            }
            items.extend([
                MenuItem::new(
                    mochi_i18n::text("app.menu.comment_selection"),
                    MenuAction::CommentSelection,
                )
                .icon(Icon::MESSAGE_SQUARE)
                .separated(),
                MenuItem::new(
                    mochi_i18n::text("app.editor_blocks.quote_selection_to_canvas"),
                    MenuAction::QuoteSelectionToCanvas,
                )
                .icon(Icon::KANBAN),
            ]);
            if self.content() == MainContent::Document {
                if let Some((_, start, false)) =
                    self.doc
                        .block_handle(self.editor_area, self.shell.active_scroll(), x, y)
                {
                    items.extend([
                        MenuItem::new(
                            mochi_i18n::text("app.editor_blocks.delete_block"),
                            MenuAction::Block(start, super::editor_blocks::BlockEdit::Delete),
                        )
                        .icon(Icon::TRASH2)
                        .separated(),
                        MenuItem::new(
                            mochi_i18n::text("app.editor_blocks.insert_line_above"),
                            MenuAction::Block(start, super::editor_blocks::BlockEdit::InsertAbove),
                        )
                        .icon(Icon::PLUS)
                        .shortcut("Ctrl+Shift+Enter"),
                        MenuItem::new(
                            mochi_i18n::text("app.editor_blocks.insert_line_below"),
                            MenuAction::Block(start, super::editor_blocks::BlockEdit::InsertBelow),
                        )
                        .icon(Icon::PLUS)
                        .shortcut("Ctrl+Enter"),
                    ]);
                }
            }
            self.append_plugin_menu(&mut items, "editor/context", None);
            self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
            return;
        }
        if chrome.hit(x, y) == Some(NodeKey::Editor) && self.editing_file() {
            let mut items = Self::clipboard_menu_items();
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.select_all"),
                    MenuAction::EditorSelectAll,
                )
                .separated(),
            );
            if self.content() == MainContent::Document {
                if let Some((_, start, false)) =
                    self.doc
                        .block_handle(self.editor_area, self.shell.active_scroll(), x, y)
                {
                    items.extend(Self::editor_block_items(start));
                }
            }
            self.append_plugin_menu(&mut items, "editor/context", None);
            self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
            return;
        }
        if chrome.hit(x, y) == Some(NodeKey::TabBar) {
            let tabs = self.tab_projection();
            if let Some(hit) = tab_bar::hit_scrolled_with_fixed_width(
                tab_bar::tabs_content_area(chrome.tree.rect(chrome.tab_bar)),
                &tabs,
                self.state.compact_tab_bar,
                self.tab_fixed_width(),
                self.tabs.scroll,
                x,
                y,
            ) {
                let index = match hit {
                    tab_bar::Hit::Select(i) | tab_bar::Hit::Close(i) | tab_bar::Hit::Unpin(i) => i,
                };
                self.overlays.menu = Some(Menu::open_at(
                    self.tab_context_menu_items(index),
                    x,
                    y,
                    self.renderer.viewport(),
                ));
            } else {
                self.open_workspace_pane_menu(self.split.layout.focused_pane, x, y);
            }
            return;
        }
        if chrome.hit(x, y) != Some(NodeKey::Sidebar) {
            return;
        }
        let viewport = self.renderer.viewport();
        let items = match self.side.layout.hit(x, y) {
            Some(SidebarHit::Row(i)) | Some(SidebarHit::RowChevron(i)) => {
                self.shell.select(i);
                self.side.hover = Some(i);
                let Some(path) = self.side.layout.row_path(i).map(PathBuf::from) else {
                    return;
                };
                let Some(index) = self.shell.rows().iter().position(|row| row.path == path) else {
                    return;
                };
                self.shell.select(index);
                self.side.hover = Some(index);
                let row = &self.shell.rows()[index];
                let mut items = if row.is_mapped_folder {
                    Self::mapped_folder_menu_items(&path)
                } else {
                    Self::row_menu_items(index, &path, row.is_dir)
                };
                if mochi_core::script_security::level(&self.settings)
                    == mochi_core::script_security::Level::TrustedOnly
                {
                    let trusted = mochi_core::script_security::is_trusted(&self.settings, &path);
                    if mochi_core::script_security::is_explicitly_trusted(&self.settings, &path) {
                        items.push(
                            MenuItem::new(
                                mochi_i18n::text("app.menu.revoke_script_trust"),
                                MenuAction::SetScriptTrust(path.clone(), false),
                            )
                            .icon(Icon::SHIELD)
                            .separated(),
                        );
                    } else if trusted {
                        items.push(
                            MenuItem::new(
                                mochi_i18n::text("app.menu.script_trusted_by_parent"),
                                MenuAction::ScriptSecuritySettings,
                            )
                            .icon(Icon::SHIELD)
                            .separated(),
                        );
                    } else {
                        items.push(
                            MenuItem::new(
                                if row.is_dir {
                                    mochi_i18n::text("app.menu.trust_scripts_in_folder")
                                } else {
                                    mochi_i18n::text("app.menu.trust_script_file")
                                },
                                MenuAction::SetScriptTrust(path.clone(), true),
                            )
                            .icon(Icon::SHIELD)
                            .separated(),
                        );
                    }
                }
                if !row.is_dir {
                    items.insert(0, self.favorite_menu_item(&path));
                }
                let is_dir = row.is_dir;
                self.append_plugin_menu(
                    &mut items,
                    "explorer/context",
                    Some(serde_json::json!({ "path": path, "directory": is_dir })),
                );
                items
            }
            Some(SidebarHit::Title) => {
                let Some(path) = self.side.layout.root_path.as_deref() else {
                    return;
                };
                Self::tree_appearance_menu_items(path, true)
            }
            Some(SidebarHit::Blank) => Self::blank_menu_items_for(self.shell.tree_root()),
            _ => return,
        };
        self.overlays.menu = Some(Menu::open_at(items, x, y, viewport));
    }

    /// 集中构造标签右键菜单，统一列出标签操作和工作区功能。
    pub(super) fn tab_context_menu_items(&self, index: usize) -> Vec<MenuItem<MenuAction>> {
        let Some(tab) = self.shell.tabs().get(index) else {
            return Vec::new();
        };
        let path = tab.path().map(PathBuf::from);
        let file_tab = path.is_some();
        let local_tabs: Vec<u64> = if self.workspace_panes_visible() {
            self.split
                .layout
                .pane(self.split.layout.focused_pane)
                .map(|p| p.tabs().to_vec())
                .unwrap_or_default()
        } else {
            self.shell.tabs().iter().map(|t| t.id).collect()
        };
        let local_index = local_tabs.iter().position(|id| *id == tab.id).unwrap_or(0);
        let closable = |id: &u64| {
            self.shell
                .tab_index_by_id(*id)
                .is_none_or(|i| !self.shell.tabs()[i].pinned)
        };
        let has_tabs_to_right = local_tabs.iter().skip(local_index + 1).any(closable);
        let has_other_tabs = local_tabs.iter().any(|id| *id != tab.id && closable(id));
        let has_unpinned_tabs = local_tabs.iter().any(closable);

        let can_transfer = file_tab || self.state.view == WorkspaceView::MochiAi;
        let mut items = vec![
            MenuItem::new(
                mochi_i18n::text("app.menu.open_in_new_window"),
                MenuAction::NewWindow(
                    path.clone(),
                    !file_tab && self.state.view == WorkspaceView::MochiAi,
                ),
            ),
            MenuItem::new(
                mochi_i18n::text("app.menu.move_to_new_window"),
                MenuAction::MoveTabToNewWindow(index),
            )
            .icon(Icon::APP_WINDOW)
            .disabled(!can_transfer),
            MenuItem::new(
                mochi_i18n::text("app.menu.move_to_other_window"),
                MenuAction::MoveTabToWindowMenu(index),
            )
            .icon(Icon::APP_WINDOW)
            .disabled(!can_transfer),
            MenuItem::new(
                mochi_i18n::text("app.menu.switch_window"),
                MenuAction::SwitchWindowMenu,
            )
            .icon(Icon::APP_WINDOW),
            MenuItem::new(
                mochi_i18n::text("app.menu.refresh"),
                MenuAction::RefreshTab(path.clone().unwrap_or_default()),
            )
            .icon(Icon::REFRESH_CW)
            .disabled(!file_tab)
            .separated(),
            MenuItem::new(
                mochi_i18n::text("app.menu.close"),
                MenuAction::CloseTab(index),
            )
            .icon(Icon::X)
            .disabled(tab.pinned),
            MenuItem::new(
                mochi_i18n::text("app.menu.close_others"),
                MenuAction::CloseTabs(index, "others"),
            )
            .icon(Icon::X)
            .disabled(!has_other_tabs),
            MenuItem::new(
                mochi_i18n::text("app.menu.close_tabs_to_right"),
                MenuAction::CloseTabs(index, "right"),
            )
            .icon(Icon::CHEVRON_RIGHT)
            .disabled(!has_tabs_to_right),
            MenuItem::new(
                mochi_i18n::text("app.menu.close_all"),
                MenuAction::CloseTabs(index, "all"),
            )
            .icon(Icon::TRASH2)
            .disabled(!has_unpinned_tabs)
            .separated(),
        ];

        if let Some(path) = &path {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("agenda_documents.mount_to_item"),
                    MenuAction::AgendaAttachDocument(path.clone()),
                )
                .icon(Icon::CALENDAR_DAYS),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.copy_path"),
                    MenuAction::CopyPath(path.clone()),
                )
                .icon(Icon::COPY),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.copy_relative_path"),
                    MenuAction::CopyRelativePath(path.clone()),
                )
                .icon(Icon::COPY)
                .separated(),
            );
        }

        if let Some(path) = path.as_ref().filter(|path| !path.is_dir()) {
            items.push(self.favorite_menu_item(path));
        }
        items.push(
            MenuItem::new(
                if tab.pinned {
                    mochi_i18n::text("app.menu.unpin_tab")
                } else {
                    mochi_i18n::text("app.menu.pin_tab")
                },
                MenuAction::PinTab(index),
            )
            .icon(Icon::PIN),
        );
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.menu.split_right"),
                MenuAction::SplitRight(path.clone().unwrap_or_default()),
            )
            .icon(Icon::CHEVRON_RIGHT)
            .disabled(path.is_none())
            .separated(),
        );

        if let Some(path) = &path {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.show_in_file_manager"),
                    MenuAction::ShowInExplorer(path.clone()),
                )
                .icon(Icon::FOLDER_OPEN),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.show_in_file_tree"),
                    MenuAction::ShowInFileTree(path.clone()),
                )
                .icon(Icon::FILE_TEXT)
                .separated(),
            );
            // 文件标签提供“另存为模板”入口。
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.save_as_template"),
                    MenuAction::SaveAsTemplate(path.clone()),
                )
                .icon(Icon::LAYOUT_GRID)
                .disabled(tab.buffer().is_none()),
            );
        }
        // 非文件标签仍显示最后两项，但保持禁用；`.mcb`
        // 本身不可导出，因此不展示导出项。
        if !path.as_ref().is_some_and(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("mcb"))
        }) {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.export"),
                    MenuAction::ExportFile(path.clone().unwrap_or_default()),
                )
                .icon(Icon::FILE_DOWN)
                .disabled(!file_tab || tab.buffer().is_none()),
            );
        }
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.menu.add_to_assistant"),
                MenuAction::FileToAssistant(path.unwrap_or_default()),
            )
            .icon(Icon::SPARKLES)
            .disabled(!file_tab),
        );
        items
    }

    /// 「在文件树中显示」切回工作区树并选中目标文件。原生树是
    /// 按需展开的，所以需要先展开从当前库根到文件的祖先目录。
    pub(super) fn show_in_file_tree(&mut self, path: &Path) {
        let _ = self.reveal_path_in_file_tree(path, false);
    }

    pub(super) fn reveal_path_in_file_tree(
        &mut self,
        raw_path: &Path,
        silent_if_outside: bool,
    ) -> bool {
        let raw_target = if mochi_core::folder_base::is_folder_sidecar_path(raw_path) {
            raw_path.parent().unwrap_or(raw_path)
        } else {
            raw_path
        };
        let target_path = mochi_core::paths::normalize_native_path(raw_target);
        let Some((root, has_libraries, mut matching_library)) =
            self.shell.workspace().map(|workspace| {
                let root = mochi_core::paths::normalize_native_path(&workspace.root);
                let matching_library = workspace
                    .libraries
                    .iter()
                    .enumerate()
                    .filter(|(_, library)| {
                        mochi_core::paths::path_is_within(Path::new(&library.path), &target_path)
                    })
                    .max_by_key(|(_, library)| Path::new(&library.path).components().count())
                    .map(|(index, _)| index);
                (root, !workspace.libraries.is_empty(), matching_library)
            })
        else {
            return false;
        };

        let mapped_folder = if matching_library.is_none() {
            mochi_core::mapped_folders::Service::new(&root)
                .for_path(&target_path)
                .ok()
                .flatten()
        } else {
            None
        };
        if matching_library.is_none() {
            if let Some(folder) = &mapped_folder {
                matching_library = self.shell.workspace().and_then(|workspace| {
                    workspace.libraries.iter().position(|lib| {
                        mochi_core::paths::paths_equal(
                            Path::new(&lib.path),
                            Path::new(&folder.library_path),
                        )
                    })
                });
            }
        }

        let inside_workspace = matching_library.is_some()
            || mapped_folder.is_some()
            || mochi_core::paths::path_is_within(&root, &target_path);
        if !inside_workspace {
            if !silent_if_outside {
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::text("app.notice.file_outside_workspace"),
                );
            }
            return false;
        }
        if has_libraries && matching_library.is_none() {
            if !silent_if_outside {
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::text("app.notice.file_outside_library_scope"),
                );
            }
            return false;
        }

        self.state.view = WorkspaceView::Editor;
        self.overlays.settings_overlay = None;
        if !self.workspace_panes_visible()
            && (self.settings_tab().is_some()
                || self.ai_memory_active()
                || self.agent_config_section().is_some())
        {
            if let Some(idx) = self
                .shell
                .tabs()
                .iter()
                .position(|t| {
                    t.path()
                        .is_some_and(|p| mochi_core::paths::paths_equal(p, &target_path))
                })
                .or_else(|| self.shell.tabs().iter().position(|t| t.path().is_some()))
            {
                self.shell.select_tab(idx);
            } else if target_path.is_file() {
                let _ = self.shell.open_file(&target_path);
            }
        }
        self.state.sidebar_visible = true;
        self.outline.sidebar_active = false;
        self.shell.leave_favorites();
        if let Some(focused) = self.shell.focused_tree_folder().map(Path::to_path_buf) {
            if !mochi_core::paths::path_is_within(&focused, &target_path)
                || mochi_core::paths::paths_equal(&focused, &target_path)
            {
                self.shell.leave_tree_folder();
            }
        }
        if let Some(library) = matching_library {
            if self.shell.selected_library() != Some(library) {
                self.shell.select_library(library);
            }
        }
        self.shell.refresh_tree();

        let scope_root = matching_library
            .and_then(|idx| {
                self.shell
                    .workspace()
                    .and_then(|ws| ws.libraries.get(idx))
                    .map(|lib| mochi_core::paths::normalize_native_path(Path::new(&lib.path)))
            })
            .unwrap_or_else(|| root.clone());
        let mut parents = Vec::new();
        if let Some(folder) = &mapped_folder {
            let source_root = mochi_core::paths::normalize_native_path(Path::new(&folder.source));
            parents.extend(
                target_path
                    .ancestors()
                    .skip(1)
                    .take_while(|parent| mochi_core::paths::path_is_within(&source_root, parent))
                    .map(mochi_core::paths::normalize_native_path),
            );
            if let Some(mount_parent) = folder.parent_path.as_deref() {
                let mount = mochi_core::paths::normalize_native_path(Path::new(mount_parent));
                parents.extend(
                    mount
                        .ancestors()
                        .take_while(|parent| {
                            mochi_core::paths::path_is_within(&scope_root, parent)
                                && !mochi_core::paths::paths_equal(parent, &scope_root)
                        })
                        .map(mochi_core::paths::normalize_native_path),
                );
            }
        } else {
            parents.extend(
                target_path
                    .ancestors()
                    .skip(1)
                    .take_while(|parent| {
                        mochi_core::paths::path_is_within(&scope_root, parent)
                            && !mochi_core::paths::paths_equal(parent, &scope_root)
                    })
                    .map(mochi_core::paths::normalize_native_path),
            );
        }
        if self.shell.selected_library().is_none()
            && !mochi_core::paths::paths_equal(&scope_root, &target_path)
        {
            parents.push(scope_root);
        }
        parents.reverse();
        if let Some(row) = self.expand_and_find_revealed_row(&root, parents, &target_path) {
            if !self.side.search.is_empty() {
                let visible = sidebar::visible_rows(
                    self.shell.rows(),
                    sidebar::effective_tree_query(self.side.search.text()),
                );
                if !visible.contains(&row) {
                    self.side.search.set_text("");
                }
            }
            self.shell.select(row);
            self.side.reveal_selected = true;
            if !silent_if_outside {
                self.set_local_status(mochi_i18n::text("app.notice.file_revealed_in_tree"));
            }
            self.invalidate_main();
            self.sync_state();
            true
        } else {
            if !silent_if_outside {
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::text("app.notice.file_outside_library_scope"),
                );
            }
            self.invalidate_main();
            self.sync_state();
            false
        }
    }

    /// 全局导航栏中的知识库：图标与库根共用，背景和文字颜色单独保存。
    pub(super) fn navigation_appearance_menu_items(path: &Path) -> Vec<MenuItem<MenuAction>> {
        let colors = crate::ui::tree_preferences::navigation_path(path);
        Self::appearance_menu_items(path, &colors, false)
    }

    /// 库根标题与文件树节点共用同一组路径外观操作。
    pub(super) fn tree_appearance_menu_items(
        path: &Path,
        is_dir: bool,
    ) -> Vec<MenuItem<MenuAction>> {
        Self::appearance_menu_items(path, path, is_dir)
    }

    fn appearance_menu_items(
        path: &Path,
        color_path: &Path,
        is_dir: bool,
    ) -> Vec<MenuItem<MenuAction>> {
        use crate::ui::tree_preferences::ColorTarget;
        let mut items = vec![
            MenuItem::new(
                mochi_i18n::text("app.menu.choose_icon"),
                MenuAction::FileIcon(path.to_path_buf()),
            )
            .icon(Icon::SMILE),
            MenuItem::new(
                mochi_i18n::text("app.menu.set_background_color"),
                MenuAction::TreeColorMenu(color_path.to_path_buf(), ColorTarget::Background),
            )
            .icon(Icon::PALETTE),
            MenuItem::new(
                mochi_i18n::text("app.menu.set_text_color"),
                MenuAction::TreeColorMenu(color_path.to_path_buf(), ColorTarget::Text),
            )
            .icon(Icon::PALETTE),
        ];
        if is_dir {
            items.push(MenuItem::new(
                mochi_i18n::text("app.menu.background_color_scope"),
                MenuAction::TreeBackgroundScope(path.to_path_buf()),
            ));
        }
        items
    }

    /// 构建文件或文件夹的右键菜单，保留共享的项目顺序和分组。
    /// 当前上下文不可用的操作显示为禁用项。
    pub(super) fn row_menu_items(
        row: usize,
        path: &std::path::Path,
        is_dir: bool,
    ) -> Vec<MenuItem<MenuAction>> {
        let p = path.to_path_buf();
        let mut items = Vec::new();
        if is_dir {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.tree.enter_folder"),
                    MenuAction::EnterTreeFolder(p.clone()),
                )
                .icon(Icon::FOLDER_OPEN),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.new_file"),
                    MenuAction::NewFile(p.clone()),
                )
                .icon(Icon::FILE),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.new_folder"),
                    MenuAction::NewFolder(p.clone()),
                )
                .icon(Icon::FOLDER),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.new_mapped_folder"),
                    MenuAction::NewMappedFolder(p.clone()),
                )
                .icon(Icon::FOLDER_COG),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.new_link"),
                    MenuAction::NewLink(path.to_path_buf()),
                )
                .icon(Icon::LINK),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.open_folder_as_base"),
                    MenuAction::OpenFolderAsBase(path.to_path_buf()),
                )
                .icon(Icon::TABLE),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.new_database"),
                    MenuAction::NewBase(path.to_path_buf()),
                )
                .icon(Icon::TABLE),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.new_canvas"),
                    MenuAction::NewCanvas(path.to_path_buf()),
                )
                .icon(Icon::LAYOUT_GRID),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.new_mind_map"),
                    MenuAction::NewMindMap(path.to_path_buf()),
                )
                .icon(Icon::NETWORK),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.import_files"),
                    MenuAction::ImportFiles(p.clone()),
                )
                .icon(Icon::UPLOAD),
            );
        } else {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.new_subdocument"),
                    MenuAction::NewSubdocument(p.clone()),
                )
                .icon(Icon::FILE_PLUS2),
            );
        }
        items.push(
            MenuItem::new(mochi_i18n::text("app.menu.rename"), MenuAction::Rename(row))
                .icon(Icon::EDIT2)
                .separated(),
        );
        items.extend(Self::tree_appearance_menu_items(path, is_dir));
        if !is_dir {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("agenda_documents.mount_to_item"),
                    MenuAction::AgendaAttachDocument(p.clone()),
                )
                .icon(Icon::CALENDAR_DAYS),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.duplicate"),
                    MenuAction::DuplicateFile(p.clone()),
                )
                .icon(Icon::COPY),
            );
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.save_as_template"),
                    MenuAction::SaveAsTemplate(p.clone()),
                )
                .icon(Icon::LAYOUT_GRID),
            );
        }
        items.push(
            MenuItem::new(mochi_i18n::text("app.menu.delete"), MenuAction::Delete(row))
                .icon(Icon::TRASH2)
                .danger(),
        );
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.menu.copy_path"),
                MenuAction::CopyPath(p.clone()),
            )
            .icon(Icon::COPY)
            .separated(),
        );
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.menu.copy_mochi_link"),
                MenuAction::CopyMochiUrl(p.clone(), is_dir),
            )
            .icon(Icon::LINK2),
        );
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.menu.show_in_file_manager"),
                MenuAction::ShowInExplorer(p.clone()),
            )
            .icon(Icon::FOLDER_OPEN),
        );
        if !is_dir {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.add_to_tab_bar"),
                    MenuAction::OpenTab(p.clone()),
                )
                .icon(Icon::PLUS)
                .separated(),
            );
            if !p
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mcb"))
            {
                items.push(
                    MenuItem::new(
                        mochi_i18n::text("app.menu.export"),
                        MenuAction::ExportFile(p.clone()),
                    )
                    .icon(Icon::FILE_DOWN),
                );
            }
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.add_to_assistant"),
                    MenuAction::FileToAssistant(p.clone()),
                )
                .icon(Icon::SPARKLES),
            );
        }
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.menu.ai_permissions"),
                MenuAction::AiPermission(p.clone()),
            )
            .icon(Icon::SHIELD)
            .separated(),
        );
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.menu.properties"),
                MenuAction::Properties(p),
            )
            .icon(Icon::INFO)
            .separated(),
        );
        items
    }

    /// 空白处的右键菜单。新建文件走对话框，不是内联编辑。
    /// 标签栏「+」：在当前文档所在文件夹新建，或打开已有文档。
    pub(super) fn open_new_tab_menu(&mut self, button: Rect) {
        let parent = self
            .active_file_path()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .filter(|parent| parent.is_dir())
            .unwrap_or_default();
        let items = vec![
            MenuItem::new(
                mochi_i18n::text("app.menu.new_file"),
                MenuAction::NewFile(parent.clone()),
            )
            .icon(Icon::FILE),
            MenuItem::new(
                mochi_i18n::text("app.menu.new_database"),
                MenuAction::NewBase(parent.clone()),
            )
            .icon(Icon::TABLE),
            MenuItem::new(
                mochi_i18n::text("app.menu.new_canvas"),
                MenuAction::NewCanvas(parent.clone()),
            )
            .icon(Icon::LAYOUT_GRID),
            MenuItem::new(
                mochi_i18n::text("app.menu.new_mind_map"),
                MenuAction::NewMindMap(parent),
            )
            .icon(Icon::NETWORK),
            MenuItem::new(
                mochi_i18n::text("app.menu.open_document"),
                MenuAction::OpenQuickOpen,
            )
            .icon(Icon::SEARCH)
            .shortcut("Ctrl+P")
            .separated(),
        ];
        self.overlays.menu = Some(Menu::open_at(
            items,
            button.left,
            button.bottom + 4.0,
            self.renderer.viewport(),
        ));
    }

    pub(super) fn blank_menu_items() -> Vec<MenuItem<MenuAction>> {
        Self::blank_menu_items_for(None)
    }

    pub(super) fn blank_menu_items_for(tree_root: Option<PathBuf>) -> Vec<MenuItem<MenuAction>> {
        let folder = tree_root
            .map(|p| mochi_core::paths::normalize_native_path(&p))
            .unwrap_or_default();
        vec![
            MenuItem::new(
                mochi_i18n::text("app.menu.new_file"),
                MenuAction::NewFile(PathBuf::new()),
            )
            .icon(Icon::FILE),
            MenuItem::new(
                mochi_i18n::text("app.menu.open_folder_as_base"),
                MenuAction::OpenFolderAsBase(folder),
            )
            .icon(Icon::TABLE),
            MenuItem::new(
                mochi_i18n::text("app.menu.new_database"),
                MenuAction::NewBase(PathBuf::new()),
            )
            .icon(Icon::TABLE),
            MenuItem::new(
                mochi_i18n::text("app.menu.new_canvas"),
                MenuAction::NewCanvas(PathBuf::new()),
            )
            .icon(Icon::LAYOUT_GRID),
            MenuItem::new(
                mochi_i18n::text("app.menu.new_mind_map"),
                MenuAction::NewMindMap(PathBuf::new()),
            )
            .icon(Icon::NETWORK),
            MenuItem::new(
                mochi_i18n::text("app.menu.new_folder"),
                MenuAction::NewFolder(PathBuf::new()),
            )
            .icon(Icon::FOLDER),
            MenuItem::new(
                mochi_i18n::text("app.menu.new_mapped_folder"),
                MenuAction::NewMappedFolder(PathBuf::new()),
            )
            .icon(Icon::FOLDER_COG),
            MenuItem::new(
                mochi_i18n::text("app.menu.import_files"),
                MenuAction::ImportFiles(PathBuf::new()),
            )
            .icon(Icon::UPLOAD),
            MenuItem::new(mochi_i18n::text("app.menu.refresh"), MenuAction::Refresh)
                .icon(Icon::ROTATE_CW)
                .separated(),
            MenuItem::new(mochi_i18n::text("app.menu.sort_by"), MenuAction::SortFiles).separated(),
        ]
    }
}

//! 处理桌面卡片窗口、托盘菜单和卡片页面的操作。
use super::*;
use desktop_window::EventKind;

impl App {
    pub(super) fn desktop_manage_page(&mut self, card_id: &str, page_id: &str) {
        self.desktop_show_main();
        self.open_desktop_manager();
        let area = self.desktop_manager_area();
        if let Some(panel) = self.desktop.panel.as_mut() {
            if let Some(index) = panel.config.cards.iter().position(|c| c.id == card_id) {
                panel.select_card(index);
                if let Some(page) = panel.config.cards[index]
                    .pages
                    .iter()
                    .position(|p| p.id == page_id)
                {
                    panel.select_page(page);
                }
                panel.editor_tab = 1;
                panel.preferences_mode = false;
                panel.reveal_selected_page(area);
            }
        }
    }
    pub fn desktop_show_main(&mut self) {
        if self.hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut _);
        self.activate_workspace(hwnd);
        // 只记录最终显示状态；窗口过程归还 App 借用后再执行激活 API。
        self.desktop.main_window_visibility = Some(true);
    }

    pub fn desktop_tray_action(&mut self, action: u32) {
        match action {
            1 => self.desktop_show_main(),
            2 => {
                self.desktop_show_main();
                self.open_desktop_manager();
            }
            3 => {
                self.desktop.paused = !self.desktop.paused;
                self.desktop_sync_windows();
                self.desktop_refresh();
                self.desktop_timer_state();
            }
            4 => {
                self.desktop.exit_requested = true;
                // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(self.hwnd_raw as *mut _)),
                        windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            _ => {}
        }
    }

    pub fn desktop_handle_events(&mut self) -> bool {
        let searched = self.desktop_take_search_results();
        let events = self.desktop.windows.events();
        let changed = !events.is_empty() || searched;
        for event in events {
            self.desktop_dispatch(event);
        }
        if searched {
            self.desktop_sync_windows();
        }
        self.desktop.windows.arrange(HWND(self.hwnd_raw as *mut _));
        changed
    }

    /// 处理来自桌面窗口或侧栏面板的一个卡片事件。
    pub(in crate::app) fn desktop_dispatch(&mut self, event: desktop_window::Event) {
        if self.desktop.saving_editor {
            return;
        }
        let Some(index) = self
            .desktop
            .config
            .cards
            .iter()
            .position(|c| c.id == event.card)
        else {
            return;
        };
        match event.kind {
            EventKind::Capsule => {
                let next = !self.desktop.config.cards[index].appearance.capsule;
                self.desktop.config.cards[index]
                    .appearance
                    .set_capsule(next);
                self.desktop_config_changed();
            }
            EventKind::SearchQuery { page, query } => {
                self.desktop_live_search(&event.card, &page, query);
            }
            EventKind::CreateTask { title } => {
                let Some(root) = self.desktop.root.clone() else {
                    return;
                };
                match model::create_quick_task(&root, &title) {
                    Ok(task_id) => {
                        let clean = title.trim().to_owned();
                        for card in &self.desktop.config.cards {
                            for page in &card.pages {
                                if page.module == Module::Schedule {
                                    if let Some(snap) = self
                                        .desktop
                                        .snapshot
                                        .pages
                                        .get_mut(&model::page_key(&card.id, &page.id))
                                    {
                                        snap.rows.push(model::Row {
                                            id: format!("task:{task_id}"),
                                            title: clean.clone(),
                                            detail: mochi_i18n::text("app.capture_hub.todo").into(),
                                            action: Some(model::Action::ToggleTask {
                                                id: task_id.clone(),
                                                checked: true,
                                            }),
                                            checked: Some(false),
                                            meta: Default::default(),
                                        });
                                    }
                                }
                            }
                        }
                        self.sched.stamp = None;
                        if self.state.view == WorkspaceView::Home {
                            self.reload_home_dashboard();
                        } else if self.state.view == WorkspaceView::Schedule {
                            self.reload_schedule();
                        }
                        self.desktop_sync_windows();
                        self.desktop_refresh();
                    }
                    Err(e) => self.desktop_error(mochi_i18n::message(
                        "app.desktop_cards.actions.task_save_failed",
                        &[("error", e.to_string())],
                    )),
                }
            }
            EventKind::CreateQuickNote { content } => {
                let Some(root) = self.desktop.root.clone() else {
                    return;
                };
                let svc = CaptureService::new(&root);
                let _ = svc.initialize();
                match svc.add(&content, "desktop-card") {
                    Ok(Some(item)) => {
                        let title: String = mochi_core::text_util::truncate_chars(
                            item.content.lines().next().unwrap_or(&item.content),
                            80,
                        )
                        .to_owned();
                        for card in &self.desktop.config.cards {
                            for page in &card.pages {
                                if matches!(page.module, Module::QuickNote | Module::Inbox) {
                                    if let Some(snap) = self
                                        .desktop
                                        .snapshot
                                        .pages
                                        .get_mut(&model::page_key(&card.id, &page.id))
                                    {
                                        let mut row = model::Row {
                                            id: format!("capture:{}", item.id),
                                            title: title.clone(),
                                            detail: String::new(),
                                            action: Some(model::Action::OpenModule(
                                                Module::Inbox.wire_name().into(),
                                            )),
                                            checked: None,
                                            meta: Default::default(),
                                        };
                                        if page.module == Module::Inbox {
                                            row.meta.group =
                                                mochi_i18n::text("desktop.provider.unarchived")
                                                    .into();
                                        }
                                        snap.rows.insert(0, row);
                                    }
                                }
                            }
                        }
                        self.nav.inbox_count = svc.count_inbox();
                        if self.views.inbox.loaded {
                            self.reload_inbox();
                        }
                        if self.state.view == WorkspaceView::Home {
                            self.reload_home_dashboard();
                        }
                        self.desktop_sync_windows();
                        self.desktop_refresh();
                    }
                    Ok(None) => {}
                    Err(e) => self.desktop_error(e.to_string()),
                }
            }
            EventKind::Folder {
                page,
                command,
                paths,
            } => self.desktop_folder_command(index, &page, command, paths),
            EventKind::Refresh => self.desktop_refresh(),
            EventKind::Timer(reset) => self.desktop_timer_action(reset),
            EventKind::AiSend(text) => self.desktop_ai_send(&event.card, text),
            EventKind::AiStop => {
                self.ai_cancel();
                self.desktop_sync_windows();
            }
            EventKind::AiSession(id) => {
                if !self.ai.panel.is_streaming() {
                    if let Some(id) = id {
                        self.ai_open_session(&id);
                    } else {
                        self.ai_new_session();
                    }
                    self.desktop_sync_windows();
                }
            }
            EventKind::Drop(paths) => {
                let active = self.desktop.config.cards[index].active_page.clone();
                if self.desktop.config.cards[index]
                    .active_page()
                    .is_some_and(|p| p.module == Module::Folder)
                {
                    self.desktop_folder_command(
                        index,
                        &active,
                        desktop_window::folder::Command::Import,
                        paths,
                    );
                    return;
                }
                if let Some(p) = self.desktop.config.cards[index]
                    .pages
                    .iter_mut()
                    .find(|p| p.id == active)
                {
                    if p.studio.accept_drop || p.module == Module::Shortcuts {
                        p.studio.add_shortcuts(&paths);
                        self.desktop_config_changed();
                    }
                }
            }
            EventKind::WidgetRow(node, row) => {
                if let Some(page) = self.desktop.config.cards[index].active_page().cloned() {
                    let key = format!("{}:node:{}", model::page_key(&event.card, &page.id), node);
                    if let Some(row) = self
                        .desktop
                        .snapshot
                        .pages
                        .get(&key)
                        .and_then(|s| s.rows.iter().find(|r| r.id == row))
                        .cloned()
                    {
                        self.desktop_row_action(&page, row, false);
                    }
                }
            }
            EventKind::WidgetRowToggle(node, row) => {
                if let Some(page) = self.desktop.config.cards[index].active_page().cloned() {
                    let key = format!("{}:node:{}", model::page_key(&event.card, &page.id), node);
                    if let Some(row) = self
                        .desktop
                        .snapshot
                        .pages
                        .get(&key)
                        .and_then(|s| s.rows.iter().find(|r| r.id == row))
                        .cloned()
                    {
                        self.desktop_row_action(&page, row, true);
                    }
                }
            }
            EventKind::Widget(id, trigger) => self.desktop_widget_event(index, &id, trigger),
            EventKind::ShortcutDelete(id) => {
                if let Some(p) = self.desktop.config.cards[index].active_page_mut() {
                    if p.module == Module::Shortcuts {
                        p.studio.nodes.retain(|n| n.id != id);
                        p.item_styles.remove(&format!("node:{id}"));
                    }
                }
                self.desktop_config_changed();
            }
            EventKind::ShortcutMove(id, target) => {
                if let Some(p) = self.desktop.config.cards[index].active_page_mut() {
                    if p.module == Module::Shortcuts {
                        model::studio::move_shortcut(&mut p.studio, &id, target);
                    }
                }
                self.desktop_config_changed();
            }
            EventKind::ItemStyle { page, item, style } => {
                if let Some(p) = self.desktop.config.cards[index]
                    .pages
                    .iter_mut()
                    .find(|p| p.id == page)
                {
                    if style == Default::default() {
                        p.item_styles.remove(&item);
                    } else {
                        p.item_styles.insert(item, style);
                    }
                }
                self.desktop_config_changed();
            }
            EventKind::TreeOpen(path) => {
                self.desktop_show_main();
                self.open_dashboard_document(std::path::Path::new(&path));
            }
            EventKind::Manage | EventKind::ManagePage(_) => {
                let page = if let EventKind::ManagePage(id) = event.kind {
                    id
                } else {
                    self.desktop.config.cards[index].active_page.clone()
                };
                self.desktop_manage_page(&event.card, &page);
            }
            EventKind::Hide => {
                self.desktop.config.cards[index].enabled = false;
                self.desktop_config_changed();
            }
            EventKind::Undock => {}
            EventKind::Pin => {
                let c = &mut self.desktop.config.cards[index];
                c.appearance.pinned = !c.appearance.pinned;
                self.desktop_config_changed();
            }
            EventKind::CalendarExpanded => {
                let active = self.desktop.config.cards[index].active_page.clone();
                if let Some(c) = self.desktop.config.cards[index]
                    .pages
                    .iter_mut()
                    .find(|p| p.id == active)
                {
                    c.presentation.calendar_expanded = !c.presentation.calendar_expanded;
                }
                self.desktop_config_changed();
            }
            EventKind::Lock => {
                let c = &mut self.desktop.config.cards[index];
                c.locked = !c.locked;
                self.desktop_config_changed();
            }
            EventKind::Page(id) => {
                if self.desktop.config.cards[index]
                    .pages
                    .iter()
                    .any(|p| p.id == id)
                {
                    self.desktop.config.cards[index].active_page = id;
                    let nodes = self.desktop.config.cards[index]
                        .active_page()
                        .map(|p| {
                            p.studio
                                .nodes
                                .iter()
                                .map(|n| n.id.clone())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    for node in nodes {
                        self.desktop_widget_event(index, &node, model::studio::Trigger::PageEnter);
                    }
                    self.desktop_config_changed();
                    self.desktop_refresh();
                }
            }
            EventKind::Geometry {
                x,
                y,
                width,
                height,
            } => {
                if self.desktop.topology.is_empty() {
                    self.desktop.topology = desktop_window::display_topology_key();
                }
                let topo = self.desktop.topology.clone();
                let c = &mut self.desktop.config.cards[index];
                c.x = x;
                c.y = y;
                c.width = width.clamp(model::MIN_CARD_WIDTH, model::MAX_CARD_WIDTH);
                c.height = height.clamp(model::MIN_CARD_HEIGHT, model::MAX_CARD_HEIGHT);
                c.remember_topology(&topo);
                // 调整窗口大小时，不要立即将几何信息写回原生窗口。
                self.desktop.revision = self.desktop.revision.wrapping_add(1);
                self.desktop.unsaved = true;
                self.desktop.save_at = Some(Instant::now() + Duration::from_millis(700));
                self.desktop_timer_state();
            }
            EventKind::Open => {
                if let Some(page) = self.desktop.config.cards[index].active_page().cloned() {
                    self.desktop_open_page(&page);
                }
            }
            EventKind::Row { page, row, toggle } => {
                let Some(config) = self.desktop.config.cards[index]
                    .active_page()
                    .filter(|p| p.id == page)
                    .cloned()
                else {
                    return;
                };
                let selected = self
                    .desktop
                    .snapshot
                    .pages
                    .get(&model::page_key(&event.card, &page))
                    .and_then(|p| p.rows.iter().find(|r| r.id == row))
                    .cloned();
                if let Some(row) = selected {
                    self.desktop_row_action(&config, row, toggle);
                }
            }
        }
    }

    pub(super) fn desktop_row_action(&mut self, page: &model::Page, row: model::Row, toggle: bool) {
        match row.action {
            Some(model::Action::DesktopUtility(action)) => {
                self.desktop_utility_action(page, &action)
            }
            Some(model::Action::OpenFolderEntry(path)) if page.module == Module::Folder => {
                self.desktop_open_folder_target(&page.folder, &path);
            }
            Some(model::Action::ToggleTask { id, checked })
                if toggle && page.interaction == Interaction::Smart =>
            {
                let Some(root) = self.desktop.root.as_deref() else {
                    return;
                };
                // 用户修改与主编辑器的操作顺序保持一致。有限读取和一次
                // 原子替换文件可保留未知字段，遇到错误 JSON 时也不会擅自清空内容。
                let result = model::toggle_schedule_item(root, &id, checked);
                match result {
                    Ok(true) => {
                        // 写入成功后更新界面，并使使用此任务的所有页面缓存失效。
                        for snap in self.desktop.snapshot.pages.values_mut() {
                            for item in &mut snap.rows {
                                if matches!(&item.action,Some(model::Action::ToggleTask{id:other,..}) if other==&id)
                                {
                                    item.checked = Some(checked);
                                    item.action = Some(model::Action::ToggleTask {
                                        id: id.clone(),
                                        checked: !checked,
                                    });
                                }
                            }
                        }
                        self.sched.stamp = None;
                        self.reload_home_dashboard();
                        self.desktop_sync_windows();
                        self.desktop_mark_stale();
                    }
                    Ok(false) => {
                        self.desktop_error(
                            mochi_i18n::text("app.desktop_cards.actions.task_deleted").into(),
                        );
                        self.desktop_mark_stale();
                    }
                    Err(e) => self.desktop_error(mochi_i18n::message(
                        "app.desktop_cards.actions.task_save_failed",
                        &[("error", e.to_string())],
                    )),
                }
            }
            Some(model::Action::ToggleTask { id, .. }) => {
                self.desktop_open_module(Module::Schedule);
                self.agenda_open(&id);
            }
            Some(model::Action::OpenFile(path)) => {
                let Some(root) = &self.desktop.root else {
                    return;
                };
                match model::safe_source_path(root, &path) {
                    Ok(path) => {
                        self.desktop_show_main();
                        if path.is_dir() {
                            self.desktop_open_folder(&path);
                        } else {
                            self.open_dashboard_document(&path);
                        }
                    }
                    Err(e) => self.desktop_error(mochi_i18n::message(
                        "app.desktop_cards.actions.linked_content_unavailable",
                        &[("error", e.to_string())],
                    )),
                }
            }
            Some(model::Action::Capture) if page.interaction == Interaction::Smart => {
                self.show_capture()
            }
            Some(model::Action::OpenModule(module)) => {
                match module.as_str() {
                    "settings" => {
                        self.desktop_show_main();
                        self.open_settings("general");
                    }
                    "desktopCards" => {
                        self.desktop_show_main();
                        self.open_desktop_manager();
                    }
                    "marketplace" => {
                        self.desktop_show_main();
                        self.open_marketplace();
                    }
                    "notifications" => {
                        self.desktop_show_main();
                        self.open_notification_center();
                    }
                    _ => {
                        self.desktop_open_module(Module::from_wire(&module).unwrap_or(page.module))
                    }
                }
                if page.module == Module::Ai {
                    if let Some(id) = row.id.strip_prefix("ai:") {
                        self.ai_open_session(id);
                    }
                }
            }
            _ => self.desktop_open_page(page),
        }
    }

    pub(in crate::app) fn desktop_open_page(&mut self, page: &model::Page) {
        if page.module == Module::Folder {
            match model::folder::current_config(&page.folder) {
                Ok(current) => {
                    self.desktop_open_folder_target(&page.folder, &current.path);
                }
                Err(error) => self.desktop_error(mochi_i18n::message(
                    "app.desktop_cards.actions.open_mapped_folder_failed",
                    &[("error", format!("{error:#}"))],
                )),
            }
            return;
        }
        if let Some(source) = &page.source {
            if let Some(root) = &self.desktop.root {
                if let Ok(path) = model::safe_source_path(root, source) {
                    if path.is_file() {
                        self.desktop_show_main();
                        self.open_dashboard_document(&path);
                        return;
                    } else if path.is_dir() {
                        self.desktop_show_main();
                        self.desktop_open_folder(&path);
                        return;
                    }
                }
            }
        }
        self.desktop_open_module(page.module);
    }

    pub(in crate::app) fn desktop_open_module(&mut self, module: Module) {
        if !self.commit_title() || !self.commit_table_cell() {
            return;
        }
        self.desktop_show_main();
        self.focus = Focus::Main;
        match module {
            Module::Custom
            | Module::Clock
            | Module::Shortcuts
            | Module::Folder
            | Module::Search => self.open_desktop_manager(),
            Module::Home => {
                self.state.view = WorkspaceView::Home;
                self.reload_home_dashboard();
            }
            Module::Schedule => {
                if !self.has_agenda() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::Agenda);
                    return;
                }
                self.state.view = WorkspaceView::Schedule;
                self.sched.view.query.clear();
                self.reload_schedule();
            }
            Module::Inbox => self.state.view = WorkspaceView::Inbox,
            Module::QuickNote => {
                if self.ensure_quick_note_tab() {
                    self.state.view = WorkspaceView::QuickNote;
                }
            }
            Module::Recent => self.state.view = WorkspaceView::Recent,
            Module::Favorites => self.open_favorites(),
            Module::Ai => {
                if !self.has_mochi_ai() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::MochiAi);
                    return;
                }
                self.state.view = WorkspaceView::MochiAi;
            }
            Module::Templates => self.state.view = WorkspaceView::Templates,
            Module::Automations => self.workflows_open(),
            Module::AgentConfig => {
                if !self.has_mochi_ai() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::MochiAi);
                    return;
                }
                self.state.view = WorkspaceView::AgentConfig;
                self.agent.section = 0;
            }
            Module::QuickNav => {
                self.plugins.set_workspace("quick-navigation");
                self.state.view = WorkspaceView::Plugin;
            }
            Module::Pomodoro => {
                if !self.has_pomodoro() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::Pomodoro);
                    return;
                }
                self.state.ai_panel_open = true;
                self.set_right_panel(RightPanel::Pomodoro);
            }
            Module::Knowledge | Module::Document | Module::Base | Module::Canvas | Module::Exam => {
                self.open_knowledge()
            }
        }
        self.sync_state();
        self.invalidate_main();
    }

    pub(super) fn desktop_open_folder(&mut self, path: &Path) {
        self.open_knowledge();
        let index = self.shell.workspace().and_then(|ws| {
            ws.libraries
                .iter()
                .enumerate()
                .filter(|(_, lib)| {
                    let library = Path::new(&lib.path);
                    let library = if library.is_absolute() {
                        library.to_path_buf()
                    } else {
                        ws.root.join(library)
                    };
                    library
                        .canonicalize()
                        .ok()
                        .is_some_and(|root| mochi_core::paths::path_is_within(&root, path))
                })
                .max_by_key(|(_, lib)| lib.path.len())
                .map(|(i, _)| i)
        });
        if let Some(index) = index {
            self.shell.open_library_landing(index);
        }
        self.sync_state();
        self.invalidate_main();
    }
}

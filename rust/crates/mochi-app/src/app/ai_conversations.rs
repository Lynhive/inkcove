//! 初始化 AI 会话服务，并管理会话的创建、打开、删除和清理。
use super::*;

impl App {
    /// 换工作区：建宿主、读会话索引、恢复上次打开的会话。
    pub(super) fn setup_ai(&mut self, hwnd: HWND, root: &Path) {
        let prev_external = self.external_agents.active_kind;
        if prev_external.is_some() {
            self.select_ai_workspace_agent_source(None);
        }
        self.document_stream.session = None;
        self.document_scripts = Default::default();
        let original_surface = self.ai_current_surface();
        self.ai_activate_surface(ai_surfaces::Surface::Page);
        self.ai_activate_surface(ai_surfaces::Surface::Companion);
        self.ai_activate_surface(original_surface);
        self.ai_for_each_surface(|app| app.setup_ai_controller(hwnd, root, true));
        if self.ai_surfaces.inactive.as_ref().is_some_and(|other| {
            self.ai
                .panel
                .active
                .as_ref()
                .zip(other.panel.active.as_ref())
                .is_some_and(|(a, b)| a.id == b.id)
        }) {
            let previous = self.ai_current_surface();
            self.ai_activate_surface(ai_surfaces::Surface::Page);
            self.ai.panel.active = None;
            self.ai.panel.refresh_starter_prompts();
            self.ai.panel.scroll = 0.0;
            self.settings.remove(self.ai_active_session_key());
            self.ai_activate_surface(previous);
        }
        if let Some(kind) = prev_external {
            self.select_ai_workspace_agent_source(Some(kind));
            self.ai_activate_surface(original_surface);
        }
    }

    pub(super) fn ai_active_session_key(&self) -> &'static str {
        match self.ai_current_surface() {
            ai_surfaces::Surface::Page => "ai.pageActiveSessionId",
            ai_surfaces::Surface::Companion => "ai.activeSessionId",
        }
    }

    /// 会话只能由一个控制器持有；打开已在另一侧显示的会话时定位到原表面。
    pub(super) fn ai_focus_existing_session(&mut self, id: &str) -> bool {
        if !self.ai_surfaces.inactive.as_ref().is_some_and(|other| {
            other
                .panel
                .active
                .as_ref()
                .is_some_and(|conversation| conversation.id == id)
        }) {
            return false;
        }
        let surface = match self.ai_current_surface() {
            ai_surfaces::Surface::Page => ai_surfaces::Surface::Companion,
            ai_surfaces::Surface::Companion => ai_surfaces::Surface::Page,
        };
        self.ai_focus_surface(surface);
        self.ai_show_current_surface();
        self.ai.panel.show_conversations = false;
        self.focus = Focus::AiInput;
        self.invalidate_main();
        true
    }

    pub(super) fn ai_show_current_surface(&mut self) {
        match self.ai_current_surface() {
            ai_surfaces::Surface::Page => self.state.view = WorkspaceView::MochiAi,
            ai_surfaces::Surface::Companion => {
                self.state.ai_panel_open = true;
                self.set_right_panel(RightPanel::Assistant);
            }
        }
    }

    pub(super) fn ai_apply_session_index(&mut self, index: ai_session::AiSessionIndex) {
        if let Some(other) = self.ai_surfaces.inactive.as_mut() {
            if other.panel.external_read_only.is_none() {
                other.panel.sessions = index.sessions.clone();
                other.workspace.projects = index.projects.clone();
            }
        }
        if let Some(saved) = self.external_agents.saved_mochi_page.as_mut() {
            saved.sessions = index.sessions.clone();
            saved.projects = index.projects.clone();
        }
        if self.ai.panel.external_read_only.is_none() {
            self.ai.panel.sessions = index.sessions;
            self.ai.workspace.projects = index.projects;
        }
    }

    pub(super) fn setup_ai_controller(&mut self, hwnd: HWND, root: &Path, restore_session: bool) {
        if let Some(run) = self.ai.run.take() {
            run.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let permissions = Arc::new(AiPermissionService::new(root));
        if let Some(raw) = self.settings.get("ai.actionPermissions") {
            permissions.set_action_permissions(
                mochi_core::ai::permission::ActionPermissions::from_setting(&raw),
            );
        }
        let snapshot = Arc::new(Mutex::new(HostSnapshot::default()));
        let profile = self.settings.file_path().parent().map(Path::to_path_buf);
        let export_requests = profile.and_then(|profile| match crate::export_requests::Queue::new(
            &profile, root,
        ) {
            Ok(queue) => Some(Arc::new(queue)),
            Err(error) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Assistant,
                    mochi_i18n::message(
                        "app.ai.conversations.export_queue_read_failed",
                        &[("error", error.to_string())],
                    ),
                );
                None
            }
        });
        let hwnd_raw = hwnd.0 as isize;
        let host = AppHost::new(
            root,
            Arc::clone(&snapshot),
            Arc::clone(&permissions),
            // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
            move || unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    platform::WM_APP_FILES_CHANGED,
                    WPARAM(0),
                    LPARAM(0),
                );
            },
        )
        .with_export_queue(export_requests.clone())
        .with_runtime_settings(self.settings.clone())
        .with_plugins(self.plugins.slot.clone());
        // 工作区切换时保留正在进行的语音转写和待插入文本，避免迟到的结果丢失。
        let voice_panel = (
            self.ai.panel.voice_recording,
            self.ai.panel.voice_busy,
            self.ai.panel.voice_model_downloading,
            self.ai.panel.voice_status.clone(),
        );
        let voice = std::mem::take(&mut self.ai.voice);
        self.ai = AiState {
            pending_memory: None,
            memory_jobs: Vec::new(),
            follow_up_jobs: Vec::new(),
            title_jobs: Vec::new(),
            export_requests,
            workspace: ai_workspace::State {
                view_mode: ai_workspace::ViewMode::from_setting(
                    &self.settings.get("ai.sidebarGrouping").unwrap_or_default(),
                ),
                ..Default::default()
            },
            workspace_side: ai_workspace::Layout::default(),
            panel: assistant::State::default(),
            layout: assistant::Layout::default(),
            float: None,
            run: None,
            run_wake: None,
            stream_frame_dirty: false,
            stream_frame_timer_armed: false,
            last_stream_paint_at: None,
            animation_timer_armed: false,
            snapshot,
            host: Some(Arc::new(host)),
            permissions: Some(permissions),
            voice,
        };
        let svc = AiSessionService::new(root);
        let _ = svc.initialize();
        let index = svc.load_index();
        self.ai_apply_session_index(index);
        self.sync_voice_enabled();
        self.ai.panel.voice_recording = voice_panel.0;
        self.ai.panel.voice_busy = voice_panel.1;
        self.ai.panel.voice_model_downloading = voice_panel.2;
        self.ai.panel.voice_status = voice_panel.3;
        // 恢复上次打开的会话（activeSessionId）
        if restore_session && !crate::window_launch::current().secondary {
            if let Some(id) = self.settings.get(self.ai_active_session_key()) {
                self.ai.panel.active = svc.load_session(&id);
            }
        }
        self.ai.panel.provider_missing = ai_runtime::load_provider(&self.settings).is_none();
        if let Err(error) =
            mochi_core::ai::agent_config::AgentConfigService::new(root).ensure_seeds()
        {
            self.ai.panel.error = mochi_i18n::message(
                "app.ai.conversations.agent_config_init_failed",
                &[("error", error.to_string())],
            );
        }
        self.reload_ai_agents();
        if self.ai_current_surface() == ai_surfaces::Surface::Companion
            && !crate::window_launch::current().secondary
        {
            self.check_agent_updates(true);
            self.recover_command_results();
        }
        self.refresh_ai_images();
    }

    pub(super) fn ai_session_service(&self) -> Option<AiSessionService> {
        self.shell
            .workspace()
            .map(|ws| AiSessionService::new(&ws.root))
    }

    /// 新建会话，并立刻写入索引。
    pub(super) fn ai_new_session(&mut self) {
        if self.ai.panel.external_read_only.is_some() {
            return;
        }
        if self.ai.panel.is_streaming() {
            self.ai_cancel();
        }
        self.ai.panel.loaded_skills.clear();
        let Some(svc) = self.ai_session_service() else {
            return;
        };
        let now = mochi_core::jstime::now_millis();
        let conv = AiConversation {
            id: ai_session::new_conversation_id(),
            title: mochi_i18n::text("app.ai.conversations.new_session").into(),
            created_at: now,
            updated_at: now,
            messages: Vec::new(),
        };
        let _ = svc.save_session(&conv);
        let mut index = svc.load_index();
        index.sessions.insert(
            0,
            AiSessionMeta {
                id: conv.id.clone(),
                title: conv.title.clone(),
                created_at: now,
                updated_at: now,
                ..Default::default()
            },
        );
        let _ = svc.save_index(&index);
        self.ai_apply_session_index(index);
        self.settings.set(self.ai_active_session_key(), &conv.id);
        self.ai.panel.active = Some(conv);
        self.ai.panel.refresh_starter_prompts();
        self.ai_reset_message_view();
        self.ai.panel.scroll = 0.0;
        self.ai.panel.show_conversations = false;
        self.ai.panel.error.clear();
        self.refresh_ai_images();
    }

    /// 在指定的 AI 表面直接打开会话。
    /// 若目标会话正闲置在另一表面（如启动时恢复在未展开的右侧栏助手里），
    /// 则将其移交到当前目标表面展示，绝不跳出当前工作区或意外弹出右侧栏。
    pub(super) fn ai_open_session_on_surface(&mut self, surface: ai_surfaces::Surface, id: &str) {
        self.ai_focus_surface(surface);
        if self.ai.panel.active.as_ref().is_some_and(|c| c.id == id) {
            self.ai.panel.show_conversations = false;
            self.focus = Focus::AiInput;
            self.invalidate_main();
            return;
        }
        let other_streaming_same = self.ai_surfaces.inactive.as_ref().is_some_and(|other| {
            other.panel.active.as_ref().is_some_and(|c| c.id == id)
                && (other.panel.is_streaming() || other.run.is_some())
        });
        if other_streaming_same && self.ai_focus_existing_session(id) {
            return;
        }
        let mut handed_off = None;
        if let Some(other) = self.ai_surfaces.inactive.as_mut() {
            if other.panel.active.as_ref().is_some_and(|c| c.id == id) {
                handed_off = other.panel.active.take();
                other.panel.loaded_skills.clear();
                other.panel.scroll = 0.0;
                other.panel.hover_message = None;
                other.panel.text_selection = None;
                let other_key = match surface {
                    ai_surfaces::Surface::Page => "ai.activeSessionId",
                    ai_surfaces::Surface::Companion => "ai.pageActiveSessionId",
                };
                self.settings.remove(other_key);
                if surface == ai_surfaces::Surface::Page
                    && self.state.ai_panel_open
                    && self.state.right_panel == RightPanel::Assistant
                    && other.panel.input.text().trim().is_empty()
                {
                    self.state.ai_panel_open = false;
                }
            }
        }
        if self.ai.panel.active.as_ref().is_some_and(|c| c.id != id) {
            self.ai_cancel();
        }
        let loaded = self
            .ai_session_service()
            .and_then(|svc| svc.load_session(id))
            .or(handed_off);
        if let Some(c) = loaded {
            self.ai.panel.loaded_skills.clear();
            self.settings.set(self.ai_active_session_key(), id);
            self.ai.panel.active = Some(c);
            self.ai.panel.refresh_starter_prompts();
            self.ai_reset_message_view();
            self.ai.panel.scroll = 0.0;
            self.ai.panel.stick_to_bottom = true;
            let _ = self.settings.flush();
        }
        self.ai.panel.show_conversations = false;
        self.focus = Focus::AiInput;
        self.refresh_ai_images();
        self.invalidate_main();
    }

    pub(super) fn ai_open_session(&mut self, id: &str) {
        if self.ai_focus_existing_session(id) {
            return;
        }
        if self.ai.panel.active.as_ref().is_some_and(|c| c.id == id) {
            self.ai.panel.show_conversations = false;
            return;
        }
        if self.ai.panel.active.as_ref().is_some_and(|c| c.id != id) {
            self.ai_cancel();
        }
        let Some(svc) = self.ai_session_service() else {
            return;
        };
        if let Some(c) = svc.load_session(id) {
            self.ai.panel.loaded_skills.clear();
            self.settings.set(self.ai_active_session_key(), id);
            self.ai.panel.active = Some(c);
            self.ai.panel.refresh_starter_prompts();
            self.ai_reset_message_view();
            self.ai.panel.scroll = 0.0;
            self.ai.panel.stick_to_bottom = true;
        }
        self.ai.panel.show_conversations = false;
        self.refresh_ai_images();
    }

    pub(super) fn ai_delete_session(&mut self, id: &str) {
        if self.ai.panel.external_read_only.is_some() {
            return;
        }
        if self.ai_surfaces.inactive.as_ref().is_some_and(|other| {
            other
                .panel
                .active
                .as_ref()
                .is_some_and(|conversation| conversation.id == id)
        }) {
            let other_surface = match self.ai_current_surface() {
                ai_surfaces::Surface::Page => ai_surfaces::Surface::Companion,
                ai_surfaces::Surface::Companion => ai_surfaces::Surface::Page,
            };
            self.ai_focus_surface(other_surface);
        }
        self.cancel_title_job(id);
        self.ai_clear_text_selection();
        if self.ai.panel.active.as_ref().is_some_and(|c| c.id == id) {
            self.ai_cancel();
        }
        let Some(svc) = self.ai_session_service() else {
            return;
        };
        let _ = svc.delete_session(id);
        let mut index = svc.load_index();
        index.sessions.retain(|s| s.id != id);
        let _ = svc.save_index(&index);
        self.ai_apply_session_index(index);
        if self
            .ai
            .panel
            .active
            .as_ref()
            .map(|c| c.id == id)
            .unwrap_or(false)
        {
            self.ai.panel.active = None;
            self.ai.panel.refresh_starter_prompts();
            self.ai.panel.scroll = 0.0;
            self.settings.remove(self.ai_active_session_key());
        }
        if self.state.view == WorkspaceView::MochiAi && !self.state.ai_panel_open {
            self.ai_focus_surface(ai_surfaces::Surface::Page);
        }
        if let Some(ws) = self.shell.workspace() {
            let _ = AiDocumentMountService::new(&ws.root).remove_session_mounts(id);
        }
    }

    /// 清空当前会话的消息（`handleClear`）。
    pub(super) fn ai_clear_session(&mut self) {
        if self.ai.panel.external_read_only.is_some() {
            return;
        }
        self.ai_clear_text_selection();
        if self.ai.panel.is_streaming() {
            return;
        }
        if let Some(id) = self.ai.panel.active.as_ref().map(|c| c.id.clone()) {
            self.cancel_title_job(&id);
        }
        if let Some(c) = self.ai.panel.active.as_mut() {
            c.messages.clear();
            c.updated_at = mochi_core::jstime::now_millis();
        }
        self.ai.panel.refresh_starter_prompts();
        self.ai.panel.scroll = 0.0;
        self.ai_persist_active();
    }

    /// 把当前会话写回磁盘并更新索引里的元数据。
    pub(super) fn ai_persist_active(&mut self) -> bool {
        if self.ai.panel.external_read_only.is_some() {
            return false;
        }
        let Some(svc) = self.ai_session_service() else {
            return false;
        };
        let Some(c) = self.ai.panel.active.as_ref() else {
            return false;
        };
        if let Err(e) = svc.save_session(c) {
            self.ai.panel.error = mochi_i18n::message(
                "app.ai.conversations.session_save_failed",
                &[("error", e.to_string())],
            );
            return false;
        }
        let mut index = svc.load_index();
        let count = c.messages.iter().filter(|m| !m.is_hidden()).count() as i32;
        match index.sessions.iter_mut().find(|s| s.id == c.id) {
            Some(meta) => {
                meta.title = c.title.clone();
                meta.updated_at = c.updated_at;
                meta.message_count = count;
            }
            None => index.sessions.insert(
                0,
                AiSessionMeta {
                    id: c.id.clone(),
                    title: c.title.clone(),
                    created_at: c.created_at,
                    updated_at: c.updated_at,
                    message_count: count,
                    ..Default::default()
                },
            ),
        }
        if let Err(e) = svc.save_index(&index) {
            self.ai.panel.error = mochi_i18n::message(
                "app.ai.conversations.index_save_failed",
                &[("error", e.to_string())],
            );
            return false;
        }
        self.ai_apply_session_index(index);
        true
    }
}

#[cfg(test)]
mod dual_session_tests {
    use super::*;
    use crate::ui::editor::TextBuffer;
    use ai_surfaces::Surface;

    #[test]
    fn session_sidebar_inherits_index_and_tracks_companion_updates() {
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let root = settings.file_path().parent().unwrap().to_path_buf();
        let mut app = App::with_settings(settings).unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        // 先在右侧创建会话，再首次打开页面控制器。
        app.ai_new_session();
        let first = app.ai.panel.active.as_ref().unwrap().id.clone();
        app.ai_focus_surface(Surface::Page);
        assert_eq!(app.ai.panel.sessions.len(), 1);
        assert_eq!(app.ai.panel.sessions[0].id, first);
        assert!(app.ai.panel.active.is_none());
        app.ai_focus_surface(Surface::Companion);
        app.ai_new_session();
        let second = app.ai.panel.active.as_ref().unwrap().id.clone();
        app.ai.panel.active.as_mut().unwrap().title = "更新后的侧栏会话".into();
        assert!(app.ai_persist_active());
        app.ai_focus_surface(Surface::Page);
        let layout = ai_workspace::layout(
            &app.ai.workspace,
            &app.ai.panel.sessions,
            Rect::from_size(0.0, 0.0, 280.0, 900.0),
        );
        assert_eq!(layout.rows.len(), 2);
        assert!(layout
            .rows
            .iter()
            .any(|(_, m)| { m.id == second && m.title == "更新后的侧栏会话" }));
        app.ai_focus_surface(Surface::Companion);
        app.ai_delete_session(&second);
        assert_eq!(app.ai_page_controller().panel.sessions.len(), 1);
        assert_eq!(app.ai_page_controller().panel.sessions[0].id, first);
    }

    #[test]
    fn page_and_companion_restore_separate_sessions_and_route_existing_sessions() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
            let mut app = App::with_settings(settings.clone()).unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.setup_ai(HWND::default(), &root);
            app.ai_focus_surface(Surface::Page);
            app.ai_new_session();
            let page = app.ai.panel.active.as_ref().unwrap().id.clone();
            app.ai.panel.input.buffer = TextBuffer::new("页面草稿");
            app.ai_focus_surface(Surface::Companion);
            app.ai_new_session();
            let companion = app.ai.panel.active.as_ref().unwrap().id.clone();
            app.ai.panel.input.buffer = TextBuffer::new("侧栏草稿");
            assert_ne!(page, companion);
            assert_eq!(
                settings.get("ai.pageActiveSessionId").as_deref(),
                Some(page.as_str())
            );
            assert_eq!(
                settings.get("ai.activeSessionId").as_deref(),
                Some(companion.as_str())
            );
            assert_eq!(app.ai.panel.sessions.len(), 2);
            assert_eq!(
                app.ai_surfaces
                    .inactive
                    .as_ref()
                    .unwrap()
                    .panel
                    .sessions
                    .len(),
                2
            );
            app.ai_open_session(&page);
            assert_eq!(app.ai_current_surface(), Surface::Page);
            assert_eq!(app.state.view, WorkspaceView::MochiAi);
            assert_eq!(app.ai.panel.input.buffer.text(), "页面草稿");
            app.ai_focus_surface(Surface::Companion);
            assert_eq!(app.ai.panel.input.buffer.text(), "侧栏草稿");
            assert_eq!(app.ai.panel.active.as_ref().unwrap().id, companion);

            let mut reopened = App::with_settings(settings.clone()).unwrap();
            reopened.shell.open_workspace(&root, || {}).unwrap();
            reopened.setup_ai(HWND::default(), &root);
            assert_eq!(reopened.ai.panel.active.as_ref().unwrap().id, companion);
            reopened.ai_focus_surface(Surface::Page);
            assert_eq!(reopened.ai.panel.active.as_ref().unwrap().id, page);
            reopened.ai_delete_session(&companion);
            assert_eq!(reopened.ai_current_surface(), Surface::Companion);
            assert!(reopened.ai.panel.active.is_none());
            assert_eq!(reopened.ai.panel.sessions.len(), 1);
            reopened.ai_focus_surface(Surface::Page);
            assert_eq!(reopened.ai.panel.active.as_ref().unwrap().id, page);
            assert_eq!(reopened.ai.panel.sessions.len(), 1);
        }
    }

    #[test]
    fn clicking_session_in_ai_workspace_sidebar_opens_in_page_without_opening_companion() {
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let root = settings.file_path().parent().unwrap().to_path_buf();
        let mut app = App::with_settings(settings).unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        app.setup_ai(HWND::default(), &root);

        // 先在右侧栏助手创建并保留会话（模拟上次在右侧栏打开过该会话，随后关闭右侧栏）。
        app.ai_focus_surface(Surface::Companion);
        app.ai_new_session();
        let target_id = app.ai.panel.active.as_ref().unwrap().id.clone();
        app.ai.panel.active.as_mut().unwrap().title = "桌面卡片定制方案".into();
        app.ai
            .panel
            .active
            .as_mut()
            .unwrap()
            .messages
            .push(AiStoredMessage::new("user", "你可以帮我写桌面卡片么"));
        assert!(app.ai_persist_active());
        app.state.ai_panel_open = false;

        // 切换到独立「墨池 AI」工作区并布局左侧会话列表。
        app.state.view = WorkspaceView::MochiAi;
        app.ai_focus_surface(Surface::Page);
        app.ai.workspace_side = ai_workspace::layout(
            &app.ai.workspace,
            &app.ai.panel.sessions,
            Rect::from_size(0.0, 0.0, 280.0, 800.0),
        );
        let row_rect = app
            .ai
            .workspace_side
            .rows
            .iter()
            .find(|(_, m)| m.id == target_id)
            .map(|(r, _)| *r)
            .unwrap();

        app.on_ai_workspace_sidebar_click(row_rect.left + 12.0, row_rect.top + 12.0);

        assert_eq!(app.state.view, WorkspaceView::MochiAi);
        assert!(
            !app.state.ai_panel_open,
            "在墨池 AI 工作区点击会话绝不能弹出右侧 AI 助手栏"
        );
        assert_eq!(app.ai_current_surface(), Surface::Page);
        assert_eq!(
            app.ai.panel.active.as_ref().map(|c| c.id.as_str()),
            Some(target_id.as_str())
        );
        assert!(
            app.ai_surfaces
                .inactive
                .as_ref()
                .unwrap()
                .panel
                .active
                .is_none(),
            "会话已移交到独立 AI 工作区，右侧栏不应再重复持有同一会话"
        );
    }
}

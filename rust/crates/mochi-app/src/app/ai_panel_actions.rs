//! 分派 AI 助手面板中的点击操作。
use super::*;

impl App {
    pub(super) fn drag_ai_input_selection(&mut self, x: f32, y: f32) -> bool {
        let Some(rect) = self.ai.layout.rect_of(assistant::Hit::Input) else {
            return false;
        };
        self.ai.panel.input.multiline_select(rect, x, y, true);
        self.ai.panel.input.sync_multiline_scroll(rect);
        true
    }

    /// 回复内部控件：对象列表翻页、运行互动演示。
    pub(super) fn ai_reply_action(
        &mut self,
        message: usize,
        action: crate::ui::ai_markdown::UiAction,
    ) {
        use crate::ui::ai_markdown::UiAction;
        match action {
            UiAction::Page { anchor, page } => {
                self.ai
                    .panel
                    .horizontal
                    .set_page(&self.ai.layout, message, anchor, page);
            }
            UiAction::RunEmbed { anchor } => {
                let Some(m) = self.ai.layout.messages.get(message) else {
                    return;
                };
                let Some(embed) = m.body.embed(anchor).filter(|e| e.ready) else {
                    return;
                };
                let key = crate::ui::ai_embeds::Key {
                    session: self.ai.layout.session_id.clone(),
                    message: m.scroll_key.clone(),
                    anchor,
                };
                let (title, source) = (embed.title.clone(), embed.source.clone());
                self.ai.panel.embeds.activate(key, &title, &source);
                self.focus = Focus::Main;
            }
        }
        self.invalidate_main();
    }

    pub(super) fn on_assistant_click(&mut self, hwnd: HWND, x: f32, y: f32) {
        if let Some(surface) = self.ai_surface_at(x, y) {
            self.ai_focus_surface(surface);
        }
        self.on_assistant_click_routed(hwnd, x, y);
    }

    pub(super) fn on_assistant_click_routed(&mut self, hwnd: HWND, x: f32, y: f32) {
        if self.begin_assistant_gear_scrollbar_drag(x, y) {
            return;
        }
        // The composer occupies the same broad panel layout as message text.
        // Resolve its semantic hit first so clicking the editor never starts
        // a drag selection from a clipped or stale message body.
        let pointer_hit = self.ai.layout.hit(x, y);
        if pointer_hit == Some(assistant::Hit::Messages) && self.ai.panel.embeds.press(x, y) {
            if self.ai.panel.embeds.has_pressed() {
                // 松开时要派发 `mouseup` / `change`；拖动滑块和画布也走这里。
                self.drag = Some(Drag {
                    target: DragTarget::ViewerPan,
                    grab_offset: 0.0,
                });
            }
            self.focus = Focus::Main;
            return;
        }
        if pointer_hit == Some(assistant::Hit::Messages) && self.ai_scroll_click(x, y) {
            self.focus = Focus::Main;
            return;
        }
        if pointer_hit == Some(assistant::Hit::Messages) && self.ai_begin_text_selection(x, y) {
            self.drag = Some(Drag {
                target: DragTarget::AiTextSelect,
                grab_offset: 0.0,
            });
            self.focus = Focus::Main;
            return;
        }
        let Some(mut hit) = self.ai.layout.hit(x, y) else {
            return;
        };
        if self.ai.panel.is_streaming()
            && matches!(
                hit,
                assistant::Hit::NewSession
                    | assistant::Hit::PopoverNew
                    | assistant::Hit::Session(_)
                    | assistant::Hit::SessionDelete(_)
                    | assistant::Hit::Clear
                    | assistant::Hit::ApproveMode
                    | assistant::Hit::AutomaticMode
                    | assistant::Hit::QuestionAnswerMode
                    | assistant::Hit::AgentMode
            )
        {
            return;
        }
        if hit == assistant::Hit::Messages && self.ai_scroll_click(x, y) {
            return;
        }
        if hit == assistant::Hit::Messages {
            if let Some(action) = self.ai.layout.message_hit(self.ai.panel.scroll, x, y) {
                hit = action;
            }
        }
        if hit == assistant::Hit::Messages {
            // 浮在卡片/表格右上角的“复制代码 / 复制表格”按钮覆盖在整卡链接或单元格链接之上，
            // 必须先于 `link_at` 命中，避免点击复制按钮误触运行演示或跳转链接。
            if let Some((message, action)) =
                self.ai.layout.content_at(self.ai.panel.scroll, x, y, false)
            {
                hit = assistant::Hit::Content(message, action);
            }
        }
        if hit == assistant::Hit::Messages {
            if let Some((message, target)) = self.ai.layout.link_at(self.ai.panel.scroll, x, y) {
                if let Some(action) = crate::ui::ai_markdown::UiAction::parse(&target) {
                    self.ai_reply_action(message, action);
                } else {
                    self.open_link(&target);
                }
                return;
            }
        }
        // 点弹层外面就把弹层收起来
        if self.ai.panel.show_conversations
            && !matches!(
                hit,
                assistant::Hit::Session(_)
                    | assistant::Hit::SessionDelete(_)
                    | assistant::Hit::PopoverNew
                    | assistant::Hit::PopoverInside
                    | assistant::Hit::Conversations
            )
        {
            self.ai.panel.show_conversations = false;
        }
        if self.ai.panel.show_gear
            && !matches!(
                hit,
                assistant::Hit::Settings
                    | assistant::Hit::PopoverInside
                    | assistant::Hit::ApproveMode
                    | assistant::Hit::AutomaticMode
                    | assistant::Hit::QuestionAnswerMode
                    | assistant::Hit::AgentMode
                    | assistant::Hit::ProviderSettings
                    | assistant::Hit::AgentPicker
                    | assistant::Hit::GearSettings
                    | assistant::Hit::VoiceVisibility
                    | assistant::Hit::DownloadVoiceModel
                    | assistant::Hit::RenderHtml
                    | assistant::Hit::RenderImages
            )
        {
            self.ai.panel.show_gear = false;
        }
        if self.ai.panel.composer_popup.is_open()
            && !matches!(
                hit,
                assistant::Hit::ComposerPopupItem(_)
                    | assistant::Hit::PopoverInside
                    | assistant::Hit::Input
            )
        {
            self.ai.panel.composer_popup.close();
        }
        if self.ai.panel.show_memory_drawer
            && !matches!(
                hit,
                assistant::Hit::MemoryToggle
                    | assistant::Hit::MemoryScope(_)
                    | assistant::Hit::MemoryPin(_)
                    | assistant::Hit::MemoryEdit(_)
                    | assistant::Hit::MemoryDelete(_)
                    | assistant::Hit::MemoryEditInput
                    | assistant::Hit::MemoryEditSave
                    | assistant::Hit::MemoryEditCancel
                    | assistant::Hit::MemoryOpenPage
                    | assistant::Hit::MemoryClose
                    | assistant::Hit::PopoverInside
            )
        {
            self.ai.panel.show_memory_drawer = false;
            self.cancel_ai_memory_edit();
        }
        match hit {
            assistant::Hit::RemoveImage(index) => self.remove_pending_image(index),
            assistant::Hit::RemoveFile(index) => {
                if index < self.ai.panel.pending_files.len() {
                    self.ai.panel.pending_files.remove(index);
                }
            }
            assistant::Hit::FilesBack | assistant::Hit::FilesForward => {
                let step = self
                    .ai
                    .layout
                    .files_viewport
                    .map(|r| r.width() * 0.8)
                    .unwrap_or(160.0);
                let delta = if hit == assistant::Hit::FilesBack {
                    -step
                } else {
                    step
                };
                self.ai.panel.files_scroll = (self
                    .ai
                    .panel
                    .files_scroll
                    .clamp(0.0, self.ai.layout.files_max_scroll)
                    + delta)
                    .clamp(0.0, self.ai.layout.files_max_scroll);
            }
            assistant::Hit::OpenFile(index) => {
                if let Some(path) = self.ai.panel.pending_files.get(index).cloned() {
                    self.open_file_from_ui(&path);
                    self.sync_state();
                }
            }
            assistant::Hit::AttachFiles => {
                self.open_object_picker(object_picker_host::Purpose::Attach)
            }
            assistant::Hit::Content(message, action) => {
                let owner = HWND(self.hwnd_raw as *mut _);
                self.ai_content_copy_with(message, action, |p| {
                    platform::copy_payload(owner, &p.text, p.html.as_deref())
                });
            }
            assistant::Hit::Message(i, action) => {
                let anchor = self
                    .ai
                    .layout
                    .message_buttons(i, self.ai.panel.scroll)
                    .into_iter()
                    .find_map(|(r, a)| (a == action).then_some(r));
                if let Some((sid, mid)) = self
                    .ai
                    .layout
                    .messages
                    .get(i)
                    .and_then(|m| m.action_target.clone())
                {
                    self.ai_message_action_anchored(&sid, &mid, action, anchor, x, y);
                }
            }
            assistant::Hit::PendingEditApprove(i) => self.ai_pending_edit_action(i, true),
            assistant::Hit::PendingEditReject(i) => self.ai_pending_edit_action(i, false),
            assistant::Hit::PendingEditApproveGroup(i) => {
                self.ai_pending_edit_group_action(i, true)
            }
            assistant::Hit::PendingEditRejectGroup(i) => {
                self.ai_pending_edit_group_action(i, false)
            }
            assistant::Hit::PendingEditGroupToggle(i) => {
                if !self.ai.panel.expanded_pending_edit_groups.remove(&i) {
                    self.ai.panel.expanded_pending_edit_groups.insert(i);
                }
                self.ai.panel.stick_to_bottom = false;
            }
            assistant::Hit::PendingSelectionRemove(i) => {
                Self::ai_remove_pending_selection(&mut self.ai.panel.pending_selections, i);
            }
            assistant::Hit::PendingSelectionLocate(i) => {
                if let Some(value) = self.ai.panel.pending_selections.get(i).cloned() {
                    self.ai_locate_selection_value(&value);
                }
            }
            assistant::Hit::SelectionLocate(message, selection) => {
                if let Some(value) = self
                    .ai
                    .layout
                    .messages
                    .get(message)
                    .and_then(|m| m.selection_values.get(selection))
                    .cloned()
                {
                    self.ai_locate_selection_value(&value);
                }
            }
            assistant::Hit::PendingCardReview(i) => {
                self.ai_review_pending_message(i);
            }
            assistant::Hit::ScheduleChangeLocate(message, operation) => {
                self.ai_locate_schedule_change_message(message, operation);
            }
            assistant::Hit::ScheduleChangesToggle(i) => {
                if !self.ai.panel.expanded_schedule_changes.remove(&i) {
                    self.ai.panel.expanded_schedule_changes.insert(i);
                }
                self.ai.panel.stick_to_bottom = false;
            }
            assistant::Hit::TemporaryDocumentOpen(i) => self.ai_temporary_document_open(i),
            assistant::Hit::TemporaryDocumentAdopt(i) => self.ai_temporary_document_adopt(i),
            assistant::Hit::TemporaryDocumentDiscard(i) => self.ai_temporary_document_discard(i),
            assistant::Hit::TraceToggle(i) => {
                if !self.ai.panel.expanded_traces.remove(&i) {
                    self.ai.panel.expanded_traces.insert(i);
                }
                self.ai.panel.stick_to_bottom = false;
            }
            assistant::Hit::TraceStep(i, step) => {
                if !self.ai.panel.expanded_trace_steps.remove(&(i, step)) {
                    self.ai.panel.expanded_trace_steps.insert((i, step));
                }
                self.ai.panel.stick_to_bottom = false;
            }
            assistant::Hit::StreamingReasoningToggle => {
                self.ai.panel.streaming_reasoning_expanded =
                    !self.ai.panel.streaming_reasoning_expanded;
                self.ai.panel.thinking_scroll.end_drag();
            }
            assistant::Hit::ScrollToBottom => {
                self.ai.panel.stick_to_bottom = true;
                self.ai.panel.scroll = self.ai.layout.max_scroll();
            }
            assistant::Hit::NavigateMessage(i) => self.ai_scroll_to_message(i),
            assistant::Hit::PreviousQuestion => {
                if let Some(i) = self
                    .ai
                    .layout
                    .messages
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, m)| m.role == "user" && m.top < self.ai.panel.scroll - 4.0)
                    .map(|(i, _)| i)
                {
                    self.ai_scroll_to_message(i);
                } else {
                    self.ai_scroll_to_message(0);
                }
            }
            assistant::Hit::SearchToggle => self.ai_toggle_search(),
            assistant::Hit::MemoryToggle => {
                if self.ai.panel.standalone {
                    self.open_ai_memory_page();
                } else {
                    self.toggle_ai_memory_drawer();
                }
            }
            assistant::Hit::MemoryScope(scope) => self.set_ai_memory_scope_filter(scope),
            assistant::Hit::MemoryPin(idx) => self.toggle_pin_ai_memory(idx),
            assistant::Hit::MemoryEdit(idx) => self.start_edit_ai_memory(idx),
            assistant::Hit::MemoryDelete(idx) => self.delete_ai_memory(idx),
            assistant::Hit::MemoryEditInput => {
                self.focus = Focus::AiMemoryEdit;
                if let (Some(r), Some((_, field))) = (
                    self.ai.layout.rect_of(assistant::Hit::MemoryEditInput),
                    self.ai.panel.memory_editing.as_mut(),
                ) {
                    field.multiline_click(r, x, y);
                }
            }
            assistant::Hit::MemoryEditSave => self.save_edit_ai_memory(),
            assistant::Hit::MemoryEditCancel => self.cancel_ai_memory_edit(),
            assistant::Hit::MemoryOpenPage => self.open_ai_memory_page(),
            assistant::Hit::MemoryClose => {
                self.ai.panel.show_memory_drawer = false;
                self.cancel_ai_memory_edit();
            }
            assistant::Hit::ComposerPopupItem(idx) => self.apply_ai_composer_popup_item(idx),
            assistant::Hit::SearchClose => self.ai_close_search(),
            assistant::Hit::SearchNext => self.ai_search_next(1),
            assistant::Hit::SearchPrevious => self.ai_search_next(-1),
            assistant::Hit::SearchInput => {
                self.focus = Focus::AiMessageQuery;
                if let Some(r) = self.ai.layout.rect_of(hit) {
                    self.ai.panel.search_query.click(x - r.left - 32.0, false);
                }
            }
            assistant::Hit::AgentPicker => {
                if let Some(r) = self.ai.layout.rect_of(hit) {
                    self.ai_pick_agent(r);
                }
            }
            assistant::Hit::MountSession => {
                if let Some(r) = self.ai.layout.rect_of(hit) {
                    self.ai_pick_mount(r);
                }
            }
            assistant::Hit::ApproveMode => self.ai_set_apply_mode(false),
            assistant::Hit::AutomaticMode => self.ai_set_apply_mode(true),
            assistant::Hit::QuestionAnswerMode => self.ai_set_question_answer_mode(true),
            assistant::Hit::AgentMode => self.ai_set_question_answer_mode(false),
            assistant::Hit::VoiceVisibility => {
                self.ai_set_voice_enabled(!self.ai.panel.voice_enabled)
            }
            assistant::Hit::RenderHtml => {
                self.ai_toggle_rich_rendering(mochi_core::ai::rich_response::HTML_SETTING)
            }
            assistant::Hit::RenderImages => {
                self.ai_toggle_rich_rendering(mochi_core::ai::rich_response::IMAGES_SETTING)
            }
            assistant::Hit::VoiceInput => {
                self.focus = Focus::AiInput;
                if !self.ai.panel.voice_busy {
                    self.toggle_voice_input();
                }
            }
            assistant::Hit::VoiceCancel => self.cancel_voice_input(),
            assistant::Hit::DownloadVoiceModel => {
                if !self.ai.panel.voice_model_downloading {
                    self.download_voice_model();
                }
            }
            assistant::Hit::Conversations => {
                self.ai.panel.show_gear = false;
                self.ai.panel.show_memory_drawer = false;
                self.ai.panel.show_conversations = !self.ai.panel.show_conversations;
                if self.ai.panel.show_conversations {
                    self.ai.panel.conversations_scroll = 0.0;
                }
            }
            assistant::Hit::NewSession | assistant::Hit::PopoverNew => self.ai_new_session(),
            assistant::Hit::Clear => self.ai_ask_clear_session(),
            assistant::Hit::Settings => {
                self.ai.panel.show_conversations = false;
                self.ai.panel.show_memory_drawer = false;
                self.ai.panel.show_gear = !self.ai.panel.show_gear;
                if self.ai.panel.show_gear {
                    self.ai.panel.gear_menu_state = None;
                }
            }
            assistant::Hit::GearSettings | assistant::Hit::OpenSettings => {
                self.ai.panel.show_gear = false;
                self.open_settings("ai");
            }
            assistant::Hit::ProviderSettings => {
                let anchor = self
                    .ai
                    .layout
                    .rect_of(assistant::Hit::ProviderSettings)
                    .unwrap_or_else(|| self.renderer.viewport());
                self.open_chat_provider_settings(anchor);
            }
            assistant::Hit::AgentConfig => {
                self.state.view = WorkspaceView::AgentConfig;
                self.focus = Focus::Main;
                self.invalidate_main();
            }
            assistant::Hit::Float => self.toggle_ai_float(),
            assistant::Hit::Close => {
                if self.ai.float.take().is_some() {
                    self.invalidate_main();
                    return;
                }
                if self.state.view == WorkspaceView::MochiAi
                    && self.ai_current_surface() == ai_surfaces::Surface::Page
                {
                    self.state.view = WorkspaceView::Home;
                }
                self.state.ai_panel_open = false;
                if self.state.view == WorkspaceView::MochiAi {
                    self.ai_focus_surface(ai_surfaces::Surface::Page);
                }
                self.invalidate_main();
            }
            assistant::Hit::Input => {
                self.ai_clear_text_selection();
                self.focus = Focus::AiInput;
                if let Some(r) = self.ai.layout.rect_of(assistant::Hit::Input) {
                    self.ai.panel.input.multiline_select(r, x, y, shift_down());
                    self.update_ai_composer_popup();
                    self.drag = Some(Drag {
                        target: DragTarget::AiInputSelect,
                        grab_offset: 0.0,
                    });
                }
            }
            assistant::Hit::Send => {
                if self.ai.panel.voice_recording {
                    self.toggle_voice_input();
                } else if self.ai.panel.voice_busy {
                    // The pending voice send owns this submission until transcription finishes.
                } else if self.ai.panel.is_streaming() {
                    self.ai_cancel();
                } else {
                    self.ai_send(hwnd);
                }
            }
            assistant::Hit::Session(i) => {
                if let Some(id) = self.ai.panel.sorted_sessions().get(i).map(|s| s.id.clone()) {
                    let surface = self.ai_current_surface();
                    self.ai_open_session_on_surface(surface, &id);
                }
            }
            assistant::Hit::SessionDelete(i) => {
                if let Some(id) = self.ai.panel.sorted_sessions().get(i).map(|s| s.id.clone()) {
                    self.ai_ask_delete_session(&id);
                }
            }
            assistant::Hit::FollowUpQuestion(msg_idx, q_idx) => {
                self.ai_click_follow_up(msg_idx, q_idx);
            }
            assistant::Hit::StarterPrompt(idx) => {
                self.ai_click_starter_prompt(hwnd, idx);
            }
            assistant::Hit::StarterPromptRefresh => {
                self.ai_shuffle_starter_prompts();
            }
            assistant::Hit::ExternalLogRefresh | assistant::Hit::ExternalFooterRefresh => {
                self.refresh_external_agent_logs();
            }
            assistant::Hit::ExternalLogSettings
            | assistant::Hit::ExternalFooterSettings
            | assistant::Hit::ExternalEmptySettings => {
                self.open_external_agent_log_settings();
            }
            assistant::Hit::PopoverInside
            | assistant::Hit::Header
            | assistant::Hit::SessionTitle => {}
            assistant::Hit::Messages => {
                if self.focus == Focus::AiInput {
                    self.focus = Focus::Main;
                }
            }
        }
    }
}

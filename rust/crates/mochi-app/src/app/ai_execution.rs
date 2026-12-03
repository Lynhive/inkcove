//! 发送和取消 AI 请求，并接收、整理流式响应。
use super::*;

impl App {
    pub(super) fn sync_ai_action_permissions(&mut self) {
        let actions = self
            .settings
            .get("ai.actionPermissions")
            .map(|raw| mochi_core::ai::permission::ActionPermissions::from_setting(&raw))
            .unwrap_or_default();
        self.prefs.providers.actions = actions.clone();
        if let Some(permissions) = &self.ai.permissions {
            permissions.set_action_permissions(actions.clone());
        }
        if let Some(permissions) = self
            .ai_surfaces
            .inactive
            .as_ref()
            .and_then(|ai| ai.permissions.as_ref())
        {
            permissions.set_action_permissions(actions);
        }
    }

    pub(super) fn ai_generation_active(&self) -> bool {
        self.ai.run.is_some()
            || self.ai.panel.is_streaming()
            || self
                .ai_surfaces
                .inactive
                .as_ref()
                .is_some_and(|ai| ai.run.is_some() || ai.panel.is_streaming())
    }

    pub(super) fn ai_active_document(&self) -> Option<ActiveDocument> {
        let tab = self.shell.active()?;
        let path = tab.path()?.to_string_lossy().into_owned();
        Some(ActiveDocument {
            id: path.clone(),
            path,
            title: tab.title.clone(),
            // Base tabs do not have a text buffer; ask the tab abstraction so its
            // structural .mcb snapshot comparison participates in AI write gating.
            is_dirty: tab.dirty(),
        })
    }

    /// 把编辑器中的当前文档、未保存缓冲区与输入法组合状态写入 AI 宿主快照。
    /// AI 发送、脚本运行和插件（当前文档变化时）共用，保证原生工具看到的是同一份编辑器状态。
    pub(super) fn sync_ai_document_snapshot(&self) {
        let active_doc = self.ai_active_document();
        let Ok(mut snap) = self.ai.snapshot.lock() else {
            return;
        };
        snap.selected_knowledge_base = self.shell.tree_root();
        snap.active_document = active_doc;
        snap.active_text = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| b.text().to_owned());
        snap.composing_documents = self
            .shell
            .tabs()
            .iter()
            .filter(|tab| {
                tab.buffer()
                    .is_some_and(|buffer| buffer.composition().is_some())
            })
            .filter_map(|tab| tab.path().map(|path| path.to_string_lossy().into_owned()))
            .collect();
        snap.buffered_documents = self
            .shell
            .tabs()
            .iter()
            .filter_map(|tab| {
                let path = tab.path()?.to_string_lossy().into_owned();
                let buffer = tab.buffer()?;
                if !buffer.dirty()
                    || snap
                        .active_document
                        .as_ref()
                        .is_some_and(|active| active.path == path)
                {
                    return None;
                }
                Some(ai_runtime::BufferedDocument {
                    document: ActiveDocument {
                        id: path.clone(),
                        path,
                        title: tab.title.clone(),
                        is_dirty: buffer.dirty(),
                    },
                    text: buffer.text().to_owned(),
                })
            })
            .collect();
    }

    /// 发送：把输入追加为 user 消息、起后台线程跑 Agent。
    pub(super) fn ai_send(&mut self, hwnd: HWND) {
        self.ai_send_composer(hwnd, true);
    }

    pub(super) fn ai_send_transcription(&mut self, hwnd: HWND) {
        // Recognized speech is message content, even if it happens to be `/voice`.
        self.ai_send_composer(hwnd, false);
    }

    fn ai_send_composer(&mut self, hwnd: HWND, allow_voice_command: bool) {
        self.ai.panel.composer_popup.close();
        if self.ai.panel.external_read_only.is_some() {
            return;
        }
        if self.ai.panel.voice_recording {
            self.toggle_voice_input();
            return;
        }
        if self.ai.panel.voice_busy {
            return;
        }
        // `/voice` is a local composer command. Consume it before streaming or
        // provider guards, while leaving attachments and conversation history
        // untouched.
        if allow_voice_command
            && self.ai.panel.input.buffer.composition().is_none()
            && self.ai.panel.input.text().trim() == "/voice"
        {
            self.ai.panel.input.clear();
            self.toggle_voice_from_command();
            self.invalidate_main();
            return;
        }
        self.ai_clear_text_selection();
        if self.ai.panel.is_streaming() {
            return;
        }
        if self.ai_generation_active()
            || self.document_scripts.busy()
            || self.document_stream.session.is_some()
            || self.commands.review.is_some()
            || !self.commands.jobs.is_empty()
        {
            self.ai.panel.error = mochi_i18n::text("app.ai.execution.another_task_running").into();
            return;
        }
        let text = self.ai.panel.input.text().trim().to_owned();
        if text.is_empty()
            && self.ai.panel.pending_images.is_empty()
            && self.ai.panel.pending_files.is_empty()
            && self.ai.panel.pending_selections.is_empty()
        {
            return;
        }
        let Some(provider) = ai_runtime::load_provider(&self.settings) else {
            self.ai.panel.provider_missing = true;
            return;
        };
        // 插件可在发送前改写或取消消息（`ai.willSendMessage`）。
        let text = match self.plugin_filter_ai_message(text) {
            Ok(text) => text,
            Err(reason) => {
                self.ai.panel.error = reason;
                return;
            }
        };
        let mut images = match self.prepare_pending_images() {
            Ok(images) => images,
            Err(e) => {
                self.ai.panel.error = mochi_i18n::message(
                    "app.ai.execution.image_prepare_failed",
                    &[("error", e.to_string())],
                );
                return;
            }
        };
        let selection_prompt = Self::ai_selection_prompt(&self.ai.panel.pending_selections, &text);
        let request_text = selection_prompt.as_deref().unwrap_or(&text);
        let mut attachment = match mochi_core::ai::attachments::prepare(
            request_text,
            &self.ai.panel.pending_files,
            images.iter().map(String::len).sum(),
        ) {
            Ok(value) => value,
            Err(e) => {
                self.ai.panel.error = mochi_i18n::message(
                    "app.ai.execution.attachment_prepare_failed",
                    &[("error", e.to_string())],
                );
                return;
            }
        };
        if selection_prompt.is_some() {
            attachment.display = format!(
                "{}{}",
                if text.is_empty() {
                    mochi_i18n::text("app.ai.execution.selection_context_attached")
                } else {
                    &text
                },
                attachment
                    .display
                    .strip_prefix(request_text)
                    .unwrap_or_default()
            );
        }
        self.attach_auto_note_illustrations(&provider, &mut images, &mut attachment);
        if !self.allow_ai_request() {
            self.ai.panel.error = mochi_i18n::text("app.ai.execution.rate_limited").into();
            return;
        }
        if self.ai.panel.active.is_none() {
            self.ai_new_session();
        }
        let before = self.ai.panel.active.clone();
        let now = mochi_core::jstime::now_millis();
        {
            let Some(c) = self.ai.panel.active.as_mut() else {
                return;
            };
            let mut msg = AiStoredMessage::new("user", &attachment.display);
            Self::ai_attach_selection_contexts(&mut msg, &self.ai.panel.pending_selections);
            msg.set("id", serde_json::json!(format!("msg-{now}")));
            msg.set("timestamp", serde_json::json!(now));
            msg.set(
                "agentId",
                serde_json::json!(self.ai.panel.selected_agent_id),
            );
            if !self.ai.panel.pending_images.is_empty() {
                msg.set("images", serde_json::json!(self.ai.panel.pending_images));
            }
            c.messages.push(msg);
            c.updated_at = now;
        }
        self.ai.panel.error.clear();
        if !self.ai_persist_active() {
            self.ai.panel.active = before;
            return;
        }
        if let Some(session_id) = self
            .ai
            .panel
            .active
            .as_ref()
            .map(|session| session.id.clone())
        {
            self.record_home_activity(mochi_core::analytics::events::ActivityInput {
                kind: Some(mochi_core::analytics::events::ActivityEventType::AiMessage),
                session_id: Some(session_id),
                role: Some("user".into()),
                ..Default::default()
            });
        }
        self.plugin_emit(
            "ai.messageSent",
            serde_json::json!({
                "text": text,
                "sessionId": self.ai.panel.active.as_ref().map(|s| s.id.clone()),
            }),
        );
        self.ai.panel.input.clear();
        self.ai.panel.pending_images.clear();
        self.ai.panel.pending_files.clear();
        self.ai.panel.pending_selections.clear();
        self.ai.panel.files_scroll = 0.0;
        self.ai.panel.image_placeholders.clear();
        self.ai.panel.next_image_index = 1;

        // 发送可见的用户和助手消息、含工具调用的隐藏消息，以及对应的工具结果。
        let messages: Vec<AiMessage> = self
            .ai
            .panel
            .active
            .as_ref()
            .map(|c| {
                ai_runtime::messages_with_current_attachments(c, images, Some(attachment))
                    .expect("new user message exists")
            })
            .unwrap_or_default();

        // 宿主快照：当前库、当前文档
        {
            self.canvas_finish_editing();
            self.sync_ai_document_snapshot();
            if let Ok(mut snap) = self.ai.snapshot.lock() {
                snap.typography = crate::ui::editor_preferences::current();
                snap.edit_apply_mode = app_settings::descriptor("ai.editApplyMode")
                    .map(|d| self.app_settings.read(d).to_storage())
                    .unwrap_or_else(|| "approve".into());
                snap.session_id = self.ai.panel.active.as_ref().map(|c| c.id.clone());
                snap.selected_agent_id = self.ai.panel.selected_agent_id.clone();
            }
        }
        let (Some(ws), Some(host)) = (self.shell.workspace(), self.ai.host.clone()) else {
            return;
        };
        let question_answer_mode = app_settings::descriptor("ai.mode").is_some_and(|descriptor| {
            matches!(
                self.app_settings.read(descriptor),
                mochi_core::app_settings::SettingValue::Text(value) if value == "qa"
            )
        });
        self.ai.pending_memory =
            if !question_answer_mode && crate::memory_runtime::enabled(&self.settings) {
                self.ai
                    .panel
                    .active
                    .as_ref()
                    .map(|c| crate::memory_runtime::Exchange {
                        root: ws.root.clone(),
                        session_id: c.id.clone(),
                        user_text: text.clone(),
                        provider: provider.clone(),
                    })
            } else {
                None
            };
        let hwnd_raw = hwnd.0 as isize;
        let run_wake = Arc::new(ai_runtime::RunWake::default());
        let handle = ai_runtime::spawn_run_coalesced(
            &ws.root,
            provider,
            messages,
            host,
            Arc::clone(&self.settings),
            Arc::clone(&ws.index),
            Arc::clone(&ws.git),
            Arc::clone(&run_wake),
            // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
            move || unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    platform::WM_APP_AI_EVENT,
                    WPARAM(0),
                    LPARAM(0),
                );
            },
        );
        self.ai.run = Some(handle);
        self.ai.run_wake = Some(run_wake);
        self.ai.stream_frame_dirty = false;
        self.ai.stream_frame_timer_armed = false;
        self.ai.last_stream_paint_at = None;
        let now = mochi_core::jstime::now_millis();
        self.ai.panel.streaming = Some(assistant::Streaming {
            status: mochi_i18n::text("app.ai.execution.thinking").into(),
            started_at_ms: now,
            last_event_at_ms: now,
            ..Default::default()
        });
        self.ai.panel.thinking_scroll.end_drag();
        self.ai.animation_timer_armed = false;
        self.ai.panel.stick_to_bottom = true;
        // 工作线程发出 ModelStart 之前，界面会先绘制一次。此处立即设置
        // 标记，避免较长的已有会话在追加新消息时短暂显示
        // 旧的滚动位置。
        self.ai.panel.scroll = f32::MAX;
    }

    pub(super) fn ai_cancel(&mut self) {
        // 会话切换也会调用此方法；没有本侧生成时保留另一侧拥有的文档预览。
        if self.ai.run.is_some() || self.ai.panel.is_streaming() {
            self.document_stream.session = None;
        }
        self.ai.pending_memory = None;
        self.ai.run_wake = None;
        self.ai.stream_frame_dirty = false;
        self.ai.stream_frame_timer_armed = false;
        let had_run = if let Some(run) = self.ai.run.take() {
            run.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            true
        } else {
            false
        };
        if had_run {
            self.ai.panel.error = mochi_i18n::text("app.ai.execution.generation_cancelled").into();
        }
        // 流式执行中断时，仍将已接收的内容保存为回复。
        self.ai_finish_streaming(None);
        if self.ai.panel.stick_to_bottom {
            self.ai.panel.scroll = f32::MAX;
        }
    }

    /// 结束流式：把累积内容落成 assistant 消息（`content` 给定时用它覆盖）。
    pub(super) fn ai_finish_streaming(&mut self, final_content: Option<String>) {
        let run_outcome = final_content.is_none().then_some("interrupted");
        self.ai_finish_streaming_with_outcome(final_content, run_outcome);
    }

    pub(super) fn ai_finish_streaming_with_outcome(
        &mut self,
        final_content: Option<String>,
        run_outcome: Option<&str>,
    ) {
        let Some(mut st) = self.ai.panel.streaming.take() else {
            return;
        };
        self.ai.panel.thinking_scroll.end_drag();
        let interrupted = final_content.is_none();
        let content = final_content.unwrap_or(st.content);
        if !st.reasoning.trim().is_empty() {
            st.trace
                .push(mochi_core::ai::agent_runner::AgentTraceStep::Thinking {
                    text: st.reasoning,
                    duration_ms: None,
                });
        }
        if content.trim().is_empty() && st.trace.is_empty() && run_outcome.is_none() {
            return;
        }
        let now = mochi_core::jstime::now_millis();
        if let Some(c) = self.ai.panel.active.as_mut() {
            let mut msg = AiStoredMessage::new("assistant", &content);
            msg.set("id", serde_json::json!(format!("msg-{now}")));
            msg.set("timestamp", serde_json::json!(now));
            if !st.trace.is_empty() {
                msg.set("trace", serde_json::to_value(&st.trace).unwrap_or_default());
            }
            if !st.model.is_empty() {
                msg.set("model", serde_json::json!(st.model));
            }
            if interrupted {
                msg.set("interrupted", serde_json::json!(true));
            }
            if let Some(outcome) = run_outcome {
                msg.set("runOutcome", serde_json::json!(outcome));
            }
            c.messages.push(msg);
            c.updated_at = now;
        }
        self.ai_persist_active();
    }

    /// 运行线程投来的事件。一次消息可能积压多条，全部取完。
    /// 返回 `true` 表示需要立即重绘；返回 `false` 表示纯流式增量已并入缓冲，等待 16ms 帧合并定时器刷新。
    pub fn take_ai_events(&mut self) -> bool {
        let mut redraw_now = false;
        let mut any_deferred = false;
        self.ai_for_each_surface(|app| match app.take_ai_surface_events() {
            AiDrainOutcome::Immediate => redraw_now = true,
            AiDrainOutcome::Deferred => any_deferred = true,
            AiDrainOutcome::Idle => {}
        });
        redraw_now || !any_deferred
    }

    fn take_ai_surface_events(&mut self) -> AiDrainOutcome {
        const STREAM_FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_millis(16);
        self.collect_memory_jobs();
        self.collect_follow_up_jobs();
        self.collect_title_jobs();
        let urgent_wake = self.ai.run_wake.as_ref().is_none_or(|wake| wake.urgent());
        if let Some(wake) = self.ai.run_wake.as_ref() {
            wake.begin_drain();
        }
        let mut done: Option<RunEvent> = None;
        let mut settings_changed = false;
        let mut schedule_changed = false;
        let mut saw_any_event = false;
        let mut saw_non_delta = false;
        {
            let Some(run) = self.ai.run.as_ref() else {
                return AiDrainOutcome::Idle;
            };
            while let Ok(ev) = run.rx.try_recv() {
                saw_any_event = true;
                match ev {
                    RunEvent::Done { .. } | RunEvent::Failed(_) => {
                        saw_non_delta = true;
                        done = Some(ev);
                        break;
                    }
                    other => {
                        let Some(st) = self.ai.panel.streaming.as_mut() else {
                            continue;
                        };
                        st.last_event_at_ms = mochi_core::jstime::now_millis();
                        match other {
                            RunEvent::Reasoning(d) => st.append_reasoning(&d),
                            RunEvent::Content(d) => st.append_content(&d),
                            other => {
                                saw_non_delta = true;
                                match other {
                                    RunEvent::Skills(skills) => {
                                        self.ai.panel.loaded_skills = skills
                                    }
                                    RunEvent::Runtime {
                                        agent_id,
                                        agent_name,
                                        skills,
                                        model,
                                    } => {
                                        self.ai.panel.selected_agent_id = agent_id;
                                        self.ai.panel.agent_name = agent_name;
                                        self.ai.panel.loaded_skills = skills;
                                        st.model = model.clone();
                                        if let Some(exchange) = self.ai.pending_memory.as_mut() {
                                            exchange.provider.model = model;
                                        }
                                    }
                                    RunEvent::Status(s) => st.status = s,
                                    RunEvent::ModelStart => {
                                        st.status =
                                            mochi_i18n::text("app.ai.execution.thinking").into();
                                        st.clear_reasoning();
                                        st.content.clear();
                                    }
                                    RunEvent::Tool { name, ok, summary } => {
                                        schedule_changed |=
                                            ok == Some(true) && name.starts_with("agenda_");
                                        if ok.is_none() {
                                            st.reasoning_active = false;
                                            st.content.clear();
                                            st.status = mochi_i18n::message(
                                                "app.ai.execution.running_tool",
                                                &[(
                                                    "tool",
                                                    name.replace("mcp__", "MCP: ")
                                                        .replace("__", " / "),
                                                )],
                                            );
                                        }
                                        settings_changed |= ok == Some(true)
                                            && matches!(
                                                name.as_str(),
                                                "settings_update" | "settings_reset"
                                            );
                                        match st
                                            .tools
                                            .iter_mut()
                                            .rev()
                                            .find(|(n, o, _)| *n == name && o.is_none())
                                        {
                                            Some(slot) if ok.is_some() => {
                                                slot.1 = ok;
                                                if summary.is_some() {
                                                    slot.2 = summary;
                                                }
                                            }
                                            _ => st.tools.push((name, ok, summary)),
                                        }
                                    }
                                    RunEvent::Trace(step) => {
                                        match &step {
                                            mochi_core::ai::agent_runner::AgentTraceStep::Plan {
                                                steps,
                                                ..
                                            } => {
                                                st.plan = assistant::plan_lines(steps);
                                                st.trace.retain(|step| {
                                                    !matches!(
                                                        step,
                                                        mochi_core::ai::agent_runner::AgentTraceStep::Plan { .. }
                                                    )
                                                });
                                            }
                                            mochi_core::ai::agent_runner::AgentTraceStep::Thinking {
                                                ..
                                            } => st.clear_reasoning(),
                                            _ => {}
                                        }
                                        st.trace.push(step);
                                    }
                                    RunEvent::Reasoning(_)
                                    | RunEvent::Content(_)
                                    | RunEvent::Done { .. }
                                    | RunEvent::Failed(_) => unreachable!(),
                                }
                            }
                        }
                    }
                }
            }
        }
        if schedule_changed {
            self.reload_schedule();
        }
        if settings_changed {
            self.load_chrome_settings();
            self.shell.apply_git_settings();
            self.prefs.providers.loaded = false;
            self.editor_ai.invalidate();
            self.memory_cancel_if_disabled();
        }
        if let Some(ev) = done {
            self.ai.run = None;
            self.ai.run_wake = None;
            self.ai.stream_frame_dirty = false;
            self.ai.stream_frame_timer_armed = false;
            match ev {
                RunEvent::Done {
                    content,
                    transcript,
                    trace,
                    finish_reason,
                    usage,
                    usage_source,
                } => {
                    self.plugin_emit(
                        "ai.responseCompleted",
                        serde_json::json!({
                            "text": content,
                            "sessionId": self.ai.panel.active.as_ref().map(|s| s.id.clone()),
                            "finishReason": finish_reason,
                        }),
                    );
                    let extraction_text = (finish_reason != "error").then(|| content.clone());
                    self.publish_notification(
                        crate::ui::notifications::Category::Assistant,
                        if finish_reason == "error" {
                            mochi_i18n::text("app.ai.execution.response_failed_title")
                        } else {
                            mochi_i18n::text("app.ai.execution.response_complete_title")
                        },
                        if finish_reason == "error" {
                            &content
                        } else {
                            mochi_i18n::text("app.ai.execution.response_complete_detail")
                        },
                    );
                    if finish_reason == "error" {
                        self.ai.panel.error = content.clone();
                    }
                    let pending_edits = pending_edits_from_transcript(&transcript);
                    // 工具往返存成隐藏消息，续聊时模型才看得到自己干过什么
                    let hidden: Vec<AiStoredMessage> = transcript
                        .iter()
                        .filter(|m| {
                            m.role == "tool"
                                || (m.role == "assistant"
                                    && m.tool_calls
                                        .as_ref()
                                        .map(|t| !t.is_empty())
                                        .unwrap_or(false))
                        })
                        .map(|m| {
                            let mut s = AiStoredMessage::new(
                                &m.role,
                                m.content.as_deref().unwrap_or_default(),
                            );
                            s.set("hidden", serde_json::json!(true));
                            if let Some(calls) = &m.tool_calls {
                                s.set("tool_calls", serde_json::json!(calls));
                            }
                            if let Some(name) = &m.name {
                                s.set("name", serde_json::json!(name));
                            }
                            if let Some(id) = &m.tool_call_id {
                                s.set("tool_call_id", serde_json::json!(id));
                            }
                            s
                        })
                        .collect();
                    if let Some(c) = self.ai.panel.active.as_mut() {
                        c.messages.extend(hidden);
                    }
                    let summary = assistant::trace_summary(&trace);
                    if !summary.is_empty() {
                        if let Some(c) = self.ai.panel.active.as_mut() {
                            let mut s = AiStoredMessage::new("assistant", &summary);
                            s.set("hidden", serde_json::json!(true));
                            s.set("kind", serde_json::json!("trace"));
                            c.messages.push(s);
                        }
                    }
                    if let Some(st) = self.ai.panel.streaming.as_mut() {
                        st.trace = trace.clone();
                        st.clear_reasoning();
                    }
                    let reply_index = self
                        .ai
                        .panel
                        .active
                        .as_ref()
                        .map_or(0, |c| c.messages.len());
                    self.ai_finish_streaming_with_outcome(
                        Some(content.clone()),
                        (finish_reason == "error").then_some("failed"),
                    );
                    if let Some(message) = self
                        .ai
                        .panel
                        .active
                        .as_mut()
                        .and_then(|c| c.messages.get_mut(reply_index))
                    {
                        if message.role() == "assistant" && !message.is_hidden() {
                            message.set("usage", usage);
                            message.set("usageSource", serde_json::json!(usage_source));
                            self.ai_persist_active();
                        }
                    }
                    self.ai_auto_attach_run(&transcript, reply_index);
                    if finish_reason != "error" {
                        self.start_title_job(reply_index);
                        self.start_follow_up_job(reply_index, content);
                    }
                    // 每项局部编辑都按独立 pendingEdit 持久化并保留自己的审批状态；
                    // UI 会把同一轮相邻的审批卡片聚合显示。
                    let had_pending_edits = !pending_edits.is_empty();
                    let now = mochi_core::jstime::now_millis();
                    if let Some(c) = self.ai.panel.active.as_mut() {
                        let approval_group_id = format!("range-approval-group-{now}");
                        for (index, mut edit) in pending_edits.iter().cloned().enumerate() {
                            if let Some(fields) = edit.as_object_mut() {
                                fields.insert(
                                    "approvalGroupId".into(),
                                    serde_json::json!(approval_group_id.clone()),
                                );
                            }
                            let summary = edit["summary"].as_str().unwrap_or(mochi_i18n::text(
                                "app.ai.execution.local_edit_suggestion",
                            ));
                            let summary = mochi_i18n::message(
                                "app.ai.execution.suggested_edit",
                                &[("summary", summary.to_owned())],
                            );
                            let mut message = AiStoredMessage::new("assistant", &summary);
                            message.set(
                                "id",
                                serde_json::json!(format!("msg-{now}-pending-{index}")),
                            );
                            message.set("timestamp", serde_json::json!(now + index as i64));
                            message.set("pendingEdit", edit);
                            c.messages.push(message);
                        }
                    }
                    if had_pending_edits {
                        self.ai_persist_active();
                    }
                    self.ai_append_pending_cards(&transcript);
                    self.ai_append_temporary_document_cards(&transcript);
                    if let Some(content) = extraction_text {
                        self.start_memory_job(content);
                    } else {
                        self.ai.pending_memory = None;
                    }
                }
                RunEvent::Failed(err) => {
                    self.document_stream.session = None;
                    self.publish_notification(
                        crate::ui::notifications::Category::Assistant,
                        mochi_i18n::text("app.ai.execution.request_failed_title"),
                        &err,
                    );
                    self.ai.pending_memory = None;
                    self.ai.panel.error = err;
                    self.ai_finish_streaming_with_outcome(None, Some("failed"));
                }
                _ => {}
            }
        }
        if self.ai.panel.stick_to_bottom {
            self.ai.panel.scroll = f32::MAX; // 绘制前会夹到 max_scroll
        }
        if !saw_any_event {
            return AiDrainOutcome::Idle;
        }
        let now = std::time::Instant::now();
        let due_for_frame = self
            .ai
            .last_stream_paint_at
            .is_none_or(|last| now.saturating_duration_since(last) >= STREAM_FRAME_INTERVAL);
        if saw_non_delta || urgent_wake || due_for_frame {
            self.ai.stream_frame_dirty = false;
            self.ai.last_stream_paint_at = Some(now);
            AiDrainOutcome::Immediate
        } else {
            self.ai.stream_frame_dirty = true;
            AiDrainOutcome::Deferred
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AiDrainOutcome {
    Idle,
    Deferred,
    Immediate,
}

#[cfg(test)]
#[path = "thinking_phase_tests.rs"]
mod thinking_phase_tests;

#[cfg(test)]
mod dual_surface_tests {
    use super::super::ai_surfaces::Surface;
    use super::*;

    #[test]
    fn background_ai_events_update_both_controllers_without_switching_surface() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        let mut senders = Vec::new();
        for (surface, content) in [
            (Surface::Page, "page reply"),
            (Surface::Companion, "companion reply"),
        ] {
            app.ai_activate_surface(surface);
            let (tx, rx) = channel();
            app.ai.run = Some(RunHandle {
                rx,
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
            app.ai.panel.streaming = Some(assistant::Streaming::default());
            tx.send(RunEvent::Content(content.into())).unwrap();
            senders.push(tx);
        }
        app.ai_focus_surface(Surface::Page);
        app.focus = Focus::Main;
        app.take_ai_events();
        assert_eq!(app.ai_current_surface(), Surface::Page);
        assert_eq!(app.focus, Focus::Main);
        assert_eq!(
            app.ai.panel.streaming.as_ref().unwrap().content,
            "page reply"
        );
        app.ai_activate_surface(Surface::Companion);
        assert_eq!(
            app.ai.panel.streaming.as_ref().unwrap().content,
            "companion reply"
        );
    }

    #[test]
    fn second_ai_surface_keeps_its_draft_while_first_is_generating() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.ai_activate_surface(Surface::Page);
        app.ai.panel.streaming = Some(assistant::Streaming::default());
        app.ai_activate_surface(Surface::Companion);
        app.ai.panel.input.set_text("companion draft");
        app.ai_send(HWND::default());
        assert_eq!(app.ai.panel.input.text(), "companion draft");
        assert!(app.ai.panel.error.contains("另一个 AI 任务"));
        assert!(app.ai.run.is_none());
        assert!(app.ai.panel.active.is_none());
    }

    #[test]
    fn exact_voice_command_is_local_and_preserves_history_and_attachments() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.ai.panel.active = Some(mochi_core::ai::session::AiConversation {
            messages: vec![mochi_core::ai::session::AiStoredMessage::new(
                "assistant",
                "existing reply",
            )],
            ..Default::default()
        });
        app.ai.panel.pending_files = vec![std::path::PathBuf::from("keep.md")];
        app.ai.panel.pending_images = vec!["pending-image".into()];
        app.ai
            .panel
            .pending_selections
            .push(serde_json::json!({"path":"notes/keep.md","text":"selection"}));
        app.ai.panel.streaming = Some(assistant::Streaming::default());
        app.ai.panel.input.set_text(" \n/voice \t ");

        app.ai_send(HWND::default());

        assert!(app.ai.panel.input.text().is_empty());
        assert_eq!(
            app.ai.panel.pending_files,
            vec![std::path::PathBuf::from("keep.md")]
        );
        assert_eq!(app.ai.panel.pending_images, vec!["pending-image"]);
        assert_eq!(
            app.ai.panel.pending_selections,
            vec![serde_json::json!({"path":"notes/keep.md","text":"selection"})]
        );
        let conversation = app.ai.panel.active.as_ref().unwrap();
        assert_eq!(conversation.messages.len(), 1);
        assert_eq!(conversation.messages[0].content(), "existing reply");
        assert!(app.ai.panel.is_streaming());
        assert!(!app.ai.panel.voice_recording);
        assert!(app
            .ai
            .panel
            .voice_status
            .contains("请先在助手设置中启用语音输入"));

        // Similar prefixes and commands with arguments remain ordinary drafts.
        let status = app.ai.panel.voice_status.clone();
        app.ai.panel.input.set_text("/voice please");
        app.ai_send(HWND::default());
        assert_eq!(app.ai.panel.input.text(), "/voice please");
        assert_eq!(app.ai.panel.voice_status, status);
    }

    #[test]
    fn voice_command_waits_for_ime_composition_to_commit() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.ai.panel.input.set_text("/voice");
        app.ai.panel.input.buffer.set_composition("正在输入", 4);

        app.ai_send(HWND::default());

        assert_eq!(app.ai.panel.input.text(), "/voice");
        assert!(app.ai.panel.input.buffer.composition().is_some());
        assert!(app.ai.panel.voice_status.is_empty());
        assert!(!app.ai.panel.voice_recording);
    }

    #[test]
    fn f8_targets_keyboard_surface_and_yields_during_ime_or_other_focus() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.ai_focus_surface(Surface::Page);
        app.focus = Focus::AiInput;
        app.ai.panel.input.buffer.set_composition("正在输入", 4);

        assert!(!app.should_suppress_voice_key_repeat());
        assert!(!app.on_key_down(HWND::default(), 0x77, false, false, false));
        assert!(app.ai.panel.input.buffer.composition().is_some());
        assert!(app.ai.panel.voice_status.is_empty());

        app.ai.panel.input.buffer.cancel_composition();
        assert!(app.should_suppress_voice_key_repeat());
        // Simulate pointer routing through the other controller while the Page
        // composer still owns keyboard focus.
        app.ai_activate_surface(Surface::Companion);
        assert!(app.on_key_down(HWND::default(), 0x77, false, false, false));
        assert_eq!(app.ai_current_surface(), Surface::Companion);
        app.ai_activate_surface(Surface::Page);
        assert!(app
            .ai
            .panel
            .voice_status
            .contains("请先在助手设置中启用语音输入"));
        assert!(!app.ai.panel.voice_recording);

        app.ai_activate_surface(Surface::Companion);
        assert!(!app.on_key_down(HWND::default(), 0x77, true, false, false));
        app.focus = Focus::Main;
        assert!(!app.on_key_down(HWND::default(), 0x77, false, false, false));
        app.ai_activate_surface(Surface::Page);
        assert!(!app.ai.panel.voice_recording);
    }

    #[test]
    fn shared_action_permissions_update_both_ai_controllers() {
        use mochi_core::ai::permission::{ActionPermissions, AiPermissionService, AiToolAction};
        let fixture = crate::test_support::SettingsFixture::new();
        let service = fixture.service();
        let mut app = App::with_settings(service.clone()).unwrap();
        for surface in [Surface::Page, Surface::Companion] {
            app.ai_activate_surface(surface);
            app.ai.permissions = Some(Arc::new(AiPermissionService::new(
                service.file_path().parent().unwrap(),
            )));
        }
        let mut actions = ActionPermissions::default();
        actions.set(AiToolAction::WriteFile, false);
        service.set("ai.actionPermissions", &actions.to_setting());
        app.sync_ai_action_permissions();
        for surface in [Surface::Page, Surface::Companion] {
            app.ai_activate_surface(surface);
            assert!(!app
                .ai
                .permissions
                .as_ref()
                .unwrap()
                .is_action_allowed(AiToolAction::WriteFile));
        }
    }

    #[test]
    fn cancelling_an_idle_surface_preserves_the_other_running_controller() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.ai_activate_surface(Surface::Page);
        let (tx, rx) = channel();
        let _ = tx;
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        app.ai.run = Some(RunHandle {
            rx,
            cancel: cancel.clone(),
        });
        app.ai.panel.streaming = Some(assistant::Streaming::default());
        app.ai_activate_surface(Surface::Companion);
        app.ai_cancel();
        assert!(!cancel.load(std::sync::atomic::Ordering::Relaxed));
        app.ai_activate_surface(Surface::Page);
        assert!(app.ai.run.is_some());
        assert!(app.ai.panel.is_streaming());
    }
}

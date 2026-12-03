//! 追问生成、任务收集、点击填入与交互弹窗。
use super::*;
use mochi_core::ai::{
    agent_config::{AgentConfigService, GENERAL_ASSISTANT_ID},
    compute_response_revision, get_message_follow_up,
    session::AiSessionService,
    set_message_follow_up, starter_prompts, FollowUpFrequency, FollowUpState, FollowUpStatus,
    FollowUpSuggestion,
};

impl App {
    pub(super) fn cancel_follow_up_jobs(&mut self) {
        for job in &self.ai.follow_up_jobs {
            job.cancel();
        }
        self.ai.follow_up_jobs.clear();
    }

    pub(super) fn collect_follow_up_jobs(&mut self) {
        if self.ai.panel.follow_up_frequency == FollowUpFrequency::Never {
            self.cancel_follow_up_jobs();
            return;
        }
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            self.ai.follow_up_jobs.clear();
            return;
        };
        let session_svc = AiSessionService::new(&root);
        let mut dirty = false;

        self.ai.follow_up_jobs.retain(|job| {
            if let Some(res) = job.finish() {
                let target = res.target;
                let state = match res.outcome {
                    Ok(questions) if (3..=5).contains(&questions.len()) => {
                        FollowUpState::new_ready(&target.revision, questions)
                    }
                    Ok(_) => FollowUpState::new_skipped(&target.revision),
                    Err(_) => FollowUpState::new_failed(&target.revision),
                };

                // 优先检查当前激活会话
                let mut saved = false;
                if let Some(active) = self.ai.panel.active.as_mut() {
                    if active.id == target.session_id {
                        if let Some(msg) = active
                            .messages
                            .iter_mut()
                            .find(|m| m.id() == Some(&target.message_id) && m.role() == "assistant")
                        {
                            let current_rev =
                                compute_response_revision(&target.message_id, msg.content());
                            if current_rev == target.revision {
                                set_message_follow_up(msg, state.clone());
                                saved = true;
                                dirty = true;
                            }
                        }
                    }
                }

                // 若非当前激活会话，落入目标已保存文件（前提是目标消息未被删除且版本仍一致）
                if !saved {
                    if let Some(mut conv) = session_svc.load_session(&target.session_id) {
                        if let Some(msg) = conv
                            .messages
                            .iter_mut()
                            .find(|m| m.id() == Some(&target.message_id) && m.role() == "assistant")
                        {
                            let current_rev =
                                compute_response_revision(&target.message_id, msg.content());
                            if current_rev == target.revision {
                                set_message_follow_up(msg, state);
                                let _ = session_svc.save_session(&conv);
                            }
                        }
                    }
                }

                false
            } else {
                true
            }
        });

        if dirty {
            self.ai_persist_active();
            self.invalidate_main();
        }
    }

    pub(super) fn start_follow_up_job(&mut self, reply_index: usize, content: String) {
        if self.ai.panel.follow_up_frequency == FollowUpFrequency::Never {
            return;
        }
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let (active_id, msg_id, revision, session_messages) = {
            let Some(active) = self.ai.panel.active.as_mut() else {
                return;
            };
            let Some(message) = active.messages.get_mut(reply_index) else {
                return;
            };
            if message.role() != "assistant" || message.is_hidden() {
                return;
            }
            if message
                .get("interrupted")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                return;
            }
            let Some(msg_id) = message.id().map(str::to_owned) else {
                return;
            };
            let revision = compute_response_revision(&msg_id, &content);

            // 幂等检查：同一个版本最多发起一次生成尝试
            if let Some(existing) = get_message_follow_up(message) {
                if existing.response_revision == revision {
                    return;
                }
            }
            if self.ai.follow_up_jobs.iter().any(|j| {
                j.target.session_id == active.id
                    && j.target.message_id == msg_id
                    && j.target.revision == revision
            }) {
                return;
            }

            // 认领：写入 generating 状态
            set_message_follow_up(message, FollowUpState::new_generating(&revision));
            (
                active.id.clone(),
                msg_id,
                revision,
                active.messages[..reply_index].to_vec(),
            )
        };
        self.ai_persist_active();

        let agent_svc = AgentConfigService::new(&root);
        let agent_id = self
            .ai
            .panel
            .selected_agent_id
            .as_deref()
            .unwrap_or(GENERAL_ASSISTANT_ID);
        let agent = agent_svc.find_agent(Some(agent_id));
        let frequency = agent
            .as_ref()
            .map(|a| a.follow_up_frequency)
            .unwrap_or(self.ai.panel.follow_up_frequency);
        if frequency == FollowUpFrequency::Never {
            return;
        }

        // 提取本轮用户问题与历史上下文
        let current_user_text = session_messages
            .iter()
            .rev()
            .find(|m| m.role() == "user" && !m.is_hidden())
            .map(|m| m.content().to_owned())
            .unwrap_or_default();

        let Some(req) = mochi_core::ai::follow_up::build_follow_up_request(
            frequency,
            agent.as_ref(),
            &session_messages,
            &current_user_text,
            &content,
        ) else {
            return;
        };

        // 读取当前 Provider
        let Some(provider) = ai_runtime::load_provider(&self.settings) else {
            return;
        };
        let hwnd_raw = self.hwnd_raw;
        let target = crate::follow_up_runtime::FollowUpTarget {
            session_id: active_id,
            message_id: msg_id,
            revision,
        };

        let job = crate::follow_up_runtime::spawn(
            target,
            provider,
            &self.settings,
            &root,
            req,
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
        self.ai.follow_up_jobs.push(job);
    }

    pub(super) fn ai_shuffle_starter_prompts(&mut self) {
        if self.ai.panel.external_read_only.is_some() {
            return;
        }
        self.ai.panel.refresh_starter_prompts();
        self.ai.panel.scroll = 0.0;
        self.invalidate_main();
    }

    pub(super) fn ai_click_starter_prompt(&mut self, hwnd: HWND, idx: usize) {
        if self.ai.panel.external_read_only.is_some()
            || self.ai.panel.is_streaming()
            || self.ai.run.is_some()
        {
            return;
        }
        let Some(prompt) = self
            .ai
            .panel
            .starter_prompts
            .get(idx)
            .and_then(|id| starter_prompts::find(id))
        else {
            return;
        };
        let provider_ready = ai_runtime::load_provider(&self.settings).is_some();
        self.ai.panel.provider_missing = !provider_ready;
        if !provider_ready {
            self.ai_reply_with_preset(prompt);
            return;
        }

        let question = prompt.question().to_owned();
        let current_draft = self.ai.panel.input.text();
        let trimmed_draft = current_draft.trim();
        let trimmed_q = question.trim();
        if trimmed_draft.is_empty() || trimmed_draft == trimmed_q {
            self.ai.panel.input.set_text(&question);
            self.focus = Focus::AiInput;
            self.ai_send(hwnd);
            self.invalidate_main();
        } else {
            let session_id = self
                .ai
                .panel
                .active
                .as_ref()
                .map(|c| c.id.clone())
                .unwrap_or_default();
            self.overlays.dialog = Some(Dialog {
                title: mochi_i18n::text("app.ai.follow_up.replace_draft_title").into(),
                description: String::new(),
                field: None,
                fields: Vec::new(),
                active_field: 0,
                error: String::new(),
                note: None,
                buttons: vec![
                    DialogButton {
                        label: mochi_i18n::text("app.common.cancel").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::Dismiss,
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.ai.follow_up.replace_draft").into(),
                        kind: ButtonKind::Primary,
                        action: DialogAction::ReplaceAiDraft {
                            session_id,
                            text: question,
                        },
                    },
                ],
                dismiss: DialogAction::Dismiss,
                hover: None,
            });
            self.focus = Focus::Dialog;
            self.invalidate_main();
        }
    }

    fn ai_reply_with_preset(&mut self, prompt: &'static starter_prompts::StarterPrompt) {
        self.ai_clear_text_selection();
        self.ai.panel.error.clear();
        if self.ai.panel.active.is_none() {
            self.ai_new_session();
        }
        let now = mochi_core::jstime::now_millis();
        if self.ai.panel.active.is_none() {
            self.ai.panel.active = Some(AiConversation {
                id: ai_session::new_conversation_id(),
                title: mochi_i18n::text("app.ai.conversations.new_session").into(),
                created_at: now,
                updated_at: now,
                messages: Vec::new(),
            });
        }

        let question = prompt.question().to_owned();
        let answer = format!(
            "{}{}",
            prompt.answer(),
            mochi_i18n::text("ui.assistant.starter.offline_footer")
        );
        let default_title = mochi_i18n::text("app.ai.conversations.new_session");

        let mut excluded: Vec<String> = vec![prompt.id.clone()];
        if let Some(conv) = self.ai.panel.active.as_ref() {
            for message in &conv.messages {
                if let Some(id) = message
                    .get("metadata")
                    .and_then(|meta| meta.get("presetPromptId"))
                    .and_then(|value| value.as_str())
                {
                    excluded.push(id.to_owned());
                }
            }
        }
        let next_suggestions: Vec<FollowUpSuggestion> =
            starter_prompts::sample_random_ids(starter_prompts::DEFAULT_COUNT, &excluded)
                .into_iter()
                .filter_map(|id| starter_prompts::find(&id))
                .map(|item| FollowUpSuggestion {
                    id: starter_prompts::preset_follow_up_id(&item.id),
                    text: item.question().to_owned(),
                })
                .collect();

        if let Some(conv) = self.ai.panel.active.as_mut() {
            let mut user_msg = AiStoredMessage::new("user", &question);
            user_msg.set("id", serde_json::json!(format!("msg-{now}-u")));
            user_msg.set("timestamp", serde_json::json!(now));
            conv.messages.push(user_msg);

            let reply_id = format!("msg-{}-a", now.saturating_add(1));
            let mut reply_msg = AiStoredMessage::new("assistant", &answer);
            reply_msg.set("id", serde_json::json!(reply_id.clone()));
            reply_msg.set("timestamp", serde_json::json!(now.saturating_add(1)));
            reply_msg.set(
                "metadata",
                serde_json::json!({
                    "presetPromptId": prompt.id,
                    "offlinePreset": true,
                }),
            );
            if !next_suggestions.is_empty() {
                let revision = compute_response_revision(&reply_id, &answer);
                set_message_follow_up(
                    &mut reply_msg,
                    FollowUpState {
                        schema_version: 1,
                        response_revision: revision,
                        status: FollowUpStatus::Ready,
                        suggestions: next_suggestions,
                    },
                );
            }
            conv.messages.push(reply_msg);
            conv.updated_at = now.saturating_add(1);
            if conv.title.trim().is_empty() || conv.title == default_title {
                conv.title = mochi_core::text_util::truncate_with_ellipsis(&question, 24, "…");
            }
        }

        self.ai.panel.stick_to_bottom = true;
        self.ai_persist_active();
        self.invalidate_main();
    }

    pub(super) fn ai_click_follow_up(&mut self, msg_idx: usize, q_idx: usize) {
        if self.ai.panel.is_streaming() || self.ai.run.is_some() {
            return;
        }
        let Some(active) = self.ai.panel.active.as_ref() else {
            return;
        };
        let records = active
            .messages
            .iter()
            .filter(|m| mochi_core::ai::locator::visible(m))
            .collect::<Vec<_>>();
        let Some(record) = records.get(msg_idx) else {
            return;
        };
        let Some(state) = get_message_follow_up(record) else {
            return;
        };
        if state.status != FollowUpStatus::Ready {
            return;
        }
        let Some(sug) = state.suggestions.get(q_idx) else {
            return;
        };
        if let Some(preset_id) = starter_prompts::parse_preset_follow_up_id(&sug.id) {
            if ai_runtime::load_provider(&self.settings).is_none() {
                self.ai.panel.provider_missing = true;
                if let Some(preset) = starter_prompts::find(preset_id) {
                    self.ai_reply_with_preset(preset);
                    return;
                }
            }
        }
        let question = sug.text.clone();

        let current_draft = self.ai.panel.input.text();
        let trimmed_draft = current_draft.trim();
        let trimmed_q = question.trim();

        if trimmed_draft.is_empty() {
            self.ai.panel.input.set_text(&question);
            self.focus = Focus::AiInput;
            self.invalidate_main();
        } else if trimmed_draft == trimmed_q {
            self.focus = Focus::AiInput;
            self.invalidate_main();
        } else {
            // 已有其他非空草稿：弹出确认弹窗
            self.overlays.dialog = Some(Dialog {
                title: mochi_i18n::text("app.ai.follow_up.replace_draft_title").into(),
                description: String::new(),
                field: None,
                fields: Vec::new(),
                active_field: 0,
                error: String::new(),
                note: None,
                buttons: vec![
                    DialogButton {
                        label: mochi_i18n::text("app.common.cancel").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::Dismiss,
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.ai.follow_up.replace_draft").into(),
                        kind: ButtonKind::Primary,
                        action: DialogAction::ReplaceAiDraft {
                            session_id: active.id.clone(),
                            text: question,
                        },
                    },
                ],
                dismiss: DialogAction::Dismiss,
                hover: None,
            });
            self.focus = Focus::Dialog;
            self.invalidate_main();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_follow_up_rules_test() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.setup_ai(HWND::default(), &root);

            let mut conv = mochi_core::ai::AiConversation::default();
            conv.id = "conv-1".into();
            let mut msg = mochi_core::ai::AiStoredMessage::new("assistant", "这是回答");
            msg.set("id", serde_json::json!("msg-1"));
            let revision = compute_response_revision("msg-1", "这是回答");
            let state = FollowUpState::new_ready(
                &revision,
                vec![
                    "第一步操作".into(),
                    "第二步操作".into(),
                    "第三步操作".into(),
                ],
            );
            set_message_follow_up(&mut msg, state);
            conv.messages.push(msg);
            app.ai.panel.active = Some(conv);

            // 规则 1：输入框为空时，填入完整问题并聚焦
            app.ai.panel.input.set_text("");
            app.ai_click_follow_up(0, 0);
            assert_eq!(app.ai.panel.input.text(), "第一步操作");
            assert_eq!(app.focus, Focus::AiInput);
            assert!(app.overlays.dialog.is_none());

            // 规则 2：输入框已有相同问题，不重复写入，只聚焦
            app.ai_click_follow_up(0, 0);
            assert_eq!(app.ai.panel.input.text(), "第一步操作");
            assert_eq!(app.focus, Focus::AiInput);
            assert!(app.overlays.dialog.is_none());

            // 规则 3：输入框已有其他非空草稿，显示确认弹窗
            app.ai.panel.input.set_text("用户自己的草稿");
            app.ai_click_follow_up(0, 1);
            // 原草稿在确认前不得修改
            assert_eq!(app.ai.panel.input.text(), "用户自己的草稿");
            assert!(app.overlays.dialog.is_some());
            let replace_action = {
                let d = app.overlays.dialog.as_ref().unwrap();
                assert_eq!(d.title, "替换当前输入内容？");
                assert_eq!(d.buttons[0].label, "取消");
                assert_eq!(d.buttons[1].label, "替换");
                d.buttons[1].action.clone()
            };

            // 取消后原草稿保持不变
            app.close_dialog();
            assert_eq!(app.ai.panel.input.text(), "用户自己的草稿");

            // 确认替换后草稿更新
            if let DialogAction::ReplaceAiDraft { session_id, text } = &replace_action {
                assert_eq!(session_id, "conv-1");
                assert_eq!(text, "第二步操作");
                app.ai.panel.input.set_text(text);
                app.focus = Focus::AiInput;
            }
            assert_eq!(app.ai.panel.input.text(), "第二步操作");
        }
    }

    #[test]
    fn starter_prompt_offline_click_replies_with_preset_and_chains_follow_ups() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.setup_ai(HWND::default(), &root);

            assert!(app.ai.panel.provider_missing);
            assert_eq!(
                app.ai.panel.starter_prompts.len(),
                starter_prompts::DEFAULT_COUNT
            );

            // 每次新建会话与点击“换一批”都会重新随机抽样（且避开上一批）
            let initial_ids = app.ai.panel.starter_prompts.clone();
            app.ai_shuffle_starter_prompts();
            let shuffled_ids = app.ai.panel.starter_prompts.clone();
            assert_eq!(shuffled_ids.len(), starter_prompts::DEFAULT_COUNT);
            assert_ne!(initial_ids, shuffled_ids);

            let first_prompt = starter_prompts::find(&shuffled_ids[0]).unwrap();
            app.ai_click_starter_prompt(HWND::default(), 0);

            let conv = app.ai.panel.active.as_ref().expect("应自动创建会话");
            assert_eq!(conv.messages.len(), 2);
            assert_eq!(conv.messages[0].role(), "user");
            assert_eq!(conv.messages[0].content(), first_prompt.question());
            assert_eq!(conv.messages[1].role(), "assistant");
            assert!(conv.messages[1].content().contains(first_prompt.answer()));
            assert!(conv.messages[1]
                .content()
                .contains(mochi_i18n::text("ui.assistant.starter.offline_footer")));
            assert_ne!(
                conv.title,
                mochi_i18n::text("app.ai.conversations.new_session")
            );

            let follow_up = get_message_follow_up(&conv.messages[1])
                .expect("离线预设回答后应附带下一批随机预设追问");
            assert_eq!(follow_up.status, FollowUpStatus::Ready);
            assert_eq!(follow_up.suggestions.len(), starter_prompts::DEFAULT_COUNT);
            let next_preset_id =
                starter_prompts::parse_preset_follow_up_id(&follow_up.suggestions[0].id)
                    .expect("追问 ID 应带有 preset: 前缀")
                    .to_owned();
            let next_prompt = starter_prompts::find(&next_preset_id).unwrap();

            // 离线状态下继续点预设追问，直接追加对应预设回答
            app.ai_click_follow_up(1, 0);
            let conv = app.ai.panel.active.as_ref().unwrap();
            assert_eq!(conv.messages.len(), 4);
            assert_eq!(conv.messages[2].role(), "user");
            assert_eq!(conv.messages[2].content(), next_prompt.question());
            assert_eq!(conv.messages[3].role(), "assistant");
            assert!(conv.messages[3].content().contains(next_prompt.answer()));
        }
    }

    #[test]
    fn opening_or_clearing_session_reloads_random_starter_prompts() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.setup_ai(HWND::default(), &root);

            let batch_a = app.ai.panel.starter_prompts.clone();
            app.ai_new_session();
            let batch_b = app.ai.panel.starter_prompts.clone();
            assert_ne!(batch_a, batch_b, "新建对话应重新随机加载预设问题");

            let first_id = app.ai.panel.active.as_ref().unwrap().id.clone();
            app.ai_new_session();
            let batch_c = app.ai.panel.starter_prompts.clone();
            assert_ne!(batch_b, batch_c);

            app.ai_open_session(&first_id);
            let batch_d = app.ai.panel.starter_prompts.clone();
            assert_ne!(batch_c, batch_d, "打开空白会话应重新随机加载预设问题");

            app.ai_clear_session();
            let batch_e = app.ai.panel.starter_prompts.clone();
            assert_ne!(batch_d, batch_e, "清空会话后应重新随机加载预设问题");
        }
    }
}

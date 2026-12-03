//! 定义 AI 会话列表支持的固定、重命名、项目归类和删除等操作。
use super::*;

#[cfg(test)]
#[path = "ai_folder_prompt_tests.rs"]
mod folder_prompt_tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SessionAction {
    Pin,
    Rename,
    Projects,
    NewProject,
    Project(Option<String>),
    Colors,
    Color(Option<String>),
    Delete,
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::ai::agent_runner::AgentTraceStep;

    #[test]
    fn session_metadata_and_order_survive_reopen() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.ai_new_session();
            let id = app.ai.panel.active.as_ref().unwrap().id.clone();
            app.ai_session_action(&id, SessionAction::Pin);
            app.ai_session_action(&id, SessionAction::Color(Some("#3C5A78".into())));
            app.ai_session_action(&id, SessionAction::Rename);
            app.overlays
                .dialog
                .as_mut()
                .unwrap()
                .field
                .as_mut()
                .unwrap()
                .set_text("重新命名的讨论");
            app.ai_submit_session_name(&id, false);
            app.ai_session_action(&id, SessionAction::NewProject);
            app.overlays
                .dialog
                .as_mut()
                .unwrap()
                .field
                .as_mut()
                .unwrap()
                .set_text("知识整理");
            app.ai_submit_session_name(&id, true);
            app.ai_persist_active();
            let svc = AiSessionService::new(&root);
            let index = svc.load_index();
            assert!(index.sessions[0].pinned);
            assert_eq!(index.sessions[0].color.as_deref(), Some("#3C5A78"));
            assert_eq!(
                index.sessions[0].project_id.as_deref(),
                Some(index.projects[0].id.as_str())
            );
            assert_eq!(svc.load_session(&id).unwrap().title, "重新命名的讨论");
        }
    }

    #[test]
    fn file_approval_status_updates_the_original_conversation() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.ai_new_session();
            let original_id = app.ai.panel.active.as_ref().unwrap().id.clone();
            for field in ["pendingEdit", "pendingFileOperation"] {
                let mut message = AiStoredMessage::new("assistant", "修改建议");
                message.set(
                    field,
                    serde_json::json!({"inboxId":"original-proposal", "status":"pending"}),
                );
                app.ai.panel.active.as_mut().unwrap().messages.push(message);
            }
            let mut batch = AiStoredMessage::new("assistant", "批量修改建议");
            batch.set(
                "pendingFileOperations",
                serde_json::json!([
                    {"inboxId":"original-proposal", "status":"pending"},
                    {"inboxId":"other-proposal", "status":"pending"}
                ]),
            );
            app.ai.panel.active.as_mut().unwrap().messages.push(batch);
            app.ai_persist_active();
            app.ai_new_session();
            let current = app.ai.panel.active.as_ref().unwrap().clone();
            app.ai_set_pending_edit_status("original-proposal", "rejected", None);
            assert_eq!(app.ai.panel.active.as_ref().unwrap(), &current);
            let saved = AiSessionService::new(&root)
                .load_session(&original_id)
                .unwrap();
            assert_eq!(
                saved.messages[0].get("pendingEdit").unwrap()["status"],
                "rejected"
            );
            assert_eq!(
                saved.messages[1].get("pendingFileOperation").unwrap()["status"],
                "rejected"
            );
            assert_eq!(
                saved.messages[2].get("pendingFileOperations").unwrap()[0]["status"],
                "rejected"
            );
            assert_eq!(
                saved.messages[2].get("pendingFileOperations").unwrap()[1]["status"],
                "pending"
            );
        }
    }

    #[test]
    fn batch_block_cards_persist_and_update_after_switch_and_restart() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let original_id;
        let entry_ids;
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.ai_new_session();
            original_id = app.ai.panel.active.as_ref().unwrap().id.clone();

            let inbox = AgentInboxService::new(&root);
            let mut cards = Vec::new();
            let mut block_edits = Vec::new();
            for (index, block_id) in [
                "block_00000000-0000-4000-8000-000000000001",
                "block_00000000-0000-4000-8000-000000000002",
            ]
            .into_iter()
            .enumerate()
            {
                let edit = serde_json::json!({
                    "path": "note.md",
                    "blockId": block_id,
                    "originalHash": format!("hash-{index}"),
                    "oldText": format!("旧块 {index}"),
                    "newText": format!("新块 {index}"),
                    "summary": format!("逐块修改 {index}")
                });
                let operation = serde_json::json!({
                    "id": format!("block-op-{index}"),
                    "kind": "block-edit",
                    "path": "note.md",
                    "title": format!("块修改 {index}"),
                    "summary": format!("逐块修改 {index}"),
                    "status": "pending",
                    "blockEdit": edit,
                    "blockId": block_id,
                    "originalHash": format!("hash-{index}"),
                    "oldText": format!("旧块 {index}"),
                    "newText": format!("新块 {index}")
                });
                let entry = inbox.add(operation, None, Some("AI 助手")).unwrap();
                let mut card = entry.to_value()["operation"].clone();
                card["inboxId"] = serde_json::json!(entry.id());
                cards.push(card);
                block_edits.push(cards.last().unwrap()["blockEdit"].clone());
            }
            entry_ids = inbox
                .list_pending()
                .into_iter()
                .map(|entry| entry.id().to_owned())
                .collect::<Vec<_>>();
            assert_eq!(entry_ids.len(), 2);

            let transcript = vec![AiMessage::tool_result(
                "batch-call",
                "document_block_propose_edit",
                &serde_json::json!({
                    "ok": true,
                    "data": {
                        "status": "pending",
                        "count": 2,
                        "pendingBlockEdits": block_edits,
                        "pendingFileOperations": cards
                    }
                })
                .to_string(),
            )];
            assert_eq!(app.ai_append_pending_cards(&transcript), 2);
            assert_eq!(
                app.ai
                    .panel
                    .active
                    .as_ref()
                    .unwrap()
                    .messages
                    .iter()
                    .filter(|message| message.get("pendingFileOperation").is_some())
                    .count(),
                2
            );
            app.ai_persist_active();

            // 模拟先打开另一个对话，再从全局收件箱处理项目。
            // 只处理当前选中的条目。
            app.ai_new_session();
            let current_id = app.ai.panel.active.as_ref().unwrap().id.clone();
            inbox.resolve(&entry_ids[0], "rejected", None).unwrap();
            app.ai_set_pending_edit_status(&entry_ids[0], "rejected", None);
            assert_eq!(
                app.ai.panel.active.as_ref().unwrap().id,
                current_id,
                "status changes must not switch the active conversation"
            );
            assert!(app.ai.panel.active.as_ref().unwrap().messages.is_empty());

            let saved = AiSessionService::new(&root)
                .load_session(&original_id)
                .unwrap();
            let saved_cards = saved
                .messages
                .iter()
                .filter_map(|message| message.get("pendingFileOperation"))
                .collect::<Vec<_>>();
            assert_eq!(saved_cards.len(), 2);
            assert_eq!(
                saved_cards
                    .iter()
                    .find(|card| card["inboxId"].as_str() == Some(entry_ids[0].as_str()))
                    .unwrap()["status"],
                "rejected"
            );
            assert_eq!(
                saved_cards
                    .iter()
                    .find(|card| card["inboxId"].as_str() == Some(entry_ids[1].as_str()))
                    .unwrap()["status"],
                "pending"
            );
            assert_eq!(inbox.list_pending().len(), 1);
        }

        // 新建的 App 和会话服务也必须读取到相同的卡片状态。
        {
            let mut restarted = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            restarted.shell.open_workspace(&root, || {}).unwrap();
            restarted.ai_open_session(&original_id);
            let cards = restarted
                .ai
                .panel
                .active
                .as_ref()
                .unwrap()
                .messages
                .iter()
                .filter_map(|message| message.get("pendingFileOperation"))
                .collect::<Vec<_>>();
            assert_eq!(cards.len(), 2);
            assert_eq!(
                cards
                    .iter()
                    .find(|card| card["inboxId"].as_str() == Some(entry_ids[0].as_str()))
                    .unwrap()["status"],
                "rejected"
            );
            assert_eq!(
                cards
                    .iter()
                    .find(|card| card["inboxId"].as_str() == Some(entry_ids[1].as_str()))
                    .unwrap()["status"],
                "pending"
            );
        }
    }

    #[test]
    fn runtime_keeps_ordered_trace_and_only_final_round_content() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.ai_new_session();
            let (tx, rx) = channel();
            app.ai.run = Some(RunHandle {
                rx,
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
            app.ai.panel.streaming = Some(assistant::Streaming::default());
            let thinking = AgentTraceStep::Thinking {
                text: "先读取已附加的文档".into(),
                duration_ms: Some(1250),
            };
            let tool = AgentTraceStep::Tool {
                name: "file_read".into(),
                summary: Some("读入 24 行".into()),
                ok: true,
                duration_ms: 35,
                result_preview: None,
            };
            tx.send(RunEvent::Runtime {
                agent_id: None,
                agent_name: "通用助手".into(),
                skills: vec![],
                model: "test-model".into(),
            })
            .unwrap();
            tx.send(RunEvent::ModelStart).unwrap();
            tx.send(RunEvent::Reasoning("先读取已附加的文档".into()))
                .unwrap();
            tx.send(RunEvent::Content("中间过程".into())).unwrap();
            tx.send(RunEvent::Trace(thinking.clone())).unwrap();
            tx.send(RunEvent::Tool {
                name: "file_read".into(),
                ok: None,
                summary: None,
            })
            .unwrap();
            tx.send(RunEvent::Trace(tool.clone())).unwrap();
            app.take_ai_events();
            let st = app.ai.panel.streaming.as_ref().unwrap();
            assert_eq!(st.trace, vec![thinking.clone(), tool.clone()]);
            assert!(st.reasoning.is_empty());
            assert!(st.content.is_empty());
            tx.send(RunEvent::ModelStart).unwrap();
            tx.send(RunEvent::Content("最终回答".into())).unwrap();
            tx.send(RunEvent::Done {
                content: "最终回答".into(),
                transcript: vec![],
                trace: vec![thinking, tool],
                finish_reason: "stop".into(),
                usage: serde_json::json!({"totalTokens": 450}),
                usage_source: "provider".into(),
            })
            .unwrap();
            app.take_ai_events();
            let saved = AiSessionService::new(&root)
                .load_session(&app.ai.panel.active.as_ref().unwrap().id)
                .unwrap();
            let answer = saved.messages.last().unwrap();
            assert_eq!(answer.content(), "最终回答");
            assert_eq!(answer.get("trace").unwrap().as_array().unwrap().len(), 2);
            assert_eq!(answer.get("model").unwrap(), "test-model");
            assert_eq!(answer.get("usage").unwrap()["totalTokens"], 450);
            app.ai.panel.streaming = Some(assistant::Streaming {
                reasoning: "尚未完成的思考".into(),
                content: "部分回答".into(),
                ..Default::default()
            });
            app.ai_cancel();
            let partial = app
                .ai
                .panel
                .active
                .as_ref()
                .unwrap()
                .messages
                .last()
                .unwrap();
            assert_eq!(partial.get("interrupted").unwrap(), true);
            assert_eq!(partial.content(), "部分回答");
            assert_eq!(partial.get("trace").unwrap()[0]["text"], "尚未完成的思考");
            let before = app.ai.panel.active.as_ref().unwrap().messages.clone();
            let (tx, rx) = channel();
            app.ai.run = Some(RunHandle {
                rx,
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
            app.ai.panel.streaming = Some(assistant::Streaming::default());
            tx.send(RunEvent::Done {
                content: String::new(),
                transcript: vec![],
                trace: vec![],
                finish_reason: "stop".into(),
                usage: serde_json::json!({"totalTokens": 12}),
                usage_source: "provider".into(),
            })
            .unwrap();
            app.take_ai_events();
            assert_eq!(
                app.ai.panel.active.as_ref().unwrap().messages,
                before,
                "an empty reply must not replace usage on the previous answer"
            );
        }
    }

    #[test]
    fn empty_interrupted_and_failed_turns_persist_status_without_losing_partial_text() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.ai_new_session();

            app.ai.panel.streaming = Some(assistant::Streaming::default());
            app.ai_cancel();
            let session_id = app.ai.panel.active.as_ref().unwrap().id.clone();
            let saved = AiSessionService::new(&root)
                .load_session(&session_id)
                .unwrap();
            let interrupted = saved.messages.last().unwrap();
            assert_eq!(interrupted.role(), "assistant");
            assert_eq!(interrupted.content(), "");
            assert_eq!(interrupted.get("runOutcome").unwrap(), "interrupted");
            assert_eq!(interrupted.get("interrupted").unwrap(), true);

            let (tx, rx) = channel();
            app.ai.run = Some(RunHandle {
                rx,
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
            app.ai.panel.streaming = Some(assistant::Streaming::default());
            tx.send(RunEvent::Failed("request failed".into())).unwrap();
            app.take_ai_events();
            let saved = AiSessionService::new(&root)
                .load_session(&session_id)
                .unwrap();
            let failed_empty = saved.messages.last().unwrap();
            assert_eq!(failed_empty.role(), "assistant");
            assert_eq!(failed_empty.content(), "");
            assert_eq!(failed_empty.get("runOutcome").unwrap(), "failed");
            assert!(app.ai.panel.error.contains("request failed"));

            let (tx, rx) = channel();
            app.ai.run = Some(RunHandle {
                rx,
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
            app.ai.panel.streaming = Some(assistant::Streaming::default());
            tx.send(RunEvent::Content("partial reply".into())).unwrap();
            tx.send(RunEvent::Failed("tool transport failed".into()))
                .unwrap();
            app.take_ai_events();
            let saved = AiSessionService::new(&root)
                .load_session(&session_id)
                .unwrap();
            let failed_partial = saved.messages.last().unwrap();
            assert_eq!(failed_partial.role(), "assistant");
            assert_eq!(failed_partial.content(), "partial reply");
            assert_eq!(failed_partial.get("runOutcome").unwrap(), "failed");
            assert!(failed_partial.get("trace").is_none());

            let (tx, rx) = channel();
            app.ai.run = Some(RunHandle {
                rx,
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
            app.ai.panel.streaming = Some(assistant::Streaming::default());
            tx.send(RunEvent::Done {
                content: String::new(),
                transcript: vec![],
                trace: vec![],
                finish_reason: "error".into(),
                usage: serde_json::json!({}),
                usage_source: "provider".into(),
            })
            .unwrap();
            app.take_ai_events();
            let saved = AiSessionService::new(&root)
                .load_session(&session_id)
                .unwrap();
            let failed_empty = saved.messages.last().unwrap();
            assert_eq!(failed_empty.role(), "assistant");
            assert_eq!(failed_empty.content(), "");
            assert_eq!(failed_empty.get("runOutcome").unwrap(), "failed");
        }
    }

    #[test]
    fn assistant_title_and_session_rows_offer_real_path_and_mochi_link() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.state.ai_panel_open = true;
            app.state.right_panel = RightPanel::Assistant;
            app.ai_new_session();
            let session_id = app.ai.panel.active.as_ref().unwrap().id.clone();
            let path = AiSessionService::new(&root)
                .base_path()
                .join("sessions")
                .join(format!("{session_id}.json"));
            assert!(path.is_file());
            let _snapshot = app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            let title = app.ai.layout.rect_of(assistant::Hit::SessionTitle).unwrap();
            app.on_right_click(
                (title.left + title.right) / 2.0,
                (title.top + title.bottom) / 2.0,
            );
            let menu = app.overlays.menu.as_ref().unwrap();
            assert!(menu.items.iter().any(|item| {
                item.label == "复制会话路径" && item.action == MenuAction::CopyPath(path.clone())
            }));
            assert!(menu.items.iter().any(|item| {
                matches!(&item.action, MenuAction::CopyObjectLink(url) if url.starts_with("inkcove://ai-session?"))
            }));

            app.overlays.menu = None;
            app.ai.panel.show_conversations = true;
            app.paint(HWND::default()).unwrap();
            let row = app.ai.layout.rect_of(assistant::Hit::Session(0)).unwrap();
            app.on_right_click((row.left + row.right) / 2.0, (row.top + row.bottom) / 2.0);
            assert!(app
                .overlays
                .menu
                .as_ref()
                .unwrap()
                .items
                .iter()
                .any(|item| { item.action == MenuAction::CopyPath(path.clone()) }));
        }
    }
}

impl App {
    pub(super) fn ai_session_context(&mut self, x: f32, y: f32) -> bool {
        let assistant_visible = (self.state.ai_panel_open
            && self.state.right_panel == RightPanel::Assistant)
            || self.state.view == WorkspaceView::MochiAi
            || self.ai.float.is_some();
        if assistant_visible {
            let session_id = match self.ai.layout.hit(x, y) {
                Some(assistant::Hit::SessionTitle) => self
                    .ai
                    .panel
                    .active
                    .as_ref()
                    .map(|session| session.id.clone()),
                Some(assistant::Hit::Session(index) | assistant::Hit::SessionDelete(index)) => self
                    .ai
                    .panel
                    .sorted_sessions()
                    .get(index)
                    .map(|session| session.id.clone()),
                _ => None,
            };
            if let Some(id) = session_id {
                if self.ai.panel.external_read_only.is_some() {
                    return self.external_session_context_menu(Some(&id), x, y);
                }
                self.ai_session_menu(&id, x, y);
                return true;
            }
        }
        if self.state.view != WorkspaceView::MochiAi {
            return false;
        }
        {
            let ws = &self.ai_page_controller().workspace_side;
            if ws.list.contains(x, y) || ws.entries.iter().any(|(r, _)| r.contains(x, y)) {
                self.ai_focus_surface(ai_surfaces::Surface::Page);
            }
        }
        if self.ai.panel.external_read_only.is_some() {
            let sid = self
                .ai
                .workspace_side
                .rows
                .iter()
                .find(|(r, _)| self.ai.workspace_side.list.contains(x, y) && r.contains(x, y))
                .map(|(_, m)| m.id.clone());
            if sid.is_some() {
                return self.external_session_context_menu(sid.as_deref(), x, y);
            }
            return false;
        }
        if matches!(
            self.ai.workspace_side.hit(x, y),
            Some(ai_workspace::Hit::View(_))
        ) {
            self.ai_project_menu(None, x, y);
            return true;
        }
        if let Some((_, heading)) = self
            .ai
            .workspace_side
            .groups
            .iter()
            .find(|(rect, heading)| {
                heading.project && self.ai.workspace_side.list.contains(x, y) && rect.contains(x, y)
            })
        {
            let project_id = heading.id.strip_prefix("project:").map(str::to_owned);
            self.ai_project_menu(project_id.as_deref(), x, y);
            return true;
        }
        let Some(id) = self
            .ai
            .workspace_side
            .rows
            .iter()
            .find(|(r, _)| self.ai.workspace_side.list.contains(x, y) && r.contains(x, y))
            .map(|(_, m)| m.id.clone())
        else {
            return false;
        };
        self.ai_session_menu(&id, x, y);
        true
    }

    pub(super) fn ai_project_menu(&mut self, project_id: Option<&str>, x: f32, y: f32) {
        let mut items = vec![MenuItem::new(
            mochi_i18n::text("app.ai.folder_prompts.global"),
            MenuAction::AiPrompt(None),
        )
        .icon(Icon::PENCIL)];
        if let Some(project_id) = project_id.filter(|id| {
            self.ai
                .workspace
                .projects
                .iter()
                .any(|project| project.id == *id)
        }) {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.ai.folder_prompts.folder"),
                    MenuAction::AiPrompt(Some(project_id.to_owned())),
                )
                .icon(Icon::PENCIL),
            );
        }
        self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
    }

    pub(super) fn ai_edit_prompt(&mut self, project_id: Option<&str>) {
        let prompt = if let Some(project_id) = project_id {
            let Some(project) = self.ai_session_service().and_then(|service| {
                service
                    .load_index()
                    .projects
                    .into_iter()
                    .find(|project| project.id == project_id)
            }) else {
                return;
            };
            project.system_prompt
        } else {
            let _ = self.settings.reload();
            self.settings
                .get(ai_runtime::GLOBAL_SYSTEM_PROMPT_KEY)
                .unwrap_or_default()
        };
        let title = mochi_i18n::text(if project_id.is_some() {
            "app.ai.folder_prompts.folder"
        } else {
            "app.ai.folder_prompts.global"
        });
        self.ai_session_dialog(
            title,
            "",
            Some(TextField::new("").multiline().with_text(&prompt)),
            mochi_i18n::text("app.common.save"),
            DialogAction::SaveAiPrompt(project_id.map(str::to_owned)),
            false,
        );
    }

    pub(super) fn ai_submit_prompt(&mut self, project_id: Option<&str>) {
        let Some(prompt) = self
            .overlays
            .dialog
            .as_ref()
            .and_then(|dialog| dialog.field.as_ref())
            .map(|field| field.text().to_owned())
        else {
            return;
        };
        let result = (|| -> anyhow::Result<()> {
            if let Some(project_id) = project_id {
                let service = self.ai_session_service().ok_or_else(|| {
                    anyhow::anyhow!(mochi_i18n::text("app.ai.sessions.workspace_closed"))
                })?;
                let mut index = service.load_index();
                let project = index
                    .projects
                    .iter_mut()
                    .find(|project| project.id == project_id)
                    .ok_or_else(|| {
                        anyhow::anyhow!(mochi_i18n::text("app.ai.folder_prompts.folder_missing"))
                    })?;
                project.system_prompt = prompt;
                project.updated_at = Self::now_ms();
                service.save_index(&index)?;
                self.ai_apply_session_index(index);
            } else {
                let previous = self.settings.get(ai_runtime::GLOBAL_SYSTEM_PROMPT_KEY);
                self.settings
                    .set(ai_runtime::GLOBAL_SYSTEM_PROMPT_KEY, &prompt);
                if let Err(error) = self.settings.flush() {
                    if let Some(previous) = previous {
                        self.settings
                            .set(ai_runtime::GLOBAL_SYSTEM_PROMPT_KEY, &previous);
                    } else {
                        self.settings.remove(ai_runtime::GLOBAL_SYSTEM_PROMPT_KEY);
                    }
                    return Err(error);
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => self.close_dialog(),
            Err(error) => {
                if let Some(dialog) = self.overlays.dialog.as_mut() {
                    dialog.error = error.to_string();
                }
            }
        }
    }

    fn ai_session_menu(&mut self, id: &str, x: f32, y: f32) {
        let Some(meta) = self.ai.panel.sessions.iter().find(|m| m.id == id) else {
            return;
        };
        let item =
            |label: &str, action| MenuItem::new(label, MenuAction::AiSession(id.into(), action));
        let mut items = vec![
            item(
                if meta.pinned {
                    mochi_i18n::text("app.ai.sessions.unpin")
                } else {
                    mochi_i18n::text("app.ai.sessions.pin")
                },
                SessionAction::Pin,
            )
            .icon(Icon::PIN),
            item(
                mochi_i18n::text("app.ai.sessions.rename"),
                SessionAction::Rename,
            )
            .icon(Icon::PENCIL),
            item(
                mochi_i18n::text("app.ai.sessions.move_to_project"),
                SessionAction::Projects,
            )
            .icon(Icon::FOLDER),
            item(
                mochi_i18n::text("app.ai.sessions.mark_color"),
                SessionAction::Colors,
            )
            .icon(Icon::PALETTE),
        ];
        if let Some(path) = self.ai_session_file_path(id) {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.ai.sessions.copy_path"),
                    MenuAction::CopyPath(path),
                )
                .icon(Icon::COPY)
                .separated(),
            );
        }
        // 链接构造统一放在核心对象引用模块中，
        // 让会话链接与对象选择器共用校验和编码逻辑。
        if let Some(url) =
            mochi_core::object_reference::build_ai_session_reference(&meta.id, Some(&meta.title))
        {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.ai.sessions.copy_link"),
                    MenuAction::CopyObjectLink(url),
                )
                .icon(Icon::LINK2)
                .separated(),
            );
        }
        items.push(
            item(
                mochi_i18n::text("app.ai.sessions.delete"),
                SessionAction::Delete,
            )
            .icon(Icon::TRASH2)
            .danger()
            .separated(),
        );
        self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
    }

    fn ai_session_file_path(&self, id: &str) -> Option<PathBuf> {
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return None;
        }
        let service = self.ai_session_service()?;
        let path = service
            .base_path()
            .join("sessions")
            .join(format!("{id}.json"));
        path.is_file().then_some(path)
    }

    pub(super) fn ai_session_action(&mut self, id: &str, action: SessionAction) {
        if self.ai.panel.external_read_only.is_some() || self.ai.panel.is_streaming() {
            return;
        }
        let Some(svc) = self.ai_session_service() else {
            return;
        };
        let mut index = svc.load_index();
        let Some(position) = index.sessions.iter().position(|m| m.id == id) else {
            return;
        };
        let meta = &index.sessions[position];
        let item =
            |label: String, action| MenuItem::new(label, MenuAction::AiSession(id.into(), action));
        match action {
            SessionAction::Rename => {
                let mut field = TextField::localized("app.ai.sessions.name_placeholder");
                field.set_text(&meta.title);
                field.buffer.select_all();
                self.ai_session_dialog(
                    mochi_i18n::text("app.ai.sessions.rename_title"),
                    &meta.title,
                    Some(field),
                    mochi_i18n::text("app.common.save"),
                    DialogAction::RenameAiSession(id.into()),
                    false,
                );
                return;
            }
            SessionAction::Delete => {
                self.ai_ask_delete_session(id);
                return;
            }
            SessionAction::Projects => {
                let mut items = vec![item(
                    mochi_i18n::text("app.ai.sessions.new_project_and_move").into(),
                    SessionAction::NewProject,
                )];
                items.extend(index.projects.iter().map(|project| {
                    item(
                        project.name.clone(),
                        SessionAction::Project(Some(project.id.clone())),
                    )
                    .checked(meta.project_id.as_deref() == Some(&project.id))
                }));
                if meta.project_id.is_some() {
                    items.push(
                        item(
                            mochi_i18n::text("app.ai.sessions.remove_from_project").into(),
                            SessionAction::Project(None),
                        )
                        .separated(),
                    );
                }
                self.open_menu_submenu(items);
                return;
            }
            SessionAction::NewProject => {
                self.ai_session_dialog(
                    mochi_i18n::text("app.ai.sessions.new_project_title"),
                    mochi_i18n::text("app.ai.sessions.new_project_description"),
                    Some(TextField::localized(
                        "app.ai.sessions.project_name_placeholder",
                    )),
                    mochi_i18n::text("app.common.create"),
                    DialogAction::NewAiSessionProject(id.into()),
                    false,
                );
                return;
            }
            SessionAction::Colors => {
                let current = meta.color.as_deref().and_then(crate::ui::styles::color);
                let items = Self::color_picker_items(
                    super::color_picker::ColorChoices::Accent,
                    current,
                    item(
                        mochi_i18n::text("app.ai.sessions.clear_color").into(),
                        SessionAction::Color(None),
                    ),
                    MenuAction::AiSession(id.into(), SessionAction::Color(None)),
                );
                self.open_color_menu_submenu(items, current);
                return;
            }
            SessionAction::Pin => index.sessions[position].pinned = !meta.pinned,
            SessionAction::Color(color) => {
                if let Some(c) = color.as_deref().and_then(crate::ui::styles::color) {
                    self.record_custom_color(c);
                }
                index.sessions[position].color = color;
            }
            SessionAction::Project(project) => {
                if project
                    .as_ref()
                    .is_some_and(|id| !index.projects.iter().any(|p| &p.id == id))
                {
                    return;
                }
                index.sessions[position].project_id = project;
            }
        }
        match svc.save_index(&index) {
            Ok(()) => {
                self.ai_apply_session_index(index);
            }
            Err(error) => {
                self.ai.panel.error = mochi_i18n::message(
                    "app.ai.sessions.update_failed",
                    &[("error", error.to_string())],
                )
            }
        }
    }

    fn ai_session_dialog(
        &mut self,
        title: &str,
        description: &str,
        field: Option<TextField>,
        label: &str,
        action: DialogAction,
        danger: bool,
    ) {
        self.overlays.dialog = Some(Dialog {
            title: title.into(),
            description: description.into(),
            field,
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
                    label: label.into(),
                    kind: if danger {
                        ButtonKind::Danger
                    } else {
                        ButtonKind::Primary
                    },
                    action,
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }

    pub(super) fn ai_ask_delete_session(&mut self, id: &str) {
        if self.ai.panel.external_read_only.is_some() || self.ai.panel.is_streaming() {
            return;
        }
        let title = self
            .ai
            .panel
            .sessions
            .iter()
            .find(|m| m.id == id)
            .map(|m| m.title.clone())
            .unwrap_or_default();
        self.ai_session_dialog(
            mochi_i18n::text("app.ai.sessions.delete_title"),
            &mochi_i18n::message("app.ai.sessions.delete_confirmation", &[("title", title)]),
            None,
            mochi_i18n::text("app.ai.sessions.delete"),
            DialogAction::DeleteAiSession(id.into()),
            true,
        );
    }

    pub(super) fn ai_ask_clear_session(&mut self) {
        if self.ai.panel.external_read_only.is_some() || self.ai.panel.is_streaming() {
            return;
        }
        if let Some(id) = self
            .ai
            .panel
            .active
            .as_ref()
            .filter(|c| !c.messages.is_empty())
            .map(|c| c.id.clone())
        {
            self.ai_session_dialog(
                mochi_i18n::text("app.ai.sessions.clear_title"),
                mochi_i18n::text("app.ai.sessions.clear_confirmation"),
                None,
                mochi_i18n::text("app.ai.sessions.clear"),
                DialogAction::ClearAiSession(id),
                true,
            );
        }
    }

    pub(super) fn ai_submit_session_name(&mut self, id: &str, project: bool) {
        if self.ai.panel.is_streaming() {
            return;
        }
        let name = self
            .overlays
            .dialog
            .as_ref()
            .and_then(|d| d.field.as_ref())
            .map(|f| f.text().trim().to_owned())
            .unwrap_or_default();
        let result = (|| -> anyhow::Result<()> {
            anyhow::ensure!(
                !name.is_empty(),
                mochi_i18n::text("app.ai.sessions.name_required")
            );
            let svc = self.ai_session_service().ok_or_else(|| {
                anyhow::anyhow!(mochi_i18n::text("app.ai.sessions.workspace_closed"))
            })?;
            let mut index = svc.load_index();
            let meta = index
                .sessions
                .iter_mut()
                .find(|m| m.id == id)
                .ok_or_else(|| anyhow::anyhow!(mochi_i18n::text("app.ai.sessions.missing")))?;
            if project {
                let now = Self::now_ms();
                let project = ai_session::AiProject {
                    id: ai_session::new_project_id(),
                    name: name.clone(),
                    created_at: now,
                    updated_at: now,
                    order: now,
                    ..Default::default()
                };
                meta.project_id = Some(project.id.clone());
                index.projects.push(project);
            } else {
                let mut conversation = svc.load_session(id).ok_or_else(|| {
                    anyhow::anyhow!(mochi_i18n::text("app.ai.sessions.unreadable"))
                })?;
                conversation.title = name.clone();
                svc.save_session(&conversation)?;
                meta.title = name.clone();
            }
            svc.save_index(&index)?;
            if !project {
                self.cancel_title_job(id);
                if let Some(c) = self.ai.panel.active.as_mut().filter(|c| c.id == id) {
                    c.title = name.clone();
                }
                if let Some(other) = self.ai_surfaces.inactive.as_mut() {
                    if let Some(c) = other.panel.active.as_mut().filter(|c| c.id == id) {
                        c.title = name.clone();
                    }
                }
            }
            self.ai_apply_session_index(index);
            Ok(())
        })();
        match result {
            Ok(()) => self.close_dialog(),
            Err(error) => {
                if let Some(d) = self.overlays.dialog.as_mut() {
                    d.error = error.to_string();
                }
            }
        }
    }
}

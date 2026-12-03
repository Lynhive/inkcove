//! AI 会话临时文档：卡片回执、打开编辑、采用提案与丢弃。
use super::*;
use mochi_core::ai::temporary_documents::{TemporaryDocument, TemporaryDocumentStore};
use mochi_core::ai::tools::host::{FileChange, PendingFileOperation, ToolHost};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

impl App {
    fn ai_temporary_document_target(
        &self,
        index: usize,
    ) -> Option<(String, assistant::TemporaryDocumentCard)> {
        let message = self.ai.layout.messages.get(index)?;
        let message_id = message.scroll_key.strip_prefix("id:")?.to_owned();
        Some((message_id, message.temporary_document.clone()?))
    }

    fn ai_temporary_document_is_live_draft(&self, message_id: &str, draft_id: &str) -> bool {
        self.ai
            .panel
            .active
            .as_ref()
            .and_then(|conversation| {
                conversation
                    .messages
                    .iter()
                    .find(|message| message.id() == Some(message_id))
            })
            .and_then(|message| message.get("temporaryDocument"))
            .is_some_and(|card| {
                card.get("draftId").and_then(Value::as_str) == Some(draft_id)
                    && card.get("status").and_then(Value::as_str) == Some("draft")
            })
    }

    pub(super) fn ai_append_temporary_document_cards(&mut self, transcript: &[AiMessage]) -> usize {
        let mut drafts = Vec::new();
        for message in transcript.iter().filter(|message| {
            message.role == "tool" && message.name.as_deref() == Some("temporary_document_write")
        }) {
            let Some(content) = message.content.as_deref() else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<Value>(content) else {
                continue;
            };
            if value.get("ok").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let Some(data) = value.get("data") else {
                continue;
            };
            let (Some(id), Some(title)) = (
                data.get("draftId").and_then(Value::as_str),
                data.get("title").and_then(Value::as_str),
            ) else {
                continue;
            };
            drafts.push((
                id.to_owned(),
                title.to_owned(),
                data.get("preview")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            ));
        }
        if drafts.is_empty() {
            return 0;
        }
        let now = mochi_core::jstime::now_millis();
        let Some(conversation) = self.ai.panel.active.as_mut() else {
            return 0;
        };
        let mut changed = 0;
        for (index, (id, title, preview)) in drafts.into_iter().enumerate() {
            let existing = conversation.messages.iter_mut().find(|message| {
                message.get("temporaryDocument")
                    .and_then(|value| value.get("draftId"))
                    .and_then(Value::as_str)
                    == Some(id.as_str())
                    // 保留已有审批卡，避免把用户正在评审的旧采用提案
                    // 悄悄改成另一份草稿内容。
                    && message.get("pendingFileOperation").is_none()
            });
            let card = json!({
                "draftId": id,
                "title": title,
                "preview": preview,
                "status": "draft",
            });
            if let Some(message) = existing {
                message.set("temporaryDocument", card);
                message.set("content", json!("临时文档草稿已更新"));
                message.set("timestamp", json!(now + index as i64));
            } else {
                let mut message = AiStoredMessage::new("assistant", "临时文档草稿");
                message.set(
                    "id",
                    json!(format!(
                        "draft-{id}-{now}-{index}-{}",
                        mochi_core::paths::random_base36(8)
                    )),
                );
                message.set("timestamp", json!(now + index as i64));
                message.set("temporaryDocument", card);
                conversation.messages.push(message);
            }
            changed += 1;
        }
        conversation.updated_at = now;
        self.ai_persist_active();
        changed
    }

    pub(super) fn ai_temporary_document_open(&mut self, index: usize) {
        let Some((message_id, card)) = self.ai_temporary_document_target(index) else {
            return;
        };
        let Some((session_id, root)) = self.ai_temporary_document_context() else {
            self.ai_temporary_document_error("当前工作区或会话不可用".into());
            return;
        };
        if card.status == "adopted" {
            let path = self
                .ai
                .panel
                .active
                .as_ref()
                .and_then(|conversation| {
                    conversation
                        .messages
                        .iter()
                        .find(|message| message.id() == Some(message_id.as_str()))
                })
                .and_then(|message| message.get("pendingFileOperation"))
                .filter(|operation| {
                    operation.get("reason").and_then(Value::as_str)
                        == Some("temporary-document-adoption")
                        && operation.get("status").and_then(Value::as_str) == Some("applied")
                })
                .and_then(|operation| operation.get("path"))
                .and_then(Value::as_str)
                .map(PathBuf::from);
            let Some(path) = path else {
                self.ai_temporary_document_error("已采用文档位置不可用".into());
                return;
            };
            let Ok(root_path) = root.canonicalize() else {
                self.ai_temporary_document_error("工作区位置不可用".into());
                return;
            };
            let Ok(path) = path.canonicalize() else {
                self.ai_temporary_document_error("已采用文档已不存在".into());
                return;
            };
            if !path.starts_with(root_path) || !path.is_file() {
                self.ai_temporary_document_error("已采用文档不在当前工作区内".into());
                return;
            }
            self.ai_open_temporary_document_path(&path);
            return;
        }
        let store = TemporaryDocumentStore::new(&root);
        let draft = match store.read(&session_id, &card.id) {
            Ok(draft) => draft,
            Err(error) => {
                self.ai_temporary_document_error(error);
                return;
            }
        };
        let preserve_open_buffer = self.shell.tabs().iter().any(|tab| {
            tab.path()
                .is_some_and(|path| same_draft_path(path, &draft.path))
                && (tab.dirty()
                    || tab
                        .buffer()
                        .is_some_and(|buffer| buffer.composition().is_some()))
        });
        if !preserve_open_buffer {
            match store.restore_projection(&session_id, &card.id) {
                Ok(true) => {
                    self.shell.reload_written_file(&draft.path);
                }
                Ok(false) => {}
                Err(error) => {
                    self.ai_temporary_document_error(error);
                    return;
                }
            }
        }
        if self.open_file_from_ui(&draft.path) {
            self.ai_show_temporary_document_editor();
        }
    }

    fn ai_open_temporary_document_path(&mut self, path: &Path) {
        if self.open_file_from_ui(path) {
            self.ai_show_temporary_document_editor();
        }
    }

    fn ai_show_temporary_document_editor(&mut self) {
        self.state.view = WorkspaceView::Editor;
        self.focus = Focus::Main;
        self.sync_state();
        self.invalidate_main();
    }

    pub(super) fn ai_temporary_document_adopt(&mut self, index: usize) {
        let Some((message_id, card)) = self.ai_temporary_document_target(index) else {
            return;
        };
        if card.status != "draft"
            || !self.ai_temporary_document_is_live_draft(&message_id, &card.id)
        {
            return;
        }
        let Some((session_id, root)) = self.ai_temporary_document_context() else {
            self.ai_temporary_document_error("当前工作区或会话不可用".into());
            return;
        };
        let draft = match TemporaryDocumentStore::new(&root).read(&session_id, &card.id) {
            Ok(draft) => draft,
            Err(error) => {
                self.ai_temporary_document_error(error);
                return;
            }
        };
        let content = match self.ai_temporary_document_editor_text(&draft) {
            Ok(content) => content,
            Err(error) => {
                self.ai_temporary_document_error(error);
                return;
            }
        };
        let Some(host) = self.ai.host.as_ref() else {
            self.ai_temporary_document_error("AI 宿主不可用，无法提交采用提案".into());
            return;
        };
        let stem = draft_title_stem(&draft.title, &draft.id);
        let extension = if mochi_core::document_format::requires_mochi_format(&content) {
            ".mc"
        } else {
            self.app_settings.default_document_extension()
        };
        let filename = format!("{stem}{extension}");
        let destination_root = self
            .shell
            .selected_library()
            .and_then(|index| {
                self.shell
                    .workspace()
                    .and_then(|workspace| workspace.libraries.get(index))
                    .map(|library| PathBuf::from(&library.path))
            })
            .filter(|path| path.is_dir())
            .or_else(|| {
                self.shell.workspace().and_then(|workspace| {
                    workspace
                        .libraries
                        .iter()
                        .map(|library| PathBuf::from(&library.path))
                        .find(|path| path.is_dir())
                })
            })
            .unwrap_or_else(|| root.clone());
        let destination =
            match mochi_core::files::get_unique_file_path(&destination_root, &filename) {
                Ok(path) => path,
                Err(error) => {
                    self.ai_temporary_document_error(error.to_string());
                    return;
                }
            };
        let operation = PendingFileOperation {
            kind: "write".into(),
            path: destination.to_string_lossy().into_owned(),
            new_path: None,
            title: draft.title.clone(),
            summary: format!("采用 AI 临时文档「{}」到工作区", draft.title),
            content: Some(content.clone()),
            previous_content: None,
            entries: Vec::new(),
            reason: "temporary-document-adoption".into(),
        };
        let result = match host.submit_proposal(operation) {
            Ok(result) => result,
            Err(error) => {
                self.ai_temporary_document_error(error);
                return;
            }
        };
        let pending = json!({
            "id": result.get("operationId").cloned().unwrap_or(Value::Null),
            "operationId": result.get("operationId").cloned().unwrap_or(Value::Null),
            "inboxId": result.get("inboxId").cloned().unwrap_or(Value::Null),
            "draftId": card.id,
            "kind": "write",
            "reason": "temporary-document-adoption",
            "path": destination.to_string_lossy(),
            "title": draft.title,
            "summary": format!("采用 AI 临时文档「{}」到工作区", card.title),
            "status": "pending",
        });
        self.ai_set_temporary_document_status(
            &message_id,
            &card.id,
            &card.status,
            "pending",
            Some(pending),
        );
        self.ai.panel.error.clear();
        self.sync_state();
        self.invalidate_main();
    }

    pub(super) fn ai_temporary_document_discard(&mut self, index: usize) {
        let Some((message_id, card)) = self.ai_temporary_document_target(index) else {
            return;
        };
        if card.status != "draft"
            || !self.ai_temporary_document_is_live_draft(&message_id, &card.id)
        {
            return;
        }
        let Some((session_id, root)) = self.ai_temporary_document_context() else {
            self.ai_temporary_document_error("当前工作区或会话不可用".into());
            return;
        };
        let store = TemporaryDocumentStore::new(root);
        let draft = match store.read(&session_id, &card.id) {
            Ok(draft) => draft,
            Err(error) => {
                self.ai_temporary_document_error(error);
                return;
            }
        };
        self.ai_close_temporary_document_tabs(&draft.path);
        if self.shell.tabs().iter().any(|tab| {
            tab.path()
                .is_some_and(|path| same_draft_path(path, &draft.path))
        }) {
            self.ai_temporary_document_error("草稿标签页未能安全关闭，尚未丢弃文件".into());
            return;
        }
        if let Err(error) = store.discard(&session_id, &card.id) {
            self.ai_temporary_document_error(error);
            return;
        }
        if let Some(host) = self.ai.host.as_ref() {
            host.notify_change(FileChange::Delete {
                path: draft.path.to_string_lossy().into_owned(),
            });
        }
        self.ai_mark_temporary_document_discarded(&card.id);
        self.ai.panel.error.clear();
        self.sync_state();
        self.invalidate_main();
    }

    fn ai_temporary_document_context(&self) -> Option<(String, PathBuf)> {
        let session = self.ai.panel.active.as_ref()?.id.clone();
        let root = self.shell.workspace()?.root.clone();
        Some((session, root))
    }

    fn ai_temporary_document_editor_text(
        &self,
        draft: &TemporaryDocument,
    ) -> std::result::Result<String, String> {
        let Some(tab) = self.shell.tabs().iter().find(|tab| {
            tab.path()
                .is_some_and(|path| same_draft_path(path, &draft.path))
        }) else {
            return Ok(draft.content.clone());
        };
        let Some(buffer) = tab.buffer() else {
            return Ok(draft.content.clone());
        };
        if buffer.composition().is_some() {
            return Err("草稿正在输入法组合中，请先完成输入后再采用".into());
        }
        if buffer.dirty() {
            return Ok(buffer.text().to_owned());
        }
        Ok(draft.content.clone())
    }

    fn ai_close_temporary_document_tabs(&mut self, path: &Path) {
        while let Some(index) = self
            .shell
            .tabs()
            .iter()
            .position(|tab| tab.path().is_some_and(|open| same_draft_path(open, path)))
        {
            let can_close = if let Some(buffer) = self.shell.tabs_mut()[index].buffer_mut() {
                buffer.cancel_composition();
                buffer.mark_saved();
                true
            } else {
                !self.shell.tabs()[index].dirty()
            };
            if !can_close {
                break;
            }
            // 用户明确选择丢弃，先把临时缓冲设为 clean 再关闭，避免
            // close_tab 的常规脏页保护把内容重新写回刚删除的路径。
            self.shell.close_tab(index);
        }
    }

    fn ai_set_temporary_document_status(
        &mut self,
        message_id: &str,
        draft_id: &str,
        expected_status: &str,
        status: &str,
        pending: Option<Value>,
    ) {
        let now = mochi_core::jstime::now_millis();
        let Some(conversation) = self.ai.panel.active.as_mut() else {
            return;
        };
        let Some(message) = conversation.messages.iter_mut().find(|message| {
            if message.id() != Some(message_id) {
                return false;
            }
            let card = message.get("temporaryDocument");
            card.and_then(|value| value.get("draftId"))
                .and_then(Value::as_str)
                == Some(draft_id)
                && card
                    .and_then(|value| value.get("status"))
                    .and_then(Value::as_str)
                    .unwrap_or("draft")
                    == expected_status
        }) else {
            return;
        };
        let mut card = message
            .get("temporaryDocument")
            .cloned()
            .unwrap_or_else(|| json!({}));
        card["status"] = json!(status);
        message.set("temporaryDocument", card);
        if let Some(pending) = pending {
            message.set("pendingFileOperation", pending);
        }
        conversation.updated_at = now;
        self.ai_persist_active();
    }

    fn ai_mark_temporary_document_discarded(&mut self, draft_id: &str) {
        let now = mochi_core::jstime::now_millis();
        let Some(conversation) = self.ai.panel.active.as_mut() else {
            return;
        };
        let mut changed = false;
        for message in &mut conversation.messages {
            let Some(mut card) = message.get("temporaryDocument").cloned() else {
                continue;
            };
            if card.get("draftId").and_then(Value::as_str) == Some(draft_id) {
                if card.get("status").and_then(Value::as_str) == Some("adopted") {
                    continue;
                }
                card["status"] = json!("discarded");
                message.set("temporaryDocument", card);
                changed = true;
            }
        }
        if changed {
            conversation.updated_at = now;
            self.ai_persist_active();
        }
    }

    fn ai_temporary_document_error(&mut self, error: String) {
        self.ai.panel.error = error;
        self.invalidate_main();
    }
}

fn draft_title_stem(title: &str, id: &str) -> String {
    let title = title.trim();
    let stem = title
        .strip_suffix(".md")
        .or_else(|| title.strip_suffix(".mc"))
        .unwrap_or(title)
        .trim();
    if mochi_core::ai::tools::host::validate_name(stem).is_ok() {
        stem.to_owned()
    } else {
        format!("临时文档-{id}")
    }
}

fn same_draft_path(left: &Path, right: &Path) -> bool {
    mochi_core::paths::paths_equal(left, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_a_recovery_draft_restores_projection_without_replacing_dirty_buffer() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            let session_id = "session-open-recovery";
            let store = TemporaryDocumentStore::new(&root);
            let draft = store
                .write(session_id, None, "恢复草稿", "磁盘旧投影")
                .unwrap();
            let metadata = root
                .join(".mochi")
                .join("ai-drafts")
                .join(format!("{}.json", draft.id));
            let mut record: Value =
                serde_json::from_slice(&std::fs::read(&metadata).unwrap()).unwrap();
            record["content"] = json!("完整恢复正文");
            record["projectionPending"] = json!(true);
            std::fs::write(&metadata, serde_json::to_vec(&record).unwrap()).unwrap();

            let mut message = AiStoredMessage::new("assistant", "临时草稿");
            message.set("id", json!("draft-card"));
            message.set(
                "temporaryDocument",
                json!({
                    "draftId": draft.id,
                    "title": "恢复草稿",
                    "preview": "预览",
                    "status": "draft"
                }),
            );
            app.ai.panel.active = Some(AiConversation {
                id: session_id.into(),
                messages: vec![message],
                ..Default::default()
            });
            app.ai.layout =
                assistant::layout(&app.ai.panel, Rect::from_size(0.0, 0.0, 760.0, 800.0));
            app.ai_temporary_document_open(0);
            assert_eq!(
                std::fs::read_to_string(&draft.path).unwrap(),
                "完整恢复正文"
            );
            assert_eq!(
                app.shell
                    .active()
                    .and_then(|tab| tab.buffer())
                    .map(|buffer| buffer.text()),
                Some("完整恢复正文")
            );

            let length = app
                .shell
                .active()
                .and_then(|tab| tab.buffer())
                .unwrap()
                .text()
                .len();
            app.shell
                .active_buffer_mut()
                .unwrap()
                .replace_range(0..length, "本地未保存内容");
            let mut record: Value =
                serde_json::from_slice(&std::fs::read(&metadata).unwrap()).unwrap();
            record["content"] = json!("下一次恢复副本");
            record["projectionPending"] = json!(true);
            std::fs::write(&metadata, serde_json::to_vec(&record).unwrap()).unwrap();
            app.ai_temporary_document_open(0);
            assert_eq!(
                app.shell
                    .active()
                    .and_then(|tab| tab.buffer())
                    .map(|buffer| buffer.text()),
                Some("本地未保存内容")
            );
            assert_eq!(
                std::fs::read_to_string(&draft.path).unwrap(),
                "完整恢复正文"
            );
        }
    }

    #[test]
    fn stale_temporary_document_layout_cannot_repeat_adopt_or_discard() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        let mut message = AiStoredMessage::new("assistant", "临时草稿");
        message.set("id", json!("double-click-card"));
        message.set(
            "temporaryDocument",
            json!({"draftId":"double-click-draft","title":"草稿","status":"draft"}),
        );
        app.ai.panel.active = Some(AiConversation {
            id: "double-click-session".into(),
            messages: vec![message],
            ..Default::default()
        });
        app.ai.layout = assistant::layout(&app.ai.panel, Rect::from_size(0.0, 0.0, 760.0, 800.0));
        assert!(app.ai_temporary_document_is_live_draft("double-click-card", "double-click-draft"));

        // A second queued click still sees the old layout but the current card is now pending.
        let mut card = app.ai.panel.active.as_ref().unwrap().messages[0]
            .get("temporaryDocument")
            .unwrap()
            .clone();
        card["status"] = json!("pending");
        app.ai.panel.active.as_mut().unwrap().messages[0].set("temporaryDocument", card);
        assert!(!app.ai_temporary_document_is_live_draft("double-click-card", "double-click-draft"));
        app.ai_temporary_document_adopt(0);
        app.ai_temporary_document_discard(0);
        assert!(app.ai.panel.error.is_empty());
    }

    #[test]
    fn adoption_card_tracks_approved_and_rejected_inbox_results() {
        use windows::Win32::Foundation::HWND;

        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            std::fs::create_dir_all(root.join("知识库/测试库")).unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.setup_ai(HWND::default(), &root);
            app.ai_new_session();
            let session_id = app.ai.panel.active.as_ref().unwrap().id.clone();
            let store = TemporaryDocumentStore::new(&root);
            let library = PathBuf::from(&app.shell.workspace().unwrap().libraries[0].path);
            let inbox = mochi_core::ai::agent_inbox::AgentInboxService::new(&root);

            let approved_draft = store
                .write(&session_id, None, "已批准草稿", "批准正文")
                .unwrap();
            let approved_path = library.join("已批准草稿.mc");
            let approved_entry = inbox
                .add(
                    json!({
                        "id":"approved-operation",
                        "kind":"write",
                        "path":approved_path.to_string_lossy(),
                        "title":"已批准草稿",
                        "summary":"采用 AI 临时文档",
                        "content":"批准正文",
                        "reason":"temporary-document-adoption",
                        "status":"pending"
                    }),
                    None,
                    Some("临时文档采用测试"),
                )
                .unwrap();
            let mut approved_operation = approved_entry.to_value()["operation"].clone();
            approved_operation["inboxId"] = json!(approved_entry.id());
            approved_operation["operationId"] = approved_operation["id"].clone();
            let mut approved_message = AiStoredMessage::new("assistant", "临时草稿");
            approved_message.set("id", json!("approved-draft-card"));
            approved_message.set(
                "temporaryDocument",
                json!({
                    "draftId":approved_draft.id,
                    "title":approved_draft.title,
                    "preview":"批准正文",
                    "status":"pending"
                }),
            );
            approved_message.set("pendingFileOperation", approved_operation);
            app.ai
                .panel
                .active
                .as_mut()
                .unwrap()
                .messages
                .push(approved_message);
            app.ai_persist_active();
            app.review_file_proposal(approved_entry.clone());
            assert!(app
                .commands
                .review
                .as_ref()
                .is_some_and(|review| review.error.is_empty()));
            assert!(app.approve_file_proposals(vec![approved_entry]));
            let approved_message = app
                .ai
                .panel
                .active
                .as_ref()
                .unwrap()
                .messages
                .iter()
                .find(|message| message.id() == Some("approved-draft-card"))
                .unwrap();
            assert_eq!(
                approved_message.get("temporaryDocument").unwrap()["status"],
                "adopted"
            );
            assert_eq!(
                approved_message.get("pendingFileOperation").unwrap()["status"],
                "applied"
            );
            assert_eq!(std::fs::read_to_string(&approved_path).unwrap(), "批准正文");
            store.discard(&session_id, &approved_draft.id).unwrap();
            app.ai.layout =
                assistant::layout(&app.ai.panel, Rect::from_size(0.0, 0.0, 760.0, 800.0));
            let adopted_card_index = app
                .ai
                .layout
                .messages
                .iter()
                .position(|message| message.scroll_key == "id:approved-draft-card")
                .unwrap();
            app.ai_temporary_document_open(adopted_card_index);
            let canonical_approved_path = approved_path.canonicalize().unwrap();
            assert!(app
                .shell
                .active()
                .and_then(|tab| tab.path())
                .is_some_and(|path| same_draft_path(path, &canonical_approved_path)));

            let rejected_draft = store
                .write(&session_id, None, "待拒绝草稿", "拒绝正文")
                .unwrap();
            let rejected_path = library.join("待拒绝草稿.mc");
            let rejected_entry = inbox
                .add(
                    json!({
                        "id":"rejected-operation",
                        "kind":"write",
                        "path":rejected_path.to_string_lossy(),
                        "title":"待拒绝草稿",
                        "summary":"采用 AI 临时文档",
                        "content":"拒绝正文",
                        "reason":"temporary-document-adoption",
                        "status":"pending"
                    }),
                    None,
                    Some("临时文档采用测试"),
                )
                .unwrap();
            let mut rejected_operation = rejected_entry.to_value()["operation"].clone();
            rejected_operation["inboxId"] = json!(rejected_entry.id());
            rejected_operation["operationId"] = rejected_operation["id"].clone();
            let mut rejected_message = AiStoredMessage::new("assistant", "临时草稿");
            rejected_message.set("id", json!("rejected-draft-card"));
            rejected_message.set(
                "temporaryDocument",
                json!({
                    "draftId":rejected_draft.id,
                    "title":rejected_draft.title,
                    "preview":"拒绝正文",
                    "status":"pending"
                }),
            );
            rejected_message.set("pendingFileOperation", rejected_operation);
            app.ai
                .panel
                .active
                .as_mut()
                .unwrap()
                .messages
                .push(rejected_message);
            app.ai_persist_active();

            assert_eq!(
                app.reject_inbox_approval_entries(&[rejected_entry])
                    .unwrap(),
                1
            );
            let rejected_message = app
                .ai
                .panel
                .active
                .as_ref()
                .unwrap()
                .messages
                .iter()
                .find(|message| message.id() == Some("rejected-draft-card"))
                .unwrap();
            assert_eq!(
                rejected_message.get("temporaryDocument").unwrap()["status"],
                "draft"
            );
            assert_eq!(
                rejected_message.get("pendingFileOperation").unwrap()["status"],
                "rejected"
            );
            assert!(store.read(&session_id, &rejected_draft.id).is_ok());
            assert!(!rejected_path.exists());

            let stale_draft = store
                .write(&session_id, None, "更新后又丢弃的草稿", "新版本正文")
                .unwrap();
            let stale_path = library.join("更新后又丢弃的草稿.mc");
            let stale_entry = inbox
                .add(
                    json!({
                        "kind":"write",
                        "path":stale_path.to_string_lossy(),
                        "title":"更新后又丢弃的草稿",
                        "summary":"采用 AI 临时文档",
                        "content":"旧采用快照正文",
                        "reason":"temporary-document-adoption",
                        "status":"pending"
                    }),
                    None,
                    Some("临时文档采用测试"),
                )
                .unwrap();
            let mut stale_operation = stale_entry.to_value()["operation"].clone();
            stale_operation["inboxId"] = json!(stale_entry.id());
            stale_operation["operationId"] = stale_operation["id"].clone();
            stale_operation["draftId"] = json!(stale_draft.id);
            let mut pending_version = AiStoredMessage::new("assistant", "旧版采用提案");
            pending_version.set("id", json!("stale-pending-card"));
            pending_version.set(
                "temporaryDocument",
                json!({
                    "draftId":stale_draft.id,
                    "title":stale_draft.title,
                    "preview":"旧版正文",
                    "status":"pending"
                }),
            );
            pending_version.set("pendingFileOperation", stale_operation);
            app.ai
                .panel
                .active
                .as_mut()
                .unwrap()
                .messages
                .push(pending_version);
            app.ai_persist_active();
            store
                .write(
                    &session_id,
                    Some(&stale_draft.id),
                    "更新后又丢弃的草稿",
                    "新版本正文",
                )
                .unwrap();
            let mut tool = AiMessage::new(
                "tool",
                &json!({
                    "ok":true,
                    "data":{
                        "draftId":stale_draft.id,
                        "title":stale_draft.title,
                        "preview":"新版本正文"
                    }
                })
                .to_string(),
            );
            tool.name = Some("temporary_document_write".into());
            assert_eq!(app.ai_append_temporary_document_cards(&[tool]), 1);
            let messages = &app.ai.panel.active.as_ref().unwrap().messages;
            let new_version_id = messages
                .iter()
                .find(|message| {
                    message
                        .get("temporaryDocument")
                        .and_then(|card| card.get("draftId"))
                        .and_then(Value::as_str)
                        == Some(stale_draft.id.as_str())
                        && message.get("pendingFileOperation").is_none()
                })
                .and_then(AiStoredMessage::id)
                .unwrap()
                .to_owned();
            assert_ne!(new_version_id, "stale-pending-card");

            // Explicit rejection while the newer version exists makes the old proposal
            // view-only; it must not gain an adopt/discard action against newer content.
            app.ai_set_pending_edit_status(
                stale_entry.id(),
                "error",
                Some("审批收尾失败，不能重复执行"),
            );
            let messages = &app.ai.panel.active.as_ref().unwrap().messages;
            assert_eq!(
                messages
                    .iter()
                    .find(|message| message.id() == Some("stale-pending-card"))
                    .unwrap()
                    .get("temporaryDocument")
                    .unwrap()["status"],
                "error"
            );
            app.ai_set_pending_edit_status(stale_entry.id(), "rejected", None);
            let messages = &app.ai.panel.active.as_ref().unwrap().messages;
            assert_eq!(
                messages
                    .iter()
                    .find(|message| message.id() == Some("stale-pending-card"))
                    .unwrap()
                    .get("temporaryDocument")
                    .unwrap()["status"],
                "superseded"
            );
            assert_eq!(
                messages
                    .iter()
                    .find(|message| message.id() == Some(new_version_id.as_str()))
                    .unwrap()
                    .get("temporaryDocument")
                    .unwrap()["status"],
                "draft"
            );
            store.discard(&session_id, &stale_draft.id).unwrap();
            app.ai_mark_temporary_document_discarded(&stale_draft.id);
            assert_eq!(
                app.reject_inbox_approval_entries(&[stale_entry]).unwrap(),
                1
            );
            let messages = &app.ai.panel.active.as_ref().unwrap().messages;
            assert_eq!(
                messages
                    .iter()
                    .find(|message| message.id() == Some("stale-pending-card"))
                    .unwrap()
                    .get("temporaryDocument")
                    .unwrap()["status"],
                "discarded"
            );
            assert_eq!(
                messages
                    .iter()
                    .find(|message| message.id() == Some(new_version_id.as_str()))
                    .unwrap()
                    .get("temporaryDocument")
                    .unwrap()["status"],
                "discarded"
            );
        }
    }
}

//! 处理 AI 消息状态、复制操作，以及待处理编辑和命令卡片的交互。
use super::*;
use assistant::MessageAction;
use mochi_core::ai::{locator::Locator, message_ops};

fn update_pending_status(
    value: &mut serde_json::Value,
    inbox_id: &str,
    status: &str,
    error: Option<&str>,
) -> bool {
    match value {
        serde_json::Value::Array(values) => {
            let mut changed = false;
            for value in values {
                changed |= update_pending_status(value, inbox_id, status, error);
            }
            changed
        }
        serde_json::Value::Object(object) => {
            if object.get("inboxId").and_then(|value| value.as_str()) != Some(inbox_id) {
                return false;
            }
            object.insert("status".into(), serde_json::Value::String(status.into()));
            match error {
                Some(value) => {
                    object.insert("error".into(), serde_json::Value::String(value.into()));
                }
                None => {
                    object.remove("error");
                }
            }
            true
        }
        _ => false,
    }
}

impl App {
    pub(super) fn ai_content_copy_with(
        &mut self,
        message: usize,
        action: usize,
        write: impl FnOnce(&crate::ui::ai_markdown::CopyPayload) -> bool,
    ) -> bool {
        let Some(payload) = self.ai.layout.content_copy(&self.ai.panel, message, action) else {
            self.show_global_error_in(
                crate::ui::notifications::Category::Assistant,
                mochi_i18n::text("app.ai.copy.reply_changed"),
            );
            return false;
        };
        let ok = write(&payload);
        self.show_global_feedback_in(
            crate::ui::notifications::Category::Assistant,
            if ok {
                status::NoticeKind::Silent
            } else {
                status::NoticeKind::Error
            },
            if ok {
                mochi_i18n::text(match payload.kind {
                    crate::ui::ai_markdown::CopyKind::Formula => "app.ai.copy.formula",
                    crate::ui::ai_markdown::CopyKind::Table => "app.ai.copy.table",
                    crate::ui::ai_markdown::CopyKind::Code => "app.ai.copy.code",
                })
            } else {
                mochi_i18n::text("app.common.copy_failed")
            },
        );
        ok
    }
    pub(super) fn ai_set_pending_edit_status(
        &mut self,
        inbox_id: &str,
        status: &str,
        error: Option<&str>,
    ) {
        let workspace_root = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone());
        let update = |conversation: &mut AiConversation| {
            let mut changed = false;
            let live_drafts = conversation
                .messages
                .iter()
                .filter(|message| message.get("pendingFileOperation").is_none())
                .filter_map(|message| {
                    let card = message.get("temporaryDocument")?;
                    (card.get("status").and_then(|value| value.as_str()) == Some("draft"))
                        .then(|| card.get("draftId").and_then(|value| value.as_str()))
                        .flatten()
                        .map(str::to_owned)
                })
                .collect::<std::collections::HashSet<_>>();
            for message in &mut conversation.messages {
                // 同步更新单条字段与旧版数组字段的状态，避免跨会话或重启后残留已处理的待审批卡片。
                for field in [
                    "pendingEdit",
                    "pendingFileOperation",
                    "pendingBlockEdit",
                    "pendingFileOperations",
                    "pendingBlockEdits",
                ] {
                    let Some(mut edit) = message.get(field).cloned() else {
                        continue;
                    };
                    let temporary_adoption = field == "pendingFileOperation"
                        && edit.get("reason").and_then(|value| value.as_str())
                            == Some("temporary-document-adoption");
                    if update_pending_status(&mut edit, inbox_id, status, error) {
                        message.set(field, edit);
                        if temporary_adoption {
                            if let Some(mut temporary_document) =
                                message.get("temporaryDocument").cloned()
                            {
                                let draft_exists = temporary_document
                                    .get("draftId")
                                    .and_then(|value| value.as_str())
                                    .is_some_and(|draft_id| {
                                        workspace_root.as_deref().is_some_and(|root| {
                                            mochi_core::ai::temporary_documents::TemporaryDocumentStore::new(root)
                                                .read(&conversation.id, draft_id)
                                                .is_ok()
                                        })
                                    });
                                let draft_id = temporary_document
                                    .get("draftId")
                                    .and_then(|value| value.as_str())
                                    .unwrap_or_default();
                                let card_status = match status {
                                    "applied" => "adopted",
                                    "rejected" if !draft_exists => "discarded",
                                    "rejected" if live_drafts.contains(draft_id) => "superseded",
                                    "rejected" => "draft",
                                    "conflict" => "conflict",
                                    "error" => "error",
                                    _ => "pending",
                                };
                                temporary_document["status"] = serde_json::json!(card_status);
                                message.set("temporaryDocument", temporary_document);
                            }
                        }
                        changed = true;
                    }
                }
            }
            changed
        };
        let active_id = self
            .ai
            .panel
            .active
            .as_ref()
            .map(|conversation| conversation.id.clone());
        if self.ai.panel.active.as_mut().is_some_and(update) {
            self.ai_persist_active();
        }
        // 切换对话后，也可以从全局收件箱审核文件提案。
        // 旧版收件箱记录没有 session id，因此要在已保存的对话中按
        // 稳定的收件箱 ID 匹配，并保留其他无关文件。
        let Some(service) = self.ai_session_service() else {
            self.document_script_inbox_review_resolved(inbox_id, status);
            return;
        };
        for meta in service.load_index().sessions {
            if active_id.as_deref() == Some(meta.id.as_str()) {
                continue;
            }
            let Some(mut conversation) = service.load_session(&meta.id) else {
                continue;
            };
            if update(&mut conversation) {
                if let Err(error) = service.save_session(&conversation) {
                    self.ai.panel.error = mochi_i18n::message(
                        "app.ai.messages.approval_status_save_failed",
                        &[("error", error.to_string())],
                    );
                }
            }
        }
        self.document_script_inbox_review_resolved(inbox_id, status);
    }
    /// 将命令审批卡写回创建它的会话。
    ///
    /// 审批弹层可以从待批准列表打开，而当前 AI 面板此时可能已经切到另一会话。
    /// `session_id` 来自队列请求；旧请求没有该字段时保留原先更新活动会话的行为。
    pub(super) fn ai_reject_shell_card(&mut self, request_id: &str, session_id: Option<&str>) {
        self.document_script_shell_review_resolved(request_id, "rejected");
        let active_id = self
            .ai
            .panel
            .active
            .as_ref()
            .map(|conversation| conversation.id.clone());
        let target_id = session_id
            .map(str::to_owned)
            .or_else(|| active_id.clone())
            .unwrap_or_else(|| format!("ai-conversation-{request_id}"));
        let active = active_id.as_deref() == Some(target_id.as_str());

        if active {
            let changed = self.ai.panel.active.as_mut().is_some_and(|conversation| {
                let mut changed = false;
                for message in &mut conversation.messages {
                    let Some(mut pending) = message.get("pendingShellCommand").cloned() else {
                        continue;
                    };
                    if pending["id"].as_str() == Some(request_id)
                        || pending["requestId"].as_str() == Some(request_id)
                    {
                        pending["status"] = serde_json::json!("rejected");
                        message.set("pendingShellCommand", pending);
                        changed = true;
                    }
                }
                if changed {
                    conversation.updated_at = mochi_core::jstime::now_millis();
                }
                changed
            });
            if changed {
                self.ai_persist_active();
            }
            return;
        }

        let Some(root) = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
        else {
            return;
        };
        let service = AiSessionService::new(&root);
        let Some(mut conversation) = service.load_session(&target_id) else {
            return;
        };
        let mut changed = false;
        for message in &mut conversation.messages {
            let Some(mut pending) = message.get("pendingShellCommand").cloned() else {
                continue;
            };
            if pending["id"].as_str() == Some(request_id)
                || pending["requestId"].as_str() == Some(request_id)
            {
                pending["status"] = serde_json::json!("rejected");
                message.set("pendingShellCommand", pending);
                changed = true;
            }
        }
        if !changed {
            return;
        }

        conversation.updated_at = mochi_core::jstime::now_millis();
        if let Err(error) = service.save_session(&conversation) {
            self.ai.panel.error = mochi_i18n::message(
                "app.ai.messages.session_save_failed",
                &[("error", error.to_string())],
            );
            return;
        }
        let mut index = service.load_index();
        let count = conversation
            .messages
            .iter()
            .filter(|message| !message.is_hidden())
            .count()
            .min(i32::MAX as usize) as i32;
        if let Some(meta) = index.sessions.iter_mut().find(|meta| meta.id == target_id) {
            meta.updated_at = conversation.updated_at;
            meta.message_count = count;
        } else {
            index.sessions.insert(
                0,
                AiSessionMeta {
                    id: target_id,
                    title: conversation.title.clone(),
                    created_at: conversation.created_at,
                    updated_at: conversation.updated_at,
                    message_count: count,
                    ..Default::default()
                },
            );
        }
        if let Err(error) = service.save_index(&index) {
            self.ai.panel.error = mochi_i18n::message(
                "app.ai.messages.session_index_save_failed",
                &[("error", error.to_string())],
            );
            return;
        }
        self.ai_apply_session_index(index);
    }
    pub(super) fn ai_pending_edit_action(&mut self, index: usize, approve: bool) {
        let Some(edit) = self
            .ai
            .layout
            .messages
            .get(index)
            .and_then(|message| message.pending_edit.clone())
        else {
            return;
        };
        let inbox_id = edit["inboxId"].as_str().map(str::to_owned);
        let operation_id = edit["operationId"].as_str().map(str::to_owned);
        let Some(root) = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
        else {
            self.ai.panel.error =
                mochi_i18n::text("app.ai.messages.no_workspace_to_handle_proposal").into();
            return;
        };
        let service = mochi_core::ai::agent_inbox::AgentInboxService::new(&root);
        let entry = service.list_pending().into_iter().find(|entry| {
            inbox_id.as_deref() == Some(entry.id())
                || operation_id.as_deref() == entry.to_value()["operation"]["id"].as_str()
        });
        let Some(entry) = entry else {
            self.ai.panel.error =
                mochi_i18n::text("app.ai.messages.proposal_handled_or_missing").into();
            return;
        };
        if approve {
            // 继续走既有文件预览、工作区路径校验、磁盘/缓冲区冲突校验。
            self.review_file_proposal(entry);
            if let Some((error, conflict)) = self
                .commands
                .review
                .as_ref()
                .map(|review| (review.error.clone(), review.conflict))
                .filter(|(error, _)| !error.is_empty())
            {
                let status = if conflict { "conflict" } else { "error" };
                self.ai_set_pending_edit_status(
                    inbox_id.as_deref().unwrap_or_default(),
                    status,
                    Some(&error),
                );
            }
        } else {
            match self.reject_inbox_approval_entries(&[entry]) {
                Ok(1) => {
                    self.refresh_right_panel();
                    self.state.status_text =
                        mochi_i18n::text("app.file_approval.rejected_file_proposal").into();
                }
                Ok(_) => {
                    self.ai.panel.error =
                        mochi_i18n::text("app.file_approval.rejected_elsewhere").into();
                }
                Err(error) => self.ai.panel.error = error.to_string(),
            }
        }
    }
    pub(super) fn ai_auto_apply_pending_edit(&mut self, inbox_id: &str) {
        let Some(root) = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
        else {
            self.ai_set_pending_edit_status(
                inbox_id,
                "error",
                Some(mochi_i18n::text(
                    "app.ai.messages.no_workspace_for_auto_apply",
                )),
            );
            return;
        };
        let service = mochi_core::ai::agent_inbox::AgentInboxService::new(&root);
        let Some(entry) = service
            .list_pending()
            .into_iter()
            .find(|entry| entry.id() == inbox_id)
        else {
            self.ai_set_pending_edit_status(
                inbox_id,
                "error",
                Some(mochi_i18n::text("app.ai.messages.inbox_record_missing")),
            );
            return;
        };
        self.review_file_proposal(entry);
        let (error, conflict) = self
            .commands
            .review
            .as_ref()
            .map(|review| (review.error.clone(), review.conflict))
            .unwrap_or_else(|| {
                (
                    mochi_i18n::text("app.ai.messages.file_preview_unavailable").into(),
                    false,
                )
            });
        if error.is_empty() {
            self.apply_reviewed_file();
        } else {
            match service.resolve_many_if_status(
                &[inbox_id.to_owned()],
                "pending",
                if conflict { "conflict" } else { "error" },
                Some(&error),
            ) {
                Ok(1) => self.ai_set_pending_edit_status(
                    inbox_id,
                    if conflict { "conflict" } else { "error" },
                    Some(&error),
                ),
                Ok(_) => self.ai_set_pending_edit_status(
                    inbox_id,
                    if conflict { "conflict" } else { "error" },
                    Some(mochi_i18n::text(
                        "app.ai.messages.approval_handled_elsewhere",
                    )),
                ),
                Err(resolve_error) => self.ai_set_pending_edit_status(
                    inbox_id,
                    if conflict { "conflict" } else { "error" },
                    Some(&mochi_i18n::message(
                        "app.ai.messages.approval_error_record_failed",
                        &[
                            ("error", error.clone()),
                            ("resolve_error", resolve_error.to_string()),
                        ],
                    )),
                ),
            }
            self.commands.review = None;
            self.refresh_right_panel();
        }
    }
    pub(super) fn ai_message(
        &self,
        sid: &str,
        mid: &str,
    ) -> anyhow::Result<(&AiConversation, usize)> {
        let c = self
            .ai
            .panel
            .active
            .as_ref()
            .filter(|c| c.id == sid)
            .ok_or_else(|| {
                anyhow::anyhow!(mochi_i18n::text(
                    "app.ai.messages.conversation_changed_retry"
                ))
            })?;
        let index = c
            .messages
            .iter()
            .position(|m| m.id() == Some(mid) && message_ops::actionable(m))
            .ok_or_else(|| {
                anyhow::anyhow!(mochi_i18n::text("app.ai.messages.reply_unavailable"))
            })?;
        Ok((c, index))
    }
    pub(super) fn ai_message_text(
        &self,
        sid: &str,
        mid: &str,
        action: MessageAction,
    ) -> anyhow::Result<String> {
        let (c, index) = self.ai_message(sid, mid)?;
        match action {
            MessageAction::Copy => Ok(message_ops::copy_markdown(c.messages[index].content())),
            MessageAction::Insert => {
                let question = c.messages[..index]
                    .iter()
                    .rev()
                    .find(|m| m.role() == "user" && mochi_core::ai::locator::visible(m))
                    .map(|m| m.content())
                    .unwrap_or(c.messages[index].content());
                Ok(Locator {
                    session_id: sid.into(),
                    message_id: mid.into(),
                    title: c.title.clone(),
                    snippet: message_ops::snippet(question),
                }
                .to_url())
            }
            _ => anyhow::bail!(mochi_i18n::text("app.ai.messages.action_not_copy")),
        }
    }
    pub(super) fn ai_message_action(
        &mut self,
        sid: &str,
        mid: &str,
        action: MessageAction,
        x: f32,
        y: f32,
    ) {
        self.ai_message_action_anchored(sid, mid, action, None, x, y);
    }
    pub(super) fn ai_message_action_anchored(
        &mut self,
        sid: &str,
        mid: &str,
        action: MessageAction,
        anchor: Option<Rect>,
        x: f32,
        y: f32,
    ) {
        self.ai_activate_session_surface(sid);
        if self.ai.panel.external_read_only.is_some() && action != MessageAction::Copy {
            return;
        }
        if let Err(e) = self.ai_message(sid, mid) {
            self.ai.panel.error = e.to_string();
            return;
        }
        match action {
            MessageAction::Copy | MessageAction::Insert => {
                match self.ai_message_text(sid, mid, action) {
                    Ok(value) => {
                        let copied = platform::copy_to_clipboard(&value);
                        self.show_global_feedback_in(
                            crate::ui::notifications::Category::Assistant,
                            if copied {
                                status::NoticeKind::Silent
                            } else {
                                status::NoticeKind::Error
                            },
                            if copied {
                                mochi_i18n::text(if action == MessageAction::Copy {
                                    "app.ai.copy.reply"
                                } else {
                                    "app.ai.copy.locator"
                                })
                            } else {
                                mochi_i18n::text("app.common.copy_failed")
                            },
                        );
                    }
                    Err(e) => self.ai.panel.error = e.to_string(),
                }
            }
            MessageAction::Mount => {
                let mounted_rels: std::collections::HashSet<String> = self
                    .shell
                    .workspace()
                    .map(|ws| {
                        let svc = AiDocumentMountService::new(&ws.root);
                        svc.load()
                            .mounts
                            .into_iter()
                            .filter(|m| {
                                m.session_id() == sid
                                    && m.scope()
                                        == mochi_core::ai::document_mounts::MountScope::Message
                                    && m.message_id() == Some(mid)
                                    && m.object_url().is_none()
                            })
                            .map(|m| m.document_relative_path().to_lowercase())
                            .collect()
                    })
                    .unwrap_or_default();
                let ws_root = self
                    .shell
                    .workspace()
                    .map(|ws| ws.root.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let mut seen_paths = std::collections::HashSet::new();
                let mut items = Vec::new();
                for t in self.shell.tabs() {
                    let Some(path) = t.path() else {
                        continue;
                    };
                    let key = mochi_core::paths::forward_slash_path(path).to_lowercase();
                    if !seen_paths.insert(key) {
                        continue;
                    }
                    let rel = mochi_core::ai::document_mounts::document_relative_path(
                        &ws_root,
                        &path.to_string_lossy(),
                    )
                    .to_lowercase();
                    let checked = !rel.is_empty() && mounted_rels.contains(&rel);
                    items.push(
                        MenuItem::new(
                            t.display_title(),
                            MenuAction::MountAiMessage(sid.into(), mid.into(), path.into()),
                        )
                        .checked(checked),
                    );
                }
                let has_tabs = !items.is_empty();
                let mut pick_item = MenuItem::new(
                    mochi_i18n::text("app.ai.messages.mount_other_documents"),
                    MenuAction::PickAiMessageDocuments(sid.into(), mid.into()),
                );
                if has_tabs {
                    pick_item = pick_item.separated();
                }
                items.push(pick_item);
                if self.overlays.menu_submenu_target.is_some() {
                    self.open_menu_submenu(items);
                } else if let Some(rect) = anchor {
                    self.overlays.menu =
                        Some(Menu::open_anchored(items, rect, self.renderer.viewport()));
                } else {
                    self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
                }
            }
            MessageAction::Delete => {
                if self.ai.panel.is_streaming() || self.ai.run.is_some() {
                    return;
                }
                let prepared = (|| -> anyhow::Result<_> {
                    let root = &self
                        .shell
                        .workspace()
                        .ok_or_else(|| {
                            anyhow::anyhow!(mochi_i18n::text("app.ai.messages.no_workspace"))
                        })?
                        .root;
                    let (c, _) = self.ai_message(sid, mid)?;
                    message_ops::Deletion::prepare(root, c, mid)
                })();
                match prepared {
                    Ok(plan) => {
                        self.pending_ai_delete = Some(plan);
                        self.overlays.dialog = Some(Dialog {
                            title: mochi_i18n::text("app.ai.messages.delete_round.title").into(),
                            description: mochi_i18n::text(
                                "app.ai.messages.delete_round.description",
                            )
                            .into(),
                            field: None,
                            fields: Vec::new(),
                            active_field: 0,
                            error: String::new(),
                            note: Some(
                                mochi_i18n::text("app.ai.messages.delete_round.note").into(),
                            ),
                            buttons: vec![
                                DialogButton {
                                    label: mochi_i18n::text("app.common.cancel").into(),
                                    kind: ButtonKind::Ghost,
                                    action: DialogAction::Dismiss,
                                },
                                DialogButton {
                                    label: mochi_i18n::text("app.ai.messages.delete_round.title")
                                        .into(),
                                    kind: ButtonKind::Danger,
                                    action: DialogAction::DeleteAiRound,
                                },
                            ],
                            dismiss: DialogAction::Dismiss,
                            hover: None,
                        });
                        self.focus = Focus::Dialog;
                    }
                    Err(e) => self.ai.panel.error = e.to_string(),
                }
            }
        }
    }
    pub(super) fn ai_confirm_delete_round(&mut self) {
        let result = (|| -> anyhow::Result<_> {
            anyhow::ensure!(
                !self.ai.panel.is_streaming() && self.ai.run.is_none(),
                mochi_i18n::text("app.ai.messages.reply_generating_retry")
            );
            let plan = self.pending_ai_delete.as_ref().ok_or_else(|| {
                anyhow::anyhow!(mochi_i18n::text("app.ai.messages.delete_request_expired"))
            })?;
            let root = &self
                .shell
                .workspace()
                .ok_or_else(|| {
                    anyhow::anyhow!(mochi_i18n::text("app.ai.messages.workspace_closed"))
                })?
                .root;
            let active = self.ai.panel.active.as_ref().ok_or_else(|| {
                anyhow::anyhow!(mochi_i18n::text("app.ai.messages.conversation_closed"))
            })?;
            plan.commit(root, active)?;
            Ok(plan.next.clone())
        })();
        match result {
            Ok(next) => {
                self.ai.panel.active = Some(next);
                self.ai_reset_message_view();
                self.ai.panel.located = None;
                self.ai.panel.locator_pending = None;
                self.ai.panel.hover_message = None;
                if let Some(svc) = self.ai_session_service() {
                    self.ai_apply_session_index(svc.load_index());
                }
                self.close_dialog();
                self.refresh_right_panel();
                self.state.status_text = mochi_i18n::text("app.ai.messages.round_deleted").into();
            }
            Err(e) => {
                if let Some(d) = self.overlays.dialog.as_mut() {
                    d.note = Some(
                        mochi_i18n::message(
                            "app.ai.messages.delete_failed",
                            &[("error", e.to_string())],
                        )
                        .into(),
                    );
                }
                self.ai.panel.error = e.to_string();
            }
        }
    }
    pub(super) fn ai_toggle_mount_message(&mut self, sid: &str, mid: &str, path: &Path) {
        if let Some(ws) = self.shell.workspace() {
            let svc = AiDocumentMountService::new(&ws.root);
            let rel = mochi_core::ai::document_mounts::document_relative_path(
                &ws.root.to_string_lossy(),
                &path.to_string_lossy(),
            )
            .to_lowercase();
            if let Some(existing) = svc.load().mounts.into_iter().find(|m| {
                m.session_id() == sid
                    && m.scope() == mochi_core::ai::document_mounts::MountScope::Message
                    && m.message_id() == Some(mid)
                    && m.object_url().is_none()
                    && m.document_relative_path().to_lowercase() == rel
            }) {
                if let Err(e) = svc.remove_mount(existing.id()) {
                    self.ai.panel.error = e.to_string();
                    self.show_global_error_in(
                        crate::ui::notifications::Category::Assistant,
                        e.to_string(),
                    );
                } else {
                    self.refresh_right_panel();
                    let msg = "已取消挂载到该文档";
                    self.state.status_text = msg.into();
                    self.show_global_feedback_in(
                        crate::ui::notifications::Category::Assistant,
                        status::NoticeKind::Silent,
                        msg,
                    );
                }
                return;
            }
        }
        self.ai_mount_message(sid, mid, &[path.to_path_buf()]);
    }
    pub(super) fn ai_mount_message(&mut self, sid: &str, mid: &str, paths: &[PathBuf]) {
        self.ai_activate_session_surface(sid);
        let result = (|| -> anyhow::Result<()> {
            let ws_root = self
                .shell
                .workspace()
                .ok_or_else(|| anyhow::anyhow!(mochi_i18n::text("app.ai.messages.no_workspace")))?
                .root
                .clone();
            let canonical_root = ws_root.canonicalize()?;
            let loaded_fallback;
            let (c, index) = match self.ai_message(sid, mid) {
                Ok(found) => found,
                Err(_) => {
                    loaded_fallback = self
                        .ai_session_service()
                        .and_then(|svc| svc.load_session(sid))
                        .ok_or_else(|| {
                            anyhow::anyhow!(mochi_i18n::text(
                                "app.ai.messages.conversation_changed_retry"
                            ))
                        })?;
                    let idx = loaded_fallback
                        .messages
                        .iter()
                        .position(|m| m.id() == Some(mid) && message_ops::actionable(m))
                        .ok_or_else(|| {
                            anyhow::anyhow!(mochi_i18n::text("app.ai.messages.reply_unavailable"))
                        })?;
                    (&loaded_fallback, idx)
                }
            };
            let question = c.messages[..index]
                .iter()
                .rev()
                .find(|m| m.role() == "user" && mochi_core::ai::locator::visible(m));
            let mut items = Vec::new();
            for path in paths {
                let target = path.canonicalize()?;
                anyhow::ensure!(
                    mochi_core::paths::path_is_within(&canonical_root, &target) && target.is_file(),
                    mochi_i18n::text("app.ai.messages.select_workspace_document")
                );
                let rel = target
                    .strip_prefix(&canonical_root)
                    .map(mochi_core::paths::forward_slash_path)
                    .unwrap_or_else(|_| {
                        mochi_core::ai::document_mounts::document_relative_path(
                            &canonical_root.to_string_lossy(),
                            &target.to_string_lossy(),
                        )
                    });
                let clean_path = mochi_core::paths::forward_slash_path(
                    &ws_root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)),
                );
                items.push(mochi_core::ai::document_mounts::CreateMountInput {
                    session_id: sid.into(),
                    scope: mochi_core::ai::document_mounts::MountScope::Message,
                    message_id: Some(mid.into()),
                    user_message_id: question.and_then(|m| m.id().map(str::to_owned)),
                    document_path: clean_path,
                    session_title: c.title.clone(),
                    snippet: message_ops::snippet(
                        question
                            .map(|m| m.content())
                            .unwrap_or(c.messages[index].content()),
                    ),
                    created_at: None,
                });
            }
            if !items.is_empty() {
                AiDocumentMountService::new(&ws_root).add_mounts(items)?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.refresh_right_panel();
                let msg = mochi_i18n::text("app.ai.messages.round_mounted");
                self.state.status_text = msg.into();
                self.show_global_feedback_in(
                    crate::ui::notifications::Category::Assistant,
                    status::NoticeKind::Silent,
                    msg,
                );
            }
            Err(e) => {
                self.ai.panel.error = e.to_string();
                self.show_global_error_in(
                    crate::ui::notifications::Category::Assistant,
                    e.to_string(),
                );
            }
        }
    }
    pub(super) fn ai_message_menu_items(
        sid: String,
        mid: String,
        streaming: bool,
        standalone: bool,
    ) -> Vec<MenuItem<MenuAction>> {
        let mut actions = Vec::with_capacity(4);
        if !standalone {
            actions.push(("app.ai.messages.action.insert", MessageAction::Insert));
        }
        actions.extend([
            ("app.menu.copy", MessageAction::Copy),
            ("app.ai.messages.delete_round.title", MessageAction::Delete),
            ("app.ai.messages.action.mount", MessageAction::Mount),
        ]);
        actions
            .into_iter()
            .map(|(label, action)| {
                MenuItem::new(
                    mochi_i18n::text(label),
                    MenuAction::AiMessage(sid.clone(), mid.clone(), action),
                )
                .disabled(action == MessageAction::Delete && streaming)
            })
            .collect()
    }

    pub(super) fn ai_message_context(&mut self, x: f32, y: f32) -> bool {
        if !((self.state.ai_panel_open && self.state.right_panel == RightPanel::Assistant)
            || self.state.view == WorkspaceView::MochiAi
            || self.ai.float.is_some())
        {
            return false;
        }
        let Some(index) = self.ai.layout.message_at(self.ai.panel.scroll, x, y) else {
            return false;
        };
        let Some((sid, mid)) = self
            .ai
            .layout
            .messages
            .get(index)
            .and_then(|m| m.action_target.clone())
        else {
            return false;
        };
        let items = if self.ai.panel.external_read_only.is_some() {
            vec![MenuItem::new(
                mochi_i18n::text("app.menu.copy"),
                MenuAction::AiMessage(sid, mid, MessageAction::Copy),
            )]
        } else {
            Self::ai_message_menu_items(
                sid,
                mid,
                self.ai.panel.is_streaming(),
                self.ai.layout.standalone,
            )
        };
        self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
        true
    }
}

#[cfg(test)]
mod copy_tests {
    use super::*;
    #[test]
    fn failed_copy_never_deletes_cut_text_from_field_or_document() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.focus = Focus::AiInput;
            app.ai.panel.input.set_text("不能丢失中文😀");
            app.ai.panel.input.buffer.select_all();
            assert!(app.clipboard_copy_with(true, |_| false));
            assert_eq!(app.ai.panel.input.text(), "不能丢失中文😀");
            assert!(app.clipboard_copy_with(true, |_| true));
            assert_eq!(app.ai.panel.input.text(), "");
            app.shell.open_workspace(&root, || {}).unwrap();
            let file = root.join("知识库").join("剪切.md");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "# 原文\r\n\r\n保留内容").unwrap();
            app.shell.open_file(&file);
            app.sync_state();
            app.state.view = WorkspaceView::Editor;
            app.focus = Focus::Main;
            app.editor_engaged = true;
            app.shell.active_buffer_mut().unwrap().select_all();
            assert!(app.clipboard_copy_with(true, |_| false));
            assert_eq!(
                app.shell.active_buffer_mut().unwrap().text(),
                "# 原文\r\n\r\n保留内容"
            );
            assert!(app.shell.active_buffer_mut().unwrap().has_selection());
            assert_eq!(
                std::fs::read_to_string(&file).unwrap(),
                "# 原文\r\n\r\n保留内容"
            );
        }
    }
    #[test]
    fn copy_controller_delivers_payload_and_reports_sink_failure_without_os_clipboard() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.ai.panel.active = Some(AiConversation {
                id: "s".into(),
                messages: vec![mochi_core::ai::session::AiStoredMessage::new(
                    "assistant",
                    "$$x^2$$",
                )],
                ..Default::default()
            });
            app.ai.layout =
                assistant::layout(&app.ai.panel, Rect::from_size(0.0, 0.0, 420.0, 600.0));
            assert!(app.ai_content_copy_with(0, 0, |p| {
                assert_eq!(p.text, "x^2");
                assert!(p.html.is_none());
                true
            }));
            assert!(app.status_bar.toast.message.is_empty());
            assert!(app.status_bar.timer.is_none());
            assert!(!app.ai_content_copy_with(0, 0, |_| false));
            assert!(app.status_bar.toast.message.contains("失败"));
            app.ai.panel.active.as_mut().unwrap().id = "changed".into();
            assert!(!app.ai_content_copy_with(0, 0, |_| panic!(
                "stale content must never reach clipboard sink"
            )));
            assert!(app.status_bar.toast.message.contains("回复已变化"));
        }
    }
}

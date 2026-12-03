//! 会话合并卡片只处理该组仍待批准的文档修改，复用文件审批校验与领取流程。
use super::*;
use mochi_core::ai::agent_inbox::InboxEntry;

fn matches_displayed_edit(value: &serde_json::Value, entry: &InboxEntry) -> bool {
    let Ok(edit) =
        serde_json::from_value::<mochi_core::document_range::PendingDocumentEdit>(value.clone())
    else {
        return false;
    };
    if !mochi_core::paths::to_forward_slashes(&edit.path)
        .eq_ignore_ascii_case(&mochi_core::paths::to_forward_slashes(entry.path()))
    {
        return false;
    }
    let (Some(baseline), Some(proposed)) = (entry.previous_content(), entry.content()) else {
        return false;
    };
    mochi_core::document_range::apply_document_edit(baseline, &edit).is_ok_and(|content| {
        mochi_core::document_range::normalize_text(&content)
            == mochi_core::document_range::normalize_text(proposed)
    })
}

fn proposal_groups(entries: Vec<InboxEntry>) -> Vec<Vec<InboxEntry>> {
    let mut groups: Vec<Vec<InboxEntry>> = Vec::new();
    for entry in entries {
        let key = mochi_core::paths::to_forward_slashes(entry.path()).to_lowercase();
        if let Some(group) = groups.iter_mut().find(|group| {
            mochi_core::paths::to_forward_slashes(group[0].path()).to_lowercase() == key
                && group[0].previous_content() == entry.previous_content()
        }) {
            group.push(entry);
        } else {
            groups.push(vec![entry]);
        }
    }
    groups
}

impl App {
    pub(super) fn ai_pending_edit_group_action(&mut self, index: usize, approve: bool) {
        // A pending backup belongs to the already approved card. A repeated
        // button event must not replace its review, cancel it, or enqueue again.
        if self.commands.approval_backup_job.is_some() || self.commands.approval_bulk.is_some() {
            return;
        }
        if self.ai_generation_active() || self.commands.review.is_some() {
            self.ai.panel.error =
                mochi_i18n::text("app.ai.edit_approvals.finish_current_first").into();
            return;
        }
        // 不信任上次布局里缓存的状态，避免切换会话或其他窗口处理后重复批准。
        let Some(group) = self.ai.panel.active.as_ref().and_then(|conversation| {
            let records = conversation
                .messages
                .iter()
                .filter(|message| mochi_core::ai::locator::visible(message))
                .collect::<Vec<_>>();
            assistant::context::pending_edit_groups(&records)
                .into_iter()
                .find(|group| group.anchor_index == index)
        }) else {
            return;
        };
        if let Some(rendered) = self
            .ai
            .layout
            .messages
            .get(index)
            .and_then(|message| message.pending_edit_group.as_ref())
        {
            let same_items = rendered.items.len() == group.items.len()
                && rendered
                    .items
                    .iter()
                    .zip(&group.items)
                    .all(|(old, current)| {
                        [
                            "id",
                            "inboxId",
                            "operationId",
                            "path",
                            "startLine",
                            "endLine",
                            "oldText",
                            "newText",
                            "originalHash",
                        ]
                        .iter()
                        .all(|key| old.value.get(*key) == current.value.get(*key))
                    });
            if !same_items {
                self.ai.panel.error =
                    mochi_i18n::text("app.ai.edit_approvals.proposals_changed").into();
                return;
            }
        }
        let Some(root) = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
        else {
            self.ai.panel.error =
                mochi_i18n::text("app.ai.edit_approvals.workspace_required").into();
            return;
        };
        let service = AgentInboxService::new(&root);
        let pending = service.list_pending();
        let mut entries = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut unavailable = 0;
        for item in group.items.iter().filter(|item| item.status() == "pending") {
            let entry = item.inbox_id().and_then(|id| service.find(id)).or_else(|| {
                pending
                    .iter()
                    .find(|entry| {
                        item.operation_id().is_some_and(|id| {
                            entry.to_value()["operation"]["id"].as_str() == Some(id)
                        })
                    })
                    .cloned()
            });
            let Some(entry) = entry else {
                unavailable += 1;
                if let Some(id) = item.inbox_id() {
                    self.ai_set_pending_edit_status(
                        id,
                        "error",
                        Some(mochi_i18n::text(
                            "app.ai.edit_approvals.inbox_entry_missing",
                        )),
                    );
                }
                continue;
            };
            if !entry.is_pending() {
                let value = entry.to_value();
                self.ai_set_pending_edit_status(
                    entry.id(),
                    entry.status(),
                    value["operation"]["error"].as_str(),
                );
                continue;
            }
            let operation = entry.to_value();
            let is_range = entry.kind() == "overwrite"
                && (operation["operation"]["reason"] == "document-range"
                    || operation["operation"].get("documentEdit").is_some());
            let same_operation = item
                .operation_id()
                .is_none_or(|id| operation["operation"]["id"].as_str() == Some(id));
            if !is_range || !same_operation || !matches_displayed_edit(&item.value, &entry) {
                unavailable += 1;
                self.ai_set_pending_edit_status(
                    entry.id(),
                    "error",
                    Some(mochi_i18n::text("app.ai.edit_approvals.proposal_mismatch")),
                );
                continue;
            }
            if seen.insert(entry.id().to_owned()) {
                entries.push(entry);
            }
        }

        if approve {
            let groups = proposal_groups(entries);
            let all_ids = groups
                .iter()
                .flatten()
                .map(|entry| entry.id().to_owned())
                .collect::<Vec<_>>();
            if groups.is_empty() {
                self.ai_finish_pending_edit_group_approval(&all_ids, &[], unavailable, None);
            } else {
                self.ai.panel.error.clear();
                // This button already approves exactly these displayed items.
                // The existing queue backs up and commits each document in turn;
                // a still-pending worker is not an error or a new confirmation.
                self.queue_ai_pending_edit_approval_groups(groups, all_ids, unavailable);
            }
            return;
        }

        let mut succeeded = 0;
        let mut failed = unavailable;
        let mut first_error = None;
        for entries in proposal_groups(entries) {
            let ids = entries
                .iter()
                .map(|entry| entry.id().to_owned())
                .collect::<Vec<_>>();
            if let Err(error) = self.reject_inbox_approval_entries(&entries) {
                let status = if error.conflict { "conflict" } else { "error" };
                if let Err(resolve_error) =
                    service.resolve_many_if_status(&ids, "pending", status, Some(&error.message))
                {
                    first_error.get_or_insert(mochi_i18n::message(
                        "app.ai.edit_approvals.record_status_failed",
                        &[
                            ("error", error.message),
                            ("status_error", resolve_error.to_string()),
                        ],
                    ));
                } else {
                    first_error.get_or_insert(error.message);
                }
            }
            for id in ids {
                let entry = service.find(&id);
                let status = entry.as_ref().map_or("error", InboxEntry::status);
                let value = entry.as_ref().map(InboxEntry::to_value);
                let error = value
                    .as_ref()
                    .and_then(|value| value["operation"]["error"].as_str());
                if status == "rejected" {
                    succeeded += 1;
                } else {
                    failed += 1;
                }
                self.ai_set_pending_edit_status(&id, status, error);
            }
        }
        self.refresh_right_panel();
        self.state.status_text = mochi_i18n::message(
            "app.ai.edit_approvals.rejected_summary",
            &[
                ("succeeded", succeeded.to_string()),
                ("failed", failed.to_string()),
            ],
        );
        self.ai.panel.error = if failed > 0 {
            mochi_i18n::message(
                "app.ai.edit_approvals.summary_with_error",
                &[
                    ("summary", self.state.status_text.clone()),
                    (
                        "error",
                        first_error.unwrap_or_else(|| {
                            mochi_i18n::text("app.ai.edit_approvals.check_card_status").into()
                        }),
                    ),
                ],
            )
        } else {
            String::new()
        };
    }

    /// Complete only the card that supplied the queue's immutable entry IDs.
    /// On failure, entries in later documents remain pending for another action.
    pub(super) fn ai_finish_pending_edit_group_approval(
        &mut self,
        all_ids: &[String],
        current_ids: &[String],
        unavailable: usize,
        failure: Option<&str>,
    ) {
        let Some(root) = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
        else {
            self.ai.panel.error =
                mochi_i18n::text("app.ai.edit_approvals.workspace_required").into();
            return;
        };
        let service = AgentInboxService::new(&root);
        let mut first_error = failure.map(str::to_owned);
        if let Some(error) = failure {
            let status = if self
                .commands
                .review
                .as_ref()
                .is_some_and(|review| review.conflict)
            {
                "conflict"
            } else {
                "error"
            };
            // Never overwrite a claim or a final status from another executor.
            if let Err(resolve_error) =
                service.resolve_many_if_status(current_ids, "pending", status, Some(error))
            {
                first_error = Some(mochi_i18n::message(
                    "app.ai.edit_approvals.record_status_failed",
                    &[
                        ("error", error.to_owned()),
                        ("status_error", resolve_error.to_string()),
                    ],
                ));
            }
        }
        let mut succeeded = 0;
        let mut failed = unavailable;
        for id in all_ids {
            let entry = service.find(id);
            let status = entry.as_ref().map_or("error", InboxEntry::status);
            let value = entry.as_ref().map(InboxEntry::to_value);
            let error = value
                .as_ref()
                .and_then(|value| value["operation"]["error"].as_str());
            if status == "applied" {
                succeeded += 1;
            } else {
                failed += 1;
            }
            if let Some(error) = error {
                first_error.get_or_insert_with(|| error.to_owned());
            }
            self.ai_set_pending_edit_status(id, status, error);
        }
        self.refresh_right_panel();
        self.state.status_text = mochi_i18n::message(
            "app.ai.edit_approvals.applied_summary",
            &[
                ("succeeded", succeeded.to_string()),
                ("failed", failed.to_string()),
            ],
        );
        self.ai.panel.error = if failed > 0 {
            mochi_i18n::message(
                "app.ai.edit_approvals.summary_with_error",
                &[
                    ("summary", self.state.status_text.clone()),
                    (
                        "error",
                        first_error.unwrap_or_else(|| {
                            mochi_i18n::text("app.ai.edit_approvals.check_card_status").into()
                        }),
                    ),
                ],
            )
        } else {
            String::new()
        };
        if succeeded > 0 && failed == 0 {
            let message = self.state.status_text.clone();
            self.show_global_notice_in(crate::ui::notifications::Category::Assistant, message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::document_range;

    struct Fixture {
        app: App,
        root: PathBuf,
        path: PathBuf,
        _cleanup: tempfile::TempDir,
    }
    // 字段按声明顺序释放，让 App 先关闭数据库、监听器并保存设置。
    impl Fixture {
        fn new() -> Self {
            let root_dir = tempfile::tempdir().unwrap();
            let root = root_dir.path().to_path_buf();
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.setup_ai(HWND::default(), &root);
            let path = root.join("note.mc");
            std::fs::write(&path, "# Title\n## A\n## A\nbody\n").unwrap();
            assert!(app.shell.open_file(&path));
            app.ai.panel.active = Some(AiConversation {
                id: "approval-test".into(),
                title: "审批测试".into(),
                created_at: 1,
                updated_at: 1,
                messages: vec![AiStoredMessage::new("user", "调整标题")],
            });
            Self {
                app,
                _cleanup: root_dir,
                root,
                path,
            }
        }
        fn queue(&mut self, line: usize, replacement: &str) -> String {
            self.queue_path(&self.path.clone(), line, replacement)
        }
        fn queue_path(&mut self, path: &Path, line: usize, replacement: &str) -> String {
            let baseline = std::fs::read_to_string(path).unwrap();
            let id = format!("test-op-{}", mochi_core::paths::random_base36(8));
            let proposed = document_range::replace_line_range(&baseline, line, line, replacement);
            let entry = AgentInboxService::new(&self.root)
                .add(
                    serde_json::json!({
                        "id":id, "kind":"overwrite", "path":path, "reason":"document-range",
                        "title":"标题修改", "summary":"调整标题", "status":"pending",
                        "previousContent":baseline, "content":proposed,
                    }),
                    None,
                    Some("test"),
                )
                .unwrap();
            let mut message = AiStoredMessage::new("assistant", "建议修改");
            message.set("id", serde_json::json!(id));
            message.set("pendingEdit", serde_json::json!({
                "id":id, "operationId":id, "inboxId":entry.id(), "path":path,
                "startLine":line, "endLine":line, "summary":"调整标题", "status":"pending",
                "oldText":document_range::line_range_text(&baseline,line,line), "newText":replacement,
                "originalHash":document_range::hash_text(&document_range::line_range_text(&baseline,line,line))
            }));
            self.app
                .ai
                .panel
                .active
                .as_mut()
                .unwrap()
                .messages
                .push(message);
            entry.id().to_owned()
        }
    }
    #[test]
    fn group_approval_applies_only_current_turn_once_and_preserves_other_pending_groups() {
        let mut f = Fixture::new();
        let first = f.queue(2, "### A");
        let second = f.queue(3, "### A");
        f.app
            .ai
            .panel
            .active
            .as_mut()
            .unwrap()
            .messages
            .push(AiStoredMessage::new("user", "另一个任务"));
        let other_turn = f.queue(4, "changed body");
        f.app.ai_pending_edit_group_action(1, true);
        f.app.drain_document_approval_backup_for_tests();
        assert_eq!(
            std::fs::read_to_string(&f.path).unwrap(),
            "# Title\n### A\n### A\nbody\n"
        );
        let inbox = AgentInboxService::new(&f.root);
        assert_eq!(inbox.find(&first).unwrap().status(), "applied");
        assert_eq!(inbox.find(&second).unwrap().status(), "applied");
        assert_eq!(inbox.find(&other_turn).unwrap().status(), "pending");
        f.app.ai_pending_edit_group_action(1, true);
        f.app.drain_document_approval_backup_for_tests();
        assert_eq!(inbox.find(&other_turn).unwrap().status(), "pending");
        f.app.ai_pending_edit_group_action(4, true);
        f.app.drain_document_approval_backup_for_tests();
        assert_eq!(
            std::fs::read_to_string(&f.path).unwrap(),
            "# Title\n### A\n### A\nchanged body\n"
        );
        assert!(f.app.ai.panel.error.is_empty(), "{}", f.app.ai.panel.error);
    }

    #[test]
    fn one_card_approves_two_documents_serially_and_ignores_a_duplicate_click() {
        let mut f = Fixture::new();
        let first_original = std::fs::read_to_string(&f.path).unwrap();
        let second_path = f.root.join("second.md");
        let second_original = "# Other\r\n## B\r\nbody\r\n";
        std::fs::write(&second_path, second_original).unwrap();
        let first = f.queue(2, "### A");
        let second = f.queue_path(&second_path, 2, "### B");
        let inbox = AgentInboxService::new(&f.root);
        f.app.ai_pending_edit_group_action(1, true);
        assert!(f.app.commands.approval_backup_job.is_some());
        assert!(f.app.commands.approval_bulk.is_some());
        let generation = f.app.commands.approval_generation;
        f.app.ai_pending_edit_group_action(1, true);
        assert_eq!(f.app.commands.approval_generation, generation);
        assert_eq!(inbox.find(&first).unwrap().status(), "pending");
        assert_eq!(inbox.find(&second).unwrap().status(), "pending");
        f.app.drain_document_approval_backup_for_tests();
        assert_eq!(
            std::fs::read_to_string(&f.path).unwrap(),
            "# Title\n### A\n## A\nbody\n"
        );
        assert_eq!(
            std::fs::read_to_string(&second_path).unwrap(),
            "# Other\r\n### B\r\nbody\r\n"
        );
        assert_eq!(inbox.find(&first).unwrap().status(), "applied");
        assert_eq!(inbox.find(&second).unwrap().status(), "applied");
        assert!(f.app.commands.review.is_none());
        assert!(f.app.commands.approval_bulk.is_none());
        assert!(f.app.ai.panel.error.is_empty(), "{}", f.app.ai.panel.error);
        let backups = mochi_core::document_backup::DocumentBackupService::new(&f.root).unwrap();
        let first_history = backups.list(&f.path).unwrap();
        let second_history = backups.list(&second_path).unwrap();
        assert_eq!(first_history.len(), 1);
        assert_eq!(second_history.len(), 1);
        assert_eq!(
            std::fs::read_to_string(&first_history[0].backup_path).unwrap(),
            first_original
        );
        assert_eq!(
            std::fs::read_to_string(&second_history[0].backup_path).unwrap(),
            second_original
        );
        f.app.ai_pending_edit_group_action(1, true);
        f.app.drain_document_approval_backup_for_tests();
        assert_eq!(backups.list(&f.path).unwrap().len(), 1);
        assert_eq!(backups.list(&second_path).unwrap().len(), 1);
    }

    #[test]
    fn group_rejection_and_conflict_do_not_write_any_target() {
        let mut f = Fixture::new();
        let first = f.queue(2, "### A");
        let second = f.queue(3, "### A");
        let source = std::fs::read_to_string(&f.path).unwrap();
        f.app.ai_pending_edit_group_action(1, false);
        let inbox = AgentInboxService::new(&f.root);
        assert_eq!(inbox.find(&first).unwrap().status(), "rejected");
        assert_eq!(inbox.find(&second).unwrap().status(), "rejected");
        assert_eq!(std::fs::read_to_string(&f.path).unwrap(), source);
        f.app
            .ai
            .panel
            .active
            .as_mut()
            .unwrap()
            .messages
            .push(AiStoredMessage::new("user", "新修改"));
        let stale = f.queue(2, "### stale");
        let current = source.replacen("## A", "用户修改", 1);
        std::fs::write(&f.path, &current).unwrap();
        f.app.shell.accept_written_text(&f.path, &current);
        f.app.ai_pending_edit_group_action(4, true);
        f.app.drain_document_approval_backup_for_tests();
        assert_eq!(std::fs::read_to_string(&f.path).unwrap(), current);
        assert!(matches!(
            inbox.find(&stale).unwrap().status(),
            "conflict" | "error"
        ));
        assert!(!f.app.ai.panel.error.is_empty());
    }

    #[test]
    fn a_changed_inbox_payload_cannot_be_approved_through_an_old_card() {
        let mut f = Fixture::new();
        let id = f.queue(2, "### A");
        let source = std::fs::read_to_string(&f.path).unwrap();
        let inbox = AgentInboxService::new(&f.root);
        let mut changed = inbox.find(&id).unwrap().to_value();
        changed["operation"]["content"] =
            serde_json::json!(source.replace("body", "unapproved body"));
        inbox.remove(&id).unwrap();
        inbox.add_raw(&changed).unwrap();
        f.app.ai_pending_edit_group_action(1, true);
        f.app.drain_document_approval_backup_for_tests();
        assert_eq!(std::fs::read_to_string(&f.path).unwrap(), source);
        assert_eq!(inbox.find(&id).unwrap().status(), "pending");
        assert!(!f.app.ai.panel.error.is_empty());
    }

    #[test]
    fn a_stale_group_button_cannot_approve_newly_added_items() {
        let mut f = Fixture::new();
        let first = f.queue(2, "### A");
        f.app.ai.layout = assistant::layout(
            &f.app.ai.panel,
            crate::ui::layout::Rect::from_size(0.0, 0.0, 440.0, 800.0),
        );
        let extra = f.queue(3, "### A");
        let source = std::fs::read_to_string(&f.path).unwrap();
        f.app.ai_pending_edit_group_action(1, true);
        f.app.drain_document_approval_backup_for_tests();
        assert_eq!(std::fs::read_to_string(&f.path).unwrap(), source);
        let inbox = AgentInboxService::new(&f.root);
        assert_eq!(inbox.find(&first).unwrap().status(), "pending");
        assert_eq!(inbox.find(&extra).unwrap().status(), "pending");
        assert!(!f.app.ai.panel.error.is_empty());
    }
}

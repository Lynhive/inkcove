//! 文件提案必须与当前缓冲区和磁盘基准相符；先展示完整变更，再按用户批准执行。
use super::*;

mod backup;
mod base_proposals;
mod current_text;
mod disk_snapshot;
mod range_edits;
use base_proposals::merge_base_proposals;
use disk_snapshot::approval_disk_snapshot;
use mochi_core::ai::agent_inbox::InboxEntry;
use range_edits::{is_range_proposal, merge_range_proposals, proposal_disk_conflict};

#[derive(Clone, Debug)]
pub(super) struct ApprovalFailure {
    pub(super) message: String,
    pub(super) conflict: bool,
}

impl From<String> for ApprovalFailure {
    fn from(message: String) -> Self {
        Self {
            message,
            conflict: false,
        }
    }
}

impl From<&str> for ApprovalFailure {
    fn from(message: &str) -> Self {
        Self {
            message: message.to_owned(),
            conflict: false,
        }
    }
}

impl std::fmt::Display for ApprovalFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn block_proposal(
    entry: &InboxEntry,
) -> std::result::Result<mochi_core::ai::tools::host::BlockEditProposal, String> {
    let value = entry.to_value();
    let edit: mochi_core::ai::tools::host::BlockEditProposal =
        serde_json::from_value(value["operation"]["blockEdit"].clone()).map_err(|e| {
            mochi_i18n::message(
                "app.file_approval.block_invalid",
                &[("error", e.to_string())],
            )
        })?;
    if edit.path != entry.path() {
        return Err(mochi_i18n::text("app.file_approval.block_path_mismatch").into());
    }
    if mochi_blocks::model::hash_content(&edit.old_text) != edit.original_hash {
        return Err(mochi_i18n::text("app.file_approval.block_hash_invalid").into());
    }
    Ok(edit)
}

fn block_writeback_source(
    entry: &InboxEntry,
    current: &str,
) -> std::result::Result<String, String> {
    let edit = block_proposal(entry)?;
    let document =
        mochi_core::document_blocks::document_from_source(Path::new(entry.path()), current)
            .map_err(|e| e.to_string())?;
    if !document.has_persisted_ids() {
        return Err(mochi_i18n::text("app.file_approval.block_ids_changed").into());
    }
    mochi_core::document_blocks::replace_block(
        &document,
        &edit.block_id,
        &edit.original_hash,
        &edit.new_text,
    )
    .map(|next| next.source().to_owned())
    .map_err(|e| {
        mochi_i18n::message(
            "app.file_approval.block_content_changed",
            &[("error", e.to_string())],
        )
    })
}

fn approval_path_identity(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let normalized = mochi_core::paths::forward_slash_path(&resolved);
    if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

fn same_approval_paths(left: &Path, right: &Path) -> bool {
    approval_path_identity(left) == approval_path_identity(right)
}

fn same_approval_path(left: &str, right: &str) -> bool {
    same_approval_paths(Path::new(left), Path::new(right))
}

fn same_proposal_content(path: &str, left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    if !path.to_ascii_lowercase().ends_with(".mcb") {
        return false;
    }
    // Compare JSON directly so no unknown field can disappear during parsing.
    let normalize = |source: &str| -> Option<serde_json::Value> {
        let mut value: serde_json::Value = serde_json::from_str(source).ok()?;
        let object = value.as_object_mut()?;
        object.remove("activeTableId");
        for table in object.get_mut("tables")?.as_array_mut()? {
            table.as_object_mut()?.remove("activeViewId");
        }
        Some(value)
    };
    match (normalize(left), normalize(right)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// 只有目标文件不存在时，`file_write` 才会用 `kind: write` 且不带
/// `previousContent`。与 `overwrite` 区分开，让缺少基准的旧版覆盖提案
/// 保持原有行为。
fn is_new_file_proposal(entry: &InboxEntry) -> bool {
    entry.kind() == "write" && entry.previous_content().is_none()
}

fn new_file_target_is_present(
    entries: &[InboxEntry],
    current: Option<&str>,
    disk: Option<&[u8]>,
) -> bool {
    entries.iter().any(is_new_file_proposal) && (current.is_some() || disk.is_some())
}

fn new_file_target_error() -> String {
    mochi_i18n::text("app.file_approval.new_file_target_changed").into()
}

fn approval_payload(entry: &InboxEntry) -> serde_json::Value {
    let mut value = entry.to_value();
    if let Some(operation) = value
        .get_mut("operation")
        .and_then(serde_json::Value::as_object_mut)
    {
        operation.remove("status");
        operation.remove("error");
        operation.remove("approvalClaimToken");
        operation.remove("approvalClaimedAt");
    }
    value
}

fn claimed_proposals_match(expected: &[InboxEntry], claimed: &[InboxEntry]) -> bool {
    expected.len() == claimed.len()
        && expected.iter().all(|entry| {
            claimed.iter().any(|candidate| {
                candidate.id() == entry.id()
                    && approval_payload(candidate) == approval_payload(entry)
            })
        })
}

fn merge_block_proposals(
    entries: &[InboxEntry],
    current: &str,
) -> std::result::Result<String, String> {
    let mut merged = current.to_owned();
    for entry in entries {
        merged = block_writeback_source(entry, &merged)?;
    }
    Ok(merged)
}
impl App {
    pub(super) fn prepare_file_deletion(&mut self, path: &Path) -> bool {
        if self.shell.is_mapped_folder_root(path) {
            self.show_global_error_in(
                crate::ui::notifications::Category::Assistant,
                mochi_i18n::text("app.file_approval.delete_path_forbidden"),
            );
            return false;
        }
        let valid = self
            .shell
            .workspace()
            .and_then(|w| w.root.canonicalize().ok())
            .zip(path.canonicalize().ok())
            .is_some_and(|(root, target)| {
                !mochi_core::paths::paths_equal(&root, &target)
                    && mochi_core::paths::path_is_within(&root, &target)
            });
        if !valid {
            self.show_global_error_in(
                crate::ui::notifications::Category::Assistant,
                mochi_i18n::text("app.file_approval.delete_path_forbidden"),
            );
            return false;
        }
        let indices = self
            .shell
            .tabs()
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.dirty() && t.path().is_some_and(|p| p == path || p.starts_with(path))
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        for i in indices {
            if !self.shell.save_tab(i) {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Assistant,
                    mochi_i18n::text("app.file_approval.delete_save_incomplete"),
                );
                return false;
            }
        }
        self.ai_cancel();
        self.editor_ai.invalidate();
        true
    }
    fn validate_file_proposal(&self, entry: &InboxEntry) -> std::result::Result<(), String> {
        let host = self
            .ai
            .host
            .as_ref()
            .ok_or_else(|| mochi_i18n::text("app.file_approval.host_unavailable"))?;
        let root = self
            .shell
            .workspace()
            .ok_or_else(|| mochi_i18n::text("app.file_approval.workspace_unavailable"))?
            .root
            .canonicalize()
            .map_err(|error| {
                mochi_i18n::message(
                    "app.file_approval.workspace_path_failed",
                    &[("error", error.to_string())],
                )
            })?;
        let action = if matches!(entry.kind(), "delete-file" | "delete-folder") {
            mochi_core::ai::permission::AiToolAction::DeleteFile
        } else {
            mochi_core::ai::permission::AiToolAction::WriteFile
        };
        for raw in std::iter::once(entry.path()).chain(entry.new_path()) {
            let path = Path::new(raw);
            if !path.is_absolute() {
                return Err(mochi_i18n::text("app.file_approval.absolute_path_required").into());
            }
            mochi_core::ai::tools::host::resolve_workspace_path(
                host.as_ref(),
                Some(raw),
                Default::default(),
            )
            .map_err(|error| {
                mochi_i18n::message(
                    "app.file_approval.path_validation_failed",
                    &[("error", error.to_string())],
                )
            })?;
            let mut ancestor = path;
            while !ancestor.exists() {
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| mochi_i18n::text("app.file_approval.invalid_path"))?;
            }
            let resolved = ancestor.canonicalize().map_err(|error| {
                mochi_i18n::message(
                    "app.file_approval.path_validation_failed",
                    &[("error", error.to_string())],
                )
            })?;
            if !mochi_core::paths::path_is_within(&root, &resolved)
                || (path.exists() && mochi_core::paths::paths_equal(&resolved, &root))
            {
                return Err(mochi_i18n::text("app.file_approval.path_outside_workspace").into());
            }
            self.ai
                .permissions
                .as_ref()
                .ok_or_else(|| mochi_i18n::text("app.file_approval.permission_unavailable"))?
                .assert_tool_action_allowed(action, Some(raw))
                .map_err(|error| {
                    mochi_i18n::message(
                        "app.file_approval.permission_check_failed",
                        &[("error", error.to_string())],
                    )
                })?;
        }
        if !matches!(
            entry.kind(),
            "write"
                | "overwrite"
                | "create-folder"
                | "block-edit"
                | "delete-file"
                | "delete-folder"
                | "rename"
        ) {
            return Err(mochi_i18n::text("app.file_approval.unsupported_kind").into());
        }
        if matches!(entry.kind(), "write" | "overwrite") && entry.content().is_none() {
            return Err(mochi_i18n::text("app.file_approval.content_missing").into());
        }
        if entry.kind() == "block-edit" {
            block_proposal(entry)?;
        }
        if matches!(entry.kind(), "write" | "overwrite")
            && Path::new(entry.path())
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mm"))
        {
            mochi_core::mindmap::parse(entry.content().unwrap()).map_err(|error| {
                mochi_i18n::message(
                    "app.file_approval.mind_map_invalid",
                    &[("error", error.to_string())],
                )
            })?;
        }
        if matches!(entry.kind(), "write" | "overwrite")
            && Path::new(entry.path())
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mcb"))
        {
            mochi_core::base::parse_base_document(entry.content().unwrap()).map_err(|error| {
                mochi_i18n::message(
                    "app.file_approval.base_invalid",
                    &[("error", error.to_string())],
                )
            })?;
        }
        Ok(())
    }
    pub(super) fn review_file_proposal(&mut self, entry: InboxEntry) {
        self.review_file_proposals(vec![entry]);
    }

    pub(super) fn review_file_proposals(&mut self, entries: Vec<InboxEntry>) {
        self.cancel_document_approval_backup();
        self.review_file_proposals_inner(entries);
    }

    fn review_file_proposals_inner(&mut self, entries: Vec<InboxEntry>) -> bool {
        self.commands.approval_generation = self.commands.approval_generation.wrapping_add(1);
        self.commands.approval_backup_job = None;
        self.commands.approval_backup_ticket = None;
        let Some(first) = entries.first() else {
            return false;
        };
        if !self.commit_title() || !self.commit_table_cell() {
            return false;
        }
        let same_path = entries
            .iter()
            .all(|entry| same_approval_path(entry.path(), first.path()));
        let mut error = if same_path {
            entries
                .iter()
                .find_map(|entry| self.validate_file_proposal(entry).err())
        } else {
            Some(mochi_i18n::text("app.file_approval.same_document_only").into())
        };
        let current = if error.is_none() {
            self.current_proposal_text(Path::new(first.path()))
        } else {
            None
        };
        let disk = if error.is_none() {
            match approval_disk_snapshot(Path::new(first.path())) {
                Ok(snapshot) => snapshot,
                Err(snapshot_error) => {
                    error = Some(snapshot_error);
                    None
                }
            }
        } else {
            None
        };
        let block_error = if entries.len() == 1 && first.kind() == "block-edit" && error.is_none() {
            current
                .as_deref()
                .ok_or_else(|| mochi_i18n::text("app.file_approval.document_unreadable").to_owned())
                .and_then(|source| block_writeback_source(first, source))
                .err()
                .or_else(|| proposal_disk_conflict(self, first, disk.as_deref()))
        } else {
            None
        };
        let block_conflict =
            first.kind() == "block-edit" && current.is_some() && block_error.is_some();
        let range_group = entries.iter().all(is_range_proposal);
        let conflict = entries.len() == 1
            && first.kind() != "block-edit"
            && !range_group
            && first.previous_content().is_some_and(|previous| {
                !current
                    .as_deref()
                    .is_some_and(|text| same_proposal_content(first.path(), previous, text))
            });
        let disk_conflict = entries
            .iter()
            .any(|entry| proposal_disk_conflict(self, entry, disk.as_deref()).is_some());
        let baseline_changed = entries.iter().any(|entry| {
            entry.previous_content().is_some_and(|previous| {
                !current
                    .as_deref()
                    .is_some_and(|text| same_proposal_content(entry.path(), previous, text))
            })
        });
        let create_target_present =
            new_file_target_is_present(&entries, current.as_deref(), disk.as_deref());
        let binary = entries.len() == 1
            && matches!(first.kind(), "write" | "overwrite")
            && disk.is_some()
            && current.is_none();
        let grouped = if (entries.len() > 1 || range_group) && error.is_none() {
            let source = current.as_deref().ok_or_else(|| {
                mochi_i18n::text("app.file_approval.document_unreadable").to_owned()
            });
            source.and_then(|source| {
                let kinds_are_blocks = entries.iter().all(|entry| entry.kind() == "block-edit");
                let kinds_are_writes = entries
                    .iter()
                    .all(|entry| matches!(entry.kind(), "write" | "overwrite"));
                if kinds_are_blocks || range_group {
                    if let Some(error) = proposal_disk_conflict(self, first, disk.as_deref()) {
                        Err(error)
                    } else if range_group {
                        merge_range_proposals(&entries, source)
                    } else {
                        merge_block_proposals(&entries, source)
                    }
                } else if kinds_are_writes && first.path().to_ascii_lowercase().ends_with(".mcb") {
                    merge_base_proposals(&entries, source)
                } else {
                    Err(mochi_i18n::text("app.file_approval.full_text_group_not_mergeable").into())
                }
            })
        } else {
            Ok(String::new())
        };
        let grouped_error = grouped.as_ref().err().cloned();
        let review_path = first.path().to_owned();
        let path_for_inline = Path::new(first.path()).to_path_buf();
        let entries_for_inline = if range_group {
            entries.clone()
        } else {
            Vec::new()
        };
        let mut review = crate::ui::command_review::State::files(entries, current, disk);
        if review.files.len() > 1 || range_group {
            review.proposed_text = grouped.ok();
        }
        if range_group {
            if let Some(proposed) = &review.proposed_text {
                review.field.set_text(&mochi_i18n::message(
                    "app.file_approval.range_preview",
                    &[
                        ("path", review_path.clone()),
                        ("count", review.files.len().to_string()),
                        (
                            "current",
                            review.base_text.as_deref().unwrap_or_default().to_owned(),
                        ),
                        ("proposed", proposed.clone()),
                    ],
                ));
                review.request.source = proposed.clone();
            }
        }
        review.error = error.or(block_error).or(grouped_error).unwrap_or_else(|| {
            if create_target_present {
                new_file_target_error()
            } else if conflict {
                mochi_i18n::text("app.file_approval.document_changed").into()
            } else if binary {
                mochi_i18n::text("app.file_approval.binary_overwrite_forbidden").into()
            } else {
                String::new()
            }
        });
        review.conflict = !review.error.is_empty()
            && (conflict
                || disk_conflict
                || baseline_changed
                || create_target_present
                || block_conflict);
        if !self.commands.approval_backup_suppress_review
            && range_group
            && review.error.is_empty()
            && !review.conflict
            && self.open_inline_diff_for_range_proposals(
                &path_for_inline,
                &entries_for_inline,
                review.base_text.as_deref().unwrap_or_default(),
            )
        {
            self.commands.pressed = None;
            return true;
        }
        self.commands.review = Some(review);
        self.commands.pressed = None;
        self.drag = None;
        true
    }

    fn fail_bulk_approval_if_active(&mut self, error: &str) {
        let Some(bulk) = self.commands.approval_bulk.take() else {
            return;
        };
        if let Some(ai_pending_edit) = bulk.ai_pending_edit {
            self.ai_finish_pending_edit_group_approval(
                &ai_pending_edit.ids,
                &bulk.current_ids,
                ai_pending_edit.unavailable,
                Some(error),
            );
            return;
        }
        if bulk.applied > 0 {
            self.show_global_error_in(
                crate::ui::notifications::Category::Assistant,
                mochi_i18n::message(
                    "app.file_approval.bulk_partial_failure",
                    &[
                        ("count", bulk.applied.to_string()),
                        ("error", error.to_owned()),
                    ],
                ),
            );
        }
    }

    fn advance_bulk_document_approvals(&mut self) {
        loop {
            let Some(entries) = self.commands.approval_bulk.as_mut().and_then(|bulk| {
                if bulk.remaining.is_empty() {
                    None
                } else {
                    Some(bulk.remaining.remove(0))
                }
            }) else {
                let Some(bulk) = self.commands.approval_bulk.take() else {
                    return;
                };
                if let Some(ai_pending_edit) = bulk.ai_pending_edit {
                    self.ai_finish_pending_edit_group_approval(
                        &ai_pending_edit.ids,
                        &[],
                        ai_pending_edit.unavailable,
                        None,
                    );
                    return;
                }
                self.state.status_text = if bulk.skipped > 0 {
                    mochi_i18n::message(
                        "app.file_approval.bulk_approved_with_skipped",
                        &[
                            ("applied", bulk.applied.to_string()),
                            ("skipped", bulk.skipped.to_string()),
                        ],
                    )
                } else {
                    mochi_i18n::message(
                        "app.file_approval.bulk_approved",
                        &[("count", bulk.applied.to_string())],
                    )
                };
                let message = self.state.status_text.clone();
                self.set_local_status(&message);
                return;
            };
            if let Some(bulk) = self.commands.approval_bulk.as_mut() {
                bulk.current_group_count = entries.len();
                bulk.current_ids = entries.iter().map(|entry| entry.id().to_owned()).collect();
            }
            self.commands.approval_backup_suppress_review = true;
            let reviewed = self.review_file_proposals_inner(entries);
            self.commands.approval_backup_suppress_review = false;
            if !reviewed {
                let error = self.state.status_text.clone();
                self.fail_bulk_approval_if_active(&error);
                return;
            }
            let review_error = self
                .commands
                .review
                .as_ref()
                .map(|review| review.error.clone())
                .unwrap_or_default();
            if !review_error.is_empty() {
                self.fail_bulk_approval_if_active(&review_error);
                return;
            }
            self.commands.approval_backup_suppress_review = true;
            self.apply_reviewed_file();
            self.commands.approval_backup_suppress_review = false;
            if self.commands.approval_backup_job.is_some() {
                return;
            }
            if self.commands.review.is_none() {
                if let Some(bulk) = self.commands.approval_bulk.as_mut() {
                    bulk.applied += bulk.current_group_count;
                    bulk.current_group_count = 0;
                }
                continue;
            }
            let error = self.state.status_text.clone();
            self.fail_bulk_approval_if_active(&error);
            return;
        }
    }

    /// 收件箱紧凑行上的对勾本身就是用户的批准。先对整个文档组做预检，
    /// 安全则立即执行；有冲突时保持详情对话框打开，并给出具体原因。
    pub(super) fn approve_file_proposals(&mut self, entries: Vec<InboxEntry>) -> bool {
        if self
            .commands
            .approval_backup_job
            .as_ref()
            .is_some_and(|job| {
                let same_workspace = self
                    .shell
                    .workspace()
                    .is_some_and(|workspace| workspace.root == job.context.root);
                job.context.entries == entries
                    && same_workspace
                    && (job.suspended_review.is_some()
                        || self.approval_backup_context_matches(&job.context))
            })
        {
            return false;
        }
        self.cancel_document_approval_backup();
        self.commands.approval_backup_suppress_review = true;
        self.review_file_proposals_inner(entries);
        self.commands.approval_backup_suppress_review = false;
        let Some(review) = self.commands.review.as_ref() else {
            return false;
        };
        if !review.error.is_empty() {
            return false;
        }
        self.commands.approval_backup_suppress_review = true;
        self.apply_reviewed_file();
        self.commands.approval_backup_suppress_review = false;
        self.commands.review.is_none() && self.commands.approval_backup_job.is_none()
    }

    pub(super) fn inbox_approval_group(&self, group_index: usize) -> Vec<InboxEntry> {
        let groups = inbox::groups(&self.panels.inbox);
        groups
            .get(group_index)
            .map(|group| {
                group
                    .indices
                    .iter()
                    .filter_map(|index| self.panels.inbox.entries.get(*index).cloned())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn open_inbox_approval_group(&mut self, group_index: usize) {
        let entries = self.inbox_approval_group(group_index);
        let Some(first) = entries.first() else {
            return;
        };
        match first.kind() {
            "native-shell-command" => self.review_command(first.id()),
            "native-document-export" => self.review_document_export(first.id()),
            _ => self.review_file_proposals(entries),
        }
    }

    pub(super) fn approve_inbox_approval_group(&mut self, group_index: usize) {
        let entries = self.inbox_approval_group(group_index);
        let Some(first) = entries.first() else {
            return;
        };
        if entries
            .iter()
            .all(|entry| matches!(entry.kind(), "write" | "overwrite" | "block-edit"))
        {
            if self.approve_file_proposals(entries) {
                let message = self.state.status_text.clone();
                self.set_local_status(&message);
            }
            return;
        }
        match first.kind() {
            "native-shell-command" => self.review_command(first.id()),
            "native-document-export" => {
                self.approve_document_export(first.id());
            }
            _ => self.review_file_proposals(entries),
        }
    }

    pub(super) fn reject_inbox_approval_entries(
        &mut self,
        entries: &[InboxEntry],
    ) -> std::result::Result<usize, ApprovalFailure> {
        let durable = entries
            .iter()
            .filter(|entry| {
                !matches!(
                    entry.kind(),
                    "native-document-export" | "native-shell-command"
                )
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut rejected = 0;
        if !durable.is_empty() {
            let root = self
                .shell
                .workspace()
                .map(|workspace| workspace.root.clone())
                .ok_or_else(|| mochi_i18n::text("app.file_approval.workspace_unavailable"))?;
            let ids = durable
                .iter()
                .map(|entry| entry.id().to_owned())
                .collect::<Vec<_>>();
            let service = AgentInboxService::new(root);
            let claimed = service
                .claim_many_pending(&ids)
                .map_err(|error| error.to_string())?;
            let claim_token = claimed
                .first()
                .and_then(InboxEntry::claim_token)
                .map(str::to_owned);
            if !claimed_proposals_match(&durable, &claimed) {
                if let Some(claim_token) = claim_token.as_deref() {
                    let _ = service.release_many_claimed(&ids, claim_token, "pending", None);
                }
                return Err(ApprovalFailure {
                    message: mochi_i18n::text("app.file_approval.rejection_changed").to_owned(),
                    conflict: true,
                });
            }
            let Some(claim_token) = claim_token else {
                return Err(mochi_i18n::text("app.file_approval.rejection_claim_missing").into());
            };
            let resolved = service
                .release_many_claimed(&ids, &claim_token, "rejected", None)
                .map_err(|error| error.to_string())?;
            if resolved != ids.len() {
                return Err(mochi_i18n::message(
                    "app.file_approval.rejection_partial",
                    &[
                        ("resolved", resolved.to_string()),
                        ("total", ids.len().to_string()),
                    ],
                )
                .into());
            }
            rejected += resolved;
            for entry in &durable {
                self.ai_set_pending_edit_status(entry.id(), "rejected", None);
            }
        }

        let queue = self.ai.export_requests.clone();
        for entry in entries.iter().filter(|entry| {
            matches!(
                entry.kind(),
                "native-document-export" | "native-shell-command"
            )
        }) {
            let request = queue.as_ref().and_then(|queue| {
                queue
                    .pending()
                    .into_iter()
                    .find(|request| request.id == entry.id())
            });
            let Some(queue) = queue.as_ref() else {
                return Err(mochi_i18n::text("app.file_approval.queue_unavailable").into());
            };
            queue
                .reject_pending(entry.id())
                .map_err(|error| error.to_string())?;
            if entry.kind() == "native-shell-command" {
                self.ai_reject_shell_card(
                    entry.id(),
                    request
                        .as_ref()
                        .and_then(|request| request.session_id.as_deref()),
                );
            }
            rejected += 1;
        }
        self.invalidate_agent_inbox_probe();
        Ok(rejected)
    }

    pub(super) fn reject_inbox_approval_group(&mut self, group_index: usize) {
        self.cancel_document_approval_backup();
        let entries = self.inbox_approval_group(group_index);
        match self.reject_inbox_approval_entries(&entries) {
            Ok(count) => {
                let message = mochi_i18n::message(
                    "app.file_approval.rejected_count",
                    &[("count", count.to_string())],
                );
                self.state.status_text = message.clone();
                self.set_local_status(&message);
            }
            Err(error) => self
                .show_global_error_in(crate::ui::notifications::Category::Assistant, error.message),
        }
    }

    /// Queue the document groups selected from an AI pending-edit card. It
    /// shares the native review/backup-ticket state machine and serializes
    /// groups so only one review or backup is active at a time.
    pub(super) fn queue_ai_pending_edit_approval_groups(
        &mut self,
        groups: Vec<Vec<InboxEntry>>,
        ids: Vec<String>,
        unavailable: usize,
    ) -> bool {
        if self.commands.approval_bulk.is_some()
            || self.commands.approval_backup_job.is_some()
            || self.commands.review.is_some()
        {
            return false;
        }
        if groups.is_empty() {
            self.ai_finish_pending_edit_group_approval(&ids, &[], unavailable, None);
            return true;
        }
        self.cancel_document_approval_backup();
        self.commands.approval_bulk = Some(commands::BulkApprovalQueue {
            remaining: groups,
            applied: 0,
            skipped: unavailable,
            current_group_count: 0,
            current_ids: Vec::new(),
            ai_pending_edit: Some(commands::AiPendingEditBulk { ids, unavailable }),
        });
        self.advance_bulk_document_approvals();
        true
    }

    pub(super) fn approve_all_document_approvals(&mut self) {
        let groups = inbox::groups(&self.panels.inbox)
            .into_iter()
            .filter_map(|group| {
                let entries = group
                    .indices
                    .iter()
                    .filter_map(|index| self.panels.inbox.entries.get(*index).cloned())
                    .collect::<Vec<_>>();
                (!entries.is_empty()
                    && entries
                        .iter()
                        .all(|entry| matches!(entry.kind(), "write" | "overwrite" | "block-edit")))
                .then_some(entries)
            })
            .collect::<Vec<_>>();
        let skipped = self.panels.inbox.entries.len() - groups.iter().map(Vec::len).sum::<usize>();
        if groups.is_empty() {
            let message = mochi_i18n::text(if skipped > 0 {
                "app.file_approval.no_bulk_approvable"
            } else {
                "app.file_approval.no_pending_document_changes"
            });
            self.state.status_text = message.into();
            self.show_global_notice(message);
            return;
        }
        self.cancel_document_approval_backup();
        self.commands.approval_bulk = Some(commands::BulkApprovalQueue {
            remaining: groups,
            applied: 0,
            skipped,
            current_group_count: 0,
            current_ids: Vec::new(),
            ai_pending_edit: None,
        });
        self.advance_bulk_document_approvals();
    }

    pub(super) fn reject_all_inbox_approvals(&mut self) {
        self.cancel_document_approval_backup();
        let entries = self.panels.inbox.entries.clone();
        if entries.is_empty() {
            let message = mochi_i18n::text("app.file_approval.no_pending_operations");
            self.state.status_text = message.into();
            self.show_global_notice(message);
            return;
        }
        match self.reject_inbox_approval_entries(&entries) {
            Ok(count) => {
                let message = mochi_i18n::message(
                    "app.file_approval.rejected_all_count",
                    &[("count", count.to_string())],
                );
                self.state.status_text = message.clone();
                self.set_local_status(&message);
            }
            Err(error) => self
                .show_global_error_in(crate::ui::notifications::Category::Assistant, error.message),
        }
    }

    pub(super) fn force_overwrite_reviewed_file(&mut self) {
        let Some(review) = self.commands.review.as_ref() else {
            return;
        };
        if !review.can_force_overwrite() {
            return;
        }
        let Some(entry) = review.file.as_ref() else {
            return;
        };
        // Force only bypasses an obsolete proposal baseline, never validation,
        // permissions, backups, claims or changes since the displayed preview.
        if let Err(error) = self.validate_file_proposal(entry) {
            if let Some(review) = self.commands.review.as_mut() {
                review.error = error;
                review.conflict = false;
            }
            return;
        }
        if let Some(review) = self.commands.review.as_mut() {
            review.error.clear();
            review.conflict = false;
        }
        self.apply_reviewed_file();
    }

    pub(super) fn apply_reviewed_file(&mut self) {
        let prepared = {
            let Some(review) = self.commands.review.as_ref() else {
                return;
            };
            if !review.error.is_empty() {
                return;
            }
            let Some(entry) = review.file.clone() else {
                return;
            };
            let entries = if review.files.is_empty() {
                vec![entry.clone()]
            } else {
                review.files.clone()
            };
            Self::backup_source_for_review(review).map(|backup_input| {
                (
                    backup_input,
                    entry,
                    entries,
                    review.base_text.clone(),
                    review.base_disk.clone(),
                    review.proposed_text.clone(),
                )
            })
        };
        let (backup_input, entry, entries, base, disk, proposed_text) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.report_approval_backup_failure(&error);
                return;
            }
        };
        if backup_input.is_some() {
            let Some(context) = self.approval_backup_context() else {
                return;
            };
            let ticket = self.commands.approval_backup_ticket.take();
            if let Some(ticket) = ticket.filter(|ticket| ticket.context == context) {
                if let Err(error) =
                    Self::validate_approval_backup_snapshot(&ticket.context, &ticket.snapshot)
                {
                    self.report_approval_backup_failure(&error);
                    return;
                }
                // This one-shot receipt only authorizes the currently reviewed
                // payload. All disk and editor checks below still run again.
            } else {
                if self
                    .commands
                    .approval_backup_job
                    .as_ref()
                    .is_some_and(|job| job.context == context)
                {
                    return;
                }
                self.start_approval_backup();
                return;
            }
        }
        let grouped = entries.len() > 1;
        let root = match self.shell.workspace() {
            Some(workspace) => workspace.root.clone(),
            None => return,
        };
        let service = AgentInboxService::new(&root);
        let ids = entries
            .iter()
            .map(|entry| entry.id().to_owned())
            .collect::<Vec<_>>();
        let mut claimed = false;
        let mut claim_token = None::<String>;
        let mut conflict = false;
        let apply = (|| -> std::result::Result<(), String> {
            let unique_ids = ids.iter().collect::<std::collections::HashSet<_>>();
            if unique_ids.len() != ids.len() {
                return Err(mochi_i18n::text("app.file_approval.duplicate_entry_ids").into());
            }
            for entry in &entries {
                self.validate_file_proposal(entry)?;
            }
            let path = Path::new(entry.path());
            let current_disk = approval_disk_snapshot(path)?;
            let current_text = self.current_proposal_text(path);
            if new_file_target_is_present(
                &entries,
                current_text.as_deref(),
                current_disk.as_deref(),
            ) {
                conflict = true;
                return Err(new_file_target_error());
            }
            if ((grouped || entry.kind() != "block-edit") && current_text != base)
                || current_disk != disk
            {
                conflict = true;
                return Err(mochi_i18n::text("app.file_approval.changed_before_approval").into());
            }

            let claimed_entries = service.claim_many_pending(&ids).map_err(|error| {
                mochi_i18n::message(
                    "app.file_approval.claim_failed",
                    &[("error", error.to_string())],
                )
            })?;
            if claimed_entries.len() != ids.len() {
                return Err(mochi_i18n::text("app.file_approval.already_handled").into());
            }
            claimed = true;
            claim_token = claimed_entries
                .first()
                .and_then(InboxEntry::claim_token)
                .map(str::to_owned);
            if claim_token.is_none() {
                return Err(mochi_i18n::text("app.file_approval.claim_token_missing").into());
            }
            if !claimed_proposals_match(&entries, &claimed_entries) {
                conflict = true;
                return Err(
                    mochi_i18n::text("app.file_approval.proposal_changed_after_review").into(),
                );
            }

            let current_disk = approval_disk_snapshot(path)?;
            let current_text = self.current_proposal_text(path);
            if new_file_target_is_present(
                &entries,
                current_text.as_deref(),
                current_disk.as_deref(),
            ) {
                conflict = true;
                return Err(new_file_target_error());
            }
            if ((grouped || entry.kind() != "block-edit") && current_text != base)
                || current_disk != disk
            {
                conflict = true;
                return Err(mochi_i18n::text("app.file_approval.changed_after_claim").into());
            }
            if grouped {
                let content = proposed_text
                    .as_deref()
                    .ok_or_else(|| mochi_i18n::text("app.file_approval.group_preflight_missing"))?;
                mochi_core::files::FileService::new()
                    .write_file_safe(path, content)
                    .map_err(|error| {
                        mochi_i18n::message(
                            "app.file_approval.write_failed",
                            &[("error", error.to_string())],
                        )
                    })?;
                self.shell.accept_written_text(path, content);
                return Ok(());
            }
            match entry.kind() {
                "block-edit" => {
                    let current = self
                        .current_proposal_text(path)
                        .ok_or_else(|| mochi_i18n::text("app.file_approval.document_unreadable"))?;
                    let content = block_writeback_source(&entry, &current).inspect_err(|_| {
                        conflict = true;
                    })?;
                    mochi_core::files::FileService::new()
                        .write_file_safe(path, &content)
                        .map_err(|error| {
                            mochi_i18n::message(
                                "app.file_approval.write_failed",
                                &[("error", error.to_string())],
                            )
                        })?;
                    self.shell.accept_written_text(path, &content);
                }
                "write" | "overwrite" => {
                    let content = if is_range_proposal(&entry) {
                        proposed_text.as_deref().ok_or_else(|| {
                            mochi_i18n::text("app.file_approval.range_preflight_missing")
                        })?
                    } else {
                        entry
                            .content()
                            .ok_or_else(|| mochi_i18n::text("app.file_approval.content_missing"))?
                    };
                    mochi_core::files::FileService::new()
                        .write_file_safe(path, content)
                        .map_err(|error| {
                            mochi_i18n::message(
                                "app.file_approval.write_failed",
                                &[("error", error.to_string())],
                            )
                        })?;
                    self.shell.accept_written_text(path, content);
                }
                "create-folder" => {
                    std::fs::create_dir_all(path).map_err(|error| {
                        mochi_i18n::message(
                            "app.file_approval.create_folder_failed",
                            &[("error", error.to_string())],
                        )
                    })?;
                }
                "rename" => {
                    let to = Path::new(entry.new_path().ok_or_else(|| {
                        mochi_i18n::text("app.file_approval.target_path_missing")
                    })?);
                    self.shell.move_path(path, to).map_err(|error| {
                        mochi_i18n::message(
                            "app.file_approval.rename_failed",
                            &[("error", error.to_string())],
                        )
                    })?;
                }
                "delete-file" | "delete-folder" => {
                    let root = &self.shell.workspace().unwrap().root;
                    AgentInboxService::new(root)
                        .apply(&entry)
                        .map_err(|error| {
                            mochi_i18n::message(
                                "app.file_approval.delete_failed",
                                &[("error", error.to_string())],
                            )
                        })?;
                    self.shell.forget_tabs_under(path);
                }
                _ => return Err(mochi_i18n::text("app.file_approval.invalid_kind").into()),
            }
            Ok(())
        })();
        match apply {
            Ok(()) => {
                let result = claim_token
                    .as_deref()
                    .ok_or_else(|| {
                        anyhow::anyhow!(mochi_i18n::text("app.file_approval.claim_token_missing"))
                    })
                    .and_then(|token| service.release_many_claimed(&ids, token, "applied", None))
                    .and_then(|count| {
                        if count == ids.len() {
                            Ok(())
                        } else {
                            Err(anyhow::anyhow!(mochi_i18n::message(
                                "app.file_approval.records_updated_partial",
                                &[
                                    ("count", count.to_string()),
                                    ("total", ids.len().to_string())
                                ],
                            )))
                        }
                    });
                match result {
                    Ok(()) => {
                        // 只关联提出这条修改的当前会话：状态被更新的那条消息即其来源。
                        let before = self
                            .ai
                            .panel
                            .active
                            .as_ref()
                            .map(|c| {
                                c.messages
                                    .iter()
                                    .map(|m| format!("{m:?}"))
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        for entry in &entries {
                            self.ai_set_pending_edit_status(entry.id(), "applied", None);
                        }
                        let source = self.ai.panel.active.as_ref().and_then(|c| {
                            c.messages
                                .iter()
                                .zip(&before)
                                .find(|(message, old)| format!("{message:?}") != **old)
                                .and_then(|(message, _)| message.id().map(str::to_owned))
                        });
                        if source.is_some() {
                            for entry in &entries {
                                let target = entry.new_path().unwrap_or(entry.path());
                                self.ai_auto_attach_modified(source.clone(), Path::new(target));
                            }
                        }
                        self.commands.review = None;
                        let message = if grouped {
                            mochi_i18n::message(
                                "app.file_approval.merged_applied",
                                &[("count", entries.len().to_string())],
                            )
                        } else {
                            mochi_i18n::text("app.file_approval.file_applied").into()
                        };
                        self.show_global_notice_in(
                            crate::ui::notifications::Category::Assistant,
                            message,
                        );
                    }
                    Err(error) => {
                        let message = mochi_i18n::message(
                            "app.file_approval.applied_finalize_failed",
                            &[("error", error.to_string())],
                        );
                        for entry in &entries {
                            self.ai_set_pending_edit_status(entry.id(), "error", Some(&message));
                        }
                        self.show_global_error_in(
                            crate::ui::notifications::Category::Assistant,
                            message.clone(),
                        );
                        if let Some(review) = self.commands.review.as_mut() {
                            review.error = message;
                        }
                    }
                }
                self.shell.refresh_tree();
                self.invalidate_agent_inbox_probe();
                self.invalidate_main();
                self.sync_state();
                self.refresh_right_panel();
            }
            Err(mut error) => {
                if claimed {
                    let release = claim_token
                        .as_deref()
                        .ok_or_else(|| {
                            anyhow::anyhow!(mochi_i18n::text(
                                "app.file_approval.claim_token_missing"
                            ))
                        })
                        .and_then(|token| {
                            service.release_many_claimed(&ids, token, "pending", None)
                        });
                    match release {
                        Ok(count) if count == ids.len() => {}
                        Ok(count) => {
                            error = mochi_i18n::message(
                                "app.file_approval.release_partial",
                                &[
                                    ("error", error.clone()),
                                    ("count", count.to_string()),
                                    ("total", ids.len().to_string()),
                                ],
                            )
                        }
                        Err(release_error) => {
                            error = mochi_i18n::message(
                                "app.file_approval.release_failed",
                                &[
                                    ("error", error.clone()),
                                    ("release_error", release_error.to_string()),
                                ],
                            )
                        }
                    }
                }
                let status = if conflict { "conflict" } else { "error" };
                for entry in &entries {
                    self.ai_set_pending_edit_status(entry.id(), status, Some(&error));
                }
                self.show_global_error_in(
                    crate::ui::notifications::Category::Assistant,
                    error.clone(),
                );
                if let Some(review) = self.commands.review.as_mut() {
                    review.error = error;
                    review.conflict = conflict;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "file_approvals/tests.rs"]
mod base_tests;

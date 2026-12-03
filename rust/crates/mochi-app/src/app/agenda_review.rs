//! 审批墨池 AI 生成的日程待办提案：预览、批准（严格模式应用，可撤销）或拒绝。
use super::*;
use mochi_core::agenda::{proposal::MESSAGE_KEY, Proposal, Source};

pub(super) fn preview_markdown(raw: &serde_json::Value) -> String {
    match Proposal::from_value(raw) {
        Ok(proposal) => proposal.preview_markdown(),
        Err(_) => mochi_i18n::text("app.agenda.review.schedule_changes").into(),
    }
}

impl App {
    pub(super) fn open_schedule_review(&mut self, raw: serde_json::Value) -> bool {
        if raw["status"].as_str() != Some("pending") {
            return false;
        }
        let Ok(proposal) = Proposal::from_value(&raw) else {
            self.ai.panel.error = mochi_i18n::text("app.agenda.review.invalid_proposal").into();
            return false;
        };
        let Some(root) = self.shell.workspace().map(|w| w.root.clone()) else {
            return false;
        };
        if raw["workspaceRoot"]
            .as_str()
            .is_some_and(|value| Path::new(value) != root)
        {
            self.ai.panel.error =
                mochi_i18n::text("app.agenda.review.return_to_source_workspace").into();
            return false;
        }
        let mut raw = raw;
        raw["workspaceRoot"] = serde_json::json!(root);
        if self.sched.view.data.is_none() {
            self.reload_schedule();
        }
        let review = crate::ui::agenda::AiReviewState::from_proposal(
            raw,
            &proposal,
            self.sched.view.data.as_ref(),
        );
        let (target_date, multi_day, earliest_min) = review.focus_target(self.sched.view.today());
        self.state.view = WorkspaceView::Schedule;
        self.sched.view.query.clear();
        self.sched.view.set_view(crate::ui::agenda::View::Day);
        self.sched.view.week = multi_day;
        self.sched.view.goto_day(target_date);
        if let Some(minute) = earliest_min {
            self.sched.view.scroll = ((minute - 45).max(0) as f32 / 60.0
                * crate::ui::agenda::day::hour_height())
            .max(0.0);
            self.sched.view.scroll_to_now = false;
        }
        self.sched.view.error.clear();
        self.sched.view.ai_review = Some(review);
        self.overlays.dialog = None;
        self.focus = Focus::Main;
        self.sync_state();
        self.invalidate_main();
        true
    }

    pub(super) fn apply_schedule_review(&mut self, raw: serde_json::Value, approve: bool) {
        let result = (|| -> anyhow::Result<Proposal> {
            let mut proposal = Proposal::from_value(&raw)?;
            let root = self
                .shell
                .workspace()
                .map(|w| w.root.clone())
                .ok_or_else(|| anyhow::anyhow!(mochi_i18n::text("app.workspace.closed")))?;
            anyhow::ensure!(
                raw["workspaceRoot"]
                    .as_str()
                    .is_some_and(|value| Path::new(value) == root),
                mochi_i18n::text("app.agenda.review.workspace_changed")
            );
            let find_in = |conv: &mochi_core::ai::session::AiConversation| {
                conv.messages.iter().find_map(|message| {
                    let value = message.get(MESSAGE_KEY)?;
                    (value["id"].as_str() == Some(proposal.id.as_str())).then(|| value.clone())
                })
            };
            let current = self
                .ai
                .panel
                .active
                .as_ref()
                .and_then(find_in)
                .or_else(|| {
                    self.ai_surfaces
                        .inactive
                        .as_ref()
                        .and_then(|ai| ai.panel.active.as_ref())
                        .and_then(find_in)
                })
                .ok_or_else(|| {
                    anyhow::anyhow!(mochi_i18n::text(
                        "app.agenda.review.proposal_message_missing"
                    ))
                })?;
            anyhow::ensure!(
                current["status"] == "pending",
                "{}",
                mochi_i18n::text("app.agenda.review.already_processed")
            );
            anyhow::ensure!(
                current["operations"] == raw["operations"],
                mochi_i18n::text("app.agenda.review.proposal_changed")
            );
            if approve {
                if let Some(review) = self
                    .sched
                    .view
                    .ai_review
                    .as_ref()
                    .filter(|r| r.proposal_id == proposal.id)
                {
                    let selected = review.selected_operations(self.sched.view.data.as_ref());
                    anyhow::ensure!(
                        !selected.is_empty(),
                        "{}",
                        mochi_i18n::text("app.agenda.review.none_selected")
                    );
                    proposal.operations = selected;
                }
                let store = self
                    .agenda_store()
                    .ok_or_else(|| anyhow::anyhow!(mochi_i18n::text("app.workspace.closed")))?;
                let change = proposal.to_change();
                // 严格模式：提案生成后用户又改过的记录会拒绝应用，绝不覆盖。
                store.apply(Source::Ai, &change, true).map_err(|e| {
                    anyhow::anyhow!(mochi_i18n::message(
                        "app.agenda.review.records_changed_since_proposal",
                        &[("error", e.to_string())]
                    ))
                })?;
                self.agenda_push_undo(change);
            }
            proposal.status = if approve { "applied" } else { "rejected" }.into();
            Ok(proposal)
        })();
        match result {
            Ok(proposal) => {
                let proposal_id = proposal.id.clone();
                let status = proposal.status.clone();
                let op_count = proposal.operations.len();
                self.ai_for_each_surface(|app| {
                    let mut touched = false;
                    if let Some(conversation) = app.ai.panel.active.as_mut() {
                        for message in &mut conversation.messages {
                            if let Some(value) = message
                                .get(MESSAGE_KEY)
                                .filter(|value| value["id"].as_str() == Some(proposal_id.as_str()))
                            {
                                let mut updated = value.clone();
                                updated["status"] = serde_json::json!(status);
                                if approve {
                                    if let Ok(val) = serde_json::to_value(&proposal.operations) {
                                        updated["operations"] = val;
                                    }
                                }
                                let summary = mochi_i18n::message(
                                    "app.agenda.review.result_summary",
                                    &[
                                        ("count", op_count.to_string()),
                                        (
                                            "action",
                                            mochi_i18n::text(if approve {
                                                "app.common.applied"
                                            } else {
                                                "app.common.rejected"
                                            })
                                            .to_owned(),
                                        ),
                                    ],
                                );
                                updated["summary"] = serde_json::json!(summary);
                                message.set_content(&format!(
                                    "{summary}\n\n{}",
                                    preview_markdown(&updated)
                                ));
                                message.set(MESSAGE_KEY, updated);
                                touched = true;
                            }
                        }
                    }
                    if touched {
                        app.ai_persist_active();
                    }
                });
                self.sched.view.ai_review = None;
                self.sched.view.error.clear();
                self.close_dialog();
                self.reload_schedule();
                self.publish_notification(
                    crate::ui::notifications::Category::Schedule,
                    mochi_i18n::text(if approve {
                        "app.agenda.review.plan_applied"
                    } else {
                        "app.agenda.review.plan_rejected"
                    }),
                    &proposal.summary,
                );
            }
            Err(error) => {
                self.sched.view.error = error.to_string();
                if let Some(dialog) = self.overlays.dialog.as_mut() {
                    dialog.error = error.to_string();
                    dialog.note = Some(
                        mochi_i18n::message(
                            "app.agenda.review.apply_failed_note",
                            &[("error", error.to_string())],
                        )
                        .into(),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::agenda::{AgendaStore, ChangeSet, Clock, Editor, TaskDraft};

    fn propose(store: &AgendaStore, title: &str) -> serde_json::Value {
        let before = store.load().unwrap();
        let mut after = before.clone();
        let mut ed = Editor::new(&mut after, Clock::system());
        ed.create_task(TaskDraft {
            title: title.into(),
            ..Default::default()
        })
        .unwrap();
        let change = ChangeSet::diff(&before, &after);
        Proposal::from_change(&change, &before, &after, title).to_value()
    }

    #[test]
    fn agenda_approval_applies_once_is_undoable_and_persists_its_resolution() {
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
            app.ai_new_session();
            let store = app.agenda_store().unwrap();
            let pending = propose(&store, "完成个人学习计划");
            let transcript = vec![AiMessage::tool_result(
                "plan",
                "agenda_plan_day",
                &serde_json::json!({"ok": true, "data": {MESSAGE_KEY: pending}}).to_string(),
            )];
            assert_eq!(app.ai_append_pending_cards(&transcript), 1);
            assert_eq!(app.ai_append_pending_cards(&transcript), 0);
            let raw = app
                .ai
                .panel
                .active
                .as_ref()
                .unwrap()
                .messages
                .iter()
                .find_map(|message| message.get(MESSAGE_KEY).cloned())
                .unwrap();
            assert!(store.load().unwrap().tasks.is_empty());
            assert!(app.open_schedule_review(raw.clone()));
            app.apply_schedule_review(raw.clone(), true);
            assert!(app.overlays.dialog.is_none());
            assert_eq!(store.load().unwrap().tasks.len(), 1);
            assert_eq!(
                app.sched.view.data.as_ref().unwrap().tasks[0].title,
                "完成个人学习计划"
            );
            app.apply_schedule_review(raw, true);
            assert_eq!(store.load().unwrap().tasks.len(), 1);
            assert!(app.schedule_undo());
            assert!(store.load().unwrap().tasks.is_empty());
            let conversation = app.ai.panel.active.as_ref().unwrap();
            let saved = AiSessionService::new(&root)
                .load_session(&conversation.id)
                .unwrap();
            assert!(saved.messages.iter().any(|message| message
                .get(MESSAGE_KEY)
                .is_some_and(|value| value["status"] == "applied")));

            let rejected = propose(&store, "暂不执行的计划");
            let transcript = vec![AiMessage::tool_result(
                "second-plan",
                "agenda_batch",
                &serde_json::json!({"ok": true, "data": {MESSAGE_KEY: rejected}}).to_string(),
            )];
            assert_eq!(app.ai_append_pending_cards(&transcript), 1);
            let raw = app
                .ai
                .panel
                .active
                .as_ref()
                .unwrap()
                .messages
                .iter()
                .rev()
                .find_map(|message| message.get(MESSAGE_KEY).cloned())
                .unwrap();
            assert!(app.open_schedule_review(raw.clone()));
            app.apply_schedule_review(raw, false);
            assert!(store.load().unwrap().tasks.is_empty());
        }
    }

    #[test]
    fn ai_schedule_proposal_previews_on_timeline_supports_item_toggle_and_time_tweak() {
        use mochi_core::agenda::{time as at, EntryDraft};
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
            app.ai_new_session();
            let store = app.agenda_store().unwrap();
            let before = store.load().unwrap();
            let mut after = before.clone();
            let date = at::today();
            let d = at::date_key(date);
            {
                let mut ed = Editor::new(&mut after, Clock::system());
                ed.create_entry(EntryDraft {
                    title: "深度写作时段".into(),
                    start: format!("{d}T09:00"),
                    end: format!("{d}T10:00"),
                    ..Default::default()
                })
                .unwrap();
                ed.create_entry(EntryDraft {
                    title: "可选茶歇时段".into(),
                    start: format!("{d}T10:30"),
                    end: format!("{d}T11:00"),
                    ..Default::default()
                })
                .unwrap();
            }
            let change = ChangeSet::diff(&before, &after);
            let pending =
                Proposal::from_change(&change, &before, &after, "AI 时间块规划").to_value();
            let transcript = vec![AiMessage::tool_result(
                "timeline-plan",
                "agenda_plan_day",
                &serde_json::json!({"ok": true, "data": {MESSAGE_KEY: pending}}).to_string(),
            )];
            assert_eq!(app.ai_append_pending_cards(&transcript), 1);
            let raw = app
                .ai
                .panel
                .active
                .as_ref()
                .unwrap()
                .messages
                .iter()
                .find_map(|message| message.get(MESSAGE_KEY).cloned())
                .unwrap();

            assert!(app.open_schedule_review(raw));
            assert!(
                app.overlays.dialog.is_none(),
                "AI 规划直接在时间轴预览而非弹窗"
            );
            assert_eq!(app.state.view, WorkspaceView::Schedule);
            assert_eq!(app.sched.view.view, crate::ui::agenda::View::Day);

            {
                let review = app.sched.view.ai_review.as_mut().unwrap();
                assert_eq!(review.items.len(), 2);
                // 取消勾选第 2 项，并在时间轴微调第 1 项到 09:30-10:45。
                review.toggle(1);
                review.update_span(0, date, 9 * 60 + 30, 10 * 60 + 45);
            }
            let raw = app.sched.view.ai_review.as_ref().unwrap().raw.clone();
            app.apply_schedule_review(raw, true);
            assert!(app.sched.view.ai_review.is_none());

            let saved = store.load().unwrap();
            assert_eq!(saved.entries.len(), 1, "仅已勾选的待确认块被写入");
            assert_eq!(saved.entries[0].title, "深度写作时段");
            assert_eq!(saved.entries[0].start, format!("{d}T09:30"));
            assert_eq!(saved.entries[0].end, format!("{d}T10:45"));
        }
    }
}

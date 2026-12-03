//! 定时检查：日程开始提醒、结束后请确认是否执行、任务到截止时间。
use super::*;
use chrono::{Duration, NaiveDateTime};
use mochi_core::agenda::query::{self, Nudge};
use mochi_core::agenda::time as at;

/// 通知的标题和正文。
fn describe(nudge: &Nudge) -> (String, String) {
    match nudge {
        Nudge::Starting {
            title,
            start,
            minutes_before,
            ..
        } => (
            mochi_i18n::message(
                "app.agenda.reminder.starting_title",
                &[("title", title.clone())],
            ),
            if *minutes_before == 0 {
                mochi_i18n::message(
                    "app.agenda.reminder.starts_now",
                    &[("time", at::hm(start.time()))],
                )
            } else {
                mochi_i18n::message(
                    "app.agenda.reminder.starts_in",
                    &[
                        ("minutes", minutes_before.to_string()),
                        ("time", at::hm(start.time())),
                    ],
                )
            },
        ),
        Nudge::Confirm { title, end, .. } => (
            mochi_i18n::message(
                "app.agenda.reminder.confirm_title",
                &[("title", title.clone())],
            ),
            mochi_i18n::message(
                "app.agenda.reminder.confirm_body",
                &[("time", at::hm(end.time()))],
            ),
        ),
        Nudge::Due { title, .. } => (
            mochi_i18n::message("app.agenda.reminder.due_title", &[("title", title.clone())]),
            mochi_i18n::text("app.agenda.reminder.due_body").into(),
        ),
    }
}

impl App {
    pub(super) fn schedule_tick(&mut self, visible: bool) -> bool {
        let Some(store) = self.agenda_store() else {
            return false;
        };
        let mut dirty = visible
            && matches!(
                self.state.view,
                WorkspaceView::Home | WorkspaceView::Schedule
            );
        if self.sched.reminder_workspace.as_deref() != Some(store.workspace()) {
            self.sched.reminder_workspace = Some(store.workspace().to_owned());
            self.sched.reminder_cursor = None;
            self.sched.delivered.clear();
        }
        let inbox_changed = self.shell.has_workspace() && self.sync_agent_inbox_state(true);
        if visible && inbox_changed {
            self.sync_right_panel_context();
            dirty = true;
        }
        self.agenda_refresh_if_stale();
        let now = at::now();
        self.sched.view.now = now;
        if visible {
            self.refresh_home_snapshot(true);
        }
        if self.sched.view.is_read_only() {
            // A display projection is incomplete. Do not issue reminders or
            // replay its interval when a compatible app/schema returns.
            self.sched.reminder_cursor = Some(now);
            return dirty;
        }
        let Some(data) = self.sched.view.data.as_ref() else {
            return dirty;
        };
        let cursor = self
            .sched
            .reminder_cursor
            .unwrap_or(now - Duration::minutes(1));
        let catch_up = now - Duration::minutes(15);
        let mut out: Vec<(String, String)> = Vec::new();
        // 休眠期间错过的提醒合并成一条，既不悄悄丢掉，也不连弹一串。
        if cursor < catch_up {
            let from: NaiveDateTime = cursor.max(now - Duration::hours(24));
            let missed: Vec<Nudge> = query::nudges(data, from, catch_up)
                .into_iter()
                .filter(|n| !self.sched.delivered.contains(&n.key()))
                .collect();
            if !missed.is_empty() {
                let titles = missed
                    .iter()
                    .take(3)
                    .map(|n| {
                        mochi_i18n::message(
                            "app.agenda.reminder.quoted_title",
                            &[("title", describe(n).0)],
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(mochi_i18n::text("app.list.separator"));
                out.push((
                    mochi_i18n::message(
                        "app.agenda.reminder.missed_title",
                        &[("count", missed.len().to_string())],
                    ),
                    mochi_i18n::message("app.agenda.reminder.missed_body", &[("titles", titles)]),
                ));
                for n in &missed {
                    self.sched.delivered.insert(n.key());
                }
            }
        }
        for n in query::nudges(data, cursor.max(catch_up), now) {
            if self.sched.delivered.insert(n.key()) {
                out.push(describe(&n));
            }
        }
        self.sched.reminder_cursor = Some(now);
        if self.sched.delivered.len() > 4096 {
            self.sched.delivered.clear();
        }
        if visible && !out.is_empty() {
            dirty = true;
        }
        for (title, message) in out {
            self.publish_schedule_reminder(&title, &message);
        }
        dirty
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::agenda::{AgendaData, Clock, Editor, TaskDraft};

    #[test]
    fn reminder_copy_names_the_timing_and_the_next_action() {
        let start = at::parse_stamp("2026-09-21T10:00").unwrap();
        let (title, message) = describe(&Nudge::Starting {
            key: "event-1".into(),
            title: "周会".into(),
            start,
            minutes_before: 5,
        });
        assert_eq!(title, "即将开始：「周会」");
        assert_eq!(message, "5 分钟后开始（10:00）。");

        let (title, message) = describe(&Nudge::Confirm {
            key: "task-1".into(),
            title: "整理笔记".into(),
            end: start,
        });
        assert_eq!(title, "请确认任务：「整理笔记」");
        assert!(message.contains("请在日程待办中确认是否完成"));

        let (title, message) = describe(&Nudge::Due {
            task_id: "task-1".into(),
            title: "交作业".into(),
        });
        assert_eq!(title, "待办到期：「交作业」");
        assert_eq!(message, "现在已到截止时间，请更新此任务状态。");
    }

    #[test]
    fn task_blocks_ask_for_confirmation_after_they_end() {
        let now = at::parse_stamp("2026-09-21T10:00").unwrap();
        let mut data = AgendaData::default();
        let mut ed = Editor::new(&mut data, Clock::fixed(now));
        let task = ed
            .create_task(TaskDraft {
                title: "数学作业".into(),
                ..Default::default()
            })
            .unwrap();
        ed.schedule_task(&task, "2026-09-21T08:00", "2026-09-21T09:00")
            .unwrap();
        let wait = data.settings.confirm_after_minutes as i64;
        let end = at::parse_stamp("2026-09-21T09:00").unwrap() + Duration::minutes(wait);
        let found = query::nudges(&data, end - Duration::seconds(15), end);
        assert_eq!(found.len(), 1);
        let (title, _) = describe(&found[0]);
        assert!(title.contains("数学作业"));
    }
}

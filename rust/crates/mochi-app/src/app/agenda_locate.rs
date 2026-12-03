//! 将 AI 变更定位到对应日程记录，而不直接应用待审提案。
use super::*;
use crate::ui::agenda::{self, day, panel, View};
use mochi_core::agenda::{query, time as at, AgendaData, Kind};
use serde_json::Value;

fn record(data: &AgendaData, id: &str) -> Option<Value> {
    match Kind::of_id(id)? {
        Kind::Wish => serde_json::to_value(data.wish(id)?),
        Kind::Goal => serde_json::to_value(data.goal(id)?),
        Kind::Task => serde_json::to_value(data.task(id)?),
        Kind::Entry => serde_json::to_value(data.entry(id)?),
        Kind::Routine => serde_json::to_value(data.routine(id)?),
        Kind::Project => serde_json::to_value(data.project(id)?),
        Kind::Countdown => serde_json::to_value(data.countdown(id)?),
    }
    .ok()
}

/// Reveal the current database state, which may have changed since the AI reply.
fn reveal_record(st: &mut agenda::State, id: &str) {
    let Some(data) = st.data.as_ref() else { return };
    let Some(value) = record(data, id) else {
        return;
    };
    let kind = Kind::of_id(id).unwrap();
    let hidden = !value["deleted_at"].is_null() || !value["archived_at"].is_null();
    let slot = query::slot_by_key(data, id, st.now);
    let task_date = data.task(id).and_then(|task| {
        task.planned_for
            .as_deref()
            .and_then(at::parse_date)
            .or_else(|| {
                task.due
                    .as_deref()
                    .and_then(at::Due::parse)
                    .map(|due| due.date())
            })
            .or_else(|| {
                data.entries
                    .iter()
                    .filter(|entry| {
                        entry.task_id.as_deref() == Some(id)
                            && entry.status != mochi_core::agenda::EntryStatus::Cancelled
                    })
                    .filter_map(|entry| at::parse_stamp(&entry.start).map(|time| time.date()))
                    .min_by_key(|date| {
                        ((*date < st.today()), (*date - st.today()).num_days().abs())
                    })
            })
    });
    st.query.clear();
    st.scroll = 0.0;
    st.scroll_to_now = false;
    if hidden {
        st.set_view(View::Trash);
    } else {
        match kind {
            Kind::Task => {
                st.set_view(View::Todos);
                st.show_done |= value["status"] == "done";
                if let Some(date) = task_date {
                    st.date = date;
                    st.month = date;
                } else {
                    // An undated item belongs in the list, not an arbitrary calendar day.
                    st.todo_month = false;
                }
                if value["status"] == "cancelled" {
                    st.query
                        .set_text(value["title"].as_str().unwrap_or_default());
                }
            }
            Kind::Entry => {
                if let Some(slot) = slot {
                    st.goto_day(slot.start.date());
                    st.show_done = true;
                    st.scroll_to_now = false;
                    st.all_day_expanded |= slot.all_day;
                    st.scroll = if slot.all_day {
                        0.0
                    } else {
                        ((at::minute_of_day(slot.start) as i64 - 90).max(0) as f32 / 60.0)
                            * day::hour_height()
                    };
                }
            }
            Kind::Goal => {
                st.set_view(View::Goals);
                st.completed_only = value["status"] == "achieved";
            }
            Kind::Wish => {
                st.set_view(View::Wishes);
                st.completed_only = value["status"] == "realized";
            }
            Kind::Routine => st.set_view(View::Routines),
            Kind::Project => st.set_view(View::Projects),
            Kind::Countdown => {
                st.set_view(View::Countdowns);
                st.countdown_filter = agenda::countdown::Filter::All;
            }
        }
    }
    st.selected = Some(id.to_owned());
    st.reveal_key = Some(id.to_owned());
}

impl App {
    pub(super) fn agenda_locate_change(&mut self, raw: &Value, operation_index: usize) -> bool {
        let Some(root) = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
        else {
            self.ai.panel.error = mochi_i18n::text("app.agenda.locate.workspace_required").into();
            return false;
        };
        if raw["workspaceRoot"]
            .as_str()
            .is_some_and(|path| Path::new(path) != root)
        {
            self.ai.panel.error =
                mochi_i18n::text("app.agenda.locate.return_to_source_workspace").into();
            return false;
        }
        let Some(operation) = raw["operations"]
            .as_array()
            .and_then(|ops| ops.get(operation_index))
        else {
            return false;
        };
        let Some(id) = operation["id"].as_str() else {
            return false;
        };
        let Some(kind) = Kind::of_id(id) else {
            return false;
        };
        if operation["collection"].as_str().and_then(Kind::from_wire) != Some(kind) {
            self.ai.panel.error =
                mochi_i18n::text("app.agenda.locate.record_reference_missing").into();
            return false;
        }
        self.agenda_refresh_if_stale();
        let found = self
            .sched
            .view
            .data
            .as_ref()
            .and_then(|data| panel::Panel::open(data, id))
            .is_some();
        if !found {
            self.ai.panel.error = if raw["status"] == "pending" && operation["type"] == "create" {
                mochi_i18n::text("app.agenda.locate.new_item_not_applied").into()
            } else if raw["status"] == "rejected" {
                mochi_i18n::text("app.agenda.locate.plan_rejected").into()
            } else {
                mochi_i18n::text("app.agenda.locate.record_removed").into()
            };
            return false;
        }
        self.agenda_commit_panel();
        if self.sched.view.panel.as_ref().is_some_and(|pn| {
            pn.dirty()
                || (pn.is_new()
                    && pn
                        .field(panel::Field::Title)
                        .is_some_and(|title| !title.text().trim().is_empty()))
        }) {
            self.ai.panel.error = mochi_i18n::text("app.agenda.locate.finish_current_edit").into();
            return false;
        }
        if !self.agenda_open(id) {
            return false;
        }
        reveal_record(&mut self.sched.view, id);
        self.ai.panel.error.clear();
        self.sync_state();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::agenda::{Entry, Task, TaskStatus, Wish, WishStatus};

    #[test]
    fn ai_location_never_applies_pending_operations_or_opens_another_workspace() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let root = settings.file_path().parent().unwrap().to_path_buf();
        std::fs::create_dir_all(root.join(".mochi")).unwrap();
        let mut app = App::with_settings(settings).unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let store = app.agenda_store().unwrap();
        let (id, _) = store
            .mutate(mochi_core::agenda::Source::User, |editor| {
                editor.create_task(mochi_core::agenda::TaskDraft {
                    title: mochi_i18n::text("app.agenda.locate.applied_task").into(),
                    ..Default::default()
                })
            })
            .unwrap();
        let raw = serde_json::json!({"workspaceRoot":root, "status":"applied", "operations":[
            {"type":"create", "collection":"task", "id":id}
        ]});
        assert!(app.agenda_locate_change(&raw, 0));
        assert_eq!(app.state.view, WorkspaceView::Schedule);
        assert_eq!(
            app.sched.view.panel.as_ref().unwrap().record_id(),
            Some(id.as_str())
        );
        assert_eq!(app.sched.view.view, View::Todos);
        let before = store.load().unwrap();
        let mut pending = raw.clone();
        pending["status"] = "pending".into();
        pending["operations"][0]["id"] = "task-not-created".into();
        assert!(!app.agenda_locate_change(&pending, 0));
        assert!(app.ai.panel.error.contains("还未应用"));
        assert_eq!(store.load().unwrap(), before);
        let mut foreign = raw;
        foreign["workspaceRoot"] = root
            .join("different-workspace")
            .to_string_lossy()
            .to_string()
            .into();
        assert!(!app.agenda_locate_change(&foreign, 0));
        assert!(app.ai.panel.error.contains("工作区"));
        assert_eq!(app.sched.view.selected.as_deref(), Some(id.as_str()));

        let (goals, _) = store
            .mutate(mochi_core::agenda::Source::User, |editor| {
                (0..18)
                    .map(|index| {
                        editor.create_goal(mochi_core::agenda::GoalDraft {
                            title: format!("目标 {index}"),
                            ..Default::default()
                        })
                    })
                    .collect::<anyhow::Result<Vec<_>>>()
            })
            .unwrap();
        let last = goals.last().unwrap();
        let raw = serde_json::json!({"workspaceRoot":root, "status":"applied", "operations":[
            {"type":"create", "collection":"goal", "id":last}
        ]});
        assert!(app.agenda_locate_change(&raw, 0));
        app.renderer.prepare_snapshot(1400, 900, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        assert!(app.sched.view.scroll > 0.0);
        let located = app
            .sched
            .layout
            .rect_of(&agenda::Hit::Open(last.clone()))
            .unwrap();
        assert!(!located.intersect(&app.sched.layout.viewport).is_empty());
    }

    #[test]
    fn task_location_updates_month_and_done_filter_and_handles_undated_tasks() {
        let mut st = agenda::State::default();
        st.todo_month = true;
        st.query.set_text("old search");
        st.data = Some(AgendaData {
            tasks: vec![
                Task {
                    id: "task-done".into(),
                    status: TaskStatus::Done,
                    planned_for: Some("2026-12-04".into()),
                    ..Default::default()
                },
                Task {
                    id: "task-undated".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        reveal_record(&mut st, "task-done");
        assert_eq!(st.view, View::Todos);
        assert_eq!(st.month, at::parse_date("2026-12-04").unwrap());
        assert!(st.show_done && st.todo_month && st.query.is_empty());
        assert_eq!(st.reveal_key.as_deref(), Some("task-done"));
        reveal_record(&mut st, "task-undated");
        assert!(!st.todo_month);
    }

    #[test]
    fn schedule_and_completed_or_deleted_records_reveal_in_their_current_view() {
        let mut st = agenda::State::default();
        st.data = Some(AgendaData {
            entries: vec![Entry {
                id: "ent-evening".into(),
                start: "2026-12-04T21:00".into(),
                end: "2026-12-04T22:00".into(),
                ..Default::default()
            }],
            wishes: vec![
                Wish {
                    id: "wish-done".into(),
                    status: WishStatus::Realized,
                    ..Default::default()
                },
                Wish {
                    id: "wish-trash".into(),
                    deleted_at: Some("2026-10-08T00:00:00Z".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        reveal_record(&mut st, "ent-evening");
        assert_eq!(st.view, View::Day);
        assert_eq!(st.date, at::parse_date("2026-12-04").unwrap());
        assert!(!st.scroll_to_now);
        assert!(st.scroll > 10.0 * day::hour_height());
        reveal_record(&mut st, "wish-done");
        assert_eq!(st.view, View::Wishes);
        assert!(st.completed_only);
        reveal_record(&mut st, "wish-trash");
        assert_eq!(st.view, View::Trash);
        assert_eq!(st.selected.as_deref(), Some("wish-trash"));
    }
}

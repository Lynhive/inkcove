//! 管理日程、番茄钟和自动排期。

use super::*;
use crate::ui::agenda::{self, Toast, View};
use crate::ui::panels::pomodoro;
use chrono::Timelike;
use mochi_core::agenda::{
    planner, time as at, EntryDraft, GoalDraft, Kind, RoutineDraft, TaskDraft, WishDraft,
};

impl App {
    pub(super) fn agenda_auto_place(&mut self) {
        if self.sched.view.is_read_only() {
            return;
        }
        let st = &mut self.sched.view;
        let Some(data) = st.data.as_ref() else { return };
        let plan = planner::auto_place(data, st.date, st.now, None);
        st.plan_unchecked.clear();
        if plan.is_empty() {
            st.toast = Some(Toast {
                message: mochi_i18n::text("app.agenda.auto_place.nothing_to_schedule").into(),
                undo: false,
            });
            st.plan = None;
        } else {
            st.plan = Some(plan);
            st.scroll_to_now = true;
        }
    }

    pub(super) fn agenda_plan_accept(&mut self) {
        if self.sched.view.is_read_only() {
            return;
        }
        let unchecked = std::mem::take(&mut self.sched.view.plan_unchecked);
        let Some(plan) = self.sched.view.plan.take() else {
            return;
        };
        let selected: Vec<_> = plan
            .into_iter()
            .enumerate()
            .filter_map(|(idx, p)| (!unchecked.contains(&idx)).then_some(p))
            .collect();
        if selected.is_empty() {
            return;
        }
        self.agenda_mutate(None, |ed| {
            for p in &selected {
                ed.schedule_task(&p.task_id, &at::stamp(p.start), &at::stamp(p.end))?;
            }
            Ok(())
        });
    }

    /// Ctrl+J：把「帮我安排这一天」的请求填进墨池 AI，让用户补充后发送。
    pub(super) fn agenda_ai_plan(&mut self) {
        if self.sched.view.is_read_only() {
            return;
        }
        let st = &self.sched.view;
        let date = if st.view == View::Day {
            st.date
        } else {
            st.today()
        };
        let rel = at::relative_date_label(date, st.today());
        let idea = st.quick.text().trim().to_owned();
        let mut prompt = format!("帮我设计{rel}（{}）的日程。", at::date_label(date));
        if !idea.is_empty() {
            prompt.push_str(&format!("我的想法：{idea}。"));
        }
        prompt.push_str("先看这一天已有的安排、快到期和逾期的待办，结合空闲时间排出时间块，说明理由；生成待我确认的变更，不要直接改。");
        self.ai.panel.input.set_text(&prompt);
        if self.ai.float.is_none() {
            self.state.ai_panel_open = true;
            self.set_right_panel(RightPanel::Assistant);
        }
        self.focus = Focus::AiInput;
        self.invalidate_main();
    }

    /// 在日程待办或时间块上点击 `▶` 开始专注：自动带入任务标题并立即启动专注计时。
    pub(super) fn start_agenda_focus(&mut self, id: String, title: String) {
        if !self.has_pomodoro() {
            self.notify_pack_required(mochi_core::official_packs::OfficialPackId::Pomodoro);
            return;
        }
        self.panels.pomodoro.bind_task(id, title);
        self.panels.pomodoro.phase = pomodoro::Phase::Focus;
        self.panels.pomodoro.reset();
        self.panels.pomodoro.start();
        self.state.ai_panel_open = true;
        self.set_right_panel(RightPanel::Pomodoro);
        self.desktop_sync_windows();
        self.sync_state();
        self.invalidate_main();
    }

    /// 番茄钟专注完成后，把实际分钟数累加进绑定的日程任务/时间块 `actual_minutes`。
    pub(super) fn record_pomodoro_focus_minutes(&mut self, key: &str, minutes: u32) {
        if minutes == 0 || key.trim().is_empty() {
            return;
        }
        if let Some(resolved_id) = self.agenda_mutate(None, |ed| ed.add_focus_minutes(key, minutes))
        {
            if self.panels.pomodoro.bound_id.as_deref() == Some(key) && resolved_id != key {
                self.panels.pomodoro.bound_id = Some(resolved_id);
            }
            self.home_dirty = true;
            self.home.invalidate_layout();
        }
    }

    pub(super) fn submit_quick_add(&mut self) {
        if self.sched.view.is_read_only() {
            return;
        }
        let text = self.sched.view.quick.text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let today = at::today();
        let base = if matches!(self.sched.view.view, View::Day | View::WeekPlan) {
            self.sched.view.date
        } else {
            today
        };
        let q = self.sched.view.parse_quick_input(today);
        if q.title.trim().is_empty() {
            self.sched.view.error = mochi_i18n::text("app.agenda.quick_add.title_required").into();
            return;
        }
        let kind = q.kind();
        let time = q
            .time
            .and_then(|(h, m)| chrono::NaiveTime::from_hms_opt(h, m, 0));
        let date = q.date.unwrap_or(base);
        if !q.schedule_type.tracks_completion() && time.is_none() {
            self.sched.view.error = mochi_i18n::message(
                "app.agenda.quick_add.routine_start_time_required",
                &[("example", "作息：明天 13:00 休息 30分钟".to_owned())],
            );
            return;
        }
        let default_len = self
            .sched
            .view
            .data
            .as_ref()
            .map_or(60, |d| d.settings.default_block_minutes.max(15) as i64);
        let len = q.duration_minutes.map_or(default_len, |m| m.max(5) as i64);
        let title = q.title.clone();
        let tags = q.tags.clone();
        let planned_for = (self.sched.view.view == View::WeekPlan && q.date.is_none())
            .then(|| at::date_key(base));
        let result = self.agenda_mutate(None, |ed| match kind {
            Kind::Wish => ed.create_wish(WishDraft {
                title: title.clone(),
                tags: tags.clone(),
                ..Default::default()
            }),
            Kind::Goal => ed.create_goal(GoalDraft {
                title: title.clone(),
                start_date: Some(at::date_key(today)),
                tags: tags.clone(),
                ..Default::default()
            }),
            Kind::Entry => {
                let (start, end, all_day) = match time {
                    Some(t) => {
                        let s = date.and_time(t);
                        (
                            at::stamp(s),
                            at::stamp(s + chrono::Duration::minutes(len)),
                            false,
                        )
                    }
                    None => (at::date_key(date), at::date_key(date), true),
                };
                ed.create_entry(EntryDraft {
                    title: title.clone(),
                    schedule_type: q.schedule_type,
                    start,
                    end,
                    all_day,
                    ..Default::default()
                })
            }
            Kind::Routine => ed.create_routine(RoutineDraft {
                title: title.clone(),
                schedule_type: q.schedule_type,
                rule: q
                    .recurrence_rule
                    .clone()
                    .unwrap_or_else(|| "FREQ=DAILY".into()),
                start_date: Some(at::date_key(q.date.unwrap_or(base))),
                time: time.map(at::hm),
                duration_minutes: q.duration_minutes.map(|m| m.max(5) as u32),
                ..Default::default()
            }),
            Kind::Countdown => {
                let repeat = match q.recurrence_rule.as_deref() {
                    Some(rule) if rule.contains("FREQ=YEARLY") => {
                        mochi_core::agenda::CountdownRepeat::Yearly
                    }
                    Some(rule) if rule.contains("FREQ=MONTHLY") => {
                        mochi_core::agenda::CountdownRepeat::Monthly
                    }
                    _ => mochi_core::agenda::CountdownRepeat::Once,
                };
                ed.create_countdown(mochi_core::agenda::CountdownDraft {
                    title: title.clone(),
                    target_date: at::date_key(q.date.unwrap_or(today)),
                    repeat,
                    tags: tags.clone(),
                    ..Default::default()
                })
            }
            _ => ed.create_task(TaskDraft {
                title: title.clone(),
                priority: q.priority(),
                due: q.date.map(|d| match time {
                    Some(t) => at::stamp(d.and_time(t)),
                    None => at::date_key(d),
                }),
                estimate_minutes: q.duration_minutes.map(|m| m.max(5) as u32),
                planned_for: planned_for.clone(),
                tags: tags.clone(),
                ..Default::default()
            }),
        });
        if let Some(id) = result {
            self.sched.view.quick.clear();
            if matches!(
                (kind, self.sched.view.view),
                (Kind::Goal, View::Goals) | (Kind::Wish, View::Wishes)
            ) {
                self.sched.view.completed_only = false;
                self.sched.view.scroll = 0.0;
                self.agenda_open_in_place(&id);
            }
            if kind == Kind::Countdown {
                if self.sched.view.view == View::Countdowns {
                    self.sched.view.countdown_filter = agenda::countdown::Filter::All;
                    self.sched.view.scroll = 0.0;
                }
                if q.date.is_none() {
                    self.agenda_open_in_place(&id);
                }
            }
            if kind == Kind::Entry && self.sched.view.view == View::WeekPlan {
                self.sched.view.select_week_day(date);
            }
            self.sched.view.selected = Some(id);
            if kind == Kind::Entry && time.is_some() && self.sched.view.view == View::Day {
                self.sched.view.goto_day(date);
                if let Some(t) = time {
                    let minute = t.hour() as i64 * 60 + t.minute() as i64;
                    self.sched.view.scroll =
                        ((minute - 30).max(0) as f32 / 60.0 * agenda::day::hour_height()).max(0.0);
                    self.sched.view.scroll_to_now = false;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pomodoro_agenda_focus_binding_accumulates_actual_minutes_on_completion() {
        use mochi_core::agenda::{Source, TaskDraft};
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let root = settings.file_path().parent().unwrap().to_path_buf();
        std::fs::create_dir_all(root.join(".mochi")).unwrap();
        let mut app = App::with_settings(settings).unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();

        let store = app.agenda_store().unwrap();
        let (task_id, _) = store
            .mutate(Source::User, |ed| {
                ed.create_task(TaskDraft {
                    title: "精读一致性哈希论文".into(),
                    estimate_minutes: Some(60),
                    ..Default::default()
                })
            })
            .unwrap();

        app.panels.pomodoro.set_preset(50, 10);
        app.start_agenda_focus(task_id.clone(), "精读一致性哈希论文".into());
        assert!(app.state.ai_panel_open);
        assert_eq!(app.state.right_panel, RightPanel::Pomodoro);
        assert!(app.panels.pomodoro.running);
        assert_eq!(
            app.panels.pomodoro.bound_id.as_deref(),
            Some(task_id.as_str())
        );

        // 模拟 50 分钟专注倒计时归零，自动把分钟数累加进任务 actual_minutes 并切入休息阶段。
        app.panels.pomodoro.end_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        app.on_pomodoro_tick();

        let saved = store.load().unwrap();
        assert_eq!(saved.task(&task_id).unwrap().actual_minutes, Some(50));
        assert_eq!(app.panels.pomodoro.phase, pomodoro::Phase::Break);
        assert_eq!(app.panels.pomodoro.remaining, 10 * 60);
    }
}

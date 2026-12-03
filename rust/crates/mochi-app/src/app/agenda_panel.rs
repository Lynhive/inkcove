//! 检查器面板的控制器：保存字段、新建、状态切换、上级 / 项目选择、后续安排的询问。
use super::*;
use crate::ui::agenda::panel::{self, Field, PickSlot, Target};
use crate::ui::agenda::{Hit, View};
use mochi_core::agenda::{batch, query, time as at, Kind, RoutineStatus, ScheduleType, TaskStatus};
use serde_json::{json, Map};

impl App {
    fn agenda_active_panel_layout(&self) -> &crate::ui::agenda::Layout {
        if self.sched.view.panel_docked || self.agenda_read_popup_active() {
            &self.sched.inspector_layout
        } else {
            &self.sched.layout
        }
    }

    pub(super) fn agenda_panel_sidebar_click(&mut self, x: f32, y: f32) {
        if self.sched.view.is_read_only() || self.sched.view.data.is_none() {
            return;
        }
        let hit = self.sched.inspector_layout.hit(x, y);
        self.sched.view.pointer = Some((x, y));
        self.sched.view.hovered = hit.clone();
        self.sched.view.pressed = hit.clone();
        let Some(crate::ui::agenda::Hit::Panel(panel_hit)) = hit else {
            if matches!(
                self.focus,
                Focus::ScheduleQuick | Focus::ScheduleQuery | Focus::ScheduleForm
            ) {
                self.agenda_commit_panel();
                self.agenda_blur();
            }
            return;
        };
        let same_field = matches!(
            (&panel_hit, self.sched.view.panel.as_ref().and_then(|panel| panel.focus)),
            (panel::Hit::Field(a), Some(b)) if *a == b
        );
        let moves_panel = matches!(&panel_hit, panel::Hit::ToggleDocked);
        if self.focus == Focus::ScheduleForm && !same_field && !moves_panel {
            self.agenda_commit_panel();
        }
        let keeps_focus = matches!(
            (&panel_hit, self.focus),
            (panel::Hit::Field(_), Focus::ScheduleForm)
        );
        if !keeps_focus
            && !moves_panel
            && matches!(
                self.focus,
                Focus::ScheduleQuick | Focus::ScheduleQuery | Focus::ScheduleForm
            )
        {
            self.agenda_blur();
        }
        self.agenda_panel_hit(panel_hit, x, y);
    }

    /// 把面板里改过的字段写回。新建面板不自动保存（要点「创建」或回车）。
    pub(super) fn agenda_commit_panel(&mut self) {
        if self.sched.view.is_read_only() || self.sched.view.data.is_none() {
            return;
        }
        let today = at::today();
        let st = &mut self.sched.view;
        let (Some(pn), Some(data)) = (st.panel.as_mut(), st.data.as_ref()) else {
            return;
        };
        if pn.is_new() || !pn.dirty() {
            return;
        }
        let Some(id) = pn.record_id().map(str::to_owned) else {
            return;
        };
        let patch = match pn.changes(data, today) {
            Ok(patch) => patch,
            Err(error) => {
                pn.error = error;
                return;
            }
        };
        pn.error.clear();
        if patch.is_empty() {
            pn.mark_saved();
            return;
        }
        let saved = self.agenda_mutate(None, |ed| {
            let id = if id.contains('@') {
                ed.resolve_entry(&id)?
            } else {
                id.clone()
            };
            ed.update(&id, &patch)?;
            Ok(id)
        });
        if let Some(real) = saved {
            if let Some(pn) = self.sched.view.panel.as_mut() {
                pn.mark_saved();
                if pn.record_id() != Some(real.as_str()) {
                    pn.target = Target::Record(real);
                }
            }
            self.agenda_refresh_panel();
        }
    }

    fn agenda_panel_set_schedule_type(&mut self, schedule_type: ScheduleType) {
        let today = at::today();
        let commit;
        {
            let Some(pn) = self.sched.view.panel.as_mut() else {
                return;
            };
            let kind = pn.kind();
            if !matches!(kind, Kind::Entry | Kind::Routine) || pn.schedule_type == schedule_type {
                return;
            }
            if schedule_type == ScheduleType::DailyLife {
                if kind == Kind::Entry {
                    let entry_state = pn
                        .record_id()
                        .and_then(|id| self.sched.view.data.as_ref()?.entry(id))
                        .map(|entry| (entry.task_id.is_some(), entry.all_day));
                    let linked_task = entry_state.is_some_and(|(linked, _)| linked)
                        || (pn.is_new() && pn.picks.parent.is_some());
                    if linked_task {
                        pn.error =
                            mochi_i18n::text("app.agenda.routine_task_link_not_allowed").into();
                        return;
                    }
                    let was_all_day = entry_state.is_some_and(|(_, all_day)| all_day)
                        || (pn.is_new() && pn.picks.all_day);
                    pn.picks.all_day = false;
                    if was_all_day {
                        let start_text = pn
                            .field(Field::Start)
                            .map(|field| field.text().to_owned())
                            .unwrap_or_default();
                        let date = panel::parse_when(&start_text, today, today)
                            .map(|(date, _)| date)
                            .unwrap_or(today);
                        let start =
                            date.and_time(chrono::NaiveTime::from_hms_opt(9, 0, 0).unwrap());
                        let end = start + chrono::Duration::minutes(60);
                        if let Some(field) = pn.field_mut(Field::Start) {
                            field.set_text(&at::stamp(start).replace('T', " "));
                        }
                        if let Some(field) = pn.field_mut(Field::End) {
                            field.set_text(&at::stamp(end).replace('T', " "));
                        }
                    }
                } else if pn
                    .field(Field::Time)
                    .is_some_and(|field| field.text().trim().is_empty())
                {
                    if let Some(field) = pn.field_mut(Field::Time) {
                        field.set_text("09:00");
                    }
                }
            }
            pn.set_schedule_type(schedule_type);
            commit = !pn.is_new();
        }
        if commit {
            self.agenda_commit_panel();
        }
    }

    /// 没有焦点字段时按最新数据重建面板（把「明天 14:00」这类输入规范化显示）。
    fn agenda_refresh_panel(&mut self) {
        let st = &mut self.sched.view;
        let (Some(pn), Some(data)) = (st.panel.as_ref(), st.data.as_ref()) else {
            return;
        };
        if pn.focus.is_some() || pn.dirty() {
            return;
        }
        let Some(id) = pn.record_id() else { return };
        if let Some(mut fresh) = panel::Panel::open(data, id) {
            fresh.scroll = pn.scroll;
            fresh.prompt = pn.prompt.clone();
            fresh.documents = pn.documents.clone();
            st.panel = Some(fresh);
        }
    }

    fn agenda_panel_create(&mut self) {
        let today = at::today();
        let Some(pn) = self.sched.view.panel.as_mut() else {
            return;
        };
        let op = match pn.create_op(today) {
            Ok(op) => op,
            Err(error) => {
                pn.error = error;
                return;
            }
        };
        let kind = pn.kind();
        let results = self.agenda_mutate(None, |ed| batch::run(ed, &[op]));
        let Some(id) = results
            .and_then(|r| r.into_iter().next())
            .and_then(|r| r.id)
        else {
            return;
        };
        self.agenda_blur();
        self.sched.view.panel = None;
        if matches!(
            (kind, self.sched.view.view),
            (Kind::Goal, View::Goals) | (Kind::Wish, View::Wishes)
        ) {
            self.sched.view.completed_only = false;
        }
        if kind == Kind::Countdown && self.sched.view.view == View::Countdowns {
            self.sched.view.countdown_filter = crate::ui::agenda::countdown::Filter::All;
        }
        self.agenda_open_in_place(&id);
        if kind == Kind::Entry {
            if let Some(date) = self
                .sched
                .view
                .data
                .as_ref()
                .and_then(|d| d.entry(&id))
                .and_then(|e| at::parse_stamp(&e.start))
                .map(|s| s.date())
            {
                if self.sched.view.view == View::Day && !self.sched.view.days().contains(&date) {
                    self.sched.view.date = date;
                } else if self.sched.view.view == View::WeekPlan {
                    self.sched.view.date = date;
                    self.sched.view.month = date;
                    self.sched.view.scroll = 0.0;
                }
            }
        }
    }

    /// 面板字段里的按键。Tab 切换字段；回车保存（多行字段是 Ctrl+回车）；Esc 放弃当前字段的修改。
    pub(super) fn agenda_panel_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if self.sched.view.is_read_only() {
            return true;
        }
        let Some(field) = self.sched.view.panel.as_ref().and_then(|p| p.focus) else {
            return false;
        };
        if key == 0x09 && !ctrl {
            let is_new = self.sched.view.panel.as_ref().is_some_and(|p| p.is_new());
            if !is_new {
                self.agenda_commit_panel();
            }
            let Some(pn) = self.sched.view.panel.as_mut() else {
                return true;
            };
            let order = pn.tab_order();
            if let Some(i) = order.iter().position(|f| *f == field) {
                let next = if shift {
                    (i + order.len() - 1) % order.len()
                } else {
                    (i + 1) % order.len()
                };
                self.agenda_focus_field(order[next]);
            }
            return true;
        }
        let rect = self
            .agenda_active_panel_layout()
            .field(field)
            .unwrap_or(Rect::ZERO);
        let Some(pn) = self.sched.view.panel.as_mut() else {
            return false;
        };
        let Some(f) = pn.field_mut(field) else {
            return false;
        };
        let result = if field.multiline() {
            f.multiline_key(rect, key, shift, ctrl)
        } else {
            f.key(key, shift, ctrl)
        };
        match result {
            FieldKey::Submit if field.multiline() && !ctrl => {}
            FieldKey::Submit => {
                if field == Field::NewStep {
                    self.agenda_add_step();
                } else if pn.is_new() {
                    self.agenda_panel_create();
                } else {
                    self.agenda_blur();
                    self.agenda_commit_panel();
                }
            }
            FieldKey::Cancel => {
                if let Some(text) = pn
                    .loaded
                    .iter()
                    .find(|(f, _)| *f == field)
                    .map(|(_, t)| t.clone())
                {
                    if let Some(f) = pn.field_mut(field) {
                        f.set_text(&text);
                    }
                }
                self.agenda_blur();
            }
            _ => {}
        }
        !matches!(result, FieldKey::Ignored)
    }

    fn agenda_add_step(&mut self) {
        let Some(pn) = self.sched.view.panel.as_mut() else {
            return;
        };
        let Some(id) = pn.record_id().map(str::to_owned) else {
            return;
        };
        let text = pn
            .field_mut(Field::NewStep)
            .map(|f| f.text().trim().to_owned())
            .unwrap_or_default();
        if text.is_empty() {
            return;
        }
        if self
            .agenda_mutate(None, |ed| ed.add_step(&id, &text))
            .is_some()
        {
            if let Some(f) = self
                .sched
                .view
                .panel
                .as_mut()
                .and_then(|p| p.field_mut(Field::NewStep))
            {
                f.clear();
            }
        }
    }

    pub(super) fn agenda_panel_hit(&mut self, hit: panel::Hit, x: f32, y: f32) {
        if self.sched.view.is_read_only() || self.sched.view.data.is_none() {
            return;
        }
        let Some(pn) = self.sched.view.panel.as_ref() else {
            return;
        };
        let id = pn.record_id().map(str::to_owned);
        let is_new = pn.is_new();
        let key = id.clone().unwrap_or_default();
        match hit {
            panel::Hit::Close => {
                let was_docked = self.sched.view.panel_docked;
                let write_mode = self.sched.view.write_mode;
                self.agenda_blur();
                self.sched.view.panel = None;
                self.sched.view.selected = None;
                if was_docked {
                    self.agenda_apply_panel_placement(false);
                    self.sched.view.write_mode = write_mode;
                }
            }
            panel::Hit::ToggleDocked => self.agenda_toggle_panel_docked(),
            panel::Hit::Create => self.agenda_panel_create(),
            panel::Hit::Field(field) => {
                let Some(rect) = self.agenda_active_panel_layout().field(field) else {
                    return;
                };
                let Some(pn) = self.sched.view.panel.as_mut() else {
                    return;
                };
                pn.focus = Some(field);
                self.focus = Focus::ScheduleForm;
                if let Some(f) = pn.field_mut(field) {
                    if field.multiline() {
                        f.multiline_click(rect, x, y);
                    } else {
                        f.click(x - rect.left - panel::field_padding(field), false);
                    }
                }
            }
            panel::Hit::Open(target) => self.agenda_open_in_place(&target),
            panel::Hit::AttachDocuments => self.agenda_pick_documents(&key),
            panel::Hit::Document(crate::ui::agenda::document_chips::Hit::Detach(path)) => {
                self.agenda_detach_document(&key, &path)
            }
            // A chip opens on a double click; a single click only focuses it.
            panel::Hit::Document(crate::ui::agenda::document_chips::Hit::Open(_)) => {}
            panel::Hit::NewKind(kind) => {
                let Some(pn) = self.sched.view.panel.as_ref() else {
                    return;
                };
                let old_kind = pn.kind();
                let schedule_type = if matches!(old_kind, Kind::Entry | Kind::Routine) {
                    pn.schedule_type
                } else {
                    ScheduleType::Standard
                };
                let title = pn
                    .fields
                    .iter()
                    .find(|(f, _)| *f == Field::Title)
                    .map(|(_, t)| t.text().to_owned());
                let date = if matches!(self.sched.view.view, View::Day | View::WeekPlan) {
                    self.sched.view.date
                } else {
                    at::today()
                };
                let entry_as_routine = if old_kind == Kind::Entry && kind == Kind::Routine {
                    let start = pn
                        .field(Field::Start)
                        .and_then(|field| panel::parse_when(field.text(), date, date))
                        .unwrap_or((
                            date,
                            Some(chrono::NaiveTime::from_hms_opt(9, 0, 0).unwrap()),
                        ));
                    let start_time = start
                        .1
                        .unwrap_or(chrono::NaiveTime::from_hms_opt(9, 0, 0).unwrap());
                    let end = pn
                        .field(Field::End)
                        .and_then(|field| panel::parse_when(field.text(), start.0, date))
                        .unwrap_or((start.0, Some(start_time + chrono::Duration::minutes(60))));
                    let start_at = start.0.and_time(start_time);
                    let end_at = end.0.and_time(end.1.unwrap_or(start_time));
                    Some((
                        at::hm(start_time),
                        (end_at - start_at).num_minutes().max(1) as u32,
                    ))
                } else {
                    None
                };
                let routine_as_entry = if old_kind == Kind::Routine && kind == Kind::Entry {
                    let routine_date = pn
                        .field(Field::StartDate)
                        .and_then(|field| at::parse_date(field.text()))
                        .unwrap_or(date);
                    let start_time = pn
                        .field(Field::Time)
                        .and_then(|field| at::parse_hm(field.text()))
                        .unwrap_or(chrono::NaiveTime::from_hms_opt(9, 0, 0).unwrap());
                    let duration = pn
                        .field(Field::Duration)
                        .and_then(|field| field.text().trim().parse::<u32>().ok())
                        .unwrap_or(30)
                        .max(1);
                    Some((routine_date.and_time(start_time), duration))
                } else {
                    None
                };
                let mut fresh = panel::Panel::new_record(kind, date, None, None);
                if matches!(kind, Kind::Entry | Kind::Routine) {
                    fresh.set_schedule_type(schedule_type);
                }
                if let Some((time, duration)) = entry_as_routine {
                    if let Some(field) = fresh.field_mut(Field::Time) {
                        field.set_text(&time);
                    }
                    if let Some(field) = fresh.field_mut(Field::Duration) {
                        field.set_text(&duration.to_string());
                    }
                }
                if let Some((start, duration)) = routine_as_entry {
                    let end = start + chrono::Duration::minutes(duration as i64);
                    if let Some(field) = fresh.field_mut(Field::Start) {
                        field.set_text(&at::stamp(start).replace('T', " "));
                    }
                    if let Some(field) = fresh.field_mut(Field::End) {
                        field.set_text(&at::stamp(end).replace('T', " "));
                    }
                }
                if kind == Kind::Routine && schedule_type == ScheduleType::DailyLife {
                    if let Some(field) = fresh.field_mut(Field::Time) {
                        if field.text().trim().is_empty() {
                            field.set_text("09:00");
                        }
                    }
                }
                if self.sched.view.view == View::WeekPlan && kind == Kind::Task {
                    if let Some(field) = fresh.field_mut(Field::Planned) {
                        field.set_text(&at::date_key(date));
                    }
                }
                if let (Some(title), Some(f)) = (title, fresh.field_mut(Field::Title)) {
                    f.set_text(&title);
                }
                self.sched.view.panel = Some(fresh);
                self.agenda_focus_field(Field::Title);
            }
            panel::Hit::TaskStatus(status) => {
                if let Some(future) =
                    self.agenda_mutate(None, |ed| ed.set_task_status(&key, status))
                {
                    if matches!(
                        status,
                        TaskStatus::Done | TaskStatus::Failed | TaskStatus::Cancelled
                    ) {
                        let reason = if status == TaskStatus::Done {
                            mochi_i18n::text("app.agenda.task_completed")
                        } else if status == TaskStatus::Failed {
                            mochi_i18n::text("agenda_documents.task_failed")
                        } else {
                            mochi_i18n::text("app.agenda.task_cancelled")
                        };
                        self.agenda_ask_future(&key, future.entry_ids, reason);
                    }
                }
            }
            panel::Hit::GoalStatus(status) => {
                self.agenda_mutate(None, |ed| ed.set_goal_status(&key, status, None));
            }
            panel::Hit::WishStatus(status) => {
                self.agenda_mutate(None, |ed| ed.set_wish_status(&key, status));
            }
            panel::Hit::EntryStatus(status) => {
                let schedule_type = self.sched.view.data.as_ref().and_then(|data| {
                    if key.contains('@') {
                        query::slot_by_key(data, &key, self.sched.view.now)
                            .map(|slot| slot.schedule_type)
                    } else {
                        data.entry(&key).map(|entry| entry.schedule_type)
                    }
                });
                if schedule_type.is_some_and(|schedule_type| {
                    status == mochi_core::agenda::EntryStatus::Cancelled
                        || (status == mochi_core::agenda::EntryStatus::Planned
                            && schedule_type == ScheduleType::DailyLife)
                        || schedule_type.tracks_completion()
                }) {
                    self.agenda_confirm(&key, status);
                }
            }
            panel::Hit::ProjectStatus(status) => {
                self.agenda_mutate(None, |ed| {
                    batch::run(
                        ed,
                        &[json!({"op": "status", "id": key, "status": status.wire()})],
                    )
                    .map(|_| ())
                });
            }
            panel::Hit::RoutineActive(active) => {
                let status = if active {
                    RoutineStatus::Active
                } else {
                    RoutineStatus::Paused
                };
                self.agenda_mutate(None, |ed| ed.set_routine_status(&key, status));
            }
            panel::Hit::CountdownRepeat(repeat) => {
                if is_new {
                    if let Some(pn) = self.sched.view.panel.as_mut() {
                        pn.picks.repeat = repeat;
                    }
                } else {
                    self.agenda_patch(&key, "repeat", json!(repeat.wire()));
                }
            }
            panel::Hit::CountdownPinned(pinned) => {
                if is_new {
                    if let Some(pn) = self.sched.view.panel.as_mut() {
                        pn.picks.pinned = pinned;
                    }
                } else {
                    self.agenda_patch(&key, "pinned", json!(pinned));
                }
            }
            panel::Hit::Priority(priority) => {
                if is_new {
                    if let Some(pn) = self.sched.view.panel.as_mut() {
                        pn.picks.priority = priority;
                    }
                } else {
                    self.agenda_patch(&key, "priority", json!(priority.wire()));
                }
            }
            panel::Hit::AllDay(all_day) => {
                if let Some(pn) = self.sched.view.panel.as_mut() {
                    pn.picks.all_day = all_day;
                }
            }
            panel::Hit::ColorMenu(color) => {
                let current = color.as_deref().and_then(crate::ui::styles::color);
                let anchor = self
                    .agenda_active_panel_layout()
                    .rect_of(&agenda::Hit::Panel(panel::Hit::ColorMenu(color)))
                    .unwrap_or(Rect::from_size(x, y, 0.0, 0.0));
                let items = Self::color_picker_items(
                    super::color_picker::ColorChoices::Accent,
                    current,
                    MenuItem::new(
                        mochi_i18n::text("app.tree.color.default"),
                        MenuAction::AgendaColor(None),
                    ),
                    MenuAction::AgendaColor(None),
                );
                let config = self.color_palette_config_for(&items, current);
                let viewport = self.renderer.viewport();
                self.overlays.menu = Some(
                    Menu::open_anchored(items, anchor, viewport).with_color_palette_config(
                        current,
                        Self::color_picker_action,
                        config,
                        viewport,
                    ),
                );
            }
            panel::Hit::Color(color) => {
                if is_new {
                    if let Some(pn) = self.sched.view.panel.as_mut() {
                        pn.picks.color = color;
                    }
                } else {
                    self.agenda_patch(
                        &key,
                        "color",
                        color.map_or(serde_json::Value::Null, |c| json!(c)),
                    );
                }
            }
            panel::Hit::Pick(slot) => self.agenda_open_picker(slot, x, y),
            panel::Hit::Unlink(slot) => self.agenda_pick(slot, None),
            panel::Hit::Step(step) => {
                self.agenda_mutate(None, |ed| ed.toggle_step(&key, &step));
            }
            panel::Hit::StepRemove(step) => {
                self.agenda_mutate(None, |ed| ed.remove_step(&key, &step));
            }
            panel::Hit::ScheduleTask => self.agenda_schedule_next(&key),
            panel::Hit::CompleteBlockAndTask => {
                if self
                    .sched
                    .view
                    .data
                    .as_ref()
                    .and_then(|data| data.entry(&key))
                    .is_some_and(|entry| entry.schedule_type.tracks_completion())
                {
                    self.agenda_complete_block_and_task(&key);
                }
            }
            panel::Hit::ScheduleType(schedule_type) => {
                self.agenda_panel_set_schedule_type(schedule_type);
            }
            panel::Hit::DailyLifePreset {
                title,
                duration_minutes,
            } => {
                let is_new = self
                    .sched
                    .view
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.is_new());
                let is_linked = self.sched.view.panel.as_ref().is_some_and(|panel| {
                    panel.kind() == Kind::Entry && panel.picks.parent.is_some()
                }) || self
                    .sched
                    .view
                    .panel
                    .as_ref()
                    .and_then(|panel| panel.record_id())
                    .and_then(|id| self.sched.view.data.as_ref()?.entry(id))
                    .is_some_and(|entry| entry.task_id.is_some());
                if is_linked {
                    if let Some(panel) = self.sched.view.panel.as_mut() {
                        panel.error =
                            mochi_i18n::text("app.agenda.routine_task_unlink_before_preset").into();
                    }
                    return;
                }
                if let Some(panel) = self.sched.view.panel.as_mut() {
                    panel.apply_daily_life_preset(&title, duration_minutes, at::today());
                }
                if !is_new {
                    self.agenda_commit_panel();
                }
            }
            panel::Hit::NewChild(kind) => {
                let parent_kind = Kind::of_id(&key);
                let date = if matches!(self.sched.view.view, View::Day | View::WeekPlan) {
                    self.sched.view.date
                } else {
                    at::today()
                };
                self.agenda_commit_panel();
                let mut fresh = match parent_kind {
                    Some(Kind::Project) => {
                        let mut p = panel::Panel::new_record(kind, date, None, None);
                        p.picks.project = Some(key.clone());
                        p
                    }
                    _ => panel::Panel::new_record(kind, date, None, Some(key.clone())),
                };
                if self.sched.view.view == View::WeekPlan && kind == Kind::Task {
                    if let Some(field) = fresh.field_mut(Field::Planned) {
                        field.set_text(&at::date_key(date));
                    }
                }
                fresh.focus = None;
                self.sched.view.panel = Some(fresh);
                self.agenda_focus_field(Field::Title);
            }
            panel::Hit::RulePreset(rule) => {
                if let Some(f) = self
                    .sched
                    .view
                    .panel
                    .as_mut()
                    .and_then(|p| p.field_mut(Field::Rule))
                {
                    f.set_text(rule);
                }
                if !is_new {
                    self.agenda_commit_panel();
                }
            }
            panel::Hit::Archive(archived) => {
                let label = if archived {
                    mochi_i18n::text("app.agenda.archived_keeps_relations")
                } else {
                    mochi_i18n::text("app.agenda.unarchived")
                };
                self.agenda_mutate(Some(label.into()), |ed| ed.set_archived(&key, archived));
            }
            panel::Hit::Delete => self.agenda_delete(&key),
            panel::Hit::Restore => {
                self.agenda_mutate(Some(mochi_i18n::text("app.common.restored").into()), |ed| {
                    ed.restore(&key)
                });
            }
            panel::Hit::KeepFuture => {
                if let Some(pn) = self.sched.view.panel.as_mut() {
                    pn.prompt = None;
                }
                self.sched.view.toast = None;
            }
            panel::Hit::CancelFuture => {
                let Some(prompt) = self.sched.view.panel.as_mut().and_then(|p| p.prompt.take())
                else {
                    return;
                };
                self.agenda_mutate(None, |ed| Ok(ed.cancel_future_entries(&prompt.entry_ids)));
            }
        }
    }

    fn agenda_patch(&mut self, id: &str, key: &str, value: serde_json::Value) {
        let mut patch = Map::new();
        patch.insert(key.into(), value);
        self.agenda_mutate(None, |ed| ed.update(id, &patch));
    }

    /// 「再安排一次」：从当前查看的日子起找下一段放得下的空闲，新增一个时间块。
    fn agenda_schedule_next(&mut self, task_id: &str) {
        let minutes = {
            let Some(data) = self.sched.view.data.as_ref() else {
                return;
            };
            let default = data.settings.default_block_minutes.max(15) as i64;
            data.task(task_id)
                .map(|t| {
                    let facts = query::task_facts(data, t, self.sched.view.now);
                    match t.estimate_minutes {
                        Some(total)
                            if total as i64 - facts.done_minutes - facts.planned_minutes >= 15 =>
                        {
                            (total as i64 - facts.done_minutes - facts.planned_minutes).min(120)
                        }
                        _ => default,
                    }
                })
                .unwrap_or(default)
        };
        let st = &self.sched.view;
        let from = st.date.max(st.today());
        let Some(data) = st.data.as_ref() else { return };
        let Some((start, end)) = crate::ui::agenda::next_free(data, from, st.now, minutes) else {
            self.sched.view.error =
                mochi_i18n::text("app.agenda.no_free_time_next_two_weeks").into();
            return;
        };
        if self.agenda_schedule_task(task_id, start, end).is_some() {
            self.sched.view.date = start.date();
            self.sched.view.month = start.date();
            if self.sched.view.view == View::Day {
                self.sched.view.scroll_to_now = true;
            }
            self.agenda_refresh_panel();
        }
    }

    // ---------- 上级 / 项目选择 ----------

    fn agenda_open_picker(&mut self, slot: PickSlot, x: f32, y: f32) {
        let st = &self.sched.view;
        let (Some(pn), Some(data)) = (st.panel.as_ref(), st.data.as_ref()) else {
            return;
        };
        let kind = pn.kind();
        let mut items: Vec<MenuItem<MenuAction>> = Vec::new();
        let pick = |label: String, id: Option<String>| {
            MenuItem::new(label, MenuAction::AgendaPick(slot, id))
        };
        match (slot, kind) {
            (PickSlot::Project, _) => {
                items.push(pick(
                    mochi_i18n::text("app.agenda.picker.no_project").into(),
                    None,
                ));
                for p in data
                    .projects
                    .iter()
                    .filter(|p| p.deleted_at.is_none() && p.archived_at.is_none())
                {
                    items.push(pick(p.name.clone(), Some(p.id.clone())));
                }
            }
            (PickSlot::Parent, Kind::Task | Kind::Routine) => {
                items.push(pick(
                    mochi_i18n::text("app.agenda.picker.no_goal").into(),
                    None,
                ));
                for g in data.goals.iter().filter(|g| {
                    g.deleted_at.is_none() && g.archived_at.is_none() && g.status.is_open()
                }) {
                    items.push(pick(
                        mochi_i18n::message(
                            "app.agenda.picker.goal",
                            &[("title", g.title.clone())],
                        ),
                        Some(g.id.clone()),
                    ));
                }
            }
            (PickSlot::Parent, Kind::Goal) => {
                items.push(pick(
                    mochi_i18n::text("app.agenda.picker.no_wish").into(),
                    None,
                ));
                for w in data
                    .wishes
                    .iter()
                    .filter(|w| w.deleted_at.is_none() && w.archived_at.is_none())
                {
                    items.push(pick(
                        mochi_i18n::message(
                            "app.agenda.picker.wish",
                            &[("title", w.title.clone())],
                        ),
                        Some(w.id.clone()),
                    ));
                }
            }
            (PickSlot::Parent, Kind::Entry) => {
                items.push(pick(
                    mochi_i18n::text("app.agenda.picker.standalone_schedule").into(),
                    None,
                ));
                let now = st.now;
                let mut tasks: Vec<&mochi_core::agenda::Task> = data
                    .tasks
                    .iter()
                    .filter(|t| query::is_visible_task(t) && t.status.is_open())
                    .collect();
                query::sort_tasks(&mut tasks, now);
                for t in tasks.into_iter().take(60) {
                    items.push(pick(
                        mochi_i18n::message(
                            "app.agenda.picker.task",
                            &[("title", t.title.clone())],
                        ),
                        Some(t.id.clone()),
                    ));
                }
            }
            _ => return,
        }
        let anchor = self
            .agenda_active_panel_layout()
            .rect_of(&Hit::Panel(panel::Hit::Pick(slot)))
            .unwrap_or_else(|| Rect::new(x, y, x, y));
        let viewport = self.renderer.viewport();
        let menu = Menu::open_anchored(items, anchor, viewport)
            .with_min_width(anchor.width().max(220.0), viewport);
        self.overlays.menu = Some(menu);
    }

    /// 选择器选中后：新建面板只记下；已有记录立即建立 / 解除关联（不改子项的标题、日期、状态）。
    pub(super) fn agenda_pick(&mut self, slot: PickSlot, value: Option<String>) {
        if self.sched.view.is_read_only() {
            return;
        }
        let Some(pn) = self.sched.view.panel.as_mut() else {
            return;
        };
        if pn.is_new() {
            match slot {
                PickSlot::Parent => pn.picks.parent = value,
                PickSlot::Project => pn.picks.project = value,
            }
            return;
        }
        let Some(id) = pn.record_id().map(str::to_owned) else {
            return;
        };
        match slot {
            PickSlot::Parent => {
                self.agenda_mutate(None, |ed| {
                    let id = if id.contains('@') {
                        ed.resolve_entry(&id)?
                    } else {
                        id.clone()
                    };
                    ed.link(&id, value.as_deref())
                });
            }
            PickSlot::Project => {
                self.agenda_patch(
                    &id,
                    "project_id",
                    value.map_or(serde_json::Value::Null, |v| json!(v)),
                );
            }
        }
        self.agenda_refresh_panel();
    }
}

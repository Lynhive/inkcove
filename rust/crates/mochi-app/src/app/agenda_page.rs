//! 日程待办页的控制器：读写数据、撤销重做、点击、拖拽、键盘、一句话添加、自动排入。
//!
//! 所有修改都走 [`App::agenda_mutate`]：在写锁内读最新数据、改、写回，同时把精确的变更集
//! 压进撤销栈。界面只和 `ui::agenda::Hit` 打交道。
use super::*;
use crate::ui::agenda::{self, day, panel, side, DragKind, Hit, Toast, View};
use mochi_core::agenda::{query, time as at, EntryStatus, Kind, RoutineStatus, Source, TaskStatus};

const UNDO_LIMIT: usize = 100;

impl App {
    pub(super) fn agenda_push_undo(&mut self, change: mochi_core::agenda::ChangeSet) {
        if change.is_empty() {
            return;
        }
        if let Some(store) = self.agenda_store() {
            self.agenda_bind_workspace(&store);
        }
        self.sched.undo.push(change);
        if self.sched.undo.len() > UNDO_LIMIT {
            self.sched.undo.remove(0);
        }
        self.sched.redo.clear();
    }

    pub(super) fn schedule_undo(&mut self) -> bool {
        if !self.agenda_refresh_for_edit() {
            return true;
        }
        let Some(change) = self.sched.undo.pop() else {
            self.sched.view.toast = Some(Toast {
                message: mochi_i18n::text("app.agenda.undo.nothing_to_undo").into(),
                undo: false,
            });
            return true;
        };
        let Some(store) = self.agenda_store() else {
            return false;
        };
        match store.apply(Source::User, &change.inverted(), true) {
            Ok(_) => {
                self.sched.view.error.clear();
                self.sched.view.toast = Some(Toast {
                    message: mochi_i18n::text("app.agenda.undo.done").into(),
                    undo: false,
                });
                self.sched.redo.push(change);
            }
            Err(error) => {
                self.sched.view.toast = None;
                self.sched.view.error = mochi_i18n::message(
                    "app.agenda.undo.conflict",
                    &[("error", error.to_string())],
                );
            }
        }
        let failure = std::mem::take(&mut self.sched.view.error);
        self.reload_schedule();
        if failure.is_empty() {
            self.desktop_mark_stale();
        } else {
            self.sched.view.error = failure;
        }
        true
    }

    pub(super) fn schedule_redo(&mut self) -> bool {
        if !self.agenda_refresh_for_edit() {
            return true;
        }
        let Some(change) = self.sched.redo.pop() else {
            return true;
        };
        let Some(store) = self.agenda_store() else {
            return false;
        };
        match store.apply(Source::User, &change, true) {
            Ok(_) => {
                self.sched.view.error.clear();
                self.sched.view.toast = Some(Toast {
                    message: mochi_i18n::text("app.agenda.redo.done").into(),
                    undo: false,
                });
                self.sched.undo.push(change);
            }
            Err(error) => {
                self.sched.view.toast = None;
                self.sched.view.error =
                    mochi_i18n::message("app.agenda.redo.failed", &[("error", error.to_string())]);
            }
        }
        let failure = std::mem::take(&mut self.sched.view.error);
        self.reload_schedule();
        if failure.is_empty() {
            self.desktop_mark_stale();
        } else {
            self.sched.view.error = failure;
        }
        true
    }

    // ---------- 绘制 ----------

    pub(super) fn paint_schedule(&mut self, area: Rect, p: &Palette) {
        self.agenda_refresh_if_stale();
        // Pointer moves are not guaranteed between a click and the next paint.
        // Reconcile hover from the last sampled position so native focus and
        // painted feedback stay aligned after the layout is rebuilt.
        let pointer = self.sched.view.pointer;
        let sidebar_inspector = !self.sched.view.is_read_only()
            && (self.agenda_read_popup_active()
                || (self.sched.view.panel_docked
                    && self.state.right_panel == RightPanel::AgendaInspector));
        let hovered = pointer.and_then(|(x, y)| {
            let side = &self.sched.inspector_layout;
            if sidebar_inspector && side.panel_rect.contains(x, y) {
                side.hit(x, y)
            } else {
                self.sched.layout.hit(x, y)
            }
        });
        self.sched.view.hovered = hovered;
        let focus = self.agenda_focused();
        let st = &mut self.sched.view;
        st.now = at::now();
        if st.scroll_to_now
            && st.view == View::Day
            && st.query.is_empty()
            && !st.compatibility_details
            && st.compatibility_record.is_none()
        {
            st.scroll_to_now = false;
            let target = match st.data.as_ref() {
                Some(_) if st.days().contains(&st.today()) => {
                    at::minute_of_day(st.now) as i64 - 120
                }
                Some(data) => agenda::work_minutes(data).0 - 30,
                None => 8 * 60,
            };
            st.scroll = (target.max(0) as f32 / 60.0 * day::hour_height()).max(0.0);
        }
        let mark = self.list.len();
        let mut lay = agenda::paint(&mut self.list, area, st, focus, p);
        // 越界的滚动夹紧后重画一次，避免底部露出空白。
        let mut again = false;
        if let Some(key) = st.reveal_key.take() {
            if let Some((_, record)) = lay.record_bounds.iter().find(|(id, _)| id == &key) {
                let shift = if record.top < lay.viewport.top {
                    record.top - lay.viewport.top
                } else if record.bottom > lay.viewport.bottom {
                    record.bottom - lay.viewport.bottom
                } else {
                    0.0
                };
                if shift != 0.0 {
                    st.scroll = (st.scroll + shift).clamp(0.0, lay.max_scroll());
                    again = true;
                }
            }
        }
        if st.scroll > lay.max_scroll() {
            st.scroll = lay.max_scroll();
            again = true;
        }
        if st.todo_scroll > lay.max_todo_scroll() {
            st.todo_scroll = lay.max_todo_scroll();
            again = true;
        }
        if let Some(pn) = st.panel.as_mut() {
            if !st.compatibility.is_read_only()
                && st.write_mode
                && !st.panel_docked
                && pn.scroll > lay.max_panel_scroll()
            {
                pn.scroll = lay.max_panel_scroll();
                again = true;
            }
        }
        if again {
            self.list.truncate(mark);
            lay = agenda::paint(&mut self.list, area, st, focus, p);
        }
        // Scrolling or opening the inspector can move controls under a stationary pointer.
        let hovered = st.pointer.and_then(|(x, y)| {
            if sidebar_inspector && self.sched.inspector_layout.panel_rect.contains(x, y) {
                self.sched.inspector_layout.hit(x, y)
            } else {
                lay.hit(x, y)
            }
        });
        if st.hovered != hovered {
            st.hovered = hovered;
            self.list.truncate(mark);
            lay = agenda::paint(&mut self.list, area, st, focus, p);
        }
        self.sched.layout = lay;
    }

    pub(super) fn paint_schedule_sidebar(&mut self, area: Rect, p: &Palette) {
        self.agenda_refresh_if_stale();
        self.sched.side_layout = side::paint(&mut self.list, area, &self.sched.view, p);
    }

    pub(super) fn on_schedule_sidebar_click(&mut self, x: f32, y: f32) {
        let Some(hit) = self.sched.side_layout.hit(x, y) else {
            return;
        };
        self.agenda_commit_panel();
        if matches!(
            self.focus,
            Focus::ScheduleQuick | Focus::ScheduleQuery | Focus::ScheduleForm
        ) {
            self.agenda_blur();
        }
        let st = &mut self.sched.view;
        match hit {
            side::SideHit::View(view) => {
                st.query.clear();
                if view == View::Day && st.view == View::Day {
                    st.goto_today();
                }
                st.set_view(view);
                if view == View::History {
                    self.sched.view.history = self
                        .agenda_store()
                        .map(|s| s.history(200))
                        .unwrap_or_default();
                }
            }
            side::SideHit::Day(date) => {
                st.query.clear();
                if st.view == View::WeekPlan {
                    st.select_week_day(date);
                } else {
                    st.goto_day(date);
                }
            }
            side::SideHit::MonthPrev => st.month = at::add_months(st.month, -1),
            side::SideHit::MonthNext => st.month = at::add_months(st.month, 1),
            side::SideHit::New => self.agenda_new(
                match self.sched.view.view {
                    View::WeekPlan => Kind::Entry,
                    View::Countdowns => Kind::Countdown,
                    _ => Kind::Task,
                },
                None,
                None,
            ),
            side::SideHit::Open(key) => self.agenda_open_in_place(&key),
        }
    }

    // ---------- 打开、新建 ----------

    pub(super) fn agenda_panel_default_docked(&self) -> bool {
        self.settings
            .get("schedule.writeMode")
            .map(|value| value == "true")
            .unwrap_or_else(|| {
                crate::ui::settings_values::text("schedule.panelPlacement", "inline") == "sidebar"
            })
    }

    fn agenda_panel_should_dock_next(&self) -> bool {
        self.sched
            .view
            .panel_placement_override
            .unwrap_or_else(|| self.agenda_panel_default_docked())
    }

    pub(super) fn agenda_apply_panel_placement(&mut self, docked: bool) {
        if self.sched.view.is_read_only() {
            return;
        }
        self.sched.view.panel_docked = docked;
        self.sched.view.write_mode = docked;
        if docked {
            self.set_right_panel(RightPanel::AgendaInspector);
        } else if self.state.right_panel == RightPanel::AgendaInspector {
            let fallback = if self.state.ai_panel_open {
                RightPanel::Assistant
            } else if self.state.outline_in_ai_sidebar {
                RightPanel::Outline
            } else {
                RightPanel::Assistant
            };
            // The inspector remains visible while it moves back into the schedule
            // page. Preserve its active field and in-progress text across the move.
            let field_focus = self.sched.view.panel.as_ref().and_then(|panel| panel.focus);
            let preserve_focus = self.focus == Focus::ScheduleForm && field_focus.is_some();
            if preserve_focus {
                self.focus = Focus::Main;
            }
            self.set_right_panel(fallback);
            if preserve_focus {
                self.focus = Focus::ScheduleForm;
                if let Some(panel) = self.sched.view.panel.as_mut() {
                    panel.focus = field_focus;
                }
            }
        }
    }

    pub(super) fn agenda_toggle_panel_docked(&mut self) {
        self.agenda_set_write_mode(!self.sched.view.write_mode);
        self.sync_state();
        self.invalidate_main();
    }

    /// 在当前视图里打开检查器（不切视图）。
    pub(super) fn agenda_open_in_place(&mut self, key: &str) {
        self.agenda_refresh_if_stale();
        if self.sched.view.is_read_only() {
            self.agenda_open_compatibility_record(key);
            return;
        }
        self.agenda_commit_panel();
        if self.sched.view.is_read_only() {
            self.agenda_open_compatibility_record(key);
            return;
        }
        let docked = self.agenda_panel_should_dock_next();
        if self.focus == Focus::ScheduleForm {
            self.agenda_blur();
        }
        let st = &mut self.sched.view;
        let Some(data) = st.data.as_ref() else { return };
        match panel::Panel::open(data, key) {
            Some(pn) => {
                st.selected = Some(key.to_owned());
                st.panel = Some(pn);
                st.panel_docked = docked;
            }
            None => st.error = mochi_i18n::text("app.agenda.record_missing").into(),
        }
        if self.sched.view.panel.is_some() {
            self.agenda_apply_panel_placement(docked);
            self.agenda_refresh_document_chips();
        }
    }

    /// 从别处（首页、链接、收集面板、Agent）跳到某条记录：切到合适的视图再打开。
    pub(super) fn agenda_open(&mut self, key: &str) -> bool {
        self.agenda_commit_panel();
        if self.focus == Focus::ScheduleForm {
            self.agenda_blur();
        }
        let placement_override = self.sched.view.panel_placement_override;
        self.state.view = WorkspaceView::Schedule;
        self.reload_schedule();
        if self.sched.view.is_read_only() {
            let found = self.agenda_open_compatibility_record(key);
            self.focus = Focus::Main;
            self.sync_state();
            return found;
        }
        self.sched.view.panel_placement_override = placement_override;
        let docked = placement_override.unwrap_or_else(|| self.agenda_panel_default_docked());
        let now = at::now();
        let st = &mut self.sched.view;
        let Some(data) = st.data.as_ref() else {
            return false;
        };
        st.query.clear();
        let head = key.split('@').next().unwrap_or(key);
        match Kind::of_id(head) {
            Some(Kind::Entry) | Some(Kind::Routine)
                if key.contains('@') || head.starts_with("ent") =>
            {
                if let Some(slot) = query::slot_by_key(data, key, now) {
                    st.goto_day(slot.start.date());
                }
            }
            Some(Kind::Task) => st.set_view(View::Todos),
            Some(Kind::Goal) => {
                let completed = data
                    .goal(head)
                    .is_some_and(|goal| goal.status == mochi_core::agenda::GoalStatus::Achieved);
                st.set_view(View::Goals);
                st.completed_only = completed;
            }
            Some(Kind::Wish) => {
                let completed = data
                    .wish(head)
                    .is_some_and(|wish| wish.status == mochi_core::agenda::WishStatus::Realized);
                st.set_view(View::Wishes);
                st.completed_only = completed;
            }
            Some(Kind::Routine) => st.set_view(View::Routines),
            Some(Kind::Project) => st.set_view(View::Projects),
            Some(Kind::Countdown) => {
                st.set_view(View::Countdowns);
                st.countdown_filter = agenda::countdown::Filter::All;
            }
            _ => {}
        }
        let found = self
            .sched
            .view
            .data
            .as_ref()
            .and_then(|d| panel::Panel::open(d, key));
        let ok = found.is_some();
        if let Some(pn) = found {
            self.sched.view.selected = Some(key.to_owned());
            self.sched.view.panel = Some(pn);
            self.sched.view.panel_docked = docked;
            self.agenda_apply_panel_placement(docked);
            self.agenda_refresh_document_chips();
        } else {
            self.show_global_error_in(
                crate::ui::notifications::Category::Schedule,
                mochi_i18n::text("app.agenda.referenced_entry_deleted"),
            );
        }
        self.focus = Focus::Main;
        self.sync_state();
        ok
    }

    /// 打开新建面板。
    pub(super) fn agenda_new(
        &mut self,
        kind: Kind,
        span: Option<(chrono::NaiveDateTime, chrono::NaiveDateTime)>,
        parent: Option<String>,
    ) {
        if !self.agenda_refresh_for_edit() {
            return;
        }
        self.agenda_commit_panel();
        if self.sched.view.is_read_only() || self.sched.view.data.is_none() {
            return;
        }
        let docked = self.agenda_panel_should_dock_next();
        let st = &mut self.sched.view;
        let date = if matches!(st.view, View::Day | View::WeekPlan) {
            st.date
        } else {
            st.today()
        };
        let span = span.or_else(|| {
            let data = st.data.as_ref()?;
            agenda::next_free(data, date, st.now, 60).filter(|(start, _)| start.date() == date)
        });
        let mut fresh = panel::Panel::new_record(kind, date, span, parent);
        if st.view == View::WeekPlan && kind == Kind::Task {
            if let Some(field) = fresh.field_mut(panel::Field::Planned) {
                field.set_text(&at::date_key(date));
            }
        }
        st.panel = Some(fresh);
        st.panel_docked = docked;
        self.agenda_apply_panel_placement(docked);
        self.agenda_focus_field(panel::Field::Title);
    }

    pub(super) fn agenda_focus_field(&mut self, field: panel::Field) {
        if self.sched.view.is_read_only() {
            return;
        }
        if let Some(pn) = self.sched.view.panel.as_mut() {
            if pn.has(field) {
                pn.focus = Some(field);
                if let Some(f) = pn.field_mut(field) {
                    f.select_all();
                }
                self.focus = Focus::ScheduleForm;
            }
        }
    }

    pub(super) fn agenda_blur(&mut self) {
        if let Some(pn) = self.sched.view.panel.as_mut() {
            pn.focus = None;
        }
        self.focus = Focus::Main;
    }

    // ---------- 主区点击 ----------

    pub(super) fn on_schedule_click(&mut self, x: f32, y: f32) {
        self.agenda_refresh_if_stale();
        let Some(hit) = self.sched.layout.hit(x, y) else {
            return;
        };
        if self.sched.view.is_read_only() && !hit.allowed_when_read_only() {
            return;
        }
        self.sched.view.pointer = Some((x, y));
        self.sched.view.hovered = Some(hit.clone());
        self.sched.view.pressed = Some(hit.clone());
        let same_field = matches!(
            (&hit, self.sched.view.panel.as_ref().and_then(|p| p.focus)),
            (Hit::Panel(panel::Hit::Field(a)), Some(b)) if *a == b
        );
        let moves_panel = matches!(&hit, Hit::Panel(panel::Hit::ToggleDocked));
        if self.focus == Focus::ScheduleForm && !same_field && !moves_panel {
            self.agenda_commit_panel();
        }
        let keeps_focus = matches!(
            (&hit, self.focus),
            (Hit::QuickInput | Hit::QuickSubmit, Focus::ScheduleQuick)
                | (Hit::Query | Hit::ClearQuery, Focus::ScheduleQuery)
                | (Hit::Panel(panel::Hit::Field(_)), Focus::ScheduleForm)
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
        let now = at::now();
        self.sched.view.now = now;
        match hit {
            Hit::Blank => self.sched.view.selected = None,
            Hit::CompatibilityDetails => {
                self.sched.view.compatibility_details = true;
                self.sched.view.compatibility_record = None;
                self.sched.view.scroll = 0.0;
            }
            Hit::CompatibilityClose => self.sched.view.close_compatibility_details(),
            Hit::QuickInput => {
                self.focus = Focus::ScheduleQuick;
                let r = self.sched.layout.quick;
                self.sched.view.quick.click(x - r.left - 32.0, false);
            }
            Hit::QuickSubmit => self.submit_quick_add(),
            Hit::Query => {
                self.sched.view.close_compatibility_details();
                self.focus = Focus::ScheduleQuery;
                let r = self.sched.layout.query;
                self.sched.view.query.click(x - r.left - 30.0, false);
            }
            Hit::ClearQuery => {
                self.sched.view.query.clear();
                self.sched.view.scroll = 0.0;
            }
            Hit::Prev => self.sched.view.step(false),
            Hit::Next => self.sched.view.step(true),
            Hit::Today => self.sched.view.goto_today(),
            Hit::SetWeek(week) => {
                self.sched.view.week = week;
                self.sched.view.scroll_to_now = true;
            }
            Hit::SetTodoMonth(month) => {
                self.sched.view.todo_month = month;
                self.sched.view.scroll = 0.0;
            }
            Hit::ToggleShowDone => self.sched.view.show_done = !self.sched.view.show_done,
            Hit::SetCompletion(completed) => {
                self.sched.view.completed_only = completed;
                self.sched.view.scroll = 0.0;
            }
            Hit::SetCountdownFilter(filter) => {
                self.sched.view.countdown_filter = filter;
                self.sched.view.scroll = 0.0;
            }
            Hit::CountdownPin(id) => {
                let pinned = self
                    .sched
                    .view
                    .data
                    .as_ref()
                    .and_then(|d| d.countdown(&id))
                    .is_some_and(|c| c.pinned);
                let next = !pinned;
                let toast = mochi_i18n::text(if next {
                    "ui.agenda.countdown.pin_toast"
                } else {
                    "ui.agenda.countdown.unpin_toast"
                });
                let mut patch = serde_json::Map::new();
                patch.insert("pinned".into(), serde_json::json!(next));
                self.agenda_mutate(Some(toast.into()), |ed| ed.update(&id, &patch));
            }
            Hit::AiPlan => self.agenda_ai_plan(),
            Hit::ToggleWriteMode => self.agenda_set_write_mode(!self.sched.view.write_mode),
            Hit::Summarize => {
                use mochi_core::agenda::reports::ReportPeriod;
                let period = match self.sched.view.view {
                    View::Month => ReportPeriod::Month,
                    View::WeekPlan => ReportPeriod::Week,
                    View::Day if self.sched.view.week => ReportPeriod::Week,
                    _ => ReportPeriod::Day,
                };
                self.agenda_request_report(period);
            }
            Hit::AutoPlace => self.agenda_auto_place(),
            Hit::PlanAccept => self.agenda_plan_accept(),
            Hit::PlanDiscard => {
                self.sched.view.plan = None;
                self.sched.view.plan_unchecked.clear();
            }
            Hit::PlanToggle(index) => {
                if !self.sched.view.plan_unchecked.remove(&index) {
                    self.sched.view.plan_unchecked.insert(index);
                }
            }
            Hit::AiReviewToggle(index) => {
                if let Some(review) = self.sched.view.ai_review.as_mut() {
                    review.toggle(index);
                }
            }
            Hit::AiReviewSlot(index) => {
                self.agenda_begin_drag(DragKind::AiReviewMove { index }, x, y, None);
            }
            Hit::AiReviewResize(index) => {
                self.agenda_begin_drag(DragKind::AiReviewResize { index }, x, y, None);
            }
            Hit::AiReviewAccept => {
                if let Some(raw) = self.sched.view.ai_review.as_ref().map(|r| r.raw.clone()) {
                    self.apply_schedule_review(raw, true);
                }
            }
            Hit::AiReviewReject => {
                if let Some(raw) = self.sched.view.ai_review.as_ref().map(|r| r.raw.clone()) {
                    self.apply_schedule_review(raw, false);
                }
            }
            Hit::AiReviewDismiss => {
                self.sched.view.ai_review = None;
                self.sched.view.error.clear();
            }
            Hit::StartFocus { id, title } => self.start_agenda_focus(id, title),
            Hit::OpenDailyNote(date) => self.open_daily_note(date),
            Hit::New(kind) => self.agenda_new(kind, None, None),
            Hit::Undo => {
                self.schedule_undo();
            }
            Hit::DismissToast => {
                self.sched.view.toast = None;
                self.sched.view.error.clear();
            }
            Hit::Grid => self.agenda_begin_drag(DragKind::Create, x, y, None),
            Hit::Slot(key) => {
                if self.sched.view.is_read_only() {
                    self.agenda_open_compatibility_record(&key);
                    return;
                }
                self.sched.view.selected = Some(key.clone());
                let all_day = self
                    .sched
                    .view
                    .data
                    .as_ref()
                    .and_then(|d| query::slot_by_key(d, &key, now))
                    .is_none_or(|s| s.all_day);
                if all_day || self.sched.layout.geo.is_none() {
                    self.agenda_open_in_place(&key);
                } else {
                    self.agenda_begin_drag(DragKind::Move { key }, x, y, None);
                }
            }
            Hit::SlotResize(key) => self.agenda_begin_drag(DragKind::Resize { key }, x, y, None),
            Hit::SlotConfirm(key, status) | Hit::Confirm(key, status) => {
                self.agenda_confirm(&key, status)
            }
            Hit::DayHead(date) => {
                self.sched.view.week = false;
                self.sched.view.goto_day(date);
            }
            Hit::Todo(id) => {
                if self.sched.view.is_read_only() {
                    self.agenda_open_compatibility_record(&id);
                    return;
                }
                self.sched.view.selected = Some(id.clone());
                if self.sched.view.view == View::Day
                    && self.sched.layout.geo.is_some()
                    && self.sched.view.query.is_empty()
                {
                    let minutes = self.agenda_block_minutes(&id);
                    self.agenda_begin_drag(
                        DragKind::Todo {
                            task_id: id,
                            minutes,
                        },
                        x,
                        y,
                        Some(minutes),
                    );
                } else {
                    self.agenda_open_in_place(&id);
                }
            }
            Hit::Check(id) => self.agenda_toggle_task(&id),
            Hit::Day(date) => self.sched.view.goto_day(date),
            Hit::WeekSelectDay(date) => self.sched.view.select_week_day(date),
            Hit::WeekNew(date) => {
                self.sched.view.select_week_day(date);
                self.agenda_new(Kind::Entry, None, None);
            }
            Hit::Open(id) => self.agenda_open_in_place(&id),
            Hit::ConfirmAndComplete(key) => self.agenda_complete_block_and_task(&key),
            Hit::ConfirmAll => {
                let keys: Vec<String> = self
                    .sched
                    .view
                    .data
                    .as_ref()
                    .map(|d| {
                        query::confirm_queue(d, now)
                            .into_iter()
                            .map(|s| s.key)
                            .collect()
                    })
                    .unwrap_or_default();
                self.agenda_mutate(None, |ed| {
                    for key in &keys {
                        ed.confirm(key, EntryStatus::Done)?;
                    }
                    Ok(())
                });
            }
            Hit::Restore(id) => {
                self.agenda_mutate(Some(mochi_i18n::text("app.common.restored").into()), |ed| {
                    ed.restore(&id)
                });
            }
            Hit::Purge(id) => {
                self.agenda_mutate(
                    Some(mochi_i18n::text("app.common.deleted_permanently").into()),
                    |ed| ed.purge(&id),
                );
            }
            Hit::RoutineToggle(id) => {
                let active = self
                    .sched
                    .view
                    .data
                    .as_ref()
                    .and_then(|d| d.routine(&id))
                    .is_some_and(|r| r.status == RoutineStatus::Active);
                let status = if active {
                    RoutineStatus::Paused
                } else {
                    RoutineStatus::Active
                };
                self.agenda_mutate(None, |ed| ed.set_routine_status(&id, status));
            }
            Hit::ResumeRoutine(routine_id) => {
                let today = self.sched.view.today();
                let toast = mochi_i18n::text("ui.agenda.experience.todo.habit_resumed_toast");
                if let Some(Some(today_id)) = self.agenda_mutate(Some(toast.into()), |ed| {
                    ed.resume_routine(&routine_id, today)
                }) {
                    self.sched.view.selected = Some(today_id.clone());
                    self.sched.view.reveal_key = Some(today_id);
                }
            }
            Hit::RolloverCarryover => {
                let today = self.sched.view.today();
                let toast = mochi_i18n::text("ui.agenda.experience.todo.carryover_moved_toast");
                self.agenda_mutate(Some(toast.into()), |ed| {
                    ed.rollover_carryover_tasks(today).map(|_| ())
                });
            }
            Hit::ViewSwitch(view) => self.sched.view.set_view(view),
            Hit::AllDayToggle => {
                self.sched.view.all_day_expanded = !self.sched.view.all_day_expanded;
            }
            Hit::Panel(h) => self.agenda_panel_hit(h, x, y),
        }
    }

    /// 给任务排一块时间用多长：剩余估时，否则默认块长。
    fn agenda_block_minutes(&self, task_id: &str) -> i64 {
        let Some(data) = self.sched.view.data.as_ref() else {
            return 60;
        };
        let default = data.settings.default_block_minutes.max(15) as i64;
        let Some(task) = data.task(task_id) else {
            return default;
        };
        let facts = query::task_facts(data, task, self.sched.view.now);
        match task.estimate_minutes {
            Some(total) => {
                let left = total as i64 - facts.done_minutes - facts.planned_minutes;
                if left >= 15 {
                    left.min(180)
                } else {
                    default
                }
            }
            None => default,
        }
    }

    // ---------- 拖拽 ----------

    fn agenda_begin_drag(&mut self, kind: DragKind, x: f32, y: f32, length: Option<i64>) {
        if self.sched.view.is_read_only() {
            return;
        }
        let Some(geo) = self.sched.layout.geo.clone() else {
            return;
        };
        let now = self.sched.view.now;
        let mut date = geo.date_at(x).unwrap_or(self.sched.view.date);
        let minute = geo.minute_at(y);
        let (start, end, grab) = match &kind {
            DragKind::Create => {
                let m = agenda::snap(minute - agenda::SNAP / 2);
                (m, m + agenda::SNAP, m)
            }
            DragKind::Move { key } | DragKind::Resize { key } => {
                let Some(slot) = self
                    .sched
                    .view
                    .data
                    .as_ref()
                    .and_then(|d| query::slot_by_key(d, key, now))
                else {
                    return;
                };
                let s = (slot.start - at::at_minute(date, 0)).num_minutes();
                let e = s + slot.minutes();
                let minute = geo.pointer_minute(y);
                let grab = if matches!(&kind, DragKind::Resize { .. }) {
                    minute - e
                } else {
                    minute - s
                };
                (s, e, grab)
            }
            DragKind::Todo { .. } => {
                let len = length.unwrap_or(60);
                (0, len, (len / 4).min(15))
            }
            DragKind::AiReviewMove { index } | DragKind::AiReviewResize { index } => {
                let Some((item_date, s, e)) = self
                    .sched
                    .view
                    .ai_review
                    .as_ref()
                    .and_then(|rv| {
                        rv.items
                            .iter()
                            .find(|i| i.op_index == *index && i.can_drag())
                    })
                    .and_then(|i| Some((i.date?, i.start_min?, i.end_min?)))
                else {
                    return;
                };
                date = item_date;
                let minute = geo.pointer_minute(y);
                let grab = if matches!(&kind, DragKind::AiReviewResize { .. }) {
                    minute - e
                } else {
                    minute - s
                };
                (s, e, grab)
            }
        };
        self.sched.view.drag = Some(agenda::Drag {
            kind,
            origin: (x, y),
            grab_min: grab,
            date,
            start,
            end,
            moved: false,
            inside: true,
        });
        self.drag = Some(Drag {
            target: DragTarget::ScheduleBlock,
            grab_offset: 0.0,
        });
    }

    pub(super) fn schedule_drag_to(&mut self, x: f32, y: f32) -> bool {
        if self
            .panels
            .version
            .diff_view
            .as_ref()
            .is_some_and(|s| s.scrollbar.dragging())
        {
            return false;
        }
        if self.sched.view.drag.is_none()
            && self
                .drag
                .is_some_and(|d| d.target == DragTarget::ScheduleBlock)
        {
            self.drag = None;
            return false;
        }
        if self.sched.view.is_read_only() {
            return false;
        }
        let Some(geo) = self.sched.layout.geo.clone() else {
            return false;
        };
        let max = self.sched.layout.max_scroll();
        let st = &mut self.sched.view;
        let Some(drag) = st.drag.as_mut() else {
            return false;
        };
        let before = (drag.date, drag.start, drag.end, drag.moved, drag.inside);
        drag.update(&geo, x, y);
        let changed = before != (drag.date, drag.start, drag.end, drag.moved, drag.inside);
        if drag.moved && drag.inside {
            if y > geo.grid.bottom - 24.0 {
                st.scroll = (st.scroll + 12.0).min(max);
            } else if y < geo.grid.top + 24.0 {
                st.scroll = (st.scroll - 12.0).max(0.0);
            }
        }
        changed
    }

    pub(super) fn finish_schedule_drag(&mut self) {
        let _ = self.end_time_machine_diff_scrollbar_drag();
        if self.sched.view.is_read_only() {
            self.sched.view.drag = None;
            return;
        }
        self.sched.view.pressed = None;
        let Some(drag) = self.sched.view.drag.take() else {
            return;
        };
        let now = self.sched.view.now;
        let (start, end) = drag.span();
        match drag.kind {
            DragKind::Create => {
                if drag.moved && drag.inside {
                    self.agenda_new(Kind::Entry, Some((start, end)), None);
                } else if !drag.moved {
                    if self.sched.view.panel.is_some() {
                        self.sched.view.panel = None;
                    } else {
                        let len = self
                            .sched
                            .view
                            .data
                            .as_ref()
                            .map_or(60, |d| d.settings.default_block_minutes.max(15) as i64);
                        let s = at::at_minute(drag.date, drag.start);
                        self.agenda_new(
                            Kind::Entry,
                            Some((s, s + chrono::Duration::minutes(len))),
                            None,
                        );
                    }
                }
            }
            DragKind::Move { key } | DragKind::Resize { key } => {
                if !drag.moved {
                    self.agenda_open_in_place(&key);
                    return;
                }
                if !drag.inside {
                    return;
                }
                let unchanged = self
                    .sched
                    .view
                    .data
                    .as_ref()
                    .and_then(|d| query::slot_by_key(d, &key, now))
                    .is_some_and(|s| s.start == start && s.end == end);
                if unchanged {
                    return;
                }
                if let Some(id) = self.agenda_mutate(None, |ed| {
                    let id = ed.resolve_entry(&key)?;
                    ed.move_entry(&id, start, end)?;
                    Ok(id)
                }) {
                    self.sched.view.selected = Some(id);
                }
            }
            DragKind::Todo { task_id, .. } => {
                if !drag.moved {
                    self.agenda_open_in_place(&task_id);
                    return;
                }
                if !drag.inside {
                    return;
                }
                self.agenda_schedule_task(&task_id, start, end);
            }
            DragKind::AiReviewMove { index } | DragKind::AiReviewResize { index } => {
                if !drag.moved {
                    if let Some(rv) = self.sched.view.ai_review.as_mut() {
                        rv.toggle(index);
                    }
                    return;
                }
                if !drag.inside {
                    return;
                }
                if let Some(rv) = self.sched.view.ai_review.as_mut() {
                    rv.update_span(index, drag.date, drag.start, drag.end);
                }
            }
        }
    }

    /// 给任务新增一个时间块（从不改动已有的块和任务本身）。
    pub(super) fn agenda_schedule_task(
        &mut self,
        task_id: &str,
        start: chrono::NaiveDateTime,
        end: chrono::NaiveDateTime,
    ) -> Option<String> {
        let id = self.agenda_mutate(None, |ed| {
            ed.schedule_task(task_id, &at::stamp(start), &at::stamp(end))
        })?;
        self.sched.view.selected = Some(id.clone());
        Some(id)
    }

    // ---------- 常用动作 ----------

    pub(super) fn agenda_confirm(&mut self, key: &str, status: EntryStatus) {
        if self.sched.view.is_read_only() {
            return;
        }
        if matches!(status, EntryStatus::Done | EntryStatus::Skipped)
            && self
                .sched
                .view
                .data
                .as_ref()
                .and_then(|data| query::slot_by_key(data, key, self.sched.view.now))
                .is_some_and(|slot| !slot.schedule_type.tracks_completion())
        {
            return;
        }
        if let Some(id) = self.agenda_mutate(None, |ed| ed.confirm(key, status)) {
            if self.sched.view.panel.as_ref().and_then(|p| p.record_id()) == Some(key) {
                self.agenda_open_in_place(&id);
            }
        }
    }

    /// 勾选 / 取消勾选任务。完成时如有未来的计划块，询问是否一并取消（默认保留）。
    pub(super) fn agenda_toggle_task(&mut self, id: &str) {
        if self.sched.view.is_read_only() {
            return;
        }
        let Some(task) = self.sched.view.data.as_ref().and_then(|d| d.task(id)) else {
            return;
        };
        if task.status.is_open() {
            let today = self.sched.view.today();
            let routine_for_today = task.routine_id.clone().filter(|_| {
                task.occurrence
                    .as_deref()
                    .and_then(at::parse_date)
                    .is_some_and(|d| d >= today)
            });
            let result = self.agenda_mutate(None, |ed| {
                let future = ed.complete_task(id)?;
                if let Some(rid) = routine_for_today.as_deref() {
                    ed.settle_past_routine_occurrences(rid, today)?;
                }
                Ok(future)
            });
            if let Some(future) = result {
                self.agenda_ask_future(
                    id,
                    future.entry_ids,
                    mochi_i18n::text("app.agenda.task_completed"),
                );
            }
        } else {
            self.agenda_mutate(None, |ed| {
                ed.set_task_status(id, TaskStatus::Todo).map(|_| ())
            });
        }
    }

    pub(super) fn agenda_complete_block_and_task(&mut self, key: &str) {
        if self.sched.view.is_read_only() {
            return;
        }
        let result = self.agenda_mutate(None, |ed| {
            let id = ed.resolve_entry(key)?;
            let future = ed.complete_entry_and_task(&id)?;
            let task = ed.data.entry(&id).and_then(|e| e.task_id.clone());
            Ok((id, task, future))
        });
        if let Some((id, task, future)) = result {
            if self.sched.view.panel.as_ref().and_then(|p| p.record_id()) == Some(key) {
                self.agenda_open_in_place(&id);
            }
            if let Some(task) = task {
                self.agenda_ask_future(
                    &task,
                    future.entry_ids,
                    mochi_i18n::text("app.agenda.task_completed"),
                );
            }
        }
    }

    /// 任务还有未来的计划块时，在任务面板里问一句。什么都不选 = 保留。
    pub(super) fn agenda_ask_future(
        &mut self,
        task_id: &str,
        entry_ids: Vec<String>,
        reason: &str,
    ) {
        if entry_ids.is_empty() {
            return;
        }
        let open_other =
            self.sched.view.panel.as_ref().and_then(|p| p.record_id()) != Some(task_id);
        if open_other {
            self.agenda_open_in_place(task_id);
        }
        if let Some(pn) = self.sched.view.panel.as_mut() {
            pn.prompt = Some(panel::FuturePrompt {
                task_id: task_id.to_owned(),
                entry_ids,
                reason: reason.to_owned(),
            });
        }
    }

    pub(super) fn agenda_delete(&mut self, id: &str) {
        if self.sched.view.is_read_only() {
            return;
        }
        let Some(data) = self.sched.view.data.as_ref() else {
            return;
        };
        let title = data.title_of(id).unwrap_or_default();
        let future = match Kind::of_id(id) {
            Some(Kind::Task) => {
                let now = self.sched.view.now;
                query::task_blocks(data, id)
                    .into_iter()
                    .filter(|e| {
                        e.status == EntryStatus::Planned
                            && at::parse_stamp(&e.start).is_some_and(|s| s > now)
                    })
                    .map(|e| e.id.clone())
                    .collect()
            }
            _ => Vec::new(),
        };
        let note = match Kind::of_id(id) {
            Some(Kind::Wish) => mochi_i18n::text("app.agenda.delete_wish_note"),
            Some(Kind::Goal) => mochi_i18n::text("app.agenda.delete_goal_note"),
            Some(Kind::Task) => mochi_i18n::text("app.agenda.delete_task_note"),
            _ => "",
        };
        if self
            .agenda_mutate(
                Some(mochi_i18n::message(
                    "app.agenda.deleted_item",
                    &[("title", title.to_owned()), ("note", note.to_owned())],
                )),
                |ed| ed.delete(id, false),
            )
            .is_some()
        {
            if Kind::of_id(id) == Some(Kind::Task) && !future.is_empty() {
                self.agenda_ask_future(id, future, mochi_i18n::text("app.agenda.task_deleted"));
            } else if self.sched.view.panel.as_ref().and_then(|p| p.record_id()) == Some(id) {
                self.sched.view.panel = None;
            }
            self.sched.view.selected = None;
        }
    }

    // ---------- 键盘 ----------

    /// 焦点在页面主区时的单键命令。
    pub(super) fn schedule_key(&mut self, key: u16, shift: bool) -> bool {
        if self.sched.view.is_read_only() {
            if key == 0x1B {
                let st = &mut self.sched.view;
                if st.compatibility_details || st.compatibility_record.is_some() {
                    st.close_compatibility_details();
                } else if !st.query.is_empty() {
                    st.query.clear();
                } else if st.selected.take().is_none() {
                    return false;
                }
                return true;
            }
            if matches!(key, 0x4E | 0x50 | 0x20 | 0x58 | 0x2E | 0x08) {
                return true;
            }
        }
        let selected = self.sched.view.selected.clone();
        match key {
            0x1B => {
                let st = &mut self.sched.view;
                if st.drag.take().is_some() {
                    self.drag = None;
                } else if st.panel.as_ref().is_some_and(|p| p.prompt.is_some()) {
                    if let Some(pn) = st.panel.as_mut() {
                        pn.prompt = None;
                    }
                } else if st.panel.is_some() {
                    self.agenda_commit_panel();
                    self.sched.view.panel = None;
                } else if st.plan.is_some() {
                    st.plan = None;
                    st.plan_unchecked.clear();
                } else if st.ai_review.is_some() {
                    st.ai_review = None;
                } else if st.toast.is_some() || !st.error.is_empty() {
                    st.toast = None;
                    st.error.clear();
                } else if !st.query.is_empty() {
                    st.query.clear();
                } else if st.selected.is_some() {
                    st.selected = None;
                } else {
                    return false;
                }
            }
            // N 新建（一句话添加）；Shift+N 打开新建面板
            0x4E if shift => self.agenda_new(
                match self.sched.view.view {
                    View::WeekPlan => Kind::Entry,
                    View::Countdowns => Kind::Countdown,
                    _ => Kind::Task,
                },
                None,
                None,
            ),
            0x4E => {
                self.focus = Focus::ScheduleQuick;
                self.sched.view.quick.select_all();
            }
            0xBF => {
                self.sched.view.close_compatibility_details();
                self.focus = Focus::ScheduleQuery;
                self.sched.view.query.select_all();
            }
            0x54 => self.sched.view.goto_today(),
            0x25 | 0xDB => self.sched.view.step(false),
            0x27 | 0xDD => self.sched.view.step(true),
            0x44 => {
                self.sched.view.week = false;
                self.sched.view.set_view(View::Day);
            }
            0x57 if shift => self.sched.view.set_view(View::WeekPlan),
            0x57 => {
                self.sched.view.week = true;
                self.sched.view.set_view(View::Day);
                self.sched.view.scroll_to_now = true;
            }
            0x4D => self.sched.view.set_view(View::Month),
            0x30..=0x39 => {
                let index = if key == 0x30 {
                    9
                } else {
                    (key - 0x31) as usize
                };
                let view = View::ALL[index];
                self.sched.view.query.clear();
                self.sched.view.set_view(view);
                if view == View::History {
                    self.sched.view.history = self
                        .agenda_store()
                        .map(|s| s.history(200))
                        .unwrap_or_default();
                }
            }
            0x50 => self.agenda_auto_place(),
            0x0D | 0x45 => match selected {
                Some(id) => self.agenda_open_in_place(&id),
                None => return false,
            },
            0x20 | 0x58 => match selected {
                Some(id) if Kind::of_id(&id) == Some(Kind::Task) => self.agenda_toggle_task(&id),
                Some(key) => self.agenda_confirm(&key, EntryStatus::Done),
                None => return false,
            },
            0x2E | 0x08 => match selected {
                Some(id) if !id.contains('@') => self.agenda_delete(&id),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    /// 页面上的输入框收到按键。返回是否消费。
    pub(super) fn agenda_field_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if self.sched.view.is_read_only() && self.focus != Focus::ScheduleQuery {
            return true;
        }
        match self.focus {
            Focus::ScheduleQuick => match self.sched.view.quick.key(key, shift, ctrl) {
                FieldKey::Submit => {
                    self.submit_quick_add();
                    true
                }
                FieldKey::Cancel => {
                    self.focus = Focus::Main;
                    true
                }
                FieldKey::Edited => true,
                FieldKey::Ignored => false,
            },
            Focus::ScheduleQuery => match self.sched.view.query.key(key, shift, ctrl) {
                FieldKey::Cancel => {
                    self.sched.view.query.clear();
                    self.focus = Focus::Main;
                    true
                }
                FieldKey::Submit => true,
                FieldKey::Edited => {
                    self.sched.view.scroll = 0.0;
                    true
                }
                FieldKey::Ignored => false,
            },
            Focus::ScheduleForm => self.agenda_panel_key(key, shift, ctrl),
            _ => false,
        }
    }

    pub(super) fn agenda_char(&mut self, ch: char) -> bool {
        if self.sched.view.is_read_only() && self.focus != Focus::ScheduleQuery {
            return true;
        }
        match self.focus {
            Focus::ScheduleQuick => self.sched.view.quick.char(ch),
            Focus::ScheduleQuery => {
                if self.sched.view.query.char(ch) {
                    self.sched.view.scroll = 0.0;
                    return true;
                }
                false
            }
            Focus::ScheduleForm => self.agenda_field_mut().is_some_and(|f| f.char(ch)),
            _ => false,
        }
    }

    pub(super) fn agenda_field_mut(&mut self) -> Option<&mut crate::ui::widgets::TextField> {
        if self.sched.view.is_read_only() && self.focus != Focus::ScheduleQuery {
            return None;
        }
        match self.focus {
            Focus::ScheduleQuick => Some(&mut self.sched.view.quick),
            Focus::ScheduleQuery => Some(&mut self.sched.view.query),
            Focus::ScheduleForm => {
                let pn = self.sched.view.panel.as_mut()?;
                let field = pn.focus?;
                pn.field_mut(field)
            }
            _ => None,
        }
    }

    pub(super) fn agenda_multiline_focused(&self) -> bool {
        !self.sched.view.is_read_only()
            && self.focus == Focus::ScheduleForm
            && self
                .sched
                .view
                .panel
                .as_ref()
                .and_then(|p| p.focus)
                .is_some_and(|f| f.multiline())
    }

    // ---------- 滚轮、悬停、光标 ----------

    pub(super) fn agenda_wheel(&mut self, x: f32, y: f32, step: f32) {
        if !self.sched.view.is_read_only()
            && self.sched.view.panel_docked
            && self.state.right_panel == RightPanel::AgendaInspector
            && self.sched.inspector_layout.panel_viewport.contains(x, y)
        {
            let max = self.sched.inspector_layout.max_panel_scroll();
            if let Some(panel) = self.sched.view.panel.as_mut() {
                panel.scroll = (panel.scroll - step).clamp(0.0, max);
            }
            return;
        }
        let lay = &self.sched.layout;
        let st = &mut self.sched.view;
        let read_only = st.is_read_only();
        if let Some(pn) = st
            .panel
            .as_mut()
            .filter(|_| !read_only && lay.panel_viewport.contains(x, y))
        {
            pn.scroll = (pn.scroll - step).clamp(0.0, lay.max_panel_scroll());
        } else if lay.todo_rect.contains(x, y) {
            st.todo_scroll = (st.todo_scroll - step).clamp(0.0, lay.max_todo_scroll());
        } else {
            st.scroll = (st.scroll - step).clamp(0.0, lay.max_scroll());
        }
    }

    pub(super) fn agenda_hover(&mut self, x: f32, y: f32) -> bool {
        let before = self.sched.view.pointer;
        self.sched.view.pointer = Some((x, y));
        let sidebar_inspector = !self.sched.view.is_read_only()
            && self.sched.view.panel_docked
            && self.state.right_panel == RightPanel::AgendaInspector;
        let hit_at = |px: f32, py: f32| {
            if sidebar_inspector && self.sched.inspector_layout.panel_rect.contains(px, py) {
                self.sched.inspector_layout.hit(px, py)
            } else {
                self.sched.layout.hit(px, py)
            }
        };
        let hit_now = hit_at(x, y);
        let hit_before = before.and_then(|(bx, by)| hit_at(bx, by));
        let changed = hit_now != hit_before || self.sched.view.hovered != hit_now;
        self.sched.view.hovered = hit_now;
        changed
    }

    /// Release feedback for schedule controls when the native mouse button lifts.
    pub(crate) fn on_schedule_pointer_up(&mut self) -> bool {
        self.end_time_machine_diff_scrollbar_drag() | self.sched.view.pressed.take().is_some()
    }

    pub(super) fn agenda_hand_cursor(&self, x: f32, y: f32) -> bool {
        let sidebar_inspector = !self.sched.view.is_read_only()
            && self.sched.view.panel_docked
            && self.state.right_panel == RightPanel::AgendaInspector;
        let hit = if sidebar_inspector && self.sched.inspector_layout.panel_rect.contains(x, y) {
            self.sched.inspector_layout.hit(x, y)
        } else {
            self.sched.layout.hit(x, y)
        };
        hit.is_some_and(|h| {
            !matches!(
                h,
                Hit::Blank
                    | Hit::Grid
                    | Hit::QuickInput
                    | Hit::Query
                    | Hit::Panel(panel::Hit::Field(_))
            )
        }) || self.sched.side_layout.hit(x, y).is_some()
    }
}

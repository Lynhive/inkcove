//! 日程读写模式切换：读模式以弹窗聚焦单条记录，写模式保持右侧检查器停靠。
use super::*;
use crate::ui::agenda::Hit;

impl App {
    pub(super) fn agenda_document_double_click(&mut self, x: f32, y: f32) -> bool {
        use crate::ui::agenda::{document_chips, panel};
        if self.state.view != WorkspaceView::Schedule {
            return false;
        }
        let popup = self.agenda_read_popup_frontmost();
        if !popup && self.has_modal_input_scope() {
            return false;
        }
        let layout = if popup || self.sched.view.panel_docked {
            &self.sched.inspector_layout
        } else {
            &self.sched.layout
        };
        match layout.hit(x, y) {
            Some(Hit::Panel(panel::Hit::Document(document_chips::Hit::Open(path)))) => {
                self.agenda_open_document(&path);
                true
            }
            Some(Hit::Panel(panel::Hit::Field(field))) if popup => {
                if let Some(value) = self
                    .sched
                    .view
                    .panel
                    .as_mut()
                    .and_then(|p| p.field_mut(field))
                {
                    value.buffer.select_word();
                }
                true
            }
            _ => popup,
        }
    }

    pub(super) fn agenda_read_popup_active(&self) -> bool {
        self.state.view == WorkspaceView::Schedule
            && !self.sched.view.is_read_only()
            && self.sched.view.data.is_some()
            && !self.sched.view.write_mode
            && self.sched.view.panel.is_some()
    }

    pub(super) fn agenda_read_popup_rect(&self) -> Rect {
        let area = self.renderer.viewport();
        let width = (area.width() - 40.0).clamp(0.0, 620.0);
        let height = (area.height() - 64.0).clamp(0.0, 780.0);
        Rect::from_size(
            area.left + (area.width() - width) * 0.5,
            area.top + (area.height() - height) * 0.5,
            width,
            height,
        )
    }

    pub(super) fn agenda_read_popup_frontmost(&self) -> bool {
        self.agenda_read_popup_active() && !self.has_modal_above(ScopeKind::AgendaRead)
    }

    pub(super) fn agenda_set_write_mode(&mut self, write: bool) {
        if self.sched.view.is_read_only() {
            return;
        }
        let focused_field = (self.focus == Focus::ScheduleForm)
            .then(|| self.sched.view.panel.as_ref().and_then(|panel| panel.focus))
            .flatten();
        self.settings
            .set("schedule.writeMode", if write { "true" } else { "false" });
        self.sched.view.write_mode = write;
        self.sched.view.panel_placement_override = Some(write);
        self.agenda_apply_panel_placement(write);
        self.sync_input_scopes();
        if let Some(field) = focused_field {
            if let Some(panel) = self.sched.view.panel.as_mut() {
                panel.focus = Some(field);
                self.focus = Focus::ScheduleForm;
            }
            self.sync_input_scopes();
        }
        self.invalidate_main();
    }

    pub(super) fn paint_agenda_read_popup(&mut self, p: &Palette) {
        if !self.agenda_read_popup_active() {
            return;
        }
        let area = self.renderer.viewport();
        let rect = self.agenda_read_popup_rect();
        self.list.clear_carets();
        self.list
            .rect_alpha(area, 0x000000, if self.state.dark { 0.42 } else { 0.2 });
        self.list.rounded_rect(rect, 12.0, p.surface);
        self.list.push_clip(rect);
        self.paint_schedule_inspector(rect, p);
        self.list.pop_clip();
        self.list.rounded_border(rect, 12.0, p.border);
    }

    pub(super) fn agenda_read_popup_click(&mut self, x: f32, y: f32) {
        if self.agenda_read_popup_rect().contains(x, y) {
            self.agenda_panel_sidebar_click(x, y);
            return;
        }
        // Clicking the dimmed backdrop closes the dialog. Edits to an existing
        // record are committed first; a pending follow-up question or a new
        // draft with typed content is never discarded by a stray click.
        let Some(panel) = self.sched.view.panel.as_ref() else {
            return;
        };
        if panel.prompt.is_some() {
            return;
        }
        if panel.has_draft_input() {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Schedule,
                mochi_i18n::text("app.agenda.draft_kept_open"),
            );
            return;
        }
        self.agenda_commit_panel();
        if self
            .sched
            .view
            .panel
            .as_ref()
            .is_some_and(|panel| !panel.error.is_empty())
        {
            // Invalid input stays visible with its error instead of being dropped.
            return;
        }
        self.agenda_panel_hit(crate::ui::agenda::panel::Hit::Close, x, y);
        self.invalidate_main();
    }

    pub(super) fn agenda_read_popup_hover(&mut self, x: f32, y: f32) -> bool {
        let hit = self.sched.inspector_layout.hit(x, y);
        self.sched.view.pointer = Some((x, y));
        let changed = self.sched.view.hovered != hit;
        self.sched.view.hovered = hit;
        changed
    }

    pub(super) fn agenda_read_popup_scroll(&mut self, step: f32) {
        let max = self.sched.inspector_layout.max_panel_scroll();
        if let Some(panel) = self.sched.view.panel.as_mut() {
            panel.scroll = (panel.scroll - step).clamp(0.0, max);
        }
    }

    pub(super) fn agenda_read_popup_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if key == 0x1b {
            self.schedule_key(key, shift);
            self.agenda_blur();
            return true;
        }
        if key == 0x09 {
            let fields: Vec<_> = self
                .sched
                .view
                .panel
                .as_ref()
                .map(|panel| panel.tab_order())
                .unwrap_or_default();
            if !fields.is_empty() {
                let current = self.sched.view.panel.as_ref().and_then(|panel| panel.focus);
                let index = fields.iter().position(|field| Some(*field) == current);
                let next = match (index, shift) {
                    (Some(i), true) => (i + fields.len() - 1) % fields.len(),
                    (Some(i), false) => (i + 1) % fields.len(),
                    (None, true) => fields.len() - 1,
                    (None, false) => 0,
                };
                self.agenda_focus_field(fields[next]);
            }
            return true;
        }
        if self.focus == Focus::ScheduleForm {
            return self.agenda_panel_key(key, shift, ctrl);
        }
        false
    }

    pub(super) fn agenda_mode_tooltip(&mut self, p: &Palette) {
        let (text, rect) = match self.sched.view.hovered.as_ref() {
            Some(Hit::ToggleWriteMode) => (
                mochi_i18n::text(if self.sched.view.write_mode {
                    "ui.agenda.mode.write"
                } else {
                    "ui.agenda.mode.read"
                }),
                self.sched.layout.rect_of(&Hit::ToggleWriteMode),
            ),
            Some(Hit::Summarize) => (
                mochi_i18n::text(match self.sched.view.view {
                    crate::ui::agenda::View::Month => "ui.agenda.experience.summary_month",
                    crate::ui::agenda::View::WeekPlan => "ui.agenda.experience.summary_week",
                    crate::ui::agenda::View::Day if self.sched.view.week => {
                        "ui.agenda.experience.summary_week"
                    }
                    _ => "ui.agenda.experience.summary_day",
                }),
                self.sched.layout.rect_of(&Hit::Summarize),
            ),
            _ => return,
        };
        if let Some(rect) = rect {
            let width = crate::ui::text::measure(text, TextStyle::Caption) + 20.0;
            let hint = Rect::from_size(
                (rect.right - width).max(0.0),
                rect.bottom + 6.0,
                width,
                30.0,
            );
            self.list.rounded_rect(hint, 6.0, p.surface);
            self.list.rounded_border(hint, 6.0, p.border);
            self.list
                .text_aligned(hint, text, TextStyle::Caption, p.foreground, Align::Center);
        }
    }
}

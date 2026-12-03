//! 右侧边栏工具项随当前主编辑区可见内容动态切换。
use super::*;

impl App {
    pub(super) fn invalidate_agent_inbox_probe(&mut self) {
        self.panels.agent_inbox_last_probe = None;
        self.panels.agent_inbox_stamp = None;
    }

    /// Clear only the throttle so a foreground refresh checks the file stamp now.
    /// A stable stamp still skips reading and parsing the inbox contents.
    pub(super) fn force_agent_inbox_metadata_probe(&mut self) {
        self.panels.agent_inbox_last_probe = None;
    }

    /// 同步 `.mochi/ai-agent/inbox.json`（含外部 `mochi-mcp` 提交的审批提案）与导出队列计数。
    /// 同一工作区内至少间隔 500 ms 检查一次收件箱文件的修改时间和长度。
    /// 发现新的外部提案时，若允许自动展开且当前未在生成回复，则打开可用的审批面板。
    pub(super) fn sync_agent_inbox_state(&mut self, auto_reveal_external: bool) -> bool {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            let changed =
                self.state.agent_inbox_pending_count != 0 || !self.panels.inbox.entries.is_empty();
            self.panels.agent_inbox_workspace = None;
            self.panels.agent_inbox_stamp = None;
            self.panels.agent_inbox_last_probe = None;
            self.panels.agent_inbox_seen_mcp_ids.clear();
            self.panels.inbox.entries.clear();
            self.panels.inbox.loading = false;
            self.state.agent_inbox_pending_count = 0;
            return changed;
        };

        let export_pending = self
            .ai
            .export_requests
            .as_ref()
            .map(|q| q.pending())
            .unwrap_or_default();
        let workspace_switched = self.panels.agent_inbox_workspace.as_ref() != Some(&root);
        let now = std::time::Instant::now();
        let throttled = !workspace_switched
            && self.panels.agent_inbox_last_probe.is_some_and(|last| {
                now.duration_since(last) < std::time::Duration::from_millis(500)
            });
        if throttled {
            return false;
        }
        self.panels.agent_inbox_last_probe = Some(now);

        let inbox_file = root.join(mochi_core::ai::agent_inbox::INBOX_REL_PATH);
        let file_stamp = std::fs::metadata(&inbox_file)
            .ok()
            .map(|m| (m.modified().ok(), m.len()));
        if !workspace_switched
            && self.panels.agent_inbox_stamp == file_stamp
            && self
                .panels
                .inbox
                .entries
                .iter()
                .filter(|e| e.kind() == "native-document-export")
                .count()
                == export_pending.len()
        {
            return false;
        }

        self.panels.agent_inbox_workspace = Some(root.clone());
        self.panels.agent_inbox_stamp = file_stamp;

        let mut entries = AgentInboxService::new(&root).list_pending();
        let mut mcp_ids = std::collections::HashSet::new();
        for entry in &entries {
            if entry
                .to_value()
                .get("operation")
                .and_then(|op| op.get("source"))
                .and_then(serde_json::Value::as_str)
                .is_some_and(|source| matches!(source, "inkcove-mcp" | "mochi-mcp"))
            {
                mcp_ids.insert(entry.id().to_owned());
            }
        }
        let has_new_mcp = mcp_ids
            .iter()
            .any(|id| !self.panels.agent_inbox_seen_mcp_ids.contains(id));
        self.panels.agent_inbox_seen_mcp_ids = mcp_ids;

        entries.extend(
            export_pending
                .iter()
                .map(crate::export_requests::Request::as_inbox),
        );

        let prev_count = self.state.agent_inbox_pending_count;
        let prev_ids: Vec<String> = self
            .panels
            .inbox
            .entries
            .iter()
            .map(|e| e.id().to_owned())
            .collect();
        let next_ids: Vec<String> = entries.iter().map(|e| e.id().to_owned()).collect();

        self.panels.inbox.entries = entries;
        self.panels.inbox.loading = false;
        self.state.agent_inbox_pending_count = self.panels.inbox.entries.len();

        let mut changed =
            prev_count != self.state.agent_inbox_pending_count || prev_ids != next_ids;
        if auto_reveal_external
            && has_new_mcp
            && self.state.right_panel_available(RightPanel::AgentInbox)
            && !self.ai_generation_active()
            && (!self.state.ai_panel_open || self.state.right_panel != RightPanel::AgentInbox)
        {
            self.state.ai_panel_open = true;
            self.state.right_panel = RightPanel::AgentInbox;
            changed = true;
        }
        changed
    }

    pub(super) fn right_panel_file_path(&self) -> Option<PathBuf> {
        matches!(self.content(), MainContent::Document | MainContent::Source)
            .then(|| self.active_file_path())
            .flatten()
    }

    pub(super) fn sync_right_panel_context(&mut self) {
        let _ = self.sync_agent_inbox_state(true);
        self.state.main_file_open = self.right_panel_file_path().is_some();
        self.state.active_file_is_pdf =
            self.state.main_file_open && self.shell.active().is_some_and(|tab| tab.is_pdf());
        self.state.active_file_is_base = self.state.view == WorkspaceView::Editor
            && matches!(self.viewer_tab(), Some((_, viewer::Content::Base(_))));
        self.state.outline_in_ai_sidebar =
            self.state.main_file_open && self.outline_mode() == "ai-sidebar";
        self.state.plugin_panel_available = !self.plugin_right_slots().is_empty();
        if !self.state.right_panel_available(self.state.right_panel) {
            self.state.right_panel = if self
                .state
                .right_panel_available(RightPanel::AgendaInspector)
            {
                RightPanel::AgendaInspector
            } else {
                RightPanel::Assistant
            };
            self.state.right_toolbar_hover = None;
            if matches!(self.focus, Focus::VersionMessage | Focus::CommentCompose) {
                self.focus = Focus::Main;
            }
        }
        if self.state.view != WorkspaceView::Schedule {
            if self.state.agenda_panel_docked
                && self.state.right_panel == RightPanel::AgendaInspector
            {
                self.state.ai_panel_open = true;
            }
            self.state.agenda_panel_docked = false;
            self.sched.inspector_layout = Default::default();
            if matches!(
                self.focus,
                Focus::ScheduleForm | Focus::ScheduleQuick | Focus::ScheduleQuery
            ) {
                self.focus = Focus::Main;
                self.agenda_commit_panel();
                self.agenda_blur();
            }
        }
    }

    pub(super) fn paint_today_schedule(&mut self, body: Rect, p: &Palette) {
        use crate::ui::today_schedule;
        self.agenda_refresh_if_stale();
        self.agenda_refresh_document_backlinks();
        let body = self.paint_agenda_backlinks(body, p);
        let now = mochi_core::agenda::time::now();
        if let Some(data) = self
            .sched
            .view
            .data
            .as_ref()
            .filter(|_| self.shell.workspace().is_some())
        {
            let model = today_schedule::TodaySchedule::from_agenda(data, now);
            let layout =
                today_schedule::paint(&mut self.list, body, self.panels.today_scroll, &model, p);
            self.panels.today_scroll = layout.scroll;
            self.panels.today_layout = layout;
        } else {
            self.panels.today_layout = Default::default();
            self.panels.today_scroll = 0.0;
            let label = if self.shell.workspace().is_none() {
                mochi_i18n::text("app.workspace.open_shortcut_hint")
            } else {
                &self.sched.view.error
            };
            self.list.text(
                body.inset(crate::ui::layout::Edges::xy(16.0, 18.0)),
                label,
                TextStyle::Body,
                p.muted,
            );
        }
    }

    pub(super) fn on_today_schedule_click(&mut self, x: f32, y: f32) {
        use crate::ui::agenda::document_chips::Hit;
        if let Some(hit) = self.agenda_backlink_hit(x, y) {
            match hit {
                Hit::Open(id) => {
                    self.agenda_open(&id);
                }
                Hit::Detach(id) => self.agenda_detach_document_backlink(&id),
            }
            return;
        }
        if let Some(target) = self.panels.today_layout.hit(x, y) {
            let key = target
                .agenda_key()
                .unwrap_or_else(|| target.source_id())
                .to_owned();
            self.agenda_open(&key);
        }
    }

    pub(super) fn agenda_backlink_hit(
        &self,
        x: f32,
        y: f32,
    ) -> Option<crate::ui::agenda::document_chips::Hit> {
        self.panels
            .agenda_backlink_area
            .contains(x, y)
            .then(|| {
                self.panels
                    .agenda_backlinks
                    .iter()
                    .rev()
                    .find(|(rect, _)| rect.contains(x, y))
                    .map(|(_, hit)| hit.clone())
            })
            .flatten()
    }

    fn paint_agenda_backlinks(&mut self, body: Rect, p: &Palette) -> Rect {
        use crate::ui::agenda::document_chips;
        self.panels.agenda_backlinks.clear();
        self.panels.agenda_backlink_area = Rect::ZERO;
        if self.right_panel_file_path().is_none() {
            return body;
        }
        let chips = self.agenda_document_backlinks();
        if chips.is_empty() {
            return body;
        }
        let mut measure = DrawList::default();
        let area = Rect::new(
            body.left + 14.0,
            body.top + 40.0,
            body.right - 14.0,
            body.bottom,
        );
        let (height, _) = document_chips::paint(&mut measure, area, &chips, p, None);
        let shown = height.min((body.height() * 0.38 - 40.0).max(60.0));
        self.panels.agenda_backlink_max_scroll = (height - shown).max(0.0);
        self.panels.agenda_backlink_scroll = self
            .panels
            .agenda_backlink_scroll
            .clamp(0.0, self.panels.agenda_backlink_max_scroll);
        let viewport = Rect::new(area.left, area.top, area.right, area.top + shown);
        self.panels.agenda_backlink_area = viewport;
        self.list.text(
            Rect::new(area.left, body.top + 8.0, area.right, body.top + 35.0),
            mochi_i18n::text("ui.agenda.experience.document_references"),
            TextStyle::Body,
            p.foreground,
        );
        self.list.push_clip(viewport);
        let scrolled = Rect::new(
            area.left,
            area.top - self.panels.agenda_backlink_scroll,
            area.right,
            area.bottom,
        );
        let (_, hits) = document_chips::paint(&mut self.list, scrolled, &chips, p, None);
        self.list.pop_clip();
        self.panels.agenda_backlinks = hits;
        let bottom = viewport.bottom + 10.0;
        self.list.rect(
            Rect::new(body.left, bottom - 1.0, body.right, bottom),
            p.border,
        );
        Rect::new(body.left, bottom, body.right, body.bottom)
    }
}

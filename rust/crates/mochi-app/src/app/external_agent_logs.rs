//! 独立「墨池 AI」工作区的外部本地 Agent 日志只读查看控制器。
//!
//! 外部日志仅在 `Page` 视图只读展示，侧栏和悬浮窗继续使用墨池助手。
//! 切换时暂存原生会话列表、当前会话和草稿，返回时恢复。外部会话仅保存在内存中。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use mochi_core::ai::external_logs::{ExternalAgentIndex, ExternalAgentKind};
use mochi_core::ai::session::{AiConversation, AiProject, AiSessionMeta};

use super::*;

pub(super) struct SavedMochiPage {
    pub(super) active: Option<AiConversation>,
    pub(super) sessions: Vec<AiSessionMeta>,
    pub(super) projects: Vec<AiProject>,
    pub(super) input_text: String,
    pub(super) scroll: f32,
    pub(super) stick_to_bottom: bool,
    pub(super) pending_files: Vec<PathBuf>,
    pub(super) pending_images: Vec<String>,
    pub(super) pending_selections: Vec<serde_json::Value>,
    pub(super) query: String,
    pub(super) search_mode: ai_workspace::SearchMode,
    pub(super) view_mode: ai_workspace::ViewMode,
    pub(super) collapsed_groups: HashSet<String>,
    pub(super) error: String,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) runtime: crate::external_agent_runtime::Runtime,
    pub(super) active_kind: Option<ExternalAgentKind>,
    pub(super) indices: HashMap<ExternalAgentKind, ExternalAgentIndex>,
    pub(super) session_cache: HashMap<(ExternalAgentKind, String), AiConversation>,
    pub(super) loading_index: Option<ExternalAgentKind>,
    pub(super) loading_session: Option<(ExternalAgentKind, String)>,
    pub(super) last_search_query: Option<(ExternalAgentKind, String)>,
    pub(super) pending_highlight_query: Option<(String, String)>,
    pub(super) saved_mochi_page: Option<SavedMochiPage>,
}

const EXTERNAL_AGENT_LOGS_AUTHORIZED_KEY: &str = "ai.externalAgentLogs.authorized";

impl App {
    pub(super) fn external_agent_logs_authorized(&self) -> bool {
        self.settings
            .get(EXTERNAL_AGENT_LOGS_AUTHORIZED_KEY)
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
    }

    pub(super) fn authorize_and_select_external_agent_source(&mut self, kind: ExternalAgentKind) {
        self.settings
            .set(EXTERNAL_AGENT_LOGS_AUTHORIZED_KEY, "true");
        let _ = self.settings.flush();
        self.close_dialog();
        self.apply_ai_workspace_agent_source(Some(kind));
    }

    fn prompt_external_agent_logs_authorization(&mut self, kind: ExternalAgentKind) {
        let path = self
            .external_agent_custom_path(kind)
            .unwrap_or_else(|| kind.default_path_hint().to_owned());
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text("ui.ai_workspace.external.consent.title").into(),
            description: mochi_i18n::message(
                "ui.ai_workspace.external.consent.body",
                &[("agent", kind.display_name().to_owned()), ("path", path)],
            ),
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: vec![
                DialogButton {
                    label: mochi_i18n::text("common.action.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("ui.ai_workspace.external.consent.confirm").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::AuthorizeExternalAgentLogs(kind),
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
        self.invalidate_main();
    }

    pub(super) fn external_agent_custom_path(&self, kind: ExternalAgentKind) -> Option<String> {
        self.settings
            .get(kind.setting_key())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    pub(super) fn open_ai_workspace_agent_source_menu(&mut self, anchor: Rect) {
        let active = self.external_agents.active_kind;
        let mut items = Vec::with_capacity(ExternalAgentKind::ALL.len() + 2);
        items.push(
            MenuItem::new(
                mochi_i18n::text("ui.navigation.item.ai"),
                MenuAction::SelectAiWorkspaceAgentSource(None),
            )
            .icon(Icon::BOT)
            .checked(active.is_none()),
        );
        for (idx, kind) in ExternalAgentKind::ALL.into_iter().enumerate() {
            let mut item = MenuItem::new(
                format!("{} · 仅查看", kind.display_name()),
                MenuAction::SelectAiWorkspaceAgentSource(Some(kind)),
            )
            .checked(active == Some(kind));
            if idx == 0 {
                item = item.separated();
            }
            items.push(item);
        }
        items.push(
            MenuItem::new(
                mochi_i18n::text("ui.ai_workspace.external.configure_path"),
                MenuAction::OpenExternalAgentLogSettings,
            )
            .icon(Icon::SLIDERS_HORIZONTAL)
            .separated(),
        );
        self.overlays.menu = Some(Menu::open_anchored(items, anchor, self.renderer.viewport()));
    }

    pub(super) fn select_ai_workspace_agent_source(&mut self, next: Option<ExternalAgentKind>) {
        if let Some(kind) = next {
            if !self.external_agent_logs_authorized() {
                self.prompt_external_agent_logs_authorization(kind);
                return;
            }
        }
        self.apply_ai_workspace_agent_source(next);
    }

    fn apply_ai_workspace_agent_source(&mut self, next: Option<ExternalAgentKind>) {
        // 确保双表面控制器已分离，避免 Companion 延迟初始化时继承外部会话索引。
        let prev_surface = self.ai_current_surface();
        self.ai_activate_surface(ai_surfaces::Surface::Companion);
        self.ai_focus_surface(ai_surfaces::Surface::Page);

        if self.external_agents.active_kind == next {
            if prev_surface == ai_surfaces::Surface::Companion
                && self.state.view != WorkspaceView::MochiAi
            {
                self.ai_activate_surface(prev_surface);
            }
            return;
        }

        self.external_agents.runtime.cancel_all();
        self.external_agents.loading_index = None;
        self.external_agents.loading_session = None;
        self.external_agents.last_search_query = None;
        self.external_agents.pending_highlight_query = None;

        match next {
            None => {
                self.external_agents.active_kind = None;
                self.ai.panel.external_read_only = None;
                self.ai.workspace.agent_source = ai_workspace::AgentSource::Mochi;
                self.ai.workspace.external_loading = false;
                self.ai.workspace.external_missing_path = false;
                self.ai.workspace.external_hint.clear();
                self.ai.workspace.external_matched_ids.clear();
                if let Some(saved) = self.external_agents.saved_mochi_page.take() {
                    self.ai.panel.active = saved.active;
                    self.ai.panel.sessions = saved.sessions;
                    self.ai.workspace.projects = saved.projects;
                    self.ai.panel.input.set_text(&saved.input_text);
                    self.ai.panel.scroll = saved.scroll;
                    self.ai.panel.stick_to_bottom = saved.stick_to_bottom;
                    self.ai.panel.pending_files = saved.pending_files;
                    self.ai.panel.pending_images = saved.pending_images;
                    self.ai.panel.pending_selections = saved.pending_selections;
                    self.ai.workspace.set_search_mode(saved.search_mode);
                    self.ai.workspace.query.set_text(&saved.query);
                    self.ai.workspace.view_mode = saved.view_mode;
                    self.ai.workspace.collapsed_groups = saved.collapsed_groups;
                    self.ai.panel.error = saved.error;
                }
                self.ai.workspace.scroll = 0.0;
                self.ai.workspace.invalidate_search();
                self.ai_reset_message_view();
                self.refresh_ai_images();
                self.invalidate_main();
            }
            Some(kind) => {
                if self.external_agents.saved_mochi_page.is_none() {
                    if self.ai.panel.is_streaming() || self.ai.run.is_some() {
                        self.ai_cancel();
                    }
                    self.external_agents.saved_mochi_page = Some(SavedMochiPage {
                        active: self.ai.panel.active.take(),
                        sessions: std::mem::take(&mut self.ai.panel.sessions),
                        projects: std::mem::take(&mut self.ai.workspace.projects),
                        input_text: self.ai.panel.input.text().to_owned(),
                        scroll: self.ai.panel.scroll,
                        stick_to_bottom: self.ai.panel.stick_to_bottom,
                        pending_files: std::mem::take(&mut self.ai.panel.pending_files),
                        pending_images: std::mem::take(&mut self.ai.panel.pending_images),
                        pending_selections: std::mem::take(&mut self.ai.panel.pending_selections),
                        query: self.ai.workspace.query.text().to_owned(),
                        search_mode: self.ai.workspace.search_mode,
                        view_mode: self.ai.workspace.view_mode,
                        collapsed_groups: std::mem::take(&mut self.ai.workspace.collapsed_groups),
                        error: std::mem::take(&mut self.ai.panel.error),
                    });
                }

                self.external_agents.active_kind = Some(kind);
                self.ai.panel.input.clear();
                self.ai.panel.show_conversations = false;
                self.ai.panel.show_gear = false;
                self.ai.panel.composer_popup.close();
                self.ai.panel.error.clear();
                if self.focus == Focus::AiInput {
                    self.focus = Focus::Main;
                }

                self.ai.workspace.agent_source = ai_workspace::AgentSource::External(kind);
                self.ai.workspace.query.clear();
                self.ai.workspace.scroll = 0.0;
                self.ai.workspace.collapsed_groups.clear();
                self.ai.workspace.external_matched_ids.clear();
                self.ai.workspace.invalidate_search();
                self.ai.panel.active = None;
                self.ai_reset_message_view();

                if self.external_agents.indices.contains_key(&kind) {
                    self.apply_external_agent_index_on_page(kind);
                    if let Some(first_id) = self.ai.panel.sessions.first().map(|s| s.id.clone()) {
                        self.open_external_agent_session(&first_id);
                    }
                } else {
                    self.ai.panel.sessions.clear();
                    self.ai.workspace.projects.clear();
                    self.start_external_agent_index_scan(kind);
                }
                self.invalidate_main();
            }
        }
    }

    fn start_external_agent_index_scan(&mut self, kind: ExternalAgentKind) {
        let custom_path = self.external_agent_custom_path(kind);
        self.external_agents.loading_index = Some(kind);
        self.external_agents
            .runtime
            .start_index(kind, custom_path, self.hwnd_raw);
        self.sync_external_state_on_page();
    }

    fn apply_external_agent_index_on_page(&mut self, kind: ExternalAgentKind) {
        if let Some(index) = self.external_agents.indices.get(&kind) {
            self.ai.panel.sessions = index.sessions.clone();
            self.ai.workspace.projects = index.projects.clone();
            self.ai.workspace.invalidate_search();
        }
        self.sync_external_state_on_page();
    }

    fn sync_external_state_on_page(&mut self) {
        let Some(kind) = self.external_agents.active_kind else {
            self.ai.panel.external_read_only = None;
            self.ai.workspace.external_loading = false;
            self.ai.workspace.external_missing_path = false;
            self.ai.workspace.external_hint.clear();
            return;
        };
        let index_loading = self.external_agents.loading_index == Some(kind);
        let session_loading = self
            .external_agents
            .loading_session
            .as_ref()
            .is_some_and(|(k, _)| *k == kind);
        let (missing_path, source_summary) =
            if let Some(idx) = self.external_agents.indices.get(&kind) {
                (idx.is_path_missing(), idx.source_summary())
            } else {
                (false, String::new())
            };
        let default_hint = kind.default_path_hint().to_owned();
        self.ai.workspace.agent_source = ai_workspace::AgentSource::External(kind);
        self.ai.workspace.external_loading = index_loading;
        self.ai.workspace.external_missing_path = !index_loading && missing_path;
        self.ai.workspace.external_hint = if !source_summary.is_empty() && missing_path {
            source_summary.clone()
        } else {
            default_hint.clone()
        };
        self.ai.panel.external_read_only = Some(assistant::ExternalReadOnlyBanner {
            agent_name: kind.display_name().to_owned(),
            source_summary,
            default_hint,
            loading: index_loading || session_loading,
            missing_path: !index_loading && missing_path,
        });
    }

    pub(super) fn refresh_external_agent_logs(&mut self) {
        let Some(kind) = self.external_agents.active_kind else {
            return;
        };
        self.ai_focus_surface(ai_surfaces::Surface::Page);
        self.external_agents.runtime.cancel_all();
        self.external_agents.indices.remove(&kind);
        self.external_agents
            .session_cache
            .retain(|(k, _), _| *k != kind);
        self.external_agents.loading_session = None;
        self.external_agents.last_search_query = None;
        self.external_agents.pending_highlight_query = None;
        self.ai.panel.active = None;
        self.ai.panel.sessions.clear();
        self.ai.workspace.projects.clear();
        self.ai.workspace.external_matched_ids.clear();
        self.ai.workspace.invalidate_search();
        self.ai_reset_message_view();
        self.start_external_agent_index_scan(kind);
        self.invalidate_main();
    }

    pub(super) fn on_external_agent_path_setting_changed(&mut self, key: &str) {
        let Some(kind) = ExternalAgentKind::from_setting_key(key) else {
            return;
        };
        self.external_agents.indices.remove(&kind);
        self.external_agents
            .session_cache
            .retain(|(k, _), _| *k != kind);
        if self.external_agents.active_kind == Some(kind) {
            let prev = self.ai_current_surface();
            self.refresh_external_agent_logs();
            self.ai_activate_surface(prev);
        }
    }

    pub(super) fn open_external_agent_session(&mut self, session_id: &str) {
        let Some(kind) = self.external_agents.active_kind else {
            return;
        };
        self.ai_focus_surface(ai_surfaces::Surface::Page);
        if self
            .ai
            .panel
            .active
            .as_ref()
            .is_some_and(|c| c.id == session_id)
        {
            self.apply_pending_external_highlight(session_id);
            self.invalidate_main();
            return;
        }
        if let Some(cached) = self
            .external_agents
            .session_cache
            .get(&(kind, session_id.to_owned()))
            .cloned()
        {
            self.external_agents.runtime.cancel_session();
            self.external_agents.loading_session = None;
            self.ai.panel.active = Some(cached);
            self.ai_reset_message_view();
            self.ai.panel.scroll = 0.0;
            self.ai.panel.stick_to_bottom = false;
            self.sync_external_state_on_page();
            self.apply_pending_external_highlight(session_id);
            self.invalidate_main();
            return;
        }
        let Some(locator) = self
            .external_agents
            .indices
            .get(&kind)
            .and_then(|idx| idx.locators.get(session_id))
            .cloned()
        else {
            return;
        };
        self.ai.panel.active = None;
        self.ai_reset_message_view();
        self.ai.panel.scroll = 0.0;
        self.ai.panel.stick_to_bottom = false;
        self.external_agents.loading_session = Some((kind, session_id.to_owned()));
        self.external_agents.runtime.start_session(
            kind,
            session_id.to_owned(),
            locator,
            self.hwnd_raw,
        );
        self.sync_external_state_on_page();
        self.invalidate_main();
    }

    fn apply_pending_external_highlight(&mut self, session_id: &str) {
        if let Some((target_id, query)) = self.external_agents.pending_highlight_query.take() {
            if target_id == session_id && !query.is_empty() {
                self.ai.panel.search_open = true;
                self.ai.panel.search_query.set_text(&query);
                self.ai_search_changed();
            }
        }
    }

    pub(super) fn sync_external_agent_search(&mut self) {
        let Some(kind) = self.external_agents.active_kind else {
            return;
        };
        let raw_query = self.ai.workspace.query.text().trim().to_owned();
        let wants_body_search = !raw_query.is_empty()
            && matches!(
                self.ai.workspace.search_mode,
                ai_workspace::SearchMode::All | ai_workspace::SearchMode::Session
            );
        if !wants_body_search {
            self.external_agents.runtime.cancel_search();
            self.external_agents.last_search_query = None;
            if !self.ai.workspace.external_matched_ids.is_empty() {
                self.ai.workspace.external_matched_ids.clear();
                self.ai.workspace.invalidate_search();
            }
            return;
        }
        if self.external_agents.last_search_query.as_ref() == Some(&(kind, raw_query.clone())) {
            return;
        }
        let Some(locators) = self
            .external_agents
            .indices
            .get(&kind)
            .map(|idx| idx.locators.clone())
        else {
            return;
        };
        self.external_agents.last_search_query = Some((kind, raw_query.clone()));
        self.ai.workspace.external_matched_ids.clear();
        self.ai.workspace.invalidate_search();
        self.external_agents
            .runtime
            .start_search(kind, raw_query, locators, self.hwnd_raw);
    }

    pub fn take_external_agent_updates(&mut self) {
        let mut changed = false;
        let prev_surface = self.ai_current_surface();
        self.ai_activate_surface(ai_surfaces::Surface::Page);

        if let Some(res) = self.external_agents.runtime.take_index() {
            if self.external_agents.loading_index == Some(res.kind) {
                self.external_agents.loading_index = None;
            }
            match res.outcome {
                Ok(index) => {
                    self.external_agents.indices.insert(res.kind, index);
                }
                Err(err) => {
                    self.external_agents
                        .indices
                        .insert(res.kind, ExternalAgentIndex::empty(res.kind));
                    if self.external_agents.active_kind == Some(res.kind) {
                        self.ai.panel.error = format!("读取外部日志失败：{err}");
                    }
                }
            }
            if self.external_agents.active_kind == Some(res.kind) {
                self.apply_external_agent_index_on_page(res.kind);
                if self.ai.panel.active.is_none() {
                    if let Some(first_id) = self.ai.panel.sessions.first().map(|s| s.id.clone()) {
                        let current_focus = self.focus;
                        let focused_surface = self.ai_surfaces.focused;
                        self.open_external_agent_session(&first_id);
                        self.focus = current_focus;
                        self.ai_surfaces.focused = focused_surface;
                    }
                }
                changed = true;
            }
        }

        if let Some(res) = self.external_agents.runtime.take_session() {
            let matches_loading = self
                .external_agents
                .loading_session
                .as_ref()
                .is_some_and(|(k, id)| *k == res.kind && id == &res.session_id);
            if matches_loading {
                self.external_agents.loading_session = None;
            }
            match res.outcome {
                Ok(conv) => {
                    self.external_agents
                        .session_cache
                        .insert((res.kind, res.session_id.clone()), conv.clone());
                    if matches_loading && self.external_agents.active_kind == Some(res.kind) {
                        self.ai.panel.active = Some(conv);
                        self.ai_reset_message_view();
                        self.ai.panel.scroll = 0.0;
                        self.ai.panel.stick_to_bottom = false;
                        self.sync_external_state_on_page();
                        self.apply_pending_external_highlight(&res.session_id);
                        changed = true;
                    }
                }
                Err(err) => {
                    if matches_loading && self.external_agents.active_kind == Some(res.kind) {
                        self.ai.panel.error = format!("解析会话日志失败：{err}");
                        self.sync_external_state_on_page();
                        changed = true;
                    }
                }
            }
        }

        if let Some(res) = self.external_agents.runtime.take_search() {
            if self.external_agents.active_kind == Some(res.kind)
                && self.ai.workspace.query.text().trim() == res.query.trim()
            {
                self.ai.workspace.external_matched_ids = res.matched_ids;
                self.ai.workspace.invalidate_search();
                changed = true;
            }
        }

        self.ai_activate_surface(prev_surface);
        if changed {
            self.invalidate_main();
        }
    }

    pub(super) fn external_session_context_menu(
        &mut self,
        session_id: Option<&str>,
        x: f32,
        y: f32,
    ) -> bool {
        let Some(kind) = self.external_agents.active_kind else {
            return false;
        };
        let mut items = Vec::new();
        if let Some(sid) = session_id {
            if let Some(path) = self
                .external_agents
                .indices
                .get(&kind)
                .and_then(|idx| idx.locators.get(sid))
                .map(|loc| loc.source_path().to_path_buf())
            {
                items.push(
                    MenuItem::new("复制日志文件路径", MenuAction::CopyPath(path)).icon(Icon::COPY),
                );
            }
        }
        let refresh_sep = !items.is_empty();
        let mut refresh_item = MenuItem::new("刷新外部日志", MenuAction::RefreshExternalAgentLogs)
            .icon(Icon::REFRESH_CW);
        if refresh_sep {
            refresh_item = refresh_item.separated();
        }
        items.push(refresh_item);
        items.push(
            MenuItem::new(
                mochi_i18n::text("ui.ai_workspace.external.configure_path"),
                MenuAction::OpenExternalAgentLogSettings,
            )
            .icon(Icon::SLIDERS_HORIZONTAL),
        );
        self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ai_surfaces::Surface;
    use mochi_core::ai::session::AiStoredMessage;

    #[test]
    fn external_agent_dropdown_read_only_guards_and_roundtrip_preserve_mochi_sessions() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let codex_dir = root.join("ext-codex").join("sessions");
        let agy_dir = root
            .join("ext-agy")
            .join("brain")
            .join("conv-agy-1")
            .join(".system_generated")
            .join("logs");
        std::fs::create_dir_all(&codex_dir).unwrap();
        std::fs::create_dir_all(&agy_dir).unwrap();
        std::fs::write(
            codex_dir.join("rollout-test.jsonl"),
            concat!(
                r#"{"timestamp":"2026-11-14T10:00:00Z","type":"session_meta","payload":{"id":"codex-s1","cwd":"D:/demo"}}"#,
                "\n",
                r#"{"timestamp":"2026-11-14T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Codex 外部提问"}]}}"#,
                "\n",
                r#"{"timestamp":"2026-11-14T10:00:05Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Codex 外部回复"}]}}"#,
                "\n"
            ),
        )
        .unwrap();
        std::fs::write(
            agy_dir.join("transcript.jsonl"),
            concat!(
                r#"{"step_index":0,"type":"USER_INPUT","created_at":"2026-11-14T11:00:00Z","content":"Antigravity 提问"}"#,
                "\n",
                r#"{"step_index":1,"type":"PLANNER_RESPONSE","created_at":"2026-11-14T11:00:03Z","thinking":"先分析","content":"Antigravity 回复"}"#,
                "\n"
            ),
        )
        .unwrap();

        {
            let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
            settings.set(
                ExternalAgentKind::Codex.setting_key(),
                &root.join("ext-codex").to_string_lossy(),
            );
            settings.set(
                ExternalAgentKind::Antigravity.setting_key(),
                &root.join("ext-agy").to_string_lossy(),
            );
            settings.set(
                ExternalAgentKind::WorkBuddy.setting_key(),
                &root.join("non-existent-wb").to_string_lossy(),
            );
            let mut app = App::with_settings(settings.clone()).unwrap();
            let ws_root = root.join("workspace");
            std::fs::create_dir_all(&ws_root).unwrap();
            app.shell.open_workspace(&ws_root, || {}).unwrap();
            app.setup_ai(HWND::default(), &ws_root);
            app.state.view = WorkspaceView::MochiAi;
            app.state.ai_panel_open = true;
            app.state.right_panel = RightPanel::Assistant;

            // 1. 在墨池 AI 页面与右侧栏各自建立原生会话与草稿。
            app.ai_focus_surface(Surface::Page);
            app.ai_new_session();
            let mochi_page_id = app.ai.panel.active.as_ref().unwrap().id.clone();
            app.ai
                .panel
                .active
                .as_mut()
                .unwrap()
                .messages
                .push(AiStoredMessage::new("user", "墨池原生消息"));
            assert!(app.ai_persist_active());
            app.ai.panel.input.set_text("未发送的墨池草稿");

            app.ai_focus_surface(Surface::Companion);
            app.ai_new_session();
            let companion_id = app.ai.panel.active.as_ref().unwrap().id.clone();
            app.ai.panel.input.set_text("侧栏草稿保留");

            app.ai_focus_surface(Surface::Page);
            app.renderer.prepare_snapshot(1440, 900, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            // 2. 点击左上角下拉菜单，包含墨池 AI + 9 个外部 Agent + 手动填写路径。
            let dropdown = app
                .ai
                .workspace_side
                .rect_of(&ai_workspace::Hit::AgentSourceMenu)
                .expect("AgentSourceMenu must exist in AI workspace sidebar");
            app.on_ai_workspace_sidebar_click(dropdown.left + 8.0, dropdown.top + 8.0);
            let menu = app
                .overlays
                .menu
                .as_ref()
                .expect("Agent source dropdown menu opened");
            assert_eq!(menu.items.len(), ExternalAgentKind::ALL.len() + 2);

            // 3. 首次切换到外部日志（Codex）前必须先弹出授权确认对话框，未确认绝不扫描。
            app.overlays.menu = None;
            assert!(!app.external_agent_logs_authorized());
            app.run_menu_action(MenuAction::SelectAiWorkspaceAgentSource(Some(
                ExternalAgentKind::Codex,
            )));
            assert!(
                app.overlays.dialog.is_some(),
                "first-time external agent switch must prompt for authorization"
            );
            assert!(app.external_agents.active_kind.is_none());
            assert!(app.external_agents.loading_index.is_none());

            // 取消授权时保持原状，不持久化授权标记。
            app.run_dialog_action(DialogAction::Dismiss);
            assert!(app.overlays.dialog.is_none());
            assert!(!app.external_agent_logs_authorized());
            assert!(app.external_agents.active_kind.is_none());

            // 再次点击并确认授权后持久化授权标记并开始只读扫描。
            app.run_menu_action(MenuAction::SelectAiWorkspaceAgentSource(Some(
                ExternalAgentKind::Codex,
            )));
            assert!(app.overlays.dialog.is_some());
            app.run_dialog_action(DialogAction::AuthorizeExternalAgentLogs(
                ExternalAgentKind::Codex,
            ));
            assert!(app.overlays.dialog.is_none());
            assert!(app.external_agent_logs_authorized());
            for _ in 0..80 {
                app.take_external_agent_updates();
                if app
                    .ai_page_controller()
                    .panel
                    .active
                    .as_ref()
                    .is_some_and(|c| !c.messages.is_empty())
                {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            app.paint(HWND::default()).unwrap();
            app.ai_focus_surface(Surface::Page);
            assert!(app.ai.panel.external_read_only.is_some());
            assert_eq!(app.ai.panel.sessions.len(), 1);
            assert!(
                app.ai.layout.rect_of(assistant::Hit::Input).is_none(),
                "read-only mode must hide input composer"
            );
            assert!(
                app.ai.layout.rect_of(assistant::Hit::Send).is_none(),
                "read-only mode must hide send button"
            );
            assert_eq!(app.ai.layout.message_buttons(0, 0.0).len(), 0);
            let msg_btns = app.ai.layout.message_buttons(1, 0.0);
            assert_eq!(msg_btns.len(), 1);
            assert_eq!(msg_btns[0].1, assistant::MessageAction::Copy);

            // 尝试执行写操作（发送、新建、清空、删除）均被严格拦截，且外部会话绝不落入 .mochi/ai-sessions。
            app.ai.panel.input.set_text("试图修改外部日志");
            app.ai_send(HWND::default());
            app.ai_new_session();
            app.ai_clear_session();
            let mochi_disk_sessions = AiSessionService::new(&ws_root).load_index().sessions;
            assert_eq!(mochi_disk_sessions.len(), 2);
            assert!(mochi_disk_sessions
                .iter()
                .all(|s| s.id == mochi_page_id || s.id == companion_id));

            // 右侧栏 Companion 保持原生会话与可写输入框不受影响。
            app.ai_focus_surface(Surface::Companion);
            assert!(app.ai.panel.external_read_only.is_none());
            assert_eq!(app.ai.panel.active.as_ref().unwrap().id, companion_id);
            assert_eq!(app.ai.panel.input.text(), "侧栏草稿保留");

            // 4. 切换到缺失路径的 WorkBuddy，点击「手动填写路径」直达设置页。
            app.run_menu_action(MenuAction::SelectAiWorkspaceAgentSource(Some(
                ExternalAgentKind::WorkBuddy,
            )));
            for _ in 0..50 {
                app.take_external_agent_updates();
                if !app.ai_page_controller().workspace.external_loading {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            app.paint(HWND::default()).unwrap();
            app.ai_focus_surface(Surface::Page);
            assert!(app.ai.workspace.external_missing_path);
            let cfg_btn = app
                .ai
                .workspace_side
                .rect_of(&ai_workspace::Hit::ConfigureExternalPath)
                .expect("ConfigureExternalPath button should appear when path is missing");
            app.on_ai_workspace_sidebar_click(cfg_btn.left + 8.0, cfg_btn.top + 8.0);
            assert_eq!(
                app.overlays
                    .settings_overlay
                    .as_ref()
                    .map(|(t, s)| (t.as_str(), s.as_str())),
                Some(("ai", "agent-logs"))
            );
            app.overlays.settings_overlay = None;

            // 5. 切回 Antigravity 再切回墨池 AI，验证墨池原生会话与草稿完整恢复。
            app.run_menu_action(MenuAction::SelectAiWorkspaceAgentSource(Some(
                ExternalAgentKind::Antigravity,
            )));
            for _ in 0..80 {
                app.take_external_agent_updates();
                if app.ai_page_controller().panel.active.is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            app.run_menu_action(MenuAction::SelectAiWorkspaceAgentSource(None));
            app.ai_focus_surface(Surface::Page);
            assert!(app.ai.panel.external_read_only.is_none());
            assert_eq!(app.ai.panel.active.as_ref().unwrap().id, mochi_page_id);
            assert_eq!(app.ai.panel.input.text(), "未发送的墨池草稿");
            assert_eq!(app.ai.panel.sessions.len(), 2);
        }
    }
}

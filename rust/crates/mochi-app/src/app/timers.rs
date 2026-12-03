//! 调度并处理应用计时器事件。
use super::*;
use mochi_core::foundation::work_pool;

// Companion 沿用 platform 的原有 ID；Page 独立计时，避免一面定位到期清掉另一面。
const TIMER_AI_PAGE_LOCATOR: usize = 28;
const TIMER_AI_PAGE_ANIMATION: usize = 29;
const TIMER_AI_PAGE_VOICE: usize = 30;
const TIMER_DESKTOP_TOOLTIP: usize = 31;

fn ai_timer_ids(surface: ai_surfaces::Surface) -> (usize, usize, usize) {
    match surface {
        ai_surfaces::Surface::Page => (
            TIMER_AI_PAGE_LOCATOR,
            TIMER_AI_PAGE_ANIMATION,
            TIMER_AI_PAGE_VOICE,
        ),
        ai_surfaces::Surface::Companion => (
            platform::TIMER_AI_LOCATOR,
            platform::TIMER_AI_ANIMATION,
            platform::TIMER_AI_VOICE,
        ),
    }
}

pub(super) fn window_visible(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
    // SAFETY: Both functions only query the supplied window handle.
    unsafe { !IsIconic(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

#[cfg(test)]
mod ai_surface_timer_tests {
    use super::super::ai_surfaces::Surface;
    use super::*;

    #[test]
    fn independent_locator_timers_clear_only_the_owning_surface() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.ai_activate_surface(Surface::Page);
        app.ai.panel.located = Some("page-message".into());
        app.ai.panel.locator_timer = Some(1200);
        app.ai_activate_surface(Surface::Companion);
        app.ai.panel.located = Some("companion-message".into());
        app.ai.panel.locator_timer = Some(2400);
        app.ai_focus_surface(Surface::Page);
        app.focus = Focus::Main;
        let timers = app.take_timer_requests();
        assert!(timers.contains(&(TIMER_AI_PAGE_LOCATOR, 1200)));
        assert!(timers.contains(&(platform::TIMER_AI_LOCATOR, 2400)));
        app.on_timer(HWND::default(), platform::TIMER_AI_LOCATOR);
        assert_eq!(app.ai_current_surface(), Surface::Page);
        assert_eq!(app.focus, Focus::Main);
        assert_eq!(app.ai.panel.located.as_deref(), Some("page-message"));
        app.ai_activate_surface(Surface::Companion);
        assert!(app.ai.panel.located.is_none());
        app.on_timer(HWND::default(), TIMER_AI_PAGE_LOCATOR);
        assert_eq!(app.ai_current_surface(), Surface::Companion);
        app.ai_activate_surface(Surface::Page);
        assert!(app.ai.panel.located.is_none());
    }

    #[test]
    fn idle_background_timers_do_not_request_full_window_redraw() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        assert!(!app.on_timer(HWND::default(), platform::TIMER_WORKFLOW_EDITOR));
        assert!(!app.on_timer(HWND::default(), platform::TIMER_BASE_AUTOMATION));
        assert!(!app.on_timer(HWND::default(), platform::TIMER_TREE_VIEW_SAVE));
        assert!(!app.on_timer(HWND::default(), platform::TIMER_NOTIFICATIONS));
        assert!(!app.on_timer(HWND::default(), platform::TIMER_RECOVERY));
        assert!(!app.on_timer(HWND::default(), platform::TIMER_SCHEDULE));
        assert!(!app.on_timer(HWND::default(), platform::TIMER_RESOURCE));
        app.peers.timer_armed = true;
        assert!(app
            .take_timer_requests()
            .iter()
            .all(|(id, _)| *id != platform::TIMER_RESOURCE));
    }
}

#[cfg(test)]
#[path = "sidebar_tree_loading_tests.rs"]
mod sidebar_tree_loading_tests;

impl App {
    fn workflow_editor_timer_needed(&self, hwnd: HWND) -> bool {
        self.state.view == WorkspaceView::Automations
            && self.workflows.store.is_some()
            && (self.workflows.view.draft.is_some() || crate::window_launch::current().secondary)
            && window_visible(hwnd)
    }

    fn on_ai_surface_timer(&mut self, hwnd: HWND, id: usize) -> bool {
        let (surface, kind) = match id {
            platform::TIMER_AI_LOCATOR => (ai_surfaces::Surface::Companion, 0),
            platform::TIMER_AI_ANIMATION => (ai_surfaces::Surface::Companion, 1),
            platform::TIMER_AI_VOICE => (ai_surfaces::Surface::Companion, 2),
            TIMER_AI_PAGE_LOCATOR => (ai_surfaces::Surface::Page, 0),
            TIMER_AI_PAGE_ANIMATION => (ai_surfaces::Surface::Page, 1),
            TIMER_AI_PAGE_VOICE => (ai_surfaces::Surface::Page, 2),
            _ => return false,
        };
        let previous = self.ai_current_surface();
        let focus = self.focus;
        self.ai_activate_surface(surface);
        match kind {
            0 => {
                self.ai.panel.located = None;
                self.ai.panel.locator_pending = None;
            }
            1 => {
                self.ai.animation_timer_armed = false;
                let now = mochi_core::jstime::now_millis();
                let stalled = self.ai.panel.streaming.as_mut().is_some_and(|streaming| {
                    streaming.animation_phase = streaming.animation_phase.wrapping_add(1) % 8;
                    now.saturating_sub(streaming.last_event_at_ms.max(streaming.started_at_ms))
                        > 120_000
                });
                if stalled {
                    if let Some(run) = self.ai.run.take() {
                        run.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    self.ai.panel.error = mochi_i18n::pick(
                        "AI 响应超时，已停止本次生成，请重试。",
                        "AI response timed out; generation stopped. Please retry.",
                    )
                    .into();
                    self.publish_notification(
                        crate::ui::notifications::Category::Assistant,
                        mochi_i18n::pick("AI 响应超时", "AI Response Timed Out"),
                        mochi_i18n::pick(
                            "已停止本次生成，请重试。",
                            "Generation stopped. Please retry.",
                        ),
                    );
                    self.ai_finish_streaming_with_outcome(None, Some("failed"));
                }
            }
            _ => {
                self.poll_voice_input();
                self.dispatch_pending_voice_send(hwnd);
            }
        }
        self.ai_activate_surface(previous);
        self.focus = focus;
        true
    }
    /// 窗口过程在每条输入消息后调用，将挂起的计时器请求转为 `SetTimer`。
    /// `App` 仅在此表达计时需求，由窗口过程统一管理 Win32 计时器。
    pub fn take_timer_requests(&mut self) -> Vec<(usize, u32)> {
        let mut out = Vec::new();
        if self.shell.tree_view_timer_request(self.side.scroll) {
            out.push((platform::TIMER_TREE_VIEW_SAVE, 350));
        }
        if self.desktop_manager_active() {
            if let Some(delay) = self
                .desktop
                .panel
                .as_mut()
                .and_then(|panel| panel.take_tooltip_timer())
            {
                out.push((TIMER_DESKTOP_TOOLTIP, delay));
            }
        }
        if self.link_preview.timer {
            self.link_preview.timer = false;
            out.push((platform::TIMER_LINK_PREVIEW, 350));
        }
        if let Some(delay) = self.overlays.menu_hover.timer.take() {
            out.push((platform::TIMER_MENU_HOVER, delay));
        }
        if self
            .shell
            .recovery()
            .is_some_and(|service| service.settings().enabled)
            && !self.panels.recovery_timer_armed
        {
            self.panels.recovery_timer_armed = true;
            // Poll at a bounded cadence; the store enforces the configured per-file interval.
            out.push((platform::TIMER_RECOVERY, 10_000));
        }
        if self.editor_pointer.select_pointer.is_some() {
            out.push((platform::TIMER_EDITOR_SELECTION, 16));
        }
        if self.document_scripts.pending() {
            out.push((platform::TIMER_DOCUMENT_SCRIPT, 50));
        } else if self.document_scripts.needs_review_reconcile() {
            out.push((platform::TIMER_DOCUMENT_SCRIPT, 750));
        }
        if self.has_agenda()
            && (self.shell.has_workspace() || self.deferred_workspace_root().is_some())
            && !self.sched.timer_armed
            && !crate::window_launch::current().secondary
        {
            self.sched.timer_armed = true;
            out.push((platform::TIMER_SCHEDULE, 15_000));
        }
        if self.has_peers() && self.deferred_workspace.is_none() {
            if let Some(delay) = self.peers_timer_delay() {
                out.push((platform::TIMER_PEERS, delay));
            }
        }
        if self.shell.tree_loading_pending()
            || self.side.folder_counts.has_pending()
            || self.side.script_markers.pending()
        {
            out.push((platform::TIMER_TREE_LOAD, 16));
        }
        if self.window_motion.animating() || self.has_active_presentation_laser_trail() {
            out.push((platform::TIMER_WINDOW_MOTION, 16));
        }
        if let Some(delay) = self.interactive_timer_request() {
            out.push((platform::TIMER_INTERACTIVE, delay));
        }
        if !self.interactive_window_is_visible() {
            if let Some(delay) = self.interactive_reclaim_delay() {
                out.push((platform::TIMER_INTERACTIVE_RECLAIM, delay));
            }
        }
        if self.prefs.providers.interaction.animating() {
            out.push((platform::TIMER_PROVIDER_INTERACTION, 16));
        }
        if let Some(delay) = self.nav.drag_timer.take() {
            out.push((platform::TIMER_NAVIGATION_DRAG, delay));
        }
        if let Some(delay) = self.side.tree_drag_timer.take() {
            out.push((platform::TIMER_SIDEBAR_TREE_DRAG, delay));
        }
        if self.base_export.pending() {
            out.push((platform::TIMER_BASE_EXPORT, 100));
        }
        if self.has_automations() {
            self.workflows_sync();
            if !self.workflows.armed
                && self.workflow_editor_timer_needed(HWND(self.hwnd_raw as *mut _))
            {
                self.workflows.armed = true;
                out.push((platform::TIMER_WORKFLOW_EDITOR, 1000));
            }
        }
        if let Some(delay) = self.notifications.save_timer.take() {
            out.push((platform::TIMER_NOTIFICATIONS, delay));
        }
        if let Some(delay) = self.automation_timer_request() {
            out.push((platform::TIMER_BASE_AUTOMATION, delay));
        }
        let resource_window_visible = window_visible(HWND(self.hwnd_raw as *mut _));
        if let Some(delay) = self.resource_timer_request(resource_window_visible) {
            out.push((platform::TIMER_RESOURCE, delay));
        }
        if let Some(delay) = self.status_bar.word_count_timer_request() {
            out.push((platform::TIMER_WORD_COUNT, delay));
        }
        if let Some(delay) = self.status_bar.timer.take() {
            out.push((platform::TIMER_TOAST, delay));
        }
        if self.has_mochi_ai() {
            if let Some(delay) = self.editor_ai.timer.take() {
                out.push((platform::TIMER_EDITOR_AI, delay));
            }
        }
        if self.search_job.timer_pending {
            self.search_job.timer_pending = false;
            out.push((platform::TIMER_SEARCH, search::DEBOUNCE_MS));
        }
        // 番茄钟运行期间每 250ms 刷新一次；切出番茄钟面板后倒计时仍继续运行。
        if self.has_pomodoro() && self.panels.pomodoro.running && !self.panels.pomodoro_timer_armed
        {
            self.panels.pomodoro_timer_armed = true;
            out.push((platform::TIMER_POMODORO, 250));
        }
        if let Some(delay) = self.autosave.take_timer_request() {
            out.push((platform::TIMER_AUTOSAVE, delay));
        }
        let mut stream_frame_delay: Option<u32> = None;
        self.ai_for_each_surface(|app| {
            app.sync_voice_enabled();
            let (locator, animation, voice) = ai_timer_ids(app.ai_current_surface());
            if let Some(delay) = app.ai.panel.locator_timer.take() {
                out.push((locator, delay));
            }
            if app.ai.panel.is_streaming() && !app.ai.animation_timer_armed {
                app.ai.animation_timer_armed = true;
                out.push((animation, 160));
            }
            if app.ai.voice.take_timer_request() {
                out.push((voice, 100));
            }
            if app.ai.stream_frame_dirty && !app.ai.stream_frame_timer_armed {
                app.ai.stream_frame_timer_armed = true;
                let elapsed_ms = app
                    .ai
                    .last_stream_paint_at
                    .map_or(16, |last| last.elapsed().as_millis().min(16) as u32);
                let remaining = 16u32.saturating_sub(elapsed_ms).clamp(1, 16);
                stream_frame_delay =
                    Some(stream_frame_delay.map_or(remaining, |d| d.min(remaining)));
            }
        });
        if let Some(delay) = stream_frame_delay {
            out.push((platform::TIMER_AI_STREAM_FRAME, delay));
        }
        if self.panels.version_rx.is_some() {
            out.push((platform::TIMER_VERSION_JOB, 80));
        }
        let inactive_panes_loading = self.split.panes.iter().any(|(pane_id, pane)| {
            *pane_id != self.split.layout.focused_pane && pane.doc.is_loading()
        });
        if self.doc.is_loading() || inactive_panes_loading {
            out.push((platform::TIMER_DOCUMENT_LAYOUT, 8));
        }
        out
    }

    /// 计时器到点；返回 `true` 表示界面存在可见变化、需要触发重绘。
    pub fn on_timer(&mut self, hwnd: HWND, id: usize) -> bool {
        if id == platform::TIMER_TREE_VIEW_SAVE {
            self.shell.persist_tree_view();
            return false;
        }
        if id == TIMER_DESKTOP_TOOLTIP {
            if self.desktop_manager_input_active() {
                self.invalidate_main();
                return true;
            }
            return false;
        }
        if id == platform::TIMER_AI_STREAM_FRAME {
            let mut flushed = false;
            self.ai_for_each_surface(|app| {
                app.ai.stream_frame_timer_armed = false;
                if app.ai.stream_frame_dirty {
                    app.ai.stream_frame_dirty = false;
                    app.ai.last_stream_paint_at = Some(std::time::Instant::now());
                    flushed = true;
                }
            });
            let _ = self.take_ai_events();
            return flushed;
        }
        if self.on_ai_surface_timer(hwnd, id) {
            return true;
        }
        if id == platform::TIMER_LINK_PREVIEW {
            self.link_preview_tick();
            return true;
        }
        if id == platform::TIMER_MENU_HOVER {
            self.menu_hover_tick();
            return true;
        }
        if id == platform::TIMER_RECOVERY {
            self.panels.recovery_timer_armed = false;
            if self.shell.capture_periodic_recovery() > 0
                && self.state.right_panel == RightPanel::VersionHistory
            {
                self.load_version_history(self.panels.version.source.clone());
                return true;
            }
            return false;
        }
        if id == platform::TIMER_EDITOR_SELECTION {
            self.editor_selection_timer();
            return true;
        }
        if id == platform::TIMER_DOCUMENT_SCRIPT {
            self.poll_document_script();
            return true;
        }
        if id == platform::TIMER_SCHEDULE {
            self.sched.timer_armed = false;
            if crate::window_launch::current().secondary {
                return false;
            }
            return self.schedule_tick(window_visible(hwnd));
        }
        if id == platform::TIMER_PEERS {
            return self.peers_on_timer(hwnd);
        }
        if id == platform::TIMER_TREE_LOAD {
            if self.side.script_markers.poll() {
                self.invalidate_main();
            }
            let rename_path = self.side.editing.as_ref().and_then(|editing| {
                if let EditKind::Rename { row } = editing.kind {
                    self.shell.rows().get(row).map(|row| row.path.clone())
                } else {
                    None
                }
            });
            if self.shell.poll_tree_loads() {
                self.side.hover = None;
                if let Some(path) = rename_path {
                    if let Some(row) = self.shell.rows().iter().position(|row| row.path == path) {
                        if let Some(editing) = &mut self.side.editing {
                            editing.kind = EditKind::Rename { row };
                        }
                    } else {
                        self.side.editing = None;
                    }
                }
            }
            self.poll_sidebar_folder_counts();
            return true;
        }
        if id == platform::TIMER_WINDOW_MOTION {
            return true;
        }
        if id == platform::TIMER_INTERACTIVE {
            self.interactive_due = None;
            let visible = window_visible(hwnd);
            self.on_interactive_visibility_change(visible);
            return visible && self.interactive_tick();
        }
        if id == platform::TIMER_INTERACTIVE_RECLAIM {
            self.interactive_reclaim_due = None;
            self.interactive_reclaim();
            return false;
        }
        if id == platform::TIMER_PROVIDER_INTERACTION {
            if self
                .settings_tab()
                .is_some_and(|(tab, section)| Self::is_provider_settings(&tab, &section))
            {
                self.prefs.providers.interaction.tick(Self::now_ms());
                return true;
            }
            self.prefs.providers.interaction = Default::default();
            return false;
        }
        if id == platform::TIMER_NAVIGATION_DRAG {
            self.navigation_library_drag_timer();
            return true;
        }
        if id == platform::TIMER_SIDEBAR_TREE_DRAG {
            self.sidebar_tree_drag_timer();
            return true;
        }
        if id == platform::TIMER_BASE_EXPORT {
            self.poll_base_export();
            return true;
        }
        if id == platform::TIMER_WORKFLOW_EDITOR {
            self.workflows.armed = false;
            if crate::window_launch::current().secondary {
                return self.workflow_editor_timer_needed(hwnd) && self.workflows_timer();
            }
            let previous_error = self.workflows.view.error.clone();
            self.workflows_persist_draft();
            return previous_error != self.workflows.view.error;
        }
        if id == platform::TIMER_NOTIFICATIONS {
            self.save_notifications();
            return false;
        }
        if id == platform::TIMER_BASE_AUTOMATION {
            if crate::window_launch::current().secondary {
                return false;
            }
            return self.automation_timer();
        }
        if id == platform::TIMER_DOCUMENT_LAYOUT {
            self.doc.advance_loading(self.editor_area);
            let focused = self.split.layout.focused_pane;
            for (pane_id, pane) in &mut self.split.panes {
                if *pane_id != focused {
                    pane.doc.advance_loading(pane.area);
                }
            }
            self.finish_other_chunk_navigation();
            if let Some(cursor) = self
                .shell
                .active()
                .and_then(|tab| tab.buffer())
                .map(|buffer| buffer.display_cursor())
            {
                if self.doc.take_ready_loading_caret(cursor) {
                    self.after_doc_selection_change(true);
                }
            }
            return true;
        }
        if id == platform::TIMER_RESOURCE {
            let visible = window_visible(hwnd);
            return self.on_resource_timer(visible);
        }
        if id == platform::TIMER_WORD_COUNT {
            self.on_word_count_timer();
            return true;
        }
        if id == platform::TIMER_VERSION_JOB {
            self.take_version_history_result();
            return true;
        }
        if id == platform::TIMER_TOAST {
            self.on_toast_timer();
            return true;
        }
        if id == platform::TIMER_EDITOR_AI {
            self.start_inline_prediction(false);
            return true;
        }
        if id == platform::TIMER_POMODORO {
            self.on_pomodoro_tick();
            return true;
        }
        if id == platform::TIMER_AUTOSAVE {
            self.on_autosave_timer();
            return true;
        }
        if id != platform::TIMER_SEARCH {
            return false;
        }
        let Some(s) = self.overlays.search.as_ref() else {
            return false;
        };
        let query = s.trimmed_query();
        if query.is_empty() {
            return false;
        }
        let Some(ws) = self.shell.workspace() else {
            return false;
        };
        let options = s.options.clone();
        let scope = s.scope;
        let root = ws.root.clone();
        let index = std::sync::Arc::clone(&ws.index);
        let plugins = self.plugin_host().cloned();
        let query = super::plugin_extensions::plugin_rewrite_query(plugins.as_ref(), query);
        self.search_job.invalidate();
        let generation = self.search_job.generation;
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.search_job.cancel = Some(cancel.clone());
        let (tx, rx) = channel();
        self.search_job.rx = Some(rx);
        let hwnd_raw = hwnd.0 as isize;
        work_pool::interactive()
            .spawn(move || {
                let result = workspace_search::run_scoped_workspace_search(
                    &root,
                    index,
                    plugins.as_ref(),
                    &query,
                    &options,
                    scope,
                    &cancel,
                );
                if let Some(plugins) = &plugins {
                    plugins.emit(
                    "search.performed",
                    serde_json::json!({ "query": query, "results": result.stats.total_matches }),
                );
                }
                if !cancel.load(std::sync::atomic::Ordering::Relaxed)
                    && tx.send((generation, result)).is_ok()
                {
                    // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut _)),
                            platform::WM_APP_SEARCH_READY,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            })
            .expect("submit worker task");
        false
    }
}

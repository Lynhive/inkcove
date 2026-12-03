//! 绘制右侧栏和文件区大纲，并管理插件面板入口。
use super::*;
use mochi_core::foundation::work_pool;

#[derive(Default)]
pub(super) struct Backlinks {
    pub view: backlinks::State,
    pub layout: backlinks::Layout,
    job: crate::backlinks_runtime::Job,
}

impl Backlinks {
    pub(super) fn reset(&mut self) {
        self.view = backlinks::State::default();
        self.layout = backlinks::Layout::default();
        self.job.clear();
    }

    fn load(
        &mut self,
        source: Option<PathBuf>,
        index: Option<&Arc<mochi_core::metadata_index::MetadataIndexService>>,
        hwnd: isize,
    ) -> bool {
        let changed_document = self.view.source != source;
        if changed_document {
            self.view.data = backlinks::Data::default();
            self.view.scroll = 0.0;
            self.layout = backlinks::Layout::default();
        }
        self.view.source.clone_from(&source);
        self.view.hover = None;
        self.view.error.clear();
        if let (Some(source), Some(index)) = (source, index) {
            self.view.loading = true;
            self.job.start(Arc::clone(index), source, hwnd);
        } else {
            self.view.loading = false;
            self.job.clear();
        }
        changed_document
    }

    fn poll(&mut self) {
        if let Some(result) = self.job.take() {
            self.view.loading = false;
            match result {
                Ok(data) => self.view.data = data,
                Err(error) => self.view.error = error,
            }
        }
    }
}

impl App {
    pub(super) fn paint_right_sidebar(&mut self, chrome: &Chrome, p: &Palette) {
        if chrome.tree.is_hidden(chrome.right_sidebar) {
            return;
        }
        let body = chrome.tree.rect(chrome.right_sidebar_body);
        match self.state.right_panel {
            RightPanel::Annotations => {
                let (name, items) = match self.viewer_tab() {
                    Some((path, viewer::Content::Pdf(s))) => (
                        path.file_name().map(|v| v.to_string_lossy().into_owned()),
                        s.annotations.items.clone(),
                    ),
                    _ => (None, Vec::new()),
                };
                let mut lay = pdf_annotations::layout(body, &items, self.panels.annotation_scroll);
                let scroll = self.panels.annotation_scroll.min(lay.max_scroll());
                if scroll != self.panels.annotation_scroll {
                    self.panels.annotation_scroll = scroll;
                    lay = pdf_annotations::layout(body, &items, scroll);
                }
                pdf_annotations::paint(&mut self.list, body, name.as_deref(), &items, &lay, p);
                self.panels.annotation_layout = lay;
            }
            RightPanel::Outline => {
                self.outline.viewport.area = body;
                if self.link_source().is_none() {
                    self.outline.viewport.scroll = 0;
                    outline::paint(&mut self.list, body, &[], None, 0, p);
                } else if let Some((headings, _, active)) = self.full_outline_for_non_manuscript() {
                    self.outline.viewport.scroll = self
                        .outline
                        .viewport
                        .scroll
                        .min(outline::max_scroll(body, headings.len()));
                    outline::paint(
                        &mut self.list,
                        body,
                        &headings,
                        active,
                        self.outline.viewport.scroll,
                        p,
                    );
                } else {
                    let headings = self.doc.headings();
                    self.outline.viewport.scroll = self
                        .outline
                        .viewport
                        .scroll
                        .min(outline::max_scroll(body, headings.len()));
                    outline::paint(
                        &mut self.list,
                        body,
                        headings,
                        self.doc.active_heading(self.shell.active_scroll()),
                        self.outline.viewport.scroll,
                        p,
                    );
                }
            }
            RightPanel::VersionHistory => {
                let mut lay = version::layout(&self.panels.version, body);
                let scroll = self.panels.version.scroll.min(lay.max_scroll());
                if scroll != self.panels.version.scroll {
                    self.panels.version.scroll = scroll;
                    lay = version::layout(&self.panels.version, body);
                }
                version::paint(
                    &mut self.list,
                    body,
                    &self.panels.version,
                    &lay,
                    self.focus == Focus::VersionMessage,
                    p,
                );
                self.panels.version_layout = lay;
            }
            RightPanel::Pomodoro => {
                if !self.has_pomodoro() {
                    self.panels.pomodoro_layout.clear();
                    return;
                }
                let lay = pomodoro::layout_for(body, &self.panels.pomodoro);
                pomodoro::paint(&mut self.list, body, &self.panels.pomodoro, &lay, p);
                self.panels.pomodoro_layout = lay;
            }
            RightPanel::Comments => {
                let lay = comments::layout(&self.panels.comments, body);
                self.panels.comments.scroll = self.panels.comments.scroll.min(lay.max_scroll());
                if self.focus == Focus::CommentCompose {
                    if let (Some(pending), Some(r)) = (
                        self.panels.comments.pending.as_mut(),
                        lay.rect_of(comments::Hit::ComposeField),
                    ) {
                        pending.field.sync_multiline_scroll(r);
                    }
                }
                comments::paint(
                    &mut self.list,
                    body,
                    &self.panels.comments,
                    &lay,
                    self.focus == Focus::CommentCompose,
                    p,
                );
                self.panels.comments_layout = lay;
            }
            RightPanel::DocumentMounts => {
                let lay = mounts::layout(&self.panels.mounts, body);
                self.panels.mounts.scroll = self.panels.mounts.scroll.min(lay.max_scroll());
                mounts::paint(&mut self.list, body, &self.panels.mounts, &lay, p);
                self.panels.mounts_layout = lay;
            }
            RightPanel::AgentInbox => {
                let lay = inbox::layout(&self.panels.inbox, body);
                self.panels.inbox.scroll = self.panels.inbox.scroll.min(lay.max_scroll());
                inbox::paint(&mut self.list, body, &self.panels.inbox, &lay, p);
                self.panels.inbox_layout = lay;
            }
            RightPanel::AgendaInspector
                if self.state.view == WorkspaceView::Schedule && self.sched.view.write_mode =>
            {
                self.paint_schedule_inspector(body, p)
            }
            RightPanel::AgendaInspector => self.paint_today_schedule(body, p),
            RightPanel::Plugin => self.paint_plugin_right_sidebar(body, p),
            RightPanel::Cards => self.paint_cards_sidebar(body, p),
            RightPanel::BaseCellEditor => self.paint_base_right_cell_editor_panel(body, p),
            RightPanel::Assistant => {
                self.paint_assistant_surface(body, p);
            }
        }
    }

    pub(super) fn paint_schedule_inspector(&mut self, body: Rect, p: &Palette) {
        if self.sched.view.is_read_only() || self.sched.view.data.is_none() {
            self.sched.inspector_layout = Default::default();
            self.list.text_aligned(
                body.inset(crate::ui::layout::Edges::xy(20.0, 16.0)),
                mochi_i18n::text(if self.sched.view.is_read_only() {
                    "ui.agenda.compatibility.banner"
                } else {
                    "ui.agenda.empty.load_failed"
                }),
                TextStyle::Body,
                p.muted,
                crate::ui::draw::Align::Center,
            );
            return;
        }
        let mark = self.list.len();
        let focus = self.agenda_focused();
        let pointer = self.sched.view.pointer;
        let mut panel = self.sched.view.panel.take();
        let data = self.sched.view.data.take();
        let mut layout = crate::ui::agenda::Layout {
            panel_rect: body,
            panel_viewport: body,
            ..Default::default()
        };
        if let (Some(panel), Some(data)) = (panel.as_mut(), data.as_ref()) {
            crate::ui::agenda::panel::paint(
                &mut self.list,
                body,
                &self.sched.view,
                panel,
                data,
                &mut layout,
                focus,
                p,
            );
            let hovered = pointer.and_then(|(x, y)| layout.hit(x, y));
            if self.sched.view.hovered != hovered {
                self.sched.view.hovered = hovered;
                self.list.truncate(mark);
                layout = crate::ui::agenda::Layout {
                    panel_rect: body,
                    panel_viewport: body,
                    ..Default::default()
                };
                crate::ui::agenda::panel::paint(
                    &mut self.list,
                    body,
                    &self.sched.view,
                    panel,
                    data,
                    &mut layout,
                    focus,
                    p,
                );
            }
            let max_scroll = layout.max_panel_scroll();
            if panel.scroll > max_scroll {
                panel.scroll = max_scroll;
                self.list.truncate(mark);
                layout = crate::ui::agenda::Layout {
                    panel_rect: body,
                    panel_viewport: body,
                    ..Default::default()
                };
                crate::ui::agenda::panel::paint(
                    &mut self.list,
                    body,
                    &self.sched.view,
                    panel,
                    data,
                    &mut layout,
                    focus,
                    p,
                );
            }
        } else {
            self.list.text_aligned(
                body.inset(crate::ui::layout::Edges::xy(20.0, 16.0)),
                mochi_i18n::text("app.right_panel.schedule_select_item"),
                TextStyle::Body,
                p.muted,
                crate::ui::draw::Align::Center,
            );
        }
        self.sched.view.panel = panel;
        self.sched.view.data = data;
        self.sched.inspector_layout = layout;
    }

    pub(super) fn plugin_right_slots(&self) -> Vec<mochi_core::plugins::RegisteredSlot> {
        self.plugin_slots()
            .into_iter()
            .filter(|slot| {
                matches!(
                    slot.contribution.slot,
                    mochi_core::plugins::PluginSlot::RightSidebar
                        | mochi_core::plugins::PluginSlot::Sidebar
                )
            })
            .collect()
    }

    /// 所有第三方右侧栏共用这一层宿主：先选择声明的贡献，再绘制其安全的
    /// `ui.json`。插件只提供数据，不拥有 Win32 控件、窗口生命周期或绘制上下文。
    pub(super) fn paint_plugin_right_sidebar(&mut self, body: Rect, p: &Palette) {
        self.plugins.set_right_area(body);
        let slots = self.plugin_right_slots();
        if slots.is_empty() {
            self.list.text(
                body.inset(crate::ui::layout::Edges::xy(20.0, 20.0)),
                mochi_i18n::text("app.right_panel.plugin_empty"),
                TextStyle::Label,
                p.muted,
            );
            return;
        }
        let selected = self
            .plugins
            .selected_right_panel()
            .filter(|key| {
                slots.iter().any(|slot| {
                    slot.plugin.manifest.id == key.0 && slot.contribution.title == key.1
                })
            })
            .or_else(|| {
                slots.first().map(|slot| {
                    (
                        slot.plugin.manifest.id.clone(),
                        slot.contribution.title.clone(),
                    )
                })
            });
        let mut y = body.top + 12.0;
        for slot in &slots {
            let row = Rect::new(body.left + 12.0, y, body.right - 12.0, y + 30.0);
            let active = selected.as_ref().is_some_and(|key| {
                key.0 == slot.plugin.manifest.id && key.1 == slot.contribution.title
            });
            if active {
                self.list.rounded_rect(
                    row,
                    6.0,
                    crate::ui::theme::mix(p.accent, p.area_assistant_default, 0.12),
                );
            }
            self.list.text(
                Rect::new(row.left + 10.0, row.top, row.right - 10.0, row.bottom),
                format!(
                    "{} · {}",
                    slot.plugin.manifest.name, slot.contribution.title
                ),
                TextStyle::Caption,
                if active { p.accent } else { p.foreground },
            );
            y += 34.0;
        }
        let Some(key) = selected else {
            return;
        };
        let Some(slot) = slots
            .into_iter()
            .find(|slot| slot.plugin.manifest.id == key.0 && slot.contribution.title == key.1)
        else {
            return;
        };
        if let Some(view) = Self::slot_view_id(&slot).map(str::to_owned) {
            let plugin = slot.plugin.manifest.id.clone();
            self.paint_plugin_view(
                &plugin,
                &view,
                Rect::new(
                    body.left + 8.0,
                    y + 8.0,
                    body.right - 8.0,
                    body.bottom - 8.0,
                ),
                p,
            );
            return;
        }
        match mochi_core::plugins::PluginService::new(
            self.shell
                .workspace()
                .expect("plugin slots require workspace")
                .root
                .clone(),
        )
        .load_slot_ui(&slot)
        {
            Ok(Some(ui)) => {
                self.list.text(
                    Rect::new(body.left + 20.0, y + 12.0, body.right - 20.0, y + 40.0),
                    ui.title,
                    TextStyle::Label,
                    p.foreground,
                );
                self.list.text(
                    Rect::new(body.left + 20.0, y + 42.0, body.right - 20.0, y + 64.0),
                    mochi_i18n::message(
                        "app.right_panel.plugin_native_ui_kind",
                        &[("kind", ui.kind.clone())],
                    ),
                    TextStyle::Caption,
                    p.muted,
                );
                if let Some(section) = ui.sections.first() {
                    self.list.text(
                        Rect::new(body.left + 20.0, y + 76.0, body.right - 20.0, y + 98.0),
                        &section.title,
                        TextStyle::Caption,
                        p.foreground,
                    );
                    self.list.text(
                        Rect::new(body.left + 28.0, y + 100.0, body.right - 20.0, y + 122.0),
                        section
                            .cards
                            .iter()
                            .take(3)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join("  ·  "),
                        TextStyle::Caption,
                        p.muted,
                    );
                }
            }
            Ok(None) => self.list.text(
                Rect::new(body.left + 20.0, y + 12.0, body.right - 20.0, y + 38.0),
                mochi_i18n::text("app.right_panel.plugin_ui_not_declared"),
                TextStyle::Caption,
                p.muted,
            ),
            Err(error) => self.list.text(
                Rect::new(body.left + 20.0, y + 12.0, body.right - 20.0, y + 38.0),
                mochi_i18n::message(
                    "app.right_panel.plugin_ui_load_failed",
                    &[("error", error.to_string())],
                ),
                TextStyle::Caption,
                p.danger,
            ),
        }
    }

    pub(super) fn outline_mode(&self) -> String {
        let placement = app_settings::descriptor("outline.placement")
            .map(|d| self.app_settings.read(d).to_storage())
            .unwrap_or_else(|| "editor-right".into());
        if placement == "editor-right"
            && self.state.ai_panel_open
            && crate::ui::settings_values::boolean("outline.moveToSidebarWhenAIOpen", true)
        {
            "ai-sidebar".into()
        } else {
            placement
        }
    }

    pub(super) fn outline_visible_in_file_area(&self) -> bool {
        self.outline
            .viewport
            .visible
            .unwrap_or_else(|| self.outline_default_visible())
    }

    pub(super) fn outline_default_visible(&self) -> bool {
        app_settings::descriptor("outline.visible").is_none_or(|descriptor| {
            matches!(self.app_settings.read(descriptor), SettingValue::Bool(true))
        })
    }

    pub(super) fn toggle_file_area_outline(&mut self) {
        // A narrow pane may be automatically collapsed even when its default
        // setting is visible. Toggle what was actually drawn in this pane.
        let visible = if let Some(visible) = self.outline.viewport.visible {
            !visible
        } else if self.outline.viewport.toggle.is_empty() {
            !self.outline_visible_in_file_area()
        } else {
            self.outline.viewport.area.is_empty()
        };
        self.outline.viewport.visible = Some(visible);
        if self.split.layout.pane_ids().len() == 1 {
            self.outline.default_visible = Some(visible);
            // Keep the single-pane preference as the default for new views.
            if let Some(descriptor) = app_settings::descriptor("outline.visible") {
                self.app_settings
                    .write(descriptor, &SettingValue::Bool(visible));
                if let Err(error) = self.settings.flush() {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::message(
                            "app.right_panel.outline_settings_save_failed",
                            &[("error", error.to_string())],
                        ),
                    );
                }
            }
        }
        self.persist_workspace_layout();
        self.invalidate_main();
    }

    pub(super) fn on_outline_click(&mut self, x: f32, y: f32) {
        let count = self.active_outline_count();
        if let Some(i) = outline::hit(
            self.outline.viewport.area,
            count,
            self.outline.viewport.scroll,
            x,
            y,
        ) {
            if self.active_doc_lens() != crate::ui::doc_lens::DocLens::Manuscript
                && self.jump_lens_to_outline_heading(i)
            {
                return;
            }
            if self.doc.is_chunked() {
                if let Some(offset) = self.doc.heading_offset(i) {
                    if let Some(buffer) = self.shell.active_buffer_mut() {
                        buffer.set_cursor(offset, false);
                    }
                    self.after_doc_selection_change(true);
                    return;
                }
            }
            if self.editor_engaged {
                if let Some(offset) = self.doc.heading_offset(i) {
                    if let Some(buffer) = self.shell.active_buffer_mut() {
                        buffer.set_cursor(offset, false);
                    }
                    self.doc.sync_desired_x(offset);
                }
            }
            if let Some(heading) = self.doc.headings().get(i).cloned() {
                self.shell.set_active_scroll(
                    outline::scroll_target(&heading).min(self.doc.max_scroll(self.editor_area)),
                );
            }
        }
    }

    pub(super) fn on_link_hit(&mut self, hit: backlinks::Hit) {
        match hit {
            backlinks::Hit::Refresh => self.load_backlinks(),
            backlinks::Hit::Toggle(i) => {
                self.backlinks.view.collapsed[i] = !self.backlinks.view.collapsed[i]
            }
            backlinks::Hit::Open(path) => {
                if self.open_link_file_from_ui(&path) {
                    self.state.view = WorkspaceView::Editor;
                    self.invalidate_main();
                    self.sync_state();
                }
            }
            backlinks::Hit::Heading(_) => {}
        }
    }

    pub(super) fn on_ai_workspace_sidebar_click(&mut self, x: f32, y: f32) {
        if self.state.view == WorkspaceView::MochiAi {
            self.ai_focus_surface(ai_surfaces::Surface::Page);
        }
        let Some(hit) = self.ai.workspace_side.hit(x, y) else {
            return;
        };
        match hit {
            ai_workspace::Hit::AgentSourceMenu => {
                let anchor = self
                    .ai
                    .workspace_side
                    .rect_of(&ai_workspace::Hit::AgentSourceMenu)
                    .unwrap_or_else(|| Rect::from_size(x, y, 140.0, 28.0));
                self.open_ai_workspace_agent_source_menu(anchor);
            }
            ai_workspace::Hit::ConfigureExternalPath => {
                self.open_external_agent_log_settings();
            }
            ai_workspace::Hit::View(mode) => {
                self.ai.workspace.view_mode = mode;
                self.ai.workspace.scroll = 0.0;
                self.settings.set("ai.sidebarGrouping", mode.setting());
                if let Some(other) = self.ai_surfaces.inactive.as_mut() {
                    other.workspace.view_mode = mode;
                    other.workspace.scroll = 0.0;
                }
                let _ = self.settings.flush();
                self.invalidate_main();
            }
            ai_workspace::Hit::ToggleGroup(id) => {
                if !self.ai.workspace.collapsed_groups.remove(&id) {
                    self.ai.workspace.collapsed_groups.insert(id);
                }
                self.invalidate_main();
            }
            ai_workspace::Hit::ProjectMenu(project_id) => {
                if !self.ai.workspace.agent_source.is_external() {
                    self.ai_project_menu(project_id.as_deref(), x, y);
                }
            }
            ai_workspace::Hit::Query => {
                self.focus = Focus::AiSessionQuery;
                if let Some(r) = self.ai.workspace_side.query() {
                    self.ai.workspace.query.click(x - r.left - 32.0, false);
                }
            }
            ai_workspace::Hit::SearchMode(mode) => {
                self.ai.workspace.set_search_mode(mode);
                if let Some(other) = self.ai_surfaces.inactive.as_mut() {
                    other.workspace.set_search_mode(mode);
                }
                self.invalidate_main();
            }
            ai_workspace::Hit::OpenDocument(path) => {
                if self.open_file_from_ui(&path) {
                    self.state.view = WorkspaceView::Editor;
                    self.invalidate_main();
                    self.sync_state();
                }
            }
            _ if self.ai.panel.is_streaming() => {}
            ai_workspace::Hit::New => {
                if self.ai.workspace.agent_source.is_external() {
                    self.refresh_external_agent_logs();
                } else {
                    self.ai_new_session();
                    self.focus = Focus::AiInput;
                    self.invalidate_main();
                }
            }
            ai_workspace::Hit::Open(id) => {
                let highlight_query = if matches!(
                    self.ai.workspace.search_mode,
                    ai_workspace::SearchMode::All | ai_workspace::SearchMode::Session
                ) && self.ai.workspace.session_snippets.contains_key(&id)
                {
                    let q = self.ai.workspace.query.text().trim().to_owned();
                    (!q.is_empty()).then_some(q)
                } else {
                    None
                };
                if self.ai.workspace.agent_source.is_external() {
                    self.external_agents.pending_highlight_query =
                        highlight_query.map(|q| (id.clone(), q));
                    self.open_external_agent_session(&id);
                } else {
                    self.ai_open_session_on_surface(ai_surfaces::Surface::Page, &id);
                    if let Some(q) = highlight_query {
                        self.ai.panel.search_open = true;
                        self.ai.panel.search_query.set_text(&q);
                        self.ai_search_changed();
                    }
                }
            }
            ai_workspace::Hit::Delete(id) => {
                if !self.ai.workspace.agent_source.is_external() {
                    self.ai_ask_delete_session(&id);
                }
            }
        }
    }

    pub(super) fn link_source(&self) -> Option<PathBuf> {
        self.shell
            .active()
            .filter(|t| t.buffer().is_some())
            .and_then(|t| t.path())
            .map(Path::to_path_buf)
    }

    pub(super) fn load_backlinks(&mut self) {
        let source = self.link_source();
        if self.backlinks.load(
            source,
            self.shell.workspace().map(|ws| &ws.index),
            self.hwnd_raw,
        ) {
            self.outline.viewport.set_scroll(0);
        }
    }

    pub fn take_backlinks(&mut self) {
        self.backlinks.poll();
    }

    /// 当前面板要展示的数据从磁盘读一遍。换标签、换面板、外部文件变更后调。
    ///
    /// 只刷新当前显示的面板：版本历史需要逐个提交比较树的差异，评论和挂载则要读取伴随文件，
    /// 五个面板每次全刷会让切标签明显变慢。
    pub(super) fn refresh_right_panel(&mut self) {
        self.sync_right_panel_context();
        if !self.state.right_sidebar_visible() {
            return;
        }
        let active = self.right_panel_file_path();
        match self.state.right_panel {
            RightPanel::VersionHistory => {
                let is_history_preview = active
                    .as_ref()
                    .zip(self.panels.version.preview_path.as_ref())
                    .is_some_and(|(active, preview)| active == preview);
                let source = if is_history_preview {
                    self.panels.version.preview_origin.clone().or(active)
                } else {
                    active
                };
                self.load_version_history(source);
            }
            RightPanel::Comments => {
                let s = &mut self.panels.comments;
                if s.source != active {
                    s.pending = None;
                    s.scroll = 0.0;
                }
                s.source = active.clone();
                s.comments = active
                    .as_deref()
                    .map(|p| sidecars::load_comments(&p.to_string_lossy()).comments)
                    .unwrap_or_default();
                if let Some(a) = self.settings.get("comments.author") {
                    s.author = a;
                }
            }
            RightPanel::DocumentMounts => {
                let s = &mut self.panels.mounts;
                s.source = active.clone();
                s.mounts = match (&active, self.shell.workspace()) {
                    (Some(p), Some(ws)) => AiDocumentMountService::new(&ws.root)
                        .mounts_for_document(&p.to_string_lossy()),
                    _ => Vec::new(),
                };
            }
            RightPanel::AgentInbox => {
                self.force_agent_inbox_metadata_probe();
                let _ = self.sync_agent_inbox_state(false);
            }
            _ => {}
        }
    }

    pub(super) fn load_version_history(&mut self, source: Option<PathBuf>) {
        let workspace_scope = self.panels.version.workspace_scope;
        let ws_root = self.shell.workspace().map(|ws| ws.root.clone());
        let git_enabled = app_settings::descriptor("git.versionHistoryEnabled")
            .map(|d| matches!(self.app_settings.read(d), SettingValue::Bool(true)))
            .unwrap_or(true);
        let git_max_file_size_bytes = self
            .shell
            .git()
            .map(|g| g.settings().max_file_size_bytes)
            .unwrap_or(10 * 1024 * 1024);
        let git_error = self
            .shell
            .git()
            .and_then(|g| g.last_error())
            .unwrap_or_default();
        let recovery_settings = self
            .shell
            .recovery()
            .map(|r| r.settings())
            .unwrap_or_default();
        let recovery_enabled = recovery_settings.enabled;
        let recovery_max_file_size_bytes = recovery_settings.max_file_size_bytes;
        let recovery_error = self.shell.recovery_error();

        let s = &mut self.panels.version;
        if s.source != source {
            s.scroll = 0.0;
            s.message.clear();
            s.error.clear();
        }
        let mut deleted: HashSet<String> = source
            .as_deref()
            .and_then(|p| self.settings.get(&deleted_versions_key(p)))
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .map(|v| v.into_iter().collect())
            .unwrap_or_default();
        if let Some(ws) = ws_root.as_deref() {
            if let Some(extra) = self
                .settings
                .get(&deleted_versions_key(ws))
                .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            {
                deleted.extend(extra);
            }
        }
        s.deleted = deleted.clone();
        s.source = source.clone();
        s.git_enabled = git_enabled;
        s.recovery_enabled = recovery_enabled;
        s.git_max_file_size_bytes = git_max_file_size_bytes;
        s.recovery_max_file_size_bytes = recovery_max_file_size_bytes;
        s.generation = s.generation.wrapping_add(1);
        let generation = s.generation;
        s.entries.clear();
        s.loading = false;
        self.panels.version_rx = None;

        if source.is_none() && !workspace_scope {
            return;
        }
        if ws_root.is_none() && source.is_none() {
            return;
        }

        let limit =
            (crate::ui::settings_values::number("git.maxHistoryDepth", 120.0) as usize).max(120);
        let (tx, rx) = channel();
        self.panels.version_rx = Some(rx);
        self.panels.version.loading = true;

        work_pool::interactive()
            .spawn(move || {
                let result = mochi_core::time_machine::load_timeline(
                    ws_root.as_deref(),
                    source.as_deref(),
                    workspace_scope,
                    recovery_settings,
                    git_enabled,
                    &deleted,
                    limit,
                )
                .map_err(|error| error.to_string());
                let _ = tx.send(version::LoadResult {
                    generation,
                    source,
                    workspace_scope,
                    result,
                    recovery_enabled,
                    git_enabled,
                    recovery_error,
                    git_error,
                    recovery_max_file_size_bytes,
                    git_max_file_size_bytes,
                });
            })
            .expect("submit worker task");
    }

    pub fn take_version_history_result(&mut self) {
        let Some(rx) = self.panels.version_rx.as_ref() else {
            return;
        };
        let Ok(result) = rx.try_recv() else {
            return;
        };
        self.panels.version_rx = None;
        if result.generation != self.panels.version.generation
            || result.source != self.panels.version.source
            || result.workspace_scope != self.panels.version.workspace_scope
        {
            return;
        }
        let s = &mut self.panels.version;
        s.loading = false;
        s.recovery_enabled = result.recovery_enabled;
        s.git_enabled = result.git_enabled;
        s.recovery_error = result.recovery_error;
        s.git_error = result.git_error;
        s.recovery_max_file_size_bytes = result.recovery_max_file_size_bytes;
        s.git_max_file_size_bytes = result.git_max_file_size_bytes;
        match result.result {
            Ok(entries) => {
                s.entries = entries;
                if let Some(diff_state) = s.diff_view.as_mut() {
                    if let Some(new_idx) =
                        s.entries.iter().position(|e| e.uid == diff_state.entry_uid)
                    {
                        diff_state.entry_index = new_idx;
                        diff_state.has_previous = s.entries[(new_idx + 1)..].iter().any(|e| {
                            mochi_core::paths::paths_equal(&e.target_path, &diff_state.target_path)
                        });
                    }
                }
            }
            Err(error) => {
                s.error = error;
            }
        }
    }

    pub(super) fn set_right_panel(&mut self, panel: RightPanel) {
        self.sync_right_panel_context();
        let panel = if self.state.right_panel_available(panel) {
            panel
        } else {
            RightPanel::AgendaInspector
        };
        if self.focus == Focus::ScheduleForm && panel != RightPanel::AgendaInspector {
            self.agenda_commit_panel();
            self.agenda_blur();
        }
        if panel == RightPanel::AgendaInspector
            && self.state.view == WorkspaceView::Schedule
            && self.sched.view.write_mode
        {
            self.sched.view.panel_docked = true;
        }
        if panel == RightPanel::Assistant {
            self.ai_focus_surface(ai_surfaces::Surface::Companion);
            self.ai.float = None;
        }
        self.state.right_panel = panel;
        self.outline.viewport.set_scroll(0);
        self.backlinks.view.scroll = 0.0;
        if matches!(self.focus, Focus::VersionMessage | Focus::CommentCompose)
            || (panel != RightPanel::Assistant
                && matches!(
                    self.focus,
                    Focus::AiInput | Focus::AiMessageQuery | Focus::AiSessionQuery
                ))
        {
            self.focus = Focus::Main;
        }
        self.refresh_right_panel();
    }

    pub(super) fn on_right_panel_click(&mut self, x: f32, y: f32) {
        match self.state.right_panel {
            RightPanel::AgendaInspector
                if self.state.view == WorkspaceView::Schedule && self.sched.view.write_mode =>
            {
                self.agenda_panel_sidebar_click(x, y)
            }
            RightPanel::AgendaInspector => self.on_today_schedule_click(x, y),
            RightPanel::Plugin => {
                if self.plugin_view_click(x, y) {
                    return;
                }
                let index = ((y - (self.plugins.right_area().top + 12.0)) / 34.0).floor() as usize;
                if let Some(slot) = self.plugin_right_slots().get(index) {
                    self.plugins.select_right_panel(
                        slot.plugin.manifest.id.clone(),
                        slot.contribution.title.clone(),
                    );
                }
            }
            RightPanel::Annotations => match self.panels.annotation_layout.hit(x, y) {
                Some(pdf_annotations::Hit::Locate(id)) => self.pdf_locate_annotation(&id),
                Some(pdf_annotations::Hit::Delete(id)) => {
                    if let Some(viewer::Content::Pdf(s)) = self.viewer_content_mut() {
                        s.annotations.selected = Some(id);
                    }
                    self.pdf_delete_selected();
                }
                None => {}
            },
            RightPanel::BaseCellEditor => {
                self.on_base_right_cell_editor_click(x, y);
            }
            RightPanel::Assistant => {
                let hwnd = HWND(self.hwnd_raw as *mut _);
                self.on_assistant_click(hwnd, x, y);
            }
            RightPanel::VersionHistory => self.on_version_click(x, y),
            RightPanel::Pomodoro => {
                if !self.has_pomodoro() {
                    return;
                }
                let Some((_, hit)) = self
                    .panels
                    .pomodoro_layout
                    .iter()
                    .copied()
                    .find(|(r, _)| r.contains(x, y))
                else {
                    return;
                };
                match hit {
                    pomodoro::Hit::Toggle => {
                        if self.panels.pomodoro.running {
                            self.panels.pomodoro.pause();
                        } else {
                            self.panels.pomodoro.start();
                        }
                    }
                    pomodoro::Hit::Reset => self.panels.pomodoro.reset(),
                    pomodoro::Hit::SwitchPhase(phase) => self.panels.pomodoro.switch_phase(phase),
                    pomodoro::Hit::SelectPreset(focus, rest) => {
                        self.panels.pomodoro.set_preset(focus, rest);
                    }
                    pomodoro::Hit::AdjustFocus(delta) => self.panels.pomodoro.adjust_focus(delta),
                    pomodoro::Hit::AdjustBreak(delta) => self.panels.pomodoro.adjust_break(delta),
                    pomodoro::Hit::UnbindTask => self.panels.pomodoro.unbind_task(),
                }
                self.desktop_sync_windows();
            }
            RightPanel::Comments => self.on_comments_click(x, y),
            RightPanel::Cards => self.on_cards_sidebar_click(x, y),
            RightPanel::DocumentMounts => {
                let Some(hit) = self.panels.mounts_layout.hit(x, y) else {
                    return;
                };
                match hit {
                    mounts::Hit::Delete(i) => {
                        if let (Some(m), Some(ws)) =
                            (self.panels.mounts.mounts.get(i), self.shell.workspace())
                        {
                            let _ = AiDocumentMountService::new(&ws.root).remove_mount(m.id());
                        }
                        self.refresh_right_panel();
                    }
                    mounts::Hit::Open(i) => {
                        if let Some(m) = self.panels.mounts.mounts.get(i) {
                            let id = m.session_id().to_owned();
                            let message = m.message_id().map(str::to_owned);
                            self.ai_open_session_on_surface(ai_surfaces::Surface::Companion, &id);
                            if self.ai.panel.active.as_ref().is_some_and(|c| c.id == id) {
                                self.state.ai_panel_open = true;
                                self.state.right_panel = RightPanel::Assistant;
                                if let Some(message) = message {
                                    let index = self.ai.panel.active.as_ref().and_then(|c| {
                                        c.messages
                                            .iter()
                                            .filter(|m| {
                                                !m.is_hidden()
                                                    && matches!(m.role(), "user" | "assistant")
                                                    && !m.content().is_empty()
                                            })
                                            .position(|m| m.id() == Some(message.as_str()))
                                    });
                                    if let Some(index) = index {
                                        let chrome = self.build_chrome();
                                        let area = chrome.tree.rect(chrome.right_sidebar_body);
                                        let lay = assistant::layout(&self.ai.panel, area);
                                        if let Some(m) = lay.messages.get(index) {
                                            self.ai.panel.scroll = m.top;
                                            self.ai.panel.stick_to_bottom = false;
                                        }
                                    }
                                }
                            } else {
                                self.show_global_error_in(
                                    crate::ui::notifications::Category::Assistant,
                                    mochi_i18n::text("app.right_panel.mounted_session_missing"),
                                );
                            }
                        }
                    }
                }
            }
            RightPanel::AgentInbox => {
                let Some(hit) = self.panels.inbox_layout.hit(x, y) else {
                    return;
                };
                if self.shell.workspace().is_none() {
                    return;
                }
                match hit {
                    inbox::Hit::Refresh => {}
                    inbox::Hit::Open(group) => self.open_inbox_approval_group(group),
                    inbox::Hit::Approve(group) => self.approve_inbox_approval_group(group),
                    inbox::Hit::Reject(group) => self.reject_inbox_approval_group(group),
                    inbox::Hit::ApproveAll => self.approve_all_document_approvals(),
                    inbox::Hit::RejectAll => self.reject_all_inbox_approvals(),
                }
                self.shell.refresh_tree();
                self.invalidate_agent_inbox_probe();
                self.refresh_right_panel();
                self.sync_right_panel_context();
                self.invalidate_main();
            }
            _ => {}
        }
    }
}

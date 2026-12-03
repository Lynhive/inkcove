//! 桌面卡片协调逻辑：有界 I/O 任务、独立窗口和事务式编辑器。
mod actions;
mod agent;
mod components;
pub(super) mod folder_actions;
mod manager;
mod runtime;
mod sidebar;
#[cfg(test)]
mod tests;
mod utilities;
mod widgets;

use super::*;
use crate::ui::desktop_cards as ui;
use crate::{desktop_tray, desktop_window};
use mochi_core::desktop_cards::{self as model, DesktopConfig, Interaction, Module};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct State {
    folder_watch: Option<model::folder_watch::FolderWatcher>,
    search_seq: u64,
    #[allow(clippy::type_complexity)]
    search_job: Option<Receiver<(u64, u64, String, String, model::PageSnapshot)>>,
    pub(super) previewing_draft: bool,
    file_job: Option<folder_actions::FileJob>,
    organize_plan: Option<(
        String,
        String,
        model::folder::FolderConfig,
        model::folder_operations::OrganizePlan,
    )>,
    target_jobs: Vec<(String, Receiver<bool>)>,
    pub panel: Option<ui::State>,
    agent_reply: Option<std::sync::mpsc::Sender<std::result::Result<serde_json::Value, String>>>,
    editing_base: Option<DesktopConfig>,
    root: Option<PathBuf>,
    config: DesktopConfig,
    topology: String,
    snapshot: model::Snapshot,
    windows: desktop_window::Manager,
    tray: desktop_tray::Tray,
    epoch: u64,
    revision: u64,
    loaded: bool,
    error: Option<String>,
    job: Option<Receiver<runtime::Output>>,
    job_writes: bool,
    close_after_jobs: bool,
    unsaved: bool,
    pending: VecDeque<runtime::Job>,
    last_refresh: Option<Instant>,
    refresh_needed: bool,
    save_at: Option<Instant>,
    pub(super) saving_editor: bool,
    recovery: bool,
    keep_editor_open: bool,
    pub paused: bool,
    pub exit_requested: bool,
    main_window_visibility: Option<bool>,
    pub taskbar_message: u32,
    last_dark: bool,
    widget_second: u64,
    /// 主窗口右侧栏的“卡片”面板：显示中的卡片与它自己的滚动、悬停状态。
    pub(super) sidebar: desktop_window::embedded::Embedded,
    pub(super) sidebar_layout: sidebar::Layout,
    /// 组件库缓存：(工作区, 文件修改时间, 组件)。文件变化时重新读取。
    components: Option<(
        PathBuf,
        Option<std::time::SystemTime>,
        Vec<model::components::Component>,
    )>,
}

impl App {
    pub(super) fn import_desktop_package(
        &mut self,
        package: &mochi_core::transfer::Package,
    ) -> anyhow::Result<()> {
        if let Some(panel) = &mut self.desktop.panel {
            panel.commit_focused_field();
        }
        anyhow::ensure!(
            !self.desktop.panel.as_ref().is_some_and(|panel| panel.dirty)
                && self.desktop.job.is_none()
                && self.desktop.pending.is_empty()
                && !self.desktop.unsaved
                && !self.desktop.saving_editor,
            mochi_i18n::text("app.desktop_cards.import_busy")
        );
        let root = self
            .shell
            .workspace()
            .ok_or_else(|| {
                anyhow::anyhow!(mochi_i18n::text(
                    "app.desktop_cards.manager.workspace_required"
                ))
            })?
            .root
            .clone();
        package.install(&root)?;
        self.desktop.config = DesktopConfig::load(&root)?;
        self.desktop.loaded = true;
        self.desktop.revision += 1;
        if let Some(panel) = &mut self.desktop.panel {
            let embedded = panel.embedded;
            *panel = ui::State::new(&self.desktop.config);
            panel.embedded = embedded;
            self.desktop.editing_base = Some(self.desktop.config.clone());
        }
        self.desktop.snapshot = Default::default();
        self.desktop_sync_windows();
        self.desktop.refresh_needed = true;
        Ok(())
    }
    pub(super) fn desktop_refresh_theme(&self) {
        self.desktop.windows.refresh_theme(self.state.dark);
        self.desktop.tray.refresh_language();
    }

    pub(super) fn desktop_refresh_fonts(&self) {
        self.desktop.windows.refresh_fonts();
    }

    /// Drop snapshots rendered under the previous locale, redraw open cards with
    /// localized placeholders immediately, then rebuild their data in the background.
    pub(super) fn desktop_refresh_language(&mut self) {
        self.desktop.tray.refresh_language();
        self.desktop.windows.refresh_language();
        self.desktop.snapshot = Default::default();
        self.desktop.refresh_needed = true;
        self.desktop_sync_windows();
        self.desktop_refresh();
    }

    pub fn desktop_initialize(&mut self, hwnd: HWND) {
        if desktop_tray::isolated() {
            return;
        }
        // SAFETY: w! 宏生成静态以 NUL 结尾的 UTF-16 字面量，符合注册窗口消息契约。
        self.desktop.taskbar_message = unsafe {
            windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!(
                "TaskbarCreated"
            ))
        };
        if !self.desktop.tray.ensure(hwnd) {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("app.desktop.tray_unavailable"),
            );
        }
        self.desktop.topology = desktop_window::display_topology_key();
        if !crate::window_launch::current().autostart {
            self.sync_login_startup(false);
        }
        self.desktop_timer_state();
    }

    pub fn sync_login_startup(&mut self, manual: bool) {
        if cfg!(debug_assertions) || desktop_tray::isolated() {
            if manual {
                self.show_global_notice_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::text("app.desktop.startup_saved_dev_build"),
                );
            }
            return;
        }
        let enabled = app_settings::descriptor("general.startAtLogin")
            .is_some_and(|d| matches!(self.app_settings.read(d), SettingValue::Bool(true)));
        match platform::autostart::sync(enabled) {
            Ok(platform::autostart::SyncResult::SkippedByWindows) => {
                if manual {
                    self.show_global_notice_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::text("app.desktop.startup_disabled_by_windows"),
                    );
                }
            }
            Ok(_) => {
                if manual {
                    self.set_local_status(mochi_i18n::text(if enabled {
                        "app.desktop.startup_enabled"
                    } else {
                        "app.desktop.startup_disabled"
                    }));
                }
            }
            Err(e) => self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message("app.desktop.startup_failed", &[("error", e.to_string())]),
            ),
        }
    }

    pub(super) fn desktop_workspace_changed(&mut self) {
        if let Some(reply) = self.desktop.agent_reply.take() {
            let _ = reply.send(Err(mochi_i18n::text(
                "app.desktop.workspace_changed_reload",
            )
            .into()));
        }
        self.desktop.epoch = self.desktop.epoch.wrapping_add(1);
        self.desktop.folder_watch = None;
        self.desktop.search_job = None;
        self.desktop.previewing_draft = false;
        self.desktop.organize_plan = None;
        self.desktop.pending.clear();
        self.desktop.root = self.shell.workspace().map(|w| w.root.clone());
        self.desktop.config = DesktopConfig::default();
        self.desktop.topology = desktop_window::display_topology_key();
        self.desktop.snapshot = Default::default();
        self.desktop.panel = None;
        self.desktop.editing_base = None;
        self.desktop.error = None;
        self.desktop.loaded = false;
        self.desktop.save_at = None;
        self.desktop.refresh_needed = false;
        self.desktop.last_refresh = None;
        self.desktop.saving_editor = false;
        self.desktop.recovery = false;
        self.desktop.revision = 0;
        self.desktop.unsaved = false;
        self.desktop_sync_windows();
        if self.has_desktop_cards() {
            if let Some(root) = self.desktop.root.clone() {
                self.desktop_enqueue(runtime::Job::Load(root));
            }
        }
    }

    pub(super) fn desktop_shutdown_for_uninstall(&mut self) {
        if self.desktop.unsaved {
            if let Some(root) = &self.desktop.root {
                let _ = self.desktop.config.save(root);
            }
        }
        self.desktop.folder_watch = None;
        self.desktop.search_job = None;
        self.desktop.pending.clear();
        self.desktop.panel = None;
        self.desktop.editing_base = None;
        self.desktop.config = DesktopConfig::default();
        self.desktop.snapshot = Default::default();
        self.desktop.loaded = false;
        self.desktop.unsaved = false;
        self.desktop.save_at = None;
        self.desktop_sync_windows();
        self.desktop_timer_state();
    }

    pub fn desktop_tick(&mut self) {
        if !self.has_desktop_cards() {
            return;
        }
        if self.desktop.file_job.is_none()
            && self
                .desktop
                .folder_watch
                .as_ref()
                .is_some_and(|w| w.take_changed())
        {
            self.desktop.refresh_needed = true;
        }
        let searched = self.desktop_take_search_results();
        self.desktop_take_file_result();
        self.desktop_take_target_results();
        if self.desktop_manager_active() {
            self.invalidate_main();
        }
        self.desktop_take_results();
        let hwnd = HWND(self.hwnd_raw as *mut _);
        self.desktop.windows.arrange(hwnd);
        if self.desktop.save_at.is_some_and(|at| Instant::now() >= at)
            && self.desktop.loaded
            && !self.desktop.saving_editor
        {
            self.desktop.save_at = None;
            if let Some(root) = self.desktop.root.clone() {
                self.desktop_enqueue(runtime::Job::Save(
                    root,
                    self.desktop.config.clone(),
                    self.desktop.revision,
                    false,
                ));
            }
        }
        let enabled = self.desktop.config.cards.iter().any(|c| c.enabled) && !self.desktop.paused;
        let elapsed = self
            .desktop
            .last_refresh
            .map(|t| t.elapsed())
            .unwrap_or(Duration::from_secs(60));
        if self.desktop.loaded
            && enabled
            && self.desktop.job.is_none()
            && ((self.desktop.refresh_needed && elapsed >= Duration::from_secs(2))
                || elapsed
                    >= Duration::from_secs(
                        if self.desktop.config.cards.iter().any(|c| {
                            c.enabled
                                && c.active_page().is_some_and(|p| {
                                    p.module == Module::Folder && p.folder.auto_organize
                                })
                        }) {
                            5
                        } else {
                            30
                        },
                    ))
        {
            self.desktop_refresh();
        }
        self.desktop_widget_intervals();
        let live_active = enabled
            && ((self.has_pomodoro() && self.panels.pomodoro.running)
                || self.ai.panel.is_streaming());
        let draft_exited = self.desktop.previewing_draft && !self.desktop_manager_active();
        if live_active
            || searched
            || draft_exited
            || self.desktop_update_live()
            || self.desktop.last_dark != self.state.dark
        {
            self.desktop_sync_windows();
        }
        self.desktop_timer_state();
    }

    pub fn desktop_mark_stale(&mut self) {
        self.desktop.refresh_needed = true;
        self.desktop_timer_state();
    }

    fn desktop_refresh(&mut self) {
        if self.desktop.exit_requested
            || !self.desktop.loaded
            || self.desktop.paused
            || !self.desktop.config.cards.iter().any(|c| c.enabled)
        {
            return;
        }
        if let Some(root) = self.desktop.root.clone() {
            self.desktop.refresh_needed = false;
            self.desktop.last_refresh = Some(Instant::now());
            let mut config = self.desktop.config.clone();
            config.cards = self.desktop_runtime_cards(config.cards);
            self.desktop_enqueue(runtime::Job::Snapshot(root, config));
        }
    }

    fn desktop_config_changed(&mut self) {
        self.desktop.revision = self.desktop.revision.wrapping_add(1);
        self.desktop.unsaved = true;
        self.desktop.save_at = Some(Instant::now() + Duration::from_millis(700));
        self.desktop_sync_windows();
        self.desktop_timer_state();
    }

    pub(super) fn merge_unmodified_live_cards(
        cards: &mut [model::Card],
        base: Option<&DesktopConfig>,
        live_cfg: &DesktopConfig,
    ) {
        let Some(base) = base else { return };
        for card in cards {
            if let (Some(before), Some(live)) = (
                base.cards.iter().find(|c| c.id == card.id),
                live_cfg.cards.iter().find(|c| c.id == card.id),
            ) {
                macro_rules! merge {
                    ($($field:ident),*) => {
                        $(if card.$field == before.$field { card.$field = live.$field.clone(); })*
                    };
                }
                merge!(x, y, width, height, enabled, locked, display_positions);
                if card.appearance.capsule == before.appearance.capsule
                    && card.appearance.edge_dock == before.appearance.edge_dock
                {
                    card.appearance.capsule = live.appearance.capsule;
                    card.appearance.edge_dock = live.appearance.edge_dock;
                    card.appearance.pre_capsule_edge_dock = live.appearance.pre_capsule_edge_dock;
                }
                if card.appearance.pinned == before.appearance.pinned {
                    card.appearance.pinned = live.appearance.pinned;
                }
                for page in &mut card.pages {
                    if let (Some(previous), Some(current)) = (
                        before.pages.iter().find(|p| p.id == page.id),
                        live.pages.iter().find(|p| p.id == page.id),
                    ) {
                        if page.item_styles == previous.item_styles {
                            page.item_styles = current.item_styles.clone();
                        }
                        if page.studio == previous.studio {
                            page.studio = current.studio.clone();
                        }
                        if page.presentation.calendar_expanded
                            == previous.presentation.calendar_expanded
                        {
                            page.presentation.calendar_expanded =
                                current.presentation.calendar_expanded;
                        }
                    }
                }
                if card.active_page == before.active_page
                    && card.pages.iter().any(|p| p.id == live.active_page)
                {
                    card.active_page = live.active_page.clone();
                }
            }
        }
    }

    pub(in crate::app) fn desktop_effective_cards(&self) -> Vec<model::Card> {
        if !self.has_desktop_cards() {
            return Vec::new();
        }
        if self.desktop.loaded
            && self.desktop_manager_active()
            && self.desktop.panel.as_ref().is_some_and(|p| p.dirty)
        {
            if let Some(panel) = &self.desktop.panel {
                let mut cards = panel.config.cards.clone();
                Self::merge_unmodified_live_cards(
                    &mut cards,
                    self.desktop.editing_base.as_ref(),
                    &self.desktop.config,
                );
                return self.desktop_runtime_cards(cards);
            }
        }
        self.desktop_runtime_cards(self.desktop.config.cards.clone())
    }

    /// Filter a display copy so disabling a plugin never rewrites saved cards or drafts.
    fn desktop_runtime_cards(&self, mut cards: Vec<model::Card>) -> Vec<model::Card> {
        let has_pomodoro = self.has_pomodoro();
        let has_automations = self.has_automations();
        let available = |module| match module {
            Module::Pomodoro => has_pomodoro,
            Module::Automations => has_automations,
            _ => true,
        };
        for card in &mut cards {
            card.pages.retain(|page| available(page.module));
            for page in &mut card.pages {
                page.studio.nodes.retain(|node| {
                    (has_pomodoro || node.kind != model::studio::Kind::Timer)
                        && Module::from_wire(node.data_module()).is_none_or(available)
                });
            }
            if !card.pages.iter().any(|page| page.id == card.active_page) {
                if let Some(page) = card.pages.first() {
                    card.active_page.clone_from(&page.id);
                }
            }
        }
        cards.retain(|card| !card.pages.is_empty());
        cards
    }

    pub(super) fn desktop_sync_windows(&mut self) {
        self.desktop_update_live();
        self.desktop.previewing_draft = self.desktop.loaded
            && self.desktop_manager_active()
            && self.desktop.panel.as_ref().is_some_and(|p| p.dirty);
        if self.hwnd_raw == 0 || desktop_tray::isolated() {
            return;
        }
        let effective_cards = self.desktop_effective_cards();
        let folders = effective_cards
            .iter()
            .filter(|c| c.enabled && !self.desktop.paused)
            .filter_map(|c| c.active_page())
            .filter(|p| p.module == Module::Folder && !p.folder.path.is_empty())
            .map(|p| p.folder.clone())
            .collect::<Vec<_>>();
        if folders.is_empty() {
            self.desktop.folder_watch = None;
        } else {
            if self.desktop.folder_watch.is_none() {
                self.desktop.folder_watch = model::folder_watch::FolderWatcher::new().ok();
            }
            if let Some(watcher) = &mut self.desktop.folder_watch {
                watcher.set_folders(folders);
            }
        }
        let live = self.desktop_widget_live();
        let mut views = Vec::new();
        if !self.desktop.paused {
            let cards: Vec<model::Card> =
                effective_cards.into_iter().filter(|c| c.enabled).collect();
            for card in &cards {
                if let Some(view) = self.desktop_card_view(card, &live) {
                    views.push(view);
                }
            }
        }
        let errors = self
            .desktop
            .windows
            .sync(HWND(self.hwnd_raw as *mut _), views);
        if let Some(error) = errors.first() {
            self.desktop.error = Some(mochi_i18n::message(
                "app.desktop.window_create_failed",
                &[("error", error.to_string())],
            ));
        }
        self.desktop.last_dark = self.state.dark;
    }

    /// 一张卡片当前分页的绘制数据。桌面窗口和侧栏面板共用，保证两处看到同一份内容。
    pub(in crate::app) fn desktop_card_view(
        &self,
        card: &model::Card,
        live: &desktop_window::widgets::Live,
    ) -> Option<(desktop_window::Spec, desktop_window::View)> {
        let page = card.active_page()?;
        let snap = self
            .desktop
            .snapshot
            .pages
            .get(&model::page_key(&card.id, &page.id));
        let view = desktop_window::View {
            folder_selected: Default::default(),
            workspace: self.desktop.root.clone().unwrap_or_default(),
            tree_rows: vec![],
            tree_loading: vec![],
            item_styles: page.item_styles.clone(),
            tab_scroll: None,
            shortcut_insertion: None,
            widget_offsets: Default::default(),
            chat_offsets: Default::default(),
            widget_rows: page
                .studio
                .nodes
                .iter()
                .filter_map(|n| {
                    self.desktop
                        .snapshot
                        .pages
                        .get(&format!(
                            "{}:node:{}",
                            model::page_key(&card.id, &page.id),
                            n.id
                        ))
                        .map(|snap| {
                            (
                                n.id.clone(),
                                snap.rows
                                    .iter()
                                    .map(|r| desktop_window::Row {
                                        id: r.id.clone(),
                                        title: r.title.clone(),
                                        detail: r.detail.clone(),
                                        checked: r.checked,
                                        meta: r.meta.clone(),
                                    })
                                    .collect(),
                            )
                        })
                })
                .collect(),
            studio: page.studio.clone(),
            live: if matches!(page.module, Module::Ai | Module::Pomodoro | Module::Clock)
                || page.studio.nodes.iter().any(|n| {
                    matches!(
                        n.kind,
                        model::studio::Kind::Clock
                            | model::studio::Kind::Date
                            | model::studio::Kind::Timer
                            | model::studio::Kind::AiChat
                    )
                }) {
                live.clone()
            } else {
                Default::default()
            },
            module: Some(page.module),
            interaction: page.interaction,
            presentation: page.presentation.clone(),
            search_query: page.utility.query.clone(),
            active_input: Default::default(),
            collapsed: Default::default(),
            month_offset: 0,
            page_id: page.id.clone(),
            tabs: card
                .pages
                .iter()
                .map(|p| (p.id.clone(), p.title.clone()))
                .collect(),
            subtitle: snap
                .map(|s| s.subtitle.clone())
                .unwrap_or_else(|| page.module.label().into()),
            rows: snap
                .map(|s| {
                    s.rows
                        .iter()
                        .map(|r| desktop_window::Row {
                            id: r.id.clone(),
                            title: r.title.clone(),
                            detail: r.detail.clone(),
                            meta: r.meta.clone(),
                            checked: if page.interaction == Interaction::Smart
                                && matches!(r.action, Some(model::Action::ToggleTask { .. }))
                            {
                                r.checked
                            } else {
                                None
                            },
                        })
                        .collect()
                })
                .unwrap_or_default(),
            empty: snap
                .map(|s| s.empty_message.clone())
                .unwrap_or_else(|| mochi_i18n::text("app.desktop.reading_page").into()),
            error: self.desktop.error.is_some(),
            pending: false,
        };
        let spec = desktop_window::Spec {
            appearance: card.appearance.clone(),
            id: card.id.clone(),
            title: card.title.clone(),
            x: card.x,
            y: card.y,
            width: card.width,
            height: card.height,
            locked: card.locked,
            dark: self.state.dark,
            embedded: false,
        };
        Some((spec, view))
    }

    /// 计时器状态保存在当前进程中；仅凭磁盘历史无法反映其实时状态。
    fn desktop_update_live(&mut self) -> bool {
        if self.desktop.paused || !self.has_pomodoro() {
            return false;
        }
        let timer = &self.panels.pomodoro;
        let title = if timer.running {
            mochi_i18n::text("app.desktop.pomodoro.focused")
        } else if timer.is_complete() {
            mochi_i18n::text("app.desktop.pomodoro.complete")
        } else if timer.remaining < timer.current_phase_seconds() {
            mochi_i18n::text("app.desktop.pomodoro.paused")
        } else {
            mochi_i18n::text("app.desktop.pomodoro.ready")
        };
        let detail = mochi_i18n::message(
            "app.desktop.pomodoro.detail",
            &[("time", pomodoro::format_duration(timer.remaining_now()))],
        );
        let mut changed = false;
        for card in self.desktop.config.cards.iter().filter(|c| c.enabled) {
            let Some(page) = card
                .active_page()
                .filter(|p| p.module == Module::Pomodoro && p.selected("status"))
            else {
                continue;
            };
            let Some(snapshot) = self
                .desktop
                .snapshot
                .pages
                .get_mut(&model::page_key(&card.id, &page.id))
            else {
                continue;
            };
            if let Some(row) = snapshot.rows.iter_mut().find(|r| r.id == "pomodoro:status") {
                if row.title != title || row.detail != detail {
                    row.title = title.into();
                    row.detail = detail.clone();
                    changed = true;
                }
            }
        }
        changed
    }

    fn desktop_timer_state(&self) {
        if self.hwnd_raw == 0 || desktop_tray::isolated() {
            return;
        }
        let active = !self.desktop.windows.is_empty()
            || self.desktop.search_job.is_some()
            || self.desktop.file_job.is_some()
            || self.desktop.panel.is_some()
            || self.desktop.job.is_some()
            || !self.desktop.pending.is_empty()
            || self.desktop.save_at.is_some();
        // SAFETY: 在 UI 线程上对应用自有窗口句柄设置或销毁定时器，不传入回调函数指针。
        unsafe {
            let hwnd = HWND(self.hwnd_raw as *mut _);
            if active {
                windows::Win32::UI::WindowsAndMessaging::SetTimer(
                    Some(hwnd),
                    desktop_window::TIMER,
                    1000,
                    None,
                );
            } else {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                    Some(hwnd),
                    desktop_window::TIMER,
                );
            }
        }
    }

    pub fn desktop_display_changed(&mut self) {
        let next = desktop_window::display_topology_key();
        let prev = std::mem::replace(&mut self.desktop.topology, next.clone());
        let mut restored_any = false;
        if !next.is_empty() && prev != next {
            for card in &mut self.desktop.config.cards {
                if card.apply_topology(&prev, &next) {
                    restored_any = true;
                }
            }
        }
        if restored_any {
            self.desktop_config_changed();
        } else {
            self.desktop.windows.repair_positions();
            if !prev.is_empty() && prev != next && self.desktop.loaded {
                self.desktop.revision = self.desktop.revision.wrapping_add(1);
                self.desktop.unsaved = true;
                self.desktop.save_at = Some(Instant::now() + Duration::from_millis(700));
                self.desktop_timer_state();
            }
        }
        self.desktop_handle_events();
    }
    pub fn desktop_taskbar_recreated(&mut self) {
        if !desktop_tray::isolated() {
            self.desktop.tray.recover(HWND(self.hwnd_raw as *mut _));
            self.desktop.windows.arrange(HWND(self.hwnd_raw as *mut _));
        }
    }
    pub fn desktop_taskbar_message(&self) -> u32 {
        self.desktop.taskbar_message
    }
    pub fn desktop_tray_ready(&self) -> bool {
        self.desktop.tray.available()
    }
    pub(super) fn desktop_set_tray_blink(&mut self, hwnd: HWND, blank: bool) {
        if !desktop_tray::isolated() && !hwnd.is_invalid() && self.desktop.tray.ensure(hwnd) {
            self.desktop.tray.set_blink_blank(blank);
        }
    }
    pub fn desktop_paused(&self) -> bool {
        self.desktop.paused
    }

    pub fn desktop_close_to_tray(&mut self) -> bool {
        let close_to_tray = app_settings::descriptor("general.closeToTray")
            .is_none_or(|d| matches!(self.app_settings.read(d), SettingValue::Bool(true)));
        if self.desktop.exit_requested || !self.desktop.tray.available() || !close_to_tray {
            return false;
        }
        if !self.commit_title() || !self.commit_table_cell() {
            return true;
        }
        if let Err(e) = self.shell.save_dirty_tabs() {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.desktop.save_before_hide_failed",
                    &[("error", e.to_string())],
                ),
            );
            return true;
        }
        self.sync_document_format_changes();
        self.workflows_persist_draft();
        self.workflows.armed = false;
        self.on_resource_timer(false);
        // 窗口过程在 App 借用结束后执行隐藏，允许同步焦点/捕获消息访问 App。
        self.desktop.main_window_visibility = Some(false);
        // SAFETY: 在 UI 线程上取消应用持有窗口的计时器。
        unsafe {
            let hwnd = HWND(self.hwnd_raw as *mut _);
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                Some(hwnd),
                platform::TIMER_WORKFLOW_EDITOR,
            );
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                Some(hwnd),
                platform::TIMER_RESOURCE,
            );
        }
        true
    }

    pub fn desktop_take_main_window_visibility(&mut self) -> Option<bool> {
        self.desktop.main_window_visibility.take()
    }

    pub fn desktop_flush_before_exit(&mut self) -> bool {
        if self.desktop.job_writes || !self.desktop.pending.is_empty() {
            self.desktop.exit_requested = true;
            self.desktop.close_after_jobs = true;
            self.show_global_notice_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("app.desktop.finish_card_operations_before_exit"),
            );
            return false;
        }
        if !self.desktop.unsaved {
            return true;
        }
        if let Some(root) = &self.desktop.root {
            if let Err(e) = self.desktop.config.save(root) {
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "app.desktop.layout_save_failed",
                        &[("error", e.to_string())],
                    ),
                );
                return false;
            }
        }
        self.desktop.save_at = None;
        self.desktop.unsaved = false;
        true
    }

    pub(super) fn desktop_before_workspace_switch(&mut self) -> bool {
        if self.desktop.job_writes {
            self.show_global_notice_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("app.desktop.layout_saving_before_switch"),
            );
            return false;
        }
        if self.desktop.unsaved {
            if let Some(root) = &self.desktop.root {
                if let Err(e) = self.desktop.config.save(root) {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::message(
                            "app.desktop.layout_not_saved_keep_workspace",
                            &[("error", e.to_string())],
                        ),
                    );
                    return false;
                }
            }
            self.desktop.unsaved = false;
            self.desktop.save_at = None;
        }
        true
    }
}

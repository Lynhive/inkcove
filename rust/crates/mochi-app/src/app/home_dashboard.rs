//! 加载并交互操作首页仪表板，包括当天日记和快捷入口。
use super::*;
use crate::ui::home;

impl App {
    /// 用独立的示例数据绘制一帧首页预览。
    pub(super) fn prepare_home_design_preview(&mut self, folder: &Path) {
        let now = chrono::Local::now();
        let mut analytics = mochi_core::analytics::empty_snapshot(365, now);
        analytics.today.day.net_words = 1248;
        analytics.today.day.words_added = 1248;
        analytics.today.day.notes_edited = 6;
        analytics.today.day.ai_messages = 12;
        analytics.today.day.focus_minutes = 45;
        let recent: Vec<_> = if mochi_i18n::is_english() {
            [
                (
                    "Organize scattered ideas into lasting knowledge",
                    "Knowledge Base / Thinking & Writing",
                ),
                (
                    "GRE Core Vocabulary 7500",
                    "Knowledge Base / English / Lexicon",
                ),
                (
                    "Product Design Notes · Focus on Content",
                    "Projects / Inkcove",
                ),
                (
                    "Rust Study Notes: Ownership & Borrowing",
                    "Knowledge Base / Engineering",
                ),
                ("September Reading List", "Life / Reading"),
            ]
        } else {
            [
                ("把零散的想法，整理成自己的知识", "知识库 / 思考与写作"),
                ("考研英语 7500 词", "知识库 / 英语 / 单词库"),
                ("产品设计周记 · 让工具回归内容", "项目 / Inkcove"),
                ("Rust 学习笔记：所有权与借用", "知识库 / 技术"),
                ("九月阅读清单", "生活 / 阅读"),
            ]
        }
        .into_iter()
        .enumerate()
        .map(|(i, (title, subtitle))| home::DashboardDocument {
            path: folder.join(format!("sample-{i}.md")),
            title: title.into(),
            subtitle: subtitle.into(),
            mtime_ms: now.timestamp_millis() - (i as i64 + 1) * 3_600_000,
            favorite: i == 0,
        })
        .collect();
        self.home.set_dashboard(home::Dashboard {
            favorite_documents: vec![recent[0].clone(), recent[2].clone()],
            recent_documents: recent,
            schedule_items: [
                (
                    "09:30",
                    mochi_i18n::pick("整理阅读笔记", "Organize reading notes"),
                    "done",
                    "normal",
                ),
                (
                    "14:00",
                    mochi_i18n::pick("梳理新版本的首页体验", "Review home dashboard design"),
                    "todo",
                    "high",
                ),
                (
                    "17:30",
                    mochi_i18n::pick("复习今日词汇", "Review daily vocabulary"),
                    "todo",
                    "normal",
                ),
            ]
            .into_iter()
            .enumerate()
            .map(
                |(i, (time, title, status, priority))| home::DashboardScheduleItem {
                    id: i.to_string(),
                    title: title.into(),
                    time_label: time.into(),
                    status: status.into(),
                    priority: priority.into(),
                    kind: "task".into(),
                },
            )
            .collect(),
            inbox_items: vec![home::DashboardInboxItem {
                id: "draft".into(),
                content: mochi_i18n::pick(
                    "试着用自己的话解释一个刚学到的概念。",
                    "Try explaining a newly learned concept in your own words.",
                )
                .into(),
                created_at_ms: now.timestamp_millis() - 1_800_000,
            }],
            libraries: vec![home::DashboardLibrary {
                id: "knowledge".into(),
                name: mochi_i18n::pick("我的知识库", "My Knowledge Base").into(),
                type_name: mochi_i18n::pick("知识库", "Knowledge Base").into(),
            }],
            journal: home::DashboardJournal {
                path: folder.join("journal.md"),
                date: now.format("%Y-%m-%d").to_string(),
                excerpt: mochi_i18n::pick(
                    "给今天留下一点值得记住的东西。",
                    "Write down something worth remembering today.",
                )
                .into(),
                ..Default::default()
            },
            ..Default::default()
        });
        self.home.set_analytics(analytics);
        self.home_dirty = false;
        self.state.view = WorkspaceView::Home;
        self.state.ai_panel_open = false;
        self.focus = Focus::Main;
    }

    pub(super) fn reload_home_dashboard(&mut self) {
        if !self.shell.has_workspace() {
            self.home.set_dashboard(home::Dashboard::default());
            self.home.agenda_stamp = None;
            self.home.agenda_minute = None;
            return;
        }
        self.reload_recent();
        self.reload_favorites();
        let ws = self.shell.workspace().unwrap();
        let document = |doc: &views::recent::Doc| home::DashboardDocument {
            path: doc.path.clone(),
            title: doc.title.clone(),
            subtitle: doc.parent.clone(),
            mtime_ms: doc.mtime_ms,
            favorite: self.shell.is_favorite(&doc.path),
        };
        let mut sessions = if self.has_mochi_ai() {
            AiSessionService::new(&ws.root).load_index().sessions
        } else {
            Vec::new()
        };
        sessions.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        let mut capture = CaptureService::new(&ws.root).list_items("inbox");
        capture.sort_by_key(|b| std::cmp::Reverse(b.created_at.clone()));
        let mut dashboard = home::Dashboard {
            recent_documents: self
                .views
                .recent
                .docs
                .iter()
                .take(5)
                .map(document)
                .collect(),
            favorite_documents: self
                .views
                .favorites
                .docs
                .iter()
                .take(5)
                .map(document)
                .collect(),
            inbox_items: capture
                .into_iter()
                .map(|item| home::DashboardInboxItem {
                    id: item.id,
                    content: item.content,
                    created_at_ms: item.created_at,
                })
                .collect(),
            libraries: ws
                .libraries
                .iter()
                .filter(|lib| lib.kind != navigation::HIDDEN_TYPE_ID)
                .map(|lib| home::DashboardLibrary {
                    id: lib.id.clone(),
                    name: lib.name.clone(),
                    type_name: ws
                        .library_types
                        .iter()
                        .find(|kind| kind.id == lib.kind)
                        .map(|kind| kind.name.clone())
                        .unwrap_or_else(|| mochi_i18n::pick("知识库", "Knowledge Base").into()),
                })
                .collect(),
            ai_sessions: sessions
                .into_iter()
                .take(4)
                .map(|session| home::DashboardSession {
                    id: session.id,
                    title: session.title,
                    updated_at_ms: session.updated_at,
                    message_count: session.message_count.max(0) as usize,
                    pinned: session.pinned,
                })
                .collect(),
            ..Default::default()
        };
        if let Some(analytics) = self.home.analytics() {
            dashboard.graph = home::DashboardGraph {
                local_link_count: analytics.graph.local_link_count,
                nodes: analytics
                    .graph
                    .central_nodes
                    .iter()
                    .map(|node| home::DashboardGraphNode {
                        path: ws.root.join(&node.path),
                        title: node.title.clone(),
                        link_count: node.link_count,
                    })
                    .collect(),
            };
        }
        let today = chrono::Local::now().date_naive();
        if let Some(store) = self.agenda_store() {
            let stamp = store.stamp();
            if let Ok(data) = store.load() {
                use mochi_core::agenda::{planner, query, time as at, EntryStatus, TaskStatus};
                let now = at::now();
                self.home.agenda_stamp = Some(stamp);
                self.home.agenda_minute = Some(now.and_utc().timestamp().div_euclid(60));
                let slots: Vec<query::Slot> = query::day_slots(&data, today, now)
                    .into_iter()
                    .filter(|s| s.status != EntryStatus::Cancelled)
                    .collect();
                let mut items: Vec<home::DashboardScheduleItem> = slots
                    .iter()
                    .map(|s| home::DashboardScheduleItem {
                        id: s.key.clone(),
                        title: s.title.clone(),
                        time_label: if s.all_day {
                            mochi_i18n::pick("全天", "All day").into()
                        } else {
                            at::hm(s.start.time())
                        },
                        status: match s.status {
                            _ if !s.schedule_type.tracks_completion() && s.end <= now => {
                                "time_passed"
                            }
                            _ if !s.schedule_type.tracks_completion() && s.start > now => {
                                "scheduled"
                            }
                            EntryStatus::Done => "done",
                            EntryStatus::Skipped => "cancelled",
                            _ if s.start <= now && now < s.end => "in_progress",
                            _ => "pending",
                        }
                        .into(),
                        kind: if !s.schedule_type.tracks_completion() {
                            mochi_i18n::pick("日常作息", "Routine")
                        } else if s.routine_id.is_some() {
                            mochi_i18n::pick("重复", "Recurring")
                        } else {
                            mochi_i18n::pick("日程", "Event")
                        }
                        .into(),
                        priority: "normal".into(),
                    })
                    .collect();
                let todos = query::day_todos(&data, today, now);
                let ids = todos
                    .overdue
                    .iter()
                    .chain(&todos.due)
                    .chain(&todos.carryover)
                    .chain(&todos.planned)
                    .chain(&todos.doing)
                    .chain(&todos.repeating_overdue)
                    .chain(&todos.available);
                let mut seen: std::collections::HashSet<&str> = slots
                    .iter()
                    .filter(|slot| !matches!(slot.status, EntryStatus::Skipped | EntryStatus::Done))
                    .filter_map(|slot| slot.task_id.as_deref())
                    .collect();
                for task in ids
                    .filter(|id| seen.insert(id.as_str()))
                    .filter_map(|id| data.task(id))
                {
                    let interruption = task.routine_id.as_deref().and_then(|rid| {
                        todos
                            .routine_interruptions
                            .iter()
                            .find(|item| item.routine_id == rid)
                    });
                    let carryover = task
                        .planned_for
                        .as_deref()
                        .and_then(at::parse_date)
                        .is_some_and(|d| d < today);
                    items.push(home::DashboardScheduleItem {
                        id: task.id.clone(),
                        title: task.title.clone(),
                        time_label: if let Some(info) = interruption {
                            mochi_i18n::message(
                                "ui.agenda.experience.todo.habit_interrupted_resume",
                                &[("days", info.missed_days.to_string())],
                            )
                        } else if query::is_overdue(task, now) {
                            mochi_i18n::pick("已逾期", "Overdue").into()
                        } else if carryover {
                            mochi_i18n::text("ui.agenda.experience.todo.planned_carryover").into()
                        } else {
                            mochi_i18n::pick("今天", "Today").into()
                        },
                        status: match task.status {
                            TaskStatus::Done => "done",
                            TaskStatus::Doing => "in_progress",
                            TaskStatus::Failed | TaskStatus::Cancelled => "cancelled",
                            TaskStatus::Todo => "pending",
                        }
                        .into(),
                        kind: "task".into(),
                        priority: task.priority.wire().into(),
                    });
                }
                // 首屏优先呈现正在做和待处理的事；同组保留时间顺序。
                items.sort_by_key(|item| match item.status.as_str() {
                    "in_progress" => 0,
                    "pending" | "todo" | "scheduled" => 1,
                    "done" => 2,
                    _ => 3,
                });
                dashboard.schedule_items = items;
                let spans: Vec<_> = slots
                    .iter()
                    .filter(|s| !s.all_day)
                    .map(|s| (s.start, s.end))
                    .collect();
                dashboard.schedule_conflict_count = query::assign_lanes(&spans)
                    .iter()
                    .filter(|(_, lanes)| *lanes > 1)
                    .count();
                let (busy, capacity) = planner::day_load(&data, today, now);
                let ratio = busy as f32 / capacity.max(1) as f32;
                dashboard.schedule_risk = if ratio > 0.85 {
                    "high"
                } else if ratio > 0.6 {
                    "medium"
                } else {
                    "low"
                }
                .to_owned();
            }
        }
        if let Some(path) = self.today_journal_path() {
            let content = std::fs::read_to_string(&path).unwrap_or_default();
            dashboard.journal = home::DashboardJournal {
                exists: path.is_file(),
                path,
                date: today.to_string(),
                words: mochi_core::word_count::count_words(&content),
                excerpt: mochi_core::text_util::truncate_chars(
                    &content
                        .lines()
                        .filter(|line| !line.trim().is_empty() && !line.starts_with("# "))
                        .collect::<Vec<_>>()
                        .join(" "),
                    140,
                )
                .to_owned(),
            };
        }
        self.home.set_dashboard(dashboard);
    }

    /// 绘制只检查日期；15 秒日程计时器额外检查版本及分钟变化。
    pub(super) fn refresh_home_snapshot(&mut self, check_agenda: bool) {
        if self.state.view != WorkspaceView::Home || !self.shell.has_workspace() {
            return;
        }
        let now = mochi_core::agenda::time::now();
        let day_changed = self.home.dashboard().journal.date != now.date().to_string();
        if !day_changed && !check_agenda {
            return;
        }
        let changed = day_changed
            || self.home.agenda_minute != Some(now.and_utc().timestamp().div_euclid(60))
            || self
                .agenda_store()
                .is_some_and(|store| self.home.agenda_stamp != Some(store.stamp()));
        if changed {
            self.reload_home_dashboard();
        }
        if day_changed {
            self.home_dirty = true;
        }
    }

    pub(super) fn on_home_click(&mut self, x: f32, y: f32) {
        let Some(action) = self.home.hit(self.editor_area, x, y) else {
            self.home.clear_keyboard_focus();
            return;
        };
        self.home.clear_keyboard_focus();
        self.run_home_action(action);
    }

    pub(super) fn run_home_action(&mut self, action: home::Action) {
        use home::Action;
        self.focus = Focus::Main;
        match action {
            Action::OpenLibraries => self.open_knowledge(),
            Action::NewNote => {
                self.open_knowledge();
                self.run_command_action(CommandAction::NewFile);
            }
            Action::NewJournal | Action::OpenJournal => self.open_today_journal(),
            Action::ImportFile => {
                self.open_knowledge();
                self.run_menu_action(MenuAction::ImportFiles(PathBuf::new()));
            }
            Action::OpenAi => {
                if !self.has_mochi_ai() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::MochiAi);
                    return;
                }
                self.ai_focus_surface(ai_surfaces::Surface::Page);
                self.state.view = WorkspaceView::MochiAi;
                self.focus = Focus::AiInput;
            }
            Action::Capture => self.show_capture(),
            Action::OpenRecentView => {
                self.state.view = WorkspaceView::Recent;
                self.reload_recent();
            }
            Action::OpenFavoritesView => self.open_favorites(),
            Action::OpenInbox => {
                self.state.view = WorkspaceView::Inbox;
                self.reload_inbox();
            }
            Action::OpenSchedule => {
                if !self.has_agenda() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::Agenda);
                    return;
                }
                self.state.view = WorkspaceView::Schedule;
                self.reload_schedule();
                self.sched.view.query.clear();
                self.sched.view.week = false;
                self.sched.view.set_view(crate::ui::agenda::View::Day);
                self.sched.view.goto_today();
            }
            Action::OpenPomodoro => {
                self.run_command_action(CommandAction::GoPomodoro);
            }
            Action::OpenScheduleItem(id) => {
                if !self.has_agenda() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::Agenda);
                    return;
                }
                self.state.view = WorkspaceView::Schedule;
                self.reload_schedule();
                self.sched.view.query.clear();
                self.sched.view.week = false;
                self.sched.view.set_view(crate::ui::agenda::View::Day);
                self.sched.view.goto_today();
                self.agenda_open_in_place(&id);
            }
            Action::ToggleScheduleItem(id) => {
                if !self.has_agenda() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::Agenda);
                    return;
                }
                self.toggle_home_schedule_item(&id);
            }
            Action::OpenDailyNote(raw_date) => {
                if let Some(date) = mochi_core::agenda::time::parse_date(&raw_date) {
                    self.open_daily_note(date);
                }
            }
            Action::OpenRecent(i) | Action::OpenFavorite(i) | Action::OpenGraphNode(i) => {
                let dashboard = self.home.dashboard();
                let path = match action {
                    Action::OpenRecent(_) => {
                        dashboard.recent_documents.get(i).map(|d| d.path.clone())
                    }
                    Action::OpenFavorite(_) => {
                        dashboard.favorite_documents.get(i).map(|d| d.path.clone())
                    }
                    _ => dashboard.graph.nodes.get(i).map(|d| d.path.clone()),
                };
                if let Some(path) = path {
                    self.open_dashboard_document(&path);
                }
            }
            Action::OpenIsolatedGraph => self.open_workspace_graph(true),
            Action::OpenLibrary(index) => {
                let id = self
                    .home
                    .dashboard()
                    .libraries
                    .get(index)
                    .map(|lib| lib.id.clone());
                if let Some(index) = id.and_then(|id| {
                    self.shell
                        .workspace()?
                        .libraries
                        .iter()
                        .position(|lib| lib.id == id)
                }) {
                    self.shell.select_library(index);
                    self.state.view = WorkspaceView::Editor;
                    self.invalidate_main();
                }
            }
            Action::OpenAiSession(id) => {
                if !self.has_mochi_ai() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::MochiAi);
                    return;
                }
                self.ai_focus_surface(ai_surfaces::Surface::Page);
                self.ai_open_session(&id);
                self.ai_show_current_surface();
                self.focus = Focus::AiInput;
            }
            Action::OpenTemplates => self.open_auxiliary_page(WorkspaceView::Templates),
            Action::OpenMarketplace => self.open_marketplace(),
            Action::OpenAutomations => self.workflows_open(),
            Action::OpenDesktopCards => self.open_desktop_manager(),
        }
        self.sync_state();
    }

    pub(super) fn toggle_home_schedule_item(&mut self, key: &str) {
        use mochi_core::agenda::{query, time as at, EntryStatus, Kind, TaskStatus};
        if key.trim().is_empty() {
            return;
        }
        let changed = self
            .agenda_mutate(None, |ed| {
                if Kind::of_id(key) == Some(Kind::Task) {
                    if let Some(task) = ed.data.task(key) {
                        if task.status.is_open() {
                            ed.complete_task(key)?;
                        } else {
                            ed.set_task_status(key, TaskStatus::Todo)?;
                        }
                    }
                    return Ok(());
                }
                let now = at::now();
                if let Some(slot) = query::slot_by_key(ed.data, key, now) {
                    if !slot.schedule_type.tracks_completion() {
                        return Ok(());
                    }
                    let next = if slot.status == EntryStatus::Done {
                        EntryStatus::Planned
                    } else {
                        EntryStatus::Done
                    };
                    ed.confirm(key, next)?;
                } else if let Some(entry) = ed.data.entry(key) {
                    if !entry.schedule_type.tracks_completion() {
                        return Ok(());
                    }
                    let next = if entry.status == EntryStatus::Done {
                        EntryStatus::Planned
                    } else {
                        EntryStatus::Done
                    };
                    ed.set_entry_status(key, next, None)?;
                }
                Ok(())
            })
            .is_some();
        if changed {
            self.home_dirty = true;
            self.home.invalidate_layout();
            self.reload_home_dashboard();
            self.desktop_sync_windows();
            self.invalidate_main();
        }
    }

    pub(super) fn daily_note_path(&self, date: chrono::NaiveDate) -> Option<PathBuf> {
        let root = &self.shell.workspace()?.root;
        Some(
            mochi_core::capture::triage::resolve_daily_note_path_with_extension(
                root,
                date,
                self.app_settings.default_document_extension(),
            ),
        )
    }

    pub(super) fn today_journal_path(&self) -> Option<PathBuf> {
        self.daily_note_path(chrono::Local::now().date_naive())
    }

    pub(super) fn open_daily_note(&mut self, date: chrono::NaiveDate) {
        let Some((ws_root, path)) = self
            .shell
            .workspace()
            .map(|ws| ws.root.clone())
            .zip(self.daily_note_path(date))
        else {
            return;
        };
        let result = (|| -> anyhow::Result<()> {
            use std::io::Write;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    let rendered = mochi_core::templates::TemplateService::new(&ws_root)
                        .render_daily_note(date);
                    file.write_all(rendered.as_bytes())?;
                    if let Some(ws) = self.shell.workspace() {
                        let _ = ws.index.index_single_file(&path);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.shell.refresh_tree();
                self.home_dirty = true;
                self.open_dashboard_document(&path);
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.home.open_daily_note_failed",
                    &[
                        ("date", date.format("%Y-%m-%d").to_string()),
                        ("error", error.to_string()),
                    ],
                ),
            ),
        }
    }

    pub(super) fn open_today_journal(&mut self) {
        self.open_daily_note(chrono::Local::now().date_naive());
    }
}

#[cfg(test)]
mod design_tests {
    use super::*;

    fn isolated_app() -> (App, crate::test_support::SettingsFixture) {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let fixture = crate::test_support::SettingsFixture::new();
        let settings = fixture.service();
        let root = settings.file_path().parent().unwrap().to_path_buf();
        std::fs::create_dir_all(root.join(".mochi")).unwrap();
        let mut app = App::with_settings(settings).unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        (app, fixture)
    }

    #[test]
    fn home_schedule_deduplicates_tasks_opens_details_and_refreshes_stale_data() {
        use mochi_core::agenda::{time as at, EntryDraft, EntryStatus, Source, TaskDraft};
        let (mut app, _fixture) = isolated_app();
        let today = at::today();
        let store = app.agenda_store().unwrap();
        let ((task, slot, completed), _) = store
            .mutate(Source::User, |ed| {
                let task = ed.create_task(TaskDraft {
                    title: "今日有安排的待办".into(),
                    due: Some(at::date_key(today)),
                    ..Default::default()
                })?;
                let start = format!("{}T14:00", at::date_key(today));
                let end = format!("{}T15:00", at::date_key(today));
                let slot = ed.schedule_task(&task, &start, &end)?;
                let completed = ed.create_entry(EntryDraft {
                    title: "已经完成的晨间安排".into(),
                    start: format!("{}T08:00", at::date_key(today)),
                    end: format!("{}T09:00", at::date_key(today)),
                    ..Default::default()
                })?;
                ed.set_entry_status(&completed, EntryStatus::Done, None)?;
                Ok((task, slot, completed))
            })
            .unwrap();
        app.state.view = WorkspaceView::Home;
        app.reload_home_dashboard();
        let items = &app.home.dashboard().schedule_items;
        assert_eq!(items.len(), 2, "已排日程的到期待办不应重复展示");
        assert_eq!(items[0].id, slot);
        assert_eq!(items[1].id, completed);
        assert!(items.iter().all(|item| item.id != task));

        // 完成一个时段不会自动完成关联待办，仍待处理的任务必须保留。
        store
            .mutate(Source::User, |ed| {
                ed.set_entry_status(&slot, EntryStatus::Done, None)
            })
            .unwrap();
        app.reload_home_dashboard();
        let items = &app.home.dashboard().schedule_items;
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].id, task);
        assert_eq!(items[0].status, "pending");

        app.run_home_action(home::Action::OpenScheduleItem(slot.clone()));
        assert_eq!(app.state.view, WorkspaceView::Schedule);
        assert_eq!(app.sched.view.view, crate::ui::agenda::View::Day);
        assert_eq!(
            app.sched.view.panel.as_ref().unwrap().record_id(),
            Some(slot.as_str())
        );
        app.run_home_action(home::Action::OpenLibraries);
        assert_eq!(app.state.view, WorkspaceView::Editor);
        assert!(app.state.sidebar_visible);

        store
            .mutate(Source::User, |ed| {
                ed.create_task(TaskDraft {
                    title: "外部新建的今日待办".into(),
                    planned_for: Some(at::date_key(today)),
                    ..Default::default()
                })
            })
            .unwrap();
        app.state.view = WorkspaceView::Home;
        app.refresh_home_snapshot(true);
        assert!(app
            .home
            .dashboard()
            .schedule_items
            .iter()
            .any(|item| item.title == "外部新建的今日待办"));
        let mut stale = app.home.dashboard().clone();
        stale.journal.date = at::date_key(at::add_days(today, -1));
        app.home.set_dashboard(stale);
        app.home_dirty = false;
        app.refresh_home_snapshot(false);
        assert_eq!(app.home.dashboard().journal.date, at::date_key(today));
        assert!(app.home_dirty, "跨日需要重新统计今天的数据");
        drop(app);
    }

    #[test]
    fn home_shortcuts_and_pointer_route_to_the_existing_controller_actions() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.prepare_home_design_preview(&root);
            app.editor_area = Rect::from_size(0.0, 0.0, 1200.0, 740.0);
            let page = home::layout_with_dashboard(
                app.home.analytics(),
                app.home.dashboard(),
                app.editor_area,
            );
            let first = page.next_action(None, false).unwrap();
            let rect = page.action_rect(first).unwrap();
            assert_eq!(
                app.cursor_for(rect.left + 8.0, rect.top + 8.0),
                Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND)
            );
            assert!(app.on_mouse_move(rect.left + 8.0, rect.top + 8.0));
            assert!(app.on_edit_key(0x09, false, false));
            assert_eq!(app.home.focused_action(), Some(home::Action::NewNote));
            assert!(app.on_edit_key(0x09, false, false));
            assert_eq!(
                app.home.focused_action(),
                page.action(page.next_action(Some(first), false).unwrap())
            );
            assert!(app.on_edit_key(0x09, true, false));
            assert_eq!(app.home.focused_action(), Some(home::Action::NewNote));
            assert!(app.on_edit_key(0x1B, false, false));
            assert!(app.home.focused_action().is_none());
            for _ in 0..24 {
                app.on_edit_key(0x09, false, false);
                if app.home.focused_action() == Some(home::Action::OpenAi) {
                    break;
                }
            }
            assert_eq!(app.home.focused_action(), Some(home::Action::OpenAi));
            assert!(app.on_edit_key(0x0D, false, false));
            assert_eq!(app.state.view, WorkspaceView::MochiAi);
            assert_eq!(app.focus, Focus::AiInput);
        }
    }

    #[test]
    fn home_inline_schedule_toggle_and_daily_note_template_creation() {
        use mochi_core::agenda::{time as at, Source, TaskDraft, TaskStatus};
        let (mut app, _fixture) = isolated_app();
        let today = at::today();
        let store = app.agenda_store().unwrap();
        let (task_id, _) = store
            .mutate(Source::User, |ed| {
                ed.create_task(TaskDraft {
                    title: "首页原位勾选待办".into(),
                    due: Some(at::date_key(today)),
                    ..Default::default()
                })
            })
            .unwrap();

        app.state.view = WorkspaceView::Home;
        app.reload_home_dashboard();
        app.run_home_action(home::Action::ToggleScheduleItem(task_id.clone()));
        assert_eq!(app.state.view, WorkspaceView::Home, "原位打勾不离开首页");
        assert_eq!(
            store.load().unwrap().task(&task_id).unwrap().status,
            TaskStatus::Done
        );

        // 再次点击可撤销完成。
        app.run_home_action(home::Action::ToggleScheduleItem(task_id.clone()));
        assert_eq!(app.state.view, WorkspaceView::Home);
        assert_eq!(
            store.load().unwrap().task(&task_id).unwrap().status,
            TaskStatus::Todo
        );

        // 热力图/日历点击穿透打开指定日期的 日记/YYYY-MM-DD.md 并自动渲染日记模板。
        app.run_home_action(home::Action::OpenDailyNote("2026-10-18".into()));
        let expected_date = chrono::NaiveDate::from_ymd_opt(2026, 10, 18).unwrap();
        let note_path = app.daily_note_path(expected_date).unwrap();
        assert!(note_path.ends_with(std::path::Path::new("日记").join("2026-10-18.md")));
        assert!(note_path.is_file());
        assert_eq!(app.state.view, WorkspaceView::Editor);
        assert_eq!(app.active_file_path().as_deref(), Some(note_path.as_path()));
        let content = std::fs::read_to_string(&note_path).unwrap();
        assert!(content.contains("2026-10-18"));
    }
}

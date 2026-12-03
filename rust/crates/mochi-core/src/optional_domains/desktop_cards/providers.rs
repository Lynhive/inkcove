//! 桌面卡片的有界只读数据提供器。

use super::{page_key, validate_relative_path, Action, Module, Page, PageSnapshot, Row, Snapshot};
use crate::agenda::{query, time as agenda_time, AgendaData, AgendaStore};
use crate::ai::session::AiSessionIndex;
use crate::capture::{CaptureFile, CaptureItem};
use crate::domain::Library;
use chrono::Local;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy)]
pub struct SnapshotLimits {
    pub max_cards: usize,
    pub max_rows: usize,
    pub max_read_bytes: usize,
    pub max_dir_entries: usize,
}

impl Default for SnapshotLimits {
    fn default() -> Self {
        Self {
            max_cards: super::MAX_CARDS,
            max_rows: usize::MAX,
            max_read_bytes: 16 * 1024 * 1024,
            max_dir_entries: usize::MAX,
        }
    }
}

pub struct SnapshotBuilder {
    workspace: PathBuf,
    limits: SnapshotLimits,
    read_state: Mutex<ReadState>,
}

#[derive(Default)]
struct ReadState {
    bytes: usize,
    dir_entries: usize,
    folder_entries: usize,
    remaining_folder_pages: usize,
    cache: HashMap<PathBuf, Option<Vec<u8>>>,
    errors: Vec<String>,
}

impl SnapshotBuilder {
    pub fn new(workspace: impl AsRef<Path>) -> Self {
        Self {
            workspace: workspace.as_ref().to_path_buf(),
            limits: SnapshotLimits::default(),
            read_state: Mutex::new(ReadState::default()),
        }
    }

    pub fn with_limits(workspace: impl AsRef<Path>, limits: SnapshotLimits) -> Self {
        Self {
            workspace: workspace.as_ref().to_path_buf(),
            limits,
            read_state: Mutex::new(ReadState::default()),
        }
    }

    pub fn build(&self, config: &super::DesktopConfig) -> anyhow::Result<Snapshot> {
        if let Ok(mut state) = self.read_state.lock() {
            state.bytes = 0;
            state.dir_entries = 0;
            state.folder_entries = 0;
            state.remaining_folder_pages = 0;
            state.cache.clear();
            state.errors.clear();
        }
        let mut snapshot = Snapshot {
            generated_at: crate::jstime::now(),
            pages: std::collections::BTreeMap::new(),
        };
        config.validate()?;
        let enabled_cards = config
            .cards
            .iter()
            .filter(|card| card.enabled || card.appearance.sidebar)
            .take(self.limits.max_cards.min(super::MAX_CARDS));
        let folder_pages = enabled_cards
            .clone()
            .filter_map(|card| card.active_page())
            .filter(|page| page.module == Module::Folder && !page.folder.path.is_empty())
            .count();
        if let Ok(mut state) = self.read_state.lock() {
            state.remaining_folder_pages = folder_pages;
        }
        for card in enabled_cards {
            let Some(page) = card.active_page() else {
                continue;
            };
            let data = self.build_page(page);
            snapshot.pages.insert(page_key(&card.id, &page.id), data);
            for node in &page.studio.nodes {
                if node.kind == super::studio::Kind::Data {
                    if let Some(source) = super::binding_page(node) {
                        let data = self.build_page(&source);
                        snapshot.pages.insert(
                            format!("{}:node:{}", page_key(&card.id, &page.id), node.id),
                            data,
                        );
                    }
                }
            }
        }
        Ok(snapshot)
    }

    fn build_page(&self, page: &Page) -> PageSnapshot {
        if page.module == Module::Folder {
            return self.folder_snapshot(page);
        }
        if page.options.is_empty() {
            let mut snapshot = PageSnapshot::empty(page);
            snapshot.empty_message = mochi_i18n::text("desktop.provider.none_selected").into();
            return snapshot;
        }
        if matches!(page.module, Module::Automations | Module::Pomodoro) {
            let Some((read_limit, entry_limit)) = self.source_limits(page) else {
                let mut snapshot = PageSnapshot::empty(page);
                snapshot.empty_message = mochi_i18n::text("desktop.provider.read_budget").into();
                return snapshot;
            };
            let mut snapshot = match super::extra_provider::extra_snapshot(
                &self.workspace,
                page,
                read_limit,
                entry_limit,
            ) {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    let mut snapshot = PageSnapshot::empty(page);
                    snapshot.empty_message = mochi_i18n::message(
                        "desktop.provider.read_failed",
                        &[("error", (error).to_string())],
                    );
                    snapshot
                }
            };
            snapshot.rows.truncate(if page.limit == 0 {
                self.limits.max_rows
            } else {
                page.limit.min(self.limits.max_rows)
            });
            if snapshot.rows.is_empty() && snapshot.empty_message.is_empty() {
                snapshot.empty_message = mochi_i18n::message(
                    "desktop.provider.page_empty",
                    &[("arg1", (page.title).to_string())],
                );
            }
            return snapshot;
        }
        if page.source.is_some()
            && !matches!(
                page.module,
                Module::Knowledge | Module::Base | Module::Canvas | Module::Exam | Module::Document
            )
        {
            let Some((source_read_limit, source_entry_limit)) = self.source_limits(page) else {
                let mut snapshot = PageSnapshot::empty(page);
                snapshot.empty_message = mochi_i18n::text("desktop.provider.read_budget").into();
                return snapshot;
            };
            let mut snapshot = match super::source_provider::source_snapshot(
                &self.workspace,
                page,
                source_read_limit,
                source_entry_limit,
            ) {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    let mut snapshot = PageSnapshot::empty(page);
                    snapshot.empty_message = mochi_i18n::message(
                        "desktop.provider.read_failed",
                        &[("error", (error).to_string())],
                    );
                    snapshot
                }
            };
            snapshot.rows.truncate(if page.limit == 0 {
                self.limits.max_rows
            } else {
                page.limit.min(self.limits.max_rows)
            });
            if snapshot.rows.is_empty() && snapshot.empty_message.is_empty() {
                snapshot.empty_message = mochi_i18n::message(
                    "desktop.provider.page_empty",
                    &[("arg1", (page.title).to_string())],
                );
            }
            return snapshot;
        }
        let mut snapshot = PageSnapshot::empty(page);
        let error_start = self
            .read_state
            .lock()
            .map(|state| state.errors.len())
            .unwrap_or(0);
        let mut rows = self.module_rows(page);
        self.decorate_rows(page, &mut rows);
        rows.truncate(if page.limit == 0 {
            self.limits.max_rows
        } else {
            page.limit.min(self.limits.max_rows)
        });
        snapshot.rows = rows;
        let errors = self
            .read_state
            .lock()
            .map(|state| {
                state
                    .errors
                    .iter()
                    .skip(error_start)
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !errors.is_empty() {
            if snapshot.rows.is_empty() {
                snapshot.empty_message = mochi_i18n::message(
                    "desktop.provider.errors",
                    &[("arg1", (errors.join("；")).to_string())],
                );
            } else {
                snapshot.subtitle = mochi_i18n::message(
                    "desktop.provider.partial",
                    &[("arg1", (snapshot.subtitle).to_string())],
                );
            }
        }
        if snapshot.rows.is_empty() && errors.is_empty() {
            snapshot.empty_message = mochi_i18n::message(
                "desktop.provider.page_empty",
                &[("arg1", (page.title).to_string())],
            );
        }
        snapshot
    }

    fn folder_snapshot(&self, page: &Page) -> PageSnapshot {
        let reserved = self.reserve_folder_entries(page);
        let result = super::folder::snapshot_with_scan(
            page,
            reserved,
            self.limits.max_rows.min(super::folder::MAX_FOLDER_ROWS),
        );
        let (snapshot, consumed) = match result {
            Ok(result) => (result.snapshot, result.entries_scanned),
            Err(error) => {
                let mut snapshot = PageSnapshot::empty(page);
                snapshot.subtitle = if page.folder.path.is_empty() {
                    mochi_i18n::text("desktop.provider.no_folder").into()
                } else {
                    mochi_i18n::message(
                        "desktop.provider.folder",
                        &[("arg1", (page.folder.path).to_string())],
                    )
                };
                snapshot.subtitle = mochi_i18n::message(
                    "desktop.provider.failed_subtitle",
                    &[
                        ("error", (error).to_string()),
                        ("arg1", (snapshot.subtitle).to_string()),
                    ],
                );
                snapshot.empty_message = mochi_i18n::message(
                    "desktop.provider.read_failed",
                    &[("error", (error).to_string())],
                );
                (snapshot, 0)
            }
        };
        self.release_folder_reservation(reserved, consumed);
        snapshot
    }

    /// Folder pages share the ordinary directory-entry budget and a hard 4096-entry
    /// budget across the whole refresh, so duplicating pages cannot repeat an unbounded scan.
    fn reserve_folder_entries(&self, page: &Page) -> usize {
        if page.folder.path.is_empty() {
            return 0;
        }
        let Ok(mut state) = self.read_state.lock() else {
            return 0;
        };
        let folder_remaining =
            super::folder::MAX_FOLDER_ENTRIES.saturating_sub(state.folder_entries);
        let shared_remaining = self
            .limits
            .max_dir_entries
            .saturating_sub(state.dir_entries);
        let remaining_pages = state.remaining_folder_pages.max(1);
        state.remaining_folder_pages = state.remaining_folder_pages.saturating_sub(1);
        let fair_share = folder_remaining
            .min(shared_remaining)
            .div_ceil(remaining_pages);
        let reserved = fair_share.min(super::folder::MAX_FOLDER_ENTRIES);
        state.folder_entries = state.folder_entries.saturating_add(reserved);
        state.dir_entries = state.dir_entries.saturating_add(reserved);
        reserved
    }

    fn release_folder_reservation(&self, reserved: usize, consumed: usize) {
        let unused = reserved.saturating_sub(consumed.min(reserved));
        if let Ok(mut state) = self.read_state.lock() {
            state.folder_entries = state.folder_entries.saturating_sub(unused);
            state.dir_entries = state.dir_entries.saturating_sub(unused);
        }
    }

    /// 调来源提供方之前，先按最坏情况预留来源开销。
    /// 来源页刻意用自己的解析器；正因为在这里预留，多张指向大型
    /// 文档/资料库的卡片才不会让一次刷新突破共享的字节/目录预算。
    fn source_limits(&self, page: &Page) -> Option<(usize, usize)> {
        let total_bytes = self
            .limits
            .max_read_bytes
            .saturating_mul(super::MAX_CARDS)
            .min(192 * 1024 * 1024);
        let total_dirs = self
            .limits
            .max_dir_entries
            .min(32)
            .saturating_mul(32 * super::MAX_CARDS)
            .min(12288);
        let needs_directory_budget = matches!(page.module, Module::Knowledge | Module::Exam);
        let requested_read = if page.module == Module::Knowledge {
            1
        } else {
            self.limits.max_read_bytes
        };
        let requested_entries = if needs_directory_budget {
            self.limits.max_dir_entries.min(32)
        } else {
            self.limits.max_dir_entries
        };
        let (read_limit, entry_limit) = if let Ok(state) = self.read_state.lock() {
            let remaining_bytes = total_bytes.saturating_sub(state.bytes);
            let read_limit = requested_read.min(remaining_bytes);
            if read_limit == 0 {
                return None;
            }
            if needs_directory_budget {
                let remaining_dirs = total_dirs.saturating_sub(state.dir_entries);
                let entry_limit = requested_entries.min(remaining_dirs / 32);
                if entry_limit == 0 {
                    return None;
                }
                (read_limit, entry_limit)
            } else {
                (read_limit, requested_entries)
            }
        } else {
            return None;
        };
        let reserved_dirs = if needs_directory_budget {
            entry_limit.saturating_mul(32)
        } else {
            0
        };
        if let Ok(mut state) = self.read_state.lock() {
            // 规划锁释放后再复查一次。现在并没有并发构建其他页面，
            // 但这一步会维护好不变量，避免以后其他工作线程复用 builder 时出错。
            if state.bytes.saturating_add(read_limit) > total_bytes
                || state.dir_entries.saturating_add(reserved_dirs) > total_dirs
            {
                return None;
            }
            state.bytes = state.bytes.saturating_add(read_limit);
            state.dir_entries = state.dir_entries.saturating_add(reserved_dirs);
            Some((read_limit, entry_limit))
        } else {
            None
        }
    }

    fn module_rows(&self, page: &Page) -> Vec<Row> {
        match page.module {
            Module::Home => self.home_rows(page),
            Module::Schedule => self.schedule_rows(page),
            Module::Inbox => self.inbox_rows(page),
            Module::QuickNote => self.quick_note_rows(page),
            Module::Recent => self.recent_rows(page),
            Module::Favorites => self.favorite_rows(page),
            Module::Knowledge => self.knowledge_rows(page),
            // 按配置的来源列出文档。未指定来源时，扫描已登记的资料库和工作区根目录。
            Module::Document => self.collection_rows(page),
            Module::Base => self.collection_rows(page),
            Module::Canvas => self.collection_rows(page),
            Module::QuickNav => self.quick_nav_rows(page),
            Module::Folder | Module::Search => Vec::new(),
            // 考试模块列出来源中的 .exam 文件；AI 和模板读取各自的工作区数据。
            Module::Exam => self.collection_rows(page),
            Module::Ai => self.ai_rows(page),
            Module::Templates => self.template_rows(page),
            Module::Automations | Module::Pomodoro => Vec::new(),
            Module::AgentConfig => self.agent_rows(page),
            Module::Custom | Module::Clock | Module::Shortcuts => Vec::new(),
        }
    }

    fn home_rows(&self, page: &Page) -> Vec<Row> {
        Module::Home
            .options()
            .into_iter()
            .filter(|entry| page.selected(&entry.key))
            .map(|entry| Row {
                id: format!("entry:{}", entry.key),
                title: entry.label,
                detail: String::new(),
                action: Some(Action::OpenModule(entry.key.clone())),
                checked: None,
                meta: super::RowMeta {
                    icon: entry.key,
                    ..Default::default()
                },
            })
            .collect()
    }

    fn agenda_data(&self) -> AgendaData {
        let store = AgendaStore::new(&self.workspace);
        let path = store.data_path();
        if path.is_file() {
            return self.read_json_path::<AgendaData>(&path).unwrap_or_default();
        }
        // 尚未迁移的旧版日程由存储层一次性迁移。
        store.load().unwrap_or_default()
    }

    /// 日程待办卡片：任务与时间块共用一个列表，勾选即切换完成 / 已执行。
    fn schedule_rows(&self, page: &Page) -> Vec<Row> {
        let data = self.agenda_data();
        let now = agenda_time::now();
        let today = now.date();
        let horizon = agenda_time::add_days(today, 7);
        let hide_done = page.completed_behavior() == super::CompletedBehavior::Hide;
        let mut objects: Vec<(Value, bool, String)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let want_tasks = ["tasks", "today", "overdue", "upcoming"]
            .iter()
            .any(|key| page.selected(key));
        if want_tasks {
            for task in data.tasks.iter().filter(|t| query::is_visible_task(t)) {
                let due_day = task
                    .due
                    .as_deref()
                    .and_then(agenda_time::Due::parse)
                    .map(|d| d.date());
                let planned = task
                    .planned_for
                    .as_deref()
                    .and_then(agenda_time::parse_date);
                let day = planned.or(due_day);
                let overdue = query::is_overdue(task, now);
                let planned_carryover = task.status.is_open()
                    && task.routine_id.is_none()
                    && planned.is_some_and(|d| d < today);
                let past_routine = task.routine_id.is_some() && due_day.is_some_and(|d| d < today);
                let include = page.selected("tasks")
                    || (page.selected("overdue")
                        && !past_routine
                        && (overdue || planned_carryover))
                    || (page.selected("today")
                        && !past_routine
                        && (overdue || planned_carryover || day == Some(today)))
                    || (page.selected("upcoming")
                        && day.is_some_and(|d| d >= today && d <= horizon));
                let done = !task.status.is_open();
                if !include || (done && hide_done) || !seen.insert(task.id.clone()) {
                    continue;
                }
                let object = serde_json::json!({
                    "id": task.id, "title": task.title, "kind": "task",
                    "status": task.status.wire(), "priority": task.priority.wire(),
                    "note": task.note, "due": task.due, "projectId": task.project_id,
                });
                let date = day.map(agenda_time::date_key).unwrap_or_default();
                objects.push((object, done, date));
            }
        }
        if page.selected("events") || page.selected("today") || page.selected("upcoming") {
            let to = if page.selected("events") || page.selected("upcoming") {
                horizon
            } else {
                today
            };
            for slot in query::slots_between(&data, today, to, now) {
                let done = slot.status != crate::agenda::EntryStatus::Planned;
                if (done && hide_done) || !seen.insert(slot.key.clone()) {
                    continue;
                }
                let object = serde_json::json!({
                    "id": slot.key, "title": slot.title, "kind": "entry",
                    "status": slot.status.wire(), "note": slot.note,
                    "scheduleType": slot.schedule_type.wire(),
                    "start": agenda_time::stamp(slot.start), "projectId": slot.project_id,
                });
                objects.push((object, done, agenda_time::date_key(slot.start.date())));
            }
        }
        let mut rows = Vec::new();
        for (object, done, date) in objects {
            let value = |key: &str| object.get(key).and_then(Value::as_str).unwrap_or("");
            let groups: Vec<String> = if page.presentation.schedule_view == 2 {
                page.presentation
                    .groups
                    .iter()
                    .filter(|g| super::schedule_rules::matches(&g.rule, &object, &date, today))
                    .map(|g| g.name.clone())
                    .collect()
            } else {
                vec![if date.is_empty() {
                    mochi_i18n::text("desktop.provider.no_date").into()
                } else {
                    date.clone()
                }]
            };
            for (group_index, group) in groups.into_iter().enumerate() {
                let daily_life = value("scheduleType") == "daily_life";
                let mut lead = if value("kind") == "entry" {
                    value("start")
                        .get(11..16)
                        .unwrap_or(mochi_i18n::text("desktop.provider.all_day"))
                        .to_owned()
                } else {
                    match value("priority") {
                        "urgent" => mochi_i18n::text("desktop.provider.urgent"),
                        "high" => mochi_i18n::text("desktop.provider.high"),
                        "low" => mochi_i18n::text("desktop.provider.low"),
                        _ => mochi_i18n::text("desktop.provider.normal"),
                    }
                    .to_owned()
                };
                if daily_life {
                    lead.push_str(mochi_i18n::text("desktop.provider.daily_life"));
                }
                let note = value("note");
                rows.push(Row {
                    id: format!("{}:{group_index}", value("id")),
                    title: value("title").into(),
                    detail: if note.is_empty() {
                        lead
                    } else {
                        format!("{lead} · {note}")
                    },
                    action: Some(if daily_life {
                        Action::OpenModule("schedule".into())
                    } else {
                        Action::ToggleTask {
                            id: value("id").into(),
                            checked: !done,
                        }
                    }),
                    checked: (!daily_life).then_some(done),
                    meta: super::RowMeta {
                        date: date.clone(),
                        group,
                        ..Default::default()
                    },
                });
            }
        }
        if page.presentation.schedule_view == 2 {
            rows.sort_by_key(|r| {
                page.presentation
                    .groups
                    .iter()
                    .position(|g| g.name == r.meta.group)
                    .unwrap_or(usize::MAX)
            });
        } else {
            rows.sort_by(|a, b| a.meta.date.cmp(&b.meta.date));
        }
        rows
    }

    fn inbox_rows(&self, page: &Page) -> Vec<Row> {
        if !page.selected("pending") && !page.selected("latest") {
            return Vec::new();
        }
        let file = self.read_json_path::<CaptureFile>(&self.workspace.join("收件箱/items.json"));
        let Some(file) = file else { return Vec::new() };
        let mut items = file.items;
        items.retain(|item| {
            (item.status == "inbox" && page.selected("pending"))
                || (item.status != "inbox" && page.selected("latest"))
        });
        items.sort_by_key(|item| (item.status != "inbox", Reverse(item.updated_at)));
        items
            .into_iter()
            .map(|item| {
                let group = if item.status == "inbox" {
                    mochi_i18n::text("desktop.provider.unarchived")
                } else {
                    mochi_i18n::text("desktop.provider.archived")
                };
                let mut row = capture_row(item);
                row.meta.group = group.into();
                row
            })
            .collect()
    }

    fn quick_note_rows(&self, page: &Page) -> Vec<Row> {
        let mut rows = Vec::new();
        if page.selected("capture") {
            rows.push(Row {
                id: "capture".into(),
                title: mochi_i18n::text("desktop.provider.new_capture").into(),
                detail: mochi_i18n::text("desktop.provider.capture_hint").into(),
                action: Some(Action::Capture),
                checked: None,
                meta: Default::default(),
            });
        }
        if page.selected("latest") {
            let file =
                self.read_json_path::<CaptureFile>(&self.workspace.join("收件箱/items.json"));
            if let Some(file) = file {
                let mut items = file.items;
                items.sort_by_key(|item| Reverse(item.updated_at));
                rows.extend(items.into_iter().map(capture_row));
            }
        }
        rows
    }

    fn recent_rows(&self, page: &Page) -> Vec<Row> {
        if !page.selected("documents") {
            return Vec::new();
        }
        for relative in [".mochi/recent.json", ".mochi/recent-files.json"] {
            if let Some(rows) = self.value_rows(relative) {
                if !rows.is_empty() {
                    return rows;
                }
            }
        }
        let rows = self.activity_recent_rows();
        if rows.is_empty() {
            self.workspace_rows()
        } else {
            rows
        }
    }

    /// 活动 JSONL 是追加式的，会越积越大。只读当前/最近一个月的
    /// 有界尾部，再对文件打开记录去重。
    fn activity_recent_rows(&self) -> Vec<Row> {
        let dir = self.workspace.join(".mochi/activity");
        let mut files = self
            .read_dir_entries(&dir)
            .into_iter()
            .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("jsonl"))
            .map(|entry| entry.path())
            .collect::<Vec<_>>();
        files.sort_by_key(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        });
        files.reverse();
        let mut rows = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for path in files.into_iter() {
            for event in self.read_activity_tail(&path) {
                if !matches!(
                    event.kind,
                    crate::analytics::events::ActivityEventType::FileOpen
                        | crate::analytics::events::ActivityEventType::FileSave
                        | crate::analytics::events::ActivityEventType::FileCreate
                ) {
                    continue;
                }
                let Some(relative) = event.relative_path else {
                    continue;
                };
                if validate_relative_path(
                    &relative,
                    mochi_i18n::text("desktop.provider.activity_path"),
                )
                .is_err()
                    || !seen.insert(relative.clone())
                {
                    continue;
                }
                let title = Path::new(&relative)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                rows.push(Row {
                    id: format!("recent:{relative}"),
                    title,
                    detail: mochi_i18n::message(
                        "desktop.provider.recent",
                        &[("arg1", (event.timestamp).to_string())],
                    ),
                    action: Some(Action::OpenFile(relative)),
                    checked: None,
                    meta: Default::default(),
                });
            }
            if rows.len() >= self.limits.max_rows {
                break;
            }
        }
        rows
    }

    fn read_activity_tail(&self, path: &Path) -> Vec<crate::analytics::events::ActivityEvent> {
        let Ok(mut file) = File::open(path) else {
            return Vec::new();
        };
        let Ok(length) = file.metadata().map(|metadata| metadata.len()) else {
            return Vec::new();
        };
        let start = length.saturating_sub(self.limits.max_read_bytes as u64);
        let read_length = length.saturating_sub(start) as usize;
        if !self.reserve_read_budget(read_length, path) {
            return Vec::new();
        }
        if file.seek(SeekFrom::Start(start)).is_err() {
            return Vec::new();
        }
        let mut bytes = Vec::new();
        if file.read_to_end(&mut bytes).is_err() {
            return Vec::new();
        }
        let text = String::from_utf8_lossy(&bytes);
        let lines = text.lines().collect::<Vec<_>>();
        let lines = if start > 0 {
            lines.into_iter().skip(1).collect::<Vec<_>>()
        } else {
            lines
        };
        lines
            .into_iter()
            .rev()
            .filter_map(|line| serde_json::from_str(line).ok())
            .take(self.limits.max_rows)
            .collect()
    }

    fn favorite_rows(&self, page: &Page) -> Vec<Row> {
        if page.module == Module::Favorites && !page.selected("documents") {
            return Vec::new();
        }
        let store = crate::paths::mochi_dir(&self.workspace).join("favorites.json");
        let Ok(metadata) = fs::metadata(&store) else {
            return Vec::new();
        };
        if metadata.len() > self.limits.max_read_bytes as u64 {
            return Vec::new();
        }
        let Ok(favorites) = crate::favorites::Favorites::load(&self.workspace) else {
            return Vec::new();
        };
        favorites
            .paths()
            .into_iter()
            .filter_map(|path| {
                let relative = self.relative_path(&path)?;
                let title = path.file_name()?.to_string_lossy().into_owned();
                Some(Row {
                    id: format!("favorite:{relative}"),
                    title,
                    detail: relative.clone(),
                    action: Some(Action::OpenFile(relative)),
                    checked: None,
                    meta: Default::default(),
                })
            })
            .collect()
    }

    fn knowledge_rows(&self, page: &Page) -> Vec<Row> {
        let mut rows = Vec::new();
        for library in self.read_vec::<Library>(".mochi/libraries.json") {
            let Some(path) = self.library_path(&library.path) else {
                continue;
            };
            let Some(relative) = self.relative_path(&path) else {
                continue;
            };
            rows.push(Row {
                id: format!("library:{relative}"),
                title: library.name,
                detail: String::new(),
                action: Some(Action::OpenFile(relative.clone())),
                checked: None,
                meta: super::RowMeta {
                    path: relative,
                    directory: true,
                    icon: library
                        .icon
                        .filter(|icon| !icon.is_empty())
                        .unwrap_or_else(|| "library".into()),
                    ..Default::default()
                },
            });
        }
        if rows.is_empty() {
            let root = page
                .source
                .as_deref()
                .and_then(|p| super::safe_source_path(&self.workspace, p).ok())
                .unwrap_or_else(|| self.workspace.join("知识库"));
            self.library_tree(
                &root,
                0,
                &mut rows,
                &mut std::collections::HashSet::new(),
                false,
            );
        }
        rows
    }

    fn library_tree(
        &self,
        root: &Path,
        depth: usize,
        rows: &mut Vec<Row>,
        _seen: &mut std::collections::HashSet<PathBuf>,
        _recursive: bool,
    ) {
        for node in crate::files::FileService::new()
            .build_file_tree_shallow(root)
            .unwrap_or_default()
        {
            let path = Path::new(&node.path);
            let Some(relative) = self.relative_path(path) else {
                continue;
            };
            if super::safe_source_path(&self.workspace, &relative).is_err() {
                continue;
            }
            let directory = node.is_directory();
            rows.push(Row {
                id: format!("tree:{relative}"),
                title: node.name,
                action: Some(Action::OpenFile(relative.clone())),
                meta: super::RowMeta {
                    path: relative,
                    depth,
                    directory,
                    icon: if directory { "folder" } else { "file" }.into(),
                    ..Default::default()
                },
                ..Default::default()
            });
        }
    }

    fn decorate_rows(&self, page: &Page, rows: &mut [Row]) {
        for row in rows {
            if let Some(Action::OpenFile(relative)) = &row.action {
                row.meta.path = relative.clone();
                if let Ok(path) = super::safe_source_path(&self.workspace, relative) {
                    row.meta.directory = path.is_dir();
                    if row.meta.icon.is_empty() {
                        row.meta.icon = if row.meta.directory { "folder" } else { "file" }.into();
                    }
                    if page.module == Module::Recent
                        || page.presentation.show_modified
                        || page.selected("modifiedAt")
                    {
                        row.detail =
                            if page.selected("modifiedAt") || page.presentation.show_modified {
                                fs::metadata(&path)
                                    .ok()
                                    .and_then(|m| m.modified().ok())
                                    .map(|time| {
                                        chrono::DateTime::<Local>::from(time)
                                            .format("%Y-%m-%d %H:%M")
                                            .to_string()
                                    })
                                    .unwrap_or_default()
                            } else {
                                String::new()
                            };
                        row.meta.always_detail =
                            page.selected("modifiedAt") || page.presentation.show_modified;
                    }
                }
                if !page.presentation.show_extensions && !row.meta.directory {
                    row.title = Path::new(&row.title)
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| row.title.clone());
                }
            }
        }
    }

    fn quick_nav_rows(&self, page: &Page) -> Vec<Row> {
        if !page.selected("shortcuts") && !page.selected("recent") {
            return Vec::new();
        }
        let Some(model) = self.read_json_path::<crate::quick_navigation::Model>(
            &self
                .workspace
                .join(".mochi/extensions-data/quick-navigation/default/data.json"),
        ) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let action = || Some(Action::OpenModule(Module::QuickNav.wire_name().into()));
        if page.selected("shortcuts") {
            let mut items = model.items.clone();
            items.sort_by_key(|item| (item.order, item.name.clone()));
            for item in items {
                if !seen.insert(item.id.clone()) {
                    continue;
                }
                rows.push(quick_nav_row(item, action()));
            }
        }
        if page.selected("recent") {
            let mut items = model
                .items
                .into_iter()
                .filter(|item| item.last_opened_at.is_some())
                .collect::<Vec<_>>();
            items.sort_by_key(|item| Reverse(item.last_opened_at.clone()));
            for item in items {
                if !seen.insert(item.id.clone()) {
                    continue;
                }
                rows.push(quick_nav_row(item, action()));
            }
        }
        rows
    }

    fn ai_rows(&self, page: &Page) -> Vec<Row> {
        let mut rows = Vec::new();
        if page.selected("sessions") {
            if let Some(index) = self.read_json_path::<AiSessionIndex>(
                &self.workspace.join(".mochi/ai-sessions/index.json"),
            ) {
                let mut sessions = index.sessions;
                sessions.sort_by_key(|session| Reverse(session.updated_at));
                rows.extend(sessions.into_iter().map(|session| Row {
                    id: format!("ai:{}", session.id),
                    title: session.title,
                    detail: mochi_i18n::message(
                        "desktop.provider.messages",
                        &[("arg1", (session.message_count).to_string())],
                    ),
                    action: Some(Action::OpenModule(Module::Ai.wire_name().into())),
                    checked: None,
                    meta: Default::default(),
                }));
            }
        }
        if page.selected("inbox") {
            let pending = self.pending_agent_operations();
            if pending > 0 {
                rows.push(module_entry(
                    Module::Inbox,
                    mochi_i18n::text("desktop.provider.pending"),
                    &mochi_i18n::message(
                        "desktop.provider.pending_count",
                        &[("arg1", (pending).to_string())],
                    ),
                ));
            }
        }
        rows
    }

    fn template_rows(&self, _page: &Page) -> Vec<Row> {
        if !_page.selected("templates") {
            return Vec::new();
        }
        let root = self.workspace.join(".mochi/templates");
        self.directory_rows(&root, Module::Templates)
    }

    fn pending_agent_operations(&self) -> usize {
        let Some(value) = self.read_value(crate::ai::agent_inbox::INBOX_REL_PATH) else {
            return 0;
        };
        let Value::Array(entries) = value else {
            return 0;
        };
        entries
            .iter()
            .filter(|entry| {
                entry
                    .get("operation")
                    .and_then(|operation| operation.get("status"))
                    .and_then(Value::as_str)
                    == Some("pending")
            })
            .count()
    }

    fn agent_rows(&self, page: &Page) -> Vec<Row> {
        let mut rows = Vec::new();
        let root = self.workspace.join("Agent配置");
        for (section, option) in [
            ("Agents", "agents"),
            ("Skills", "skills"),
            ("QuickActions", "quickActions"),
            ("MCPs", "mcps"),
        ] {
            if page.selected(option) {
                rows.extend(self.directory_rows(&root.join(section), Module::AgentConfig));
            }
        }
        rows
    }

    fn collection_rows(&self, page: &Page) -> Vec<Row> {
        match super::collection::rows(
            &self.workspace,
            page,
            self.limits.max_dir_entries,
            self.limits.max_rows,
        ) {
            Ok(rows) => rows,
            Err(error) => {
                if let Ok(mut state) = self.read_state.lock() {
                    state.errors.push(error.to_string());
                }
                vec![]
            }
        }
    }

    fn directory_rows(&self, path: &Path, _module: Module) -> Vec<Row> {
        self.read_dir_entries(path)
            .into_iter()
            .filter_map(|entry| {
                let relative = self.relative_path(&entry.path())?;
                Some(Row {
                    id: format!("file:{relative}"),
                    title: entry.file_name().to_string_lossy().into_owned(),
                    detail: relative.clone(),
                    action: Some(Action::OpenFile(relative)),
                    checked: None,
                    meta: Default::default(),
                })
            })
            .collect()
    }

    fn workspace_rows(&self) -> Vec<Row> {
        self.content_files()
            .into_iter()
            .filter_map(|path| {
                let relative = self.relative_path(&path)?;
                Some(Row {
                    id: format!("file:{relative}"),
                    title: path.file_name()?.to_string_lossy().into_owned(),
                    detail: relative.clone(),
                    action: Some(Action::OpenFile(relative)),
                    checked: None,
                    meta: Default::default(),
                })
            })
            .collect()
    }

    /// 常规工作区布局把文档存在各知识库实例之下。只枚举根和一层
    /// 资料库；文件树保持惰性加载，卡片绝不递归扫描工作区。
    fn content_files(&self) -> Vec<PathBuf> {
        let mut files = self
            .workspace_entries()
            .into_iter()
            .filter(|path| path.is_file())
            .collect::<Vec<_>>();
        let mut roots = self
            .workspace_entries()
            .into_iter()
            .filter(|path| {
                matches!(
                    path.file_name().and_then(|name| name.to_str()),
                    Some("知识库" | "日记")
                )
            })
            .collect::<Vec<_>>();
        for root in roots.drain(..) {
            for library in self.read_dir_entries(&root) {
                if library.path().is_file() {
                    files.push(library.path());
                    continue;
                }
                files.extend(
                    self.read_dir_entries(&library.path())
                        .into_iter()
                        .map(|entry| entry.path())
                        .filter(|path| path.is_file()),
                );
                if files.len() >= self.limits.max_dir_entries {
                    break;
                }
            }
        }
        files.sort_by_key(|path| {
            fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|time| time.elapsed().ok())
        });
        files.reverse();
        files.truncate(self.limits.max_dir_entries);
        files
    }

    fn workspace_entries(&self) -> Vec<PathBuf> {
        self.read_dir_entries(&self.workspace)
            .into_iter()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                (name != ".mochi" && !name.starts_with('.')).then_some(entry.path())
            })
            .collect()
    }

    fn library_path(&self, raw: &str) -> Option<PathBuf> {
        let root = self.workspace.canonicalize().ok()?;
        let configured = Path::new(raw);
        let candidate = if configured.is_absolute() {
            configured.to_path_buf()
        } else {
            root.join(configured)
        };
        let canonical = candidate.canonicalize().ok()?;
        crate::paths::path_is_within(&root, &canonical).then_some(canonical)
    }

    fn relative_path(&self, path: &Path) -> Option<String> {
        let root = self.workspace.canonicalize().ok()?;
        let canonical = path.canonicalize().ok()?;
        if !crate::paths::path_is_within(&root, &canonical) {
            return None;
        }
        let relative = canonical.strip_prefix(root).ok()?;
        let value = crate::paths::forward_slash_path(relative);
        (!value.is_empty()
            && validate_relative_path(&value, mochi_i18n::text("desktop.provider.workspace_path"))
                .is_ok())
        .then_some(value)
    }

    fn read_vec<T: DeserializeOwned>(&self, relative: &str) -> Vec<T> {
        self.read_json_path::<Vec<T>>(&self.workspace.join(relative))
            .unwrap_or_default()
    }

    fn read_value(&self, relative: &str) -> Option<Value> {
        self.read_json_path::<Value>(&self.workspace.join(relative))
    }

    /// 只枚举目录的一小段有界前缀。每次刷新的预算由所有卡片共享，
    /// 同一个目录来源就算复制到多张卡上，也不可能把一次刷新变成
    /// 无界的文件系统遍历。
    fn read_dir_entries(&self, path: &Path) -> Vec<fs::DirEntry> {
        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Vec::new();
            }
            Err(error) => {
                self.record_read_error(mochi_i18n::message(
                    "desktop.provider.directory_read",
                    &[
                        (
                            "arg1",
                            (path.file_name().unwrap_or_default().to_string_lossy()).to_string(),
                        ),
                        ("arg2", (error).to_string()),
                    ],
                ));
                return Vec::new();
            }
        };
        let mut output = Vec::new();
        for result in entries {
            if output.len() >= self.limits.max_dir_entries || !self.reserve_dir_entry(path) {
                break;
            }
            match result {
                Ok(entry) => output.push(entry),
                Err(error) => self.record_read_error(mochi_i18n::message(
                    "desktop.provider.entry_read",
                    &[
                        (
                            "arg1",
                            (path.file_name().unwrap_or_default().to_string_lossy()).to_string(),
                        ),
                        ("arg2", (error).to_string()),
                    ],
                )),
            }
        }
        output
    }

    fn reserve_dir_entry(&self, path: &Path) -> bool {
        let total_limit = self
            .limits
            .max_dir_entries
            .saturating_mul(32 * super::MAX_CARDS);
        let allowed = if let Ok(mut state) = self.read_state.lock() {
            if state.dir_entries >= total_limit {
                false
            } else {
                state.dir_entries = state.dir_entries.saturating_add(1);
                true
            }
        } else {
            false
        };
        if !allowed {
            self.record_read_error(mochi_i18n::message(
                "desktop.provider.directory_budget",
                &[(
                    "arg1",
                    (path.file_name().unwrap_or_default().to_string_lossy()).to_string(),
                )],
            ));
            return false;
        }
        true
    }

    fn read_json_path<T: DeserializeOwned>(&self, path: &Path) -> Option<T> {
        let bytes = self.read_bytes(path)?;
        match serde_json::from_slice(&bytes) {
            Ok(value) => Some(value),
            Err(error) => {
                self.record_read_error(mochi_i18n::message(
                    "desktop.provider.invalid_format",
                    &[
                        (
                            "arg1",
                            (path.file_name().unwrap_or_default().to_string_lossy()).to_string(),
                        ),
                        ("arg2", (error).to_string()),
                    ],
                ));
                None
            }
        }
    }

    fn read_bytes(&self, path: &Path) -> Option<Vec<u8>> {
        if let Ok(state) = self.read_state.lock() {
            if let Some(bytes) = state.cache.get(path) {
                return bytes.clone();
            }
        }
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if let Ok(mut state) = self.read_state.lock() {
                    state.cache.insert(path.to_path_buf(), None);
                }
                return None;
            }
            Err(error) => {
                self.record_read_error(mochi_i18n::message(
                    "desktop.provider.unreadable",
                    &[
                        (
                            "arg1",
                            (path.file_name().unwrap_or_default().to_string_lossy()).to_string(),
                        ),
                        ("arg2", (error).to_string()),
                    ],
                ));
                return None;
            }
        };
        let max = self.limits.max_read_bytes;
        let length = metadata.len();
        if length > max as u64 {
            self.record_read_error(mochi_i18n::message(
                "desktop.provider.file_limit",
                &[
                    (
                        "arg1",
                        (path.file_name().unwrap_or_default().to_string_lossy()).to_string(),
                    ),
                    ("arg2", (max).to_string()),
                ],
            ));
            if let Ok(mut state) = self.read_state.lock() {
                state.cache.insert(path.to_path_buf(), None);
            }
            return None;
        }
        if !self.reserve_read_budget(length as usize, path) {
            if let Ok(mut state) = self.read_state.lock() {
                state.cache.insert(path.to_path_buf(), None);
            }
            return None;
        }
        let file = File::open(path).ok()?;
        let mut bytes = Vec::with_capacity(length as usize);
        if file.take(max as u64 + 1).read_to_end(&mut bytes).is_err() {
            self.record_read_error(mochi_i18n::message(
                "desktop.provider.file_read_failed",
                &[(
                    "arg1",
                    (path.file_name().unwrap_or_default().to_string_lossy()).to_string(),
                )],
            ));
            return None;
        }
        if bytes.len() > max {
            self.record_read_error(mochi_i18n::message(
                "desktop.provider.file_over_limit",
                &[(
                    "arg1",
                    (path.file_name().unwrap_or_default().to_string_lossy()).to_string(),
                )],
            ));
            if let Ok(mut state) = self.read_state.lock() {
                state.cache.insert(path.to_path_buf(), None);
            }
            return None;
        }
        if let Ok(mut state) = self.read_state.lock() {
            state.cache.insert(path.to_path_buf(), Some(bytes.clone()));
        }
        Some(bytes)
    }

    fn reserve_read_budget(&self, amount: usize, path: &Path) -> bool {
        let total_limit = self
            .limits
            .max_read_bytes
            .saturating_mul(super::MAX_CARDS)
            .min(192 * 1024 * 1024);
        let allowed = if let Ok(mut state) = self.read_state.lock() {
            if state.bytes.saturating_add(amount) > total_limit {
                false
            } else {
                state.bytes = state.bytes.saturating_add(amount);
                true
            }
        } else {
            false
        };
        if !allowed {
            self.record_read_error(mochi_i18n::message(
                "desktop.provider.refresh_budget",
                &[(
                    "arg1",
                    (path.file_name().unwrap_or_default().to_string_lossy()).to_string(),
                )],
            ));
            return false;
        }
        true
    }

    fn record_read_error(&self, message: String) {
        if let Ok(mut state) = self.read_state.lock() {
            if state.errors.len() < 8 && !state.errors.iter().any(|item| item == &message) {
                state.errors.push(message);
            }
        }
    }

    fn value_rows(&self, relative: &str) -> Option<Vec<Row>> {
        Some(
            value_rows_from_value(self.read_value(relative)?)
                .into_iter()
                .filter_map(|mut row| {
                    let Some(Action::OpenFile(raw)) = &row.action else {
                        return None;
                    };
                    let path = self.library_path(raw)?;
                    row.action = Some(Action::OpenFile(self.relative_path(&path)?));
                    Some(row)
                })
                .collect(),
        )
    }
}

pub fn build_snapshot(workspace: &Path, config: &super::DesktopConfig) -> anyhow::Result<Snapshot> {
    SnapshotBuilder::new(workspace).build(config)
}

pub fn build_snapshot_with_limits(
    workspace: &Path,
    config: &super::DesktopConfig,
    limits: SnapshotLimits,
) -> anyhow::Result<Snapshot> {
    SnapshotBuilder::with_limits(workspace, limits).build(config)
}

mod rows;
use rows::*;
#[cfg(test)]
mod presentation_tests;
#[cfg(test)]
mod tests;

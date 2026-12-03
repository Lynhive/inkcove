//! 桌面卡片的持久化协议、模块模板和只读快照。
//!
//! 配置只保存布局和展示选择，不保存笔记正文、凭据或可执行内容。快照
//! 提供器在 desktop_cards/providers.rs 中，并对卡片、读取字节和行数设上限。

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{jstime, paths};

pub mod collection;
#[cfg(test)]
mod collection_tests;
pub mod components;
pub mod display;
mod extra_provider;
pub mod folder;
pub mod folder_auto;
pub mod folder_operations;
#[cfg(test)]
mod folder_tests;
pub mod folder_watch;
mod mutations;
mod validation;
pub use validation::safe_source_path;
pub(crate) use validation::validate_relative_path;
mod providers;
pub mod schedule_rules;
mod source_provider;
pub mod studio;

pub use mutations::{create_quick_task, toggle_schedule_item};
pub use providers::{build_snapshot, build_snapshot_with_limits, SnapshotBuilder, SnapshotLimits};

pub const DESKTOP_CARDS_VERSION: u32 = 1;
pub const DESKTOP_CARDS_FILE_NAME: &str = "desktop-cards.json";
pub const MAX_CONFIG_BYTES: usize = 512 * 1024;
pub const MAX_CARDS: usize = 12;
pub const MAX_DISPLAY_TOPOLOGIES: usize = 16;
pub const MAX_PAGES_PER_CARD: usize = 8;
pub const MAX_OPTIONS_PER_PAGE: usize = 64;
pub const MAX_ROWS_PER_PAGE: usize = 100_000;
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_ID_CHARS: usize = 160;
pub const MAX_SOURCE_CHARS: usize = 1024;
pub const MIN_CARD_WIDTH: u32 = 160;
pub const MIN_CARD_HEIGHT: u32 = 96;
pub const MAX_CARD_WIDTH: u32 = 2560;
pub const MAX_CARD_HEIGHT: u32 = 2160;
pub const MIN_CARD_POSITION: i32 = -100_000;
pub const MAX_CARD_POSITION: i32 = 100_000;
pub const MIN_CARD_OPACITY: u8 = 0;
pub const MAX_CARD_OPACITY: u8 = 100;
pub const MIN_CARD_FONT_SIZE: u8 = 8;
pub const MAX_CARD_FONT_SIZE: u8 = 96;
pub const MIN_CARD_CORNER_RADIUS: u8 = 0;
pub const MAX_CARD_CORNER_RADIUS: u8 = 32;
pub const DEFAULT_CARD_CORNER_RADIUS: u8 = 10;
pub const DEFAULT_CARD_WIDTH: u32 = 480;
pub const DEFAULT_CARD_HEIGHT: u32 = 480;
pub const DEFAULT_PAGE_LIMIT: usize = 8;

static ID_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Module {
    Home,
    Schedule,
    Inbox,
    QuickNote,
    Recent,
    Favorites,
    Knowledge,
    Document,
    Base,
    Canvas,
    QuickNav,
    Folder,
    Search,
    Exam,
    Ai,
    Templates,
    Automations,
    Pomodoro,
    AgentConfig,
    Custom,
    Clock,
    Shortcuts,
}

impl Module {
    pub const ALL: &'static [Module] = &[
        Module::Home,
        Module::Schedule,
        Module::Inbox,
        Module::Recent,
        Module::Favorites,
        Module::Knowledge,
        Module::Base,
        Module::Canvas,
        Module::Document,
        Module::Folder,
        Module::Search,
        Module::Exam,
        Module::Ai,
        Module::Templates,
        Module::Automations,
        Module::Pomodoro,
        Module::Custom,
        Module::Clock,
        Module::Shortcuts,
    ];

    pub fn all() -> &'static [Module] {
        Self::ALL
    }

    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Custom => "custom",
            Self::Clock => "clock",
            Self::Shortcuts => "shortcuts",
            Self::Home => "home",
            Self::Schedule => "schedule",
            Self::Inbox => "inbox",
            Self::QuickNote => "quickNote",
            Self::Recent => "recent",
            Self::Favorites => "favorites",
            Self::Knowledge => "knowledge",
            Self::Document => "document",
            Self::Base => "base",
            Self::Canvas => "canvas",
            Self::QuickNav => "quickNav",
            Self::Exam => "exam",
            Self::Ai => "ai",
            Self::Templates => "templates",
            Self::Automations => "automations",
            Self::Pomodoro => "pomodoro",
            Self::AgentConfig => "agentConfig",
            Self::Folder => "folder",
            Self::Search => "search",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        [Self::QuickNote, Self::QuickNav, Self::AgentConfig]
            .iter()
            .chain(Self::ALL.iter())
            .copied()
            .find(|module| module.wire_name() == value)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Custom => mochi_i18n::text("desktop.module.custom"),
            Self::Clock => mochi_i18n::text("desktop.module.clock"),
            Self::Shortcuts => mochi_i18n::text("desktop.module.shortcuts"),
            Self::Home => mochi_i18n::text("desktop.module.home"),
            Self::Schedule => mochi_i18n::text("desktop.module.schedule"),
            Self::Inbox => mochi_i18n::text("desktop.module.inbox"),
            Self::QuickNote => mochi_i18n::text("desktop.module.quick_note"),
            Self::Recent => mochi_i18n::text("desktop.module.recent"),
            Self::Favorites => mochi_i18n::text("desktop.module.favorites"),
            Self::Knowledge => mochi_i18n::text("desktop.module.library"),
            Self::Document => mochi_i18n::text("desktop.module.document"),
            Self::Base => mochi_i18n::text("desktop.module.base"),
            Self::Canvas => mochi_i18n::text("desktop.module.canvas"),
            Self::QuickNav => mochi_i18n::text("desktop.module.quick_nav"),
            Self::Exam => mochi_i18n::text("desktop.module.exam"),
            Self::Ai => mochi_i18n::text("desktop.module.ai"),
            Self::Templates => mochi_i18n::text("desktop.module.templates"),
            Self::Automations => mochi_i18n::text("desktop.module.automations"),
            Self::Pomodoro => mochi_i18n::text("desktop.module.pomodoro"),
            Self::AgentConfig => mochi_i18n::text("desktop.module.agents"),
            Self::Folder => mochi_i18n::text("desktop.module.folder"),
            Self::Search => mochi_i18n::text("desktop.module.search"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Custom => mochi_i18n::text("desktop.module.custom_hint"),
            Self::Clock => mochi_i18n::text("desktop.module.clock_hint"),
            Self::Shortcuts => mochi_i18n::text("desktop.module.shortcuts_hint"),
            Self::Home => mochi_i18n::text("desktop.module.home_hint"),
            Self::Schedule => mochi_i18n::text("desktop.module.schedule_hint"),
            Self::Inbox => mochi_i18n::text("desktop.module.inbox_hint"),
            Self::QuickNote => mochi_i18n::text("desktop.module.quick_note_hint"),
            Self::Recent => mochi_i18n::text("desktop.module.recent_hint"),
            Self::Favorites => mochi_i18n::text("desktop.module.favorites_hint"),
            Self::Knowledge => mochi_i18n::text("desktop.module.library_hint"),
            Self::Document => mochi_i18n::text("desktop.module.document_hint"),
            Self::Base => mochi_i18n::text("desktop.module.base_hint"),
            Self::Canvas => mochi_i18n::text("desktop.module.canvas_hint"),
            Self::QuickNav => mochi_i18n::text("desktop.module.quick_nav_hint"),
            Self::Exam => mochi_i18n::text("desktop.module.exam_hint"),
            Self::Ai => mochi_i18n::text("desktop.module.ai_hint"),
            Self::Templates => mochi_i18n::text("desktop.module.templates_hint"),
            Self::Automations => mochi_i18n::text("desktop.module.automations_hint"),
            Self::Pomodoro => mochi_i18n::text("desktop.module.pomodoro_hint"),
            Self::AgentConfig => mochi_i18n::text("desktop.module.agents_hint"),
            Self::Folder => mochi_i18n::text("desktop.module.folder_hint"),
            Self::Search => mochi_i18n::text("desktop.module.search_hint"),
        }
    }

    pub fn options(self) -> Vec<ModuleOption> {
        use ModuleOption as O;
        match self {
            Self::Search => {
                vec![O::new(
                    "content",
                    mochi_i18n::text("desktop.option.content"),
                    mochi_i18n::text("desktop.option.content_hint"),
                    true,
                )]
            }
            Self::Custom | Self::Clock | Self::Shortcuts => vec![O::new(
                "widgets",
                mochi_i18n::text("desktop.option.canvas"),
                mochi_i18n::text("desktop.option.canvas_hint"),
                true,
            )],
            Self::Home => vec![
                O::new(
                    "home",
                    mochi_i18n::text("desktop.option.home"),
                    mochi_i18n::text("desktop.option.open_home"),
                    true,
                ),
                O::new(
                    "inbox",
                    mochi_i18n::text("desktop.module.inbox"),
                    mochi_i18n::text("desktop.option.open_inbox"),
                    true,
                ),
                O::new(
                    "favorites",
                    mochi_i18n::text("desktop.module.favorites"),
                    mochi_i18n::text("desktop.option.open_favorites"),
                    true,
                ),
                O::new(
                    "schedule",
                    mochi_i18n::text("desktop.option.schedule"),
                    mochi_i18n::text("desktop.option.open_schedule"),
                    true,
                ),
                O::new(
                    "ai",
                    mochi_i18n::text("desktop.module.ai"),
                    mochi_i18n::text("desktop.option.open_ai"),
                    true,
                ),
                O::new(
                    "quickNote",
                    mochi_i18n::text("desktop.option.notes"),
                    mochi_i18n::text("desktop.option.open_notes"),
                    true,
                ),
                O::new(
                    "recent",
                    mochi_i18n::text("desktop.module.recent"),
                    mochi_i18n::text("desktop.option.recent_documents"),
                    true,
                ),
                O::new(
                    "templates",
                    mochi_i18n::text("desktop.option.templates"),
                    mochi_i18n::text("desktop.option.open_templates"),
                    true,
                ),
                O::new(
                    "automations",
                    mochi_i18n::text("desktop.module.automations"),
                    mochi_i18n::text("desktop.option.open_automations"),
                    true,
                ),
                O::new(
                    "knowledge",
                    mochi_i18n::text("desktop.module.library"),
                    mochi_i18n::text("desktop.option.open_library"),
                    true,
                ),
                O::new(
                    "settings",
                    mochi_i18n::text("desktop.option.settings"),
                    mochi_i18n::text("desktop.option.open_settings"),
                    true,
                ),
                O::new(
                    "desktopCards",
                    mochi_i18n::text("desktop.option.cards"),
                    mochi_i18n::text("desktop.option.manage_cards"),
                    true,
                ),
                O::new(
                    "notifications",
                    mochi_i18n::text("desktop.option.notifications"),
                    mochi_i18n::text("desktop.option.view_notifications"),
                    true,
                ),
                O::new(
                    "marketplace",
                    mochi_i18n::text("desktop.option.marketplace"),
                    mochi_i18n::text("desktop.option.open_marketplace"),
                    true,
                ),
            ],
            Self::Schedule => vec![
                O::new(
                    "tasks",
                    mochi_i18n::text("desktop.option.todo"),
                    mochi_i18n::text("desktop.option.todo_hint"),
                    true,
                ),
                O::new(
                    "events",
                    mochi_i18n::text("desktop.option.schedule"),
                    mochi_i18n::text("desktop.option.events_hint"),
                    true,
                ),
                O::new(
                    "completed",
                    mochi_i18n::text("desktop.option.completed"),
                    mochi_i18n::text("desktop.option.completed_hint"),
                    false,
                ),
            ],
            Self::Inbox => vec![
                O::new(
                    "pending",
                    mochi_i18n::text("desktop.option.pending"),
                    mochi_i18n::text("desktop.option.pending_hint"),
                    true,
                ),
                O::new(
                    "latest",
                    mochi_i18n::text("desktop.option.archived"),
                    mochi_i18n::text("desktop.option.archived_hint"),
                    false,
                ),
            ],
            Self::QuickNote => vec![
                O::new(
                    "capture",
                    mochi_i18n::text("desktop.option.new_note"),
                    mochi_i18n::text("desktop.option.new_note_hint"),
                    true,
                ),
                O::new(
                    "latest",
                    mochi_i18n::text("desktop.option.recent_notes"),
                    mochi_i18n::text("desktop.option.recent_notes_hint"),
                    true,
                ),
            ],
            Self::Recent => vec![
                O::new(
                    "documents",
                    mochi_i18n::text("desktop.module.document"),
                    mochi_i18n::text("desktop.option.recent_documents"),
                    true,
                ),
                O::new(
                    "modifiedAt",
                    mochi_i18n::text("desktop.option.modified"),
                    mochi_i18n::text("desktop.option.modified_hint"),
                    true,
                ),
            ],
            Self::Favorites => vec![O::new(
                "documents",
                mochi_i18n::text("desktop.option.favorite_content"),
                mochi_i18n::text("desktop.module.favorites_hint"),
                true,
            )],
            Self::Knowledge => vec![O::new(
                "libraries",
                mochi_i18n::text("desktop.module.library"),
                mochi_i18n::text("desktop.option.library_entry"),
                true,
            )],
            Self::Document => vec![
                O::new(
                    "documents",
                    mochi_i18n::text("desktop.module.document"),
                    mochi_i18n::text("desktop.option.source_documents"),
                    true,
                ),
                O::new(
                    "modifiedAt",
                    mochi_i18n::text("desktop.option.modified"),
                    mochi_i18n::text("desktop.option.modified_under_name"),
                    false,
                ),
            ],
            Self::Base => vec![
                O::new(
                    "tables",
                    mochi_i18n::text("desktop.option.tables"),
                    mochi_i18n::text("desktop.option.table_entry"),
                    true,
                ),
                O::new(
                    "records",
                    mochi_i18n::text("desktop.option.records"),
                    mochi_i18n::text("desktop.option.recent_records"),
                    false,
                ),
            ],
            Self::Canvas => vec![
                O::new(
                    "canvases",
                    mochi_i18n::text("desktop.module.canvas"),
                    mochi_i18n::text("desktop.option.canvas_entry"),
                    true,
                ),
                O::new(
                    "cards",
                    mochi_i18n::text("desktop.option.canvas_objects"),
                    mochi_i18n::text("desktop.option.canvas_objects_hint"),
                    false,
                ),
                O::new(
                    "modifiedAt",
                    mochi_i18n::text("desktop.option.modified"),
                    mochi_i18n::text("desktop.option.canvas_modified"),
                    false,
                ),
            ],
            Self::QuickNav => vec![
                O::new(
                    "shortcuts",
                    mochi_i18n::text("desktop.option.shortcuts"),
                    mochi_i18n::text("desktop.option.shortcut_hint"),
                    true,
                ),
                O::new(
                    "recent",
                    mochi_i18n::text("desktop.option.recent_opened"),
                    mochi_i18n::text("desktop.option.recent_shortcuts"),
                    false,
                ),
            ],
            Self::Exam => vec![
                O::new(
                    "recent",
                    mochi_i18n::text("desktop.option.recent_exams"),
                    mochi_i18n::text("desktop.option.recent_exams_hint"),
                    true,
                ),
                O::new(
                    "due",
                    mochi_i18n::text("desktop.option.due"),
                    mochi_i18n::text("desktop.option.due_exams"),
                    true,
                ),
            ],
            Self::Ai => vec![
                O::new(
                    "sessions",
                    mochi_i18n::text("desktop.option.recent_chats"),
                    mochi_i18n::text("desktop.option.recent_chats_hint"),
                    true,
                ),
                O::new(
                    "inbox",
                    mochi_i18n::text("desktop.option.pending"),
                    mochi_i18n::text("desktop.option.approvals"),
                    true,
                ),
            ],
            Self::Templates => vec![O::new(
                "templates",
                mochi_i18n::text("desktop.option.template_list"),
                mochi_i18n::text("desktop.module.templates_hint"),
                true,
            )],
            Self::Automations => vec![
                O::new(
                    "enabled",
                    mochi_i18n::text("desktop.option.enabled"),
                    mochi_i18n::text("desktop.option.enabled_hint"),
                    true,
                ),
                O::new(
                    "nextRun",
                    mochi_i18n::text("desktop.option.next_run"),
                    mochi_i18n::text("desktop.option.next_run_hint"),
                    true,
                ),
                O::new(
                    "recent",
                    mochi_i18n::text("desktop.option.recent_run"),
                    mochi_i18n::text("desktop.option.recent_run_hint"),
                    false,
                ),
            ],
            Self::Pomodoro => vec![
                O::new(
                    "status",
                    mochi_i18n::text("desktop.option.status"),
                    mochi_i18n::text("desktop.option.status_hint"),
                    true,
                ),
                O::new(
                    "today",
                    mochi_i18n::text("desktop.option.today"),
                    mochi_i18n::text("desktop.option.today_hint"),
                    true,
                ),
            ],
            Self::AgentConfig => vec![
                O::new(
                    "agents",
                    "Agents",
                    mochi_i18n::text("desktop.option.agents_hint"),
                    true,
                ),
                O::new(
                    "skills",
                    "Skills",
                    mochi_i18n::text("desktop.option.skills_hint"),
                    false,
                ),
                O::new(
                    "quickActions",
                    mochi_i18n::text("desktop.option.quick_actions"),
                    mochi_i18n::text("desktop.option.quick_actions_hint"),
                    true,
                ),
                O::new(
                    "mcps",
                    "MCP",
                    mochi_i18n::text("desktop.option.mcp_hint"),
                    false,
                ),
            ],
            Self::Folder => vec![
                O::new(
                    "files",
                    mochi_i18n::text("desktop.option.files"),
                    mochi_i18n::text("desktop.option.files_hint"),
                    true,
                ),
                O::new(
                    "folders",
                    mochi_i18n::text("desktop.option.subfolders"),
                    mochi_i18n::text("desktop.option.subfolders_hint"),
                    true,
                ),
            ],
        }
    }

    pub fn default_page(self) -> Page {
        Page::new(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModuleOption {
    pub key: String,
    pub label: String,
    pub description: String,
    pub default_enabled: bool,
}

/// 卡片上可直接执行轻量动作，还是统一跳转到墨池主窗口。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Interaction {
    Smart,
    OpenOnly,
}

impl Default for Interaction {
    fn default() -> Self {
        Self::Smart
    }
}

impl ModuleOption {
    fn new(key: &str, label: &str, description: &str, default_enabled: bool) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            description: description.into(),
            default_enabled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum Action {
    DesktopUtility(String),
    OpenModule(String),
    OpenFile(String),
    OpenFolderEntry(String),
    ToggleTask { id: String, checked: bool },
    Capture,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
#[derive(Default)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub action: Option<Action>,
    pub checked: Option<bool>,
    pub meta: RowMeta,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ItemStyle {
    pub foreground: Option<u32>,
    pub background: Option<u32>,
}
impl ItemStyle {
    pub fn over(&self, fallback: &Self) -> Self {
        Self {
            foreground: self.foreground.or(fallback.foreground),
            background: self.background.or(fallback.background),
        }
    }
}
pub fn item_key(id: &str, path: &str) -> String {
    if path.is_empty() {
        id.into()
    } else {
        format!("path:{}", crate::paths::to_forward_slashes(path))
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
#[derive(Default)]
pub struct PageSnapshot {
    pub title: String,
    pub subtitle: String,
    pub rows: Vec<Row>,
    pub empty_message: String,
}

impl PageSnapshot {
    pub fn empty(page: &Page) -> Self {
        Self {
            title: page.title.clone(),
            subtitle: page.module.description().into(),
            rows: Vec::new(),
            empty_message: mochi_i18n::message(
                "desktop.page.empty",
                &[("arg1", (page.title).to_string())],
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
#[derive(Default)]
pub struct Snapshot {
    pub generated_at: String,
    pub pages: BTreeMap<String, PageSnapshot>,
}

/// 把数据组件的绑定展开成一个隐藏分页，交给与普通分页相同的提供器读取。
///
/// 返回 `None` 表示该模块没有可列出的条目（时钟、快捷方式、搜索等），组件只显示空状态。
pub fn binding_page(node: &studio::Node) -> Option<Page> {
    let module = Module::from_wire(node.data_module()).filter(|m| {
        !matches!(
            m,
            Module::Custom | Module::Clock | Module::Shortcuts | Module::Folder | Module::Search
        )
    })?;
    let mut page = Page::new(module);
    page.limit = 0;
    if let Some(binding) = &node.data {
        if !binding.options.is_empty() {
            page.options = binding.options.clone();
        }
        page.sources = binding.sources.clone();
        page.limit = binding.limit as usize;
        // 进度要数已完成的条目：即使用户没勾“显示已完成”，也要把它们读进来。
        if binding.display == studio::Display::Progress {
            if module.options().iter().any(|o| o.key == "completed")
                && !page.options.iter().any(|o| o == "completed")
            {
                page.options.push("completed".into());
            }
            page.presentation.completed_behavior = Some(CompletedBehavior::Keep);
        }
    }
    Some(page)
}

pub fn page_key(card_id: &str, page_id: &str) -> String {
    format!("{card_id}/{page_id}")
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct RowMeta {
    pub date: String,
    pub group: String,
    pub icon: String,
    pub path: String,
    pub depth: usize,
    pub directory: bool,
    pub always_detail: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompletedBehavior {
    Hide,
    Strike,
    Keep,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Presentation {
    /// None 表示沿用已有页面上的旧版 `completed` 选项。
    pub completed_behavior: Option<CompletedBehavior>,
    pub show_names: bool,
    pub show_modified: bool,
    pub item_foreground: Option<u32>,
    pub item_background: Option<u32>,
    pub show_checks: bool,
    pub show_icons: bool,
    pub show_extensions: bool,
    pub show_numbers: bool,
    pub show_groups: bool,
    pub heading_size: u8,
    /// 0：日期列表；1：月历；2：自定义分组。
    pub schedule_view: u8,
    pub calendar_expanded: bool,
    pub groups: Vec<ScheduleGroup>,
    pub grid: bool,
    pub grid_lines: bool,
    /// 0 表示贴合配置的行数；否则为 DIP 单元格高度。
    pub grid_height: u16,
    pub columns: u8,
    pub rows: u8,
    pub expand_libraries: bool,
}
impl Default for Presentation {
    fn default() -> Self {
        Self {
            completed_behavior: None,
            show_names: true,
            show_modified: false,
            item_foreground: None,
            item_background: None,
            show_checks: true,
            show_icons: true,
            show_extensions: false,
            show_numbers: false,
            show_groups: true,
            heading_size: 12,
            schedule_view: 0,
            calendar_expanded: true,
            groups: vec![
                ScheduleGroup {
                    name: mochi_i18n::text("desktop.page.overdue").into(),
                    rule: "日期 < 今日".into(),
                },
                ScheduleGroup {
                    name: mochi_i18n::text("desktop.option.todo").into(),
                    rule: "日期 >= 今日".into(),
                },
            ],
            grid: false,
            grid_lines: false,
            grid_height: 96,
            columns: 3,
            rows: 3,
            expand_libraries: false,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleGroup {
    pub name: String,
    pub rule: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct UtilityConfig {
    pub query: String,
}
impl UtilityConfig {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Page {
    #[serde(default, skip_serializing_if = "UtilityConfig::is_default")]
    pub utility: UtilityConfig,
    pub sources: Vec<String>,
    pub item_styles: BTreeMap<String, ItemStyle>,
    pub studio: studio::Studio,
    pub presentation: Presentation,
    pub id: String,
    pub title: String,
    pub module: Module,
    pub options: Vec<String>,
    pub source: Option<String>,
    pub limit: usize,
    #[serde(default, skip_serializing_if = "folder::FolderConfig::is_default")]
    pub folder: folder::FolderConfig,
    #[serde(default)]
    pub interaction: Interaction,
}

impl Page {
    pub fn new(module: Module) -> Self {
        Self {
            utility: UtilityConfig::default(),
            sources: vec![],
            item_styles: BTreeMap::new(),
            studio: {
                let mut s = studio::Studio::default();
                if module == Module::Clock {
                    s.nodes.push(studio::Node::new(studio::Kind::Clock));
                    let mut d = studio::Node::new(studio::Kind::Date);
                    d.y = 3500;
                    d.width = 9000;
                    s.nodes.push(d);
                }
                s
            },
            presentation: Presentation {
                grid: matches!(module, Module::Shortcuts | Module::Folder),
                ..Default::default()
            },
            id: new_id("page"),
            title: module.label().into(),
            module,
            options: module
                .options()
                .into_iter()
                .filter(|option| option.default_enabled)
                .map(|option| option.key)
                .collect(),
            source: None,
            limit: if matches!(
                module,
                Module::Home
                    | Module::Schedule
                    | Module::Knowledge
                    | Module::Recent
                    | Module::Favorites
                    | Module::Document
                    | Module::Shortcuts
                    | Module::Base
                    | Module::Canvas
                    | Module::Exam
                    | Module::Folder
            ) {
                0
            } else {
                DEFAULT_PAGE_LIMIT
            },
            folder: folder::FolderConfig::default(),
            interaction: Interaction::Smart,
        }
    }

    pub fn with_id(module: Module, id: impl Into<String>) -> Self {
        let mut page = Self::new(module);
        page.id = id.into();
        page
    }

    pub fn selected(&self, key: &str) -> bool {
        self.options.iter().any(|option| option == key)
    }

    pub fn completed_behavior(&self) -> CompletedBehavior {
        self.presentation.completed_behavior.unwrap_or_else(|| {
            if self.selected("completed") {
                CompletedBehavior::Keep
            } else {
                CompletedBehavior::Hide
            }
        })
    }
}

impl Default for Page {
    fn default() -> Self {
        Self::new(Module::Home)
    }
}

/// 轻磨砂玻璃：模糊的壁纸透过一层浅色中性色调显现，配深色文字；
/// 绘制时加柔和的玻璃高光和阴影。
pub const GLASS_BACKGROUND: u32 = 0xe9edf1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Appearance {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub capsule: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pre_capsule_edge_dock: bool,
    pub opacity: u8,
    pub corner_radius: u8,
    pub font_size: u8,
    pub font_color: Option<u32>,
    pub background_color: Option<u32>,
    /// 0 = 紧凑，1 = 舒适，2 = 宽敞。
    pub spacing: u8,
    pub show_details: bool,
    pub show_border: bool,
    pub show_separators: bool,
    pub row_padding: u8,
    pub show_single_page_name: bool,
    pub tabs_left: bool,
    /// 0 保持自动导航尺寸；否则为分割轴上的百分比。
    pub tabs_ratio: u8,
    pub tabs_divider: bool,
    pub edge_dock: bool,
    pub dock_speed: u8,
    pub pinned: bool,
    /// 同时显示在墨池主窗口的右侧栏“卡片”面板；隐藏在桌面上的卡片也可以只在侧栏使用。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sidebar: bool,
}
impl Appearance {
    /// 切换胶囊模式：收起时记忆并暂停 `edge_dock`，展开时自动恢复。
    pub fn set_capsule(&mut self, capsule: bool) {
        if capsule && !self.capsule {
            self.pre_capsule_edge_dock = self.edge_dock;
            self.edge_dock = false;
            self.capsule = true;
        } else if !capsule && self.capsule {
            self.capsule = false;
            if self.pre_capsule_edge_dock {
                self.edge_dock = true;
                self.pre_capsule_edge_dock = false;
            }
        }
    }
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            capsule: false,
            pre_capsule_edge_dock: false,
            opacity: 85,
            corner_radius: DEFAULT_CARD_CORNER_RADIUS,
            // 15px 正文配次要信息行，桌面上远看清楚、近看不粗笨。
            font_size: 15,
            font_color: None,
            background_color: Some(GLASS_BACKGROUND),
            spacing: 1,
            show_details: true,
            show_border: false,
            show_separators: true,
            row_padding: 5,
            show_single_page_name: true,
            tabs_left: false,
            tabs_ratio: 0,
            tabs_divider: false,
            edge_dock: false,
            dock_speed: 1,
            pinned: false,
            sidebar: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct CardPlacement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Card {
    pub appearance: Appearance,
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub locked: bool,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// 按显示器拓扑指纹记忆每套屏幕环境下的独立坐标与尺寸（拔插副屏不丢失原排版）。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub display_positions: BTreeMap<String, CardPlacement>,
    pub active_page: String,
    pub pages: Vec<Page>,
}

impl Card {
    pub fn new(title: impl Into<String>, module: Module) -> Self {
        let page = module.default_page();
        Self {
            appearance: Appearance::default(),
            id: new_id("card"),
            title: title.into(),
            enabled: true,
            locked: false,
            x: 24,
            y: 24,
            width: DEFAULT_CARD_WIDTH,
            height: DEFAULT_CARD_HEIGHT,
            display_positions: BTreeMap::new(),
            active_page: page.id.clone(),
            pages: vec![page],
        }
    }

    /// 记录当前卡片在指定显示器拓扑指纹下的几何坐标。
    pub fn remember_topology(&mut self, topology: &str) {
        if topology.is_empty() || topology.len() > 512 || topology.chars().any(char::is_control) {
            return;
        }
        if !self.display_positions.contains_key(topology)
            && self.display_positions.len() >= MAX_DISPLAY_TOPOLOGIES
        {
            if let Some(oldest) = self.display_positions.keys().next().cloned() {
                self.display_positions.remove(&oldest);
            }
        }
        self.display_positions.insert(
            topology.to_owned(),
            CardPlacement {
                x: self.x,
                y: self.y,
                width: self.width,
                height: self.height,
            },
        );
    }

    /// 显示器拓扑切换：先将离开前的坐标存入 `prev_topology`，再恢复 `next_topology` 下的历史坐标（若有）。
    pub fn apply_topology(&mut self, prev_topology: &str, next_topology: &str) -> bool {
        if !prev_topology.is_empty() && prev_topology != next_topology {
            self.remember_topology(prev_topology);
        }
        if let Some(&saved) = self.display_positions.get(next_topology) {
            let changed = (self.x, self.y, self.width, self.height)
                != (saved.x, saved.y, saved.width, saved.height);
            self.x = saved.x;
            self.y = saved.y;
            self.width = saved.width;
            self.height = saved.height;
            return changed;
        }
        false
    }

    pub fn active_page_mut(&mut self) -> Option<&mut Page> {
        self.pages.iter_mut().find(|p| p.id == self.active_page)
    }
    pub fn active_page(&self) -> Option<&Page> {
        self.pages
            .iter()
            .find(|page| page.id == self.active_page)
            .or_else(|| self.pages.first())
    }
}

impl Default for Card {
    fn default() -> Self {
        Self::new(mochi_i18n::text("desktop.card.default_title"), Module::Home)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopConfig {
    pub version: u32,
    #[serde(deserialize_with = "deserialize_cards")]
    pub cards: Vec<Card>,
}

fn deserialize_cards<'de, D>(deserializer: D) -> std::result::Result<Vec<Card>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde_json::Value;

    let mut cards = Vec::<Value>::deserialize(deserializer)?;
    cards.retain_mut(|card| {
        let Some(object) = card.as_object_mut() else {
            return true;
        };
        let Some(pages) = object.get_mut("pages").and_then(Value::as_array_mut) else {
            return true;
        };
        let original_len = pages.len();
        let mut retired_ids = Vec::new();
        pages.retain_mut(|page| {
            if matches!(
                page.get("module").and_then(Value::as_str),
                Some("weather" | "music" | "english")
            ) {
                if let Some(id) = page.get("id").and_then(Value::as_str) {
                    retired_ids.push(id.to_owned());
                }
                return false;
            }
            if let Some(utility) = page.get_mut("utility").and_then(Value::as_object_mut) {
                utility.remove("location");
                utility.remove("mediaSource");
            }
            true
        });
        if pages.is_empty() && original_len != 0 {
            return false;
        }
        let first_id = pages.first().and_then(|page| page.get("id")).cloned();
        if object
            .get("activePage")
            .and_then(Value::as_str)
            .is_some_and(|id| retired_ids.iter().any(|retired| retired == id))
        {
            if let Some(first_id) = first_id {
                object.insert("activePage".into(), first_id);
            }
        }
        true
    });
    cards
        .into_iter()
        .map(|card| serde_json::from_value(card).map_err(serde::de::Error::custom))
        .collect()
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self {
            version: DESKTOP_CARDS_VERSION,
            cards: Vec::new(),
        }
    }
}

impl DesktopConfig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn path(workspace: impl AsRef<Path>) -> PathBuf {
        paths::mochi_dir(workspace).join(DESKTOP_CARDS_FILE_NAME)
    }

    pub fn load(workspace: impl AsRef<Path>) -> Result<Self> {
        Self::load_from_path(Self::path(workspace))
    }

    pub fn load_from_path(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    mochi_i18n::message(
                        "desktop.config.read_failed",
                        &[("arg1", (path.display()).to_string())],
                    )
                })
            }
        };
        if metadata.len() > MAX_CONFIG_BYTES as u64 {
            bail!(mochi_i18n::message(
                "desktop.config.size_limit",
                &[("arg1", (MAX_CONFIG_BYTES).to_string())]
            ));
        }
        let text = fs::read_to_string(path).with_context(|| {
            mochi_i18n::message(
                "desktop.config.read_failed",
                &[("arg1", (path.display()).to_string())],
            )
        })?;
        let mut config: Self = serde_json::from_str(&text).with_context(|| {
            mochi_i18n::message(
                "desktop.config.corrupt",
                &[("arg1", (path.display()).to_string())],
            )
        })?;
        config.migrate_templates();
        config.validate()?;
        Ok(config)
    }

    pub fn save(&self, workspace: impl AsRef<Path>) -> Result<()> {
        self.save_to_path(Self::path(workspace))
    }

    pub fn save_to_path(&self, path: impl AsRef<Path>) -> Result<()> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self)?;
        if bytes.len() > MAX_CONFIG_BYTES {
            bail!(mochi_i18n::message(
                "desktop.config.size_limit",
                &[("arg1", (MAX_CONFIG_BYTES).to_string())]
            ));
        }
        let path = path.as_ref();
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(|| anyhow::anyhow!(mochi_i18n::text("desktop.config.no_parent")))?;
        fs::create_dir_all(parent).with_context(|| {
            mochi_i18n::message(
                "desktop.config.create_directory",
                &[("arg1", (parent.display()).to_string())],
            )
        })?;
        atomic_write(path, &bytes)
    }

    pub fn export_json(&self) -> Result<String> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self)?;
        if bytes.len() > MAX_CONFIG_BYTES {
            bail!(mochi_i18n::message(
                "desktop.config.export_size",
                &[("arg1", (MAX_CONFIG_BYTES).to_string())]
            ));
        }
        String::from_utf8(bytes).context(mochi_i18n::text("desktop.config.invalid_utf8"))
    }

    pub fn import_json(text: &str) -> Result<Self> {
        if text.len() > MAX_CONFIG_BYTES {
            bail!(mochi_i18n::message(
                "desktop.config.import_size",
                &[("arg1", (MAX_CONFIG_BYTES).to_string())]
            ));
        }
        let mut config: Self =
            serde_json::from_str(text).context(mochi_i18n::text("desktop.config.import_format"))?;
        config.migrate_templates();
        config.validate()?;
        for card in &mut config.cards {
            card.enabled = false;
            // 导入的卡片不自动读取数据：侧栏显示同样需要用户在本机明确打开。
            card.appearance.sidebar = false;
            for page in &mut card.pages {
                page.folder.auto_organize = false;
            }
        }
        Ok(config)
    }

    pub fn merge_import(&mut self, text: &str) -> Result<Vec<String>> {
        let mut imported = Self::import_json(text)?;
        regenerate_ids(&mut imported);
        let mut candidate = self.clone();
        let ids = imported
            .cards
            .iter()
            .map(|card| card.id.clone())
            .collect::<Vec<_>>();
        candidate.cards.extend(imported.cards);
        candidate.validate()?;
        *self = candidate;
        Ok(ids)
    }

    pub fn migrate_templates(&mut self) {
        for card in &mut self.cards {
            // 更早的玻璃预设先是蓝色、再是烟熏暗色；统一迁到当前色调。
            if matches!(
                card.appearance.background_color,
                Some(0x1f5a9e | 0x1664c8 | 0x474c54)
            ) {
                card.appearance.background_color = Some(GLASS_BACKGROUND);
            }
            for page in &mut card.pages {
                if page.module == Module::Shortcuts {
                    page.presentation.grid = true;
                    if page.presentation.grid_height == 0 {
                        page.presentation.grid_height = 96;
                    }
                    for node in &mut page.studio.nodes {
                        if node.kind == studio::Kind::Shortcut
                            && (node.foreground.is_some() || node.background.is_some())
                        {
                            page.item_styles
                                .entry(format!("node:{}", node.id))
                                .or_insert(ItemStyle {
                                    foreground: node.foreground,
                                    background: node.background,
                                });
                            node.foreground = None;
                            node.background = None;
                        }
                    }
                }

                if page.module == Module::Home
                    && page
                        .options
                        .iter()
                        .any(|key| matches!(key.as_str(), "today" | "stats"))
                {
                    page.options = Module::Home.default_page().options;
                    page.limit = 0;
                }
                if page.module == Module::Schedule
                    && page.options.iter().any(|key| {
                        matches!(
                            key.as_str(),
                            "today" | "overdue" | "upcoming" | "projects" | "habits"
                        )
                    })
                {
                    page.options = Module::Schedule.default_page().options;
                    page.limit = 0;
                }
                if page.module == Module::Knowledge
                    && page.options.iter().any(|key| key == "recent")
                {
                    page.options.retain(|key| key != "recent");
                    if !page.options.iter().any(|key| key == "libraries") {
                        page.options.push("libraries".into());
                    }
                    page.limit = 0;
                }
            }
        }
    }
}

fn regenerate_ids(config: &mut DesktopConfig) {
    for card in &mut config.cards {
        card.id = new_id("card");
        let old_active = card.active_page.clone();
        let mut active = None;
        let mut page_ids = std::collections::BTreeMap::new();
        for page in &mut card.pages {
            let old_id = page.id.clone();
            page.id = new_id("page");
            page_ids.insert(old_id.clone(), page.id.clone());
            if old_id == old_active {
                active = Some(page.id.clone());
            }
        }
        remap_page_events(card, &page_ids);
        card.active_page = active
            .or_else(|| card.pages.first().map(|page| page.id.clone()))
            .unwrap_or_default();
    }
}

pub fn remap_page_events(card: &mut Card, ids: &BTreeMap<String, String>) {
    for page in &mut card.pages {
        for node in &mut page.studio.nodes {
            for event in &mut node.events {
                if event.action == studio::Action::SwitchPage {
                    if let Some(target) = ids.get(&event.target) {
                        event.target = target.clone();
                    }
                }
            }
        }
    }
}

fn new_id(prefix: &str) -> String {
    let sequence = ID_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!(
        "{prefix}-{}-{sequence}-{}",
        jstime::now_millis(),
        paths::random_base36(8)
    )
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::fs_atomic::write_atomic(path, bytes).with_context(|| {
        mochi_i18n::message(
            "desktop.config.temp_failed",
            &[("arg1", path.display().to_string())],
        )
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod interactive_tests;

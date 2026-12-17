//! 原生命令面板与快速打开：模糊匹配、最近访问、别名和创建候选。

use crate::ui::interaction::{HitList, ScrollState};
use mochi_i18n::text as tr;
use std::path::PathBuf;

use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text::{self, Emphasis};
use super::theme::{self, Palette};
use super::widgets::{FieldLook, TextField};

mod quick_open;
#[cfg(test)]
use quick_open::filter_files;
use quick_open::path_key;
pub use quick_open::{collect_files, FileResult, FileResultKind, FlatFile};

pub const MAX_WIDTH: f32 = 672.0;
fn max_width() -> f32 {
    super::settings_values::number("command.maxWidth", MAX_WIDTH)
}
const RADIUS: f32 = 10.0;
fn radius() -> f32 {
    super::settings_values::number("command.radius", RADIUS)
}
const HEADER_H: f32 = 16.0 + 38.0 + 16.0 + 1.0; // p-4 + 输入框(py-2 + 20 + 边框) + p-4 + border-b
const FOOTER_H: f32 = 8.0 + 16.0 + 8.0 + 1.0;
const GROUP_H: f32 = 8.0 + 16.0 + 8.0;
const ROW_PAD_Y: f32 = 12.0;
fn row_pad_y() -> f32 {
    super::settings_values::number("command.rowPaddingY", ROW_PAD_Y)
}
const ROW_PAD_X: f32 = 16.0;
fn row_pad_x() -> f32 {
    super::settings_values::number("command.rowPaddingX", ROW_PAD_X)
}
const EMPTY_H: f32 = 32.0 + 20.0 + 32.0; // p-8

/// 命令面板里能执行的事。对应 `createDefaultCommands` 的 handlers。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandAction {
    NewFile,
    NewFolder,
    NewLinkFile,
    NewBase,
    ToggleSidebar,
    ToggleSourceMode,
    SplitRight,
    SplitDown,
    PaneAi,
    NextPane,
    CloseSplit,
    QuickOpen,
    GlobalSearch,
    ToggleAiPanel,
    VersionHistory,
    GoHome,
    GoSchedule,
    GoPomodoro,
    GoInbox,
    GoGraph,
    GoTemplates,
    GoWorkflows,
    ToggleTheme,
    ExportPdf,
    ExportShareCard,
    ImportExternalFiles,
    Settings,
}

impl CommandAction {
    pub const fn required_pack(self) -> Option<mochi_core::official_packs::OfficialPackId> {
        use mochi_core::official_packs::OfficialPackId;
        match self {
            Self::GoWorkflows => Some(OfficialPackId::Automations),
            Self::GoPomodoro => Some(OfficialPackId::Pomodoro),
            _ => None,
        }
    }
}

pub struct Command {
    pub label_key: &'static str,
    pub description_key: Option<&'static str>,
    pub icon: Icon,
    pub shortcut: Option<&'static str>,
    pub category_key: &'static str,
    pub action: CommandAction,
}

/// 与 `createDefaultCommands` 同序同文案。
pub const COMMANDS: &[Command] = &[
    Command {
        label_key: "ui.command.action.new_note",
        description_key: Some("ui.command.action.new_note.description"),
        icon: Icon::FILE_TEXT,
        shortcut: Some("Ctrl+N"),
        category_key: "ui.command.category.files",
        action: CommandAction::NewFile,
    },
    Command {
        label_key: "ui.command.action.new_folder",
        description_key: Some("ui.command.action.new_folder.description"),
        icon: Icon::FOLDER_PLUS,
        shortcut: None,
        category_key: "ui.command.category.files",
        action: CommandAction::NewFolder,
    },
    Command {
        label_key: "ui.command.action.new_link_file",
        description_key: Some("ui.command.action.new_link_file.description"),
        icon: Icon::LINK,
        shortcut: None,
        category_key: "ui.command.category.files",
        action: CommandAction::NewLinkFile,
    },
    Command {
        label_key: "ui.command.action.new_base",
        description_key: Some("ui.command.action.new_base.description"),
        icon: Icon::TABLE,
        shortcut: None,
        category_key: "ui.command.category.files",
        action: CommandAction::NewBase,
    },
    Command {
        label_key: "app.import.command_import_files",
        description_key: None,
        icon: Icon::FOLDER_PLUS,
        shortcut: None,
        category_key: "ui.command.category.files",
        action: CommandAction::ImportExternalFiles,
    },
    Command {
        label_key: "ui.command.action.export_pdf",
        description_key: None,
        icon: Icon::FILE_TEXT,
        shortcut: None,
        category_key: "ui.command.category.files",
        action: CommandAction::ExportPdf,
    },
    Command {
        label_key: "ui.command.action.export_share_card",
        description_key: None,
        icon: Icon::SPARKLES,
        shortcut: None,
        category_key: "ui.command.category.files",
        action: CommandAction::ExportShareCard,
    },
    Command {
        label_key: "ui.command.action.toggle_sidebar",
        description_key: None,
        icon: Icon::PANEL_LEFT_CLOSE,
        shortcut: None,
        category_key: "ui.command.category.view",
        action: CommandAction::ToggleSidebar,
    },
    Command {
        label_key: "ui.command.action.toggle_source_mode",
        description_key: Some("ui.command.action.toggle_source_mode.description"),
        icon: Icon::CODE,
        shortcut: None,
        category_key: "ui.command.category.view",
        action: CommandAction::ToggleSourceMode,
    },
    Command {
        label_key: "ui.command.action.split_right",
        description_key: Some("ui.command.action.split_right.description"),
        icon: Icon::PANEL_LEFT_CLOSE,
        shortcut: None,
        category_key: "ui.command.category.view",
        action: CommandAction::SplitRight,
    },
    Command {
        label_key: "ui.command.action.split_down",
        description_key: Some("ui.command.action.split_down.description"),
        icon: Icon::CHEVRON_DOWN,
        shortcut: Some("Ctrl+Alt+↓"),
        category_key: "ui.command.category.view",
        action: CommandAction::SplitDown,
    },
    Command {
        label_key: "ui.command.action.open_ai_pane",
        description_key: None,
        icon: Icon::PLUS,
        shortcut: None,
        category_key: "ui.command.category.view",
        action: CommandAction::PaneAi,
    },
    Command {
        label_key: "ui.command.action.next_pane",
        description_key: None,
        icon: Icon::CHEVRON_RIGHT,
        shortcut: Some("F6"),
        category_key: "ui.command.category.view",
        action: CommandAction::NextPane,
    },
    Command {
        label_key: "ui.command.action.close_pane",
        description_key: Some("ui.command.action.close_pane.description"),
        icon: Icon::X,
        shortcut: Some("Ctrl+Alt+W"),
        category_key: "ui.command.category.view",
        action: CommandAction::CloseSplit,
    },
    Command {
        label_key: "ui.command.action.toggle_theme",
        description_key: None,
        icon: Icon::SUN,
        shortcut: None,
        category_key: "ui.command.category.view",
        action: CommandAction::ToggleTheme,
    },
    Command {
        label_key: "ui.command.action.quick_open",
        description_key: Some("ui.command.action.quick_open.description"),
        icon: Icon::SEARCH,
        shortcut: Some("Ctrl+P"),
        category_key: "ui.command.category.navigation",
        action: CommandAction::QuickOpen,
    },
    Command {
        label_key: "ui.command.action.global_search",
        description_key: Some("ui.command.action.global_search.description"),
        icon: Icon::SEARCH,
        shortcut: Some("Ctrl+Shift+F"),
        category_key: "ui.command.category.navigation",
        action: CommandAction::GlobalSearch,
    },
    Command {
        label_key: "ui.command.action.go_home",
        description_key: None,
        icon: Icon::HOME,
        shortcut: None,
        category_key: "ui.command.category.navigation",
        action: CommandAction::GoHome,
    },
    Command {
        label_key: "ui.command.action.go_schedule",
        description_key: None,
        icon: Icon::CALENDAR,
        shortcut: None,
        category_key: "ui.command.category.navigation",
        action: CommandAction::GoSchedule,
    },
    Command {
        label_key: "ui.chrome.panel.pomodoro",
        description_key: None,
        icon: Icon::TIMER,
        shortcut: None,
        category_key: "ui.command.category.navigation",
        action: CommandAction::GoPomodoro,
    },
    Command {
        label_key: "ui.command.action.go_inbox",
        description_key: None,
        icon: Icon::INBOX,
        shortcut: None,
        category_key: "ui.command.category.navigation",
        action: CommandAction::GoInbox,
    },
    Command {
        label_key: "ui.command.action.go_graph",
        description_key: None,
        icon: Icon::NETWORK,
        shortcut: None,
        category_key: "ui.command.category.navigation",
        action: CommandAction::GoGraph,
    },
    Command {
        label_key: "ui.command.action.go_templates",
        description_key: None,
        icon: Icon::LAYOUT_GRID,
        shortcut: None,
        category_key: "ui.command.category.navigation",
        action: CommandAction::GoTemplates,
    },
    Command {
        label_key: "ui.command.action.go_workflows",
        description_key: None,
        icon: Icon::GIT_BRANCH,
        shortcut: None,
        category_key: "ui.command.category.navigation",
        action: CommandAction::GoWorkflows,
    },
    Command {
        label_key: "ui.command.action.toggle_ai",
        description_key: None,
        icon: Icon::SPARKLES,
        shortcut: Some("Ctrl+J"),
        category_key: "ui.command.category.ai",
        action: CommandAction::ToggleAiPanel,
    },
    Command {
        label_key: "ui.command.action.version_history",
        description_key: Some("ui.command.action.version_history.description"),
        icon: Icon::HISTORY,
        shortcut: None,
        category_key: "ui.command.category.version_control",
        action: CommandAction::VersionHistory,
    },
    Command {
        label_key: "ui.command.action.settings",
        description_key: Some("ui.command.action.settings.description"),
        icon: Icon::SETTINGS,
        shortcut: None,
        category_key: "ui.command.category.settings",
        action: CommandAction::Settings,
    },
];

/// 命令过滤：返回 `COMMANDS` 的下标，按分数降序（空查询保持原序）。
pub fn filter_commands(query: &str) -> Vec<usize> {
    let packs = super::settings_values::installed_packs();
    let allowed = |c: &Command| {
        c.action
            .required_pack()
            .is_none_or(|pack| packs.supports(pack))
    };
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return COMMANDS
            .iter()
            .enumerate()
            .filter_map(|(i, c)| allowed(c).then_some(i))
            .collect();
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut scored: Vec<(usize, i32)> = COMMANDS
        .iter()
        .enumerate()
        .filter(|(_, c)| allowed(c))
        .filter_map(|(i, c)| {
            let label = tr(c.label_key).to_lowercase();
            let label_alias = [
                mochi_i18n::text_in("zh-CN", c.label_key),
                mochi_i18n::text_in("en", c.label_key),
            ]
            .join(" ")
            .to_lowercase();
            let desc = c.description_key.map(tr).unwrap_or("").to_lowercase();
            let desc_alias = c
                .description_key
                .map(|key| {
                    format!(
                        "{} {}",
                        mochi_i18n::text_in("zh-CN", key),
                        mochi_i18n::text_in("en", key)
                    )
                    .to_lowercase()
                })
                .unwrap_or_default();
            let cat = tr(c.category_key).to_lowercase();
            let cat_alias = format!(
                "{} {}",
                mochi_i18n::text_in("zh-CN", c.category_key),
                mochi_i18n::text_in("en", c.category_key)
            )
            .to_lowercase();
            let mut score = 0;
            for w in &words {
                if label.contains(w) || label_alias.contains(w) {
                    score += if label.starts_with(w) { 10 } else { 5 };
                }
                if desc.contains(w) || desc_alias.contains(w) {
                    score += 2;
                }
                if cat.contains(w) || cat_alias.contains(w) {
                    score += 1;
                }
                if is_subsequence(w, &label) {
                    score += 3;
                }
            }
            (score > 0).then_some((i, score))
        })
        .collect();
    // 稳定排序：同分保持原序（JS 的 sort 也是稳定的）
    scored.sort_by_key(|b| std::cmp::Reverse(b.1));
    scored.into_iter().map(|(i, _)| i).collect()
}

/// 插件贡献的命令。索引 `COMMANDS.len() + i` 指向 `State::extra[i]`。
#[derive(Debug, Clone, PartialEq)]
pub struct ExtraCommand {
    pub id: String,
    pub title: String,
    pub category: String,
    pub description: String,
}

/// 分组标题前缀：带此前缀的是插件提供的原文，不经过翻译。
pub const LITERAL_GROUP: &str = "@plugin:";

/// 内置命令与插件命令一起过滤。内置命令保持原有排序规则，插件命令按匹配度排在其后。
pub fn filter_all(query: &str, extra: &[ExtraCommand]) -> Vec<usize> {
    let mut out = filter_commands(query);
    let q = query.trim().to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let mut scored: Vec<(usize, i32)> = extra
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let label = c.title.to_lowercase();
            let hay = format!("{label} {} {} {}", c.description, c.category, c.id).to_lowercase();
            let mut score = 0;
            for w in &words {
                if label.contains(w) {
                    score += if label.starts_with(w) { 10 } else { 5 };
                } else if hay.contains(w) {
                    score += 2;
                } else if is_subsequence(w, &label) {
                    score += 1;
                } else {
                    return None;
                }
            }
            Some((COMMANDS.len() + i, score))
        })
        .collect();
    scored.sort_by_key(|b| std::cmp::Reverse(b.1));
    out.extend(scored.into_iter().map(|(i, _)| i));
    out
}

fn is_subsequence(needle: &str, hay: &str) -> bool {
    let mut it = hay.chars();
    needle.chars().all(|c| it.any(|h| h == c))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Commands,
    Files,
}

pub struct State {
    pub mode: Mode,
    pub query: TextField,
    pub selected: usize,
    pub scroll: f32,
    /// 快速打开：工作区全部文件（打开时扫一次）与最近打开（标签页路径）。
    pub files: Vec<FlatFile>,
    pub recent: Vec<PathBuf>,
    /// 新建候选的根目录。创建动作由 app 层处理。
    pub creation_root: Option<PathBuf>,
    /// 输入没有扩展名时使用的默认扩展名（包含点号）。
    pub creation_extension: String,
    /// 文件清单仍在后台加载或刷新。
    pub loading: bool,
    /// 文件清单或别名索引加载错误。
    pub error: Option<String>,
    /// 打开面板时快照的插件命令。
    pub extra: Vec<ExtraCommand>,
    /// C-008：macOS 上做不了的命令 → 置灰（回车不执行）。
    pub disabled: Vec<CommandAction>,
}

impl State {
    pub fn new(mode: Mode) -> State {
        let mut query = TextField::localized(match mode {
            Mode::Commands => "ui.command.placeholder.commands",
            Mode::Files => "ui.command.placeholder.files",
        });
        query.style = TextStyle::Label;
        State {
            mode,
            query,
            selected: 0,
            scroll: 0.0,
            files: Vec::new(),
            recent: Vec::new(),
            creation_root: None,
            creation_extension: ".md".to_owned(),
            loading: false,
            error: None,
            extra: Vec::new(),
            disabled: Vec::new(),
        }
    }

    /// 命令索引对应的插件命令（内置命令返回 `None`）。
    pub fn extra_command(&self, index: usize) -> Option<&ExtraCommand> {
        index
            .checked_sub(COMMANDS.len())
            .and_then(|i| self.extra.get(i))
    }

    /// 当前可显示的快速打开结果。只克隆至多 50 个目录命中和一个创建候选。
    pub fn file_results(&self) -> Vec<FileResult> {
        quick_open::file_results(
            &self.files,
            &self.recent,
            self.query.text(),
            self.creation_root.as_deref(),
            &self.creation_extension,
            self.loading,
        )
    }

    /// 当前可选项个数。
    pub fn item_count(&self) -> usize {
        match self.mode {
            Mode::Commands => filter_all(self.query.text(), &self.extra).len(),
            Mode::Files => self.file_results().len(),
        }
    }

    pub fn move_selection(&mut self, delta: i32) {
        let n = self.item_count();
        if n == 0 {
            self.selected = 0;
            return;
        }
        self.selected = (self.selected as i32 + delta).clamp(0, n as i32 - 1) as usize;
    }

    /// 查询变化后，选中项回到第一项。
    pub fn query_changed(&mut self) {
        self.selected = 0;
        self.scroll = 0.0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Backdrop,
    Inside,
    Input,
    Row(usize),
}

/// 列表里的一行：分组标题或条目。
#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    Group(String),
    Command(usize),
    File(usize),
    Empty(String),
    Info(String),
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub card: Rect,
    pub input: Rect,
    pub list: Rect,
    pub footer: Rect,
    /// `(矩形, 行)` 列表，坐标已计入当前滚动偏移。
    pub rows: Vec<(Rect, RowKind)>,
    pub entries: Vec<(Rect, Hit)>,
    pub content_height: f32,
    /// 这次排版对应的命令下标 / 快速打开候选，画的时候要用。
    pub commands: Vec<usize>,
    pub file_results: Vec<FileResult>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        HitList::new(&self.entries)
            .last_at(x, y)
            .map(|(_, h)| *h)
            .unwrap_or(Hit::Backdrop)
    }
    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.list.height()).max_offset()
    }
    /// 第 `i` 个条目的矩形（未滚动时的内容坐标）。让选中项滚进视野要用。
    pub fn item_rect(&self, i: usize) -> Option<Rect> {
        self.rows
            .iter()
            .find(|(_, k)| matches!(k, RowKind::Command(j) | RowKind::File(j) if *j == i))
            .map(|(r, _)| *r)
    }
}

fn row_height(has_description: bool) -> f32 {
    row_pad_y() + 20.0 + if has_description { 16.0 } else { 0.0 } + row_pad_y()
}

fn quick_open_footer_height(width: f32) -> f32 {
    let available = width - row_pad_x() * 2.0;
    let left = text::measure(tr("ui.command.footer.select_close"), TextStyle::Caption);
    let right = text::measure(
        tr("ui.command.footer.quick_open_measure"),
        TextStyle::Caption,
    );
    let split = text::measure(tr("ui.command.footer.split"), TextStyle::Caption);
    if left + right + 12.0 <= available {
        FOOTER_H
    } else if split <= available {
        // 三行提示在窄窗口中各自留出完整宽度，避免隐藏拆分快捷键。
        16.0 + 16.0 * 3.0 + 1.0
    } else {
        // 极窄窗口中把右侧拆分的快捷键与动作名称分行显示。
        16.0 + 16.0 * 4.0 + 1.0
    }
}

fn has_recent_inventory(files: &[FlatFile], recent: &[PathBuf]) -> bool {
    recent.iter().any(|path| {
        files
            .iter()
            .any(|file| path_key(&file.path) == path_key(path))
    })
}

pub fn layout(viewport: Rect, state: &State) -> Layout {
    let mut lay = Layout::default();
    if viewport.is_empty() {
        return lay;
    }
    let margin = if viewport.width() >= 272.0 {
        16.0
    } else {
        (viewport.width() * 0.04).max(4.0)
    };
    let width = max_width().min((viewport.width() - margin * 2.0).max(0.0));
    let left = viewport.left + (viewport.width() - width) / 2.0;
    let top = viewport.top + viewport.height() * 0.2;
    let footer_h = match state.mode {
        Mode::Commands => FOOTER_H,
        Mode::Files => quick_open_footer_height(width),
    };
    let max_list = match state.mode {
        Mode::Commands => 500.0,
        Mode::Files => 400.0_f32.min((viewport.bottom - top - HEADER_H - footer_h - 16.0).max(0.0)),
    };
    let query = state.query.text();
    let showing_groups = query.trim().is_empty();

    // 先算内容
    let mut rows: Vec<(f32, RowKind)> = Vec::new(); // (高度, 行)
    match state.mode {
        Mode::Commands => {
            lay.commands = filter_all(query, &state.extra);
            if lay.commands.is_empty() {
                rows.push((
                    EMPTY_H,
                    RowKind::Empty(tr("ui.command.empty.commands").to_owned()),
                ));
            } else {
                let mut last_cat: Option<String> = None;
                for &ci in &lay.commands {
                    let (group, described) = match state.extra_command(ci) {
                        Some(extra) => (
                            format!("{LITERAL_GROUP}{}", extra.category),
                            !extra.description.is_empty(),
                        ),
                        None => (
                            COMMANDS[ci].category_key.to_owned(),
                            COMMANDS[ci].description_key.is_some(),
                        ),
                    };
                    if showing_groups && last_cat.as_deref() != Some(group.as_str()) {
                        rows.push((GROUP_H, RowKind::Group(group.clone())));
                        last_cat = Some(group);
                    }
                    rows.push((row_height(described), RowKind::Command(ci)));
                }
            }
        }
        Mode::Files => {
            lay.file_results = state.file_results();
            if lay.file_results.is_empty() {
                let msg = if state.loading {
                    tr("ui.command.loading.files").to_owned()
                } else if let Some(error) = &state.error {
                    mochi_i18n::message(
                        "ui.command.error.files_unavailable",
                        &[("error", error.clone())],
                    )
                } else if query.trim().is_empty() {
                    tr("ui.command.empty.files").to_owned()
                } else {
                    tr("ui.command.empty.file_matches").to_owned()
                };
                rows.push((EMPTY_H, RowKind::Empty(msg)));
            } else {
                if showing_groups {
                    let title = if has_recent_inventory(&state.files, &state.recent) {
                        "ui.command.group.recent"
                    } else {
                        "ui.command.group.all_files"
                    };
                    rows.push((GROUP_H, RowKind::Group(title.to_owned())));
                }
                for (i, result) in lay.file_results.iter().enumerate() {
                    let has_description = match &result.kind {
                        FileResultKind::Existing => result.file.relative != result.file.name,
                        FileResultKind::Alias(_) | FileResultKind::Create => true,
                    };
                    rows.push((row_height(has_description), RowKind::File(i)));
                }
            }
            if !lay.file_results.is_empty() {
                if state.loading {
                    rows.push((
                        GROUP_H,
                        RowKind::Info(tr("ui.command.loading.index").to_owned()),
                    ));
                } else if let Some(error) = &state.error {
                    rows.push((
                        GROUP_H,
                        RowKind::Info(mochi_i18n::message(
                            "ui.command.error.incomplete_index",
                            &[("error", error.clone())],
                        )),
                    ));
                }
            }
        }
    }
    let content_height: f32 = rows.iter().map(|(h, _)| *h).sum();
    let list_h = content_height.min(max_list);
    let card = Rect::new(left, top, left + width, top + HEADER_H + list_h + footer_h);
    lay.card = card;
    lay.input = Rect::new(
        card.left + 16.0,
        card.top + 16.0,
        card.right - 16.0,
        card.top + 16.0 + 38.0,
    );
    lay.list = Rect::new(
        card.left,
        card.top + HEADER_H,
        card.right,
        card.top + HEADER_H + list_h,
    );
    lay.footer = Rect::new(card.left, lay.list.bottom, card.right, card.bottom);
    lay.content_height = content_height;
    lay.entries.push((card, Hit::Inside));
    lay.entries.push((lay.input, Hit::Input));

    let mut y = lay.list.top - state.scroll;
    let mut item_index = 0usize;
    for (h, kind) in rows {
        let r = Rect::new(card.left, y, card.right, y + h);
        if matches!(kind, RowKind::Command(_) | RowKind::File(_)) {
            // 只有落在列表可视区里的才可点
            if r.bottom > lay.list.top && r.top < lay.list.bottom {
                let clipped = Rect::new(
                    r.left,
                    r.top.max(lay.list.top),
                    r.right,
                    r.bottom.min(lay.list.bottom),
                );
                lay.entries.push((clipped, Hit::Row(item_index)));
            }
            item_index += 1;
        }
        lay.rows.push((r, kind));
        y += h;
    }
    lay
}

pub fn paint(list: &mut DrawList, viewport: Rect, lay: &Layout, state: &mut State, p: &Palette) {
    // bg-black/50
    list.modal_overlay(viewport, p);
    let card = lay.card;
    // shadow-2xl
    list.rounded_rect(
        Rect::new(card.left, card.top + 12.0, card.right, card.bottom + 12.0),
        radius() + 4.0,
        theme::mix(0x000000, p.background, 0.10),
    );
    list.rounded_rect(card, radius(), p.surface);
    list.hline(card.left, card.right, card.top + HEADER_H - 1.0, p.border);
    let look = FieldLook {
        radius: 4.0,
        background: Some(p.background),
        border: Some(p.border),
        focus_ring: Some(p.accent),
        padding_left: 12.0,
        padding_right: 12.0,
        leading_icon: None,
    };
    state.query.paint(list, lay.input, true, p, look);

    // 列表
    list.push_clip(lay.list);
    let mut item_index = 0usize;
    for (r, kind) in &lay.rows {
        if r.bottom < lay.list.top || r.top > lay.list.bottom {
            if matches!(kind, RowKind::Command(_) | RowKind::File(_)) {
                item_index += 1;
            }
            continue;
        }
        match kind {
            RowKind::Group(title) => {
                list.rect(*r, p.background);
                let text_rect = Rect::new(
                    r.left + row_pad_x(),
                    r.top + 8.0,
                    r.right - row_pad_x(),
                    r.bottom - 8.0,
                );
                if state.mode == Mode::Files {
                    let icon = if title == "ui.command.group.recent" {
                        Icon::CLOCK
                    } else {
                        Icon::FOLDER_OPEN
                    };
                    list.icon_centered(
                        Rect::new(
                            text_rect.left,
                            text_rect.top,
                            text_rect.left + 12.0,
                            text_rect.bottom,
                        ),
                        icon,
                        12.0,
                        p.muted,
                    );
                    list.text_run(
                        Rect::new(
                            text_rect.left + 20.0,
                            text_rect.top,
                            text_rect.right,
                            text_rect.bottom,
                        ),
                        tr(title),
                        TextStyle::Caption,
                        p.muted,
                        Align::Leading,
                        Emphasis::Bold,
                    );
                } else {
                    list.text_run(
                        text_rect,
                        title
                            .strip_prefix(LITERAL_GROUP)
                            .unwrap_or_else(|| tr(title)),
                        TextStyle::Caption,
                        p.muted,
                        Align::Leading,
                        Emphasis::Bold,
                    );
                }
            }
            RowKind::Empty(msg) => {
                list.text_aligned(*r, msg.clone(), TextStyle::Body, p.muted, Align::Center);
            }
            RowKind::Info(msg) => {
                let info_rect = Rect::new(
                    r.left + row_pad_x(),
                    r.top + 8.0,
                    r.right - row_pad_x(),
                    r.bottom - 8.0,
                );
                list.text(info_rect, msg.clone(), TextStyle::Caption, p.muted);
            }
            RowKind::Command(ci) if state.extra_command(*ci).is_some() => {
                let selected = item_index == state.selected;
                paint_row_bg(list, *r, selected, p);
                let c = state.extra_command(*ci).expect("plugin command");
                let icon_rect = Rect::new(
                    r.left + row_pad_x(),
                    r.top,
                    r.left + row_pad_x() + 18.0,
                    r.bottom,
                );
                list.icon_centered(icon_rect, Icon::PUZZLE, 18.0, p.foreground);
                let text_left = icon_rect.right + 12.0;
                let right = r.right - row_pad_x();
                list.text_run(
                    Rect::new(
                        text_left,
                        r.top + row_pad_y(),
                        right,
                        r.top + row_pad_y() + 20.0,
                    ),
                    c.title.clone(),
                    TextStyle::Label,
                    p.foreground,
                    Align::Leading,
                    Emphasis::Bold,
                );
                if !c.description.is_empty() {
                    list.text(
                        Rect::new(
                            text_left,
                            r.top + row_pad_y() + 20.0,
                            right,
                            r.top + row_pad_y() + 36.0,
                        ),
                        c.description.clone(),
                        TextStyle::Caption,
                        p.muted,
                    );
                }
                item_index += 1;
            }
            RowKind::Command(ci) => {
                let selected = item_index == state.selected;
                let disabled = state.disabled.contains(&COMMANDS[*ci].action);
                paint_row_bg(list, *r, selected && !disabled, p);
                let c = &COMMANDS[*ci];
                let icon_rect = Rect::new(
                    r.left + row_pad_x(),
                    r.top,
                    r.left + row_pad_x() + 18.0,
                    r.bottom,
                );
                list.icon_centered(
                    icon_rect,
                    c.icon,
                    18.0,
                    if disabled { p.muted } else { p.foreground },
                );
                let text_left = icon_rect.right + 12.0;
                let mut right = r.right - row_pad_x();
                if let Some(sc) = c.shortcut {
                    let w = text::measure(sc, TextStyle::Mono) + 16.0;
                    let badge = Rect::new(
                        right - w,
                        r.top + (r.height() - 24.0) / 2.0,
                        right,
                        r.top + (r.height() + 24.0) / 2.0,
                    );
                    list.rounded_rect(badge, 4.0, p.background);
                    list.text_aligned(
                        badge,
                        sc.to_owned(),
                        TextStyle::Mono,
                        p.muted,
                        Align::Center,
                    );
                    right = badge.left - 12.0;
                }
                list.text_run(
                    Rect::new(
                        text_left,
                        r.top + row_pad_y(),
                        right,
                        r.top + row_pad_y() + 20.0,
                    ),
                    tr(c.label_key),
                    TextStyle::Label,
                    if disabled { p.muted } else { p.foreground },
                    Align::Leading,
                    Emphasis::Bold,
                );
                if let Some(d) = c.description_key {
                    list.text(
                        Rect::new(
                            text_left,
                            r.top + row_pad_y() + 20.0,
                            right,
                            r.top + row_pad_y() + 36.0,
                        ),
                        tr(d),
                        TextStyle::Caption,
                        p.muted,
                    );
                }
                item_index += 1;
            }
            RowKind::File(fi) => {
                let selected = item_index == state.selected;
                paint_row_bg(list, *r, selected, p);
                let result = &lay.file_results[*fi];
                let f = &result.file;
                let icon_rect = Rect::new(
                    r.left + row_pad_x(),
                    r.top,
                    r.left + row_pad_x() + 16.0,
                    r.bottom,
                );
                let (icon, color) = match &result.kind {
                    FileResultKind::Create => (Icon::FILE_PLUS, p.accent),
                    FileResultKind::Alias(_) => (Icon::SEARCH, p.accent),
                    FileResultKind::Existing if f.is_link => (Icon::LINK, p.accent),
                    FileResultKind::Existing
                        if f.name.to_lowercase().ends_with(".md")
                            || f.name.to_lowercase().ends_with(".mc") =>
                    {
                        (Icon::FILE, p.foreground)
                    }
                    FileResultKind::Existing => (Icon::FOLDER_OPEN, p.muted),
                };
                list.icon_centered(icon_rect, icon, 16.0, color);
                let text_left = icon_rect.right + 12.0;
                let mut right = r.right - row_pad_x();
                if selected {
                    let hint = if matches!(&result.kind, FileResultKind::Create) {
                        tr("ui.command.footer.create")
                    } else {
                        tr("ui.command.footer.open")
                    };
                    let w = text::measure(hint, TextStyle::Caption);
                    list.text(
                        Rect::new(right - w, r.top, right, r.bottom),
                        hint,
                        TextStyle::Caption,
                        p.muted,
                    );
                    right -= w + 12.0;
                }
                list.push_clip(Rect::new(text_left, r.top, right, r.bottom));
                let (title, subtitle) = match &result.kind {
                    FileResultKind::Existing => (
                        f.name.as_str(),
                        (f.relative != f.name).then_some(f.relative.as_str()),
                    ),
                    FileResultKind::Alias(alias) => (alias.as_str(), Some(f.relative.as_str())),
                    FileResultKind::Create => (
                        tr("ui.command.result.create_note"),
                        Some(f.relative.as_str()),
                    ),
                };
                list.text_run(
                    Rect::new(
                        text_left,
                        r.top + row_pad_y(),
                        right,
                        r.top + row_pad_y() + 20.0,
                    ),
                    title.to_owned(),
                    TextStyle::Label,
                    p.foreground,
                    Align::Leading,
                    Emphasis::Bold,
                );
                if let Some(subtitle) = subtitle {
                    list.text(
                        Rect::new(
                            text_left,
                            r.top + row_pad_y() + 20.0,
                            right,
                            r.top + row_pad_y() + 36.0,
                        ),
                        subtitle.to_owned(),
                        TextStyle::Caption,
                        p.muted,
                    );
                }
                list.pop_clip();
                item_index += 1;
            }
        }
    }
    list.pop_clip();

    // 页脚
    list.rect(lay.footer, p.background);
    list.hline(card.left, card.right, lay.footer.top, p.border);
    let f = Rect::new(
        lay.footer.left + row_pad_x(),
        lay.footer.top + 8.0,
        lay.footer.right - row_pad_x(),
        lay.footer.bottom - 8.0,
    );
    match state.mode {
        Mode::Commands => {
            list.text(
                f,
                tr("ui.command.footer.select"),
                TextStyle::Caption,
                p.muted,
            );
            list.text_aligned(
                f,
                tr("ui.command.footer.run_close"),
                TextStyle::Caption,
                p.muted,
                Align::Trailing,
            );
        }
        Mode::Files if lay.footer.height() <= FOOTER_H => {
            list.text(
                f,
                tr("ui.command.footer.select_close"),
                TextStyle::Caption,
                p.muted,
            );
            let enter = lay
                .file_results
                .get(state.selected)
                .is_some_and(|result| matches!(&result.kind, FileResultKind::Create));
            let open_hint = tr(if enter {
                "ui.command.footer.open_or_create"
            } else {
                "ui.command.footer.open"
            });
            let right_text = mochi_i18n::message(
                "ui.command.footer.quick_open",
                &[("action", open_hint.to_owned())],
            );
            list.text_aligned(f, right_text, TextStyle::Caption, p.muted, Align::Trailing);
        }
        Mode::Files if lay.footer.height() <= 65.0 => {
            let enter = lay
                .file_results
                .get(state.selected)
                .is_some_and(|result| matches!(&result.kind, FileResultKind::Create));
            let enter_text = if enter {
                tr("ui.command.footer.create")
            } else {
                tr("ui.command.footer.open")
            };
            let line_h = 16.0;
            let line = |index: f32| {
                Rect::new(
                    f.left,
                    f.top + index * line_h,
                    f.right,
                    f.top + (index + 1.0) * line_h,
                )
            };
            list.text(
                line(0.0),
                tr("ui.command.footer.select_close"),
                TextStyle::Caption,
                p.muted,
            );
            list.text_aligned(
                line(0.0),
                enter_text,
                TextStyle::Caption,
                p.muted,
                Align::Trailing,
            );
            list.text_aligned(
                line(1.0),
                tr("ui.command.footer.new_tab"),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
            list.text_aligned(
                line(2.0),
                tr("ui.command.footer.split"),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        }
        Mode::Files => {
            let enter = lay
                .file_results
                .get(state.selected)
                .is_some_and(|result| matches!(&result.kind, FileResultKind::Create));
            let enter_text = if enter {
                tr("ui.command.footer.create")
            } else {
                tr("ui.command.footer.open")
            };
            let line_h = 16.0;
            let line = |index: f32| {
                Rect::new(
                    f.left,
                    f.top + index * line_h,
                    f.right,
                    f.top + (index + 1.0) * line_h,
                )
            };
            list.text(
                line(0.0),
                tr("ui.command.footer.select_close"),
                TextStyle::Caption,
                p.muted,
            );
            list.text_aligned(
                line(0.0),
                enter_text,
                TextStyle::Caption,
                p.muted,
                Align::Trailing,
            );
            list.text_aligned(
                line(1.0),
                tr("ui.command.footer.new_tab"),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
            list.text_aligned(
                line(2.0),
                "Ctrl+Shift+Enter",
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
            list.text_aligned(
                line(3.0),
                tr("ui.command.footer.split_right"),
                TextStyle::Caption,
                p.muted,
                Align::Center,
            );
        }
    }
}

fn paint_row_bg(list: &mut DrawList, r: Rect, selected: bool, p: &Palette) {
    if !selected {
        return;
    }
    let pill = Rect::new(r.left + 6.0, r.top + 1.0, r.right - 6.0, r.bottom - 1.0);
    list.rounded_rect(
        pill,
        theme::RADIUS_CONTROL,
        p.selection_background_on(p.surface),
    );
    list.rounded_rect(
        Rect::new(
            pill.left + 3.0,
            pill.top + 6.0,
            pill.left + 6.0,
            pill.bottom - 6.0,
        ),
        1.5,
        p.accent,
    );
}

#[cfg(test)]
mod tests;

//! 定义首页仪表板及其文档、日程和会话条目。
use super::*;

/// 宿主一次性传入数据，首页不逐帧读盘；列表顺序由宿主决定。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dashboard {
    pub recent_documents: Vec<DashboardDocument>,
    pub favorite_documents: Vec<DashboardDocument>,
    pub inbox_items: Vec<DashboardInboxItem>,
    pub libraries: Vec<DashboardLibrary>,
    pub ai_sessions: Vec<DashboardSession>,
    pub schedule_items: Vec<DashboardScheduleItem>,
    /// 当前工作区内真实的固定时间冲突数量。
    pub schedule_conflict_count: usize,
    /// 今天的负载等级：`low` / `medium` / `high`。
    pub schedule_risk: String,
    pub journal: DashboardJournal,
    pub graph: DashboardGraph,
}

/// 首页文档入口。`path` 是工作区内的绝对路径，Action 使用列表下标，
/// 供给侧在处理 Action 时按同一份 Dashboard 取回路径。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DashboardDocument {
    pub path: PathBuf,
    pub title: String,
    /// 库名 / 父目录等一行辅助信息。
    pub subtitle: String,
    pub mtime_ms: i64,
    pub favorite: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DashboardInboxItem {
    pub id: String,
    pub content: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DashboardLibrary {
    pub id: String,
    pub name: String,
    pub type_name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DashboardSession {
    pub id: String,
    pub title: String,
    pub updated_at_ms: i64,
    pub message_count: usize,
    pub pinned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DashboardScheduleItem {
    pub id: String,
    pub title: String,
    pub time_label: String,
    pub status: String,
    pub kind: String,
    pub priority: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DashboardJournal {
    /// 由供给侧传入；新建日记应使用 `<workspace>/日记/<YYYY-MM-DD>.md`。
    pub path: PathBuf,
    pub date: String,
    pub exists: bool,
    pub words: usize,
    pub excerpt: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DashboardGraph {
    pub local_link_count: i64,
    pub nodes: Vec<DashboardGraphNode>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DashboardGraphNode {
    pub path: PathBuf,
    pub title: String,
    pub link_count: i64,
}

/// 首页所有可点击入口的结果。
///
/// 下标 Action（文档、库、图谱节点）对应传入 Dashboard 中的原始列表下标；
/// 列表可以比首页显示的数量长，首页只显示前几项。宿主负责把 Action
/// 转换为切换视图、打开文件或启动对应的窗口。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    NewNote,
    OpenAi,
    NewJournal,
    ImportFile,
    Capture,
    OpenRecentView,
    OpenFavoritesView,
    OpenInbox,
    OpenSchedule,
    OpenPomodoro,
    OpenScheduleItem(String),
    ToggleScheduleItem(String),
    OpenJournal,
    OpenDailyNote(String),
    OpenRecent(usize),
    OpenFavorite(usize),
    OpenLibraries,
    OpenLibrary(usize),
    OpenAiSession(String),
    OpenGraphNode(usize),
    OpenIsolatedGraph,
    OpenTemplates,
    OpenMarketplace,
    OpenAutomations,
    OpenDesktopCards,
}

/// 卡片之间的间距。
pub(super) fn gap() -> f32 {
    crate::ui::settings_values::number("dashboard.panelGap", 16.0)
}

/// 卡片内边距。
pub(super) fn panel_padding() -> f32 {
    crate::ui::settings_values::number("dashboard.panelPadding", 20.0)
}

/// 今日指标条的高度：标签、数值、对比和迷你趋势。
pub(super) fn tile_height() -> f32 {
    crate::ui::settings_values::number("dashboard.statCardHeight", 112.0)
}

/// 柱状图绘图区高度；日期轴另外占用空间。
pub(super) fn chart_height() -> f32 {
    crate::ui::settings_values::number("dashboard.chartHeight", 140.0)
}

/// 年度足迹每格的最大边长：窄窗口会缩小，宽窗口不会超过它。
pub(super) fn heat_cell() -> f32 {
    crate::ui::settings_values::number("dashboard.heatCellSize", 13.0)
}

pub(super) fn heat_gap() -> f32 {
    crate::ui::settings_values::number("dashboard.heatCellGap", 3.0)
}

/// 标题区快捷操作按钮的高度。
pub(super) fn action_height() -> f32 {
    crate::ui::settings_values::number("dashboard.actionHeight", 36.0)
}

pub(super) fn document_row_height() -> f32 {
    crate::ui::settings_values::number("dashboard.documentRowHeight", 48.0)
}

pub(super) fn inbox_row_height() -> f32 {
    crate::ui::settings_values::number("dashboard.inboxRowHeight", 48.0)
}

pub(super) fn session_row_height() -> f32 {
    crate::ui::settings_values::number("dashboard.sessionRowHeight", 44.0)
}

pub(super) fn schedule_row_height() -> f32 {
    crate::ui::settings_values::number("dashboard.scheduleRowHeight", 48.0)
}

pub(super) fn journal_height() -> f32 {
    crate::ui::settings_values::number("dashboard.journalHeight", 126.0)
}

pub(super) fn graph_row_height() -> f32 {
    crate::ui::settings_values::number("dashboard.graphRowHeight", 42.0)
}

pub(super) fn column_gap() -> f32 {
    crate::ui::settings_values::number("dashboard.columnGap", 20.0)
}

/// 宽屏右栏（今天）的宽度。
pub(super) fn side_width() -> f32 {
    crate::ui::settings_values::number("dashboard.sideWidth", 360.0)
}

/// 内容最大宽度；超宽窗口居中，避免行与图表被拉得过长。
pub(super) fn max_width() -> f32 {
    crate::ui::settings_values::number("dashboard.maxWidth", 1180.0)
}

/// 卡片圆角。行内悬停底色与按钮用控件圆角。
pub(super) const CARD_RADIUS: f32 = theme::RADIUS_DIALOG;
pub(super) const CONTROL_RADIUS: f32 = theme::RADIUS_CONTROL;

/// 排好版的首页，采用与文档视图相同的策略：预先计算全部块的位置，绘制时按视口切片以维持帧率。
pub struct Layout {
    pub(super) blocks: Vec<Block>,
    pub height: f32,
}

/// 指针下的图表标记（热力格、柱子、节奏格），用于绘制悬停说明。
#[derive(Debug, Clone, PartialEq)]
pub struct Inspect {
    /// 所在块的下标。
    pub block: usize,
    /// 块内的条目下标。
    pub item: usize,
    /// 被指向的标记（未滚动的页面坐标）。
    pub anchor: Rect,
    pub title: String,
    pub detail: String,
}

/// 日程条目在时间线上的状态，决定节点样式与是否划去。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ItemState {
    Done,
    Now,
    Upcoming,
    Overdue,
    /// 已取消、时间已过的日常作息等：弱化但不划去。
    Faded,
}

/// 对比方向。箭头与文字表达方向；只有“变好”用强调色。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Delta {
    pub text: String,
    pub up: bool,
}

/// 年度足迹：列 = 周（周一在上），行 = 星期。坐标由排版算好，绘制与悬停共用。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct YearGrid {
    pub origin: (f32, f32),
    pub cell: f32,
    pub step: f32,
    pub weeks: usize,
    /// (列, 行, 档位 0..=4, 次数, 日期 `YYYY-MM-DD`)。
    pub cells: Vec<(usize, usize, u8, i64, String)>,
    pub months: Vec<(usize, String)>,
    /// 左侧星期标签：(行, 文字)。
    pub weekdays: Vec<(usize, String)>,
    pub today: Option<(usize, usize)>,
}

impl YearGrid {
    pub fn cell_rect(&self, column: usize, row: usize) -> Rect {
        Rect::from_size(
            self.origin.0 + column as f32 * self.step,
            self.origin.1 + row as f32 * self.step,
            self.cell,
            self.cell,
        )
    }
}

/// 每日柱状图。今天用强调色；其余是中性色，悬停的那根加深。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Columns {
    pub plot: Rect,
    pub values: Vec<i64>,
    /// 横轴槽位数；可多于已有数值，多出的槽位是尚未到来的日子，只画占位。
    pub slots: usize,
    pub max: f32,
    /// 每根柱的悬停说明：(主值, 日期与次要信息)。
    pub details: Vec<(String, String)>,
    /// 纵轴刻度：(数值, 文字)。
    pub ticks: Vec<(f32, String)>,
    /// 横轴标签：(槽位, 文字)。
    pub axis: Vec<(usize, String)>,
    /// 平均线的数值；文字说明放在卡片标题区。
    pub average: Option<f32>,
    /// 最后一根有值的柱是否就是今天。
    pub today_last: bool,
}

impl Columns {
    /// 第 `i` 个槽位的柱子范围（整列高度，命中与绘制共用）。
    pub fn slot_rect(&self, i: usize) -> Rect {
        let slots = self.slots.max(1) as f32;
        let step = self.plot.width() / slots;
        let width = (step * 0.62).clamp(2.0, 18.0);
        let left = self.plot.left + step * i as f32 + (step - width) * 0.5;
        Rect::new(left, self.plot.top, left + width, self.plot.bottom)
    }

    pub fn bar_rect(&self, i: usize) -> Option<Rect> {
        let value = *self.values.get(i)?;
        if value <= 0 || self.max <= 0.0 {
            return None;
        }
        let slot = self.slot_rect(i);
        // 再小的非零值也至少留 2px，稀疏数据不会看起来像零。
        let h = (value as f32 / self.max * self.plot.height()).max(2.0);
        Some(Rect::new(
            slot.left,
            slot.bottom - h,
            slot.right,
            slot.bottom,
        ))
    }
}

/// 一周七天 × 二十四小时的节奏格。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RhythmGrid {
    pub origin: (f32, f32),
    pub cell_w: f32,
    pub cell_h: f32,
    pub step_x: f32,
    pub step_y: f32,
    /// `[行 = 周一..周日][列 = 0..24]` 的 `(档位, 次数)`。
    pub cells: Vec<[(u8, i64); 24]>,
}

impl RhythmGrid {
    pub fn cell_rect(&self, row: usize, hour: usize) -> Rect {
        Rect::from_size(
            self.origin.0 + hour as f32 * self.step_x,
            self.origin.1 + row as f32 * self.step_y,
            self.cell_w,
            self.cell_h,
        )
    }
}

/// 快捷操作的分量：主按钮实心，其余为描边的幽灵按钮。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Weight {
    Primary,
    Ghost,
}

pub(super) enum Block {
    /// 卡片底板。
    Card {
        rect: Rect,
    },
    /// 页面分区标题：左侧标题，右侧细线延伸到可选的说明文字。
    BandTitle {
        rect: Rect,
        title: String,
        note: String,
    },
    /// 卡片标题，右侧附元信息。
    CardTitle {
        rect: Rect,
        title: String,
        meta: String,
    },
    /// 一行文字：说明、空状态、眉题。
    Text {
        rect: Rect,
        text: String,
        style: TextStyle,
        muted: bool,
    },
    /// 首页问候。
    Greeting {
        rect: Rect,
        text: String,
    },
    /// 标题区的快捷操作。
    QuickAction {
        rect: Rect,
        icon: Icon,
        label: String,
        weight: Weight,
        action: Action,
    },
    /// 卡片右上角或底部的轻量文字入口。
    Link {
        rect: Rect,
        text: String,
        action: Action,
    },
    Divider {
        rect: Rect,
    },
    /// 完成进度等单一比例：同色系的浅轨道 + 实色填充。
    Meter {
        rect: Rect,
        ratio: f32,
    },
    /// 今天时间线中的一项。
    TimelineRow {
        rect: Rect,
        time: String,
        title: String,
        meta: String,
        state: ItemState,
        checkable: bool,
        first: bool,
        last: bool,
        action: Action,
    },
    /// 带图标的提醒行（冲突、负载）。状态色总是配图标和文字。
    Notice {
        rect: Rect,
        text: String,
    },
    /// 今日日记。
    Journal {
        rect: Rect,
        title: String,
        excerpt: Vec<String>,
        meta: String,
        cta: String,
        action: Action,
    },
    /// “继续”里最近的那篇文档，放大呈现。
    Resume {
        rect: Rect,
        eyebrow: String,
        title: Vec<String>,
        location: String,
        when: String,
        today: Option<String>,
        action: Action,
    },
    /// 通用列表行：图标、标题、副标题、右侧信息。
    Row {
        rect: Rect,
        icon: Icon,
        title: String,
        meta: String,
        trailing: String,
        action: Action,
    },
    /// 小号药丸入口（收藏、知识库）。
    Chip {
        rect: Rect,
        icon: Icon,
        text: String,
        action: Action,
    },
    /// 今日指标条中的一格。
    Kpi {
        rect: Rect,
        label: String,
        value: String,
        unit: String,
        delta: Option<Delta>,
        spark: Vec<i64>,
        divider: bool,
    },
    /// 连续记录：数值 + 本周七天的活跃点。
    Streak {
        rect: Rect,
        label: String,
        value: String,
        unit: String,
        caption: String,
        /// (星期标签, 是否有记录；`None` 是尚未到来的日子)。
        week: Vec<(String, Option<bool>)>,
        divider: bool,
    },
    YearHeatmap {
        rect: Rect,
        grid: YearGrid,
    },
    /// 色阶图例：少 □□□□□ 多。
    Legend {
        rect: Rect,
    },
    ColumnChart {
        rect: Rect,
        chart: Columns,
    },
    Rhythm {
        rect: Rect,
        grid: RhythmGrid,
    },
    /// 一项事实：小标签在上，数值在下。
    Fact {
        rect: Rect,
        label: String,
        value: String,
    },
    /// 大号数值 + 说明，用于卡片头部的主数字。
    Figure {
        rect: Rect,
        value: String,
        unit: String,
        caption: String,
        delta: Option<Delta>,
    },
    /// 一句洞察，左侧图标。
    Insight {
        rect: Rect,
        /// 只有一句的首行带图标，折行的续行为 `None`。
        icon: Option<Icon>,
        text: String,
    },
    /// 小标签，例如作息类型。
    Tag {
        rect: Rect,
        text: String,
    },
    /// 时段占比：四段比例条 + 下方标签。
    Shares {
        rect: Rect,
        /// (名称, 占比 0..=1)。
        parts: Vec<(String, f32)>,
    },
    /// 里程碑：说明 + 进度。
    Milestone {
        rect: Rect,
        label: String,
        caption: String,
        ratio: f32,
    },
    /// 知识枢纽：标题 + 与最多者相比的链接数横条。
    Hub {
        rect: Rect,
        title: String,
        links: String,
        ratio: f32,
        action: Action,
    },
    /// 探索：按真实使用缺口挑选的功能入口。
    Discover {
        rect: Rect,
        icon: Icon,
        title: String,
        body: Vec<String>,
        action: Action,
    },
}

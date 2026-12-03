//! 定义数据表界面的状态、操作和弹出菜单数据。
use super::*;
use crate::ui::interaction::HitList;

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct ContentRevision(pub(crate) u64);

impl PartialEq for ContentRevision {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GridViewCacheKey {
    pub content_revision: u64,
    pub table_id: String,
    pub view_id: String,
    pub located: Option<BaseLocation>,
    pub query: String,
    pub auto_row_height: bool,
    pub base_height_bits: u32,
    pub max_row_height_bits: u32,
    pub cell_padding_bits: u32,
    pub fields_signature: Vec<(usize, FieldType, u32, usize, Option<String>)>,
    pub records_ptr: usize,
    pub records_len: usize,
    pub filters: Vec<BaseFilter>,
    pub sorts: Vec<BaseSort>,
    pub group_by: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct GridViewCacheData {
    pub key: Option<GridViewCacheKey>,
    pub visible_fields: Vec<usize>,
    pub visible_records: Vec<usize>,
    pub row_heights: Vec<Option<f32>>,
    pub prefix_y: Vec<f32>,
    pub measured_count: usize,
    pub board_card_props: Vec<Option<Vec<usize>>>,
    pub board_groups: Option<Vec<(Option<usize>, Vec<usize>)>>,
    pub board_measured_count: usize,
}

pub(crate) struct TransientGridCache(pub(crate) std::cell::RefCell<GridViewCacheData>);

impl Default for TransientGridCache {
    fn default() -> Self {
        Self(std::cell::RefCell::new(GridViewCacheData::default()))
    }
}

impl std::fmt::Debug for TransientGridCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("TransientGridCache").finish()
    }
}

impl Clone for TransientGridCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for TransientGridCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub document: BaseDocument,
    /// 解析后的已保存快照，用结构相等判断脏状态而不受 JSON 排版影响。
    pub saved_document: BaseDocument,
    pub saved_raw: String,
    pub dirty: bool,
    pub scroll_x: f32,
    pub scroll_y: f32,
    /// 仅影响当前网格的显示比例，不写入 .mcb 数据。
    pub display_scale: f32,
    pub query: String,
    pub error: String,
    pub(super) popup: Option<Popup>,
    pub(super) popup_anchor: Option<Hit>,
    pub(super) date_time_picker: Option<DateTimePicker>,
    pub popup_scroll: f32,
    /// Shared menu scrollbar state survives the layout rebuilt for each frame.
    pub(super) popup_scrollbar: Interaction<()>,
    pub editing: bool,
    pub selected: Option<(usize, usize)>,
    pub selection_end: Option<(usize, usize)>,
    pub detail: Option<usize>,
    pub detail_scroll: f32,
    pub located: Option<BaseLocation>,
    pub hover: Option<Hit>,
    pub(super) pressed: Option<Hit>,
    /// 导出进行中时禁用重复提交并显示进度状态。
    pub exporting: bool,
    pub reference_candidates: Vec<ReferenceCandidate>,
    pub reference_query: String,
    pub action: Option<Action>,
    pub calendar_month: (i32, u32),
    pub detail_sub_doc_preview: String,
    pub detail_body_editor: Option<DetailBodyEditor>,
    pub detail_body_focused: bool,
    pub(super) drag: Option<Drag>,
    pub(super) scrollbars: Interaction<Axis>,
    pub cell_edit_mode: CellEditMode,
    pub inline_edit: Option<InlineCellEdit>,
    /// 顶部编辑栏高度（支持上下拖拽调节）。
    pub top_bar_height: f32,
    /// 默认隐藏列头中的字段类型，仅显示字段名与单元格值。
    pub show_field_types: bool,
    /// 看板卡片轻点未触发拖拽阈值时，松手后补发的点击目标与坐标。
    pub(super) deferred_click: Option<(Hit, f32, f32)>,
    pub(super) content_revision: ContentRevision,
    pub(crate) grid_cache: TransientGridCache,
}

/// 多维表格单元格的 4 种编辑形式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CellEditMode {
    /// 弹窗编辑。
    Modal,
    /// 吸附式编辑框（默认，参考飞书）。
    #[default]
    Anchored,
    /// 顶部编辑栏（参考腾讯文档）。
    TopBar,
    /// 右侧编辑栏（右侧边栏独立平级面板）。
    RightPanel,
}

impl CellEditMode {
    pub const ALL: [Self; 4] = [Self::Modal, Self::Anchored, Self::TopBar, Self::RightPanel];

    pub fn label(self) -> &'static str {
        match self {
            Self::Modal => "弹窗编辑",
            Self::Anchored => "吸附式编辑框",
            Self::TopBar => "顶部编辑栏",
            Self::RightPanel => "右侧编辑栏",
        }
    }
}

#[derive(Debug, Clone)]
pub struct InlineCellEdit {
    pub record: usize,
    pub field: usize,
    pub field_input: crate::ui::widgets::TextField,
    pub original: String,
    pub mode: CellEditMode,
}

impl PartialEq for InlineCellEdit {
    fn eq(&self, other: &Self) -> bool {
        self.record == other.record
            && self.field == other.field
            && self.mode == other.mode
            && self.field_input.text() == other.field_input.text()
    }
}

#[derive(Debug, Clone)]
pub struct DetailBodyEditor {
    pub record_id: String,
    pub file_name: String,
    pub path: std::path::PathBuf,
    pub input: crate::ui::widgets::TextField,
    pub dirty: bool,
}

impl PartialEq for DetailBodyEditor {
    fn eq(&self, other: &Self) -> bool {
        self.record_id == other.record_id
            && self.file_name == other.file_name
            && self.path == other.path
            && self.dirty == other.dirty
            && self.input.text() == other.input.text()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceCandidate {
    pub url: String,
    pub label: String,
}

/// 可作为 AI 上下文卡片发送的单元格快照。
///
/// `content` 为传给模型的结构化记录内容；界面侧仅使用 `title` 渲染为可移除的上下文芯片。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiCellContext {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertDirection {
    Above,
    Below,
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    ExportXlsx,
    Automations,
    Open(String),
    CopyRecord(usize, Option<usize>),
    LoadReferences(usize, usize),
    /// 请求宿主在 `<base>.documents` 里创建一张表专属的文档。
    CreateTemporaryDocument,
    /// 打开或创建某条记录挂载的 `.sub` 富文本子文档。
    OpenRecordSubDoc(usize),
    /// 通知宿主将键盘焦点切到多维表格内联单元格输入框。
    FocusInlineEdit,
    /// 通知宿主切换到右侧编辑栏（与 AI 助手在一起）。
    OpenRightPanelEdit,
    /// 通知宿主将键盘焦点切到详情抽屉下半屏的 Markdown 正文直编框。
    FocusDetailBody,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Drag {
    Resize {
        field: usize,
        start_x: f32,
        width: f32,
    },
    Progress {
        record: usize,
        field: usize,
        left: f32,
        width: f32,
    },
    TopBarResize {
        start_y: f32,
        height: f32,
    },
    BoardCard {
        record: usize,
        origin_group: usize,
        target_group: usize,
        start_x: f32,
        start_y: f32,
        cursor_x: f32,
        cursor_y: f32,
        grab_dx: f32,
        grab_dy: f32,
        card_h: f32,
        clicked_hit: Hit,
        active: bool,
    },
    Fill {
        r0: usize,
        r1: usize,
        c0: usize,
        c1: usize,
        target_r0: usize,
        target_r1: usize,
        target_c0: usize,
        target_c1: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Popup {
    Table,
    View,
    MoreToolbar,
    NewField,
    NewView,
    Field(usize),
    Options(usize),
    Option(usize, usize),
    Color(usize, usize),
    Select(usize, usize),
    DateTime(usize, usize),
    Record(usize),
    Sort,
    RowHeight,
    Columns,
    Freeze,
    Filter,
    FilterOperator(usize),
    Group,
    Reference(usize, usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DateTimePicker {
    pub(super) year: i32,
    pub(super) month: u32,
    pub(super) day: u32,
    pub(super) hour: u32,
    pub(super) minute: u32,
    pub(super) focus: DateTimePart,
    /// 当前日期/时间段已输入的数字位数；第一次数字输入会替换旧值。
    pub(super) input_digits: u8,
    pub(super) input_buffer: u32,
    /// 当前段开始编辑前的草稿快照，退格时可恢复被日期钳制联动的日值。
    pub(super) input_original: DateTimeSnapshot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DateTimeSnapshot {
    pub(super) year: i32,
    pub(super) month: u32,
    pub(super) day: u32,
    pub(super) hour: u32,
    pub(super) minute: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateTimePart {
    Year,
    Month,
    Day,
    Hour,
    Minute,
}

impl DateTimePicker {
    pub(super) fn now() -> Self {
        let now = Local::now();
        Self {
            year: now.year(),
            month: now.month(),
            day: now.day(),
            hour: now.hour(),
            minute: now.minute(),
            focus: DateTimePart::Day,
            input_digits: 0,
            input_buffer: 0,
            input_original: DateTimeSnapshot {
                year: now.year(),
                month: now.month(),
                day: now.day(),
                hour: now.hour(),
                minute: now.minute(),
            },
        }
    }
    pub(super) fn days_in_month(year: i32, month: u32) -> u32 {
        (28..=31)
            .rev()
            .find(|day| NaiveDate::from_ymd_opt(year, month, *day).is_some())
            .unwrap_or(28)
    }
    pub(super) fn normalize_day(&mut self) {
        self.day = self.day.min(Self::days_in_month(self.year, self.month));
    }
    pub(super) fn adjust(&mut self, part: DateTimePart, delta: i32) {
        match part {
            DateTimePart::Year => self.year = (self.year + delta).clamp(1, 9999),
            DateTimePart::Month => self.month = (self.month as i32 + delta).clamp(1, 12) as u32,
            DateTimePart::Day => {
                self.day = (self.day as i32 + delta)
                    .clamp(1, Self::days_in_month(self.year, self.month) as i32)
                    as u32
            }
            DateTimePart::Hour => self.hour = (self.hour as i32 + delta).clamp(0, 23) as u32,
            DateTimePart::Minute => self.minute = (self.minute as i32 + delta).clamp(0, 59) as u32,
        }
        self.normalize_day();
    }
    pub(super) fn display(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        )
    }
    pub(super) fn as_base_value(self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    FrozenRows,
    FrozenColumns,
    NewTable,
    TableName,
    NewField(FieldType),
    FieldName(usize),
    FieldFormula(usize),
    FieldType(usize, FieldType),
    NewOption(usize),
    OptionName(usize, usize),
    NewView(ViewType),
    ViewName,
    Cell(usize, usize),
    Search,
    Filter(usize, FilterOperator),
    DeleteTable,
    DeleteView,
    DeleteField(usize),
    DeleteRecord(usize),
    DeleteOption(usize, usize),
    ReferenceSearch(usize, usize),
    ReferenceLink(usize, usize),
    MaxRowHeight,
}

#[derive(Debug, Clone)]
pub struct Prompt {
    pub edit: Edit,
    pub title: String,
    pub description: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    ExportXlsx,
    Columns,
    Freeze,
    Automations,
    Body,
    Table(usize),
    View(usize),
    TablesMenu,
    ViewsMenu,
    NewTable,
    NewView,
    NewField,
    NewRecord,
    NewTemporaryDocument,
    MoreToolbar,
    Field(usize),
    Cell(usize, usize),
    ProgressInput(usize, usize),
    Record(usize),
    Save,
    #[allow(dead_code)]
    Search,
    Sort,
    RowHeight,
    Filter,
    Group,
    Menu(usize),
    MenuBody,
    Dismiss,
    ToggleEditing,
    Resize(usize),
    ScrollTrack,
    ScrollThumb,
    DetailBody,
    DetailBackdrop,
    CloseDetail,
    OpenReference(usize, usize, usize),
    RemoveReference(usize, usize, usize),
    AddReference(usize, usize),
    CopyRecord(usize),
    RecordMenu(usize),
    ClearLocation,
    ColumnSummary(usize),
    CalendarPrevMonth,
    CalendarNextMonth,
    RecordSubDoc(usize),
    DetailBodyInput,
    DateTimeAdjust(DateTimePart, i32),
    DateTimeConfirm,
    DateTimeClear,
    DateTimeFocus(DateTimePart),
    DateTimeSelectDay(u32),
    DateTimeShiftMonth(i32),
    DateTimeNow,
    DateTimeBody,
    DateTimeDismiss,
    CellEditMode(CellEditMode),
    TopBarInput,
    TopBarResize,
    TopBarExpand,
    AnchoredInput,
    GridAddRow,
    GridAddField,
    FillHandle,
    BoardCard(usize),
    BoardAddRecord(Option<usize>),
}

#[derive(Debug, Clone)]
pub(super) enum Choice {
    ToggleColumn(usize),
    ShowAllColumns,
    ClearFreeze,
    ExportXlsx,
    Popup(Popup),
    Edit(Edit),
    QuickAddField(FieldType),
    Table(usize),
    View(usize),
    SetType(usize, FieldType),
    SetColor(usize, usize, OptionColor),
    ToggleOption(usize, usize, usize),
    ClearCell(usize, usize),
    Sort(usize, SortDirection),
    ClearSort,
    SetRowHeight(f32),
    SetAutoRowHeight,
    SetMaxRowHeight(f32),
    ToggleFieldTypes,
    EmptyFilter(usize, FilterOperator),
    ClearFilter,
    Group(usize),
    DuplicateView,
    DuplicateRecord(usize),
    CopyRecord(usize),
    ShowRecord(usize),
    ToggleReference(usize, usize, usize),
    SetDateTime(usize, usize, String),
    ToolbarAction(Hit),
}

pub(super) type MenuItem = crate::ui::widgets::MenuItem<Choice>;

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub(super) grid: Option<grid::Grid>,
    pub entries: Vec<(Rect, Hit)>,
    pub body: Rect,
    pub max_x: f32,
    pub max_y: f32,
    pub menu: Option<Rect>,
    pub menu_max: f32,
    pub(super) popup_menu: Option<crate::ui::widgets::Menu<Choice>>,
    pub scroll_track: Option<Rect>,
    pub scroll_thumb: Option<Rect>,
    pub scrollbars: Vec<(Axis, Bar)>,
    pub detail: Option<Rect>,
    pub detail_max: f32,
    pub detail_split_y: Option<f32>,
    pub detail_body_input: Option<Rect>,
    pub top_bar: Option<Rect>,
    pub top_bar_input: Option<Rect>,
    pub top_bar_resize: Option<Rect>,
    pub top_bar_expand: Option<Rect>,
    pub anchored_edit: Option<Rect>,
    pub edit_mode_bar: Option<Rect>,
    pub(super) edit_mode_hits: Vec<(Rect, CellEditMode)>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if let Some((_, mode)) = HitList::new(&self.edit_mode_hits).first_at(x, y) {
            return Some(Hit::CellEditMode(*mode));
        }
        if let Some(menu) = &self.popup_menu {
            if let Some(index) = menu.hit(x, y) {
                return Some(Hit::Menu(index));
            }
            if menu.contains_tree(x, y) {
                return Some(Hit::MenuBody);
            }
        }
        HitList::new(&self.entries).last_at(x, y).map(|(_, h)| *h)
    }
    pub(super) fn rect_of(&self, hit: Hit) -> Option<Rect> {
        if let Hit::Menu(index) = hit {
            let menu = self.popup_menu.as_ref()?;
            return menu
                .item_rect(index)
                .map(|rect| rect.intersect(&menu.list_rect()))
                .filter(|rect| !rect.is_empty());
        }
        HitList::new(&self.entries).last_rect(&hit)
    }
}

pub(super) const TYPES: [(FieldType, &str); 15] = [
    (FieldType::Text, "ui.base_view.field_type.text"),
    (FieldType::Number, "ui.base_view.field_type.number"),
    (
        FieldType::SingleSelect,
        "ui.base_view.field_type.single_select",
    ),
    (
        FieldType::MultiSelect,
        "ui.base_view.field_type.multi_select",
    ),
    (FieldType::Date, "ui.base_view.field_type.date"),
    (FieldType::DateTime, "ui.base_view.field_type.datetime"),
    (FieldType::DateRange, "ui.base_view.field_type.date_range"),
    (FieldType::Checkbox, "ui.base_view.field_type.checkbox"),
    (FieldType::Url, "ui.base_view.field_type.url"),
    (FieldType::Progress, "ui.base_view.field_type.progress"),
    (FieldType::Reference, "ui.base_view.field_type.reference"),
    (FieldType::Document, "ui.base_view.field_type.document"),
    (
        FieldType::CreatedTime,
        "ui.base_view.field_type.created_time",
    ),
    (
        FieldType::UpdatedTime,
        "ui.base_view.field_type.updated_time",
    ),
    (FieldType::Formula, "ui.base_view.field_type.formula"),
];

pub(super) const COLORS: [(OptionColor, &str); 8] = [
    (OptionColor::Gray, "ui.base_view.color.gray"),
    (OptionColor::Red, "ui.base_view.color.red"),
    (OptionColor::Orange, "ui.base_view.color.orange"),
    (OptionColor::Yellow, "ui.base_view.color.yellow"),
    (OptionColor::Green, "ui.base_view.color.green"),
    (OptionColor::Blue, "ui.base_view.color.blue"),
    (OptionColor::Purple, "ui.base_view.color.purple"),
    (OptionColor::Pink, "ui.base_view.color.pink"),
];

pub(super) const OPERATORS: [(FilterOperator, &str); 5] = [
    (FilterOperator::Contains, "ui.base_view.operator.contains"),
    (FilterOperator::Equals, "ui.base_view.operator.equals"),
    (
        FilterOperator::NotEquals,
        "ui.base_view.operator.not_equals",
    ),
    (FilterOperator::IsEmpty, "ui.base_view.operator.is_empty"),
    (
        FilterOperator::IsNotEmpty,
        "ui.base_view.operator.is_not_empty",
    ),
];

pub(super) const DEFAULT_GRID_ROW_HEIGHT: f32 = 38.0;
pub(super) const DEFAULT_AUTO_MAX_ROW_HEIGHT: f32 = 160.0;
pub(super) const AUTO_MAX_ROW_HEIGHTS: [f32; 4] = [96.0, 128.0, 160.0, 240.0];

pub(super) const GRID_ROW_HEIGHTS: [(f32, &str); 4] = [
    (32.0, "ui.base_view.row_height.compact"),
    (38.0, "ui.base_view.row_height.default"),
    (48.0, "ui.base_view.row_height.comfortable"),
    (64.0, "ui.base_view.row_height.spacious"),
];

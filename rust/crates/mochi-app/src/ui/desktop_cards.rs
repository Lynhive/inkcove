//! 桌面卡片管理器。
//!
//! 这个模块只描述管理器的交互和绘制，不负责文件对话框、窗口创建或把
//! 配置写回磁盘。`State` 持有一份草稿，宿主在收到 [`Action::Save`] 后再
//! 提交配置；这样取消编辑不会改动正在运行的桌面窗口。

use crate::ui::interaction::ScrollState;
mod actions;
mod appearance;
mod chrome;
mod folder;
mod geometry;
mod input;
mod interaction;
mod model;
mod painting;
mod preferences;
mod preview;
mod shortcuts;
pub(crate) mod snap;
mod studio;
mod utility;

#[cfg(test)]
mod tests;

use crate::ui::{
    layout::Rect,
    overlay_scrollbar::{Axis, Bar, Interaction as ScrollInteraction},
    widgets::{FieldKey, TextField},
};

pub use geometry::Layout;
pub use model::{CardSizePreset, DesktopCard, DesktopConfig, DesktopPage, ModuleKind, PageRoute};
#[allow(unused_imports)]
pub use studio::Command as StudioCommand;

/// 管理器动作。涉及文件系统或窗口的动作都交给 App，UI 不在绘制线程中
/// 打开对话框，也不直接创建桌面窗口。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    PickItemColor {
        background: bool,
        item: Option<String>,
    },
    Save(DesktopConfig),
    SaveKeepOpen(DesktopConfig),
    PickFontColor,
    PickBackgroundColor,
    PickStudioColor(bool),
    Cancel,
    Import,
    ExportAll,
    ExportCard(String),
    ChooseSource {
        card_id: String,
        page_id: String,
    },
    /// 把设计工作台里选中的组件（或整张画布）保存到组件库。
    SaveComponent {
        name: String,
        nodes: Vec<mochi_core::desktop_cards::studio::Node>,
    },
    /// 为设计工作台里的一个数据组件挑选具体对象。
    ChooseNodeSources {
        card_id: String,
        page_id: String,
        node_id: String,
    },
    ChooseFolder {
        card_id: String,
        page_id: String,
    },
    LocateCard(String),
    OpenModule {
        card_id: String,
        page_id: String,
        module: ModuleKind,
    },
}

/// 可命中的语义区域。命中区域由 geometry 统一生成，避免绘制坐标和交互
/// 坐标在紧凑窗口中逐渐漂移。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hit {
    ShortcutSelect(usize),
    ShortcutDelete,
    ShortcutMove(i8),
    FolderChoose,
    FolderSort,
    FolderToggleHidden,
    ItemColor(bool, Option<usize>),
    ResetItemColor(bool, Option<usize>),
    Backdrop,
    Close,
    NewCard,
    Import,
    ExportAll,
    HideAll,
    Card(usize),
    CardDelete(usize),
    CardUp(usize),
    CardDown(usize),
    CardExport(usize),
    CardLocate(usize),
    CardDuplicate(usize),
    CardVisible(usize),
    CardLock(usize),
    CardSize(CardSizePreset),
    /// 桌面集成方式：0 = 嵌入桌面，1 = 窗口置顶，2 = 贴边抽屉。
    DesktopMode(u8),
    /// 停靠边缘：0 = 靠左，1 = 靠右，2 = 靠上，3 = 靠下。
    DockEdge(u8),
    /// 贴边抽屉沿边对齐：0 = 偏上/偏左，1 = 居中，2 = 偏下/偏右。
    DockAlign(u8),
    /// 屏幕快捷定位：0 = 左上，1 = 右上，2 = 居中，3 = 左下，4 = 右下。
    QuickPlace(u8),
    /// 在真实桌面上定位或临时弹出当前选中的卡片。
    LocateSelected,
    /// 交互式屏幕位置导览画布（点击或拖拽直接修改草稿坐标）。
    PreviewMap,
    /// 展开或收起分页页签内的「更换模块」快捷面板。
    ToggleModuleSwitcher,
    /// 直接切换当前分页所属的功能模块（保留分页 ID）。
    PageModule(ModuleKind),
    CardName,
    Opacity(i8),
    /// 不透明度滑轨上的点击位置（归一化到 0.0 – 1.0）。
    OpacityTrack(f32),
    FontSize(i8),
    /// 字号滑轨上的点击位置（归一化到 0.0 – 1.0）。
    FontSizeTrack(f32),
    CornerRadius(i8),
    /// 卡片圆角滑轨上的点击位置（归一化到 0.0 – 1.0）。
    CornerRadiusTrack(f32),
    FontColor(Option<u32>),
    FontCustom,
    EditorTab(u8),
    Studio(studio::Command),
    BackgroundColor(Option<u32>),
    BackgroundCustom,
    Spacing(u8),
    ToggleDetails,
    ToggleBorder,
    ToggleSeparators,
    /// 同时显示在主窗口右侧栏的“卡片”面板。
    ToggleSidebar,
    Page(usize),
    AddPage,
    PageDelete(usize),
    PageUp(usize),
    PageDown(usize),
    PageName,
    Module(ModuleKind),
    Option(usize),
    PreferencesTab(bool),
    LimitDown,
    LimitAll,
    EditPreference(Field),
    Preference(preferences::Setting, i8),
    AddGroup,
    RemoveGroup(usize),
    LimitUp,
    Source,
    ClearSources,
    PageScroll(i8),
    Route(PageRoute),
    Save,
    SaveKeepOpen,
    Cancel,
    ConfirmDelete,
    CancelDelete,
    ConfirmCancel,
    DismissCancel,
}

/// 文本输入焦点。`focused_field_mut` 允许 App 将剪贴板和 IME 直接路由到
/// 管理器；文本变更后调用 [`State::commit_focused_field`] 同步到草稿。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    CardX,
    CardY,
    CardWidth,
    CardHeight,
    Utility,
    ShortcutName(usize),
    ShortcutTarget(usize),
    FolderPath,
    FolderFilter,
    Studio(studio::Property),
    CardName,
    PageName,
    GroupName(usize),
    GroupRule(usize),
    Limit,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum FocusTarget {
    Hit(Hit),
    Field(Field),
}

/// 管理器交互状态。
#[derive(Debug)]
pub struct State {
    pub icon_workspace: std::path::PathBuf,
    /// 当前编辑中的配置草稿。
    pub config: DesktopConfig,
    pub creating: Option<bool>, // true：新建卡片；false：新建页面
    /// 被选中的卡片和分页均为草稿中的下标；对外动作使用稳定 id。
    pub selected_card: Option<usize>,
    pub selected_page: Option<usize>,
    pub hover: Option<Hit>,
    pub hover_rect: Option<Rect>,
    tooltip: interaction::TooltipState,
    hovered_card: Option<usize>,
    pub focused: Option<Hit>,
    pub focus_field: Option<Field>,
    pub card_name: TextField,
    pub page_name: TextField,
    pub preference_text: TextField,
    field_dragging: bool,
    slider_drag: Option<usize>,
    preview_drag: bool,
    pub(super) snap_guides: Vec<snap::SnapGuide>,
    pub cards_scroll: f32,
    pub modules_scroll: f32,
    pub options_scroll: f32,
    pub preferences_mode: bool,
    pub module_switcher_open: bool,
    pub editor_tab: u8,
    pub studio_editor: studio::Editor,
    pub page_scroll: f32,
    pub embedded: bool,
    pub scrollbar: ScrollInteraction<ScrollTarget>,
    pub confirm_delete: Option<DeleteTarget>,
    pub confirm_cancel: bool,
    pub error: Option<String>,
    pub dirty: bool,
    next_id: u64,
    /// 工作区的用户组件库，由宿主在打开管理器时载入；内置组件另行提供。
    pub components: Vec<mochi_core::desktop_cards::components::Component>,
    /// 供实时桌面预览使用的最新数据快照与动态状态。
    pub preview_snapshot: mochi_core::desktop_cards::Snapshot,
    pub preview_live: crate::desktop_window::widgets::Live,
    pub preview_dark: bool,
    /// 当前选中卡片所在显示器的工作区像素坐标（`rcWork`）与缩放比例。
    pub work_area: Rect,
    pub monitor_scale: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollTarget {
    Cards,
    Modules,
    Options,
    Pages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteTarget {
    Card(usize),
    Page(usize),
}

impl State {
    /// Apply a folder pick result to the matching page in the editor draft.
    /// A canceled picker never calls this method, so it leaves the draft alone.
    pub fn set_folder_source(&mut self, card_id: &str, page_id: &str, path: String) {
        if path.chars().count() > mochi_core::desktop_cards::folder::MAX_FOLDER_PATH_CHARS {
            self.error =
                Some(mochi_i18n::text("ui.desktop_cards.manager.folder_path_too_long").into());
            return;
        }
        let Some(page) = self
            .config
            .cards
            .iter_mut()
            .find(|card| card.id == card_id)
            .and_then(|card| card.pages.iter_mut().find(|page| page.id == page_id))
        else {
            return;
        };
        if page.module != ModuleKind::Folder {
            return;
        }
        if page.folder.path == path {
            return;
        }
        page.folder.path = path.clone();
        page.folder.subfolder.clear();
        page.folder.manual_order.clear();
        page.folder.stacks.clear();
        page.folder.directory_views.clear();
        self.dirty = true;
        if self.focus_field == Some(Field::FolderPath)
            && self
                .selected_card_ref()
                .is_some_and(|card| card.id == card_id)
            && self
                .selected_page_ref()
                .is_some_and(|page| page.id == page_id)
        {
            self.preference_text.set_text(&path);
        }
    }

    pub fn studio_color(&self, background: bool) -> Option<u32> {
        let node = self
            .selected_page_ref()?
            .studio
            .nodes
            .get(self.studio_editor.selected?)?;
        if background {
            node.background
        } else {
            node.foreground
        }
    }
    pub fn set_studio_color(&mut self, background: bool, color: u32) {
        studio::checkpoint(self);
        studio::set(
            self,
            if background {
                studio::Property::Background
            } else {
                studio::Property::Foreground
            },
            &format!("#{color:06X}"),
        );
    }
    pub fn new(config: &DesktopConfig) -> Self {
        let mut state = Self {
            icon_workspace: Default::default(),
            config: config.clone(),
            creating: config.cards.is_empty().then_some(true),
            selected_card: (!config.cards.is_empty()).then_some(0),
            selected_page: config.cards.first().and_then(|c| {
                c.pages
                    .iter()
                    .position(|page| page.id == c.active_page)
                    .or_else(|| (!c.pages.is_empty()).then_some(0))
            }),
            hover: None,
            hover_rect: None,
            tooltip: Default::default(),
            hovered_card: None,
            focused: None,
            focus_field: None,
            card_name: TextField::localized("ui.desktop_cards.manager.card_name_placeholder"),
            page_name: TextField::localized("ui.desktop_cards.manager.page_name_placeholder"),
            preference_text: TextField::localized("ui.desktop_cards.manager.content_placeholder"),
            field_dragging: false,
            slider_drag: None,
            preview_drag: false,
            snap_guides: Vec::new(),
            cards_scroll: 0.0,
            modules_scroll: 0.0,
            options_scroll: 0.0,
            preferences_mode: false,
            module_switcher_open: false,
            editor_tab: 1,
            studio_editor: Default::default(),
            page_scroll: 0.0,
            embedded: false,
            scrollbar: ScrollInteraction::default(),
            confirm_delete: None,
            confirm_cancel: false,
            error: None,
            dirty: false,
            next_id: 1,
            components: Vec::new(),
            preview_snapshot: Default::default(),
            preview_live: Default::default(),
            preview_dark: false,
            work_area: Rect::new(0.0, 0.0, 1920.0, 1040.0),
            monitor_scale: 1.0,
        };
        state.config.migrate_templates();
        state.next_id = state.max_id() + 1;
        state.sync_editors();
        state
    }

    pub fn is_open(&self) -> bool {
        true
    }

    pub(super) fn is_hovered(&self, hit: Hit, rect: Rect) -> bool {
        self.hover == Some(hit)
            && self
                .hover_rect
                .is_none_or(|r| (r.left - rect.left).abs() < 1.0 && (r.top - rect.top).abs() < 1.0)
    }

    pub(super) fn preview_dragging(&self) -> bool {
        self.preview_drag
    }

    fn apply_preview_drag(&mut self, layout: &Layout, x: f32, y: f32) -> bool {
        let map_work = if !layout.preview_pane.is_empty() {
            preview::pane_map_work_rect(layout.preview_pane, self.work_area)
        } else if layout.appearance_open {
            appearance::inline_preview_rect(layout.appearance_body)
                .map(|r| preview::inline_map_work_rect(r, self.work_area))
                .unwrap_or_default()
        } else {
            Rect::default()
        };
        let work = self.work_area;
        let scale = self.monitor_scale;
        let Some(idx) = self.selected_card else {
            self.snap_guides.clear();
            return false;
        };
        let others: Vec<DesktopCard> = self
            .config
            .cards
            .iter()
            .enumerate()
            .filter(|(i, c)| *i != idx && c.enabled && !c.appearance.capsule)
            .map(|(_, c)| c.clone())
            .collect();
        let (changed, guides) = self
            .config
            .cards
            .get_mut(idx)
            .map(|card| preview::apply_stage_drag(card, &others, map_work, x, y, work, scale))
            .unwrap_or((false, Vec::new()));
        let guides_changed = self.snap_guides != guides;
        self.snap_guides = guides;
        if changed {
            self.dirty = true;
            if let Some(field @ (Field::CardX | Field::CardY)) = self.focus_field {
                if let Some(val) = self.card_geometry_value(field) {
                    self.preference_text.set_text(&val);
                }
            }
        }
        changed || guides_changed
    }

    fn card_toolbar_visible(&self, index: usize) -> bool {
        self.creating.is_none()
            && (self.selected_card == Some(index)
                || self.hovered_card == Some(index)
                || matches!(self.focused,
                Some(Hit::CardDelete(i) | Hit::CardUp(i) | Hit::CardDown(i)
                    | Hit::CardExport(i) | Hit::CardLocate(i) | Hit::CardDuplicate(i)) if i == index))
    }

    pub fn selected_card_ref(&self) -> Option<&DesktopCard> {
        self.selected_card.and_then(|i| self.config.cards.get(i))
    }

    pub fn selected_card_mut(&mut self) -> Option<&mut DesktopCard> {
        self.selected_card
            .and_then(|i| self.config.cards.get_mut(i))
    }

    pub fn selected_page_ref(&self) -> Option<&DesktopPage> {
        self.selected_card_ref()
            .and_then(|c| self.selected_page.and_then(|i| c.pages.get(i)))
    }

    pub fn selected_page_mut(&mut self) -> Option<&mut DesktopPage> {
        let page = self.selected_page?;
        self.selected_card_mut()?.pages.get_mut(page)
    }

    pub fn focused_field_mut(&mut self) -> Option<&mut TextField> {
        match self.focus_field {
            Some(Field::CardName) => Some(&mut self.card_name),
            Some(Field::PageName) => Some(&mut self.page_name),
            Some(_) => Some(&mut self.preference_text),
            None => None,
        }
    }

    /// 与宿主的 IME/剪贴板路由配合。调用后会限制名称长度并保留草稿状态。
    pub fn commit_focused_field(&mut self) -> bool {
        let field = self.focus_field;
        let text = field.map(|f| match f {
            Field::CardName => self.card_name.text().to_owned(),
            Field::PageName => self.page_name.text().to_owned(),
            _ => self.preference_text.text().to_owned(),
        });
        let Some(text) = text else { return false };
        let text = if matches!(field, Some(Field::Studio(_))) {
            mochi_core::text_util::truncate_chars(&text, 4096).to_owned()
        } else if matches!(field, Some(Field::GroupRule(_))) {
            mochi_core::text_util::truncate_chars(&text, 1024).to_owned()
        } else if matches!(field, Some(Field::FolderPath)) {
            mochi_core::text_util::truncate_chars(
                &text,
                mochi_core::desktop_cards::folder::MAX_FOLDER_PATH_CHARS,
            )
            .to_owned()
        } else if matches!(field, Some(Field::Utility)) {
            mochi_core::text_util::truncate_chars(&text, 512).to_owned()
        } else if matches!(field, Some(Field::FolderFilter)) {
            mochi_core::text_util::truncate_chars(
                &text,
                mochi_core::desktop_cards::folder::MAX_FILTER_CHARS,
            )
            .to_owned()
        } else {
            bounded_name(&text)
        };
        match field {
            Some(field @ (Field::CardX | Field::CardY | Field::CardWidth | Field::CardHeight)) => {
                return self.commit_card_geometry(field, &text);
            }
            Some(Field::Studio(prop)) => {
                studio::set(self, prop, &text);
            }
            Some(Field::CardName) => {
                if let Some(card) = self.selected_card_mut() {
                    if card.title != text {
                        card.title = text;
                        self.dirty = true;
                        return true;
                    }
                }
            }
            Some(Field::PageName) => {
                if let Some(page) = self.selected_page_mut() {
                    if page.title != text {
                        page.title = text;
                        self.dirty = true;
                        return true;
                    }
                }
            }
            Some(Field::GroupName(i)) | Some(Field::GroupRule(i)) => {
                if let Some(page) = self.selected_page_mut() {
                    if let Some(group) = page.presentation.groups.get_mut(i) {
                        let value = if matches!(field, Some(Field::GroupName(_))) {
                            &mut group.name
                        } else {
                            &mut group.rule
                        };
                        if *value != text {
                            *value = text;
                            self.dirty = true;
                            return true;
                        }
                    }
                }
            }
            Some(Field::ShortcutName(i)) | Some(Field::ShortcutTarget(i)) => {
                if let Some(node) = self
                    .selected_page_mut()
                    .and_then(|p| p.studio.nodes.get_mut(i))
                {
                    if matches!(field, Some(Field::ShortcutName(_))) {
                        node.title = text;
                    } else {
                        node.target = text;
                    }
                    self.dirty = true;
                }
            }
            Some(Field::Utility) => {
                if let Some(page) = self.selected_page_mut() {
                    let value = &mut page.utility.query;
                    if *value != text {
                        *value = text;
                        self.dirty = true;
                        return true;
                    }
                }
            }
            Some(Field::FolderPath) | Some(Field::FolderFilter) => {
                if let Some(folder) = self.selected_page_mut().map(|page| &mut page.folder) {
                    let value = if matches!(field, Some(Field::FolderPath)) {
                        &mut folder.path
                    } else {
                        &mut folder.filter
                    };
                    if *value != text {
                        *value = text;
                        if matches!(field, Some(Field::FolderPath)) {
                            folder.subfolder.clear();
                            folder.manual_order.clear();
                            folder.stacks.clear();
                            folder.directory_views.clear();
                        }
                        self.dirty = true;
                        return true;
                    }
                }
            }
            Some(Field::Limit) => {
                if let Ok(limit) = text.parse::<usize>() {
                    if let Some(page) = self.selected_page_mut() {
                        page.limit = limit;
                        self.dirty = true;
                    }
                }
            }
            None => {}
        }
        false
    }

    /// App 把字符/按键直接路由给字段后，同步各字段的缓冲区。
    pub fn sync_fields(&mut self) {
        self.commit_focused_field();
    }

    pub fn caret_rect(&self, layout: &Layout) -> Option<Rect> {
        match self.focus_field {
            Some(Field::CardName) => Some(self.card_name_caret(layout.card_name)),
            Some(Field::PageName) => Some(self.page_name_caret(layout.page_name)),
            Some(field) => layout
                .controls
                .iter()
                .find(|(_, h)| *h == Hit::EditPreference(field))
                .map(|(r, _)| {
                    let r = geometry::preference_text_rect(*r, field);
                    Rect::from_size(
                        r.left
                            + geometry::preference_text_padding(field)
                            + self.preference_text.caret_x(),
                        r.top + 6.0,
                        1.0,
                        r.height() - 12.0,
                    )
                }),
            None => None,
        }
    }

    fn card_name_caret(&self, rect: Rect) -> Rect {
        let inner = rect.inset(crate::ui::layout::Edges::xy(10.0, 0.0));
        let x = inner.left + self.card_name.caret_x();
        Rect::new(x, inner.top + 7.0, x + 1.0, inner.bottom - 7.0)
    }

    fn page_name_caret(&self, rect: Rect) -> Rect {
        let inner = rect.inset(crate::ui::layout::Edges::xy(10.0, 0.0));
        let x = inner.left + self.page_name.caret_x();
        Rect::new(x, inner.top + 6.0, x + 1.0, inner.bottom - 6.0)
    }

    pub fn workspace(config: &DesktopConfig) -> Self {
        let mut state = Self::new(config);
        state.embedded = true;
        state
    }

    /// 在内嵌控制台放弃草稿修改时，恢复已保存配置并保留当前选中的卡片、页签与浏览位置。
    pub fn reset_to_config(&mut self, config: &DesktopConfig) {
        let selected_card_id = self.selected_card_ref().map(|c| c.id.clone());
        let fallback_card = self.selected_card;
        let selected_page_id = self.selected_page_ref().map(|p| p.id.clone());
        let fallback_page = self.selected_page;
        let editor_tab = self.editor_tab;
        let preferences_mode = self.preferences_mode;
        let cards_scroll = self.cards_scroll;
        let options_scroll = self.options_scroll;
        let page_scroll = self.page_scroll;
        let embedded = self.embedded;
        let work_area = self.work_area;
        let monitor_scale = self.monitor_scale;
        let icon_workspace = std::mem::take(&mut self.icon_workspace);
        let components = std::mem::take(&mut self.components);
        let preview_snapshot = std::mem::take(&mut self.preview_snapshot);
        let preview_live = std::mem::take(&mut self.preview_live);
        let preview_dark = self.preview_dark;

        let mut next = Self::new(config);
        next.embedded = embedded;
        next.work_area = work_area;
        next.monitor_scale = monitor_scale;
        next.icon_workspace = icon_workspace;
        next.components = components;
        next.preview_snapshot = preview_snapshot;
        next.preview_live = preview_live;
        next.preview_dark = preview_dark;

        if !next.config.cards.is_empty() {
            let card_index = selected_card_id
                .as_deref()
                .and_then(|id| next.config.cards.iter().position(|c| c.id == id))
                .or_else(|| fallback_card.map(|i| i.min(next.config.cards.len() - 1)))
                .unwrap_or(0);
            next.select_card(card_index);
            let pages_len = next.config.cards[card_index].pages.len();
            if pages_len > 0 {
                let page_index = selected_page_id
                    .as_deref()
                    .and_then(|id| {
                        next.config.cards[card_index]
                            .pages
                            .iter()
                            .position(|p| p.id == id)
                    })
                    .or_else(|| fallback_page.map(|i| i.min(pages_len - 1)))
                    .unwrap_or(0);
                next.selected_page = Some(page_index);
                next.sync_editors();
            }
        }
        next.editor_tab = if editor_tab == 2 && !studio::enabled(&next) {
            1
        } else {
            editor_tab
        };
        next.preferences_mode = preferences_mode;
        next.cards_scroll = cards_scroll;
        next.options_scroll = options_scroll;
        next.page_scroll = page_scroll;
        *self = next;
    }

    pub fn layout(&self, viewport: Rect) -> Layout {
        geometry::layout(self, viewport)
    }

    pub fn reveal_selected_page(&mut self, viewport: Rect) {
        let layout = self.layout(viewport);
        let Some((rect, _)) = layout
            .page_rows
            .iter()
            .find(|(_, i)| Some(*i) == self.selected_page)
        else {
            return;
        };
        let right = layout.page_tabs.right - 102.0;
        let delta = if rect.left < layout.page_tabs.left {
            rect.left - layout.page_tabs.left
        } else {
            (rect.right - right).max(0.0)
        };
        let mut scroll =
            ScrollState::from_max(layout.pages_max_scroll).with_offset(self.page_scroll);
        scroll.scroll_by(delta);
        self.page_scroll = scroll.offset();
    }

    pub fn paint(
        &mut self,
        list: &mut crate::ui::draw::DrawList,
        layout: &Layout,
        viewport: Rect,
        p: &crate::ui::theme::Palette,
    ) {
        painting::paint(list, self, layout, viewport, p)
    }

    fn save_action(&mut self) -> Option<Action> {
        self.commit_focused_field();
        if let Some(error) = self.validate() {
            self.error = Some(error);
            return None;
        }
        self.error = None;
        Some(Action::Save(self.config.clone()))
    }

    fn validate(&self) -> Option<String> {
        for card in &self.config.cards {
            if card.title.trim().is_empty() {
                return Some(
                    mochi_i18n::text("ui.desktop_cards.manager.card_name_required").into(),
                );
            }
            if card.pages.is_empty() {
                return Some(mochi_i18n::message(
                    "ui.desktop_cards.manager.card_requires_page",
                    &[("title", card.title.clone())],
                ));
            }
            for page in &card.pages {
                if page.title.trim().is_empty() {
                    return Some(mochi_i18n::message(
                        "ui.desktop_cards.manager.page_name_required",
                        &[("title", card.title.clone())],
                    ));
                }
            }
        }
        None
    }

    fn add_card(&mut self) {
        let id = self.new_unique_id("card");
        let mut card = DesktopCard::new(
            mochi_i18n::message(
                "ui.desktop_cards.manager.new_card_name",
                &[("number", (self.config.cards.len() + 1).to_string())],
            ),
            ModuleKind::Home,
        );
        card.id = id;
        // Set the initial offset in the draft, so saving preserves explicit coordinates.
        let offset = (self.config.cards.len() % 5) as i32 * 32;
        card.x = 32 + offset;
        card.y = 64 + offset;
        self.config.cards.push(card);
        self.selected_card = Some(self.config.cards.len() - 1);
        self.selected_page = Some(0);
        self.dirty = true;
        self.reset_scrolls();
        self.sync_editors();
    }

    fn add_page(&mut self) {
        let Some(card_index) = self.selected_card else {
            return;
        };
        let id = self.new_unique_id("page");
        let number = self
            .config
            .cards
            .get(card_index)
            .map(|c| c.pages.len() + 1)
            .unwrap_or(1);
        let mut page = DesktopPage::new(ModuleKind::Recent);
        page.id = id;
        page.title = mochi_i18n::message(
            "ui.desktop_cards.manager.new_page_name",
            &[("number", number.to_string())],
        );
        if let Some(card) = self.config.cards.get_mut(card_index) {
            card.pages.push(page);
            self.selected_page = Some(card.pages.len() - 1);
            if let Some(page) = card.pages.last() {
                card.active_page = page.id.clone();
            }
            self.dirty = true;
        }
        self.sync_editors();
    }

    fn duplicate_card(&mut self, index: usize) {
        if self.config.cards.len() >= mochi_core::desktop_cards::MAX_CARDS {
            self.error = Some(mochi_i18n::message(
                "ui.desktop_cards.manager.card_limit_saved",
                &[("count", mochi_core::desktop_cards::MAX_CARDS.to_string())],
            ));
            return;
        }
        let Some(original) = self.config.cards.get(index).cloned() else {
            return;
        };
        let mut copy = original.clone();
        copy.id = self.new_unique_id("card");
        copy.title = bounded_name(&mochi_i18n::message(
            "ui.desktop_cards.manager.duplicate_name",
            &[("name", original.title.clone())],
        ));
        copy.x = copy.x.saturating_add(24);
        copy.y = copy.y.saturating_add(24);
        let mut ids = std::collections::BTreeMap::new();
        for page in &mut copy.pages {
            let old = page.id.clone();
            page.id = self.new_unique_id("page");
            ids.insert(old, page.id.clone());
        }
        mochi_core::desktop_cards::remap_page_events(&mut copy, &ids);
        copy.active_page = copy
            .pages
            .first()
            .map(|page| page.id.clone())
            .unwrap_or_default();
        let insert_at = (index + 1).min(self.config.cards.len());
        self.config.cards.insert(insert_at, copy);
        self.selected_card = Some(insert_at);
        self.selected_page = self
            .config
            .cards
            .get(insert_at)
            .and_then(|card| (!card.pages.is_empty()).then_some(0));
        self.dirty = true;
        self.error = None;
        self.reset_scrolls();
        self.sync_editors();
    }

    fn duplicate_page(&mut self, index: usize) {
        let Some(card_index) = self.selected_card else {
            return;
        };
        let Some((page_count, original)) = self
            .config
            .cards
            .get(card_index)
            .map(|card| (card.pages.len(), card.pages.get(index).cloned()))
        else {
            return;
        };
        if page_count >= mochi_core::desktop_cards::MAX_PAGES_PER_CARD {
            self.error = Some(mochi_i18n::message(
                "ui.desktop_cards.manager.page_limit_saved",
                &[(
                    "count",
                    mochi_core::desktop_cards::MAX_PAGES_PER_CARD.to_string(),
                )],
            ));
            return;
        }
        let Some(original) = original else {
            return;
        };
        let mut copy = original;
        copy.id = self.new_unique_id("page");
        copy.title = bounded_name(&mochi_i18n::message(
            "ui.desktop_cards.manager.duplicate_name",
            &[("name", copy.title.clone())],
        ));
        let insert_at = (index + 1).min(page_count);
        if let Some(card) = self.config.cards.get_mut(card_index) {
            card.pages.insert(insert_at, copy);
            card.active_page = card.pages[insert_at].id.clone();
        }
        self.selected_page = Some(insert_at);
        self.dirty = true;
        self.error = None;
        self.sync_editors();
    }

    fn delete_confirmed(&mut self) {
        match self.confirm_delete.take() {
            Some(DeleteTarget::Card(i)) if i < self.config.cards.len() => {
                self.config.cards.remove(i);
                self.selected_card = if self.config.cards.is_empty() {
                    None
                } else {
                    Some(i.min(self.config.cards.len() - 1))
                };
                self.selected_page = self.selected_card_ref().and_then(|c| {
                    c.pages
                        .iter()
                        .position(|page| page.id == c.active_page)
                        .or_else(|| (!c.pages.is_empty()).then_some(0))
                });
                self.dirty = true;
                self.sync_editors();
            }
            Some(DeleteTarget::Page(i)) => {
                let Some(card_index) = self.selected_card else {
                    return;
                };
                let Some(card) = self.config.cards.get_mut(card_index) else {
                    return;
                };
                if card.pages.len() > 1 && i < card.pages.len() {
                    card.pages.remove(i);
                    self.selected_page = Some(i.min(card.pages.len() - 1));
                    if let Some(page) = self.selected_page.and_then(|index| card.pages.get(index)) {
                        card.active_page = page.id.clone();
                    }
                    self.dirty = true;
                    self.sync_editors();
                } else {
                    self.error =
                        Some(mochi_i18n::text("ui.desktop_cards.manager.page_required").into());
                }
            }
            _ => {}
        }
    }

    pub fn select_card(&mut self, index: usize) {
        self.studio_editor = Default::default();
        self.module_switcher_open = false;
        if self.editor_tab == 2 {
            self.editor_tab = 1;
        }
        self.creating = None;
        self.focus_field = None;
        if index >= self.config.cards.len() {
            return;
        }
        self.commit_focused_field();
        self.selected_card = Some(index);
        self.selected_page = self.config.cards[index]
            .pages
            .iter()
            .position(|page| page.id == self.config.cards[index].active_page)
            .or_else(|| (!self.config.cards[index].pages.is_empty()).then_some(0));
        self.focus_field = None;
        self.reset_scrolls();
        self.sync_editors();
    }

    pub fn select_page(&mut self, index: usize) {
        self.studio_editor = Default::default();
        self.module_switcher_open = false;
        if self.editor_tab == 2 {
            self.editor_tab = 1;
        }
        if self
            .selected_card_ref()
            .is_some_and(|card| index < card.pages.len())
        {
            self.commit_focused_field();
            self.selected_page = Some(index);
            if let Some(card) = self.selected_card_mut() {
                if let Some(page) = card.pages.get(index) {
                    card.active_page = page.id.clone();
                }
            }
            self.focus_field = None;
            self.sync_editors();
        }
    }

    fn move_card(&mut self, index: usize, delta: i32) {
        let Some(next) = checked_move(index, delta, self.config.cards.len()) else {
            return;
        };
        self.config.cards.swap(index, next);
        self.selected_card = Some(next);
        self.dirty = true;
        self.sync_editors();
    }

    fn move_page(&mut self, index: usize, delta: i32) {
        let Some(card_index) = self.selected_card else {
            return;
        };
        let Some(card) = self.config.cards.get_mut(card_index) else {
            return;
        };
        let Some(next) = checked_move(index, delta, card.pages.len()) else {
            return;
        };
        card.pages.swap(index, next);
        self.selected_page = Some(next);
        if let Some(page) = card.pages.get(next) {
            card.active_page = page.id.clone();
        }
        self.dirty = true;
        self.sync_editors();
    }

    fn move_focus(&mut self, backwards: bool) {
        if self.reject_invalid_geometry() {
            return;
        }
        self.tooltip.keyboard = true;
        self.commit_focused_field();
        let order = self.focus_order();
        if order.is_empty() {
            self.focused = None;
            return;
        }
        let current = self.focus_target();
        let index =
            current.and_then(|target| order.iter().position(|candidate| *candidate == target));
        let next = match (index, backwards) {
            (Some(i), true) => (i + order.len() - 1) % order.len(),
            (Some(i), false) => (i + 1) % order.len(),
            (None, true) => order.len() - 1,
            (None, false) => 0,
        };
        self.set_focus_target(order[next]);
    }

    fn focus_order(&self) -> Vec<FocusTarget> {
        if self.confirm_cancel {
            return vec![
                FocusTarget::Hit(Hit::DismissCancel),
                FocusTarget::Hit(Hit::ConfirmCancel),
            ];
        }
        if self.confirm_delete.is_some() {
            return vec![
                FocusTarget::Hit(Hit::CancelDelete),
                FocusTarget::Hit(Hit::ConfirmDelete),
            ];
        }
        let mut order = vec![
            FocusTarget::Hit(Hit::NewCard),
            FocusTarget::Hit(Hit::Import),
            FocusTarget::Hit(Hit::ExportAll),
        ];
        for i in 0..self.config.cards.len() {
            order.push(FocusTarget::Hit(Hit::Card(i)));
            order.push(FocusTarget::Hit(Hit::CardDuplicate(i)));
        }
        if self.creating.is_some() {
            for module in ModuleKind::ALL {
                order.push(FocusTarget::Hit(Hit::Module(*module)));
            }
        } else if self.selected_card.is_some() {
            order.push(FocusTarget::Field(Field::CardName));
            order.extend([
                FocusTarget::Hit(Hit::EditorTab(0)),
                FocusTarget::Hit(Hit::EditorTab(1)),
            ]);
            if studio::enabled(self) {
                order.push(FocusTarget::Hit(Hit::EditorTab(2)));
            }
            let controls = if self.editor_tab == 2 {
                studio::controls(self, Rect::from_size(0.0, 0.0, 800.0, 700.0))
            } else {
                self.layout(Rect::from_size(0.0, 0.0, 1200.0, 900.0))
                    .controls
            };
            for (_, hit) in controls {
                if let Hit::EditPreference(field) = hit {
                    order.push(FocusTarget::Field(field));
                    continue;
                }
                if matches!(
                    hit,
                    Hit::LocateSelected
                        | Hit::DockEdge(_)
                        | Hit::DockAlign(_)
                        | Hit::QuickPlace(_)
                        | Hit::DesktopMode(_)
                        | Hit::OpacityTrack(_)
                        | Hit::FontSizeTrack(_)
                        | Hit::CornerRadiusTrack(_)
                        | Hit::FontColor(_)
                        | Hit::FontCustom
                        | Hit::BackgroundColor(_)
                        | Hit::BackgroundCustom
                        | Hit::Spacing(_)
                        | Hit::ToggleDetails
                        | Hit::ToggleBorder
                        | Hit::ToggleSeparators
                        | Hit::Page(_)
                        | Hit::AddPage
                        | Hit::Option(_)
                        | Hit::ToggleModuleSwitcher
                        | Hit::PageModule(_)
                        | Hit::PreferencesTab(_)
                        | Hit::Preference(..)
                        | Hit::FolderChoose
                        | Hit::FolderSort
                        | Hit::FolderToggleHidden
                        | Hit::AddGroup
                        | Hit::RemoveGroup(_)
                        | Hit::Studio(_)
                        | Hit::Route(_)
                        | Hit::LimitAll
                        | Hit::LimitUp
                        | Hit::LimitDown
                        | Hit::Source
                ) {
                    let target = FocusTarget::Hit(hit);
                    if !order.contains(&target) {
                        order.push(target);
                    }
                }
            }
        }

        order.push(FocusTarget::Hit(Hit::SaveKeepOpen));
        order.push(FocusTarget::Hit(Hit::Save));
        order.push(FocusTarget::Hit(Hit::Cancel));
        order
    }

    fn focus_target(&self) -> Option<FocusTarget> {
        self.focus_field
            .map(FocusTarget::Field)
            .or_else(|| self.focused.map(FocusTarget::Hit))
    }

    fn set_focus_target(&mut self, target: FocusTarget) {
        match target {
            FocusTarget::Field(field) => {
                let hit = match field {
                    Field::CardName => Hit::CardName,
                    Field::PageName => Hit::PageName,
                    other => Hit::EditPreference(other),
                };
                if !matches!(field, Field::CardName | Field::PageName) {
                    self.activate(hit);
                } else {
                    self.focus_field = Some(field);
                    self.sync_editors();
                }
                self.focused = Some(hit);
            }
            FocusTarget::Hit(hit) => {
                self.focus_field = None;
                self.focused = Some(hit);
            }
        }
    }

    fn sync_editors(&mut self) {
        if let Some(title) = self.selected_card_ref().map(|card| card.title.clone()) {
            if self.card_name.text() != title {
                self.card_name.set_text(&title);
            }
        } else {
            self.card_name.clear();
        }
        if let Some(title) = self.selected_page_ref().map(|page| page.title.clone()) {
            if self.page_name.text() != title {
                self.page_name.set_text(&title);
            }
        } else {
            self.page_name.clear();
        }
    }

    fn reset_scrolls(&mut self) {
        self.cards_scroll = 0.0;
        self.modules_scroll = 0.0;
        self.options_scroll = 0.0;
        self.page_scroll = 0.0;
        self.scrollbar = ScrollInteraction::default();
    }

    fn max_id(&self) -> u64 {
        self.config
            .cards
            .iter()
            .flat_map(|c| std::iter::once(&c.id).chain(c.pages.iter().map(|p| &p.id)))
            .filter_map(|id| id.rsplit('-').next()?.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
    }

    fn new_id(&mut self, prefix: &str) -> String {
        let id = format!("{prefix}-{}", self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn new_unique_id(&mut self, prefix: &str) -> String {
        loop {
            let id = self.new_id(prefix);
            let used = self
                .config
                .cards
                .iter()
                .any(|card| card.id == id || card.pages.iter().any(|page| page.id == id));
            if !used {
                return id;
            }
        }
    }

    pub fn bars(&self, layout: &Layout) -> Vec<(ScrollTarget, Bar)> {
        let mut bars = Vec::new();
        if let Some(bar) = Bar::new(
            layout.cards_body,
            Axis::Vertical,
            layout.cards_max_scroll,
            self.cards_scroll,
            false,
        ) {
            bars.push((ScrollTarget::Cards, bar));
        }
        if let Some(bar) = Bar::new(
            layout.modules_body,
            Axis::Vertical,
            layout.modules_max_scroll,
            self.modules_scroll,
            false,
        ) {
            bars.push((ScrollTarget::Modules, bar));
        }
        if let Some(bar) = Bar::new(
            layout.options_view,
            Axis::Vertical,
            layout.options_max_scroll,
            self.options_scroll,
            false,
        ) {
            bars.push((ScrollTarget::Options, bar));
        }
        for (_, bar) in &mut bars {
            if bar.axis == Axis::Vertical {
                bar.hotzone.left = (bar.hotzone.right - 18.0).max(bar.hotzone.left - 6.0);
            }
        }
        bars
    }
}

fn checked_move(index: usize, delta: i32, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let next = index as i32 + delta;
    (next >= 0 && next < len as i32).then_some(next as usize)
}

fn bounded_name(s: &str) -> String {
    mochi_core::text_util::truncate_with_ellipsis(s.trim(), 64, "…")
}

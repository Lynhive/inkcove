//! 绘制和命中共用 NavLayout。

use crate::ui::interaction::{HitList, ScrollState};
use std::collections::HashSet;

use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::settings_values::bounded_number as setting_number;
use super::theme::{self, Palette};
use super::widgets::{FieldLook, TextField};

/// `ai-prompts` 类型属于 AI 提示词配置，通过「Agent配置」入口访问，不在导航轨中列出。
pub const HIDDEN_TYPE_ID: &str = "ai-prompts";

/// 默认展开的库类型。
pub const DEFAULT_EXPANDED_TYPE: &str = "knowledge-base";

/// 九个内置入口，默认顺序与共享导航设置一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavItem {
    Home,
    Inbox,
    Knowledge,
    Favorites,
    Peers,
    Schedule,
    MochiAi,
    QuickNote,
    Recent,
    Templates,
    AgentConfig,
    Automations,
    Graph,
}

impl NavItem {
    pub fn id(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Inbox => "inbox",
            Self::Knowledge => "knowledge",
            Self::Favorites => "favorites",
            Self::Peers => "peers",
            Self::Schedule => "schedule",
            Self::MochiAi => "mochi-ai",
            Self::QuickNote => "notes",
            Self::Recent => "recent",
            Self::Templates => "templates",
            Self::AgentConfig => "agent-config",
            Self::Automations => "automations",
            Self::Graph => "graph",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|item| item.id() == id.trim())
    }

    pub const ALL: [NavItem; 11] = [
        NavItem::Home,
        NavItem::Inbox,
        NavItem::Favorites,
        NavItem::Peers,
        NavItem::Schedule,
        NavItem::MochiAi,
        NavItem::QuickNote,
        NavItem::Recent,
        NavItem::Templates,
        NavItem::Automations,
        NavItem::Graph,
    ];

    pub fn label_key(self) -> &'static str {
        match self {
            NavItem::Home => "ui.navigation.item.home",
            NavItem::Inbox => "ui.navigation.item.inbox",
            NavItem::Knowledge => "ui.navigation.item.knowledge",
            NavItem::Favorites => "ui.navigation.item.favorites",
            NavItem::Peers => "ui.navigation.item.peers",
            NavItem::Schedule => "ui.navigation.item.schedule",
            NavItem::MochiAi => "ui.navigation.item.ai",
            NavItem::QuickNote => "ui.navigation.item.quick_note",
            NavItem::Recent => "ui.navigation.item.recent",
            NavItem::Templates => "ui.navigation.item.templates",
            NavItem::AgentConfig => "ui.navigation.item.agent_config",
            NavItem::Automations => "ui.navigation.item.automations",
            NavItem::Graph => "ui.navigation.item.graph",
        }
    }

    pub fn label(self) -> &'static str {
        mochi_i18n::text(self.label_key())
    }

    pub fn icon(self) -> Icon {
        match self {
            NavItem::Home => Icon::HOME,
            NavItem::Inbox => Icon::INBOX,
            NavItem::Knowledge => Icon::FOLDER,
            NavItem::Favorites => Icon::STAR,
            NavItem::Peers => Icon::MESSAGE_SQUARE,
            NavItem::Schedule => Icon::CALENDAR_DAYS,
            NavItem::MochiAi => Icon::BOT,
            NavItem::QuickNote => Icon::BOOK_OPEN,
            NavItem::Recent => Icon::CLOCK,
            NavItem::Templates => Icon::LAYOUT_GRID,
            NavItem::AgentConfig => Icon::SPARKLES,
            NavItem::Automations => Icon::GIT_BRANCH,
            NavItem::Graph => Icon::WAYPOINTS,
        }
    }

    /// 官方插件导航返回对应包标识；主线入口返回 `None`。
    pub const fn required_pack(self) -> Option<mochi_core::official_packs::OfficialPackId> {
        use mochi_core::official_packs::OfficialPackId;
        match self {
            NavItem::Peers => Some(OfficialPackId::Peers),
            NavItem::Automations => Some(OfficialPackId::Automations),
            NavItem::Home
            | NavItem::Inbox
            | NavItem::Knowledge
            | NavItem::Favorites
            | NavItem::QuickNote
            | NavItem::Recent
            | NavItem::Templates
            | NavItem::MochiAi
            | NavItem::AgentConfig
            | NavItem::Schedule
            | NavItem::Graph => None,
        }
    }
}

/// 点到了导航轨的什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavHit {
    Collapse,
    /// 搜索按钮。
    Search,
    Item(NavItem),
    /// 库类型标题（下标指向 [`NavModel::types`]）。
    TypeHeader(usize),
    /// 库类型标题右侧的「+」。
    TypeAdd(usize),
    TypeIcon(usize),
    /// 库实例（下标指向 [`NavModel::libraries`] 的原始下标）。
    Library(usize),
    /// 正在输入的新建库输入框。
    NewLibraryField,
    Settings,
    PluginEntry(usize),
}

/// 导航轨的渲染数据完全由外部投影传入，不持有 `Shell` 引用。
pub struct NavModel<'a> {
    /// (类型 id, 类型名)。
    pub types: &'a [(String, String)],
    /// (所属类型 id, 库名)。下标是 `WorkspaceState::libraries` 的原始下标。
    pub libraries: &'a [(String, String)],
    /// 库的稳定 ID，与 `libraries` 使用相同的下标。
    pub library_ids: &'a [String],
    pub expanded_types: &'a HashSet<String>,
    /// 正在哪个类型下新建库，以及输入框。
    pub creating: Option<(&'a str, &'a TextField, &'a str)>,
    pub inbox_count: usize,
    pub peers_unread: usize,
    pub collapsed: bool,
    /// 高亮的固定入口。`None` 时没有入口高亮（例如打开了一个设置标签）。
    pub active_item: Option<NavItem>,
    pub plugin_entries: &'a [(String, String)],
    pub active_plugin: Option<usize>,
    pub selected_library: Option<usize>,
    pub hidden_libraries: HashSet<usize>,
    /// C-008：悬停的命中（画 hover 底色；只改画面，不触发动作）。
    pub hover: Option<NavHit>,
    /// C-008：没有页面 / 做不了的入口 → 置灰（不可点）。
    pub disabled: &'a [NavItem],
}

/// 可选的文件树外观投影；只用于绘制，不持有或持久化设置。
#[derive(Debug, Clone, Copy, Default)]
pub struct LibraryAppearance<'a> {
    /// 自定义 Lucide 名称或旧版 emoji/字符图标。
    pub icon: Option<&'a str>,
    /// `Styles::palette(path, true, ...)` 的结果；仅在路径有显式样式时传入。
    pub palette: Option<Palette>,
    /// 文件树样式解析出的原始背景色。
    pub background: Option<u32>,
}

/// 一次布局的产物：每个可点元素的矩形。
#[derive(Debug, Clone, Default)]
pub struct NavLayout {
    pub entries: Vec<(Rect, NavHit)>,
    /// 独立排列在主导航中的知识库，绘制时不再使用组内缩进。
    pub promoted_libraries: HashSet<usize>,
    /// 可滚动区的矩形与内容总高。
    pub scroll_area: Rect,
    pub content_height: f32,
}

impl NavLayout {
    pub fn hit(&self, x: f32, y: f32) -> Option<NavHit> {
        // 后加的元素优先：「+」画在标题行之上
        HitList::new(&self.entries)
            .last_at_where(x, y, |hit| {
                (matches!(hit, NavHit::Collapse | NavHit::Search | NavHit::Settings)
                    || self.scroll_area.contains(x, y))
            })
            .map(|(_, h)| *h)
    }

    pub fn rect_of(&self, hit: NavHit) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&hit)
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.scroll_area.height()).max_offset()
    }
}

// 尺寸（px）
const PAD_X: f32 = 16.0;
const PAD_X_COLLAPSED: f32 = 8.0;
const LOGO: f32 = 28.0;
// GlobalNavigation 的文字是 13px，沿用正文 1.8 的行高；py-1.5 再增加 12px。
// 展开态的行高依据文字行高计算（图标固定 20px）。
const ITEM_HEIGHT: f32 = 13.0 * 1.8 + 12.0;
const ITEM_HEIGHT_COLLAPSED: f32 = 40.0;
const ITEM_GAP: f32 = 1.0;
const ICON: f32 = 20.0;
const LIBRARY_ICON: f32 = 20.0;
const LIBRARY_ICON_LEFT: f32 = 18.0;
const LIBRARY_ICON_GAP: f32 = 8.0;
const RADIUS: f32 = 6.0;
const TYPE_HEADER_HEIGHT: f32 = 36.0;
const LIBRARY_ROW_HEIGHT: f32 = ITEM_HEIGHT;
const EMPTY_ROW_HEIGHT: f32 = 11.0 * 1.8 + 8.0;
const NEW_LIBRARY_ROW_HEIGHT: f32 = 32.0;

fn item_scale() -> f32 {
    setting_number("navigation.itemScale", 100.0, 50.0, 300.0) / 100.0
}

fn library_item_scale() -> f32 {
    setting_number("navigation.libraryItemScale", 100.0, 50.0, 300.0) / 100.0
}

fn item_height() -> f32 {
    (TextStyle::Body.font_size() * 1.8 + 12.0) * item_scale()
}

fn collapsed_item_height() -> f32 {
    ITEM_HEIGHT_COLLAPSED * item_scale()
}

fn library_item_height() -> f32 {
    (TextStyle::Body.font_size() * 1.8 + 12.0) * library_item_scale()
}

fn item_gap() -> f32 {
    ITEM_GAP * item_scale()
}

fn library_item_gap() -> f32 {
    setting_number("navigation.libraryItemSpacing", ITEM_GAP, 0.0, 48.0)
}

fn library_group_gap() -> f32 {
    setting_number("navigation.libraryGroupSpacing", 20.0, 0.0, 64.0)
}

fn item_icon_size() -> f32 {
    ICON * item_scale()
}

fn library_base_icon_size() -> f32 {
    setting_number("navigation.libraryIconSize", LIBRARY_ICON, 12.0, 28.0)
}

fn library_icon_size() -> f32 {
    library_base_icon_size() * library_item_scale()
}

fn library_text_offset(promoted: bool, base_icon: f32) -> f32 {
    if promoted {
        10.0 + base_icon + 10.0
    } else {
        LIBRARY_ICON_LEFT + base_icon + LIBRARY_ICON_GAP
    }
}

/// 新建知识库内联输入框的文字起点横坐标（含输入框自身 4px 内边距）。
pub fn new_library_field_text_left(row: Rect) -> f32 {
    let scale = library_item_scale();
    let base_icon = library_base_icon_size();
    row.left + library_text_offset(false, base_icon) * scale + 4.0
}

fn paint_library_icon(
    list: &mut DrawList,
    rect: Rect,
    custom: Option<&str>,
    size: f32,
    color: u32,
) {
    match custom.map(super::icons::classify_custom) {
        Some(super::icons::CustomIcon::Named(named)) => {
            list.icon_centered(rect, named, size, color);
        }
        Some(super::icons::CustomIcon::Glyph(glyph)) => {
            list.push_clip(rect);
            scaled_text(
                list,
                rect,
                glyph,
                TextStyle::Body,
                color,
                Align::Center,
                (size * 0.85) / TextStyle::Body.font_size(),
            );
            list.pop_clip();
        }
        Some(super::icons::CustomIcon::Unknown) | None => {
            list.icon_centered(rect, Icon::FOLDER, size, color);
        }
    }
}

fn item_radius() -> f32 {
    RADIUS * item_scale()
}

fn scaled_text(
    list: &mut DrawList,
    rect: Rect,
    text: impl Into<String>,
    style: TextStyle,
    color: u32,
    align: Align,
    scale: f32,
) {
    let start = list.cmds().len();
    list.text_aligned(rect, text, style, color, align);
    if (scale - 1.0).abs() > f32::EPSILON {
        list.scale_text_since(start, scale);
    }
}

/// 算一次布局。`scroll` 是可滚动区已滚过的像素。
pub fn layout(model: &NavModel, area: Rect, scroll: f32) -> NavLayout {
    let mut out = NavLayout::default();
    if area.is_empty() {
        return out;
    }
    let collapsed = model.collapsed;
    let pad_x = if collapsed { PAD_X_COLLAPSED } else { PAD_X };

    // ── 头部 ──
    let mut y = area.top + 16.0;
    if collapsed {
        // flex-col gap-2：logo 在上，折叠按钮在下
        let cx = (area.left + area.right) / 2.0;
        y += LOGO + 8.0;
        out.entries
            .push((Rect::from_size(cx - 12.0, y, 24.0, 24.0), NavHit::Collapse));
        y += 24.0 + 12.0;
        out.entries.push((
            Rect::new(area.left + pad_x, y, area.right - pad_x, y + 36.0),
            NavHit::Search,
        ));
        y += 36.0;
    } else {
        out.entries.push((
            Rect::from_size(
                area.right - pad_x - 24.0,
                y + (LOGO - 24.0) / 2.0,
                24.0,
                24.0,
            ),
            NavHit::Collapse,
        ));
        y += LOGO + 12.0;
        out.entries.push((
            Rect::new(area.left + pad_x, y, area.right - pad_x, y + ITEM_HEIGHT),
            NavHit::Search,
        ));
        y += ITEM_HEIGHT;
    }
    y += 8.0; // pb-2
    let header_bottom = y;

    // ── 底部（先算，可滚动区夹在中间）──
    let row_h = if collapsed {
        collapsed_item_height()
    } else {
        item_height()
    };
    let settings_block = row_h + 16.0;
    let settings_top = area.bottom - settings_block;
    out.entries.push((
        Rect::new(
            area.left + 8.0,
            settings_top + 8.0,
            area.right - 8.0,
            settings_top + 8.0 + row_h,
        ),
        NavHit::Settings,
    ));
    let scroll_bottom = settings_top;
    out.scroll_area = Rect::new(
        area.left,
        header_bottom,
        area.right,
        scroll_bottom.max(header_bottom),
    );

    // ── 可滚动区 ──
    let x0 = area.left + 8.0;
    let x1 = area.right - 8.0;
    let mut cy = header_bottom + 4.0 - scroll; // py-1
    let preferences = super::navigation_preferences::Preferences::read();
    let installed_packs = super::settings_values::installed_packs();
    let mut main_rows = 0;
    for entry in &preferences.entries {
        use super::navigation_preferences::Entry;
        let (hit, height) = match entry {
            Entry::Fixed(item)
                if !preferences.hidden.contains(item)
                    && item
                        .required_pack()
                        .is_none_or(|pack| installed_packs.supports(pack)) =>
            {
                (NavHit::Item(*item), row_h)
            }
            Entry::Library(id) => {
                let Some(index) = model.library_ids.iter().position(|value| value == id) else {
                    continue;
                };
                if model
                    .libraries
                    .get(index)
                    .is_none_or(|(kind, _)| kind != DEFAULT_EXPANDED_TYPE)
                    || model.hidden_libraries.contains(&index)
                {
                    continue;
                }
                out.promoted_libraries.insert(index);
                let height = if collapsed {
                    ITEM_HEIGHT_COLLAPSED * library_item_scale()
                } else {
                    library_item_height()
                };
                (NavHit::Library(index), height)
            }
            _ => continue,
        };
        if main_rows > 0 {
            cy += item_gap();
        }
        out.entries.push((Rect::new(x0, cy, x1, cy + height), hit));
        cy += height;
        main_rows += 1;
    }
    for (index, _) in model.plugin_entries.iter().enumerate() {
        cy += item_gap();
        out.entries.push((
            Rect::new(x0, cy, x1, cy + row_h),
            NavHit::PluginEntry(index),
        ));
        cy += row_h;
    }

    let shown_types: Vec<(usize, &(String, String))> = model
        .types
        .iter()
        .enumerate()
        .filter(|(_, (id, _))| id != HIDDEN_TYPE_ID)
        .collect();

    if !collapsed {
        if main_rows > 0 || !model.plugin_entries.is_empty() {
            cy += library_group_gap(); // 仅当导航组非空时，才在资料库之间留出间距。
        }
        for (ti, (type_id, _)) in &shown_types {
            let header = Rect::new(x0 + 10.0, cy, x1 - 10.0, cy + TYPE_HEADER_HEIGHT);
            out.entries.push((header, NavHit::TypeHeader(*ti)));
            out.entries.push((
                Rect::new(header.right - 16.0, header.top, header.right, header.bottom),
                NavHit::TypeAdd(*ti),
            ));
            cy += TYPE_HEADER_HEIGHT + 4.0; // mb-1

            if model.expanded_types.contains(type_id.as_str()) {
                let mut any = false;
                for (li, (kind, _)) in model.libraries.iter().enumerate() {
                    if kind == type_id
                        && !model.hidden_libraries.contains(&li)
                        && !out.promoted_libraries.contains(&li)
                    {
                        if any {
                            cy += library_item_gap();
                        }
                        let height = library_item_height();
                        out.entries
                            .push((Rect::new(x0, cy, x1, cy + height), NavHit::Library(li)));
                        cy += height;
                        any = true;
                    }
                }
                let creating_here = matches!(model.creating, Some((t, _, _)) if t == type_id);
                if !any && !creating_here {
                    cy += EMPTY_ROW_HEIGHT;
                }
                if creating_here {
                    if any {
                        cy += library_item_gap();
                    }
                    out.entries.push((
                        Rect::new(x0, cy, x1, cy + NEW_LIBRARY_ROW_HEIGHT),
                        NavHit::NewLibraryField,
                    ));
                    cy += NEW_LIBRARY_ROW_HEIGHT;
                    // 错误提示行
                    if matches!(model.creating, Some((_, _, err)) if !err.is_empty()) {
                        cy += 18.0;
                    }
                }
            }
            cy += 12.0; // mb-3
        }
    } else if !shown_types.is_empty() {
        if main_rows > 0 || !model.plugin_entries.is_empty() {
            cy += 12.0 + 1.0 + 12.0; // mt-3 border-t pt-3
        }
        for (i, (ti, _)) in shown_types.iter().enumerate() {
            if i > 0 {
                cy += item_gap();
            }
            let height = collapsed_item_height();
            out.entries
                .push((Rect::new(x0, cy, x1, cy + height), NavHit::TypeIcon(*ti)));
            cy += height;
        }
    }
    cy += 4.0; // py-1
    out.content_height = cy + scroll - header_bottom;

    // 滚出可滚动区的条目不参与命中
    let sa = out.scroll_area;
    out.entries.retain(|(r, hit)| match hit {
        NavHit::Collapse | NavHit::Search | NavHit::Settings => true,
        _ => r.bottom > sa.top && r.top < sa.bottom,
    });
    out
}

/// 画导航轨。
pub fn paint(
    list: &mut DrawList,
    area: Rect,
    model: &NavModel,
    lay: &NavLayout,
    scroll: f32,
    p: &Palette,
) {
    paint_with_library_appearances(list, area, model, lay, scroll, p, None);
}

/// 画导航轨，并可选地应用按库路径解析的文件树外观。
pub fn paint_with_library_appearances(
    list: &mut DrawList,
    area: Rect,
    model: &NavModel,
    lay: &NavLayout,
    scroll: f32,
    p: &Palette,
    library_appearances: Option<&[Option<LibraryAppearance<'_>>]>,
) {
    if area.is_empty() {
        return;
    }
    let collapsed = model.collapsed;
    let scale = item_scale();
    let library_scale = library_item_scale();
    let icon_size = item_icon_size();
    let radius = item_radius();
    let bg = p.area_navigation_default;
    list.push_clip(area);

    // ── 头部 ──
    let pad_x = if collapsed { PAD_X_COLLAPSED } else { PAD_X };
    let top = area.top + 16.0;
    if collapsed {
        let cx = (area.left + area.right) / 2.0;
        list.logo(Rect::from_size(cx - LOGO / 2.0, top, LOGO, LOGO));
    } else {
        list.logo(Rect::from_size(area.left + pad_x, top, LOGO, LOGO));
        list.text(
            Rect::new(
                area.left + pad_x + LOGO + 8.0,
                top,
                area.right - pad_x - 24.0,
                top + LOGO,
            ),
            mochi_i18n::text("ui.chrome.app_name"),
            TextStyle::Title,
            p.foreground,
        );
    }
    if let Some(r) = lay.rect_of(NavHit::Collapse) {
        let icon = if collapsed {
            Icon::CHEVRON_RIGHT
        } else {
            Icon::CHEVRON_LEFT
        };
        list.icon_centered(r, icon, 16.0, p.muted);
    }
    if let Some(r) = lay.rect_of(NavHit::Search) {
        if collapsed {
            list.icon_centered(r, Icon::SEARCH, ICON, p.muted);
        } else {
            list.icon_centered(
                Rect::new(r.left + 10.0, r.top, r.left + 26.0, r.bottom),
                Icon::SEARCH,
                16.0,
                p.muted,
            );
            list.text(
                Rect::new(r.left + 34.0, r.top, r.right - 10.0, r.bottom),
                mochi_i18n::text("ui.navigation.search"),
                TextStyle::Body,
                p.muted,
            );
        }
    }

    // ── 可滚动区 ──
    let sa = lay.scroll_area;
    list.push_clip(sa);
    for (r, hit) in &lay.entries {
        let hovered = model.hover == Some(*hit);
        if hovered {
            list.rounded_rect(*r, radius, p.surface_muted);
        }
        match hit {
            NavHit::Item(item) => {
                let active = model.active_item == Some(*item);
                let disabled = model.disabled.contains(item);
                let color = if disabled {
                    theme::mix(p.muted, bg, 0.55)
                } else if active {
                    p.accent_text()
                } else {
                    p.muted
                };
                if active && !disabled {
                    list.rounded_rect(*r, radius, p.selection_background_on(bg));
                }
                let badge = match *item {
                    NavItem::Inbox => model.inbox_count,
                    NavItem::Peers => model.peers_unread,
                    _ => 0,
                };
                let badge_urgent = *item == NavItem::Peers;
                if collapsed {
                    list.icon_centered(*r, item.icon(), icon_size, color);
                    if badge > 0 {
                        // 折叠时没地方放数字，用一个圆点保住「有东西待处理」的信号
                        let cx = (r.left + r.right) / 2.0 + icon_size / 2.0;
                        let cy = (r.top + r.bottom) / 2.0 - icon_size / 2.0;
                        list.rounded_rect(
                            Rect::new(
                                cx - 4.0 * scale,
                                cy - 4.0 * scale,
                                cx + 4.0 * scale,
                                cy + 4.0 * scale,
                            ),
                            4.0 * scale,
                            bg,
                        );
                        list.rounded_rect(
                            Rect::new(
                                cx - 2.0 * scale,
                                cy - 2.0 * scale,
                                cx + 2.0 * scale,
                                cy + 2.0 * scale,
                            ),
                            2.0 * scale,
                            if badge_urgent { 0xEF4444 } else { p.accent },
                        );
                    }
                } else {
                    // gap-2.5 px-2.5：图标 20 在左内边距 10 之后
                    list.icon_centered(
                        Rect::new(
                            r.left + 10.0 * scale,
                            r.top,
                            r.left + 30.0 * scale,
                            r.bottom,
                        ),
                        item.icon(),
                        icon_size,
                        color,
                    );
                    let mut text_right = r.right - 10.0 * scale;
                    if badge > 0 {
                        let label = if badge > 99 {
                            "99+".to_owned()
                        } else {
                            badge.to_string()
                        };
                        let w = (super::text::measure(&label, TextStyle::Caption) + 12.0) * scale;
                        let br = Rect::new(
                            r.right - 10.0 * scale - w,
                            r.top + 7.0 * scale,
                            r.right - 10.0 * scale,
                            r.bottom - 7.0 * scale,
                        );
                        list.rounded_rect(
                            br,
                            br.height() / 2.0,
                            if badge_urgent {
                                0xEF4444
                            } else {
                                theme::mix(p.accent, bg, 0.12)
                            },
                        );
                        scaled_text(
                            list,
                            br,
                            label,
                            TextStyle::Caption,
                            if badge_urgent {
                                0xFFFFFF
                            } else {
                                p.accent_text()
                            },
                            Align::Center,
                            scale,
                        );
                        text_right = br.left - 6.0 * scale;
                    }
                    scaled_text(
                        list,
                        Rect::new(r.left + 40.0 * scale, r.top, text_right, r.bottom),
                        item.label(),
                        TextStyle::Body,
                        color,
                        Align::Leading,
                        scale,
                    );
                }
            }
            NavHit::PluginEntry(index) => {
                let active = model.active_plugin == Some(*index);
                let color = if active { p.accent_text() } else { p.muted };
                if active {
                    list.rounded_rect(*r, radius, p.selection_background_on(bg));
                }
                if collapsed {
                    list.icon_centered(*r, Icon::PUZZLE, icon_size, color);
                } else if let Some((_, title)) = model.plugin_entries.get(*index) {
                    list.icon_centered(
                        Rect::new(
                            r.left + 10.0 * scale,
                            r.top,
                            r.left + 30.0 * scale,
                            r.bottom,
                        ),
                        Icon::PUZZLE,
                        icon_size,
                        color,
                    );
                    scaled_text(
                        list,
                        Rect::new(
                            r.left + 40.0 * scale,
                            r.top,
                            r.right - 10.0 * scale,
                            r.bottom,
                        ),
                        title,
                        TextStyle::Body,
                        color,
                        Align::Leading,
                        scale,
                    );
                }
            }
            NavHit::TypeHeader(ti) => {
                let (type_id, name) = &model.types[*ti];
                let expanded = model.expanded_types.contains(type_id.as_str());
                let chevron = if expanded {
                    Icon::CHEVRON_DOWN
                } else {
                    Icon::CHEVRON_RIGHT
                };
                list.icon_centered(
                    Rect::new(r.left, r.top, r.left + 12.0, r.bottom),
                    chevron,
                    12.0,
                    p.muted,
                );
                // uppercase tracking-wider：中文没有大小写，英文类型名转大写
                list.text(
                    Rect::new(r.left + 16.0, r.top, r.right - 20.0, r.bottom),
                    name.to_uppercase(),
                    TextStyle::Caption,
                    p.muted,
                );
            }
            NavHit::TypeAdd(_) => {
                list.icon_centered(*r, Icon::PLUS, 12.0, p.muted);
            }
            NavHit::TypeIcon(ti) => {
                let (type_id, _) = &model.types[*ti];
                let first_shown =
                    model.types.iter().position(|(id, _)| id != HIDDEN_TYPE_ID) == Some(*ti);
                let has_selected = match model.selected_library {
                    Some(index) => {
                        !lay.promoted_libraries.contains(&index)
                            && model
                                .libraries
                                .get(index)
                                .is_some_and(|(kind, _)| kind == type_id)
                    }
                    None => model.active_item == Some(NavItem::Knowledge) && first_shown,
                };
                let color = if has_selected {
                    p.accent_text()
                } else {
                    p.muted
                };
                if has_selected {
                    list.rounded_rect(*r, radius, p.selection_background_on(bg));
                }
                list.icon_centered(*r, Icon::FOLDER, icon_size, color);
            }
            NavHit::Library(li) => {
                let (_, name) = &model.libraries[*li];
                let promoted = lay.promoted_libraries.contains(li);
                let selected = model.selected_library == Some(*li);
                let appearance = library_appearances
                    .and_then(|appearances| appearances.get(*li))
                    .and_then(|appearance| *appearance);
                let styled_palette = appearance.and_then(|appearance| appearance.palette);
                let styled_background = appearance.and_then(|appearance| appearance.background);
                let row_background = if selected {
                    if styled_background.is_some() {
                        styled_palette
                            .map(|palette| palette.surface_muted)
                            .or(Some(p.background))
                    } else {
                        Some(p.background)
                    }
                } else {
                    styled_background
                };
                if let Some(background) = row_background {
                    list.rounded_rect(*r, radius, background);
                }
                let color = styled_palette.map_or_else(
                    || if selected { p.foreground } else { p.muted },
                    |palette| palette.foreground,
                );
                let base_icon = library_base_icon_size();
                let icon_left = if promoted { 10.0 } else { LIBRARY_ICON_LEFT };
                let icon_width = base_icon;
                let text_left = library_text_offset(promoted, base_icon);
                let size = if collapsed {
                    library_icon_size()
                        .min((r.width() - 8.0).max(12.0))
                        .min((r.height() - 8.0).max(12.0))
                } else {
                    library_icon_size()
                };
                let icon_rect = if collapsed {
                    *r
                } else {
                    Rect::new(
                        r.left + icon_left * library_scale,
                        r.top,
                        r.left + (icon_left + icon_width) * library_scale,
                        r.bottom,
                    )
                };
                let icon_color = if appearance.is_some() {
                    styled_palette.map_or(p.muted, |palette| palette.muted)
                } else if promoted {
                    color
                } else {
                    theme::mix(p.muted, bg, 0.4)
                };
                paint_library_icon(
                    list,
                    icon_rect,
                    appearance.and_then(|appearance| appearance.icon),
                    size,
                    icon_color,
                );
                if collapsed {
                    continue;
                }
                scaled_text(
                    list,
                    Rect::new(
                        r.left + text_left * library_scale,
                        r.top,
                        r.right - 10.0 * library_scale,
                        r.bottom,
                    ),
                    super::text::ellipsize(
                        name,
                        TextStyle::Body,
                        (r.width() / library_scale - text_left - 10.0).max(10.0),
                    ),
                    TextStyle::Body,
                    color,
                    Align::Leading,
                    library_scale,
                );
            }
            NavHit::NewLibraryField => {
                if let Some((_, field, err)) = model.creating {
                    let base_icon = library_base_icon_size();
                    let text_left = library_text_offset(false, base_icon);
                    list.icon_centered(
                        Rect::new(
                            r.left + LIBRARY_ICON_LEFT * library_scale,
                            r.top,
                            r.left + (LIBRARY_ICON_LEFT + base_icon) * library_scale,
                            r.bottom,
                        ),
                        Icon::FOLDER,
                        library_icon_size(),
                        theme::mix(p.muted, bg, 0.4),
                    );
                    let field_rect = Rect::new(
                        r.left + text_left * library_scale,
                        r.top + 4.0,
                        r.right - 10.0 * library_scale,
                        r.bottom - 4.0,
                    );
                    // 输入框不可变借用地画：克隆一份（几十字节），避免让模型持有 &mut
                    let mut f = field.clone();
                    f.paint(list, field_rect, true, p, FieldLook::inline(p));
                    if !err.is_empty() {
                        list.text(
                            Rect::new(
                                (field_rect.left - 2.0).max(r.left),
                                r.bottom,
                                r.right,
                                r.bottom + 18.0,
                            ),
                            err,
                            TextStyle::Caption,
                            p.danger,
                        );
                    }
                }
            }
            _ => {}
        }
    }
    // 展开但为空的类型显示「暂无」占位提示
    if !collapsed {
        let mut prev_header: Option<Rect> = None;
        for (r, hit) in &lay.entries {
            if let NavHit::TypeHeader(ti) = hit {
                let (type_id, _) = &model.types[*ti];
                let expanded = model.expanded_types.contains(type_id.as_str());
                let has_lib = model
                    .libraries
                    .iter()
                    .enumerate()
                    .any(|(index, (kind, _))| {
                        kind == type_id
                            && !model.hidden_libraries.contains(&index)
                            && !lay.promoted_libraries.contains(&index)
                    });
                let creating_here = matches!(model.creating, Some((t, _, _)) if t == type_id);
                if expanded && !has_lib && !creating_here {
                    let top = r.bottom + 4.0;
                    list.text(
                        Rect::new(r.left + 14.0, top, r.right, top + EMPTY_ROW_HEIGHT),
                        mochi_i18n::text("ui.navigation.empty_type"),
                        TextStyle::Caption,
                        p.muted,
                    );
                }
                prev_header = Some(*r);
            }
        }
        let _ = prev_header;
    } else if lay.entries.iter().any(|(_, h)| {
        matches!(
            h,
            NavHit::Item(_) | NavHit::Library(_) | NavHit::PluginEntry(_)
        )
    }) {
        if let Some((first, _)) = lay
            .entries
            .iter()
            .find(|(_, h)| matches!(h, NavHit::TypeIcon(_)))
        {
            list.hline(
                area.left + 8.0,
                area.right - 8.0,
                first.top - 13.0,
                p.border,
            );
        }
    }
    list.pop_clip();

    // ── 底部 ──
    if let Some(r) = lay.rect_of(NavHit::Settings) {
        if collapsed {
            list.icon_centered(r, Icon::SETTINGS, icon_size, p.muted);
        } else {
            list.icon_centered(
                Rect::new(
                    r.left + 10.0 * scale,
                    r.top,
                    r.left + 30.0 * scale,
                    r.bottom,
                ),
                Icon::SETTINGS,
                icon_size,
                p.muted,
            );
            scaled_text(
                list,
                Rect::new(
                    r.left + 40.0 * scale,
                    r.top,
                    r.right - 10.0 * scale,
                    r.bottom,
                ),
                mochi_i18n::text("ui.common.settings"),
                TextStyle::Body,
                p.muted,
                Align::Leading,
                scale,
            );
        }
    }
    let _ = scroll;
    list.pop_clip();
}

#[cfg(all(test, windows))]
mod tests;

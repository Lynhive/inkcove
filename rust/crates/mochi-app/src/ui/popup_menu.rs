//! 通用弹出菜单组件，集中管理菜单数据、几何布局、输入路由与绘制。
//! 调用方只需提供 `MenuItem` 动作列表，无需自行计算行高或移动菜单矩形。
//!
//! 指针右键菜单使用 `open_at`，锚定控件菜单使用 `open_anchored`，级联子菜单使用
//! `open_submenu_at`。图标、勾选、色块、快捷键、分隔线及禁用/危险态均通过条目元数据传入。
//! 指针与滚轮输入统一经由本组件转发，键盘上下选择使用 `move_selection`。
//! `replace_items` 在过滤后仍保留原始锚点；布局持有方可通过 `reanchor_anchored` /
//! `reanchor_beside` 更新锚点并用 `with_min_width` 设定最小宽度，切勿直接改写 `rect`。
use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text;
use super::theme::{self, Palette};
use super::widgets::{FieldLook, TextField};
use crate::ui::interaction::{hit_region, ScrollState};
pub mod color_palette;
pub use color_palette::{ColorPaletteConfig, DefaultSwatch};

// ---------- 弹出菜单 ----------

/// 菜单里的一项。
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem<A: Clone> {
    pub label: String,
    /// 搜索别名不参与布局，例如图标的英文 ID、分类与样式。
    pub search_terms: String,
    pub icon: Option<Icon>,
    /// Semantic selection and color swatch; labels stay plain text.
    pub checked: bool,
    pub color: Option<u32>,
    /// 画在尾部的可选键盘加速键。
    pub shortcut: Option<String>,
    pub action: A,
    /// 危险操作（删除）用 danger 色。
    pub danger: bool,
    /// 项之上画一条分隔线。
    pub separator_before: bool,
    pub disabled: bool,
    /// 次要的非交互文案，比如「按 Esc 关闭」的提示。
    pub hint: bool,
    pub has_submenu: bool,
    /// 可选的系统字体族预览；设置后菜单项名称按该字体族渲染。
    pub font_family: Option<String>,
}

impl<A: Clone> MenuItem<A> {
    pub fn new(label: impl Into<String>, action: A) -> Self {
        MenuItem {
            label: label.into(),
            search_terms: String::new(),
            icon: None,
            checked: false,
            color: None,
            shortcut: None,
            action,
            danger: false,
            separator_before: false,
            disabled: false,
            hint: false,
            has_submenu: false,
            font_family: None,
        }
    }
    pub fn font_family(mut self, family: impl Into<String>) -> Self {
        self.font_family = Some(family.into());
        self
    }
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    pub fn color(mut self, color: u32) -> Self {
        self.color = Some(color);
        self
    }
    pub fn search_terms(mut self, terms: impl Into<String>) -> Self {
        self.search_terms = terms.into();
        self
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn separated(mut self) -> Self {
        self.separator_before = true;
        self
    }
    pub fn disabled(mut self, v: bool) -> Self {
        self.disabled = v;
        self
    }
    pub fn shortcut(mut self, value: impl Into<String>) -> Self {
        self.shortcut = Some(value.into());
        self
    }
    pub fn hint(mut self) -> Self {
        self.disabled = true;
        self.hint = true;
        self
    }
}

/// 紧凑桌面菜单，共用图标栏和尾部箭头栏，分隔线独立占位。
pub const MENU_MIN_WIDTH: f32 = 200.0;
pub const MENU_PADDING: f32 = 4.0;
pub const MENU_ITEM_HEIGHT: f32 = 36.0;
pub const MENU_SEPARATOR_HEIGHT: f32 = 9.0;
pub const MENU_RADIUS: f32 = 8.0;
pub(super) const MENU_SEARCH_HEIGHT: f32 = 44.0;
pub(super) const MENU_MAX_LIST_HEIGHT: f32 = MENU_ITEM_HEIGHT * 16.0;

/// Original request, independent of collision-adjusted output geometry.
#[derive(Debug, Clone, Copy)]
enum MenuPlacement {
    Point(f32, f32),
    Anchor(Rect),
    Beside { parent: Rect, row: Rect },
}

/// 打开着的弹出菜单。位置在打开时定死（右键点哪儿就在哪儿），
/// 超出视口时向内翻折，对齐 Radix 的 `collisionPadding` 行为。
#[derive(Debug, Clone)]
pub struct Menu<A: Clone> {
    pub items: Vec<MenuItem<A>>,
    pub rect: Rect,
    placement: MenuPlacement,
    minimum_width: f32,
    pub hover: Option<usize>,
    /// 子菜单保持挂在触发行上。放在同一浮层里，子菜单打开时
    /// 父菜单才依然可见。
    pub submenu: Option<Box<Menu<A>>>,
    pub submenu_source: Option<usize>,
    pub(super) scroll: f32,
    scrollbar: super::overlay_scrollbar::Interaction<()>,
    /// 长列表选择器（如代码语言）用的可选「输入即筛选」字段。
    pub search: Option<TextField>,
    color_palette: Option<color_palette::ColorPalette<A>>,
}

fn menu_min_width() -> f32 {
    super::settings_values::number("menu.minWidth", MENU_MIN_WIDTH)
}
fn menu_padding() -> f32 {
    super::settings_values::number("menu.padding", MENU_PADDING)
}
fn menu_item_height() -> f32 {
    super::settings_values::number("menu.itemHeight", MENU_ITEM_HEIGHT)
        .max(TextStyle::Label.line_height() + 8.0)
}
fn menu_separator_height() -> f32 {
    super::settings_values::number("menu.separatorHeight", MENU_SEPARATOR_HEIGHT)
}
fn menu_radius() -> f32 {
    super::settings_values::number("menu.radius", MENU_RADIUS)
}

pub fn paint_menu_surface(list: &mut DrawList, rect: Rect, p: &Palette) {
    let radius = menu_radius();
    list.elevation(rect, radius, super::draw::Elevation::Popover, p);
    list.rounded_rect(rect, radius, p.surface_elevated);
    list.rounded_border(rect, radius, p.border);
}

impl<A: Clone> Menu<A> {
    pub fn open_at(items: Vec<MenuItem<A>>, x: f32, y: f32, viewport: Rect) -> Self {
        Self::open(items, x, y, viewport, None)
    }

    /// Recompute from the original request, never the collision-adjusted result.
    pub fn replace_items(&mut self, items: Vec<MenuItem<A>>, viewport: Rect) {
        if self.color_palette.take().is_some() {
            self.search = None;
        }
        self.items = items;
        self.hover = None;
        self.submenu = None;
        self.submenu_source = None;
        self.scroll = 0.0;
        self.scrollbar.end();
        self.constrain_to_viewport(viewport);
    }

    /// A picker can match its control without overriding the component's geometry.
    pub fn with_min_width(mut self, width: f32, viewport: Rect) -> Self {
        self.minimum_width = width.max(0.0);
        self.constrain_to_viewport(viewport);
        self
    }

    /// Update an external parent anchor (for menus owned by a different controller).
    pub fn reanchor_beside(&mut self, parent: Rect, row: Rect, viewport: Rect) {
        self.placement = MenuPlacement::Beside { parent, row };
        self.constrain_to_viewport(viewport);
    }

    pub fn reanchor_anchored(&mut self, anchor: Rect, viewport: Rect) {
        self.placement = MenuPlacement::Anchor(anchor);
        self.constrain_to_viewport(viewport);
    }

    /// Keep a separately owned parent popup clear using the same collision policy.
    pub fn avoid_overlap(&mut self, obstacle: Rect, viewport: Rect) {
        if !self.rect.intersect(&obstacle).is_empty() {
            let reserved = match self.placement {
                MenuPlacement::Beside { parent, .. } => Rect::new(
                    parent.left.min(obstacle.left),
                    parent.top.min(obstacle.top),
                    parent.right.max(obstacle.right),
                    parent.bottom.max(obstacle.bottom),
                ),
                _ => obstacle,
            };
            let row = Rect::from_size(
                reserved.left,
                self.rect.top,
                reserved.width(),
                menu_item_height(),
            );
            self.position_beside(reserved, row, viewport);
        }
        let anchor = self.submenu_source.and_then(|index| self.item_rect(index));
        if let Some(child) = self.submenu.as_deref_mut() {
            if let Some(row) = anchor {
                child.reanchor_beside(self.rect, row, viewport);
            }
            child.avoid_overlap(obstacle, viewport);
        }
    }

    fn dimensions(&self, viewport: Rect) -> (f32, f32) {
        if self.color_palette.is_some() {
            return self.color_palette_dimensions(viewport);
        }
        let bounds = Self::viewport_bounds(viewport);
        let width = self
            .items
            .iter()
            .map(|item| {
                text::measure(&item.label, TextStyle::Label)
                    + menu_padding() * 2.0
                    + 16.0
                    + 28.0
                    + 12.0
                    + 24.0
                    + item
                        .shortcut
                        .as_deref()
                        .map(|s| text::measure(s, TextStyle::Caption) + 20.0)
                        .unwrap_or(0.0)
            })
            .fold(menu_min_width().max(self.minimum_width), f32::max)
            .min(bounds.width().max(0.0));
        let content = self
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                menu_item_height()
                    + if i > 0 && item.separator_before {
                        menu_separator_height()
                    } else {
                        0.0
                    }
            })
            .sum::<f32>();
        let header = if self.search.is_some() {
            MENU_SEARCH_HEIGHT
        } else {
            0.0
        };
        let rows = super::settings_values::number("menu.visibleRows", 16.0)
            .floor()
            .max(1.0);
        let height = (menu_padding() * 2.0 + header + content.min(menu_item_height() * rows))
            .min(bounds.height().max(0.0));
        (width, height)
    }

    fn viewport_bounds(viewport: Rect) -> Rect {
        let x = 8.0_f32.min(viewport.width().max(0.0) / 2.0);
        let y = 8.0_f32.min(viewport.height().max(0.0) / 2.0);
        Rect::new(
            viewport.left + x,
            viewport.top + y,
            viewport.right - x,
            viewport.bottom - y,
        )
    }

    fn open(
        items: Vec<MenuItem<A>>,
        x: f32,
        y: f32,
        viewport: Rect,
        search: Option<TextField>,
    ) -> Self {
        let mut menu = Menu {
            items,
            rect: Rect::ZERO,
            placement: MenuPlacement::Point(x, y),
            minimum_width: 0.0,
            hover: None,
            submenu: None,
            submenu_source: None,
            scroll: 0.0,
            scrollbar: Default::default(),
            search,
            color_palette: None,
        };
        menu.constrain_to_viewport(viewport);
        menu
    }

    /// 打开一个贴着父菜单完整外框的子菜单。默认放在右侧，若视口不够则翻到左侧；
    /// 两侧都放不下时选择空间较大的一侧，并把菜单宽度限制在该侧的可用范围内。
    pub fn open_beside(
        items: Vec<MenuItem<A>>,
        parent_rect: Rect,
        anchor_rect: Rect,
        viewport: Rect,
    ) -> Self {
        Self::open_beside_with_search(items, parent_rect, anchor_rect, viewport, None)
    }

    pub fn open_searchable_beside(
        items: Vec<MenuItem<A>>,
        parent_rect: Rect,
        anchor_rect: Rect,
        viewport: Rect,
        placeholder: &str,
    ) -> Self {
        Self::open_beside_with_search(
            items,
            parent_rect,
            anchor_rect,
            viewport,
            Some(TextField::new(placeholder)),
        )
    }

    fn open_beside_with_search(
        items: Vec<MenuItem<A>>,
        parent_rect: Rect,
        anchor_rect: Rect,
        viewport: Rect,
        search: Option<TextField>,
    ) -> Self {
        let mut menu = Self::open(items, viewport.left, anchor_rect.top, viewport, search);
        menu.placement = MenuPlacement::Beside {
            parent: parent_rect,
            row: anchor_rect,
        };
        menu.constrain_to_viewport(viewport);
        menu
    }

    fn position_beside(&mut self, parent_rect: Rect, anchor_rect: Rect, viewport: Rect) {
        let pad_x = 8.0_f32.min(viewport.width().max(0.0) / 2.0);
        let pad_y = 8.0_f32.min(viewport.height().max(0.0) / 2.0);
        let bounds = Rect::new(
            viewport.left + pad_x,
            viewport.top + pad_y,
            viewport.right - pad_x,
            viewport.bottom - pad_y,
        );
        let gap = 4.0;
        let desired_width = self.rect.width().min(bounds.width().max(0.0));
        let right_width = (bounds.right - parent_rect.right - gap).max(0.0);
        let left_width = (parent_rect.left - gap - bounds.left).max(0.0);
        if right_width < 80.0 && left_width < 80.0 {
            self.position_anchored(parent_rect, viewport);
            return;
        }
        let opens_right = if desired_width <= right_width {
            true
        } else if desired_width <= left_width {
            false
        } else {
            right_width >= left_width
        };
        let available_width = if opens_right { right_width } else { left_width };
        let width = desired_width.min(available_width);
        let left = if opens_right {
            parent_rect.right + gap
        } else {
            parent_rect.left - gap - width
        };
        let height = self.rect.height().min(bounds.height().max(0.0));
        // Align the first child row with its trigger, accounting for the child's padding.
        let top = (anchor_rect.top
            - if self.search.is_none() {
                menu_padding()
            } else {
                0.0
            })
        .clamp(bounds.top, (bounds.bottom - height).max(bounds.top));
        self.rect = Rect::from_size(left, top, width, height);
    }

    /// 让下拉框贴着它的控件。优先放控件下方；下方空间不足时翻到上方，
    /// 超长列表可滚动。
    pub fn open_anchored(items: Vec<MenuItem<A>>, anchor: Rect, viewport: Rect) -> Self {
        Self::open_anchored_with_search(items, anchor, viewport, None)
    }

    pub fn open_searchable_anchored(
        items: Vec<MenuItem<A>>,
        anchor: Rect,
        viewport: Rect,
        placeholder: &str,
    ) -> Self {
        Self::open_anchored_with_search(items, anchor, viewport, Some(TextField::new(placeholder)))
    }

    fn open_anchored_with_search(
        items: Vec<MenuItem<A>>,
        anchor: Rect,
        viewport: Rect,
        search: Option<TextField>,
    ) -> Self {
        let mut menu = Self::open(items, anchor.left, anchor.bottom, viewport, search);
        menu.placement = MenuPlacement::Anchor(anchor);
        menu.constrain_to_viewport(viewport);
        menu
    }

    fn position_anchored(&mut self, anchor: Rect, viewport: Rect) {
        let bounds = Self::viewport_bounds(viewport);
        let gap = 4.0;
        let below = (bounds.bottom - anchor.bottom - gap).max(0.0);
        let above = (anchor.top - gap - bounds.top).max(0.0);
        let opens_above = self.rect.height() > below && above > below;
        let available = if opens_above { above } else { below };
        let minimum = menu_item_height()
            + menu_padding() * 2.0
            + if self.search.is_some() {
                MENU_SEARCH_HEIGHT
            } else {
                0.0
            };
        // Tiny viewports may require overlapping the anchor. Keep a usable scrollable
        // menu instead of collapsing an otherwise reachable branch to zero height.
        let height = self.rect.height().min(if available >= minimum {
            available
        } else {
            bounds.height().max(0.0)
        });
        let width = self.rect.width();
        let left = anchor
            .left
            .clamp(bounds.left, (bounds.right - width).max(bounds.left));
        let top = if opens_above {
            anchor.top - gap - height
        } else {
            anchor.bottom + gap
        };
        self.rect = Rect::from_size(
            left,
            top.clamp(bounds.top, (bounds.bottom - height).max(bounds.top)),
            width,
            height,
        );
    }

    pub fn open_searchable(
        items: Vec<MenuItem<A>>,
        x: f32,
        y: f32,
        viewport: Rect,
        placeholder: &str,
    ) -> Self {
        Self::open(items, x, y, viewport, Some(TextField::new(placeholder)))
    }

    pub fn search_rect(&self) -> Option<Rect> {
        if self.color_palette.is_some() {
            return self.color_input_rect();
        }
        self.search.as_ref().map(|_| {
            Rect::new(
                self.rect.left + 8.0,
                self.rect.top + 8.0,
                self.rect.right - 8.0,
                self.rect.top + 42.0,
            )
            .intersect(&self.rect)
        })
    }

    pub fn list_rect(&self) -> Rect {
        if self.color_palette.is_some() {
            return Rect::new(
                (self.rect.left + 4.0).min(self.rect.right),
                (self.rect.top + 4.0).min(self.rect.bottom),
                (self.rect.right - 4.0).max(self.rect.left),
                (self.rect.bottom - 4.0).max(self.rect.top),
            );
        }
        let header = if self.search.is_some() {
            MENU_SEARCH_HEIGHT
        } else {
            0.0
        };
        let top = (self.rect.top + menu_padding() + header).min(self.rect.bottom);
        Rect::new(
            (self.rect.left + menu_padding()).min(self.rect.right),
            top,
            (self.rect.right - menu_padding()).max(self.rect.left),
            (self.rect.bottom - menu_padding()).max(top),
        )
    }

    pub fn max_scroll(&self) -> f32 {
        if self.color_palette.is_some() {
            return ScrollState::new(
                self.color_palette_content_height(),
                self.list_rect().height(),
            )
            .max_offset();
        }
        let height = self
            .visible_indices()
            .into_iter()
            .enumerate()
            .map(|(visible, i)| {
                menu_item_height()
                    + if visible > 0 && self.items[i].separator_before {
                        menu_separator_height()
                    } else {
                        0.0
                    }
            })
            .sum::<f32>();
        ScrollState::new(height, self.list_rect().height()).max_offset()
    }

    pub fn constrain_to_viewport(&mut self, viewport: Rect) {
        let bounds = Self::viewport_bounds(viewport);
        let (width, height) = self.dimensions(viewport);
        self.rect = Rect::from_size(bounds.left, bounds.top, width, height);
        match self.placement {
            MenuPlacement::Point(x, y) => {
                self.rect = Rect::from_size(
                    x.clamp(bounds.left, (bounds.right - width).max(bounds.left)),
                    y.clamp(bounds.top, (bounds.bottom - height).max(bounds.top)),
                    width,
                    height,
                );
            }
            MenuPlacement::Anchor(anchor) => self.position_anchored(anchor, viewport),
            MenuPlacement::Beside { parent, row } => self.position_beside(parent, row, viewport),
        }
        self.scroll = ScrollState::from_max(self.max_scroll()).clamp(self.scroll);
        if self.submenu.is_some() {
            if let Some(row) = self.submenu_source.and_then(|index| self.item_rect(index)) {
                let body = self.list_rect();
                if body.height() < menu_item_height() {
                    self.close_submenu_at(0);
                } else if row.top < body.top {
                    self.scroll = (self.scroll - (body.top - row.top)).max(0.0);
                } else if row.bottom > body.bottom {
                    self.scroll = (self.scroll + row.bottom - body.bottom).min(self.max_scroll());
                }
            }
        }
        let anchor = self.submenu_source.and_then(|index| self.item_rect(index));
        if let Some(submenu) = self.submenu.as_deref_mut() {
            if let Some(anchor) = anchor {
                submenu.placement = MenuPlacement::Beside {
                    parent: self.rect,
                    row: anchor,
                };
            }
            submenu.constrain_to_viewport(viewport);
        }
    }

    pub fn scroll_offset(&self) -> f32 {
        self.scroll
    }

    pub fn set_scroll_offset(&mut self, offset: f32) {
        self.scroll = ScrollState::from_max(self.max_scroll()).clamp(offset);
    }

    pub fn scrollbar_interaction(&self) -> &super::overlay_scrollbar::Interaction<()> {
        &self.scrollbar
    }

    pub fn set_scrollbar_interaction(
        &mut self,
        interaction: super::overlay_scrollbar::Interaction<()>,
    ) {
        self.scrollbar = interaction;
    }

    pub fn search_mut(&mut self) -> Option<&mut TextField> {
        if let Some(submenu) = self.submenu.as_deref_mut() {
            return submenu.search_mut();
        }
        if self
            .color_palette
            .as_ref()
            .is_some_and(|palette| !palette.custom_open || !palette.input_focused)
        {
            return None;
        }
        self.search.as_mut()
    }

    pub fn search_hit(&self, x: f32, y: f32) -> bool {
        self.submenu
            .as_ref()
            .is_some_and(|child| child.search_hit(x, y))
            || self.search_rect().is_some_and(|rect| rect.contains(x, y))
    }

    pub fn search_changed(&mut self) {
        if let Some(submenu) = self.submenu.as_deref_mut() {
            submenu.search_changed();
        } else if self.color_palette.is_some() {
            self.color_input_changed();
        } else {
            self.scroll = 0.0;
            self.hover = None;
            self.scrollbar.end();
        }
    }

    fn visible_indices(&self) -> Vec<usize> {
        if self.color_palette.is_some() {
            return (0..self.items.len()).collect();
        }
        let query = self
            .search
            .as_ref()
            .map(|field| field.text().trim().to_lowercase())
            .unwrap_or_default();
        self.items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                (query.is_empty()
                    || (!item.hint
                        && (item.label.to_lowercase().contains(&query)
                            || item.search_terms.to_lowercase().contains(&query))))
                .then_some(index)
            })
            .collect()
    }

    /// 每一项的矩形，按顺序。分隔线占的高度在前一项与该项之间。
    pub(super) fn item_rects(&self) -> Vec<(usize, Rect)> {
        if self.color_palette.is_some() {
            return self.color_palette_item_rects();
        }
        let mut y = self.list_rect().top - self.scroll.min(self.max_scroll());
        let mut out = Vec::with_capacity(self.items.len());
        for (visible, index) in self.visible_indices().into_iter().enumerate() {
            let item = &self.items[index];
            if visible > 0 && item.separator_before {
                y += menu_separator_height();
            }
            out.push((
                index,
                Rect::new(
                    self.rect.left + menu_padding(),
                    y,
                    self.rect.right - menu_padding(),
                    y + menu_item_height(),
                ),
            ));
            y += menu_item_height();
        }
        out
    }

    pub fn item_rect(&self, index: usize) -> Option<Rect> {
        self.item_rects()
            .into_iter()
            .find_map(|(item, rect)| (item == index).then_some(rect))
    }

    /// 返回指针下方最深层的菜单项。深度 0 是当前菜单。
    pub fn hit_path(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        if let Some((depth, index)) = self
            .submenu
            .as_ref()
            .and_then(|submenu| submenu.hit_path(x, y))
        {
            return Some((depth + 1, index));
        }
        self.hit(x, y).map(|index| (0, index))
    }

    pub fn contains_tree(&self, x: f32, y: f32) -> bool {
        self.rect.contains(x, y)
            || self.submenu.as_ref().is_some_and(|submenu| {
                submenu.contains_tree(x, y) || self.submenu_bridge(submenu.rect).contains(x, y)
            })
    }

    /// The small gap is part of the popup, so crossing/clicking it does not dismiss the branch.
    pub(super) fn submenu_bridge(&self, child: Rect) -> Rect {
        if child.left >= self.rect.right || child.right <= self.rect.left {
            Rect::new(
                self.rect.right.min(child.right),
                self.rect.top.max(child.top),
                self.rect.left.max(child.left),
                self.rect.bottom.min(child.bottom),
            )
        } else {
            Rect::new(
                self.rect.left.max(child.left),
                self.rect.bottom.min(child.bottom),
                self.rect.right.min(child.right),
                self.rect.top.max(child.top),
            )
        }
    }

    /// 在本菜单树的某个条目上打开子菜单。子菜单优先靠右边缘，
    /// 会与视口相撞时翻到左边。
    pub fn open_submenu_at(
        &mut self,
        depth: usize,
        index: usize,
        items: Vec<MenuItem<A>>,
        viewport: Rect,
    ) -> bool {
        if depth > 0 {
            return self
                .submenu
                .as_deref_mut()
                .is_some_and(|submenu| submenu.open_submenu_at(depth - 1, index, items, viewport));
        }
        let Some(anchor) = self.item_rect(index) else {
            return false;
        };
        self.hover = Some(index);
        self.submenu_source = Some(index);
        self.submenu = Some(Box::new(Self::open_beside(
            items, self.rect, anchor, viewport,
        )));
        true
    }

    pub fn open_searchable_submenu_at(
        &mut self,
        depth: usize,
        index: usize,
        items: Vec<MenuItem<A>>,
        viewport: Rect,
        placeholder: &str,
    ) -> bool {
        if depth > 0 {
            return self.submenu.as_deref_mut().is_some_and(|submenu| {
                submenu.open_searchable_submenu_at(depth - 1, index, items, viewport, placeholder)
            });
        }
        let Some(anchor) = self.item_rect(index) else {
            return false;
        };
        self.hover = Some(index);
        self.submenu_source = Some(index);
        self.submenu = Some(Box::new(Self::open_searchable_beside(
            items,
            self.rect,
            anchor,
            viewport,
            placeholder,
        )));
        true
    }

    /// 移除菜单树中最深的一层子菜单。父菜单的悬停项与滚动位置保持不变。
    pub fn close_deepest_submenu(&mut self) -> bool {
        let Some(child) = self.submenu.as_deref_mut() else {
            return false;
        };
        if child.close_deepest_submenu() {
            return true;
        }
        self.submenu = None;
        self.submenu_source = None;
        true
    }

    pub fn submenu_source_at(&self, depth: usize) -> Option<usize> {
        if depth == 0 {
            self.submenu_source
        } else {
            self.submenu.as_deref()?.submenu_source_at(depth - 1)
        }
    }
    pub fn close_submenu_at(&mut self, depth: usize) {
        if depth == 0 {
            self.submenu = None;
            self.submenu_source = None;
        } else if let Some(child) = self.submenu.as_deref_mut() {
            child.close_submenu_at(depth - 1);
        }
    }

    /// 点/悬停在哪一项上。禁用项不响应。
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        if !self.list_rect().contains(x, y)
            || self
                .scrollbar_bar()
                .is_some_and(|bar| bar.hotzone.contains(x, y))
        {
            return None;
        }
        hit_region(self.item_rects().iter(), x, y, |(_, rect)| *rect)
            .map(|(i, _)| *i)
            .filter(|i| !self.items[*i].disabled)
    }

    fn clear_hover_tree(&mut self) -> bool {
        let child_changed = self
            .submenu
            .as_deref_mut()
            .is_some_and(Self::clear_hover_tree);
        let more_changed = self.set_color_more_hover(f32::NEG_INFINITY, f32::NEG_INFINITY);
        let self_changed = self.hover.take().is_some();
        self_changed || child_changed || more_changed
    }

    /// 更新悬停。返回是否变了（要不要重画）。
    pub fn set_hover(&mut self, x: f32, y: f32) -> bool {
        let mut child_cleared = false;
        if let Some(submenu) = self.submenu.as_deref_mut() {
            if submenu.contains_tree(x, y) {
                return submenu.set_hover(x, y);
            }
            child_cleared = submenu.clear_hover_tree();
        }
        let more_changed = self.set_color_more_hover(x, y);
        let next = self.hit(x, y);
        let changed = next != self.hover || more_changed || child_cleared;
        self.hover = next;
        changed
    }
    pub fn scroll_by(&mut self, delta: f32) {
        let next = ScrollState::from_max(self.max_scroll()).clamp(self.scroll - delta);
        if (next - self.scroll).abs() <= f32::EPSILON {
            return;
        }
        self.scroll = next;
        self.hover = None;
        self.submenu = None;
        self.submenu_source = None;
    }

    /// 把滚轮输入路由给指针真正所在的菜单，包括子菜单。
    pub fn scroll_at(&mut self, x: f32, y: f32, delta: f32) -> bool {
        if self
            .submenu
            .as_deref_mut()
            .is_some_and(|child| child.scroll_at(x, y, delta))
        {
            return true;
        }
        if !self.rect.contains(x, y) {
            return false;
        }
        self.scroll_by(delta);
        self.hover = self.hit(x, y);
        true
    }

    pub(super) fn scrollbar_bar(&self) -> Option<super::overlay_scrollbar::Bar> {
        super::overlay_scrollbar::Bar::new(
            self.list_rect(),
            super::overlay_scrollbar::Axis::Vertical,
            self.max_scroll(),
            self.scroll,
            false,
        )
    }

    pub fn begin_scrollbar_drag(&mut self, x: f32, y: f32) -> bool {
        if self
            .submenu
            .as_deref_mut()
            .is_some_and(|child| child.begin_scrollbar_drag(x, y))
        {
            return true;
        }
        let Some(bar) = self.scrollbar_bar() else {
            return false;
        };
        let Some(((), offset)) = self.scrollbar.begin(&[((), bar)], x, y) else {
            return false;
        };
        self.scroll = offset;
        self.hover = None;
        self.submenu = None;
        self.submenu_source = None;
        true
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) -> bool {
        if let Some(child) = self.submenu.as_deref_mut() {
            if child.is_scrollbar_dragging() || child.contains_tree(x, y) {
                return child.pointer_move(x, y);
            }
        }
        let bars = self
            .scrollbar_bar()
            .map(|bar| vec![((), bar)])
            .unwrap_or_default();
        if let Some(((), offset)) = self.scrollbar.drag_to(&bars, x, y) {
            self.scroll = offset;
            return true;
        }
        self.scrollbar.pointer(&bars, x, y) | self.set_hover(x, y)
    }

    pub fn end_scrollbar_drag(&mut self) -> bool {
        self.scrollbar.end()
            | self
                .submenu
                .as_deref_mut()
                .is_some_and(Self::end_scrollbar_drag)
    }

    pub fn is_scrollbar_dragging(&self) -> bool {
        self.scrollbar.dragging()
            || self
                .submenu
                .as_ref()
                .is_some_and(|child| child.is_scrollbar_dragging())
    }

    pub fn move_selection(&mut self, delta: i32) {
        if let Some(submenu) = self.submenu.as_deref_mut() {
            submenu.move_selection(delta);
            return;
        }
        if self.color_palette.is_some() {
            self.move_color_selection(delta);
            return;
        }
        let enabled = self
            .visible_indices()
            .into_iter()
            .filter(|i| !self.items[*i].disabled)
            .collect::<Vec<_>>();
        if enabled.is_empty() {
            return;
        }
        let next = match self
            .hover
            .and_then(|i| enabled.iter().position(|e| *e == i))
        {
            Some(i) => (i as i32 + delta).rem_euclid(enabled.len() as i32) as usize,
            None => {
                if delta > 0 {
                    0
                } else {
                    enabled.len() - 1
                }
            }
        };
        self.hover = Some(enabled[next]);
        let r = self
            .item_rects()
            .into_iter()
            .find(|(i, _)| *i == enabled[next])
            .unwrap()
            .1;
        let top = self.list_rect().top;
        if r.top < top {
            self.scroll -= top - r.top;
        } else if r.bottom > self.rect.bottom - menu_padding() {
            self.scroll += r.bottom - (self.rect.bottom - menu_padding());
        }
        self.scroll = ScrollState::from_max(self.max_scroll()).clamp(self.scroll);
    }

    pub fn paint(&self, list: &mut DrawList, p: &Palette) {
        if self.color_palette.is_some() {
            self.paint_color_palette(list, p);
            return;
        }
        paint_menu_surface(list, self.rect, p);
        list.push_clip(self.rect);

        if let (Some(field), Some(search)) = (&self.search, self.search_rect()) {
            let mut field = field.clone();
            field.paint(list, search, true, p, FieldLook::dialog(p));
        }

        let body = self.list_rect();
        list.push_clip(body);
        let bar = self.scrollbar_bar();
        let rects = self.item_rects();
        for (visible, (i, r)) in rects.iter().enumerate() {
            if r.bottom <= body.top || r.top >= body.bottom {
                continue;
            }
            let item = &self.items[*i];
            if visible > 0 && item.separator_before {
                list.hline(
                    r.left,
                    r.right,
                    r.top - menu_separator_height() / 2.0,
                    p.border,
                );
            }
            if (self.hover == Some(*i)
                || (self.submenu.is_some() && self.submenu_source == Some(*i)))
                && !item.disabled
            {
                list.rounded_rect(*r, theme::RADIUS_CONTROL, p.selection_background());
            }
            let color = if item.disabled || item.hint {
                p.muted
            } else if item.danger {
                p.danger
            } else {
                p.foreground
            };
            let icon_left = r.left + 8.0;
            let text_left = icon_left + 28.0;
            if let Some(color) = item.color {
                let swatch = Rect::from_size(
                    icon_left + 2.0,
                    r.top + (r.height() - 14.0) * 0.5,
                    14.0,
                    14.0,
                );
                list.rounded_rect(swatch, theme::RADIUS_SMALL, color);
                list.rounded_border(swatch, theme::RADIUS_SMALL, p.border);
            } else if let Some(icon) = item.icon {
                list.icon_centered(
                    Rect::new(icon_left, r.top, icon_left + 18.0, r.bottom),
                    icon,
                    18.0,
                    if item.danger { color } else { p.muted },
                );
            }
            let text_right = r.right - 8.0 - if bar.is_some() { 12.0 } else { 0.0 };
            if item.has_submenu || item.checked {
                list.icon_centered(
                    Rect::new(text_right - 16.0, r.top, text_right, r.bottom),
                    if item.has_submenu {
                        Icon::CHEVRON_RIGHT
                    } else {
                        Icon::CHECK
                    },
                    14.0,
                    p.muted,
                );
            }
            let text_right = text_right - 24.0;
            let label_right = text_right
                - item
                    .shortcut
                    .as_deref()
                    .map(|s| text::measure(s, TextStyle::Caption) + 20.0)
                    .unwrap_or(0.0);
            let label_style = TextStyle::Label;
            let label_rect = Rect::new(text_left, r.top, label_right.max(text_left), r.bottom);
            let label_text =
                text::ellipsize(&item.label, label_style, (label_right - text_left).max(0.0));
            if let Some(family) = &item.font_family {
                list.font_text(
                    label_rect,
                    label_text,
                    family.as_str(),
                    label_style.font_size(),
                    color,
                    Align::Leading,
                );
            } else {
                list.text_aligned(label_rect, label_text, label_style, color, Align::Leading);
            }
            if let Some(shortcut) = &item.shortcut {
                list.text_aligned(
                    Rect::new(text_left, r.top, text_right.max(text_left), r.bottom),
                    shortcut.clone(),
                    TextStyle::Caption,
                    p.muted,
                    Align::Trailing,
                );
            }
        }
        list.pop_clip();
        if let Some(bar) = bar {
            list.rounded_rect_alpha(bar.thumb, 3.0, p.foreground, 0.22);
            self.scrollbar.paint(list, &[((), bar)], p);
        }
        list.pop_clip();
        if let Some(submenu) = &self.submenu {
            submenu.paint(list, p);
        }
    }
}

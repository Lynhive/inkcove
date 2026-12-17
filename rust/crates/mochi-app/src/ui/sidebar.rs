//! 行尺寸取工作区设置；绘制只接收 Row，不查询 Shell。

use crate::ui::interaction::{HitList, ScrollState};
use std::path::{Path, PathBuf};

use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text::{self, Emphasis};
use super::theme::{self, Palette};
use super::widgets::{FieldLook, TextField};
use crate::ui::tree_row::Row;

/// `fileTreeItemSize`。
pub fn row_height() -> f32 {
    setting_number("sidebar.fileTreeItemSize", 34.0, 20.0, 80.0)
        .max(TextStyle::Label.line_height())
        .max(TextStyle::Caption.line_height())
}
/// `fileTreeItemSpacing`。
#[cfg(test)]
pub const ROW_GAP: f32 = 3.0;
pub fn row_gap() -> f32 {
    setting_number("sidebar.fileTreeItemSpacing", 3.0, 0.0, 32.0)
}
/// `fileTreeIndent`。
#[cfg(test)]
pub const INDENT: f32 = 12.0;
fn indent() -> f32 {
    setting_number("sidebar.fileTreeIndent", 12.0, 0.0, 48.0)
}
fn horizontal_inset() -> f32 {
    setting_number("sidebar.fileTreeHorizontalInset", ROW_MARGIN, 0.0, 32.0)
}
fn icon_size() -> f32 {
    setting_number("sidebar.fileTreeIconSize", ICON, 10.0, 24.0)
}
fn content_gap() -> f32 {
    setting_number("sidebar.fileTreeContentGap", GAP, 0.0, 24.0)
}
fn row_radius() -> f32 {
    setting_number("sidebar.fileTreeItemRadius", ROW_RADIUS, 0.0, 20.0)
}
fn search_height() -> f32 {
    setting_number("sidebar.searchHeight", SEARCH_HEIGHT, 24.0, 56.0)
        .max(TextStyle::Label.line_height())
}
fn header_option(key: &str) -> bool {
    super::settings_values::boolean(key, true)
}
fn show_tree_title() -> bool {
    header_option("sidebar.top.treeTitle")
}
fn show_tree_refresh() -> bool {
    header_option("sidebar.top.treeRefresh")
}
fn show_tree_expand() -> bool {
    header_option("sidebar.top.treeExpand")
}
fn show_tree_search() -> bool {
    header_option("sidebar.top.treeSearch")
}
fn header_height() -> f32 {
    let has_row = show_tree_title() || show_tree_refresh() || show_tree_expand();
    let show_search = show_tree_search();
    if !has_row && !show_search {
        return 0.0;
    }
    let mut height = 12.0;
    if has_row {
        height += 22.0;
    }
    if show_search {
        if has_row {
            height += 8.0;
        }
        height += search_height() + 8.0;
    }
    height + 12.0 + 1.0
}
fn setting_number(key: &str, fallback: f32, min: f32, max: f32) -> f32 {
    let value = super::settings_values::number(key, fallback);
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}
fn show_file_icons() -> bool {
    super::settings_values::boolean("sidebar.showFileIcons", true)
}

fn paint_tree_icon(
    list: &mut DrawList,
    rect: Rect,
    custom: Option<&str>,
    fallback: Icon,
    size: f32,
    color: u32,
) {
    match custom.map(super::icons::classify_custom) {
        Some(super::icons::CustomIcon::Named(icon)) => {
            list.icon_centered(rect, icon, size, color);
        }
        Some(super::icons::CustomIcon::Glyph(glyph)) => {
            list.push_clip(rect);
            list.text_aligned(rect, glyph, TextStyle::Body, color, Align::Center);
            list.pop_clip();
        }
        Some(super::icons::CustomIcon::Unknown) | None => {
            list.icon_centered(rect, fallback, size, color);
        }
    }
}

/// 图标与 chevron：`round(34 * 0.46) = 16`。
const ICON: f32 = 16.0;
/// 行内间距 `gap-2`。
const GAP: f32 = 8.0;
/// 行的水平外边距 `mx-2`。
const ROW_MARGIN: f32 = 8.0;
/// 行圆角（全局方形设计令牌）。
const ROW_RADIUS: f32 = 6.0;
pub fn default_new_folder_name() -> &'static str {
    mochi_i18n::text("ui.sidebar.default_folder_name")
}
/// 默认头部高度；可调搜索框高度同时改变树内容区起点。
pub const HEADER_HEIGHT: f32 = 12.0 + 22.0 + 8.0 + 34.0 + 8.0 + 12.0 + 1.0;
const SEARCH_HEIGHT: f32 = 34.0;

/// 正在进行的内联编辑（新建文件/文件夹、重命名）。
#[derive(Debug, Clone)]
pub struct Editing {
    pub kind: EditKind,
    pub field: TextField,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditKind {
    /// 在 `parent` 下新建文件。`parent` 是根时输入框出现在列表最顶上。
    NewFile {
        parent: PathBuf,
    },
    NewFolder {
        parent: PathBuf,
    },
    /// 重命名第 `row` 行（下标指向 [`SidebarModel::rows`]）。
    Rename {
        row: usize,
    },
}

impl Editing {
    pub fn new(kind: EditKind, initial: &str) -> Self {
        let initial = if matches!(kind, EditKind::NewFolder { .. }) && initial.is_empty() {
            default_new_folder_name()
        } else {
            initial
        };
        let mut field = TextField::localized(match kind {
            EditKind::NewFolder { .. } => "ui.sidebar.placeholder.folder_name",
            _ => "ui.sidebar.placeholder.file_name",
        })
        .with_text(initial);
        field.style = TextStyle::Label;
        // 重命名文件时只选中扩展名之前的部分（支持 `.link.json` 复合扩展名）
        if matches!(kind, EditKind::Rename { .. }) {
            let initial_lc = initial.to_ascii_lowercase();
            let stem_end =
                if initial_lc.len() > ".link.json".len() && initial_lc.ends_with(".link.json") {
                    Some(initial.len() - ".link.json".len())
                } else {
                    initial
                        .rfind('.')
                        .filter(|&i| i > 0 && is_explicit_file_extension(&initial[i + 1..]))
                };
            if let Some(ext_pos) = stem_end {
                field.buffer.set_cursor(0, false);
                field.buffer.set_cursor(ext_pos, true);
            } else {
                field.select_all();
            }
        } else {
            field.select_all();
        }
        Editing {
            kind,
            field,
            error: String::new(),
        }
    }

    fn is_folder(&self) -> bool {
        matches!(self.kind, EditKind::NewFolder { .. })
    }
}

pub fn default_document_extension() -> &'static str {
    if super::settings_values::text("editor.defaultDocumentFormat", "md") == "mc" {
        ".mc"
    } else {
        ".md"
    }
}

/// 新文档未指定扩展名时，使用当前文档模式的默认格式。
pub fn finalize_name(raw: &str, is_folder: bool) -> Result<String, &'static str> {
    finalize_name_with_extension(raw, is_folder, default_document_extension())
}

fn is_explicit_file_extension(ext: &str) -> bool {
    !ext.is_empty()
        && ext.len() <= 10
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
        && ext.chars().any(|c| c.is_ascii_alphabetic())
}

/// 重命名由调用方传入原扩展名，避免新建偏好改变已有文件的格式。
pub fn finalize_name_with_extension(
    raw: &str,
    is_folder: bool,
    default_extension: &str,
) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(mochi_i18n::text("ui.sidebar.error.name_empty"));
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
    {
        return Err(mochi_i18n::text("ui.sidebar.error.name_invalid"));
    }
    let has_extension = trimmed
        .rsplit_once('.')
        .map(|(stem, ext)| !stem.is_empty() && is_explicit_file_extension(ext))
        .unwrap_or(false);
    Ok(if !is_folder && !has_extension {
        format!("{trimmed}{default_extension}")
    } else {
        trimmed.to_owned()
    })
}

/// 侧栏要画什么，全部由外部投影进来。
pub struct SidebarModel<'a> {
    pub icons: Option<&'a std::collections::HashMap<std::path::PathBuf, String>>,
    /// 头部标题：当前库名（或类型名）。
    pub title: &'a str,
    pub rows: &'a [Row],
    /// Child counts are filled asynchronously; `None` keeps unrelated tree views independent.
    pub child_counts: Option<&'a std::collections::HashMap<PathBuf, usize>>,
    pub pending_child_counts: Option<&'a std::collections::HashSet<PathBuf>>,
    pub loading_paths: Vec<&'a Path>,
    /// 当前激活标签的文件路径；对应行以加粗字体与 surface-muted 底色高亮显示。
    pub active_path: Option<&'a Path>,
    /// 选中状态与编辑器当前打开的文档无关。
    pub selected_row: Option<usize>,
    pub hover_row: Option<usize>,
    /// Hovered clickable header action. Search itself remains an input field.
    pub action_hover: Option<SidebarHit>,
    pub search: &'a TextField,
    pub search_focused: bool,
    pub all_expanded: bool,
    pub editing: Option<&'a Editing>,
    /// 正在拖放时的预览落点。实际移动由 App 在松开鼠标后执行。
    pub drop_indicator: Option<TreeDropIndicator>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeDropIndicator {
    Before(usize),
    After(usize),
    Into(usize),
}

/// 点到了侧栏的什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarHit {
    /// 目录选择器（标题）。
    Title,
    Back,
    ExpandAll,
    Refresh,
    Search,
    SearchClear,
    /// 某一行（下标指向 `rows`）。
    Row(usize),
    /// 某一行的 chevron。
    RowChevron(usize),
    /// 内联编辑框。
    Editor,
    /// 列表空白处。
    Blank,
}

/// 一次布局。绘制和命中测试共用。
#[derive(Debug, Clone, Default)]
pub struct SidebarLayout {
    pub entries: Vec<(Rect, SidebarHit)>,
    /// Library represented by the painted title row, when the tree is scoped to one library.
    pub root_path: Option<PathBuf>,
    /// 文件树的可滚动区。
    pub content: Rect,
    pub content_height: f32,
    pub script_paths: std::collections::HashSet<PathBuf>,
    pub restricted_paths: std::collections::HashSet<PathBuf>,
    /// 文件树各行的布局与层级连接信息（用于绘制树形连接线）。
    rows: Vec<RowPlacement>,
    editor_rect: Option<(Rect, usize)>,
    /// Retained scroll geometry; only `editor_rect` is placed and painted.
    editor_row: Option<(Rect, usize)>,
    show_icons: bool,
}

#[derive(Debug, Clone)]
struct RowPlacement {
    index: usize,
    path: PathBuf,
    rect: Rect,
    /// 每个祖先层级是否还有后续同级（`ancestorHasNext`），最后一项是本行自己。
    has_next: Vec<bool>,
}

impl SidebarLayout {
    pub fn enable_folder_back(&mut self) {
        if let Some((title, _)) = self
            .entries
            .iter_mut()
            .find(|(_, hit)| *hit == SidebarHit::Title)
        {
            let back = Rect::from_size(title.left, title.top, 22.0, 22.0);
            title.left = (title.left + 28.0).min(title.right);
            self.entries.push((back, SidebarHit::Back));
        }
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<SidebarHit> {
        if let Some((_, h)) = HitList::new(&self.entries).last_at_where(x, y, |h| {
            !matches!(
                h,
                SidebarHit::Row(_) | SidebarHit::RowChevron(_) | SidebarHit::Editor
            ) || self.content.contains(x, y)
        }) {
            return Some(*h);
        }
        if self.content.contains(x, y) {
            return Some(SidebarHit::Blank);
        }
        None
    }

    pub fn rect_of(&self, hit: SidebarHit) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&hit)
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.content.height()).max_offset()
    }

    /// 路径取自实际绘制的画面，因此指针事件之间即使监视器重建了树，
    /// 同一行索引也不会突然指向另一个文件。
    pub fn row_path(&self, index: usize) -> Option<&Path> {
        self.rows
            .iter()
            .find(|row| row.index == index)
            .map(|row| row.path.as_path())
    }

    pub fn drop_row(&self, x: f32, y: f32) -> Option<(usize, Rect)> {
        if !self.content.contains(x, y) {
            return None;
        }
        self.rows
            .iter()
            .find(|row| {
                y >= row.rect.top - row_gap() / 2.0 && y <= row.rect.bottom + row_gap() / 2.0
            })
            .map(|row| (row.index, row.rect))
    }

    /// 内联编辑框里文字的起点 x（IME 定位与点击定位要用）。
    pub fn editor_text_left(&self) -> Option<f32> {
        self.editor_field_rect().map(|rect| rect.left + 4.0)
    }

    pub fn editor_row_rect(&self) -> Option<Rect> {
        self.editor_row.map(|(rect, _)| rect)
    }

    pub fn editor_field_rect(&self) -> Option<Rect> {
        self.editor_row.map(|(r, level)| {
            let left = r.left
                + 8.0
                + level as f32 * indent()
                + icon_size()
                + content_gap()
                + if self.show_icons {
                    icon_size() + content_gap()
                } else {
                    0.0
                };
            Rect::new(left, r.top + 4.0, r.right - 8.0, r.bottom - 4.0)
        })
    }
}

/// 搜索过滤：匹配文件和所有祖先目录都保留，树的深度与连接线保持一致。
pub fn visible_rows(rows: &[Row], query: &str) -> Vec<usize> {
    let q = query.to_lowercase();
    let hide = super::settings_values::boolean("sidebar.hideDotFiles", false);
    let hidden_patterns = super::settings_values::text(
        "sidebar.hiddenTreePatterns",
        "*.blocks-backup,*.blocks-restore-backup,*.backup,assets,图片,.annotations,*.documents",
    );
    let hidden_patterns: Vec<String> = hidden_patterns
        .split(',')
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .map(str::to_lowercase)
        .collect();
    let mut hidden_depth = None;
    let shown: Vec<bool> = rows
        .iter()
        .map(|r| {
            if hidden_depth.is_some_and(|d| r.depth <= d) {
                hidden_depth = None;
            }
            let lower_name = r.name.to_lowercase();
            let hidden_by_pattern = hidden_patterns
                .iter()
                .any(|pattern| wildcard_matches(pattern, &lower_name));
            if (hide && r.name.starts_with('.')) || hidden_by_pattern {
                if r.is_dir {
                    hidden_depth = Some(r.depth);
                }
                return false;
            }
            hidden_depth.is_none()
        })
        .collect();
    let matches = |r: &Row| r.name.to_lowercase().contains(&q);
    (0..rows.len())
        .filter(|&i| {
            if !shown[i] {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            let r = &rows[i];
            if matches(r) {
                return true;
            }
            if !r.has_children {
                return false;
            }
            // 深层文件命中时也保留全部祖先；缺失祖先会破坏绘制时的层级栈。
            rows[i + 1..]
                .iter()
                .enumerate()
                .take_while(|(_, c)| c.depth > r.depth)
                .any(|(offset, c)| shown[i + 1 + offset] && matches(c))
        })
        .collect()
}

/// Search text is retained while the control is hidden, but must not filter,
/// highlight, or alter interactions with the tree until it is visible again.
pub fn effective_tree_query(query: &str) -> &str {
    if show_tree_search() {
        query
    } else {
        ""
    }
}

/// 轻量名称通配：`*` 匹配任意字符，规则大小写不敏感（调用方已转小写）。
/// 不使用正则，避免把用户填写的 `[`、`\\` 等普通文件名变成无效规则。
fn wildcard_matches(pattern: &str, name: &str) -> bool {
    let mut rest = name;
    let mut first = true;
    for part in pattern.split('*') {
        if part.is_empty() {
            continue;
        }
        let Some(index) = rest.find(part) else {
            return false;
        };
        if first && !pattern.starts_with('*') && index != 0 {
            return false;
        }
        rest = &rest[index + part.len()..];
        first = false;
    }
    pattern.ends_with('*') || rest.is_empty()
}

/// 反向遍历一次即可替代对每一行逐个扫描后代项。搜索结果和隐藏
/// 文件夹使用与布局相同的筛选顺序，因此引导线会在正确位置结束。
fn next_siblings(rows: &[Row], visible: &[usize]) -> Vec<bool> {
    let mut next = vec![false; visible.len()];
    let mut stack: Vec<usize> = Vec::new();
    for position in (0..visible.len()).rev() {
        let depth = rows[visible[position]].depth;
        while let Some(&other) = stack.last() {
            if rows[visible[other]].depth < depth {
                break;
            }
            stack.pop();
            if rows[visible[other]].depth == depth {
                next[position] = true;
            }
        }
        stack.push(position);
    }
    next
}

pub fn layout(model: &SidebarModel, area: Rect, scroll: f32) -> SidebarLayout {
    layout_with_icons(model, area, scroll, show_file_icons())
}

pub fn layout_with_icons(
    model: &SidebarModel,
    area: Rect,
    scroll: f32,
    show_icons: bool,
) -> SidebarLayout {
    let mut out = SidebarLayout {
        show_icons,
        ..Default::default()
    };
    if area.is_empty() {
        return out;
    }
    // ── 头部 ──
    let show_title = show_tree_title();
    let show_refresh = show_tree_refresh();
    let show_expand = show_tree_expand();
    let show_search = show_tree_search();
    let has_row = show_title || show_refresh || show_expand;
    let top = area.top + 12.0;
    let right = area.right - 12.0;
    let left = area.left + 12.0;
    if has_row {
        let mut action_right = right;
        for (visible, hit) in [
            (show_refresh, SidebarHit::Refresh),
            (show_expand, SidebarHit::ExpandAll),
        ] {
            if visible {
                let rect = Rect::new(action_right - 22.0, top, action_right, top + 22.0);
                out.entries.push((rect, hit));
                action_right -= 26.0;
            }
        }
        if show_title {
            let title_right = action_right;
            out.entries.push((
                Rect::new(left, top, title_right.max(left), top + 22.0),
                SidebarHit::Title,
            ));
        }
    }
    if show_search {
        let search_top = top + if has_row { 22.0 + 8.0 } else { 0.0 };
        let search = Rect::new(left, search_top, right, search_top + search_height());
        out.entries.push((search, SidebarHit::Search));
        if !model.search.is_empty() {
            out.entries.push((
                Rect::new(
                    search.right - 8.0 - 16.0,
                    search.top + 9.0,
                    search.right - 8.0,
                    search.bottom - 9.0,
                ),
                SidebarHit::SearchClear,
            ));
        }
    }

    // ── 文件树 ──
    let content = Rect::new(
        area.left,
        area.top + header_height(),
        area.right,
        area.bottom,
    );
    out.content = content;
    let visible = visible_rows(model.rows, effective_tree_query(model.search.text()));
    let siblings = next_siblings(model.rows, &visible);
    let height = row_height().max(1.0);
    let gap = row_gap().max(0.0);
    let level_indent = indent();
    let in_view = |r: Rect| r.bottom > content.top && r.top < content.bottom;
    let mut y = content.top - scroll + setting_number("sidebar.paddingTop", 0.0, 0.0, 80.0);
    let row_margin = horizontal_inset();
    let row_left = content.left + row_margin;
    let row_right = content.right - row_margin;

    // 根级新建：输入框在最顶上
    if let Some(e) = model.editing {
        if let EditKind::NewFile { parent } | EditKind::NewFolder { parent } = &e.kind {
            if parent.as_os_str().is_empty() {
                let r = Rect::new(row_left, y, row_right, y + height);
                out.editor_row = Some((r, 0));
                if in_view(r) {
                    out.entries.push((r, SidebarHit::Editor));
                    out.editor_rect = Some((r, 0));
                }
                y += height + gap;
            }
        }
    }

    // 祖先栈：每个已进入的层级「是否还有下一个同级」
    let mut ancestors: Vec<bool> = Vec::new();
    for (position, &i) in visible.iter().enumerate() {
        let row = &model.rows[i];
        ancestors.truncate(row.depth);
        let mine = siblings[position];

        let renaming = matches!(model.editing, Some(Editing { kind: EditKind::Rename { row: r }, .. }) if *r == i);
        let r = Rect::new(row_left, y, row_right, y + height);
        if renaming {
            out.editor_row = Some((r, row.depth));
        }
        if in_view(r) {
            if renaming {
                out.entries.push((r, SidebarHit::Editor));
                out.editor_rect = Some((r, row.depth));
            } else {
                out.entries.push((r, SidebarHit::Row(i)));
                if row.has_children {
                    let content_left = r.left + 8.0 + row.depth as f32 * level_indent;
                    out.entries.push((
                        Rect::new(content_left, r.top, content_left + icon_size(), r.bottom),
                        SidebarHit::RowChevron(i),
                    ));
                }
                let mut has_next = ancestors.clone();
                has_next.push(mine);
                out.rows.push(RowPlacement {
                    index: i,
                    path: row.path.clone(),
                    rect: r,
                    has_next,
                });
            }
        }
        y += height + gap;

        // 目录下新建：输入框紧跟目录行，无论目录是否展开
        if let Some(e) = model.editing {
            if let EditKind::NewFile { parent } | EditKind::NewFolder { parent } = &e.kind {
                if row.is_dir && parent == &row.path {
                    let er = Rect::new(row_left, y, row_right, y + height);
                    out.editor_row = Some((er, row.depth + 1));
                    if in_view(er) {
                        out.entries.push((er, SidebarHit::Editor));
                        out.editor_rect = Some((er, row.depth + 1));
                    }
                    y += height + gap;
                }
            }
        }
        if row.has_children {
            ancestors.push(mine);
        }
    }
    out.content_height =
        y + scroll - content.top + setting_number("sidebar.paddingBottom", 0.0, 0.0, 80.0);

    out
}

/// 文件名去掉扩展名（`showFileExtensions: false`）。目录永远显示全名。
pub fn display_name(row: &Row) -> String {
    if super::settings_values::boolean("sidebar.showFileExtensions", false) {
        return row.name.clone();
    }
    if row.is_dir {
        return row.name.clone();
    }
    match row.name.rfind('.') {
        Some(i) if i > 0 => row.name[..i].to_owned(),
        _ => row.name.clone(),
    }
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    model: &SidebarModel,
    lay: &SidebarLayout,
    p: &Palette,
) {
    paint_custom(list, area, model, lay, p, None);
}
/// 文件树颜色区域：整行，或从该层级的缩进处开始（`sidebar.colorAreaWidth`）。
fn color_area(row: Rect, depth: usize) -> Rect {
    if super::settings_values::text("sidebar.colorAreaWidth", "full") == "indent" {
        let left = (row.left + 4.0 + depth as f32 * indent()).min(row.right);
        Rect::new(left, row.top, row.right, row.bottom)
    } else {
        row
    }
}

pub struct Appearance<'a> {
    pub row_palette: &'a dyn Fn(&Row) -> (Palette, Option<u32>),
    /// 已收藏的文件在名称右侧显示黄色星标。
    pub favorite: &'a dyn Fn(&Row) -> bool,
    pub show_icons: bool,
    pub show_extensions: bool,
}
pub fn paint_custom(
    list: &mut DrawList,
    area: Rect,
    model: &SidebarModel,
    lay: &SidebarLayout,
    p: &Palette,
    appearance: Option<&Appearance<'_>>,
) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);

    // ── 头部 ──
    let header = Rect::new(area.left, area.top, area.right, area.top + header_height());
    if !header.is_empty() {
        list.border_bottom(header, p.border);
    }
    if let Some(back) = lay.rect_of(SidebarHit::Back) {
        if model.action_hover == Some(SidebarHit::Back) {
            list.hover_fill(back, 5.0, p);
        }
        list.icon_centered(back, Icon::ARROW_LEFT, 16.0, p.muted);
    }
    if let Some(r) = lay.rect_of(SidebarHit::Title) {
        if let (Some(root_path), Some(appearance)) = (lay.root_path.as_ref(), appearance) {
            let root = Row {
                name: model.title.to_owned(),
                path: root_path.clone(),
                depth: 0,
                is_dir: true,
                is_mapped_folder: false,
                expanded: true,
                has_children: true,
            };
            let (root_palette, background) = (appearance.row_palette)(&root);
            if let Some(background) = background {
                list.rounded_rect(r, row_radius(), background);
            }
            let hovered = model.action_hover == Some(SidebarHit::Title);
            if hovered {
                list.rounded_rect(r, row_radius(), root_palette.surface_muted);
            }

            let display_icons = appearance.show_icons;
            let icon_size = icon_size();
            let left = r.left + 8.0;
            let icon_rect = Rect::new(left, r.top, left + icon_size, r.bottom);
            let custom_icon = model.icons.and_then(|icons| icons.get(root_path));
            let icon_color = root_palette.muted;
            if display_icons {
                paint_tree_icon(
                    list,
                    icon_rect,
                    custom_icon.map(String::as_str),
                    Icon::FOLDER,
                    icon_size,
                    icon_color,
                );
            }

            let chevron = Rect::new(r.right - 22.0, r.top, r.right - 8.0, r.bottom);
            let text_left = if display_icons {
                left + icon_size + content_gap()
            } else {
                left
            };
            let text_right = (chevron.left - content_gap()).max(text_left);
            let label = text::ellipsize(
                model.title,
                TextStyle::Label,
                (text_right - text_left).max(10.0),
            );
            list.text(
                Rect::new(text_left, r.top, text_right, r.bottom),
                label,
                TextStyle::Label,
                root_palette.foreground,
            );
            list.icon_centered(chevron, Icon::CHEVRON_DOWN, 14.0, root_palette.foreground);
        } else {
            // DirectoryPickerMenu：目录名 + 小箭头
            let hovered = model.action_hover == Some(SidebarHit::Title);
            if hovered {
                list.hover_fill(r, 5.0, p);
            }
            let color = if hovered { p.foreground } else { p.muted };
            let label =
                text::ellipsize(model.title, TextStyle::Label, (r.width() - 20.0).max(10.0));
            let w = text::measure(&label, TextStyle::Label);
            list.text(r, label, TextStyle::Label, color);
            list.icon_centered(
                Rect::new(r.left + w + 4.0, r.top, r.left + w + 18.0, r.bottom),
                Icon::CHEVRON_DOWN,
                14.0,
                color,
            );
        }
    }
    if let Some(r) = lay.rect_of(SidebarHit::ExpandAll) {
        let hovered = model.action_hover == Some(SidebarHit::ExpandAll);
        if hovered {
            list.hover_fill(r, 5.0, p);
        }
        let icon = if model.all_expanded {
            Icon::CHEVRONS_UP_DOWN
        } else {
            Icon::CHEVRONS_DOWN_UP
        };
        list.icon_centered(r, icon, 14.0, if hovered { p.foreground } else { p.muted });
    }
    if let Some(r) = lay.rect_of(SidebarHit::Refresh) {
        let hovered = model.action_hover == Some(SidebarHit::Refresh);
        if hovered {
            list.hover_fill(r, 5.0, p);
        }
        list.icon_centered(
            r,
            Icon::ROTATE_CW,
            14.0,
            if hovered { p.foreground } else { p.muted },
        );
    }
    if let Some(r) = lay.rect_of(SidebarHit::Search) {
        let mut f = model.search.clone();
        f.style = TextStyle::Label;
        f.paint(list, r, model.search_focused, p, FieldLook::search(p));
        if let Some(x) = lay.rect_of(SidebarHit::SearchClear) {
            let hovered = model.action_hover == Some(SidebarHit::SearchClear);
            if hovered {
                list.hover_fill(x, 4.0, p);
            }
            list.icon_centered(
                x,
                Icon::X,
                12.0,
                if hovered { p.foreground } else { p.muted },
            );
        }
    }

    // ── 文件树 ──
    list.push_clip(lay.content);
    for placement in &lay.rows {
        let row = &model.rows[placement.index];
        let r = placement.rect;
        let (row_palette, background) =
            appearance.map_or_else(|| (*p, None), |a| (a.row_palette)(row));
        let p = &row_palette;
        if let Some(bg) = background {
            list.rounded_rect(color_area(r, row.depth), row_radius(), bg);
        }
        let display_icons = appearance.map_or(lay.show_icons, |a| a.show_icons);
        let is_active = model.active_path.map(|a| a == row.path).unwrap_or(false);
        let is_hover = model.hover_row == Some(placement.index);
        if is_active || is_hover || model.selected_row == Some(placement.index) {
            list.rounded_rect(r, row_radius(), p.surface_muted);
        }

        let level = row.depth;
        let content_left = r.left + 8.0 + level as f32 * indent();

        // 连接线（showFileTreeGuides）：祖先的竖线、本层的竖线与横线
        if level > 0 && super::settings_values::boolean("sidebar.showTreeGuides", true) {
            let guide = super::guides::Style::read(true, p.border);
            for (a, has_next) in placement.has_next[..level].iter().enumerate() {
                if *has_next {
                    let x = r.left + 8.0 + (a as f32 + 1.0) * indent() - indent() / 2.0;
                    guide.line(list, x, r.top, r.bottom, true);
                }
            }
            let branch_x = r.left + 8.0 + level as f32 * indent() - indent() / 2.0;
            let mid = (r.top + r.bottom) / 2.0;
            let bottom = if placement.has_next[level] {
                r.bottom
            } else {
                mid
            };
            guide.line(list, branch_x, r.top, bottom, true);
            let expandable = row.has_children;
            let target = if expandable {
                content_left
            } else if display_icons {
                content_left + icon_size() + content_gap()
            } else {
                content_left
            };
            let end_gap = if expandable { guide.gap } else { 0.0 };
            let width = (target - branch_x - end_gap).max(0.0);
            guide.line(list, branch_x, mid, branch_x + width, false);
        }

        // chevron（可展开才画，否则留同宽空位）
        if row.has_children {
            let icon = if row.expanded {
                Icon::CHEVRON_DOWN
            } else {
                Icon::CHEVRON_RIGHT
            };
            list.icon_centered(
                Rect::new(content_left, r.top, content_left + icon_size(), r.bottom),
                icon,
                icon_size(),
                p.muted,
            );
        }
        let icon_left = content_left + icon_size() + content_gap();
        let (icon, color) = if row.is_dir {
            (
                if row.expanded {
                    Icon::FOLDER_OPEN
                } else {
                    Icon::FOLDER
                },
                p.muted,
            )
        } else if row.name.ends_with(".link.json") {
            (Icon::LINK2, p.muted)
        } else if row
            .path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mcb"))
        {
            (Icon::TABLE, p.muted)
        } else if row
            .path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mm"))
        {
            (Icon::NETWORK, p.muted)
        } else {
            (Icon::FILE, p.muted)
        };
        if display_icons {
            let icon_rect = Rect::new(icon_left, r.top, icon_left + icon_size(), r.bottom);
            paint_tree_icon(
                list,
                icon_rect,
                model
                    .icons
                    .and_then(|icons| icons.get(&row.path))
                    .map(String::as_str),
                icon,
                icon_size(),
                color,
            );
        }

        // 名字。激活文件加粗（font-semibold）
        let text_left = if display_icons {
            icon_left + icon_size() + content_gap()
        } else {
            icon_left
        };
        let mut text_right = r.right - 8.0;
        if lay.script_paths.contains(&row.path) {
            let marker = Rect::new(text_right - 16.0, r.top, text_right, r.bottom);
            list.icon_centered(marker, Icon::FILE_CODE, 12.0, p.accent);
            text_right -= 20.0;
        }
        if lay.restricted_paths.contains(&row.path) {
            let marker = Rect::new(text_right - 16.0, r.top, text_right, r.bottom);
            list.icon_centered(marker, Icon::LOCK, 12.0, p.muted);
            text_right -= 20.0;
        }
        if row.expanded && model.loading_paths.contains(&row.path.as_path()) {
            let label = mochi_i18n::text("ui.sidebar.loading");
            let width = text::measure(label, TextStyle::Caption);
            list.text_aligned(
                Rect::new(text_right - width, r.top, text_right, r.bottom),
                label,
                TextStyle::Caption,
                p.muted,
                Align::Trailing,
            );
            text_right -= width + content_gap();
        } else if row.has_children {
            let count = model
                .child_counts
                .and_then(|counts| counts.get(&row.path))
                .map(usize::to_string)
                .or_else(|| {
                    model
                        .pending_child_counts
                        .is_some_and(|pending| pending.contains(&row.path))
                        .then(|| "…".to_owned())
                });
            if let Some(count) = count {
                let w = text::measure(&count, TextStyle::Caption);
                list.text_aligned(
                    Rect::new(text_right - w, r.top, text_right, r.bottom),
                    count,
                    TextStyle::Caption,
                    p.muted,
                    Align::Trailing,
                );
                text_right -= w + content_gap();
            }
        }
        let favorite = appearance.is_some_and(|a| (a.favorite)(row));
        if favorite {
            text_right -= super::tab_bar::FAVORITE_SLOT;
        }
        let name = text::ellipsize(
            &appearance.map_or_else(
                || display_name(row),
                |a| {
                    if a.show_extensions || row.is_dir {
                        row.name.clone()
                    } else {
                        Path::new(&row.name)
                            .file_stem()
                            .map_or_else(|| row.name.clone(), |s| s.to_string_lossy().into_owned())
                    }
                },
            ),
            TextStyle::Label,
            (text_right - text_left).max(10.0),
        );
        let emphasis = if is_active {
            Emphasis::Bold
        } else {
            Emphasis::None
        };
        paint_highlighted(
            list,
            Rect::new(text_left, r.top, text_right, r.bottom),
            &name,
            effective_tree_query(model.search.text()),
            emphasis,
            p,
        );
        if favorite {
            // 星标紧跟名称；名称被省略时星标停在保留槽位里，不会挤压或换行。
            let width =
                text::measure(&name, TextStyle::Label).min((text_right - text_left).max(0.0));
            let left = text_left + width + 2.0;
            list.text_aligned(
                Rect::new(left, r.top, left + super::tab_bar::FAVORITE_SLOT, r.bottom),
                "★",
                TextStyle::Caption,
                p.favorite_star(),
                Align::Center,
            );
        }
    }

    // 拖放反馈只覆盖目标行：插入同级时是一条细线，放入目录时高亮整行。
    // 这样不会把「移动到文件夹」误读成「与文件夹同级排列」。
    if let Some(indicator) = model.drop_indicator {
        let (index, into, after) = match indicator {
            TreeDropIndicator::Before(index) => (index, false, false),
            TreeDropIndicator::After(index) => (index, false, true),
            TreeDropIndicator::Into(index) => (index, true, false),
        };
        if let Some(r) = lay.rect_of(SidebarHit::Row(index)) {
            if into {
                list.rounded_border(r, row_radius(), p.accent);
            } else {
                let y = if after { r.bottom } else { r.top };
                list.rect(
                    Rect::new(r.left + 4.0, y - 1.0, r.right - 4.0, y + 1.0),
                    p.accent,
                );
            }
        }
    }

    // 内联编辑框
    if let (Some(e), Some((r, level))) = (model.editing, lay.editor_rect) {
        list.rect(r, p.background);
        let content_left = r.left + 8.0 + level as f32 * indent();
        let icon_left = content_left + icon_size() + content_gap();
        if appearance.map_or(lay.show_icons, |a| a.show_icons) {
            let icon = if e.is_folder()
                || matches!(e.kind, EditKind::Rename { row } if model.rows.get(row).map(|x| x.is_dir).unwrap_or(false))
            {
                Icon::FOLDER
            } else {
                Icon::FILE
            };
            list.icon_centered(
                Rect::new(icon_left, r.top, icon_left + icon_size(), r.bottom),
                icon,
                icon_size(),
                p.muted,
            );
        }
        let field_rect = lay.editor_field_rect().unwrap();
        let mut f = e.field.clone();
        f.paint(list, field_rect, true, p, FieldLook::inline_accent(p));
        if !e.error.is_empty() {
            list.text(
                Rect::new(field_rect.left, r.bottom, r.right, r.bottom + 16.0),
                e.error.clone(),
                TextStyle::Caption,
                p.danger,
            );
        }
    }
    list.pop_clip();
    list.pop_clip();
}

/// 把名字里匹配搜索词的部分画上 accent/20 的底（`<mark>`）。
fn paint_highlighted(
    list: &mut DrawList,
    rect: Rect,
    name: &str,
    query: &str,
    emphasis: Emphasis,
    p: &Palette,
) {
    let style = TextStyle::Label;
    if query.is_empty() {
        list.text_run(rect, name, style, p.foreground, Align::Leading, emphasis);
        return;
    }
    let lower = name.to_lowercase();
    let q = query.to_lowercase();
    let mut x = rect.left;
    let mut pos = 0;
    // 大小写不敏感匹配后按原文切片：小写化可能改变字节长度，这里按字符走
    let name_chars: Vec<(usize, char)> = name.char_indices().collect();
    let lower_chars: Vec<char> = lower.chars().collect();
    let q_chars: Vec<char> = q.chars().collect();
    let mut i = 0;
    let mut segments: Vec<(usize, usize, bool)> = Vec::new();
    while i < lower_chars.len() {
        if lower_chars[i..].starts_with(&q_chars) && name_chars.len() == lower_chars.len() {
            let start = name_chars[i].0;
            let end = name_chars
                .get(i + q_chars.len())
                .map(|(b, _)| *b)
                .unwrap_or(name.len());
            if start > pos {
                segments.push((pos, start, false));
            }
            segments.push((start, end, true));
            pos = end;
            i += q_chars.len();
        } else {
            i += 1;
        }
    }
    if pos < name.len() {
        segments.push((pos, name.len(), false));
    }
    let pad = (rect.height() - style.line_height()) / 2.0;
    for (a, b, hit) in segments {
        let piece = &name[a..b];
        let w = text::measure(piece, style);
        if hit {
            list.rounded_rect(
                Rect::new(x, rect.top + pad, x + w, rect.bottom - pad),
                theme::RADIUS_SMALL,
                theme::mix(p.accent, p.surface, 0.20),
            );
        }
        list.text_run(
            Rect::new(x, rect.top, x + w + 2.0, rect.bottom),
            piece,
            style,
            p.foreground,
            Align::Leading,
            emphasis,
        );
        x += w;
    }
}

#[cfg(all(test, windows))]
mod tests;

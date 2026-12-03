//! 单行渐进折叠的编辑器格式工具栏，包含分体式取色器、撤销/重做控件、合并下拉菜单与悬停提示。
use super::draw::{Align, DrawList, TextStyle};
use super::format::{self, Format};
use super::icons::Icon;
use super::layout::Rect;
use super::text;
use super::theme::{self, Palette};
use crate::ui::interaction::HitList;

pub const HEIGHT: f32 = 41.0;
const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 6.0;
const BUTTON: f32 = 28.0;
const DROPDOWN_W: f32 = 38.0;
const SPLIT_APPLY_W: f32 = 26.0;
const SPLIT_ARROW_W: f32 = 14.0;
const SPLIT_TOTAL_W: f32 = SPLIT_APPLY_W + SPLIT_ARROW_W;
const GAP: f32 = 2.0;
const DIVIDER_GAP: f32 = 4.0;
const DIVIDER_W: f32 = 1.0;
const DIVIDER_INSET_Y: f32 = 7.0;
const ICON: f32 = 16.0;
const HEADING_MIN_WIDTH: f32 = 64.0;
const ULTRA_COMPACT_WIDTH: f32 = 260.0;

const DEFAULT_TEXT_BAR: u32 = 0xDF2A3F;
const DEFAULT_HIGHLIGHT_BAR: u32 = 0xFBDE28;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hit {
    /// 「+」插入菜单。
    Insert,
    /// 撤销 / 重做 / 格式刷。
    Undo,
    Redo,
    FormatPainter,
    Format(Format),
    /// 段落格式下拉。
    HeadingPicker,
    /// 点击色块按钮左半部分，一键应用最近一次文字色 / 高亮色。
    ApplyColor(bool),
    /// 点击色块按钮右半部分箭头，弹出颜色选择器。
    Color(bool),
    /// 对齐方式下拉。
    AlignPicker,
    Align(Align),
    /// 缩进下拉与子项。
    IndentPicker,
    Indent(bool),
    /// 窄窗格里的溢出操作菜单。
    More,
    /// 仅由紧凑工具栏菜单调用，用来打开完整格式子菜单。
    MoreFormatting,
    ImportMarkdown,
    ExportMarkdown,
}

#[derive(Clone, Copy)]
enum Control {
    Button { icon: Icon, hit: Hit },
    Heading,
    SplitColor { highlight: bool },
    Dropdown { icon_kind: DropdownKind, hit: Hit },
}

#[derive(Clone, Copy)]
enum DropdownKind {
    Align,
    Indent,
}

fn groups() -> Vec<Vec<Control>> {
    use Control::*;
    vec![
        // Group 0: Primary circular '+' insert action
        vec![Button {
            icon: Icon::PLUS,
            hit: Hit::Insert,
        }],
        // Group 1: Undo / Redo / Format painter / Clear formatting
        vec![
            Button {
                icon: Icon::UNDO2,
                hit: Hit::Undo,
            },
            Button {
                icon: Icon::REDO2,
                hit: Hit::Redo,
            },
            Button {
                icon: Icon::PAINTBRUSH,
                hit: Hit::FormatPainter,
            },
            Button {
                icon: Icon::ERASER,
                hit: Hit::Format(Format::ClearFormat),
            },
        ],
        // Group 2: Paragraph / Heading picker
        vec![Heading],
        // Group 3: Inline emphasis
        vec![
            Button {
                icon: Icon::BOLD,
                hit: Hit::Format(Format::Bold),
            },
            Button {
                icon: Icon::ITALIC,
                hit: Hit::Format(Format::Italic),
            },
            Button {
                icon: Icon::STRIKETHROUGH,
                hit: Hit::Format(Format::Strike),
            },
            Button {
                icon: Icon::UNDERLINE,
                hit: Hit::Format(Format::Underline),
            },
            Button {
                icon: Icon::CODE,
                hit: Hit::Format(Format::Code),
            },
        ],
        // Group 4: Split text color & highlight color pickers
        vec![
            SplitColor { highlight: false },
            SplitColor { highlight: true },
        ],
        // Group 5: Alignment, lists & indentation
        vec![
            Dropdown {
                icon_kind: DropdownKind::Align,
                hit: Hit::AlignPicker,
            },
            Button {
                icon: Icon::LIST,
                hit: Hit::Format(Format::BulletList),
            },
            Button {
                icon: Icon::LIST_ORDERED,
                hit: Hit::Format(Format::OrderedList),
            },
            Button {
                icon: Icon::CHECK_SQUARE,
                hit: Hit::Format(Format::TaskList),
            },
            Dropdown {
                icon_kind: DropdownKind::Indent,
                hit: Hit::IndentPicker,
            },
        ],
        // Group 6: Links & rich blocks (HighlightBlock & Details always exposed in .md mode)
        vec![
            Button {
                icon: Icon::LINK,
                hit: Hit::Format(Format::Link),
            },
            Button {
                icon: Icon::TABLE,
                hit: Hit::Format(Format::Table),
            },
            Button {
                icon: Icon::IMAGE,
                hit: Hit::Format(Format::Image),
            },
            Button {
                icon: Icon::QUOTE,
                hit: Hit::Format(Format::Quote),
            },
            Button {
                icon: Icon::PENCIL_LINE,
                hit: Hit::Format(Format::HighlightBlock),
            },
            Button {
                icon: Icon::CHEVRON_RIGHT,
                hit: Hit::Format(Format::Details),
            },
            Button {
                icon: Icon::CODE2,
                hit: Hit::Format(Format::CodeBlock),
            },
            Button {
                icon: Icon::MINUS,
                hit: Hit::Format(Format::Rule),
            },
        ],
        // Group 7: Document import / export
        vec![
            Button {
                icon: Icon::UPLOAD,
                hit: Hit::ImportMarkdown,
            },
            Button {
                icon: Icon::DOWNLOAD,
                hit: Hit::ExportMarkdown,
            },
        ],
    ]
}

/// 段落格式选项：(级别, 标签, 图标)。与 `headingOptions` 一致。
pub const HEADING_OPTIONS: &[(u8, &str, Icon)] = &[
    (0, "ui.toolbar.heading.body", Icon::PILCROW),
    (1, "ui.toolbar.heading.level_1", Icon::HEADING1),
    (2, "ui.toolbar.heading.level_2", Icon::HEADING2),
    (3, "ui.toolbar.heading.level_3", Icon::HEADING3),
    (4, "ui.toolbar.heading.level_4", Icon::HEADING4),
    (5, "ui.toolbar.heading.level_5", Icon::HEADING5),
    (6, "ui.toolbar.heading.level_6", Icon::HEADING6),
];

/// 光标处的状态：哪些按钮该亮、撤销重做可用性及最近颜色指示条。
#[derive(Debug, Clone)]
pub struct State {
    pub heading_level: u8,
    pub active: Vec<Format>,
    pub hover: Option<Hit>,
    pub insert_open: bool,
    pub heading_open: bool,
    pub open_hit: Option<Hit>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub format_painter_active: bool,
    pub format_painter_locked: bool,
    pub text_color: u32,
    pub highlight_color: u32,
    pub align: Align,
}

impl Default for State {
    fn default() -> Self {
        Self {
            heading_level: 0,
            active: Vec::new(),
            hover: None,
            insert_open: false,
            heading_open: false,
            open_hit: None,
            can_undo: false,
            can_redo: false,
            format_painter_active: false,
            format_painter_locked: false,
            text_color: DEFAULT_TEXT_BAR,
            highlight_color: DEFAULT_HIGHLIGHT_BAR,
            align: Align::Leading,
        }
    }
}

impl State {
    /// 从源码与光标算出来。
    pub fn at(text: &str, cursor: usize) -> State {
        let mut active = Vec::new();
        for f in [
            Format::BulletList,
            Format::OrderedList,
            Format::TaskList,
            Format::Quote,
        ] {
            if format::line_has(text, cursor, f) {
                active.push(f);
            }
        }
        let (start, end) = format::line_range(text, cursor);
        let line = &text[start..end];
        let (align, aligned_heading) = super::styles::aligned(line)
            .map(|(a, lvl, _)| (a, Some(lvl)))
            .unwrap_or((Align::Leading, None));
        for span in text::parse_inline_spans(line) {
            if start + span.start <= cursor && cursor < start + span.end {
                let flags = match span.run.emphasis {
                    text::Emphasis::Bold => 1,
                    text::Emphasis::Italic => 2,
                    text::Emphasis::BoldItalic => 3,
                    text::Emphasis::Code => 16,
                    text::Emphasis::Styled { flags, .. } => flags,
                    _ => 0,
                };
                for (flag, f) in [
                    (1, Format::Bold),
                    (2, Format::Italic),
                    (4, Format::Underline),
                    (8, Format::Strike),
                    (16, Format::Code),
                ] {
                    if flags & flag != 0 && !active.contains(&f) {
                        active.push(f);
                    }
                }
            }
        }
        let heading_level = aligned_heading
            .filter(|&lvl| lvl > 0)
            .unwrap_or_else(|| format::heading_level_at(text, cursor));
        State {
            heading_level,
            active,
            align,
            ..State::default()
        }
    }

    pub fn hit_enabled(&self, hit: Hit) -> bool {
        match hit {
            Hit::Undo => self.can_undo,
            Hit::Redo => self.can_redo,
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    pub separators: Vec<Rect>,
    /// 段落格式按钮的矩形（下拉菜单从这里弹出）。
    pub heading_rect: Rect,
    pub insert_rect: Rect,
    /// 窄工具栏的更多按钮矩形。
    pub more_rect: Rect,
    /// 因宽度不足而收进「更多」菜单的主动作。
    pub overflow_hits: Vec<Hit>,
    /// 工具栏总高（单行渐进折叠，恒为 `HEIGHT`）。
    pub height: f32,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries).first_at(x, y).map(|(_, h)| *h)
    }

    pub fn rect_of(&self, target: Hit) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&target)
    }

    /// 返回双段颜色按钮的整体外框（用于弹出面板左对齐与联合悬停渲染）。
    pub fn color_split_rect(&self, highlight: bool) -> Option<Rect> {
        let apply = self.rect_of(Hit::ApplyColor(highlight))?;
        let arrow = self.rect_of(Hit::Color(highlight))?;
        Some(Rect::new(
            apply.left.min(arrow.left),
            apply.top.min(arrow.top),
            apply.right.max(arrow.right),
            apply.bottom.max(arrow.bottom),
        ))
    }
}

/// 段落格式按钮宽度：文字 + 下拉箭头，紧凑且不裁字。
fn heading_button_width(level: u8) -> f32 {
    let label = HEADING_OPTIONS
        .iter()
        .find(|(l, _, _)| *l == level)
        .map(|(_, key, _)| mochi_i18n::text(key))
        .unwrap_or_else(|| mochi_i18n::text("ui.toolbar.heading.body"));
    (10.0 + text::measure(label, TextStyle::Label) + 6.0 + 12.0 + 8.0)
        .max(HEADING_MIN_WIDTH)
        .ceil()
}

fn control_width(ctrl: Control, heading_level: u8) -> f32 {
    match ctrl {
        Control::Button { .. } => BUTTON,
        Control::Heading => heading_button_width(heading_level),
        Control::SplitColor { .. } => SPLIT_TOTAL_W,
        Control::Dropdown { .. } => DROPDOWN_W,
    }
}

fn group_width(group: &[Control], heading_level: u8) -> f32 {
    group
        .iter()
        .map(|&ctrl| control_width(ctrl, heading_level))
        .sum::<f32>()
        + GAP * group.len().saturating_sub(1) as f32
}

fn collect_group_overflow(group: &[Control], out: &mut Vec<Hit>) {
    for &ctrl in group {
        match ctrl {
            Control::Button { hit, .. } | Control::Dropdown { hit, .. } => out.push(hit),
            Control::Heading => out.push(Hit::HeadingPicker),
            Control::SplitColor { highlight } => out.push(Hit::Color(highlight)),
        }
    }
}

fn push_separator(separators: &mut Vec<Rect>, x: &mut f32, row_top: f32, row_bottom: f32) {
    *x += DIVIDER_GAP;
    separators.push(Rect::new(
        *x,
        row_top + DIVIDER_INSET_Y,
        *x + DIVIDER_W,
        row_bottom - DIVIDER_INSET_Y,
    ));
    *x += DIVIDER_W + DIVIDER_GAP;
}

/// 单行渐进折叠排布：绝不双行折行；放不下的整组自动收进右侧「更多」菜单。
pub fn layout(area: Rect, heading_level: u8) -> Layout {
    layout_with_more(area, heading_level, false, false)
}

pub fn layout_mode(area: Rect, heading_level: u8, simple: bool) -> Layout {
    layout_with_more(area, heading_level, simple, false)
}

/// 当 `always_more` 为真（如支持「文稿 / 导图 / 演示」三视图切换的文档）时，
/// 始终在顶栏右端固定保留「三个点」（`Hit::More`）入口，与导图/演示顶栏同位对齐。
pub fn layout_with_more(area: Rect, heading_level: u8, _simple: bool, always_more: bool) -> Layout {
    if area.width() < ULTRA_COMPACT_WIDTH {
        return ultra_compact_layout(area, heading_level, always_more);
    }

    let all_groups = groups();
    let widths: Vec<f32> = all_groups
        .iter()
        .map(|g| group_width(g, heading_level))
        .collect();
    let sep_span = DIVIDER_GAP * 2.0 + DIVIDER_W;
    let available = (area.width() - PAD_X * 2.0).max(0.0);

    let total_all: f32 =
        widths.iter().sum::<f32>() + sep_span * all_groups.len().saturating_sub(1) as f32;

    let visible_count = if !always_more && total_all <= available {
        all_groups.len()
    } else {
        // Reserve room for `| More` on the right and pack as many whole groups as fit.
        let reserve_more = sep_span + BUTTON;
        let budget = (available - reserve_more).max(0.0);
        let mut used = 0.0_f32;
        let mut count = 0usize;
        for (idx, &w) in widths.iter().enumerate() {
            let add = if idx == 0 { w } else { sep_span + w };
            if used + add <= budget || idx == 0 {
                used += add;
                count = idx + 1;
            } else {
                break;
            }
        }
        count
    };

    // If even `[Insert | Undo Redo Eraser]` couldn't fit alongside Heading, fall back to
    // `[Insert | HeadingPicker | More]` so the paragraph selector stays reachable in narrow panes.
    if visible_count < 3 && area.width() < 420.0 {
        return ultra_compact_layout(area, heading_level, always_more);
    }

    let mut lay = Layout {
        height: HEIGHT,
        ..Layout::default()
    };
    let row_top = area.top + PAD_Y;
    let row_bottom = row_top + BUTTON;
    let mut x = area.left + PAD_X;

    for (gi, group) in all_groups.iter().take(visible_count).enumerate() {
        if gi > 0 {
            push_separator(&mut lay.separators, &mut x, row_top, row_bottom);
        }
        for (ci, &ctrl) in group.iter().enumerate() {
            match ctrl {
                Control::Button { hit, .. } => {
                    let r = Rect::new(x, row_top, x + BUTTON, row_bottom);
                    if hit == Hit::Insert {
                        lay.insert_rect = r;
                    }
                    lay.entries.push((r, hit));
                    x += BUTTON;
                }
                Control::Heading => {
                    let w = heading_button_width(heading_level);
                    let r = Rect::new(x, row_top, x + w, row_bottom);
                    lay.heading_rect = r;
                    lay.entries.push((r, Hit::HeadingPicker));
                    x += w;
                }
                Control::SplitColor { highlight } => {
                    let apply_r = Rect::new(x, row_top, x + SPLIT_APPLY_W, row_bottom);
                    let arrow_r = Rect::new(
                        apply_r.right,
                        row_top,
                        apply_r.right + SPLIT_ARROW_W,
                        row_bottom,
                    );
                    lay.entries.push((apply_r, Hit::ApplyColor(highlight)));
                    lay.entries.push((arrow_r, Hit::Color(highlight)));
                    x += SPLIT_TOTAL_W;
                }
                Control::Dropdown { hit, .. } => {
                    let r = Rect::new(x, row_top, x + DROPDOWN_W, row_bottom);
                    lay.entries.push((r, hit));
                    x += DROPDOWN_W;
                }
            }
            if ci + 1 < group.len() {
                x += GAP;
            }
        }
    }

    if visible_count < all_groups.len() {
        for group in all_groups.iter().skip(visible_count) {
            collect_group_overflow(group, &mut lay.overflow_hits);
        }
    }

    if always_more {
        let max_more_left = (area.right - PAD_X - BUTTON).max(area.left);
        let min_after_groups = x + sep_span;
        let more_left = max_more_left.max(min_after_groups.min(max_more_left));
        let sep_x = (more_left - DIVIDER_GAP - DIVIDER_W).max(x + 2.0);
        if sep_x + DIVIDER_W + 1.0 <= more_left {
            lay.separators.push(Rect::new(
                sep_x,
                row_top + DIVIDER_INSET_Y,
                sep_x + DIVIDER_W,
                row_bottom - DIVIDER_INSET_Y,
            ));
        }
        lay.more_rect = Rect::new(
            more_left,
            row_top,
            (more_left + BUTTON).min(area.right),
            row_bottom,
        );
        lay.entries.push((lay.more_rect, Hit::More));
    } else if visible_count < all_groups.len() {
        push_separator(&mut lay.separators, &mut x, row_top, row_bottom);
        let more_left = x.min((area.right - PAD_X - BUTTON).max(x));
        lay.more_rect = Rect::new(more_left, row_top, more_left + BUTTON, row_bottom);
        lay.entries.push((lay.more_rect, Hit::More));
    }

    lay
}

fn ultra_compact_layout(area: Rect, heading_level: u8, pin_more_right: bool) -> Layout {
    let mut lay = Layout {
        height: HEIGHT,
        ..Layout::default()
    };
    let row_top = area.top + PAD_Y;
    let row_bottom = row_top + BUTTON;
    let pad_x = 12.0_f32.min((area.width() / 2.0).max(0.0));
    let right_limit = area.right - pad_x;
    let left = area.left + pad_x;
    let available = (right_limit - left).max(0.0);
    let separator_gap = if available >= 150.0 { 4.0 } else { 0.0 };
    let separator_width = if separator_gap > 0.0 { 1.0 } else { 0.0 };
    let heading_width = (available - BUTTON * 2.0 - 2.0 * (separator_gap * 2.0 + separator_width))
        .max(32.0)
        .min(heading_button_width(heading_level));

    let insert = Rect::new(left, row_top, (left + BUTTON).min(area.right), row_bottom);
    lay.insert_rect = insert;
    lay.entries.push((insert, Hit::Insert));

    let mut x = insert.right;
    if separator_width > 0.0 {
        x += separator_gap;
        lay.separators.push(Rect::new(
            x,
            row_top + DIVIDER_INSET_Y,
            x + separator_width,
            row_bottom - DIVIDER_INSET_Y,
        ));
        x += separator_width + separator_gap;
    }
    lay.heading_rect = Rect::new(x, row_top, (x + heading_width).min(area.right), row_bottom);
    lay.entries.push((lay.heading_rect, Hit::HeadingPicker));

    x = lay.heading_rect.right;
    let more_left = if pin_more_right {
        (right_limit - BUTTON).max(x + separator_gap * 2.0 + separator_width)
    } else {
        x + separator_gap * 2.0 + separator_width
    };
    if separator_width > 0.0 {
        let sep_x = if pin_more_right {
            (more_left - separator_gap - separator_width).max(x + 1.0)
        } else {
            x + separator_gap
        };
        if sep_x + separator_width <= more_left {
            lay.separators.push(Rect::new(
                sep_x,
                row_top + DIVIDER_INSET_Y,
                sep_x + separator_width,
                row_bottom - DIVIDER_INSET_Y,
            ));
        }
    }
    let clamped_more_left = more_left.min((area.right - BUTTON).max(area.left));
    lay.more_rect = Rect::new(
        clamped_more_left,
        row_top,
        (clamped_more_left + BUTTON).min(area.right),
        row_bottom,
    );
    lay.entries.push((lay.more_rect, Hit::More));

    for (gi, group) in groups().iter().enumerate() {
        if gi != 0 && gi != 2 {
            collect_group_overflow(group, &mut lay.overflow_hits);
        }
    }
    lay
}

pub fn tooltip(hit: Hit) -> &'static str {
    let key = match hit {
        Hit::Insert => "ui.toolbar.tooltip.insert",
        Hit::Undo => "ui.toolbar.tooltip.undo",
        Hit::Redo => "ui.toolbar.tooltip.redo",
        Hit::FormatPainter => "ui.toolbar.tooltip.format_painter",
        Hit::HeadingPicker => "ui.toolbar.tooltip.heading",
        Hit::Format(Format::Bold) => "ui.toolbar.tooltip.bold",
        Hit::Format(Format::Italic) => "ui.toolbar.tooltip.italic",
        Hit::Format(Format::Strike) => "ui.toolbar.tooltip.strikethrough",
        Hit::Format(Format::Underline) => "ui.toolbar.tooltip.underline",
        Hit::Format(Format::Code) => "ui.toolbar.tooltip.inline_code",
        Hit::Format(Format::ClearFormat) => "ui.toolbar.tooltip.clear_format",
        Hit::ApplyColor(false) => "ui.toolbar.tooltip.text_color",
        Hit::Color(false) => "ui.toolbar.tooltip.text_color_more",
        Hit::ApplyColor(true) => "ui.toolbar.tooltip.highlight",
        Hit::Color(true) => "ui.toolbar.tooltip.highlight_more",
        Hit::AlignPicker => "ui.toolbar.tooltip.align",
        Hit::Align(Align::Leading) => "app.editor_formatting.align_left",
        Hit::Align(Align::Center) => "app.editor_formatting.align_center",
        Hit::Align(Align::Trailing) => "app.editor_formatting.align_right",
        Hit::Format(Format::BulletList) => "ui.toolbar.tooltip.bullet_list",
        Hit::Format(Format::OrderedList) => "ui.toolbar.tooltip.ordered_list",
        Hit::Format(Format::TaskList) => "ui.toolbar.tooltip.task_list",
        Hit::IndentPicker => "ui.toolbar.tooltip.indent",
        Hit::Indent(false) => "ui.toolbar.tooltip.indent_in",
        Hit::Indent(true) => "ui.toolbar.tooltip.indent_out",
        Hit::Format(Format::Link) => "ui.toolbar.tooltip.link",
        Hit::Format(Format::Table) => "ui.toolbar.tooltip.table",
        Hit::Format(Format::Image) => "ui.toolbar.tooltip.image",
        Hit::Format(Format::Quote) => "ui.toolbar.tooltip.quote",
        Hit::Format(Format::HighlightBlock) => "ui.toolbar.tooltip.highlight_block",
        Hit::Format(Format::Details) => "ui.toolbar.tooltip.details",
        Hit::Format(Format::CodeBlock) => "ui.toolbar.tooltip.code_block",
        Hit::Format(Format::Rule) => "ui.toolbar.tooltip.divider",
        Hit::ImportMarkdown => "ui.toolbar.tooltip.import",
        Hit::ExportMarkdown => "ui.toolbar.tooltip.export",
        Hit::More | Hit::MoreFormatting => "ui.toolbar.tooltip.more",
        Hit::Format(_) => "ui.toolbar.tooltip.insert",
    };
    mochi_i18n::text(key)
}

/// 在视口顶层绘制工具栏悬停提示胶囊（避免被工具栏自身 clip 裁切）。
pub fn paint_tooltip(list: &mut DrawList, viewport: Rect, anchor: Rect, label: &str, p: &Palette) {
    if label.is_empty() || anchor.is_empty() {
        return;
    }
    let width = (text::measure(label, TextStyle::Caption) + 20.0).ceil();
    let height = 28.0;
    let min_x = viewport.left + 8.0;
    let max_x = (viewport.right - 8.0 - width).max(min_x);
    let x = ((anchor.left + anchor.right - width) * 0.5).clamp(min_x, max_x);
    let y = (anchor.bottom + 6.0).min((viewport.bottom - 8.0 - height).max(viewport.top + 8.0));
    let tip = Rect::from_size(x, y, width, height);
    super::popup_menu::paint_menu_surface(list, tip, p);
    list.text_aligned(tip, label, TextStyle::Caption, p.foreground, Align::Center);
}

fn align_icon(align: Align) -> Icon {
    match align {
        Align::Leading => Icon::ALIGN_LEFT,
        Align::Center => Icon::ALIGN_CENTER,
        Align::Trailing => Icon::ALIGN_RIGHT,
    }
}

pub fn paint(list: &mut DrawList, area: Rect, lay: &Layout, state: &State, p: &Palette) {
    list.rect(
        Rect::new(area.left, area.bottom - 1.0, area.right, area.bottom),
        p.border,
    );
    for r in &lay.separators {
        list.rect(*r, p.border);
    }

    let disabled_fg = theme::mix(p.muted, p.area_main_default, 0.42);
    let active_bg = p.selection_background_on(p.area_main_default);
    let hover_bg = p.hover_background();

    for group in groups() {
        for ctrl in group {
            match ctrl {
                Control::Button { icon, hit } => {
                    let Some(r) = lay.rect_of(hit) else {
                        continue;
                    };
                    if hit == Hit::Insert {
                        // Soft circular accent '+' badge
                        let is_open = state.insert_open || state.open_hit == Some(Hit::Insert);
                        let hovered = state.hover == Some(Hit::Insert);
                        if hovered || is_open {
                            list.rounded_rect(r, 6.0, hover_bg);
                        }
                        let badge_size = 20.0;
                        let bx = (r.left + r.right - badge_size) * 0.5;
                        let by = (r.top + r.bottom - badge_size) * 0.5;
                        let badge = Rect::from_size(bx, by, badge_size, badge_size);
                        let fill = theme::mix(
                            p.accent,
                            p.area_main_default,
                            if hovered || is_open { 0.24 } else { 0.14 },
                        );
                        let border = theme::mix(
                            p.accent,
                            p.border,
                            if hovered || is_open { 0.72 } else { 0.42 },
                        );
                        list.rounded_rect(badge, badge_size * 0.5, fill);
                        list.rounded_border(badge, badge_size * 0.5, border);
                        list.icon_centered(badge, Icon::PLUS, 13.0, p.accent_text());
                        continue;
                    }

                    if !state.hit_enabled(hit) {
                        list.icon_centered(r, icon, ICON, disabled_fg);
                        continue;
                    }

                    let is_active = match hit {
                        Hit::FormatPainter => state.format_painter_active,
                        Hit::Format(f) => state.active.contains(&f),
                        _ => state.open_hit == Some(hit),
                    };
                    let hovered = state.hover == Some(hit);
                    let color = if is_active {
                        list.rounded_rect(r, 6.0, active_bg);
                        if hit == Hit::FormatPainter && state.format_painter_locked {
                            list.rounded_border(r, 6.0, p.accent);
                        }
                        p.accent_text()
                    } else if hovered {
                        list.rounded_rect(r, 6.0, hover_bg);
                        p.foreground
                    } else {
                        p.muted
                    };
                    list.icon_centered(r, icon, ICON, color);
                }
                Control::Heading => {
                    let Some(r) = lay.rect_of(Hit::HeadingPicker) else {
                        continue;
                    };
                    let (level, label_key, _) = HEADING_OPTIONS
                        .iter()
                        .find(|(l, _, _)| *l == state.heading_level)
                        .copied()
                        .unwrap_or(HEADING_OPTIONS[0]);
                    let is_open = state.heading_open || state.open_hit == Some(Hit::HeadingPicker);
                    let lit = is_open || level > 0;
                    let color = if lit {
                        list.rounded_rect(r, 6.0, active_bg);
                        p.accent_text()
                    } else if state.hover == Some(Hit::HeadingPicker) {
                        list.rounded_rect(r, 6.0, hover_bg);
                        p.foreground
                    } else {
                        p.muted
                    };
                    let chevron = Rect::new(r.right - 8.0 - 12.0, r.top, r.right - 8.0, r.bottom);
                    list.text(
                        Rect::new(
                            r.left + 8.0,
                            r.top + 4.0,
                            chevron.left - 2.0,
                            r.bottom - 4.0,
                        ),
                        mochi_i18n::text(label_key).to_owned(),
                        TextStyle::Label,
                        color,
                    );
                    list.icon_centered(chevron, Icon::CHEVRON_DOWN, 12.0, color);
                }
                Control::SplitColor { highlight } => {
                    let (Some(apply_r), Some(arrow_r)) = (
                        lay.rect_of(Hit::ApplyColor(highlight)),
                        lay.rect_of(Hit::Color(highlight)),
                    ) else {
                        continue;
                    };
                    let full = Rect::new(apply_r.left, apply_r.top, arrow_r.right, arrow_r.bottom);
                    let is_open = state.open_hit == Some(Hit::Color(highlight));
                    let hover_apply = state.hover == Some(Hit::ApplyColor(highlight));
                    let hover_arrow = state.hover == Some(Hit::Color(highlight));
                    if is_open {
                        list.rounded_rect(full, 6.0, active_bg);
                    } else if hover_apply || hover_arrow {
                        list.rounded_rect(full, 6.0, hover_bg);
                        let sub = if hover_apply { apply_r } else { arrow_r };
                        list.rounded_rect(sub, 5.0, active_bg);
                    }
                    if is_open || hover_apply || hover_arrow {
                        list.rect(
                            Rect::new(
                                arrow_r.left,
                                full.top + 7.0,
                                arrow_r.left + 1.0,
                                full.bottom - 7.0,
                            ),
                            p.border,
                        );
                    }
                    let fg = if is_open {
                        p.accent_text()
                    } else if hover_apply || hover_arrow {
                        p.foreground
                    } else {
                        p.muted
                    };
                    let icon = if highlight {
                        Icon::HIGHLIGHTER
                    } else {
                        Icon::FONT_COLOR_A
                    };
                    let icon_box = Rect::new(
                        apply_r.left,
                        apply_r.top,
                        apply_r.right,
                        apply_r.bottom - 4.0,
                    );
                    list.icon_centered(icon_box, icon, 14.0, fg);

                    // Active / last-used color indicator bar under the icon
                    let bar_color = if highlight {
                        state.highlight_color
                    } else {
                        state.text_color
                    };
                    let bar_w = 14.0;
                    let bar_h = 3.0;
                    let bx = (apply_r.left + apply_r.right - bar_w) * 0.5;
                    let by = apply_r.bottom - 5.5;
                    let bar = Rect::from_size(bx, by, bar_w, bar_h);
                    list.rounded_rect(bar, 1.5, bar_color);
                    if theme::contrast(bar_color, p.area_main_default) < 1.35 {
                        list.rounded_border(bar, 1.5, p.border);
                    }

                    list.icon_centered(arrow_r, Icon::CHEVRON_DOWN, 11.0, fg);
                }
                Control::Dropdown { icon_kind, hit } => {
                    let Some(r) = lay.rect_of(hit) else {
                        continue;
                    };
                    let is_open = state.open_hit == Some(hit);
                    let is_non_default =
                        matches!(icon_kind, DropdownKind::Align) && state.align != Align::Leading;
                    let hovered = state.hover == Some(hit);
                    let color = if is_open || is_non_default {
                        list.rounded_rect(r, 6.0, active_bg);
                        p.accent_text()
                    } else if hovered {
                        list.rounded_rect(r, 6.0, hover_bg);
                        p.foreground
                    } else {
                        p.muted
                    };
                    let icon = match icon_kind {
                        DropdownKind::Align => align_icon(state.align),
                        DropdownKind::Indent => Icon::INDENT_INCREASE,
                    };
                    let icon_rect = Rect::new(r.left + 5.0, r.top, r.left + 5.0 + ICON, r.bottom);
                    let chevron_rect = Rect::new(r.right - 15.0, r.top, r.right - 4.0, r.bottom);
                    list.icon_centered(icon_rect, icon, ICON, color);
                    list.icon_centered(chevron_rect, Icon::CHEVRON_DOWN, 11.0, color);
                }
            }
        }
    }

    if !lay.more_rect.is_empty() {
        let is_open = state.open_hit == Some(Hit::More);
        let color = if is_open {
            list.rounded_rect(lay.more_rect, 6.0, active_bg);
            p.accent_text()
        } else if state.hover == Some(Hit::More) {
            list.rounded_rect(lay.more_rect, 6.0, hover_bg);
            p.foreground
        } else {
            p.muted
        };
        list.icon_centered(lay.more_rect, Icon::MORE_HORIZONTAL, ICON, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawCmd;

    const WIDE_AREA: Rect = Rect {
        left: 100.0,
        top: 40.0,
        right: 1120.0,
        bottom: 81.0,
    };

    #[test]
    fn simple_mode_keeps_color_underline_and_alignment_accessible() {
        let simple = layout_mode(WIDE_AREA, 0, true);
        for required in [
            Hit::Insert,
            Hit::Undo,
            Hit::Redo,
            Hit::FormatPainter,
            Hit::HeadingPicker,
            Hit::Format(Format::Bold),
            Hit::Format(Format::Underline),
            Hit::ApplyColor(false),
            Hit::Color(false),
            Hit::ApplyColor(true),
            Hit::Color(true),
            Hit::AlignPicker,
            Hit::IndentPicker,
            Hit::Format(Format::Table),
            Hit::Format(Format::Link),
            Hit::Format(Format::HighlightBlock),
            Hit::Format(Format::Details),
        ] {
            assert!(
                simple.entries.iter().any(|(_, hit)| *hit == required),
                "missing {required:?}"
            );
        }
        let mut list = DrawList::new();
        paint(
            &mut list,
            WIDE_AREA,
            &simple,
            &State::default(),
            theme::tokens().palette(false),
        );
        assert!(list.finish().is_ok());
    }

    #[test]
    fn wide_layout_packs_eight_groups_with_short_dividers_on_single_row() {
        let lay = layout(WIDE_AREA, 0);
        assert_eq!(lay.height, HEIGHT);
        assert!(lay.more_rect.is_empty());
        assert!(lay.overflow_hits.is_empty());
        assert_eq!(lay.separators.len(), 7);
        for sep in &lay.separators {
            assert_eq!(sep.height(), 14.0, "short centered group divider");
        }
        let split = lay.color_split_rect(false).expect("text color split rect");
        assert_eq!(split.width(), 40.0);
        assert_eq!(split.height(), 28.0);
        assert_eq!(
            lay.hit(split.left + 6.0, split.top + 14.0),
            Some(Hit::ApplyColor(false))
        );
        assert_eq!(
            lay.hit(split.right - 4.0, split.top + 14.0),
            Some(Hit::Color(false))
        );
    }

    #[test]
    fn heading_picker_fits_label_without_truncation() {
        let lay = layout(WIDE_AREA, 0);
        assert!(lay.heading_rect.width() >= HEADING_MIN_WIDTH);
        let wide = layout(WIDE_AREA, 1);
        assert!(
            wide.heading_rect.width()
                >= 10.0 + text::measure("标题 1", TextStyle::Label) + 6.0 + 12.0 + 8.0
        );
        let r = lay.heading_rect;
        let (cx, cy) = ((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5);
        assert_eq!(lay.hit(cx, cy), Some(Hit::HeadingPicker));
        assert_eq!(lay.hit(WIDE_AREA.left + 2.0, cy), None);
    }

    #[test]
    fn state_reflects_heading_list_and_alignment_under_cursor() {
        let s = State::at("## 标题\n- 项", 2);
        assert_eq!(s.heading_level, 2);
        assert!(s.active.is_empty());
        let s = State::at("## 标题\n- 项", 10);
        assert_eq!(s.heading_level, 0);
        assert_eq!(s.active, vec![Format::BulletList]);
        let centered = State::at("<p style=\"text-align: center\">居中</p>", 10);
        assert_eq!(centered.align, Align::Center);
    }

    #[test]
    fn medium_areas_stay_single_row_and_progressively_overflow_to_more() {
        // Default 1200x800 editor toolbar width with sidebar + outline open (~723px)
        let default_editor = Rect::new(0.0, 0.0, 723.0, HEIGHT);
        let lay = layout(default_editor, 0);
        assert_eq!(lay.height, HEIGHT, "must never wrap onto two rows");
        assert!(!lay.more_rect.is_empty());
        assert!(lay.rect_of(Hit::Color(false)).is_some());
        assert!(lay.rect_of(Hit::AlignPicker).is_some());
        assert!(lay.overflow_hits.contains(&Hit::Format(Format::Table)));

        // Narrower 500px pane still stays single-row and packs core groups + More
        let medium = Rect::new(0.0, 0.0, 500.0, HEIGHT);
        let lay_med = layout(medium, 0);
        assert_eq!(lay_med.height, HEIGHT);
        assert!(!lay_med.more_rect.is_empty());
        assert!(lay_med
            .entries
            .iter()
            .all(|(r, _)| r.top == medium.top + PAD_Y && r.right <= medium.right - PAD_X));
    }

    #[test]
    fn compact_240_dip_layout_keeps_insert_heading_and_more_on_one_row() {
        let narrow = Rect::new(0.0, 0.0, 240.0, HEIGHT);
        let lay = layout_mode(narrow, 0, false);
        assert_eq!(lay.height, HEIGHT);
        assert_eq!(
            lay.entries.iter().map(|(_, hit)| *hit).collect::<Vec<_>>(),
            vec![Hit::Insert, Hit::HeadingPicker, Hit::More]
        );
        assert!(lay.entries.iter().all(|(rect, _)| {
            rect.top == narrow.top + PAD_Y
                && rect.bottom == narrow.top + PAD_Y + BUTTON
                && rect.left >= narrow.left
                && rect.right <= narrow.right
        }));
    }

    #[test]
    fn disabled_undo_redo_suppress_hover_background_and_tooltip_renders() {
        let lay = layout(WIDE_AREA, 0);
        let mut state = State {
            hover: Some(Hit::Undo),
            can_undo: false,
            can_redo: false,
            ..State::default()
        };
        assert!(!state.hit_enabled(Hit::Undo));
        let undo_rect = lay.rect_of(Hit::Undo).unwrap();
        let mut list = DrawList::new();
        let p = theme::tokens().palette(false);
        paint(&mut list, WIDE_AREA, &lay, &state, p);
        assert!(
            !list.cmds().iter().any(|cmd| matches!(
                cmd,
                DrawCmd::RoundedRect { rect, .. } if *rect == undo_rect
            )),
            "disabled Undo must not draw a hover pill"
        );

        state.can_undo = true;
        let mut enabled_list = DrawList::new();
        paint(&mut enabled_list, WIDE_AREA, &lay, &state, p);
        assert!(
            enabled_list.cmds().iter().any(|cmd| matches!(
                cmd,
                DrawCmd::RoundedRect { rect, .. } if *rect == undo_rect
            )),
            "enabled Undo draws hover pill"
        );

        let mut tip_list = DrawList::new();
        paint_tooltip(
            &mut tip_list,
            Rect::from_size(0.0, 0.0, 1200.0, 800.0),
            undo_rect,
            tooltip(Hit::Undo),
            p,
        );
        assert!(tip_list.finish().is_ok());
    }
}

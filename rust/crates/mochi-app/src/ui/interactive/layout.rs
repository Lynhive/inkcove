//! 互动页面排版：把页面节点排成一列原生组件。
//!
//! 页面样式不参与排版：块级元素自上而下堆叠，行内文字按宽度断行，
//! 含控件的行按流式排列。坐标以内容列左上角为原点，滚动由调用方处理。
use std::collections::{HashMap, HashSet};

use super::page::{collapse, CanvasSizing, CssLen, PageNode};
use crate::ui::draw::TextStyle;
use crate::ui::layout::Rect;
use crate::ui::text::{self, Emphasis, Run};

/// 内容列最大宽度。
pub const MAX_WIDTH: f32 = 880.0;
const GAP: f32 = 8.0;
const CONTROL_H: f32 = 32.0;
const CHIP_H: f32 = 26.0;
const RANGE_W: f32 = 168.0;
const CHECK: f32 = 18.0;
const LIST_INDENT: f32 = 22.0;
/// 带这些类名的徽标按强调色绘制（如栈顶、当前节点）。
const ACCENT_CLASSES: &[&str] = &[
    "active",
    "current",
    "top",
    "highlight",
    "selected",
    "visit",
    "visiting",
    "primary",
    "now",
    "focus",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Button,
    Range,
    Check,
    Radio,
    Select,
    Canvas,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Muted,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Run {
        rect: Rect,
        text: String,
        style: TextStyle,
        emphasis: Emphasis,
        tone: Tone,
    },
    Rule {
        rect: Rect,
    },
    Code {
        rect: Rect,
    },
    Quote {
        rect: Rect,
    },
    Button {
        rect: Rect,
        id: u32,
        label: String,
        disabled: bool,
    },
    Range {
        rect: Rect,
        id: u32,
        fraction: f32,
        disabled: bool,
    },
    Check {
        rect: Rect,
        id: u32,
        checked: bool,
        radio: bool,
        disabled: bool,
    },
    Select {
        rect: Rect,
        id: u32,
        label: String,
        disabled: bool,
    },
    Chip {
        rect: Rect,
        text: String,
        accent: bool,
    },
    Field {
        rect: Rect,
        text: String,
    },
    Meter {
        rect: Rect,
        fraction: f32,
    },
    Canvas {
        rect: Rect,
        id: u32,
        size: (f32, f32),
    },
    Placeholder {
        rect: Rect,
        label: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageLayout {
    pub width: f32,
    pub height: f32,
    pub items: Vec<Item>,
    /// 可交互区域；`disabled` 的控件不登记。
    pub hits: Vec<(Rect, u32, Control)>,
    /// 元素几何，供脚本的 `getBoundingClientRect` 使用。
    pub rects: Vec<(u32, [f32; 4])>,
}

pub fn layout(body: &PageNode, width: f32) -> PageLayout {
    layout_in_viewport(body, width, None, &HashMap::new(), &HashSet::new())
}

pub fn layout_in_viewport(
    body: &PageNode,
    width: f32,
    viewport_height: Option<f32>,
    canvas_sizing: &HashMap<u32, CanvasSizing>,
    flex_gap_containers: &HashSet<u32>,
) -> PageLayout {
    let mut l = Layouter {
        out: PageLayout {
            width,
            ..Default::default()
        },
        canvas_sizing,
        flex_gap_containers,
        flex_canvas_height: None,
        flex_canvas_count: 0,
        flex_canvas_sum: 0.0,
    };
    let height = l.children(body, 0.0, 0.0, width, Ctx::default());
    l.out.rects.push((body.i, [0.0, 0.0, width, height]));
    l.out.height = height;
    if l.flex_canvas_count > 0 {
        if let Some(vh) = viewport_height {
            let other_h = (height - l.flex_canvas_sum).max(0.0);
            let per_canvas = (vh - other_h).max(0.0) / l.flex_canvas_count as f32;
            let mut second = Layouter {
                out: PageLayout {
                    width,
                    ..Default::default()
                },
                canvas_sizing,
                flex_gap_containers,
                flex_canvas_height: Some(per_canvas),
                flex_canvas_count: 0,
                flex_canvas_sum: 0.0,
            };
            let second_h = second.children(body, 0.0, 0.0, width, Ctx::default());
            second.out.rects.push((body.i, [0.0, 0.0, width, second_h]));
            second.out.height = second_h;
            return second.out;
        }
    }
    l.out
}

#[derive(Debug, Clone, Copy)]
struct Ctx {
    style: TextStyle,
    tone: Tone,
    bold: bool,
}

impl Default for Ctx {
    fn default() -> Self {
        Ctx {
            style: TextStyle::Body,
            tone: Tone::Normal,
            bold: false,
        }
    }
}

pub(super) fn is_block(tag: &str) -> bool {
    matches!(
        tag,
        "html"
            | "body"
            | "div"
            | "section"
            | "main"
            | "article"
            | "header"
            | "footer"
            | "nav"
            | "aside"
            | "figure"
            | "figcaption"
            | "form"
            | "fieldset"
            | "legend"
            | "details"
            | "summary"
            | "ul"
            | "ol"
            | "li"
            | "p"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "pre"
            | "blockquote"
            | "table"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "hr"
            | "canvas"
            | "dl"
            | "dt"
            | "dd"
            | "address"
            | "center"
            | "menu"
            | "svg"
            | "img"
            | "video"
            | "audio"
            | "iframe"
            | "object"
            | "embed"
            | "picture"
            | "textarea"
            | "dialog"
            | "math"
    )
}

fn heading(tag: &str) -> Option<TextStyle> {
    Some(match tag {
        "h1" => TextStyle::Heading1,
        "h2" => TextStyle::Heading2,
        "h3" => TextStyle::Heading3,
        "h4" | "h5" | "h6" => TextStyle::Heading4,
        _ => return None,
    })
}

fn top_margin(tag: &str) -> f32 {
    match tag {
        "h1" | "h2" => 12.0,
        "h3" | "h4" | "h5" | "h6" => 8.0,
        "pre" | "table" | "canvas" | "blockquote" => 4.0,
        _ => 0.0,
    }
}

fn number(node: &PageNode, name: &str, fallback: f32) -> f32 {
    node.attr(name)
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(fallback)
}

struct Layouter<'a> {
    out: PageLayout,
    canvas_sizing: &'a HashMap<u32, CanvasSizing>,
    flex_gap_containers: &'a HashSet<u32>,
    flex_canvas_height: Option<f32>,
    flex_canvas_count: usize,
    flex_canvas_sum: f32,
}

enum Atom {
    Text(Run),
    Break,
    Widget(Widget),
}

struct Widget {
    id: u32,
    w: f32,
    h: f32,
    kind: WidgetKind,
}

enum WidgetKind {
    Button(String, bool),
    Range(f32, bool),
    Check(bool, bool, bool),
    Select(String, bool),
    Chip(String, bool),
    Field(String),
    Meter(f32),
    Placeholder(String),
}

impl Layouter<'_> {
    fn rect(&mut self, id: u32, x: f32, y: f32, w: f32, h: f32) {
        if id != 0 {
            self.out.rects.push((id, [x, y, w, h]));
        }
    }

    /// 排一个容器的子节点，返回占用高度。连续的行内节点合成一段。
    fn children(&mut self, node: &PageNode, x: f32, y: f32, width: f32, ctx: Ctx) -> f32 {
        let mut cursor = y;
        let mut started = false;
        let mut inline: Vec<&PageNode> = Vec::new();
        let flex_gap = self.flex_gap_containers.contains(&node.i);
        for child in node.c.iter().filter(|c| !c.hidden()) {
            if child.t.is_some() && is_block(child.tag()) {
                self.flush(
                    &mut inline,
                    x,
                    &mut cursor,
                    &mut started,
                    width,
                    ctx,
                    flex_gap,
                );
                let top = if started {
                    cursor + GAP + top_margin(child.tag())
                } else {
                    cursor
                };
                let h = self.block(child, x, top, width, ctx);
                if h > 0.0 {
                    cursor = top + h;
                    started = true;
                }
            } else {
                inline.push(child);
            }
        }
        self.flush(
            &mut inline,
            x,
            &mut cursor,
            &mut started,
            width,
            ctx,
            flex_gap,
        );
        cursor - y
    }

    #[allow(clippy::too_many_arguments)]
    fn flush(
        &mut self,
        inline: &mut Vec<&PageNode>,
        x: f32,
        cursor: &mut f32,
        started: &mut bool,
        width: f32,
        ctx: Ctx,
        flex_gap: bool,
    ) {
        if inline.is_empty() {
            return;
        }
        let top = if *started { *cursor + GAP } else { *cursor };
        let h = self.inline(inline, x, top, width, ctx, flex_gap);
        if h > 0.0 {
            *cursor = top + h;
            *started = true;
        }
        inline.clear();
    }

    fn block(&mut self, node: &PageNode, x: f32, y: f32, width: f32, ctx: Ctx) -> f32 {
        let tag = node.tag();
        let mut ctx = ctx;
        if let Some(style) = heading(tag) {
            ctx.style = style;
        }
        if matches!(tag, "figcaption" | "legend" | "summary") {
            ctx.tone = Tone::Muted;
        }
        if matches!(tag, "dt") {
            ctx.bold = true;
        }
        let h = match tag {
            "ul" | "ol" | "menu" => self.list(node, x, y, width, ctx),
            "pre" | "textarea" => self.pre(node, x, y, width),
            "blockquote" => {
                let h = self.children(node, x + 14.0, y, (width - 14.0).max(40.0), ctx);
                if h > 0.0 {
                    self.out.items.push(Item::Quote {
                        rect: Rect::new(x, y, x + 3.0, y + h),
                    });
                }
                h
            }
            "hr" => {
                self.out.items.push(Item::Rule {
                    rect: Rect::new(x, y + 4.0, x + width, y + 5.0),
                });
                9.0
            }
            "canvas" => self.canvas(node, x, y, width),
            "table" => self.table(node, x, y, width, ctx),
            "dd" => self.children(
                node,
                x + LIST_INDENT,
                y,
                (width - LIST_INDENT).max(40.0),
                ctx,
            ),
            "svg" | "img" | "video" | "audio" | "iframe" | "object" | "embed" | "picture"
            | "math" => {
                let label = match node.attr("alt").filter(|a| !a.trim().is_empty()) {
                    Some(alt) => format!("<{tag}> {}", collapse(alt)),
                    None => format!("<{tag}>"),
                };
                self.out.items.push(Item::Placeholder {
                    rect: Rect::new(x, y, x + width, y + 48.0),
                    label,
                });
                48.0
            }
            "dialog" if node.attr("open").is_none() => 0.0,
            _ => self.children(node, x, y, width, ctx),
        };
        // 画布自己登记了居中后的几何。
        if tag != "canvas" {
            self.rect(node.i, x, y, width, h);
        }
        h
    }

    fn list(&mut self, node: &PageNode, x: f32, y: f32, width: f32, ctx: Ctx) -> f32 {
        let ordered = node.tag() == "ol";
        let mut n = number(node, "start", 1.0) as i64;
        let mut cursor = y;
        let mut started = false;
        for item in node.c.iter().filter(|c| !c.hidden() && c.t.is_some()) {
            let top = if started { cursor + 4.0 } else { cursor };
            let content_x = x + LIST_INDENT;
            let h = if item.tag() == "li" {
                self.children(item, content_x, top, (width - LIST_INDENT).max(40.0), ctx)
            } else {
                self.block(item, content_x, top, (width - LIST_INDENT).max(40.0), ctx)
            };
            if h <= 0.0 {
                continue;
            }
            if item.tag() == "li" {
                let marker = if ordered {
                    format!("{n}.")
                } else {
                    "•".into()
                };
                self.out.items.push(Item::Run {
                    rect: Rect::new(x, top, content_x - 4.0, top + ctx.style.line_height()),
                    text: marker,
                    style: ctx.style,
                    emphasis: Emphasis::None,
                    tone: Tone::Muted,
                });
                self.rect(item.i, content_x, top, width - LIST_INDENT, h);
                n += 1;
            }
            cursor = top + h;
            started = true;
        }
        cursor - y
    }

    fn pre(&mut self, node: &PageNode, x: f32, y: f32, width: f32) -> f32 {
        fn raw(n: &PageNode, out: &mut String) {
            if let Some(t) = n.text() {
                out.push_str(t);
            }
            if !n.hidden() {
                n.c.iter().for_each(|c| raw(c, out));
            }
        }
        let mut source = String::new();
        if node.tag() == "textarea" {
            source = node.attr("value").map(str::to_owned).unwrap_or_default();
        }
        if source.is_empty() {
            raw(node, &mut source);
        }
        let source = source.replace("\r\n", "\n").replace('\t', "    ");
        let lines: Vec<&str> = source.trim_matches('\n').split('\n').collect();
        let lh = TextStyle::Mono.line_height();
        let h = lines.len() as f32 * lh + 24.0;
        self.out.items.push(Item::Code {
            rect: Rect::new(x, y, x + width, y + h),
        });
        for (i, line) in lines.iter().enumerate() {
            let top = y + 12.0 + i as f32 * lh;
            let text = text::ellipsize(line, TextStyle::Mono, (width - 24.0).max(0.0));
            self.out.items.push(Item::Run {
                rect: Rect::new(x + 12.0, top, x + width - 12.0, top + lh),
                text,
                style: TextStyle::Mono,
                emphasis: Emphasis::None,
                tone: Tone::Normal,
            });
        }
        h
    }

    fn canvas(&mut self, node: &PageNode, x: f32, y: f32, width: f32) -> f32 {
        let buf_w = number(node, "width", 300.0).clamp(1.0, 8192.0);
        let buf_h = number(node, "height", 150.0).clamp(1.0, 8192.0);
        let (display_w, display_h) = if let Some(sizing) = self.canvas_sizing.get(&node.i) {
            let dw = match sizing.css_width {
                Some(CssLen::Percent(p)) => (width * p).clamp(1.0, width.max(1.0)),
                Some(CssLen::Px(px)) => px.clamp(1.0, width.max(1.0)),
                None => match sizing.attr_width {
                    Some(aw) => aw.clamp(1.0, 8192.0).min(width.max(1.0)),
                    None => width.max(1.0),
                },
            };
            let dh = if sizing.wants_flex_height() {
                let min_h = sizing.css_min_height.unwrap_or(200.0);
                let max_h = sizing.css_max_height.unwrap_or(8192.0).max(min_h);
                let raw_h = self.flex_canvas_height.unwrap_or(min_h.max(240.0));
                self.flex_canvas_count += 1;
                let clamped = raw_h.clamp(min_h, max_h);
                self.flex_canvas_sum += clamped;
                clamped
            } else if let Some(ch) = sizing.css_height {
                let min_h = sizing.css_min_height.unwrap_or(1.0);
                let max_h = sizing.css_max_height.unwrap_or(8192.0).max(min_h);
                ch.clamp(min_h, max_h)
            } else {
                let aw = sizing.attr_width.unwrap_or(buf_w).max(1.0);
                let ah = sizing.attr_height.unwrap_or(buf_h).max(1.0);
                let min_h = sizing.css_min_height.unwrap_or(1.0);
                let max_h = sizing.css_max_height.unwrap_or(8192.0).max(min_h);
                (ah * dw / aw).clamp(min_h, max_h)
            };
            (dw, dh)
        } else {
            let dw = buf_w.min(width.max(1.0));
            let dh = buf_h * dw / buf_w;
            (dw, dh)
        };
        let left = x + (width - display_w) / 2.0;
        let rect = Rect::new(left, y, left + display_w, y + display_h);
        self.out.items.push(Item::Canvas {
            rect,
            id: node.i,
            size: (buf_w, buf_h),
        });
        self.out.hits.push((rect, node.i, Control::Canvas));
        self.rect(node.i, rect.left, rect.top, display_w, display_h);
        display_h
    }

    fn table(&mut self, node: &PageNode, x: f32, y: f32, width: f32, ctx: Ctx) -> f32 {
        let mut rows: Vec<&PageNode> = Vec::new();
        for child in node.c.iter().filter(|c| !c.hidden()) {
            match child.tag() {
                "tr" => rows.push(child),
                "thead" | "tbody" | "tfoot" => {
                    rows.extend(child.c.iter().filter(|r| r.tag() == "tr" && !r.hidden()))
                }
                _ => {}
            }
        }
        let cells = |row: &PageNode| -> usize {
            row.c
                .iter()
                .filter(|c| matches!(c.tag(), "td" | "th") && !c.hidden())
                .map(|c| number(c, "colspan", 1.0).max(1.0) as usize)
                .sum()
        };
        let columns = rows.iter().map(|r| cells(r)).max().unwrap_or(0);
        if columns == 0 {
            return 0.0;
        }
        let column_w = width / columns as f32;
        let mut cursor = y;
        for row in rows {
            let mut column = 0;
            let mut row_h: f32 = 0.0;
            for cell in row
                .c
                .iter()
                .filter(|c| matches!(c.tag(), "td" | "th") && !c.hidden())
            {
                let span = number(cell, "colspan", 1.0).max(1.0) as usize;
                let cx = x + column as f32 * column_w + 8.0;
                let cw = (column_w * span as f32 - 16.0).max(20.0);
                let mut cell_ctx = ctx;
                cell_ctx.bold = cell.tag() == "th";
                let h = self.children(cell, cx, cursor + 6.0, cw, cell_ctx);
                self.rect(cell.i, cx, cursor, cw, h + 12.0);
                row_h = row_h.max(h + 12.0);
                column += span;
            }
            let row_h = row_h.max(ctx.style.line_height() + 12.0);
            self.rect(row.i, x, cursor, width, row_h);
            cursor += row_h;
            self.out.items.push(Item::Rule {
                rect: Rect::new(x, cursor - 1.0, x + width, cursor),
            });
        }
        cursor - y
    }

    // ---------- 行内 ----------

    #[allow(clippy::too_many_arguments)]
    fn inline(
        &mut self,
        nodes: &[&PageNode],
        x: f32,
        y: f32,
        width: f32,
        ctx: Ctx,
        flex_gap: bool,
    ) -> f32 {
        let mut atoms: Vec<Atom> = Vec::new();
        let base = if ctx.bold {
            Emphasis::Bold
        } else {
            Emphasis::None
        };
        for node in nodes {
            if flex_gap {
                let mut child_atoms = Vec::new();
                self.collect(node, base, &mut child_atoms);
                let prev_needs_gap = matches!(
                    atoms.last(),
                    Some(Atom::Text(run)) if !run.text.is_empty() && !run.text.ends_with(' ')
                );
                let next_needs_gap = matches!(
                    child_atoms.first(),
                    Some(Atom::Text(run)) if !run.text.is_empty() && !run.text.starts_with(' ')
                );
                if prev_needs_gap && next_needs_gap {
                    atoms.push(Atom::Text(Run::plain("  ")));
                }
                atoms.extend(child_atoms);
            } else {
                self.collect(node, base, &mut atoms);
            }
        }
        if atoms.iter().any(|a| matches!(a, Atom::Widget(_))) {
            self.flow(atoms, x, y, width, ctx)
        } else {
            self.paragraph(atoms, x, y, width, ctx)
        }
    }

    fn collect(&mut self, node: &PageNode, emphasis: Emphasis, atoms: &mut Vec<Atom>) {
        if node.hidden() {
            return;
        }
        if let Some(t) = node.text() {
            let mut text = String::with_capacity(t.len());
            let mut space = false;
            for ch in t.chars() {
                if ch.is_whitespace() {
                    space = true;
                } else {
                    if space {
                        text.push(' ');
                        space = false;
                    }
                    text.push(ch);
                }
            }
            if space {
                text.push(' ');
            }
            atoms.push(Atom::Text(Run { text, emphasis }));
            return;
        }
        let tag = node.tag();
        let disabled = node.attr("disabled").is_some();
        let widget = |kind: WidgetKind, w: f32, h: f32| {
            Atom::Widget(Widget {
                id: node.i,
                w,
                h,
                kind,
            })
        };
        let atom = match tag {
            "br" => Some(Atom::Break),
            "b" | "strong" => {
                let next = if emphasis == Emphasis::Italic {
                    Emphasis::BoldItalic
                } else {
                    Emphasis::Bold
                };
                return self.collect_children(node, next, atoms);
            }
            "i" | "em" | "cite" | "var" => {
                let next = if emphasis == Emphasis::Bold {
                    Emphasis::BoldItalic
                } else {
                    Emphasis::Italic
                };
                return self.collect_children(node, next, atoms);
            }
            "code" | "kbd" | "samp" | "tt" => {
                return self.collect_children(node, Emphasis::Code, atoms)
            }
            "a" => return self.collect_children(node, Emphasis::Link, atoms),
            "button" => {
                let label = node.text_content();
                let label = if label.is_empty() {
                    "…".to_owned()
                } else {
                    label
                };
                let w = (text::measure(&label, TextStyle::Body) + 28.0).max(64.0);
                Some(widget(WidgetKind::Button(label, disabled), w, CONTROL_H))
            }
            "input" => {
                let kind = node.attr("type").unwrap_or("text").to_ascii_lowercase();
                let value = node.attr("value").unwrap_or("");
                match kind.as_str() {
                    "hidden" => None,
                    "range" => {
                        let min = number(node, "min", 0.0);
                        let max = number(node, "max", 100.0);
                        let v = value.trim().parse::<f32>().unwrap_or((min + max) / 2.0);
                        let fraction = if max > min {
                            ((v - min) / (max - min)).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        Some(widget(
                            WidgetKind::Range(fraction, disabled),
                            RANGE_W,
                            CONTROL_H,
                        ))
                    }
                    "checkbox" | "radio" => Some(widget(
                        WidgetKind::Check(
                            node.attr("checked").is_some(),
                            kind == "radio",
                            disabled,
                        ),
                        CHECK,
                        CHECK,
                    )),
                    "button" | "submit" | "reset" => {
                        let label = if value.is_empty() {
                            kind.clone()
                        } else {
                            value.to_owned()
                        };
                        let w = (text::measure(&label, TextStyle::Body) + 28.0).max(64.0);
                        Some(widget(WidgetKind::Button(label, disabled), w, CONTROL_H))
                    }
                    _ => {
                        let shown = if value.is_empty() {
                            node.attr("placeholder").unwrap_or("")
                        } else {
                            value
                        };
                        Some(widget(WidgetKind::Field(collapse(shown)), 120.0, CONTROL_H))
                    }
                }
            }
            "select" => {
                let label = node.attr("label").map(str::to_owned).unwrap_or_else(|| {
                    let options: Vec<&PageNode> =
                        node.c.iter().filter(|o| o.tag() == "option").collect();
                    options
                        .iter()
                        .find(|o| o.attr("selected").is_some())
                        .or(options.first())
                        .map(|o| o.text_content())
                        .unwrap_or_default()
                });
                let w = (text::measure(&label, TextStyle::Body) + 44.0).max(96.0);
                Some(widget(WidgetKind::Select(label, disabled), w, CONTROL_H))
            }
            "progress" | "meter" => {
                let max = number(node, "max", 1.0);
                let v = number(node, "value", 0.0);
                let fraction = if max > 0.0 {
                    (v / max).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                Some(widget(WidgetKind::Meter(fraction), RANGE_W, 8.0))
            }
            "img" | "svg" | "video" | "audio" | "iframe" | "textarea" => {
                let label = format!("<{tag}>");
                let w = text::measure(&label, TextStyle::Small) + 16.0;
                Some(widget(WidgetKind::Placeholder(label), w, CHIP_H))
            }
            "span" | "mark" | "small" if node.attr("class").is_some() => {
                let text = node.text_content();
                if text.is_empty()
                    || node
                        .c
                        .iter()
                        .any(|c| c.t.is_some() && c.tag() != "b" && c.tag() != "strong")
                {
                    return self.collect_children(node, emphasis, atoms);
                }
                let accent = node
                    .attr("class")
                    .is_some_and(|c| c.split_whitespace().any(|n| ACCENT_CLASSES.contains(&n)));
                let w = text::measure(&text, TextStyle::Small) + 16.0;
                Some(widget(WidgetKind::Chip(text, accent), w, CHIP_H))
            }
            _ => return self.collect_children(node, emphasis, atoms),
        };
        if let Some(atom) = atom {
            atoms.push(atom);
        }
    }

    fn collect_children(&mut self, node: &PageNode, emphasis: Emphasis, atoms: &mut Vec<Atom>) {
        for c in &node.c {
            self.collect(c, emphasis, atoms);
        }
    }

    fn paragraph(&mut self, atoms: Vec<Atom>, x: f32, y: f32, width: f32, ctx: Ctx) -> f32 {
        let lh = ctx.style.line_height();
        let mut cursor = y;
        let mut segments: Vec<Vec<Run>> = vec![Vec::new()];
        for atom in atoms {
            match atom {
                Atom::Text(run) => segments.last_mut().unwrap().push(run),
                Atom::Break => segments.push(Vec::new()),
                Atom::Widget(_) => {}
            }
        }
        let count = segments.len();
        for (index, runs) in segments.into_iter().enumerate() {
            let runs = trim_runs(runs);
            if runs.is_empty() {
                // `<br>` 之间的空段占一行；结尾的空段不占位。
                if index + 1 < count && cursor > y {
                    cursor += lh;
                }
                continue;
            }
            for line in text::wrap_runs(&runs, ctx.style, width.max(1.0)) {
                let mut lx = x;
                for run in line {
                    let w = text::run_width(&run, ctx.style);
                    if !run.text.is_empty() {
                        self.out.items.push(Item::Run {
                            rect: Rect::new(lx, cursor, lx + w, cursor + lh),
                            text: run.text,
                            style: ctx.style,
                            emphasis: run.emphasis,
                            tone: ctx.tone,
                        });
                    }
                    lx += w;
                }
                cursor += lh;
            }
        }
        cursor - y
    }

    fn flow(&mut self, atoms: Vec<Atom>, x: f32, y: f32, width: f32, ctx: Ctx) -> f32 {
        let lh = ctx.style.line_height();
        // 先把相邻文字合成一组，每组作为一个整体参与流式排列。
        enum Piece {
            Text(Vec<Vec<Run>>, f32, f32),
            Widget(Widget),
            Break,
        }
        let mut pieces = Vec::new();
        let mut pending: Vec<Run> = Vec::new();
        let flush = |pending: &mut Vec<Run>, pieces: &mut Vec<Piece>| {
            let runs = trim_runs(std::mem::take(pending));
            if runs.is_empty() {
                return;
            }
            let lines = text::wrap_runs(&runs, ctx.style, width.max(1.0));
            let w = lines
                .iter()
                .map(|l| text::measure_runs(l, ctx.style))
                .fold(0.0, f32::max)
                .min(width);
            let h = lines.len() as f32 * lh;
            pieces.push(Piece::Text(lines, w, h));
        };
        for atom in atoms {
            match atom {
                Atom::Text(run) => pending.push(run),
                Atom::Break => {
                    flush(&mut pending, &mut pieces);
                    pieces.push(Piece::Break);
                }
                Atom::Widget(w) => {
                    flush(&mut pending, &mut pieces);
                    pieces.push(Piece::Widget(w));
                }
            }
        }
        flush(&mut pending, &mut pieces);

        let mut row: Vec<(f32, Piece)> = Vec::new();
        let (mut cx, mut cy, mut row_h) = (0.0_f32, y, 0.0_f32);
        let end_row = |row: &mut Vec<(f32, Piece)>, cy: f32, row_h: f32, me: &mut Layouter| {
            for (px, piece) in row.drain(..) {
                match piece {
                    Piece::Text(lines, _, h) => {
                        let mut ty = cy + (row_h - h) / 2.0;
                        for line in lines {
                            let mut lx = x + px;
                            for run in line {
                                let w = text::run_width(&run, ctx.style);
                                if !run.text.is_empty() {
                                    me.out.items.push(Item::Run {
                                        rect: Rect::new(lx, ty, lx + w, ty + lh),
                                        text: run.text,
                                        style: ctx.style,
                                        emphasis: run.emphasis,
                                        tone: ctx.tone,
                                    });
                                }
                                lx += w;
                            }
                            ty += lh;
                        }
                    }
                    Piece::Widget(w) => {
                        let top = cy + (row_h - w.h) / 2.0;
                        me.widget(w, x + px, top);
                    }
                    Piece::Break => {}
                }
            }
        };
        for piece in pieces {
            let (w, h) = match &piece {
                Piece::Text(_, w, h) => (*w, *h),
                Piece::Widget(w) => (w.w.min(width), w.h),
                Piece::Break => {
                    if !row.is_empty() {
                        end_row(&mut row, cy, row_h, self);
                        cy += row_h + GAP;
                    }
                    cx = 0.0;
                    row_h = 0.0;
                    continue;
                }
            };
            if cx > 0.0 && cx + w > width {
                end_row(&mut row, cy, row_h, self);
                cy += row_h + GAP;
                cx = 0.0;
                row_h = 0.0;
            }
            row.push((cx, piece));
            cx += w + GAP;
            row_h = row_h.max(h);
        }
        if !row.is_empty() {
            end_row(&mut row, cy, row_h, self);
            cy += row_h;
        } else if cy > y {
            cy -= GAP;
        }
        cy - y
    }

    fn widget(&mut self, w: Widget, x: f32, y: f32) {
        let rect = Rect::new(x, y, x + w.w, y + w.h);
        self.rect(w.id, x, y, w.w, w.h);
        let control = match &w.kind {
            WidgetKind::Button(_, false) => Some(Control::Button),
            WidgetKind::Range(_, false) => Some(Control::Range),
            WidgetKind::Check(_, radio, false) => Some(if *radio {
                Control::Radio
            } else {
                Control::Check
            }),
            WidgetKind::Select(_, false) => Some(Control::Select),
            _ => None,
        };
        if let Some(control) = control {
            // 复选框热区扩到 28×28。
            let hit = if matches!(control, Control::Check | Control::Radio) {
                Rect::new(x - 5.0, y - 5.0, x + w.w + 5.0, y + w.h + 5.0)
            } else {
                rect
            };
            self.out.hits.push((hit, w.id, control));
        }
        self.out.items.push(match w.kind {
            WidgetKind::Button(label, disabled) => Item::Button {
                rect,
                id: w.id,
                label,
                disabled,
            },
            WidgetKind::Range(fraction, disabled) => Item::Range {
                rect,
                id: w.id,
                fraction,
                disabled,
            },
            WidgetKind::Check(checked, radio, disabled) => Item::Check {
                rect,
                id: w.id,
                checked,
                radio,
                disabled,
            },
            WidgetKind::Select(label, disabled) => Item::Select {
                rect,
                id: w.id,
                label,
                disabled,
            },
            WidgetKind::Chip(text, accent) => Item::Chip { rect, text, accent },
            WidgetKind::Field(text) => Item::Field { rect, text },
            WidgetKind::Meter(fraction) => Item::Meter { rect, fraction },
            WidgetKind::Placeholder(label) => Item::Placeholder { rect, label },
        });
    }
}

/// 去掉段首段尾空白，合并相邻同样式的文字。
fn trim_runs(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.emphasis == run.emphasis => {
                if last.text.ends_with(' ') && run.text.starts_with(' ') {
                    last.text.push_str(&run.text[1..]);
                } else {
                    last.text.push_str(&run.text);
                }
            }
            Some(last) if last.text.ends_with(' ') && run.text.starts_with(' ') => {
                out.push(Run {
                    text: run.text[1..].to_owned(),
                    emphasis: run.emphasis,
                });
            }
            _ => out.push(run),
        }
    }
    if let Some(first) = out.first_mut() {
        first.text = first.text.trim_start().to_owned();
    }
    if let Some(last) = out.last_mut() {
        last.text = last.text.trim_end().to_owned();
    }
    out.retain(|r| !r.text.is_empty());
    out
}

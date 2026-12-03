//! 绘制插件提交的声明式视图树（`mochi.ui.registerView`）。
//!
//! 插件只提供 JSON 数据；布局、字体、颜色与命中区域都由宿主按墨池主题决定。
//! 忽略未知节点类型，截断过长文本，并限制视图树的嵌套深度。
//!
//! 控件（输入框、勾选框、开关、下拉选择、标签页、表格排序、树展开）的值保存在宿主持有的
//! 视图状态里（按控件 `name`）。界面直接读写状态并立即重绘，不必等插件重新渲染；
//! 带 `id` 的控件在值变化时额外向插件发送同名动作。
use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::text::{self, Emphasis};
use super::theme::Palette;
use super::widgets::{FieldLook, TextField};
use crate::ui::interaction::hit_region;
use serde_json::{Map, Value};
use std::collections::HashMap;

const MAX_DEPTH: usize = 12;
const MAX_NODES: usize = 2000;
const MAX_ROWS: usize = 1000;
const GAP: f32 = 8.0;
const CONTROL_HEIGHT: f32 = 32.0;

/// 命中的含义。界面据此直接修改视图状态或向插件发送动作。
#[derive(Debug, Clone, PartialEq)]
pub enum HitKind {
    /// 按钮、列表项、表格行、树节点：向插件发送 `action`。
    Action,
    /// 文本输入框：聚焦并定位光标。
    Field { name: String, multiline: bool },
    /// 勾选框、开关、标签页、树展开、表格排序：把状态 `name` 设为命中的 `value`。
    SetState { name: String },
    /// 下拉选择：弹出选项菜单 `(值, 标签)`。
    Select {
        name: String,
        options: Vec<(Value, String)>,
    },
    /// 表单提交：收集表单内具名控件的值。
    Submit { names: Vec<String> },
}

/// 视图中可交互的元素。`action` 为空表示控件没有 `id`，只改状态、不通知插件。
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub rect: Rect,
    pub action: String,
    pub value: Value,
    pub kind: HitKind,
}

/// 绘制结果：命中区域、内容总高度（用于滚动）与输入框顺序（用于 Tab 切换）。
#[derive(Debug, Clone, Default)]
pub struct Painted {
    pub hits: Vec<Hit>,
    pub height: f32,
    /// `(name, 输入框区域, 回车动作, 所在表单的控件名)`，按绘制顺序。
    pub fields: Vec<PaintedField>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaintedField {
    pub name: String,
    pub rect: Rect,
    pub multiline: bool,
    /// 回车时发送的动作（输入框的 `id`）；为空且在表单内时提交表单。
    pub submit_action: String,
    pub form: Option<(String, Vec<String>)>,
}

/// 视图里的一个输入框：编辑状态（光标、选区）与它最后一次和视图状态同步的值。
pub struct ViewField {
    pub field: TextField,
    /// 状态里的值与它不同，说明插件（`setState`）改了值：即使输入框有焦点也跟随。
    pub synced: String,
}

/// 绘制所需的交互状态。
pub struct Interaction<'a> {
    pub state: &'a Map<String, Value>,
    /// 按控件 `name` 保存的输入框（光标、选区、输入法状态跨帧保留）。
    pub fields: &'a mut HashMap<String, ViewField>,
    pub focused: Option<&'a str>,
}

struct Ctx<'a, 'b> {
    list: &'a mut DrawList,
    p: &'a Palette,
    ui: &'a mut Interaction<'b>,
    hits: Vec<Hit>,
    fields: Vec<PaintedField>,
    nodes: usize,
    clip: Rect,
    /// 当前所在表单 `(表单 id, 已登记的控件名)`。
    forms: Vec<(String, Vec<String>)>,
    /// 测量模式：不登记命中与输入框。
    probe: bool,
}

fn str_field<'a>(node: &'a Value, key: &str) -> &'a str {
    node.get(key).and_then(Value::as_str).unwrap_or("")
}

fn bool_field(node: &Value, key: &str) -> bool {
    node.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn clamp_text(text: &str, max: usize) -> String {
    mochi_core::text_util::truncate_chars(text, max).to_owned()
}

fn line_height(style: TextStyle) -> f32 {
    match style {
        TextStyle::Large => 28.0,
        TextStyle::Body16 => 24.0,
        TextStyle::Caption | TextStyle::Mono => 18.0,
        _ => 22.0,
    }
}

fn text_style(style: &str) -> (TextStyle, Emphasis) {
    match style {
        "title" => (TextStyle::Large, Emphasis::Bold),
        "heading" => (TextStyle::Body16, Emphasis::Bold),
        "caption" => (TextStyle::Caption, Emphasis::None),
        "code" => (TextStyle::Mono, Emphasis::None),
        _ => (TextStyle::Body, Emphasis::None),
    }
}

fn tone(p: &Palette, tone: &str) -> u32 {
    match tone {
        "muted" => p.muted,
        "accent" | "success" => p.accent,
        "warning" => p.warning,
        "danger" => p.danger,
        _ => p.foreground,
    }
}

fn wrapped_height(text: &str, style: TextStyle, width: f32) -> f32 {
    let lines = text::wrap_source(text, style, width.max(20.0)).len().max(1);
    lines as f32 * line_height(style)
}

/// 值的显示文字。
fn display(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// 选项列表：字符串或 `{ value, label }`。
fn options(node: &Value) -> Vec<(Value, String)> {
    node.get("options")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .take(200)
                .map(|item| match item {
                    Value::Object(map) => {
                        let value = map.get("value").cloned().unwrap_or(Value::Null);
                        let label = map
                            .get("label")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .unwrap_or_else(|| display(&value));
                        (value, clamp_text(&label, 120))
                    }
                    other => (other.clone(), clamp_text(&display(other), 120)),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 控件当前值：视图状态优先，其次节点上的初始值。
fn control_value(ctx: &Ctx, node: &Value, initial_key: &str) -> Value {
    let name = str_field(node, "name");
    if !name.is_empty() {
        if let Some(value) = ctx.ui.state.get(name) {
            return value.clone();
        }
    }
    node.get(initial_key).cloned().unwrap_or(Value::Null)
}

/// 在 `area` 内从 `scroll` 偏移处绘制视图树。
pub fn paint(
    list: &mut DrawList,
    area: Rect,
    tree: &Value,
    scroll: f32,
    p: &Palette,
    ui: &mut Interaction,
) -> Painted {
    list.push_clip(area);
    let mut ctx = Ctx {
        list,
        p,
        ui,
        hits: Vec::new(),
        fields: Vec::new(),
        nodes: 0,
        clip: area,
        forms: Vec::new(),
        probe: false,
    };
    let top = area.top - scroll;
    let bottom = node(&mut ctx, tree, area.left, area.right, top, 0);
    ctx.list.pop_clip();
    Painted {
        hits: ctx.hits,
        height: (bottom - top).max(0.0),
        fields: ctx.fields,
    }
}

impl Ctx<'_, '_> {
    fn visible(&self, top: f32, bottom: f32) -> bool {
        !self.probe && bottom >= self.clip.top && top <= self.clip.bottom
    }

    fn hit(&mut self, rect: Rect, action: &str, value: Value, kind: HitKind) {
        if self.probe {
            return;
        }
        // 只登记可见部分，避免滚出视图的元素被点到。
        let visible = Rect::new(
            rect.left,
            rect.top.max(self.clip.top),
            rect.right,
            rect.bottom.min(self.clip.bottom),
        );
        if visible.bottom <= visible.top {
            return;
        }
        self.hits.push(Hit {
            rect: visible,
            action: action.to_owned(),
            value,
            kind,
        });
    }

    /// 登记具名控件到外层表单。
    fn register_name(&mut self, name: &str) {
        if name.is_empty() {
            return;
        }
        for (_, names) in &mut self.forms {
            if !names.iter().any(|n| n == name) {
                names.push(name.to_owned());
            }
        }
    }

    fn label_above(&mut self, node: &Value, left: f32, right: f32, y: f32) -> f32 {
        let label = clamp_text(str_field(node, "label"), 120);
        if label.is_empty() {
            return y;
        }
        if self.visible(y, y + 18.0) {
            self.list.text(
                Rect::new(left, y, right, y + 18.0),
                label,
                TextStyle::Caption,
                self.p.muted,
            );
        }
        y + 22.0
    }
}

/// 返回节点底边的 y 坐标。
fn node(ctx: &mut Ctx, node: &Value, left: f32, right: f32, y: f32, depth: usize) -> f32 {
    ctx.nodes += 1;
    if depth > MAX_DEPTH || ctx.nodes > MAX_NODES || right - left < 8.0 {
        return y;
    }
    let width = right - left;
    let disabled = bool_field(node, "disabled");
    match str_field(node, "type") {
        "column" | "section" | "form" => container(ctx, node, left, right, y, depth),
        "row" => {
            let children = children(node);
            let mut x = left;
            let mut row_top = y;
            let mut row_bottom = y;
            for child in children {
                let desired = intrinsic_width(child).min(width);
                if x > left && x + desired > right {
                    row_top = row_bottom + GAP;
                    x = left;
                }
                let bottom =
                    self::node(ctx, child, x, (x + desired).min(right), row_top, depth + 1);
                row_bottom = row_bottom.max(bottom);
                x += desired + GAP;
            }
            row_bottom
        }
        "text" => {
            let raw = clamp_text(str_field(node, "text"), 4000);
            let (style, emphasis) = text_style(str_field(node, "style"));
            let h = wrapped_height(&raw, style, width);
            if ctx.visible(y, y + h) {
                let color = tone(ctx.p, str_field(node, "tone"));
                if emphasis == Emphasis::Bold && h <= line_height(style) + 0.5 {
                    ctx.list.text_run(
                        Rect::new(left, y, right, y + h),
                        raw,
                        style,
                        color,
                        Align::Leading,
                        emphasis,
                    );
                } else {
                    ctx.list
                        .text(Rect::new(left, y, right, y + h), raw, style, color);
                }
            }
            y + h
        }
        "badge" => {
            let label = clamp_text(str_field(node, "text"), 40);
            let w = (text::measure(&label, TextStyle::Caption) + 16.0).min(width);
            let rect = Rect::new(left, y + 4.0, left + w, y + 24.0);
            if ctx.visible(rect.top, rect.bottom) {
                let color = tone(ctx.p, str_field(node, "tone"));
                ctx.list.rounded_rect(rect, 10.0, ctx.p.surface_elevated);
                ctx.list
                    .text_aligned(rect, label, TextStyle::Caption, color, Align::Center);
            }
            y + 28.0
        }
        "button" => {
            let label = clamp_text(str_field(node, "label"), 80);
            let w = (text::measure(&label, TextStyle::Label) + 28.0).min(width);
            let rect = Rect::new(left, y, left + w, y + CONTROL_HEIGHT);
            if ctx.visible(rect.top, rect.bottom) {
                let (bg, fg) = match str_field(node, "variant") {
                    "primary" => (ctx.p.accent, ctx.p.accent_foreground),
                    "danger" => (ctx.p.danger, ctx.p.accent_foreground),
                    _ => (ctx.p.button_background(false), ctx.p.foreground),
                };
                ctx.list.rounded_rect(rect, 6.0, bg);
                ctx.list.text_aligned(
                    rect,
                    text::ellipsize(&label, TextStyle::Label, w - 16.0),
                    TextStyle::Label,
                    if disabled { ctx.p.muted } else { fg },
                    Align::Center,
                );
            }
            let action = str_field(node, "id");
            if !action.is_empty() && !disabled {
                let value = node.get("value").cloned().unwrap_or(Value::Null);
                ctx.hit(rect, action, value, HitKind::Action);
            }
            rect.bottom
        }
        "input" => {
            let name = clamp_text(str_field(node, "name"), 64);
            let multiline = bool_field(node, "multiline");
            let y = ctx.label_above(node, left, right, y);
            let rows = node
                .get("rows")
                .and_then(Value::as_u64)
                .unwrap_or(4)
                .clamp(2, 20) as f32;
            let h = if multiline {
                rows * 22.0 + 16.0
            } else {
                CONTROL_HEIGHT
            };
            let rect = Rect::new(left, y, right, y + h);
            ctx.register_name(&name);
            if name.is_empty() || ctx.probe {
                return rect.bottom;
            }
            let value = display(&control_value(ctx, node, "value"));
            let focused = ctx.ui.focused == Some(name.as_str()) && !disabled;
            let placeholder = clamp_text(str_field(node, "placeholder"), 200);
            let slot = ctx.ui.fields.entry(name.clone()).or_insert_with(|| {
                let field = TextField::new(placeholder.clone()).with_text(&value);
                ViewField {
                    field: if multiline { field.multiline() } else { field },
                    synced: value.clone(),
                }
            });
            slot.field.placeholder = placeholder;
            // 插件通过 setState 改了值（或未聚焦时状态与显示不一致）：输入框跟随状态。
            if slot.synced != value || (!focused && slot.field.text() != value) {
                slot.field.set_text(&value);
                slot.synced = value.clone();
            }
            let visible = ctx.visible(rect.top, rect.bottom);
            let field = &mut ctx.ui.fields.get_mut(&name).expect("inserted above").field;
            if visible {
                if multiline {
                    field.paint_multiline(ctx.list, rect, focused, ctx.p);
                } else {
                    field.paint(ctx.list, rect, focused, ctx.p, FieldLook::dialog(ctx.p));
                }
            }
            if !disabled {
                let action = str_field(node, "id").to_owned();
                ctx.hit(
                    rect,
                    &action,
                    Value::Null,
                    HitKind::Field {
                        name: name.clone(),
                        multiline,
                    },
                );
                ctx.fields.push(PaintedField {
                    name,
                    rect,
                    multiline,
                    submit_action: action,
                    form: ctx.forms.last().cloned(),
                });
            }
            rect.bottom
        }
        "checkbox" | "toggle" => {
            let name = str_field(node, "name").to_owned();
            ctx.register_name(&name);
            let checked = match control_value(ctx, node, "checked") {
                Value::Bool(b) => b,
                _ => false,
            };
            let label = clamp_text(str_field(node, "label"), 200);
            let rect = Rect::new(left, y, right, y + 28.0);
            if ctx.visible(rect.top, rect.bottom) {
                let p = ctx.p;
                let control_w = if str_field(node, "type") == "toggle" {
                    let start = ctx.list.len();
                    let track = Rect::new(left, y + 6.0, left + 30.0, y + 22.0);
                    ctx.list.rounded_rect(
                        track,
                        8.0,
                        if checked { p.accent } else { p.border_strong() },
                    );
                    let knob_left = if checked { left + 16.0 } else { left + 2.0 };
                    ctx.list.rounded_rect(
                        Rect::new(knob_left, y + 8.0, knob_left + 12.0, y + 20.0),
                        6.0,
                        if checked {
                            crate::ui::surfaces::on_accent_color(p)
                        } else {
                            p.background
                        },
                    );
                    if disabled {
                        ctx.list.fade_since(start, track, 0.45);
                    }
                    30.0
                } else {
                    let bx = Rect::new(left, y + 6.0, left + 16.0, y + 22.0);
                    if checked {
                        ctx.list.rounded_rect(bx, 4.0, p.accent);
                        ctx.list
                            .icon_centered(bx, Icon::CHECK, 12.0, p.accent_foreground);
                    } else {
                        ctx.list.rounded_border(bx, 4.0, p.border_strong());
                    }
                    16.0
                };
                ctx.list.text(
                    Rect::new(left + control_w + 8.0, y + 4.0, right, y + 24.0),
                    text::ellipsize(&label, TextStyle::Label, width - control_w - 8.0),
                    TextStyle::Label,
                    if disabled { p.muted } else { p.foreground },
                );
            }
            if !name.is_empty() && !disabled {
                let action = str_field(node, "id").to_owned();
                ctx.hit(
                    rect,
                    &action,
                    Value::Bool(!checked),
                    HitKind::SetState { name },
                );
            }
            rect.bottom
        }
        "select" => {
            let name = str_field(node, "name").to_owned();
            ctx.register_name(&name);
            let y = ctx.label_above(node, left, right, y);
            let options = options(node);
            let current = control_value(ctx, node, "value");
            let shown = options
                .iter()
                .find(|(value, _)| *value == current)
                .map(|(_, label)| label.clone())
                .unwrap_or_else(|| clamp_text(str_field(node, "placeholder"), 120));
            let rect = Rect::new(left, y, right, y + CONTROL_HEIGHT);
            if ctx.visible(rect.top, rect.bottom) {
                let p = ctx.p;
                ctx.list.rounded_rect(rect, 6.0, p.background);
                ctx.list.rounded_border(rect, 6.0, p.border_strong());
                ctx.list.text(
                    Rect::new(left + 12.0, y + 6.0, right - 32.0, y + 26.0),
                    text::ellipsize(&shown, TextStyle::Label, width - 44.0),
                    TextStyle::Label,
                    if options.iter().any(|(v, _)| *v == current) && !disabled {
                        p.foreground
                    } else {
                        p.muted
                    },
                );
                ctx.list.icon_centered(
                    Rect::new(right - 30.0, y, right - 6.0, y + CONTROL_HEIGHT),
                    Icon::CHEVRON_DOWN,
                    14.0,
                    p.muted,
                );
            }
            if !name.is_empty() && !disabled && !options.is_empty() {
                let action = str_field(node, "id").to_owned();
                ctx.hit(rect, &action, current, HitKind::Select { name, options });
            }
            rect.bottom
        }
        "tabs" => tabs(ctx, node, left, right, y, depth),
        "table" => table(ctx, node, left, right, y),
        "tree" => tree(ctx, node, left, right, y),
        "list" => {
            let mut y = y;
            let items = node
                .get("items")
                .and_then(Value::as_array)
                .map(|a| a.as_slice())
                .unwrap_or(&[]);
            for item in items.iter().take(500) {
                let label = clamp_text(str_field(item, "label"), 300);
                let description = clamp_text(str_field(item, "description"), 600);
                let badge = clamp_text(str_field(item, "badge"), 30);
                let h = if description.is_empty() { 34.0 } else { 52.0 };
                let rect = Rect::new(left, y, right, y + h);
                if ctx.visible(rect.top, rect.bottom) {
                    let id = str_field(item, "id");
                    if !id.is_empty() {
                        ctx.list.rounded_rect(rect, 6.0, ctx.p.surface_muted);
                    }
                    let mut text_right = right - 10.0;
                    if !badge.is_empty() {
                        let bw = text::measure(&badge, TextStyle::Caption) + 14.0;
                        let br = Rect::new(text_right - bw, y + 8.0, text_right, y + 26.0);
                        ctx.list.rounded_rect(br, 9.0, ctx.p.surface_elevated);
                        ctx.list.text_aligned(
                            br,
                            badge,
                            TextStyle::Caption,
                            ctx.p.muted,
                            Align::Center,
                        );
                        text_right = br.left - 8.0;
                    }
                    ctx.list.text_run(
                        Rect::new(left + 10.0, y + 7.0, text_right, y + 27.0),
                        text::ellipsize(
                            &label,
                            TextStyle::Label,
                            (text_right - left - 10.0).max(0.0),
                        ),
                        TextStyle::Label,
                        ctx.p.foreground,
                        Align::Leading,
                        Emphasis::None,
                    );
                    if !description.is_empty() {
                        ctx.list.text(
                            Rect::new(left + 10.0, y + 28.0, text_right, y + 46.0),
                            text::ellipsize(
                                &description,
                                TextStyle::Caption,
                                (text_right - left - 10.0).max(0.0),
                            ),
                            TextStyle::Caption,
                            ctx.p.muted,
                        );
                    }
                }
                let id = str_field(item, "id");
                if !id.is_empty() && !bool_field(item, "disabled") {
                    let value = item.get("value").cloned().unwrap_or(Value::Null);
                    ctx.hit(rect, id, value, HitKind::Action);
                }
                y += h + 4.0;
            }
            y
        }
        "keyValue" => {
            let mut y = y;
            let items = node
                .get("items")
                .and_then(Value::as_array)
                .map(|a| a.as_slice())
                .unwrap_or(&[]);
            let key_w = (width * 0.4).min(160.0);
            for item in items.iter().take(200) {
                let h = 22.0;
                if ctx.visible(y, y + h) {
                    ctx.list.text(
                        Rect::new(left, y, left + key_w, y + h),
                        text::ellipsize(
                            &clamp_text(str_field(item, "key"), 80),
                            TextStyle::Caption,
                            key_w - 8.0,
                        ),
                        TextStyle::Caption,
                        ctx.p.muted,
                    );
                    ctx.list.text(
                        Rect::new(left + key_w, y, right, y + h),
                        text::ellipsize(
                            &clamp_text(str_field(item, "value"), 300),
                            TextStyle::Body,
                            width - key_w,
                        ),
                        TextStyle::Body,
                        ctx.p.foreground,
                    );
                }
                y += h;
            }
            y
        }
        "progress" => {
            let value = node
                .get("value")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .clamp(0.0, 1.0) as f32;
            let label = clamp_text(str_field(node, "label"), 120);
            let mut y = y;
            if !label.is_empty() {
                if ctx.visible(y, y + 18.0) {
                    ctx.list.text(
                        Rect::new(left, y, right, y + 18.0),
                        label,
                        TextStyle::Caption,
                        ctx.p.muted,
                    );
                }
                y += 20.0;
            }
            if ctx.visible(y, y + 6.0) {
                ctx.list
                    .rounded_rect(Rect::new(left, y, right, y + 6.0), 3.0, ctx.p.surface_muted);
                if value > 0.0 {
                    ctx.list.rounded_rect(
                        Rect::new(left, y, left + width * value, y + 6.0),
                        3.0,
                        ctx.p.accent,
                    );
                }
            }
            y + 6.0
        }
        "divider" => {
            if ctx.visible(y, y + 9.0) {
                ctx.list.hline(left, right, y + 4.0, ctx.p.border);
            }
            y + 9.0
        }
        _ => y,
    }
}

/// column / section / form。
fn container(ctx: &mut Ctx, node: &Value, left: f32, right: f32, y: f32, depth: usize) -> f32 {
    let kind = str_field(node, "type");
    let boxed = kind == "section";
    let form = kind == "form";
    let title = clamp_text(str_field(node, "title"), 200);
    let (inner_left, inner_right) = if boxed {
        (left + 12.0, right - 12.0)
    } else {
        (left, right)
    };
    let start = y;
    let mut y = y;
    if boxed {
        y += 10.0;
        // section 的背景需要先知道高度：先离屏测量一次。
        let mut probe_list = DrawList::default();
        let mut probe_fields = HashMap::new();
        let mut probe_ui = Interaction {
            state: ctx.ui.state,
            fields: &mut probe_fields,
            focused: None,
        };
        let mut probe = Ctx {
            list: &mut probe_list,
            p: ctx.p,
            ui: &mut probe_ui,
            hits: Vec::new(),
            fields: Vec::new(),
            nodes: ctx.nodes,
            clip: ctx.clip,
            forms: Vec::new(),
            probe: true,
        };
        let bottom =
            container_body(&mut probe, node, &title, inner_left, inner_right, y, depth) + 10.0;
        if ctx.visible(start, bottom) {
            ctx.list
                .rounded_rect(Rect::new(left, start, right, bottom), 8.0, ctx.p.surface);
        }
    }
    if form {
        ctx.forms
            .push((clamp_text(str_field(node, "id"), 64), Vec::new()));
    }
    let first_field = ctx.fields.len();
    y = container_body(ctx, node, &title, inner_left, inner_right, y, depth);
    if form {
        let (id, names) = ctx.forms.pop().unwrap_or_default();
        // 输入框绘制时表单还没登记完后面的控件：回填完整的控件名，回车提交时才不会漏值。
        for field in &mut ctx.fields[first_field..] {
            if field.form.as_ref().is_some_and(|(form, _)| *form == id) {
                field.form = Some((id.clone(), names.clone()));
            }
        }
        let label = clamp_text(
            node.get("submitLabel")
                .and_then(Value::as_str)
                .unwrap_or("提交"),
            40,
        );
        y += GAP;
        let w = (text::measure(&label, TextStyle::Label) + 28.0).min(inner_right - inner_left);
        let rect = Rect::new(inner_left, y, inner_left + w, y + CONTROL_HEIGHT);
        let disabled = bool_field(node, "disabled");
        if ctx.visible(rect.top, rect.bottom) {
            ctx.list.rounded_rect(rect, 6.0, ctx.p.accent);
            ctx.list.text_aligned(
                rect,
                label,
                TextStyle::Label,
                if disabled {
                    ctx.p.muted
                } else {
                    ctx.p.accent_foreground
                },
                Align::Center,
            );
        }
        if !id.is_empty() && !disabled {
            let outer = names.clone();
            ctx.hit(rect, &id, Value::Null, HitKind::Submit { names });
            // 外层表单也收集内层表单的控件。
            for name in outer {
                ctx.register_name(&name);
            }
        }
        y = rect.bottom;
    }
    if boxed {
        y += 10.0;
    }
    y
}

fn container_body(
    ctx: &mut Ctx,
    node: &Value,
    title: &str,
    left: f32,
    right: f32,
    y: f32,
    depth: usize,
) -> f32 {
    let mut y = y;
    if !title.is_empty() {
        let h = line_height(TextStyle::Label);
        if ctx.visible(y, y + h) {
            ctx.list.text_run(
                Rect::new(left, y, right, y + h),
                title.to_owned(),
                TextStyle::Label,
                ctx.p.foreground,
                Align::Leading,
                Emphasis::Bold,
            );
        }
        y += h + 4.0;
    }
    for (i, child) in children(node).iter().enumerate() {
        if i > 0 {
            y += GAP;
        }
        y = self::node(ctx, child, left, right, y, depth + 1);
    }
    y
}

fn tabs(ctx: &mut Ctx, node: &Value, left: f32, right: f32, y: f32, depth: usize) -> f32 {
    let name = str_field(node, "name").to_owned();
    let tabs: Vec<&Value> = node
        .get("tabs")
        .and_then(Value::as_array)
        .map(|t| t.iter().take(20).collect())
        .unwrap_or_default();
    if tabs.is_empty() {
        return y;
    }
    let selected = ctx
        .ui
        .state
        .get(&name)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|id| tabs.iter().any(|t| str_field(t, "id") == id))
        .unwrap_or_else(|| str_field(tabs[0], "id").to_owned());
    let action = str_field(node, "id").to_owned();
    let mut x = left;
    let header = Rect::new(left, y, right, y + 34.0);
    for tab in &tabs {
        let id = str_field(tab, "id");
        let label = clamp_text(str_field(tab, "label"), 60);
        let w = (text::measure(&label, TextStyle::Label) + 24.0).min(right - x);
        if w < 24.0 {
            break;
        }
        let rect = Rect::new(x, y, x + w, y + 32.0);
        let active = id == selected;
        if ctx.visible(rect.top, rect.bottom) {
            ctx.list.text_aligned(
                rect,
                text::ellipsize(&label, TextStyle::Label, w - 12.0),
                TextStyle::Label,
                if active {
                    ctx.p.foreground
                } else {
                    ctx.p.muted
                },
                Align::Center,
            );
            if active {
                ctx.list.rect(
                    Rect::new(rect.left + 6.0, y + 31.0, rect.right - 6.0, y + 33.0),
                    ctx.p.accent,
                );
            }
        }
        if !name.is_empty() && !active {
            ctx.hit(
                rect,
                &action,
                Value::String(id.to_owned()),
                HitKind::SetState { name: name.clone() },
            );
        }
        x += w + 4.0;
    }
    if ctx.visible(header.top, header.bottom) {
        ctx.list.hline(left, right, y + 33.5, ctx.p.border);
    }
    let mut y = header.bottom + GAP;
    if let Some(tab) = tabs.iter().find(|t| str_field(t, "id") == selected) {
        for (i, child) in children(tab).iter().enumerate() {
            if i > 0 {
                y += GAP;
            }
            y = self::node(ctx, child, left, right, y, depth + 1);
        }
    }
    y
}

fn table(ctx: &mut Ctx, node: &Value, left: f32, right: f32, y: f32) -> f32 {
    let columns: Vec<(String, String, f32)> = node
        .get("columns")
        .and_then(Value::as_array)
        .map(|cols| {
            cols.iter()
                .take(12)
                .map(|c| {
                    (
                        clamp_text(str_field(c, "key"), 64),
                        clamp_text(str_field(c, "title"), 60),
                        c.get("width")
                            .and_then(Value::as_f64)
                            .unwrap_or(1.0)
                            .clamp(0.2, 10.0) as f32,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    if columns.is_empty() {
        return y;
    }
    let name = str_field(node, "name").to_owned();
    let sortable = bool_field(node, "sortable") && !name.is_empty();
    let row_action = str_field(node, "rowAction").to_owned();
    let mut rows: Vec<(usize, &Value)> = node
        .get("rows")
        .and_then(Value::as_array)
        .map(|r| r.iter().take(MAX_ROWS).enumerate().collect())
        .unwrap_or_default();
    let sort = ctx.ui.state.get(&name).cloned().filter(|_| sortable);
    let sort_key = sort
        .as_ref()
        .and_then(|s| s.get("key"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let descending = sort
        .as_ref()
        .and_then(|s| s.get("desc"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(key) = &sort_key {
        rows.sort_by(|(_, a), (_, b)| {
            let (a, b) = (a.get(key), b.get(key));
            let ordering = match (a.and_then(Value::as_f64), b.and_then(Value::as_f64)) {
                (Some(x), Some(y)) => x.total_cmp(&y),
                _ => display(a.unwrap_or(&Value::Null)).cmp(&display(b.unwrap_or(&Value::Null))),
            };
            if descending {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }
    let total: f32 = columns.iter().map(|c| c.2).sum();
    let width = right - left;
    let mut edges = vec![left];
    for column in &columns {
        let last = *edges.last().expect("edge");
        edges.push(last + width * column.2 / total);
    }
    let row_h = 30.0;
    // 表头
    if ctx.visible(y, y + row_h) {
        ctx.list.rounded_rect(
            Rect::new(left, y, right, y + row_h),
            6.0,
            ctx.p.surface_muted,
        );
    }
    for (i, (key, title, _)) in columns.iter().enumerate() {
        let cell = Rect::new(edges[i], y, edges[i + 1], y + row_h);
        let marker = if sort_key.as_deref() == Some(key.as_str()) {
            if descending {
                " ↓"
            } else {
                " ↑"
            }
        } else {
            ""
        };
        if ctx.visible(cell.top, cell.bottom) {
            ctx.list.text_run(
                Rect::new(cell.left + 8.0, y + 6.0, cell.right - 4.0, y + 24.0),
                text::ellipsize(
                    &format!("{title}{marker}"),
                    TextStyle::Caption,
                    (cell.width() - 12.0).max(0.0),
                ),
                TextStyle::Caption,
                ctx.p.muted,
                Align::Leading,
                Emphasis::Bold,
            );
        }
        if sortable && !key.is_empty() {
            // 再次点击同一列时反向。
            let desc = sort_key.as_deref() == Some(key.as_str()) && !descending;
            ctx.hit(
                cell,
                str_field(node, "id"),
                serde_json::json!({ "key": key, "desc": desc }),
                HitKind::SetState { name: name.clone() },
            );
        }
    }
    let mut y = y + row_h;
    for (index, row) in rows {
        let rect = Rect::new(left, y, right, y + row_h);
        if ctx.visible(rect.top, rect.bottom) {
            for (i, (key, _, _)) in columns.iter().enumerate() {
                let cell = Rect::new(edges[i] + 8.0, y + 6.0, edges[i + 1] - 4.0, y + 24.0);
                ctx.list.text(
                    cell,
                    text::ellipsize(
                        &clamp_text(&display(row.get(key).unwrap_or(&Value::Null)), 300),
                        TextStyle::Body,
                        cell.width().max(0.0),
                    ),
                    TextStyle::Body,
                    ctx.p.foreground,
                );
            }
            ctx.list.hline(left, right, rect.bottom - 0.5, ctx.p.border);
        }
        if !row_action.is_empty() {
            let value = row
                .get("value")
                .cloned()
                .unwrap_or_else(|| Value::from(index as u64));
            ctx.hit(rect, &row_action, value, HitKind::Action);
        }
        y += row_h;
    }
    y
}

fn tree(ctx: &mut Ctx, node: &Value, left: f32, right: f32, y: f32) -> f32 {
    let name = str_field(node, "name").to_owned();
    let action = str_field(node, "action").to_owned();
    let items = node.get("items").unwrap_or(&Value::Null);
    // 状态里没有展开记录时，使用节点上的 `expanded` 初始值。
    let expanded: Vec<String> = match ctx.ui.state.get(&name).and_then(Value::as_array) {
        Some(ids) if !name.is_empty() => ids
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => {
            fn initial(items: &Value, depth: usize, out: &mut Vec<String>) {
                for item in items.as_array().into_iter().flatten().take(MAX_ROWS) {
                    if depth > MAX_DEPTH || out.len() >= MAX_ROWS {
                        return;
                    }
                    if bool_field(item, "expanded") {
                        out.push(str_field(item, "id").to_owned());
                    }
                    initial(item.get("children").unwrap_or(&Value::Null), depth + 1, out);
                }
            }
            let mut out = Vec::new();
            initial(items, 0, &mut out);
            out
        }
    };
    type Row<'v> = (usize, &'v Value, bool, bool);
    fn walk<'v>(items: &'v Value, depth: usize, expanded: &[String], out: &mut Vec<Row<'v>>) {
        for item in items.as_array().into_iter().flatten().take(MAX_ROWS) {
            if out.len() >= MAX_ROWS || depth > MAX_DEPTH {
                return;
            }
            let id = str_field(item, "id");
            let has_children = item
                .get("children")
                .and_then(Value::as_array)
                .is_some_and(|c| !c.is_empty());
            let open = has_children && !id.is_empty() && expanded.iter().any(|e| e == id);
            out.push((depth, item, has_children, open));
            if open {
                walk(
                    item.get("children").unwrap_or(&Value::Null),
                    depth + 1,
                    expanded,
                    out,
                );
            }
        }
    }
    let mut rows = Vec::new();
    walk(items, 0, &expanded, &mut rows);
    let row_h = 28.0;
    let mut y = y;
    for (depth, item, has_children, open) in rows {
        let indent = left + depth as f32 * 16.0;
        let chevron = Rect::new(indent, y, indent + 20.0, y + row_h);
        let label_rect = Rect::new(indent + 22.0, y, right, y + row_h);
        let id = str_field(item, "id").to_owned();
        if ctx.visible(y, y + row_h) {
            if has_children {
                ctx.list.icon_centered(
                    chevron,
                    if open {
                        Icon::CHEVRON_DOWN
                    } else {
                        Icon::CHEVRON_RIGHT
                    },
                    14.0,
                    ctx.p.muted,
                );
            }
            let label = clamp_text(str_field(item, "label"), 200);
            let description = clamp_text(str_field(item, "description"), 200);
            let label_w = text::measure(&label, TextStyle::Label).min(label_rect.width());
            ctx.list.text(
                Rect::new(label_rect.left, y + 4.0, label_rect.right, y + 24.0),
                text::ellipsize(&label, TextStyle::Label, label_rect.width()),
                TextStyle::Label,
                ctx.p.foreground,
            );
            if !description.is_empty() && label_rect.left + label_w + 12.0 < right {
                ctx.list.text(
                    Rect::new(label_rect.left + label_w + 10.0, y + 6.0, right, y + 24.0),
                    text::ellipsize(
                        &description,
                        TextStyle::Caption,
                        right - label_rect.left - label_w - 10.0,
                    ),
                    TextStyle::Caption,
                    ctx.p.muted,
                );
            }
        }
        let toggle = (has_children && !name.is_empty() && !id.is_empty()).then(|| {
            let mut next: Vec<Value> = expanded
                .iter()
                .filter(|e| **e != id)
                .map(|e| Value::String(e.clone()))
                .collect();
            if !open {
                next.push(Value::String(id.clone()));
            }
            Value::Array(next)
        });
        if let Some(next) = &toggle {
            ctx.hit(
                chevron,
                "",
                next.clone(),
                HitKind::SetState { name: name.clone() },
            );
        }
        if !action.is_empty() {
            let value = item
                .get("value")
                .cloned()
                .unwrap_or_else(|| Value::String(id.clone()));
            ctx.hit(label_rect, &action, value, HitKind::Action);
        } else if let Some(next) = toggle {
            ctx.hit(
                label_rect,
                "",
                next,
                HitKind::SetState { name: name.clone() },
            );
        }
        y += row_h;
    }
    y
}

fn children(node: &Value) -> &[Value] {
    node.get("children")
        .and_then(Value::as_array)
        .map(|a| a.as_slice())
        .unwrap_or(&[])
}

/// 行内布局时元素的期望宽度。
fn intrinsic_width(node: &Value) -> f32 {
    match str_field(node, "type") {
        "button" => {
            text::measure(&clamp_text(str_field(node, "label"), 80), TextStyle::Label) + 28.0
        }
        "text" => {
            let (style, _) = text_style(str_field(node, "style"));
            text::measure(&clamp_text(str_field(node, "text"), 4000), style) + 2.0
        }
        "badge" => {
            text::measure(&clamp_text(str_field(node, "text"), 40), TextStyle::Caption) + 16.0
        }
        "checkbox" | "toggle" => {
            text::measure(&clamp_text(str_field(node, "label"), 200), TextStyle::Label) + 48.0
        }
        "progress" => 160.0,
        "input" | "select" => node
            .get("width")
            .and_then(Value::as_f64)
            .map(|w| w.clamp(60.0, 800.0) as f32)
            .unwrap_or(200.0),
        _ => 240.0,
    }
}

/// 命中检测：同一位置的多个命中（如树节点的箭头与标签）取最后登记、最具体的那个。
pub fn hit(hits: &[Hit], x: f32, y: f32) -> Option<&Hit> {
    hit_region(hits.iter().rev(), x, y, |hit| hit.rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn paint_tree(tree: &Value, state: &Map<String, Value>) -> Painted {
        let mut list = DrawList::default();
        let p = *crate::ui::theme::tokens().palette(false);
        let mut fields = HashMap::new();
        let mut ui = Interaction {
            state,
            fields: &mut fields,
            focused: None,
        };
        paint(
            &mut list,
            Rect::new(0.0, 0.0, 400.0, 4000.0),
            tree,
            0.0,
            &p,
            &mut ui,
        )
    }

    #[test]
    fn buttons_and_list_items_produce_hits_and_unknown_nodes_are_ignored() {
        let tree = json!({"type": "column", "children": [
            {"type": "text", "text": "标题", "style": "title"},
            {"type": "script", "src": "evil"},
            {"type": "row", "children": [
                {"type": "button", "id": "a", "label": "A"},
                {"type": "button", "id": "b", "label": "B", "value": 2},
                {"type": "button", "id": "c", "label": "C", "disabled": true}
            ]},
            {"type": "list", "items": [{"id": "x", "label": "条目", "description": "说明"}, {"label": "只读"}]},
            {"type": "progress", "value": 1.7, "label": "进度"},
            {"type": "divider"}
        ]});
        let painted = paint_tree(&tree, &Map::new());
        let actions: Vec<_> = painted.hits.iter().map(|h| h.action.as_str()).collect();
        assert_eq!(actions, ["a", "b", "x"]);
        assert_eq!(painted.hits[1].value, json!(2));
        assert_eq!(painted.hits[0].rect.top, painted.hits[1].rect.top);
        assert!(painted.height > 100.0);
        assert!(hit(
            &painted.hits,
            painted.hits[2].rect.left + 1.0,
            painted.hits[2].rect.top + 1.0
        )
        .is_some());
    }

    #[test]
    fn deep_trees_are_cut_off() {
        let mut tree = json!({"type": "button", "id": "deep", "label": "x"});
        for _ in 0..40 {
            tree = json!({"type": "column", "children": [tree]});
        }
        let painted = paint_tree(&tree, &Map::new());
        assert!(painted.hits.is_empty());
    }

    #[test]
    fn form_controls_read_state_and_report_typed_hits() {
        let tree = json!({"type": "form", "id": "save", "submitLabel": "保存", "children": [
            {"type": "input", "name": "title", "label": "标题", "value": "初始", "id": "enter"},
            {"type": "input", "name": "body", "multiline": true, "rows": 3},
            {"type": "checkbox", "name": "done", "label": "完成"},
            {"type": "toggle", "name": "pin", "label": "置顶", "checked": true, "id": "pinChanged"},
            {"type": "select", "name": "level", "options": ["低", {"value": 2, "label": "高"}], "value": 2},
            {"type": "section", "title": "更多", "children": [
                {"type": "input", "name": "tag"}
            ]}
        ]});
        let mut state = Map::new();
        state.insert("done".into(), json!(true));
        let painted = paint_tree(&tree, &state);
        let kinds: Vec<_> = painted.hits.iter().map(|h| &h.kind).collect();
        assert!(matches!(kinds[0], HitKind::Field { name, multiline: false } if name == "title"));
        assert!(matches!(kinds[1], HitKind::Field { name, multiline: true } if name == "body"));
        // 勾选框读状态（true），点击后翻转为 false；开关读节点初始值（true）。
        assert_eq!(painted.hits[2].value, json!(false));
        assert_eq!(painted.hits[3].value, json!(false));
        assert_eq!(painted.hits[3].action, "pinChanged");
        match &painted.hits[4].kind {
            HitKind::Select { options, .. } => assert_eq!(options[1], (json!(2), "高".to_owned())),
            other => panic!("{other:?}"),
        }
        assert_eq!(painted.hits[4].value, json!(2));
        // 表单提交收集全部具名控件（包括 section 内的）。
        let submit = painted.hits.last().unwrap();
        assert_eq!(submit.action, "save");
        assert_eq!(
            submit.kind,
            HitKind::Submit {
                names: ["title", "body", "done", "pin", "level", "tag"]
                    .map(String::from)
                    .to_vec()
            }
        );
        // 输入框顺序与所属表单用于 Tab 与回车提交。
        let names: Vec<_> = painted.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["title", "body", "tag"]);
        assert_eq!(painted.fields[0].submit_action, "enter");
        assert_eq!(painted.fields[2].form.as_ref().unwrap().0, "save");
        // 第一个输入框也知道表单的全部控件（包括绘制在它之后的）。
        assert_eq!(painted.fields[0].form.as_ref().unwrap().1.len(), 6);
    }

    #[test]
    fn tabs_tables_and_trees_keep_their_state_in_the_view_state() {
        let tree = json!({"type": "column", "children": [
            {"type": "tabs", "name": "tab", "tabs": [
                {"id": "a", "label": "甲", "children": [{"type": "button", "id": "inA", "label": "A"}]},
                {"id": "b", "label": "乙", "children": [{"type": "button", "id": "inB", "label": "B"}]}
            ]},
            {"type": "table", "name": "sort", "sortable": true, "rowAction": "row",
             "columns": [{"key": "n", "title": "名称"}, {"key": "v", "title": "值"}],
             "rows": [{"n": "b", "v": 2}, {"n": "a", "v": 10, "value": "A"}]},
            {"type": "tree", "name": "open", "action": "pick", "items": [
                {"id": "root", "label": "根", "children": [{"id": "leaf", "label": "叶"}]}
            ]}
        ]});
        let actions = |state: &Map<String, Value>| -> Vec<(String, Value)> {
            paint_tree(&tree, state)
                .hits
                .into_iter()
                .map(|h| (h.action, h.value))
                .collect()
        };
        let mut state = Map::new();
        let first = actions(&state);
        assert!(first.iter().any(|(a, _)| a == "inA"));
        assert!(!first.iter().any(|(a, _)| a == "inB"));
        // 未排序：行按原顺序，第一行值为索引 0。
        let rows: Vec<_> = first
            .iter()
            .filter(|(a, _)| a == "row")
            .map(|(_, v)| v.clone())
            .collect();
        assert_eq!(rows, [json!(0), json!("A")]);
        // 树默认折叠：只有根节点。
        assert_eq!(first.iter().filter(|(a, _)| a == "pick").count(), 1);

        state.insert("tab".into(), json!("b"));
        state.insert("sort".into(), json!({"key": "v", "desc": true}));
        state.insert("open".into(), json!(["root"]));
        let second = actions(&state);
        assert!(second.iter().any(|(a, _)| a == "inB"));
        let rows: Vec<_> = second
            .iter()
            .filter(|(a, _)| a == "row")
            .map(|(_, v)| v.clone())
            .collect();
        assert_eq!(rows, [json!("A"), json!(0)]);
        let picks: Vec<_> = second
            .iter()
            .filter(|(a, _)| a == "pick")
            .map(|(_, v)| v.clone())
            .collect();
        assert_eq!(picks, [json!("root"), json!("leaf")]);
    }
}

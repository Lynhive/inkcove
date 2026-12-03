//! 桌面组合编辑器。画布和检查器共用语义化的命中几何。
use super::*;
use crate::ui::{
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Edges,
    theme::Palette,
    widgets::FieldLook,
};
use mochi_core::desktop_cards::studio::{
    Action as EventAction, Binding, DataBinding, Display, Kind, Node, Studio, Trigger,
};

mod narrow;
mod ui;
use narrow::{
    canvas_zone, component_heading_top, component_items_top, component_layout, is_narrow,
    palette_bottom, show_canvas, show_inspector, view_controls,
};
pub(super) use ui::command_tooltip;
use ui::{command_active, command_icon, is_icon_button};

#[derive(Debug, Default)]
pub struct Editor {
    pub selected: Option<usize>,
    pub event: usize,
    pub picker: Option<Picker>,
    pub picker_scroll: usize,
    pub drag: Option<(f32, f32, Node, bool)>,
    narrow_properties: bool,
    undo: Vec<Studio>,
    redo: Vec<Studio>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Property {
    Title,
    Target,
    X,
    Y,
    Width,
    Height,
    Font,
    Foreground,
    Background,
    EventTarget,
    EventValue,
    Seconds,
    Id,
    EventName,
    /// 数据组件最多显示的条目数，0 为全部。
    Limit,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Picker {
    Trigger,
    Action,
    Event,
    Source,
    Target,
    /// 内置与用户组件库。
    Library,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    PickTrigger(Trigger),
    PickAction(EventAction),
    PickEvent(usize),
    PickSource(usize),
    PickTarget(usize),
    Target,
    DismissPicker,
    Color(bool),
    ResetColor(bool),
    Add(Kind),
    Select(usize),
    Resize(usize),
    Delete,
    Duplicate,
    Undo,
    Redo,
    Up,
    Down,
    Snap,
    Border,
    Icon,
    Drop,
    EventAdd,
    EventDelete,
    EventNext,
    Trigger,
    Action,
    Source,
    NarrowCanvas,
    NarrowProperties,
    /// 数据组件：选择绑定的模块（打开模块列表）。
    DataModule,
    /// 数据组件：选择具体的知识库、文件夹或文件（打开对象选择器）。
    Objects,
    ClearObjects,
    DisplayStyle(Display),
    /// 打开组件库。
    Library,
    /// 插入组件库中的第 n 个组件（内置在前，用户组件在后）。
    InsertComponent(usize),
    /// 把选中的组件（未选中时为整张画布）保存为组件。
    SaveComponent,
}
pub fn enabled(s: &State) -> bool {
    s.selected_page_ref()
        .is_some_and(|p| matches!(p.module, ModuleKind::Custom | ModuleKind::Clock))
}
const INSPECTOR_MAX_WIDTH: f32 = 232.0;
const INSPECTOR_GAP: f32 = 16.0;
const STUDIO_BOTTOM_INSET: f32 = 12.0;
const STUDIO_TOOLBAR_TOP: f32 = 78.0;
const STUDIO_COMPONENT_HEADING_TOP: f32 = 118.0;
const STUDIO_COMPONENT_ITEMS_TOP: f32 = 148.0;
const STUDIO_INSPECTOR_TOP: f32 = 118.0;
const CONTROL_SIZE: f32 = 32.0;
const CONTROL_ROW: f32 = 34.0;
const COMPONENT_GAP: f32 = 4.0;
const COMPONENT_GROUPS: &[&[Kind]] = &[
    &[Kind::Text, Kind::Data, Kind::AiChat],
    &[Kind::Clock, Kind::AnalogClock, Kind::Date, Kind::Timer],
    &[Kind::Button, Kind::Shortcut],
    &[Kind::Divider],
];

fn component_available(kind: Kind) -> bool {
    kind != Kind::Timer || super::model::module_available(ModuleKind::Pomodoro)
}

pub(super) fn node_available(node: &Node) -> bool {
    component_available(node.kind)
        && ModuleKind::from_wire(node.data_module()).is_none_or(super::model::module_available)
}

fn event_action_available(action: EventAction) -> bool {
    !matches!(action, EventAction::ToggleTimer | EventAction::ResetTimer)
        || super::model::module_available(ModuleKind::Pomodoro)
}

pub(super) fn narrow_layout(body: Rect) -> bool {
    is_narrow(body)
}

pub fn canvas(s: &State, body: Rect) -> Rect {
    if !show_canvas(s, body) {
        return Rect::new(body.left, body.top, body.left, body.top);
    }
    let zone = canvas_zone(s, body);
    let bottom = (body.bottom - STUDIO_BOTTOM_INSET).max(body.top);
    let top = (palette_bottom(s, body) + 10.0).min(bottom);
    let width = zone.width().max(0.0);
    let height = (bottom - top).max(0.0);
    let (w, h) = design_size(s);
    let scale = (width / w).min(height / h);
    Rect::from_size(
        zone.left + (width - w * scale).max(0.0) / 2.0,
        top,
        w * scale,
        h * scale,
    )
}
fn design_size(s: &State) -> (f32, f32) {
    s.selected_card_ref()
        .zip(s.selected_page_ref())
        .map(|(c, p)| crate::desktop_window::widgets::design_size(c, p))
        .unwrap_or((448.0, 410.0))
}
pub fn inspector(s: &State, body: Rect) -> Rect {
    narrow::inspector(s, body)
}
fn selected(s: &State) -> Option<&Node> {
    s.selected_page_ref()?
        .studio
        .nodes
        .get(s.studio_editor.selected?)
}
fn fields(s: &State, body: Rect) -> Vec<(Rect, Property, &'static str)> {
    let Some(n) = selected(s) else {
        return vec![];
    };
    let i = inspector(s, body);
    let horizontal_padding = 12.0_f32.min((i.width() / 2.0).max(0.0));
    let r = Rect::new(
        i.left + horizontal_padding,
        i.top,
        (i.right - horizontal_padding).max(i.left + horizontal_padding),
        i.bottom,
    );
    let mut y = r.top + 32.0 - s.options_scroll;
    let mut out = vec![];
    // `skip` 是字段前额外空出的行数，留给不是文字字段的控件。
    let mut full = |prop, label, skip: f32| {
        y += 58.0 * skip;
        out.push((
            Rect::from_size(r.left, y + 17.0, r.width(), CONTROL_SIZE),
            prop,
            label,
        ));
        y += 58.0;
    };
    full(
        Property::Title,
        mochi_i18n::text("ui.desktop_cards.studio.name_or_text"),
        0.0,
    );
    if n.kind == Kind::Data {
        // 来源、对象与呈现方式三行由 data_rows 摆放。
        full(
            Property::Limit,
            mochi_i18n::text("ui.desktop_cards.studio.data_limit"),
            3.0,
        );
    } else if matches!(n.kind, Kind::Clock | Kind::Date | Kind::Shortcut) {
        full(
            Property::Target,
            if matches!(n.kind, Kind::Clock | Kind::Date) {
                mochi_i18n::text("ui.desktop_cards.studio.time_format")
            } else {
                mochi_i18n::text("ui.desktop_cards.studio.target")
            },
            0.0,
        );
    }
    for pair in [
        [(Property::X, "X (%)"), (Property::Y, "Y (%)")],
        [
            (
                Property::Width,
                mochi_i18n::text("ui.desktop_cards.studio.width_percent"),
            ),
            (
                Property::Height,
                mochi_i18n::text("ui.desktop_cards.studio.height_percent"),
            ),
        ],
    ] {
        for (i, (prop, label)) in pair.into_iter().enumerate() {
            out.push((
                Rect::from_size(
                    r.left + i as f32 * (r.width() + 8.0) / 2.0,
                    y + 17.0,
                    (r.width() - 8.0) / 2.0,
                    CONTROL_SIZE,
                ),
                prop,
                label,
            ));
        }
        y += 58.0;
    }
    for (prop, label) in [
        (
            Property::Font,
            mochi_i18n::text("ui.desktop_cards.studio.font_size"),
        ),
        (
            Property::Foreground,
            mochi_i18n::text("ui.desktop_cards.studio.text_color"),
        ),
        (
            Property::Background,
            mochi_i18n::text("ui.desktop_cards.studio.background_color"),
        ),
    ] {
        out.push((
            Rect::from_size(r.left, y + 17.0, r.width(), CONTROL_SIZE),
            prop,
            label,
        ));
        y += 58.0;
    }
    y += 224.0;
    if let Some(b) = n.events.get(s.studio_editor.event) {
        for (prop, label, show) in [
            (
                Property::EventTarget,
                mochi_i18n::text("ui.desktop_cards.studio.event_target"),
                true,
            ),
            (
                Property::EventValue,
                mochi_i18n::text("ui.desktop_cards.studio.event_value"),
                matches!(b.action, EventAction::SetText),
            ),
            (
                Property::Seconds,
                mochi_i18n::text("ui.desktop_cards.studio.interval_seconds"),
                b.trigger == Trigger::Interval,
            ),
            (
                Property::EventName,
                mochi_i18n::text("ui.desktop_cards.studio.custom_event_name"),
                b.trigger == Trigger::Custom,
            ),
        ] {
            if show {
                out.push((
                    Rect::from_size(r.left, y + 17.0, r.width(), CONTROL_SIZE),
                    prop,
                    label,
                ));
                y += 58.0;
            }
        }
    }
    out
}
/// 数据组件的三行控件：来源模块、具体对象、呈现方式。紧跟在名称字段之后。
fn data_rows(s: &State, body: Rect) -> Option<[Rect; 3]> {
    if selected(s)?.kind != Kind::Data {
        return None;
    }
    let title = fields(s, body)
        .into_iter()
        .find(|(_, p, _)| *p == Property::Title)?
        .0;
    Some([1.0, 2.0, 3.0].map(|k| {
        Rect::from_size(
            title.left,
            title.top + 58.0 * k,
            title.width(),
            CONTROL_SIZE,
        )
    }))
}
const DATA_ROW_LABELS: [&str; 3] = [
    "ui.desktop_cards.studio.data_source",
    "ui.desktop_cards.studio.data_objects",
    "ui.desktop_cards.studio.data_display",
];
/// 绑定的模块是否能读取具体对象（文档、表格、画布、试卷集合）。
pub(super) fn module_takes_objects(module: &str) -> bool {
    matches!(module, "document" | "base" | "canvas" | "exam")
}
fn binding_mut(n: &mut Node) -> &mut DataBinding {
    let module = n.target.clone();
    n.data.get_or_insert_with(|| DataBinding {
        module,
        ..DataBinding::default()
    })
}
/// 组件库条目：内置组件在前，用户组件在后，下标与 `InsertComponent` 一致。
fn library_entries(s: &State) -> Vec<(bool, mochi_core::desktop_cards::components::Component)> {
    mochi_core::desktop_cards::components::builtin()
        .into_iter()
        .map(|c| (true, c))
        .chain(s.components.iter().cloned().map(|c| (false, c)))
        .collect()
}
fn library_entries_for(
    user: &[mochi_core::desktop_cards::components::Component],
    index: usize,
) -> Option<mochi_core::desktop_cards::components::Component> {
    mochi_core::desktop_cards::components::builtin()
        .into_iter()
        .chain(user.iter().cloned())
        .nth(index)
}
fn event_top(s: &State, body: Rect) -> f32 {
    fields(s, body)
        .iter()
        .find(|(_, p, _)| *p == Property::Background)
        .map_or(inspector(s, body).top + 20.0, |(r, _, _)| r.bottom + 16.0)
}
const SOURCES: [(&str, &str); 11] = [
    ("favorites", "ui.desktop_cards.studio.favorites"),
    ("document", "ui.desktop_cards.studio.document"),
    ("recent", "ui.desktop_cards.studio.recent"),
    ("schedule", "ui.desktop_cards.studio.schedule"),
    ("inbox", "ui.desktop_cards.studio.inbox"),
    ("knowledge", "ui.desktop_cards.studio.knowledge"),
    ("base", "ui.desktop_cards.studio.base"),
    ("canvas", "ui.desktop_cards.studio.canvas"),
    ("exam", "ui.desktop_cards.studio.exam"),
    ("automations", "ui.desktop_cards.studio.automations"),
    ("home", "ui.desktop_cards.studio.home"),
];
fn targets(s: &State) -> Vec<(String, String)> {
    let Some(n) = selected(s) else { return vec![] };
    let Some(b) = n.events.get(s.studio_editor.event) else {
        return vec![];
    };
    match b.action {
        EventAction::OpenModule => ModuleKind::ALL
            .iter()
            .filter(|m| super::model::module_available(**m))
            .map(|m| (m.wire_name().into(), m.label().into()))
            .collect(),
        EventAction::SwitchPage => s
            .selected_card_ref()
            .map(|c| {
                c.pages
                    .iter()
                    .map(|p| (p.id.clone(), p.title.clone()))
                    .collect()
            })
            .unwrap_or_default(),
        EventAction::SetText | EventAction::ToggleVisible => s
            .selected_page_ref()
            .unwrap()
            .studio
            .nodes
            .iter()
            .map(|n| (n.id.clone(), n.title.clone()))
            .collect(),
        _ => vec![],
    }
}
fn choices(s: &State) -> Vec<(String, Command)> {
    match s.studio_editor.picker {
        Some(Picker::Trigger) => Trigger::ALL
            .iter()
            .map(|t| (t.label().into(), Command::PickTrigger(*t)))
            .collect(),
        Some(Picker::Action) => EventAction::ALL
            .iter()
            .filter(|a| event_action_available(**a))
            .map(|a| (a.label().into(), Command::PickAction(*a)))
            .collect(),
        Some(Picker::Event) => selected(s)
            .map(|n| {
                n.events
                    .iter()
                    .enumerate()
                    .map(|(i, b)| {
                        (
                            format!("{} · {} → {}", i + 1, b.trigger.label(), b.action.label()),
                            Command::PickEvent(i),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        Some(Picker::Source) => SOURCES
            .iter()
            .enumerate()
            .filter(|(_, (module, _))| {
                ModuleKind::from_wire(module).is_none_or(super::model::module_available)
            })
            .map(|(i, (_, label))| (mochi_i18n::text(label).to_string(), Command::PickSource(i)))
            .collect(),
        Some(Picker::Library) => library_entries(s)
            .into_iter()
            .enumerate()
            .filter(|(_, (_, component))| component.nodes.iter().all(node_available))
            .map(|(i, (builtin, c))| {
                let label = if builtin {
                    mochi_i18n::message(
                        "ui.desktop_cards.studio.library_builtin",
                        &[("name", c.name.clone())],
                    )
                } else {
                    c.name.clone()
                };
                (label, Command::InsertComponent(i))
            })
            .collect(),
        Some(Picker::Target) => targets(s)
            .iter()
            .enumerate()
            .map(|(i, (_, label))| (label.clone(), Command::PickTarget(i)))
            .collect(),
        None => vec![],
    }
}
fn chosen(s: &State, c: Command) -> bool {
    let n = selected(s);
    let b = n.and_then(|n| n.events.get(s.studio_editor.event));
    match c {
        Command::PickTrigger(t) => b.is_some_and(|b| b.trigger == t),
        Command::PickAction(a) => b.is_some_and(|b| b.action == a),
        Command::PickEvent(i) => i == s.studio_editor.event,
        Command::PickSource(i) => n.is_some_and(|n| n.data_module() == SOURCES[i].0),
        Command::PickTarget(i) => targets(s)
            .get(i)
            .is_some_and(|(t, _)| b.is_some_and(|b| b.target == *t)),
        _ => false,
    }
}
pub fn picker_key(s: &mut State, key: u16, shift: bool) {
    let rows = choices(s);
    if rows.is_empty() {
        if key == 27 {
            s.studio_editor.picker = None;
        }
        return;
    }
    let at = rows
        .iter()
        .position(|(_, c)| Some(Hit::Studio(*c)) == s.focused)
        .or_else(|| rows.iter().position(|(_, c)| chosen(s, *c)))
        .unwrap_or(0);
    match key {
        27 => s.studio_editor.picker = None,
        13 | 32 => command(s, rows[at].1),
        9 | 38 | 40 => {
            let previous = key == 38 || (key == 9 && shift);
            let index = if previous {
                (at + rows.len() - 1) % rows.len()
            } else {
                (at + 1) % rows.len()
            };
            s.focused = Some(Hit::Studio(rows[index].1));
            s.studio_editor.picker_scroll = index.saturating_sub(2);
        }
        _ => {}
    }
}
fn popup(s: &State, body: Rect) -> Rect {
    let i = if is_narrow(body) {
        Rect::new(
            body.left,
            body.top
                + if show_inspector(s, body) {
                    inspector(s, body).top - body.top
                } else {
                    component_items_top(body)
                },
            body.right,
            body.bottom,
        )
    } else {
        inspector(s, body)
    };
    let height = (choices(s).len().max(1) as f32 * 32.0 + 44.0).min(i.height());
    if is_narrow(body) {
        Rect::from_size(i.left + 8.0, i.top, (i.width() - 16.0).max(0.0), height)
    } else {
        Rect::from_size(i.left - 64.0, i.top, i.width() + 64.0, height)
    }
}

fn toolbar_controls(body: Rect) -> Vec<(Rect, Hit)> {
    let mut controls = Vec::with_capacity(6);
    let mut x = body.left + 2.0;
    let y = body.top + STUDIO_TOOLBAR_TOP;
    for group in [
        [Command::Undo, Command::Redo],
        [Command::Duplicate, Command::Delete],
        [Command::Up, Command::Down],
        [Command::Library, Command::SaveComponent],
    ] {
        for command in group {
            controls.push((
                Rect::from_size(x, y, CONTROL_SIZE, CONTROL_SIZE),
                Hit::Studio(command),
            ));
            x += CONTROL_SIZE + 4.0;
        }
        x += 4.0;
    }
    controls
}

pub fn controls(s: &State, body: Rect) -> Vec<(Rect, Hit)> {
    if s.studio_editor.picker.is_some() {
        let r = popup(s, body);
        let mut out = vec![(body, Hit::Studio(Command::DismissPicker))];
        for (i, (_, c)) in choices(s)
            .into_iter()
            .skip(s.studio_editor.picker_scroll)
            .enumerate()
        {
            let rr = Rect::from_size(
                r.left + 8.0,
                r.top + 36.0 + i as f32 * 32.0,
                r.width() - 16.0,
                CONTROL_SIZE,
            );
            if rr.bottom <= r.bottom {
                out.push((rr, Hit::Studio(c)));
            }
        }
        return out;
    }
    let canvas_visible = show_canvas(s, body);
    let mut out = Vec::new();
    if canvas_visible {
        out.extend(
            component_layout(s, body)
                .into_iter()
                .map(|(rect, kind)| (rect, Hit::Studio(Command::Add(kind)))),
        );
    }
    out.extend(toolbar_controls(body));
    out.extend(
        view_controls(body)
            .into_iter()
            .map(|(rect, command)| (rect, Hit::Studio(command))),
    );
    if canvas_visible {
        let r = canvas(s, body);
        if let Some(p) = s.selected_page_ref() {
            for (i, n) in p.studio.nodes.iter().enumerate() {
                let nr = crate::desktop_window::widgets::node_rect(n, r);
                out.push((nr, Hit::Studio(Command::Select(i))));
                if s.studio_editor.selected == Some(i) {
                    out.push((
                        Rect::from_size(nr.right - 10.0, nr.bottom - 10.0, 12.0, 12.0),
                        Hit::Studio(Command::Resize(i)),
                    ));
                }
            }
        }
    }
    if canvas_visible && selected(s).is_some_and(|n| n.kind == Kind::Data) {
        let zone = canvas_zone(s, body);
        out.push((
            Rect::from_size(
                zone.right - CONTROL_SIZE,
                body.top + component_heading_top(body) - 6.0,
                CONTROL_SIZE,
                CONTROL_SIZE,
            ),
            Hit::Studio(Command::Source),
        ));
    }
    if !show_inspector(s, body) || selected(s).is_none() {
        return out;
    }
    for (r, prop, _) in fields(s, body) {
        let c = match prop {
            Property::Foreground => Some(Command::Color(false)),
            Property::Background => Some(Command::Color(true)),
            _ => None,
        };
        if let Some(c) = c {
            out.push((
                Rect::new(r.left, r.top, r.right - CONTROL_SIZE, r.bottom),
                Hit::Studio(c),
            ));
            out.push((
                Rect::from_size(r.right - CONTROL_SIZE, r.top, CONTROL_SIZE, r.height()),
                Hit::Studio(Command::ResetColor(prop == Property::Background)),
            ));
        } else {
            out.push((r, Hit::EditPreference(Field::Studio(prop))));
        }
    }
    if let Some([source, objects, display]) = data_rows(s, body) {
        out.push((source, Hit::Studio(Command::DataModule)));
        let has_objects = selected(s)
            .and_then(|n| n.data.as_ref())
            .is_some_and(|d| !d.sources.is_empty());
        let objects_right = if has_objects {
            objects.right - CONTROL_SIZE - 4.0
        } else {
            objects.right
        };
        out.push((
            Rect::new(objects.left, objects.top, objects_right, objects.bottom),
            Hit::Studio(Command::Objects),
        ));
        if has_objects {
            out.push((
                Rect::from_size(
                    objects.right - CONTROL_SIZE,
                    objects.top,
                    CONTROL_SIZE,
                    CONTROL_SIZE,
                ),
                Hit::Studio(Command::ClearObjects),
            ));
        }
        let w = (display.width() - 3.0 * 4.0) / 4.0;
        for (k, d) in Display::ALL.into_iter().enumerate() {
            out.push((
                Rect::from_size(
                    display.left + k as f32 * (w + 4.0),
                    display.top,
                    w,
                    CONTROL_SIZE,
                ),
                Hit::Studio(Command::DisplayStyle(d)),
            ));
        }
    }
    let i = inspector(s, body).inset(Edges::xy(12.0, 0.0));
    let top = event_top(s, body);
    for (n, c) in [Command::Border, Command::Icon, Command::Snap, Command::Drop]
        .into_iter()
        .enumerate()
    {
        out.push((
            Rect::from_size(
                i.left + (n % 2) as f32 * (i.width() + 8.0) / 2.0,
                top + (n / 2) as f32 * 36.0,
                ((i.width() - 8.0) / 2.0).max(0.0),
                CONTROL_SIZE,
            ),
            Hit::Studio(c),
        ));
    }
    out.push((
        Rect::from_size(i.left, top + 76.0, i.width().max(0.0), CONTROL_SIZE),
        Hit::Studio(Command::EventNext),
    ));
    let half_w = ((i.width() - 8.0) / 2.0).max(0.0);
    out.push((
        Rect::from_size(i.left, top + 112.0, half_w, CONTROL_SIZE),
        Hit::Studio(Command::EventAdd),
    ));
    out.push((
        Rect::from_size(i.left + half_w + 8.0, top + 112.0, half_w, CONTROL_SIZE),
        Hit::Studio(Command::EventDelete),
    ));
    if selected(s).is_some_and(|n| !n.events.is_empty()) {
        for (n, c) in [Command::Trigger, Command::Action].into_iter().enumerate() {
            out.push((
                Rect::from_size(
                    i.left,
                    top + 152.0 + n as f32 * 36.0,
                    i.width(),
                    CONTROL_SIZE,
                ),
                Hit::Studio(c),
            ));
        }
    }
    if !targets(s).is_empty() {
        if let Some((r, _, _)) = fields(s, body)
            .into_iter()
            .find(|(_, p, _)| *p == Property::EventTarget)
        {
            out.push((
                Rect::from_size(r.right - CONTROL_SIZE, r.top, CONTROL_SIZE, r.height()),
                Hit::Studio(Command::Target),
            ));
        }
    }
    out
}
pub fn value(s: &State, prop: Property) -> String {
    let Some(n) = s
        .selected_page_ref()
        .and_then(|p| p.studio.nodes.get(s.studio_editor.selected?))
    else {
        return String::new();
    };
    let b = n.events.get(s.studio_editor.event);
    match prop {
        Property::Title => n.title.clone(),
        Property::Target => n.target.clone(),
        Property::Id => n.id.clone(),
        Property::X => format!("{:.2}", n.x as f32 / 100.0),
        Property::Y => format!("{:.2}", n.y as f32 / 100.0),
        Property::Width => format!("{:.2}", n.width as f32 / 100.0),
        Property::Height => format!("{:.2}", n.height as f32 / 100.0),
        Property::Font => n.font_size.to_string(),
        Property::Limit => n.data.as_ref().map_or(0, |d| d.limit).to_string(),
        Property::Foreground => n
            .foreground
            .map(|c| format!("#{c:06X}"))
            .unwrap_or_default(),
        Property::Background => n
            .background
            .map(|c| format!("#{c:06X}"))
            .unwrap_or_default(),
        Property::EventTarget => b.map(|b| b.target.clone()).unwrap_or_default(),
        Property::EventValue => b.map(|b| b.value.clone()).unwrap_or_default(),
        Property::EventName => b.map(|b| b.name.clone()).unwrap_or_default(),
        Property::Seconds => b.map(|b| b.seconds.to_string()).unwrap_or_default(),
    }
}
pub fn checkpoint(s: &mut State) {
    if let Some(p) = s.selected_page_ref() {
        let v = p.studio.clone();
        if s.studio_editor.undo.last() != Some(&v) {
            s.studio_editor.undo.push(v);
            if s.studio_editor.undo.len() > 60 {
                s.studio_editor.undo.remove(0);
            }
            s.studio_editor.redo.clear();
        }
    }
}
pub fn set(s: &mut State, prop: Property, text: &str) {
    let selected = s.studio_editor.selected;
    let event = s.studio_editor.event;
    let Some(n) = s
        .selected_page_mut()
        .and_then(|p| p.studio.nodes.get_mut(selected?))
    else {
        return;
    };
    let pos = || {
        text.parse::<f32>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0 && *n <= 100.0)
            .map(|v| (v * 100.0).round() as u16)
    };
    match prop {
        Property::Title => n.title = mochi_core::text_util::truncate_chars(text, 4096).to_owned(),
        Property::Target => n.target = mochi_core::text_util::truncate_chars(text, 4096).to_owned(),
        Property::Id => return,
        Property::X => {
            if let Some(v) = pos() {
                n.x = v;
            }
        }
        Property::Y => {
            if let Some(v) = pos() {
                n.y = v;
            }
        }
        Property::Width => {
            if let Some(v) = pos() {
                n.width = v;
            }
        }
        Property::Height => {
            if let Some(v) = pos() {
                n.height = v;
            }
        }
        Property::Font => {
            if let Ok(v) = text.parse::<u16>() {
                n.font_size = v.clamp(8, 240);
            }
        }
        Property::Limit => {
            if let Ok(v) = text.trim().parse::<u16>() {
                binding_mut(n).limit = v.min(500);
            }
        }
        Property::Foreground | Property::Background => {
            let color = if text.trim().is_empty() {
                None
            } else {
                let Some(v) = mochi_core::color::parse_hex_u32(text) else {
                    return;
                };
                if v > 0xffffff {
                    return;
                }
                Some(v)
            };
            if prop == Property::Foreground {
                n.foreground = color;
            } else {
                n.background = color;
            }
        }
        Property::EventTarget | Property::EventValue | Property::Seconds | Property::EventName => {
            if let Some(b) = n.events.get_mut(event) {
                match prop {
                    Property::EventName => b.name = text.into(),
                    Property::EventTarget => b.target = text.into(),
                    Property::EventValue => b.value = text.into(),
                    Property::Seconds => {
                        if let Ok(v) = text.parse::<u32>() {
                            b.seconds = v.clamp(1, 86400);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    n.clamp();
    s.dirty = true;
}
pub fn command(s: &mut State, c: Command) {
    if matches!(c, Command::Add(kind) if !component_available(kind))
        || matches!(c, Command::PickAction(action) if !event_action_available(action))
    {
        return;
    }
    if matches!(c, Command::NarrowCanvas | Command::NarrowProperties) {
        s.studio_editor.narrow_properties = c == Command::NarrowProperties;
        s.studio_editor.picker = None;
        s.studio_editor.picker_scroll = 0;
        s.options_scroll = 0.0;
        s.focus_field = None;
        return;
    }
    if c == Command::DismissPicker {
        s.studio_editor.picker = None;
        return;
    }
    let picker = match c {
        Command::Trigger => Some(Picker::Trigger),
        Command::Action => Some(Picker::Action),
        Command::EventNext => Some(Picker::Event),
        Command::Source | Command::DataModule => Some(Picker::Source),
        Command::Library => Some(Picker::Library),
        Command::Target => Some(Picker::Target),
        _ => None,
    };
    if let Some(picker) = picker {
        s.studio_editor.picker_scroll = 0;
        s.studio_editor.picker = Some(picker);
        s.focus_field = None;
        return;
    }
    let target = if let Command::PickTarget(i) = c {
        targets(s).get(i).map(|v| v.0.clone())
    } else {
        None
    };
    s.studio_editor.picker = None;

    if matches!(c, Command::Select(_) | Command::Resize(_)) {
        if let Command::Select(i) | Command::Resize(i) = c {
            s.studio_editor.selected = Some(i);
            s.options_scroll = 0.0;
            s.studio_editor.event = 0;
        }
        return;
    }
    if matches!(c, Command::Undo | Command::Redo) {
        let next = if c == Command::Undo {
            s.studio_editor.undo.pop()
        } else {
            s.studio_editor.redo.pop()
        };
        if let Some(next) = next {
            if let Some(p) = s.selected_page_mut() {
                let old = std::mem::replace(&mut p.studio, next);
                if c == Command::Undo {
                    s.studio_editor.redo.push(old);
                } else {
                    s.studio_editor.undo.push(old);
                }
                s.dirty = true;
                s.studio_editor.selected = None;
            }
        }
        return;
    }
    checkpoint(s);
    let selected = s.studio_editor.selected;
    let event = s.studio_editor.event;
    let s_components = s.components.clone();
    let Some(p) = s.selected_page_mut() else {
        return;
    };
    let nodes = &mut p.studio.nodes;
    match c {
        Command::InsertComponent(index) => {
            let entries = library_entries_for(&s_components, index);
            if let Some(component) = entries {
                if !component.nodes.iter().all(node_available) {
                    return;
                }
                // 依次错开插入位置，连续插入几个组件时不会完全叠在一起。
                let offset = ((nodes.len() % 6) * 400) as u16;
                let mut placed = component.instantiate(offset, offset);
                if nodes.iter().any(|n| n.kind == Kind::AiChat) {
                    placed.retain(|n| n.kind != Kind::AiChat);
                }
                if !placed.is_empty() && nodes.len() + placed.len() <= 256 {
                    let first = nodes.len();
                    nodes.extend(placed);
                    s.studio_editor.selected = Some(first);
                }
            }
        }
        Command::Add(kind) => {
            if nodes.len() < 256
                && !(kind == Kind::AiChat && nodes.iter().any(|n| n.kind == Kind::AiChat))
            {
                let mut n = Node::new(kind);
                n.x = ((nodes.len() % 6) * 500) as u16;
                n.y = ((nodes.len() % 6) * 500) as u16;
                n.clamp();
                nodes.push(n);
                s.studio_editor.selected = Some(nodes.len() - 1);
            }
        }
        Command::Delete => {
            if let Some(i) = selected.filter(|i| *i < nodes.len()) {
                nodes.remove(i);
                s.studio_editor.selected = None;
            }
        }
        Command::Duplicate => {
            if let Some(i) = selected.filter(|i| *i < nodes.len()) {
                if nodes.len() < 256 && nodes[i].kind != Kind::AiChat {
                    let mut n = nodes[i].clone();
                    n.id = Node::default().id;
                    n.x = n.x.saturating_add(250);
                    n.y = n.y.saturating_add(250);
                    n.clamp();
                    nodes.push(n);
                    s.studio_editor.selected = Some(nodes.len() - 1);
                }
            }
        }
        Command::Up | Command::Down => {
            if let Some(i) = selected {
                let j = if c == Command::Up {
                    i.saturating_add(1)
                } else {
                    i.saturating_sub(1)
                };
                if j < nodes.len() && i < nodes.len() {
                    nodes.swap(i, j);
                    s.studio_editor.selected = Some(j);
                }
            }
        }
        Command::Snap => p.studio.snap = if p.studio.snap == 0 { 250 } else { 0 },
        Command::Drop => p.studio.accept_drop = !p.studio.accept_drop,
        _ => {
            if let Some(n) = selected.and_then(|i| nodes.get_mut(i)) {
                match c {
                    Command::ResetColor(background) => {
                        if background {
                            n.background = None;
                        } else {
                            n.foreground = None;
                        }
                    }
                    Command::PickSource(i) => {
                        let module = SOURCES[i.min(SOURCES.len() - 1)].0;
                        n.target = module.into();
                        let binding = binding_mut(n);
                        if binding.module != module {
                            binding.module = module.into();
                            // 换了模块，原来的选项与对象未必还适用。
                            binding.options.clear();
                            if !module_takes_objects(module) {
                                binding.sources.clear();
                            }
                        }
                    }
                    Command::ClearObjects => binding_mut(n).sources.clear(),
                    Command::DisplayStyle(display) => binding_mut(n).display = display,
                    Command::PickEvent(i) => {
                        s.studio_editor.event = i.min(n.events.len().saturating_sub(1))
                    }
                    Command::PickTrigger(trigger) => {
                        if let Some(b) = n.events.get_mut(event) {
                            b.trigger = trigger;
                        }
                    }
                    Command::PickAction(action) => {
                        if let Some(b) = n.events.get_mut(event) {
                            b.action = action;
                        }
                    }
                    Command::PickTarget(_) => {
                        if let (Some(b), Some(target)) = (n.events.get_mut(event), target) {
                            b.target = target;
                        }
                    }
                    Command::Border => n.border = !n.border,
                    Command::Icon => n.show_icon = !n.show_icon,
                    Command::EventAdd if n.events.len() < 32 => {
                        n.events.push(Binding::default());
                        s.studio_editor.event = n.events.len() - 1;
                    }
                    Command::EventDelete if event < n.events.len() => {
                        n.events.remove(event);
                        s.studio_editor.event = event.saturating_sub(1);
                    }
                    _ => {}
                }
            }
        }
    }
    s.dirty = true;
}
pub fn begin(s: &mut State, layout: &Layout, x: f32, y: f32) -> bool {
    if s.editor_tab != 2 {
        return false;
    }
    let hit = layout.hit(x, y);
    if let Some(Hit::Studio(c @ (Command::Select(i) | Command::Resize(i)))) = hit {
        s.commit_focused_field();
        s.focus_field = None;
        checkpoint(s);
        command(s, c);
        let n = s.selected_page_ref().unwrap().studio.nodes[i].clone();
        s.studio_editor.drag = Some((x, y, n, matches!(c, Command::Resize(_))));
        return true;
    }
    false
}
pub fn drag(s: &mut State, layout: &Layout, x: f32, y: f32) -> bool {
    let Some((sx, sy, n, resize)) = s.studio_editor.drag.clone() else {
        return false;
    };
    let r = canvas(s, layout.right_body);
    let selected = s.studio_editor.selected;
    let Some(p) = s.selected_page_mut() else {
        return false;
    };
    let snap = p.studio.snap as i32;
    let quant = |v: i32| {
        let v = if snap > 0 {
            ((v as f32 / snap as f32).round() as i32) * snap
        } else {
            v
        };
        v.clamp(0, 10000) as u16
    };
    let dx = ((x - sx) / r.width() * 10000.0) as i32;
    let dy = ((y - sy) / r.height() * 10000.0) as i32;
    if let Some(node) = selected.and_then(|i| p.studio.nodes.get_mut(i)) {
        if resize {
            node.width = quant(n.width as i32 + dx).max(250);
            node.height = quant(n.height as i32 + dy).max(100);
        } else {
            node.x = quant(n.x as i32 + dx);
            node.y = quant(n.y as i32 + dy);
        }
        node.clamp();
        s.dirty = true;
    }
    true
}
fn label(s: &State, c: Command) -> String {
    let n = selected(s);
    let b = n.and_then(|n| n.events.get(s.studio_editor.event));
    match c {
        Command::Add(k) => k.label().into(),
        Command::Delete => mochi_i18n::text("ui.desktop_cards.common.delete").into(),
        Command::Duplicate => mochi_i18n::text("ui.desktop_cards.common.copy").into(),
        Command::Undo => mochi_i18n::text("ui.desktop_cards.common.undo").into(),
        Command::Redo => mochi_i18n::text("ui.desktop_cards.common.redo").into(),
        Command::Up => mochi_i18n::text("ui.desktop_cards.studio.move_up").into(),
        Command::Down => mochi_i18n::text("ui.desktop_cards.studio.move_down").into(),
        Command::Border => mochi_i18n::message(
            "ui.desktop_cards.studio.border_toggle",
            &[(
                "mark",
                if n.is_some_and(|n| n.border) {
                    "✓"
                } else {
                    "○"
                }
                .to_owned(),
            )],
        ),
        Command::Icon => mochi_i18n::message(
            "ui.desktop_cards.studio.icon_toggle",
            &[(
                "mark",
                if n.is_some_and(|n| n.show_icon) {
                    "✓"
                } else {
                    "○"
                }
                .to_owned(),
            )],
        ),
        Command::Snap => mochi_i18n::message(
            "ui.desktop_cards.studio.snap_toggle",
            &[(
                "mark",
                if s.selected_page_ref().unwrap().studio.snap > 0 {
                    "✓"
                } else {
                    "○"
                }
                .to_owned(),
            )],
        ),
        Command::Drop => mochi_i18n::message(
            "ui.desktop_cards.studio.drop_toggle",
            &[(
                "mark",
                if s.selected_page_ref().unwrap().studio.accept_drop {
                    "✓"
                } else {
                    "○"
                }
                .to_owned(),
            )],
        ),
        Command::EventAdd => mochi_i18n::text("ui.desktop_studio_ui.add_event_short").into(),
        Command::EventDelete => mochi_i18n::text("ui.desktop_studio_ui.delete_event_short").into(),
        Command::EventNext => b
            .map(|_| {
                mochi_i18n::message(
                    "ui.desktop_cards.studio.event_count",
                    &[
                        ("current", (s.studio_editor.event + 1).to_string()),
                        ("count", n.unwrap().events.len().to_string()),
                    ],
                )
            })
            .unwrap_or_else(|| {
                mochi_i18n::text("ui.desktop_cards.studio.add_interaction_event").into()
            }),
        Command::Trigger => mochi_i18n::message(
            "ui.desktop_cards.studio.trigger_label",
            &[(
                "trigger",
                b.map(|b| b.trigger.label())
                    .unwrap_or(mochi_i18n::text("ui.desktop_cards.studio.choose"))
                    .to_owned(),
            )],
        ),
        Command::Action => mochi_i18n::message(
            "ui.desktop_cards.studio.action_label",
            &[(
                "action",
                b.map(|b| b.action.label())
                    .unwrap_or(mochi_i18n::text("ui.desktop_cards.studio.choose"))
                    .to_owned(),
            )],
        ),
        Command::Source => mochi_i18n::text("ui.desktop_cards.studio.select_source").into(),
        Command::DataModule => n
            .and_then(|n| SOURCES.iter().find(|(key, _)| *key == n.data_module()))
            .map(|(_, label)| mochi_i18n::text(label).to_owned())
            .unwrap_or_else(|| mochi_i18n::text("ui.desktop_cards.studio.choose").into()),
        Command::Objects => {
            let sources = n
                .and_then(|n| n.data.as_ref())
                .map(|d| d.sources.clone())
                .unwrap_or_default();
            match sources.as_slice() {
                [] => mochi_i18n::text("ui.desktop_cards.studio.data_objects_all").into(),
                [one] => one.rsplit('/').next().unwrap_or(one).to_owned(),
                [first, ..] => mochi_i18n::message(
                    "ui.desktop_cards.studio.data_objects_count",
                    &[
                        ("name", first.rsplit('/').next().unwrap_or(first).to_owned()),
                        ("count", sources.len().to_string()),
                    ],
                ),
            }
        }
        Command::DisplayStyle(display) => display.label().into(),
        Command::Library => mochi_i18n::text("ui.desktop_cards.studio.library").into(),
        Command::SaveComponent => mochi_i18n::text("ui.desktop_cards.studio.save_component").into(),
        Command::Target => "⌄".into(),
        Command::NarrowCanvas => mochi_i18n::text("ui.desktop_studio_ui.show_canvas").into(),
        Command::NarrowProperties => {
            mochi_i18n::text("ui.desktop_studio_ui.show_properties").into()
        }
        _ => String::new(),
    }
}

mod painting;
pub use painting::paint;
pub fn scroll_picker(s: &mut State, body: Rect, pixels: f32) -> bool {
    if s.studio_editor.picker.is_none() {
        return false;
    }
    let capacity = ((popup(s, body).height() - 44.0) / 32.0).floor().max(1.0) as usize;
    let max = choices(s).len().saturating_sub(capacity);
    s.studio_editor.picker_scroll = if pixels > 0.0 {
        s.studio_editor.picker_scroll.saturating_sub(1)
    } else {
        (s.studio_editor.picker_scroll + 1).min(max)
    };
    true
}
pub fn content_height(s: &State, body: Rect) -> f32 {
    if !show_inspector(s, body) {
        return 0.0;
    }
    let bottom = fields(s, body)
        .iter()
        .map(|(r, _, _)| r.bottom)
        .fold(event_top(s, body) + 220.0, f32::max);
    if selected(s).is_some() {
        bottom + s.options_scroll - inspector(s, body).top
    } else {
        0.0
    }
}

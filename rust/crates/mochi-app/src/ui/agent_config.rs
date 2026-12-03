//! 定义由 mochi_core::ai::agent_config 读取，这里只处理页面状态和布局。

use crate::ui::interaction::{HitList, ScrollState};
use mochi_core::ai::agent_config::{
    AgentConfigService, AgentDefinition, McpServerDefinition, PromptToolDefinition,
    QuickActionDefinition, Selection, SkillDefinition,
};
use std::borrow::Cow;

use super::draw::{Align, DrawCmd, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::{Edges, Rect};
use super::surfaces::{self, ButtonTone};
use super::text::{self, Emphasis};
use super::theme::{self, Palette};
use super::widgets::TextField;

#[path = "agent_update.rs"]
pub mod updates;

/// 五个分区：(id, 标题, 描述, 图标)。顺序与 `sectionMeta` 一致。
pub const SECTIONS: &[(&str, &str, &str, Icon)] = &[
    (
        "agents",
        "ui.agent_config.section.agents.title",
        "ui.agent_config.section.agents.description",
        Icon::BOT,
    ),
    (
        "skills",
        "ui.agent_config.section.skills.title",
        "ui.agent_config.section.skills.description",
        Icon::FILE_CODE2,
    ),
    (
        "tools",
        "ui.agent_config.section.tools.title",
        "ui.agent_config.section.tools.description",
        Icon::SETTINGS2,
    ),
    (
        "mcps",
        "ui.agent_config.section.mcps.title",
        "ui.agent_config.section.mcps.description",
        Icon::NETWORK,
    ),
    (
        "quick-actions",
        "ui.agent_config.section.quick_actions.title",
        "ui.agent_config.section.quick_actions.description",
        Icon::ZAP,
    ),
];

pub fn section_index(id: &str) -> usize {
    SECTIONS.iter().position(|(s, ..)| *s == id).unwrap_or(0)
}

/// 一条定义在页面上要显示的东西。五种定义各自的字段都摊平成 (标签, 值/标签列表)。
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub name: String,
    pub description: String,
    pub source_path: String,
    /// 只读（第三方插件带来的 Skill）：点「打开源文件」改为在资源管理器里定位。
    pub read_only: bool,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    Text { label: String, value: String },
    List { label: String, values: Vec<String> },
}

fn text_field(label: &str, value: impl Into<String>) -> Field {
    Field::Text {
        label: label.to_owned(),
        value: value.into(),
    }
}

fn list_field(label: &str, values: Vec<String>) -> Field {
    Field::List {
        label: label.to_owned(),
        values,
    }
}

fn localized_field_label(label: &str) -> &'static str {
    mochi_i18n::text(label)
}

fn display_value(value: &str) -> Cow<'_, str> {
    match value {
        "all" => Cow::Borrowed(mochi_i18n::text("ui.agent_config.value.all")),
        "true" => Cow::Borrowed(mochi_i18n::text("ui.agent_config.value.enabled")),
        "false" => Cow::Borrowed(mochi_i18n::text("ui.agent_config.value.disabled")),
        key if key.starts_with("ui.") => Cow::Borrowed(mochi_i18n::text(key)),
        _ => Cow::Borrowed(value),
    }
}

fn selection_values(s: &Selection) -> Vec<String> {
    match s {
        Selection::All => vec!["all".to_owned()],
        Selection::List(items) => items.clone(),
    }
}

impl Card {
    fn agent(a: &AgentDefinition) -> Card {
        Card {
            name: a.name.clone(),
            description: a.description.clone().unwrap_or_default(),
            source_path: a.source_path.clone(),
            read_only: false,
            fields: vec![
                text_field(
                    "ui.agent_config.field.skill_routing",
                    a.skill_routing.clone(),
                ),
                text_field(
                    "ui.agent_config.field.execution_mode",
                    a.execution_mode.clone(),
                ),
                text_field(
                    "ui.agent_config.field.follow_up_frequency",
                    a.follow_up_frequency.display_name(),
                ),
                list_field("ui.agent_config.field.skills", a.skills.clone()),
                list_field(
                    "ui.agent_config.field.routable_skills",
                    selection_values(&a.routable_skills),
                ),
                list_field("ui.agent_config.field.tools", selection_values(&a.tools)),
                list_field("ui.agent_config.field.mcps", selection_values(&a.mcps)),
            ],
        }
    }

    fn skill(s: &SkillDefinition) -> Card {
        Card {
            name: s.name.clone(),
            description: s.description.clone().unwrap_or_default(),
            source_path: s.source_path.clone(),
            read_only: false,
            fields: vec![
                list_field("ui.agent_config.field.aliases", s.aliases.clone()),
                list_field("ui.agent_config.field.tools", s.tools.clone()),
                list_field("ui.agent_config.field.mcps", s.mcps.clone()),
                text_field("ui.agent_config.field.source", s.source_path.clone()),
            ],
        }
    }

    fn tool(t: &PromptToolDefinition) -> Card {
        Card {
            name: t.name.clone(),
            description: t.description.clone(),
            source_path: t.source_path.clone(),
            read_only: false,
            fields: vec![
                text_field("ui.agent_config.field.kind", t.kind.clone()),
                text_field("ui.agent_config.field.enabled", t.enabled.to_string()),
                text_field(
                    "ui.agent_config.field.parameters",
                    t.parameters.clone().unwrap_or_default(),
                ),
                text_field("ui.agent_config.field.source", t.source_path.clone()),
            ],
        }
    }

    fn mcp(m: &McpServerDefinition) -> Card {
        Card {
            name: m.name.clone(),
            description: m.description.clone().unwrap_or_default(),
            source_path: m.source_path.clone(),
            read_only: false,
            fields: vec![
                text_field("ui.agent_config.field.transport", m.transport.clone()),
                text_field("ui.agent_config.field.enabled", m.enabled.to_string()),
                text_field(
                    "ui.agent_config.field.command",
                    m.command
                        .clone()
                        .or_else(|| m.url.clone())
                        .unwrap_or_default(),
                ),
                list_field("ui.agent_config.field.args", m.args.clone()),
                list_field("ui.agent_config.field.allowed_tools", m.tools.clone()),
                list_field(
                    "ui.agent_config.field.environment",
                    m.env.keys().cloned().collect(),
                ),
                text_field(
                    "ui.agent_config.field.status",
                    "ui.agent_config.value.not_tested",
                ),
            ],
        }
    }

    fn quick_action(q: &QuickActionDefinition) -> Card {
        Card {
            name: q.name.clone(),
            description: q.description.clone().unwrap_or_default(),
            source_path: q.source_path.clone(),
            read_only: false,
            fields: vec![
                text_field("ui.agent_config.field.id", q.id.clone()),
                text_field("ui.agent_config.field.order", q.order.to_string()),
                text_field("ui.agent_config.field.enabled", q.enabled.to_string()),
                text_field(
                    "ui.agent_config.field.icon",
                    q.icon.clone().unwrap_or_default(),
                ),
                text_field(
                    "ui.agent_config.field.prompt_template",
                    q.prompt_template.replace('\n', " "),
                ),
                text_field("ui.agent_config.field.source", q.source_path.clone()),
            ],
        }
    }
}

/// 五个分区的卡片。
#[derive(Debug, Clone, Default)]
pub struct Data {
    pub sections: Vec<Vec<Card>>,
}

impl Data {
    pub fn load(workspace: &std::path::Path) -> Data {
        let svc = AgentConfigService::new(workspace);
        Data {
            sections: vec![
                svc.load_agents().iter().map(Card::agent).collect(),
                svc.load_skills().iter().map(Card::skill).collect(),
                svc.load_prompt_tools().iter().map(Card::tool).collect(),
                svc.load_mcp_servers().iter().map(Card::mcp).collect(),
                svc.load_quick_actions()
                    .iter()
                    .map(Card::quick_action)
                    .collect(),
            ],
        }
    }

    pub fn cards(&self, section: usize) -> &[Card] {
        self.sections.get(section).map(Vec::as_slice).unwrap_or(&[])
    }
}

/// 「新建」按钮写出的模板：(相对 Agent 配置根的路径, 内容)。`{n}` 由调用方替换成去重后缀。
/// 按当前界面语言返回中文或英文脚手架模板。
pub fn template(section: usize) -> (&'static str, &'static str) {
    match section {
        0 => (
            mochi_i18n::text("ui.agent_config.template.agent.path"),
            mochi_i18n::text("ui.agent_config.template.agent.body"),
        ),
        1 => (
            mochi_i18n::text("ui.agent_config.template.skill.path"),
            mochi_i18n::text("ui.agent_config.template.skill.body"),
        ),
        2 => (
            mochi_i18n::text("ui.agent_config.template.tool.path"),
            mochi_i18n::text("ui.agent_config.template.tool.body"),
        ),
        3 => (
            mochi_i18n::text("ui.agent_config.template.mcp.path"),
            mochi_i18n::text("ui.agent_config.template.mcp.body"),
        ),
        _ => (
            mochi_i18n::text("ui.agent_config.template.quick_action.path"),
            mochi_i18n::text("ui.agent_config.template.quick_action.body"),
        ),
    }
}

// ---------- 左侧导航 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavHit {
    Back,
    Section(usize),
    /// 第 `section` 分区里的第 `index` 条定义。
    Item(usize, usize),
}

#[derive(Debug, Clone, Default)]
pub struct NavLayout {
    pub entries: Vec<(Rect, NavHit)>,
    pub content_height: f32,
    pub body: Rect,
}

impl NavLayout {
    pub fn hit(&self, x: f32, y: f32) -> Option<NavHit> {
        HitList::new(&self.entries)
            .first_at_where(x, y, |hit| *hit == NavHit::Back || self.body.contains(x, y))
            .map(|(_, h)| *h)
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.body.height()).max_offset()
    }
}

const NAV_HEADER: f32 = 96.0;

pub fn nav_layout(area: Rect, data: &Data, scroll: f32) -> NavLayout {
    let mut out = NavLayout::default();
    if area.is_empty() {
        return out;
    }
    out.body = Rect::new(area.left, area.top + NAV_HEADER, area.right, area.bottom);
    out.entries.push((
        Rect::new(
            area.left + 12.0,
            area.top + 12.0,
            area.right - 12.0,
            area.top + 48.0,
        ),
        NavHit::Back,
    ));
    let mut y = out.body.top + 12.0 - scroll;
    let x0 = area.left + 8.0;
    let x1 = area.right - 8.0;
    for (si, _) in SECTIONS.iter().enumerate() {
        out.entries
            .push((Rect::new(x0, y, x1, y + 38.0), NavHit::Section(si)));
        y += 38.0 + 6.0;
        for (ii, _) in data.cards(si).iter().enumerate() {
            out.entries
                .push((Rect::new(x0 + 24.0, y, x1, y + 30.0), NavHit::Item(si, ii)));
            y += 30.0 + 2.0;
        }
        y += 8.0; // mb-2
    }
    out.content_height = y + scroll - (area.top + NAV_HEADER);
    out
}

pub fn paint_nav(
    list: &mut DrawList,
    area: Rect,
    lay: &NavLayout,
    data: &Data,
    active: usize,
    hover: Option<NavHit>,
    p: &Palette,
) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    list.rect(area, p.surface);
    let p = &surfaces::material_palette(p);
    let dark = theme::is_dark(p);
    list.border_right(area, p.border);
    let head = Rect::new(
        area.left + 12.0,
        area.top + 62.0,
        area.right - 12.0,
        area.top + 82.0,
    );
    list.icon_centered(
        Rect::new(head.left, head.top, head.left + 16.0, head.bottom),
        Icon::BOXES,
        16.0,
        p.muted,
    );
    list.text(
        Rect::new(head.left + 24.0, head.top, head.right, head.bottom),
        mochi_i18n::text("ui.agent_config.title"),
        TextStyle::Label,
        p.muted,
    );
    if let Some((back, _)) = lay.entries.iter().find(|(_, hit)| *hit == NavHit::Back) {
        if hover == Some(NavHit::Back) {
            list.rounded_rect_alpha(*back, 6.0, p.foreground, if dark { 0.09 } else { 0.055 });
        }
        list.icon_centered(
            Rect::new(back.left + 8.0, back.top, back.left + 24.0, back.bottom),
            Icon::ARROW_LEFT,
            16.0,
            p.muted,
        );
        list.text(
            Rect::new(back.left + 32.0, back.top, back.right - 8.0, back.bottom),
            mochi_i18n::text("ui.agent_config.back"),
            TextStyle::Label,
            p.foreground,
        );
    }
    list.hline(area.left, area.right, area.top + NAV_HEADER - 1.0, p.border);

    list.push_clip(Rect::new(
        area.left,
        area.top + NAV_HEADER,
        area.right,
        area.bottom,
    ));
    for (r, hit) in &lay.entries {
        if *hit == NavHit::Back {
            continue;
        }
        let is_active_section = matches!(hit, NavHit::Section(si) if *si == active);
        if hover == Some(*hit) && !is_active_section {
            list.rounded_rect_alpha(*r, 6.0, p.foreground, if dark { 0.09 } else { 0.055 });
        }
        match hit {
            NavHit::Back => {}
            NavHit::Section(si) => {
                let (_, title_key, _, icon) = SECTIONS[*si];
                let is_active = *si == active;
                if is_active {
                    list.rounded_rect_alpha(
                        *r,
                        6.0,
                        theme::mix(
                            p.accent,
                            if dark { p.surface_elevated } else { 0xffffff },
                            if dark { 0.22 } else { 0.13 },
                        ),
                        if dark { 0.88 } else { 0.94 },
                    );
                    list.rounded_border(*r, 6.0, theme::mix(p.accent, p.border, 0.45));
                }
                let color = if is_active {
                    p.accent_text()
                } else {
                    p.foreground
                };
                list.icon_centered(
                    Rect::new(r.left + 8.0, r.top, r.left + 24.0, r.bottom),
                    icon,
                    16.0,
                    if is_active { p.accent } else { p.foreground },
                );
                list.text_run(
                    Rect::new(r.left + 32.0, r.top, r.right - 32.0, r.bottom),
                    mochi_i18n::text(title_key),
                    TextStyle::Label,
                    color,
                    Align::Leading,
                    if is_active {
                        Emphasis::Bold
                    } else {
                        Emphasis::None
                    },
                );
                list.text_aligned(
                    Rect::new(r.right - 40.0, r.top, r.right - 8.0, r.bottom),
                    data.cards(*si).len().to_string(),
                    TextStyle::Caption,
                    p.muted,
                    Align::Trailing,
                );
            }
            NavHit::Item(si, ii) => {
                if let Some(card) = data.cards(*si).get(*ii) {
                    list.text(
                        Rect::new(r.left + 8.0, r.top, r.right - 8.0, r.bottom),
                        card.name.clone(),
                        TextStyle::Caption,
                        p.muted,
                    );
                }
            }
        }
    }
    list.pop_clip();
    list.pop_clip();
}

// ---------- 右侧内容 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    UpdateBack,
    UpdatePrevious,
    UpdateNext,
    UpdateApply,
    UpdateSkip,
    UpdateDiffMode,
    Refresh,
    New,
    SectionCard(usize),
    /// 当前分区第 `0` 张卡片的「本页编辑」。
    OpenSource(usize),
    Export(usize),
    TestMcp(usize),
    InstallMcpClients,
    Blank,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    pub body: Rect,
    pub content_height: f32,
    /// 每张卡片的矩形（画边框用）。
    pub cards: Vec<Rect>,
    /// 每个字段框：(卡片下标, 字段下标, 矩形)。
    pub fields: Vec<(usize, usize, Rect)>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries)
            .last_at_where(x, y, |h| {
                (matches!(
                    h,
                    Hit::New
                        | Hit::Refresh
                        | Hit::InstallMcpClients
                        | Hit::UpdateBack
                        | Hit::UpdatePrevious
                        | Hit::UpdateNext
                        | Hit::UpdateApply
                        | Hit::UpdateSkip
                        | Hit::UpdateDiffMode
                ) || self.body.contains(x, y))
            })
            .map(|(_, h)| *h)
    }
    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.body.height()).max_offset()
    }
}

/// 头部：py-4 (16) + max(图标 20, text-lg 28) + mt-1 (4) + text-sm 20 + py-4 (16) + 1 边框
const HEADER_H: f32 = 112.0;
const PAD: f32 = 32.0;
const SECTION_CARD_H: f32 = 92.0;
const FIELD_LABEL_H: f32 = 24.0;
const FIELD_BOX_H: f32 = 44.0;

fn content_area(area: Rect) -> Rect {
    let margin = ((area.width() - 1280.0) / 2.0).max(0.0);
    Rect::new(
        area.left + margin,
        area.top,
        area.right - margin,
        area.bottom,
    )
}

// 字段测量与绘制共用同一套换行几何，保证每个值都能完整显示。
fn badges(values: &[String], width: f32) -> Vec<(Rect, String)> {
    let available = (width - 20.0).max(1.0);
    let mut result = Vec::new();
    let (mut x, mut y) = (10.0, 10.0);
    for value in values {
        let display = display_value(value);
        let natural_width = text::measure(display.as_ref(), TextStyle::Caption).ceil() + 12.0;
        let width = natural_width.min(available);
        if x > 10.0 && x + width > available + 10.0 {
            x = 10.0;
            y += 30.0;
        }
        result.push((
            Rect::new(x, y, x + width, y + 24.0),
            if natural_width <= available {
                display.into_owned()
            } else {
                text::ellipsize(
                    display.as_ref(),
                    TextStyle::Caption,
                    (width - 12.0).max(1.0),
                )
            },
        ));
        x += width + 6.0;
    }
    result
}

fn field_height(field: &Field, width: f32) -> f32 {
    FIELD_LABEL_H
        + match field {
            Field::Text { .. } => FIELD_BOX_H,
            Field::List { values, .. } => badges(values, width)
                .last()
                .map_or(FIELD_BOX_H, |(rect, _)| rect.bottom + 10.0),
        }
}

pub fn layout(area: Rect, data: &Data, section: usize, scroll: f32) -> Layout {
    let area = content_area(area);
    let mut out = Layout::default();
    if area.is_empty() {
        return out;
    }
    let compact = area.width() < 620.0;
    let title_extra = (TextStyle::Display.line_height() - 36.0).max(0.0);
    let header_h = if compact {
        148.0 + title_extra
    } else {
        HEADER_H + title_extra
    };
    let header = Rect::new(area.left, area.top, area.right, area.top + header_h);
    // 右上两个按钮：新建（accent）在最右，刷新在它左边，gap-2
    let new_w = 16.0
        + 6.0
        + text::measure(mochi_i18n::text("ui.agent_config.new"), TextStyle::Label)
        + 24.0;
    let refresh_w = 16.0
        + 6.0
        + text::measure(
            mochi_i18n::text("ui.agent_config.refresh"),
            TextStyle::Label,
        )
        + 24.0;
    let btn_top = header.top
        + if compact {
            100.0 + (TextStyle::Display.line_height() - 36.0).max(0.0)
        } else {
            28.0
        };
    let new_rect = Rect::new(
        header.right - PAD - new_w,
        btn_top,
        header.right - PAD,
        btn_top + 32.0,
    );
    let refresh_rect = Rect::new(
        new_rect.left - 8.0 - refresh_w,
        btn_top,
        new_rect.left - 8.0,
        btn_top + 32.0,
    );
    out.entries.push((refresh_rect, Hit::Refresh));
    out.entries.push((new_rect, Hit::New));
    if section == section_index("mcps") {
        let install_w = (text::measure(
            mochi_i18n::text("ui.agent_config.install_mcp_clients"),
            TextStyle::Label,
        ) + 28.0)
            .max(216.0);
        let install_rect = Rect::new(
            refresh_rect.left - 8.0 - install_w,
            btn_top,
            refresh_rect.left - 8.0,
            btn_top + 32.0,
        );
        out.entries.push((install_rect, Hit::InstallMcpClients));
    }

    let body = Rect::new(area.left, header.bottom, area.right, area.bottom);
    out.body = body;
    out.entries.push((body, Hit::Blank));
    let inner_left = body.left + PAD;
    let inner_right = body.right - PAD;
    let inner_w = (inner_right - inner_left).max(120.0);
    let mut y = body.top + PAD - scroll;

    // 分区卡片：lg 四列（宽 ≥ 1024 时），否则两列
    let cols = if inner_w >= 1000.0 {
        5
    } else if inner_w >= 660.0 {
        3
    } else if inner_w >= 420.0 {
        2
    } else {
        1
    };
    let gap = 12.0;
    let card_w = (inner_w - gap * (cols as f32 - 1.0)) / cols as f32;
    for (si, _) in SECTIONS.iter().enumerate() {
        let col = si % cols;
        let row = si / cols;
        let left = inner_left + col as f32 * (card_w + gap);
        let top = y + row as f32 * (SECTION_CARD_H + gap);
        out.entries.push((
            Rect::new(left, top, left + card_w, top + SECTION_CARD_H),
            Hit::SectionCard(si),
        ));
    }
    let rows = SECTIONS.len().div_ceil(cols);
    y += rows as f32 * SECTION_CARD_H + (rows as f32 - 1.0) * gap + 32.0;

    // 定义卡片
    let cards = data.cards(section);
    if cards.is_empty() {
        // 虚线空态框 p-8：32 + 20 + 32
        out.cards
            .push(Rect::new(inner_left, y, inner_right, y + 84.0));
        y += 84.0;
    }
    for (ci, card) in cards.iter().enumerate() {
        let top = y;
        let mut cy = top + 24.0;
        // 标题 20 + mt-1 + 描述 16（长描述按一行截）；右侧按钮 px-2 py-1 text-xs → 24 高
        let open_w = text::measure(
            mochi_i18n::text("ui.agent_config.open_source"),
            TextStyle::Caption,
        ) + 16.0
            + 2.0;
        out.entries.push((
            Rect::new(
                inner_right - 24.0 - open_w,
                cy,
                inner_right - 24.0,
                cy + 32.0,
            ),
            Hit::OpenSource(ci),
        ));
        if section == 0 {
            out.entries.push((
                Rect::new(
                    inner_right - 36.0 - open_w - 72.0,
                    cy,
                    inner_right - 36.0 - open_w,
                    cy + 32.0,
                ),
                Hit::Export(ci),
            ));
        }
        if section == 3 {
            out.entries.push((
                Rect::new(
                    inner_right - 36.0 - open_w - 72.0,
                    cy,
                    inner_right - 36.0 - open_w,
                    cy + 32.0,
                ),
                Hit::TestMcp(ci),
            ));
        }
        cy += 20.0 + 8.0 + 16.0 + 24.0;
        let field_cols = if inner_w >= 760.0 { 2usize } else { 1 };
        let field_gap = 20.0;
        let field_w = (inner_w - 48.0 - field_gap * (field_cols - 1) as f32) / field_cols as f32;
        for (row, fields) in card.fields.chunks(field_cols).enumerate() {
            let row_height = fields
                .iter()
                .map(|field| field_height(field, field_w))
                .fold(0.0, f32::max);
            for (col, field) in fields.iter().enumerate() {
                let left = inner_left + 24.0 + col as f32 * (field_w + field_gap);
                out.fields.push((
                    ci,
                    row * field_cols + col,
                    Rect::new(left, cy, left + field_w, cy + field_height(field, field_w)),
                ));
            }
            cy += row_height + field_gap;
        }
        let bottom = cy + 4.0;
        out.cards
            .push(Rect::new(inner_left, top, inner_right, bottom));
        y = bottom + 28.0;
    }
    out.content_height = (y + scroll) - body.top + PAD;
    out
}

pub struct Model<'a> {
    pub data: &'a Data,
    pub section: usize,
    pub loading: bool,
    pub error: Option<&'a str>,
    pub hover: Option<Hit>,
}

pub fn paint(list: &mut DrawList, area: Rect, lay: &Layout, m: &Model, scroll: f32, p: &Palette) {
    if area.is_empty() {
        return;
    }
    let _ = scroll;
    list.push_clip(area);
    list.rect(area, p.area_main_default);
    let p = &surfaces::material_palette(p);
    let dark = theme::is_dark(p);
    let area = content_area(area);

    let (_, title_key, description_key, icon) = SECTIONS[m.section.min(SECTIONS.len() - 1)];
    let title = mochi_i18n::text(title_key);
    let description = mochi_i18n::text(description_key);
    let header = Rect::new(area.left, area.top, area.right, lay.body.top);
    let title_top = header.top + 28.0;
    let title_height = TextStyle::Display.line_height().max(36.0);
    let title_right = if area.width() < 620.0 {
        area.right - PAD
    } else {
        area.right - 228.0
    };
    list.icon_centered(
        Rect::new(
            header.left + PAD,
            title_top,
            header.left + PAD + 20.0,
            title_top + 28.0,
        ),
        icon,
        20.0,
        p.muted,
    );
    list.text_run(
        Rect::new(
            header.left + PAD + 28.0,
            title_top,
            title_right,
            title_top + title_height,
        ),
        title,
        TextStyle::Display,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    list.text(
        Rect::new(
            header.left + PAD,
            title_top + (44.0_f32).max(title_height + 8.0),
            header.right - PAD,
            title_top + (44.0_f32).max(title_height + 8.0) + 20.0,
        ),
        description,
        TextStyle::Caption,
        p.muted,
    );
    list.hline(
        header.left + PAD,
        header.right - PAD,
        header.bottom - 1.0,
        p.border,
    );
    for (r, hit) in &lay.entries {
        match hit {
            Hit::Refresh => surfaces::page_button(
                list,
                *r,
                Some(Icon::REFRESH_CW),
                if m.loading {
                    mochi_i18n::text("ui.agent_config.refreshing")
                } else {
                    mochi_i18n::text("ui.agent_config.refresh")
                },
                ButtonTone::Secondary,
                m.hover == Some(Hit::Refresh),
                false,
                p,
            ),
            Hit::InstallMcpClients => surfaces::button(
                list,
                *r,
                None,
                mochi_i18n::text("ui.agent_config.install_mcp_clients"),
                ButtonTone::Secondary,
                m.hover == Some(Hit::InstallMcpClients),
                false,
                p,
            ),
            Hit::New => surfaces::page_button(
                list,
                *r,
                Some(Icon::PLUS),
                mochi_i18n::text("ui.agent_config.new"),
                ButtonTone::SolidAccent,
                m.hover == Some(Hit::New),
                false,
                p,
            ),
            _ => {}
        }
    }

    list.push_clip(lay.body);
    for (r, hit) in &lay.entries {
        let Hit::SectionCard(si) = hit else { continue };
        let (_, s_title_key, s_desc_key, s_icon) = SECTIONS[*si];
        let s_title = mochi_i18n::text(s_title_key);
        let s_desc = mochi_i18n::text(s_desc_key);
        let active = *si == m.section;
        surfaces::card_box(list, *r, 8.0, m.hover == Some(*hit), active, p);
        let row = Rect::new(r.left + 12.0, r.top + 12.0, r.right - 12.0, r.top + 32.0);
        list.icon_centered(
            Rect::new(row.left, row.top, row.left + 16.0, row.bottom),
            s_icon,
            16.0,
            if active { p.accent } else { p.muted },
        );
        list.text_run(
            Rect::new(row.left + 24.0, row.top, row.right - 32.0, row.bottom),
            s_title,
            TextStyle::Label,
            if active {
                p.accent_text()
            } else {
                p.foreground
            },
            Align::Leading,
            Emphasis::Bold,
        );
        list.text_aligned(
            Rect::new(row.right - 40.0, row.top, row.right, row.bottom),
            m.data.cards(*si).len().to_string(),
            TextStyle::Caption,
            p.muted,
            Align::Trailing,
        );
        // 描述最多两行（line-clamp-2）
        let desc_area = Rect::new(
            row.left,
            row.bottom + 4.0,
            row.right,
            row.bottom + 4.0 + 32.0,
        );
        let wrapped = text::wrap_runs(
            &[text::Run::plain(s_desc)],
            TextStyle::Caption,
            desc_area.width(),
        );
        for (li, line) in wrapped.iter().take(2).enumerate() {
            let s: String = line.iter().map(|r| r.text.as_str()).collect();
            let ly = desc_area.top + li as f32 * 16.0;
            list.text(
                Rect::new(desc_area.left, ly, desc_area.right, ly + 16.0),
                text::ellipsize(&s, TextStyle::Caption, desc_area.width()),
                TextStyle::Caption,
                p.muted,
            );
        }
    }

    if let Some(err) = m.error {
        let first = lay.cards.first().copied().unwrap_or(lay.body);
        let r = Rect::new(
            first.left,
            first.top - 16.0 - 44.0,
            first.right,
            first.top - 16.0,
        );
        list.rounded_rect_alpha(
            r,
            surfaces::CONTROL_RADIUS,
            theme::mix(
                p.danger,
                if dark { p.surface_elevated } else { 0xffffff },
                0.12,
            ),
            if dark { 0.88 } else { 0.94 },
        );
        list.rounded_border(
            r,
            surfaces::CONTROL_RADIUS,
            theme::mix(p.danger, p.border, 0.45),
        );
        list.text(
            Rect::new(r.left + 12.0, r.top + 12.0, r.right - 12.0, r.bottom - 12.0),
            err.to_owned(),
            TextStyle::Label,
            p.danger,
        );
    }

    let cards = m.data.cards(m.section);
    if cards.is_empty() && !m.loading {
        if let Some(r) = lay.cards.first() {
            surfaces::card_box(list, *r, surfaces::SECTION_RADIUS, false, false, p);
            list.text_aligned(
                *r,
                mochi_i18n::text("ui.agent_config.empty"),
                TextStyle::Label,
                p.muted,
                Align::Center,
            );
        }
    }
    for (ci, card) in cards.iter().enumerate() {
        let Some(r) = lay.cards.get(ci) else { break };
        surfaces::card_box(
            list,
            r.inset(Edges::xy(0.0, 2.0)),
            surfaces::SECTION_RADIUS,
            false,
            false,
            p,
        );
        let title_rect = Rect::new(
            r.left + 24.0,
            r.top + 24.0,
            r.right
                - 24.0
                - if matches!(m.section, 0 | 3) {
                    196.0
                } else {
                    120.0
                },
            r.top + 44.0,
        );
        list.text_run(
            title_rect,
            text::ellipsize(&card.name, TextStyle::Label, title_rect.width()),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            Emphasis::Bold,
        );
        let desc = if card.description.is_empty() {
            mochi_i18n::text("ui.agent_config.description_missing").to_owned()
        } else {
            card.description.clone()
        };
        list.text(
            Rect::new(
                title_rect.left,
                title_rect.bottom + 4.0,
                title_rect.right,
                title_rect.bottom + 20.0,
            ),
            text::ellipsize(&desc, TextStyle::Caption, title_rect.width()),
            TextStyle::Caption,
            p.muted,
        );
        if let Some((br, _)) = lay.entries.iter().find(|(_, h)| *h == Hit::OpenSource(ci)) {
            surfaces::button(
                list,
                *br,
                None,
                mochi_i18n::text("ui.agent_config.edit_here"),
                ButtonTone::Secondary,
                m.hover == Some(Hit::OpenSource(ci)),
                false,
                p,
            );
        }
        if let Some((br, _)) = lay.entries.iter().find(|(_, h)| *h == Hit::Export(ci)) {
            surfaces::button(
                list,
                *br,
                None,
                mochi_i18n::text("ui.agent_config.export_zip"),
                ButtonTone::Secondary,
                m.hover == Some(Hit::Export(ci)),
                false,
                p,
            );
        }
        if let Some((br, _)) = lay.entries.iter().find(|(_, h)| *h == Hit::TestMcp(ci)) {
            surfaces::button(
                list,
                *br,
                None,
                mochi_i18n::text("ui.agent_config.test_connection"),
                ButtonTone::Secondary,
                m.hover == Some(Hit::TestMcp(ci)),
                false,
                p,
            );
        }
        for (fci, fi, fr) in &lay.fields {
            if *fci != ci {
                continue;
            }
            let Some(field) = card.fields.get(*fi) else {
                continue;
            };
            let label_rect = Rect::new(fr.left, fr.top, fr.right, fr.top + 16.0);
            let box_rect = Rect::new(fr.left, fr.top + FIELD_LABEL_H, fr.right, fr.bottom);
            match field {
                Field::Text { label, value } => {
                    list.text_run(
                        label_rect,
                        localized_field_label(label),
                        TextStyle::Caption,
                        p.muted,
                        Align::Leading,
                        Emphasis::Bold,
                    );
                    surfaces::input_well(list, box_rect, false, false, p);
                    list.push_clip(box_rect);
                    list.text(
                        Rect::new(
                            box_rect.left + 8.0,
                            box_rect.top + 7.0,
                            box_rect.right - 8.0,
                            box_rect.bottom - 7.0,
                        ),
                        display_value(value).into_owned(),
                        TextStyle::Label,
                        p.foreground,
                    );
                    list.pop_clip();
                }
                Field::List { label, values } => {
                    list.text_run(
                        label_rect,
                        label.clone(),
                        TextStyle::Caption,
                        p.muted,
                        Align::Leading,
                        Emphasis::Bold,
                    );
                    surfaces::input_well(list, box_rect, false, false, p);
                    list.push_clip(box_rect);
                    if values.is_empty() {
                        list.text(
                            Rect::new(
                                box_rect.left + 10.0,
                                box_rect.top + 7.0,
                                box_rect.right - 8.0,
                                box_rect.bottom - 7.0,
                            ),
                            mochi_i18n::text("ui.agent_config.undefined"),
                            TextStyle::Caption,
                            p.muted,
                        );
                    } else {
                        for (rect, label) in badges(values, box_rect.width()) {
                            let badge = Rect::new(
                                box_rect.left + rect.left,
                                box_rect.top + rect.top,
                                box_rect.left + rect.right,
                                box_rect.top + rect.bottom,
                            );
                            list.rounded_rect_alpha(
                                badge,
                                4.0,
                                p.foreground,
                                if dark { 0.09 } else { 0.055 },
                            );
                            list.rounded_border(
                                badge,
                                4.0,
                                surfaces::control_border_color(p, false),
                            );
                            list.text_aligned(
                                badge,
                                label,
                                TextStyle::Caption,
                                p.foreground,
                                Align::Center,
                            );
                        }
                    }
                    list.pop_clip();
                }
            }
        }
    }
    list.pop_clip();
    list.pop_clip();
}

/// 在防壁纸穿透的 `input_well` 底槽之上绘制多行源码编辑框，剥离 `paint_multiline` 自带的实心底板。
pub fn paint_source_field(
    field: &mut TextField,
    list: &mut DrawList,
    area: Rect,
    focused: bool,
    p: &Palette,
) {
    surfaces::input_well(list, area, focused, false, p);
    let cmd_start = list.cmds().len();
    field.paint_multiline(list, area, focused, p);
    let outer_ring = area.inset(Edges::xy(-1.0, -1.0));
    list.commands_mut()
        .drain(cmd_start..)
        .collect::<Vec<_>>()
        .into_iter()
        .for_each(|cmd| {
            let is_field_box = matches!(
                &cmd,
                DrawCmd::Surface { rect, .. }
                    | DrawCmd::RoundedRect { rect, .. }
                    | DrawCmd::RoundedBorder { rect, .. }
                    if *rect == area || *rect == outer_ring
            );
            if !is_field_box {
                list.commands_mut().push(cmd);
            }
        });
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod template_locale_tests {
    use super::*;

    #[test]
    fn agent_templates_follow_active_locale_for_skill_tool_and_mcp_scaffolding() {
        mochi_i18n::with_locale("zh-CN", || {
            for section in 0..5 {
                let (path, body) = template(section);
                assert!(path.contains("{n}"));
                assert!(body.starts_with("---\n"));
            }
            assert!(template(1).1.contains("## 输入约定"));
            assert!(template(2).1.contains("name: 自定义工具"));
            assert!(template(3).1.contains("name: 自定义 MCP"));
        });
        mochi_i18n::with_locale("en", || {
            for section in 0..5 {
                let (path, body) = template(section);
                assert!(path.contains("{n}"));
                assert!(body.starts_with("---\n"));
            }
            assert!(template(1).1.contains("## Input Contract"));
            assert!(template(2).1.contains("name: Custom Tool"));
            assert!(template(3).1.contains("name: Custom MCP"));
        });
    }
}

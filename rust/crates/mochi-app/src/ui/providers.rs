//! AIProviderSettings：多提供商列表、选择、编辑与显式连接测试。
use super::{
    draw::{Align, DrawList, TextStyle},
    layout::Rect,
    text,
    theme::Palette,
    widgets::{FieldLook, TextField},
};
use crate::ui::interaction::{HitList, ScrollState};
use mochi_core::ai::models::AiProvider;
mod interaction;
#[cfg(test)]
mod preset_tests;
pub const LABELS: [&str; 4] = [
    "ui.providers.field.name",
    "ui.providers.field.base_url",
    "ui.providers.field.model",
    "ui.providers.field.api_key",
];
pub const OPENAI_PROTOCOL: &str = "openai-completions";
pub const ANTHROPIC_PROTOCOL: &str = "anthropic-messages";
pub const CODEX_PROTOCOL: &str = mochi_core::ai::models::CODEX_SUBSCRIPTION_PROTOCOL;
pub const CLAUDE_CODE_PROTOCOL: &str = mochi_core::ai::models::CLAUDE_CODE_PROTOCOL;
pub const GROK_CLI_PROTOCOL: &str = mochi_core::ai::models::GROK_CLI_PROTOCOL;
pub const OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
pub const OPENAI_DEFAULT_MODEL: &str = "gpt-4";
pub const ANTHROPIC_BASE_URL: &str = "https://api.anthropic.com/v1";
pub const ANTHROPIC_DEFAULT_MODEL: &str = "claude-sonnet-5";

/// 原生请求服务支持的协议。此列表应保持精简：
/// 上游预设可能还会提供其他协议，但若在此选择这些协议，
/// 已保存的服务方就会在请求层尚未支持时
/// 看起来仍可用。
pub const PROTOCOLS: [(&str, &str); 5] = [
    (OPENAI_PROTOCOL, "ui.providers.protocol.openai"),
    (ANTHROPIC_PROTOCOL, "ui.providers.protocol.anthropic"),
    (CODEX_PROTOCOL, "ui.providers.protocol.codex_subscription"),
    (CLAUDE_CODE_PROTOCOL, "ui.providers.protocol.claude_code"),
    (GROK_CLI_PROTOCOL, "ui.providers.protocol.grok_cli"),
];
/// 自定义 HTTP API 表单可选的协议；CLI 提供方由下方固定的本地 Agent 卡片管理。
pub const API_PROTOCOLS: [(&str, &str); 2] = [
    (OPENAI_PROTOCOL, "ui.providers.protocol.openai"),
    (ANTHROPIC_PROTOCOL, "ui.providers.protocol.anthropic"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalAgent {
    pub protocol: String,
    pub name: String,
    /// `None`：正在检测；`Some(false)`：未安装；`Some(true)`：已安装。
    pub installed: Option<bool>,
    /// 可选的诊断信息。为空时由界面根据 `installed` 显示默认状态。
    pub status: String,
    /// Semantic styling for status messages; UI behavior never inspects text.
    pub status_tone: StatusTone,
    pub testing: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StatusTone {
    #[default]
    Neutral,
    Success,
    Error,
}

impl StatusTone {
    fn color(self, p: &Palette) -> u32 {
        match self {
            StatusTone::Neutral => p.muted,
            StatusTone::Success => p.accent,
            StatusTone::Error => p.danger,
        }
    }
}

pub fn default_local_agents() -> Vec<LocalAgent> {
    [
        (CODEX_PROTOCOL, "Codex"),
        (CLAUDE_CODE_PROTOCOL, "Claude Code"),
        (GROK_CLI_PROTOCOL, "Grok"),
    ]
    .into_iter()
    .map(|(protocol, name)| LocalAgent {
        protocol: protocol.to_owned(),
        name: name.to_owned(),
        installed: None,
        status: String::new(),
        status_tone: StatusTone::Neutral,
        testing: false,
    })
    .collect()
}

pub fn protocol_label(protocol: &str) -> &'static str {
    PROTOCOLS
        .iter()
        .find_map(|(value, key)| (*value == protocol).then_some(mochi_i18n::text(key)))
        .unwrap_or_else(|| mochi_i18n::text("ui.providers.protocol.unknown"))
}

pub fn is_codex_protocol(protocol: &str) -> bool {
    protocol == CODEX_PROTOCOL
}

pub fn is_cli_protocol(protocol: &str) -> bool {
    matches!(
        protocol,
        CODEX_PROTOCOL | CLAUDE_CODE_PROTOCOL | GROK_CLI_PROTOCOL
    )
}

fn permission_label(action: mochi_core::ai::permission::AiToolAction) -> &'static str {
    mochi_i18n::text(match action {
        mochi_core::ai::permission::AiToolAction::ReadFile => "ui.providers.permission.read_file",
        mochi_core::ai::permission::AiToolAction::WriteFile => "ui.providers.permission.write_file",
        mochi_core::ai::permission::AiToolAction::DeleteFile => {
            "ui.providers.permission.delete_file"
        }
        mochi_core::ai::permission::AiToolAction::ExecuteCommand => {
            "ui.providers.permission.execute_command"
        }
        mochi_core::ai::permission::AiToolAction::NetworkAccess => {
            "ui.providers.permission.network_access"
        }
        mochi_core::ai::permission::AiToolAction::ModifySettings => {
            "ui.providers.permission.modify_settings"
        }
    })
}

fn normalized_protocol(protocol: &str) -> String {
    if protocol.trim().is_empty() {
        OPENAI_PROTOCOL.into()
    } else {
        protocol.into()
    }
}

pub struct Form {
    pub original: AiProvider,
    pub editing_existing: bool,
    pub id: String,
    pub fields: Vec<TextField>,
    pub protocol: String,
    pub stream: bool,
    pub focus: usize,
    pub preset: Option<usize>,
}
impl Form {
    pub fn new(p: AiProvider) -> Self {
        let original = p.clone();
        let fields = [p.name, p.base_url, p.model, p.api_key]
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let mut f = TextField::localized(LABELS[i]);
                f.set_text(&s);
                f.style = TextStyle::Label;
                f
            })
            .collect();
        Self {
            original,
            editing_existing: false,
            id: p.id,
            fields,
            protocol: normalized_protocol(&p.protocol),
            stream: p.stream,
            focus: 0,
            preset: None,
        }
    }
    pub fn value(&self) -> AiProvider {
        AiProvider {
            id: self.id.clone(),
            name: self.fields[0].text().trim().into(),
            base_url: self.fields[1].text().trim().into(),
            model: self.fields[2].text().trim().into(),
            // CLI providers use their own local authentication. Never serialize
            // a previously entered HTTP API key with one of them.
            api_key: if self.is_cli() {
                String::new()
            } else {
                self.fields[3].text().into()
            },
            protocol: normalized_protocol(&self.protocol),
            stream: self.stream,
        }
    }

    pub fn is_codex(&self) -> bool {
        is_codex_protocol(&self.protocol)
    }

    pub fn is_cli(&self) -> bool {
        is_cli_protocol(&self.protocol)
    }

    pub fn visible_fields(&self) -> usize {
        if self.is_cli() {
            3
        } else {
            LABELS.len()
        }
    }

    pub fn field_label(&self, index: usize) -> &'static str {
        if self.is_cli() {
            match index {
                0 => mochi_i18n::text("ui.providers.field.name"),
                1 => mochi_i18n::text("ui.providers.field.cli_path"),
                2 => mochi_i18n::text("ui.providers.field.cli_model"),
                _ => "",
            }
        } else {
            LABELS
                .get(index)
                .map(|key| mochi_i18n::text(key))
                .unwrap_or("")
        }
    }

    pub fn apply_protocol(&mut self, protocol: &str) -> bool {
        if !PROTOCOLS.iter().any(|(value, _)| *value == protocol) {
            return false;
        }
        let previous = normalized_protocol(&self.protocol);
        if previous == protocol {
            self.focus = if is_cli_protocol(protocol) { 2 } else { 3 };
            return true;
        }
        // 用户更改协议时，让内置的“新建服务方”默认值仍然实用，
        // 同时保留用户已经填写的端点和模型
        // 不变。
        let base_url = self.fields[1].text().trim();
        let model = self.fields[2].text().trim();
        let mut endpoint_changed = false;
        if previous == OPENAI_PROTOCOL
            && protocol == ANTHROPIC_PROTOCOL
            && base_url == OPENAI_BASE_URL
            && model == OPENAI_DEFAULT_MODEL
        {
            self.fields[1].set_text(ANTHROPIC_BASE_URL);
            self.fields[2].set_text(ANTHROPIC_DEFAULT_MODEL);
            endpoint_changed = true;
        } else if previous == ANTHROPIC_PROTOCOL
            && protocol == OPENAI_PROTOCOL
            && base_url == ANTHROPIC_BASE_URL
            && model == ANTHROPIC_DEFAULT_MODEL
        {
            self.fields[1].set_text(OPENAI_BASE_URL);
            self.fields[2].set_text(OPENAI_DEFAULT_MODEL);
            endpoint_changed = true;
        } else if is_cli_protocol(protocol) && !is_cli_protocol(&previous) {
            // HTTP endpoint and model values do not belong in a local CLI
            // provider. Do not carry them into the executable/model fields.
            self.fields[1].set_text("");
            self.fields[2].set_text("");
            self.fields[3].set_text("");
            endpoint_changed = true;
        } else if is_cli_protocol(&previous) && is_cli_protocol(protocol) {
            // Executable paths and model identifiers are specific to the CLI
            // provider. Switching between two CLIs starts with safe defaults.
            self.fields[1].set_text("");
            self.fields[2].set_text("");
            self.fields[3].set_text("");
            endpoint_changed = true;
        } else if is_cli_protocol(&previous) && !is_cli_protocol(protocol) {
            // A CLI executable path is not an HTTP base URL; switching back
            // starts from the selected HTTP protocol's safe built-in defaults.
            let (base_url, model) = if protocol == ANTHROPIC_PROTOCOL {
                (ANTHROPIC_BASE_URL, ANTHROPIC_DEFAULT_MODEL)
            } else {
                (OPENAI_BASE_URL, OPENAI_DEFAULT_MODEL)
            };
            self.fields[1].set_text(base_url);
            self.fields[2].set_text(model);
            self.fields[3].set_text("");
            endpoint_changed = true;
        }
        if endpoint_changed {
            self.fields[3].set_text("");
        }
        self.protocol = protocol.into();
        self.preset = None;
        self.focus = if is_cli_protocol(&self.protocol) {
            2
        } else {
            3
        };
        true
    }

    pub fn preset_label(&self) -> String {
        let Some(p) = self
            .preset
            .and_then(|i| mochi_core::ai::provider_presets::all().get(i))
        else {
            return format!("{}  ▾", mochi_i18n::text("ui.providers.preset.custom"));
        };
        let edited = self.fields[0].text().trim() != p.name
            || self.fields[1].text().trim() != p.base_url
            || self.fields[2].text().trim() != p.model
            || normalized_protocol(&self.protocol) != p.protocol;
        let name = if edited {
            mochi_i18n::message("ui.providers.preset.modified", &[("name", p.name.clone())])
        } else {
            p.name.clone()
        };
        format!("{name}  ▾")
    }
    pub fn apply_preset(&mut self, index: Option<usize>) -> bool {
        let Some(index) = index else {
            self.preset = None;
            return true;
        };
        let Some(p) = mochi_core::ai::provider_presets::all()
            .get(index)
            .filter(|p| p.supported)
        else {
            return false;
        };
        // 应用预设可能会将表单切换到另一个服务。端点或协议范围发生变化时，
        // 应清除密钥；如果用户只切换协议，
        // 而端点不变，则保留该端点对应的密钥。
        if self.fields[1].text().trim().trim_end_matches('/') != p.base_url.trim_end_matches('/')
            || normalized_protocol(&self.protocol) != p.protocol
        {
            self.fields[3].set_text("");
        }
        for (field, value) in self.fields.iter_mut().zip([&p.name, &p.base_url, &p.model]) {
            field.set_text(value);
        }
        self.protocol = normalized_protocol(&p.protocol);
        self.preset = Some(index);
        self.focus = 3;
        true
    }
    pub fn merge_edited_fields(&self, mut current: AiProvider) -> AiProvider {
        let edited = self.value();
        let endpoint_changed = edited.base_url != self.original.base_url;
        if edited.name != self.original.name {
            current.name = edited.name;
        }
        if edited.base_url != self.original.base_url {
            current.base_url = edited.base_url;
        }
        if edited.model != self.original.model {
            current.model = edited.model;
        }
        if edited.protocol != normalized_protocol(&self.original.protocol) {
            current.protocol = edited.protocol.clone();
        }
        if edited.api_key != self.original.api_key || endpoint_changed {
            current.api_key = edited.api_key;
        }
        if edited.stream != self.original.stream {
            current.stream = edited.stream;
        }
        current
    }
}
pub struct State {
    pub interaction: interaction::Interaction,
    pub actions: mochi_core::ai::permission::ActionPermissions,
    pub inline_enabled: bool,
    pub all: Vec<AiProvider>,
    pub selected: Option<String>,
    pub form: Option<Form>,
    pub loaded: bool,
    pub scroll: f32,
    pub status: String,
    /// Semantic styling for the provider status message.
    pub status_tone: StatusTone,
    /// 已保存的服务方正在进行连接测试。将此状态放入界面数据中，
    /// 可让同一个按钮明确变为“取消”操作。
    pub test_provider_id: Option<String>,
    /// 服务方表单正在加载实际返回的 `/models` 列表。
    pub models_provider_id: Option<String>,
    /// 固定的本机 CLI Agent 状态，顺序由 `default_local_agents()` 定义。
    pub local_agents: Vec<LocalAgent>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            interaction: interaction::Interaction::default(),
            actions: mochi_core::ai::permission::ActionPermissions::default(),
            inline_enabled: false,
            all: Vec::new(),
            selected: None,
            form: None,
            loaded: false,
            scroll: 0.0,
            status: String::new(),
            status_tone: StatusTone::Neutral,
            test_provider_id: None,
            models_provider_id: None,
            local_agents: default_local_agents(),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Options,
    AgentLogs,
    Permission(usize),
    ToggleInline,
    Add,
    Select(usize),
    Edit(usize),
    Delete(usize),
    Test(usize),
    Field(usize),
    Stream,
    Save,
    Cancel,
    /// 为当前服务方获取或取消模型列表请求。
    Models,
    /// 选择服务方使用的传输协议。
    Protocol,
    Preset,
    LocalAgentSelect(usize),
    LocalAgentTest(usize),
    LocalAgentDetect,
}
#[derive(Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    pub title: Rect,
    pub body: Rect,
    pub height: f32,
    pub rows: Vec<(Rect, usize)>,
    pub local_agent_rows: Vec<(Rect, usize)>,
    pub local_agent_buttons: Vec<(Rect, Hit)>,
    /// 表单完整卡片范围，供应用滚动到新建/编辑表单。
    pub form_card: Option<Rect>,
    pub permissions_heading: Option<Rect>,
    pub local_agents_heading: Option<Rect>,
    pub api_heading: Option<Rect>,
    pub api_list_heading: Option<Rect>,
    pub empty: Option<Rect>,
    /// 模型字段中的子控件。它不放在 `entries` 中，
    /// 这样布局重叠测试就能清晰描述字段控件。
    pub model_button: Option<Rect>,
    pub scrollbar_track: Rect,
    pub scrollbar_thumb: Rect,
}
impl Layout {
    pub fn scrollbar_hotzone(&self) -> Rect {
        super::settings::scrollbar_hotzone(self.scrollbar_track)
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if self
            .model_button
            .is_some_and(|r| r.contains(x, y) && self.body.contains(x, y))
        {
            return Some(Hit::Models);
        }
        HitList::new(&self.entries)
            .last_at_where(x, y, |h| {
                (matches!(h, Hit::Add | Hit::Options | Hit::AgentLogs) || self.body.contains(x, y))
            })
            .map(|(_, h)| *h)
    }
    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.height, self.body.height()).max_offset()
    }
    pub fn field(&self, i: usize) -> Option<Rect> {
        HitList::new(&self.entries).first_rect(&Hit::Field(i))
    }
}
fn button_rows(
    hits: &[Hit],
    left: f32,
    top: f32,
    width: f32,
    size: [f32; 2],
    gap: f32,
) -> (Vec<(Rect, Hit)>, f32) {
    let columns = (((width + gap) / (size[0] + gap)).floor() as usize).clamp(1, hits.len());
    let button_width = size[0].min(width);
    let entries = hits
        .iter()
        .enumerate()
        .map(|(i, hit)| {
            let x = left + (i % columns) as f32 * (button_width + gap);
            let y = top + (i / columns) as f32 * (size[1] + gap);
            (Rect::from_size(x, y, button_width, size[1]), *hit)
        })
        .collect();
    let rows = hits.len().div_ceil(columns);
    (entries, rows as f32 * (size[1] + gap) - gap)
}

fn local_agent_action_rects(card: Rect) -> (Rect, Rect) {
    if card.width() >= 248.0 {
        let inner_left = card.left + 12.0;
        let inner_right = card.right - 12.0;
        let gap = 8.0;
        let button_width = ((inner_right - inner_left - gap) / 2.0).max(0.0);
        let top = card.bottom - 44.0;
        (
            Rect::new(inner_left, top, inner_left + button_width, top + 32.0),
            Rect::new(
                inner_left + button_width + gap,
                top,
                inner_right,
                top + 32.0,
            ),
        )
    } else {
        let left = card.left + 8.0_f32.min(card.width() / 4.0);
        let right = card.right - 8.0_f32.min(card.width() / 4.0);
        let width = (right - left).max(0.0);
        let select_top = card.bottom - 82.0;
        let test_top = card.bottom - 42.0;
        (
            Rect::new(left, select_top, left + width, select_top + 32.0),
            Rect::new(left, test_top, right, test_top + 32.0),
        )
    }
}

fn selected_local_agent(s: &State, agent: &LocalAgent) -> bool {
    let Some(selected_id) = s.selected.as_deref() else {
        return false;
    };
    s.all.iter().any(|provider| {
        provider.id == selected_id
            && provider.protocol == agent.protocol
            && provider.is_cli_backend()
    })
}

fn paint_checkbox(
    list: &mut DrawList,
    interaction: &mut interaction::Interaction,
    rect: Rect,
    hit: Hit,
    label: &str,
    checked: bool,
    p: &Palette,
) {
    let hovered = interaction.hover == Some(hit);
    list.rounded_rect(
        rect,
        super::theme::RADIUS_CONTROL,
        if hovered {
            p.hover_background()
        } else {
            p.surface
        },
    );
    list.rounded_border(
        rect,
        super::theme::RADIUS_CONTROL,
        if hovered {
            p.selection_border()
        } else {
            p.border
        },
    );
    let box_size = 16.0_f32.min(rect.height() - 8.0).max(12.0);
    let box_rect = Rect::from_size(
        rect.left + 12.0,
        rect.top + (rect.height() - box_size) / 2.0,
        box_size,
        box_size,
    );
    list.checkbox(box_rect, checked, p);
    list.text(
        Rect::new(rect.left + 36.0, rect.top, rect.right - 8.0, rect.bottom),
        text::ellipsize(label, TextStyle::Caption, (rect.width() - 46.0).max(0.0)),
        TextStyle::Caption,
        p.foreground,
    );
}

fn paint_disabled_agent_button(list: &mut DrawList, rect: Rect, label: &str, p: &Palette) {
    list.rounded_rect(rect, super::theme::RADIUS_CONTROL, p.surface_muted);
    list.rounded_border(rect, super::theme::RADIUS_CONTROL, p.border);
    list.text_aligned(rect, label, TextStyle::Tiny, p.muted, Align::Center);
}

pub fn layout(s: &State, area: Rect) -> Layout {
    layout_with_header_inset(s, area, 0.0)
}

pub fn layout_in_modal(s: &State, area: Rect) -> Layout {
    layout_with_header_inset(s, area, 36.0)
}

fn layout_with_header_inset(s: &State, area: Rect, header_right_inset: f32) -> Layout {
    if area.is_empty() {
        return Layout::default();
    }
    // 打开 AI 设置后，两个侧栏之间可能只剩 124 DIP。
    // 所有操作都要放在这段宽度内；超出的垂直内容可滚动查看。
    let padding = if area.width() >= 420.0 {
        ((area.width() - 800.0) * 0.5).max(24.0)
    } else {
        24.0_f32.min((area.width() - 104.0).max(0.0) / 2.0)
    };
    let left = area.left + padding;
    let right = area.right - padding;
    let width = right - left;
    let header_actions = [Hit::AgentLogs, Hit::Options];
    let actions_width = 220.0;
    let header_right = if header_right_inset > 0.0 {
        (super::settings::close_rect(area).left - 12.0)
            .min(right)
            .max(left)
    } else {
        right
    };
    let inline_header = header_right - left >= 112.0 + actions_width;
    let actions_top = area.top + if inline_header { 13.0 } else { 56.0 };
    let actions_left = if inline_header {
        header_right - actions_width
    } else {
        left
    };
    let (entries, actions_height) = button_rows(
        &header_actions,
        actions_left,
        actions_top,
        (header_right - actions_left).max(actions_width.min(width)),
        [104.0, 34.0],
        12.0,
    );
    let title_height = TextStyle::Large.line_height().max(28.0);
    let body_top = if inline_header {
        area.top + 60.0_f32.max(title_height + 32.0)
    } else {
        actions_top + actions_height + 16.0
    };
    let mut l = Layout {
        entries,
        title: Rect::new(
            left,
            area.top + 16.0,
            if inline_header {
                actions_left - 12.0
            } else {
                header_right
            },
            area.top + 16.0 + title_height,
        ),
        body: Rect::new(area.left, body_top, area.right, area.bottom),
        ..Default::default()
    };
    let mut y = l.body.top + 20.0 - s.scroll;
    l.entries.push((
        Rect::new(left, y, left + width.min(360.0), y + 36.0),
        Hit::ToggleInline,
    ));
    y += 48.0;

    l.permissions_heading = Some(Rect::new(left, y, right, y + 22.0));
    y += 28.0;
    let cols = if width > 500.0 {
        3
    } else if width >= 320.0 {
        2
    } else {
        1
    };
    let permission_cell_width = (right - left - 12.0 * (cols - 1) as f32) / cols as f32;
    for i in 0..6 {
        let x = left + (i % cols) as f32 * (permission_cell_width + 12.0);
        let top = y + (i / cols) as f32 * 40.0;
        l.entries.push((
            Rect::new(x, top, x + permission_cell_width, top + 36.0),
            Hit::Permission(i),
        ));
    }
    y += 6_usize.div_ceil(cols) as f32 * 40.0 + 16.0;

    l.local_agents_heading = Some(Rect::new(left, y, right, y + 24.0));
    let detect_width = width.min(96.0);
    let detect_top = y + if right - left >= 360.0 { -2.0 } else { 28.0 };
    l.entries.push((
        Rect::new(right - detect_width, detect_top, right, detect_top + 30.0),
        Hit::LocalAgentDetect,
    ));
    if right - left >= 360.0 {
        if let Some(heading) = l.local_agents_heading.as_mut() {
            heading.right = right - detect_width - 10.0;
        }
        y += 36.0;
    } else {
        y += 64.0;
    }

    let agent_gap = 12.0;
    let agent_columns =
        (((right - left + agent_gap) / (232.0 + agent_gap)).floor() as usize).clamp(1, 3);
    let agent_width =
        (right - left - agent_gap * (agent_columns - 1) as f32) / agent_columns as f32;
    let agent_card_height = if agent_width >= 248.0 { 120.0 } else { 160.0 };
    for (i, agent) in s.local_agents.iter().enumerate() {
        let col = i % agent_columns;
        let row = i / agent_columns;
        let x = left + col as f32 * (agent_width + agent_gap);
        let top = y + row as f32 * (agent_card_height + agent_gap);
        let card = Rect::new(x, top, x + agent_width, top + agent_card_height);
        l.local_agent_rows.push((card, i));
        let (select, test) = local_agent_action_rects(card);
        l.local_agent_buttons.extend([
            (select, Hit::LocalAgentSelect(i)),
            (test, Hit::LocalAgentTest(i)),
        ]);
        if agent.installed == Some(true) {
            l.entries.extend([
                (select, Hit::LocalAgentSelect(i)),
                (test, Hit::LocalAgentTest(i)),
            ]);
        }
    }
    if !s.local_agents.is_empty() {
        let agent_rows = s.local_agents.len().div_ceil(agent_columns);
        y += agent_rows as f32 * (agent_card_height + agent_gap) - agent_gap + 18.0;
    }

    let add_width = 112.0_f32.min(width);
    let show_add = s.form.is_none();
    let add_inline = show_add && width >= add_width + 220.0;
    l.api_heading = Some(Rect::new(
        left,
        y,
        if add_inline {
            right - add_width - 10.0
        } else {
            right
        },
        y + 24.0,
    ));
    if add_inline {
        l.entries.push((
            Rect::new(right - add_width, y - 3.0, right, y + 29.0),
            Hit::Add,
        ));
    }
    y += 30.0;
    if show_add && !add_inline {
        l.entries
            .push((Rect::new(left, y, right, y + 32.0), Hit::Add));
        y += 40.0;
    } else {
        y += 6.0;
    }

    if let Some(form) = s.form.as_ref() {
        let card_top = y;
        let content_left = left + 14.0_f32.min(width / 4.0);
        let content_right = right - 14.0_f32.min(width / 4.0);
        let content_width = (content_right - content_left).max(0.0);
        y += 14.0;
        y += 42.0; // 标题与说明

        let selector_gap = 12.0;
        let two_selectors = !form.is_cli() && content_width >= 300.0;
        let selector_columns = if two_selectors { 2 } else { 1 };
        let selector_width = (content_width - selector_gap * (selector_columns - 1) as f32)
            / selector_columns as f32;
        let selector_count = if form.is_cli() { 1 } else { 2 };
        for selector_index in 0..selector_count {
            let row = if two_selectors { 0 } else { selector_index };
            let col = if two_selectors { selector_index } else { 0 };
            let x = content_left + col as f32 * (selector_width + selector_gap);
            let top = y + row as f32 * 62.0;
            let hit = if selector_index == 0 {
                Hit::Protocol
            } else {
                Hit::Preset
            };
            l.entries.push((
                Rect::new(x, top + 18.0, x + selector_width, top + 54.0),
                hit,
            ));
        }
        y += if two_selectors {
            62.0
        } else {
            selector_count as f32 * 62.0
        };
        if !two_selectors && selector_count == 2 {
            y += 8.0;
        }

        for i in 0..form.visible_fields() {
            let field = Rect::new(content_left, y + 20.0, content_right, y + 56.0);
            l.entries.push((field, Hit::Field(i)));
            if i == 2 && field.width() > 0.0 {
                let button_width = field.width().clamp(54.0, 96.0);
                l.model_button = Some(Rect::new(
                    (field.right - button_width - 4.0).max(field.left + 4.0),
                    field.top + 4.0,
                    field.right - 4.0,
                    field.bottom - 4.0,
                ));
            }
            y += 66.0;
        }
        if !form.is_cli() {
            l.entries.push((
                Rect::new(
                    content_left,
                    y,
                    content_left + content_width.min(260.0),
                    y + 36.0,
                ),
                Hit::Stream,
            ));
            y += 44.0;
        }
        let actions: &[Hit] = &[Hit::Save, Hit::Cancel];
        let (entries, height) =
            button_rows(actions, content_left, y, content_width, [108.0, 36.0], 12.0);
        l.entries.extend(entries);
        y += height + 14.0;
        l.form_card = Some(Rect::new(left, card_top, right, y));
    }

    let api_indices: Vec<usize> = s
        .all
        .iter()
        .enumerate()
        .filter_map(|(index, provider)| (!provider.is_cli_backend()).then_some(index))
        .collect();
    if api_indices.is_empty() && s.form.is_none() {
        l.empty = Some(Rect::new(left, y + 4.0, right, y + 54.0));
        y += 68.0;
    } else if !api_indices.is_empty() {
        l.api_list_heading = Some(Rect::new(left, y, right, y + 22.0));
        y += 30.0;
    }
    for i in api_indices {
        let inset = 8.0_f32.min((right - left) / 4.0);
        let button_width = if right - left >= 520.0 { 82.0 } else { 94.0 };
        let (entries, height) = button_rows(
            &[Hit::Select(i), Hit::Test(i), Hit::Edit(i), Hit::Delete(i)],
            left + inset,
            y + 68.0,
            right - left - inset * 2.0,
            [button_width, 32.0],
            8.0,
        );
        let r = Rect::new(left, y, right, y + 78.0 + height);
        l.rows.push((r, i));
        l.entries.extend(entries);
        y = r.bottom + 12.0;
    }
    l.height = y - l.body.top + s.scroll + 40.0;
    (l.scrollbar_track, l.scrollbar_thumb) =
        super::settings::scrollbar_for(l.body, l.height, s.scroll);
    l
}
pub fn paint(
    list: &mut DrawList,
    area: Rect,
    s: &mut State,
    l: &Layout,
    focused: bool,
    p: &Palette,
) {
    list.push_clip(area);
    let modal_r = super::theme::RADIUS_DIALOG;
    list.rounded_rect(
        Rect::new(area.left - 48.0, area.top, area.right, area.bottom),
        modal_r,
        p.surface,
    );
    let head = Rect::new(area.left, area.top, area.right, l.body.top);
    list.push_clip(head);
    list.rounded_rect(
        Rect::new(head.left - 48.0, head.top, head.right, head.bottom + 48.0),
        modal_r,
        p.surface_elevated,
    );
    list.pop_clip();
    list.text_run(
        l.title,
        mochi_i18n::text("ui.providers.title"),
        TextStyle::Large,
        p.foreground,
        Align::Leading,
        text::Emphasis::Bold,
    );
    list.hline(area.left, area.right, l.body.top - 1.0, p.border);
    for (r, h) in &l.entries {
        match *h {
            Hit::AgentLogs => {
                s.interaction.button(
                    list,
                    *r,
                    *h,
                    mochi_i18n::text("ui.providers.action.external_agent_logs"),
                    false,
                    p,
                );
            }
            Hit::Options => {
                s.interaction.button(
                    list,
                    *r,
                    *h,
                    mochi_i18n::text("ui.providers.action.request_parameters"),
                    false,
                    p,
                );
            }
            _ => {}
        }
    }
    list.push_clip(l.body);

    if let Some(r) = l.permissions_heading {
        list.text_run(
            r,
            mochi_i18n::text("ui.providers.section.tool_permissions"),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            text::Emphasis::Bold,
        );
    }
    if let Some(r) = l.local_agents_heading {
        list.text_run(
            r,
            mochi_i18n::text("ui.providers.section.local_agents"),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            text::Emphasis::Bold,
        );
    }
    if let Some(r) = l.api_heading {
        list.text_run(
            r,
            mochi_i18n::text("ui.providers.section.custom_api"),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            text::Emphasis::Bold,
        );
    }
    if let Some(r) = l.api_list_heading {
        list.text(
            r,
            mochi_i18n::text("ui.providers.section.saved_api"),
            TextStyle::Caption,
            p.muted,
        );
    }
    if let Some(r) = l.empty {
        list.text(
            Rect::new(r.left, r.top, r.right, r.top + 24.0),
            mochi_i18n::text("ui.providers.empty.title"),
            TextStyle::Label,
            p.muted,
        );
        list.text(
            Rect::new(r.left, r.top + 24.0, r.right, r.bottom),
            mochi_i18n::text("ui.providers.empty.hint"),
            TextStyle::Caption,
            p.muted,
        );
    }

    let card_radius = super::theme::RADIUS_CONTROL;
    for (r, i) in &l.local_agent_rows {
        let Some(agent) = s.local_agents.get(*i) else {
            continue;
        };
        let selected = selected_local_agent(s, agent);
        list.rounded_rect(*r, card_radius, p.surface_elevated);
        list.rounded_border(*r, card_radius, if selected { p.accent } else { p.border });
        if selected {
            list.rounded_rect(
                Rect::new(r.left + 3.0, r.top + 10.0, r.left + 6.0, r.bottom - 10.0),
                1.5,
                p.accent,
            );
        }
        let title = if selected {
            mochi_i18n::message(
                "ui.providers.current_usage",
                &[("name", agent.name.clone())],
            )
        } else {
            agent.name.clone()
        };
        list.text_run(
            Rect::new(r.left + 12.0, r.top + 10.0, r.right - 10.0, r.top + 32.0),
            text::ellipsize(&title, TextStyle::Label, (r.width() - 24.0).max(0.0)),
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            text::Emphasis::Bold,
        );
        let fallback = if agent.testing {
            mochi_i18n::text("ui.providers.status.testing_connection")
        } else {
            match agent.installed {
                Some(true) => mochi_i18n::text("ui.providers.status.installed"),
                Some(false) => mochi_i18n::text("ui.providers.status.cli_not_found"),
                None => mochi_i18n::text("ui.providers.status.checking_installation"),
            }
        };
        let status = if agent.testing || agent.status.trim().is_empty() {
            fallback
        } else {
            agent.status.trim()
        };
        let status_color = if agent.testing {
            p.muted
        } else {
            agent.status_tone.color(p)
        };
        list.text(
            Rect::new(r.left + 12.0, r.top + 34.0, r.right - 10.0, r.top + 54.0),
            text::ellipsize(status, TextStyle::Caption, (r.width() - 22.0).max(0.0)),
            TextStyle::Caption,
            status_color,
        );
    }

    if let Some(card) = l.form_card {
        list.rounded_rect(card, card_radius, p.surface_elevated);
        list.rounded_border(card, card_radius, p.accent);
        list.rounded_rect(
            Rect::new(
                card.left + 3.0,
                card.top + 10.0,
                card.left + 6.0,
                card.bottom - 10.0,
            ),
            1.5,
            p.accent,
        );
        let title = if s.form.as_ref().is_some_and(|form| form.editing_existing) {
            mochi_i18n::text("ui.providers.form.edit_title")
        } else {
            mochi_i18n::text("ui.providers.form.add_title")
        };
        list.text_run(
            Rect::new(
                card.left + 14.0,
                card.top + 10.0,
                card.right - 14.0,
                card.top + 32.0,
            ),
            title,
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            text::Emphasis::Bold,
        );
        list.text(
            Rect::new(
                card.left + 14.0,
                card.top + 31.0,
                card.right - 14.0,
                card.top + 49.0,
            ),
            if s.form.as_ref().is_some_and(Form::is_cli) {
                mochi_i18n::text("ui.providers.form.cli_hint")
            } else {
                mochi_i18n::text("ui.providers.form.http_hint")
            },
            TextStyle::Tiny,
            p.muted,
        );
    }

    for (r, i) in &l.rows {
        let provider = &s.all[*i];
        let is_current = s.selected.as_deref() == Some(provider.id.as_str());
        list.rounded_rect(*r, card_radius, p.surface_elevated);
        list.rounded_border(
            *r,
            card_radius,
            if is_current { p.accent } else { p.border },
        );
        if is_current {
            list.rounded_rect(
                Rect::new(r.left + 3.0, r.top + 10.0, r.left + 6.0, r.bottom - 10.0),
                1.5,
                p.accent,
            );
        }
        list.text_run(
            Rect::new(r.left + 16.0, r.top + 12.0, r.right - 16.0, r.top + 34.0),
            if is_current {
                mochi_i18n::message(
                    "ui.providers.current_label",
                    &[("name", provider.name.clone())],
                )
            } else {
                provider.name.clone()
            },
            TextStyle::Label,
            p.foreground,
            Align::Leading,
            text::Emphasis::Bold,
        );
        let details = format!(
            "{} · {} · {}",
            protocol_label(&provider.protocol),
            provider.model,
            provider.base_url
        );
        list.text(
            Rect::new(r.left + 16.0, r.top + 40.0, r.right - 16.0, r.top + 60.0),
            text::ellipsize(&details, TextStyle::Caption, (r.width() - 32.0).max(0.0)),
            TextStyle::Caption,
            p.muted,
        );
    }

    for (r, h) in &l.entries {
        if *h == Hit::Add {
            s.interaction.button(
                list,
                *r,
                *h,
                mochi_i18n::text("ui.providers.action.add_api"),
                true,
                p,
            );
            continue;
        }
        if *h == Hit::Protocol {
            if let Some(form) = &s.form {
                list.text(
                    Rect::new(r.left, r.top - 18.0, r.right, r.top),
                    if form.is_cli() {
                        mochi_i18n::text("ui.providers.protocol.local_cli")
                    } else {
                        mochi_i18n::text("ui.providers.protocol.label")
                    },
                    TextStyle::Caption,
                    p.muted,
                );
                let label = format!("{}  ▾", protocol_label(&form.protocol));
                s.interaction.button(list, *r, *h, &label, false, p);
            }
            continue;
        }
        if *h == Hit::Preset {
            if let Some(form) = &s.form {
                list.text(
                    Rect::new(r.left, r.top - 18.0, r.right, r.top),
                    mochi_i18n::text("ui.providers.preset.label"),
                    TextStyle::Caption,
                    p.muted,
                );
                let label = text::ellipsize(
                    &form.preset_label(),
                    TextStyle::Label,
                    (r.width() - 24.0).max(0.0),
                );
                s.interaction.button(list, *r, *h, &label, false, p);
            }
            continue;
        }
        if let Hit::Permission(i) = h {
            let action = mochi_core::ai::permission::AiToolAction::ALL[*i];
            paint_checkbox(
                list,
                &mut s.interaction,
                *r,
                *h,
                permission_label(action),
                s.actions.is_allowed(action),
                p,
            );
            continue;
        }
        if *h == Hit::ToggleInline {
            paint_checkbox(
                list,
                &mut s.interaction,
                *r,
                *h,
                if s.inline_enabled {
                    mochi_i18n::text("ui.providers.inline_prediction.manual_hint")
                } else {
                    mochi_i18n::text("ui.providers.inline_prediction")
                },
                s.inline_enabled,
                p,
            );
            continue;
        }
        if *h == Hit::Stream {
            let enabled = s.form.as_ref().is_some_and(|form| form.stream);
            paint_checkbox(
                list,
                &mut s.interaction,
                *r,
                *h,
                mochi_i18n::text("ui.providers.streaming_output"),
                enabled,
                p,
            );
            continue;
        }
        let label_key = match h {
            Hit::Select(i) => {
                if s.all
                    .get(*i)
                    .is_some_and(|v| s.selected.as_deref() == Some(v.id.as_str()))
                {
                    "ui.providers.action.currently_selected"
                } else {
                    "ui.providers.action.set_current"
                }
            }
            Hit::Edit(_) => "ui.providers.action.edit",
            Hit::Delete(_) => "ui.providers.action.delete",
            Hit::Test(i) => {
                if s.test_provider_id
                    .as_deref()
                    .is_some_and(|id| s.all.get(*i).is_some_and(|p| p.id == id))
                {
                    "ui.providers.action.cancel_test"
                } else {
                    "ui.providers.action.test_connection"
                }
            }
            Hit::Save => "ui.providers.action.save",
            Hit::Cancel => "ui.common.cancel",
            Hit::Models => continue,
            Hit::LocalAgentDetect => "ui.providers.action.redetect",
            Hit::LocalAgentSelect(i) => {
                if s.local_agents
                    .get(*i)
                    .is_some_and(|agent| selected_local_agent(s, agent))
                {
                    "ui.providers.action.currently_selected"
                } else {
                    "ui.providers.action.set_current"
                }
            }
            Hit::LocalAgentTest(i) => {
                if s.local_agents.get(*i).is_some_and(|agent| agent.testing) {
                    "ui.providers.action.cancel_test"
                } else {
                    "ui.providers.action.test_connection"
                }
            }
            Hit::ToggleInline
            | Hit::Permission(_)
            | Hit::Protocol
            | Hit::Preset
            | Hit::Add
            | Hit::Stream => continue,
            _ => continue,
        };
        let label = mochi_i18n::text(label_key);
        let active_badge = match h {
            Hit::Select(i) => s
                .all
                .get(*i)
                .is_some_and(|v| s.selected.as_deref() == Some(v.id.as_str())),
            Hit::LocalAgentSelect(i) => s
                .local_agents
                .get(*i)
                .is_some_and(|agent| selected_local_agent(s, agent)),
            _ => false,
        };
        let primary = match h {
            Hit::Save => true,
            Hit::Test(i) => s.all.get(*i).is_some_and(|provider| {
                s.test_provider_id.as_deref() == Some(provider.id.as_str())
            }),
            Hit::LocalAgentTest(i) => s.local_agents.get(*i).is_some_and(|agent| agent.testing),
            _ => false,
        };
        s.interaction
            .button_styled(list, *r, *h, label, primary, active_badge, p);
    }

    for (r, h) in &l.local_agent_buttons {
        let (Hit::LocalAgentSelect(i) | Hit::LocalAgentTest(i)) = h else {
            continue;
        };
        if s.local_agents
            .get(*i)
            .is_some_and(|agent| agent.installed != Some(true))
        {
            let label = if matches!(h, Hit::LocalAgentSelect(_)) {
                mochi_i18n::text("ui.providers.action.set_current")
            } else {
                mochi_i18n::text("ui.providers.action.test_connection")
            };
            paint_disabled_agent_button(list, *r, label, p);
        }
    }

    let models_loading = s.models_provider_id.is_some();
    if let Some(form) = s.form.as_mut() {
        for i in 0..form.visible_fields() {
            if let Some(r) = l.field(i) {
                let label = form.field_label(i);
                list.text(
                    Rect::new(r.left, r.top - 20.0, r.right, r.top),
                    label,
                    TextStyle::Caption,
                    p.muted,
                );
                if i == 3 {
                    form.fields[i].paint_masked(
                        list,
                        r,
                        focused && form.focus == i,
                        p,
                        FieldLook::dialog(p),
                    );
                } else {
                    form.fields[i].paint(
                        list,
                        r,
                        focused && form.focus == i,
                        p,
                        FieldLook::dialog(p),
                    );
                }
            }
        }
        if let Some(button) = l.model_button {
            let label = if models_loading {
                mochi_i18n::text("ui.providers.action.cancel_model_fetch")
            } else {
                mochi_i18n::text("ui.providers.action.fetch_models")
            };
            s.interaction
                .button(list, button, Hit::Models, label, models_loading, p);
        }
    }
    if !l.scrollbar_track.is_empty() {
        list.rect_alpha(l.scrollbar_track, p.foreground, 0.06);
        list.rect_alpha(l.scrollbar_thumb, p.muted, 0.55);
    }
    list.pop_clip();
    if !s.status.is_empty() {
        list.rect(
            Rect::new(area.left, area.bottom - 32.0, area.right, area.bottom),
            p.surface,
        );
        list.text(
            Rect::new(
                area.left + 24.0,
                area.bottom - 32.0,
                area.right - 24.0,
                area.bottom,
            ),
            text::ellipsize(
                &s.status,
                TextStyle::Caption,
                (area.width() - 48.0).max(0.0),
            ),
            TextStyle::Caption,
            s.status_tone.color(p),
        );
    }
    list.pop_clip();
}
#[cfg(test)]
mod tests;

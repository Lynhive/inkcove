//! 伙伴（Peers）多角色定制、对话实例化与富媒体聊天工作区 Direct2D 布局定义与侧栏绘制。

use crate::ui::interaction::{HitList, ScrollState};
pub mod avatars;
pub mod chat_paint;
pub mod oc_studio_paint;
pub mod panels_paint;
pub mod roles_paint;

use std::collections::HashMap;

use mochi_core::ai::models::AiProvider;
use mochi_core::peers::sensors::{AgendaContextBrief, KnowledgeSnippet};
use mochi_core::peers::{
    default_condition_schema, ConditionFieldSpec, ConversationKind, EpisodicMemory,
    InitialConditionEntry, MomentPost, OcPersonalityVector, OcVoiceVector, OpenLoopHook, PeerAgent,
    PeerAiMode, PeerConversation, PeerMessage, SharedLexiconEntry, SimulationReport, StickerItem,
    WorkspaceFileCardMeta,
};

use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::Rect;
use super::surfaces::{self, ButtonTone};
use super::text::{self, Emphasis};
use super::theme::{self, Palette};
use super::widgets::TextField;

/// 表单可编辑文本槽总数（0..=16 为模板/实例编辑槽，17..=22 为对话实例化初始条件填写槽）。
pub const CONFIG_FIELD_COUNT: usize = 23;
pub const MAX_CONDITION_SLOTS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SidebarTab {
    #[default]
    Chats,
    Contacts,
    Moments,
    Simulator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RightDrawer {
    #[default]
    None,
    SideDesk,
    PersonaConfig,
}

pub struct PersonaConfigForm {
    pub agent_id: String,
    pub conversation_id: Option<String>,
    /// `false` = 在「角色」页完整编辑角色模板；`true` = 在已实例化的对话内做有界（±15%）性格微调（初始条件不可改）。
    pub is_instance_mode: bool,
    /// 是否显示新建对话的初始条件表单。
    pub instantiating_modal: bool,
    pub selected_avatar: String,
    pub create_parallel_library: bool,
    pub selected_kb_paths: Vec<String>,
    pub instantiation_error: String,
    pub condition_specs: Vec<ConditionFieldSpec>,
    pub locked_conditions: Vec<InitialConditionEntry>,
    pub baseline_personality: OcPersonalityVector,
    pub baseline_voice: OcVoiceVector,
    pub ai_mode_kind: u8, // 0=InheritGlobal, 1=SelectProvider, 2=CustomProvider
    pub selected_provider_id: String,
    pub custom_protocol: String,
    pub enable_web_search: bool,
    pub mount_agenda: bool,
    pub mount_kb: bool,
    pub desktop_awareness: bool,
    pub personality: OcPersonalityVector,
    pub voice: OcVoiceVector,
    pub fields: [TextField; CONFIG_FIELD_COUNT],
}

impl PersonaConfigForm {
    pub fn for_blueprint(
        agent: &PeerAgent,
        current_secret: &str,
        providers: &[AiProvider],
    ) -> Self {
        Self::build(agent, None, current_secret, providers, false)
    }

    pub fn for_instance(
        blueprint: &PeerAgent,
        conv: &PeerConversation,
        current_secret: &str,
        providers: &[AiProvider],
    ) -> Self {
        Self::build(blueprint, Some(conv), current_secret, providers, false)
    }

    pub fn for_instantiation(
        blueprint: &PeerAgent,
        current_secret: &str,
        providers: &[AiProvider],
    ) -> Self {
        Self::build(blueprint, None, current_secret, providers, true)
    }

    fn build(
        agent: &PeerAgent,
        conv: Option<&PeerConversation>,
        current_secret: &str,
        providers: &[AiProvider],
        instantiating_modal: bool,
    ) -> Self {
        let effective = conv
            .map(|c| c.effective_agent(agent))
            .unwrap_or_else(|| agent.clone());
        let (ai_mode_kind, selected_provider_id, custom_protocol, base_url, model) =
            match &effective.ai_mode {
                PeerAiMode::InheritGlobal => (
                    0,
                    providers.first().map(|p| p.id.clone()).unwrap_or_default(),
                    "openai-completions".to_owned(),
                    String::new(),
                    String::new(),
                ),
                PeerAiMode::SelectProvider {
                    provider_id,
                    model_override,
                } => (
                    1,
                    provider_id.clone(),
                    "openai-completions".to_owned(),
                    String::new(),
                    model_override.clone(),
                ),
                PeerAiMode::CustomProvider {
                    protocol,
                    base_url,
                    model,
                    ..
                } => (
                    2,
                    String::new(),
                    if protocol.is_empty() {
                        "openai-completions".into()
                    } else {
                        protocol.clone()
                    },
                    base_url.clone(),
                    model.clone(),
                ),
            };

        let mut prompt_field = TextField::new(mochi_i18n::pick(
            "描述角色的脾气、经历、隐藏反差与说话底色…",
            "Character personality, backstory & quirks…",
        ))
        .multiline()
        .with_text(&agent.persona_prompt);
        prompt_field.style = TextStyle::Caption;

        let (sample_user, sample_reply) = agent
            .exemplars
            .first()
            .map(|ex| (ex.user_says.as_str(), ex.agent_bubbles.join("\n")))
            .unwrap_or((
                "今天累麻了 一点不想动",
                String::from("巧了 我也是\n先瘫十分钟喘口气呗"),
            ));

        let mut sample_reply_field = TextField::new(mochi_i18n::pick(
            "每行代表连发的一条短消息气泡，不打句号…",
            "One bubble per line…",
        ))
        .multiline()
        .with_text(&sample_reply);
        sample_reply_field.style = TextStyle::Caption;

        let specs = if agent.condition_schema.is_empty() {
            default_condition_schema()
        } else {
            agent
                .condition_schema
                .iter()
                .take(MAX_CONDITION_SLOTS)
                .cloned()
                .collect()
        };
        let schema_text = specs
            .iter()
            .map(|s| {
                format!(
                    "{}{}：{}",
                    s.label,
                    if s.required { "*" } else { "" },
                    s.placeholder
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut schema_field = TextField::new(mochi_i18n::pick(
            "每行一项：条件名*：填写提示（* 表示必填）",
            "One condition per line (append * for required): Label*: Hint",
        ))
        .multiline()
        .with_text(&schema_text);
        schema_field.style = TextStyle::Caption;

        let cond_field = |idx: usize| -> TextField {
            if let Some(spec) = specs.get(idx) {
                let mut tf = TextField::new(&spec.placeholder);
                if instantiating_modal {
                    if let Some(first_opt) = spec.options.first() {
                        tf = tf.with_text(first_opt);
                    }
                }
                tf
            } else {
                TextField::new(mochi_i18n::pick(
                    "补充初始背景（选填）",
                    "Optional condition",
                ))
            }
        };

        let display_name = conv.map(|c| c.title.as_str()).unwrap_or(&agent.name);
        let base_p = conv
            .and_then(|c| c.baseline_personality.clone())
            .unwrap_or_else(|| agent.personality.clone());
        let base_v = conv
            .and_then(|c| c.baseline_voice.clone())
            .unwrap_or_else(|| agent.voice.clone());
        let default_parallel_lib = agent.role_tag.contains("408")
            || agent.role_tag.contains("考研")
            || agent.role_tag.contains("搭子")
            || specs.iter().any(|s| s.key == "peer_progress");

        let selected_avatar = conv
            .map(|c| c.instance_avatar.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| agent.avatar_preset.clone());
        let init_name_field = if instantiating_modal {
            TextField::new(mochi_i18n::pick(
                "给这位伙伴起个名字或称呼（必填，如：阿泽、小林）…",
                "Give this companion a name (required)…",
            ))
        } else {
            TextField::new(mochi_i18n::pick("对话名称", "Conversation title"))
                .with_text(display_name)
        };

        Self {
            agent_id: agent.id.clone(),
            conversation_id: conv.map(|c| c.id.clone()),
            is_instance_mode: conv.is_some(),
            instantiating_modal,
            selected_avatar,
            create_parallel_library: default_parallel_lib,
            selected_kb_paths: if instantiating_modal {
                Vec::new()
            } else {
                effective.mounts.kb_paths.clone()
            },
            instantiation_error: String::new(),
            condition_specs: specs.clone(),
            locked_conditions: conv
                .map(|c| c.initial_conditions.clone())
                .unwrap_or_default(),
            baseline_personality: base_p,
            baseline_voice: base_v,
            ai_mode_kind,
            selected_provider_id,
            custom_protocol,
            enable_web_search: effective.mounts.enable_web_search,
            mount_agenda: if instantiating_modal {
                false
            } else {
                effective.mounts.mount_agenda
            },
            mount_kb: if instantiating_modal {
                false
            } else {
                effective.mounts.mount_workspace_kb
            },
            desktop_awareness: effective.mounts.desktop_awareness,
            personality: effective.personality,
            voice: effective.voice,
            fields: [
                TextField::new(mochi_i18n::pick("名称", "Name")).with_text(display_name),
                TextField::new(mochi_i18n::pick(
                    "身份定位（如：计算机408考研搭子）",
                    "Role tag",
                ))
                .with_text(&agent.role_tag),
                prompt_field,
                TextField::new(mochi_i18n::pick(
                    "日常状态细节（如：每天按自己的计划看书整理错题）",
                    "Daily life & routine details",
                ))
                .with_text(&agent.anchors.life_context),
                TextField::new(mochi_i18n::pick(
                    "相处基调（如：从陌生研友慢慢聊熟，说话自然有分寸）",
                    "Relationship dynamic",
                ))
                .with_text(&agent.anchors.relationship_dynamic),
                TextField::new(mochi_i18n::pick("自称（如：我）", "Self-ref"))
                    .with_text(&agent.anchors.self_reference),
                TextField::new(mochi_i18n::pick("称呼习惯", "Address you"))
                    .with_text(&agent.anchors.user_address),
                TextField::new(mochi_i18n::pick("偶尔使用的口头禅", "Occasional phrases"))
                    .with_text(&agent.anchors.catchphrases),
                TextField::new(mochi_i18n::pick(
                    "句尾语气词（如：吧, 啊 / 无固定尾音）",
                    "Ending particles",
                ))
                .with_text(&agent.anchors.ending_particles),
                TextField::new(mochi_i18n::pick(
                    "说话雷区（如：不自来熟、不答非所问、不列123点）",
                    "Taboo phrases to avoid",
                ))
                .with_text(&agent.anchors.taboo_phrases),
                TextField::new(mochi_i18n::pick(
                    "订阅源 RSS / Atom 链接（逗号分隔，选填）",
                    "Optional RSS / Atom feed URLs",
                ))
                .with_text(&effective.mounts.feed_urls.join(", ")),
                TextField::new("https://api.openai.com/v1").with_text(&base_url),
                TextField::new(mochi_i18n::pick(
                    "模型名称（留空则沿用服务方默认模型）",
                    "Model ID (leave blank for provider default)",
                ))
                .with_text(&model),
                TextField::new(mochi_i18n::pick(
                    "填写接口密钥（本机安全加密存储）",
                    "API Key (encrypted locally)",
                ))
                .with_text(current_secret),
                TextField::new(mochi_i18n::pick(
                    "例：你好 我也是考408的",
                    "Sample user message",
                ))
                .with_text(sample_user),
                sample_reply_field,
                schema_field,
                init_name_field,
                cond_field(0),
                cond_field(1),
                cond_field(2),
                cond_field(3),
                cond_field(4),
            ],
        }
    }

    pub fn is_multiline_slot(slot: usize) -> bool {
        matches!(slot, 2 | 15 | 16)
    }

    pub fn parse_condition_schema_field(&self) -> Vec<ConditionFieldSpec> {
        let mut out = Vec::new();
        for line in self.fields[16].text().lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let (raw_label, hint) = trimmed
                .split_once('：')
                .or_else(|| trimmed.split_once(':'))
                .unwrap_or((trimmed, "请填写此项初始条件"));
            let mut label = raw_label.trim().to_owned();
            let required = if label.ends_with('*') {
                label.pop();
                true
            } else {
                false
            };
            let clean_label = label.trim().to_owned();
            if !clean_label.is_empty() {
                let existing = self.condition_specs.iter().find(|s| s.label == clean_label);
                let key = existing
                    .map(|s| s.key.clone())
                    .filter(|k| !k.is_empty())
                    .unwrap_or_else(|| format!("cond_{}", out.len()));
                let options = existing.map(|s| s.options.clone()).unwrap_or_default();
                out.push(ConditionFieldSpec {
                    key,
                    label: clean_label,
                    placeholder: hint.trim().to_owned(),
                    options,
                    required,
                });
            }
            if out.len() >= MAX_CONDITION_SLOTS {
                break;
            }
        }
        if out.is_empty() {
            default_condition_schema()
        } else {
            out
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarHit {
    SwitchTab(SidebarTab),
    SearchField,
    NewAgent,
    ImportCard,
    SelectConversation(String),
    SelectContact(String),
}

#[derive(Debug, Clone, Default)]
pub struct SidebarLayout {
    pub entries: Vec<(Rect, SidebarHit)>,
    pub conv_context_rects: Vec<(Rect, String)>,
    pub search_rect: Rect,
    pub list_area: Rect,
    pub content_height: f32,
}

impl SidebarLayout {
    pub fn hit(&self, x: f32, y: f32) -> Option<SidebarHit> {
        HitList::new(&self.entries)
            .last_at_where(x, y, |h| {
                (matches!(
                    h,
                    SidebarHit::SwitchTab(_)
                        | SidebarHit::SearchField
                        | SidebarHit::NewAgent
                        | SidebarHit::ImportCard
                ) || self.list_area.contains(x, y))
            })
            .map(|(_, h)| h.clone())
    }

    pub fn conv_at(&self, x: f32, y: f32) -> Option<&str> {
        if !self.list_area.contains(x, y) {
            return None;
        }
        HitList::new(&self.conv_context_rects)
            .last_at(x, y)
            .map(|(_, id)| id.as_str())
    }

    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.list_area.height()).max_offset()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MainHit {
    SwitchToRolesTab,
    CreateBlueprint,
    ImportChatLogPersona,
    OpenBlueprintEditor(String),
    DeleteBlueprint(String),
    OpenInstantiateModal(String),
    PickAvatarPreset(String),
    PickCustomAvatarFile,
    PickConditionOption(usize, usize),
    ToggleCreateParallelLib,
    ToggleInstAgenda,
    ToggleInstKb,
    ToggleInstKbLibrary(String),
    ConfirmInstantiate,
    CancelInstantiate,
    TriggerStudyStep,
    ToggleLiveWebSearch,
    ToggleLiveAgenda,
    ToggleLiveKb,
    ToggleLiveKbLibrary(String),
    TogglePin,
    ToggleMute,
    TriggerCruiser,
    TriggerMemorySediment,
    DeleteMemory(String),
    ToggleSideDesk,
    TogglePersonaDrawer,
    NudgeAgent(String),
    QuoteMessage(String),
    RecallMessage(String),
    ReeditMessage(String),
    ClearQuote,
    OpenLinkUrl(String),
    OpenWorkspaceNote(String),
    JumpToSchedule,
    ToggleStickerPicker,
    StickerSearchField,
    StickerSearchSubmit,
    ToggleDocPicker,
    SendWorkspaceDocCard(usize),
    StealClipboardSticker,
    SendSticker(String),
    ComposerField,
    SendButton,
    // 动态页动作
    LikeMoment(String),
    CommentMomentToChat(String),
    // 作息页动作
    SelectSimAgent(String),
    RerunSimulation,
    // OC 角色工作室与实例微调动作
    ApplyArchetype(usize),
    PersonalitySlider(usize),
    VoiceSlider(usize),
    SelectAiMode(u8),
    CycleSelectedProvider,
    CycleCustomProtocol,
    ToggleWebSearchTool,
    ToggleMountAgenda,
    ToggleMountKb,
    ToggleDesktopAware,
    ConfigField(usize),
    SavePersonaConfig,
    ExportPersonaJson,
    ImportPersonaJson,
    SelectConversationFromRole(String),
}

#[derive(Debug, Clone)]
pub struct MainLayout {
    pub entries: Vec<(Rect, MainHit)>,
    pub bubble_context_rects: Vec<(Rect, String)>,
    pub messages_area: Rect,
    pub messages_content_height: f32,
    pub composer_rect: Rect,
    pub sticker_search_rect: Rect,
    pub drawer_area: Rect,
    pub drawer_body_area: Rect,
    pub drawer_content_height: f32,
    pub config_field_rects: [Rect; CONFIG_FIELD_COUNT],
    pub personality_slider_rects: [Rect; OcPersonalityVector::COUNT],
    pub voice_slider_rects: [Rect; OcVoiceVector::COUNT],
}

impl Default for MainLayout {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            bubble_context_rects: Vec::new(),
            messages_area: Rect::default(),
            messages_content_height: 0.0,
            composer_rect: Rect::default(),
            sticker_search_rect: Rect::default(),
            drawer_area: Rect::default(),
            drawer_body_area: Rect::default(),
            drawer_content_height: 0.0,
            config_field_rects: [Rect::default(); CONFIG_FIELD_COUNT],
            personality_slider_rects: [Rect::default(); OcPersonalityVector::COUNT],
            voice_slider_rects: [Rect::default(); OcVoiceVector::COUNT],
        }
    }
}

impl MainLayout {
    pub fn hit(&self, x: f32, y: f32) -> Option<MainHit> {
        HitList::new(&self.entries)
            .last_at(x, y)
            .map(|(_, h)| h.clone())
    }

    pub fn message_at(&self, x: f32, y: f32) -> Option<&str> {
        if !self.messages_area.contains(x, y) {
            return None;
        }
        HitList::new(&self.bubble_context_rects)
            .last_at(x, y)
            .map(|(_, id)| id.as_str())
    }

    pub fn max_messages_scroll(&self) -> f32 {
        (self.messages_content_height - self.messages_area.height()).max(0.0)
    }

    pub fn max_drawer_scroll(&self) -> f32 {
        (self.drawer_content_height - self.drawer_body_area.height()).max(0.0)
    }
}

pub struct ViewContext<'a> {
    pub tab: SidebarTab,
    pub drawer: RightDrawer,
    pub agents: &'a [PeerAgent],
    pub agent_map: &'a HashMap<String, PeerAgent>,
    pub active_blueprint_id: Option<&'a str>,
    pub conversations: &'a [PeerConversation],
    pub active_conv_id: Option<&'a str>,
    pub messages: &'a [PeerMessage],
    pub stickers: &'a [StickerItem],
    pub sticker_map: &'a HashMap<String, StickerItem>,
    pub workspace_docs: &'a [WorkspaceFileCardMeta],
    pub user_libraries: &'a [(String, String)],
    pub moments: &'a [MomentPost],
    pub sim_report: Option<&'a SimulationReport>,
    pub agenda_brief: &'a AgendaContextBrief,
    pub kb_snippets: &'a [KnowledgeSnippet],
    pub open_loops: &'a [OpenLoopHook],
    pub lexicon: &'a [SharedLexiconEntry],
    pub memories: &'a [EpisodicMemory],
    pub global_providers: &'a [AiProvider],
    pub active_global_provider: Option<&'a AiProvider>,
    pub typing_agent_name: Option<&'a str>,
    pub debouncing_listen: bool,
    pub sticker_picker_open: bool,
    pub sticker_searching: bool,
    pub doc_picker_open: bool,
    pub quote_msg: Option<&'a PeerMessage>,
    pub hovered_hit: Option<&'a MainHit>,
    pub hovered_sidebar_hit: Option<&'a SidebarHit>,
    pub sidebar_scroll: f32,
    pub roles_scroll: f32,
    pub messages_scroll: f32,
    pub moments_scroll: f32,
    pub drawer_scroll: f32,
}

pub(super) const SINGLE_FIELD_PAD_X: f32 = 10.0;
pub(super) const SEARCH_FIELD_PAD_LEFT: f32 = 32.0;

pub(super) fn paint_icon_badge(
    list: &mut DrawList,
    rect: Rect,
    icon: Icon,
    icon_size: f32,
    tint: u32,
    p: &Palette,
) {
    let dark = theme::is_dark(p);
    let bg = theme::mix(
        tint,
        if dark { p.surface_elevated } else { 0xFFFFFF },
        if dark { 0.22 } else { 0.12 },
    );
    let border = theme::mix(tint, p.border, if dark { 0.42 } else { 0.34 });
    list.rounded_rect_alpha(
        rect,
        surfaces::CONTROL_RADIUS,
        bg,
        if dark { 0.90 } else { 0.95 },
    );
    list.rounded_border(rect, surfaces::CONTROL_RADIUS, border);
    list.icon_centered(
        rect,
        icon,
        icon_size,
        if tint == p.accent {
            p.accent_text()
        } else {
            tint
        },
    );
}

pub(super) fn paint_pill_badge(
    list: &mut DrawList,
    rect: Rect,
    label: &str,
    accent: bool,
    p: &Palette,
) {
    let dark = theme::is_dark(p);
    let (fill, alpha, border, fg) = if accent {
        (
            theme::mix(
                p.accent,
                if dark { p.surface_elevated } else { 0xFFFFFF },
                if dark { 0.24 } else { 0.12 },
            ),
            if dark { 0.90 } else { 0.96 },
            theme::mix(p.accent, p.border, 0.46),
            p.accent_text(),
        )
    } else {
        (
            if dark {
                p.surface_elevated
            } else {
                p.surface_muted
            },
            if dark { 0.85 } else { 0.95 },
            surfaces::card_border_color(p),
            p.muted,
        )
    };
    list.rounded_rect_alpha(rect, theme::RADIUS_SMALL, fill, alpha);
    list.rounded_border(rect, theme::RADIUS_SMALL, border);
    list.text_aligned(
        rect,
        text::ellipsize(label, TextStyle::Tiny, (rect.width() - 8.0).max(1.0)),
        TextStyle::Tiny,
        fg,
        Align::Center,
    );
}

pub(super) fn paint_well_singleline(
    list: &mut DrawList,
    field: &mut TextField,
    rect: Rect,
    focused: bool,
    hovered: bool,
    masked: bool,
    p: &Palette,
) {
    surfaces::input_well(list, rect, focused, hovered, p);
    let look = surfaces::bare_field_look(SINGLE_FIELD_PAD_X, SINGLE_FIELD_PAD_X, None);
    if masked {
        field.paint_masked(list, rect, focused, p, look);
    } else {
        field.paint(list, rect, focused, p, look);
    }
}

pub(super) fn paint_well_multiline(
    list: &mut DrawList,
    field: &mut TextField,
    rect: Rect,
    focused: bool,
    hovered: bool,
    p: &Palette,
) {
    surfaces::input_well(list, rect, focused, hovered, p);
    field.paint_multiline_with_look(
        list,
        rect,
        focused,
        p,
        surfaces::bare_field_look(0.0, 0.0, None),
    );
}

pub(super) fn paint_thin_scrollbar(
    list: &mut DrawList,
    track_right: f32,
    body: Rect,
    scroll: f32,
    content_height: f32,
    p: &Palette,
) {
    let max_sc = (content_height - body.height()).max(0.0);
    if max_sc > 1.0 && body.height() > 40.0 {
        let ratio = (body.height() / content_height.max(1.0)).clamp(0.10, 0.90);
        let thumb_h = (body.height() * ratio).max(26.0);
        let travel = (body.height() - thumb_h).max(1.0);
        let thumb_y = body.top + (scroll / max_sc).clamp(0.0, 1.0) * travel;
        list.rounded_rect_alpha(
            Rect::from_size(track_right - 6.0, thumb_y, 3.5, thumb_h),
            2.0,
            p.foreground,
            if theme::is_dark(p) { 0.28 } else { 0.20 },
        );
    }
}

pub(super) fn paint_section_band(
    list: &mut DrawList,
    x: f32,
    right: f32,
    y: f32,
    icon: Icon,
    title: &str,
    count: Option<usize>,
    subtitle: Option<&str>,
    p: &Palette,
) {
    list.icon_centered(
        Rect::from_size(x, y + 3.0, 16.0, 16.0),
        icon,
        14.0,
        p.accent_text(),
    );
    let title_x = x + 22.0;
    let title_w = text::measure(title, TextStyle::Label) + 4.0;
    list.text_run(
        Rect::new(title_x, y, (title_x + title_w).min(right), y + 22.0),
        title,
        TextStyle::Label,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    let mut cursor_x = title_x + title_w + 6.0;
    if let Some(n) = count {
        let count_s = n.to_string();
        let bw = (text::measure(&count_s, TextStyle::Tiny) + 12.0).max(20.0);
        if cursor_x + bw < right - 12.0 {
            paint_pill_badge(
                list,
                Rect::from_size(cursor_x, y + 2.0, bw, 18.0),
                &count_s,
                n > 0,
                p,
            );
            cursor_x += bw + 10.0;
        }
    }
    let mut line_end = right;
    if let Some(sub) = subtitle.filter(|s| !s.is_empty()) {
        let sub_w = text::measure(sub, TextStyle::Tiny) + 4.0;
        let avail = (right - cursor_x - 20.0).max(0.0);
        if avail > 64.0 {
            let draw_w = sub_w.min(avail);
            list.text_aligned(
                Rect::new(right - draw_w, y + 2.0, right, y + 21.0),
                text::ellipsize(sub, TextStyle::Tiny, draw_w),
                TextStyle::Tiny,
                p.muted,
                Align::Trailing,
            );
            line_end = right - draw_w - 10.0;
        }
    }
    if line_end > cursor_x + 12.0 {
        list.hline(cursor_x, line_end, y + 11.0, p.border);
    }
}

pub(super) fn clean_status_label(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(first) = trimmed.chars().next() {
        if first as u32 >= 0x2600 && !first.is_alphanumeric() {
            return trimmed[first.len_utf8()..].trim();
        }
    }
    trimmed
}

pub fn format_short_time(ts_ms: i64, now_ms: i64) -> String {
    if ts_ms <= 0 {
        return String::new();
    }
    let diff_sec = ((now_ms - ts_ms).max(0)) / 1000;
    if diff_sec < 60 {
        return mochi_i18n::pick("刚刚", "Just now").to_owned();
    }
    if diff_sec < 3600 {
        return format!("{}{}", diff_sec / 60, mochi_i18n::pick("分钟前", "m"));
    }
    if let Some(dt) = chrono::DateTime::from_timestamp_millis(ts_ms) {
        let local = dt.with_timezone(&chrono::Local);
        return local.format("%H:%M").to_string();
    }
    String::new()
}

pub fn paint_avatar_badge(
    list: &mut DrawList,
    rect: Rect,
    avatar_preset: &str,
    accent: u32,
    online_dot: Option<bool>,
    p: &Palette,
) {
    avatars::paint_illustrated_avatar(list, rect, avatar_preset, accent, online_dot, p);
}

pub fn paint_sidebar(
    list: &mut DrawList,
    area: Rect,
    search: &mut TextField,
    search_focused: bool,
    ctx: &ViewContext<'_>,
    now_ms: i64,
    p: &Palette,
) -> SidebarLayout {
    let mut out = SidebarLayout::default();
    if area.is_empty() {
        return out;
    }
    let p = &surfaces::material_palette(p);
    list.push_clip(area);
    list.surface(area, p.area_sidebar_default);

    let pad = 12.0;
    let mut y = area.top + 12.0;

    // ── 顶部标题与快捷操作 ──
    let title_str = mochi_i18n::text("ui.navigation.item.peers");
    let title_w = text::measure(title_str, TextStyle::Body16) + 4.0;
    let header_right = area.right - pad - 66.0;
    let title_rect = Rect::new(
        area.left + pad,
        y,
        header_right.max(area.left + pad + 40.0),
        y + 28.0,
    );
    list.text_run(
        title_rect,
        title_str,
        TextStyle::Body16,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );

    let count_n = if ctx.tab == SidebarTab::Contacts {
        ctx.agents.len()
    } else {
        ctx.conversations.len()
    };
    let count_s = count_n.to_string();
    let count_w = (text::measure(&count_s, TextStyle::Tiny) + 12.0).max(20.0);
    let badge_x = area.left + pad + title_w + 6.0;
    if badge_x + count_w < header_right - 4.0 {
        paint_pill_badge(
            list,
            Rect::from_size(badge_x, y + 5.0, count_w, 18.0),
            &count_s,
            false,
            p,
        );
    }

    let import_btn = Rect::from_size(area.right - pad - 60.0, y, 28.0, 28.0);
    let add_btn = Rect::from_size(area.right - pad - 28.0, y, 28.0, 28.0);
    let import_hover = ctx.hovered_sidebar_hit == Some(&SidebarHit::ImportCard);
    let add_hover = ctx.hovered_sidebar_hit == Some(&SidebarHit::NewAgent);
    surfaces::button(
        list,
        import_btn,
        Some(Icon::UPLOAD),
        "",
        ButtonTone::Secondary,
        import_hover,
        false,
        p,
    );
    out.entries.push((import_btn, SidebarHit::ImportCard));

    surfaces::button(
        list,
        add_btn,
        Some(Icon::PLUS),
        "",
        ButtonTone::Primary,
        add_hover,
        false,
        p,
    );
    out.entries.push((add_btn, SidebarHit::NewAgent));
    y += 38.0;

    // ── 搜索底槽（与全局设置/市场统一）──
    let search_rect = Rect::new(area.left + pad, y, area.right - pad, y + 34.0);
    let search_hover = ctx.hovered_sidebar_hit == Some(&SidebarHit::SearchField);
    surfaces::input_well(list, search_rect, search_focused, search_hover, p);
    list.icon_centered(
        Rect::new(
            search_rect.left + 9.0,
            search_rect.top,
            search_rect.left + 27.0,
            search_rect.bottom,
        ),
        Icon::SEARCH,
        14.0,
        if search_focused { p.accent } else { p.muted },
    );
    search.paint(
        list,
        search_rect,
        search_focused,
        p,
        surfaces::bare_field_look(SEARCH_FIELD_PAD_LEFT, 10.0, None),
    );
    out.search_rect = search_rect;
    out.entries.push((search_rect, SidebarHit::SearchField));
    y += 42.0;

    // ── 凹槽分段切换条 ──
    let seg_bar = Rect::new(area.left + pad, y, area.right - pad, y + 32.0);
    surfaces::segmented_track(list, seg_bar, p);
    let tabs = [
        (SidebarTab::Chats, mochi_i18n::text("ui.peers.tab.chats")),
        (
            SidebarTab::Contacts,
            mochi_i18n::text("ui.peers.tab.contacts"),
        ),
        (
            SidebarTab::Moments,
            mochi_i18n::text("ui.peers.tab.moments"),
        ),
        (
            SidebarTab::Simulator,
            mochi_i18n::text("ui.peers.tab.simulator"),
        ),
    ];
    let seg_w = (seg_bar.width() - 4.0) / 4.0;
    for (idx, (t, label)) in tabs.iter().enumerate() {
        let r = Rect::from_size(
            seg_bar.left + 2.0 + idx as f32 * seg_w,
            seg_bar.top + 2.0,
            seg_w,
            seg_bar.height() - 4.0,
        );
        let active = ctx.tab == *t;
        let hovered = ctx.hovered_sidebar_hit == Some(&SidebarHit::SwitchTab(*t));
        surfaces::segmented_item(
            list,
            r,
            None,
            label,
            active,
            hovered,
            false,
            TextStyle::Caption,
            p,
        );
        out.entries.push((r, SidebarHit::SwitchTab(*t)));
    }
    y += 42.0;
    list.hline(area.left, area.right, y, p.border);
    y += 1.0;

    let list_area = Rect::new(area.left, y, area.right, area.bottom);
    out.list_area = list_area;
    list.push_clip(list_area);

    let q = search.text().trim().to_lowercase();
    let mut cy = list_area.top + 8.0 - ctx.sidebar_scroll;

    if ctx.tab == SidebarTab::Contacts {
        if ctx.agents.is_empty() {
            let msg = mochi_i18n::pick(
                "暂无角色模板，点击右上角 + 创建",
                "No blueprints yet — click +",
            );
            let lines = chat_paint::wrap_lines(
                msg,
                TextStyle::Tiny,
                (area.width() - pad * 2.0 - 28.0).max(80.0),
            );
            let empty_h = 56.0 + lines.len() as f32 * 18.0;
            let empty_r = Rect::new(
                area.left + pad,
                cy + 10.0,
                area.right - pad,
                cy + 10.0 + empty_h,
            );
            surfaces::card_box(list, empty_r, surfaces::SECTION_RADIUS, false, false, p);
            list.icon_centered(
                Rect::from_size(
                    empty_r.left + (empty_r.width() - 24.0) * 0.5,
                    empty_r.top + 14.0,
                    24.0,
                    24.0,
                ),
                Icon::USER_ROUND,
                18.0,
                p.muted,
            );
            let mut ty = empty_r.top + 44.0;
            for line in lines {
                list.text_aligned(
                    Rect::new(empty_r.left + 14.0, ty, empty_r.right - 14.0, ty + 18.0),
                    line,
                    TextStyle::Tiny,
                    p.muted,
                    Align::Center,
                );
                ty += 18.0;
            }
        }
        for agent in ctx.agents {
            if !q.is_empty()
                && !agent.name.to_lowercase().contains(&q)
                && !agent.role_tag.to_lowercase().contains(&q)
            {
                continue;
            }
            let row = Rect::new(area.left + 8.0, cy, area.right - 8.0, cy + 64.0);
            let selected = ctx.active_blueprint_id == Some(agent.id.as_str());
            let hovered = ctx
                .hovered_sidebar_hit
                .is_some_and(|h| matches!(h, SidebarHit::SelectContact(id) if id == &agent.id));
            if row.bottom > list_area.top && row.top < list_area.bottom {
                if selected {
                    list.rounded_rect(row, theme::RADIUS_CONTROL, p.selection_background());
                    list.rounded_border(row, theme::RADIUS_CONTROL, p.selection_border());
                    list.rounded_rect(
                        Rect::new(
                            row.left + 3.0,
                            row.top + 10.0,
                            row.left + 6.0,
                            row.bottom - 10.0,
                        ),
                        1.5,
                        p.accent,
                    );
                } else if hovered {
                    list.rounded_rect(row, theme::RADIUS_CONTROL, p.hover_background());
                }
                paint_avatar_badge(
                    list,
                    Rect::from_size(row.left + 10.0, row.top + 11.0, 42.0, 42.0),
                    &agent.avatar_preset,
                    agent.accent_color,
                    None,
                    p,
                );
                let name_r = Rect::new(
                    row.left + 62.0,
                    row.top + 10.0,
                    row.right - 10.0,
                    row.top + 31.0,
                );
                list.text_run(
                    name_r,
                    text::ellipsize(&agent.role_tag, TextStyle::Label, name_r.width()),
                    TextStyle::Label,
                    p.foreground,
                    Align::Leading,
                    if selected {
                        Emphasis::Bold
                    } else {
                        Emphasis::None
                    },
                );
                let inst_count = ctx
                    .conversations
                    .iter()
                    .filter(|c| c.blueprint_agent_id == agent.id)
                    .count();
                let sub = if inst_count > 0 {
                    format!("已创建 {} 位伙伴", inst_count)
                } else {
                    "角色模板".to_owned()
                };
                let status_r = Rect::new(
                    row.left + 62.0,
                    row.top + 34.0,
                    row.right - 10.0,
                    row.bottom - 8.0,
                );
                list.text(
                    status_r,
                    text::ellipsize(&sub, TextStyle::Tiny, status_r.width()),
                    TextStyle::Tiny,
                    if inst_count > 0 {
                        p.accent_text()
                    } else {
                        p.muted
                    },
                );
                out.entries
                    .push((row, SidebarHit::SelectContact(agent.id.clone())));
            }
            cy += 68.0;
        }
    } else {
        if ctx.conversations.is_empty() {
            let msg = mochi_i18n::pick(
                "前往「角色」页开启对话",
                "Start a conversation from Characters",
            );
            let lines = chat_paint::wrap_lines(
                msg,
                TextStyle::Tiny,
                (area.width() - pad * 2.0 - 28.0).max(80.0),
            );
            let empty_h = 56.0 + lines.len() as f32 * 18.0;
            let empty_r = Rect::new(
                area.left + pad,
                cy + 10.0,
                area.right - pad,
                cy + 10.0 + empty_h,
            );
            surfaces::card_box(list, empty_r, surfaces::SECTION_RADIUS, false, false, p);
            list.icon_centered(
                Rect::from_size(
                    empty_r.left + (empty_r.width() - 24.0) * 0.5,
                    empty_r.top + 14.0,
                    24.0,
                    24.0,
                ),
                Icon::MESSAGE_SQUARE,
                18.0,
                p.muted,
            );
            let mut ty = empty_r.top + 44.0;
            for line in lines {
                list.text_aligned(
                    Rect::new(empty_r.left + 14.0, ty, empty_r.right - 14.0, ty + 18.0),
                    line,
                    TextStyle::Tiny,
                    p.muted,
                    Align::Center,
                );
                ty += 18.0;
            }
        }
        for conv in ctx.conversations {
            if !q.is_empty()
                && !conv.title.to_lowercase().contains(&q)
                && !conv.last_message_preview.to_lowercase().contains(&q)
            {
                continue;
            }
            let row = Rect::new(area.left + 8.0, cy, area.right - 8.0, cy + 64.0);
            let selected = ctx.active_conv_id == Some(conv.id.as_str())
                && matches!(ctx.tab, SidebarTab::Chats);
            let hovered = ctx
                .hovered_sidebar_hit
                .is_some_and(|h| matches!(h, SidebarHit::SelectConversation(id) if id == &conv.id));
            if row.bottom > list_area.top && row.top < list_area.bottom {
                if selected {
                    list.rounded_rect(row, theme::RADIUS_CONTROL, p.selection_background());
                    list.rounded_border(row, theme::RADIUS_CONTROL, p.selection_border());
                    list.rounded_rect(
                        Rect::new(
                            row.left + 3.0,
                            row.top + 10.0,
                            row.left + 6.0,
                            row.bottom - 10.0,
                        ),
                        1.5,
                        p.accent,
                    );
                } else if hovered {
                    list.rounded_rect(row, theme::RADIUS_CONTROL, p.hover_background());
                } else if conv.is_pinned {
                    list.rounded_rect_alpha(
                        row,
                        6.0,
                        p.accent,
                        if theme::is_dark(p) { 0.08 } else { 0.045 },
                    );
                }

                let av_rect = Rect::from_size(row.left + 10.0, row.top + 11.0, 42.0, 42.0);
                let bp = ctx.agent_map.get(&conv.blueprint_agent_id).or_else(|| {
                    conv.member_agent_ids
                        .first()
                        .and_then(|id| ctx.agent_map.get(id))
                });
                let (av_preset, color, status_tail, awake) = if conv.kind == ConversationKind::Group
                {
                    ("group_squad", 0x6366F1, String::new(), None)
                } else if let Some(ag) = bp {
                    let chosen_av = if !conv.instance_avatar.trim().is_empty() {
                        conv.instance_avatar.as_str()
                    } else {
                        ag.avatar_preset.as_str()
                    };
                    (
                        chosen_av,
                        ag.accent_color,
                        clean_status_label(&ag.status_badge).to_owned(),
                        Some(!ag.status_badge.contains("睡")),
                    )
                } else {
                    (
                        conv.instance_avatar.as_str(),
                        0x3B82F6,
                        String::new(),
                        Some(true),
                    )
                };
                paint_avatar_badge(list, av_rect, av_preset, color, awake, p);

                if conv.unread_count > 0 {
                    let badge_txt = if conv.unread_count > 99 {
                        "99+".to_owned()
                    } else {
                        conv.unread_count.to_string()
                    };
                    let bw = (text::measure(&badge_txt, TextStyle::Tiny) + 10.0).max(18.0);
                    let br =
                        Rect::from_size(av_rect.right - bw * 0.52, av_rect.top - 4.0, bw, 17.0);
                    let badge_col = if conv.is_muted { p.muted } else { p.danger };
                    list.rounded_rect(br, 4.0, badge_col);
                    list.text_aligned(br, badge_txt, TextStyle::Tiny, 0xFFFFFF, Align::Center);
                }

                let time_str = format_short_time(conv.last_active_at, now_ms);
                let time_w = text::measure(&time_str, TextStyle::Tiny) + 4.0;
                let mut meta_left = row.right - 10.0 - time_w;
                let time_r = Rect::new(meta_left, row.top + 10.0, row.right - 10.0, row.top + 28.0);
                list.text_aligned(time_r, time_str, TextStyle::Tiny, p.muted, Align::Trailing);
                if conv.is_pinned {
                    meta_left -= 16.0;
                    list.icon_centered(
                        Rect::from_size(meta_left, row.top + 12.0, 14.0, 14.0),
                        Icon::PIN,
                        11.0,
                        p.accent_text(),
                    );
                }

                let title_r = Rect::new(
                    row.left + 62.0,
                    row.top + 9.0,
                    (meta_left - 6.0).max(row.left + 84.0),
                    row.top + 30.0,
                );
                let title_line = if status_tail.is_empty() {
                    conv.title.clone()
                } else {
                    format!("{} · {}", conv.title, status_tail)
                };
                let shown_title = text::ellipsize(&title_line, TextStyle::Label, title_r.width());
                list.text_run(
                    title_r,
                    shown_title,
                    TextStyle::Label,
                    p.foreground,
                    Align::Leading,
                    if selected {
                        Emphasis::Bold
                    } else {
                        Emphasis::None
                    },
                );

                let mut prev_right = row.right - 10.0;
                if conv.is_muted {
                    let mute_r = Rect::from_size(row.right - 24.0, row.top + 35.0, 14.0, 14.0);
                    list.icon_centered(mute_r, Icon::EYE_OFF, 12.0, p.muted);
                    prev_right = mute_r.left - 4.0;
                }
                let prev_r = Rect::new(
                    row.left + 62.0,
                    row.top + 34.0,
                    prev_right,
                    row.bottom - 8.0,
                );
                let shown_prev = text::ellipsize(
                    &conv.last_message_preview,
                    TextStyle::Caption,
                    prev_r.width(),
                );
                list.text(prev_r, shown_prev, TextStyle::Caption, p.muted);

                out.conv_context_rects.push((row, conv.id.clone()));
                out.entries
                    .push((row, SidebarHit::SelectConversation(conv.id.clone())));
            }
            cy += 68.0;
        }
    }

    out.content_height = (cy + ctx.sidebar_scroll - list_area.top + 10.0).max(0.0);
    paint_thin_scrollbar(
        list,
        area.right,
        list_area,
        ctx.sidebar_scroll,
        out.content_height,
        p,
    );
    list.pop_clip();
    list.border_right(area, p.border);
    list.pop_clip();
    out
}

#[cfg(test)]
mod tests;

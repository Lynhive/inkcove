//! 多角色伙伴（Peers）核心数据模型：
//! 包含角色模板（Role Blueprint）、对话实例（Conversation Instance）、不可变初始锁定条件、
//! 有界性格微调（±15%）、18 维性格与声纹向量、富媒体跳转卡片（链接 / 墨池文档 / 日程）与分层记忆沉淀模型。

use serde::{Deserialize, Serialize};

/// 对话实例化后，性格与声纹向量允许围绕模板基线微调的最大幅度（±15%）。
pub const MAX_INSTANCE_TUNE_DELTA: f32 = 0.15;

/// 8 维 OC 性格内核连续向量（每一维取值 `0.0 ~ 1.0`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct OcPersonalityVector {
    pub social_energy: f32,
    pub warmth: f32,
    pub sharpness: f32,
    pub volatility: f32,
    pub dominance_bias: f32,
    pub playfulness: f32,
    pub attachment: f32,
    pub rigor: f32,
}

impl Default for OcPersonalityVector {
    fn default() -> Self {
        Self {
            social_energy: 0.62,
            warmth: 0.68,
            sharpness: 0.42,
            volatility: 0.45,
            dominance_bias: 0.48,
            playfulness: 0.60,
            attachment: 0.55,
            rigor: 0.58,
        }
    }
}

impl OcPersonalityVector {
    pub const COUNT: usize = 8;

    pub fn get(&self, idx: usize) -> f32 {
        match idx {
            0 => self.social_energy,
            1 => self.warmth,
            2 => self.sharpness,
            3 => self.volatility,
            4 => self.dominance_bias,
            5 => self.playfulness,
            6 => self.attachment,
            _ => self.rigor,
        }
    }

    pub fn set(&mut self, idx: usize, val: f32) {
        let v = val.clamp(0.0, 1.0);
        match idx {
            0 => self.social_energy = v,
            1 => self.warmth = v,
            2 => self.sharpness = v,
            3 => self.volatility = v,
            4 => self.dominance_bias = v,
            5 => self.playfulness = v,
            6 => self.attachment = v,
            _ => self.rigor = v,
        }
    }

    /// 将实例微调向量严格钳制在模板基线的 `[base - max_delta, base + max_delta]` 区间内。
    pub fn clamped_around(&self, baseline: &Self, max_delta: f32) -> Self {
        let mut out = self.clone();
        let d = max_delta.clamp(0.0, 1.0);
        for i in 0..Self::COUNT {
            let b = baseline.get(i);
            let lo = (b - d).max(0.0);
            let hi = (b + d).min(1.0);
            out.set(i, self.get(i).clamp(lo, hi));
        }
        out
    }
}

/// 10 维 OC 语气、语调与打字声纹向量（每一维取值 `0.0 ~ 1.0`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct OcVoiceVector {
    pub utterance_length: f32,
    pub burst_splitting: f32,
    pub colloquialism: f32,
    pub particle_density: f32,
    pub punctuation_drive: f32,
    pub curiosity_hook: f32,
    pub self_banter: f32,
    pub sticker_affinity: f32,
    pub typing_tempo: f32,
    pub night_owl: f32,
}

impl Default for OcVoiceVector {
    fn default() -> Self {
        Self {
            utterance_length: 0.28,
            burst_splitting: 0.76,
            colloquialism: 0.82,
            particle_density: 0.45,
            punctuation_drive: 0.35,
            curiosity_hook: 0.55,
            self_banter: 0.58,
            sticker_affinity: 0.34,
            typing_tempo: 0.65,
            night_owl: 0.42,
        }
    }
}

impl OcVoiceVector {
    pub const COUNT: usize = 10;

    pub fn get(&self, idx: usize) -> f32 {
        match idx {
            0 => self.utterance_length,
            1 => self.burst_splitting,
            2 => self.colloquialism,
            3 => self.particle_density,
            4 => self.punctuation_drive,
            5 => self.curiosity_hook,
            6 => self.self_banter,
            7 => self.sticker_affinity,
            8 => self.typing_tempo,
            _ => self.night_owl,
        }
    }

    pub fn set(&mut self, idx: usize, val: f32) {
        let v = val.clamp(0.0, 1.0);
        match idx {
            0 => self.utterance_length = v,
            1 => self.burst_splitting = v,
            2 => self.colloquialism = v,
            3 => self.particle_density = v,
            4 => self.punctuation_drive = v,
            5 => self.curiosity_hook = v,
            6 => self.self_banter = v,
            7 => self.sticker_affinity = v,
            8 => self.typing_tempo = v,
            _ => self.night_owl = v,
        }
    }

    pub fn clamped_around(&self, baseline: &Self, max_delta: f32) -> Self {
        let mut out = self.clone();
        let d = max_delta.clamp(0.0, 1.0);
        for i in 0..Self::COUNT {
            let b = baseline.get(i);
            let lo = (b - d).max(0.0);
            let hi = (b + d).min(1.0);
            out.set(i, self.get(i).clamp(lo, hi));
        }
        out
    }
}

/// 显式语感与关系锚点槽：锁定角色的称呼、口癖、尾音、雷区与个人日常背景。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct OcVoiceAnchors {
    pub relationship_dynamic: String,
    pub self_reference: String,
    pub user_address: String,
    pub catchphrases: String,
    pub ending_particles: String,
    pub taboo_phrases: String,
    pub life_context: String,
}

impl Default for OcVoiceAnchors {
    fn default() -> Self {
        Self {
            relationship_dynamic: "认识很久的熟人朋友，说话随意不客套".into(),
            self_reference: "我".into(),
            user_address: "不带称呼直接说事".into(),
            catchphrases: "讲道理, 难顶, 离谱".into(),
            ending_particles: "呗, 啊".into(),
            taboo_phrases: "绝不说加油宝子、绝不复述总结对方原话、绝不列123点".into(),
            life_context: "平时自己也在看书忙手头的事，累了会去泡杯热饮放空".into(),
        }
    }
}

/// 角色模板定义的「实例化初始条件」字段规格：支持预设选项胶囊点选 + 自由文本输入组合。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ConditionFieldSpec {
    pub key: String,
    pub label: String,
    pub placeholder: String,
    pub options: Vec<String>,
    pub required: bool,
}

impl Default for ConditionFieldSpec {
    fn default() -> Self {
        Self {
            key: "progress".into(),
            label: "当前进度".into(),
            placeholder: "点选上方档位，或直接输入具体进度细节…".into(),
            options: Vec::new(),
            required: true,
        }
    }
}

pub fn default_condition_schema() -> Vec<ConditionFieldSpec> {
    vec![
        ConditionFieldSpec {
            key: "peer_progress".into(),
            label: "当前阶段与进度".into(),
            placeholder: "可点选预设，或直接输入具体章节/阶段…".into(),
            options: vec![
                "刚起步开荒（从第一章重头推进）".into(),
                "一轮进行中（已过基础篇，正啃中段核心）".into(),
                "二轮强化复盘（刷真题查漏补缺）".into(),
            ],
            required: true,
        },
        ConditionFieldSpec {
            key: "peer_profile".into(),
            label: "现有基础底子".into(),
            placeholder: "描述基础强弱项或跨考/本专业背景…".into(),
            options: Vec::new(),
            required: true,
        },
        ConditionFieldSpec {
            key: "target_goal".into(),
            label: "核心目标与时间节点".into(),
            placeholder: "填写目标院校/分数线或截止时间节点…".into(),
            options: Vec::new(),
            required: true,
        },
        ConditionFieldSpec {
            key: "extra_pact".into(),
            label: "日常对账约定（选填）".into(),
            placeholder: "如：每晚十点半互报进度，别灌鸡汤".into(),
            options: Vec::new(),
            required: false,
        },
    ]
}

/// 角色实例的「真实日历自主学习与平行知识库」运行时状态。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct AutonomousStudyState {
    pub enabled: bool,
    pub subject_domain: String, // e.g. "cs408"
    pub peer_library_name: String,
    pub peer_library_path: String,
    pub target_school: String,
    pub target_intel_summary: String,
    pub peer_profile: String,
    pub daily_nodes_pace: usize,
    pub start_node_index: usize,
    pub current_node_index: usize,
    pub last_study_date: String, // YYYY-MM-DD
    pub today_plan_note: String,
    pub completed_notes: Vec<String>,
}

/// 对话实例化时填写并永久锁定的单条初始条件。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct InitialConditionEntry {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct BigFiveTraits {
    pub openness: f32,
    pub conscientiousness: f32,
    pub extraversion: f32,
    pub agreeableness: f32,
    pub neuroticism: f32,
}

impl Default for BigFiveTraits {
    fn default() -> Self {
        Self {
            openness: 0.70,
            conscientiousness: 0.65,
            extraversion: 0.62,
            agreeableness: 0.65,
            neuroticism: 0.42,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct AffectiveAndSocialState {
    pub pleasure: f32,
    pub arousal: f32,
    pub dominance: f32,
    pub updated_at: i64,
    pub familiarity: f32,
    pub trust: f32,
    pub unanswered_streak: u32,
}

impl Default for AffectiveAndSocialState {
    fn default() -> Self {
        Self {
            pleasure: 0.25,
            arousal: 0.15,
            dominance: 0.0,
            updated_at: 0,
            familiarity: 0.65,
            trust: 0.70,
            unanswered_streak: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct BehavioralDistributionConfig {
    pub weekday_circadian: [f32; 24],
    pub weekend_circadian: [f32; 24],
    pub base_lambda_per_hour: f32,
    pub post_chat_alpha: f32,
    pub post_chat_beta: f32,
    pub backoff_k: f32,
    pub dm_trigger_threshold: f32,
    pub moments_trigger_threshold: f32,
    pub short_burst_prob: f32,
    pub avg_bubble_chars: f32,
    pub sticker_prob: f32,
    pub chars_per_sec_mean: f32,
}

impl Default for BehavioralDistributionConfig {
    fn default() -> Self {
        Self {
            weekday_circadian: build_circadian_curve(0.42, false),
            weekend_circadian: build_circadian_curve(0.42, true),
            base_lambda_per_hour: 0.14,
            post_chat_alpha: 0.44,
            post_chat_beta: 1.80,
            backoff_k: 1.38,
            dm_trigger_threshold: 0.76,
            moments_trigger_threshold: 0.44,
            short_burst_prob: 0.88,
            avg_bubble_chars: 10.0,
            sticker_prob: 0.34,
            chars_per_sec_mean: 4.8,
        }
    }
}

pub fn build_circadian_curve(night_owl: f32, weekend: bool) -> [f32; 24] {
    let n = night_owl.clamp(0.0, 1.0);
    let morning = [
        0.0, 0.0, 0.0, 0.0, 0.0, 0.05, 0.35, 0.78, 0.90, 0.92, 0.88, 0.68, 0.30, 0.25, 0.82, 0.90,
        0.90, 0.72, 0.65, 0.86, 0.92, 0.85, 0.45, 0.05,
    ];
    let owl = [
        0.88, 0.76, 0.42, 0.08, 0.0, 0.0, 0.0, 0.0, 0.02, 0.18, 0.42, 0.58, 0.64, 0.70, 0.78, 0.82,
        0.85, 0.80, 0.76, 0.85, 0.92, 0.95, 0.98, 0.95,
    ];
    let mut out = [0.0f32; 24];
    for h in 0..24 {
        let shift_h = if weekend && (7..=10).contains(&h) {
            h - 1
        } else {
            h
        };
        out[h] = (morning[shift_h] * (1.0 - n) + owl[h] * n).clamp(0.0, 1.0);
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum PeerAiMode {
    #[default]
    InheritGlobal,
    SelectProvider {
        #[serde(default)]
        provider_id: String,
        #[serde(default)]
        model_override: String,
    },
    CustomProvider {
        #[serde(default)]
        name: String,
        #[serde(default)]
        protocol: String,
        #[serde(default)]
        base_url: String,
        #[serde(default)]
        model: String,
    },
}

/// 10 款内置非文字插画头像预设 ID 与名称。
pub const PRESET_AVATARS: &[(&str, &str)] = &[
    ("study_headphones", "耳机少年"),
    ("glasses_cool", "黑框学姐"),
    ("hoodie_nightowl", "兜帽极客"),
    ("beanie_sunny", "针织暖阳"),
    ("cat_orange", "橘猫研友"),
    ("shiba_deskmate", "柴犬同桌"),
    ("panda_coffee", "熬夜熊猫"),
    ("rabbit_earphone", "垂耳兔"),
    ("astronaut_pixel", "星际宇航"),
    ("cap_sporty", "反戴帽少年"),
];

fn default_avatar_preset() -> String {
    "study_headphones".into()
}

fn default_true() -> bool {
    true
}

/// 角色与对话实例的工具及上下文挂载开关：
/// 个人日程和个人知识库的读取权限默认关闭。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct PeerMountConfig {
    #[serde(default = "default_true")]
    pub enable_web_search: bool,
    pub mount_agenda: bool,
    pub mount_workspace_kb: bool,
    pub kb_paths: Vec<String>,
    pub feed_urls: Vec<String>,
    pub desktop_awareness: bool,
    #[serde(default)]
    pub web_radar_enabled: bool,
    #[serde(default)]
    pub web_radar_interval_mins: u32,
    #[serde(default)]
    pub web_radar_queries: Vec<String>,
}

impl Default for PeerMountConfig {
    fn default() -> Self {
        Self {
            enable_web_search: true,
            mount_agenda: false,
            mount_workspace_kb: false,
            kb_paths: Vec::new(),
            feed_urls: Vec::new(),
            desktop_awareness: false,
            web_radar_enabled: false,
            web_radar_interval_mins: 0,
            web_radar_queries: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct DialogueExemplar {
    pub scene: String,
    pub user_says: String,
    pub agent_bubbles: Vec<String>,
}

impl Default for DialogueExemplar {
    fn default() -> Self {
        Self {
            scene: "casual".into(),
            user_says: String::new(),
            agent_bubbles: Vec::new(),
        }
    }
}

/// 角色模板（Role Blueprint）：定义在「角色」页中，支持从中设定不可变初始条件并实例化出对话会话。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PeerAgent {
    pub id: String,
    pub name: String,
    pub role_tag: String,
    pub avatar_glyph: String,
    #[serde(default = "default_avatar_preset")]
    pub avatar_preset: String,
    pub accent_color: u32,
    pub status_badge: String,
    pub bio: String,
    pub persona_prompt: String,
    pub knowledge_boundary: String,
    pub personality: OcPersonalityVector,
    pub voice: OcVoiceVector,
    pub anchors: OcVoiceAnchors,
    #[serde(default = "default_condition_schema")]
    pub condition_schema: Vec<ConditionFieldSpec>,
    pub big_five: BigFiveTraits,
    pub affect: AffectiveAndSocialState,
    pub dist: BehavioralDistributionConfig,
    pub ai_mode: PeerAiMode,
    pub mounts: PeerMountConfig,
    pub exemplars: Vec<DialogueExemplar>,
    pub is_muted: bool,
    pub last_proactive_at: i64,
    pub pending_stimulus: f32,
    pub pending_stimulus_reason: String,
}

impl Default for PeerAgent {
    fn default() -> Self {
        let mut ag = Self {
            id: String::new(),
            name: "未命名角色".into(),
            role_tag: "自定义角色模板".into(),
            avatar_glyph: String::new(),
            avatar_preset: default_avatar_preset(),
            accent_color: 0x3B82F6,
            status_badge: "☕ 在翻书发呆".into(),
            bio: String::new(),
            persona_prompt: String::new(),
            knowledge_boundary: String::new(),
            personality: OcPersonalityVector::default(),
            voice: OcVoiceVector::default(),
            anchors: OcVoiceAnchors::default(),
            condition_schema: default_condition_schema(),
            big_five: BigFiveTraits::default(),
            affect: AffectiveAndSocialState::default(),
            dist: BehavioralDistributionConfig::default(),
            ai_mode: PeerAiMode::InheritGlobal,
            mounts: PeerMountConfig::default(),
            exemplars: Vec::new(),
            is_muted: false,
            last_proactive_at: 0,
            pending_stimulus: 0.0,
            pending_stimulus_reason: String::new(),
        };
        ag.sync_vectors_to_runtime();
        ag
    }
}

impl PeerAgent {
    pub fn sync_vectors_to_runtime(&mut self) {
        let p = &self.personality;
        let v = &self.voice;

        self.big_five = BigFiveTraits {
            openness: (p.playfulness * 0.65 + (1.0 - p.rigor) * 0.15 + 0.20).clamp(0.0, 1.0),
            conscientiousness: p.rigor.clamp(0.0, 1.0),
            extraversion: p.social_energy.clamp(0.0, 1.0),
            agreeableness: (p.warmth * 0.60 + (1.0 - p.sharpness) * 0.40).clamp(0.0, 1.0),
            neuroticism: p.volatility.clamp(0.0, 1.0),
        };

        self.dist.weekday_circadian = build_circadian_curve(v.night_owl, false);
        self.dist.weekend_circadian = build_circadian_curve(v.night_owl, true);
        self.dist.base_lambda_per_hour =
            (0.04 + 0.22 * (p.attachment * 0.65 + p.social_energy * 0.35)).clamp(0.03, 0.35);
        self.dist.post_chat_alpha = (0.22 + 0.42 * p.attachment).clamp(0.15, 0.70);
        self.dist.backoff_k = (1.65 - 0.45 * p.attachment).clamp(1.05, 1.80);
        self.dist.short_burst_prob = (0.96 - 0.32 * v.utterance_length).clamp(0.55, 0.97);
        self.dist.avg_bubble_chars = (5.5 + 18.0 * v.utterance_length).clamp(5.0, 26.0);
        self.dist.sticker_prob = v.sticker_affinity.clamp(0.0, 0.85);
        self.dist.chars_per_sec_mean = (2.8 + 4.4 * v.typing_tempo).clamp(2.4, 7.8);
    }

    pub fn to_capsule(&self) -> PersonaCapsule {
        PersonaCapsule {
            schema_version: 4,
            name: self.name.clone(),
            role_tag: self.role_tag.clone(),
            avatar_glyph: self.avatar_glyph.clone(),
            avatar_preset: self.avatar_preset.clone(),
            accent_color: self.accent_color,
            bio: self.bio.clone(),
            persona_prompt: self.persona_prompt.clone(),
            knowledge_boundary: self.knowledge_boundary.clone(),
            personality: self.personality.clone(),
            voice: self.voice.clone(),
            anchors: self.anchors.clone(),
            condition_schema: self.condition_schema.clone(),
            big_five: self.big_five.clone(),
            dist: self.dist.clone(),
            mounts: self.mounts.clone(),
            exemplars: self.exemplars.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PersonaCapsule {
    pub schema_version: u32,
    pub name: String,
    pub role_tag: String,
    pub avatar_glyph: String,
    #[serde(default = "default_avatar_preset")]
    pub avatar_preset: String,
    pub accent_color: u32,
    pub bio: String,
    pub persona_prompt: String,
    pub knowledge_boundary: String,
    pub personality: OcPersonalityVector,
    pub voice: OcVoiceVector,
    pub anchors: OcVoiceAnchors,
    #[serde(default = "default_condition_schema")]
    pub condition_schema: Vec<ConditionFieldSpec>,
    pub big_five: BigFiveTraits,
    pub dist: BehavioralDistributionConfig,
    pub mounts: PeerMountConfig,
    pub exemplars: Vec<DialogueExemplar>,
}

impl Default for PersonaCapsule {
    fn default() -> Self {
        PeerAgent::default().to_capsule()
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum ConversationKind {
    #[default]
    Direct,
    Group,
}

fn default_stranger_familiarity() -> f32 {
    0.05
}

/// 从角色模板实例化生成的对话会话：
/// - `instance_name` 与 `instance_avatar` 由玩家在实例化时亲自设定；
/// - `familiarity` 从 `0.05`（初识陌生期）自然起步，随真实对话轮数渐进升温；
/// - `initial_conditions` 在实例化时必填且一旦锁定（`conditions_locked = true`）永久不可更改；
/// - `instance_mounts` 保存当前会话的工具和上下文权限设置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PeerConversation {
    pub id: String,
    pub kind: ConversationKind,
    pub title: String,
    pub instance_name: String,
    #[serde(default = "default_avatar_preset")]
    pub instance_avatar: String,
    #[serde(default = "default_stranger_familiarity")]
    pub familiarity: f32,
    pub turn_count: u32,
    pub blueprint_agent_id: String,
    pub member_agent_ids: Vec<String>,
    pub initial_conditions: Vec<InitialConditionEntry>,
    pub conditions_locked: bool,
    pub instantiated_at: i64,
    pub baseline_personality: Option<OcPersonalityVector>,
    pub baseline_voice: Option<OcVoiceVector>,
    pub tuned_personality: Option<OcPersonalityVector>,
    pub tuned_voice: Option<OcVoiceVector>,
    pub instance_ai_mode: Option<PeerAiMode>,
    pub instance_mounts: Option<PeerMountConfig>,
    pub study_state: Option<AutonomousStudyState>,
    pub unread_count: u32,
    pub is_pinned: bool,
    pub is_muted: bool,
    pub last_message_preview: String,
    pub last_active_at: i64,
}

impl Default for PeerConversation {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: ConversationKind::Direct,
            title: String::new(),
            instance_name: String::new(),
            instance_avatar: default_avatar_preset(),
            familiarity: default_stranger_familiarity(),
            turn_count: 0,
            blueprint_agent_id: String::new(),
            member_agent_ids: Vec::new(),
            initial_conditions: Vec::new(),
            conditions_locked: true,
            instantiated_at: 0,
            baseline_personality: None,
            baseline_voice: None,
            tuned_personality: None,
            tuned_voice: None,
            instance_ai_mode: None,
            instance_mounts: None,
            study_state: None,
            unread_count: 0,
            is_pinned: false,
            is_muted: false,
            last_message_preview: String::new(),
            last_active_at: 0,
        }
    }
}

impl PeerConversation {
    /// 合成当前对话实例实际生效的角色参数（应用玩家设定的名字、头像、初识熟悉度、±15% 微调与可控权限开关）。
    pub fn effective_agent(&self, blueprint: &PeerAgent) -> PeerAgent {
        let mut eff = blueprint.clone();
        if !self.instance_name.trim().is_empty() {
            eff.name = self.instance_name.trim().to_owned();
        } else if !self.title.trim().is_empty() {
            eff.name = self.title.trim().to_owned();
        }
        if !self.instance_avatar.trim().is_empty() {
            eff.avatar_preset = self.instance_avatar.trim().to_owned();
        }
        eff.affect.familiarity = self.familiarity.clamp(0.0, 1.0);
        let base_p = self
            .baseline_personality
            .as_ref()
            .unwrap_or(&blueprint.personality);
        let base_v = self.baseline_voice.as_ref().unwrap_or(&blueprint.voice);
        if let Some(tp) = &self.tuned_personality {
            eff.personality = tp.clamped_around(base_p, MAX_INSTANCE_TUNE_DELTA);
        } else {
            eff.personality = base_p.clone();
        }
        if let Some(tv) = &self.tuned_voice {
            eff.voice = tv.clamped_around(base_v, MAX_INSTANCE_TUNE_DELTA);
        } else {
            eff.voice = base_v.clone();
        }
        if let Some(ai) = &self.instance_ai_mode {
            eff.ai_mode = ai.clone();
        }
        if let Some(m) = &self.instance_mounts {
            eff.mounts = m.clone();
        }
        eff.sync_vectors_to_runtime();
        eff
    }

    pub fn formatted_initial_conditions(&self) -> String {
        self.initial_conditions
            .iter()
            .filter(|c| !c.value.trim().is_empty())
            .map(|c| format!("- {}：{}", c.label.trim(), c.value.trim()))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum PeerMessageType {
    #[default]
    Text,
    Sticker,
    LinkCard,
    WorkspaceFileCard,
    ScheduleCard,
    MemoryNotice,
    SystemNudge,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct LinkCardMeta {
    pub title: String,
    pub url: String,
    pub source_name: String,
    pub summary: String,
}

/// 墨池工作区文档跳转卡片元数据（点击直达墨池编辑器/查看器打开对应文件）。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct WorkspaceFileCardMeta {
    pub title: String,
    pub rel_path: String,
    pub abs_path: String,
    pub file_kind: String,
    pub excerpt: String,
}

/// 墨池日程联动卡片元数据（点击直达墨池「日程」页）。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ScheduleCardMeta {
    pub title: String,
    pub date_hint: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PeerMessage {
    pub id: String,
    pub conversation_id: String,
    pub sender_id: String,
    pub msg_type: PeerMessageType,
    pub content: String,
    pub sticker_id: Option<String>,
    pub reply_to_msg_id: Option<String>,
    pub link_card: Option<LinkCardMeta>,
    pub file_card: Option<WorkspaceFileCardMeta>,
    pub schedule_card: Option<ScheduleCardMeta>,
    pub subconscious_trace: Option<String>,
    pub is_recalled: bool,
    pub created_at: i64,
}

impl Default for PeerMessage {
    fn default() -> Self {
        Self {
            id: String::new(),
            conversation_id: String::new(),
            sender_id: "user".into(),
            msg_type: PeerMessageType::Text,
            content: String::new(),
            sticker_id: None,
            reply_to_msg_id: None,
            link_card: None,
            file_card: None,
            schedule_card: None,
            subconscious_trace: None,
            is_recalled: false,
            created_at: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum StickerSource {
    #[default]
    Builtin,
    StolenFromUser,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StickerItem {
    pub id: String,
    pub file_hash: String,
    pub code: String,
    pub title: String,
    pub glyph: String,
    pub caption: String,
    pub tint_color: u32,
    pub image_path: Option<String>,
    pub emotion_tags: String,
    pub scene_desc: String,
    pub source: StickerSource,
    pub last_used_at: i64,
}

impl Default for StickerItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            file_hash: String::new(),
            code: String::new(),
            title: String::new(),
            glyph: "😼".into(),
            caption: String::new(),
            tint_color: 0x6366F1,
            image_path: None,
            emotion_tags: String::new(),
            scene_desc: String::new(),
            source: StickerSource::Builtin,
            last_used_at: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum MemoryCategory {
    /// 相对初始锁定条件的阶段进展更新（如：线代特征值已刷完一轮）
    Progress,
    /// 用户的稳定事实、习惯与偏好
    Fact,
    /// 对话中发生的共同事件或情绪切片
    #[default]
    Episode,
    /// 待后续跟进的约定事项
    FollowUp,
}

impl MemoryCategory {
    pub fn badge_label(self) -> (&'static str, &'static str) {
        match self {
            Self::Progress => ("进度演进", "Progress"),
            Self::Fact => ("长期事实", "Fact"),
            Self::Episode => ("共同经历", "Episode"),
            Self::FollowUp => ("约定跟进", "Follow-up"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EpisodicMemory {
    pub id: String,
    pub agent_id: String,
    pub conversation_id: String,
    pub category: MemoryCategory,
    pub summary: String,
    pub emotional_salience: f32,
    pub compression_level: u8,
    pub occurred_at: i64,
    pub last_recalled_at: i64,
}

impl Default for EpisodicMemory {
    fn default() -> Self {
        Self {
            id: String::new(),
            agent_id: String::new(),
            conversation_id: String::new(),
            category: MemoryCategory::Episode,
            summary: String::new(),
            emotional_salience: 0.5,
            compression_level: 0,
            occurred_at: 0,
            last_recalled_at: 0,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OpenLoopHook {
    pub id: String,
    pub agent_id: String,
    pub conversation_id: String,
    pub topic_desc: String,
    pub check_after_ts: i64,
    pub expire_ts: i64,
    pub resolved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SharedLexiconEntry {
    pub id: String,
    pub agent_id: String,
    pub term: String,
    pub meaning_context: String,
    pub usage_count: u32,
}

impl Default for SharedLexiconEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            agent_id: String::new(),
            term: String::new(),
            meaning_context: String::new(),
            usage_count: 1,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct MomentComment {
    pub sender_id: String,
    pub sender_name: String,
    pub content: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct MomentPost {
    pub id: String,
    pub agent_id: String,
    pub content: String,
    pub link_card: Option<LinkCardMeta>,
    pub liked_by_user: bool,
    pub liked_agent_ids: Vec<String>,
    pub comments: Vec<MomentComment>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct SubconsciousAppraisal {
    pub user_valence: f32,
    pub user_vulnerability: f32,
    pub subtext: String,
    pub d_pleasure: f32,
    pub d_arousal: f32,
    pub d_dominance: f32,
    pub chosen_strategy: String,
    pub response_modality: String,
    pub gut_reaction: String,
    pub core_intent_bullets: Vec<String>,
    pub new_episodic_summary: Option<String>,
    pub new_memory_category: Option<String>,
    pub new_episodic_salience: Option<f32>,
    pub new_open_loop_topic: Option<String>,
    pub new_open_loop_delay_hours: Option<u32>,
    pub new_lexicon_term: Option<String>,
    pub new_lexicon_meaning: Option<String>,
    pub new_schedule_capture: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlannedBubble {
    pub sender_id: String,
    pub msg_type: PeerMessageType,
    pub content: String,
    pub sticker_id: Option<String>,
    pub reply_to_msg_id: Option<String>,
    pub link_card: Option<LinkCardMeta>,
    pub file_card: Option<WorkspaceFileCardMeta>,
    pub schedule_card: Option<ScheduleCardMeta>,
    pub subconscious_trace: Option<String>,
    pub read_delay_ms: u64,
    pub typing_ms: u64,
    pub transient_typo_before_fix: Option<String>,
}

impl Default for PlannedBubble {
    fn default() -> Self {
        Self {
            sender_id: String::new(),
            msg_type: PeerMessageType::Text,
            content: String::new(),
            sticker_id: None,
            reply_to_msg_id: None,
            link_card: None,
            file_card: None,
            schedule_card: None,
            subconscious_trace: None,
            read_delay_ms: 0,
            typing_ms: 450,
            transient_typo_before_fix: None,
        }
    }
}

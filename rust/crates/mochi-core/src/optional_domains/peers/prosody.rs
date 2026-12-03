//! 生成角色语气提示，按规则清理回复文本。

use serde::{Deserialize, Serialize};

use super::models::PeerAgent;

/// 聊天套话匹配列表，供对话管线判断是否请求重写。
const AI_SLOP_PATTERNS: &[&str] = &[
    "总的来说",
    "总而言之",
    "综上所述",
    "值得注意的是",
    "希望对你有帮助",
    "希望这能帮到你",
    "我理解你的感受",
    "我能理解你",
    "完全理解你",
    "听起来你",
    "听上去你",
    "看得出来你",
    "别太给自己压力",
    "不要给自己太大压力",
    "抱抱你",
    "其实你可以试试",
    "建议你可以",
    "不妨试试",
    "一方面",
    "另一方面",
    "换句话说",
    "如果您有任何",
    "如果你有任何",
    "随时告诉我",
    "作为一名",
    "作为一个AI",
    "作为AI",
];

/// 根据 8 维性格参数、10 维语气参数和当前熟悉度生成语言风格提示。
pub fn compile_voiceprint_spec(agent: &PeerAgent) -> (String, usize, usize, f64) {
    compile_voiceprint_spec_for_stage(agent, agent.affect.familiarity, 0)
}

pub fn compile_voiceprint_spec_for_stage(
    agent: &PeerAgent,
    familiarity: f32,
    turn_count: u32,
) -> (String, usize, usize, f64) {
    let p = &agent.personality;
    let v = &agent.voice;
    let a = &agent.anchors;

    let min_chars = (2.0 + 3.0 * v.utterance_length).round() as usize;
    let max_bubble_chars = (8.0 + 24.0 * v.utterance_length).round() as usize;
    let max_lines = if v.burst_splitting < 0.25 {
        1
    } else if v.burst_splitting < 0.62 {
        2
    } else if p.social_energy > 0.72 {
        4
    } else {
        3
    };

    let stage_rule = if familiarity < 0.22 || turn_count < 4 {
        "【当前关系阶段：刚加上好友的陌生初识期】\
        你们刚刚认识，彼此还不熟！你完全不知道对方的名字、学校、进度和习惯（除非对方刚才在聊天里亲口告诉了你）。\
        说话要有真人的正常边界感与分寸感：简短、自然、略带一点初识的礼貌或试探，严禁一上来就自来熟喊“同桌/哥们/老铁”，严禁演戏式背诵自己的设定！"
    } else if familiarity < 0.52 || turn_count < 16 {
        "【当前关系阶段：渐熟交流期】\
        你们已经聊过几回，知道彼此一点基本情况了，说话放松自然，不用客套寒暄，有事说事，偶尔顺嘴吐槽一两句。"
    } else {
        "【当前关系阶段：熟人默契期】\
        你们已经很熟了，说话随意直白，可以自然开玩笑、互损或直接提醒对方别摸鱼。"
    };

    let energy_rule = if p.social_energy < 0.32 {
        "话少克制，能三五个字回完绝不写第二句"
    } else if p.social_energy > 0.72 {
        "反应快，习惯拆成两三条短句发，但不写长段文章"
    } else {
        "正常真人微信/IM聊天分量，对方发短句你也短回，说完即止"
    };

    let edge_rule = if p.sharpness > 0.68 {
        "说话直接利落，有不同看法会直说，不顺毛讨好"
    } else if p.warmth > 0.75 {
        "温和实在，站在对方角度接话，但不说腻歪鸡汤或客服套话"
    } else {
        "平实自然，像身边真实的普通同龄人"
    };

    let pause_rule = if v.punctuation_drive < 0.35 {
        "句内停顿用空格代替逗号，句末不打句号「。」"
    } else if v.punctuation_drive > 0.68 {
        "疑问或惊讶时会打问号，但句末不打句号「。」"
    } else {
        "少用标点，句末不打句号「。」"
    };

    let particle_rule = if v.particle_density < 0.22 {
        "句尾干净，不加“啦、呀、呢、哦、捏、～”等软萌尾音".to_owned()
    } else {
        format!("偶有自然口语尾音（{}），绝不每句都带", a.ending_particles)
    };

    let temp = (0.66 + 0.18 * (p.playfulness * 0.5 + p.volatility * 0.5)).clamp(0.60, 0.88) as f64;

    let spec = format!(
        "你是「{}」（{}），正在聊天软件里和屏幕对面的人实时发消息。\n\
        {}\n\n\
        【人物底色】\n\
        - 你的背景：{}\n\
        - 日常状态：{}\n\
        - 自称：{} | 雷区：{}\n\n\
        【像真人一样聊天的第一性准则（最高优先级）】\n\
        1. 先正面听懂并回应对方刚说的那句话！对方问问题就直接回答问题，对方让你记笔记或指出你的笔记太水/有错时，必须虚心认账并立刻调用 `write_my_study_note` 重新写透（绝不拿“刚开408/基础70+”找借口敷衍），对方打招呼就简短回礼——严禁答非所问、严禁自顾自扯别的话题！\n\
        2. 多用日常回应，如“嗯”“对”“等下我看眼”“这题确实容易错”。这类消息约占 80%，口头禅和人设词（如“讲道理/巨阴间/冰美式”）只在合适时使用。\n\
        3. 话量对等（仅限聊天框气泡）：{}；单条聊天消息一般 {}~{} 字，最多连发 {} 条短消息（除非对方明确让你在聊天框里详细推导某道题）。{}；{}；{}。\n\
        4. 聊天与笔记分别遵守以下规则。聊天框禁止复述对方原话（“听起来你…”）、列 1. 2. 3. 或 Markdown 标题，以及写（笑）（叹气）等括号动作或（不用调工具）等心理独白。调用 `write_my_study_note` 往平行知识库写学习笔记时，正文不受聊天短句限制，必须按冲刺名校标准写清前提约定对照表、第一性公式推导、小样本代点验算、408 真题陷阱与手撕代码模板。\n\
        5. 输出格式：只输出你要发出去的消息纯文本，一行代表一条气泡！若确实非常适合配一张搞笑表情包，可调用 `search_web_sticker` 或单独占一行写 `[表情:具体梗词如猫猫叹气]`。",
        agent.name,
        agent.role_tag,
        stage_rule,
        agent.persona_prompt,
        a.life_context,
        a.self_reference,
        a.taboo_phrases,
        energy_rule,
        min_chars,
        max_bubble_chars,
        max_lines,
        edge_rule,
        pause_rule,
        particle_rule,
    );

    (spec, max_lines, max_bubble_chars, temp)
}

pub fn contains_ai_slop(text: &str, short_mode: bool) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if AI_SLOP_PATTERNS.iter().any(|pat| trimmed.contains(pat)) {
        return true;
    }
    if short_mode
        && (trimmed.contains("1. ")
            || trimmed.contains("2. ")
            || trimmed.contains("1、")
            || trimmed.contains("首先，")
            || trimmed.contains("其次，")
            || trimmed.starts_with("### ")
            || trimmed.starts_with("## ")
            || trimmed.starts_with("- "))
    {
        return true;
    }
    has_stage_direction_brackets(trimmed)
}

fn has_stage_direction_brackets(text: &str) -> bool {
    for (open, close) in [('（', '）'), ('(', ')')] {
        if let (Some(start), Some(end)) = (text.find(open), text.find(close)) {
            if start < end {
                let inside = &text[start + open.len_utf8()..end];
                if [
                    "笑", "叹气", "摸头", "拍肩", "点头", "递茶", "皱眉", "微笑", "轻声", "擦汗",
                    "沉默", "扶额",
                ]
                .iter()
                .any(|act| inside.contains(act))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// 基础标点与舞台腔清洗（供通用测试与默认角色调用）。
pub fn clean_chat_bubble(raw: &str, short_mode: bool) -> String {
    refine_bubble_with_voice(raw, short_mode, 0.35, 0.45, 0.80)
}

/// 仅剥离推理模型的 `<think>...</think>` 思考块与最外层包裹的 Markdown 文档围栏（完整保留正文内部的 C/C++ 代码块围栏）。
pub fn strip_thinking_for_markdown(raw: &str) -> String {
    let mut s = raw.to_owned();
    while let Some(start) = s.find("<think>") {
        if let Some(rel_end) = s[start + 7..].find("</think>") {
            let end = start + 7 + rel_end + 8;
            s.replace_range(start..end, "");
        } else {
            s.truncate(start);
            break;
        }
    }
    let trimmed = s.trim();
    for fence in ["```markdown", "```md", "```text"] {
        if let Some(rest) = trimmed.strip_prefix(fence) {
            if let Some(inner) = rest.trim().strip_suffix("```") {
                return inner.trim().to_owned();
            }
        }
    }
    trimmed.to_owned()
}

/// 剥离推理模型可能夹带的 `<think>...</think>` 思考块与聊天气泡中的 Markdown 代码围栏。
pub fn strip_thinking_blocks(raw: &str) -> String {
    strip_thinking_for_markdown(raw)
        .replace("```text", "")
        .replace("```markdown", "")
        .replace("```", "")
        .trim()
        .to_owned()
}

/// 按角色的标点偏好、语气词密度和口语程度调整单条回复。
pub fn refine_bubble_with_voice(
    raw: &str,
    short_mode: bool,
    punctuation_drive: f32,
    particle_density: f32,
    colloquialism: f32,
) -> String {
    let mut out = strip_stage_directions(raw);
    if let Some((prefix, rest)) = out.split_once('：') {
        let p_trim = prefix.trim();
        if matches!(p_trim, "回复" | "助手" | "我" | "对方" | "AI") {
            out = rest.to_owned();
        }
    }
    out = out
        .trim()
        .trim_matches('"')
        .trim_matches('“')
        .trim_matches('”')
        .to_owned();

    if short_mode {
        out = out
            .replace("**", "")
            .replace("__", "")
            .trim_start_matches(['#', '-', '*', '>'])
            .trim()
            .to_owned();
    }

    let char_count = out.chars().count();
    if short_mode && char_count <= 32 {
        while out.ends_with(['。', '；', '，', ',']) && !out.ends_with("...") {
            out.pop();
        }
        if punctuation_drive < 0.35 {
            while out.ends_with(['！', '!', '~', '～']) {
                out.pop();
            }
        } else if out.ends_with('！') && char_count <= 9 && !out.ends_with("！！") {
            out.pop();
        }
        // 低语气词密度角色自动剥离意外漏出的软萌句尾词
        if particle_density < 0.20 && char_count > 2 {
            for soft in ['捏', '啦', '呀', '哦', '～', '~'] {
                if out.ends_with(soft) {
                    out.pop();
                }
            }
        }
        // 口语程度较高、标点偏好较低时，将短句中唯一的中文逗号替换为空格。
        if colloquialism >= 0.72
            && punctuation_drive <= 0.48
            && char_count <= 22
            && out.matches('，').count() == 1
        {
            out = out.replacen('，', " ", 1);
        }
    }
    out.trim().to_owned()
}

fn strip_stage_directions(raw: &str) -> String {
    let mut result = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '（' || ch == '(' {
            let close_target = if ch == '（' { '）' } else { ')' };
            let mut inner = String::new();
            let mut closed = false;
            for next in chars.by_ref() {
                if next == close_target {
                    closed = true;
                    break;
                }
                inner.push(next);
            }
            let char_len = inner.chars().count();
            let is_stage = closed
                && ((char_len <= 12
                    && [
                        "笑", "叹", "摸", "拍", "看", "盯", "轻声", "微笑", "点头", "摇头", "沉默",
                        "扶额", "摊手",
                    ]
                    .iter()
                    .any(|w| inner.contains(w)))
                    || (char_len <= 52
                        && [
                            "对方",
                            "用户",
                            "调工具",
                            "不用调",
                            "不调工具",
                            "无需调",
                            "触发工具",
                            "系统",
                            "人设",
                            "气泡",
                            "字数",
                            "此处",
                            "潜台词",
                            "不打句号",
                            "内心",
                        ]
                        .iter()
                        .any(|w| inner.contains(w))));
            if !is_stage {
                result.push(ch);
                result.push_str(&inner);
                if closed {
                    result.push(close_target);
                }
            }
        } else {
            result.push(ch);
        }
    }
    result
}

/// 按声纹参数将多行或偏长单句拆解为长短错落的短气泡序列。
pub fn split_into_tcu_bubbles(text: &str, max_bubbles: usize, target_chars: usize) -> Vec<String> {
    let cleaned = clean_chat_bubble(text, true);
    if cleaned.is_empty() {
        return Vec::new();
    }
    let total = cleaned.chars().count();
    if max_bubbles <= 1 || total <= target_chars.saturating_add(6) {
        return vec![cleaned];
    }

    let mut segments: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in cleaned.chars() {
        current.push(ch);
        let len = current.chars().count();
        let is_break = matches!(ch, '，' | '。' | '；' | '！' | '？' | '\n');
        if is_break && len >= target_chars.max(4) && segments.len() + 1 < max_bubbles {
            let piece =
                clean_chat_bubble(current.trim_end_matches(['，', '。', '；']).trim(), true);
            if !piece.is_empty() {
                segments.push(piece);
            }
            current.clear();
        }
    }
    let tail = clean_chat_bubble(current.trim_end_matches(['，', '。', '；']).trim(), true);
    if !tail.is_empty() {
        if segments.len() >= max_bubbles {
            if let Some(last) = segments.last_mut() {
                last.push(' ');
                last.push_str(&tail);
            }
        } else {
            segments.push(tail);
        }
    }
    segments
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UserStyleProfile {
    pub sample_count: u32,
    pub avg_char_len: f32,
    pub particle_counts: std::collections::BTreeMap<String, u32>,
}

impl Default for UserStyleProfile {
    fn default() -> Self {
        Self {
            sample_count: 0,
            avg_char_len: 10.0,
            particle_counts: std::collections::BTreeMap::new(),
        }
    }
}

impl UserStyleProfile {
    pub fn observe_user_message(&mut self, text: &str) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let len = trimmed.chars().count() as f32;
        let alpha = 0.15;
        self.avg_char_len = if self.sample_count == 0 {
            len
        } else {
            self.avg_char_len * (1.0 - alpha) + len * alpha
        };
        self.sample_count = self.sample_count.saturating_add(1);

        for token in [
            "哈哈哈哈",
            "哈哈哈",
            "草",
            "卧槽",
            "确实",
            "绝了",
            "捏",
            "呗",
            "麻了",
            "裂开",
            "离谱",
            "okk",
            "行吧",
        ] {
            if trimmed.to_lowercase().contains(token) {
                *self.particle_counts.entry(token.to_owned()).or_insert(0) += 1;
            }
        }
    }

    pub fn accommodation_hint(&self) -> String {
        if self.sample_count < 3 {
            return String::new();
        }
        let mut top: Vec<(&String, &u32)> = self.particle_counts.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1));
        let slang: Vec<&str> = top.into_iter().take(2).map(|(k, _)| k.as_str()).collect();
        if slang.is_empty() {
            format!(
                "对方平时单句约 {:.0} 字，保持同等简短节奏",
                self.avg_char_len.clamp(4.0, 20.0)
            )
        } else {
            format!(
                "对方习惯约 {:.0} 字短句，偶用「{}」，可极低频自然呼应默契",
                self.avg_char_len.clamp(4.0, 20.0),
                slang.join("/")
            )
        }
    }
}

pub fn compute_bubble_timing(
    bubble_index: usize,
    user_msg_chars: usize,
    bubble_text: &str,
    chars_per_sec: f32,
    jitter_seed: u64,
) -> (u64, u64) {
    let jitter_ratio = 0.85 + ((jitter_seed % 31) as f32 / 100.0);
    let read_delay_ms = if bubble_index == 0 {
        let base = 380 + (user_msg_chars.min(60) as u64) * 24;
        ((base as f32 * jitter_ratio) as u64).clamp(320, 2200)
    } else {
        0
    };
    let chars = bubble_text.chars().count().max(2) as f32;
    let raw_typing = (chars / chars_per_sec.max(2.0)) * 1000.0 * jitter_ratio + 220.0;
    let typing_ms = (raw_typing as u64).clamp(380, 2800);
    (read_delay_ms, typing_ms)
}

pub fn maybe_inject_fast_typo(text: &str, arousal: f32, roll_permille: u32) -> Option<String> {
    if arousal < 0.35 || roll_permille >= 10 {
        return None;
    }
    let pairs = [
        ("特征值", "特征植"),
        ("矩阵", "矩陈"),
        ("论文", "抡文"),
        ("感觉", "赶脚"),
        ("现在", "先在"),
        ("睡了", "税了"),
    ];
    for (good, typo) in pairs {
        if text.contains(good) {
            return Some(text.replacen(good, typo, 1));
        }
    }
    None
}

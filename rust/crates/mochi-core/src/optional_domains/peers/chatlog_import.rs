//! 真实聊天记录导入与人格声纹提取引擎（Chat-Log Persona Extractor）：
//! 支持解析常见导出的 JSON（留痕 / WeFlow / PyWxDump / 通用数组）、CSV 与纯文本 TXT 对话记录，
//! 自动发现发言人、统计真实人类发消息的句长/连发/标点/尾音/作息分布，提取多轮真实对话样本并提炼角色模板。

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use chrono::{DateTime, Timelike};
use serde_json::Value;

use crate::ai::models::{AiCompletionRequest, AiMessage};
use crate::ai::providers;
use crate::ai::service::AiService;
use crate::settings::SettingsService;

use super::models::*;

#[derive(Debug, Clone)]
pub struct RawChatTurn {
    pub speaker: String,
    pub is_self: bool,
    pub content: String,
    pub timestamp_sec: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct ChatLogSpeakerSummary {
    pub name: String,
    pub message_count: usize,
    pub is_likely_self: bool,
    pub sample_line: String,
}

/// 扫描聊天记录中的发言人，优先列出对方，再按文本消息条数降序返回。
pub fn discover_chatlog_speakers(path: &Path) -> Result<Vec<ChatLogSpeakerSummary>> {
    let turns = parse_chatlog_file(path)?;
    if turns.is_empty() {
        return Err(anyhow!(
            "未从该文件中解析出有效聊天文本（支持 JSON / CSV / TXT 聊天记录导出格式）"
        ));
    }
    let mut counts: HashMap<String, (usize, usize, String)> = HashMap::new();
    for t in turns {
        let entry = counts.entry(t.speaker.clone()).or_insert_with(|| {
            (
                0,
                0,
                crate::text_util::truncate_chars(&t.content, 24).to_owned(),
            )
        });
        entry.0 += 1;
        if t.is_self {
            entry.1 += 1;
        }
    }
    let mut out: Vec<ChatLogSpeakerSummary> = counts
        .into_iter()
        .filter(|(_, (cnt, _, _))| *cnt >= 2)
        .map(|(name, (cnt, self_cnt, sample))| ChatLogSpeakerSummary {
            name,
            message_count: cnt,
            is_likely_self: self_cnt * 2 > cnt,
            sample_line: sample,
        })
        .collect();
    out.sort_by(|a, b| {
        a.is_likely_self
            .cmp(&b.is_likely_self)
            .then_with(|| b.message_count.cmp(&a.message_count))
    });
    if out.is_empty() {
        return Err(anyhow!("同一发言人至少需要 2 条文本消息"));
    }
    Ok(out)
}

/// 统计指定发言人（`target_speaker`）的表达特征，提取对话示例并生成角色模板；部分性格和语气参数使用默认值。
pub fn build_persona_from_chatlog(
    path: &Path,
    target_speaker: Option<&str>,
    settings: Option<&SettingsService>,
) -> Result<PersonaCapsule> {
    let turns = parse_chatlog_file(path)?;
    if turns.len() < 3 {
        return Err(anyhow!("聊天记录中的文本消息不足 3 条，无法创建角色模板"));
    }

    let chosen_speaker = if let Some(sp) = target_speaker.filter(|s| !s.trim().is_empty()) {
        sp.trim().to_owned()
    } else {
        discover_chatlog_speakers(path)?
            .into_iter()
            .next()
            .map(|s| s.name)
            .ok_or_else(|| anyhow!("未能识别目标发言人"))?
    };

    let target_msgs: Vec<&RawChatTurn> = turns
        .iter()
        .filter(|t| t.speaker == chosen_speaker)
        .collect();
    if target_msgs.len() < 2 {
        return Err(anyhow!("发言人「{chosen_speaker}」的有效文本不足 2 条"));
    }

    // 1. 统计消息长度、连续发言段、句末标点、句尾语气词、含问号消息和深夜消息，用于初始化语气参数。
    let total = target_msgs.len() as f32;
    let mut lengths: Vec<usize> = target_msgs
        .iter()
        .map(|m| m.content.chars().count())
        .collect();
    lengths.sort_unstable();
    let median_len = lengths[lengths.len() / 2] as f32;

    let mut bursts = 0usize;
    let mut run_count = 0usize;
    let mut idx = 0usize;
    while idx < turns.len() {
        if turns[idx].speaker == chosen_speaker {
            run_count += 1;
            let mut j = idx + 1;
            while j < turns.len() && turns[j].speaker == chosen_speaker {
                j += 1;
            }
            if j - idx >= 2 {
                bursts += 1;
            }
            idx = j;
        } else {
            idx += 1;
        }
    }
    let burst_ratio = if run_count > 0 {
        (bursts as f32 / run_count as f32).clamp(0.05, 0.96)
    } else {
        0.55
    };

    let end_punct_cnt = target_msgs
        .iter()
        .filter(|m| {
            m.content
                .trim()
                .ends_with(['。', '！', '!', '？', '?', '～', '~'])
        })
        .count() as f32;
    let qmark_cnt = target_msgs
        .iter()
        .filter(|m| m.content.contains('？') || m.content.contains('?'))
        .count() as f32;

    let candidate_particles = ['啊', '吧', '呗', '呢', '呀', '哈', '草', '捏', '噢', '哦'];
    let mut particle_freq: HashMap<char, usize> = HashMap::new();
    let mut particle_hits = 0usize;
    for m in &target_msgs {
        if let Some(last_ch) = m.content.trim().chars().last() {
            if candidate_particles.contains(&last_ch) {
                particle_hits += 1;
                *particle_freq.entry(last_ch).or_insert(0) += 1;
            }
        }
    }
    let mut top_particles: Vec<(char, usize)> = particle_freq.into_iter().collect();
    top_particles.sort_by(|a, b| b.1.cmp(&a.1));
    let ending_particles = if top_particles.is_empty() {
        "无固定尾音".to_owned()
    } else {
        top_particles
            .iter()
            .take(3)
            .map(|(c, _)| c.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mut late_night_cnt = 0usize;
    let mut timed_cnt = 0usize;
    for m in &target_msgs {
        if let Some(ts) = m.timestamp_sec {
            if let Some(dt) = DateTime::from_timestamp(ts, 0) {
                timed_cnt += 1;
                let h = dt.with_timezone(&chrono::Local).hour();
                if !(5..23).contains(&h) {
                    late_night_cnt += 1;
                }
            }
        }
    }
    let night_owl = if timed_cnt >= 10 {
        ((late_night_cnt as f32 / timed_cnt as f32) * 2.2).clamp(0.12, 0.95)
    } else {
        0.52
    };

    // 提取高频短口头禅（2~5字高频整句或句首词）
    let mut short_phrase_freq: HashMap<String, usize> = HashMap::new();
    for m in &target_msgs {
        let token = m
            .content
            .split([' ', '，', ',', '。', '！', '？', '\n'])
            .next()
            .unwrap_or("")
            .trim();
        let cc = token.chars().count();
        if (2..=5).contains(&cc) {
            *short_phrase_freq.entry(token.to_owned()).or_insert(0) += 1;
        }
    }
    let mut top_phrases: Vec<(String, usize)> = short_phrase_freq
        .into_iter()
        .filter(|(_, c)| *c >= 2)
        .collect();
    top_phrases.sort_by(|a, b| b.1.cmp(&a.1));
    let catchphrases = if top_phrases.is_empty() {
        "按语境自然接话".to_owned()
    } else {
        top_phrases
            .into_iter()
            .take(5)
            .map(|(p, _)| p)
            .collect::<Vec<_>>()
            .join(", ")
    };

    // 2. 从相邻发言中提取“对方发言与目标人物连续回复”的样本，最多 20 组。
    let exemplars = extract_real_exemplars(&turns, &chosen_speaker, 20);

    let voice = OcVoiceVector {
        utterance_length: ((median_len - 4.0) / 22.0).clamp(0.06, 0.88),
        burst_splitting: burst_ratio,
        colloquialism: (1.0 - (end_punct_cnt / total) * 0.6).clamp(0.45, 0.95),
        particle_density: (particle_hits as f32 / total * 1.8).clamp(0.08, 0.88),
        punctuation_drive: (end_punct_cnt / total).clamp(0.08, 0.88),
        curiosity_hook: (qmark_cnt / total * 2.1).clamp(0.15, 0.85),
        self_banter: 0.48,
        sticker_affinity: 0.32,
        typing_tempo: if median_len <= 9.0 { 0.78 } else { 0.52 },
        night_owl,
    };

    let mut personality = OcPersonalityVector {
        social_energy: (0.35 + burst_ratio * 0.45).clamp(0.20, 0.88),
        warmth: 0.58,
        sharpness: 0.38,
        volatility: (0.25 + (end_punct_cnt / total) * 0.40).clamp(0.20, 0.78),
        dominance_bias: 0.48,
        playfulness: 0.54,
        attachment: 0.52,
        rigor: 0.52,
    };

    let mut persona_prompt = format!(
        "角色模板来自导入的聊天记录（{} 条消息，长度中位数 {} 字，生成时使用的连发倾向为 {:.0}%）。\
        说话严格还原下方真实对话样本的句长节奏、断句停顿与用词分寸：直球接话、不总结复述、不列点说教、不强行塞口头禅。\
        刚实例化开启新对话时仍从初识状态自然聊起。",
        target_msgs.len(),
        median_len.round() as usize,
        burst_ratio * 100.0
    );
    let mut relationship_dynamic =
        "平起平坐的真实聊天对象，说话节奏与分寸完全贴合聊天记录原声".to_owned();

    // 3. 配置了模型时，从对话样本补充角色和关系描述，并调整暖度与锐度。
    if let Some(svc_settings) = settings {
        if let Some((llm_prompt, llm_rel, warm, sharp)) =
            distill_temperament_with_llm(svc_settings, &chosen_speaker, &exemplars)
        {
            persona_prompt = format!("{llm_prompt}\n{persona_prompt}");
            if !llm_rel.is_empty() {
                relationship_dynamic = llm_rel;
            }
            personality.warmth = warm;
            personality.sharpness = sharp;
        }
    }

    let mut tmp_agent = PeerAgent {
        name: "聊天记录提取模板".into(),
        role_tag: format!("原声提取 · {}条样本", target_msgs.len()),
        avatar_glyph: String::new(),
        avatar_preset: "hoodie_nightowl".into(),
        accent_color: 0x0EA5E9,
        bio: format!(
            "来自聊天记录：句长中位数 {} 字，{} 组对话样本。",
            median_len.round() as usize,
            exemplars.len()
        ),
        persona_prompt,
        personality,
        voice,
        anchors: OcVoiceAnchors {
            relationship_dynamic,
            self_reference: "我".into(),
            user_address: "自然直接聊，不加客套敬语".into(),
            catchphrases,
            ending_particles,
            taboo_phrases: "严禁总结复述、严禁客服安慰套话、严禁列123点".into(),
            life_context: "保持自然日常作息与真实人类回复分寸".into(),
        },
        mounts: PeerMountConfig::default(),
        exemplars,
        ..Default::default()
    };
    tmp_agent.sync_vectors_to_runtime();
    Ok(tmp_agent.to_capsule())
}

fn distill_temperament_with_llm(
    settings: &SettingsService,
    speaker: &str,
    exemplars: &[DialogueExemplar],
) -> Option<(String, String, f32, f32)> {
    let provider = providers::selected(settings)?;
    if exemplars.is_empty() {
        return None;
    }
    let slice = exemplars
        .iter()
        .take(12)
        .map(|e| {
            format!(
                "对方：{}\n{}：{}",
                e.user_says,
                speaker,
                e.agent_bubbles.join(" / ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n---\n");

    let svc = AiService::with_cancel_timeout(
        provider,
        Arc::new(AtomicBool::new(false)),
        Duration::from_secs(20),
    )
    .with_runtime_settings(settings, Path::new("."));

    let req = AiCompletionRequest {
        messages: vec![
            AiMessage::new(
                "system",
                "你是语言学与人物性格画像分析师。根据给出的真实聊天片段，客观提炼目标发言人的真实说话脾气、情绪反应习惯与相处感，只输出一行 JSON：{\"persona\":\"80字以内性格与说话细节描述（不含真实隐私姓名）\",\"relation\":\"25字以内相处氛围\",\"warmth\":0.6,\"sharpness\":0.4}",
            ),
            AiMessage::new("user", &slice),
        ],
        temperature: Some(0.3),
        max_tokens: Some(420),
        stream: Some(false),
        tools: Vec::new(),
        tool_choice: None,
    };
    let resp = svc.complete_once(&req).ok()?;
    let start = resp.content.find('{')?;
    let end = resp.content.rfind('}')?;
    let v: Value = serde_json::from_str(&resp.content[start..=end]).ok()?;
    let p = v["persona"].as_str()?.trim().to_owned();
    if p.is_empty() {
        return None;
    }
    let r = v["relation"].as_str().unwrap_or("").trim().to_owned();
    let warm = v["warmth"].as_f64().unwrap_or(0.58).clamp(0.1, 0.95) as f32;
    let sharp = v["sharpness"].as_f64().unwrap_or(0.38).clamp(0.1, 0.95) as f32;
    Some((p, r, warm, sharp))
}

fn extract_real_exemplars(
    turns: &[RawChatTurn],
    target_speaker: &str,
    max_pairs: usize,
) -> Vec<DialogueExemplar> {
    let mut raw_pairs: Vec<DialogueExemplar> = Vec::new();
    let mut i = 0usize;
    while i + 1 < turns.len() {
        if turns[i].speaker != target_speaker {
            let mut prompt_lines = vec![turns[i].content.clone()];
            let mut j = i + 1;
            while j < turns.len() && turns[j].speaker != target_speaker && prompt_lines.len() < 2 {
                prompt_lines.push(turns[j].content.clone());
                j += 1;
            }
            if j < turns.len() && turns[j].speaker == target_speaker {
                let mut reply_bubbles = Vec::new();
                while j < turns.len()
                    && turns[j].speaker == target_speaker
                    && reply_bubbles.len() < 4
                {
                    reply_bubbles.push(turns[j].content.clone());
                    j += 1;
                }
                let u_text = prompt_lines.join(" ");
                if u_text.chars().count() >= 2
                    && u_text.chars().count() <= 68
                    && reply_bubbles.iter().all(|b| b.chars().count() <= 54)
                {
                    raw_pairs.push(DialogueExemplar {
                        scene: "real_chatlog".into(),
                        user_says: u_text,
                        agent_bubbles: reply_bubbles,
                    });
                }
                i = j;
                continue;
            }
        }
        i += 1;
    }

    if raw_pairs.len() <= max_pairs {
        return raw_pairs;
    }
    // 按样本数组下标等距抽取，保留原有顺序。
    let step = raw_pairs.len() as f32 / max_pairs as f32;
    (0..max_pairs)
        .filter_map(|k| raw_pairs.get((k as f32 * step) as usize).cloned())
        .collect()
}

pub fn parse_chatlog_file(path: &Path) -> Result<Vec<RawChatTurn>> {
    let raw_bytes = fs::read(path)?;
    let text = String::from_utf8_lossy(&raw_bytes);
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    if ext == "json" || trimmed.starts_with('[') || trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            let parsed = parse_json_chatlog(&v);
            if !parsed.is_empty() {
                return Ok(parsed);
            }
        }
    }
    if ext == "csv"
        || (trimmed.lines().next().is_some_and(|h| {
            h.contains(',')
                && (h.contains("Content") || h.contains("content") || h.contains("内容"))
        }))
    {
        let parsed = parse_csv_chatlog(trimmed);
        if !parsed.is_empty() {
            return Ok(parsed);
        }
    }
    Ok(parse_txt_chatlog(trimmed))
}

fn clean_utterance(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty()
        || s.starts_with('<')
        || s.starts_with('{')
        || s.contains("<msg>")
        || s.contains("<?xml")
        || s.starts_with("http://")
        || s.starts_with("https://")
    {
        return None;
    }
    let placeholders = [
        "[图片]",
        "[动画表情]",
        "[表情]",
        "[语音]",
        "[视频]",
        "[文件]",
        "[位置]",
        "[转账]",
        "[红包]",
        "[引用]",
        "撤回了一条消息",
        "拍了拍",
    ];
    if placeholders
        .iter()
        .any(|p| s == *p || s.contains("撤回了一条消息"))
    {
        return None;
    }
    let single_line = s
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if single_line.is_empty() || single_line.chars().count() > 140 {
        return None;
    }
    Some(single_line)
}

fn parse_json_chatlog(root: &Value) -> Vec<RawChatTurn> {
    let arr = root
        .as_array()
        .or_else(|| root["messages"].as_array())
        .or_else(|| root["data"].as_array())
        .or_else(|| root["records"].as_array());
    let Some(items) = arr else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        // 过滤非纯文本消息类型（常见导出工具中 type=1 或 type="文本"/"text" 代表文本）
        if let Some(t) = item
            .get("type")
            .or_else(|| item.get("Type"))
            .or_else(|| item.get("localType"))
        {
            let ok_type = match t {
                Value::Number(n) => n.as_i64().is_some_and(|v| v == 1 || v == 0),
                Value::String(s) => {
                    let sl = s.to_lowercase();
                    sl == "1" || sl.contains("text") || sl.contains("文本")
                }
                _ => true,
            };
            if !ok_type {
                continue;
            }
        }
        let raw_content = item["content"]
            .as_str()
            .or_else(|| item["StrContent"].as_str())
            .or_else(|| item["strContent"].as_str())
            .or_else(|| item["msg"].as_str())
            .or_else(|| item["text"].as_str());
        let Some(content) = raw_content.and_then(clean_utterance) else {
            continue;
        };
        let is_self = item["isSender"]
            .as_i64()
            .or_else(|| item["IsSender"].as_i64())
            .or_else(|| item["is_sender"].as_i64())
            .map(|v| v == 1)
            .or_else(|| item["isSender"].as_bool())
            .or_else(|| item["isSelf"].as_bool())
            .unwrap_or(false);

        let speaker = item["senderDisplayName"]
            .as_str()
            .or_else(|| item["nickName"].as_str())
            .or_else(|| item["NickName"].as_str())
            .or_else(|| item["senderName"].as_str())
            .or_else(|| item["sender"].as_str())
            .or_else(|| item["talker"].as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|| {
                if is_self {
                    "我".into()
                } else {
                    "对方".into()
                }
            });

        let ts = item["createTime"]
            .as_i64()
            .or_else(|| item["CreateTime"].as_i64())
            .or_else(|| item["timestamp"].as_i64())
            .map(|v| if v > 2_000_000_000_000 { v / 1000 } else { v });

        out.push(RawChatTurn {
            speaker,
            is_self,
            content,
            timestamp_sec: ts,
        });
    }
    out
}

fn parse_csv_chatlog(csv_text: &str) -> Vec<RawChatTurn> {
    let mut lines = csv_text.lines();
    let Some(header_line) = lines.next() else {
        return Vec::new();
    };
    let headers: Vec<String> = split_csv_row(header_line)
        .into_iter()
        .map(|h| h.trim().to_lowercase())
        .collect();
    let find_col = |names: &[&str]| -> Option<usize> {
        headers.iter().position(|h| names.iter().any(|n| h == *n))
    };
    let Some(content_col) = find_col(&["strcontent", "content", "msg", "text", "消息内容", "内容"])
    else {
        return Vec::new();
    };
    let speaker_col = find_col(&[
        "nickname",
        "sender",
        "sendername",
        "displayname",
        "发送者",
        "昵称",
    ]);
    let self_col = find_col(&["issender", "is_sender", "isself"]);
    let type_col = find_col(&["type", "typename", "localtype", "类型"]);

    let mut out = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cols = split_csv_row(line);
        if let Some(tc) = type_col.and_then(|i| cols.get(i)) {
            let tl = tc.trim().to_lowercase();
            if !tl.is_empty() && tl != "1" && !tl.contains("文本") && !tl.contains("text") {
                continue;
            }
        }
        let Some(raw_c) = cols.get(content_col) else {
            continue;
        };
        let Some(content) = clean_utterance(raw_c) else {
            continue;
        };
        let is_self = self_col
            .and_then(|i| cols.get(i))
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "True"));
        let speaker = speaker_col
            .and_then(|i| cols.get(i))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if is_self {
                    "我".into()
                } else {
                    "对方".into()
                }
            });
        out.push(RawChatTurn {
            speaker,
            is_self,
            content,
            timestamp_sec: None,
        });
    }
    out
}

fn split_csv_row(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == ',' && !in_quotes {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

fn parse_txt_chatlog(txt: &str) -> Vec<RawChatTurn> {
    // 兼容两种最常见的 TXT 聊天记录格式：
    // 格式 A（时间戳头行 + 下一行正文）：`2025-10-12 21:34:10 张三` 或 `张三 2025/10/12 21:34:10`
    // 格式 B（单行冒号分隔）：`张三：消息内容`
    let header_re = regex::Regex::new(
        r"^(?:(\d{4}[-/]\d{1,2}[-/]\d{1,2}\s+\d{1,2}:\d{2}(?::\d{2})?)\s+(.+)|(.+?)\s+(\d{4}[-/]\d{1,2}[-/]\d{1,2}\s+\d{1,2}:\d{2}(?::\d{2})?|\d{1,2}:\d{2}:\d{2}))$",
    )
    .ok();

    let mut out = Vec::new();
    let mut current_speaker: Option<String> = None;

    for raw_line in txt.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("===") || line.starts_with("---") {
            continue;
        }
        if let Some(re) = &header_re {
            if let Some(caps) = re.captures(line) {
                let sp = caps
                    .get(2)
                    .or_else(|| caps.get(3))
                    .map(|m| m.as_str().trim().to_owned())
                    .unwrap_or_default();
                if !sp.is_empty() && sp.chars().count() <= 24 {
                    current_speaker = Some(sp);
                    continue;
                }
            }
        }
        if let Some(sp) = &current_speaker {
            if let Some(clean) = clean_utterance(line) {
                out.push(RawChatTurn {
                    is_self: sp == "我" || sp.eq_ignore_ascii_case("me"),
                    speaker: sp.clone(),
                    content: clean,
                    timestamp_sec: None,
                });
            }
            continue;
        }
        if let Some((left, right)) = line.split_once('：').or_else(|| line.split_once(':')) {
            let sp = left.trim();
            if !sp.is_empty() && sp.chars().count() <= 16 && !sp.contains(' ') {
                if let Some(clean) = clean_utterance(right) {
                    out.push(RawChatTurn {
                        is_self: sp == "我" || sp.eq_ignore_ascii_case("me"),
                        speaker: sp.to_owned(),
                        content: clean,
                        timestamp_sec: None,
                    });
                }
            }
        }
    }
    out
}

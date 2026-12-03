//! 更新伙伴情绪，决定何时发送主动消息，以及群聊中由谁发言。

use super::models::*;

/// Ornstein-Uhlenbeck 衰减系数（每分钟），对应约 30 分钟情绪半衰期。
pub const PAD_DECAY_GAMMA_PER_MIN: f32 = 0.023;

/// 由大五人格常量推导该角色在平静状态下的 PAD 心境基线中心。
pub fn baseline_pad(traits: &BigFiveTraits) -> (f32, f32, f32) {
    let pleasure = ((traits.extraversion * 0.45 + traits.agreeableness * 0.45
        - traits.neuroticism * 0.30)
        - 0.15)
        .clamp(-0.6, 0.7);
    let arousal = ((traits.extraversion * 0.55 + traits.openness * 0.35) - 0.35).clamp(-0.5, 0.65);
    let dominance = ((traits.conscientiousness * 0.45 + (1.0 - traits.agreeableness) * 0.55)
        - 0.45)
        .clamp(-0.6, 0.7);
    (pleasure, arousal, dominance)
}

/// 更新 PAD 心境状态：先按时间跨度向性格基线指数回归，再按神经质敏感度放大事件情绪冲击。
pub fn step_pad_state(
    traits: &BigFiveTraits,
    affect: &mut AffectiveAndSocialState,
    now_ms: i64,
    delta: (f32, f32, f32),
) {
    let elapsed_min = if affect.updated_at > 0 && now_ms > affect.updated_at {
        (now_ms - affect.updated_at) as f32 / 60_000.0
    } else {
        0.0
    };
    let decay = (-PAD_DECAY_GAMMA_PER_MIN * elapsed_min).exp();
    let (base_p, base_a, base_d) = baseline_pad(traits);
    let sensitivity = 0.60 + 0.80 * traits.neuroticism.clamp(0.0, 1.0);

    affect.pleasure =
        (base_p + (affect.pleasure - base_p) * decay + sensitivity * delta.0).clamp(-1.0, 1.0);
    affect.arousal =
        (base_a + (affect.arousal - base_a) * decay + sensitivity * delta.1).clamp(-1.0, 1.0);
    affect.dominance =
        (base_d + (affect.dominance - base_d) * decay + sensitivity * delta.2).clamp(-1.0, 1.0);
    affect.updated_at = now_ms;
}

/// 脆弱度达到 0.65 时降低强势度，在策略为空或包含督促类关键词时替换策略。
pub fn apply_empathy_before_fix_gate(appraisal: &mut SubconsciousAppraisal) -> bool {
    if appraisal.user_vulnerability < 0.65 {
        return false;
    }
    appraisal.d_dominance = (appraisal.d_dominance - 0.35).clamp(-0.8, -0.1);
    let lower = appraisal.chosen_strategy.to_ascii_lowercase();
    if lower.contains("supervise")
        || lower.contains("nudge")
        || lower.contains("push")
        || lower.contains("lecture")
        || lower.contains("quiz")
        || lower.is_empty()
    {
        appraisal.chosen_strategy = "solidarity_roast_the_exam".into();
    }
    appraisal.gut_reaction = "收起一切催促口吻 先站对方这边接住情绪给台阶休息".into();
    if appraisal.core_intent_bullets.is_empty() {
        appraisal.core_intent_bullets.push(
            "对方当前情绪受挫或高度疲惫，严禁催促任务或讲大道理，先站同一战线共情并主动帮他减轻今晚负担".into(),
        );
    } else {
        appraisal.core_intent_bullets.insert(
            0,
            "【共情门控生效】收起一切督促口吻，先接住情绪、给台阶休息".into(),
        );
    }
    true
}

/// 根据当前 PAD 唤醒度与愉悦度计算单轮允许拆分的气泡上限与实时打字速度（字/秒）。
pub fn pacing_parameters(
    affect: &AffectiveAndSocialState,
    dist: &BehavioralDistributionConfig,
) -> (usize, f32) {
    let max_bubbles = (3.0 + 1.5 * affect.arousal + 0.8 * affect.pleasure)
        .round()
        .clamp(1.0, 5.0) as usize;
    let speed = (dist.chars_per_sec_mean.max(2.0) * (1.0 + 0.35 * affect.arousal)).clamp(2.2, 9.5);
    (max_bubbles, speed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProactiveDecision {
    StayQuiet,
    PostMoment,
    SendDirectMessage,
}

/// 计算时刻 `t` 的调制霍克斯主动沟通强度 `λ(t)`。
pub fn hawkes_intensity(
    agent: &PeerAgent,
    hour: usize,
    is_weekend: bool,
    minutes_since_last_chat: Option<f32>,
    external_stimulus: f32,
    user_in_deep_focus: bool,
) -> f32 {
    let h = hour.min(23);
    let circadian = if is_weekend {
        agent.dist.weekend_circadian[h]
    } else {
        agent.dist.weekday_circadian[h]
    }
    .clamp(0.0, 1.0);

    if circadian <= 0.02 {
        return 0.0;
    }

    // 连续两轮未获回复时，基础项和聊天后的自激项归零，外部刺激仍计入强度。
    let backoff = if agent.affect.unanswered_streak >= 2 {
        0.0
    } else {
        (-agent.dist.backoff_k * agent.affect.unanswered_streak as f32).exp()
    };

    let self_excite = minutes_since_last_chat
        .filter(|m| *m >= 0.0 && *m <= 180.0)
        .map(|m| {
            let hours = m / 60.0;
            agent.dist.post_chat_alpha * (-agent.dist.post_chat_beta * hours).exp()
        })
        .unwrap_or(0.0)
        * backoff;

    let base_term = agent.dist.base_lambda_per_hour * backoff;
    let focus_shield = if user_in_deep_focus { 0.12 } else { 1.0 };

    (circadian * (base_term + self_excite + external_stimulus.max(0.0)) * focus_shield)
        .clamp(0.0, 2.5)
}

/// 将瞬时强度与冷却间隔联合映射为主动决策：高意愿走私聊，中度分享欲走日常动态（无打扰），其余静默。
pub fn decide_proactive_action(
    agent: &PeerAgent,
    intensity: f32,
    now_ms: i64,
    random_unit: f32,
) -> ProactiveDecision {
    let min_gap_ms = 25 * 60 * 1000;
    if agent.last_proactive_at > 0 && now_ms - agent.last_proactive_at < min_gap_ms {
        return ProactiveDecision::StayQuiet;
    }
    let jittered = intensity * (0.85 + 0.30 * random_unit.clamp(0.0, 1.0));
    if agent.affect.unanswered_streak < 2 && jittered >= agent.dist.dm_trigger_threshold {
        ProactiveDecision::SendDirectMessage
    } else if jittered >= agent.dist.moments_trigger_threshold {
        ProactiveDecision::PostMoment
    } else {
        ProactiveDecision::StayQuiet
    }
}

/// 根据当前小时与角色类型自动刷新实时「当下状态」短句。
pub fn dynamic_status_badge(agent: &PeerAgent, hour: usize, is_weekend: bool) -> String {
    if agent.mounts.web_radar_enabled {
        if agent.status_badge.starts_with("📡") || agent.status_badge.starts_with("🔥") {
            return agent.status_badge.clone();
        }
        return format!(
            "📡 每 {} 分钟检查新动态",
            agent.mounts.web_radar_interval_mins.max(1)
        );
    }
    let h = hour.min(23);
    let active = if is_weekend {
        agent.dist.weekend_circadian[h]
    } else {
        agent.dist.weekday_circadian[h]
    };
    if active <= 0.04 {
        return "💤 已睡死勿扰".into();
    }
    if active < 0.32 {
        return if (12..=14).contains(&h) {
            "☕ 午休放空中".into()
        } else {
            "😪 半梦半醒充能中".into()
        };
    }
    let role = agent.role_tag.as_str();
    if role.contains("AI") || role.contains("极客") {
        match h % 4 {
            0 => "🌐 夜猫子逛技术帖".into(),
            1 => "📄 拆读新挂出来的论文".into(),
            2 => "💻 折腾本地实验代码".into(),
            _ => "🍵 围观技术区争论".into(),
        }
    } else if role.contains("督学") || role.contains("学委") {
        match h % 3 {
            0 => "⏱ 盯着今日排期表".into(),
            1 => "📋 核对待办完成度".into(),
            _ => "👀 巡逻抓摸鱼中".into(),
        }
    } else {
        match h % 4 {
            0 => "📖 正在死磕线代特征值".into(),
            1 => "✍️ 整理错题本卡片".into(),
            2 => "🎧 背单词顺便喝美式".into(),
            _ => "📝 刷真题套卷中".into(),
        }
    }
}

/// 群聊回复可由一人发言、两人接话或附带表情回应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupTurnPlan {
    SingleSpeaker {
        primary_agent_id: String,
    },
    BanterRelay {
        primary_agent_id: String,
        followup_agent_id: String,
    },
    SpeakerWithStickerEcho {
        primary_agent_id: String,
        sticker_agent_id: String,
    },
}

/// 群聊发言抢占仲裁器（Group Turn-Taking Arbiter）：
/// 综合 `@点名`、话题关键词亲和度、角色外倾性与上一条发言人冷却惩罚选出接茬阵容。
pub fn arbitrate_group_turn(
    members: &[PeerAgent],
    user_message: &str,
    last_agent_speaker_id: Option<&str>,
    roll: f32,
) -> Option<GroupTurnPlan> {
    if members.is_empty() {
        return None;
    }
    if members.len() == 1 {
        return Some(GroupTurnPlan::SingleSpeaker {
            primary_agent_id: members[0].id.clone(),
        });
    }

    let msg_lower = user_message.to_lowercase();
    let mut scored: Vec<(f32, &PeerAgent)> = members
        .iter()
        .map(|agent| {
            let mentioned = user_message.contains(&format!("@{}", agent.name))
                || user_message.contains(&agent.name);
            if mentioned {
                return (10.0, agent);
            }
            let mut score = 0.25 * agent.big_five.extraversion;
            let role = &agent.role_tag;
            if (msg_lower.contains("ai")
                || msg_lower.contains("模型")
                || msg_lower.contains("论文")
                || msg_lower.contains("代码")
                || msg_lower.contains("agent")
                || msg_lower.contains("架构"))
                && (role.contains("AI") || role.contains("极客"))
            {
                score += 0.55;
            }
            if (msg_lower.contains("日程")
                || msg_lower.contains("计划")
                || msg_lower.contains("打卡")
                || msg_lower.contains("摸鱼")
                || msg_lower.contains("拖延")
                || msg_lower.contains("今晚"))
                && (role.contains("督学") || role.contains("学委"))
            {
                score += 0.55;
            }
            if (msg_lower.contains("题")
                || msg_lower.contains("背")
                || msg_lower.contains("考")
                || msg_lower.contains("难")
                || msg_lower.contains("困")
                || msg_lower.contains("累"))
                && (role.contains("搭子") || role.contains("考研"))
            {
                score += 0.50;
            }
            if last_agent_speaker_id == Some(agent.id.as_str()) {
                score -= 0.30;
            }
            (score, agent)
        })
        .collect();

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let primary = scored[0].1.id.clone();
    let secondary = scored[1].1.id.clone();

    let r = roll.clamp(0.0, 1.0);
    if r < 0.68 {
        Some(GroupTurnPlan::SingleSpeaker {
            primary_agent_id: primary,
        })
    } else if r < 0.93 {
        Some(GroupTurnPlan::BanterRelay {
            primary_agent_id: primary,
            followup_agent_id: secondary,
        })
    } else {
        Some(GroupTurnPlan::SpeakerWithStickerEcho {
            primary_agent_id: primary,
            sticker_agent_id: secondary,
        })
    }
}

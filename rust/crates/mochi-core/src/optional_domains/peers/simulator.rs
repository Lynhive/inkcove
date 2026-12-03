//! 按小时模拟伙伴一周内的行为，并测试各项行为规则。

use serde::{Deserialize, Serialize};

use super::models::*;
use super::psyche::{self, ProactiveDecision};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulationHourSample {
    pub hour_index: usize,
    pub day_index: usize,
    pub hour_of_day: usize,
    pub intensity: f32,
    pub pleasure: f32,
    pub arousal: f32,
    pub triggered_dm: bool,
    pub triggered_moment: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulationReport {
    pub agent_id: String,
    pub agent_name: String,
    pub samples: Vec<SimulationHourSample>,
    pub total_dms: usize,
    pub total_moments: usize,
    pub sleep_hours_triggers: usize,
    pub max_unanswered_streak_observed: u32,
}

/// 在内存中将 7 天 168 小时的作息、用户忙碌未回、外部冲浪/日程刺激与 PAD 阻尼演化一次性折叠仿真。
pub fn simulate_week_168h(agent: &PeerAgent, seed: u64) -> SimulationReport {
    let mut sim_agent = agent.clone();
    sim_agent.affect.unanswered_streak = 0;
    sim_agent.last_proactive_at = 0;

    let start_ms: i64 = 1_760_000_000_000;
    let mut rng_state = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut next_unit = || -> f32 {
        rng_state ^= rng_state << 13;
        rng_state ^= rng_state >> 7;
        rng_state ^= rng_state << 17;
        ((rng_state % 10_000) as f32) / 10_000.0
    };

    let mut samples = Vec::with_capacity(168);
    let mut total_dms = 0usize;
    let mut total_moments = 0usize;
    let mut sleep_hours_triggers = 0usize;
    let mut max_streak = 0u32;
    let mut last_user_chat_min: Option<f32> = Some(40.0);

    for step in 0..168usize {
        let day_index = step / 24;
        let hour = step % 24;
        let is_weekend = day_index >= 5;
        let now_ms = start_ms + (step as i64) * 3_600_000;

        // 生成随机外部刺激，将周三设为全天不回复，以观察未回复状态下的主动消息。
        let user_busy_all_day = day_index == 2;
        let in_deep_focus = !is_weekend && (hour == 10 || hour == 15);
        let stimulus = if (hour == 9 || hour == 20 || hour == 23) && next_unit() > 0.42 {
            0.58 + 0.30 * next_unit()
        } else {
            0.18 * next_unit()
        };

        let intensity = psyche::hawkes_intensity(
            &sim_agent,
            hour,
            is_weekend,
            last_user_chat_min,
            stimulus,
            in_deep_focus,
        );
        let decision = psyche::decide_proactive_action(&sim_agent, intensity, now_ms, next_unit());

        let circadian_val = if is_weekend {
            sim_agent.dist.weekend_circadian[hour]
        } else {
            sim_agent.dist.weekday_circadian[hour]
        };

        let mut triggered_dm = false;
        let mut triggered_moment = false;
        match decision {
            ProactiveDecision::SendDirectMessage => {
                triggered_dm = true;
                total_dms += 1;
                sim_agent.last_proactive_at = now_ms;
                sim_agent.affect.unanswered_streak += 1;
                max_streak = max_streak.max(sim_agent.affect.unanswered_streak);
                if circadian_val <= 0.02 {
                    sleep_hours_triggers += 1;
                }
                psyche::step_pad_state(
                    &sim_agent.big_five,
                    &mut sim_agent.affect,
                    now_ms,
                    (0.06, 0.14, 0.02),
                );
            }
            ProactiveDecision::PostMoment => {
                triggered_moment = true;
                total_moments += 1;
                sim_agent.last_proactive_at = now_ms;
                if circadian_val <= 0.02 {
                    sleep_hours_triggers += 1;
                }
                psyche::step_pad_state(
                    &sim_agent.big_five,
                    &mut sim_agent.affect,
                    now_ms,
                    (0.04, 0.06, 0.0),
                );
            }
            ProactiveDecision::StayQuiet => {
                psyche::step_pad_state(
                    &sim_agent.big_five,
                    &mut sim_agent.affect,
                    now_ms,
                    (0.0, 0.0, 0.0),
                );
            }
        }

        // 若当天用户不处于全天失联忙态，用户在活跃时段回复并重置未读连续次数
        if !user_busy_all_day && circadian_val > 0.45 && (triggered_dm || next_unit() > 0.76) {
            sim_agent.affect.unanswered_streak = 0;
            last_user_chat_min = Some(15.0);
        } else if let Some(m) = last_user_chat_min.as_mut() {
            *m += 60.0;
        }

        samples.push(SimulationHourSample {
            hour_index: step,
            day_index,
            hour_of_day: hour,
            intensity,
            pleasure: sim_agent.affect.pleasure,
            arousal: sim_agent.affect.arousal,
            triggered_dm,
            triggered_moment,
        });
    }

    SimulationReport {
        agent_id: agent.id.clone(),
        agent_name: agent.name.clone(),
        samples,
        total_dms,
        total_moments,
        sleep_hours_triggers,
        max_unanswered_streak_observed: max_streak,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peers::{presets, prosody, psyche::GroupTurnPlan, store::PeerStore, tools};

    #[test]
    fn simulation_respects_sleep_window_and_unanswered_backoff_cap() {
        for idx in 0..5 {
            let mut agent = PeerAgent {
                id: format!("bp-{idx}"),
                name: format!("角色{idx}"),
                ..Default::default()
            };
            presets::apply_archetype_preset(
                idx,
                &mut agent.personality,
                &mut agent.voice,
                &mut agent.anchors,
            );
            agent.sync_vectors_to_runtime();
            let report = simulate_week_168h(&agent, 42);
            assert_eq!(
                report.sleep_hours_triggers, 0,
                "{} 在睡眠区间不应主动弹窗",
                agent.name
            );
            assert!(
                report.max_unanswered_streak_observed <= 2,
                "{} 连续未获回复不得超过 2 轮（实测 {}）",
                agent.name,
                report.max_unanswered_streak_observed
            );
            assert!(report.total_dms > 0 || report.total_moments > 0);
        }
    }

    #[test]
    fn empathy_gate_blocks_nagging_when_user_is_vulnerable() {
        let mut appraisal = SubconsciousAppraisal {
            user_vulnerability: 0.85,
            d_dominance: 0.40,
            chosen_strategy: "supervise_nudge".into(),
            core_intent_bullets: vec!["催他立刻刷完线代".into()],
            ..Default::default()
        };
        assert!(psyche::apply_empathy_before_fix_gate(&mut appraisal));
        assert_eq!(appraisal.chosen_strategy, "solidarity_roast_the_exam");
        assert!(appraisal.d_dominance < 0.0);
        assert!(appraisal.core_intent_bullets[0].contains("共情门控"));
    }

    #[test]
    fn prosody_strips_cold_periods_and_catches_stage_brackets_and_slop() {
        assert_eq!(
            prosody::clean_chat_bubble("好的，我知道了。", true),
            "好的 我知道了"
        );
        assert_eq!(
            prosody::clean_chat_bubble("（摸摸头）别难过啦。", true),
            "别难过啦"
        );
        assert_eq!(
            prosody::refine_bubble_with_voice("这道题看第三行捏。", true, 0.15, 0.08, 0.85),
            "这道题看第三行"
        );
        assert!(prosody::contains_ai_slop(
            "总的来说，希望这能帮到你！",
            true
        ));
        assert!(prosody::contains_ai_slop(
            "听起来你今天很累，别太给自己压力",
            true
        ));
        assert!(prosody::contains_ai_slop("（微笑）你好呀", true));
        assert!(!prosody::contains_ai_slop("卧槽这篇思路绝了", true));

        assert_eq!(
            prosody::clean_chat_bubble("（对方没让记零知识点 不用调工具）累就早点躺。", true),
            "累就早点躺"
        );
        assert_eq!(
            prosody::clean_chat_bubble("判满是 (rear+1)%MaxSize==front", true),
            "判满是 (rear+1)%MaxSize==front"
        );
        let md_preserved = prosody::strip_thinking_for_markdown(
            "<think>先推一下行优先</think>\n## 四、手撕代码\n```c\nbool EnQueue(SqQueue &Q, int x) { return true; }\n```",
        );
        assert!(md_preserved.contains("```c"));
        assert!(!md_preserved.contains("<think>"));

        assert!(!crate::peers::pipeline::user_explicitly_asks_peer_to_note(
            "你写的笔记好一般"
        ));
        assert!(!crate::peers::pipeline::user_explicitly_asks_peer_to_note(
            "这篇笔记纯垃圾没有干货"
        ));
        assert!(crate::peers::pipeline::user_explicitly_asks_peer_to_note(
            "把循环队列判满条件记进你的笔记里"
        ));

        let split = prosody::split_into_tcu_bubbles(
            "刚刷完一套线代真题，计算量简直反人类，今晚准备早点歇了。",
            3,
            8,
        );
        assert!(split.len() >= 2 && split.len() <= 3);
        assert!(!split.last().unwrap().ends_with('。'));
    }

    #[test]
    fn chapter_note_path_reuses_existing_chapter_file_instead_of_duplicating() {
        let dir = crate::test_support::TempWorkspace::new("mochi-dedup-note-");
        let existing = dir.join("DS-03 栈队列与矩阵压缩·硬核速查.md");
        std::fs::write(&existing, "# old").unwrap();

        let (resolved_path, resolved_stem) =
            crate::peers::tools::resolve_or_reuse_chapter_note_path(
                &dir,
                "01-数据结构",
                "DS-03-栈与队列重写版",
            );
        assert_eq!(resolved_path, existing);
        assert_eq!(resolved_stem, "DS-03 栈队列与矩阵压缩·硬核速查");
    }

    #[test]
    fn radar_url_dedup_and_10min_schedule_gate_work_reliably() {
        use crate::peers::radar;
        assert_eq!(
            radar::canonical_url_key(
                "https://github.com/anthropics/claude-code/tree/main?utm_source=hn"
            ),
            "gh:anthropics/claude-code"
        );
        assert_eq!(
            radar::canonical_url_key("https://arxiv.org/pdf/2611.12345v2.pdf"),
            "arxiv:2611.12345"
        );
        assert!(radar::is_ai_relevant_text(
            "Show HN: Fast MCP server for DeepSeek R2 inference"
        ));
        assert!(!radar::is_ai_relevant_text(
            "How to bake sourdough bread in cast iron"
        ));

        let _tmp_directory = crate::test_support::TempWorkspace::new("mochi-test-file-");
        let tmp = _tmp_directory.join("fixture.db");
        let now = 1_760_000_000_000i64;
        let store = PeerStore::open_path(tmp.clone()).unwrap();
        let bp = store
            .get_agent(presets::BLUEPRINT_AI_RADAR_ID)
            .unwrap()
            .unwrap();
        let conds = vec![
            InitialConditionEntry {
                label: "重点盯盘的 AI 热点方向".into(),
                value: "全栈四域全开".into(),
            },
            InitialConditionEntry {
                label: "扫描频率".into(),
                value: "每 10 分钟扫描一次".into(),
            },
            InitialConditionEntry {
                label: "消息发送方式".into(),
                value: "在对话中发送短评和原文链接（不落盘本地文档）".into(),
            },
        ];
        let conv = store
            .instantiate_conversation_full(
                &bp,
                "大肥鱼",
                "hoodie_nightowl",
                conds,
                bp.mounts.clone(),
                None,
                now,
            )
            .unwrap();
        assert!(radar::is_radar_scan_due(&store, &conv, &bp, now));
        radar::save_radar_ledger(
            &store,
            &conv.id,
            &radar::RadarLedger {
                last_scan_at_ms: now,
                scan_count: 1,
                seen_keys: vec!["gh:anthropics/claude-code".into()],
                pushed_headlines: vec![],
            },
        )
        .unwrap();
        assert!(!radar::is_radar_scan_due(
            &store,
            &conv,
            &bp,
            now + 5 * 60_000
        ));
        assert!(radar::is_radar_scan_due(
            &store,
            &conv,
            &bp,
            now + 10 * 60_000
        ));
        let _ = std::fs::remove_file(tmp);
    }

    #[test]
    fn zero_presets_instantiation_gate_immutability_and_bounded_tuning() {
        let _tmp_directory = crate::test_support::TempWorkspace::new("mochi-test-file-");
        let tmp = _tmp_directory.join("fixture.db");
        let now = 1_760_000_000_000i64;
        let store = PeerStore::open_path(tmp.clone()).unwrap();

        // 1. 验证默认仅含定制角色模板（408考研搭子 + 全网AI热点雷达），且预设对话数为 0
        let initial_agents = store.list_agents().unwrap();
        assert_eq!(initial_agents.len(), 2);
        assert_eq!(initial_agents[0].id, presets::BLUEPRINT_408_ID);
        assert_eq!(initial_agents[1].id, presets::BLUEPRINT_AI_RADAR_ID);
        assert_eq!(store.list_conversations().unwrap().len(), 0);
        assert!(store.list_stickers().unwrap().len() >= 16);

        // 2. 创建新角色模板仅保存模板，不自动生成无初始条件的对话
        let mut cap = PersonaCapsule {
            name: "定制研友".into(),
            ..Default::default()
        };
        cap.personality.sharpness = 0.50;
        let bp = store.import_persona_capsule(cap, now).unwrap();
        assert_eq!(store.list_agents().unwrap().len(), 3);
        assert_eq!(store.list_conversations().unwrap().len(), 0);

        // 3. 未填完必填初始条件时，拒绝实例化
        assert!(store
            .instantiate_conversation(&bp, None, Vec::new(), now)
            .is_err());

        // 4. 填齐必填初始条件后成功实例化并永久锁定
        let conds = vec![
            InitialConditionEntry {
                label: "当前阶段与进度".into(),
                value: "一轮复习刚到线代特征值".into(),
            },
            InitialConditionEntry {
                label: "现有基础底子".into(),
                value: "高数尚可，线代抽象概念偏弱".into(),
            },
            InitialConditionEntry {
                label: "核心目标与时间节点".into(),
                value: "12月底统考目标125+".into(),
            },
        ];
        let inst = store
            .instantiate_conversation(&bp, Some("研友·一轮冲刺"), conds.clone(), now)
            .unwrap();
        assert!(inst.conditions_locked);
        assert_eq!(inst.initial_conditions, conds);

        // 5. 实例微调严格钳制在模板基线 ±0.15 内，且不可更改初始条件
        let mut extreme_p = bp.personality.clone();
        extreme_p.sharpness = 0.99; // 超出 0.50 + 0.15 = 0.65 上限
        let tuned = store
            .save_instance_tuning(
                &inst.id,
                None,
                &extreme_p,
                &bp.voice,
                PeerAiMode::InheritGlobal,
                bp.mounts.clone(),
            )
            .unwrap();
        assert_eq!(tuned.initial_conditions, conds);
        let eff = tuned.effective_agent(&bp);
        assert!((eff.personality.sharpness - 0.65).abs() < 1e-4);

        // 6. 验证撤回保留原文本供「重新编辑」且同步会话预览
        let m = PeerMessage {
            id: "msg-u1".into(),
            conversation_id: inst.id.clone(),
            sender_id: "user".into(),
            msg_type: PeerMessageType::Text,
            content: "发错了一行公式".into(),
            created_at: now + 1000,
            ..Default::default()
        };
        store.append_message(&m, false).unwrap();
        let recalled = store.recall_message(&inst.id, "msg-u1").unwrap().unwrap();
        assert!(recalled.is_recalled);
        assert_eq!(recalled.content, "发错了一行公式");

        let _ = std::fs::remove_file(tmp);
    }

    #[test]
    fn workspace_wikilink_and_url_cards_resolve_cleanly() {
        let ws_dir = crate::test_support::TempWorkspace::new("mochi-ws-card-test-");
        std::fs::create_dir_all(ws_dir.join("notes")).unwrap();
        std::fs::write(
            ws_dir.join("notes").join("线代特征值总结.md"),
            "# 特征值与特征向量\n实对称矩阵必可正交相似对角化。",
        )
        .unwrap();

        let fcard = tools::detect_wikilink_file_card(
            Some(&ws_dir),
            "帮我对照一下 [[线代特征值总结]] 里的性质",
        )
        .unwrap();
        assert_eq!(fcard.title, "线代特征值总结");
        assert!(fcard.excerpt.contains("实对称矩阵"));

        let lcard =
            tools::detect_first_url_card("刚看到这篇 https://rust-lang.org/learn 挺清晰", false)
                .unwrap();
        assert_eq!(lcard.source_name, "rust-lang.org");
    }

    #[test]
    fn parallel_408_library_bootstraps_and_advances_across_calendar_days() {
        let base_dir = crate::test_support::TempWorkspace::new("mochi-408-vault-test-");
        let peer_lib = base_dir.join("知识库").join("陈屿的408笔记");
        let db_path = base_dir.join("peers.db");
        let store = PeerStore::open_path(db_path).unwrap();
        let settings = crate::settings::SettingsService::new(Some(base_dir.join("settings.json")));
        let bp = store.get_agent(presets::BLUEPRINT_408_ID).unwrap().unwrap();

        let conds = vec![
            InitialConditionEntry {
                label: "TA 的 408 起始进度".into(),
                value: "刚开408·数据结构第1章绪论与线性表".into(),
            },
            InitialConditionEntry {
                label: "TA 的目标院校与分数执念".into(),
                value: "冲刺华五/顶尖985计院（408目标130+）".into(),
            },
            InitialConditionEntry {
                label: "TA 的自身底子与偏科特点".into(),
                value: "科班重修派".into(),
            },
            InitialConditionEntry {
                label: "TA 的每日自主学习节奏".into(),
                value: "稳健日拱一卒（每天按真实日历推进1节并记笔记）".into(),
            },
        ];
        let init_study = crate::peers::build_initial_study_state(
            &bp,
            &conds,
            "阿泽的408笔记".into(),
            peer_lib.clone(),
        );
        // 空名字必须拒绝实例化（由玩家自主命名）
        assert!(store
            .instantiate_conversation_full(
                &bp,
                "   ",
                "study_headphones",
                conds.clone(),
                PeerMountConfig::default(),
                None,
                1_760_000_000_000,
            )
            .is_err());

        let mut conv = store
            .instantiate_conversation_full(
                &bp,
                "阿泽",
                "cat_orange",
                conds,
                PeerMountConfig::default(),
                Some(init_study),
                1_760_000_000_000,
            )
            .unwrap();
        assert_eq!(conv.instance_name, "阿泽");
        assert_eq!(conv.instance_avatar, "cat_orange");
        assert!((conv.familiarity - 0.05).abs() < 1e-4);
        let eff = conv.effective_agent(&bp);
        assert_eq!(eff.name, "阿泽");
        assert!(!eff.mounts.mount_agenda);
        assert!(!eff.mounts.mount_workspace_kb);

        // 默认权限允许伙伴读取自己的知识库，个人知识库需要另行授权。
        let user_secret = base_dir.join("用户私人日记").join("secret.md");
        assert!(!tools::is_path_allowed_for_peer(&user_secret, &eff, &conv));
        assert!(tools::is_path_allowed_for_peer(
            &peer_lib.join("00-我的考情与408总进度看板.md"),
            &eff,
            &conv
        ));

        let (mut booted, open_bubbles) = crate::peers::bootstrap_parallel_library_and_opening(
            &store,
            &settings,
            Some(&base_dir),
            &conv,
            &bp,
        )
        .unwrap();
        assert_eq!(booted.current_node_index, 0);
        assert!(peer_lib.join("00-我的考情与408总进度看板.md").is_file());
        // 检查开场消息包含问候语“你好”。
        assert!(open_bubbles.iter().any(|b| b.content.contains("你好")));

        // 将上次学习日期设为过去，检查补算进度后是否生成新笔记卡片。
        booted.last_study_date = "2020-01-01".into();
        conv.study_state = Some(booted);
        let (advanced, catchup_bubbles) = crate::peers::advance_study_by_calendar_or_manual(
            &store,
            &settings,
            Some(&base_dir),
            &conv,
            &bp,
            false,
        )
        .unwrap()
        .unwrap();
        assert!(advanced.current_node_index >= 1);
        assert!(catchup_bubbles
            .iter()
            .any(|b| b.msg_type == PeerMessageType::WorkspaceFileCard));
    }

    #[test]
    fn chatlog_importer_parses_json_and_txt_into_authentic_voiceprint() {
        let dir = crate::test_support::TempWorkspace::new("mochi-chatlog-test-");
        let log_path = dir.join("export.json");
        let sample_json = r#"[
            {"isSender": 1, "nickName": "我", "type": 1, "content": "这周数据结构看完了没"},
            {"isSender": 0, "nickName": "林舟", "type": 1, "content": "刚看到树那章"},
            {"isSender": 0, "nickName": "林舟", "type": 1, "content": "线索二叉树绕得头晕"},
            {"isSender": 1, "nickName": "我", "type": 1, "content": "后序线索确实恶心"},
            {"isSender": 0, "nickName": "林舟", "type": 1, "content": "确实"},
            {"isSender": 0, "nickName": "林舟", "type": 1, "content": "今晚再画两遍图吧"}
        ]"#;
        std::fs::write(&log_path, sample_json).unwrap();

        let speakers = crate::peers::discover_chatlog_speakers(&log_path).unwrap();
        assert_eq!(speakers[0].name, "林舟");
        assert_eq!(speakers[0].message_count, 4);

        let capsule =
            crate::peers::build_persona_from_chatlog(&log_path, Some("林舟"), None).unwrap();
        assert!(capsule.exemplars.len() >= 2);
        assert!(capsule.voice.burst_splitting > 0.5);
        assert!(!capsule.mounts.mount_workspace_kb);
    }

    #[test]
    fn group_turn_arbiter_honors_mention_and_topic_affinity() {
        let a1 = PeerAgent {
            id: "a1".into(),
            name: "知夏".into(),
            role_tag: "备考搭子".into(),
            ..Default::default()
        };
        let a2 = PeerAgent {
            id: "a2".into(),
            name: "陆沉".into(),
            role_tag: "AI 极客".into(),
            ..Default::default()
        };
        let a3 = PeerAgent {
            id: "a3".into(),
            name: "周凛".into(),
            role_tag: "督学学委".into(),
            ..Default::default()
        };
        let agents = vec![a1, a2, a3];
        let plan =
            psyche::arbitrate_group_turn(&agents, "@陆沉 你看这篇 Agent 论文咋样", None, 0.2)
                .unwrap();
        assert_eq!(
            plan,
            GroupTurnPlan::SingleSpeaker {
                primary_agent_id: "a2".into()
            }
        );
    }
}

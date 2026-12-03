//! 结构化记忆沉淀引擎（Memory Sedimentation）：
//! 结合对话实例的不可变「初始锁定条件」与近期聊天记录，自动或手动提炼
//! 「进度演进 / 长期事实 / 共同经历 / 待跟进约定 / 专属暗语」并去重落库。

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde::Deserialize;

use crate::ai::models::{AiCompletionRequest, AiMessage};
use crate::settings::SettingsService;

use super::models::*;
use super::pipeline::{build_peer_ai_service, resolve_agent_provider};
use super::prosody;
use super::store::{PeerStore, SleepConsolidationReport};

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LlmSedimentItem {
    category: String,
    summary: String,
    followup_hours: Option<u32>,
    lexicon_term: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LlmSedimentBatch {
    items: Vec<LlmSedimentItem>,
}

/// 整理当前会话的记忆。优先调用模型，模型不可用时按规则提取并归档旧记忆。
pub fn sediment_conversation_memories(
    store: &PeerStore,
    settings: &SettingsService,
    workspace_root: Option<&Path>,
    conversation: &PeerConversation,
    agent: &PeerAgent,
    now_ms: i64,
) -> Result<SleepConsolidationReport> {
    let recent_msgs = store.list_messages(&conversation.id, 24)?;
    let existing = store.recall_memories_for_conversation(&agent.id, &conversation.id, 15)?;

    let active_lines: Vec<String> = recent_msgs
        .iter()
        .filter(|m| {
            !m.is_recalled
                && !matches!(
                    m.msg_type,
                    PeerMessageType::SystemNudge | PeerMessageType::MemoryNotice
                )
        })
        .map(|m| {
            let who = if m.sender_id == "user" {
                "用户"
            } else {
                agent.name.as_str()
            };
            format!("{}：{}", who, m.content)
        })
        .collect();

    if active_lines.is_empty() {
        return store.run_sleep_consolidation(now_ms);
    }

    let mut added_memories = 0usize;
    let mut added_loops = 0usize;

    if let Some(provider) = resolve_agent_provider(settings, agent) {
        let svc = build_peer_ai_service(
            settings,
            provider,
            workspace_root,
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(45),
        );

        let init_cond = conversation.formatted_initial_conditions();
        let existing_str = existing
            .iter()
            .map(|m| m.summary.as_str())
            .collect::<Vec<_>>()
            .join("；");

        let sys = format!(
            "你是长期记忆沉淀器。请对比【不可更改的初始锁定条件】与【近期对话】，提炼值得长期记住的新增量变化，只输出 JSON。\n\
            【初始锁定条件】\n{}\n\
            【已有记忆（请勿重复）】\n{}\n\
            分类规则：\n\
            - progress：相对初始条件发生的最新进度、能力或阶段变化（如“高数一轮已刷完”“原型接口已跑通”）\n\
            - fact：用户的稳定习惯、偏好、痛点或背景事实\n\
            - episode：有温度的共同经历或情绪节点\n\
            - followup：近期提到的考试/汇报/计划节点，后续值得主动关心\n\
            - lexicon：两人聊出来的专属称呼或梗\n\
            只输出如下格式（最多 4 条最关键的，无新增则 items 为空数组）：\n\
            {{\"items\":[{{\"category\":\"progress\",\"summary\":\"线代特征值章节一轮复习已完成\",\"followupHours\":null,\"lexiconTerm\":null}}]}}",
            if init_cond.is_empty() { "（无）" } else { &init_cond },
            if existing_str.is_empty() { "（暂无）" } else { &existing_str }
        );

        let req = AiCompletionRequest {
            messages: vec![
                AiMessage::new("system", &sys),
                AiMessage::new("user", &active_lines.join("\n")),
            ],
            temperature: Some(0.2),
            max_tokens: Some(420),
            stream: Some(false),
            tools: Vec::new(),
            tool_choice: None,
        };

        if let Ok(resp) = svc.complete_once(&req) {
            let clean = prosody::strip_thinking_for_markdown(&resp.content);
            if let Some(batch) = parse_json_batch(&clean) {
                for (i, item) in batch.items.into_iter().take(5).enumerate() {
                    let summary = item.summary.trim().to_owned();
                    if summary.is_empty() {
                        continue;
                    }
                    if item.category == "lexicon" {
                        let term = item.lexicon_term.as_deref().unwrap_or(&summary).trim();
                        if !term.is_empty() {
                            let _ = store.upsert_lexicon(&agent.id, term, &summary);
                        }
                        continue;
                    }
                    if item.category == "followup" {
                        let h = i64::from(item.followup_hours.unwrap_or(24).clamp(1, 336));
                        let _ = store.add_open_loop(&OpenLoopHook {
                            id: format!("loop-sed-{}-{}-{}", agent.id, now_ms, i),
                            agent_id: agent.id.clone(),
                            conversation_id: conversation.id.clone(),
                            topic_desc: summary.clone(),
                            check_after_ts: now_ms + h * 3_600_000,
                            expire_ts: now_ms + (h + 96) * 3_600_000,
                            resolved: false,
                        });
                        added_loops += 1;
                    }
                    let category = match item.category.as_str() {
                        "progress" => MemoryCategory::Progress,
                        "fact" => MemoryCategory::Fact,
                        "followup" => MemoryCategory::FollowUp,
                        _ => MemoryCategory::Episode,
                    };
                    if store.upsert_sedimented_memory(&EpisodicMemory {
                        id: format!("mem-sed-{}-{}-{}", agent.id, now_ms, i),
                        agent_id: agent.id.clone(),
                        conversation_id: conversation.id.clone(),
                        category,
                        summary,
                        emotional_salience: if category == MemoryCategory::Progress {
                            0.90
                        } else {
                            0.75
                        },
                        compression_level: 0,
                        occurred_at: now_ms,
                        last_recalled_at: now_ms,
                    })? {
                        added_memories += 1;
                    }
                }
                let aged = store.age_old_memories_only(now_ms)?;
                return Ok(SleepConsolidationReport {
                    distilled_memories: added_memories,
                    created_open_loops: added_loops,
                    blurred_old_memories: aged,
                });
            }
        }
    }

    store.run_sleep_consolidation(now_ms)
}

fn parse_json_batch(raw: &str) -> Option<LlmSedimentBatch> {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<LlmSedimentBatch>(trimmed) {
        return Some(v);
    }
    let s = trimmed.find('{')?;
    let e = trimmed.rfind('}')?;
    (s < e)
        .then(|| serde_json::from_str::<LlmSedimentBatch>(&trimmed[s..=e]).ok())
        .flatten()
}

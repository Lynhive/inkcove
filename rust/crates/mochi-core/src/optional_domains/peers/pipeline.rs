//! Peers 对话管线：
//! 1. 取最近 16 条有效对话作为上下文，跳过已撤回消息和系统提示；
//! 2. 按会话权限读取日程和知识库。
//! 3. 支持 `write_my_study_note` + `[记笔记:...]` 双通道写平行知识库、`search_web_sticker` 实时联网搜真实表情包；
//! 4. 动态匹配真实聊天记录原声样本，并随真实对话轮数渐进升温初识熟悉度。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde_json::json;

use crate::ai::models::{AiCompletionRequest, AiMessage, AiProvider};
use crate::ai::{cli, providers, service::AiService};
use crate::metadata_index::MetadataIndexService;
use crate::settings::SettingsService;

use super::curriculum;
use super::models::*;
use super::prosody::{self, UserStyleProfile};
use super::psyche;
use super::sensors::{self, AgendaContextBrief, KnowledgeSnippet};
use super::store::PeerStore;
use super::tools::{self, ToolTurnArtifacts};

pub fn custom_agent_secret_key(agent_id: &str) -> String {
    format!("peers.agent.{agent_id}.apiKey")
}

pub fn resolve_agent_provider(settings: &SettingsService, agent: &PeerAgent) -> Option<AiProvider> {
    match &agent.ai_mode {
        PeerAiMode::InheritGlobal => providers::selected(settings),
        PeerAiMode::SelectProvider {
            provider_id,
            model_override,
        } => {
            let mut base = providers::list(settings)
                .into_iter()
                .find(|p| p.id == *provider_id)
                .or_else(|| providers::selected(settings))?;
            if !model_override.trim().is_empty() {
                base.model = model_override.trim().to_owned();
            }
            Some(base)
        }
        PeerAiMode::CustomProvider {
            name,
            protocol,
            base_url,
            model,
        } => {
            let proto = if protocol.trim().is_empty() {
                "openai-completions".to_owned()
            } else {
                protocol.trim().to_owned()
            };
            let is_cli = matches!(
                proto.as_str(),
                "codex-subscription" | "claude-code" | "grok-cli"
            );
            if !is_cli && (base_url.trim().is_empty() || model.trim().is_empty()) {
                return providers::selected(settings);
            }
            let api_key = settings
                .get_secret(&custom_agent_secret_key(&agent.id))
                .unwrap_or_default();
            Some(AiProvider {
                id: format!("peer-custom-{}", agent.id),
                name: if name.trim().is_empty() {
                    agent.name.clone()
                } else {
                    name.trim().to_owned()
                },
                base_url: base_url.trim().to_owned(),
                api_key,
                model: model.trim().to_owned(),
                stream: false,
                protocol: proto,
            })
        }
    }
}

pub(super) fn build_peer_ai_service(
    settings: &SettingsService,
    provider: AiProvider,
    workspace_root: Option<&Path>,
    cancel: Arc<AtomicBool>,
    _timeout: Duration,
) -> AiService {
    let cwd = workspace_root.unwrap_or_else(|| Path::new("."));
    let desired_model = provider.model.clone();
    let mut svc =
        AiService::with_cancel(provider.clone(), cancel).with_runtime_settings(settings, cwd);
    if provider.is_cli_backend() && !desired_model.trim().is_empty() {
        if let Some(mut opts) = cli::options(settings, &provider, cwd) {
            opts.set_model(desired_model);
            svc = svc.with_cli_options(opts);
        }
    }
    svc
}

fn build_ai_service(
    settings: &SettingsService,
    provider: AiProvider,
    workspace_root: Option<&Path>,
    cancel: Arc<AtomicBool>,
) -> AiService {
    build_peer_ai_service(
        settings,
        provider,
        workspace_root,
        cancel,
        Duration::from_secs(85),
    )
}

#[derive(Debug, Clone)]
pub struct TurnOutcome {
    pub bubbles: Vec<PlannedBubble>,
    pub captured_schedule_title: Option<String>,
    pub related_kb_snippets: Vec<KnowledgeSnippet>,
    pub agenda_brief: AgendaContextBrief,
}

#[derive(Debug, Clone)]
enum ParsedLine {
    Text(String),
    Sticker(String),
}

#[allow(clippy::too_many_arguments)]
pub fn execute_agent_reply(
    store: &PeerStore,
    settings: &SettingsService,
    workspace_root: Option<&Path>,
    index: Option<&Arc<MetadataIndexService>>,
    conversation: &PeerConversation,
    blueprint_agent: PeerAgent,
    merged_user_text: &str,
    last_user_msg_id: Option<&str>,
    extra_group_context: Option<&str>,
    cancel: Arc<AtomicBool>,
) -> Result<TurnOutcome> {
    let now_ms = crate::jstime::now_millis();
    let mut agent = conversation.effective_agent(&blueprint_agent);
    if settings
        .get(crate::official_packs::INSTALLED_PACKS_KEY)
        .is_some()
        && !crate::official_packs::read_installed_packs(settings)
            .supports(crate::official_packs::OfficialPackId::Agenda)
    {
        agent.mounts.mount_agenda = false;
    }

    let mut style = store.load_user_style();
    style.observe_user_message(merged_user_text);
    let _ = store.save_user_style(&style);

    // 按会话权限读取日程及所选知识库目录。
    let agenda_brief = if agent.mounts.mount_agenda {
        sensors::collect_agenda_brief(workspace_root)
    } else {
        AgendaContextBrief::default()
    };
    let mut kb_hits: Vec<KnowledgeSnippet> = if agent.mounts.mount_workspace_kb {
        sensors::search_mounted_knowledge(
            workspace_root,
            index,
            &agent.mounts.kb_paths,
            merged_user_text,
            4,
        )
        .into_iter()
        .filter(|k| tools::is_path_allowed_for_peer(Path::new(&k.abs_path), &agent, conversation))
        .collect()
    } else {
        Vec::new()
    };

    if cancel.load(Ordering::Relaxed) {
        return Ok(TurnOutcome {
            bubbles: Vec::new(),
            captured_schedule_title: None,
            related_kb_snippets: kb_hits,
            agenda_brief,
        });
    }

    let Some(provider) = resolve_agent_provider(settings, &agent) else {
        return Ok(TurnOutcome {
            bubbles: vec![PlannedBubble {
                sender_id: "system".into(),
                msg_type: PeerMessageType::SystemNudge,
                content: "未配置可用模型，请前往「设置 → AI」或角色配置添加。".into(),
                read_delay_ms: 0,
                typing_ms: 100,
                ..Default::default()
            }],
            captured_schedule_title: None,
            related_kb_snippets: kb_hits,
            agenda_brief,
        });
    };

    let history = store.list_messages(&conversation.id, 18)?;
    let memories = store.recall_memories_for_conversation(&agent.id, &conversation.id, 8)?;
    let lexicon = store.list_lexicon(&agent.id)?;

    let mut artifacts = ToolTurnArtifacts::default();
    pre_inspect_user_references(
        merged_user_text,
        conversation,
        &agent,
        workspace_root,
        &mut artifacts,
    );

    let svc = build_ai_service(
        settings,
        provider.clone(),
        workspace_root,
        Arc::clone(&cancel),
    );
    let short_mode = !user_requests_detailed_derivation(merged_user_text);

    // 运行 ReAct 对话循环，处理工具调用并生成回复。
    let raw_reply = match run_unified_react_voice_turn(
        settings,
        &svc,
        &provider,
        store,
        conversation,
        &agent,
        &style,
        &memories,
        &lexicon,
        &agenda_brief,
        &kb_hits,
        &history,
        workspace_root,
        index,
        merged_user_text,
        extra_group_context,
        short_mode,
        now_ms,
        &mut artifacts,
    ) {
        Ok(text) => text,
        Err(err) => {
            return Ok(TurnOutcome {
                bubbles: vec![PlannedBubble {
                    sender_id: "system".into(),
                    msg_type: PeerMessageType::SystemNudge,
                    content: format!("⚠️ 模型请求未成功（{err}）"),
                    read_delay_ms: 0,
                    typing_ms: 100,
                    ..Default::default()
                }],
                captured_schedule_title: None,
                related_kb_snippets: kb_hits,
                agenda_brief,
            });
        }
    };

    if cancel.load(Ordering::Relaxed) {
        return Ok(TurnOutcome {
            bubbles: Vec::new(),
            captured_schedule_title: None,
            related_kb_snippets: kb_hits,
            agenda_brief,
        });
    }

    for snip in &artifacts.kb_snippets {
        if !kb_hits.iter().any(|k| k.abs_path == snip.abs_path) {
            kb_hits.push(snip.clone());
        }
    }

    let (_, max_lines, _, _) = prosody::compile_voiceprint_spec_for_stage(
        &agent,
        conversation.familiarity,
        conversation.turn_count,
    );
    let mut parsed_lines = parse_and_execute_inline_tags(
        settings,
        store,
        &raw_reply,
        if short_mode { max_lines.max(2) } else { 6 },
        short_mode,
        conversation,
        &agent,
        workspace_root,
        now_ms,
        &mut artifacts,
    );

    // 用户明确要求记笔记且回复里没有文件卡片时，将笔记写入已启用的伙伴知识库。
    if artifacts.file_cards.is_empty()
        && user_explicitly_asks_peer_to_note(merged_user_text)
        && conversation
            .study_state
            .as_ref()
            .is_some_and(|s| s.enabled && !s.peer_library_path.trim().is_empty())
    {
        if let Some(card) = write_fallback_peer_note(
            settings,
            store,
            conversation,
            &agent,
            workspace_root,
            "05-错题与避坑本",
            &derive_note_title_from_text(merged_user_text, now_ms),
            merged_user_text,
        ) {
            tools::push_unique_file_card(&mut artifacts.file_cards, card);
        }
    }

    if parsed_lines.is_empty() && !artifacts.web_stickers.is_empty() {
        // 已有表情结果时，允许回复文本为空。
    } else if parsed_lines.is_empty() && !artifacts.file_cards.is_empty() {
        parsed_lines.push(ParsedLine::Text("记进我笔记里了".into()));
    } else if parsed_lines.is_empty() {
        return Ok(TurnOutcome {
            bubbles: vec![PlannedBubble {
                sender_id: "system".into(),
                msg_type: PeerMessageType::SystemNudge,
                content: "⚠️ 模型返回了空内容，可稍后重试或切换模型".into(),
                read_delay_ms: 0,
                typing_ms: 100,
                ..Default::default()
            }],
            captured_schedule_title: artifacts.captured_schedule_title.clone(),
            related_kb_snippets: kb_hits,
            agenda_brief,
        });
    }

    // 渐进提升当前会话熟悉度（初识 -> 渐熟 -> 熟人）
    let _ = store.bump_conversation_turn_familiarity(&conversation.id, 0.032);
    if let Ok(Some(mut raw_bp)) = store.get_agent(&blueprint_agent.id) {
        raw_bp.affect.unanswered_streak = 0;
        let _ = store.save_agent(&raw_bp);
    }

    let (_, typing_speed) = psyche::pacing_parameters(&agent.affect, &agent.dist);
    let captured_schedule_title = artifacts.captured_schedule_title.clone();
    let bubbles = materialize_voice_and_cards(
        store,
        workspace_root,
        &agent,
        parsed_lines,
        artifacts,
        short_mode,
        typing_speed,
        merged_user_text.chars().count(),
        last_user_msg_id,
        now_ms,
    )?;

    Ok(TurnOutcome {
        bubbles,
        captured_schedule_title,
        related_kb_snippets: kb_hits,
        agenda_brief,
    })
}

#[allow(clippy::too_many_arguments)]
fn run_unified_react_voice_turn(
    settings: &SettingsService,
    svc: &AiService,
    provider: &AiProvider,
    store: &PeerStore,
    conversation: &PeerConversation,
    agent: &PeerAgent,
    style: &UserStyleProfile,
    memories: &[EpisodicMemory],
    lexicon: &[SharedLexiconEntry],
    agenda: &AgendaContextBrief,
    kb_hits: &[KnowledgeSnippet],
    history: &[PeerMessage],
    workspace_root: Option<&Path>,
    index: Option<&Arc<MetadataIndexService>>,
    user_text: &str,
    extra_group_context: Option<&str>,
    short_mode: bool,
    now_ms: i64,
    artifacts: &mut ToolTurnArtifacts,
) -> Result<String> {
    let (voice_spec, _, _, temp) = prosody::compile_voiceprint_spec_for_stage(
        agent,
        conversation.familiarity,
        conversation.turn_count,
    );

    let mut context_blocks = Vec::new();
    let init_cond = conversation.formatted_initial_conditions();
    if !init_cond.is_empty() {
        context_blocks.push(format!(
            "【角色背景：仅作参考，请勿向对方复述】\n{init_cond}"
        ));
    }
    if let Some(study) = conversation.study_state.as_ref().filter(|s| s.enabled) {
        context_blocks.push(curriculum::cognitive_horizon_prompt(study));
    }
    if !memories.is_empty() {
        context_blocks.push(format!(
            "【你们之前聊天记住的事实与进展】{}",
            memories
                .iter()
                .take(6)
                .map(|m| {
                    let (tag, _) = m.category.badge_label();
                    format!("[{}]{}", tag, m.summary)
                })
                .collect::<Vec<_>>()
                .join("；")
        ));
    }
    if !kb_hits.is_empty() {
        context_blocks.push(format!(
            "【用户已授权你参考的笔记片段】{}",
            kb_hits
                .iter()
                .take(2)
                .map(|k| format!("《{}》：{}", k.title, k.excerpt))
                .collect::<Vec<_>>()
                .join(" | ")
        ));
    }
    if !lexicon.is_empty() {
        context_blocks.push(format!(
            "共同词汇：{}",
            lexicon
                .iter()
                .take(3)
                .map(|l| format!("{}={}", l.term, l.meaning_context))
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if agent.mounts.mount_agenda {
        if let Some(slot) = &agenda.active_slot {
            context_blocks.push(format!("（用户已开放日程读取，对方当前排期：{slot}）"));
        }
    }
    let acc_hint = style.accommodation_hint();
    if !acc_hint.is_empty() {
        context_blocks.push(acc_hint);
    }
    if !short_mode {
        context_blocks.push(
            "【当前对方明确希望讲清细节】可以用几句连贯口语把逻辑坑点讲明白，但依然不要列教科书式的 1. 2. 3. 提纲。"
                .into(),
        );
    }
    if user_mentions_or_critiques_note(user_text) || user_asks_note_write_or_revision(user_text) {
        if let Some(recent_note_ctx) = latest_peer_note_context(history, conversation, agent) {
            context_blocks.push(recent_note_ctx);
        }
    }
    if user_asks_note_write_or_revision(user_text)
        && conversation
            .study_state
            .as_ref()
            .is_some_and(|s| s.enabled && !s.peer_library_path.trim().is_empty())
    {
        context_blocks.push(
            "【本轮笔记更新要求】对方要求记录、补充或重写你的平行库笔记。你必须在本轮调用 `write_my_study_note` 更新笔记；若当前后端无函数调用，则单独另起一行写 `[记笔记: 目录 | 章节编号+标题 | 需要涵盖与纠错的全部硬核要点]`。更新后，在聊天气泡里简短说明具体补正的公式、前提或边界问题。必须实际更新文件，不得仅口头答应，也不得以“刚开408/基础差”为由跳过。"
                .into(),
        );
    }

    let system_prompt = format!("{}\n\n{}", voice_spec, context_blocks.join("\n"));
    let mut messages = vec![AiMessage::new("system", &system_prompt)];

    // 动态检索与当前用户输入最贴近的真实多轮对话样本（最多 5 组，保护原声节奏）
    for ex in select_relevant_exemplars(&agent.exemplars, user_text, conversation.turn_count, 5) {
        if !ex.user_says.trim().is_empty() && !ex.agent_bubbles.is_empty() {
            messages.push(AiMessage::new("user", &ex.user_says));
            messages.push(AiMessage::new("assistant", &ex.agent_bubbles.join("\n")));
        }
    }

    // 从最新消息向前筛选，再恢复对话的时间顺序。
    let mut tail: Vec<&PeerMessage> = history
        .iter()
        .filter(|m| {
            !m.is_recalled
                && m.sender_id != "system"
                && !matches!(
                    m.msg_type,
                    PeerMessageType::SystemNudge | PeerMessageType::MemoryNotice
                )
        })
        .rev()
        .take(16)
        .collect();
    tail.reverse();
    // 弹出末尾刚刚写入数据库的本轮用户消息（避免与下方 final_user 重复一遍）
    while tail.last().is_some_and(|m| m.sender_id == "user") {
        tail.pop();
    }
    for m in tail {
        if m.sender_id == "user" {
            messages.push(AiMessage::new("user", &m.content));
        } else if m.sender_id == blueprint_or_self_id(conversation, agent)
            || m.sender_id == agent.id
        {
            messages.push(AiMessage::new("assistant", &m.content));
        } else {
            messages.push(AiMessage::new(
                "user",
                &format!("（群友说：{}）", m.content),
            ));
        }
    }

    let final_user = if let Some(gctx) = extra_group_context.filter(|s| !s.is_empty()) {
        format!("{user_text}\n（群聊背景：{gctx}）")
    } else {
        user_text.to_owned()
    };
    messages.push(AiMessage::new("user", &final_user));

    let has_parallel_lib = conversation
        .study_state
        .as_ref()
        .is_some_and(|s| s.enabled && !s.peer_library_path.trim().is_empty());

    let mut tool_defs = if provider.is_cli_backend() {
        Vec::new()
    } else {
        tools::build_peer_tool_definitions(&agent.mounts, has_parallel_lib)
    };

    for round in 0..4usize {
        let allow_tools = !tool_defs.is_empty() && round < 3;
        let req = AiCompletionRequest {
            messages: messages.clone(),
            temperature: Some(temp),
            max_tokens: None,
            stream: Some(true),
            tools: if allow_tools {
                tool_defs.clone()
            } else {
                Vec::new()
            },
            tool_choice: if allow_tools {
                Some("auto".into())
            } else {
                None
            },
        };

        let resp = match svc.stream_complete(&req, |_| {}) {
            Ok(r) => r,
            Err(_) if allow_tools => {
                // 兼容不支持 tools 的中转网关：自动关闭 tools 继续完成本轮原声回复
                tool_defs.clear();
                let plain_req = AiCompletionRequest {
                    tools: Vec::new(),
                    tool_choice: None,
                    ..req
                };
                svc.stream_complete(&plain_req, |_| {})?
            }
            Err(e) => return Err(anyhow::anyhow!(e.to_string())),
        };

        if !resp.tool_calls.is_empty() {
            let mut assistant_turn = AiMessage {
                role: "assistant".into(),
                ..Default::default()
            };
            let clean_thought = prosody::strip_thinking_blocks(&resp.content);
            if !clean_thought.is_empty() {
                assistant_turn.content = Some(clean_thought);
            }
            assistant_turn.tool_calls = Some(resp.tool_calls.clone());
            messages.push(assistant_turn);

            for call in &resp.tool_calls {
                let result_json = tools::execute_peer_tool_call(
                    call,
                    settings,
                    provider,
                    store,
                    conversation,
                    agent,
                    workspace_root,
                    index,
                    now_ms,
                    artifacts,
                );
                messages.push(AiMessage::tool_result(
                    &call.id,
                    &call.function.name,
                    &result_json,
                ));
            }
            continue;
        }

        let stripped = prosody::strip_thinking_blocks(&resp.content);
        if prosody::contains_ai_slop(&stripped, short_mode) && round == 0 {
            messages.push(AiMessage::new("assistant", &stripped));
            messages.push(AiMessage::new(
                "user",
                "（系统纠偏：针对对方刚才的话，用 1~2 句自然口语重新直接回复；不得复述、列点或使用客服、教学套话。）",
            ));
            tool_defs.clear();
            continue;
        }
        return Ok(stripped);
    }

    Ok(String::new())
}

fn blueprint_or_self_id<'a>(conv: &'a PeerConversation, agent: &'a PeerAgent) -> &'a str {
    if !conv.blueprint_agent_id.is_empty() {
        &conv.blueprint_agent_id
    } else {
        &agent.id
    }
}

fn select_relevant_exemplars<'a>(
    exemplars: &'a [DialogueExemplar],
    user_text: &str,
    turn_count: u32,
    limit: usize,
) -> Vec<&'a DialogueExemplar> {
    if exemplars.len() <= limit {
        return exemplars.iter().collect();
    }
    let u_len = user_text.chars().count() as isize;
    let mut scored: Vec<(i32, &'a DialogueExemplar)> = exemplars
        .iter()
        .map(|ex| {
            let mut score = 0i32;
            if turn_count < 4 && ex.scene.contains("first") {
                score += 50;
            }
            let diff = (ex.user_says.chars().count() as isize - u_len).abs() as i32;
            score += (30 - diff).max(0);
            for ch in user_text.chars().filter(|c| !c.is_whitespace()) {
                if ex.user_says.contains(ch) {
                    score += 3;
                }
            }
            (score, ex)
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(limit).map(|(_, e)| e).collect()
}

fn pre_inspect_user_references(
    user_text: &str,
    conversation: &PeerConversation,
    agent: &PeerAgent,
    workspace_root: Option<&Path>,
    artifacts: &mut ToolTurnArtifacts,
) {
    if agent.mounts.enable_web_search {
        if let Some(url_card) = tools::detect_first_url_card(user_text, true) {
            artifacts.findings.push(format!(
                "用户发来的链接《{}》：{}",
                url_card.title, url_card.summary
            ));
        }
    }
    for (open, close) in [("[[", "]]")] {
        if let Some(s) = user_text.find(open) {
            if let Some(e) = user_text[s + open.len()..].find(close) {
                let target = user_text[s + open.len()..s + open.len() + e].trim();
                if let Some((card, excerpt)) =
                    tools::resolve_and_read_workspace_file(workspace_root, target)
                {
                    if tools::is_path_allowed_for_peer(
                        Path::new(&card.abs_path),
                        agent,
                        conversation,
                    ) {
                        artifacts.kb_snippets.push(KnowledgeSnippet {
                            title: card.title.clone(),
                            rel_path: card.rel_path.clone(),
                            abs_path: card.abs_path.clone(),
                            line: 1,
                            excerpt: card.excerpt.clone(),
                        });
                        artifacts.findings.push(format!(
                            "用户引用的文档《{}》正文片段：{}",
                            card.title,
                            crate::text_util::truncate_chars(&excerpt, 300)
                        ));
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_and_execute_inline_tags(
    settings: &SettingsService,
    store: &PeerStore,
    raw: &str,
    max_lines: usize,
    short_mode: bool,
    conversation: &PeerConversation,
    agent: &PeerAgent,
    workspace_root: Option<&Path>,
    now_ms: i64,
    artifacts: &mut ToolTurnArtifacts,
) -> Vec<ParsedLine> {
    let mut out = Vec::new();
    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // 兼容无函数调用模型输出的内联记笔记指令：`[记笔记: 目录 | 标题 | 正文]`
        if let Some(inner) = trimmed
            .strip_prefix("[记笔记:")
            .or_else(|| trimmed.strip_prefix("[记笔记："))
            .and_then(|s| s.strip_suffix(']'))
        {
            let parts: Vec<&str> = inner.splitn(3, '|').map(str::trim).collect();
            let (folder, title, body) = match parts.as_slice() {
                [f, t, b] => (*f, *t, *b),
                [t, b] => ("05-错题与避坑本", *t, *b),
                [b] => (
                    "05-错题与避坑本",
                    &*format!("随手笔记-{}", now_ms % 10000),
                    *b,
                ),
                _ => continue,
            };
            if let Some(card) = write_fallback_peer_note(
                settings,
                store,
                conversation,
                agent,
                workspace_root,
                folder,
                title,
                body,
            ) {
                tools::push_unique_file_card(&mut artifacts.file_cards, card);
            }
            continue;
        }

        if let Some(inner) = trimmed
            .strip_prefix("[表情:")
            .or_else(|| trimmed.strip_prefix("[表情："))
            .or_else(|| trimmed.strip_prefix("[sticker:"))
            .and_then(|s| s.strip_suffix(']'))
        {
            out.push(ParsedLine::Sticker(inner.trim().to_owned()));
            if out.len() >= max_lines {
                break;
            }
            continue;
        }

        let mut line_clean = trimmed.to_owned();
        let name_prefix = format!("{}：", agent.name);
        let name_prefix_ascii = format!("{}:", agent.name);
        if let Some(rest) = line_clean
            .strip_prefix(&name_prefix)
            .or_else(|| line_clean.strip_prefix(&name_prefix_ascii))
        {
            line_clean = rest.trim().to_owned();
        }

        let refined = prosody::refine_bubble_with_voice(
            &line_clean,
            short_mode,
            agent.voice.punctuation_drive,
            agent.voice.particle_density,
            agent.voice.colloquialism,
        );
        if refined.is_empty() {
            continue;
        }

        if short_mode && refined.chars().count() > (agent.dist.avg_bubble_chars as usize + 16) {
            for piece in prosody::split_into_tcu_bubbles(
                &refined,
                (max_lines - out.len()).max(1),
                agent.dist.avg_bubble_chars.round() as usize + 4,
            ) {
                let p2 = prosody::refine_bubble_with_voice(
                    &piece,
                    true,
                    agent.voice.punctuation_drive,
                    agent.voice.particle_density,
                    agent.voice.colloquialism,
                );
                if !p2.is_empty() {
                    out.push(ParsedLine::Text(p2));
                    if out.len() >= max_lines {
                        return out;
                    }
                }
            }
        } else {
            out.push(ParsedLine::Text(refined));
            if out.len() >= max_lines {
                break;
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn write_fallback_peer_note(
    settings: &SettingsService,
    store: &PeerStore,
    conversation: &PeerConversation,
    agent: &PeerAgent,
    workspace_root: Option<&Path>,
    folder: &str,
    title: &str,
    body: &str,
) -> Option<WorkspaceFileCardMeta> {
    let study = conversation
        .study_state
        .as_ref()
        .filter(|s| s.enabled && !s.peer_library_path.trim().is_empty())?;
    let safe_folder = match folder.trim() {
        "01-数据结构" | "02-计算机组成原理" | "03-操作系统" | "04-计算机网络" => {
            folder.trim()
        }
        _ => {
            if let Some(node) =
                curriculum::find_syllabus_node_by_hint("", &format!("{title} {body}"))
            {
                node.folder
            } else {
                "05-错题与避坑本"
            }
        }
    };
    let safe_title: String = title
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .take(48)
        .collect();
    let clean_title = if safe_title.trim().is_empty() {
        "讨论避坑笔记".to_owned()
    } else {
        safe_title.trim().to_owned()
    };
    let target_dir = PathBuf::from(&study.peer_library_path).join(safe_folder);
    fs::create_dir_all(&target_dir).ok()?;
    let (file_path, resolved_title) =
        tools::resolve_or_reuse_chapter_note_path(&target_dir, safe_folder, &clean_title);
    let existing_md = fs::read_to_string(&file_path).ok();
    let full_md = curriculum::synthesize_interactive_study_note(
        settings,
        workspace_root,
        agent,
        study,
        safe_folder,
        &resolved_title,
        body,
        existing_md.as_deref(),
    );
    fs::write(&file_path, &full_md).ok()?;
    let rel_path = workspace_root
        .and_then(|r| file_path.strip_prefix(r).ok())
        .map(crate::paths::forward_slash_path)
        .unwrap_or_else(|| {
            format!(
                "{}/{}/{}.md",
                study.peer_library_name, safe_folder, resolved_title
            )
        });
    if !study.completed_notes.contains(&rel_path) {
        let mut updated_study = study.clone();
        updated_study.completed_notes.push(rel_path.clone());
        let _ = store.save_conversation_study_state(&conversation.id, updated_study);
    }
    Some(WorkspaceFileCardMeta {
        title: resolved_title,
        rel_path,
        abs_path: file_path.to_string_lossy().to_string(),
        file_kind: format!("{} · 硬核复盘笔记", study.peer_library_name),
        excerpt: full_md
            .lines()
            .find(|l| {
                let t = l.trim();
                !t.is_empty() && !t.starts_with('#') && !t.starts_with('>') && !t.starts_with('|')
            })
            .unwrap_or("点击打开查看完整硬核笔记")
            .chars()
            .take(88)
            .collect(),
    })
}

fn user_requests_detailed_derivation(text: &str) -> bool {
    ["详细", "推导", "展开讲", "具体怎么算", "一步步", "为什么选"]
        .iter()
        .any(|k| text.contains(k))
}

/// 严格识别用户是否明确下达「把某具体知识点记录进笔记库」的指令：
/// 先移除“笔记、日记、随记、速记、记得”，避免把“你写的笔记好一般”当成记录指令。
pub(crate) fn user_explicitly_asks_peer_to_note(text: &str) -> bool {
    let complaints = [
        "好一般",
        "太一般",
        "太水",
        "好水",
        "纯垃圾",
        "垃圾",
        "没有干货",
        "没干货",
        "好烂",
        "太烂",
        "什么玩意",
        "写得差",
        "写的差",
    ];
    if complaints.iter().any(|c| text.contains(c)) {
        return false;
    }
    let has_target = ["笔记", "你的库", "平行库", "错题本", "库里"]
        .iter()
        .any(|t| text.contains(t));
    if !has_target {
        return false;
    }
    let stripped = text
        .replace("笔记", "")
        .replace("日记", "")
        .replace("随记", "")
        .replace("速记", "")
        .replace("标记", "")
        .replace("记得", "")
        .replace("记忆", "");
    [
        "记进",
        "记到",
        "记下",
        "记一下",
        "记一笔",
        "记入",
        "写进",
        "写到",
        "整理进",
        "整理到",
        "补进",
        "补到",
        "存进",
        "加进",
        "录进",
    ]
    .iter()
    .any(|v| stripped.contains(v))
        || (stripped.contains("把") && stripped.contains("记"))
}

fn user_mentions_or_critiques_note(text: &str) -> bool {
    [
        "笔记",
        "文档",
        "这篇",
        "那篇",
        "速查",
        "干货",
        "太水",
        "好一般",
        "改改",
        "重写",
        "重整",
    ]
    .iter()
    .any(|k| text.contains(k))
}

fn user_asks_note_write_or_revision(text: &str) -> bool {
    if user_explicitly_asks_peer_to_note(text) {
        return true;
    }
    [
        "再改改",
        "重写",
        "重新写",
        "重整",
        "补点干货",
        "没有干货",
        "没干货",
        "把笔记改",
        "改一下笔记",
        "重做这篇",
        "改得硬核",
    ]
    .iter()
    .any(|k| text.contains(k))
}

fn latest_peer_note_context(
    history: &[PeerMessage],
    conversation: &PeerConversation,
    agent: &PeerAgent,
) -> Option<String> {
    let card = history
        .iter()
        .rev()
        .filter(|m| !m.is_recalled && m.msg_type == PeerMessageType::WorkspaceFileCard)
        .find_map(|m| m.file_card.as_ref())?;
    let path = Path::new(&card.abs_path);
    if !path.is_file() || !tools::is_path_allowed_for_peer(path, agent, conversation) {
        return None;
    }
    let content = fs::read_to_string(path).ok()?;
    let preview: String = crate::text_util::truncate_chars(&content, 1500).to_owned();
    Some(format!(
        "【你最近发给对方的平行库笔记卡片实况（若对方吐槽或让你改，请针对这篇原地调用 `write_my_study_note` 重写，保持章节前缀一致）】\n标题：{}\n路径：{}\n当前正文预览：\n{}",
        card.title, card.rel_path, preview
    ))
}

fn derive_note_title_from_text(text: &str, now_ms: i64) -> String {
    let cleaned: String = text
        .replace("记进", "")
        .replace("笔记", "")
        .replace("把", "")
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '，' | '。' | '！' | '？' | '/' | '\\'))
        .take(16)
        .collect();
    if cleaned.chars().count() >= 3 {
        format!("避坑随记-{cleaned}")
    } else {
        format!("避坑随记-{}", now_ms % 10000)
    }
}

#[allow(clippy::too_many_arguments)]
fn materialize_voice_and_cards(
    store: &PeerStore,
    workspace_root: Option<&Path>,
    agent: &PeerAgent,
    lines: Vec<ParsedLine>,
    mut artifacts: ToolTurnArtifacts,
    short_mode: bool,
    typing_speed: f32,
    user_chars: usize,
    last_user_msg_id: Option<&str>,
    now_ms: i64,
) -> Result<Vec<PlannedBubble>> {
    let sender_id = agent.id.clone();
    let mut out = Vec::new();
    let mut web_stk_iter = artifacts.web_stickers.into_iter();

    for (idx, item) in lines.into_iter().enumerate() {
        match item {
            ParsedLine::Sticker(intent) => {
                // 优先使用已有搜索结果。有需要且会话允许联网时，再搜索表情图片。
                let resolved = if let Some(ws) = web_stk_iter.next() {
                    Some(ws)
                } else if agent.mounts.enable_web_search {
                    super::web_sticker::search_and_cache_web_stickers(
                        store,
                        &intent,
                        1,
                        now_ms + idx as i64,
                    )
                    .ok()
                    .and_then(|v| v.into_iter().next())
                    .or_else(|| {
                        store
                            .match_sticker_for_intent(&intent, now_ms + idx as i64)
                            .ok()
                            .flatten()
                    })
                } else {
                    store
                        .match_sticker_for_intent(&intent, now_ms + idx as i64)
                        .ok()
                        .flatten()
                };

                if let Some(stk) = resolved {
                    let (read_ms, _) = prosody::compute_bubble_timing(
                        idx,
                        user_chars,
                        &stk.title,
                        typing_speed,
                        (now_ms as u64).wrapping_add(idx as u64 * 19),
                    );
                    out.push(PlannedBubble {
                        sender_id: sender_id.clone(),
                        msg_type: PeerMessageType::Sticker,
                        content: format!("[{}]", stk.title),
                        sticker_id: Some(stk.id),
                        read_delay_ms: read_ms,
                        typing_ms: 420,
                        ..Default::default()
                    });
                }
            }
            ParsedLine::Text(piece) => {
                if let Some(lc) = tools::detect_first_url_card(&piece, false) {
                    tools::push_unique_link_card(&mut artifacts.link_cards, lc);
                }
                if agent.mounts.mount_workspace_kb {
                    if let Some(fc) = tools::detect_wikilink_file_card(workspace_root, &piece) {
                        tools::push_unique_file_card(&mut artifacts.file_cards, fc);
                    }
                }

                let seed = (now_ms as u64).wrapping_add(idx as u64 * 37);
                let (read_ms, typing_ms) =
                    prosody::compute_bubble_timing(idx, user_chars, &piece, typing_speed, seed);
                let typo = if short_mode {
                    prosody::maybe_inject_fast_typo(
                        &piece,
                        agent.affect.arousal,
                        (seed % 1000) as u32,
                    )
                } else {
                    None
                };
                out.push(PlannedBubble {
                    sender_id: sender_id.clone(),
                    msg_type: PeerMessageType::Text,
                    content: piece,
                    reply_to_msg_id: if idx == 0 && user_chars > 28 {
                        last_user_msg_id.map(str::to_owned)
                    } else {
                        None
                    },
                    read_delay_ms: read_ms,
                    typing_ms,
                    transient_typo_before_fix: typo,
                    ..Default::default()
                });
            }
        }
    }

    // 若工具调用了 `search_web_sticker` 但正文未写 `[表情:...]`，把搜到的真实表情包紧随气泡发出
    for extra_stk in web_stk_iter.take(1) {
        out.push(PlannedBubble {
            sender_id: sender_id.clone(),
            msg_type: PeerMessageType::Sticker,
            content: format!("[{}]", extra_stk.title),
            sticker_id: Some(extra_stk.id),
            read_delay_ms: 0,
            typing_ms: 360,
            ..Default::default()
        });
    }

    for card in artifacts.link_cards.into_iter().take(2) {
        out.push(PlannedBubble {
            sender_id: sender_id.clone(),
            msg_type: PeerMessageType::LinkCard,
            content: card.title.clone(),
            link_card: Some(card),
            read_delay_ms: 0,
            typing_ms: 380,
            ..Default::default()
        });
    }
    for fcard in artifacts.file_cards.into_iter().take(2) {
        out.push(PlannedBubble {
            sender_id: sender_id.clone(),
            msg_type: PeerMessageType::WorkspaceFileCard,
            content: fcard.title.clone(),
            file_card: Some(fcard),
            read_delay_ms: 0,
            typing_ms: 380,
            ..Default::default()
        });
    }
    for scard in artifacts.schedule_cards.into_iter().take(1) {
        out.push(PlannedBubble {
            sender_id: sender_id.clone(),
            msg_type: PeerMessageType::ScheduleCard,
            content: scard.title.clone(),
            schedule_card: Some(scard),
            read_delay_ms: 0,
            typing_ms: 340,
            ..Default::default()
        });
    }
    if !artifacts.sedimented_notices.is_empty() {
        out.push(PlannedBubble {
            sender_id: "system".into(),
            msg_type: PeerMessageType::MemoryNotice,
            content: format!("已记住：{}", artifacts.sedimented_notices.join("；")),
            read_delay_ms: 0,
            typing_ms: 180,
            ..Default::default()
        });
    }

    let _ = json!({});
    Ok(out)
}

pub fn execute_proactive_action(
    store: &PeerStore,
    settings: &SettingsService,
    workspace_root: Option<&Path>,
    mut agent: PeerAgent,
    decision: psyche::ProactiveDecision,
    extra_reason: Option<&str>,
) -> Result<Option<(String, Vec<PlannedBubble>)>> {
    let now_ms = crate::jstime::now_millis();
    agent.sync_vectors_to_runtime();

    let conv = store.list_conversations()?.into_iter().find(|c| {
        c.kind == ConversationKind::Direct
            && (c.blueprint_agent_id == agent.id || c.member_agent_ids.first() == Some(&agent.id))
    });

    // 会话不足三轮且没有额外触发原因时，跳过主动私聊。
    if let Some(c) = &conv {
        if c.turn_count < 3
            && extra_reason.is_none()
            && decision == psyche::ProactiveDecision::SendDirectMessage
        {
            return Ok(None);
        }
        agent = c.effective_agent(&agent);
    }

    let due_loop = store.take_due_open_loop(&agent.id, now_ms)?;
    let mut feed_card = if !agent.mounts.feed_urls.is_empty() {
        sensors::cruise_public_feeds(&agent.mounts.feed_urls, 2)
            .into_iter()
            .next()
    } else {
        None
    };

    if feed_card.is_none()
        && agent.mounts.enable_web_search
        && decision == psyche::ProactiveDecision::PostMoment
    {
        if let Some(provider) = resolve_agent_provider(settings, &agent) {
            if !agent.role_tag.trim().is_empty() {
                feed_card = tools::perform_live_web_search(&provider, &agent.role_tag, 1)
                    .ok()
                    .and_then(|v| v.into_iter().next());
            }
        }
    }

    let agenda_allowed = settings
        .get(crate::official_packs::INSTALLED_PACKS_KEY)
        .is_none()
        || crate::official_packs::read_installed_packs(settings)
            .supports(crate::official_packs::OfficialPackId::Agenda);
    let agenda = if agent.mounts.mount_agenda && agenda_allowed {
        sensors::collect_agenda_brief(workspace_root)
    } else {
        AgendaContextBrief::default()
    };

    let trigger_context = if let Some(r) = extra_reason.filter(|s| !s.is_empty()) {
        r.to_owned()
    } else if let Some(hook) = &due_loop {
        format!("想起之前约好的事，自然问一句：{}", hook.topic_desc)
    } else if let Some(card) = &feed_card {
        format!("刚在网上刷到《{}》，顺手分享一句", card.title)
    } else if !agenda.overdue_or_unconfirmed.is_empty() {
        format!(
            "对方已授权看日程，发现待办未勾：{}",
            agenda.overdue_or_unconfirmed[0]
        )
    } else {
        format!(
            "自己刚看完手头一小节（{}），随口跟研友搭半句话",
            agent.status_badge
        )
    };

    if let Ok(Some(mut raw_bp)) = store.get_agent(&agent.id) {
        raw_bp.last_proactive_at = now_ms;
        raw_bp.pending_stimulus = 0.0;
        if decision == psyche::ProactiveDecision::SendDirectMessage {
            raw_bp.affect.unanswered_streak = raw_bp.affect.unanswered_streak.saturating_add(1);
        }
        let _ = store.save_agent(&raw_bp);
    }

    let (fam, turns) = conv
        .as_ref()
        .map(|c| (c.familiarity, c.turn_count))
        .unwrap_or((0.35, 6));

    if decision == psyche::ProactiveDecision::PostMoment {
        let moment_text = generate_proactive_short_copy(
            settings,
            workspace_root,
            &agent,
            fam,
            turns,
            &trigger_context,
            true,
        );
        let post = MomentPost {
            id: format!("moment-{}-{}", agent.id, now_ms),
            agent_id: agent.id.clone(),
            content: moment_text,
            link_card: feed_card,
            liked_by_user: false,
            liked_agent_ids: Vec::new(),
            comments: Vec::new(),
            created_at: now_ms,
        };
        store.save_moment(&post)?;
        return Ok(None);
    }

    let Some(conv) = conv else {
        return Ok(None);
    };

    let mut bubbles = Vec::new();
    if let Some(card) = feed_card {
        bubbles.push(PlannedBubble {
            sender_id: agent.id.clone(),
            msg_type: PeerMessageType::LinkCard,
            content: card.title.clone(),
            link_card: Some(card),
            read_delay_ms: 200,
            typing_ms: 560,
            ..Default::default()
        });
    }

    let dm_copy = generate_proactive_short_copy(
        settings,
        workspace_root,
        &agent,
        fam,
        turns,
        &trigger_context,
        false,
    );
    for (idx, raw_line) in dm_copy
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(2)
        .enumerate()
    {
        let line = prosody::refine_bubble_with_voice(
            raw_line,
            true,
            agent.voice.punctuation_drive,
            agent.voice.particle_density,
            agent.voice.colloquialism,
        );
        if line.is_empty() {
            continue;
        }
        bubbles.push(PlannedBubble {
            sender_id: agent.id.clone(),
            msg_type: PeerMessageType::Text,
            content: line,
            read_delay_ms: if idx == 0 && bubbles.is_empty() {
                260
            } else {
                0
            },
            typing_ms: 780 + (idx as u64) * 300,
            ..Default::default()
        });
    }

    Ok(Some((conv.id, bubbles)))
}

fn generate_proactive_short_copy(
    settings: &SettingsService,
    workspace_root: Option<&Path>,
    agent: &PeerAgent,
    familiarity: f32,
    turn_count: u32,
    trigger_context: &str,
    for_moments: bool,
) -> String {
    if let Some(provider) = resolve_agent_provider(settings, agent) {
        let svc = build_ai_service(
            settings,
            provider,
            workspace_root,
            Arc::new(AtomicBool::new(false)),
        );
        let (voice_spec, _, _, temp) =
            prosody::compile_voiceprint_spec_for_stage(agent, familiarity, turn_count);
        let task = if for_moments {
            "发一条自己的日常学习或生活动态（10~28字，平实自然）"
        } else {
            "给对方发一两行简短自然的消息（每行4~14字，不打句号，符合当前熟悉程度）"
        };
        let req = AiCompletionRequest {
            messages: vec![
                AiMessage::new("system", &voice_spec),
                AiMessage::new(
                    "user",
                    &format!("（背景由头：{trigger_context}。现在{task}）"),
                ),
            ],
            temperature: Some(temp),
            max_tokens: Some(1024),
            stream: Some(false),
            tools: Vec::new(),
            tool_choice: None,
        };
        if let Ok(resp) = svc.complete_once(&req) {
            let stripped = prosody::strip_thinking_blocks(&resp.content);
            let cleaned = prosody::refine_bubble_with_voice(
                &stripped,
                true,
                agent.voice.punctuation_drive,
                agent.voice.particle_density,
                agent.voice.colloquialism,
            );
            if !cleaned.is_empty() && !prosody::contains_ai_slop(&cleaned, true) {
                return cleaned;
            }
        }
    }
    if for_moments {
        "刚把手头这节过完 歇五分钟".into()
    } else {
        "刚看完一小节\n你今天看哪块了".into()
    }
}

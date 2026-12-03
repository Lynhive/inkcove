//! 角色工具箱与富媒体卡片解析引擎：
//! 支持联网搜索（Provider 内置搜索 + 系统代理 Bing RSS 双栈）、网页正文读取、
//! 墨池工作区文档检索/阅读与跳转卡片生成、日程同步卡片、以及长期记忆主动沉淀工具。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::ai::models::{AiProvider, AiToolCall, AiToolDefinition};
use crate::metadata_index::MetadataIndexService;
use crate::settings::SettingsService;
use crate::shell::{self, HttpRequestOptions};

use super::models::*;
use super::sensors;
use super::store::PeerStore;

/// 单轮工具调用过程中收集到的富媒体卡片、沉淀记忆与结构化调查摘要。
#[derive(Debug, Clone, Default)]
pub struct ToolTurnArtifacts {
    pub findings: Vec<String>,
    pub link_cards: Vec<LinkCardMeta>,
    pub file_cards: Vec<WorkspaceFileCardMeta>,
    pub schedule_cards: Vec<ScheduleCardMeta>,
    pub web_stickers: Vec<StickerItem>,
    pub sedimented_notices: Vec<String>,
    pub captured_schedule_title: Option<String>,
    pub kb_snippets: Vec<sensors::KnowledgeSnippet>,
}

/// 校验某个工作区文件绝对路径是否在当前对话实例的读取白名单内：
/// 1. TA 自己的平行知识库（`peer_library_path`）始终允许读取；
/// 2. 用户的知识库必须开启 `mount_workspace_kb`，且若指定了 `kb_paths` 白名单，则必须位于被授权的库目录内。
pub fn is_path_allowed_for_peer(
    abs_path: &Path,
    agent: &PeerAgent,
    conversation: &PeerConversation,
) -> bool {
    let norm = |p: &Path| crate::paths::forward_slash_path(p).to_lowercase();
    let target = norm(abs_path);

    if let Some(study) = conversation
        .study_state
        .as_ref()
        .filter(|s| s.enabled && !s.peer_library_path.trim().is_empty())
    {
        let own_lib = norm(Path::new(&study.peer_library_path));
        if !own_lib.is_empty() && target.starts_with(&own_lib) {
            return true;
        }
    }

    if !agent.mounts.mount_workspace_kb {
        return false;
    }
    if agent.mounts.kb_paths.is_empty() {
        return true;
    }
    agent.mounts.kb_paths.iter().any(|allowed| {
        let p = norm(Path::new(allowed));
        !p.is_empty() && target.starts_with(&p)
    })
}

pub fn build_peer_tool_definitions(
    mounts: &PeerMountConfig,
    has_parallel_library: bool,
) -> Vec<AiToolDefinition> {
    let mut defs = Vec::new();

    if has_parallel_library {
        defs.push(AiToolDefinition::function(
            "write_my_study_note",
            "在你自己拥有的左侧平行墨池知识库中新建或原地重写更新一篇硬核学习复盘笔记/错题精析卡（严禁用于修改用户的库），并在聊天框发出跳转卡片。",
            json!({
                "type": "object",
                "properties": {
                    "folder": {
                        "type": "string",
                        "enum": ["01-数据结构", "02-计算机组成原理", "03-操作系统", "04-计算机网络", "05-错题与避坑本"],
                        "description": "归属分目录"
                    },
                    "noteTitle": { "type": "string", "description": "笔记标题（不含扩展名；若重写某章笔记请保留章节号前缀如 DS-03，系统会自动定位并原地覆盖更新既有章节笔记，避免产生重复文件）" },
                    "markdownBody": { "type": "string", "description": "用于生成 Markdown 正文的核心考点、易混前提、公式验算要求或修订重点" }
                },
                "required": ["folder", "noteTitle", "markdownBody"]
            }),
        ));
    }

    if mounts.web_radar_enabled {
        defs.push(AiToolDefinition::function(
            "scan_ai_hotspots",
            "采集 Hacker News、近 10 天新建的 GitHub 仓库、Hugging Face 论文、已配置的 RSS 订阅源和科技新闻搜索结果；可将第一条候选的链接作为卡片发到聊天框。",
            json!({
                "type": "object",
                "properties": {
                    "topicFocus": { "type": "string", "description": "可选细分过滤词（如 mcp / deepseek / claude / paper，留空则扫全栈四域）" },
                    "shareTopCard": { "type": "boolean", "description": "是否将第一条候选的链接作为卡片发到聊天框（默认 true）" }
                }
            }),
        ));
    }

    if mounts.enable_web_search {
        defs.push(AiToolDefinition::function(
            "web_search",
            "联网搜索最新外部资讯、考纲政策、技术文章、论文动态或事实数据；可选将最有价值的链接作为链接卡片发到聊天框。",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "搜索关键词" },
                    "shareTopCard": { "type": "boolean", "description": "是否把最匹配的一条结果作为链接卡片展示在聊天框" }
                },
                "required": ["query"]
            }),
        ));
        defs.push(AiToolDefinition::function(
            "fetch_webpage",
            "读取指定公开网页 URL 的标题、摘要与核心正文片段，并在聊天框生成可点击的链接卡片。",
            json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "以 http:// 或 https:// 开头的网页地址" },
                    "shareCard": { "type": "boolean", "description": "是否在聊天框附带该网页卡片" }
                },
                "required": ["url"]
            }),
        ));
        defs.push(AiToolDefinition::function(
            "search_web_sticker",
            "按情绪或梗词实时联网搜索一张真实搞笑表情包图片并发到聊天框（如：吗喽头秃、猫猫叹气、熊猫头裂开）。",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "表情包搜索词（如：猫猫头大、吗喽敲键盘）" }
                },
                "required": ["query"]
            }),
        ));
    }

    if mounts.mount_workspace_kb || has_parallel_library {
        defs.push(AiToolDefinition::function(
            "search_mochi_files",
            "在已获授权的知识库（及你自己的平行库）中按关键词检索笔记或文档。",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "检索关键词或文件名" }
                },
                "required": ["query"]
            }),
        ));
        defs.push(AiToolDefinition::function(
            "read_mochi_file",
            "读取已获授权范围内某篇文档的正文片段，并可在聊天框发出『文件跳转卡片』。",
            json!({
                "type": "object",
                "properties": {
                    "pathOrTitle": { "type": "string", "description": "相对路径或文档标题" },
                    "shareCard": { "type": "boolean", "description": "是否在聊天框渲染文件跳转卡片（默认 true）" }
                },
                "required": ["pathOrTitle"]
            }),
        ));
    }

    if mounts.mount_agenda {
        defs.push(AiToolDefinition::function(
            "sync_schedule",
            "查询用户今日墨池日程待办，或帮用户把提到的计划/任务写入墨池日程并生成日程跳转卡片。",
            json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list_today", "add_item"] },
                    "taskExpression": { "type": "string", "description": "当 action=add_item 时的自然语言日程（如：明天下午三点刷完线代真题）" }
                },
                "required": ["action"]
            }),
        ));
    }

    defs.push(AiToolDefinition::function(
        "sediment_memory",
        "当用户在对话中透露新的阶段进展（相对初始锁定条件的变化）、长期事实偏好、重要约定或专属暗语时，将其沉淀进长期记忆库。",
        json!({
            "type": "object",
            "properties": {
                "category": { "type": "string", "enum": ["progress", "fact", "episode", "followup", "lexicon"] },
                "summary": { "type": "string", "description": "简明扼要的记忆条目（8~36字）" },
                "followupHours": { "type": "integer", "description": "若为 followup，多少小时后主动回访（默认 24）" },
                "lexiconTerm": { "type": "string", "description": "若为 lexicon，记录专属词汇名" }
            },
            "required": ["category", "summary"]
        }),
    ));

    defs
}

#[allow(clippy::too_many_arguments)]
pub fn execute_peer_tool_call(
    call: &AiToolCall,
    settings: &SettingsService,
    provider: &AiProvider,
    store: &PeerStore,
    conversation: &PeerConversation,
    agent: &PeerAgent,
    workspace_root: Option<&Path>,
    index: Option<&Arc<MetadataIndexService>>,
    now_ms: i64,
    artifacts: &mut ToolTurnArtifacts,
) -> String {
    let conversation_id = conversation.id.as_str();
    let args: Value = serde_json::from_str(&call.function.arguments).unwrap_or_else(|_| json!({}));
    match call.function.name.as_str() {
        "write_my_study_note" => {
            let Some(study) = conversation
                .study_state
                .as_ref()
                .filter(|s| s.enabled && !s.peer_library_path.trim().is_empty())
            else {
                return json!({ "error": "当前实例未绑定平行知识库" }).to_string();
            };
            let folder = args
                .get("folder")
                .and_then(Value::as_str)
                .unwrap_or("05-错题与避坑本")
                .trim();
            let safe_folder = match folder {
                "01-数据结构" | "02-计算机组成原理" | "03-操作系统" | "04-计算机网络" => {
                    folder
                }
                _ => "05-错题与避坑本",
            };
            let raw_title = args
                .get("noteTitle")
                .and_then(Value::as_str)
                .unwrap_or("错题随记")
                .trim();
            let safe_title: String = raw_title
                .chars()
                .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
                .take(48)
                .collect();
            let clean_title = if safe_title.trim().is_empty() {
                format!("错题笔记-{}", now_ms % 10000)
            } else {
                safe_title.trim().to_owned()
            };
            let body = args
                .get("markdownBody")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if body.is_empty() {
                return json!({ "error": "markdownBody 不能为空" }).to_string();
            }

            let lib_dir = PathBuf::from(&study.peer_library_path);
            let target_dir = lib_dir.join(safe_folder);
            if fs::create_dir_all(&target_dir).is_err() {
                return json!({ "error": "无法创建笔记子目录" }).to_string();
            }

            let (file_path, resolved_title) =
                resolve_or_reuse_chapter_note_path(&target_dir, safe_folder, &clean_title);
            let existing_md = fs::read_to_string(&file_path).ok();
            let full_md = super::curriculum::synthesize_interactive_study_note(
                settings,
                workspace_root,
                agent,
                study,
                safe_folder,
                &resolved_title,
                body,
                existing_md.as_deref(),
            );
            if fs::write(&file_path, &full_md).is_err() {
                return json!({ "error": "写入平行知识库笔记失败" }).to_string();
            }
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
                let _ = store.save_conversation_study_state(conversation_id, updated_study);
            }
            let card = WorkspaceFileCardMeta {
                title: resolved_title.clone(),
                rel_path: rel_path.clone(),
                abs_path: file_path.to_string_lossy().to_string(),
                file_kind: format!("{} · 硬核复盘笔记", study.peer_library_name),
                excerpt: crate::text_util::truncate_chars(
                    full_md
                        .lines()
                        .find(|l| {
                            let t = l.trim();
                            !t.is_empty()
                                && !t.starts_with('#')
                                && !t.starts_with('>')
                                && !t.starts_with('|')
                        })
                        .unwrap_or("点击打开查看完整硬核推导、对比表与真题避坑"),
                    90,
                )
                .to_owned(),
            };
            push_unique_file_card(&mut artifacts.file_cards, card);
            artifacts.findings.push(format!(
                "已将硬核复盘笔记《{resolved_title}》写入自己的平行知识库 {rel_path}"
            ));
            json!({ "ok": true, "relPath": rel_path, "title": resolved_title }).to_string()
        }
        "scan_ai_hotspots" => {
            let focus = args
                .get("topicFocus")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let share_card = args
                .get("shareTopCard")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let mut items = super::radar::collect_live_ai_hotspot_candidates(&agent.mounts, 0);
            if !focus.is_empty() {
                let filtered: Vec<_> = items
                    .iter()
                    .filter(|c| {
                        c.title.to_lowercase().contains(&focus)
                            || c.snippet.to_lowercase().contains(&focus)
                            || c.url.to_lowercase().contains(&focus)
                    })
                    .cloned()
                    .collect();
                if !filtered.is_empty() {
                    items = filtered;
                } else if let Ok(web_cards) = perform_live_web_search(provider, &focus, 3) {
                    items = web_cards
                        .into_iter()
                        .map(|c| super::radar::RadarCandidate {
                            channel: "LiveSearch".into(),
                            title: c.title,
                            url: c.url,
                            source_badge: c.source_name,
                            heat_score: 75.0,
                            snippet: c.summary,
                        })
                        .collect();
                }
            }
            let top: Vec<_> = items.into_iter().take(6).collect();
            if share_card {
                if let Some(first) = top.first() {
                    push_unique_link_card(
                        &mut artifacts.link_cards,
                        LinkCardMeta {
                            title: first.title.clone(),
                            url: first.url.clone(),
                            source_name: first.source_badge.clone(),
                            summary: crate::text_util::truncate_chars(&first.snippet, 90)
                                .to_owned(),
                        },
                    );
                }
            }
            artifacts
                .findings
                .push(format!("全网 AI 雷达实时扫描命中 {} 条高热候选", top.len()));
            json!({ "hotspots": top }).to_string()
        }
        "web_search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let share_card = args
                .get("shareTopCard")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if query.is_empty() {
                return json!({"error": "query 不能为空"}).to_string();
            }
            match perform_live_web_search(provider, query, 4) {
                Ok(cards) => {
                    if share_card {
                        if let Some(first) = cards.first() {
                            push_unique_link_card(&mut artifacts.link_cards, first.clone());
                        }
                    }
                    let brief = cards
                        .iter()
                        .map(|c| format!("《{}》({})：{}", c.title, c.source_name, c.summary))
                        .collect::<Vec<_>>()
                        .join(" | ");
                    artifacts
                        .findings
                        .push(format!("联网搜索「{query}」结果：{brief}"));
                    json!({ "query": query, "results": cards }).to_string()
                }
                Err(err) => json!({ "error": err }).to_string(),
            }
        }
        "fetch_webpage" => {
            let url = args.get("url").and_then(Value::as_str).unwrap_or("").trim();
            let share_card = args
                .get("shareCard")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            match fetch_public_url_preview(url) {
                Ok((card, body_excerpt)) => {
                    if share_card {
                        push_unique_link_card(&mut artifacts.link_cards, card.clone());
                    }
                    artifacts.findings.push(format!(
                        "读取网页《{}》：{}",
                        card.title,
                        crate::text_util::truncate_chars(&body_excerpt, 240)
                    ));
                    json!({
                        "title": card.title,
                        "url": card.url,
                        "summary": card.summary,
                        "excerpt": body_excerpt
                    })
                    .to_string()
                }
                Err(err) => json!({ "error": err }).to_string(),
            }
        }
        "search_web_sticker" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if query.is_empty() {
                return json!({ "error": "query 不能为空" }).to_string();
            }
            match super::web_sticker::search_and_cache_web_stickers(store, query, 1, now_ms) {
                Ok(items) => {
                    if let Some(first) = items.into_iter().next() {
                        let title = first.title.clone();
                        artifacts.web_stickers.push(first);
                        artifacts
                            .findings
                            .push(format!("已联网搜到并准备发出表情包「{title}」"));
                        return json!({ "ok": true, "sticker": title }).to_string();
                    }
                    json!({ "error": "未搜到合适表情包" }).to_string()
                }
                Err(e) => json!({ "error": e.to_string() }).to_string(),
            }
        }
        "search_mochi_files" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let docs: Vec<WorkspaceFileCardMeta> =
                list_workspace_doc_cards(workspace_root, index, query, 12)
                    .into_iter()
                    .filter(|d| {
                        is_path_allowed_for_peer(Path::new(&d.abs_path), agent, conversation)
                    })
                    .take(5)
                    .collect();
            if !docs.is_empty() {
                artifacts.findings.push(format!(
                    "已授权范围内匹配文档：{}",
                    docs.iter()
                        .map(|d| format!("{} ({})", d.title, d.rel_path))
                        .collect::<Vec<_>>()
                        .join("、")
                ));
            }
            json!({ "files": docs }).to_string()
        }
        "read_mochi_file" => {
            let target = args
                .get("pathOrTitle")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let share_card = args
                .get("shareCard")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            match resolve_and_read_workspace_file(workspace_root, target) {
                Some((card, full_excerpt))
                    if is_path_allowed_for_peer(Path::new(&card.abs_path), agent, conversation) =>
                {
                    if share_card {
                        push_unique_file_card(&mut artifacts.file_cards, card.clone());
                    }
                    artifacts.kb_snippets.push(sensors::KnowledgeSnippet {
                        title: card.title.clone(),
                        rel_path: card.rel_path.clone(),
                        abs_path: card.abs_path.clone(),
                        line: 1,
                        excerpt: card.excerpt.clone(),
                    });
                    artifacts.findings.push(format!(
                        "翻阅已授权文档《{}》：{}",
                        card.title,
                        crate::text_util::truncate_chars(&full_excerpt, 260)
                    ));
                    json!({
                        "title": card.title,
                        "relPath": card.rel_path,
                        "fileKind": card.file_kind,
                        "contentExcerpt": full_excerpt
                    })
                    .to_string()
                }
                Some(_) => json!({ "error": "该文档不在用户授权读取的知识库范围内" }).to_string(),
                None => json!({ "error": "未在已授权范围内找到该文档" }).to_string(),
            }
        }
        "sync_schedule" => {
            let action = args
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("list_today");
            if action == "add_item" {
                let expr = args
                    .get("taskExpression")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if let Ok(Some(title)) =
                    sensors::capture_implicit_schedule(workspace_root, expr, &agent.name)
                {
                    artifacts.captured_schedule_title = Some(title.clone());
                    artifacts.schedule_cards.push(ScheduleCardMeta {
                        title: title.clone(),
                        date_hint: expr.to_owned(),
                        note: format!("已同步至墨池日程 · 由 {} 记录", agent.name),
                    });
                    artifacts
                        .findings
                        .push(format!("已将「{title}」写入墨池日程"));
                    return json!({ "ok": true, "addedTitle": title }).to_string();
                }
                json!({ "ok": false, "error": "未能解析日程或当前未打开墨池工作区" }).to_string()
            } else {
                let brief = sensors::collect_agenda_brief(workspace_root);
                json!({
                    "activeSlot": brief.active_slot,
                    "nextSlot": brief.next_slot,
                    "openTasks": brief.open_tasks,
                    "overdue": brief.overdue_or_unconfirmed
                })
                .to_string()
            }
        }
        "sediment_memory" => {
            let cat_raw = args
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or("episode");
            let summary = args
                .get("summary")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if summary.is_empty() {
                return json!({ "error": "summary 不能为空" }).to_string();
            }
            if cat_raw == "lexicon" {
                let term = args
                    .get("lexiconTerm")
                    .and_then(Value::as_str)
                    .unwrap_or(summary)
                    .trim();
                let _ = store.upsert_lexicon(&agent.id, term, summary);
                artifacts
                    .sedimented_notices
                    .push(format!("专属暗语「{term}」"));
                return json!({ "ok": true, "saved": "lexicon" }).to_string();
            }
            if cat_raw == "followup" {
                let hours = args
                    .get("followupHours")
                    .and_then(Value::as_i64)
                    .unwrap_or(24)
                    .clamp(1, 336);
                let _ = store.add_open_loop(&OpenLoopHook {
                    id: format!("loop-{}-{}", agent.id, now_ms),
                    agent_id: agent.id.clone(),
                    conversation_id: conversation_id.to_owned(),
                    topic_desc: summary.to_owned(),
                    check_after_ts: now_ms + hours * 3_600_000,
                    expire_ts: now_ms + (hours + 96) * 3_600_000,
                    resolved: false,
                });
            }
            let category = match cat_raw {
                "progress" => MemoryCategory::Progress,
                "fact" => MemoryCategory::Fact,
                "followup" => MemoryCategory::FollowUp,
                _ => MemoryCategory::Episode,
            };
            let _ = store.upsert_sedimented_memory(&EpisodicMemory {
                id: format!(
                    "mem-{}-{}-{}",
                    agent.id,
                    now_ms,
                    artifacts.sedimented_notices.len()
                ),
                agent_id: agent.id.clone(),
                conversation_id: conversation_id.to_owned(),
                category,
                summary: summary.to_owned(),
                emotional_salience: if category == MemoryCategory::Progress {
                    0.88
                } else {
                    0.75
                },
                compression_level: 0,
                occurred_at: now_ms,
                last_recalled_at: now_ms,
            });
            artifacts.sedimented_notices.push(summary.to_owned());
            json!({ "ok": true, "category": cat_raw, "summary": summary }).to_string()
        }
        _ => json!({ "error": "未知工具" }).to_string(),
    }
}

/// 重写带 408 章节编号的笔记时，优先复用同目录下编号相同的 Markdown 文件。
pub(super) fn resolve_or_reuse_chapter_note_path(
    target_dir: &Path,
    safe_folder: &str,
    clean_title: &str,
) -> (PathBuf, String) {
    let direct = target_dir.join(format!("{clean_title}.md"));
    if direct.is_file() {
        return (direct, clean_title.to_owned());
    }
    if safe_folder != "05-错题与避坑本" {
        let upper = clean_title.to_uppercase();
        if let Some(node) = super::curriculum::SYLLABUS_408
            .iter()
            .find(|n| n.folder == safe_folder && upper.starts_with(n.code))
        {
            if let Ok(entries) = fs::read_dir(target_dir) {
                let mut matched: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
                            && p.file_stem()
                                .map(|s| s.to_string_lossy().to_uppercase().starts_with(node.code))
                                .unwrap_or(false)
                    })
                    .collect();
                matched.sort();
                if let Some(existing_path) = matched.into_iter().next() {
                    let stem = existing_path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| clean_title.to_owned());
                    return (existing_path, stem);
                }
            }
        }
    }
    (direct, clean_title.to_owned())
}

/// 双栈实时联网搜索：优先尝试服务商原生 `web_search`，不支持时自动切换至系统代理感知的公开搜索 RSS 流。
pub fn perform_live_web_search(
    provider: &AiProvider,
    query: &str,
    max_results: usize,
) -> Result<Vec<LinkCardMeta>, String> {
    if !provider.is_cli_backend() && !provider.base_url.trim().is_empty() {
        if let Ok(val) = crate::ai::web_search::search(provider, query) {
            let answer_summary = crate::text_util::truncate_chars(
                val["answer"]
                    .as_str()
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or(""),
                90,
            )
            .to_owned();
            if let Some(sources) = val["sources"].as_array() {
                let mut cards = Vec::new();
                for src in sources.iter().take(max_results) {
                    if let Some(url) = src["url"].as_str() {
                        let title = src["title"].as_str().unwrap_or(url).to_owned();
                        cards.push(LinkCardMeta {
                            title,
                            source_name: host_badge(url),
                            url: url.to_owned(),
                            summary: answer_summary.clone(),
                        });
                    }
                }
                if !cards.is_empty() {
                    return Ok(cards);
                }
            }
        }
    }

    let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    for endpoint in [
        format!("https://www.bing.com/search?format=rss&q={encoded}"),
        format!("https://cn.bing.com/search?format=rss&q={encoded}"),
    ] {
        let resp = shell::http_request(&HttpRequestOptions {
            url: endpoint,
            method: Some("GET".into()),
            headers: vec![(
                "Accept".into(),
                "application/rss+xml, application/xml;q=0.9, text/xml;q=0.8".into(),
            )],
            body: None,
            timeout_ms: Some(12_000),
            use_system_proxy: true,
        });
        if resp.error.is_none() {
            if let Some(body) = resp.body.as_deref() {
                let cards = parse_rss_search_cards(body, max_results);
                if !cards.is_empty() {
                    return Ok(cards);
                }
            }
        }
    }

    Err("当前网络未能获取到搜索结果".into())
}

fn parse_rss_search_cards(xml: &str, max_results: usize) -> Vec<LinkCardMeta> {
    let mut rest = xml;
    let mut out = Vec::new();
    while out.len() < max_results {
        let Some(start) = rest.find("<item") else {
            break;
        };
        rest = &rest[start..];
        let Some(open_end) = rest.find('>') else {
            break;
        };
        let Some(close_pos) = rest[open_end + 1..].find("</item>") else {
            break;
        };
        let item = &rest[open_end + 1..open_end + 1 + close_pos];
        let title = strip_html_tags(&extract_xml_tag(item, "title"));
        let link = strip_html_tags(&extract_xml_tag(item, "link"));
        let desc = strip_html_tags(&extract_xml_tag(item, "description"));
        if (link.starts_with("https://") || link.starts_with("http://")) && !title.is_empty() {
            out.push(LinkCardMeta {
                title: crate::text_util::truncate_chars(&title, 72).to_owned(),
                source_name: host_badge(&link),
                url: link,
                summary: crate::text_util::truncate_chars(&desc, 110).to_owned(),
            });
        }
        rest = &rest[open_end + 1 + close_pos + 7..];
    }
    out
}

pub fn fetch_public_url_preview(raw_url: &str) -> Result<(LinkCardMeta, String), String> {
    let parsed = url::Url::parse(raw_url.trim()).map_err(|_| "无效的 URL 格式".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") || !is_safe_public_host(&parsed) {
        return Err("仅支持公开的 HTTP/HTTPS 网页地址".into());
    }
    let clean_url = parsed.to_string();
    let fallback_card = LinkCardMeta {
        title: parsed
            .path_segments()
            .and_then(|s| s.filter(|p| !p.is_empty()).next_back())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| host_badge(&clean_url)),
        source_name: host_badge(&clean_url),
        url: clean_url.clone(),
        summary: crate::text_util::truncate_chars(&clean_url, 90).to_owned(),
    };

    let resp = shell::http_request(&HttpRequestOptions {
        url: clean_url.clone(),
        method: Some("GET".into()),
        headers: vec![("Accept".into(), "text/html,application/xhtml+xml".into())],
        body: None,
        timeout_ms: Some(8_000),
        use_system_proxy: false,
    });
    let Some(body) = resp.body else {
        return Ok((fallback_card.clone(), fallback_card.summary));
    };

    let title = extract_case_insensitive_tag(&body, "title")
        .map(|t| strip_html_tags(&t))
        .filter(|t| !t.is_empty())
        .unwrap_or(fallback_card.title);
    let plain = strip_script_and_html(&body);
    let summary: String = crate::text_util::truncate_chars(&plain, 100).to_owned();
    let excerpt: String = crate::text_util::truncate_chars(&plain, 1800).to_owned();
    let card = LinkCardMeta {
        title: crate::text_util::truncate_chars(&title, 72).to_owned(),
        source_name: host_badge(&clean_url),
        url: clean_url,
        summary: if summary.is_empty() {
            "点击在浏览器中打开原网页".into()
        } else {
            summary
        },
    };
    Ok((card, excerpt))
}

/// 从用户或角色发送的文本中检测首个 `http(s)://` 链接并构建链接卡片。
pub fn detect_first_url_card(text: &str, fetch_remote_title: bool) -> Option<LinkCardMeta> {
    for token in text.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | '，' | '。' | '！'
            )
        });
        if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
            if let Ok(parsed) = url::Url::parse(trimmed) {
                if is_safe_public_host(&parsed) {
                    if fetch_remote_title {
                        if let Ok((card, _)) = fetch_public_url_preview(trimmed) {
                            return Some(card);
                        }
                    }
                    return Some(LinkCardMeta {
                        title: parsed.host_str().unwrap_or("网页链接").to_owned(),
                        source_name: host_badge(trimmed),
                        url: trimmed.to_owned(),
                        summary: crate::text_util::truncate_chars(trimmed, 90).to_owned(),
                    });
                }
            }
        }
    }
    None
}

/// 解析文本中的 `[[文档名]]` 双链引用，自动匹配当前墨池工作区文件并生成跳转卡片。
pub fn detect_wikilink_file_card(
    workspace_root: Option<&Path>,
    text: &str,
) -> Option<WorkspaceFileCardMeta> {
    let start = text.find("[[")?;
    let rest = &text[start + 2..];
    let end = rest.find("]]")?;
    let inner = rest[..end].split('|').next()?.split('#').next()?.trim();
    if inner.is_empty() {
        return None;
    }
    resolve_and_read_workspace_file(workspace_root, inner).map(|(card, _)| card)
}

/// 列出工作区中的墨池文档卡片（用于聊天工具栏一键选择发送墨池文档卡片，或 AI 搜索文件）。
pub fn list_workspace_doc_cards(
    workspace_root: Option<&Path>,
    index: Option<&Arc<MetadataIndexService>>,
    query: &str,
    limit: usize,
) -> Vec<WorkspaceFileCardMeta> {
    let Some(root) = workspace_root else {
        return Vec::new();
    };
    let q = query.trim().to_lowercase();
    let mut out = Vec::new();

    if !q.is_empty() {
        for hit in sensors::search_mounted_knowledge(Some(root), index, &[], query, limit) {
            let kind = classify_file_kind(Path::new(&hit.abs_path)).into();
            out.push(WorkspaceFileCardMeta {
                title: hit.title,
                rel_path: hit.rel_path,
                abs_path: hit.abs_path,
                file_kind: kind,
                excerpt: hit.excerpt,
            });
        }
    }

    let mut candidates = Vec::new();
    collect_workspace_files_bounded(root, root, 0, &mut candidates, 180);
    for path in candidates {
        if out.len() >= limit {
            break;
        }
        let abs_str = path.to_string_lossy().to_string();
        if out.iter().any(|c| c.abs_path == abs_str) {
            continue;
        }
        let rel = crate::paths::forward_slash_path(path.strip_prefix(root).unwrap_or(&path));
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| rel.clone());
        if !q.is_empty() && !title.to_lowercase().contains(&q) && !rel.to_lowercase().contains(&q) {
            continue;
        }
        let excerpt = read_short_file_excerpt(&path, 96);
        out.push(WorkspaceFileCardMeta {
            title,
            rel_path: rel,
            abs_path: abs_str,
            file_kind: classify_file_kind(&path).into(),
            excerpt,
        });
    }
    out
}

pub fn resolve_and_read_workspace_file(
    workspace_root: Option<&Path>,
    path_or_title: &str,
) -> Option<(WorkspaceFileCardMeta, String)> {
    let root = workspace_root?;
    let canon_root = root.canonicalize().ok()?;
    let target = path_or_title
        .trim()
        .trim_start_matches("[[")
        .trim_end_matches("]]")
        .trim();
    if target.is_empty() {
        return None;
    }

    let direct = root.join(target);
    let direct_md = root.join(format!("{target}.md"));
    let chosen: PathBuf = if direct.is_file() {
        direct
    } else if direct_md.is_file() {
        direct_md
    } else {
        let mut all = Vec::new();
        collect_workspace_files_bounded(root, root, 0, &mut all, 300);
        let lower = target.to_lowercase();
        all.into_iter().find(|p| {
            let stem = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let rel =
                crate::paths::forward_slash_path(p.strip_prefix(root).unwrap_or(p)).to_lowercase();
            stem == lower || rel == lower || stem.contains(&lower)
        })?
    };

    let canon_file = chosen.canonicalize().ok()?;
    if !canon_file.starts_with(&canon_root) {
        return None;
    }

    let rel_path = crate::paths::forward_slash_path(chosen.strip_prefix(root).unwrap_or(&chosen));
    let title = chosen
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| rel_path.clone());
    let full_excerpt = read_short_file_excerpt(&chosen, 2200);
    let short_excerpt = full_excerpt
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("---"))
        .take(2)
        .collect::<Vec<_>>()
        .join(" · ");
    let short_excerpt: String = crate::text_util::truncate_chars(&short_excerpt, 96).to_owned();
    let card = WorkspaceFileCardMeta {
        title,
        rel_path,
        abs_path: chosen.to_string_lossy().to_string(),
        file_kind: classify_file_kind(&chosen).into(),
        excerpt: if short_excerpt.is_empty() {
            "点击在墨池编辑器中打开查看完整内容".into()
        } else {
            short_excerpt
        },
    };
    Some((card, full_excerpt))
}

fn collect_workspace_files_bounded(
    _root: &Path,
    dir: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
    cap: usize,
) {
    if depth > 4 || out.len() >= cap {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= cap {
            break;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target") {
            continue;
        }
        if path.is_dir() {
            collect_workspace_files_bounded(_root, &path, depth + 1, out, cap);
        } else if is_supported_mochi_doc(&path) {
            out.push(path);
        }
    }
}

fn is_supported_mochi_doc(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|ext| {
            matches!(
                ext.as_str(),
                "md" | "markdown" | "txt" | "pdf" | "base" | "canvas" | "rs" | "py" | "ts" | "json"
            )
        })
}

fn classify_file_kind(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("pdf") => "PDF 文档",
        Some("base") => "多维数据视图",
        Some("canvas") => "无限画布",
        Some("rs" | "py" | "ts" | "js" | "json") => "代码文件",
        _ => "墨池笔记",
    }
}

fn read_short_file_excerpt(path: &Path, max_chars: usize) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "pdf") {
        return "PDF 文档 · 点击在墨池阅读器中打开".into();
    }
    fs::read_to_string(path)
        .map(|s| crate::text_util::truncate_chars(&s, max_chars).to_owned())
        .unwrap_or_default()
}

pub fn push_unique_link_card(vec: &mut Vec<LinkCardMeta>, card: LinkCardMeta) {
    if !card.url.is_empty() && !vec.iter().any(|c| c.url == card.url) {
        vec.push(card);
    }
}

pub fn push_unique_file_card(vec: &mut Vec<WorkspaceFileCardMeta>, card: WorkspaceFileCardMeta) {
    if !card.abs_path.is_empty() && !vec.iter().any(|c| c.abs_path == card.abs_path) {
        vec.push(card);
    }
}

fn host_badge(raw_url: &str) -> String {
    url::Url::parse(raw_url)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_owned())
        })
        .unwrap_or_else(|| "网页链接".into())
}

fn is_safe_public_host(parsed: &url::Url) -> bool {
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".local") {
        return false;
    }
    if let Ok(ip) = lower.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                !v4.is_private() && !v4.is_loopback() && !v4.is_link_local()
            }
            std::net::IpAddr::V6(v6) => !v6.is_loopback() && !v6.is_unspecified(),
        };
    }
    true
}

fn extract_xml_tag(block: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let Some(s) = block.find(&open) else {
        return String::new();
    };
    let rest = &block[s + open.len()..];
    let Some(e) = rest.find(&close) else {
        return String::new();
    };
    rest[..e]
        .trim()
        .trim_start_matches("<![CDATA[")
        .trim_end_matches("]]>")
        .trim()
        .to_owned()
}

fn extract_case_insensitive_tag(html: &str, tag: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let s = lower.find(&open)?;
    let gt = lower[s..].find('>')? + s + 1;
    let e = lower[gt..].find(&close)? + gt;
    Some(html[gt..e].to_owned())
}

fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn strip_script_and_html(html: &str) -> String {
    let mut cleaned = html.to_owned();
    for noisy in ["script", "style", "noscript", "svg"] {
        let lower = cleaned.to_ascii_lowercase();
        let open = format!("<{noisy}");
        let close = format!("</{noisy}>");
        if let (Some(s), Some(e)) = (lower.find(&open), lower.rfind(&close)) {
            if s < e {
                cleaned.replace_range(s..e + close.len(), " ");
            }
        }
    }
    strip_html_tags(&cleaned)
}

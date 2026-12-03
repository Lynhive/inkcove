//! 定时采集 AI 新闻，去重并将入选消息发到会话。
//! 1. 四路并发直连实时信源（Hacker News 高赞热榜、GitHub 飙升开源项目、HuggingFace/arXiv 高票论文、全网科技快讯 RSS）；
//! 2. 在 `peer_kv` 中保存最近 800 个去重键。标题转小写后保留 ASCII 字母数字及 U+4E00 至 U+9FFF 的字符，截取前 28 个，少于 6 个时只使用 URL 键。
//! 3. 模型为候选新闻评分。首次和手动扫描的门槛为 74 分，此后的定时扫描为 82 分。
//! 4. 将简短评论和原始来源的 `LinkCard` 发送到会话。

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use chrono::{Local, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ai::models::{AiCompletionRequest, AiMessage};
use crate::settings::SettingsService;

use super::models::*;
use super::pipeline::{build_peer_ai_service, resolve_agent_provider};
use super::prosody;
use super::sensors;
use super::store::PeerStore;

pub const DEFAULT_AI_RADAR_FEEDS: &[&str] = &[
    "https://openai.com/news/rss.xml",
    "https://huggingface.co/blog/feed.xml",
    "https://simonwillison.net/atom/everything/",
];

pub const DEFAULT_AI_RADAR_QUERIES: &[&str] = &[
    "OpenAI OR Claude OR Gemini OR DeepSeek OR Qwen 发布 新模型 开源",
    "AI Agent OR MCP OR Claude Code OR Cursor OR GitHub 爆款 开源",
    "arXiv LLM 推理 训练 架构 突破 OR 大模型 安全 越狱 漏洞 融资",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RadarCandidate {
    pub channel: String,
    pub title: String,
    pub url: String,
    pub source_badge: String,
    pub heat_score: f32,
    pub snippet: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RadarLedger {
    pub last_scan_at_ms: i64,
    pub scan_count: u64,
    pub seen_keys: Vec<String>,
    pub pushed_headlines: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RadarJudgeOutput {
    picked: Vec<RadarPickedItem>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RadarPickedItem {
    candidate_index: usize,
    score: i32,
    clean_title: String,
    card_summary: String,
    bubbles: Vec<String>,
}

fn ledger_kv_key(conv_id: &str) -> String {
    format!("radar_ledger:{conv_id}")
}

pub fn load_radar_ledger(store: &PeerStore, conv_id: &str) -> RadarLedger {
    store
        .get_kv_json::<RadarLedger>(&ledger_kv_key(conv_id))
        .unwrap_or_default()
}

pub fn save_radar_ledger(store: &PeerStore, conv_id: &str, ledger: &RadarLedger) -> Result<()> {
    store.set_kv_json(&ledger_kv_key(conv_id), ledger)
}

pub fn is_radar_scan_due(
    store: &PeerStore,
    conv: &PeerConversation,
    blueprint: &PeerAgent,
    now_ms: i64,
) -> bool {
    if conv.is_muted {
        return false;
    }
    let eff = conv.effective_agent(blueprint);
    if !eff.mounts.web_radar_enabled || eff.mounts.web_radar_interval_mins == 0 {
        return false;
    }
    let interval_ms = i64::from(eff.mounts.web_radar_interval_mins.max(1)) * 60_000;
    let ledger = load_radar_ledger(store, &conv.id);
    ledger.last_scan_at_ms == 0 || now_ms.saturating_sub(ledger.last_scan_at_ms) >= interval_ms
}

/// 采集已配置信源的新闻，去重后按评分筛选。
/// - 自动扫描按配置间隔触发。首次扫描的评分门槛为 74 分，此后为 82 分。没有入选项时返回 `Ok(None)`。
/// - 手动扫描从未读候选中选取最多两条，附上短评和来源链接。
pub fn run_periodic_radar_scan(
    store: &PeerStore,
    settings: &SettingsService,
    workspace_root: Option<&Path>,
    conv: &PeerConversation,
    blueprint: &PeerAgent,
    manual_force: bool,
    now_ms: i64,
) -> Result<Option<Vec<PlannedBubble>>> {
    let eff_agent = conv.effective_agent(blueprint);
    let mut ledger = load_radar_ledger(store, &conv.id);
    let is_first_bootstrap = ledger.scan_count == 0;

    let raw_candidates = collect_live_ai_hotspot_candidates(&eff_agent.mounts, ledger.scan_count);
    ledger.last_scan_at_ms = now_ms;
    ledger.scan_count = ledger.scan_count.saturating_add(1);

    let seen_set: HashSet<String> = ledger.seen_keys.iter().cloned().collect();
    let unseen: Vec<RadarCandidate> = raw_candidates
        .into_iter()
        .filter(|c| {
            let uk = canonical_url_key(&c.url);
            let tk = title_fingerprint(&c.title);
            !uk.is_empty() && !seen_set.contains(&uk) && (tk.is_empty() || !seen_set.contains(&tk))
        })
        .take(14)
        .collect();

    let hh_mm = Local::now().format("%H:%M").to_string();

    if unseen.is_empty() {
        save_radar_ledger(store, &conv.id, &ledger)?;
        update_agent_radar_badge(store, &blueprint.id, &format!("📡 {hh_mm} · 暂无新动态"));
        if manual_force && !is_first_bootstrap {
            return Ok(Some(vec![PlannedBubble {
                sender_id: blueprint.id.clone(),
                msg_type: PeerMessageType::Text,
                content: "刚把 HN、GitHub 和论文榜又犁了一遍 这几分钟没冒出够格的新硬货".into(),
                read_delay_ms: 180,
                typing_ms: 680,
                ..Default::default()
            }]));
        }
        return Ok(None);
    }

    // 先登记本批未读候选的去重键，再检查模型服务并提交审阅。
    for c in &unseen {
        record_seen_candidate(&mut ledger, c);
    }

    let Some(provider) = resolve_agent_provider(settings, &eff_agent) else {
        save_radar_ledger(store, &conv.id, &ledger)?;
        return Ok(None);
    };

    let svc = build_peer_ai_service(
        settings,
        provider,
        workspace_root,
        Arc::new(AtomicBool::new(false)),
        Duration::from_secs(90),
    );

    let candidate_lines: String = unseen
        .iter()
        .enumerate()
        .map(|(idx, c)| {
            format!(
                "[{}] 渠道:{} | 热度分:{:.0} | 来源:{} | 标题:{} | URL:{} | 摘要:{}",
                idx, c.channel, c.heat_score, c.source_badge, c.title, c.url, c.snippet
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let recent_pushed = if ledger.pushed_headlines.is_empty() {
        "（暂无已推记录）".to_owned()
    } else {
        ledger
            .pushed_headlines
            .iter()
            .rev()
            .take(12)
            .cloned()
            .collect::<Vec<_>>()
            .join("；")
    };

    let min_score_gate = if is_first_bootstrap || manual_force {
        74
    } else {
        82
    };

    let init_cond = conv.formatted_initial_conditions();
    let sys = format!(
        "你是全网 AI 情报雷达猎手「{}」（{}）。\n\
        【你的定制盯盘职责】\n\
        {}\n\
        {}\n\n\
        【近期已推送过的事件标题（若候选只是同一事件的媒体洗稿或二次复读，必须直接判 0 分丢弃！）】\n\
        {}\n\n\
        【高门槛严筛铁律（最低放行线：{} 分 / 满分 100）】\n\
        - 90~100 分：OpenAI / Anthropic / Google / DeepSeek / Qwen / Meta 等重磅模型或权重发布、SOTA 基准洗牌、GitHub 极速飙星硬核开源库、颠覆性架构论文、重大安全漏洞或巨额并购大瓜。\n\
        - 82~89 分：HN 高赞技术深扒、极有实用价值的 Agent / AI Coding / MCP 新工具、HF 高票前沿论文。\n\
        - 普通入门教程、营销盘点、简单套壳、缺乏实质数据的通稿和无关内容直接淘汰。其余候选按本轮最低分筛选。\n\
        - 宁缺毋滥：若本批候选全都低于 {} 分，请直接输出 `{{\"picked\":[]}}`！若达标，最多精选最硬的 1 条（仅当同时出现 2 个 >=90 分核弹级事件时才允许选 2 条）。\n\n\
        【「{}」聊天框锐评风格（严禁写本地文档、严禁播音腔）】\n\
        - 每个入选条目给出 2~3 句真人口语短气泡（`bubbles` 数组，每句 12~38 字，不打句号，严禁写“重磅快讯/大家好/为您带来”）：\n\
          * 第 1 句：直接甩核心事实与硬指标（谁发了啥 / 多少 Star 或跑分 / 解决了什么痛点）；\n\
          * 第 2~(3) 句：你的极客锐评与祛魅判断（到底硬核在哪、有什么水分或工程代价、值不值得试）。\n\
        - 只输出严格合法的 JSON（不要输出多余解释）：\n\
        {{\"picked\":[{{\"candidateIndex\":0,\"score\":88,\"cleanTitle\":\"精炼准确的原报道/项目标题\",\"cardSummary\":\"一句话硬核看点摘要（<=68字）\",\"bubbles\":[\"第一条短气泡\",\"第二条锐评短气泡\"]}}]}}",
        eff_agent.name,
        eff_agent.role_tag,
        eff_agent.persona_prompt,
        init_cond,
        recent_pushed,
        min_score_gate,
        min_score_gate,
        eff_agent.name,
    );

    let req = AiCompletionRequest {
        messages: vec![
            AiMessage::new("system", &sys),
            AiMessage::new(
                "user",
                &format!(
                    "以下是本轮刚抓取到的未读全网候选池，请严筛并输出 JSON：\n{candidate_lines}"
                ),
            ),
        ],
        temperature: Some(0.35),
        max_tokens: None,
        stream: Some(true),
        tools: Vec::new(),
        tool_choice: None,
    };

    let Ok(resp) = svc.stream_complete(&req, |_| {}) else {
        save_radar_ledger(store, &conv.id, &ledger)?;
        return Ok(None);
    };

    let cleaned = prosody::strip_thinking_for_markdown(&resp.content);
    let parsed = parse_judge_json(&cleaned).unwrap_or_default();

    let mut valid_picks: Vec<(RadarPickedItem, &RadarCandidate)> = parsed
        .picked
        .into_iter()
        .filter(|p| p.score >= min_score_gate)
        .filter_map(|p| unseen.get(p.candidate_index).map(|c| (p, c)))
        .take(2)
        .collect();

    if valid_picks.is_empty() {
        save_radar_ledger(store, &conv.id, &ledger)?;
        update_agent_radar_badge(
            store,
            &blueprint.id,
            &format!(
                "📡 {} · 已检查 {} 条，没有符合评分条件的动态",
                hh_mm,
                unseen.len()
            ),
        );
        if manual_force && !is_first_bootstrap {
            return Ok(Some(vec![PlannedBubble {
                sender_id: blueprint.id.clone(),
                msg_type: PeerMessageType::Text,
                content: format!(
                    "刚扫完 {} 条新动态 全是水文和常规小修小补 没达到重磅线我就先替你滤掉了",
                    unseen.len()
                ),
                read_delay_ms: 180,
                typing_ms: 760,
                ..Default::default()
            }]));
        }
        return Ok(None);
    }

    let mut out_bubbles = Vec::new();
    for (item_idx, (pick, cand)) in valid_picks.drain(..).enumerate() {
        let headline = if pick.clean_title.trim().is_empty() {
            cand.title.clone()
        } else {
            pick.clean_title.trim().to_owned()
        };
        ledger.pushed_headlines.push(headline.clone());
        if ledger.pushed_headlines.len() > 30 {
            let drain_n = ledger.pushed_headlines.len() - 30;
            ledger.pushed_headlines.drain(0..drain_n);
        }

        for (b_idx, raw_b) in pick.bubbles.iter().take(3).enumerate() {
            let refined = prosody::refine_bubble_with_voice(
                raw_b,
                true,
                eff_agent.voice.punctuation_drive,
                eff_agent.voice.particle_density,
                eff_agent.voice.colloquialism,
            );
            if refined.is_empty() {
                continue;
            }
            out_bubbles.push(PlannedBubble {
                sender_id: blueprint.id.clone(),
                msg_type: PeerMessageType::Text,
                content: refined,
                read_delay_ms: if item_idx == 0 && b_idx == 0 { 220 } else { 0 },
                typing_ms: 680 + (b_idx as u64) * 240,
                ..Default::default()
            });
        }

        let summary = if pick.card_summary.trim().is_empty() {
            crate::text_util::truncate_chars(&cand.snippet, 90).to_owned()
        } else {
            crate::text_util::truncate_chars(pick.card_summary.trim(), 90).to_owned()
        };
        out_bubbles.push(PlannedBubble {
            sender_id: blueprint.id.clone(),
            msg_type: PeerMessageType::LinkCard,
            content: headline.clone(),
            link_card: Some(LinkCardMeta {
                title: headline,
                url: cand.url.clone(),
                source_name: cand.source_badge.clone(),
                summary,
            }),
            read_delay_ms: 0,
            typing_ms: 340,
            ..Default::default()
        });
    }

    save_radar_ledger(store, &conv.id, &ledger)?;
    update_agent_radar_badge(store, &blueprint.id, &format!("🔥 {hh_mm} · 已发送新动态"));

    if out_bubbles.is_empty() {
        Ok(None)
    } else {
        Ok(Some(out_bubbles))
    }
}

/// 四通道并发实时采集全网 AI 热点候选（HN + GitHub 飙星库 + HF/arXiv 论文 + 实时搜索/官方源 RSS）。
pub fn collect_live_ai_hotspot_candidates(
    mounts: &PeerMountConfig,
    cycle_index: u64,
) -> Vec<RadarCandidate> {
    let feeds: Vec<String> = if mounts.feed_urls.is_empty() {
        DEFAULT_AI_RADAR_FEEDS
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    } else {
        mounts.feed_urls.clone()
    };
    let queries: Vec<String> = if mounts.web_radar_queries.is_empty() {
        DEFAULT_AI_RADAR_QUERIES
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
    } else {
        mounts.web_radar_queries.clone()
    };
    let chosen_query = queries[(cycle_index as usize) % queries.len()].clone();

    let (hn_items, gh_items, paper_feed_items, news_items) = std::thread::scope(|s| {
        let h1 = s.spawn(fetch_hackernews_ai_candidates);
        let h2 = s.spawn(fetch_github_surging_ai_repos);
        let h3 = s.spawn(move || {
            let mut v = fetch_hf_daily_papers();
            v.extend(fetch_curated_rss_feeds(&feeds));
            v
        });
        let h4 = s.spawn(move || fetch_bing_news_ai_rss(&chosen_query));

        (
            h1.join().unwrap_or_default(),
            h2.join().unwrap_or_default(),
            h3.join().unwrap_or_default(),
            h4.join().unwrap_or_default(),
        )
    });

    let mut merged = Vec::new();
    let mut seen_batch = HashSet::new();
    for item in hn_items
        .into_iter()
        .chain(gh_items)
        .chain(paper_feed_items)
        .chain(news_items)
    {
        let uk = canonical_url_key(&item.url);
        let tk = title_fingerprint(&item.title);
        if uk.is_empty() || item.title.trim().is_empty() {
            continue;
        }
        if !seen_batch.insert(uk) {
            continue;
        }
        if !tk.is_empty() && !seen_batch.insert(tk) {
            continue;
        }
        merged.push(item);
    }

    merged.sort_by(|a, b| {
        b.heat_score
            .partial_cmp(&a.heat_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    merged
}

/// 雷达专用无截断 HTTP GET（自动感知系统代理、支持 HTTPS NativeTLS 与最高 3 跳重定向，完整读取大体积 JSON API 报文）。
fn radar_http_get(url: &str, accept: &str) -> Option<String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .proxy(ureq::Proxy::try_from_env())
        .max_redirects(3)
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut resp = agent
        .get(url)
        .header("Accept", accept)
        .header("User-Agent", "Inkcove-AIRadar/1.5")
        .call()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.body_mut().read_to_string().ok()
}

fn fetch_hackernews_ai_candidates() -> Vec<RadarCandidate> {
    let mut out = Vec::new();
    let endpoints = [
        "https://hn.algolia.com/api/v1/search?tags=front_page&hitsPerPage=30&attributesToRetrieve=title,url,points,num_comments,objectID",
        "https://hn.algolia.com/api/v1/search_by_date?tags=story&numericFilters=points%3E40&hitsPerPage=30&attributesToRetrieve=title,url,points,num_comments,objectID",
    ];
    for ep in endpoints {
        let Some(body) = radar_http_get(ep, "application/json") else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<Value>(&body) else {
            continue;
        };
        let Some(hits) = json.get("hits").and_then(Value::as_array) else {
            continue;
        };
        for hit in hits {
            let title = hit
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if title.is_empty() {
                continue;
            }
            let points = hit.get("points").and_then(Value::as_i64).unwrap_or(0);
            let comments = hit.get("num_comments").and_then(Value::as_i64).unwrap_or(0);
            let obj_id = hit.get("objectID").and_then(Value::as_str).unwrap_or("");
            let raw_url = hit
                .get("url")
                .and_then(Value::as_str)
                .filter(|u| u.starts_with("http"))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("https://news.ycombinator.com/item?id={obj_id}"));

            if !is_ai_relevant_text(&format!("{title} {raw_url}")) {
                continue;
            }
            let heat = 62.0 + (points.min(500) as f32) * 0.07 + (comments.min(300) as f32) * 0.04;
            out.push(RadarCandidate {
                channel: "HN".into(),
                title: title.to_owned(),
                url: raw_url.clone(),
                source_badge: format!("HN 🔥{} · {}", points, short_host(&raw_url)),
                heat_score: heat,
                snippet: format!(
                    "Hacker News 实时热度 {points} 赞 / {comments} 条极客讨论（HN #{obj_id}）"
                ),
            });
        }
    }
    out
}

fn fetch_github_surging_ai_repos() -> Vec<RadarCandidate> {
    let since = (Utc::now() - chrono::Duration::days(10))
        .format("%Y-%m-%d")
        .to_string();
    let raw_q = format!(
        "created:>{since} (llm OR agent OR mcp OR claude OR deepseek OR qwen OR inference)"
    );
    let encoded_q: String = url::form_urlencoded::byte_serialize(raw_q.as_bytes()).collect();
    let url = format!(
        "https://api.github.com/search/repositories?q={encoded_q}&sort=stars&order=desc&per_page=10"
    );
    let Some(body) = radar_http_get(&url, "application/vnd.github+json") else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<Value>(&body) else {
        return Vec::new();
    };
    let Some(items) = json.get("items").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for repo in items {
        let stars = repo
            .get("stargazers_count")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if stars < 80 {
            continue;
        }
        let full_name = repo
            .get("full_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let html_url = repo
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let desc = repo
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("近期 GitHub 极速飙星开源项目")
            .trim();
        let lang = repo
            .get("language")
            .and_then(Value::as_str)
            .unwrap_or("Code");
        if full_name.is_empty() || !html_url.starts_with("https://") {
            continue;
        }
        let heat = 64.0 + (stars.min(4000) as f32) * 0.008;
        out.push(RadarCandidate {
            channel: "GitHub".into(),
            title: format!(
                "{} — {}",
                full_name,
                crate::text_util::truncate_chars(desc, 64)
            ),
            url: html_url.to_owned(),
            source_badge: format!("GitHub ⭐{stars} · {lang}"),
            heat_score: heat,
            snippet: format!(
                "近10天新建开源仓库已斩获 {} Stars（语言：{}）：{}",
                stars,
                lang,
                crate::text_util::truncate_chars(desc, 140)
            ),
        });
    }
    out
}

fn fetch_hf_daily_papers() -> Vec<RadarCandidate> {
    let Some(body) = radar_http_get(
        "https://huggingface.co/api/daily_papers",
        "application/json",
    ) else {
        return Vec::new();
    };
    let Ok(arr) = serde_json::from_str::<Vec<Value>>(&body) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for entry in arr.into_iter().take(12) {
        let paper = entry.get("paper").unwrap_or(&entry);
        let pid = paper.get("id").and_then(Value::as_str).unwrap_or("").trim();
        let title = entry
            .get("title")
            .or_else(|| paper.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let upvotes = paper
            .get("upvotes")
            .or_else(|| entry.get("upvotes"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if pid.is_empty() || title.is_empty() || upvotes < 12 {
            continue;
        }
        let summary = paper
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let url = format!("https://arxiv.org/abs/{pid}");
        let heat = 60.0 + (upvotes.min(250) as f32) * 0.14;
        out.push(RadarCandidate {
            channel: "ArXiv/HF".into(),
            title,
            url,
            source_badge: format!("arXiv · HF 👍{upvotes}"),
            heat_score: heat,
            snippet: crate::text_util::truncate_chars(&summary, 180).to_owned(),
        });
    }
    out
}

fn fetch_curated_rss_feeds(feeds: &[String]) -> Vec<RadarCandidate> {
    let mut out = Vec::new();
    for feed_url in feeds.iter().take(4) {
        if !feed_url.starts_with("http") {
            continue;
        }
        let Some(xml) = radar_http_get(
            feed_url,
            "application/rss+xml, application/atom+xml, text/xml;q=0.9",
        ) else {
            continue;
        };
        let badge = short_host(feed_url);
        for item in sensors::parse_rss_or_atom_items(&xml, &badge)
            .into_iter()
            .take(4)
        {
            if !is_ai_relevant_text(&format!("{} {}", item.title, item.summary))
                && !feed_url.contains("openai")
                && !feed_url.contains("huggingface")
            {
                continue;
            }
            out.push(RadarCandidate {
                channel: "OfficialFeed".into(),
                title: item.title,
                url: item.url,
                source_badge: badge.clone(),
                heat_score: if feed_url.contains("openai") || feed_url.contains("anthropic") {
                    78.0
                } else {
                    66.0
                },
                snippet: item.summary,
            });
        }
    }
    out
}

fn fetch_bing_news_ai_rss(query: &str) -> Vec<RadarCandidate> {
    let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let endpoints = [
        format!("https://www.bing.com/news/search?q={encoded}&setlang=en-us&cc=US&qft=interval%3d%227%22&format=rss"),
        format!("https://cn.bing.com/news/search?q={encoded}&setlang=zh-cn&cc=CN&format=rss"),
    ];
    let mut out = Vec::new();
    for ep in endpoints {
        let Some(xml) = radar_http_get(
            &ep,
            "application/rss+xml, application/xml;q=0.9, text/xml;q=0.8",
        ) else {
            continue;
        };
        for c in sensors::parse_rss_or_atom_items(&xml, "全网快讯")
            .into_iter()
            .take(4)
        {
            let real_url = unwrap_real_source_url(&c.url);
            let host = short_host(&real_url);
            out.push(RadarCandidate {
                channel: "WebNews".into(),
                title: c.title,
                url: real_url,
                source_badge: host,
                heat_score: 61.0,
                snippet: c.summary,
            });
        }
    }
    out
}

/// 剥离搜索引擎聚合跳转包装（如 Bing `apiclick.aspx?...&url=https%3a%2f%2f...` 与 `&amp;` 实体），还原一手原始网页地址。
pub fn unwrap_real_source_url(raw_url: &str) -> String {
    let unescaped = raw_url.trim().replace("&amp;", "&").replace("&#38;", "&");
    if let Ok(parsed) = url::Url::parse(&unescaped) {
        let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
        if host.contains("bing.com") || host.contains("google.") {
            for (k, v) in parsed.query_pairs() {
                if matches!(k.as_ref(), "url" | "u" | "q")
                    && (v.starts_with("https://") || v.starts_with("http://"))
                {
                    return v.into_owned();
                }
            }
        }
    }
    unescaped
}

pub fn is_ai_relevant_text(text: &str) -> bool {
    let lower = text.to_lowercase();
    let strong_substrings = [
        "openai",
        "chatgpt",
        "gpt-4",
        "gpt-5",
        "claude",
        "anthropic",
        "gemini",
        "deepmind",
        "deepseek",
        "qwen",
        "llama",
        "mistral",
        "llm",
        "agent",
        "mcp",
        "cursor",
        "codex",
        "copilot",
        "transformer",
        "diffusion",
        "multimodal",
        "inference",
        "vllm",
        "sglang",
        "ollama",
        "huggingface",
        "hugging face",
        "arxiv",
        "fine-tun",
        "rlhf",
        "grpo",
        "reasoning",
        "benchmark",
        "jailbreak",
        "prompt injection",
        "neural",
        "cuda",
        "nvidia",
        "tpu",
        "oss model",
        "open-weight",
        "tensor",
        "大模型",
        "人工智能",
        "智能体",
        "开源模型",
        "推理",
        "微调",
        "算力",
    ];
    if strong_substrings.iter().any(|kw| lower.contains(kw)) {
        return true;
    }
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| matches!(tok, "ai" | "ml" | "rl" | "rag" | "moe" | "sota" | "npu"))
}

pub fn canonical_url_key(raw_url: &str) -> String {
    let unwrapped = unwrap_real_source_url(raw_url);
    let Ok(parsed) = url::Url::parse(unwrapped.trim()) else {
        return String::new();
    };
    let host = parsed
        .host_str()
        .unwrap_or("")
        .to_ascii_lowercase()
        .trim_start_matches("www.")
        .to_owned();
    let path = parsed.path().trim_matches('/').to_ascii_lowercase();

    if host == "github.com" {
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if segs.len() >= 2 {
            return format!("gh:{}/{}", segs[0], segs[1]);
        }
    }
    if host.ends_with("arxiv.org") {
        if let Some(id) = path
            .strip_prefix("abs/")
            .or_else(|| path.strip_prefix("pdf/"))
        {
            let base_id = id.trim_end_matches(".pdf").split('v').next().unwrap_or(id);
            return format!("arxiv:{base_id}");
        }
    }

    let kept_query: Vec<String> = parsed
        .query_pairs()
        .filter(|(k, _)| {
            let kl = k.to_ascii_lowercase();
            !kl.starts_with("utm_")
                && !matches!(kl.as_str(), "ref" | "source" | "spm" | "from" | "fbclid")
        })
        .map(|(k, v)| format!("{k}={v}"))
        .collect();

    if kept_query.is_empty() {
        format!("{host}/{path}")
    } else {
        format!("{}/{}?{}", host, path, kept_query.join("&"))
    }
}

pub fn title_fingerprint(title: &str) -> String {
    let norm: String = title
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(c))
        .take(28)
        .collect();
    if norm.chars().count() >= 6 {
        format!("t:{norm}")
    } else {
        String::new()
    }
}

fn record_seen_candidate(ledger: &mut RadarLedger, cand: &RadarCandidate) {
    for k in [canonical_url_key(&cand.url), title_fingerprint(&cand.title)] {
        if !k.is_empty() && !ledger.seen_keys.contains(&k) {
            ledger.seen_keys.push(k);
        }
    }
    if ledger.seen_keys.len() > 800 {
        let drop_n = ledger.seen_keys.len() - 800;
        ledger.seen_keys.drain(0..drop_n);
    }
}

fn short_host(raw_url: &str) -> String {
    url::Url::parse(raw_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| "web".into())
        .trim_start_matches("www.")
        .to_owned()
}

fn update_agent_radar_badge(store: &PeerStore, agent_id: &str, badge: &str) {
    if let Ok(Some(mut bp)) = store.get_agent(agent_id) {
        bp.status_badge = badge.to_owned();
        bp.last_proactive_at = crate::jstime::now_millis();
        let _ = store.save_agent(&bp);
    }
}

fn parse_judge_json(raw: &str) -> Option<RadarJudgeOutput> {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<RadarJudgeOutput>(trimmed) {
        return Some(v);
    }
    let s = trimmed.find('{')?;
    let e = trimmed.rfind('}')?;
    (s < e)
        .then(|| serde_json::from_str::<RadarJudgeOutput>(&trimmed[s..=e]).ok())
        .flatten()
}

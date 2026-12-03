//! 外部世界感知与墨池（Inkcove）数据桥接层：日程读取与无感随手记、工作区知识库检索、后台 RSS/HN/ArXiv 冲浪巡航。

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::agenda::model::Kind;
use crate::agenda::ops::{EntryDraft, TaskDraft};
use crate::agenda::{parse, query, time as agenda_time, AgendaStore, Source as AgendaSource};
use crate::ai::permission::AiPermissionService;
use crate::metadata_index::MetadataIndexService;
use crate::search::{SearchOptions, SearchService};

use super::models::LinkCardMeta;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgendaContextBrief {
    pub active_slot: Option<String>,
    pub next_slot: Option<String>,
    pub open_tasks: Vec<String>,
    pub overdue_or_unconfirmed: Vec<String>,
    pub supervision_stimulus: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeSnippet {
    pub title: String,
    pub rel_path: String,
    pub abs_path: String,
    pub line: u32,
    pub excerpt: String,
}

/// 读取当前工作区的墨池日程与待办快照，同时评估是否需要触发“督学学委”提醒刺激。
pub fn collect_agenda_brief(workspace_root: Option<&Path>) -> AgendaContextBrief {
    let Some(root) = workspace_root else {
        return AgendaContextBrief::default();
    };
    let store = AgendaStore::new(root);
    let Ok(data) = store.load() else {
        return AgendaContextBrief::default();
    };
    let now = agenda_time::now();
    let (current, next) = query::now_and_next(&data, now);
    let todos = query::day_todos(&data, now.date(), now);
    let unconfirmed = query::confirm_queue(&data, now);

    let active_slot = current.as_ref().map(|s| {
        format!(
            "{} ({}-{})",
            s.title,
            agenda_time::hm(s.start.time()),
            agenda_time::hm(s.end.time())
        )
    });
    let next_slot = next
        .as_ref()
        .map(|s| format!("{} ({})", s.title, agenda_time::hm(s.start.time())));

    let mut open_tasks = Vec::new();
    for id in todos
        .doing
        .iter()
        .chain(todos.scheduled.iter())
        .chain(todos.planned.iter())
        .chain(todos.due.iter())
        .take(6)
    {
        if let Some(t) = data.tasks.iter().find(|t| &t.id == id) {
            open_tasks.push(t.title.clone());
        }
    }

    let mut overdue_or_unconfirmed = Vec::new();
    for id in todos.overdue.iter().take(3) {
        if let Some(t) = data.tasks.iter().find(|t| &t.id == id) {
            overdue_or_unconfirmed.push(format!("逾期待办：{}", t.title));
        }
    }
    for slot in unconfirmed.iter().take(2) {
        overdue_or_unconfirmed.push(format!("到点待确认：{}", slot.title));
    }

    let stimulus = if !overdue_or_unconfirmed.is_empty() {
        0.84
    } else if current.is_some() {
        0.38
    } else {
        0.0
    };

    AgendaContextBrief {
        active_slot,
        next_slot,
        open_tasks,
        overdue_or_unconfirmed,
        supervision_stimulus: stimulus,
    }
}

/// 聊天「无感随手记（Implicit Capture）」：将闲聊中顺嘴提到的计划/DDL 直接落盘进墨池真实日程表。
pub fn capture_implicit_schedule(
    workspace_root: Option<&Path>,
    quick_expression: &str,
    agent_name: &str,
) -> Result<Option<String>> {
    let Some(root) = workspace_root else {
        return Ok(None);
    };
    let raw = quick_expression.trim();
    if raw.chars().count() < 2 {
        return Ok(None);
    }
    let now = agenda_time::now();
    let parsed = parse::parse_quick_add(raw, now.date());
    let title = parsed.title.trim().to_owned();
    if title.is_empty() {
        return Ok(None);
    }

    let store = AgendaStore::new(root);
    let note = format!("由伙伴「{agent_name}」在闲聊中顺手记入");
    store.mutate(AgendaSource::Ai, |ed| match parsed.kind() {
        Kind::Entry => {
            let date = parsed.date.unwrap_or_else(|| now.date());
            let (h, m) = parsed.time.unwrap_or((20, 0));
            let start_dt = date.and_hms_opt(h.min(23), m.min(59), 0).unwrap_or(now);
            let dur = i64::from(parsed.duration_minutes.unwrap_or(60).max(15));
            let end_dt = start_dt + chrono::Duration::minutes(dur);
            ed.create_entry(EntryDraft {
                schedule_type: parsed.schedule_type,
                title: title.clone(),
                note,
                start: agenda_time::stamp(start_dt),
                end: agenda_time::stamp(end_dt),
                all_day: parsed.time.is_none(),
                ..Default::default()
            })?;
            Ok(())
        }
        _ => {
            let due = parsed.date.map(|d| d.format("%Y-%m-%d").to_string());
            ed.create_task(TaskDraft {
                title: title.clone(),
                note,
                priority: parsed.priority(),
                due: due.clone(),
                planned_for: due,
                tags: parsed.tags.clone(),
                source: "peer-implicit-capture".into(),
                ..Default::default()
            })?;
            Ok(())
        }
    })?;
    Ok(Some(title))
}

/// 在挂载的工作区知识库中检索与当前聊天话题最相关的笔记切片（严格遵守 `AiPermissionService` 可见性边界）。
pub fn search_mounted_knowledge(
    workspace_root: Option<&Path>,
    index: Option<&Arc<MetadataIndexService>>,
    scoped_paths: &[String],
    query_text: &str,
    limit: usize,
) -> Vec<KnowledgeSnippet> {
    let Some(root) = workspace_root else {
        return Vec::new();
    };
    let clean_query: String = query_text
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&c) {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join(" ");
    if clean_query.chars().count() < 2 {
        return Vec::new();
    }

    let owned_index;
    let idx_ref: &Arc<MetadataIndexService> = if let Some(idx) = index {
        idx
    } else {
        owned_index = Arc::new(MetadataIndexService::new(root));
        let _ = owned_index.open();
        &owned_index
    };

    let permissions = AiPermissionService::new(root);
    let service = SearchService::new(root, Arc::clone(idx_ref));
    let opts = SearchOptions {
        max_results: limit.max(4) * 3,
        max_per_file: 2,
        ..Default::default()
    };
    let res = service.search(&clean_query, &opts);

    let mut out = Vec::new();
    for group in res.groups {
        if !permissions.is_path_visible(&group.path) {
            continue;
        }
        if !scoped_paths.is_empty()
            && !scoped_paths
                .iter()
                .any(|prefix| group.rel_path.starts_with(prefix) || group.path.contains(prefix))
        {
            continue;
        }
        if let Some(first) = group.matches.first() {
            out.push(KnowledgeSnippet {
                title: group.title,
                rel_path: group.rel_path,
                abs_path: group.path,
                line: first.line,
                excerpt: crate::text_util::truncate_chars(&first.content, 140).to_owned(),
            });
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

/// 后台自主冲浪器（Off-Screen Feed Cruiser）：拉取角色订阅的公开 RSS / Atom（如 HN、ArXiv），提取新鲜文章卡片。
pub fn cruise_public_feeds(feed_urls: &[String], max_items: usize) -> Vec<LinkCardMeta> {
    let mut discovered = Vec::new();
    if feed_urls.is_empty() {
        return discovered;
    }

    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(7)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);

    for url in feed_urls.iter().take(3) {
        if !is_safe_public_feed_url(url) {
            continue;
        }
        let Ok(mut resp) = agent
            .get(url)
            .header("User-Agent", "Inkcove-PeerCruiser/1.5")
            .call()
        else {
            continue;
        };
        if resp.status().as_u16() >= 400 {
            continue;
        }
        let Ok(xml) = resp.body_mut().read_to_string() else {
            continue;
        };
        let source_name = if url.contains("hnrss") || url.contains("ycombinator") {
            "技术社区"
        } else if url.contains("arxiv") {
            "前沿论文"
        } else {
            "订阅专栏"
        };
        for item in parse_rss_or_atom_items(&xml, source_name)
            .into_iter()
            .take(max_items)
        {
            discovered.push(item);
            if discovered.len() >= max_items {
                return discovered;
            }
        }
    }
    discovered
}

fn is_safe_public_feed_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "https" | "http") {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".local") || lower == "127.0.0.1" || lower == "::1" {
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

pub fn parse_rss_or_atom_items(xml: &str, source_name: &str) -> Vec<LinkCardMeta> {
    let mut items = Vec::new();
    let tag = if xml.contains("<item>") || xml.contains("<item ") {
        "item"
    } else if xml.contains("<entry>") || xml.contains("<entry ") {
        "entry"
    } else {
        return items;
    };

    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    let mut rest = xml;
    while let Some(start) = rest.find(&open_pat) {
        let after = &rest[start..];
        let Some(end) = after.find(&close_pat) else {
            break;
        };
        let block = &after[..end + close_pat.len()];
        rest = &after[end + close_pat.len()..];

        let title = extract_xml_tag(block, "title");
        let link = extract_xml_tag(block, "link").or_else(|| extract_atom_href(block));
        let desc = extract_xml_tag(block, "description")
            .or_else(|| extract_xml_tag(block, "summary"))
            .unwrap_or_default();

        if let (Some(t), Some(u)) = (title, link) {
            let clean_t = decode_basic_entities(&strip_html_tags(&t));
            let decoded_d = decode_basic_entities(&strip_html_tags(&desc));
            let clean_d = crate::text_util::truncate_chars(&decoded_d, 120).to_owned();
            if !clean_t.is_empty() && u.starts_with("http") {
                items.push(LinkCardMeta {
                    title: clean_t,
                    url: u.trim().to_owned(),
                    source_name: source_name.to_owned(),
                    summary: clean_d,
                });
            }
        }
        if items.len() >= 8 {
            break;
        }
    }
    items
}

fn extract_xml_tag(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let start = block.find(&open)?;
    let body_start = block[start..].find('>')? + start + 1;
    let end = block[body_start..].find(&close)? + body_start;
    let raw = block[body_start..end].trim();
    let stripped = raw
        .strip_prefix("<![CDATA[")
        .and_then(|s| s.strip_suffix("]]>"))
        .unwrap_or(raw);
    Some(stripped.trim().to_owned())
}

fn extract_atom_href(block: &str) -> Option<String> {
    let pos = block.find("<link")?;
    let tail = &block[pos..];
    let end = tail.find('>')?;
    let tag_str = &tail[..end];
    let href_pos = tag_str.find("href=")?;
    let rest = &tag_str[href_pos + 5..];
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let val_end = rest[1..].find(quote)?;
    Some(rest[1..1 + val_end].to_owned())
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_basic_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

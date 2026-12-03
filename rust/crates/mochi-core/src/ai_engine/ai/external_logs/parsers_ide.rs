use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Result};
use serde_json::Value;

use super::common::{
    clean_user_prompt, derive_title, extract_text_from_content_value, file_times_ms,
    is_synthetic_system_prompt, normalize_epoch_ms, open_sqlite_readonly, parse_ts_ms,
    peek_jsonl_head, read_jsonl_values, read_text_limited, summarize_tool_args, walk_files_bounded,
    IndexBuilder, TurnAssembler,
};
use super::parsers_cli::{file_stem_clean, is_jsonl_or_zst};
use super::ExternalSessionLocator;
use crate::ai::session::AiConversation;

// ============================================================================
// 5. Cursor (~/.cursor + %APPDATA%\Cursor\User\globalStorage)
// ============================================================================

pub fn discover_cursor(
    roots: &[PathBuf],
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut title_map: HashMap<String, (String, i64)> = HashMap::new();
    for root in roots {
        let search_db = if root
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("conversation-search.db"))
        {
            Some(root.clone())
        } else {
            let candidate = root.join("conversation-search.db");
            candidate.is_file().then_some(candidate)
        };
        if let Some(db_path) = search_db {
            if let Ok(conn) = open_sqlite_readonly(&db_path) {
                if let Ok(mut stmt) = conn.prepare(
                    "SELECT id, COALESCE(title, ''), COALESCE(updated_at, 0) FROM conversations",
                ) {
                    if let Ok(rows) = stmt.query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1).unwrap_or_default(),
                            row.get::<_, i64>(2).unwrap_or(0),
                        ))
                    }) {
                        for (id, title, updated) in rows.flatten() {
                            title_map.insert(id, (title, normalize_epoch_ms(updated)));
                        }
                    }
                }
            }
        }
    }

    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        if root.is_file()
            && root
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("vscdb"))
        {
            let _ = index_cursor_vscdb(root, &title_map, builder, cancel);
            continue;
        }

        let projects_dir = if root.join("projects").is_dir() {
            Some(root.join("projects"))
        } else if root
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n != "globalStorage")
        {
            Some(root.clone())
        } else {
            None
        };

        if let Some(proj_root) = projects_dir {
            walk_files_bounded(&proj_root, 5, cancel, |path| {
                if !is_jsonl_or_zst(path) {
                    return;
                }
                index_cursor_transcript(path, &title_map, builder, cancel);
            });
        }

        let vscdb = root.join("state.vscdb");
        if vscdb.is_file() {
            let _ = index_cursor_vscdb(&vscdb, &title_map, builder, cancel);
        }
    }
    Ok(())
}

fn index_cursor_transcript(
    path: &Path,
    title_map: &HashMap<String, (String, i64)>,
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) {
    let head = peek_jsonl_head(path, 30, 96 * 1024, cancel);
    if head.is_empty() {
        return;
    }
    let stem = file_stem_clean(path);
    let (fs_created, fs_updated) = file_times_ms(path);
    let mut first_user: Option<String> = None;

    for val in &head {
        let role = val
            .get("role")
            .or_else(|| val.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if role == "user" && first_user.is_none() {
            let content = val
                .get("message")
                .and_then(|m| m.get("content"))
                .or_else(|| val.get("content"));
            if let Some(c) = content {
                let text = extract_text_from_content_value(c);
                let cleaned = clean_user_prompt(&text);
                if !cleaned.is_empty() {
                    first_user = Some(cleaned);
                }
            }
        }
    }

    let project_name = extract_cursor_project_name(path);
    let (db_title, db_updated) = title_map.get(&stem).cloned().unwrap_or_default();
    let updated_at = if db_updated > 0 {
        db_updated.max(fs_updated)
    } else {
        fs_updated
    };
    let title = if !db_title.trim().is_empty() {
        db_title
    } else {
        derive_title(first_user.as_deref().unwrap_or(""), &stem)
    };
    let id = format!("cursor:{stem}");
    builder.add_session(
        id,
        title.clone(),
        fs_created,
        updated_at,
        1,
        ExternalSessionLocator::File {
            path: path.to_path_buf(),
            title,
            cwd: project_name,
            created_at: fs_created,
            updated_at,
        },
    );
}

fn extract_cursor_project_name(path: &Path) -> Option<String> {
    let comps: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    for window in comps.windows(2) {
        if window[0] == "projects" && window[1] != "agent-transcripts" {
            return Some(window[1].clone());
        }
    }
    None
}

fn index_cursor_vscdb(
    db_path: &Path,
    title_map: &HashMap<String, (String, i64)>,
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> Result<()> {
    let conn = open_sqlite_readonly(db_path)?;
    let mut stmt = conn
        .prepare("SELECT key, value FROM cursorDiskKV WHERE key LIKE 'composerData:%' LIMIT 300")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let (_, db_mtime) = file_times_ms(db_path);

    for item in rows.flatten() {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let (key, raw_json) = item;
        let Some(composer_id) = key.strip_prefix("composerData:") else {
            continue;
        };
        let id = format!("cursor:{composer_id}");
        if builder.contains_id(&id) {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(&raw_json) else {
            continue;
        };
        let has_content = val
            .get("fullConversationHeadersOnly")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
            || val
                .get("conversation")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty());
        if !has_content {
            continue;
        }
        let raw_name = val.get("name").and_then(Value::as_str).unwrap_or("");
        let created_at = parse_ts_ms(val.get("createdAt")).unwrap_or(db_mtime);
        let updated_at = parse_ts_ms(val.get("lastUpdatedAt"))
            .or_else(|| title_map.get(composer_id).map(|(_, u)| *u))
            .filter(|u| *u > 0)
            .unwrap_or(created_at);
        let title = if !raw_name.trim().is_empty() {
            raw_name.trim().to_owned()
        } else if let Some((t, _)) = title_map.get(composer_id) {
            derive_title(t, composer_id)
        } else {
            derive_title("", composer_id)
        };
        builder.add_session(
            id,
            title.clone(),
            created_at,
            updated_at,
            1,
            ExternalSessionLocator::CursorStateDb {
                db_path: db_path.to_path_buf(),
                composer_id: composer_id.to_owned(),
                title,
                updated_at,
            },
        );
    }
    Ok(())
}

pub fn load_cursor_transcript_file(
    path: &Path,
    session_id: &str,
    fallback_title: &str,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let values = read_jsonl_values(path, cancel)?;
    let mut turns = TurnAssembler::default();

    for val in &values {
        let ts = parse_ts_ms(val.get("timestamp"));
        let role = val
            .get("role")
            .or_else(|| val.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let content = val
            .get("message")
            .and_then(|m| m.get("content"))
            .or_else(|| val.get("content"));

        match role {
            "user" => {
                if let Some(items) = content.and_then(Value::as_array) {
                    let mut texts = Vec::new();
                    for item in items {
                        match item.get("type").and_then(Value::as_str).unwrap_or("text") {
                            "tool_result" => {
                                let cid = item.get("tool_use_id").and_then(Value::as_str);
                                let out = item
                                    .get("content")
                                    .map(extract_text_from_content_value)
                                    .unwrap_or_default();
                                turns.attach_tool_result(cid, &out, true);
                            }
                            _ => {
                                if let Some(t) = item.get("text").and_then(Value::as_str) {
                                    texts.push(t);
                                }
                            }
                        }
                    }
                    if !texts.is_empty() {
                        turns.push_user(&texts.join("\n\n"), ts);
                    }
                } else if let Some(c) = content {
                    turns.push_user(&extract_text_from_content_value(c), ts);
                }
            }
            "assistant" => {
                if let Some(items) = content.and_then(Value::as_array) {
                    let mut texts = Vec::new();
                    for item in items {
                        match item.get("type").and_then(Value::as_str).unwrap_or("") {
                            "thinking" | "reasoning" => {
                                if let Some(t) = item
                                    .get("thinking")
                                    .or_else(|| item.get("text"))
                                    .and_then(Value::as_str)
                                {
                                    turns.push_thinking(t, ts);
                                }
                            }
                            "tool_use" | "tool_call" => {
                                let id = item.get("id").and_then(Value::as_str);
                                let name =
                                    item.get("name").and_then(Value::as_str).unwrap_or("tool");
                                let input = item
                                    .get("input")
                                    .or_else(|| item.get("arguments"))
                                    .unwrap_or(&Value::Null);
                                turns.push_tool_call(
                                    id,
                                    name,
                                    &summarize_tool_args(input),
                                    None,
                                    true,
                                    None,
                                    ts,
                                );
                            }
                            "tool_result" => {
                                let cid = item.get("tool_use_id").and_then(Value::as_str);
                                let out = item
                                    .get("content")
                                    .map(extract_text_from_content_value)
                                    .unwrap_or_default();
                                turns.attach_tool_result(cid, &out, true);
                            }
                            "text" => {
                                if let Some(t) = item.get("text").and_then(Value::as_str) {
                                    if !t.trim().is_empty() {
                                        texts.push(t);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if !texts.is_empty() {
                        turns.push_assistant(&texts.join("\n\n"), ts);
                    }
                } else if let Some(c) = content {
                    turns.push_assistant(&extract_text_from_content_value(c), ts);
                }
            }
            _ => {}
        }
    }

    Ok(turns.finish(session_id, fallback_title))
}

pub fn load_cursor_state_db_session(
    db_path: &Path,
    session_id: &str,
    composer_id: &str,
    fallback_title: &str,
    updated_at: i64,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let conn = open_sqlite_readonly(db_path)?;
    let key = format!("composerData:{composer_id}");
    let raw: String = conn.query_row(
        "SELECT value FROM cursorDiskKV WHERE key = ?1",
        [&key],
        |row| row.get(0),
    )?;
    let val: Value = serde_json::from_str(&raw)?;
    let mut turns = TurnAssembler::default();

    if let Some(conv) = val.get("conversation").and_then(Value::as_array) {
        for bubble in conv {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            append_cursor_bubble(&mut turns, bubble);
        }
    } else if let Some(headers) = val
        .get("fullConversationHeadersOnly")
        .and_then(Value::as_array)
    {
        let mut bubble_stmt = conn.prepare("SELECT value FROM cursorDiskKV WHERE key = ?1")?;
        for h in headers {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let Some(bid) = h.get("bubbleId").and_then(Value::as_str) else {
                continue;
            };
            let bkey = format!("bubbleId:{composer_id}:{bid}");
            if let Ok(bjson) = bubble_stmt.query_row([&bkey], |r| r.get::<_, String>(0)) {
                if let Ok(bubble) = serde_json::from_str::<Value>(&bjson) {
                    append_cursor_bubble(&mut turns, &bubble);
                }
            }
        }
    }

    let mut out = turns.finish(session_id, fallback_title);
    if out.updated_at <= 0 {
        out.updated_at = updated_at;
    }
    if out.created_at <= 0 {
        out.created_at = out.updated_at;
    }
    Ok(out)
}

fn append_cursor_bubble(turns: &mut TurnAssembler, bubble: &Value) {
    let ts = parse_ts_ms(bubble.get("createdAt").or_else(|| bubble.get("timingInfo")));
    let btype = bubble.get("type").and_then(Value::as_i64).unwrap_or(0);
    let text = bubble
        .get("text")
        .or_else(|| bubble.get("rawText"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if let Some(thinking) = bubble
        .get("thinking")
        .and_then(|t| t.get("text").or(Some(t)))
        .and_then(Value::as_str)
    {
        turns.push_thinking(thinking, ts);
    }
    if btype == 1 {
        turns.push_user(text, ts);
    } else if btype == 2 {
        turns.push_assistant(text, ts);
    }
}

// ============================================================================
// 6. Antigravity (~/.gemini/antigravity)
// ============================================================================

pub fn discover_antigravity(
    roots: &[PathBuf],
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> Result<()> {
    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let mut summary_map: HashMap<String, (String, i64, Option<String>)> = HashMap::new();
        let summary_db = root.join("conversation_summaries.db");
        if summary_db.is_file() {
            if let Ok(conn) = open_sqlite_readonly(&summary_db) {
                if let Ok(mut stmt) = conn.prepare(
                    "SELECT conversation_id, COALESCE(title, ''), COALESCE(last_modified_time, 0), COALESCE(workspace_uris, '')
                     FROM conversation_summaries",
                ) {
                    if let Ok(rows) = stmt.query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1).unwrap_or_default(),
                            row.get::<_, i64>(2).unwrap_or(0),
                            row.get::<_, String>(3).unwrap_or_default(),
                        ))
                    }) {
                        for (cid, title, mtime, uris) in rows.flatten() {
                            let ws = parse_antigravity_workspace(&uris);
                            summary_map.insert(cid, (title, normalize_epoch_ms(mtime), ws));
                        }
                    }
                }
            }
        }

        let brain_dir = if root.join("brain").is_dir() {
            root.join("brain")
        } else {
            root.clone()
        };

        if brain_dir.is_file() {
            index_antigravity_transcript(&brain_dir, &summary_map, builder, cancel);
            continue;
        }

        if let Ok(entries) = std::fs::read_dir(&brain_dir) {
            for entry in entries.flatten() {
                if cancel.load(Ordering::Relaxed) {
                    bail!("cancelled");
                }
                let conv_dir = entry.path();
                if !conv_dir.is_dir() {
                    if is_jsonl_or_zst(&conv_dir)
                        && !conv_dir
                            .file_name()
                            .and_then(|s| s.to_str())
                            .is_some_and(|n| n.contains("transcript_full"))
                    {
                        index_antigravity_transcript(&conv_dir, &summary_map, builder, cancel);
                    }
                    continue;
                }
                let transcript = conv_dir
                    .join(".system_generated")
                    .join("logs")
                    .join("transcript.jsonl");
                if transcript.is_file() {
                    index_antigravity_transcript(&transcript, &summary_map, builder, cancel);
                }
            }
        }
    }
    Ok(())
}

fn parse_antigravity_workspace(raw_uris: &str) -> Option<String> {
    let trimmed = raw_uris.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(trimmed) {
        if let Some(first) = arr.first().and_then(Value::as_str) {
            return Some(first.to_owned());
        }
    }
    Some(trimmed.to_owned())
}

fn index_antigravity_transcript(
    path: &Path,
    summary_map: &HashMap<String, (String, i64, Option<String>)>,
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) {
    let conv_id = path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(str::to_owned)
        .unwrap_or_else(|| file_stem_clean(path));

    let (fs_created, fs_updated) = file_times_ms(path);
    let summary = summary_map.get(&conv_id).cloned();

    let mut first_user: Option<String> = None;
    let mut created_at = fs_created;
    if summary
        .as_ref()
        .is_none_or(|(title, _, _)| title.trim().is_empty())
    {
        let head = peek_jsonl_head(path, 32, 96 * 1024, cancel);
        for val in &head {
            if created_at == fs_created {
                if let Some(ts) = parse_ts_ms(val.get("created_at")) {
                    created_at = ts;
                }
            }
            if val.get("type").and_then(Value::as_str) == Some("USER_INPUT") && first_user.is_none()
            {
                if let Some(raw) = val.get("content").and_then(Value::as_str) {
                    let cleaned = clean_user_prompt(raw);
                    if !cleaned.is_empty() {
                        first_user = Some(cleaned);
                    }
                }
            }
        }
    }

    let (db_title, db_mtime, db_ws) = summary.unwrap_or_default();
    let updated_at = if db_mtime > 0 {
        db_mtime.max(fs_updated)
    } else {
        fs_updated
    };
    let title = if !db_title.trim().is_empty() {
        db_title.trim().to_owned()
    } else {
        derive_title(first_user.as_deref().unwrap_or(""), &conv_id)
    };
    let id = format!("antigravity:{conv_id}");
    builder.add_session(
        id,
        title.clone(),
        created_at,
        updated_at,
        1,
        ExternalSessionLocator::File {
            path: path.to_path_buf(),
            title,
            cwd: db_ws,
            created_at,
            updated_at,
        },
    );
}

pub fn load_antigravity_file(
    path: &Path,
    session_id: &str,
    fallback_title: &str,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let values = read_jsonl_values(path, cancel)?;
    let mut turns = TurnAssembler::default();

    for val in &values {
        let ts = parse_ts_ms(val.get("created_at").or_else(|| val.get("timestamp")));
        match val.get("type").and_then(Value::as_str).unwrap_or("") {
            "USER_INPUT" => {
                let Some(raw) = val.get("content").and_then(Value::as_str) else {
                    continue;
                };
                if raw.contains("<SYSTEM_MESSAGE>") && !raw.contains("<USER_REQUEST>") {
                    continue;
                }
                let cleaned = clean_user_prompt(raw);
                if !cleaned.is_empty() {
                    turns.push_user(&cleaned, ts);
                }
            }
            "PLANNER_RESPONSE" => {
                if let Some(thinking) = val.get("thinking").and_then(Value::as_str) {
                    turns.push_thinking(thinking, ts);
                }
                if let Some(tool_calls) = val.get("tool_calls").and_then(Value::as_array) {
                    for tc in tool_calls {
                        let id = tc.get("id").and_then(Value::as_str);
                        let name = tc
                            .get("name")
                            .or_else(|| tc.get("function").and_then(|f| f.get("name")))
                            .and_then(Value::as_str)
                            .unwrap_or("tool");
                        let args = tc
                            .get("args")
                            .or_else(|| tc.get("arguments"))
                            .or_else(|| tc.get("function").and_then(|f| f.get("arguments")))
                            .unwrap_or(&Value::Null);
                        turns.push_tool_call(
                            id,
                            name,
                            &summarize_tool_args(args),
                            None,
                            true,
                            None,
                            ts,
                        );
                    }
                }
                if let Some(content) = val.get("content").and_then(Value::as_str) {
                    if !content.trim().is_empty() {
                        turns.push_assistant(content, ts);
                    }
                }
            }
            _ => {}
        }
    }

    Ok(turns.finish(session_id, fallback_title))
}

// ============================================================================
// 7. DeepSeek Harness (~/.dsh)
// ============================================================================

pub fn discover_deepseek_harness(
    roots: &[PathBuf],
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> Result<()> {
    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let target = if root.is_dir() && root.join("sessions").is_dir() {
            root.join("sessions")
        } else {
            root.clone()
        };
        walk_files_bounded(&target, 5, cancel, |path| {
            if !is_jsonl_or_zst(path) {
                return;
            }
            index_dsh_file(path, builder, cancel);
        });
    }
    Ok(())
}

fn index_dsh_file(path: &Path, builder: &mut IndexBuilder, cancel: &AtomicBool) {
    let head = peek_jsonl_head(path, 40, 96 * 1024, cancel);
    if head.is_empty() {
        return;
    }
    let (fs_created, fs_updated) = file_times_ms(path);
    let mut raw_id = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .filter(|s| *s != "sessions")
        .map(str::to_owned)
        .unwrap_or_else(|| file_stem_clean(path));
    let mut explicit_title: Option<String> = None;
    let mut first_user: Option<String> = None;
    let mut cwd: Option<String> = None;
    let mut created_at = fs_created;

    for val in &head {
        match val.get("type").and_then(Value::as_str).unwrap_or("") {
            "session" => {
                if let Some(id) = val.get("id").and_then(Value::as_str) {
                    raw_id = id.to_owned();
                }
                if let Some(dir) = val.get("cwd").and_then(Value::as_str) {
                    cwd = Some(dir.to_owned());
                }
                if let Some(ts) = parse_ts_ms(val.get("createdAt")) {
                    created_at = ts;
                }
            }
            "session/title" => {
                if let Some(t) = val
                    .get("data")
                    .and_then(|d| d.get("title"))
                    .and_then(Value::as_str)
                {
                    if !t.trim().is_empty() {
                        explicit_title = Some(t.trim().to_owned());
                    }
                }
            }
            "user/message" if first_user.is_none() => {
                if let Some(c) = val.get("data").and_then(|d| d.get("content")) {
                    let text = extract_text_from_content_value(c);
                    if !text.trim().is_empty() {
                        first_user = Some(text);
                    }
                }
            }
            _ => {}
        }
    }

    let title = explicit_title
        .unwrap_or_else(|| derive_title(first_user.as_deref().unwrap_or(""), &raw_id));
    let id = format!("dsh:{raw_id}");
    builder.add_session(
        id,
        title.clone(),
        created_at,
        fs_updated,
        1,
        ExternalSessionLocator::File {
            path: path.to_path_buf(),
            title,
            cwd,
            created_at,
            updated_at: fs_updated,
        },
    );
}

pub fn load_deepseek_harness_file(
    path: &Path,
    session_id: &str,
    fallback_title: &str,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let values = read_jsonl_values(path, cancel)?;
    let mut turns = TurnAssembler::default();
    let mut title_override: Option<String> = None;

    for val in &values {
        let ts = parse_ts_ms(val.get("time").or_else(|| val.get("createdAt")));
        match val.get("type").and_then(Value::as_str).unwrap_or("") {
            "session/title" => {
                if let Some(t) = val
                    .get("data")
                    .and_then(|d| d.get("title"))
                    .and_then(Value::as_str)
                {
                    if !t.trim().is_empty() {
                        title_override = Some(t.trim().to_owned());
                    }
                }
            }
            "request/context" => {
                if let Some(model) = val
                    .get("data")
                    .and_then(|d| d.get("model"))
                    .and_then(Value::as_str)
                {
                    turns.set_model(model);
                }
            }
            "user/message" => {
                if let Some(content) = val.get("data").and_then(|d| d.get("content")) {
                    let text = extract_text_from_content_value(content);
                    turns.push_user(&text, ts);
                }
            }
            "assistant/message" => {
                let Some(data) = val.get("data") else {
                    continue;
                };
                if let Some(usage) = data.get("usage") {
                    let input = usage
                        .get("inputTokens")
                        .or_else(|| usage.get("input_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let output = usage
                        .get("outputTokens")
                        .or_else(|| usage.get("output_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let total = usage
                        .get("totalTokens")
                        .or_else(|| usage.get("total_tokens"))
                        .and_then(Value::as_u64)
                        .unwrap_or(input + output);
                    turns.set_usage(input, output, total);
                }
                let content = data
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .or_else(|| data.get("content"));
                if let Some(items) = content.and_then(Value::as_array) {
                    let mut texts = Vec::new();
                    for item in items {
                        match item.get("type").and_then(Value::as_str).unwrap_or("") {
                            "reasoning" | "thinking" => {
                                if let Some(t) = item
                                    .get("text")
                                    .or_else(|| item.get("thinking"))
                                    .and_then(Value::as_str)
                                {
                                    turns.push_thinking(t, ts);
                                }
                            }
                            "tool-call" | "tool_use" | "tool_call" => {
                                let cid = item
                                    .get("toolCallId")
                                    .or_else(|| item.get("id"))
                                    .and_then(Value::as_str);
                                let name = item
                                    .get("toolName")
                                    .or_else(|| item.get("name"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("tool");
                                let args = item
                                    .get("args")
                                    .or_else(|| item.get("input"))
                                    .unwrap_or(&Value::Null);
                                turns.push_tool_call(
                                    cid,
                                    name,
                                    &summarize_tool_args(args),
                                    None,
                                    true,
                                    None,
                                    ts,
                                );
                            }
                            "text" => {
                                if let Some(t) = item.get("text").and_then(Value::as_str) {
                                    if !t.trim().is_empty() {
                                        texts.push(t);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if !texts.is_empty() {
                        turns.push_assistant(&texts.join("\n\n"), ts);
                    }
                } else if let Some(c) = content {
                    turns.push_assistant(&extract_text_from_content_value(c), ts);
                }
            }
            "tool/result" | "tool/message" => {
                if let Some(data) = val.get("data") {
                    let cid = data
                        .get("toolCallId")
                        .or_else(|| data.get("id"))
                        .and_then(Value::as_str);
                    let is_err = data
                        .get("isError")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let out = data
                        .get("result")
                        .or_else(|| data.get("output"))
                        .or_else(|| data.get("content"))
                        .map(extract_text_from_content_value)
                        .unwrap_or_default();
                    turns.attach_tool_result(cid, &out, !is_err);
                }
            }
            _ => {}
        }
    }

    Ok(turns.finish(
        session_id,
        title_override.as_deref().unwrap_or(fallback_title),
    ))
}

// ============================================================================
// 8. Kimi Code (~/.kimi-code, ~/.kimi)
// ============================================================================

pub fn discover_kimi_code(
    roots: &[PathBuf],
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let target = if root.is_dir() && root.join("sessions").is_dir() {
            root.join("sessions")
        } else {
            root.clone()
        };
        walk_files_bounded(&target, 5, cancel, |path| {
            if !is_jsonl_or_zst(path) {
                return;
            }
            // 同一会话目录下若同时存在 wire.jsonl 与 context.jsonl，优先使用 wire.jsonl 避免重复。
            if path.file_name().and_then(|s| s.to_str()) == Some("context.jsonl") {
                if let Some(parent) = path.parent() {
                    if parent.join("wire.jsonl").is_file() {
                        return;
                    }
                }
            }
            if let Some(parent) = path.parent() {
                if path.file_name().and_then(|s| s.to_str()) == Some("wire.jsonl") {
                    visited_dirs.insert(parent.to_path_buf());
                } else if visited_dirs.contains(parent) {
                    return;
                }
            }
            index_kimi_file(path, builder, cancel);
        });
    }
    Ok(())
}

fn index_kimi_file(path: &Path, builder: &mut IndexBuilder, cancel: &AtomicBool) {
    let head = peek_jsonl_head(path, 40, 96 * 1024, cancel);
    let (fs_created, fs_updated) = file_times_ms(path);
    let session_dir = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .filter(|s| *s != "sessions")
        .map(str::to_owned)
        .unwrap_or_else(|| file_stem_clean(path));
    let project = path
        .parent()
        .and_then(Path::parent)
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .filter(|s| *s != "sessions")
        .map(str::to_owned);

    let mut first_user: Option<String> = None;
    let mut created_at = fs_created;
    for val in &head {
        if created_at == fs_created {
            if let Some(ts) = parse_ts_ms(val.get("timestamp").or_else(|| val.get("time"))) {
                created_at = ts;
            }
        }
        if first_user.is_none() {
            if let Some(u) = extract_kimi_user_preview(val) {
                if !u.trim().is_empty() {
                    first_user = Some(u);
                }
            }
        }
    }

    if head.is_empty() {
        return;
    }

    let title = derive_title(first_user.as_deref().unwrap_or(""), &session_dir);
    let id = format!("kimi:{session_dir}");
    builder.add_session(
        id,
        title.clone(),
        created_at,
        fs_updated,
        1,
        ExternalSessionLocator::File {
            path: path.to_path_buf(),
            title,
            cwd: project,
            created_at,
            updated_at: fs_updated,
        },
    );
}

fn extract_kimi_user_preview(val: &Value) -> Option<String> {
    if val.get("role").and_then(Value::as_str) == Some("user") {
        return val.get("content").map(extract_text_from_content_value);
    }
    let msg = val.get("message").unwrap_or(val);
    let kind = msg
        .get("type")
        .or_else(|| val.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if matches!(kind, "TurnBegin" | "turn_begin") {
        let payload = msg.get("payload").unwrap_or(msg);
        if let Some(u) = payload
            .get("user_input")
            .or_else(|| payload.get("userInput"))
        {
            return Some(extract_text_from_content_value(u));
        }
    }
    None
}

pub fn load_kimi_code_file(
    path: &Path,
    session_id: &str,
    fallback_title: &str,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let conv = parse_kimi_single_file(path, session_id, fallback_title, cancel)?;
    if !conv.messages.is_empty() {
        return Ok(conv);
    }
    if path.file_name().and_then(|s| s.to_str()) == Some("wire.jsonl") {
        if let Some(parent) = path.parent() {
            let ctx = parent.join("context.jsonl");
            if ctx.is_file() {
                return parse_kimi_single_file(&ctx, session_id, fallback_title, cancel);
            }
        }
    }
    Ok(conv)
}

fn parse_kimi_single_file(
    path: &Path,
    session_id: &str,
    fallback_title: &str,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let values = read_jsonl_values(path, cancel)?;
    let mut turns = TurnAssembler::default();
    let mut text_buffer = String::new();
    let mut buffer_ts: Option<i64> = None;

    let flush_text = |turns: &mut TurnAssembler, buf: &mut String, bts: &mut Option<i64>| {
        if !buf.trim().is_empty() {
            turns.push_assistant(buf, *bts);
        }
        buf.clear();
        *bts = None;
    };

    for val in &values {
        let ts = parse_ts_ms(val.get("timestamp").or_else(|| val.get("time")));
        // 1) context.jsonl（标准 role 消息格式）
        if let Some(role) = val.get("role").and_then(Value::as_str) {
            match role {
                "user" => {
                    flush_text(&mut turns, &mut text_buffer, &mut buffer_ts);
                    let text = val
                        .get("content")
                        .map(extract_text_from_content_value)
                        .unwrap_or_default();
                    turns.push_user(&text, ts);
                }
                "assistant" => {
                    flush_text(&mut turns, &mut text_buffer, &mut buffer_ts);
                    if let Some(r) = val.get("reasoning_content").and_then(Value::as_str) {
                        turns.push_thinking(r, ts);
                    }
                    if let Some(tcs) = val.get("tool_calls").and_then(Value::as_array) {
                        for tc in tcs {
                            let id = tc.get("id").and_then(Value::as_str);
                            let name = tc
                                .get("function")
                                .and_then(|f| f.get("name"))
                                .or_else(|| tc.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or("tool");
                            let args = tc
                                .get("function")
                                .and_then(|f| f.get("arguments"))
                                .unwrap_or(&Value::Null);
                            turns.push_tool_call(
                                id,
                                name,
                                &summarize_tool_args(args),
                                None,
                                true,
                                None,
                                ts,
                            );
                        }
                    }
                    let text = val
                        .get("content")
                        .map(extract_text_from_content_value)
                        .unwrap_or_default();
                    if !text.trim().is_empty() {
                        turns.push_assistant(&text, ts);
                    }
                }
                "tool" => {
                    let cid = val.get("tool_call_id").and_then(Value::as_str);
                    let out = val
                        .get("content")
                        .map(extract_text_from_content_value)
                        .unwrap_or_default();
                    turns.attach_tool_result(cid, &out, true);
                }
                _ => {}
            }
            continue;
        }

        // 2) wire.jsonl（事件流格式）
        let msg = val.get("message").unwrap_or(val);
        let kind = msg
            .get("type")
            .or_else(|| val.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let payload = msg.get("payload").unwrap_or(msg);

        match kind {
            "TurnBegin" | "turn_begin" => {
                flush_text(&mut turns, &mut text_buffer, &mut buffer_ts);
                if let Some(u) = payload
                    .get("user_input")
                    .or_else(|| payload.get("userInput"))
                {
                    turns.push_user(&extract_text_from_content_value(u), ts);
                }
            }
            "TurnEnd" | "turn_end" | "StepBegin" | "step_begin" => {
                flush_text(&mut turns, &mut text_buffer, &mut buffer_ts);
            }
            "ThinkPart" | "think" | "thinking" => {
                if let Some(t) = payload
                    .get("think")
                    .or_else(|| payload.get("text"))
                    .and_then(Value::as_str)
                {
                    turns.push_thinking(t, ts);
                }
            }
            "TextPart" | "text" => {
                if let Some(t) = payload.get("text").and_then(Value::as_str) {
                    if buffer_ts.is_none() {
                        buffer_ts = ts;
                    }
                    text_buffer.push_str(t);
                }
            }
            "ContentPart" | "content_part" => {
                let ptype = payload.get("type").and_then(Value::as_str).unwrap_or("");
                if ptype == "think" || ptype == "thinking" {
                    if let Some(t) = payload
                        .get("think")
                        .or_else(|| payload.get("text"))
                        .and_then(Value::as_str)
                    {
                        turns.push_thinking(t, ts);
                    }
                } else if let Some(t) = payload.get("text").and_then(Value::as_str) {
                    if buffer_ts.is_none() {
                        buffer_ts = ts;
                    }
                    text_buffer.push_str(t);
                }
            }
            "ToolCall" | "tool_call" => {
                flush_text(&mut turns, &mut text_buffer, &mut buffer_ts);
                let id = payload.get("id").and_then(Value::as_str);
                let name = payload
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .or_else(|| payload.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("tool");
                let args = payload
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .or_else(|| payload.get("arguments"))
                    .unwrap_or(&Value::Null);
                turns.push_tool_call(id, name, &summarize_tool_args(args), None, true, None, ts);
            }
            "ToolResult" | "tool_result" => {
                let cid = payload
                    .get("tool_call_id")
                    .or_else(|| payload.get("toolCallId"))
                    .and_then(Value::as_str);
                let ret = payload.get("return_value").unwrap_or(payload);
                let is_err = ret
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let out = ret
                    .get("output")
                    .or_else(|| ret.get("message"))
                    .or_else(|| payload.get("output"))
                    .map(extract_text_from_content_value)
                    .unwrap_or_default();
                turns.attach_tool_result(cid, &out, !is_err);
            }
            _ => {}
        }
    }
    flush_text(&mut turns, &mut text_buffer, &mut buffer_ts);

    Ok(turns.finish(session_id, fallback_title))
}

// ============================================================================
// 9. WorkBuddy (~/.workbuddy, ~/WorkBuddy)
// ============================================================================

mod auxiliary;
pub use auxiliary::*;

pub(super) use crate::paths::path_key as normalize_fs_key;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Result};
use serde_json::Value;

use super::common::{
    clean_user_prompt, derive_title, extract_text_from_content_value, file_times_ms,
    is_synthetic_system_prompt, normalize_epoch_ms, open_sqlite_readonly, parse_ts_ms,
    peek_jsonl_head, percent_decode, read_jsonl_values, summarize_tool_args, walk_files_bounded,
    IndexBuilder, TurnAssembler,
};
use super::ExternalSessionLocator;
use crate::ai::session::AiConversation;

// ============================================================================
// 1. Codex (~/.codex)
// ============================================================================

pub fn discover_codex(
    roots: &[PathBuf],
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut indexed_files: HashSet<String> = HashSet::new();

    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        // 1) 优先读取 SQLite 线程索引（sqlite/state_*.sqlite 或 sqlite/codex.db）
        let mut sqlite_candidates = Vec::new();
        if root.is_file()
            && root
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| matches!(ext, "sqlite" | "db" | "sqlite3"))
        {
            sqlite_candidates.push(root.clone());
        } else {
            let sqlite_dir = root.join("sqlite");
            if let Ok(entries) = std::fs::read_dir(&sqlite_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file()
                        && p.extension()
                            .and_then(|s| s.to_str())
                            .is_some_and(|ext| matches!(ext, "sqlite" | "db" | "sqlite3"))
                    {
                        sqlite_candidates.push(p);
                    }
                }
            }
            sqlite_candidates.sort_by(|a, b| file_times_ms(b).1.cmp(&file_times_ms(a).1));
        }

        for db_path in sqlite_candidates {
            let _ = index_codex_sqlite(&db_path, builder, &mut indexed_files, cancel);
        }

        // 2) 补充扫描 sessions/ 与 archived_sessions/（或自定义目录本身）
        let scan_dirs = if root.is_file() {
            vec![root.clone()]
        } else {
            let s1 = root.join("sessions");
            let s2 = root.join("archived_sessions");
            if s1.exists() || s2.exists() {
                vec![s1, s2]
            } else {
                vec![root.clone()]
            }
        };

        for dir in scan_dirs {
            if !dir.exists() {
                continue;
            }
            walk_files_bounded(&dir, 6, cancel, |path| {
                if !is_jsonl_or_zst(path) {
                    return;
                }
                let norm = normalize_fs_key(path);
                if indexed_files.contains(&norm) {
                    return;
                }
                indexed_files.insert(norm);
                index_codex_rollout_file(path, builder, cancel);
            });
        }
    }
    Ok(())
}

fn index_codex_sqlite(
    db_path: &Path,
    builder: &mut IndexBuilder,
    indexed_files: &mut HashSet<String>,
    cancel: &AtomicBool,
) -> Result<()> {
    let conn = open_sqlite_readonly(db_path)?;
    let mut cols = HashSet::new();
    if let Ok(mut pragma) = conn.prepare("PRAGMA table_info(threads)") {
        if let Ok(rows) = pragma.query_map([], |row| row.get::<_, String>(1)) {
            for col in rows.flatten() {
                cols.insert(col);
            }
        }
    }
    if !cols.contains("id") || !cols.contains("rollout_path") {
        return Ok(());
    }

    let title_expr = if cols.contains("title") && cols.contains("first_user_message") {
        "COALESCE(NULLIF(TRIM(title), ''), first_user_message, '')"
    } else if cols.contains("title") {
        "COALESCE(title, '')"
    } else if cols.contains("first_user_message") {
        "COALESCE(first_user_message, '')"
    } else {
        "''"
    };
    let created_expr = if cols.contains("created_at_ms") {
        "COALESCE(created_at_ms, created_at, 0)"
    } else if cols.contains("created_at") {
        "COALESCE(created_at, 0)"
    } else {
        "0"
    };
    let updated_expr = if cols.contains("updated_at_ms") {
        "COALESCE(updated_at_ms, updated_at, 0)"
    } else if cols.contains("updated_at") {
        "COALESCE(updated_at, 0)"
    } else {
        "0"
    };
    let cwd_expr = if cols.contains("cwd") {
        "COALESCE(cwd, '')"
    } else {
        "''"
    };
    let sql = format!(
        "SELECT id, rollout_path, {title_expr}, {created_expr}, {updated_expr}, {cwd_expr} FROM threads"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2).unwrap_or_default(),
            row.get::<_, i64>(3).unwrap_or(0),
            row.get::<_, i64>(4).unwrap_or(0),
            row.get::<_, String>(5).unwrap_or_default(),
        ))
    })?;

    for item in rows.flatten() {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let (raw_id, rollout_str, raw_title, raw_created, raw_updated, cwd) = item;
        let rollout_path = resolve_codex_rollout_path(db_path, Path::new(&rollout_str));
        let Some(rollout_path) = rollout_path else {
            continue;
        };
        indexed_files.insert(normalize_fs_key(&rollout_path));
        let (fs_created, fs_updated) = file_times_ms(&rollout_path);
        let created_at = if raw_created > 0 {
            normalize_epoch_ms(raw_created)
        } else {
            fs_created
        };
        let updated_at = if raw_updated > 0 {
            normalize_epoch_ms(raw_updated)
        } else {
            fs_updated
        };
        let title = derive_title(&raw_title, &raw_id);
        let id = format!("codex:{raw_id}");
        let cwd_opt = (!cwd.trim().is_empty()).then_some(cwd.as_str());
        builder.add_session(
            id,
            title.clone(),
            created_at,
            updated_at,
            1,
            ExternalSessionLocator::File {
                path: rollout_path,
                title,
                cwd: cwd_opt.map(str::to_owned),
                created_at,
                updated_at,
            },
        );
    }
    Ok(())
}

fn resolve_codex_rollout_path(db_path: &Path, rollout: &Path) -> Option<PathBuf> {
    if rollout.exists() {
        return Some(rollout.to_path_buf());
    }
    let zst = PathBuf::from(format!("{}.zst", rollout.display()));
    if zst.exists() {
        return Some(zst);
    }
    if let Some(codex_root) = db_path.parent().and_then(Path::parent) {
        let joined = codex_root.join(rollout);
        if joined.exists() {
            return Some(joined);
        }
    }
    None
}

fn index_codex_rollout_file(path: &Path, builder: &mut IndexBuilder, cancel: &AtomicBool) {
    let head = peek_jsonl_head(path, 36, 96 * 1024, cancel);
    let (fs_created, fs_updated) = file_times_ms(path);
    let mut session_id = file_stem_clean(path);
    let mut cwd: Option<String> = None;
    let mut first_prompt: Option<String> = None;
    let mut created_at = fs_created;

    for val in &head {
        let kind = val.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "session_meta" {
            if let Some(payload) = val.get("payload") {
                if let Some(id) = payload
                    .get("id")
                    .or_else(|| payload.get("session_id"))
                    .and_then(Value::as_str)
                {
                    session_id = id.to_owned();
                }
                if let Some(dir) = payload.get("cwd").and_then(Value::as_str) {
                    cwd = Some(dir.to_owned());
                }
                if let Some(ts) = parse_ts_ms(payload.get("timestamp")) {
                    created_at = ts;
                }
            }
        } else if kind == "response_item" && first_prompt.is_none() {
            if let Some(payload) = val.get("payload") {
                if payload.get("type").and_then(Value::as_str) == Some("message")
                    && payload.get("role").and_then(Value::as_str) == Some("user")
                {
                    if let Some(content) = payload.get("content") {
                        let text = extract_text_from_content_value(content);
                        if !is_synthetic_system_prompt(&text) {
                            first_prompt = Some(text);
                        }
                    }
                }
            }
        } else if kind == "event_msg" && first_prompt.is_none() {
            if let Some(payload) = val.get("payload") {
                if payload.get("type").and_then(Value::as_str) == Some("user_message") {
                    if let Some(msg) = payload.get("message").and_then(Value::as_str) {
                        if !is_synthetic_system_prompt(msg) {
                            first_prompt = Some(msg.to_owned());
                        }
                    }
                }
            }
        }
    }

    let id = format!("codex:{session_id}");
    if builder.contains_id(&id) {
        return;
    }
    let title = derive_title(first_prompt.as_deref().unwrap_or(""), &session_id);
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

pub fn load_codex_file(
    path: &Path,
    session_id: &str,
    fallback_title: &str,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let values = read_jsonl_values(path, cancel)?;
    let mut turns = TurnAssembler::default();
    let has_response_items = values
        .iter()
        .any(|v| v.get("type").and_then(Value::as_str) == Some("response_item"));

    for val in &values {
        let ts = parse_ts_ms(val.get("timestamp"));
        match val.get("type").and_then(Value::as_str).unwrap_or("") {
            "turn_context" => {
                if let Some(model) = val
                    .get("payload")
                    .and_then(|p| p.get("model"))
                    .and_then(Value::as_str)
                {
                    turns.set_model(model);
                }
            }
            "event_msg" => {
                let Some(payload) = val.get("payload") else {
                    continue;
                };
                match payload.get("type").and_then(Value::as_str).unwrap_or("") {
                    "token_count" => {
                        if let Some(info) = payload.get("info") {
                            let usage = info
                                .get("last_token_usage")
                                .or_else(|| info.get("total_token_usage"));
                            if let Some(u) = usage {
                                let input =
                                    u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0);
                                let output =
                                    u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0);
                                let total = u
                                    .get("total_tokens")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(input + output);
                                turns.set_usage(input, output, total);
                            }
                        }
                    }
                    "user_message" if !has_response_items => {
                        if let Some(m) = payload.get("message").and_then(Value::as_str) {
                            turns.push_user(m, ts);
                        }
                    }
                    "agent_message" if !has_response_items => {
                        if let Some(m) = payload.get("message").and_then(Value::as_str) {
                            turns.push_assistant(m, ts);
                        }
                    }
                    "agent_reasoning" if !has_response_items => {
                        if let Some(t) = payload.get("text").and_then(Value::as_str) {
                            turns.push_thinking(t, ts);
                        }
                    }
                    _ => {}
                }
            }
            "response_item" => {
                let Some(payload) = val.get("payload") else {
                    continue;
                };
                match payload.get("type").and_then(Value::as_str).unwrap_or("") {
                    "message" => {
                        let role = payload.get("role").and_then(Value::as_str).unwrap_or("");
                        let text = payload
                            .get("content")
                            .map(extract_text_from_content_value)
                            .unwrap_or_default();
                        match role {
                            "user" => turns.push_user(&text, ts),
                            "assistant" => turns.push_assistant(&text, ts),
                            _ => {}
                        }
                    }
                    "agent_message" => {
                        let text = payload
                            .get("content")
                            .or_else(|| payload.get("message"))
                            .map(extract_text_from_content_value)
                            .unwrap_or_default();
                        turns.push_assistant(&text, ts);
                    }
                    "reasoning" => {
                        if let Some(summary) = payload.get("summary").and_then(Value::as_array) {
                            for item in summary {
                                if let Some(t) = item
                                    .as_str()
                                    .or_else(|| item.get("text").and_then(Value::as_str))
                                {
                                    turns.push_thinking(t, ts);
                                }
                            }
                        } else if let Some(t) = payload.get("text").and_then(Value::as_str) {
                            turns.push_thinking(t, ts);
                        }
                    }
                    "function_call" | "custom_tool_call" => {
                        let call_id = payload
                            .get("call_id")
                            .or_else(|| payload.get("id"))
                            .and_then(Value::as_str);
                        let name = payload
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("tool");
                        let args = payload
                            .get("arguments")
                            .or_else(|| payload.get("input"))
                            .unwrap_or(&Value::Null);
                        turns.push_tool_call(
                            call_id,
                            name,
                            &summarize_tool_args(args),
                            None,
                            true,
                            None,
                            ts,
                        );
                    }
                    "local_shell_call" => {
                        let call_id = payload
                            .get("call_id")
                            .or_else(|| payload.get("id"))
                            .and_then(Value::as_str);
                        let summary = payload
                            .get("action")
                            .and_then(|a| a.get("command"))
                            .map(summarize_tool_args)
                            .unwrap_or_default();
                        turns.push_tool_call(call_id, "shell", &summary, None, true, None, ts);
                    }
                    "web_search_call" => {
                        let query = payload
                            .get("action")
                            .and_then(|a| a.get("query"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        turns.push_tool_call(None, "web_search", query, None, true, None, ts);
                    }
                    "function_call_output" | "custom_tool_call_output" => {
                        let call_id = payload.get("call_id").and_then(Value::as_str);
                        let (output_text, ok) = parse_codex_tool_output(payload.get("output"));
                        turns.attach_tool_result(call_id, &output_text, ok);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    Ok(turns.finish(session_id, fallback_title))
}

fn parse_codex_tool_output(raw: Option<&Value>) -> (String, bool) {
    let Some(val) = raw else {
        return (String::new(), true);
    };
    if let Some(s) = val.as_str() {
        if let Ok(parsed) = serde_json::from_str::<Value>(s) {
            if let Some(out) = parsed.get("output").and_then(Value::as_str) {
                let exit_code = parsed
                    .get("metadata")
                    .and_then(|m| m.get("exit_code"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                return (out.to_owned(), exit_code == 0);
            }
        }
        return (s.to_owned(), true);
    }
    (extract_text_from_content_value(val), true)
}

// ============================================================================
// 2. Claude Code (~/.claude)
// ============================================================================

pub fn discover_claude_code(
    roots: &[PathBuf],
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> Result<()> {
    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let target = if root.is_dir() && root.join("projects").is_dir() {
            root.join("projects")
        } else {
            root.clone()
        };
        walk_files_bounded(&target, 4, cancel, |path| {
            if !is_jsonl_or_zst(path) {
                return;
            }
            index_claude_code_file(path, builder, cancel);
        });
    }
    Ok(())
}

fn index_claude_code_file(path: &Path, builder: &mut IndexBuilder, cancel: &AtomicBool) {
    let head = peek_jsonl_head(path, 45, 128 * 1024, cancel);
    if head.is_empty() {
        return;
    }
    let (fs_created, fs_updated) = file_times_ms(path);
    let stem = file_stem_clean(path);
    let mut explicit_title: Option<String> = None;
    let mut first_user: Option<String> = None;
    let mut cwd: Option<String> = None;
    let mut created_at = fs_created;
    let mut has_message = false;

    for val in &head {
        if let Some(dir) = val.get("cwd").and_then(Value::as_str) {
            if cwd.is_none() && !dir.trim().is_empty() {
                cwd = Some(dir.to_owned());
            }
        }
        if created_at == fs_created {
            if let Some(ts) = parse_ts_ms(val.get("timestamp")) {
                created_at = ts;
            }
        }
        match val.get("type").and_then(Value::as_str).unwrap_or("") {
            "custom-title" => {
                if let Some(t) = val.get("customTitle").and_then(Value::as_str) {
                    if !t.trim().is_empty() {
                        explicit_title = Some(t.trim().to_owned());
                    }
                }
            }
            "ai-title" if explicit_title.is_none() => {
                if let Some(t) = val.get("aiTitle").and_then(Value::as_str) {
                    if !t.trim().is_empty() {
                        explicit_title = Some(t.trim().to_owned());
                    }
                }
            }
            "summary" if explicit_title.is_none() => {
                if let Some(t) = val.get("summary").and_then(Value::as_str) {
                    if !t.trim().is_empty() {
                        explicit_title = Some(t.trim().to_owned());
                    }
                }
            }
            "user" => {
                if val.get("isMeta").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                if let Some(content) = val.get("message").and_then(|m| m.get("content")) {
                    let text = extract_claude_user_text(content);
                    if !text.trim().is_empty() && !is_synthetic_system_prompt(&text) {
                        has_message = true;
                        if first_user.is_none() {
                            first_user = Some(text);
                        }
                    }
                }
            }
            "assistant" => {
                has_message = true;
            }
            _ => {}
        }
    }

    if !has_message && explicit_title.is_none() {
        return;
    }

    if cwd.is_none() {
        if let Some(parent_name) = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
        {
            cwd = Some(parent_name.to_owned());
        }
    }

    let title =
        explicit_title.unwrap_or_else(|| derive_title(first_user.as_deref().unwrap_or(""), &stem));
    let id = format!("claude:{stem}");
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

fn extract_claude_user_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| {
                let kind = item.get("type").and_then(Value::as_str).unwrap_or("text");
                if kind == "tool_result" {
                    None
                } else {
                    item.get("text").and_then(Value::as_str).map(str::to_owned)
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    }
}

pub fn load_claude_code_file(
    path: &Path,
    session_id: &str,
    fallback_title: &str,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let values = read_jsonl_values(path, cancel)?;
    let mut turns = TurnAssembler::default();
    let mut title_override: Option<String> = None;

    for val in &values {
        if val.get("isSidechain").and_then(Value::as_bool) == Some(true)
            || val.get("isMeta").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let ts = parse_ts_ms(val.get("timestamp"));
        match val.get("type").and_then(Value::as_str).unwrap_or("") {
            "custom-title" => {
                if let Some(t) = val.get("customTitle").and_then(Value::as_str) {
                    if !t.trim().is_empty() {
                        title_override = Some(t.trim().to_owned());
                    }
                }
            }
            "ai-title" if title_override.is_none() => {
                if let Some(t) = val.get("aiTitle").and_then(Value::as_str) {
                    if !t.trim().is_empty() {
                        title_override = Some(t.trim().to_owned());
                    }
                }
            }
            "user" => {
                let Some(content) = val.get("message").and_then(|m| m.get("content")) else {
                    continue;
                };
                if let Some(items) = content.as_array() {
                    let mut user_texts = Vec::new();
                    for item in items {
                        let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
                        if kind == "tool_result" {
                            let call_id = item.get("tool_use_id").and_then(Value::as_str);
                            let is_error = item
                                .get("is_error")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let out = item
                                .get("content")
                                .map(extract_text_from_content_value)
                                .unwrap_or_default();
                            turns.attach_tool_result(call_id, &out, !is_error);
                        } else if let Some(t) = item.get("text").and_then(Value::as_str) {
                            if !t.trim().is_empty() {
                                user_texts.push(t);
                            }
                        }
                    }
                    if !user_texts.is_empty() {
                        turns.push_user(&user_texts.join("\n\n"), ts);
                    }
                } else if let Some(s) = content.as_str() {
                    // 跳过本地 slash 命令空回显标签
                    if !s.trim().starts_with("<local-command-")
                        && !s.trim().starts_with("<command-name>")
                    {
                        turns.push_user(s, ts);
                    }
                }
            }
            "assistant" => {
                let Some(message) = val.get("message") else {
                    continue;
                };
                if let Some(model) = message.get("model").and_then(Value::as_str) {
                    turns.set_model(model);
                }
                if let Some(usage) = message.get("usage") {
                    let input = usage
                        .get("input_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        + usage
                            .get("cache_read_input_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                    let output = usage
                        .get("output_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    turns.set_usage(input, output, input + output);
                }
                if let Some(items) = message.get("content").and_then(Value::as_array) {
                    let mut texts = Vec::new();
                    for item in items {
                        match item.get("type").and_then(Value::as_str).unwrap_or("") {
                            "thinking" => {
                                if let Some(t) = item
                                    .get("thinking")
                                    .or_else(|| item.get("text"))
                                    .and_then(Value::as_str)
                                {
                                    turns.push_thinking(t, ts);
                                }
                            }
                            "tool_use" => {
                                let id = item.get("id").and_then(Value::as_str);
                                let name =
                                    item.get("name").and_then(Value::as_str).unwrap_or("tool");
                                let input = item.get("input").unwrap_or(&Value::Null);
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
                } else if let Some(s) = message.get("content").and_then(Value::as_str) {
                    turns.push_assistant(s, ts);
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
// 3. Grok Build (~/.grok)
// ============================================================================

pub fn discover_grok_build(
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
            index_grok_file(path, builder, cancel);
        });
    }
    Ok(())
}

fn index_grok_file(path: &Path, builder: &mut IndexBuilder, cancel: &AtomicBool) {
    let head = peek_jsonl_head(path, 36, 96 * 1024, cancel);
    if head.is_empty() {
        return;
    }
    let (fs_created, fs_updated) = file_times_ms(path);
    let session_folder = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let encoded_cwd = path
        .parent()
        .and_then(Path::parent)
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(percent_decode);
    let raw_id = if !session_folder.is_empty() && session_folder != "sessions" {
        session_folder.to_owned()
    } else {
        file_stem_clean(path)
    };

    let mut first_user: Option<String> = None;
    let mut created_at = fs_created;
    for val in &head {
        if created_at == fs_created {
            if let Some(ts) = parse_ts_ms(val.get("timestamp").or_else(|| val.get("created_at"))) {
                created_at = ts;
            }
        }
        let kind = val
            .get("type")
            .or_else(|| val.get("role"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if kind == "user" && first_user.is_none() {
            if val.get("synthetic_reason").is_some_and(|v| !v.is_null()) {
                continue;
            }
            if let Some(c) = val.get("content") {
                let text = extract_text_from_content_value(c);
                if !text.trim().is_empty() && !is_synthetic_system_prompt(&text) {
                    first_user = Some(text);
                }
            }
        }
    }

    let title = derive_title(first_user.as_deref().unwrap_or(""), &raw_id);
    let id = format!("grok:{raw_id}");
    builder.add_session(
        id,
        title.clone(),
        created_at,
        fs_updated,
        1,
        ExternalSessionLocator::File {
            path: path.to_path_buf(),
            title,
            cwd: encoded_cwd,
            created_at,
            updated_at: fs_updated,
        },
    );
}

pub fn load_grok_build_file(
    path: &Path,
    session_id: &str,
    fallback_title: &str,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let values = read_jsonl_values(path, cancel)?;
    let mut turns = TurnAssembler::default();

    for val in &values {
        let ts = parse_ts_ms(val.get("timestamp").or_else(|| val.get("created_at")));
        let kind = val
            .get("type")
            .or_else(|| val.get("role"))
            .and_then(Value::as_str)
            .unwrap_or("");
        match kind {
            "user" => {
                if val.get("synthetic_reason").is_some_and(|v| !v.is_null()) {
                    continue;
                }
                let text = val
                    .get("content")
                    .map(extract_text_from_content_value)
                    .unwrap_or_default();
                turns.push_user(&text, ts);
            }
            "reasoning" => {
                if let Some(summary) = val.get("summary").and_then(Value::as_array) {
                    for s in summary {
                        if let Some(t) =
                            s.as_str().or_else(|| s.get("text").and_then(Value::as_str))
                        {
                            turns.push_thinking(t, ts);
                        }
                    }
                } else if let Some(t) = val
                    .get("text")
                    .or_else(|| val.get("content"))
                    .and_then(Value::as_str)
                {
                    turns.push_thinking(t, ts);
                }
            }
            "assistant" => {
                if let Some(model) = val
                    .get("model_id")
                    .or_else(|| val.get("model"))
                    .and_then(Value::as_str)
                {
                    turns.set_model(model);
                }
                if let Some(tool_calls) = val.get("tool_calls").and_then(Value::as_array) {
                    for tc in tool_calls {
                        let id = tc
                            .get("id")
                            .or_else(|| tc.get("call_id"))
                            .and_then(Value::as_str);
                        let name = tc
                            .get("function")
                            .and_then(|f| f.get("name"))
                            .or_else(|| tc.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("tool");
                        let args = tc
                            .get("function")
                            .and_then(|f| f.get("arguments"))
                            .or_else(|| tc.get("arguments"))
                            .or_else(|| tc.get("input"))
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
            "tool_result" | "tool" => {
                let call_id = val
                    .get("tool_call_id")
                    .or_else(|| val.get("call_id"))
                    .or_else(|| val.get("id"))
                    .and_then(Value::as_str);
                let is_err = val
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let out = val
                    .get("content")
                    .or_else(|| val.get("output"))
                    .map(extract_text_from_content_value)
                    .unwrap_or_default();
                turns.attach_tool_result(call_id, &out, !is_err);
            }
            _ => {}
        }
    }

    Ok(turns.finish(session_id, fallback_title))
}

// ============================================================================
// 4. ZCode (~/.zcode)
// ============================================================================

pub fn discover_zcode(
    roots: &[PathBuf],
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> Result<()> {
    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let mut db_candidates = Vec::new();
        if root.is_file()
            && root
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| matches!(e, "sqlite" | "db" | "sqlite3"))
        {
            db_candidates.push(root.clone());
        } else {
            for rel in ["cli/db/db.sqlite", "db/db.sqlite", "db.sqlite"] {
                let p = root.join(rel);
                if p.is_file() {
                    db_candidates.push(p);
                }
            }
        }

        let mut found_in_db = false;
        for db_path in db_candidates {
            if index_zcode_sqlite(&db_path, builder, cancel).is_ok() && !builder.is_empty() {
                found_in_db = true;
            }
        }

        if !found_in_db {
            let rollout_dir = if root.is_dir() && root.join("cli/rollout").is_dir() {
                root.join("cli/rollout")
            } else {
                root.clone()
            };
            walk_files_bounded(&rollout_dir, 4, cancel, |path| {
                if !is_jsonl_or_zst(path) {
                    return;
                }
                let (created_at, updated_at) = file_times_ms(path);
                let stem = file_stem_clean(path);
                let head = peek_jsonl_head(path, 20, 64 * 1024, cancel);
                if head.is_empty() {
                    return;
                }
                let title = derive_title("", &stem);
                builder.add_session(
                    format!("zcode-file:{stem}"),
                    title.clone(),
                    created_at,
                    updated_at,
                    head.len() as i32,
                    ExternalSessionLocator::File {
                        path: path.to_path_buf(),
                        title,
                        cwd: None,
                        created_at,
                        updated_at,
                    },
                );
            });
        }
    }
    Ok(())
}

fn index_zcode_sqlite(
    db_path: &Path,
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> Result<()> {
    let conn = open_sqlite_readonly(db_path)?;
    let mut counts: HashMap<String, i32> = HashMap::new();
    if let Ok(mut cnt_stmt) =
        conn.prepare("SELECT session_id, COUNT(*) FROM message GROUP BY session_id")
    {
        if let Ok(rows) = cnt_stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i32>(1).unwrap_or(1)))
        }) {
            for (sid, cnt) in rows.flatten() {
                counts.insert(sid, cnt);
            }
        }
    }

    let mut stmt = conn.prepare(
        "SELECT id, COALESCE(directory, ''), COALESCE(title, ''), COALESCE(time_created, 0), COALESCE(time_updated, 0)
         FROM session
         WHERE time_deleted IS NULL
         ORDER BY time_updated DESC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1).unwrap_or_default(),
            row.get::<_, String>(2).unwrap_or_default(),
            row.get::<_, i64>(3).unwrap_or(0),
            row.get::<_, i64>(4).unwrap_or(0),
        ))
    })?;

    for item in rows.flatten() {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let (raw_id, directory, raw_title, raw_created, raw_updated) = item;
        let msg_count = counts.get(&raw_id).copied().unwrap_or(0);
        if msg_count == 0 && raw_title.trim().is_empty() {
            continue;
        }
        let created_at = normalize_epoch_ms(raw_created);
        let updated_at = normalize_epoch_ms(raw_updated).max(created_at);
        let title = derive_title(&raw_title, &raw_id);
        let dir_opt = (!directory.trim().is_empty()).then_some(directory.as_str());
        builder.add_session(
            format!("zcode:{raw_id}"),
            title.clone(),
            created_at,
            updated_at,
            msg_count.max(1),
            ExternalSessionLocator::ZCodeDb {
                db_path: db_path.to_path_buf(),
                session_id: raw_id,
                title,
                directory: dir_opt.map(str::to_owned),
                created_at,
                updated_at,
            },
        );
    }
    Ok(())
}

pub fn load_zcode_db_session(
    db_path: &Path,
    session_id: &str,
    raw_session_id: &str,
    fallback_title: &str,
    created_at: i64,
    updated_at: i64,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let conn = open_sqlite_readonly(db_path)?;

    let mut parts_by_msg: HashMap<String, Vec<Value>> = HashMap::new();
    {
        let mut part_stmt = conn.prepare(
            "SELECT message_id, data FROM part WHERE session_id = ?1 ORDER BY sequence ASC, time_created ASC",
        )?;
        let part_rows = part_stmt.query_map([raw_session_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for item in part_rows.flatten() {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            if let Ok(val) = serde_json::from_str::<Value>(&item.1) {
                parts_by_msg.entry(item.0).or_default().push(val);
            }
        }
    }

    let mut msg_stmt = conn.prepare(
        "SELECT id, COALESCE(time_created, 0), data FROM message WHERE session_id = ?1 ORDER BY sequence ASC, time_created ASC",
    )?;
    let msg_rows = msg_stmt.query_map([raw_session_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1).unwrap_or(0),
            row.get::<_, String>(2)?,
        ))
    })?;

    let mut turns = TurnAssembler::default();
    for item in msg_rows.flatten() {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let (msg_id, raw_ts, raw_json) = item;
        let ts = (raw_ts > 0).then(|| normalize_epoch_ms(raw_ts));
        let Ok(meta) = serde_json::from_str::<Value>(&raw_json) else {
            continue;
        };
        let role = meta.get("role").and_then(Value::as_str).unwrap_or("");
        if let Some(model) = meta
            .get("modelID")
            .or_else(|| meta.get("modelId"))
            .or_else(|| meta.get("model").and_then(|m| m.get("modelID")))
            .and_then(Value::as_str)
        {
            turns.set_model(model);
        }
        if let Some(tokens) = meta.get("tokens") {
            let input = tokens.get("input").and_then(Value::as_u64).unwrap_or(0);
            let output = tokens.get("output").and_then(Value::as_u64).unwrap_or(0)
                + tokens.get("reasoning").and_then(Value::as_u64).unwrap_or(0);
            turns.set_usage(input, output, input + output);
        }

        let parts = parts_by_msg.remove(&msg_id).unwrap_or_default();
        let mut text_segments = Vec::new();
        for part in &parts {
            match part.get("type").and_then(Value::as_str).unwrap_or("") {
                "text" => {
                    if let Some(t) = part.get("text").and_then(Value::as_str) {
                        if !t.trim().is_empty() {
                            text_segments.push(t.to_owned());
                        }
                    }
                }
                "reasoning" => {
                    if let Some(t) = part.get("text").and_then(Value::as_str) {
                        turns.push_thinking(t, ts);
                    }
                }
                "tool" => {
                    let tool_name = part
                        .get("tool")
                        .or_else(|| part.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("tool");
                    let call_id = part.get("callID").and_then(Value::as_str);
                    let state = part.get("state").unwrap_or(&Value::Null);
                    let status = state
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("completed");
                    let ok = status != "error" && status != "failed";
                    let summary = state
                        .get("title")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            summarize_tool_args(state.get("input").unwrap_or(&Value::Null))
                        });
                    let preview = state
                        .get("output")
                        .or_else(|| state.get("error"))
                        .map(extract_text_from_content_value);
                    turns.push_tool_call(
                        call_id,
                        tool_name,
                        &summary,
                        preview.as_deref(),
                        ok,
                        None,
                        ts,
                    );
                }
                _ => {}
            }
        }

        let joined = text_segments.join("\n\n");
        if role == "user" {
            turns.push_user(&joined, ts);
        } else if role == "assistant" {
            turns.push_assistant(&joined, ts);
        }
    }

    let mut conv = turns.finish(session_id, fallback_title);
    if conv.created_at <= 0 {
        conv.created_at = created_at;
    }
    if conv.updated_at <= 0 {
        conv.updated_at = updated_at.max(conv.created_at);
    }
    Ok(conv)
}

pub fn load_zcode_rollout_file(
    path: &Path,
    session_id: &str,
    fallback_title: &str,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let values = read_jsonl_values(path, cancel)?;
    let mut turns = TurnAssembler::default();
    for val in &values {
        let ts = parse_ts_ms(val.get("timestamp").or_else(|| val.get("time")));
        if let Some(req) = val.get("request") {
            if let Some(msgs) = req.get("messages").and_then(Value::as_array) {
                if let Some(last_user) = msgs
                    .iter()
                    .rev()
                    .find(|m| m.get("role").and_then(Value::as_str) == Some("user"))
                {
                    let text = last_user
                        .get("content")
                        .map(extract_text_from_content_value)
                        .unwrap_or_default();
                    let cleaned = clean_user_prompt(&text);
                    turns.push_user(&cleaned, ts);
                }
            }
        }
        if let Some(resp) = val.get("response") {
            let text = resp
                .get("content")
                .or_else(|| resp.get("text"))
                .map(extract_text_from_content_value)
                .unwrap_or_default();
            turns.push_assistant(&text, ts);
        }
    }
    Ok(turns.finish(session_id, fallback_title))
}

// ============================================================================
// Helpers
// ============================================================================

pub(super) fn is_jsonl_or_zst(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    name.ends_with(".jsonl") || name.ends_with(".jsonl.zst") || name.ends_with(".jsonl.zstd")
}

pub(super) fn file_stem_clean(path: &Path) -> String {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("session");
    for suffix in [".jsonl.zstd", ".jsonl.zst", ".jsonl", ".json", ".log"] {
        if let Some(stripped) = name.strip_suffix(suffix) {
            return stripped.to_owned();
        }
    }
    name.to_owned()
}

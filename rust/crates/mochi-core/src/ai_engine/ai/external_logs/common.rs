use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use super::ExternalSessionLocator;
use crate::ai::session::{AiConversation, AiProject, AiSessionMeta, AiStoredMessage};

const MAX_RAW_FILE_BYTES: usize = 64 * 1024 * 1024;
const MAX_DECODED_BYTES: usize = 96 * 1024 * 1024;
const MAX_TOOL_PREVIEW_CHARS: usize = 2400;

pub fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

pub fn expand_single_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut expanded = trimmed.to_owned();
    if expanded == "~" {
        if let Some(home) = user_home_dir() {
            return Some(home);
        }
    } else if let Some(rest) = expanded
        .strip_prefix("~/")
        .or_else(|| expanded.strip_prefix("~\\"))
    {
        if let Some(home) = user_home_dir() {
            return Some(home.join(rest));
        }
    }

    for (token, env_key) in [
        ("%USERPROFILE%", "USERPROFILE"),
        ("%APPDATA%", "APPDATA"),
        ("%LOCALAPPDATA%", "LOCALAPPDATA"),
        ("$HOME", "HOME"),
    ] {
        if expanded.len() >= token.len() && expanded[..token.len()].eq_ignore_ascii_case(token) {
            if let Some(base) = std::env::var_os(env_key).or_else(|| {
                if env_key == "HOME" {
                    std::env::var_os("USERPROFILE")
                } else {
                    None
                }
            }) {
                let suffix = expanded[token.len()..]
                    .trim_start_matches('/')
                    .trim_start_matches('\\');
                expanded = if suffix.is_empty() {
                    PathBuf::from(base).to_string_lossy().into_owned()
                } else {
                    PathBuf::from(base)
                        .join(suffix)
                        .to_string_lossy()
                        .into_owned()
                };
            }
        }
    }
    Some(PathBuf::from(expanded))
}

/// 解析用户填写的单个或以 `;` 分隔的多个路径。
pub fn expand_user_paths(raw: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for part in raw.split([';', '\n']) {
        if let Some(path) = expand_single_path(part) {
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

pub fn is_zstd_path(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    name.ends_with(".zst") || name.ends_with(".zstd")
}

fn is_zstd_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[..4] == [0x28, 0xB5, 0x2F, 0xFD]
}

pub fn decode_zstd_bytes(raw: &[u8], max_out: usize, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut cursor = raw;
    let mut frame_decoder = ruzstd::decoding::FrameDecoder::new();
    let mut buf = [0u8; 32 * 1024];

    while !cursor.is_empty() && out.len() < max_out {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        // 处理 Zstandard skippable frame（0x184D2A50..=0x184D2A5F + 4 字节小端长度）
        if cursor.len() >= 8 {
            let magic = u32::from_le_bytes([cursor[0], cursor[1], cursor[2], cursor[3]]);
            if (0x184D_2A50..=0x184D_2A5F).contains(&magic) {
                let skip_len =
                    u32::from_le_bytes([cursor[4], cursor[5], cursor[6], cursor[7]]) as usize;
                let total = 8usize.saturating_add(skip_len);
                if cursor.len() < total {
                    break;
                }
                cursor = &cursor[total..];
                continue;
            }
        }

        let mut stream = match ruzstd::decoding::StreamingDecoder::new_with_decoder(
            &mut cursor,
            &mut frame_decoder,
        ) {
            Ok(s) => s,
            Err(err) => {
                if !out.is_empty() {
                    // 截断读取前缀（peek）时末尾帧不完整属于预期情况，保留已解码内容。
                    break;
                }
                bail!("zstd header decode failed: {err}");
            }
        };

        loop {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let remaining = max_out.saturating_sub(out.len());
            if remaining == 0 {
                break;
            }
            let to_read = buf.len().min(remaining);
            match stream.read(&mut buf[..to_read]) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(err) => {
                    if !out.is_empty() {
                        return Ok(out);
                    }
                    bail!("zstd block decode failed: {err}");
                }
            }
        }
    }
    Ok(out)
}

pub fn read_text_limited(path: &Path, max_out: usize, cancel: &AtomicBool) -> Result<String> {
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    let file = File::open(path).with_context(|| format!("无法打开日志文件 {}", path.display()))?;
    let raw_cap = if is_zstd_path(path) {
        max_out.clamp(64 * 1024, MAX_RAW_FILE_BYTES)
    } else {
        max_out.min(MAX_RAW_FILE_BYTES)
    };
    let mut raw = Vec::new();
    file.take(raw_cap as u64).read_to_end(&mut raw)?;
    if is_zstd_path(path) || is_zstd_magic(&raw) {
        let decoded = decode_zstd_bytes(&raw, max_out.min(MAX_DECODED_BYTES), cancel)?;
        Ok(String::from_utf8_lossy(&decoded).into_owned())
    } else {
        Ok(String::from_utf8_lossy(&raw).into_owned())
    }
}

pub fn peek_jsonl_head(
    path: &Path,
    max_lines: usize,
    max_bytes: usize,
    cancel: &AtomicBool,
) -> Vec<Value> {
    let Ok(text) = read_text_limited(path, max_bytes, cancel) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
            out.push(val);
            if out.len() >= max_lines {
                break;
            }
        }
    }
    out
}

pub fn read_jsonl_values(path: &Path, cancel: &AtomicBool) -> Result<Vec<Value>> {
    let text = read_text_limited(path, MAX_DECODED_BYTES, cancel)?;
    let trimmed_all = text.trim();
    if trimmed_all.starts_with('[') {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(trimmed_all) {
            return Ok(items);
        }
    }
    let mut values = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        if idx % 256 == 0 && cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            values.push(value);
        }
    }
    if values.is_empty() && trimmed_all.starts_with('{') {
        if let Ok(single) = serde_json::from_str::<Value>(trimmed_all) {
            values.push(single);
        }
    }
    Ok(values)
}

pub fn open_sqlite_readonly(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if let Ok(conn) = Connection::open_with_flags(path, flags) {
        let _ = conn.busy_timeout(std::time::Duration::from_millis(800));
        return Ok(conn);
    }
    let normalized = crate::paths::forward_slash_path(path);
    let uri = format!("file:{normalized}?mode=ro&immutable=1");
    let conn = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI,
    )
    .with_context(|| format!("无法以只读模式打开数据库 {}", path.display()))?;
    Ok(conn)
}

pub fn file_times_ms(path: &Path) -> (i64, i64) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(crate::jstime::system_time_millis)
        .unwrap_or(0);
    let created = meta
        .created()
        .ok()
        .and_then(crate::jstime::system_time_millis)
        .unwrap_or(modified);
    (created, modified.max(created))
}

pub fn normalize_epoch_ms(raw: i64) -> i64 {
    if raw <= 0 {
        0
    } else if raw < 100_000_000_000 {
        // 秒级时间戳转毫秒
        raw.saturating_mul(1000)
    } else if raw > 100_000_000_000_000 {
        // 微秒级时间戳转毫秒
        raw / 1000
    } else {
        raw
    }
}

pub fn parse_iso_ms(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(num) = s.parse::<i64>() {
        return Some(normalize_epoch_ms(num));
    }
    if let Ok(float_num) = s.parse::<f64>() {
        if float_num.is_finite() && float_num > 0.0 {
            return Some(if float_num < 100_000_000_000.0 {
                (float_num * 1000.0) as i64
            } else {
                float_num as i64
            });
        }
    }
    if let Some(millis) = crate::jstime::try_parse_millis(s) {
        return Some(millis);
    }
    if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S") {
        return Some(naive.and_utc().timestamp_millis());
    }
    None
}

pub fn parse_ts_ms(val: Option<&Value>) -> Option<i64> {
    let val = val?;
    if let Some(n) = val.as_i64() {
        return (n > 0).then(|| normalize_epoch_ms(n));
    }
    if let Some(f) = val.as_f64() {
        if f.is_finite() && f > 0.0 {
            return Some(if f < 100_000_000_000.0 {
                (f * 1000.0) as i64
            } else {
                f as i64
            });
        }
    }
    if let Some(s) = val.as_str() {
        return parse_iso_ms(s);
    }
    None
}

pub fn percent_decode(input: &str) -> String {
    crate::mochi_url::percent_decode(input)
}

fn extract_between_tags<'a>(text: &'a str, open_tag: &str, close_tag: &str) -> Option<&'a str> {
    let start = text.find(open_tag)? + open_tag.len();
    let rest = &text[start..];
    let end = rest.find(close_tag)?;
    Some(rest[..end].trim())
}

fn strip_tag_block(mut text: String, open_tag: &str, close_tag: &str) -> String {
    while let Some(start) = text.find(open_tag) {
        if let Some(rel_end) = text[start..].find(close_tag) {
            let end = start + rel_end + close_tag.len();
            text.replace_range(start..end, "");
        } else {
            break;
        }
    }
    text
}

/// 清理不同 Agent 在用户消息外部包裹的系统提示标签，保留真实用户输入。
pub fn clean_user_prompt(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(inner) = extract_between_tags(trimmed, "<USER_REQUEST>", "</USER_REQUEST>") {
        return inner.to_owned();
    }
    if let Some(inner) = extract_between_tags(trimmed, "<user_query>", "</user_query>") {
        return inner.to_owned();
    }
    let mut cleaned = trimmed.to_owned();
    for (open_tag, close_tag) in [
        ("<ADDITIONAL_METADATA>", "</ADDITIONAL_METADATA>"),
        ("<CONTEXT_SUMMARY>", "</CONTEXT_SUMMARY>"),
        ("<SYSTEM_MESSAGE>", "</SYSTEM_MESSAGE>"),
        ("<environment_context>", "</environment_context>"),
        ("<permissions instructions>", "</permissions instructions>"),
        ("<collaboration_mode>", "</collaboration_mode>"),
    ] {
        cleaned = strip_tag_block(cleaned, open_tag, close_tag);
    }
    cleaned.trim().to_owned()
}

pub fn is_synthetic_system_prompt(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() {
        return true;
    }
    if t.starts_with("# AGENTS.md instructions")
        || t.starts_with("<environment_context>") && !t.contains("</environment_context>\n")
        || t.starts_with("<permissions instructions>")
        || t.starts_with("<INSTRUCTIONS>")
    {
        let cleaned = clean_user_prompt(t);
        if cleaned.is_empty() || cleaned.starts_with("# AGENTS.md instructions") {
            return true;
        }
    }
    false
}

pub fn derive_title(candidate: &str, fallback: &str) -> String {
    let cleaned = clean_user_prompt(candidate);
    for line in cleaned.lines() {
        let line = line
            .trim()
            .trim_start_matches('#')
            .trim_start_matches('>')
            .trim();
        if line.is_empty() {
            continue;
        }
        let count = line.chars().count();
        return if count > 56 {
            let head: String = crate::text_util::truncate_chars(line, 56).to_owned();
            format!("{head}…")
        } else {
            line.to_owned()
        };
    }
    if fallback.trim().is_empty() {
        "未命名会话".to_owned()
    } else {
        fallback.trim().to_owned()
    }
}

pub fn format_project_label(raw_cwd: &str) -> Option<(String, String)> {
    let trimmed = raw_cwd.trim();
    if trimmed.is_empty() {
        return None;
    }
    let decoded = if trimmed.contains('%') {
        percent_decode(trimmed)
    } else {
        trimmed.to_owned()
    };
    let normalized = decoded
        .trim_start_matches("file:///")
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_owned();
    if normalized.is_empty() {
        return None;
    }
    let key = normalized.to_lowercase();
    let leaf = normalized
        .rsplit('\\')
        .find(|seg| !seg.is_empty())
        .unwrap_or(normalized.as_str());
    let label = if leaf.len() <= 2 && normalized.len() > 3 {
        normalized.clone()
    } else {
        leaf.to_owned()
    };
    Some((key, label))
}

pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    crate::text_util::truncate_with_ellipsis(text.trim(), max_chars, "\n…")
}

pub fn summarize_tool_args(args: &Value) -> String {
    match args {
        Value::Null => String::new(),
        Value::String(s) => {
            if let Ok(parsed) = serde_json::from_str::<Value>(s) {
                return summarize_tool_args(&parsed);
            }
            first_line_compact(s, 96)
        }
        Value::Object(map) => {
            for preferred in [
                "command",
                "cmd",
                "CommandLine",
                "file_path",
                "path",
                "Path",
                "filePath",
                "target_file",
                "pattern",
                "query",
                "url",
                "description",
                "toolSummary",
            ] {
                if let Some(val) = map.get(preferred) {
                    if let Some(s) = val.as_str() {
                        let compact = first_line_compact(s, 96);
                        if !compact.is_empty() {
                            return compact;
                        }
                    }
                }
            }
            let joined = map
                .iter()
                .take(3)
                .map(|(k, v)| match v {
                    Value::String(s) => format!("{k}: {}", first_line_compact(s, 40)),
                    _ => format!("{k}: {}", first_line_compact(&v.to_string(), 40)),
                })
                .collect::<Vec<_>>()
                .join(", ");
            first_line_compact(&joined, 96)
        }
        other => first_line_compact(&other.to_string(), 96),
    }
}

fn first_line_compact(s: &str, max_chars: usize) -> String {
    let single = s
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if single.chars().count() <= max_chars {
        single
    } else {
        let head: String = crate::text_util::truncate_chars(&single, max_chars).to_owned();
        format!("{head}…")
    }
}

pub fn extract_text_from_content_value(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut parts = Vec::new();
            for item in items {
                match item {
                    Value::String(s) => {
                        if !s.trim().is_empty() {
                            parts.push(s.clone());
                        }
                    }
                    Value::Object(map) => {
                        let kind = map.get("type").and_then(Value::as_str).unwrap_or("text");
                        if matches!(kind, "text" | "input_text" | "output_text" | "markdown") {
                            if let Some(t) = map
                                .get("text")
                                .or_else(|| map.get("content"))
                                .and_then(Value::as_str)
                            {
                                if !t.trim().is_empty() {
                                    parts.push(t.to_owned());
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            parts.join("\n\n")
        }
        Value::Object(map) => map
            .get("text")
            .or_else(|| map.get("content"))
            .map(extract_text_from_content_value)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// 扫描阶段聚合项目分组与去重后的会话列表。
#[derive(Default)]
pub struct IndexBuilder {
    project_by_key: HashMap<String, String>,
    projects: Vec<AiProject>,
    seen_ids: HashSet<String>,
    sessions: Vec<AiSessionMeta>,
    locators: HashMap<String, ExternalSessionLocator>,
}

impl IndexBuilder {
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    pub fn contains_id(&self, id: &str) -> bool {
        self.seen_ids.contains(id)
    }

    pub fn register_project(&mut self, cwd: Option<&str>, ts: i64) -> Option<String> {
        let raw = cwd?;
        let (key, label) = format_project_label(raw)?;
        if let Some(existing) = self.project_by_key.get(&key) {
            return Some(existing.clone());
        }
        let id = format!("ext-proj-{}", self.projects.len() + 1);
        self.project_by_key.insert(key, id.clone());
        self.projects.push(AiProject {
            id: id.clone(),
            name: label,
            color: None,
            order: self.projects.len() as i64,
            expanded: true,
            created_at: ts,
            updated_at: ts,
            system_prompt: String::new(),
        });
        Some(id)
    }

    pub fn add_session(
        &mut self,
        id: String,
        title: String,
        created_at: i64,
        updated_at: i64,
        message_count: i32,
        locator: ExternalSessionLocator,
    ) {
        if id.trim().is_empty() || self.seen_ids.contains(&id) {
            return;
        }
        let updated = updated_at.max(created_at);
        let created = if created_at > 0 { created_at } else { updated };
        let project_id = self.register_project(locator.cwd(), updated);
        self.seen_ids.insert(id.clone());
        self.sessions.push(AiSessionMeta {
            id: id.clone(),
            title: if title.trim().is_empty() {
                "未命名会话".to_owned()
            } else {
                title
            },
            created_at: created,
            updated_at: updated,
            project_id,
            pinned: false,
            color: None,
            order: 0,
            message_count: message_count.max(1),
        });
        self.locators.insert(id, locator);
    }

    pub fn finish(
        mut self,
    ) -> (
        Vec<AiProject>,
        Vec<AiSessionMeta>,
        HashMap<String, ExternalSessionLocator>,
    ) {
        self.sessions.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        for (idx, session) in self.sessions.iter_mut().enumerate() {
            session.order = idx as i64;
        }
        (self.projects, self.sessions, self.locators)
    }
}

#[derive(Debug, Clone)]
enum PendingStep {
    Thinking(String),
    Tool {
        call_id: Option<String>,
        name: String,
        ok: bool,
        summary: String,
        result_preview: Option<String>,
        duration_ms: Option<u64>,
    },
}

/// 将任意外部 Agent 事件流折叠为墨池标准的 `user` / `assistant` 消息与 `trace` 轨迹卡。
#[derive(Default)]
pub struct TurnAssembler {
    messages: Vec<AiStoredMessage>,
    pending_steps: Vec<PendingStep>,
    pending_model: Option<String>,
    pending_tokens: Option<(u64, u64, u64)>,
    pending_ts: Option<i64>,
    /// 记录已落入 `messages[msg_idx].trace[step_idx]` 的工具调用，便于后续行的 `tool_result` 回填结果预览。
    committed_tools: HashMap<String, (usize, usize)>,
    first_ts: Option<i64>,
    last_ts: Option<i64>,
    inferred_title: Option<String>,
}

impl TurnAssembler {
    fn note_ts(&mut self, ts: Option<i64>) {
        if let Some(t) = ts.filter(|t| *t > 0) {
            self.first_ts = Some(self.first_ts.map_or(t, |prev| prev.min(t)));
            self.last_ts = Some(self.last_ts.map_or(t, |prev| prev.max(t)));
        }
    }

    pub fn set_model(&mut self, model: impl Into<String>) {
        let m = model.into();
        if !m.trim().is_empty() {
            self.pending_model = Some(m.trim().to_owned());
        }
    }

    pub fn set_usage(&mut self, prompt: u64, completion: u64, total: u64) {
        let computed = if total > 0 {
            total
        } else {
            prompt.saturating_add(completion)
        };
        if computed > 0 {
            self.pending_tokens = Some((prompt, completion, computed));
        }
    }

    pub fn push_thinking(&mut self, text: &str, ts: Option<i64>) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        self.note_ts(ts);
        if self.pending_ts.is_none() {
            self.pending_ts = ts;
        }
        if let Some(PendingStep::Thinking(prev)) = self.pending_steps.last_mut() {
            prev.push_str("\n\n");
            prev.push_str(trimmed);
        } else {
            self.pending_steps
                .push(PendingStep::Thinking(trimmed.to_owned()));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_tool_call(
        &mut self,
        call_id: Option<&str>,
        name: &str,
        summary: &str,
        result_preview: Option<&str>,
        ok: bool,
        duration_ms: Option<u64>,
        ts: Option<i64>,
    ) {
        self.note_ts(ts);
        if self.pending_ts.is_none() {
            self.pending_ts = ts;
        }
        let tool_name = if name.trim().is_empty() {
            "tool"
        } else {
            name.trim()
        };
        self.pending_steps.push(PendingStep::Tool {
            call_id: call_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            name: tool_name.to_owned(),
            ok,
            summary: summary.trim().to_owned(),
            result_preview: result_preview
                .map(|s| truncate_chars(s, MAX_TOOL_PREVIEW_CHARS))
                .filter(|s| !s.is_empty()),
            duration_ms,
        });
    }

    pub fn attach_tool_result(&mut self, call_id: Option<&str>, output: &str, ok: bool) {
        let preview = truncate_chars(output, MAX_TOOL_PREVIEW_CHARS);
        if let Some(cid) = call_id.map(str::trim).filter(|s| !s.is_empty()) {
            for step in self.pending_steps.iter_mut().rev() {
                if let PendingStep::Tool {
                    call_id: Some(existing_id),
                    ok: step_ok,
                    result_preview,
                    ..
                } = step
                {
                    if existing_id == cid {
                        *step_ok = ok;
                        if !preview.is_empty() {
                            *result_preview = Some(preview);
                        }
                        return;
                    }
                }
            }
            if let Some(&(msg_idx, trace_idx)) = self.committed_tools.get(cid) {
                if let Some(msg) = self.messages.get_mut(msg_idx) {
                    if let Some(mut trace) = msg.get("trace").and_then(Value::as_array).cloned() {
                        if let Some(Value::Object(map)) = trace.get_mut(trace_idx) {
                            map.insert("ok".to_owned(), json!(ok));
                            if !preview.is_empty() {
                                map.insert("resultPreview".to_owned(), json!(preview));
                            }
                            msg.set("trace", Value::Array(trace));
                            return;
                        }
                    }
                }
            }
        }
        // 没有 call_id 时回填最近一条尚未带结果的待提交工具调用
        for step in self.pending_steps.iter_mut().rev() {
            if let PendingStep::Tool {
                ok: step_ok,
                result_preview,
                ..
            } = step
            {
                if result_preview.is_none() {
                    *step_ok = ok;
                    if !preview.is_empty() {
                        *result_preview = Some(preview);
                    }
                    return;
                }
            }
        }
    }

    pub fn flush_pending_as_assistant(&mut self) {
        if self.pending_steps.is_empty() {
            return;
        }
        let ts = self.pending_ts.or(self.last_ts);
        self.emit_assistant_internal("", ts);
    }

    pub fn push_user(&mut self, raw_content: &str, ts: Option<i64>) {
        if is_synthetic_system_prompt(raw_content) {
            return;
        }
        let cleaned = clean_user_prompt(raw_content);
        if cleaned.is_empty() {
            return;
        }
        self.flush_pending_as_assistant();
        self.note_ts(ts);
        if self.inferred_title.is_none() {
            self.inferred_title = Some(derive_title(&cleaned, ""));
        }
        let msg_idx = self.messages.len();
        let mut msg = AiStoredMessage::new("user", &cleaned);
        msg.set("id", json!(format!("ext-msg-{msg_idx}")));
        msg.set("timestamp", json!(ts.or(self.last_ts).unwrap_or(0)));
        self.messages.push(msg);
    }

    pub fn push_assistant(&mut self, content: &str, ts: Option<i64>) {
        let trimmed = content.trim();
        if trimmed.is_empty() && self.pending_steps.is_empty() {
            return;
        }
        self.note_ts(ts);
        self.emit_assistant_internal(trimmed, ts);
    }

    fn emit_assistant_internal(&mut self, content: &str, ts: Option<i64>) {
        let msg_idx = self.messages.len();
        let mut msg = AiStoredMessage::new("assistant", content);
        msg.set("id", json!(format!("ext-msg-{msg_idx}")));
        let stamp = ts.or(self.pending_ts).or(self.last_ts).unwrap_or(0);
        msg.set("timestamp", json!(stamp));

        if let Some(model) = &self.pending_model {
            msg.set("model", json!(model));
        }
        if let Some((prompt, completion, total)) = self.pending_tokens.take() {
            msg.set(
                "usage",
                json!({
                    "prompt_tokens": prompt,
                    "completion_tokens": completion,
                    "total_tokens": total,
                }),
            );
        }

        if !self.pending_steps.is_empty() {
            let mut trace = Vec::with_capacity(self.pending_steps.len());
            for step in self.pending_steps.drain(..) {
                let trace_idx = trace.len();
                match step {
                    PendingStep::Thinking(text) => {
                        trace.push(json!({
                            "kind": "thinking",
                            "text": text,
                        }));
                    }
                    PendingStep::Tool {
                        call_id,
                        name,
                        ok,
                        summary,
                        result_preview,
                        duration_ms,
                    } => {
                        let mut obj = serde_json::Map::new();
                        obj.insert("kind".into(), json!("tool"));
                        obj.insert("name".into(), json!(name));
                        obj.insert("ok".into(), json!(ok));
                        obj.insert("durationMs".into(), json!(duration_ms.unwrap_or(0)));
                        obj.insert("summary".into(), json!(summary));
                        if let Some(preview) = result_preview {
                            obj.insert("resultPreview".into(), json!(preview));
                        }
                        if let Some(cid) = call_id {
                            self.committed_tools.insert(cid, (msg_idx, trace_idx));
                        }
                        trace.push(Value::Object(obj));
                    }
                }
            }
            msg.set("trace", Value::Array(trace));
        }

        self.pending_ts = None;
        self.messages.push(msg);
    }

    pub fn finish(mut self, session_id: &str, fallback_title: &str) -> AiConversation {
        self.flush_pending_as_assistant();
        let title = if !fallback_title.trim().is_empty() && fallback_title.trim() != "未命名会话"
        {
            fallback_title.trim().to_owned()
        } else {
            self.inferred_title
                .unwrap_or_else(|| derive_title("", fallback_title))
        };
        let created_at = self.first_ts.unwrap_or(0);
        let updated_at = self.last_ts.unwrap_or(created_at);
        AiConversation {
            id: session_id.to_owned(),
            title,
            created_at,
            updated_at,
            messages: self.messages,
        }
    }
}

/// 受控深度遍历目录，跳过 `node_modules` / `.git` / `Cache` 等无关重目录。
pub fn walk_files_bounded(
    root: &Path,
    max_depth: usize,
    cancel: &AtomicBool,
    mut visit: impl FnMut(&Path),
) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    if root.is_file() {
        visit(root);
        return;
    }
    fn recurse(
        dir: &Path,
        depth: usize,
        max_depth: usize,
        cancel: &AtomicBool,
        visit: &mut dyn FnMut(&Path),
    ) {
        if depth > max_depth || cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if matches!(
                    name_str.as_ref(),
                    "node_modules"
                        | ".git"
                        | "Cache"
                        | "Code Cache"
                        | "GPUCache"
                        | "DawnCache"
                        | "blob_storage"
                        | "subagents"
                ) {
                    continue;
                }
                recurse(&path, depth + 1, max_depth, cancel, visit);
            } else if ft.is_file() {
                visit(&path);
            }
        }
    }
    recurse(root, 0, max_depth, cancel, &mut visit);
}

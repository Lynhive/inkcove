//! Inkcove MCP Server（JSON-RPC 2.0 over stdio）与外部客户端配置同步。
//! 外部 Agent 的全文写入与局部补丁统一进入 `.mochi/ai-agent/inbox.json` 审批队列。
use crate::paths::strip_verbatim_prefix;

mod client_config;
#[cfg(test)]
mod tests;

pub use client_config::{configure_external_mcp_clients, configure_external_mcp_clients_in_home};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};

use crate::ai::agent_inbox::AgentInboxService;
use crate::ai::permission::{AiPermissionService, AiToolAction};
use crate::document_range::{
    apply_document_edit, hash_text, line_count, line_range_text, normalize_text,
    PendingDocumentEdit,
};

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i64,
    message: String,
}

struct ResolvedWorkspaceFile {
    full: PathBuf,
    abs_agent_path: String,
    rel_display: String,
}

pub struct McpServer {
    workspace: PathBuf,
}

impl McpServer {
    pub fn new(workspace: impl Into<PathBuf>) -> Self {
        Self {
            workspace: workspace.into(),
        }
    }

    pub fn handle_line(&self, line: &str) -> Option<String> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let resp = JsonRpcResponse {
                    jsonrpc: "2.0",
                    id: Value::Null,
                    result: None,
                    error: Some(JsonRpcError {
                        code: -32700,
                        message: format!("Parse error: {e}"),
                    }),
                };
                return serde_json::to_string(&resp).ok();
            }
        };

        // Notifications without `id` do not receive a response.
        let id = req.id?;

        let outcome = self.dispatch(&req.method, &req.params);
        let resp = match outcome {
            Ok(result) => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: Some(result),
                error: None,
            },
            Err(err) => JsonRpcResponse {
                jsonrpc: "2.0",
                id,
                result: None,
                error: Some(JsonRpcError {
                    code: -32603,
                    message: err.to_string(),
                }),
            },
        };
        serde_json::to_string(&resp).ok()
    }

    fn dispatch(&self, method: &str, params: &Value) -> Result<Value> {
        match method {
            "initialize" => Ok(json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {},
                    "resources": {}
                },
                "serverInfo": {
                    "name": "inkcove-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({
                "tools": [
                    {
                        "name": "inkcove_search_notes",
                        "description": "Search visible Markdown notes in the Inkcove workspace.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "query": { "type": "string", "description": "Search keyword" },
                                "limit": { "type": "integer", "default": 10 }
                            },
                            "required": ["query"]
                        }
                    },
                    {
                        "name": "inkcove_read_note",
                        "description": "Read a visible note from the Inkcove workspace by relative path, optionally slicing a 1-based line range or showing line numbers.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string", "description": "Relative path inside workspace" },
                                "start_line": { "type": "integer", "description": "Optional 1-based start line (inclusive)" },
                                "end_line": { "type": "integer", "description": "Optional 1-based end line (inclusive)" },
                                "with_line_numbers": { "type": "boolean", "default": false, "description": "Prefix each returned line with its 1-based line number" }
                            },
                            "required": ["path"]
                        }
                    },
                    {
                        "name": "inkcove_propose_write",
                        "description": "Queue a proposal to create a new note or replace an entire note in the Inkcove approval inbox (`.mochi/ai-agent/inbox.json`).",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string", "description": "Relative path inside workspace" },
                                "content": { "type": "string", "description": "Proposed full document content" },
                                "reason": { "type": "string", "description": "Short rationale shown on the Inkcove approval card" }
                            },
                            "required": ["path", "content"]
                        }
                    },
                    {
                        "name": "inkcove_propose_patch",
                        "description": "Queue a line-range replacement, unique snippet replacement, or end-of-file append in the Inkcove approval inbox (`.mochi/ai-agent/inbox.json`).",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "path": { "type": "string", "description": "Relative path of an existing note inside workspace" },
                                "new_text": { "type": "string", "description": "Replacement lines or text to append" },
                                "start_line": { "type": "integer", "description": "1-based start line (inclusive) for line-range replacement" },
                                "end_line": { "type": "integer", "description": "1-based end line (inclusive); defaults to start_line when start_line is provided" },
                                "old_text": { "type": "string", "description": "Unique target snippet to replace (when start_line is omitted), or expected current text of start_line..=end_line for optimistic concurrency" },
                                "append": { "type": "boolean", "default": false, "description": "Set true to append new_text to the end of the note without needing line numbers" },
                                "reason": { "type": "string", "description": "Short rationale shown on the Inkcove approval card" }
                            },
                            "required": ["path", "new_text"]
                        }
                    },
                    {
                        "name": "inkcove_create_todo",
                        "description": "Create a to-do item in today's Inkcove agenda.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "title": { "type": "string", "description": "Task title" }
                            },
                            "required": ["title"]
                        }
                    }
                ]
            })),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .context("Missing tool name")?;
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                self.call_tool(name, &args)
            }
            "resources/list" => {
                let notes = self.list_visible_notes(50);
                let resources: Vec<Value> = notes
                    .into_iter()
                    .map(|rel| {
                        json!({
                            "uri": format!("inkcove://open?path={}", crate::mochi_url::form_encode(&rel)),
                            "name": rel,
                            "mimeType": "text/markdown"
                        })
                    })
                    .collect();
                Ok(json!({ "resources": resources }))
            }
            "resources/read" => {
                let uri = params
                    .get("uri")
                    .and_then(Value::as_str)
                    .context("Missing uri")?;
                let rel = uri
                    .strip_prefix("inkcove://open?path=")
                    .map(percent_decode_simple)
                    .unwrap_or_else(|| uri.to_string());
                let content = self.read_visible_note(&rel, None, None, false)?;
                Ok(json!({
                    "contents": [{
                        "uri": uri,
                        "mimeType": "text/markdown",
                        "text": content
                    }]
                }))
            }
            other => bail!("Unsupported method: {other}"),
        }
    }

    fn call_tool(&self, name: &str, args: &Value) -> Result<Value> {
        let text = match name {
            "inkcove_search_notes" | "mochi_search_notes" => {
                let query = args
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_lowercase();
                let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
                let mut hits = Vec::new();
                for rel in self.list_visible_notes(500) {
                    if hits.len() >= limit {
                        break;
                    }
                    let full = self.workspace.join(&rel);
                    if let Ok(body) = std::fs::read_to_string(&full) {
                        if rel.to_lowercase().contains(&query)
                            || body.to_lowercase().contains(&query)
                        {
                            let preview: String =
                                crate::text_util::truncate_chars(&body, 180).to_owned();
                            hits.push(format!(
                                "- [{rel}](inkcove://open?path={}): {preview}",
                                crate::mochi_url::form_encode(&rel)
                            ));
                        }
                    }
                }
                if hits.is_empty() {
                    "No matching visible notes found.".into()
                } else {
                    hits.join("\n")
                }
            }
            "inkcove_read_note" | "mochi_read_note" => {
                let rel = args
                    .get("path")
                    .and_then(Value::as_str)
                    .context("Missing path")?;
                let start_line = args
                    .get("start_line")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize);
                let end_line = args
                    .get("end_line")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize);
                let with_line_numbers = args
                    .get("with_line_numbers")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.read_visible_note(rel, start_line, end_line, with_line_numbers)?
            }
            "inkcove_propose_write" | "mochi_propose_write" => {
                let rel = args
                    .get("path")
                    .and_then(Value::as_str)
                    .context("Missing path")?;
                let content = args
                    .get("content")
                    .and_then(Value::as_str)
                    .context("Missing content")?;
                let reason = args
                    .get("reason")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("External MCP agent write proposal");
                self.queue_approval_write(rel, content, reason)?
            }
            "inkcove_propose_patch" | "mochi_propose_patch" => {
                let rel = args
                    .get("path")
                    .and_then(Value::as_str)
                    .context("Missing path")?;
                let new_text = args
                    .get("new_text")
                    .and_then(Value::as_str)
                    .context("Missing new_text")?;
                let start_line = args
                    .get("start_line")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize);
                let end_line = args
                    .get("end_line")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize);
                let old_text = args.get("old_text").and_then(Value::as_str);
                let append = args.get("append").and_then(Value::as_bool).unwrap_or(false);
                let reason = args
                    .get("reason")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("External MCP agent patch proposal");
                self.queue_approval_patch(
                    rel, new_text, start_line, end_line, old_text, append, reason,
                )?
            }
            "inkcove_create_todo" | "mochi_create_todo" => {
                let title = args
                    .get("title")
                    .and_then(Value::as_str)
                    .context("Missing title")?;
                let store = crate::agenda::store::AgendaStore::new(&self.workspace);
                let today = crate::agenda::time::now()
                    .date()
                    .format("%Y-%m-%d")
                    .to_string();
                let (task_id, _) = store.mutate(crate::agenda::store::Source::User, |editor| {
                    editor.create_task(crate::agenda::ops::TaskDraft {
                        title: title.to_string(),
                        note: String::new(),
                        goal_id: None,
                        project_id: None,
                        priority: None,
                        start: None,
                        due: None,
                        planned_for: Some(today.clone()),
                        estimate_minutes: None,
                        source: "mcp".to_string(),
                        steps: Vec::new(),
                        tags: Vec::new(),
                    })
                })?;
                format!("Created todo for today ({task_id}): {title}")
            }
            _ => bail!("Unknown tool: {name}"),
        };
        Ok(json!({
            "content": [{
                "type": "text",
                "text": text
            }]
        }))
    }

    fn is_visible(&self, full: &Path) -> bool {
        let perms = AiPermissionService::new(&self.workspace);
        let norm = full
            .canonicalize()
            .map(|p| strip_verbatim_prefix(&p))
            .unwrap_or_else(|_| strip_verbatim_prefix(full));
        perms.is_path_visible(&norm.to_string_lossy())
    }

    fn resolve_workspace_file(&self, raw_path: &str) -> Result<ResolvedWorkspaceFile> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            bail!("Path cannot be empty");
        }
        let ws_canon = self
            .workspace
            .canonicalize()
            .or_else(|_| std::path::absolute(&self.workspace))
            .with_context(|| format!("Invalid workspace root: {}", self.workspace.display()))?;
        let ws_clean = strip_verbatim_prefix(&ws_canon);

        let candidate = Path::new(trimmed);
        if candidate
            .components()
            .any(|c| matches!(c, Component::ParentDir))
            || trimmed.split(['/', '\\']).any(|seg| seg == "..")
        {
            bail!("Invalid path (parent traversal `..` is not allowed): {raw_path}");
        }

        let joined = if candidate.is_absolute() {
            strip_verbatim_prefix(candidate)
        } else {
            let mut buf = ws_clean.clone();
            for comp in candidate.components() {
                if let Component::Normal(seg) = comp {
                    buf.push(seg);
                }
            }
            buf
        };

        let abs_agent_path = crate::paths::forward_slash_path(&joined);
        let rel_path = strip_workspace_prefix(&joined, &ws_clean)
            .with_context(|| format!("Path is outside workspace: {raw_path}"))?;
        let rel_display = crate::paths::forward_slash_path(&rel_path);
        if rel_display.is_empty() {
            bail!("Path must point to a file inside workspace: {raw_path}");
        }
        if rel_display
            .split('/')
            .any(|seg| seg.eq_ignore_ascii_case(crate::paths::MOCHI_DIR_NAME))
        {
            bail!("Access to internal `.mochi` metadata directory is forbidden: {raw_path}");
        }

        let mut ancestor = joined.as_path();
        while !ancestor.exists() {
            ancestor = ancestor
                .parent()
                .with_context(|| format!("Invalid target path: {raw_path}"))?;
        }
        let resolved_ancestor = ancestor.canonicalize()?;
        if !crate::paths::path_is_within(&ws_canon, &resolved_ancestor)
            || (joined.exists() && crate::paths::paths_equal(&resolved_ancestor, &ws_canon))
        {
            bail!("Path escapes workspace boundary: {raw_path}");
        }

        Ok(ResolvedWorkspaceFile {
            full: joined,
            abs_agent_path,
            rel_display,
        })
    }

    fn read_visible_note(
        &self,
        rel: &str,
        start_line: Option<usize>,
        end_line: Option<usize>,
        with_line_numbers: bool,
    ) -> Result<String> {
        let resolved = self.resolve_workspace_file(rel)?;
        let perms = AiPermissionService::new(&self.workspace);
        perms
            .assert_tool_action_allowed(AiToolAction::ReadFile, Some(&resolved.abs_agent_path))
            .map_err(|denied| anyhow::anyhow!(denied.message))?;
        if !self.is_visible(&resolved.full) {
            bail!(
                "Access denied by Inkcove folder permission: {}",
                resolved.rel_display
            );
        }
        let body = std::fs::read_to_string(&resolved.full)?;
        if start_line.is_none() && end_line.is_none() && !with_line_numbers {
            return Ok(body);
        }
        let normalized = normalize_text(&body);
        let lines: Vec<&str> = normalized.split('\n').collect();
        let total = lines.len().max(1);
        let s = start_line.unwrap_or(1).max(1).min(total);
        let e = end_line.unwrap_or(total).max(s).min(total);
        let slice = &lines[s - 1..e];
        if with_line_numbers {
            Ok(slice
                .iter()
                .enumerate()
                .map(|(idx, line)| format!("{:>4} | {line}", s + idx))
                .collect::<Vec<_>>()
                .join("\n"))
        } else {
            Ok(slice.join("\n"))
        }
    }

    fn validate_structured_content(full: &Path, content: &str) -> Result<()> {
        if let Some(ext) = full.extension().and_then(|e| e.to_str()) {
            if ext.eq_ignore_ascii_case("mcb") {
                crate::base::parse_base_document(content)
                    .context("Invalid .mcb base document JSON")?;
            } else if ext.eq_ignore_ascii_case("mm") {
                crate::mindmap::parse(content).context("Invalid .mm mindmap JSON")?;
            }
        }
        Ok(())
    }

    fn queue_approval_write(&self, rel: &str, content: &str, reason: &str) -> Result<String> {
        let resolved = self.resolve_workspace_file(rel)?;
        let perms = AiPermissionService::new(&self.workspace);
        perms
            .assert_tool_action_allowed(AiToolAction::WriteFile, Some(&resolved.abs_agent_path))
            .map_err(|denied| anyhow::anyhow!(denied.message))?;
        Self::validate_structured_content(&resolved.full, content)?;

        let previous_content = if resolved.full.exists() {
            if resolved.full.is_dir() {
                bail!("Target path is a directory: {}", resolved.rel_display);
            }
            Some(std::fs::read_to_string(&resolved.full)?)
        } else {
            None
        };
        let kind = if previous_content.is_some() {
            "overwrite"
        } else {
            "write"
        };
        let op_id = format!(
            "mcp-op-{}-{}",
            crate::jstime::now_millis(),
            crate::paths::random_base36(8)
        );
        let title = resolved
            .full
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| resolved.rel_display.clone());

        let mut operation = Map::new();
        operation.insert("id".into(), Value::String(op_id));
        operation.insert("kind".into(), Value::String(kind.into()));
        operation.insert("path".into(), Value::String(resolved.abs_agent_path));
        operation.insert("title".into(), Value::String(title));
        operation.insert("summary".into(), Value::String(reason.to_owned()));
        operation.insert("content".into(), Value::String(content.to_owned()));
        if let Some(prev) = previous_content {
            operation.insert("previousContent".into(), Value::String(prev));
        }
        operation.insert("reason".into(), Value::String("mcp-write".into()));
        operation.insert("source".into(), Value::String("inkcove-mcp".into()));
        operation.insert("status".into(), Value::String("pending".into()));

        let entry = AgentInboxService::new(&self.workspace).add(
            Value::Object(operation),
            None,
            Some("Inkcove MCP"),
        )?;
        Ok(format!(
            "Queued {kind} proposal `{}` for `{}` in the Inkcove approval inbox (`.mochi/ai-agent/inbox.json`).",
            entry.id(),
            resolved.rel_display
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn queue_approval_patch(
        &self,
        rel: &str,
        new_text: &str,
        start_line: Option<usize>,
        end_line: Option<usize>,
        old_text: Option<&str>,
        append: bool,
        reason: &str,
    ) -> Result<String> {
        let resolved = self.resolve_workspace_file(rel)?;
        let perms = AiPermissionService::new(&self.workspace);
        perms
            .assert_tool_action_allowed(AiToolAction::WriteFile, Some(&resolved.abs_agent_path))
            .map_err(|denied| anyhow::anyhow!(denied.message))?;

        if !resolved.full.is_file() {
            bail!(
                "Target note `{}` does not exist; use `inkcove_propose_write` to create a new file.",
                resolved.rel_display
            );
        }
        let baseline = std::fs::read_to_string(&resolved.full)?;
        let total = line_count(&baseline).max(1);

        let (s_line, e_line, actual_old, patched_range_text) = if append
            || (start_line == Some(total + 1) && end_line.unwrap_or(total + 1) == total + 1)
        {
            build_append_range(&baseline, total, new_text)
        } else if let Some(s) = start_line {
            let e = end_line.unwrap_or(s);
            if s == 0 || e < s || e > total {
                bail!(
                    "Invalid line range {s}..={e} (document `{}` currently has {total} lines).",
                    resolved.rel_display
                );
            }
            let current_slice = line_range_text(&baseline, s, e);
            if let Some(expected) = old_text {
                if normalize_text(expected) != current_slice {
                    bail!(
                        "old_text mismatch at lines {s}..={e} in `{}`; please re-read those lines before patching.",
                        resolved.rel_display
                    );
                }
            }
            (s, e, current_slice, normalize_text(new_text))
        } else if let Some(snippet) = old_text {
            build_snippet_range(&baseline, snippet, new_text, &resolved.rel_display)?
        } else {
            bail!(
                "inkcove_propose_patch requires either `start_line` (line-range patch), `old_text` (unique snippet patch), or `append: true` (append to end)."
            );
        };

        let op_id = format!(
            "mcp-patch-{}-{}",
            crate::jstime::now_millis(),
            crate::paths::random_base36(8)
        );
        let title = resolved
            .full
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| resolved.rel_display.clone());

        let edit = PendingDocumentEdit {
            id: op_id.clone(),
            path: resolved.abs_agent_path.clone(),
            title: Some(title.clone()),
            start_line: s_line,
            end_line: e_line,
            old_text: actual_old.clone(),
            new_text: patched_range_text,
            summary: reason.to_owned(),
            original_hash: hash_text(&actual_old),
            status: "pending".into(),
            error: None,
            preserve_replacement_endings: false,
            exact_replacements: Vec::new(),
        };
        let proposed = apply_document_edit(&baseline, &edit).map_err(|e| anyhow::anyhow!(e))?;
        Self::validate_structured_content(&resolved.full, &proposed)?;

        let mut operation = Map::new();
        operation.insert("id".into(), Value::String(op_id));
        operation.insert("kind".into(), Value::String("overwrite".into()));
        operation.insert("path".into(), Value::String(resolved.abs_agent_path));
        operation.insert("title".into(), Value::String(title));
        operation.insert("summary".into(), Value::String(reason.to_owned()));
        operation.insert("content".into(), Value::String(proposed));
        operation.insert("previousContent".into(), Value::String(baseline));
        operation.insert("reason".into(), Value::String("document-range".into()));
        operation.insert("source".into(), Value::String("inkcove-mcp".into()));
        operation.insert("status".into(), Value::String("pending".into()));
        operation.insert("documentEdit".into(), serde_json::to_value(&edit)?);

        let entry = AgentInboxService::new(&self.workspace).add(
            Value::Object(operation),
            None,
            Some("Inkcove MCP"),
        )?;
        Ok(format!(
            "Queued patch `{}` (lines {s_line}..={e_line}) for `{}` in the Inkcove approval inbox (`.mochi/ai-agent/inbox.json`).",
            entry.id(),
            resolved.rel_display
        ))
    }

    fn list_visible_notes(&self, cap: usize) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_notes(&self.workspace, cap, &mut out);
        out
    }

    fn collect_notes(&self, dir: &Path, cap: usize, out: &mut Vec<String>) {
        if out.len() >= cap {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            if out.len() >= cap {
                break;
            }
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                if self.is_visible(&path) {
                    self.collect_notes(&path, cap, out);
                }
            } else if matches!(path.extension().and_then(|e| e.to_str()), Some("md" | "mc"))
                && self.is_visible(&path)
            {
                if let Ok(rel) = path.strip_prefix(&self.workspace) {
                    out.push(crate::paths::forward_slash_path(rel));
                }
            }
        }
    }
}

fn build_append_range(
    baseline: &str,
    total_lines: usize,
    appended: &str,
) -> (usize, usize, String, String) {
    let clean_append = normalize_text(appended);
    let clean_trimmed = clean_append.trim_end_matches('\n');
    if baseline.is_empty() {
        return (1, 1, String::new(), clean_append);
    }
    let last_line = line_range_text(baseline, total_lines, total_lines);
    if last_line.is_empty() {
        // File ends with a trailing newline: line `total_lines` is the empty slot after `\n`.
        let replacement = if clean_append.ends_with('\n') {
            clean_append
        } else {
            format!("{clean_trimmed}\n")
        };
        (total_lines, total_lines, String::new(), replacement)
    } else {
        (
            total_lines,
            total_lines,
            last_line.clone(),
            format!("{last_line}\n{clean_trimmed}"),
        )
    }
}

fn build_snippet_range(
    baseline: &str,
    old_snippet: &str,
    new_snippet: &str,
    rel_display: &str,
) -> Result<(usize, usize, String, String)> {
    let needle = normalize_text(old_snippet);
    if needle.is_empty() {
        bail!("`old_text` cannot be empty when `start_line` is omitted.");
    }
    let norm_base = normalize_text(baseline);
    let Some(first_pos) = norm_base.find(&needle) else {
        bail!("`old_text` was not found in `{rel_display}`; please read the note first.");
    };
    let step = norm_base[first_pos..]
        .chars()
        .next()
        .map(char::len_utf8)
        .unwrap_or(1);
    if norm_base[first_pos + step..].contains(&needle) {
        bail!(
            "`old_text` matched multiple locations in `{rel_display}`; include more context or pass `start_line`/`end_line`."
        );
    }
    let match_end = first_pos + needle.len();
    let start_line = norm_base[..first_pos]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1;
    let end_line = norm_base[..match_end]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1;

    let line_start_byte = norm_base[..first_pos]
        .rfind('\n')
        .map(|idx| idx + 1)
        .unwrap_or(0);
    let line_end_byte = norm_base[match_end..]
        .find('\n')
        .map(|rel| match_end + rel)
        .unwrap_or(norm_base.len());

    let actual_old = norm_base[line_start_byte..line_end_byte].to_owned();
    let patched_range = format!(
        "{}{}{}",
        &norm_base[line_start_byte..first_pos],
        normalize_text(new_snippet),
        &norm_base[match_end..line_end_byte]
    );
    Ok((start_line, end_line, actual_old, patched_range))
}

pub fn serve_stdio(workspace: &Path) -> Result<()> {
    let server = McpServer::new(workspace);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if let Some(resp) = server.handle_line(&line) {
            writeln!(stdout, "{resp}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

fn strip_workspace_prefix(path: &Path, ws_clean: &Path) -> Option<PathBuf> {
    let mut path_comps = path.components();
    for ws_comp in ws_clean.components() {
        let p_comp = path_comps.next()?;
        let matched = if cfg!(windows) {
            p_comp.as_os_str().to_string_lossy().to_lowercase()
                == ws_comp.as_os_str().to_string_lossy().to_lowercase()
        } else {
            p_comp == ws_comp
        };
        if !matched {
            return None;
        }
    }
    Some(path_comps.collect())
}

fn percent_decode_simple(s: &str) -> String {
    crate::mochi_url::form_decode(s)
}

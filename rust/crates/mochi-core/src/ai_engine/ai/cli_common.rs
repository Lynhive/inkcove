//! Claude / Codex / Grok 三大本地 CLI 订阅后端的共享类型、JSON-RPC 通道、子进程管道与附件工具。

use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ai::models::{estimate_tokens, AiError, AiMessage, AiToolDefinition};

/// 本地 CLI 后端暴露的统一模型能力描述。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliModel {
    pub id: String,
    pub display_name: String,
    pub default_reasoning_effort: String,
    pub supported_reasoning_efforts: Vec<String>,
    pub supported_service_tiers: Vec<String>,
    pub is_default: bool,
}

/// 本地 CLI 后端暴露的统一登录与模型目录状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliStatus {
    pub logged_in: bool,
    pub plan_type: Option<String>,
    pub models: Vec<CliModel>,
}

/// 面向行分隔 JSON 控制通道的统一传输层。
pub(crate) trait CliTransport {
    fn send(&mut self, message: &Value) -> Result<(), AiError>;
    fn receive(&mut self, cancellation: &AtomicBool, deadline: Instant) -> Result<Value, AiError>;
    fn complete_mcp_request(&mut self, _id: u64, _response: Value) -> Result<(), AiError> {
        Err(AiError::new(
            "当前 CLI 传输未配置本地 MCP 桥接",
            "PROTOCOL_ERROR",
        ))
    }
}

/// 不同 CLI JSON-RPC 方言的信封与错误码约定。
#[derive(Debug, Clone, Copy)]
pub(crate) struct RpcDialect {
    pub provider_name: &'static str,
    pub rpc_error_code: &'static str,
    pub protocol_error_code: &'static str,
    pub include_jsonrpc_version: bool,
}

/// 共享的双向 JSON-RPC 对端状态机（Codex `app-server` 与 Grok ACP 共用）。
pub(crate) struct CliRpcPeer<T: CliTransport> {
    transport: T,
    next_id: u64,
    dialect: RpcDialect,
}

impl<T: CliTransport> CliRpcPeer<T> {
    pub(crate) fn new(transport: T, dialect: RpcDialect) -> Self {
        Self {
            transport,
            next_id: 1,
            dialect,
        }
    }

    #[cfg(test)]
    pub(crate) fn transport(&self) -> &T {
        &self.transport
    }

    pub(crate) fn notify(&mut self, method: &str, params: Value) -> Result<(), AiError> {
        let frame = if self.dialect.include_jsonrpc_version {
            json!({"jsonrpc": "2.0", "method": method, "params": params})
        } else {
            json!({"method": method, "params": params})
        };
        self.transport.send(&frame)
    }

    pub(crate) fn respond(&mut self, id: Value, result: Value) -> Result<(), AiError> {
        let frame = if self.dialect.include_jsonrpc_version {
            json!({"jsonrpc": "2.0", "id": id, "result": result})
        } else {
            json!({"id": id, "result": result})
        };
        self.transport.send(&frame)
    }

    pub(crate) fn respond_error(
        &mut self,
        id: Value,
        code: i64,
        message: &str,
    ) -> Result<(), AiError> {
        let frame = if self.dialect.include_jsonrpc_version {
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": code, "message": message}
            })
        } else {
            json!({
                "id": id,
                "error": {"code": code, "message": message}
            })
        };
        self.transport.send(&frame)
    }

    pub(crate) fn complete_mcp_request(&mut self, id: u64, response: Value) -> Result<(), AiError> {
        self.transport.complete_mcp_request(id, response)
    }

    pub(crate) fn receive(
        &mut self,
        cancellation: &AtomicBool,
        deadline: Instant,
    ) -> Result<Value, AiError> {
        self.transport.receive(cancellation, deadline)
    }

    pub(crate) fn request_with<F>(
        &mut self,
        method: &str,
        params: Value,
        cancellation: &Arc<AtomicBool>,
        timeout: Duration,
        mut on_unsolicited: F,
    ) -> Result<Value, AiError>
    where
        F: FnMut(&mut Self, Value) -> Result<(), AiError>,
    {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1).max(1);
        let frame = if self.dialect.include_jsonrpc_version {
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params
            })
        } else {
            json!({"id": id, "method": method, "params": params})
        };
        self.transport.send(&frame)?;
        let deadline = Instant::now() + timeout;

        loop {
            let message = self.transport.receive(cancellation.as_ref(), deadline)?;
            if message.get("id") == Some(&json!(id))
                && message.get("method").and_then(Value::as_str).is_none()
            {
                if let Some(error) = message.get("error") {
                    let code = error
                        .get("code")
                        .and_then(Value::as_i64)
                        .map(|value| format!(" ({value})"))
                        .unwrap_or_default();
                    return Err(AiError::new(
                        format!(
                            "{} `{method}` RPC 请求失败{code}",
                            self.dialect.provider_name
                        ),
                        self.dialect.rpc_error_code,
                    ));
                }
                return message.get("result").cloned().ok_or_else(|| {
                    AiError::new(
                        format!(
                            "{} `{method}` RPC 响应缺少 result",
                            self.dialect.provider_name
                        ),
                        self.dialect.protocol_error_code,
                    )
                });
            }
            on_unsolicited(self, message)?;
        }
    }
}

/// 子进程标准输出行读取事件。
pub(crate) enum JsonlLine {
    Line(String),
    Closed,
    Failed,
}

/// 启动带单行字节上限的后台 JSONL 读取线程。
pub(crate) fn spawn_jsonl_reader<R: Read + Send + 'static>(
    stdout: R,
    thread_name: &str,
    max_line_bytes: usize,
) -> io::Result<Receiver<JsonlLine>> {
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name(thread_name.to_owned())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_bounded_line(&mut reader, max_line_bytes) {
                    Ok(None) => {
                        let _ = sender.send(JsonlLine::Closed);
                        break;
                    }
                    Ok(Some(line)) => {
                        if sender.send(JsonlLine::Line(line)).is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        let _ = sender.send(JsonlLine::Failed);
                        break;
                    }
                }
            }
        })?;
    Ok(receiver)
}

fn read_bounded_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            return String::from_utf8(buf)
                .map(Some)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid utf-8"));
        }
        if let Some(newline_pos) = available.iter().position(|&b| b == b'\n') {
            let take = newline_pos + 1;
            if buf.len().saturating_add(take) > max_bytes {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
            }
            buf.extend_from_slice(&available[..take]);
            reader.consume(take);
            return String::from_utf8(buf)
                .map(Some)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid utf-8"));
        }
        let len = available.len();
        if buf.len().saturating_add(len) > max_bytes {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
        }
        buf.extend_from_slice(available);
        reader.consume(len);
    }
}

/// 排空子进程标准错误流以避免管道阻塞，且绝不泄露原始诊断内容。
pub(crate) fn spawn_stderr_drain<R: Read + Send + 'static>(
    mut stderr: R,
    thread_name: &str,
) -> io::Result<()> {
    thread::Builder::new()
        .name(thread_name.to_owned())
        .spawn(move || {
            let _ = io::copy(&mut stderr, &mut io::sink());
        })
        .map(|_| ())
}

/// 向子进程标准输入写入单条 JSONL 消息并刷新管道。
pub(crate) fn write_jsonl_value(
    stdin: &mut ChildStdin,
    message: &Value,
    encode_err_msg: &str,
    closed_err_msg: &str,
    error_code: &str,
) -> Result<(), AiError> {
    serde_json::to_writer(&mut *stdin, message)
        .map_err(|_| AiError::new(encode_err_msg, error_code))?;
    stdin
        .write_all(b"\n")
        .and_then(|_| stdin.flush())
        .map_err(|_| AiError::new(closed_err_msg, error_code))
}

/// 仅终止并回收当前请求持有的子进程句柄。
pub(crate) fn kill_and_reap(child: &mut Child) {
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
}

pub(crate) fn check_cancelled(cancellation: &AtomicBool) -> Result<(), AiError> {
    if cancellation.load(Ordering::Relaxed) {
        Err(AiError::new("请求已取消", "CANCELLED"))
    } else {
        Ok(())
    }
}

pub(crate) fn nonempty(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub(crate) fn conversation_estimated_tokens(
    messages: &[AiMessage],
    tools: &[AiToolDefinition],
) -> i64 {
    let tools_json = serde_json::to_string(tools).unwrap_or_else(|_| "[]".into());
    messages
        .iter()
        .map(|message| {
            let mut tokens = message
                .content
                .as_deref()
                .map(estimate_tokens)
                .unwrap_or_default() as i64;
            for image in &message.images {
                tokens = tokens.saturating_add(estimate_tokens(image) as i64);
            }
            for file in &message.files {
                tokens = tokens
                    .saturating_add(estimate_tokens(&file.filename) as i64)
                    .saturating_add(estimate_tokens(&file.file_data) as i64);
            }
            if let Some(calls) = message.tool_calls.as_deref() {
                let encoded = serde_json::to_string(calls).unwrap_or_default();
                tokens = tokens.saturating_add(estimate_tokens(&encoded) as i64);
            }
            tokens.saturating_add(8)
        })
        .sum::<i64>()
        .saturating_add(estimate_tokens(&tools_json) as i64)
}

pub(crate) fn parse_tool_result(raw: &str) -> (String, bool) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (
            json!({"ok": false, "error": "工具执行器未返回结果"}).to_string(),
            false,
        );
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(value) => (
            trimmed.to_owned(),
            value.get("ok").and_then(Value::as_bool) == Some(true),
        ),
        Err(_) => (
            json!({"ok": false, "error": "工具执行器返回了无效 JSON"}).to_string(),
            false,
        ),
    }
}

pub(crate) fn summarize_tool_args(args: &Value) -> Option<String> {
    let object = args.as_object()?;
    for key in [
        "path",
        "filepath",
        "parentPath",
        "nameOrPath",
        "query",
        "name",
        "title",
        "url",
        "command",
        "topic",
        "category",
        "view",
        "message",
        "format",
    ] {
        if let Some(value) = object.get(key).and_then(Value::as_str) {
            if !value.trim().is_empty() {
                return Some(truncate_ellipsis(value.trim(), 80));
            }
        }
    }
    let (key, value) = object.iter().next()?;
    Some(match value {
        Value::Array(items) => format!("{key} ×{}", items.len()),
        Value::Object(_) => format!("{key} (object)"),
        other => truncate_ellipsis(&format!("{key}={other}"), 80),
    })
}

pub(crate) fn tool_result_preview(raw: &str, ok: bool) -> Option<String> {
    if !ok {
        return Some(truncate_ellipsis(raw, 200));
    }
    serde_json::from_str::<Value>(raw)
        .ok()?
        .get("data")
        .filter(|value| !value.is_null())
        .map(|value| truncate_ellipsis(&value.to_string(), 160))
}

pub(crate) fn truncate_ellipsis(text: &str, max_chars: usize) -> String {
    crate::text_util::truncate_with_ellipsis(text, max_chars, "…")
}

/// 解析 `data:<mime>[;base64],<payload>`，返回 `(mime, payload, is_base64)`。
pub(crate) fn parse_data_url(value: &str) -> (Option<String>, &str, bool) {
    let trimmed = value.trim();
    let Some(rest) = trimmed.strip_prefix("data:") else {
        return (None, trimmed, false);
    };
    let Some((metadata, payload)) = rest.split_once(',') else {
        return (None, trimmed, false);
    };
    let mut parts = metadata.split(';');
    let media_type = parts
        .next()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned);
    let is_base64 = parts.any(|part| part.trim().eq_ignore_ascii_case("base64"));
    (media_type, payload, is_base64)
}

/// 解码 Base64（兼容带/不带填充）并校验 UTF-8。
pub(crate) fn decode_base64_utf8(payload: &str) -> Result<String, bool> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(payload))
        .map_err(|_| false)?;
    String::from_utf8(bytes).map_err(|_| true)
}

pub(crate) fn guessed_media_type(filename: &str) -> &'static str {
    match filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("svg") => "image/svg+xml",
        Some("pdf") => "application/pdf",
        _ if is_text_filename(filename) => "text/plain",
        _ => "application/octet-stream",
    }
}

pub(crate) fn is_text_filename(filename: &str) -> bool {
    matches!(
        filename
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref(),
        Some(
            "txt"
                | "md"
                | "markdown"
                | "csv"
                | "json"
                | "xml"
                | "yaml"
                | "yml"
                | "toml"
                | "log"
                | "rs"
                | "ts"
                | "tsx"
                | "js"
                | "jsx"
                | "py"
                | "html"
                | "css"
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_data_url_and_unified_text_extensions() {
        let (mime, payload, b64) = parse_data_url("data:text/plain;base64,aGVsbG8=");
        assert_eq!(mime.as_deref(), Some("text/plain"));
        assert_eq!(payload, "aGVsbG8=");
        assert!(b64);
        assert_eq!(decode_base64_utf8(payload).unwrap(), "hello");

        assert!(is_text_filename("notes.md"));
        assert!(is_text_filename("config.toml"));
        assert!(is_text_filename("app.tsx"));
        assert!(!is_text_filename("scan.pdf"));
        assert_eq!(guessed_media_type("scan.pdf"), "application/pdf");
        assert_eq!(guessed_media_type("photo.jpeg"), "image/jpeg");
    }
}

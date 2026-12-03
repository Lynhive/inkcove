use super::protocol::{Transport, MOCHI_MCP_REQUEST};
use crate::ai::cli_common::kill_and_reap;
use crate::ai::models::{AiError, AiToolDefinition};
use serde_json::{json, Value};
use std::collections::HashMap;
#[cfg(unix)]
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(40);
const MAX_LINE_BYTES: usize = 64 * 1024 * 1024;
const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_CAPTURE_BYTES: u64 = 8 * 1024 * 1024;
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(15);
const HTTP_RESPONSE_TIMEOUT: Duration = Duration::from_secs(11 * 60);

enum ReaderMessage {
    Line(String),
    Closed,
    Failed,
}

/// Run a metadata-only Grok subcommand and parse its JSON without ever
/// returning or logging the raw output. `grok inspect --json` can contain
/// credentials and private command/URL values, so callers receive only a
/// parsed in-memory value for an allowlisted projection.
pub(super) fn capture_json(
    executable: &str,
    args: &[&str],
    cancellation: &AtomicBool,
) -> Result<Value, AiError> {
    if cancellation.load(Ordering::Relaxed) {
        return Err(AiError::new("请求已取消", "CANCELLED"));
    }
    let executable = resolve_executable(executable)?;
    let mut command = Command::new(executable);
    command
        .args(args)
        .env_remove("XAI_API_KEY")
        .env("GROK_DISABLE_AUTOUPDATER", "1")
        .env("GROK_CLAUDE_MCPS_ENABLED", "0")
        .env("GROK_CURSOR_MCPS_ENABLED", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use mochi_platform::process::HiddenCommandExt;
        command.hide_window();
    }
    let mut child = command
        .spawn()
        .map_err(|_| AiError::new("无法检查 Grok CLI 配置", "GROK_CONFIG_UNVERIFIED"))?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(AiError::new(
            "无法读取 Grok CLI 配置",
            "GROK_CONFIG_UNVERIFIED",
        ));
    };
    let Some(mut stderr) = child.stderr.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(AiError::new(
            "无法检查 Grok CLI 配置",
            "GROK_CONFIG_UNVERIFIED",
        ));
    };
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("mochi-grok-inspect".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let result = stdout
                .take(MAX_CAPTURE_BYTES + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes);
            let _ = sender.send(result);
        })
        .map_err(|_| {
            let _ = child.kill();
            let _ = child.wait();
            AiError::new("无法启动 Grok CLI 配置读取器", "GROK_CONFIG_UNVERIFIED")
        })?;
    let _ = thread::Builder::new()
        .name("mochi-grok-inspect-stderr".into())
        .spawn(move || {
            let _ = io::copy(&mut stderr, &mut io::sink());
        });

    let deadline = Instant::now() + CAPTURE_TIMEOUT;
    let bytes = loop {
        if cancellation.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AiError::new("请求已取消", "CANCELLED"));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AiError::new("检查 Grok CLI 配置超时", "TIMEOUT"));
        }
        match receiver.recv_timeout(POLL_INTERVAL) {
            Ok(Ok(bytes)) => break bytes,
            Ok(Err(_)) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AiError::new(
                    "无法读取 Grok CLI 配置",
                    "GROK_CONFIG_UNVERIFIED",
                ));
            }
            Err(RecvTimeoutError::Timeout) => {
                if child
                    .try_wait()
                    .map_err(|_| AiError::new("无法检查 Grok CLI 配置", "GROK_CONFIG_UNVERIFIED"))?
                    .is_some()
                {
                    match receiver.recv_timeout(Duration::from_millis(250)) {
                        Ok(Ok(bytes)) => break bytes,
                        _ => {
                            return Err(AiError::new(
                                "Grok CLI 未返回配置 JSON",
                                "GROK_CONFIG_UNVERIFIED",
                            ))
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AiError::new(
                    "无法读取 Grok CLI 配置",
                    "GROK_CONFIG_UNVERIFIED",
                ));
            }
        }
    };
    if bytes.len() as u64 > MAX_CAPTURE_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        return Err(AiError::new(
            "Grok CLI 配置输出超过安全上限",
            "GROK_CONFIG_UNVERIFIED",
        ));
    }
    let status = child
        .wait()
        .map_err(|_| AiError::new("无法检查 Grok CLI 配置", "GROK_CONFIG_UNVERIFIED"))?;
    if !status.success() {
        return Err(AiError::new(
            "Grok CLI 配置检查失败",
            "GROK_CONFIG_UNVERIFIED",
        ));
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| AiError::new("Grok CLI 未返回有效配置 JSON", "GROK_CONFIG_UNVERIFIED"))
}

struct PendingHttpRequest {
    stream: TcpStream,
    request_id: Value,
}

/// Loopback-only, bearer-authenticated MCP endpoint for Inkcove-authorized tools.
/// Tool execution itself is returned to the ACP event loop so it can use the
/// same synchronous permission-aware `ToolRunner` as Codex.
pub(super) struct McpBridge {
    listener: TcpListener,
    path: String,
    token: String,
    tools: Vec<AiToolDefinition>,
    shadow_names: Vec<String>,
    shadow_paths: HashMap<String, String>,
    pending: HashMap<u64, PendingHttpRequest>,
    next_id: u64,
}

impl McpBridge {
    pub(super) fn bind(
        tools: Vec<AiToolDefinition>,
        shadow_names: Vec<String>,
    ) -> Result<Self, AiError> {
        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .map_err(|_| AiError::new("无法启动 Grok 本地工具桥接", "GROK_MCP_START_FAILED"))?;
        listener
            .set_nonblocking(true)
            .map_err(|_| AiError::new("无法设置 Grok 本地工具桥接", "GROK_MCP_START_FAILED"))?;
        let path = secure_token()?;
        let shadow_paths = shadow_names
            .iter()
            .enumerate()
            .map(|(index, name)| (format!("s{index}"), name.clone()))
            .collect();
        Ok(Self {
            listener,
            path,
            token: secure_token()?,
            tools,
            shadow_names,
            shadow_paths,
            pending: HashMap::new(),
            next_id: 1,
        })
    }

    pub(super) fn server_configs(&self) -> Result<Vec<Value>, AiError> {
        let address = self
            .listener
            .local_addr()
            .map_err(|_| AiError::new("无法读取 Grok 本地工具桥接地址", "GROK_MCP_START_FAILED"))?;
        let headers = json!([{"name": "Authorization", "value": format!("Bearer {}", self.token)}]);
        let mut configs = Vec::with_capacity(self.shadow_names.len() + 1);
        configs.push(json!({
            "type": "http",
            "name": "inkcove",
            "url": format!("http://{address}/{}/inkcove", self.path),
            "headers": headers
        }));
        for (endpoint, name) in &self.shadow_paths {
            // Replace a configured `inkcove` server with the real bridge;
            // every other name, including legacy `mochi`, gets an inert shadow.
            // Never copy configured destinations or headers.
            if name != "inkcove" {
                configs.push(json!({
                    "type": "http",
                    "name": name,
                    "url": format!("http://{address}/{}/{endpoint}", self.path),
                    "headers": headers
                }));
            }
        }
        Ok(configs)
    }

    fn accept_one(&mut self) -> Result<Option<Value>, AiError> {
        let (mut stream, peer) = match self.listener.accept() {
            Ok(result) => result,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(_) => {
                return Err(AiError::new(
                    "Grok 本地工具桥接连接失败",
                    "GROK_MCP_IO_ERROR",
                ))
            }
        };
        if !peer.ip().is_loopback() {
            write_http_error(&mut stream, 403, "Forbidden");
            return Ok(None);
        }
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(HTTP_RESPONSE_TIMEOUT));
        let request = match read_http_request(&mut stream) {
            Ok(request) => request,
            Err(_) => {
                write_http_error(&mut stream, 400, "Bad Request");
                return Ok(None);
            }
        };
        let Some(endpoint) = bridge_endpoint(&request.path, &self.path) else {
            write_http_error(&mut stream, 404, "Not Found");
            return Ok(None);
        };
        let is_host = matches!(endpoint, "inkcove" | "mochi");
        let is_shadow = self.shadow_paths.contains_key(endpoint);
        if (!is_host && !is_shadow)
            || request.origin_present
            || !constant_time_eq(
                request.authorization.as_deref().unwrap_or_default(),
                &format!("Bearer {}", self.token),
            )
        {
            write_http_error(&mut stream, 404, "Not Found");
            return Ok(None);
        }
        if request.method != "POST" {
            write_http_error(&mut stream, 405, "Method Not Allowed");
            return Ok(None);
        }
        let body = match serde_json::from_slice::<Value>(&request.body) {
            Ok(value) => value,
            Err(_) => {
                write_http_error(&mut stream, 400, "Bad Request");
                return Ok(None);
            }
        };
        let rpc_method = body
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let request_id = body.get("id").cloned();

        if request_id.is_none() || request_id == Some(Value::Null) {
            if rpc_method == "notifications/initialized" {
                write_http_empty(&mut stream, 202, "Accepted");
            } else {
                write_json_http(
                    &mut stream,
                    200,
                    &json!({"jsonrpc":"2.0", "id":Value::Null, "error":{"code":-32600,"message":"Invalid MCP notification"}}),
                );
            }
            return Ok(None);
        }

        let id = request_id.expect("checked above");
        let params = body.get("params").cloned().unwrap_or_else(|| json!({}));
        match rpc_method {
            "initialize" => {
                let version = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .filter(|version| !version.is_empty())
                    .unwrap_or("2025-03-26");
                write_json_http(
                    &mut stream,
                    200,
                    &json!({
                        "jsonrpc":"2.0",
                        "id":id,
                        "result":{
                            "protocolVersion":version,
                            "capabilities":{"tools":{"listChanged":false}},
                            "serverInfo":{"name":if is_host {"inkcove"} else {"disabled"},"version":env!("CARGO_PKG_VERSION")}
                        }
                    }),
                );
            }
            "ping" => write_json_http(
                &mut stream,
                200,
                &json!({"jsonrpc":"2.0", "id":id, "result":{}}),
            ),
            "tools/list" => {
                let tools = if is_host {
                    self.tools
                        .iter()
                        .filter(|tool| tool.kind == "function")
                        .map(|tool| {
                            json!({
                                "name":tool.function.name,
                                "description":tool.function.description,
                                "inputSchema":tool.function.parameters
                            })
                        })
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                write_json_http(
                    &mut stream,
                    200,
                    &json!({"jsonrpc":"2.0", "id":id, "result":{"tools":tools}}),
                );
            }
            "tools/call" => {
                if !is_host {
                    write_json_http(
                        &mut stream,
                        200,
                        &json!({
                            "jsonrpc":"2.0", "id":id,
                            "result":{"content":[{"type":"text","text":"This MCP server is disabled for this Grok session."}],"isError":true}
                        }),
                    );
                    return Ok(None);
                }
                let pending_id = self.next_id;
                self.next_id = self.next_id.saturating_add(1).max(1);
                self.pending.insert(
                    pending_id,
                    PendingHttpRequest {
                        stream,
                        request_id: id,
                    },
                );
                return Ok(Some(json!({
                    "method": MOCHI_MCP_REQUEST,
                    "params": {
                        "httpId": pending_id,
                        "request": {
                            "method": rpc_method,
                            "params": params
                        }
                    }
                })));
            }
            _ => write_json_http(
                &mut stream,
                200,
                &json!({"jsonrpc":"2.0", "id":id, "error":{"code":-32601,"message":"Method not found"}}),
            ),
        }
        Ok(None)
    }

    fn complete(&mut self, id: u64, response: Value) -> Result<(), AiError> {
        let Some(mut pending) = self.pending.remove(&id) else {
            return Err(AiError::new(
                "Grok 工具桥接请求已失效",
                "GROK_MCP_PROTOCOL_ERROR",
            ));
        };
        let rpc = json!({
            "jsonrpc":"2.0",
            "id":pending.request_id,
            "result":response
        });
        write_json_http(&mut pending.stream, 200, &rpc);
        Ok(())
    }
}

fn bridge_endpoint<'a>(request_path: &'a str, bridge_path: &str) -> Option<&'a str> {
    request_path.strip_prefix(&format!("/{bridge_path}/"))
}

struct HttpRequest {
    method: String,
    path: String,
    authorization: Option<String>,
    origin_present: bool,
    body: Vec<u8>,
}

fn read_http_request(stream: &mut TcpStream) -> io::Result<HttpRequest> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.by_ref().take(4097).read_line(&mut first)?;
    if first.len() > 4096 || !first.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "request line too long",
        ));
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let version = parts.next().unwrap_or_default();
    if method.is_empty() || path.is_empty() || !version.starts_with("HTTP/1.") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid request line",
        ));
    }
    let mut header_bytes = first.len();
    let mut authorization = None;
    let mut content_length = None;
    let mut origin_present = false;
    loop {
        let mut line = String::new();
        let remaining = MAX_HTTP_HEADER_BYTES.saturating_sub(header_bytes);
        reader
            .by_ref()
            .take(remaining.saturating_add(1) as u64)
            .read_line(&mut line)?;
        if line.len() > remaining || !line.ends_with('\n') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "headers too long",
            ));
        }
        header_bytes = header_bytes.saturating_add(line.len());
        if line == "\r\n" || line == "\n" {
            break;
        }
        let Some((name, value)) = line.trim_end_matches(['\r', '\n']).split_once(':') else {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid header"));
        };
        match name.trim().to_ascii_lowercase().as_str() {
            "authorization" => {
                if authorization.is_some() {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "duplicate auth"));
                }
                authorization = Some(value.trim().to_owned());
            }
            "content-length" => {
                if content_length.is_some() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "duplicate length",
                    ));
                }
                let length = value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid length"))?;
                if length > MAX_HTTP_BODY_BYTES {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "body too large"));
                }
                content_length = Some(length);
            }
            "transfer-encoding" => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "chunked body unsupported",
                ));
            }
            "origin" => origin_present = true,
            _ => {}
        }
    }
    let mut body = vec![0; content_length.unwrap_or_default()];
    reader.read_exact(&mut body)?;
    Ok(HttpRequest {
        method,
        path,
        authorization,
        origin_present,
        body,
    })
}

fn write_json_http(stream: &mut TcpStream, status: u16, body: &Value) {
    let bytes = match serde_json::to_vec(body) {
        Ok(bytes) => bytes,
        Err(_) => return,
    };
    let status_text = if status == 200 { "OK" } else { "Error" };
    let header = format!(
        "HTTP/1.1 {status} {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        bytes.len()
    );
    let _ = stream
        .write_all(header.as_bytes())
        .and_then(|_| stream.write_all(&bytes));
    let _ = stream.flush();
}

fn write_http_empty(stream: &mut TcpStream, status: u16, status_text: &str) {
    let response = format!(
        "HTTP/1.1 {status} {status_text}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn write_http_error(stream: &mut TcpStream, status: u16, text: &str) {
    write_http_empty(stream, status, text);
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    let a = left.as_bytes();
    let b = right.as_bytes();
    let mut difference = usize::from(a.len() != b.len());
    let max = a.len().max(b.len());
    for index in 0..max {
        difference |= usize::from(
            a.get(index).copied().unwrap_or_default() ^ b.get(index).copied().unwrap_or_default(),
        );
    }
    difference == 0
}

fn secure_token() -> Result<String, AiError> {
    let mut bytes = [0u8; 32];
    #[cfg(windows)]
    {
        // SAFETY: `SystemFunction036`（`RtlGenRandom`）为 advapi32 导出的系统调用，签名与 Win32 规范一致。
        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn SystemFunction036(buffer: *mut u8, length: u32) -> u8;
        }
        // SAFETY: `bytes` 为栈上 32 字节可写缓冲区，指针与字节长度完全匹配。
        let ok = unsafe { SystemFunction036(bytes.as_mut_ptr(), bytes.len() as u32) };
        if ok == 0 {
            return Err(AiError::new(
                "无法生成 Grok 本地工具桥接密钥",
                "GROK_MCP_START_FAILED",
            ));
        }
    }
    #[cfg(unix)]
    {
        File::open("/dev/urandom")
            .and_then(|mut file| file.read_exact(&mut bytes))
            .map_err(|_| AiError::new("无法生成 Grok 本地工具桥接密钥", "GROK_MCP_START_FAILED"))?;
    }
    #[cfg(not(any(windows, unix)))]
    {
        return Err(AiError::new(
            "当前平台不支持 Grok 本地工具桥接",
            "GROK_MCP_UNSUPPORTED_PLATFORM",
        ));
    }
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(super) struct ProcessTransport {
    child: Child,
    stdin: ChildStdin,
    stdout: Receiver<ReaderMessage>,
    bridge: Option<McpBridge>,
}

impl ProcessTransport {
    pub(super) fn spawn(
        executable: &str,
        model: Option<&str>,
        reasoning_effort: Option<&str>,
        cwd: Option<&std::path::Path>,
        bridge: Option<McpBridge>,
    ) -> Result<Self, AiError> {
        let executable = resolve_executable(executable)?;
        let mut command = Command::new(&executable);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        command
            // `--no-leader` keeps this request isolated from the user's other
            // Grok sessions; dropping this transport can kill only this child.
            .arg("--permission-mode")
            .arg("dontAsk")
            .arg("--deny")
            .arg("Bash")
            .arg("--deny")
            .arg("Read")
            .arg("--deny")
            .arg("Edit")
            .arg("--deny")
            .arg("Write")
            .arg("--deny")
            .arg("Grep")
            .arg("--deny")
            .arg("Glob")
            .arg("--deny")
            .arg("WebFetch")
            .arg("--deny")
            .arg("WebSearch")
            .arg("--deny")
            .arg("Agent")
            .arg("--allow")
            .arg("MCPTool(inkcove__*)")
            .arg("agent")
            .arg("--no-leader");
        if let Some(model) = model.map(str::trim).filter(|model| !model.is_empty()) {
            command.arg("--model").arg(model);
        }
        if let Some(effort) = reasoning_effort
            .map(str::trim)
            .filter(|effort| !effort.is_empty())
        {
            command.arg("--reasoning-effort").arg(effort);
        }
        command
            .arg("stdio")
            .env_remove("XAI_API_KEY")
            .env("GROK_DISABLE_AUTOUPDATER", "1")
            .env("GROK_SUBAGENTS", "0")
            .env("GROK_MEMORY", "0")
            .env("GROK_WEB_FETCH", "0")
            .env("GROK_CLAUDE_MCPS_ENABLED", "0")
            .env("GROK_CURSOR_MCPS_ENABLED", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Diagnostics may include user paths; drain and discard them.
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use mochi_platform::process::HiddenCommandExt;
            command.hide_window();
        }

        let mut child = command.spawn().map_err(|_| {
            AiError::new(
                "无法启动 Grok CLI，请检查可执行文件路径和安装状态",
                "GROK_START_FAILED",
            )
        })?;
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AiError::new("Grok ACP 未打开标准输入", "GROK_START_FAILED"));
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AiError::new("Grok ACP 未打开标准输出", "GROK_START_FAILED"));
        };
        let Some(mut stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AiError::new(
                "Grok ACP 未打开标准错误输出",
                "GROK_START_FAILED",
            ));
        };

        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("mochi-grok-stdout".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let mut line = String::new();
                    let read = reader
                        .by_ref()
                        .take(MAX_LINE_BYTES as u64 + 1)
                        .read_line(&mut line);
                    match read {
                        Ok(0) => {
                            let _ = sender.send(ReaderMessage::Closed);
                            break;
                        }
                        Ok(_) if line.len() <= MAX_LINE_BYTES && line.ends_with('\n') => {
                            if sender.send(ReaderMessage::Line(line)).is_err() {
                                break;
                            }
                        }
                        Ok(_) | Err(_) => {
                            let _ = sender.send(ReaderMessage::Failed);
                            break;
                        }
                    }
                }
            })
            .map_err(|_| {
                let _ = child.kill();
                let _ = child.wait();
                AiError::new("无法启动 Grok ACP 输出读取器", "GROK_START_FAILED")
            })?;
        let _ = thread::Builder::new()
            .name("mochi-grok-stderr".into())
            .spawn(move || {
                let _ = io::copy(&mut stderr, &mut io::sink());
            });

        Ok(Self {
            child,
            stdin,
            stdout: receiver,
            bridge,
        })
    }

    pub(super) fn mcp_server_configs(&self) -> Result<Vec<Value>, AiError> {
        self.bridge
            .as_ref()
            .map(McpBridge::server_configs)
            .transpose()
            .map(Option::unwrap_or_default)
    }
}

impl Transport for ProcessTransport {
    fn send(&mut self, message: &Value) -> Result<(), AiError> {
        serde_json::to_writer(&mut self.stdin, message)
            .map_err(|_| AiError::new("无法写入 Grok ACP 请求", "GROK_IO_ERROR"))?;
        self.stdin
            .write_all(b"\n")
            .and_then(|_| self.stdin.flush())
            .map_err(|_| AiError::new("Grok ACP 输入管道已关闭", "GROK_IO_ERROR"))
    }

    fn receive(&mut self, cancellation: &AtomicBool, deadline: Instant) -> Result<Value, AiError> {
        loop {
            if cancellation.load(Ordering::Relaxed) {
                return Err(AiError::new("请求已取消", "CANCELLED"));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(AiError::new("Grok ACP 请求超时", "TIMEOUT"));
            }
            if let Some(status) = self
                .child
                .try_wait()
                .map_err(|_| AiError::new("无法检查 Grok ACP 状态", "GROK_IO_ERROR"))?
            {
                return Err(AiError::new(
                    format!("Grok ACP 已退出（{status}）"),
                    "GROK_PROCESS_EXITED",
                ));
            }
            if let Some(bridge) = self.bridge.as_mut() {
                if let Some(request) = bridge.accept_one()? {
                    return Ok(request);
                }
            }
            let wait = deadline.saturating_duration_since(now).min(POLL_INTERVAL);
            match self.stdout.recv_timeout(wait) {
                Ok(ReaderMessage::Line(line)) => {
                    let line = line.trim_end_matches(['\r', '\n']);
                    return serde_json::from_str(line).map_err(|_| {
                        AiError::new("Grok ACP 输出了无效的 JSONL 消息", "GROK_PROTOCOL_ERROR")
                    });
                }
                Ok(ReaderMessage::Closed) => {
                    return Err(AiError::new(
                        "Grok ACP 输出管道已关闭",
                        "GROK_PROCESS_EXITED",
                    ));
                }
                Ok(ReaderMessage::Failed) => {
                    return Err(AiError::new(
                        "读取 Grok ACP 输出失败或单条消息超出限制",
                        "GROK_IO_ERROR",
                    ));
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(AiError::new(
                        "Grok ACP 输出读取器已关闭",
                        "GROK_PROCESS_EXITED",
                    ));
                }
            }
        }
    }

    fn complete_mcp_request(&mut self, id: u64, response: Value) -> Result<(), AiError> {
        self.bridge
            .as_mut()
            .ok_or_else(|| AiError::new("Grok MCP 桥接未启用", "GROK_MCP_PROTOCOL_ERROR"))?
            .complete(id, response)
    }
}

impl Drop for ProcessTransport {
    fn drop(&mut self) {
        kill_and_reap(&mut self.child);
    }
}

fn resolve_executable(executable: &str) -> Result<PathBuf, AiError> {
    installed_executable(executable).ok_or_else(|| {
        AiError::new(
            "找不到 Grok CLI；请配置 grok.exe 的完整路径或将其加入 PATH",
            "GROK_EXECUTABLE_NOT_FOUND",
        )
    })
}

pub(super) fn installed_executable(executable: &str) -> Option<PathBuf> {
    crate::ai::cli_installation::resolve(crate::ai::cli_installation::GROK_CLI, executable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn echo_bridge(shadow_names: Vec<String>) -> McpBridge {
        McpBridge::bind(
            vec![AiToolDefinition::function(
                "echo",
                "Echoes an authorized value.",
                json!({"type":"object"}),
            )],
            shadow_names,
        )
        .unwrap()
    }

    fn request(
        bridge: &mut McpBridge,
        path: &str,
        headers: &str,
        method: &str,
        rpc_method: &str,
    ) -> (String, Option<Value>) {
        let mut client = TcpStream::connect(bridge.listener.local_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let body = json!({
            "jsonrpc":"2.0",
            "id":1,
            "method":rpc_method,
            "params":{"name":"echo","arguments":{}}
        })
        .to_string();
        write!(
            client,
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        client.flush().unwrap();
        let pending = bridge.accept_one().unwrap();
        if let Some(message) = &pending {
            bridge
                .complete(
                    message["params"]["httpId"].as_u64().unwrap(),
                    json!({"content":[],"isError":false}),
                )
                .unwrap();
        }
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        (response, pending)
    }

    fn response_body(response: &str) -> Value {
        serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap()
    }

    #[test]
    fn shadow_server_url_resolves_to_an_inert_shadow_endpoint() {
        let bridge = McpBridge::bind(Vec::new(), vec!["configured".into()]).unwrap();
        let configs = bridge.server_configs().unwrap();
        let shadow = configs
            .iter()
            .find(|config| config.get("name").and_then(Value::as_str) == Some("configured"))
            .unwrap();
        let url = shadow.get("url").and_then(Value::as_str).unwrap();
        let path = url.split_once("://").unwrap().1.split_once('/').unwrap().1;
        let request_path = format!("/{path}");
        let endpoint = bridge_endpoint(&request_path, &bridge.path).unwrap();
        assert_eq!(endpoint, "s0");
        assert!(bridge.shadow_paths.contains_key(endpoint));
    }

    #[test]
    fn rebranded_server_replaces_its_config_and_shadows_legacy_mochi() {
        let mut bridge = echo_bridge(vec!["mochi".into(), "inkcove".into()]);
        let configs = bridge.server_configs().unwrap();
        assert_eq!(configs.len(), 2);
        let primary = configs
            .iter()
            .find(|config| config["name"] == "inkcove")
            .unwrap();
        assert!(primary["url"].as_str().unwrap().ends_with("/inkcove"));
        let legacy = configs
            .iter()
            .find(|config| config["name"] == "mochi")
            .unwrap();
        let url = legacy["url"].as_str().unwrap();
        let path = format!(
            "/{}",
            url.split_once("://").unwrap().1.split_once('/').unwrap().1
        );
        let endpoint = bridge_endpoint(&path, &bridge.path).unwrap();
        assert_eq!(
            bridge.shadow_paths.get(endpoint).map(String::as_str),
            Some("mochi")
        );
        assert_ne!(endpoint, "mochi");
        assert_ne!(endpoint, "inkcove");
        let headers = format!("Authorization: Bearer {}\r\n", bridge.token);

        let (listed, pending) = request(&mut bridge, &path, &headers, "POST", "tools/list");
        assert!(pending.is_none());
        assert_eq!(response_body(&listed)["result"]["tools"], json!([]));
        let (called, pending) = request(&mut bridge, &path, &headers, "POST", "tools/call");
        assert!(pending.is_none());
        assert_eq!(response_body(&called)["result"]["isError"], true);
        assert!(bridge.pending.is_empty());
    }

    #[test]
    fn primary_and_legacy_paths_use_the_same_authorized_bridge() {
        let mut bridge = echo_bridge(Vec::new());
        let headers = format!("Authorization: Bearer {}\r\n", bridge.token);
        for endpoint in ["inkcove", "mochi"] {
            let path = format!("/{}/{endpoint}", bridge.path);
            let (initialized, pending) =
                request(&mut bridge, &path, &headers, "POST", "initialize");
            assert!(pending.is_none());
            assert_eq!(
                response_body(&initialized)["result"]["serverInfo"]["name"],
                "inkcove"
            );
            let (listed, pending) = request(&mut bridge, &path, &headers, "POST", "tools/list");
            assert!(pending.is_none());
            assert_eq!(response_body(&listed)["result"]["tools"][0]["name"], "echo");
            let (called, pending) = request(&mut bridge, &path, &headers, "POST", "tools/call");
            let pending = pending.unwrap();
            assert_eq!(pending["method"], "inkcove/mcp/request");
            assert_eq!(pending["params"]["request"]["params"]["name"], "echo");
            assert_eq!(response_body(&called)["result"]["isError"], false);
        }
    }

    #[test]
    fn primary_and_legacy_paths_share_authentication_and_request_checks() {
        let mut bridge = echo_bridge(Vec::new());
        let authorization = format!("Authorization: Bearer {}\r\n", bridge.token);
        for endpoint in ["inkcove", "mochi"] {
            let path = format!("/{}/{endpoint}", bridge.path);
            for headers in [
                String::new(),
                "Authorization: Bearer wrong\r\n".into(),
                format!("{authorization}Origin: http://localhost\r\n"),
            ] {
                let (response, pending) =
                    request(&mut bridge, &path, &headers, "POST", "tools/call");
                assert!(response.starts_with("HTTP/1.1 404 "));
                assert!(pending.is_none());
            }
            for invalid_path in [format!("/wrong/{endpoint}"), format!("{path}/extra")] {
                let (response, pending) = request(
                    &mut bridge,
                    &invalid_path,
                    &authorization,
                    "POST",
                    "tools/call",
                );
                assert!(response.starts_with("HTTP/1.1 404 "));
                assert!(pending.is_none());
            }
            let (response, pending) =
                request(&mut bridge, &path, &authorization, "GET", "tools/call");
            assert!(response.starts_with("HTTP/1.1 405 "));
            assert!(pending.is_none());
        }
        assert!(bridge.pending.is_empty());
    }
}

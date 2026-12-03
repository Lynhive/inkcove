use super::{is_tool_server_name, TOOL_SERVER_NAME};
pub(super) use crate::ai::cli_common::CliTransport as Transport;
use crate::ai::models::AiError;
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

const INITIALIZE_REQUEST_ID: &str = "inkcove-initialize-1";

/// Initialize Claude Code's documented Agent SDK stream-json control channel.
/// The MCP server itself is declared on the CLI command line; this control
/// request mirrors the SDK's initialize handshake.
pub(super) fn initialize<T: Transport>(
    transport: &mut T,
    cancellation: &AtomicBool,
    timeout: std::time::Duration,
    tools: &[Value],
) -> Result<(), AiError> {
    transport.send(&json!({
        "type": "control_request",
        "request_id": INITIALIZE_REQUEST_ID,
        "request": {"subtype": "initialize", "hooks": null}
    }))?;
    let deadline = Instant::now() + timeout;
    loop {
        let frame = transport.receive(cancellation, deadline)?;
        if frame.get("type").and_then(Value::as_str) == Some("control_response") {
            let response = frame.get("response").unwrap_or(&Value::Null);
            if response.get("request_id").and_then(Value::as_str) != Some(INITIALIZE_REQUEST_ID) {
                continue;
            }
            if response.get("subtype").and_then(Value::as_str) == Some("error") {
                return Err(AiError::new(
                    "Claude Code Agent SDK 控制通道初始化失败；请升级 Claude Code CLI",
                    "CLAUDE_PROTOCOL_ERROR",
                ));
            }
            if response.get("subtype").and_then(Value::as_str) != Some("success") {
                return Err(AiError::new(
                    "Claude Code Agent SDK 返回了未知初始化响应",
                    "CLAUDE_PROTOCOL_ERROR",
                ));
            }
            return Ok(());
        }

        // No turn has been sent yet, so there is no legitimate reason for the
        // CLI to execute a tool. However, the SDK bridge can initialize and
        // enumerate its own MCP server while the CLI is still completing its
        // handshake, so serve discovery and reject calls until the user turn
        // begins.
        if frame.get("type").and_then(Value::as_str) == Some("control_request") {
            let request_id = frame
                .get("request_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let request = frame.get("request").unwrap_or(&Value::Null);
            let response = match request.get("subtype").and_then(Value::as_str) {
                Some("mcp_message") => {
                    let server_name = request
                        .get("server_name")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let message = request.get("message").unwrap_or(&Value::Null);
                    json!({"mcp_response": mcp_discovery_response(server_name, message, tools)})
                }
                _ => {
                    transport.send(&control_error(
                        request_id,
                        "初始化完成前不接受工具或权限请求",
                    ))?;
                    continue;
                }
            };
            transport.send(&control_success(request_id, response))?;
        }
    }
}

fn mcp_discovery_response(server_name: &str, message: &Value, tools: &[Value]) -> Value {
    let method = message.get("method").and_then(Value::as_str);
    if method.is_some_and(|method| method.starts_with("notifications/")) {
        return json!({"jsonrpc":"2.0","result":{}});
    }
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    if !is_tool_server_name(server_name) {
        return mcp_error(id, -32601, "MCP server not found");
    }
    let Some(method) = method else {
        // Notifications are acknowledged at the outer SDK control layer. The
        // MCP server itself has no response frame for these.
        return json!({"jsonrpc":"2.0","result":{}});
    };
    match method {
        "initialize" => {
            let protocol_version = message
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-03-26");
            mcp_result(
                id,
                json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": TOOL_SERVER_NAME, "version": env!("CARGO_PKG_VERSION")},
                }),
            )
        }
        "ping" => mcp_result(id, json!({})),
        "tools/list" => mcp_result(id, json!({"tools": tools})),
        "tools/call" => mcp_error(
            id,
            -32001,
            "Tool calls are not accepted during initialization",
        ),
        _ => mcp_error(id, -32601, "Method not found"),
    }
}

pub(super) fn control_success(request_id: &str, response: Value) -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": response,
        }
    })
}

pub(super) fn control_error(request_id: &str, message: &str) -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "error",
            "request_id": request_id,
            "error": message,
        }
    })
}

pub(super) fn mcp_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message},
    })
}

pub(super) fn mcp_result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

pub(super) fn mcp_tool_result(id: Value, content: &str, is_error: bool) -> Value {
    mcp_result(
        id,
        json!({
            "content": [{"type": "text", "text": content}],
            "isError": is_error,
        }),
    )
}

pub(super) fn result_error(frame: &Value) -> AiError {
    let status = frame
        .get("api_error_status")
        .and_then(Value::as_u64)
        .and_then(|value| u16::try_from(value).ok());
    match status {
        Some(401 | 403) => AiError::new(
            "Claude Code 登录已失效或当前账户无权使用所选模型。请运行 `claude auth status` 检查登录状态。",
            "AUTH_REQUIRED",
        ),
        Some(429) => AiError::api(
            "Claude Code 请求受到了频率或订阅用量限制，请稍后再试或检查账户额度。",
            429,
        ),
        Some(status @ 500..=599) => AiError::api(
            format!("Claude 服务暂时不可用（HTTP {status}），请稍后重试。"),
            status,
        ),
        _ => match frame.get("subtype").and_then(Value::as_str) {
            Some("error_max_turns") => AiError::new(
                "Claude Code 本轮达到处理上限，请缩小任务范围后重试。",
                "CLAUDE_TURN_LIMIT",
            ),
            Some("error_during_execution") => AiError::new(
                "Claude Code 执行本轮请求时遇到错误，请检查模型、登录状态和 CLI 版本后重试。",
                "CLAUDE_RUN_FAILED",
            ),
            Some("error_max_budget_usd") => AiError::new(
                "Claude Code 本轮达到配置的费用上限。",
                "CLAUDE_USAGE_LIMIT",
            ),
            _ => AiError::new(
                format!(
                    "Claude Code 请求失败（诊断类别：{}），请检查 CLI 登录状态、模型和网络后重试。",
                    safe_error_class(frame)
                ),
                "CLAUDE_RUN_FAILED",
            ),
        },
    }
}

/// Reduce CLI-provided error strings to a small, non-sensitive category. The
/// payload itself can contain prompts, paths, account details, or credentials
/// and must never escape the process boundary.
fn safe_error_class(frame: &Value) -> &'static str {
    let mut text = String::new();
    if let Some(result) = frame.get("result").and_then(Value::as_str) {
        text.push_str(result);
    }
    if let Some(errors) = frame.get("errors").and_then(Value::as_array) {
        for error in errors.iter().filter_map(Value::as_str) {
            text.push('\n');
            text.push_str(error);
        }
    }
    let text = text.to_ascii_lowercase();
    if text.contains("mcp") || text.contains("tool") || text.contains("permission") {
        "工具/MCP 桥接"
    } else if text.contains("model") {
        "模型选择"
    } else if text.contains("auth") || text.contains("login") || text.contains("credential") {
        "登录状态"
    } else if text.contains("quota") || text.contains("usage") || text.contains("rate limit") {
        "账户用量"
    } else {
        "CLI 执行"
    }
}

pub(super) fn bounded_usage(value: Option<&Value>) -> i32 {
    value
        .and_then(Value::as_i64)
        .unwrap_or_default()
        .clamp(0, i64::from(i32::MAX)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeTransport {
        sent: Vec<Value>,
        received: Vec<Value>,
    }

    impl Transport for FakeTransport {
        fn send(&mut self, message: &Value) -> Result<(), AiError> {
            self.sent.push(message.clone());
            Ok(())
        }

        fn receive(
            &mut self,
            _cancellation: &AtomicBool,
            _deadline: Instant,
        ) -> Result<Value, AiError> {
            if self.received.is_empty() {
                return Err(AiError::new("fake transport empty", "TEST"));
            }
            Ok(self.received.remove(0))
        }
    }

    #[test]
    fn initializes_using_the_sdk_control_request_envelope() {
        let mut transport = FakeTransport {
            sent: Vec::new(),
            received: vec![json!({
                "type":"control_response",
                "response":{"subtype":"success","request_id":INITIALIZE_REQUEST_ID,"response":{}}
            })],
        };
        initialize(
            &mut transport,
            &AtomicBool::new(false),
            std::time::Duration::from_secs(1),
            &[],
        )
        .unwrap();
        assert_eq!(transport.sent[0]["type"], "control_request");
        assert_eq!(transport.sent[0]["request"]["subtype"], "initialize");
        assert_eq!(transport.sent[0]["request"]["hooks"], Value::Null);
    }

    #[test]
    fn discovery_accepts_current_and_legacy_server_names_without_exposing_legacy_identity() {
        let tools = [json!({"name":"note.search"})];
        for server_name in [TOOL_SERVER_NAME, super::super::LEGACY_TOOL_SERVER_NAME] {
            let response =
                mcp_discovery_response(server_name, &json!({"id":1,"method":"initialize"}), &tools);
            assert_eq!(response["result"]["serverInfo"]["name"], "inkcove");
            let response =
                mcp_discovery_response(server_name, &json!({"id":2,"method":"tools/list"}), &tools);
            assert_eq!(response["result"]["tools"], json!(tools));
        }
        let response = mcp_discovery_response(
            "unconfigured",
            &json!({"id":3,"method":"tools/list"}),
            &tools,
        );
        assert_eq!(response["error"]["code"], -32601);
    }

    #[test]
    fn mcp_tool_results_use_standard_mcp_json_rpc_shape() {
        let response = mcp_tool_result(json!(7), r#"{"ok":true}"#, false);
        assert_eq!(response["jsonrpc"], "2.0");
        assert_eq!(response["id"], 7);
        assert_eq!(response["result"]["isError"], false);
        assert_eq!(response["result"]["content"][0]["text"], r#"{"ok":true}"#);
    }

    #[test]
    fn result_errors_do_not_echo_cli_error_text() {
        let error = result_error(&json!({
            "subtype":"success",
            "is_error":true,
            "result":"contains sensitive prompt and file path",
            "api_error_status":429,
            "errors":["also sensitive"]
        }));
        assert_eq!(error.code, "API_ERROR");
        assert_eq!(error.status_code, Some(429));
        assert!(!error.message.contains("sensitive"));
    }

    #[test]
    fn generic_result_errors_include_only_a_safe_diagnostic_category() {
        let error = result_error(&json!({
            "subtype":"unrecognized_cli_subtype",
            "is_error":true,
            "result":"MCP tool error for secret-token and user prompt text",
            "errors":["C:\\private\\path\\prompt.md"]
        }));
        assert_eq!(error.code, "CLAUDE_RUN_FAILED");
        assert!(error.message.contains("工具/MCP 桥接"));
        assert!(!error.message.contains("secret-token"));
        assert!(!error.message.contains("user prompt"));
        assert!(!error.message.contains("private"));
    }
}

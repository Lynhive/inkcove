//! 通过 Codex `app-server` 驱动的 ChatGPT 订阅后端。
//!
//! 每次 Inkcove 请求独占一个临时 Codex 线程，对话记录仍以 Inkcove 本地数据为准；
//! 动态工具回调统一路由至带权限校验的 `ToolRunner`，原生执行策略跟随 Inkcove 当前模式。

mod errors;
mod permissions;
mod process;
mod protocol;

use crate::ai::agent_runner::{
    compact_transcript, context_budget, AgentEvent, AgentMode, AgentRequest, AgentResult,
    AgentTraceStep, ToolRunner,
};
use crate::ai::cli_common::{
    check_cancelled, conversation_estimated_tokens, decode_base64_utf8, guessed_media_type,
    is_text_filename, nonempty, parse_data_url, parse_tool_result, summarize_tool_args,
    tool_result_preview, CliModel, CliStatus,
};
use crate::ai::models::{
    AiCompletionResponse, AiError, AiFile, AiMessage, AiToolCall, AiToolDefinition, AiToolFunction,
};
use permissions::{ExecutionPolicy, BUILTIN_TOOL_POLICY};
use process::ProcessTransport;
use protocol::{new_peer, reject_unsolicited, RpcPeer, Transport};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RPC_TIMEOUT: Duration = Duration::from_secs(45);
const RUN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_USAGE: i32 = i32::MAX;
const TOOL_NOT_ALLOWED: &str = "该工具未由 Inkcove 授权";

#[derive(Debug, Clone)]
pub struct CodexOptions {
    pub executable: String,
    pub model: String,
    pub reasoning_effort: Option<String>,
    pub service_tier: Option<String>,
    /// Snapshot of Inkcove's automatic execution switch; Q&A never uses it.
    pub automatic_execution: bool,
    pub cwd: PathBuf,
}

pub type CodexModel = CliModel;
pub type CodexStatus = CliStatus;

/// Resolve the native Codex app-server executable using the same rules as
/// probe and run. This performs local filesystem/PATH inspection only.
pub fn installed_executable(configured_executable: &str) -> Option<PathBuf> {
    process::installed_executable(configured_executable)
}

/// Check Codex's CLI-owned account and model catalog without reading its auth
/// files. API-key and non-OpenAI provider accounts are never considered a
/// ChatGPT subscription login.
pub fn probe(executable: &str, cancellation: Arc<AtomicBool>) -> Result<CodexStatus, AiError> {
    check_cancelled(&cancellation)?;
    let process = ProcessTransport::spawn(executable)?;
    let mut peer = new_peer(process);
    protocol::initialize(&mut peer, &cancellation, RPC_TIMEOUT)?;
    protocol::read_status(&mut peer, &cancellation, RPC_TIMEOUT)
}

/// Run one ephemeral Codex turn, importing the complete Inkcove conversation
/// and returning its final assistant/tool transcript for Inkcove to persist.
pub fn run(
    options: &CodexOptions,
    request: AgentRequest,
    tool_runner: &dyn ToolRunner,
    cancellation: Arc<AtomicBool>,
    emit: &mut dyn FnMut(AgentEvent<'_>),
) -> Result<AgentResult, AiError> {
    check_cancelled(&cancellation)?;
    let system = request
        .system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty())
        .unwrap_or(super::agent_runner::SYSTEM_PROMPT);
    let effective_system = format!("{system}\n\n{BUILTIN_TOOL_POLICY}");

    // `request.tools` is the authorization snapshot for this turn. Do not
    // widen it with ToolRunner::disclosed_tools or any Codex-side tool catalog.
    let allowed_tools = if request.mode == AgentMode::QuestionAnswer {
        HashMap::new()
    } else {
        request
            .tools
            .iter()
            .filter(|tool| tool.kind == "function")
            .map(|tool| (tool.function.name.clone(), tool.clone()))
            .collect::<HashMap<_, _>>()
    };

    let mut transcript = Vec::with_capacity(request.messages.len() + 8);
    transcript.push(AiMessage::new("system", &effective_system));
    transcript.extend(request.messages.iter().cloned());
    let exposed_tools = if request.mode == AgentMode::QuestionAnswer {
        Vec::new()
    } else {
        request
            .tools
            .iter()
            .filter(|tool| tool.kind == "function")
            .cloned()
            .collect::<Vec<_>>()
    };
    let token_budget = context_budget(&request);
    compact_transcript(&mut transcript, &exposed_tools, token_budget);
    let estimated_tokens = conversation_estimated_tokens(&transcript, &exposed_tools);
    if estimated_tokens > token_budget {
        return Err(AiError::new(
            format!(
                "Codex 请求上下文约 {estimated_tokens} tokens，超过 Inkcove 安全预算 {token_budget} tokens"
            ),
            "CONTEXT_OVERFLOW",
        ));
    }
    let current_user = transcript
        .last()
        .filter(|message| message.role == "user")
        .ok_or_else(|| AiError::new("Codex 请求末尾必须是用户消息", "INVALID_REQUEST"))?;
    // Fail early rather than silently dropping any attachment type the
    // app-server protocol cannot represent.
    let current_input = message_user_input(current_user)?;
    let last_index = transcript.len().saturating_sub(1);
    let history_items = transcript
        .iter()
        .skip(1)
        .take(last_index.saturating_sub(1))
        .map(message_to_response_items)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();

    let process = ProcessTransport::spawn(&options.executable)?;
    let mut peer = new_peer(process);
    protocol::initialize(&mut peer, &cancellation, RPC_TIMEOUT)?;
    let account = peer.request_with(
        "account/read",
        json!({"refreshToken": false}),
        &cancellation,
        RPC_TIMEOUT,
        reject_unsolicited,
    )?;
    if account
        .get("account")
        .and_then(|account| account.get("type"))
        .and_then(Value::as_str)
        != Some("chatgpt")
    {
        return Err(AiError::new(
            "请先运行 codex login 并使用 ChatGPT 账户登录",
            "AUTH_REQUIRED",
        ));
    }
    let config_snapshot = peer.request_with(
        "config/read",
        json!({"cwd": options.cwd, "includeLayers": false}),
        &cancellation,
        RPC_TIMEOUT,
        reject_unsolicited,
    )?;
    let integration_overrides = integration_disable_overrides(&config_snapshot)?;

    let mut state = RunState::default();
    let dynamic_tools = allowed_tools
        .values()
        .map(|tool| {
            json!({
                "type": "function",
                "name": tool.function.name,
                "description": tool.function.description,
                "inputSchema": tool.function.parameters,
            })
        })
        .collect::<Vec<_>>();
    let selected_model = (!options.model.trim().is_empty()).then(|| json!(options.model.trim()));
    let execution_policy = ExecutionPolicy::new(options.automatic_execution, request.mode);
    let mut start_params = json!({
        "cwd": options.cwd,
        "model": selected_model.clone(),
        "modelProvider": "openai",
        "ephemeral": true,
        "baseInstructions": effective_system,
        "config": integration_overrides,
        "dynamicTools": dynamic_tools,
    });
    execution_policy.apply_thread(&mut start_params);
    if let Some(service_tier) = nonempty(&options.service_tier) {
        start_params["serviceTier"] = json!(service_tier);
    }

    let thread = peer.request_with(
        "thread/start",
        start_params,
        &cancellation,
        RPC_TIMEOUT,
        reject_unsolicited,
    )?;
    let thread_id = thread
        .get("thread")
        .and_then(|thread| thread.get("id"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| AiError::new("Codex 未返回 thread id", "CODEX_PROTOCOL_ERROR"))?
        .to_owned();

    if !history_items.is_empty() {
        peer.request_with(
            "thread/inject_items",
            json!({"threadId": thread_id, "items": history_items}),
            &cancellation,
            RPC_TIMEOUT,
            reject_unsolicited,
        )?;
    }

    emit(AgentEvent::ModelStart { iteration: 0 });
    let mut turn_params = json!({
        "threadId": thread_id,
        "input": current_input,
        "cwd": options.cwd,
        "model": selected_model,
    });
    execution_policy.apply_turn(&mut turn_params);
    if let Some(effort) = nonempty(&options.reasoning_effort) {
        turn_params["effort"] = json!(effort);
    }
    if let Some(service_tier) = nonempty(&options.service_tier) {
        turn_params["serviceTier"] = json!(service_tier);
    }

    let mut on_unsolicited = |peer: &mut RpcPeer<ProcessTransport>, message: Value| {
        let result = handle_run_message(
            peer,
            message,
            &thread_id,
            &allowed_tools,
            &exposed_tools,
            request.mode,
            request.max_tool_iterations,
            token_budget,
            tool_runner,
            &cancellation,
            &mut transcript,
            &mut state,
            emit,
        );
        preserve_limit_result(result, &mut state)
    };
    let started_turn = peer.request_with(
        "turn/start",
        turn_params,
        &cancellation,
        RPC_TIMEOUT,
        &mut on_unsolicited,
    )?;
    state.turn_id = started_turn
        .get("turn")
        .and_then(|turn| turn.get("id"))
        .cloned()
        .unwrap_or(Value::Null);

    let deadline = Instant::now() + RUN_TIMEOUT;
    while state.turn_status.is_none() {
        if cancellation.load(Ordering::Relaxed) {
            let _ = peer.notify(
                "turn/interrupt",
                json!({"threadId": thread_id, "turnId": state.turn_id}),
            );
            return Err(AiError::new("请求已取消", "CANCELLED"));
        }
        let message = match peer.receive(&cancellation, deadline) {
            Ok(message) => message,
            Err(error) if error.code == "CANCELLED" => {
                let _ = peer.notify(
                    "turn/interrupt",
                    json!({"threadId": thread_id, "turnId": state.turn_id}),
                );
                return Err(error);
            }
            Err(error) if error.code == "TIMEOUT" => {
                let _ = peer.notify(
                    "turn/interrupt",
                    json!({"threadId": thread_id, "turnId": state.turn_id}),
                );
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        let result = handle_run_message(
            &mut peer,
            message,
            &thread_id,
            &allowed_tools,
            &exposed_tools,
            request.mode,
            request.max_tool_iterations,
            token_budget,
            tool_runner,
            &cancellation,
            &mut transcript,
            &mut state,
            emit,
        );
        preserve_limit_result(result, &mut state)?;
    }

    let finish_reason = match state.turn_status.as_deref() {
        Some("completed") => "stop",
        Some("interrupted") => {
            return Err(AiError::new(
                "Codex turn was interrupted",
                "CODEX_INTERRUPTED",
            ));
        }
        Some("failed") => {
            return Err(state
                .turn_error
                .unwrap_or_else(|| errors::turn_error(&Value::Null)));
        }
        _ => "error",
    };
    let final_content = if !state.final_content.is_empty() {
        state.final_content.clone()
    } else {
        state.latest_agent_content.clone()
    };
    if let Some(item_id) = state.final_item_id.as_deref() {
        if !state.streamed_item_ids.contains(item_id) && !final_content.is_empty() {
            emit(AgentEvent::ContentDelta {
                delta: &final_content,
            });
        }
    } else if !state.streamed_any_content && !final_content.is_empty() {
        emit(AgentEvent::ContentDelta {
            delta: &final_content,
        });
    }

    if !state.reasoning.is_empty() {
        let step = AgentTraceStep::Thinking {
            text: state.reasoning.clone(),
            duration_ms: Some(state.started.elapsed().as_millis() as u64),
        };
        state.trace.push(step);
        emit(AgentEvent::TraceStep {
            step: state.trace.last().expect("just pushed a thinking trace"),
        });
    }

    transcript.push(AiMessage::new("assistant", &final_content));
    emit(AgentEvent::Final {
        content: &final_content,
    });

    let response = AiCompletionResponse {
        content: final_content,
        finish_reason: finish_reason.into(),
        reasoning: (!state.reasoning.is_empty()).then_some(state.reasoning),
        prompt_tokens: state.usage.input_tokens,
        completion_tokens: state.usage.output_tokens,
        total_tokens: state.usage.total_tokens,
        usage_source: if state.usage.reported {
            "provider".into()
        } else {
            "estimated".into()
        },
        ..Default::default()
    };
    Ok(AgentResult {
        response,
        trace: state.trace,
        transcript,
    })
}

// Preserve receipts for tools that already ran when Inkcove stops a turn at a
// configured limit, just as the HTTP agent loop does.
fn preserve_limit_result(result: Result<(), AiError>, state: &mut RunState) -> Result<(), AiError> {
    match result {
        Err(error) if matches!(error.code.as_str(), "TOOL_LIMIT" | "CONTEXT_OVERFLOW") => {
            state.turn_status = Some("limited".into());
            state.final_content = format!("{}。本轮已停止，请缩小任务范围后继续。", error.message);
            state.final_item_id = None;
            state.streamed_any_content = false;
            Ok(())
        }
        other => other,
    }
}

/// App-server configuration layers are recursively merged, so setting
/// `mcp_servers = {}` does not erase integrations already present in the
/// user's Codex config. Read the effective config in memory and produce only
/// per-integration disable flags; never log or return the original values.
fn integration_disable_overrides(config_read: &Value) -> Result<Value, AiError> {
    let Some(config) = config_read.get("config").and_then(Value::as_object) else {
        return Err(AiError::new(
            "Codex 未返回可验证的配置，无法隔离外部工具",
            "CODEX_PROTOCOL_ERROR",
        ));
    };
    let disabled_entries = |key: &str| {
        config
            .get(key)
            .and_then(Value::as_object)
            .map(|entries| {
                entries
                    .keys()
                    .map(|name| (name.clone(), json!({"enabled": false})))
                    .collect::<serde_json::Map<String, Value>>()
            })
            .unwrap_or_default()
    };

    let mcp_servers = disabled_entries("mcp_servers");
    let plugins = disabled_entries("plugins");
    let mut overrides = serde_json::Map::new();
    if !mcp_servers.is_empty() {
        overrides.insert("mcp_servers".into(), Value::Object(mcp_servers));
    }
    if !plugins.is_empty() {
        overrides.insert("plugins".into(), Value::Object(plugins));
    }
    Ok(Value::Object(overrides))
}

#[derive(Default)]
struct Usage {
    reported: bool,
    input_tokens: i32,
    output_tokens: i32,
    total_tokens: i32,
}

struct RunState {
    started: Instant,
    turn_id: Value,
    turn_status: Option<String>,
    turn_error: Option<AiError>,
    latest_agent_content: String,
    final_content: String,
    final_item_id: Option<String>,
    streamed_any_content: bool,
    streamed_item_ids: HashSet<String>,
    agent_items: HashMap<String, String>,
    tool_calls: usize,
    reasoning: String,
    trace: Vec<AgentTraceStep>,
    usage: Usage,
}

impl Default for RunState {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            turn_id: Value::Null,
            turn_status: None,
            turn_error: None,
            latest_agent_content: String::new(),
            final_content: String::new(),
            final_item_id: None,
            streamed_any_content: false,
            streamed_item_ids: HashSet::new(),
            agent_items: HashMap::new(),
            tool_calls: 0,
            reasoning: String::new(),
            trace: Vec::new(),
            usage: Usage::default(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_run_message<T: Transport>(
    peer: &mut RpcPeer<T>,
    message: Value,
    thread_id: &str,
    allowed_tools: &HashMap<String, AiToolDefinition>,
    exposed_tools: &[AiToolDefinition],
    mode: AgentMode,
    max_tool_iterations: usize,
    token_budget: i64,
    tool_runner: &dyn ToolRunner,
    cancellation: &Arc<AtomicBool>,
    transcript: &mut Vec<AiMessage>,
    state: &mut RunState,
    emit: &mut dyn FnMut(AgentEvent<'_>),
) -> Result<(), AiError> {
    if state.turn_status.as_deref() == Some("limited") {
        return reject_unsolicited(peer, message);
    }
    if message.get("id").is_some() {
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        if method == "item/tool/call" {
            return handle_dynamic_tool_call(
                peer,
                message,
                thread_id,
                allowed_tools,
                exposed_tools,
                mode,
                max_tool_iterations,
                token_budget,
                tool_runner,
                cancellation,
                transcript,
                state,
                emit,
            );
        }
        return reject_unsolicited(peer, message);
    }

    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "item/agentMessage/delta" => {
            if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                if !delta.is_empty() {
                    let item_id = params
                        .get("itemId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    if !item_id.is_empty() {
                        state
                            .agent_items
                            .entry(item_id.clone())
                            .or_default()
                            .push_str(delta);
                        state.streamed_item_ids.insert(item_id);
                    }
                    state.streamed_any_content = true;
                    emit(AgentEvent::ContentDelta { delta });
                }
            }
        }
        "item/reasoning/summaryTextDelta" => {
            if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                if !delta.is_empty() {
                    state.reasoning.push_str(delta);
                    emit(AgentEvent::ReasoningDelta { delta });
                }
            }
        }
        "item/completed" => {
            let Some(item) = params.get("item") else {
                return Ok(());
            };
            if item.get("type").and_then(Value::as_str) == Some("agentMessage") {
                let text = item
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                state.latest_agent_content = text.clone();
                let phase = item.get("phase").and_then(Value::as_str);
                let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
                if phase == Some("final_answer") || phase.is_none() {
                    state.final_content = text.clone();
                    if !id.is_empty() {
                        state.final_item_id = Some(id.to_owned());
                    }
                }
                if !id.is_empty() {
                    state.agent_items.insert(id.to_owned(), text);
                }
            }
        }
        "turn/plan/updated" => {
            let Some(plan) = params.get("plan").and_then(Value::as_array) else {
                return Ok(());
            };
            if plan.is_empty() {
                return Ok(());
            }
            state
                .trace
                .retain(|step| !matches!(step, AgentTraceStep::Plan { .. }));
            let step = AgentTraceStep::Plan {
                steps: plan.clone(),
                note: params
                    .get("explanation")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            };
            state.trace.push(step);
            emit(AgentEvent::TraceStep {
                step: state.trace.last().expect("just pushed a plan trace"),
            });
        }
        "thread/tokenUsage/updated" => {
            let usage = params.get("tokenUsage");
            let last = usage.and_then(|usage| usage.get("last"));
            let total = usage.and_then(|usage| usage.get("total"));
            if let Some(value) = total.or(last) {
                state.usage.input_tokens = token_count(value.get("inputTokens"));
                state.usage.output_tokens = token_count(value.get("outputTokens"));
                state.usage.total_tokens = token_count(value.get("totalTokens"));
                state.usage.reported = true;
            }
        }
        "turn/completed" => {
            if params.get("threadId").and_then(Value::as_str) == Some(thread_id) {
                if let Some(turn) = params.get("turn") {
                    state.turn_id = turn.get("id").cloned().unwrap_or(Value::Null);
                    state.turn_status = turn
                        .get("status")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    if state.turn_status.as_deref() == Some("failed") {
                        state.turn_error = Some(errors::turn_error(
                            turn.get("error").unwrap_or(&Value::Null),
                        ));
                    }
                    if let Some(items) = turn.get("items").and_then(Value::as_array) {
                        for item in items {
                            if item.get("type").and_then(Value::as_str) == Some("agentMessage") {
                                let text = item
                                    .get("text")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default()
                                    .to_owned();
                                let phase = item.get("phase").and_then(Value::as_str);
                                state.latest_agent_content = text.clone();
                                if phase == Some("final_answer") || phase.is_none() {
                                    state.final_content = text.clone();
                                    state.final_item_id =
                                        item.get("id").and_then(Value::as_str).map(str::to_owned);
                                }
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
    let _ = (mode, cancellation, transcript, tool_runner);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn handle_dynamic_tool_call<T: Transport>(
    peer: &mut RpcPeer<T>,
    message: Value,
    thread_id: &str,
    allowed_tools: &HashMap<String, AiToolDefinition>,
    exposed_tools: &[AiToolDefinition],
    mode: AgentMode,
    max_tool_iterations: usize,
    token_budget: i64,
    tool_runner: &dyn ToolRunner,
    cancellation: &Arc<AtomicBool>,
    transcript: &mut Vec<AiMessage>,
    state: &mut RunState,
    emit: &mut dyn FnMut(AgentEvent<'_>),
) -> Result<(), AiError> {
    let Some(response_id) = message.get("id").filter(|id| !id.is_null()).cloned() else {
        return Ok(());
    };
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let call_id = params
        .get("callId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| response_id.to_string());
    let name = params
        .get("tool")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let args_value = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let arguments = match args_value {
        Value::String(raw) => raw,
        other => serde_json::to_string(&other)
            .map_err(|_| AiError::new("Codex 工具参数无法编码", "CODEX_PROTOCOL_ERROR"))?,
    };
    let parsed_args = serde_json::from_str::<Value>(&arguments).ok();
    let summary = parsed_args.as_ref().and_then(summarize_tool_args);
    let call = AiToolCall {
        id: call_id.clone(),
        kind: "function".into(),
        function: AiToolFunction {
            name: name.clone(),
            arguments: arguments.clone(),
        },
    };

    transcript.push(AiMessage {
        role: "assistant".into(),
        tool_calls: Some(vec![call.clone()]),
        hidden: true,
        ..Default::default()
    });
    emit(AgentEvent::ToolStart {
        name: &name,
        summary: summary.as_deref(),
    });

    let started = Instant::now();
    let call_thread_matches = params.get("threadId").and_then(Value::as_str) == Some(thread_id);
    let at_tool_limit = state.tool_calls >= max_tool_iterations;
    let raw = if at_tool_limit {
        json!({"ok": false, "error": "工具调用次数达到本轮上限"}).to_string()
    } else if mode == AgentMode::Agent
        && call_thread_matches
        && allowed_tools.contains_key(&name)
        && parsed_args.as_ref().is_some_and(Value::is_object)
    {
        if cancellation.load(Ordering::Relaxed) {
            let denied = json!({"ok": false, "error": "请求已取消"}).to_string();
            let _ = peer.respond(response_id, dynamic_tool_result(&denied, false));
            return Err(AiError::new("请求已取消", "CANCELLED"));
        }
        tool_runner.execute(&call)
    } else if mode == AgentMode::QuestionAnswer {
        json!({"ok": false, "error": "问答模式不执行工具"}).to_string()
    } else if !call_thread_matches {
        json!({"ok": false, "error": "工具调用的会话标识不匹配"}).to_string()
    } else if !allowed_tools.contains_key(&name) {
        json!({"ok": false, "error": TOOL_NOT_ALLOWED}).to_string()
    } else {
        json!({"ok": false, "error": "工具参数必须是 JSON 对象"}).to_string()
    };
    if !at_tool_limit {
        state.tool_calls = state.tool_calls.saturating_add(1);
    }
    let duration_ms = started.elapsed().as_millis() as u64;
    let (raw, ok) = parse_tool_result(&raw);

    transcript.push(AiMessage::tool_result(&call_id, &name, &raw));
    emit(AgentEvent::ToolResult {
        name: &name,
        ok,
        duration_ms,
        summary: summary.as_deref(),
    });
    let result = AgentTraceStep::Tool {
        name: name.clone(),
        summary: summary.clone(),
        ok,
        duration_ms,
        result_preview: tool_result_preview(&raw, ok),
    };
    state.trace.push(result);
    emit(AgentEvent::TraceStep {
        step: state.trace.last().expect("just pushed a tool trace"),
    });

    let estimated_tokens = conversation_estimated_tokens(transcript, exposed_tools);
    if estimated_tokens > token_budget {
        peer.respond(
            response_id,
            dynamic_tool_result(
                r#"{"ok":false,"error":"工具结果超过本轮上下文预算，已停止"}"#,
                false,
            ),
        )?;
        let _ = peer.notify(
            "turn/interrupt",
            json!({"threadId": thread_id, "turnId": state.turn_id}),
        );
        return Err(AiError::new(
            format!("Codex 工具结果后上下文约 {estimated_tokens} tokens，超过 Inkcove 安全预算 {token_budget} tokens"),
            "CONTEXT_OVERFLOW",
        ));
    }
    peer.respond(response_id, dynamic_tool_result(&raw, ok))?;
    if cancellation.load(Ordering::Relaxed) {
        let _ = peer.notify(
            "turn/interrupt",
            json!({"threadId": thread_id, "turnId": state.turn_id}),
        );
        return Err(AiError::new("请求已取消", "CANCELLED"));
    }
    if at_tool_limit {
        let _ = peer.notify(
            "turn/interrupt",
            json!({"threadId": thread_id, "turnId": state.turn_id}),
        );
        return Err(AiError::new(
            "Codex 工具调用次数超过 Inkcove 限制",
            "TOOL_LIMIT",
        ));
    }
    Ok(())
}

fn dynamic_tool_result(raw: &str, success: bool) -> Value {
    json!({
        "contentItems": [{"type": "inputText", "text": raw}],
        "success": success,
    })
}

fn token_count(value: Option<&Value>) -> i32 {
    value
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(0, i64::from(MAX_USAGE)) as i32
}

fn message_to_response_items(message: &AiMessage) -> Result<Vec<Value>, AiError> {
    if message.role == "tool" {
        if let Some(call_id) = message.tool_call_id.as_deref() {
            return Ok(vec![json!({
                "type": "function_call_output",
                "call_id": call_id,
                "output": message.content.as_deref().unwrap_or_default(),
            })]);
        }
    }

    let mut content = Vec::new();
    if message.role == "user" {
        for file in &message.files {
            content.extend(file_to_response_content(file)?);
        }
        for image in &message.images {
            content.push(json!({"type": "input_image", "image_url": image}));
        }
    } else if !message.images.is_empty() || !message.files.is_empty() {
        return Err(AiError::new(
            "只有用户消息可以包含 Codex 图片或文件附件",
            "UNSUPPORTED_ATTACHMENT",
        ));
    }
    if let Some(text) = message.content.as_deref().filter(|text| !text.is_empty()) {
        content.push(json!({
            "type": if message.role == "assistant" { "output_text" } else { "input_text" },
            "text": text,
        }));
    }

    let role = match message.role.as_str() {
        "system" | "developer" => "developer",
        "assistant" => "assistant",
        "user" => "user",
        "tool" => "assistant",
        _ => "user",
    };
    let mut items = Vec::new();
    if !content.is_empty()
        || message
            .tool_calls
            .as_deref()
            .is_none_or(|calls| calls.is_empty())
    {
        items.push(json!({"type": "message", "role": role, "content": content}));
    }
    if let Some(calls) = message.tool_calls.as_deref() {
        for call in calls {
            items.push(json!({
                "type": "function_call",
                "call_id": call.id,
                "name": call.function.name,
                "arguments": call.function.arguments,
            }));
        }
    }
    Ok(items)
}

fn message_user_input(message: &AiMessage) -> Result<Vec<Value>, AiError> {
    let mut inputs = Vec::new();
    for file in &message.files {
        for item in file_to_user_input(file)? {
            inputs.push(item);
        }
    }
    for image in &message.images {
        inputs.push(json!({"type": "image", "url": image}));
    }
    if let Some(text) = message.content.as_deref().filter(|text| !text.is_empty()) {
        inputs.push(json!({"type": "text", "text": text}));
    }
    if inputs.is_empty() {
        return Err(AiError::new(
            "Codex 用户消息没有文本或图片",
            "INVALID_REQUEST",
        ));
    }
    Ok(inputs)
}

fn file_to_user_input(file: &AiFile) -> Result<Vec<Value>, AiError> {
    file_to_content(file, true)
}

fn file_to_response_content(file: &AiFile) -> Result<Vec<Value>, AiError> {
    file_to_content(file, false)
}

fn file_to_content(file: &AiFile, user_input: bool) -> Result<Vec<Value>, AiError> {
    let filename = if file.filename.trim().is_empty() {
        "unnamed attachment"
    } else {
        file.filename.trim()
    };
    let data = file.file_data.trim();
    if data.is_empty() {
        return Err(AiError::new(
            format!("Codex 不支持缺少内容的附件：{filename}"),
            "UNSUPPORTED_ATTACHMENT",
        ));
    }

    let (media_type, payload, is_base64) = parse_data_url(data);
    let media_type = media_type.unwrap_or_else(|| guessed_media_type(filename).to_owned());
    if media_type.starts_with("image/") {
        let url = if data.starts_with("http://")
            || data.starts_with("https://")
            || data.starts_with("data:")
        {
            data.to_owned()
        } else {
            format!("data:{media_type};base64,{data}")
        };
        return Ok(vec![if user_input {
            json!({"type": "image", "url": url})
        } else {
            json!({"type": "input_image", "image_url": url})
        }]);
    }

    if media_type == "text/plain" || is_text_filename(filename) {
        let text = if is_base64 {
            decode_base64_utf8(payload).map_err(|invalid_utf8| {
                AiError::new(
                    if invalid_utf8 {
                        format!("Codex 文本附件不是 UTF-8：{filename}")
                    } else {
                        format!("Codex 无法解码文本附件：{filename}")
                    },
                    "UNSUPPORTED_ATTACHMENT",
                )
            })?
        } else if data.starts_with("data:") {
            payload.to_owned()
        } else {
            data.to_owned()
        };
        let rendered = format!("[Attached text file: {filename}]\n{text}");
        return Ok(vec![if user_input {
            json!({"type": "text", "text": rendered})
        } else {
            json!({"type": "input_text", "text": rendered})
        }]);
    }

    Err(AiError::new(
        format!("Codex app-server 不支持直接读取此附件类型：{filename} ({media_type})"),
        "UNSUPPORTED_ATTACHMENT",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    #[test]
    fn integration_overrides_disable_every_named_entry_without_copying_secrets() {
        let overrides = integration_disable_overrides(&json!({"config": {
            "mcp_servers": {"server.with.dots": {"enabled": true, "env": {"TOKEN": "private-value"}}},
            "plugins": {"plugin@marketplace": {"enabled": true, "secret": "private-value"}}
        }})).unwrap();
        assert_eq!(
            overrides["mcp_servers"]["server.with.dots"],
            json!({"enabled": false})
        );
        assert_eq!(
            overrides["plugins"]["plugin@marketplace"],
            json!({"enabled": false})
        );
        assert!(!overrides.to_string().contains("private-value"));
        assert_eq!(
            integration_disable_overrides(&json!({})).unwrap_err().code,
            "CODEX_PROTOCOL_ERROR"
        );
    }

    struct EchoTools {
        calls: Mutex<Vec<AiToolCall>>,
        output: String,
    }

    impl ToolRunner for EchoTools {
        fn execute(&self, call: &AiToolCall) -> String {
            self.calls.lock().unwrap().push(call.clone());
            self.output.clone()
        }
        fn disclosed_tools(&self) -> Option<Vec<AiToolDefinition>> {
            // The Codex boundary must not widen request.tools from this value.
            Some(vec![AiToolDefinition::function(
                "unrequested",
                "not authorized by this request",
                json!({"type": "object"}),
            )])
        }
    }

    struct FakeTransport {
        incoming: VecDeque<Value>,
        sent: Vec<Value>,
    }

    impl Transport for FakeTransport {
        fn send(&mut self, message: &Value) -> Result<(), AiError> {
            self.sent.push(message.clone());
            Ok(())
        }

        fn receive(
            &mut self,
            cancellation: &AtomicBool,
            _deadline: Instant,
        ) -> Result<Value, AiError> {
            if cancellation.load(Ordering::Relaxed) {
                return Err(AiError::new("cancelled", "CANCELLED"));
            }
            self.incoming
                .pop_front()
                .ok_or_else(|| AiError::new("fake transport exhausted", "TEST_ERROR"))
        }
    }

    #[test]
    fn dynamic_tool_rpc_round_trip_executes_only_request_whitelisted_tools() {
        let tools = EchoTools {
            calls: Mutex::new(Vec::new()),
            output: r#"{"ok":false,"error":"denied by Inkcove"}"#.into(),
        };
        let mut peer = new_peer(FakeTransport {
            incoming: [json!({
                "id": "tool-rpc-1",
                "method": "item/tool/call",
                "params": {
                    "threadId": "thread-1",
                    "turnId": "turn-1",
                    "callId": "call-1",
                    "tool": "file_read",
                    "arguments": {"path": "note.md"}
                }
            })]
            .into(),
            sent: Vec::new(),
        });
        let cancellation = Arc::new(AtomicBool::new(false));
        let allowed = HashMap::from([(
            "file_read".into(),
            AiToolDefinition::function(
                "file_read",
                "Read an Inkcove file",
                json!({"type": "object", "properties": {"path": {"type": "string"}}}),
            ),
        )]);
        let exposed = allowed.values().cloned().collect::<Vec<_>>();
        let mut transcript = vec![
            AiMessage::new("system", "policy"),
            AiMessage::new("user", "read it"),
        ];
        let mut state = RunState::default();
        let mut events = Vec::new();

        let message = peer
            .receive(&cancellation, Instant::now() + Duration::from_secs(1))
            .unwrap();
        handle_run_message(
            &mut peer,
            message,
            "thread-1",
            &allowed,
            &exposed,
            AgentMode::Agent,
            3,
            100_000,
            &tools,
            &cancellation,
            &mut transcript,
            &mut state,
            &mut |event| match event {
                AgentEvent::ToolStart { name, .. } => events.push(format!("start:{name}")),
                AgentEvent::ToolResult { name, ok, .. } => {
                    events.push(format!("result:{name}:{ok}"))
                }
                _ => {}
            },
        )
        .unwrap();

        assert_eq!(tools.calls.lock().unwrap().len(), 1);
        assert_eq!(tools.calls.lock().unwrap()[0].function.name, "file_read");
        assert_eq!(transcript.len(), 4);
        assert_eq!(transcript[2].tool_calls.as_ref().unwrap()[0].id, "call-1");
        assert_eq!(
            transcript[3].content.as_deref(),
            Some(r#"{"ok":false,"error":"denied by Inkcove"}"#)
        );
        assert!(matches!(
            state.trace.as_slice(),
            [AgentTraceStep::Tool { ok: false, .. }]
        ));
        assert_eq!(events, ["start:file_read", "result:file_read:false"]);
        assert_eq!(peer.transport().sent[0]["result"]["success"], false);
        assert_eq!(
            peer.transport().sent[0]["result"]["contentItems"][0]["text"],
            tools.output
        );
    }

    #[test]
    fn unlisted_dynamic_tool_is_returned_as_failure_without_execution() {
        let tools = EchoTools {
            calls: Mutex::new(Vec::new()),
            output: r#"{"ok":true}"#.into(),
        };
        let mut peer = new_peer(FakeTransport {
            incoming: [json!({
                "id": 8,
                "method": "item/tool/call",
                "params": {"threadId": "thread-1", "callId": "call-x", "tool": "unrequested", "arguments": {}}
            })]
            .into(),
            sent: Vec::new(),
        });
        let cancellation = Arc::new(AtomicBool::new(false));
        let mut transcript = vec![AiMessage::new("user", "try it")];
        let mut state = RunState::default();
        let message = peer
            .receive(&cancellation, Instant::now() + Duration::from_secs(1))
            .unwrap();
        handle_run_message(
            &mut peer,
            message,
            "thread-1",
            &HashMap::new(),
            &[],
            AgentMode::Agent,
            3,
            100_000,
            &tools,
            &cancellation,
            &mut transcript,
            &mut state,
            &mut |_| {},
        )
        .unwrap();

        assert!(tools.calls.lock().unwrap().is_empty());
        assert_eq!(peer.transport().sent[0]["result"]["success"], false);
        assert!(transcript[1].tool_calls.is_some());
        assert!(transcript[2]
            .content
            .as_deref()
            .unwrap()
            .contains(TOOL_NOT_ALLOWED));
    }

    #[test]
    fn image_and_plain_text_attachments_are_preserved_and_unknown_files_fail_closed() {
        let image = AiFile {
            filename: "tiny.png".into(),
            file_data: "data:image/png;base64,YQ==".into(),
        };
        let image_input = file_to_user_input(&image).unwrap();
        assert_eq!(image_input[0]["type"], "image");
        assert_eq!(image_input[0]["url"], image.file_data);

        let text = AiFile {
            filename: "note.txt".into(),
            file_data: "data:text/plain;base64,aGVsbG8=".into(),
        };
        let text_input = file_to_user_input(&text).unwrap();
        assert_eq!(text_input[0]["type"], "text");
        assert!(text_input[0]["text"].as_str().unwrap().contains("hello"));

        let pdf = AiFile {
            filename: "document.pdf".into(),
            file_data: "data:application/pdf;base64,YQ==".into(),
        };
        assert_eq!(
            file_to_user_input(&pdf).unwrap_err().code,
            "UNSUPPORTED_ATTACHMENT"
        );
    }

    #[test]
    fn tool_limits_prevent_execution_and_oversized_results_never_reach_codex() {
        for (limit, budget, output, expected, calls) in [
            (0, 100_000, r#"{"ok":true}"#.to_owned(), "TOOL_LIMIT", 0),
            (
                2,
                100,
                json!({"ok":true,"data":"large-payload".repeat(1000)}).to_string(),
                "CONTEXT_OVERFLOW",
                1,
            ),
        ] {
            let tools = EchoTools {
                calls: Mutex::new(Vec::new()),
                output,
            };
            let mut peer = new_peer(FakeTransport {
                incoming: VecDeque::new(),
                sent: Vec::new(),
            });
            let definition = AiToolDefinition::function("echo", "echo", json!({"type":"object"}));
            let allowed = HashMap::from([("echo".into(), definition.clone())]);
            let result = handle_run_message(
                &mut peer,
                json!({"id":99,"method":"item/tool/call","params":{
                    "threadId":"thread-1","callId":"call-1","tool":"echo","arguments":{}
                }}),
                "thread-1",
                &allowed,
                &[definition],
                AgentMode::Agent,
                limit,
                budget,
                &tools,
                &Arc::new(AtomicBool::new(false)),
                &mut Vec::new(),
                &mut RunState::default(),
                &mut |_| {},
            );
            assert_eq!(result.unwrap_err().code, expected);
            assert_eq!(tools.calls.lock().unwrap().len(), calls);
            assert_eq!(peer.transport().sent[0]["result"]["success"], false);
            assert!(!peer.transport().sent[0]
                .to_string()
                .contains("large-payload"));
            let mut state = RunState::default();
            preserve_limit_result(Err(AiError::new("达到限制", expected)), &mut state).unwrap();
            assert_eq!(state.turn_status.as_deref(), Some("limited"));
            assert!(state.final_content.contains("已停止"));
        }
    }

    #[test]
    #[ignore = "requires an authenticated Codex ChatGPT account; executable discovery uses PATH/vendor fallback"]
    fn live_smoke_codex_injects_history_and_round_trips_one_echo_tool() {
        let workspace = crate::test_support::TempWorkspace::new("codex-live-");
        let executable = std::env::var("MOCHI_CODEX_EXECUTABLE").unwrap_or_default();
        let status = probe(&executable, Arc::new(AtomicBool::new(false))).unwrap();
        assert!(status.logged_in && !status.models.is_empty());
        let tools = EchoTools {
            calls: Mutex::new(Vec::new()),
            output: r#"{"ok":true,"data":{"echo":"MOCHI_CODEX_SMOKE"}}"#.into(),
        };
        let echo_tool = AiToolDefinition::function(
            "codex_smoke_echo",
            "Harmless smoke-test tool that echoes its marker; it has no side effects.",
            json!({
                "type": "object",
                "properties": {"marker": {"type": "string"}},
                "required": ["marker"],
                "additionalProperties": false
            }),
        );
        let result = run(
            &CodexOptions {
                executable,
                model: std::env::var("MOCHI_CODEX_MODEL").unwrap_or_default(),
                reasoning_effort: Some("low".into()),
                service_tier: Some("default".into()),
                automatic_execution: false,
                cwd: workspace.to_path_buf(),
            },
            AgentRequest {
                messages: vec![
                    AiMessage::new("user", "Remember this history marker: MOCHI_HISTORY_SMOKE."),
                    AiMessage::new("assistant", "I will remember MOCHI_HISTORY_SMOKE."),
                    AiMessage::new(
                        "user",
                        "Call codex_smoke_echo exactly once using the marker I asked you to remember in our earlier messages, then reply with exactly OK.",
                    ),
                ],
                max_tool_iterations: 2,
                tools: vec![echo_tool],
                mode: AgentMode::Agent,
                ..Default::default()
            },
            &tools,
            Arc::new(AtomicBool::new(false)),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(result.response.content.trim(), "OK");
        let calls = tools.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].function.name, "codex_smoke_echo");
        assert!(calls[0].function.arguments.contains("MOCHI_HISTORY_SMOKE"));
        assert_eq!(
            result.transcript[1].content.as_deref(),
            Some("Remember this history marker: MOCHI_HISTORY_SMOKE.")
        );
        assert_eq!(result.transcript[2].role, "assistant");
    }
}

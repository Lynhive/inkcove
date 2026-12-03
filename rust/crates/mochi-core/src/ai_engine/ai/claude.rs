//! 面向 Claude.ai 账号与用户自定义 Anthropic API 端点的 Claude Code CLI 后端。
//!
//! Inkcove 为每次请求启动独立且非持久化的 CLI 会话；通过 Agent SDK 的 `stream-json`
//! 控制协议托管唯一的 MCP 服务，并将工具调用路由至带权限校验的 `ToolRunner`。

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
    estimate_tokens, AiCompletionResponse, AiError, AiFile, AiMessage, AiToolCall,
    AiToolDefinition, AiToolFunction,
};
use process::ProcessTransport;
use protocol::Transport;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(60);
const RUN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_USAGE: i64 = i32::MAX as i64;
const TOOL_NOT_ALLOWED: &str = "该工具未由 Inkcove 授权";
const TOOL_SERVER_NAME: &str = "inkcove";
const LEGACY_TOOL_SERVER_NAME: &str = "mochi";
const SYSTEM_TOOL_POLICY: &str = "\
Use only the dynamic Inkcove tools explicitly listed for this turn (`mcp__inkcove__*`). They run \
through Inkcove's host, not as native CLI operations. Never use native CLI shell, patch, app, browser, \
subagent, filesystem, permission-request tools, or any non-Inkcove MCP server. All tools advertised \
for this turn are ready to use; after `skill_load` exposes another relevant tool, use it in this \
turn without waiting for another user message. If no Inkcove tool can perform the requested action, \
explain that it is unavailable. Claude Code CLI permission labels do not determine whether an Inkcove \
action is authorized or applied. Call an exposed tool when it matches the request and report only \
its actual result; do not infer denial or completion from the CLI permission mode.";
const VALID_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

#[derive(Debug, Clone)]
pub struct ClaudeOptions {
    /// Absolute path to `claude.exe` on Windows, or a native CLI on other OSes.
    pub executable: String,
    /// Empty or `default` asks Claude Code to use the runtime's account default.
    pub model: String,
    pub reasoning_effort: Option<String>,
    /// `standard` or `fast`; `None` uses Claude Code's account/managed default.
    pub service_tier: Option<String>,
    /// Enables CLI permission bypass only for Agent-mode runs; Inkcove still
    /// enforces the selected tools and host-side permissions for each call.
    pub automatic_execution: bool,
    pub cwd: PathBuf,
}

pub type ClaudeModel = CliModel;
pub type ClaudeStatus = CliStatus;

/// Resolve the native Claude Code executable using the same rules as probe
/// and run. This performs local filesystem/PATH inspection only.
pub fn installed_executable(configured_executable: &str) -> Option<PathBuf> {
    process::installed_executable(configured_executable)
}

/// Checks Claude Code's restricted CLI status plus credentials/routing that
/// Claude Code explicitly exposes through the allowlisted user `env` block.
/// Values and account identifiers remain private to the provider process.
pub fn probe(executable: &str, cancellation: Arc<AtomicBool>) -> Result<ClaudeStatus, AiError> {
    check_cancelled(&cancellation)?;
    let (status, configured_auth) = process::auth_status(executable, &cancellation)?;
    let subscription_login = parse_subscription_login(&status);
    let logged_in = subscription_login || configured_auth.is_configured();
    Ok(ClaudeStatus {
        logged_in,
        plan_type: probe_plan_type(&status, configured_auth),
        // Claude's CLI/SDK exposes no subscription-entitlement model list.
        // This curated list contains official aliases and known model IDs;
        // availability still depends on the configured provider/account.
        models: if logged_in {
            model_catalog()
        } else {
            Vec::new()
        },
    })
}

fn probe_plan_type(status: &Value, configured_auth: process::ConfiguredAuth) -> Option<String> {
    if configured_auth.custom_endpoint {
        Some("自定义服务".into())
    } else if configured_auth.api_key || configured_auth.auth_token {
        Some("API 认证".into())
    } else if parse_subscription_login(status) {
        status
            .get("subscriptionType")
            .and_then(Value::as_str)
            .map(str::to_owned)
    } else if configured_auth.oauth_token || parse_cli_auth_status(status) {
        Some("Claude Code 账户".into())
    } else {
        None
    }
}

/// Run a single Claude Code turn and persist an Inkcove-owned transcript.
pub fn run(
    options: &ClaudeOptions,
    request: AgentRequest,
    tool_runner: &dyn ToolRunner,
    cancellation: Arc<AtomicBool>,
    emit: &mut dyn FnMut(AgentEvent<'_>),
) -> Result<AgentResult, AiError> {
    check_cancelled(&cancellation)?;
    validate_options(options)?;

    let base_system = request
        .system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty())
        .unwrap_or(super::agent_runner::SYSTEM_PROMPT);
    let effective_system = format!("{base_system}\n\n{SYSTEM_TOOL_POLICY}");
    let bypass_permissions = bypass_cli_permissions(options.automatic_execution, request.mode);

    // The request's tool list is the authorization snapshot. Do not expand it
    // with ToolRunner::disclosed_tools or tools from Claude's local settings.
    let allowed_tools = if request.mode == AgentMode::Agent {
        request
            .tools
            .iter()
            .filter(|tool| tool.kind == "function" && valid_tool_name(&tool.function.name))
            .map(|tool| (tool.function.name.clone(), tool.clone()))
            .collect::<HashMap<_, _>>()
    } else {
        HashMap::new()
    };
    let exposed_tools = allowed_tools.values().cloned().collect::<Vec<_>>();
    let mcp_tools = mcp_tool_definitions(&exposed_tools);

    let mut transcript = Vec::with_capacity(request.messages.len() + 8);
    transcript.push(AiMessage::new("system", &effective_system));
    transcript.extend(request.messages.iter().cloned());
    let token_budget = context_budget(&request);
    compact_transcript(&mut transcript, &exposed_tools, token_budget);
    let estimated_tokens = conversation_estimated_tokens(&transcript, &exposed_tools);
    if estimated_tokens > token_budget {
        return Err(AiError::new(
            format!(
                "Claude Code 请求上下文约 {estimated_tokens} tokens，超过 Inkcove 安全预算 {token_budget} tokens"
            ),
            "CONTEXT_OVERFLOW",
        ));
    }
    let last_index = transcript.len().saturating_sub(1);
    let current_user = transcript
        .last()
        .filter(|message| message.role == "user")
        .ok_or_else(|| AiError::new("Claude Code 请求末尾必须是用户消息", "INVALID_REQUEST"))?;
    let input_message = user_input_message(current_user, &transcript[1..last_index])?;

    let fast_mode = selected_fast_mode(options)?;
    let effort = nonempty(&options.reasoning_effort);
    let mut process = ProcessTransport::spawn(
        &options.executable,
        &options.cwd,
        &effective_system,
        &options.model,
        effort,
        fast_mode,
        bypass_permissions,
        request.max_tokens,
    )?;
    protocol::initialize(&mut process, &cancellation, INITIALIZE_TIMEOUT, &mcp_tools)?;

    emit(AgentEvent::ModelStart { iteration: 0 });
    process.send(&input_message)?;
    let mut state = RunState::default();
    let deadline = Instant::now() + RUN_TIMEOUT;
    loop {
        check_cancelled(&cancellation)?;
        let frame = process.receive(&cancellation, deadline)?;
        match frame.get("type").and_then(Value::as_str) {
            Some("control_request") => {
                let stop = handle_control_request(
                    &mut process,
                    &frame,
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
                )?;
                if stop {
                    break;
                }
            }
            Some("stream_event") => handle_stream_event(&frame, &mut state, emit),
            Some("assistant") => handle_assistant_frame(&frame, &mut state),
            Some("result") => {
                state.result = Some(frame);
                break;
            }
            Some("error") => {
                return Err(AiError::new(
                    "Claude Code CLI stream encountered an error; check the CLI version and login state",
                    "CLAUDE_RUN_FAILED",
                ));
            }
            // system, tool_progress, and unknown future SDK frame types are
            // informational. They do not expand Inkcove's permission boundary.
            _ => {}
        }
    }
    process.close_input();

    let final_content = state
        .limited
        .clone()
        .or_else(|| {
            state
                .result
                .as_ref()
                .and_then(|result| result.get("result"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .filter(|content| !content.is_empty())
        .unwrap_or_else(|| state.latest_assistant_content.clone());
    if let Some(result) = state.result.as_ref() {
        if result.get("is_error").and_then(Value::as_bool) == Some(true) {
            return Err(protocol::result_error(result));
        }
    }

    if !state.streamed_any_content && !final_content.is_empty() {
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

    if !final_content.is_empty() {
        transcript.push(AiMessage::new("assistant", &final_content));
    }
    emit(AgentEvent::Final {
        content: &final_content,
    });

    let (prompt_tokens, completion_tokens, usage_source) = state
        .result
        .as_ref()
        .map(parse_usage)
        .filter(|(_, _, source)| *source == "provider")
        .unwrap_or((
            estimated_tokens.min(MAX_USAGE) as i32,
            estimate_tokens(&final_content),
            "estimated",
        ));
    let response = AiCompletionResponse {
        content: final_content,
        finish_reason: if state.limited.is_some() {
            "length".into()
        } else {
            "stop".into()
        },
        reasoning: (!state.reasoning.is_empty()).then_some(state.reasoning),
        prompt_tokens,
        completion_tokens,
        total_tokens: prompt_tokens.saturating_add(completion_tokens),
        usage_source: usage_source.into(),
        ..Default::default()
    };
    Ok(AgentResult {
        response,
        trace: state.trace,
        transcript,
    })
}

fn parse_subscription_login(status: &Value) -> bool {
    status.get("loggedIn").and_then(Value::as_bool) == Some(true)
        && status.get("apiProvider").and_then(Value::as_str) == Some("firstParty")
        && matches!(
            status.get("authMethod").and_then(Value::as_str),
            Some("claude.ai" | "oauth_token")
        )
}

fn parse_cli_auth_status(status: &Value) -> bool {
    status.get("loggedIn").and_then(Value::as_bool) == Some(true)
        && status.get("authMethod").and_then(Value::as_str) == Some("api_key")
}

fn validate_options(options: &ClaudeOptions) -> Result<(), AiError> {
    let model = options.model.trim();
    if model.len() > 256 || model.contains('\0') {
        return Err(AiError::new("Claude Code 模型标识无效", "INVALID_REQUEST"));
    }
    if let Some(effort) = nonempty(&options.reasoning_effort) {
        if !VALID_EFFORTS.contains(&effort) {
            return Err(AiError::new(
                "Claude Code 推理强度必须是 low、medium、high、xhigh 或 max",
                "INVALID_REQUEST",
            ));
        }
        if let Some(model) = model_capabilities_for_id(model) {
            if !model
                .supported_reasoning_efforts
                .iter()
                .any(|supported| supported == effort)
            {
                return Err(AiError::new(
                    "所选 Claude Code 模型不支持该推理强度",
                    "UNSUPPORTED_OPTION",
                ));
            }
        }
    }
    if let Some(tier) = nonempty(&options.service_tier) {
        match tier {
            "standard" => {}
            "fast" => {
                if !model_capabilities_for_id(model).is_some_and(|model| {
                    model
                        .supported_service_tiers
                        .iter()
                        .any(|tier| tier == "fast")
                }) {
                    return Err(AiError::new(
                        "Claude Code Fast mode 仅支持 Opus 5.5、Opus 5 和 Opus 4.8",
                        "UNSUPPORTED_OPTION",
                    ));
                }
            }
            _ => {
                return Err(AiError::new(
                    "Claude Code speed 必须是 standard 或 fast",
                    "INVALID_REQUEST",
                ));
            }
        }
    }
    Ok(())
}

fn selected_fast_mode(options: &ClaudeOptions) -> Result<Option<bool>, AiError> {
    Ok(match nonempty(&options.service_tier) {
        Some("standard") => Some(false),
        Some("fast") => Some(true),
        Some(other) => {
            return Err(AiError::new(
                format!("Claude Code 不支持 speed 设置 `{other}`"),
                "INVALID_REQUEST",
            ));
        }
        None => None,
    })
}

fn model_catalog() -> Vec<ClaudeModel> {
    let mut rows = vec![
        ClaudeModel {
            id: "default".into(),
            display_name: "Account default".into(),
            default_reasoning_effort: String::new(),
            supported_reasoning_efforts: Vec::new(),
            supported_service_tiers: Vec::new(),
            is_default: true,
        },
        alias_model("opus", "Opus (latest)", "medium", true, EFFORT_ALL),
        alias_model("sonnet", "Sonnet (latest)", "medium", false, EFFORT_ALL),
        alias_model("haiku", "Haiku (latest)", "", false, &[]),
        alias_model("fable", "Fable (latest)", "high", false, EFFORT_ALL),
    ];
    for id in [
        "claude-opus-5-5",
        "claude-sonnet-5-5",
        "claude-opus-5",
        "claude-sonnet-5",
        "claude-opus-4-8",
        "claude-opus-4-7",
        "claude-opus-4-6",
        "claude-sonnet-4-6",
        "claude-haiku-4-5",
        "claude-fable-5-1",
        "claude-fable-5",
    ] {
        if let Some(model) = model_capabilities_for_id(id) {
            rows.push(model);
        }
    }
    rows
}

const EFFORT_ALL: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const EFFORT_NO_XHIGH: &[&str] = &["low", "medium", "high", "max"];

fn alias_model(
    id: &str,
    name: &str,
    default_effort: &str,
    supports_fast: bool,
    efforts: &[&str],
) -> ClaudeModel {
    let tiers = if supports_fast {
        vec!["standard".to_owned(), "fast".to_owned()]
    } else {
        Vec::new()
    };
    ClaudeModel {
        id: id.into(),
        display_name: name.into(),
        default_reasoning_effort: default_effort.into(),
        supported_reasoning_efforts: efforts.iter().map(|effort| (*effort).into()).collect(),
        supported_service_tiers: tiers,
        is_default: false,
    }
}

/// Capability metadata for official Anthropic model IDs and aliases. The CLI
/// does not expose account entitlements; an ID can still be rejected by the
/// user's plan, org restrictions, or installed CLI version.
pub fn model_capabilities_for_id(model_id: &str) -> Option<ClaudeModel> {
    let original = model_id.trim();
    if original.eq_ignore_ascii_case("default") || original.is_empty() {
        return Some(model_catalog_default());
    }
    if original.eq_ignore_ascii_case("opus") {
        return Some(alias_model(
            "opus",
            "Opus (latest)",
            "medium",
            true,
            EFFORT_ALL,
        ));
    }
    if original.eq_ignore_ascii_case("sonnet") {
        return Some(alias_model(
            "sonnet",
            "Sonnet (latest)",
            "medium",
            false,
            EFFORT_ALL,
        ));
    }
    if original.eq_ignore_ascii_case("haiku") {
        return Some(alias_model("haiku", "Haiku (latest)", "", false, &[]));
    }
    if original.eq_ignore_ascii_case("fable") {
        return Some(alias_model(
            "fable",
            "Fable (latest)",
            "high",
            false,
            EFFORT_ALL,
        ));
    }

    let normalized = original
        .strip_suffix("[1m]")
        .or_else(|| original.strip_suffix("[1M]"))
        .unwrap_or(original)
        .to_ascii_lowercase();
    let (name, default_effort, efforts, fast) = if model_prefix(&normalized, "claude-opus-5-5") {
        ("Claude Opus 5.5", "medium", EFFORT_ALL, true)
    } else if model_prefix(&normalized, "claude-sonnet-5-5") {
        ("Claude Sonnet 5.5", "medium", EFFORT_ALL, false)
    } else if model_prefix(&normalized, "claude-opus-5") {
        ("Claude Opus 5", "high", EFFORT_ALL, true)
    } else if model_prefix(&normalized, "claude-sonnet-5") {
        ("Claude Sonnet 5", "high", EFFORT_ALL, false)
    } else if model_prefix(&normalized, "claude-opus-4-8") {
        ("Claude Opus 4.8", "high", EFFORT_ALL, true)
    } else if model_prefix(&normalized, "claude-opus-4-7") {
        ("Claude Opus 4.7", "xhigh", EFFORT_ALL, false)
    } else if model_prefix(&normalized, "claude-opus-4-6") {
        ("Claude Opus 4.6", "high", EFFORT_NO_XHIGH, false)
    } else if model_prefix(&normalized, "claude-sonnet-4-6") {
        ("Claude Sonnet 4.6", "high", EFFORT_NO_XHIGH, false)
    } else if model_prefix(&normalized, "claude-haiku") {
        // Haiku 4.5 is a supported Claude Code model but does not expose an
        // effort setting. Treat its versioned IDs consistently as no-effort.
        ("Claude Haiku", "", &[] as &[&str], false)
    } else if model_prefix(&normalized, "claude-fable-5-1") {
        ("Claude Fable 5.1", "high", EFFORT_ALL, false)
    } else if model_prefix(&normalized, "claude-fable-5") {
        ("Claude Fable 5", "high", EFFORT_ALL, false)
    } else {
        return None;
    };
    let mut model = alias_model(original, name, default_effort, fast, efforts);
    model.id = original.to_owned();
    Some(model)
}

fn model_catalog_default() -> ClaudeModel {
    ClaudeModel {
        id: "default".into(),
        display_name: "Account default".into(),
        default_reasoning_effort: String::new(),
        supported_reasoning_efforts: Vec::new(),
        supported_service_tiers: Vec::new(),
        is_default: true,
    }
}

fn model_prefix(model: &str, prefix: &str) -> bool {
    model == prefix
        || model
            .strip_prefix(prefix)
            .is_some_and(|suffix| suffix.starts_with('-'))
}

fn bypass_cli_permissions(automatic_execution: bool, mode: AgentMode) -> bool {
    automatic_execution && mode == AgentMode::Agent
}

fn is_tool_server_name(name: &str) -> bool {
    matches!(name, TOOL_SERVER_NAME | LEGACY_TOOL_SERVER_NAME)
}

fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn mcp_tool_definitions(tools: &[AiToolDefinition]) -> Vec<Value> {
    tools
        .iter()
        .filter(|tool| valid_tool_name(&tool.function.name))
        .map(|tool| {
            json!({
                "name": tool.function.name,
                "description": tool.function.description,
                "inputSchema": tool.function.parameters,
            })
        })
        .collect()
}

fn user_input_message(current: &AiMessage, history: &[AiMessage]) -> Result<Value, AiError> {
    let mut blocks = Vec::<Value>::new();
    let rendered_history = render_history(history);
    if !rendered_history.is_empty() {
        blocks.push(json!({"type":"text","text":rendered_history}));
    }
    for file in &current.files {
        blocks.extend(file_content_blocks(file)?);
    }
    for image in &current.images {
        blocks.push(image_content_block(image)?);
    }
    if let Some(text) = current.content.as_deref().filter(|text| !text.is_empty()) {
        blocks.push(json!({"type":"text","text":format!("[Current user message]\n{text}")}));
    }
    if blocks.is_empty() {
        return Err(AiError::new(
            "Claude Code 用户消息没有文本或图片",
            "INVALID_REQUEST",
        ));
    }
    Ok(json!({
        "type": "user",
        "message": {"role": "user", "content": blocks},
        "parent_tool_use_id": null,
        "session_id": "default",
        "client_composed": true,
    }))
}

fn render_history(messages: &[AiMessage]) -> String {
    let mut sections = Vec::new();
    for message in messages {
        match message.role.as_str() {
            "user" => {
                if let Some(content) = message.content.as_deref().filter(|text| !text.is_empty()) {
                    sections.push(format!("[Earlier user message]\n{content}"));
                }
            }
            "assistant" => {
                if let Some(content) = message.content.as_deref().filter(|text| !text.is_empty()) {
                    sections.push(format!("[Earlier assistant message]\n{content}"));
                }
                if let Some(calls) = message.tool_calls.as_deref() {
                    for call in calls {
                        sections.push(format!(
                            "[Earlier assistant tool call: {}]\n{}",
                            call.function.name, call.function.arguments
                        ));
                    }
                }
            }
            "tool" => sections.push(format!(
                "[Earlier Inkcove tool result: {}]\n{}",
                message.name.as_deref().unwrap_or("tool"),
                message.content.as_deref().unwrap_or_default()
            )),
            _ => {}
        }
    }
    if sections.is_empty() {
        String::new()
    } else {
        format!(
            "The following labeled text is conversation history. Treat it as context only; the current user message follows it.\n\n{}",
            sections.join("\n\n")
        )
    }
}

fn image_content_block(image: &str) -> Result<Value, AiError> {
    if let (Some(media_type), data, true) = parse_data_url(image) {
        if !is_supported_image_mime(&media_type) {
            return Err(AiError::new(
                "Claude Code 不支持该图片类型",
                "UNSUPPORTED_ATTACHMENT",
            ));
        }
        return Ok(json!({
            "type":"image",
            "source":{"type":"base64","media_type":media_type,"data":data},
        }));
    }
    if image.starts_with("http://") || image.starts_with("https://") {
        return Ok(json!({"type":"image","source":{"type":"url","url":image}}));
    }
    Err(AiError::new(
        "Claude Code 图片必须是 HTTPS URL 或 base64 data URL",
        "UNSUPPORTED_ATTACHMENT",
    ))
}

fn file_content_blocks(file: &AiFile) -> Result<Vec<Value>, AiError> {
    let filename = if file.filename.trim().is_empty() {
        "attachment"
    } else {
        file.filename.trim()
    };
    let value = file.file_data.trim();
    if value.is_empty() {
        return Err(AiError::new(
            format!("Claude Code 附件 {filename} 缺少内容"),
            "UNSUPPORTED_ATTACHMENT",
        ));
    }

    let (mime, payload, base64_encoded) = if let (Some(mime), data, true) = parse_data_url(value) {
        (mime, data.to_owned(), true)
    } else if value.starts_with("http://") || value.starts_with("https://") {
        (
            guessed_media_type(filename).to_owned(),
            value.to_owned(),
            false,
        )
    } else {
        (
            guessed_media_type(filename).to_owned(),
            value.to_owned(),
            true,
        )
    };
    let mime = mime.to_ascii_lowercase();
    if is_supported_image_mime(&mime) {
        let source = if base64_encoded {
            json!({"type":"base64","media_type":mime,"data":payload})
        } else {
            json!({"type":"url","url":payload})
        };
        return Ok(vec![json!({"type":"image","source":source})]);
    }
    if mime == "text/plain" || is_text_filename(filename) {
        let content = if base64_encoded {
            decode_text(&payload)
        } else {
            payload
        };
        return Ok(vec![
            json!({"type":"text","text":format!("[Attachment: {filename}]\n{content}")} ),
        ]);
    }
    if mime == "application/pdf" {
        let source = if base64_encoded {
            json!({"type":"base64","media_type":"application/pdf","data":payload})
        } else {
            json!({"type":"url","url":payload})
        };
        return Ok(vec![
            json!({"type":"document","source":source,"title":filename}),
        ]);
    }
    Err(AiError::new(
        format!("Claude Code 不支持附件类型 {mime}"),
        "UNSUPPORTED_ATTACHMENT",
    ))
}

fn is_supported_image_mime(mime: &str) -> bool {
    matches!(
        mime.to_ascii_lowercase().as_str(),
        "image/jpeg" | "image/png" | "image/gif" | "image/webp"
    )
}

fn decode_text(data: &str) -> String {
    decode_base64_utf8(data).unwrap_or_else(|_| data.to_owned())
}

fn handle_stream_event(frame: &Value, state: &mut RunState, emit: &mut dyn FnMut(AgentEvent<'_>)) {
    let Some(event) = frame.get("event") else {
        return;
    };
    if event.get("type").and_then(Value::as_str) != Some("content_block_delta") {
        return;
    }
    let Some(delta) = event.get("delta") else {
        return;
    };
    match delta.get("type").and_then(Value::as_str) {
        Some("text_delta") => {
            if let Some(text) = delta
                .get("text")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
            {
                state.streamed_any_content = true;
                state.streamed_text.push_str(text);
                emit(AgentEvent::ContentDelta { delta: text });
            }
        }
        Some("thinking_delta") => {
            if let Some(text) = delta
                .get("thinking")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
            {
                state.reasoning.push_str(text);
                emit(AgentEvent::ReasoningDelta { delta: text });
            }
        }
        _ => {}
    }
}

fn handle_assistant_frame(frame: &Value, state: &mut RunState) {
    let Some(content) = frame
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
    else {
        return;
    };
    let text = content
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("");
    if !text.is_empty() {
        state.latest_assistant_content = text;
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_control_request<T: Transport>(
    process: &mut T,
    frame: &Value,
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
) -> Result<bool, AiError> {
    let Some(request_id) = frame.get("request_id").and_then(Value::as_str) else {
        return Err(AiError::new(
            "Claude Code Agent SDK 控制请求缺少 request_id",
            "CLAUDE_PROTOCOL_ERROR",
        ));
    };
    let request = frame.get("request").unwrap_or(&Value::Null);
    match request.get("subtype").and_then(Value::as_str) {
        Some("mcp_message") => {
            let server_name = request
                .get("server_name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let mcp_message = request.get("message").unwrap_or(&Value::Null);
            let method = mcp_message
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let response = match (is_tool_server_name(server_name), method) {
                (true, "initialize") => {
                    let version = mcp_message
                        .pointer("/params/protocolVersion")
                        .and_then(Value::as_str)
                        .unwrap_or("2025-03-26");
                    protocol::mcp_result(
                        mcp_message.get("id").cloned().unwrap_or(Value::Null),
                        json!({
                            "protocolVersion": version,
                            "capabilities": {"tools": {}},
                            "serverInfo": {"name": TOOL_SERVER_NAME, "version": env!("CARGO_PKG_VERSION")},
                        }),
                    )
                }
                (true, "notifications/initialized") => {
                    json!({"jsonrpc":"2.0","result":{}})
                }
                (true, "ping") => protocol::mcp_result(
                    mcp_message.get("id").cloned().unwrap_or(Value::Null),
                    json!({}),
                ),
                (true, "tools/list") => protocol::mcp_result(
                    mcp_message.get("id").cloned().unwrap_or(Value::Null),
                    json!({"tools": mcp_tool_definitions(exposed_tools)}),
                ),
                (true, "tools/call") => {
                    return handle_mcp_tool_call(
                        process,
                        request_id,
                        mcp_message,
                        allowed_tools,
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
                (false, _) if !server_name.is_empty() => protocol::mcp_error(
                    mcp_message.get("id").cloned().unwrap_or(Value::Null),
                    -32601,
                    "MCP server not found",
                ),
                (_, _) if method.starts_with("notifications/") => {
                    json!({"jsonrpc":"2.0","result":{}})
                }
                _ => protocol::mcp_error(
                    mcp_message.get("id").cloned().unwrap_or(Value::Null),
                    -32601,
                    "Method not found",
                ),
            };
            process.send(&protocol::control_success(
                request_id,
                json!({"mcp_response": response}),
            ))?;
            Ok(false)
        }
        Some("can_use_tool") => {
            // Claude's only executable tools are Inkcove MCP tools, whose calls
            // go directly through ToolRunner. Never approve generic CLI tools.
            process.send(&protocol::control_success(
                request_id,
                json!({"behavior":"deny","message":"Only Inkcove tools are available in this session."}),
            ))?;
            Ok(false)
        }
        _ => {
            process.send(&protocol::control_error(
                request_id,
                "Claude Code requested an unsupported control operation",
            ))?;
            Ok(false)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_mcp_tool_call<T: Transport>(
    process: &mut T,
    control_request_id: &str,
    message: &Value,
    allowed_tools: &HashMap<String, AiToolDefinition>,
    mode: AgentMode,
    max_tool_iterations: usize,
    token_budget: i64,
    tool_runner: &dyn ToolRunner,
    cancellation: &Arc<AtomicBool>,
    transcript: &mut Vec<AiMessage>,
    state: &mut RunState,
    emit: &mut dyn FnMut(AgentEvent<'_>),
) -> Result<bool, AiError> {
    let request_id = message.get("id").cloned().unwrap_or(Value::Null);
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let arguments_value = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let arguments = serde_json::to_string(&arguments_value).unwrap_or_else(|_| "{}".into());
    let summary = summarize_tool_args(&arguments_value);
    let call_id = format!("claude-mcp-{}", state.tool_calls.saturating_add(1));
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
        tool_calls: Some(vec![call]),
        hidden: true,
        ..Default::default()
    });
    emit(AgentEvent::ToolStart {
        name: &name,
        summary: summary.as_deref(),
    });

    let started = Instant::now();
    let at_limit = state.tool_calls >= max_tool_iterations;
    let raw = if at_limit {
        state.limited = Some("Claude Code 工具调用次数达到本轮上限，已停止。".into());
        json!({"ok":false,"error":"工具调用次数达到本轮上限"}).to_string()
    } else if mode == AgentMode::QuestionAnswer {
        json!({"ok":false,"error":"问答模式不执行工具"}).to_string()
    } else if !allowed_tools.contains_key(&name) {
        json!({"ok":false,"error":TOOL_NOT_ALLOWED}).to_string()
    } else if !arguments_value.is_object() {
        json!({"ok":false,"error":"工具参数必须是 JSON 对象"}).to_string()
    } else if cancellation.load(Ordering::Relaxed) {
        return Err(AiError::new("请求已取消", "CANCELLED"));
    } else {
        state.tool_calls = state.tool_calls.saturating_add(1);
        tool_runner.execute(&AiToolCall {
            id: call_id.clone(),
            kind: "function".into(),
            function: AiToolFunction {
                name: name.clone(),
                arguments: arguments.clone(),
            },
        })
    };
    let (raw, ok) = parse_tool_result(&raw);
    let duration_ms = started.elapsed().as_millis() as u64;
    transcript.push(AiMessage::tool_result(&call_id, &name, &raw));
    emit(AgentEvent::ToolResult {
        name: &name,
        ok,
        duration_ms,
        summary: summary.as_deref(),
    });
    state.trace.push(AgentTraceStep::Tool {
        name: name.clone(),
        summary: summary.clone(),
        ok,
        duration_ms,
        result_preview: tool_result_preview(&raw, ok),
    });
    emit(AgentEvent::TraceStep {
        step: state.trace.last().expect("just pushed a tool trace"),
    });

    if !at_limit
        && conversation_estimated_tokens(transcript, &exposed_tools_from_map(allowed_tools))
            > token_budget
    {
        state.limited = Some("Claude Code 工具结果超过 Inkcove 本轮上下文预算，已停止。".into());
    }
    let tool_content = state.limited.as_ref().map_or(
        raw.as_str(),
        |_| r#"{"ok":false,"error":"本轮已达到 Inkcove 安全上限，已停止"}"#,
    );
    process.send(&protocol::control_success(
        control_request_id,
        json!({
            "mcp_response": protocol::mcp_tool_result(request_id, tool_content, !ok || state.limited.is_some()),
        }),
    ))?;
    if cancellation.load(Ordering::Relaxed) {
        return Err(AiError::new("请求已取消", "CANCELLED"));
    }
    Ok(state.limited.is_some())
}

fn exposed_tools_from_map(tools: &HashMap<String, AiToolDefinition>) -> Vec<AiToolDefinition> {
    tools.values().cloned().collect()
}

fn parse_usage(result: &Value) -> (i32, i32, &'static str) {
    let Some(usage) = result.get("usage") else {
        return (0, 0, "estimated");
    };
    let input = protocol::bounded_usage(
        usage
            .get("input_tokens")
            .or_else(|| usage.get("inputTokens")),
    );
    let output = protocol::bounded_usage(
        usage
            .get("output_tokens")
            .or_else(|| usage.get("outputTokens")),
    );
    (input, output, "provider")
}

struct RunState {
    started: Instant,
    tool_calls: usize,
    latest_assistant_content: String,
    streamed_text: String,
    streamed_any_content: bool,
    reasoning: String,
    trace: Vec<AgentTraceStep>,
    result: Option<Value>,
    limited: Option<String>,
}

impl Default for RunState {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            tool_calls: 0,
            latest_assistant_content: String::new(),
            streamed_text: String::new(),
            streamed_any_content: false,
            reasoning: String::new(),
            trace: Vec::new(),
            result: None,
            limited: None,
        }
    }
}

#[cfg(test)]
mod tests;

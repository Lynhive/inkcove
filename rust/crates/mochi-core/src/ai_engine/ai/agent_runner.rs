//! 请求前检查上下文预算：先压缩旧工具结果，仍超限则停止。
//! agent_plan 照常派发；实时更新走 ToolHost，执行轨迹保存结果快照。

use std::time::Instant;

use serde_json::{json, Map, Value};

use super::models::{
    estimate_tokens, AiCompletionRequest, AiCompletionResponse, AiError, AiMessage, AiStreamChunk,
    AiToolCall, AiToolDefinition,
};
use super::service::AiService;

/// 内置系统提示词保存在 assets/agent-system-prompt.txt，
/// 共享原文保留 LaTeX 示例中 `\frac` 与 `\\frac` 的转义差异。
pub const SYSTEM_PROMPT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/agent-system-prompt.txt"
));

/// 上游默认的上下文窗口。取值来自 `ai-agent.ts` 的 `DEFAULT_CONTEXT_WINDOW_TOKENS`。
pub const DEFAULT_CONTEXT_WINDOW_TOKENS: i64 = 1_048_565;

/// 默认最大工具轮次。
pub const DEFAULT_MAX_TOOL_ITERATIONS: usize = 120;

/// 没给 `max_tokens` 时，预算计算里假定的输出预留量。
const ASSUMED_MAX_TOKENS: i64 = 2_000;

/// 预算下限：再怎么小的上下文窗口也不能把预算压到没法干活。
const MIN_CONTEXT_BUDGET: i64 = 32_000;

/// 短于这个长度的工具结果不值得压缩（UTF-16 长度，对齐 TS 的 `.length`）。
const COMPACT_THRESHOLD: usize = 1024;

/// 压缩时保留的「引用型」字段：模型靠它们指回完整数据，而不必把数据本身留在上下文里。
const COMPACT_KEEP_KEYS: &[&str] = &[
    "scanId",
    "draftId",
    "previewId",
    "revision",
    "path",
    "mode",
    "candidateCount",
    "itemCount",
    "returned",
    "total",
    "hasMore",
    "nextOffset",
    "summary",
    "message",
];

/// 做一句话参数摘要时优先看的字段，顺序即优先级。
const SUMMARY_KEYS: &[&str] = &[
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
    "oid",
];

const AGENT_PLAN_TOOL: &str = "agent_plan";
const SCHEDULE_RECEIPT_SAMPLE: usize = 8;

/// 执行工具的能力。`tools::ToolRegistry` 实现了它；测试用假实现。
///
/// 返回值是要原样回给模型的 JSON 字符串（`{"ok":true,"data":…}` 形状）。
pub trait ToolRunner {
    fn execute(&self, call: &AiToolCall) -> String;
    fn disclosed_tools(&self) -> Option<Vec<AiToolDefinition>> {
        None
    }
}

impl ToolRunner for super::tools::ToolRegistry {
    fn execute(&self, call: &AiToolCall) -> String {
        super::tools::ToolRegistry::execute(self, call)
    }
    fn disclosed_tools(&self) -> Option<Vec<AiToolDefinition>> {
        super::tools::ToolRegistry::disclosed_tools(self)
    }
}

/// 调用模型的能力。`AiService` 实现了它。
///
/// 抽象为 trait 以便在离线测试中验证工具往返、计划去重、上下文压缩与回合上限等核心逻辑，
/// 避免依赖真实模型服务；与 `SseAccumulator` 相同，均是将纯逻辑与 I/O 解耦。
pub trait ModelClient {
    /// Agent backends such as Codex own their turn loop and call Inkcove tools
    /// through this same permission-aware runner.
    fn run_agent(
        &self,
        _tools: &dyn ToolRunner,
        _request: &AgentRequest,
        _on_event: &mut dyn FnMut(AgentEvent<'_>),
    ) -> Option<Result<AgentResult, AiError>> {
        None
    }

    fn is_cancelled(&self) -> bool {
        false
    }
    fn supports_vision(&self) -> bool {
        true
    }
    fn complete(
        &self,
        request: &AiCompletionRequest,
        on_chunk: &mut dyn FnMut(AiStreamChunk),
    ) -> Result<AiCompletionResponse, AiError>;
}

impl ModelClient for AiService {
    fn run_agent(
        &self,
        tools: &dyn ToolRunner,
        request: &AgentRequest,
        on_event: &mut dyn FnMut(AgentEvent<'_>),
    ) -> Option<Result<AgentResult, AiError>> {
        self.run_cli_agent(tools, request, on_event)
    }

    fn is_cancelled(&self) -> bool {
        AiService::is_cancelled(self)
    }
    fn supports_vision(&self) -> bool {
        self.provider().supports_vision()
    }
    fn complete(
        &self,
        request: &AiCompletionRequest,
        on_chunk: &mut dyn FnMut(AiStreamChunk),
    ) -> Result<AiCompletionResponse, AiError> {
        AiService::complete(self, request, Some(on_chunk))
    }
}

/// 一步执行轨迹。会话保存后供用户回看「它当时都干了什么」。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AgentTraceStep {
    /// Provider 明确返回的推理链（reasoning/reasoning_content）。中间轮的
    /// 普通 content 不是思维链，不能被标成 Thinking。
    Thinking {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
    },
    Tool {
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
        ok: bool,
        duration_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        result_preview: Option<String>,
    },
    /// 计划快照。执行轨迹中仅保留最新一份，避免多次调整计划产生重复清单而掩盖实际工具步骤。
    Plan {
        steps: Vec<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
}

/// 运行过程中的事件。UI 据此实时渲染。
#[derive(Debug)]
pub enum AgentEvent<'a> {
    ModelStart {
        iteration: usize,
    },
    ReasoningDelta {
        delta: &'a str,
    },
    ContentDelta {
        delta: &'a str,
    },
    ToolStart {
        name: &'a str,
        summary: Option<&'a str>,
    },
    ToolResult {
        name: &'a str,
        ok: bool,
        duration_ms: u64,
        summary: Option<&'a str>,
    },
    TraceStep {
        step: &'a AgentTraceStep,
    },
    Final {
        content: &'a str,
    },
    /// 软失败（超预算、轮次用尽）。硬失败走 `Err(AiError)`，不经过这里。
    Error {
        error: &'a str,
    },
}

#[derive(Clone)]
pub struct AgentRequest {
    pub messages: Vec<AiMessage>,
    /// 覆盖内置系统提示词。空白视为未提供。
    pub system_prompt: Option<String>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<i32>,
    pub max_tool_iterations: usize,
    pub tools: Vec<AiToolDefinition>,
    pub context_window_tokens: i64,
    /// 工具操作的显式权限模式。问答模式在 core runner 中不公开或执行工具，
    /// 即使服务方意外返回工具调用也会拒绝执行。
    pub mode: AgentMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentMode {
    QuestionAnswer,
    #[default]
    Agent,
}

impl Default for AgentRequest {
    fn default() -> Self {
        Self {
            messages: Vec::new(),
            system_prompt: None,
            temperature: None,
            max_tokens: None,
            max_tool_iterations: DEFAULT_MAX_TOOL_ITERATIONS,
            tools: Vec::new(),
            context_window_tokens: DEFAULT_CONTEXT_WINDOW_TOKENS,
            mode: AgentMode::Agent,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentResult {
    pub response: AiCompletionResponse,
    pub trace: Vec<AgentTraceStep>,
    /// 循环结束时的完整对话（含系统提示词、助手的工具调用、工具回执）。
    /// 调用方据此持久化会话（含工具往返），以便续聊时模型读取历史操作上下文。
    pub transcript: Vec<AiMessage>,
}

/// UTF-16 长度（JS 的 `String.length`）。
fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// 截断到 `max` 个字符并加省略号。
///
/// TS 端按 UTF-16 码元切分，此处按 Rust `char` 切分；差异仅影响星文平面字符（emoji），
/// 且这些字符串仅用于界面展示摘要，不落盘也不参与任何契约。按 `char` 切分可自然避免
/// 拆断 UTF-16 代理对，无需额外边界处理。
fn truncate_text(text: &str, max: usize) -> String {
    crate::text_util::truncate_with_ellipsis(text, max, "…")
}

/// 单条消息的 Token 数估算。
///
/// `+8` 与 `tool_calls` 始终序列化为数组（即使没有调用也会得到 `"[]"`，估作 1 个 Token）
/// 沿用旧版计数规则，使同一段对话在相同位置达到预算上限。
fn message_tokens(message: &AiMessage) -> i64 {
    let content = estimate_tokens(message.content.as_deref().unwrap_or("")) as i64;
    let calls = message.tool_calls.clone().unwrap_or_default();
    let calls_json = serde_json::to_string(&calls).unwrap_or_else(|_| "[]".into());
    content + estimate_tokens(&calls_json) as i64 + 8
}

fn transcript_tokens(messages: &[AiMessage], tools: &[AiToolDefinition]) -> i64 {
    let tools_json = serde_json::to_string(tools).unwrap_or_else(|_| "[]".into());
    messages.iter().map(message_tokens).sum::<i64>() + estimate_tokens(&tools_json) as i64
}

/// 把一条臃肿的工具结果压成引用摘要。
///
/// 保留 `ok`、工具名、若干引用型字段（`scanId`/`path`/计数…），
/// 并把每个数组换成 `<键>Count`。模型据此知道「那份数据还在，要用就再查一次」。
fn compact_tool_result(message: &AiMessage) -> String {
    let content = message.content.as_deref().unwrap_or("");
    let tool = message.name.clone().unwrap_or_default();

    let Ok(parsed) = serde_json::from_str::<Value>(content) else {
        // 不是 JSON 就只能报个长度。对齐 TS 的 catch 分支。
        return json!({
            "compacted": true,
            "tool": tool,
            "originalCharacters": utf16_len(content),
        })
        .to_string();
    };

    // `data` 是对象/数组时下钻，否则就地用整个结果（对齐 TS 的 `typeof === 'object'`，
    // 注意那边 `null` 因为前置的真值判断而落到 else 分支）。
    let data = match parsed.get("data") {
        Some(v) if v.is_object() || v.is_array() => v,
        _ => &parsed,
    };

    let mut summary = Map::new();
    summary.insert("compacted".into(), json!(true));
    if let Some(ok) = parsed.get("ok") {
        summary.insert("ok".into(), ok.clone());
    }
    summary.insert("tool".into(), json!(tool));

    if let Some(object) = data.as_object() {
        if let Some(proposal) = object.get(crate::agenda::proposal::MESSAGE_KEY) {
            summary.insert(
                crate::agenda::proposal::MESSAGE_KEY.into(),
                json!({
                    "id": proposal["id"],
                    "status": proposal["status"],
                    "operationCount": proposal["operationCount"],
                }),
            );
        }
        for key in COMPACT_KEEP_KEYS {
            if let Some(value) = object.get(*key) {
                summary.insert((*key).to_string(), value.clone());
            }
        }
        for (key, value) in object {
            if let Some(items) = value.as_array() {
                summary.insert(format!("{key}Count"), json!(items.len()));
            }
        }
    }

    Value::Object(summary).to_string()
}

/// 超出预算时就地压缩旧的工具结果，并返回压缩后的 Token 数估值。
///
/// 最新一条工具结果保留不压缩，供模型直接依据当前返回内容继续推理。
/// 压缩后仍超出预算时返回实际估值，由调用方中止。
pub(super) fn compact_transcript(
    messages: &mut [AiMessage],
    tools: &[AiToolDefinition],
    budget: i64,
) -> i64 {
    let mut tokens = transcript_tokens(messages, tools);
    if tokens <= budget {
        return tokens;
    }

    let mut tool_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role == "tool")
        .map(|(i, _)| i)
        .collect();
    tool_indices.pop(); // 留下最新的那条

    for index in tool_indices {
        if utf16_len(messages[index].content.as_deref().unwrap_or("")) < COMPACT_THRESHOLD {
            continue;
        }
        messages[index].content = Some(compact_tool_result(&messages[index]));
        tokens = transcript_tokens(messages, tools);
        if tokens <= budget {
            return tokens;
        }
    }
    tokens
}

/// 审批详情仍完整留在会话中。模型下一轮使用回执中的状态、计数和引用，
/// 大批量审批的前后快照由 UI 使用。
fn model_transcript(transcript: &[AiMessage]) -> Vec<AiMessage> {
    transcript
        .iter()
        .cloned()
        .map(|mut message| {
            let name = message.name.as_deref().unwrap_or_default();
            if message.role != "tool"
                || !matches!(
                    name,
                    "document_range_propose_edit" | "agenda_batch" | "agenda_plan_day"
                )
            {
                return message;
            }
            let Some(mut result) = message
                .content
                .as_deref()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
            else {
                return message;
            };
            if name != "document_range_propose_edit" {
                let large = message.content.as_deref().map_or(0, utf16_len) > COMPACT_THRESHOLD;
                if large && summarize_schedule_receipt(&mut result) {
                    message.content = Some(result.to_string());
                }
                return message;
            }
            let Some(edit) = result
                .get_mut("data")
                .and_then(|data| data.get_mut("pendingEdit"))
                .and_then(Value::as_object_mut)
            else {
                return message;
            };
            let text_size = ["oldText", "newText"]
                .iter()
                .filter_map(|key| edit.get(*key).and_then(Value::as_str))
                .map(utf16_len)
                .sum::<usize>();
            if text_size > COMPACT_THRESHOLD {
                edit.remove("oldText");
                edit.remove("newText");
                edit.insert("previewOmitted".into(), json!(true));
                message.content = Some(result.to_string());
            }
            message
        })
        .collect()
}

fn summarize_schedule_receipt(result: &mut Value) -> bool {
    let data = &mut result["data"];
    let Some(proposal) = data
        .get_mut(crate::agenda::proposal::MESSAGE_KEY)
        .and_then(Value::as_object_mut)
    else {
        return false;
    };
    let Some(operations) = proposal.get_mut("operations").and_then(Value::as_array_mut) else {
        return false;
    };
    let operation_count = operations.len();
    operations.truncate(SCHEDULE_RECEIPT_SAMPLE);
    for operation in operations.iter_mut().filter_map(Value::as_object_mut) {
        operation.remove("before");
        operation.remove("after");
    }
    proposal.insert("operationCount".into(), json!(operation_count));
    if let Some(changes) = data.get_mut("changes").and_then(Value::as_array_mut) {
        changes.truncate(SCHEDULE_RECEIPT_SAMPLE);
    }
    true
}

pub(super) fn context_budget(request: &AgentRequest) -> i64 {
    let window = (request.context_window_tokens as f64 * 0.8).floor() as i64;
    let reserved = request
        .max_tokens
        .map(i64::from)
        .unwrap_or(ASSUMED_MAX_TOKENS);
    (window - reserved).max(MIN_CONTEXT_BUDGET)
}

/// Some OpenAI-compatible providers reuse or omit tool-call IDs. A tool result
/// must still have a unique ID so every call in the serial transcript can be
/// matched and sent back on the next model turn.
fn ensure_unique_tool_call_ids(
    calls: &mut [AiToolCall],
    transcript: &[AiMessage],
    iteration: usize,
) {
    let mut used = transcript
        .iter()
        .filter_map(|message| message.tool_calls.as_ref())
        .flatten()
        .map(|call| call.id.clone())
        .collect::<std::collections::HashSet<_>>();

    for (index, call) in calls.iter_mut().enumerate() {
        if call.id.trim().is_empty() || used.contains(&call.id) {
            let base = format!("mochi-tool-{iteration}-{index}");
            let mut replacement = base.clone();
            let mut suffix = 1usize;
            while used.contains(&replacement) {
                replacement = format!("{base}-{suffix}");
                suffix += 1;
            }
            call.id = replacement;
        }
        used.insert(call.id.clone());
    }
}

/// 从工具参数里挑一个最有代表性的字段做一句话摘要，供轨迹时间线展示。
fn summarize_tool_args(args: &Value) -> Option<String> {
    let object = args.as_object()?;
    for key in SUMMARY_KEYS {
        if let Some(text) = object.get(*key).and_then(Value::as_str) {
            if !text.trim().is_empty() {
                return Some(truncate_text(text.trim(), 80));
            }
        }
    }
    let (key, value) = object.iter().next()?;
    match value {
        Value::String(_) | Value::Number(_) | Value::Bool(_) => {
            let rendered = match value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            Some(truncate_text(&format!("{key}={rendered}"), 80))
        }
        Value::Array(items) => Some(format!("{key} ×{}", items.len())),
        _ => None,
    }
}

/// 结果短预览：成功取 data 概要，失败取错误信息。
fn preview_tool_result(result: &Value) -> Option<String> {
    let ok = result.get("ok").and_then(Value::as_bool).unwrap_or(false);
    if !ok {
        return Some(match result.get("error").and_then(Value::as_str) {
            Some(error) => truncate_text(error, 200),
            None => "失败".to_owned(),
        });
    }
    match result.get("data") {
        None | Some(Value::Null) => None,
        Some(data) => Some(truncate_text(&data.to_string(), 160)),
    }
}

/// 跑一轮完整的 Agent 任务。
///
/// 首轮模型请求失败或取消返回 `Err`。已经有工具回执时，后续模型请求失败仍返回
/// `finish_reason: "error"` 的结果，让调用方保存工具回执、审批和执行轨迹。
pub fn run(
    ai: &dyn ModelClient,
    tools: &dyn ToolRunner,
    request: &AgentRequest,
    mut on_event: impl FnMut(AgentEvent),
) -> Result<AgentResult, AiError> {
    if let Some(result) = ai.run_agent(tools, request, &mut on_event) {
        return result;
    }
    let system = request
        .system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(SYSTEM_PROMPT);

    let mut transcript = Vec::with_capacity(request.messages.len() + 1);
    transcript.push(AiMessage::new("system", system));
    transcript.extend(request.messages.iter().cloned());

    let budget = context_budget(request);
    let mut trace: Vec<AgentTraceStep> = Vec::new();

    for iteration in 0..request.max_tool_iterations {
        if ai.is_cancelled() {
            return Err(AiError::new("Request cancelled", "CANCELLED"));
        }
        let active_tools = if request.mode == AgentMode::QuestionAnswer {
            Vec::new()
        } else {
            tools
                .disclosed_tools()
                .unwrap_or_else(|| request.tools.clone())
        };
        let mut model_messages = model_transcript(&transcript);
        let estimated = compact_transcript(&mut model_messages, &active_tools, budget);
        if estimated > budget {
            let error = format!(
                "当前 Agent 上下文预计 {estimated} tokens，超过安全预算 {budget} tokens。\
                 已停止继续请求，以避免消耗余额；请让工具保存完整数据并仅返回摘要或引用 ID。"
            );
            on_event(AgentEvent::Error { error: &error });
            return Ok(AgentResult {
                response: AiCompletionResponse {
                    content: error,
                    finish_reason: "error".into(),
                    ..Default::default()
                },
                trace,
                transcript,
            });
        }

        on_event(AgentEvent::ModelStart { iteration });
        let model_started = Instant::now();

        let completion = AiCompletionRequest {
            messages: model_messages,
            temperature: request.temperature,
            max_tokens: request.max_tokens,
            stream: None,
            tools: active_tools.clone(),
            tool_choice: Some(if request.mode == AgentMode::QuestionAnswer {
                "none".into()
            } else {
                "auto".into()
            }),
        };

        let completion_result = {
            let mut forward = |chunk: AiStreamChunk| {
                if let Some(delta) = chunk.reasoning_delta.as_deref() {
                    on_event(AgentEvent::ReasoningDelta { delta });
                }
                if let Some(delta) = chunk.delta.as_deref() {
                    on_event(AgentEvent::ContentDelta { delta });
                }
            };
            ai.complete(&completion, &mut forward)
        };
        let mut response = match completion_result {
            Ok(response) => response,
            Err(error) if iteration > 0 && error.code != "CANCELLED" && !ai.is_cancelled() => {
                let content = format!(
                    "{}\n\n{}",
                    mochi_i18n::pick(
                        "生成回复失败。本轮工具结果已保留。",
                        "The reply failed. Tool results from this turn are available."
                    ),
                    error
                );
                on_event(AgentEvent::Error { error: &content });
                return Ok(AgentResult {
                    response: AiCompletionResponse {
                        content,
                        finish_reason: "error".into(),
                        ..Default::default()
                    },
                    trace,
                    transcript,
                });
            }
            Err(error) => return Err(error),
        };
        if ai.is_cancelled() {
            return Err(AiError::new("Request cancelled", "CANCELLED"));
        }
        ensure_unique_tool_call_ids(&mut response.tool_calls, &transcript, iteration);

        // 属于硬性执行权限边界（非仅靠提示词约束）：即使兼容服务方忽略 `tools: []`
        // 与 `tool_choice: none`，问答模式也不会将返回的工具调用交给 ToolRunner。
        if request.mode == AgentMode::QuestionAnswer && !response.tool_calls.is_empty() {
            response.tool_calls.clear();
            response.content =
                "当前为问答模式，本轮未执行任何工具操作。请继续提出问题，或切换到 Agent 模式后再执行操作。"
                    .into();
            response.finish_reason = "stop".into();
        }

        // 推理模型的思维链进轨迹（流式时 UI 已实时看过，这里持久化供回看）
        if let Some(reasoning) = response.reasoning.as_deref().map(str::trim) {
            if !reasoning.is_empty() {
                push_trace(
                    &mut trace,
                    AgentTraceStep::Thinking {
                        text: reasoning.to_owned(),
                        duration_ms: Some(model_started.elapsed().as_millis() as u64),
                    },
                    &mut on_event,
                );
            }
        }

        if response.tool_calls.is_empty() {
            on_event(AgentEvent::Final {
                content: &response.content,
            });
            return Ok(AgentResult {
                response,
                trace,
                transcript,
            });
        }

        transcript.push(AiMessage {
            role: "assistant".into(),
            content: Some(response.content.clone()),
            tool_calls: Some(response.tool_calls.clone()),
            hidden: true,
            ..Default::default()
        });

        for call in &response.tool_calls {
            if ai.is_cancelled() {
                return Err(AiError::new("Request cancelled", "CANCELLED"));
            }
            let name = call.function.name.clone();
            let parsed_args: Value =
                serde_json::from_str(call.function.arguments.trim()).unwrap_or_else(|_| json!({}));
            let summary = summarize_tool_args(&parsed_args);

            on_event(AgentEvent::ToolStart {
                name: &name,
                summary: summary.as_deref(),
            });
            if ai.is_cancelled() {
                return Err(AiError::new("Request cancelled", "CANCELLED"));
            }

            let started = Instant::now();
            let raw = tools.execute(call);
            let duration_ms = started.elapsed().as_millis() as u64;

            let mut result: Value =
                serde_json::from_str(&raw).unwrap_or_else(|_| json!({"ok": false}));
            let ok = result.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let mut extracted_vision_images: Vec<String> = Vec::new();
            let sanitized_raw = if let Some(data_obj) =
                result.get_mut("data").and_then(Value::as_object_mut)
            {
                if let Some(vision_val) =
                    data_obj.remove(super::tools::image_inspect_tool::VISION_IMAGES_FIELD)
                {
                    if ai.supports_vision() {
                        if let Some(arr) = vision_val.as_array() {
                            extracted_vision_images
                                .extend(arr.iter().filter_map(Value::as_str).map(str::to_owned));
                        }
                    } else {
                        data_obj.insert("visionAttached".into(), json!(false));
                    }
                    serde_json::to_string(&result).unwrap_or(raw)
                } else {
                    raw
                }
            } else {
                raw
            };

            on_event(AgentEvent::ToolResult {
                name: &name,
                ok,
                duration_ms,
                summary: summary.as_deref(),
            });

            if name == AGENT_PLAN_TOOL && ok {
                if let Some(step) = plan_trace_step(&result) {
                    // 只留最新一份计划，否则改过五次计划的任务会把轨迹刷满
                    trace.retain(|s| !matches!(s, AgentTraceStep::Plan { .. }));
                    push_trace(&mut trace, step, &mut on_event);
                }
            }

            push_trace(
                &mut trace,
                AgentTraceStep::Tool {
                    name: name.clone(),
                    summary: summary.clone(),
                    ok,
                    duration_ms,
                    result_preview: preview_tool_result(&result),
                },
                &mut on_event,
            );

            transcript.push(AiMessage {
                role: "tool".into(),
                images: extracted_vision_images,
                content: Some(sanitized_raw),
                tool_call_id: Some(call.id.clone()),
                name: Some(name),
                hidden: true,
                ..Default::default()
            });
        }
    }

    let error = "工具调用轮次过多，已停止。请缩小请求范围后重试。".to_owned();
    on_event(AgentEvent::Error { error: &error });
    Ok(AgentResult {
        response: AiCompletionResponse {
            content: error,
            finish_reason: "error".into(),
            ..Default::default()
        },
        trace,
        transcript,
    })
}

fn push_trace(
    trace: &mut Vec<AgentTraceStep>,
    step: AgentTraceStep,
    on_event: &mut impl FnMut(AgentEvent),
) {
    trace.push(step);
    on_event(AgentEvent::TraceStep {
        step: trace.last().unwrap(),
    });
}

/// 从 `agent_plan` 的成功结果里取出计划快照。
fn plan_trace_step(result: &Value) -> Option<AgentTraceStep> {
    let data = result.get("data")?;
    let steps = data.get("steps")?.as_array()?;
    if steps.is_empty() {
        return None;
    }
    Some(AgentTraceStep::Plan {
        steps: steps.clone(),
        note: data.get("note").and_then(Value::as_str).map(str::to_owned),
    })
}

#[cfg(test)]
mod tests;

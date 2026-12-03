//! AI 工作流扩展：插件 Agent、补充上下文、插件模型服务与工具执行策略。
use crate::PluginHost;
use mochi_core::ai::agent_runner::{ModelClient, ToolRunner};
use mochi_core::ai::models::{
    AiCompletionRequest, AiCompletionResponse, AiError, AiStreamChunk, AiToolCall,
    AiToolDefinition, AiToolFunction,
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// 插件贡献的 AI Agent（`contributes.aiAgents`）。`id` 为 `plugin:<插件 id>/<agent id>`。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginAgent {
    pub id: String,
    pub plugin: String,
    pub name: String,
    pub description: String,
    /// 系统提示词（清单 instructions 指向 .md 时为文件内容）。
    pub instructions: String,
    /// 可用工具（本插件 AI 工具已展开为完整名称）。
    pub tools: Vec<String>,
    pub skills: Vec<String>,
    /// 模型服务：空为用户当前的模型；`plugin:<插件 id>/<服务 id>` 为插件模型服务。
    pub model_provider: String,
    pub model: String,
    pub max_turns: Option<usize>,
}

/// 补充上下文提供者返回的一段上下文。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ContextBlock {
    pub plugin: String,
    pub provider: String,
    pub title: String,
    pub content: String,
}

/// 单个上下文提供者的等待时间与内容上限。
pub const CONTEXT_WAIT: Duration = Duration::from_secs(3);
pub const CONTEXT_LIMIT: usize = 16 * 1024;
/// 插件模型服务单次补全的最长等待。
pub const MODEL_WAIT: Duration = Duration::from_secs(180);

/// 解析 `plugin:<插件 id>/<服务 id>`。
pub fn parse_provider(provider: &str) -> Option<(String, String)> {
    let rest = provider.strip_prefix("plugin:")?;
    let (plugin, service) = rest.rsplit_once('/')?;
    (!plugin.is_empty() && !service.is_empty()).then(|| (plugin.to_owned(), service.to_owned()))
}

impl PluginHost {
    pub fn ai_agent(&self, id: &str) -> Option<PluginAgent> {
        self.ai_agents().into_iter().find(|a| a.id == id)
    }

    /// 并行询问所有上下文提供者（每个最多 3 秒），按插件 id 排序返回非空结果。
    /// 阻塞调用线程：在 AI 后台线程上调用。
    pub fn collect_ai_context(&self, request: &Value) -> Vec<ContextBlock> {
        let providers = self.service_providers("ai.context");
        if providers.is_empty() {
            return Vec::new();
        }
        let mut blocks: Vec<ContextBlock> = std::thread::scope(|scope| {
            let handles: Vec<_> = providers
                .iter()
                .map(|provider| {
                    let host = self.clone();
                    scope.spawn(move || {
                        let value = host
                            .call_service(
                                &provider.plugin,
                                "ai.context",
                                &provider.id,
                                request.clone(),
                                CONTEXT_WAIT,
                            )
                            .ok()?;
                        let (title, content) = match value {
                            Value::String(text) => (provider.title.clone(), text),
                            Value::Object(map) => (
                                map.get("title")
                                    .and_then(Value::as_str)
                                    .unwrap_or(&provider.title)
                                    .to_owned(),
                                map.get("content")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_owned(),
                            ),
                            _ => return None,
                        };
                        let content: String =
                            mochi_core::text_util::truncate_chars(&content, CONTEXT_LIMIT)
                                .to_owned();
                        (!content.trim().is_empty()).then(|| ContextBlock {
                            plugin: provider.plugin.clone(),
                            provider: provider.id.clone(),
                            title,
                            content,
                        })
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok().flatten())
                .collect()
        });
        blocks.sort_by(|a, b| a.plugin.cmp(&b.plugin).then(a.provider.cmp(&b.provider)));
        blocks
    }

    /// 插件模型服务客户端；未知服务返回 `None`。
    pub fn model_client(&self, provider: &str, model: &str) -> Option<PluginModelClient> {
        let (plugin, service) = parse_provider(provider)?;
        self.service_providers("ai.model")
            .iter()
            .any(|s| s.plugin == plugin && s.id == service)
            .then(|| PluginModelClient::new(self.clone(), &plugin, &service, model))
    }
}

/// 把插件模型服务（`ai.model` 的 `complete`）接成Inkcove AI 的 [`ModelClient`]。
pub struct PluginModelClient {
    host: PluginHost,
    plugin: String,
    service: String,
    model: String,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl PluginModelClient {
    pub fn new(host: PluginHost, plugin: &str, service: &str, model: &str) -> Self {
        Self {
            host,
            plugin: plugin.to_owned(),
            service: service.to_owned(),
            model: model.to_owned(),
            cancel: None,
        }
    }

    pub fn with_cancel(mut self, cancel: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }
}

impl ModelClient for PluginModelClient {
    fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst))
    }

    fn complete(
        &self,
        request: &AiCompletionRequest,
        on_chunk: &mut dyn FnMut(AiStreamChunk),
    ) -> Result<AiCompletionResponse, AiError> {
        if self.is_cancelled() {
            return Err(AiError::new(crate::tr("已取消", "Cancelled"), "CANCELLED"));
        }
        let args = json!({
            "model": self.model,
            "messages": request.messages,
            "tools": request.tools,
            "temperature": request.temperature,
            "maxTokens": request.max_tokens,
        });
        let value = self
            .host
            .call_service(&self.plugin, "ai.model", &self.service, args, MODEL_WAIT)
            .map_err(|e| {
                AiError::new(
                    if crate::is_en() {
                        format!(
                            "Plugin model service {}/{} failed: {e}",
                            self.plugin, self.service
                        )
                    } else {
                        format!("插件模型服务 {}/{} 失败：{e}", self.plugin, self.service)
                    },
                    "API_ERROR",
                )
            })?;
        let response = parse_model_response(&value).map_err(|e| {
            AiError::new(
                if crate::is_en() {
                    format!("Invalid plugin model response format: {e}")
                } else {
                    format!("插件模型服务返回格式错误：{e}")
                },
                "API_ERROR",
            )
        })?;
        if !response.content.is_empty() {
            on_chunk(AiStreamChunk {
                delta: Some(response.content.clone()),
                reasoning_delta: None,
                finish_reason: None,
            });
        }
        Ok(response)
    }
}

/// 解析插件模型服务的返回：字符串，或 `{ content, toolCalls: [{ id?, name, arguments }], finishReason? }`。
pub fn parse_model_response(value: &Value) -> Result<AiCompletionResponse, String> {
    let mut response = AiCompletionResponse {
        usage_source: "estimated".into(),
        finish_reason: "stop".into(),
        ..AiCompletionResponse::default()
    };
    match value {
        Value::String(text) => response.content = text.clone(),
        Value::Object(map) => {
            response.content = map
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if let Some(calls) = map.get("toolCalls").and_then(Value::as_array) {
                for (i, call) in calls.iter().enumerate() {
                    let name = call.get("name").and_then(Value::as_str).ok_or(crate::tr(
                        "toolCalls[].name 必须是字符串",
                        "toolCalls[].name must be a string",
                    ))?;
                    let arguments = match call.get("arguments") {
                        Some(Value::String(s)) => s.clone(),
                        Some(other) => other.to_string(),
                        None => "{}".into(),
                    };
                    response.tool_calls.push(AiToolCall {
                        id: call
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("plugin_call_{i}")),
                        function: AiToolFunction {
                            name: name.to_owned(),
                            arguments,
                        },
                        ..AiToolCall::default()
                    });
                }
            }
            response.finish_reason = map
                .get("finishReason")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if response.tool_calls.is_empty() {
                        "stop".into()
                    } else {
                        "tool_calls".into()
                    }
                });
        }
        _ => {
            return Err(crate::tr(
                "应返回字符串或 { content, toolCalls }",
                "Expected a string or { content, toolCalls } object",
            )
            .into())
        }
    }
    response.completion_tokens = mochi_core::ai::models::estimate_tokens(&response.content);
    response.total_tokens = response.completion_tokens;
    Ok(response)
}

/// 在Inkcove AI 的工具执行器外层套上插件的工具执行策略（`ai.tool.willExecute`）
/// 并广播 `ai.tool.executed`。用户的 AI 权限仍由内层执行器检查，策略只能收紧。
pub struct PolicyRunner<'a> {
    inner: &'a dyn ToolRunner,
    host: PluginHost,
    agent: String,
}

impl<'a> PolicyRunner<'a> {
    pub fn new(inner: &'a dyn ToolRunner, host: PluginHost, agent: &str) -> Self {
        Self {
            inner,
            host,
            agent: agent.to_owned(),
        }
    }
}

/// 由工具调用派生的领域事件：终端命令结束、日程变化。`output` 为工具结果（`{ok, data}` 或数据本身）。
pub(crate) fn tool_effects(name: &str, args: &Value, output: &Value, emit: impl Fn(&str, Value)) {
    let data = output.get("data").unwrap_or(output);
    match name {
        "shell_run" | "script_run" => emit(
            "terminal.commandExecuted",
            json!({
                "command": data.get("command").or_else(|| args.get("command")).or_else(|| args.get("path")).cloned().unwrap_or(Value::Null),
                "exitCode": data.get("exitCode").cloned().unwrap_or(Value::Null),
                "cwd": data.get("cwd").or_else(|| args.get("cwd")).cloned().unwrap_or(Value::Null),
            }),
        ),
        "agenda_apply_change" | "agenda_batch" | "schedule_write" | "schedule_delete" => {
            if output.get("ok") != Some(&Value::Bool(false)) {
                emit("schedule.changed", json!({ "source": name }));
            }
        }
        _ => {}
    }
}

impl ToolRunner for PolicyRunner<'_> {
    fn execute(&self, call: &AiToolCall) -> String {
        let name = call.function.name.as_str();
        let args: Value =
            serde_json::from_str(&call.function.arguments).unwrap_or_else(|_| json!({}));
        let started = Instant::now();
        let (output, ok) = match self.host.tool_policy(name, &args, &self.agent) {
            Ok(()) => {
                let output = self.inner.execute(call);
                let ok = serde_json::from_str::<Value>(&output)
                    .map(|v| v["ok"] != false)
                    .unwrap_or(true);
                (output, ok)
            }
            Err(reason) => (json!({ "ok": false, "error": reason }).to_string(), false),
        };
        if ok {
            if let Ok(value) = serde_json::from_str::<Value>(&output) {
                tool_effects(name, &args, &value, |event, payload| {
                    self.host.emit(event, payload)
                });
            }
        }
        self.host.emit(
            "ai.tool.executed",
            json!({
                "name": name,
                "agentId": self.agent,
                "ok": ok,
                "durationMs": started.elapsed().as_millis() as u64,
            }),
        );
        output
    }

    fn disclosed_tools(&self) -> Option<Vec<AiToolDefinition>> {
        self.inner.disclosed_tools()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_and_model_responses_parse() {
        assert_eq!(
            parse_provider("plugin:acme.models/local"),
            Some(("acme.models".into(), "local".into()))
        );
        assert_eq!(parse_provider("openai"), None);
        let r = parse_model_response(&json!("hi")).unwrap();
        assert_eq!(
            (r.content.as_str(), r.finish_reason.as_str()),
            ("hi", "stop")
        );
        let r = parse_model_response(&json!({
            "content": "",
            "toolCalls": [{ "name": "file_read", "arguments": { "path": "a.md" } }]
        }))
        .unwrap();
        assert_eq!(r.finish_reason, "tool_calls");
        assert_eq!(r.tool_calls[0].function.arguments, r#"{"path":"a.md"}"#);
        assert!(parse_model_response(&json!(5)).is_err());
    }
}

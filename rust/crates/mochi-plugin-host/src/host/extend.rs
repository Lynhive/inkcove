//! 可替换的核心服务、插件 AI Agent、`ai.run` 与 AI 工具执行策略。
use super::guard::Budget;
use super::*;
use crate::ai_workflow::PluginAgent;
use crate::registry::ServiceEntry;
use mochi_core::ai::agent_runner::{self, AgentEvent, AgentRequest, ToolRunner};
use mochi_core::ai::models::{AiMessage, AiToolCall, AiToolDefinition};

/// 用户确认对话框的最长等待时间。
const ASK_WAIT: Duration = Duration::from_secs(300);
/// `ai.run` 默认与最大工具轮数。
const AI_RUN_TURNS: usize = 6;
const AI_RUN_MAX_TURNS: usize = 20;

/// 清单中的服务贡献：`(服务, 实现 id, 标题, 说明, 完整贡献项)`。
pub(super) fn service_contributions(
    manifest: &Manifest,
) -> Vec<(String, String, String, String, Value)> {
    let c = manifest.contributes();
    let mut out = Vec::new();
    let mut push = |service: &str, id: &str, title: &str, description: &str, item: Value| {
        out.push((
            service.to_owned(),
            id.to_owned(),
            title.to_owned(),
            description.to_owned(),
            item,
        ))
    };
    for p in &c.ai_context_providers {
        push("ai.context", &p.id, &p.title, &p.description, json!(p));
    }
    for p in &c.ai_model_providers {
        push("ai.model", &p.id, &p.name, &p.description, json!(p));
    }
    for p in &c.workflow_nodes {
        push("workflow.node", &p.id, &p.title, &p.description, json!(p));
    }
    for p in &c.search_providers {
        push("search", &p.id, &p.title, &p.description, json!(p));
    }
    for p in &c.preview_providers {
        push("preview", &p.id, &p.title, "", json!(p));
    }
    for p in &c.formatters {
        push("formatter", &p.id, &p.title, "", json!(p));
    }
    out
}

/// 插件 Agent 的工具名：本插件 AI 工具可以写短名。
fn agent_tool_name(manifest: &Manifest, name: &str) -> String {
    if manifest
        .contributes()
        .ai_tools
        .iter()
        .any(|t| t.name == name)
    {
        mochi_core::plugins::ai_tool_name(&manifest.id, name)
    } else {
        name.to_owned()
    }
}

pub(super) fn load_agents(manifest: &Manifest, directory: &Path) -> Vec<PluginAgent> {
    manifest
        .contributes()
        .ai_agents
        .iter()
        .map(|agent| {
            let instructions = if agent.instructions.ends_with(".md") {
                read_package_file(directory, &agent.instructions, false)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default()
            } else {
                agent.instructions.clone()
            };
            PluginAgent {
                id: format!("plugin:{}/{}", manifest.id, agent.id),
                plugin: manifest.id.clone(),
                name: agent.name.clone(),
                description: agent.description.clone(),
                instructions: instructions.trim().to_owned(),
                tools: agent
                    .tools
                    .iter()
                    .map(|t| agent_tool_name(manifest, t))
                    .collect(),
                skills: agent.skills.clone(),
                model_provider: agent.model_provider.clone(),
                model: agent.model.clone(),
                max_turns: agent.max_turns,
            }
        })
        .collect()
}

/// `ai.run` 中执行工具：与插件自己调用 `tools.call` 走同一个权限门，并经过工具执行策略。
struct PluginToolGate {
    shared: Arc<HostShared>,
    meta: Arc<PluginMeta>,
    agent: String,
}

impl ToolRunner for PluginToolGate {
    fn execute(&self, call: &AiToolCall) -> String {
        let name = call.function.name.as_str();
        let args: Value =
            serde_json::from_str(&call.function.arguments).unwrap_or_else(|_| json!({}));
        let result = self
            .shared
            .tool_policy(name, &args, &self.agent, Some(&self.meta.id))
            .and_then(|_| self.shared.gated_tool_call(&self.meta, name, &args));
        match result {
            Ok(data) => json!({ "ok": true, "data": data }).to_string(),
            Err(error) => json!({ "ok": false, "error": error }).to_string(),
        }
    }
}

impl HostShared {
    pub(super) fn service_op(
        &self,
        meta: &PluginMeta,
        op: &str,
        args: &Value,
    ) -> Result<Value, String> {
        let service = args
            .get("service")
            .and_then(Value::as_str)
            .ok_or(crate::tr("缺少 service", "Missing service name"))?;
        let id = args
            .get("id")
            .and_then(Value::as_str)
            .ok_or(crate::tr("缺少服务实现 id", "Missing service provider id"))?;
        let spec = catalog::service(service).ok_or_else(|| {
            if crate::is_en() {
                format!(
                    "Unknown service {service}; available: {}",
                    catalog::SERVICES
                        .iter()
                        .map(|s| s.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            } else {
                format!(
                    "未知服务 {service}；可用：{}",
                    catalog::SERVICES
                        .iter()
                        .map(|s| s.name)
                        .collect::<Vec<_>>()
                        .join("、")
                )
            }
        })?;
        let registered = op == "services.register";
        self.with_registry(|r| {
            let entry = r
                .services
                .iter_mut()
                .find(|s| s.plugin == meta.id && s.service == service && s.id == id)
                .ok_or_else(|| {
                    if crate::is_en() {
                        format!(
                            "{id} is not declared under manifest contributes.{}",
                            spec.contribution
                        )
                    } else {
                        format!("清单 contributes.{} 中没有声明 {id}", spec.contribution)
                    }
                })?;
            entry.registered = registered;
            r.bump();
            Ok::<(), String>(())
        })?;
        Ok(Value::Null)
    }

    pub(super) fn call_service(
        self: &Arc<Self>,
        plugin: &str,
        service: &str,
        id: &str,
        args: Value,
        wait: Duration,
    ) -> Result<Value, String> {
        let spec = catalog::service(service).ok_or_else(|| {
            if crate::is_en() {
                format!("Unknown service {service}")
            } else {
                format!("未知服务 {service}")
            }
        })?;
        self.with_registry(|r| {
            if !r
                .services
                .iter()
                .any(|s| s.plugin == plugin && s.service == service && s.id == id)
            {
                return Err(if crate::is_en() { format!("Plugin {plugin} does not provide {service} service {id}") } else { format!("插件 {plugin} 没有提供 {service} 服务 {id}") });
            }
            if !r.plugin_runs(plugin) {
                return Err(if crate::is_en() { format!("Plugin {plugin} is currently unavailable") } else { format!("插件 {plugin} 当前不可用") });
            }
            if let Some(permission) = &spec.permission {
                if !r.plugins.get(plugin).is_some_and(|p| p.has(permission)) {
                    return Err(if crate::is_en() { format!("Permission {} was revoked for plugin {plugin}; cannot provide {service} service", permission.wire()) } else { format!("插件 {plugin} 的 {} 权限已被撤销，不能提供 {service} 服务", permission.wire()) });
                }
            }
            Ok(())
        })?;
        self.dispatch_wait(
            plugin,
            Kind::Service,
            &format!("{service}/{id}"),
            json!({ "method": spec.method, "args": args }),
            wait,
        )
    }

    pub(super) fn service_entries(&self, service: &str) -> Vec<ServiceEntry> {
        self.with_registry(|r| {
            r.services
                .iter()
                .filter(|s| s.service == service && r.plugin_runs(&s.plugin))
                .cloned()
                .collect()
        })
    }

    pub(super) fn plugin_agents(&self) -> Vec<PluginAgent> {
        self.with_registry(|r| {
            r.agents
                .iter()
                .filter(|a| r.plugin_runs(&a.plugin))
                .cloned()
                .collect()
        })
    }

    /// 工具执行策略（`ai.tool.willExecute`）：`deny` 拒绝，`ask` 请用户确认。
    pub(super) fn tool_policy(
        self: &Arc<Self>,
        name: &str,
        args: &Value,
        agent: &str,
        origin: Option<&str>,
    ) -> Result<(), String> {
        if self
            .filter_candidates("ai.tool.willExecute", origin)
            .is_empty()
        {
            return Ok(());
        }
        let outcome = self.filter(
            "ai.tool.willExecute",
            json!({
                "name": name,
                "args": args,
                "agentId": agent,
                "decision": "allow",
                "reason": "",
            }),
            origin,
        );
        let reason = outcome.payload["reason"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_owned();
        match outcome.payload["decision"].as_str() {
            Some("deny") => Err(if reason.is_empty() {
                if crate::is_en() {
                    format!("Tool {name} was denied by plugin execution policy")
                } else {
                    format!("工具 {name} 被插件的执行策略拒绝")
                }
            } else if crate::is_en() {
                format!("Tool {name} was denied by plugin execution policy: {reason}")
            } else {
                format!("工具 {name} 被插件的执行策略拒绝：{reason}")
            }),
            Some("ask") => {
                let message = if reason.is_empty() {
                    if crate::is_en() {
                        format!(
                            "AI requested tool {name}. Plugin policy requires your confirmation."
                        )
                    } else {
                        format!("AI 请求执行工具 {name}。插件策略要求先由你确认。")
                    }
                } else if crate::is_en() {
                    format!("AI requested tool {name}.\n\n{reason}")
                } else {
                    format!("AI 请求执行工具 {name}。\n\n{reason}")
                };
                if self.ask_user(
                    crate::tr("允许 AI 执行这个工具？", "Allow AI to run this tool?"),
                    &message,
                ) {
                    Ok(())
                } else {
                    Err(if crate::is_en() {
                        format!("User denied tool {name}")
                    } else {
                        format!("用户拒绝了工具 {name}")
                    })
                }
            }
            _ => Ok(()),
        }
    }

    /// 宿主自己的确认对话框（阻塞调用线程，不能在界面线程上调用）。
    pub(super) fn ask_user(&self, title: &str, message: &str) -> bool {
        let ticket = self.prompt_ticket.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = channel();
        self.host_prompts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(ticket, tx);
        self.post(UiRequest::Prompt {
            plugin: "host".into(),
            ticket,
            kind: "confirm".into(),
            options: json!({
                "title": title,
                "message": message,
                "confirmLabel": crate::tr("允许", "Allow"),
                "cancelLabel": crate::tr("拒绝", "Deny"),
                "danger": false,
            }),
        });
        let answer = rx.recv_timeout(ASK_WAIT).ok();
        self.host_prompts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&ticket);
        answer == Some(Value::Bool(true))
    }

    /// 回答宿主自己的对话框；不是宿主票据时返回 `false`。
    pub(super) fn answer_host_prompt(&self, ticket: u64, value: &Value) -> bool {
        match self
            .host_prompts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&ticket)
        {
            Some(tx) => {
                let _ = tx.send(value.clone());
                true
            }
            None => false,
        }
    }

    /// `ai.run`：无界面运行一轮 Inkcove AI Agent。
    pub(super) fn run_ai(
        self: &Arc<Self>,
        meta: &PluginMeta,
        args: &Value,
    ) -> Result<Value, String> {
        let result = self.run_ai_inner(meta, args);
        self.audit(
            &meta.id,
            "ai.run",
            json!({
                "agent": args.get("agent").cloned().unwrap_or(Value::Null),
                "tools": args.get("tools").cloned().unwrap_or(Value::Null),
                "toolCalls": result.as_ref().ok().and_then(|r| r.get("toolCalls").cloned()),
            }),
            result.as_ref().map(|_| ()).map_err(String::as_str),
        );
        result
    }

    fn run_ai_inner(self: &Arc<Self>, meta: &PluginMeta, args: &Value) -> Result<Value, String> {
        self.charge(&meta.id, Budget::AiRun)?;
        let meta = self
            .metas
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&meta.id)
            .cloned()
            .ok_or(crate::tr("插件元数据缺失", "Plugin metadata is missing"))?;
        let agent = match args.get("agent").and_then(Value::as_str) {
            Some(id) => Some(
                self.plugin_agents()
                    .into_iter()
                    .find(|a| a.id == id)
                    .ok_or_else(|| {
                        if crate::is_en() { format!("Unknown Agent {id} (plugin agents use plugin:<plugin-id>/<agent-id>)") } else { format!("未知 Agent {id}（插件 Agent 写作 plugin:<插件 id>/<agent id>）") }
                    })?,
            ),
            None => None,
        };
        let mut messages = Vec::new();
        if let Some(list) = args.get("messages").and_then(Value::as_array) {
            for item in list.iter().take(200) {
                let role = item.get("role").and_then(Value::as_str).unwrap_or("user");
                if !matches!(role, "user" | "assistant") {
                    return Err(crate::tr(
                        "messages 只能包含 user / assistant 角色",
                        "messages may only contain user / assistant roles",
                    )
                    .into());
                }
                let content = item.get("content").and_then(Value::as_str).unwrap_or("");
                messages.push(AiMessage::new(role, content));
            }
        }
        if let Some(prompt) = args.get("prompt").and_then(Value::as_str) {
            messages.push(AiMessage::new("user", prompt));
        }
        if messages.is_empty() {
            return Err(crate::tr(
                "ai.run 需要 prompt 或 messages",
                "ai.run requires prompt or messages",
            )
            .into());
        }
        let system = args
            .get("system")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| agent.as_ref().map(|a| a.instructions.clone()))
            .filter(|s| !s.trim().is_empty());
        let mut names: Vec<String> = agent.as_ref().map(|a| a.tools.clone()).unwrap_or_default();
        if let Some(list) = args.get("tools").and_then(Value::as_array) {
            names.extend(list.iter().filter_map(Value::as_str).map(str::to_owned));
        }
        names.sort();
        names.dedup();
        let mut tools: Vec<AiToolDefinition> = Vec::new();
        for name in &names {
            if catalog::DENIED_TOOLS.contains(&name.as_str()) || name.starts_with("plugin__") {
                return Err(if crate::is_en() {
                    format!("ai.run cannot use tool {name}")
                } else {
                    format!("ai.run 不能使用工具 {name}")
                });
            }
            let definition = mochi_core::ai::tools::definitions::find(name).ok_or_else(|| {
                if crate::is_en() {
                    format!("Unknown tool {name}")
                } else {
                    format!("未知工具 {name}")
                }
            })?;
            tools.push(definition.clone());
        }
        let turns = args
            .get("maxTurns")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .or(agent.as_ref().and_then(|a| a.max_turns))
            .unwrap_or(AI_RUN_TURNS)
            .clamp(1, AI_RUN_MAX_TURNS);
        let provider = args
            .get("provider")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| agent.as_ref().map(|a| a.model_provider.clone()))
            .filter(|p| !p.is_empty());
        let model = args
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| agent.as_ref().map(|a| a.model.clone()))
            .unwrap_or_default();
        let client: Box<dyn agent_runner::ModelClient> = match provider {
            Some(provider) => {
                let (plugin, service) =
                    crate::ai_workflow::parse_provider(&provider).ok_or_else(|| {
                        if crate::is_en() { format!("Model provider must use plugin:<plugin-id>/<service-id>: {provider}") } else { format!("模型服务应写作 plugin:<插件 id>/<服务 id>：{provider}") }
                    })?;
                if plugin == meta.id {
                    return Err(
                        crate::tr("ai.run 不能使用本插件自己提供的模型服务（会等待自身而死锁）", "ai.run cannot call a model service provided by the same plugin (would deadlock)").into(),
                    );
                }
                Box::new(crate::ai_workflow::PluginModelClient::new(
                    PluginHost {
                        shared: self.clone(),
                    },
                    &plugin,
                    &service,
                    &model,
                ))
            }
            None => self.services.model_client().ok_or(crate::tr(
                "当前宿主没有可用的 AI 模型；请先在Inkcove设置中配置 AI 服务",
                "No AI model is configured; configure an AI provider in Inkcove Settings first",
            ))?,
        };
        let request = AgentRequest {
            messages,
            system_prompt: system,
            max_tool_iterations: turns,
            tools,
            temperature: args.get("temperature").and_then(Value::as_f64),
            ..AgentRequest::default()
        };
        let gate = PluginToolGate {
            shared: self.clone(),
            meta: meta.clone(),
            agent: agent
                .as_ref()
                .map(|a| a.id.clone())
                .unwrap_or_else(|| format!("plugin:{}", meta.id)),
        };
        let mut tool_calls = 0usize;
        let result = agent_runner::run(&*client, &gate, &request, |event| {
            if let AgentEvent::ToolStart { .. } = event {
                tool_calls += 1;
            }
        })
        .map_err(|e| {
            if crate::is_en() {
                format!("AI run failed: {}", e.message)
            } else {
                format!("AI 运行失败：{}", e.message)
            }
        })?;
        Ok(json!({
            "content": result.response.content,
            "finishReason": result.response.finish_reason,
            "toolCalls": tool_calls,
            "usage": {
                "promptTokens": result.response.prompt_tokens,
                "completionTokens": result.response.completion_tokens,
            },
        }))
    }
}

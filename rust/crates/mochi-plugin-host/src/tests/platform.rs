//! 扩展平台 2.0：中间件、服务、AI 工作流与安全 2.0 的端到端测试。
use super::*;
use mochi_core::ai::agent_runner::{ModelClient, ToolRunner};
use mochi_core::ai::models::{
    AiCompletionRequest, AiCompletionResponse, AiError, AiStreamChunk, AiToolCall, AiToolFunction,
};

/// 按消息内容决定行为的假模型：`WRITE:<路径>` 先请求 file_write，拿到工具结果后回显。
struct ScriptedModel;

impl ModelClient for ScriptedModel {
    fn complete(
        &self,
        request: &AiCompletionRequest,
        _: &mut dyn FnMut(AiStreamChunk),
    ) -> Result<AiCompletionResponse, AiError> {
        let last = request.messages.last().unwrap();
        let text = last.content.clone().unwrap_or_default();
        let mut response = AiCompletionResponse {
            finish_reason: "stop".into(),
            ..AiCompletionResponse::default()
        };
        if last.role == "tool" {
            response.content = format!("done: {text}");
        } else if let Some(path) = text.strip_prefix("WRITE:") {
            response.finish_reason = "tool_calls".into();
            response.tool_calls.push(AiToolCall {
                id: "c1".into(),
                function: AiToolFunction {
                    name: "file_write".into(),
                    arguments: json!({ "path": path, "content": "x" }).to_string(),
                },
                ..AiToolCall::default()
            });
        } else {
            let system = request
                .messages
                .iter()
                .find(|m| m.role == "system")
                .and_then(|m| m.content.clone())
                .unwrap_or_default();
            response.content = format!("echo: {text} | {}", system.lines().next().unwrap_or(""));
        }
        Ok(response)
    }
}

struct ModelServices(Arc<FakeServices>);

impl HostServices for ModelServices {
    fn workspace_root(&self) -> &Path {
        self.0.workspace_root()
    }
    fn tool_names(&self) -> Vec<String> {
        self.0.tool_names()
    }
    fn tool_required_actions(&self, name: &str, args: &Value) -> Option<Vec<AiToolAction>> {
        self.0.tool_required_actions(name, args)
    }
    fn call_tool(&self, name: &str, args: &Value) -> Result<Value, String> {
        self.0.call_tool(name, args)
    }
    fn model_client(&self) -> Option<Box<dyn ModelClient>> {
        Some(Box::new(ScriptedModel))
    }
}

fn active(host: &PluginHost, ids: &[&str]) {
    for id in ids {
        assert!(
            wait_until(|| state(host, id) == Some(PluginState::Active)),
            "{id}: {:?}\n{}",
            state(host, id),
            logs(host, id)
        );
    }
}

#[test]
fn middleware_runs_in_deterministic_onion_order() {
    let f = Fixture::new("middleware");
    let save = |_priority: i32, body: &str| {
        json!({
            "activationEvents": ["onStartup"],
            "permissions": ["workspace-write", "plugin-storage"],
            "enabledApiProposals": if body.contains("around") { json!(["hooksAround"]) } else { json!([]) },
        })
    };
    f.plugin(
        "a",
        save(10, ""),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.hooks.use('document.willSave', {
                    priority: 10,
                    before: (p) => ({ ...p, content: p.content + 'A' }),
                    after: (p) => ({ ...p, content: p.content + 'a' }),
                });
            };"#,
        )],
    );
    f.plugin(
        "b",
        save(5, "around"),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.hooks.use('document.willSave', {
                    priority: 5,
                    around: async (p, next) => {
                        const inner = await next({ ...p, content: p.content + 'B<' });
                        return { ...inner, content: inner.content + '>B' };
                    },
                });
            };"#,
        )],
    );
    f.plugin(
        "c",
        save(0, ""),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.hooks.use('document.willSave', (p) => ({ ...p, content: p.content + 'C' }));
                mochi.hooks.use('command.willExecute', {
                    before: () => { throw new Error('boom'); },
                    onError: (e, p, ctx) => { mochi.storage.set('handled', e.message + ':' + ctx.phase); },
                });
            };"#,
        )],
    );
    f.plugin(
        "d",
        save(-5, ""),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.hooks.use('document.willSave', { priority: -5, before: () => { throw new Error('d 坏了'); } });
                try {
                    mochi.hooks.use('document.willSave', { around: (p, next) => next(p) });
                } catch (e) { mochi.storage.set('aroundError', e.message); }
            };"#,
        )],
    );
    f.plugin(
        "watcher",
        json!({"activationEvents": ["onStartup"], "permissions": ["plugin-storage"]}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.hooks.use('hook.failed', { after: (e) => mochi.storage.set('failed', e.plugin + ':' + e.hook) });
                mochi.hooks.intercept('command.willExecute', (p) => p);
            };"#,
        )],
    );
    let host = f.start();
    active(&host, &["a", "b", "c", "d", "watcher"]);
    let out = host.filter("document.willSave", json!({"path": "n.md", "content": "x"}));
    assert_eq!(
        out.payload["content"],
        "xAB<C>Ba",
        "{}",
        logs(&host, "host")
    );
    assert_eq!(out.payload["path"], "n.md");
    assert!(
        out.conflicts.iter().any(|c| c.starts_with("content：")),
        "{:?}",
        out.conflicts
    );
    // 同一输入得到同一结果（顺序确定）。
    let again = host.filter("document.willSave", json!({"path": "n.md", "content": "x"}));
    assert_eq!(again.payload, out.payload);

    let watcher = storage::Storage::new(&f.root, "watcher");
    assert!(
        wait_until(|| watcher.get("failed").unwrap() == json!("d:document.willSave")),
        "{}",
        logs(&host, "watcher")
    );
    let d = storage::Storage::new(&f.root, "d");
    assert!(d
        .get("aroundError")
        .unwrap()
        .as_str()
        .unwrap()
        .contains("hooksAround"));
    let none = host.filter(
        "command.willExecute",
        json!({"id": "mochi.save", "args": [], "source": "palette"}),
    );
    assert!(none.cancelled.is_none());
    let c = storage::Storage::new(&f.root, "c");
    assert_eq!(c.get("handled").unwrap(), json!("boom:before"));
    assert!(
        logs(&host, "watcher").contains("已弃用"),
        "{}",
        logs(&host, "watcher")
    );
    host.shutdown();
}

#[test]
fn services_activate_on_demand_and_feed_ai_context() {
    let f = Fixture::new("services");
    f.plugin(
        "kb",
        json!({
            "permissions": ["workspace-read", "ai-read"],
            "contributes": {
                "searchProviders": [{"id": "glossary", "title": "术语表"}],
                "aiContextProviders": [{"id": "terms", "title": "项目术语"}],
                "formatters": [{"id": "upper", "title": "大写", "extensions": [".txt"]}]
            }
        }),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.search.registerProvider('glossary', ({ query }) => [{ title: '术语：' + query }]);
                mochi.ai.registerContextProvider('terms', (req) => ({ content: 'Inkcove = Inkcove；问题：' + req.message }));
                mochi.formatting.registerFormatter('upper', ({ content }) => content.toUpperCase());
            };"#,
        )],
    );
    let host = f.start();
    // 只有服务贡献的插件不在启动时激活。
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(state(&host, "kb"), Some(PluginState::Inactive));
    let providers = host.service_providers("search");
    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0].title, "术语表");
    let results = host
        .call_service(
            "kb",
            "search",
            "glossary",
            json!({"query": "卡片", "limit": 5}),
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(results, json!([{ "title": "术语：卡片" }]));
    let formatted = host
        .call_service(
            "kb",
            "formatter",
            "upper",
            json!({"path": "a.txt", "content": "abc"}),
            Duration::from_secs(5),
        )
        .unwrap();
    assert_eq!(formatted, json!("ABC"));
    let blocks = host.collect_ai_context(&json!({"message": "什么是Inkcove"}));
    assert_eq!(blocks.len(), 1, "{}", logs(&host, "kb"));
    assert_eq!(blocks[0].title, "项目术语");
    assert!(blocks[0].content.contains("什么是Inkcove"));
    assert!(host
        .call_service("kb", "search", "missing", json!({}), Duration::from_secs(1))
        .is_err());

    // 用户撤销 ai-read 后，上下文提供者不再被调用。
    host.set_revoked_permissions("kb", vec!["ai-read".into()]);
    assert!(host.collect_ai_context(&json!({"message": "x"})).is_empty());
    host.shutdown();
}

#[test]
fn ai_run_is_proposed_permissioned_and_scoped() {
    let f = Fixture::new("airun");
    f.plugin(
        "agent",
        json!({
            "activationEvents": ["onStartup"],
            "permissions": ["ai-run", "workspace-read", "workspace-write", "network", "plugin-storage"],
            "enabledApiProposals": ["aiRun"],
            "capabilities": {
                "workspace-write": ["notes/**"],
                "network": ["api.example.com"]
            },
            "contributes": {
                "aiAgents": [{
                    "id": "writer",
                    "name": "写手",
                    "instructions": "prompts/writer.md",
                    "tools": ["file_write"]
                }]
            }
        }),
        &[
            ("prompts/writer.md", "你是写手 Agent。\n只写笔记。"),
            (
                "main.js",
                r#"const attempt = (fn) => async () => { try { return { ok: await fn() }; } catch (e) { return { error: String(e.message || e) }; } };
                exports.activate = () => {
                    mochi.commands.register('agent.echo', attempt(() => mochi.ai.run({ agent: 'plugin:agent/writer', prompt: 'hi' })), { title: 'e' });
                    mochi.commands.register('agent.inScope', attempt(() => mochi.ai.run({ agent: 'plugin:agent/writer', prompt: 'WRITE:notes/a.md' })), { title: 'i' });
                    mochi.commands.register('agent.outOfScope', attempt(() => mochi.ai.run({ agent: 'plugin:agent/writer', prompt: 'WRITE:secret/b.md' })), { title: 'o' });
                    mochi.commands.register('agent.denied', attempt(() => mochi.ai.run({ prompt: 'x', tools: ['plugins_manage'] })), { title: 'd' });
                    mochi.commands.register('agent.direct', attempt(() => mochi.workspace.writeFile('secret/c.md', 'x')), { title: 'w' });
                    mochi.commands.register('agent.fetch', attempt(() => mochi.fetch('https://evil.test/data')), { title: 'f' });
                    mochi.commands.register('agent.agents', () => mochi.ai.agents().map((a) => a.id), { title: 'l' });
                };"#,
            ),
        ],
    );
    f.plugin(
        "eager",
        json!({"activationEvents": ["onStartup"], "permissions": ["ai-run"]}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.commands.register('eager.run', async () => { try { await mochi.ai.run('hi'); return 'ran'; } catch (e) { return e.message; } }, { title: 'r' });
            };"#,
        )],
    );
    let services = Arc::new(ModelServices(f.services.clone()));
    let host = PluginHost::start(services, HostOptions::trust_all());
    active(&host, &["agent", "eager"]);
    let run = |command: &str| host.execute_command_wait(command, vec![], "test").unwrap();

    let echo = run("agent.echo");
    assert_eq!(
        echo["ok"]["content"], "echo: hi | 你是写手 Agent。",
        "{echo}"
    );
    assert_eq!(run("agent.agents"), json!(["plugin:agent/writer"]));

    let written = run("agent.inScope");
    assert_eq!(written["ok"]["toolCalls"], 1, "{written}");
    let calls = || f.services.calls.lock().unwrap().clone();
    assert!(calls()
        .iter()
        .any(|(n, a)| n == "file_write" && a["path"] == "notes/a.md"));

    let blocked = run("agent.outOfScope");
    assert!(
        blocked["ok"]["content"]
            .as_str()
            .unwrap()
            .contains("不在插件的 workspace-write 范围内"),
        "{blocked}"
    );
    assert!(!calls().iter().any(|(_, a)| a["path"] == "secret/b.md"));
    assert!(run("agent.denied")["error"]
        .as_str()
        .unwrap()
        .contains("plugins_manage"));
    assert!(run("agent.direct")["error"]
        .as_str()
        .unwrap()
        .contains("范围"));
    let fetch = run("agent.fetch");
    assert!(
        fetch["error"].as_str().unwrap().contains("evil.test"),
        "{fetch}"
    );

    let eager = run("eager.run");
    assert!(
        eager.as_str().unwrap().contains("enabledApiProposals"),
        "{eager}"
    );

    let audit = host.audit_log("agent", 100);
    let actions: Vec<&str> = audit.iter().filter_map(|e| e["action"].as_str()).collect();
    assert!(
        actions.contains(&"ai.run")
            && actions.contains(&"tools.call")
            && actions.contains(&"net.fetch"),
        "{actions:?}"
    );
    assert!(audit
        .iter()
        .any(|e| e["ok"] == false && e["detail"]["args"]["path"] == "secret/c.md"));
    assert!(host.usage("agent").ai_runs >= 3);

    // 预算：每分钟最多 AI_RUNS_PER_MINUTE 次。
    let mut last = Value::Null;
    for _ in 0..crate::host::AI_RUNS_PER_MINUTE {
        last = run("agent.echo");
    }
    assert!(
        last["error"].as_str().unwrap_or("").contains("资源预算"),
        "{last}"
    );
    host.shutdown();
}

struct EchoRunner;

impl ToolRunner for EchoRunner {
    fn execute(&self, call: &AiToolCall) -> String {
        json!({ "ok": true, "data": call.function.name }).to_string()
    }
}

#[test]
fn tool_policies_deny_and_model_providers_answer() {
    let f = Fixture::new("policy");
    f.plugin(
        "guard",
        json!({"activationEvents": ["onStartup"], "permissions": ["ai-write"]}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.ai.onWillExecuteTool((p) => p.name === 'file_write' ? { ...p, decision: 'deny', reason: '只读模式' } : p);
                mochi.ai.onWillSelectModel((p) => p.message.length > 10 ? { ...p, provider: 'plugin:models/local', model: 'big' } : p);
            };"#,
        )],
    );
    f.plugin(
        "watch",
        json!({"activationEvents": ["onStartup"], "permissions": ["ai-read", "plugin-storage"]}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.ai.onDidExecuteTool((e) => mochi.storage.set(e.name, e.ok));
            };"#,
        )],
    );
    f.plugin(
        "models",
        json!({
            "permissions": ["ai-write", "network"],
            "contributes": {"aiModelProviders": [{"id": "local", "name": "本地模型", "models": ["big"]}]}
        }),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.ai.registerModelProvider('local', {
                    complete: (req) => ({ content: req.model + ':' + req.messages[req.messages.length - 1].content }),
                });
            };"#,
        )],
    );
    let host = f.start();
    active(&host, &["guard", "watch"]);
    let runner = PolicyRunner::new(&EchoRunner, host.clone(), "mochi");
    let call = |name: &str| AiToolCall {
        id: "1".into(),
        function: AiToolFunction {
            name: name.into(),
            arguments: "{}".into(),
        },
        ..AiToolCall::default()
    };
    let denied: Value = serde_json::from_str(&runner.execute(&call("file_write"))).unwrap();
    assert_eq!(denied["ok"], false);
    assert!(denied["error"].as_str().unwrap().contains("只读模式"));
    let allowed: Value = serde_json::from_str(&runner.execute(&call("file_read"))).unwrap();
    assert_eq!(allowed["data"], "file_read");
    let watch = storage::Storage::new(&f.root, "watch");
    assert!(wait_until(|| watch.get("file_write").unwrap()
        == json!(false)
        && watch.get("file_read").unwrap() == json!(true)));

    let routed = host.filter(
        "ai.willSelectModel",
        json!({"provider": "", "model": "", "agentId": "mochi", "message": "a long question"}),
    );
    assert_eq!(routed.payload["provider"], "plugin:models/local");
    let client = host
        .model_client(routed.payload["provider"].as_str().unwrap(), "big")
        .expect("插件模型服务");
    let response = client
        .complete(
            &AiCompletionRequest {
                messages: vec![mochi_core::ai::models::AiMessage::new("user", "你好")],
                ..AiCompletionRequest::default()
            },
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(response.content, "big:你好");
    assert!(host.model_client("plugin:models/none", "").is_none());
    host.shutdown();
}

#[test]
fn exports_and_revocation_bound_cross_plugin_access() {
    let f = Fixture::new("exports");
    f.plugin(
        "lib",
        json!({"activationEvents": ["onStartup"], "permissions": ["workspace-read"], "exports": ["open"]}),
        &[(
            "main.js",
            r#"exports.activate = () => {};
            exports.open = () => 'open';
            exports.secret = () => 'secret';"#,
        )],
    );
    f.plugin(
        "app",
        json!({"activationEvents": ["onStartup"], "permissions": ["workspace-read"]}),
        &[(
            "main.js",
            r#"const attempt = (fn) => async () => { try { return { ok: await fn() }; } catch (e) { return { error: String(e.message || e) }; } };
            exports.activate = () => {
                mochi.commands.register('app.open', attempt(() => mochi.plugins.invoke('lib', 'open')), { title: 'o' });
                mochi.commands.register('app.secret', attempt(() => mochi.plugins.invoke('lib', 'secret')), { title: 's' });
                mochi.commands.register('app.read', attempt(() => mochi.workspace.readFile('a.md')), { title: 'r' });
            };"#,
        )],
    );
    let host = f.start();
    active(&host, &["lib", "app"]);
    let run = |command: &str| host.execute_command_wait(command, vec![], "test").unwrap();
    assert_eq!(run("app.open")["ok"], "open");
    assert!(run("app.secret")["error"]
        .as_str()
        .unwrap()
        .contains("exports"));
    assert_eq!(run("app.read")["ok"], "内容:a.md");
    host.set_revoked_permissions("app", vec!["workspace-read".into()]);
    assert!(run("app.read")["error"].as_str().unwrap().contains("撤销"));
    let info = host.plugins().into_iter().find(|p| p.id == "app").unwrap();
    assert_eq!(info.revoked, vec!["workspace-read".to_owned()]);
    host.shutdown();
}

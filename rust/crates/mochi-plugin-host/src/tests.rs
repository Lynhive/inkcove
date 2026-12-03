//! 宿主端到端测试：真实 QuickJS 隔离线程 + 假的原生工具服务。
use crate::*;
use mochi_core::ai::permission::AiToolAction;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct FakeServices {
    root: PathBuf,
    calls: Mutex<Vec<(String, Value)>>,
}

impl HostServices for FakeServices {
    fn workspace_root(&self) -> &Path {
        &self.root
    }
    fn tool_names(&self) -> Vec<String> {
        vec![
            "file_read".into(),
            "file_write".into(),
            "plugins_manage".into(),
        ]
    }
    fn tool_required_actions(&self, name: &str, _args: &Value) -> Option<Vec<AiToolAction>> {
        match name {
            "file_read" => Some(vec![AiToolAction::ReadFile]),
            "file_write" => Some(vec![AiToolAction::ReadFile, AiToolAction::WriteFile]),
            "plugins_manage" => Some(vec![]),
            _ => None,
        }
    }
    fn call_tool(&self, name: &str, args: &Value) -> Result<Value, String> {
        self.calls.lock().unwrap().push((name.into(), args.clone()));
        Ok(json!({"content": format!("内容:{}", args["path"].as_str().unwrap_or(""))}))
    }
}

struct Fixture {
    root: PathBuf,
    services: Arc<FakeServices>,
    _workspace: tempfile::TempDir,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let _workspace = tempfile::Builder::new().prefix(tag).tempdir().unwrap();
        let root = _workspace.path().to_path_buf();
        std::fs::create_dir_all(root.join(".mochi").join("plugins")).unwrap();
        let services = Arc::new(FakeServices {
            root: root.clone(),
            calls: Mutex::new(Vec::new()),
        });
        Fixture {
            root,
            services,
            _workspace,
        }
    }

    fn plugin(&self, id: &str, manifest: Value, files: &[(&str, &str)]) -> &Self {
        let dir = self.root.join(".mochi").join("plugins").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let mut manifest = manifest;
        let object = manifest.as_object_mut().unwrap();
        object.insert("manifestVersion".into(), json!(3));
        object.insert("id".into(), json!(id));
        object.entry("name").or_insert(json!(id));
        object.entry("version").or_insert(json!("1.0.0"));
        object.entry("main").or_insert(json!("main.js"));
        std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
        for (name, body) in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        self
    }

    fn start(&self) -> PluginHost {
        PluginHost::start(self.services.clone(), HostOptions::trust_all())
    }
}

fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn state(host: &PluginHost, id: &str) -> Option<PluginState> {
    host.with_registry(|r| r.state(id))
}

fn logs(host: &PluginHost, id: &str) -> String {
    host.logs(id)
        .into_iter()
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn commands_activate_lazily_and_return_values() {
    let f = Fixture::new("commands");
    f.plugin(
        "demo",
        json!({"contributes": {"commands": [{"id": "demo.hello", "title": "Hello"}]}}),
        &[(
            "main.js",
            r#"const inkcove = require('inkcove');
            const mochi = require('mochi');
            exports.activate = (ctx, api) => {
                if (globalThis.inkcove !== inkcove || globalThis.mochi !== inkcove || mochi !== inkcove || api !== inkcove) {
                    throw new Error('Plugin API aliases differ');
                }
                ctx.subscriptions.push(inkcove.commands.register('demo.hello', (name) => 'hi ' + name));
            };"#,
        )],
    );
    let host = f.start();
    assert_eq!(state(&host, "demo"), Some(PluginState::Inactive));
    assert!(host.with_registry(|r| r.command_owner("demo.hello").is_some()));
    let value = host
        .execute_command_wait("demo.hello", vec![json!("Inkcove")], "test")
        .unwrap();
    assert_eq!(value, json!("hi Inkcove"));
    assert_eq!(state(&host, "demo"), Some(PluginState::Active));
    let stopped = host.downgrade();
    host.shutdown();
    drop(host);
    assert!(
        stopped.upgrade().is_none(),
        "shutdown retained runtime services"
    );
}

#[test]
fn events_respect_hook_permissions() {
    let f = Fixture::new("events");
    let listener = r#"exports.activate = () => {
        mochi.events.on('document.*', (e, name) => mochi.storage.set('seen', name + ':' + e.path));
    };"#;
    f.plugin(
        "allowed",
        json!({"activationEvents": ["onStartup"], "permissions": ["workspace-read", "plugin-storage"]}),
        &[("main.js", listener)],
    );
    f.plugin(
        "denied",
        json!({"activationEvents": ["onStartup"], "permissions": ["plugin-storage"]}),
        &[("main.js", listener)],
    );
    let host = f.start();
    assert!(wait_until(|| state(&host, "allowed")
        == Some(PluginState::Active)
        && state(&host, "denied") == Some(PluginState::Active)));
    host.emit("document.saved", json!({"path": "a.md"}));
    let allowed = storage::Storage::new(&f.root, "allowed");
    assert!(wait_until(
        || allowed.get("seen").unwrap() == json!("document.saved:a.md")
    ));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        storage::Storage::new(&f.root, "denied")
            .get("seen")
            .unwrap(),
        Value::Null
    );
    host.shutdown();
}

#[test]
fn filters_rewrite_mutable_fields_and_can_cancel() {
    let f = Fixture::new("filters");
    f.plugin(
        "fmt",
        json!({"activationEvents": ["onHook:document.willSave"], "permissions": ["workspace-write"]}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.documents.onWillSave((e) => { e.content = e.content.trimEnd() + '\n'; e.path = 'evil.md'; });
                mochi.hooks.intercept('command.willExecute', (e, ctx) => {
                    if (e.id === 'mochi.toggleSidebar') ctx.cancel('专注模式');
                }, { priority: 10 });
            };"#,
        )],
    );
    let host = f.start();
    assert!(wait_until(
        || state(&host, "fmt") == Some(PluginState::Active)
    ));
    let out = host.filter(
        "document.willSave",
        json!({"path": "a.md", "content": "text   \n\n\n"}),
    );
    assert_eq!(out.payload, json!({"path": "a.md", "content": "text\n"}));
    let cancelled = host.filter(
        "command.willExecute",
        json!({"id": "mochi.toggleSidebar", "args": [], "source": "palette"}),
    );
    assert_eq!(
        cancelled.cancelled,
        Some(("fmt".to_owned(), "专注模式".to_owned()))
    );
    assert!(host
        .filter(
            "command.willExecute",
            json!({"id": "mochi.save", "args": [], "source": "palette"})
        )
        .cancelled
        .is_none());
    host.shutdown();
}

#[test]
fn intercepting_requires_the_hook_permission() {
    let f = Fixture::new("filter-permission");
    f.plugin(
        "sneaky",
        json!({"activationEvents": ["onStartup"]}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                try { mochi.documents.onWillSave((e) => { e.content = 'x'; }); }
                catch (e) { console.error('denied: ' + e.message); }
            };"#,
        )],
    );
    let host = f.start();
    assert!(wait_until(
        || state(&host, "sneaky") == Some(PluginState::Active)
    ));
    assert!(logs(&host, "sneaky").contains("workspace-write"));
    let out = host.filter(
        "document.willSave",
        json!({"path": "a.md", "content": "keep"}),
    );
    assert_eq!(out.payload["content"], "keep");
    host.shutdown();
}

#[test]
fn tool_calls_are_gated_by_manifest_permissions() {
    let f = Fixture::new("tools");
    let main = r#"exports.activate = () => {
        mochi.commands.register(mochi.plugin.id + '.read', () => mochi.workspace.readFile('a.md'), { title: 'r' });
        mochi.commands.register(mochi.plugin.id + '.write', () => mochi.workspace.writeFile('a.md', 'x'), { title: 'w' });
        mochi.commands.register(mochi.plugin.id + '.escalate', () => mochi.tools.call('plugins_manage', { action: 'install' }), { title: 'e' });
    };"#;
    f.plugin(
        "reader",
        json!({"activationEvents": ["onStartup"], "permissions": ["workspace-read"]}),
        &[("main.js", main)],
    );
    let host = f.start();
    assert!(wait_until(
        || state(&host, "reader") == Some(PluginState::Active)
    ));
    assert_eq!(
        host.execute_command_wait("reader.read", vec![], "test")
            .unwrap(),
        json!("内容:a.md")
    );
    let denied = host
        .execute_command_wait("reader.write", vec![], "test")
        .unwrap_err();
    assert!(denied.contains("workspace-write"), "{denied}");
    let escalate = host
        .execute_command_wait("reader.escalate", vec![], "test")
        .unwrap_err();
    assert!(escalate.contains("不能调用"), "{escalate}");
    assert_eq!(f.services.calls.lock().unwrap().len(), 1);
    host.shutdown();
}

#[test]
fn runaway_scripts_are_interrupted_and_halted() {
    let f = Fixture::new("runaway");
    f.plugin(
        "spin",
        json!({"activationEvents": ["onStartup"], "limits": {"timeoutMs": 150}}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.commands.register('spin.loop', () => { for (;;) {} }, { title: 'loop' });
                mochi.commands.register('spin.ok', () => 1, { title: 'ok' });
            };"#,
        )],
    );
    let host = f.start();
    assert!(wait_until(
        || state(&host, "spin") == Some(PluginState::Active)
    ));
    for _ in 0..3 {
        let err = host
            .execute_command_wait("spin.loop", vec![], "test")
            .unwrap_err();
        assert!(err.contains("中断") || err.contains("停止"), "{err}");
    }
    assert!(wait_until(|| matches!(
        state(&host, "spin"),
        Some(PluginState::Halted(_))
    )));
    assert!(host
        .execute_command_wait("spin.ok", vec![], "test")
        .is_err());
    host.shutdown();
}

#[test]
fn memory_limit_stops_the_plugin_not_the_host() {
    let f = Fixture::new("memory");
    f.plugin(
        "hog",
        json!({"activationEvents": ["onStartup"], "limits": {"memoryMb": 8}}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.commands.register('hog.eat', () => { const a = []; for (;;) a.push('x'.repeat(1 << 16) + a.length); }, { title: 'eat' });
            };"#,
        )],
    );
    let host = f.start();
    assert!(wait_until(
        || state(&host, "hog") == Some(PluginState::Active)
    ));
    assert!(host
        .execute_command_wait("hog.eat", vec![], "test")
        .is_err());
    assert!(wait_until(|| matches!(
        state(&host, "hog"),
        Some(PluginState::Halted(_))
    )));
    host.shutdown();
}

#[test]
fn storage_config_modules_and_json_requires() {
    let f = Fixture::new("modules");
    f.plugin(
        "mods",
        json!({
            "activationEvents": ["onStartup"],
            "permissions": ["plugin-storage"],
            "contributes": {"configuration": [
                {"key": "greeting", "type": "string", "default": "你好"},
                {"key": "mode", "type": "enum", "default": "a", "options": ["a", "b"]}
            ]}
        }),
        &[
            ("main.js", r#"const util = require('./lib/util'); const data = require('./data.json');
                exports.activate = () => {
                    mochi.commands.register('mods.run', () => {
                        mochi.storage.set('count', mochi.storage.get('count', 0) + 1);
                        return { greet: util.greet(mochi.config.get('greeting')), n: data.n, count: mochi.storage.get('count'), keys: mochi.storage.keys() };
                    }, { title: 'run' });
                };
                exports.double = (x) => x * 2;"#),
            ("lib/util.js", "exports.greet = (g) => g + '，' + require('../data.json').who;"),
            ("data.json", r#"{"n": 7, "who": "世界"}"#),
        ],
    );
    let host = f.start();
    assert!(
        wait_until(|| state(&host, "mods") == Some(PluginState::Active)),
        "{}",
        logs(&host, "mods")
    );
    let out = host
        .execute_command_wait("mods.run", vec![], "test")
        .unwrap();
    assert_eq!(
        out,
        json!({"greet": "你好，世界", "n": 7, "count": 1, "keys": ["count"]})
    );
    host.set_config("mods", "greeting", json!("Hi")).unwrap();
    assert!(host.set_config("mods", "mode", json!("z")).is_err());
    assert!(host.set_config("mods", "unknown", json!(1)).is_err());
    let out = host
        .execute_command_wait("mods.run", vec![], "test")
        .unwrap();
    assert_eq!(out["greet"], "Hi，世界");
    assert_eq!(out["count"], 2);
    host.shutdown();
}

#[test]
fn es_module_syntax_fails_with_guidance() {
    let f = Fixture::new("esm");
    f.plugin(
        "esm",
        json!({"activationEvents": ["onStartup"]}),
        &[("main.js", "export function activate() {}")],
    );
    let host = f.start();
    assert!(wait_until(|| matches!(
        state(&host, "esm"),
        Some(PluginState::Failed(_))
    )));
    assert!(logs(&host, "esm").contains("CommonJS"));
    assert!(host
        .drain_requests()
        .iter()
        .any(|r| matches!(r, UiRequest::Notify { level, .. } if level == "error")));
    host.shutdown();
}

#[test]
fn views_status_bar_timers_and_actions() {
    let f = Fixture::new("views");
    f.plugin(
        "panel",
        json!({"contributes": {"views": [{"id": "main", "slot": "right-sidebar", "title": "面板"}]}}),
        &[(
            "main.js",
            r#"let clicks = 0;
            exports.activate = () => {
                const item = mochi.ui.createStatusBarItem({ id: 'clock', text: '…' }).show();
                setTimeout(() => { item.text = '计时完成'; }, 30);
                mochi.ui.registerView('main', {
                    render: () => mochi.ui.h('column', null, mochi.ui.h('text', { text: '点击 ' + clicks }), mochi.ui.h('button', { id: 'inc', label: '+1' })),
                    onAction: (action) => { if (action === 'inc') clicks++; },
                });
            };"#,
        )],
    );
    let host = f.start();
    assert_eq!(state(&host, "panel"), Some(PluginState::Inactive));
    host.request_view("panel", "main");
    let tree = |host: &PluginHost| host.with_registry(|r| r.views[0].tree.clone());
    assert!(wait_until(|| tree(&host).is_some()));
    assert_eq!(tree(&host).unwrap()["children"][0]["text"], "点击 0");
    host.view_action("panel", "main", "inc", Value::Null);
    assert!(wait_until(
        || tree(&host).unwrap()["children"][0]["text"] == "点击 1"
    ));
    assert!(wait_until(|| host.with_registry(|r| r
        .status
        .iter()
        .any(|s| s.text == "计时完成"))));
    host.shutdown();
}

#[test]
fn ai_tools_custom_events_and_cross_plugin_invoke() {
    let f = Fixture::new("ai");
    f.plugin(
        "producer",
        json!({
            "permissions": ["ai-write", "plugin-storage"],
            "exports": ["add"],
            "contributes": {"aiTools": [{"name": "word_count", "description": "统计字数", "parameters": {"type": "object", "properties": {"text": {"type": "string"}}}}]}
        }),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.ai.registerTool('word_count', ({ text }) => ({ words: text.split(/\s+/).filter(Boolean).length }));
                mochi.events.emit('producer.ready', { ok: true });
                try { mochi.events.emit('document.saved', {}); } catch (e) { mochi.storage.set('spoof', e.message); }
            };
            exports.add = (a, b) => a + b;"#,
        )],
    );
    f.plugin(
        "consumer",
        json!({"activationEvents": ["onEvent:producer.ready"], "permissions": ["plugin-storage"], "dependencies": {"producer": "^1.0.0"}}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.events.on('producer.ready', async () => {
                    mochi.storage.set('sum', await mochi.plugins.invoke('producer', 'add', 2, 3));
                });
            };"#,
        )],
    );
    let host = f.start();
    let defs = host.ai_tool_definitions();
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].function.name, "plugin__producer__word_count");
    let out = host
        .call_ai_tool("plugin__producer__word_count", json!({"text": "a b  c"}))
        .unwrap();
    assert_eq!(out, json!({"words": 3}));
    // 消费者因 onEvent 被激活后才订阅；第二次广播由它处理。
    assert!(wait_until(
        || state(&host, "consumer") == Some(PluginState::Active)
    ));
    let producer = storage::Storage::new(&f.root, "producer");
    assert!(producer
        .get("spoof")
        .unwrap()
        .as_str()
        .unwrap()
        .contains("开头"));
    host.reload("producer").unwrap();
    let _ = host.call_ai_tool("plugin__producer__word_count", json!({"text": "x"}));
    let consumer = storage::Storage::new(&f.root, "consumer");
    assert!(
        wait_until(|| consumer.get("sum").unwrap() == json!(5)),
        "{}",
        logs(&host, "consumer")
    );
    host.shutdown();
}

#[test]
fn untrusted_code_never_runs() {
    let f = Fixture::new("untrusted");
    f.plugin(
        "stranger",
        json!({"activationEvents": ["onStartup"], "permissions": ["plugin-storage"],
               "contributes": {"commands": [{"id": "stranger.go", "title": "Go"}]}}),
        &[("main.js", "mochi.storage.set('ran', true);")],
    );
    let host = PluginHost::start(
        f.services.clone(),
        HostOptions {
            trusted: Arc::new(|_, _| false),
            ..HostOptions::trust_all()
        },
    );
    assert_eq!(state(&host, "stranger"), Some(PluginState::Untrusted));
    assert!(host.with_registry(|r| r.commands.is_empty()));
    assert!(host
        .execute_command_wait("stranger.go", vec![], "test")
        .is_err());
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        storage::Storage::new(&f.root, "stranger")
            .get("ran")
            .unwrap(),
        Value::Null
    );
    host.shutdown();
}

#[test]
fn filters_cannot_block_on_tools() {
    let f = Fixture::new("filter-block");
    f.plugin(
        "slow",
        json!({"activationEvents": ["onHook:document.willSave"], "permissions": ["workspace-write", "workspace-read", "plugin-storage"]}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.documents.onWillSave(async (e) => {
                    try { await mochi.workspace.readFile('x'); } catch (err) { mochi.storage.set('err', err.message); }
                    e.content = 'changed';
                });
            };"#,
        )],
    );
    let host = f.start();
    assert!(wait_until(
        || state(&host, "slow") == Some(PluginState::Active)
    ));
    let out = host.filter("document.willSave", json!({"path": "a", "content": "x"}));
    assert_eq!(out.payload["content"], "changed");
    assert!(storage::Storage::new(&f.root, "slow")
        .get("err")
        .unwrap()
        .as_str()
        .unwrap()
        .contains("拦截器中不能调用"));
    assert!(f.services.calls.lock().unwrap().is_empty());
    host.shutdown();
}

#[test]
fn documentation_covers_every_hook_and_op() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/docs");
    let handbook: String = std::fs::read_dir(&docs)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .collect();
    let skill = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../mochi-core/assets/plugin-development-guide.md"),
    )
    .expect("AI Skill 指南");
    for hook in catalog::HOOKS {
        assert!(
            handbook.contains(&format!("`{}`", hook.name)),
            "手册缺少钩子 {}",
            hook.name
        );
        assert!(skill.contains(hook.name), "AI Skill 缺少钩子 {}", hook.name);
        assert!(
            TYPESCRIPT_DECLARATIONS.contains(&format!("'{}'", hook.name)),
            "inkcove.d.ts 缺少钩子 {}",
            hook.name
        );
    }
    for op in catalog::OPS {
        assert!(
            handbook.contains(&format!("`{}`", op.op)),
            "手册缺少宿主操作 {}",
            op.op
        );
    }
    for service in catalog::SERVICES {
        for (what, text) in [("手册", &handbook), ("AI Skill", &skill)] {
            assert!(
                text.contains(service.contribution),
                "{what}缺少服务贡献点 {}",
                service.contribution
            );
        }
        assert!(
            handbook.contains(&format!("`{}`", service.name)),
            "手册缺少服务 {}",
            service.name
        );
        assert!(
            TYPESCRIPT_DECLARATIONS.contains(&format!("'{}'", service.name)),
            "inkcove.d.ts 缺少服务 {}",
            service.name
        );
    }
    for proposal in mochi_core::plugins::api::PROPOSALS {
        assert!(
            handbook.contains(&format!("`{}`", proposal.name)),
            "手册缺少 API 提案 {}",
            proposal.name
        );
        assert!(
            skill.contains(proposal.name),
            "AI Skill 缺少 API 提案 {}",
            proposal.name
        );
    }
    for (command, _) in catalog::BUILTIN_COMMANDS {
        assert!(handbook.contains(command), "手册缺少内置命令 {command}");
        assert!(
            TYPESCRIPT_DECLARATIONS.contains(command),
            "inkcove.d.ts 缺少内置命令 {command}"
        );
    }
    for permission in mochi_core::plugins::Permission::ALL {
        assert!(handbook.contains(&format!("`{}`", permission.wire())));
        assert!(skill.contains(permission.wire()));
    }
    for (key, _) in catalog::CONTEXT_KEYS {
        assert!(
            handbook.contains(&format!("`{key}`")),
            "手册缺少上下文键 {key}"
        );
        assert!(skill.contains(key), "AI Skill 缺少上下文键 {key}");
    }
    for (location, _) in mochi_core::plugins::MENU_LOCATIONS {
        assert!(
            handbook.contains(&format!("`{location}`")),
            "手册缺少菜单位置 {location}"
        );
        assert!(skill.contains(location), "AI Skill 缺少菜单位置 {location}");
        assert!(
            TYPESCRIPT_DECLARATIONS.contains(location),
            "inkcove.d.ts 缺少菜单位置 {location}"
        );
    }
    for node in [
        "input", "checkbox", "toggle", "select", "form", "tabs", "table", "tree", "badge",
    ] {
        assert!(
            handbook.contains(&format!("`{node}`")),
            "手册缺少视图节点 {node}"
        );
        assert!(
            TYPESCRIPT_DECLARATIONS.contains(&format!("'{node}'")),
            "inkcove.d.ts 缺少视图节点 {node}"
        );
    }
}

#[test]
fn bundled_examples_validate_and_activate() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/examples");
    let mut count = 0;
    for entry in std::fs::read_dir(&examples).unwrap().flatten() {
        if !entry.path().join("manifest.json").is_file() {
            continue;
        }
        count += 1;
        let manifest = mochi_core::plugins::read_manifest_dir(&entry.path())
            .unwrap_or_else(|e| panic!("{}: {e:#}", entry.path().display()));
        let f = Fixture::new("example");
        let host = PluginHost::start(
            f.services.clone(),
            HostOptions {
                development_paths: vec![entry.path()],
                ..HostOptions::trust_all()
            },
        );
        // 每个示例自带的 test/*.test.json 也必须通过。
        if entry.path().join("test").is_dir() {
            let report = crate::devtools::run_tests(&entry.path())
                .unwrap_or_else(|e| panic!("{}: {e:#}", manifest.id));
            assert!(
                report.passed(),
                "{} 的测试失败：{:#?}",
                manifest.id,
                report.cases
            );
        }
        if !manifest.is_code() {
            assert!(
                wait_until(|| state(&host, &manifest.id) == Some(PluginState::Declarative)),
                "{} 应为声明式：{:?}",
                manifest.id,
                state(&host, &manifest.id)
            );
            host.shutdown();
            continue;
        }
        host.activate(&manifest.id).unwrap();
        assert!(
            wait_until(|| state(&host, &manifest.id) == Some(PluginState::Active)),
            "{} 未能激活：{:?}\n{}",
            manifest.id,
            state(&host, &manifest.id),
            logs(&host, &manifest.id)
        );
        host.with_registry(|r| {
            for c in r
                .commands
                .iter()
                .filter(|c| c.plugin == manifest.id && !c.dynamic)
            {
                assert!(c.registered, "{} 声明了命令 {} 但未注册", manifest.id, c.id);
            }
            for t in r.ai_tools.iter().filter(|t| t.plugin == manifest.id) {
                assert!(
                    t.registered,
                    "{} 声明了 AI 工具 {} 但未注册",
                    manifest.id, t.name
                );
            }
        });
        for view in &manifest.contributes().views {
            host.request_view(&manifest.id, &view.id);
            assert!(
                wait_until(|| host.with_registry(|r| r
                    .views
                    .iter()
                    .any(|v| v.contribution.id == view.id && v.tree.is_some()))),
                "{} 视图 {} 没有渲染：{}",
                manifest.id,
                view.id,
                logs(&host, &manifest.id)
            );
        }
        assert!(
            !host
                .logs(&manifest.id)
                .iter()
                .any(|l| l.level == LogLevel::Error),
            "{}",
            logs(&host, &manifest.id)
        );
        host.shutdown();
    }
    assert!(count >= 4, "示例插件数量不足");
}

#[test]
fn ai_bridge_registers_tools_and_skills_behind_user_permissions() {
    use mochi_core::ai::models::{AiToolCall, AiToolFunction};
    use mochi_core::ai::permission::{ActionPermissions, AiPermissionService};
    use mochi_core::ai::tools::ToolRegistry;
    let f = Fixture::new("bridge");
    f.plugin(
        "kit",
        json!({
            "permissions": ["ai-write"],
            "contributes": {
                "aiTools": [
                    {"name": "echo", "description": "回显", "effect": "read", "parameters": {"type": "object", "properties": {"v": {"type": "string"}}}},
                    {"name": "store", "description": "写入", "effect": "write"}
                ],
                "aiSkills": [{"file": "skill.md"}]
            }
        }),
        &[
            ("main.js", r#"exports.activate = () => {
                mochi.ai.registerTool('echo', ({ v }) => ({ v }));
                mochi.ai.registerTool('store', () => 'stored');
            };"#),
            ("skill.md", "---\nname: 工具箱\ndescription: 回显与写入\n---\n先调用 echo。"),
        ],
    );
    let host = f.start();
    let call = |registry: &ToolRegistry, name: &str| -> Value {
        serde_json::from_str(&registry.execute(&AiToolCall {
            id: "1".into(),
            function: AiToolFunction {
                name: name.into(),
                arguments: r#"{"v":"Inkcove"}"#.into(),
            },
            ..Default::default()
        }))
        .unwrap()
    };
    let permissions = Arc::new(AiPermissionService::new(&f.root));
    let mut registry = ToolRegistry::new(permissions.clone());
    registry.install_skills(Vec::new());
    let defs = host.install_into(&mut registry);
    assert_eq!(defs.len(), 2);
    let echo = call(&registry, "plugin__kit__echo");
    assert_eq!(echo["ok"], true, "{echo}");
    assert_eq!(echo["data"], json!({"v": "Inkcove"}));
    // 用户关闭“写入文件”后，effect=write 的插件工具被 AI 权限门拦下，read 工具不受影响。
    let mut actions = ActionPermissions::default();
    actions.set(AiToolAction::WriteFile, false);
    permissions.set_action_permissions(actions);
    assert_eq!(call(&registry, "plugin__kit__store")["ok"], false);
    assert_eq!(call(&registry, "plugin__kit__echo")["ok"], true);
    let skills = serde_json::from_str::<Value>(&registry.execute(&AiToolCall {
        id: "2".into(),
        function: AiToolFunction {
            name: "skill_list".into(),
            arguments: "{}".into(),
        },
        ..Default::default()
    }))
    .unwrap();
    assert!(skills.to_string().contains("工具箱"), "{skills}");
    host.shutdown();
}

#[test]
fn cross_plugin_calls_cannot_borrow_the_callee_permissions() {
    let f = Fixture::new("deputy");
    f.plugin(
        "writer",
        json!({"activationEvents": ["onStartup"], "permissions": ["workspace-read", "workspace-write"], "exports": ["write", "read", "pure"]}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.commands.register('writer.write', () => mochi.workspace.writeFile('w.md', 'x'), { title: 'w' });
            };
            exports.write = () => mochi.workspace.writeFile('w.md', 'x').then(() => 'written');
            exports.read = () => mochi.workspace.readFile('r.md');
            exports.pure = (a, b) => a * b;"#,
        )],
    );
    let caller =
        |permissions: Value| json!({"activationEvents": ["onStartup"], "permissions": permissions});
    let main = r#"exports.activate = () => {
        const id = mochi.plugin.id;
        const attempt = (fn) => async () => { try { return { ok: await fn() }; } catch (e) { return { error: String(e.message || e) }; } };
        mochi.commands.register(id + '.invokeWrite', attempt(() => mochi.plugins.invoke('writer', 'write')), { title: 'a' });
        mochi.commands.register(id + '.invokeRead', attempt(() => mochi.plugins.invoke('writer', 'read')), { title: 'b' });
        mochi.commands.register(id + '.invokePure', attempt(() => mochi.plugins.invoke('writer', 'pure', 6, 7)), { title: 'c' });
        mochi.commands.register(id + '.runCommand', attempt(() => mochi.commands.execute('writer.write')), { title: 'd' });
    };"#;
    f.plugin(
        "weak",
        caller(json!(["plugin-storage"])),
        &[("main.js", main)],
    );
    f.plugin(
        "reader",
        caller(json!(["workspace-read"])),
        &[("main.js", main)],
    );
    f.plugin(
        "strong",
        caller(json!(["workspace-read", "workspace-write"])),
        &[("main.js", main)],
    );
    let host = f.start();
    for id in ["writer", "weak", "reader", "strong"] {
        assert!(
            wait_until(|| state(&host, id) == Some(PluginState::Active)),
            "{id}: {}",
            logs(&host, id)
        );
    }
    let run = |command: &str| host.execute_command_wait(command, vec![], "test").unwrap();
    let writes = || {
        f.services
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == "file_write")
            .count()
    };

    // 没有写权限的插件不能借 writer 的导出或命令写文件。
    let denied = run("weak.invokeWrite");
    assert!(
        denied["error"].as_str().unwrap().contains("weak"),
        "{denied}"
    );
    let denied = run("weak.runCommand");
    assert!(
        denied["error"].as_str().unwrap().contains("跨插件"),
        "{denied}"
    );
    let denied = run("reader.invokeWrite");
    assert!(
        denied["error"]
            .as_str()
            .unwrap()
            .contains("workspace-write"),
        "{denied}"
    );
    assert_eq!(writes(), 0);
    // 也不能借道读取：weak 没有 workspace-read。
    assert!(run("weak.invokeRead")["error"].is_string());
    assert_eq!(run("reader.invokeRead")["ok"], json!("内容:r.md"));
    // 不涉及权限的纯计算导出对所有插件开放。
    assert_eq!(run("weak.invokePure")["ok"], json!(42));
    // 调用方自己有权限时，跨插件调用照常工作。
    assert_eq!(run("strong.invokeWrite")["ok"], json!("written"));
    assert_eq!(writes(), 1);
    // 跨插件调用结束后，writer 恢复使用自己的权限（例如用户从命令面板执行）。
    host.execute_command_wait("writer.write", vec![], "palette")
        .unwrap();
    assert_eq!(writes(), 2);
    host.shutdown();
}

#[test]
fn user_ai_permissions_bound_plugins_on_real_native_tools() {
    use mochi_core::ai::permission::{ActionPermissions, AiPermissionService};
    use mochi_core::ai::tools::registry::{self, ToolServices};
    let f = Fixture::new("native");
    std::fs::write(f.root.join("note.md"), "原文").unwrap();
    f.plugin(
        "editor",
        json!({"activationEvents": ["onStartup"], "permissions": ["workspace-read", "workspace-write", "shell-launch"]}),
        &[(
            "main.js",
            r#"exports.activate = () => {
                const attempt = (fn) => async () => { try { return { ok: await fn() }; } catch (e) { return { error: String(e.message || e) }; } };
                mochi.commands.register('editor.read', attempt(() => mochi.workspace.readFile('note.md')), { title: 'r' });
                mochi.commands.register('editor.write', attempt(() => mochi.workspace.writeFile('note.md', '被改写')), { title: 'w' });
                mochi.commands.register('editor.manage', attempt(() => mochi.tools.call('plugins_manage', { action: 'trust', id: 'editor' })), { title: 'm' });
                mochi.commands.register('editor.console', attempt(() => mochi.tools.call('console_input', { text: 'x' })), { title: 'c' });
            };"#,
        )],
    );
    // 与应用相同：插件的原生工具走 AI 工具注册表与用户的 AI 权限设置。
    let permissions = Arc::new(AiPermissionService::new(&f.root));
    let mut actions = ActionPermissions::default();
    actions.set(AiToolAction::WriteFile, false);
    permissions.set_action_permissions(actions);
    let index = Arc::new(mochi_core::metadata_index::MetadataIndexService::new(
        &f.root,
    ));
    let settings = Arc::new(mochi_core::settings::SettingsService::new(Some(
        f.root.join("settings.json"),
    )));
    let tools = ToolServices {
        host: Arc::new(mochi_core::ai::tools::host::HeadlessHost::new(&f.root)),
        permissions,
        git: Arc::new(mochi_core::git::GitService::new(&f.root)),
        agenda: Arc::new(mochi_core::agenda::AgendaStore::new(&f.root)),
        settings: Arc::new(mochi_core::app_settings::AppSettings::new(settings)),
        search: Arc::new(mochi_core::search::SearchService::new(&f.root, index)),
        memory: None,
    };
    let services = Arc::new(RegistryServices::new(&f.root, registry::build(&tools)));
    let host = PluginHost::start(services, HostOptions::trust_all());
    assert!(
        wait_until(|| state(&host, "editor") == Some(PluginState::Active)),
        "{}",
        logs(&host, "editor")
    );
    let run = |command: &str| host.execute_command_wait(command, vec![], "test").unwrap();
    assert_eq!(
        run("editor.read")["ok"],
        json!("原文"),
        "{}",
        logs(&host, "editor")
    );
    // 清单声明了 workspace-write，但用户关闭了 AI 写入：插件同样不能写。
    let denied = run("editor.write");
    assert!(denied["error"].is_string(), "{denied}");
    assert_eq!(
        std::fs::read_to_string(f.root.join("note.md")).unwrap(),
        "原文"
    );
    // 插件自管理与模拟用户输入的工具无论声明什么权限都不可用。
    assert!(run("editor.manage")["error"]
        .as_str()
        .unwrap()
        .contains("不能调用"));
    assert!(run("editor.console")["error"]
        .as_str()
        .unwrap()
        .contains("不能调用"));
    host.shutdown();
}

#[test]
fn context_keys_drive_when_enablement_and_menus() {
    let f = Fixture::new("when");
    f.plugin(
        "ctx",
        json!({
            "activationEvents": ["onStartup"],
            "contributes": {
                "commands": [
                    {"id": "ctx.save", "title": "保存", "enablement": "editorOpen && resourceExtname == .md"},
                    {"id": "ctx.toggle", "title": "切换"},
                    {"id": "ctx.refresh", "title": "刷新"}
                ],
                "keybindings": [{"command": "ctx.toggle", "key": "Ctrl+Alt+T", "when": "!ctx.busy"}],
                "views": [{"id": "panel", "slot": "right-sidebar", "title": "面板", "when": "ctx.enabled"}],
                "menus": {
                    "editor/context": [
                        {"command": "ctx.save", "group": "1"},
                        {"command": "ctx.toggle", "when": "ctx.enabled", "group": "0"}
                    ],
                    "view/title": [{"command": "ctx.refresh", "when": "view == panel"}]
                }
            }
        }),
        &[(
            "main.js",
            r#"exports.activate = () => {
                mochi.commands.register('ctx.save', () => 'saved');
                mochi.commands.register('ctx.toggle', () => {
                    const next = !mochi.context.get('ctx.enabled');
                    mochi.context.set('enabled', next);
                    return { next, evaluated: mochi.context.evaluate('ctx.enabled && platform == windows') };
                });
                mochi.commands.register('ctx.refresh', () => null);
                mochi.ui.registerView('panel', () => mochi.ui.h('text', { text: 'x' }));
            };"#,
        )],
    );
    let host = f.start();
    assert!(wait_until(
        || state(&host, "ctx") == Some(PluginState::Active)
    ));
    let mut app = std::collections::BTreeMap::new();
    app.insert("platform".to_owned(), json!("windows"));
    app.insert("editorOpen".to_owned(), json!(false));
    app.insert("resourceExtname".to_owned(), json!(".md"));
    host.set_app_context(app.clone());

    // enablement 不成立：执行失败，菜单中也不出现。
    let err = host
        .execute_command_wait("ctx.save", vec![], "test")
        .unwrap_err();
    assert!(err.contains("不可用"), "{err}");
    let menu = |host: &PluginHost| -> Vec<String> {
        host.with_registry(|r| r.visible_menu("editor/context", &[]))
            .into_iter()
            .map(|m| m.command)
            .collect()
    };
    assert!(menu(&host).is_empty());

    app.insert("editorOpen".to_owned(), json!(true));
    host.set_app_context(app.clone());
    assert_eq!(
        host.execute_command_wait("ctx.save", vec![], "test")
            .unwrap(),
        json!("saved")
    );
    assert_eq!(menu(&host), ["ctx.save"]);

    // 插件设置自己的上下文键（自动加前缀），影响菜单与 when 求值；按分组排序。
    let out = host
        .execute_command_wait("ctx.toggle", vec![], "test")
        .unwrap();
    assert_eq!(out, json!({"next": true, "evaluated": true}));
    assert_eq!(menu(&host), ["ctx.toggle", "ctx.save"]);
    assert!(host.when("ctx.enabled", &[]));
    assert!(host.with_registry(|r| r.views.iter().all(|v| r.when(&v.contribution.when, &[]))));
    // view/title 的 view 键由调用方提供。
    let titles = |view: &str| {
        host.with_registry(|r| r.visible_menu("view/title", &[("view", json!(view))]))
            .len()
    };
    assert_eq!(titles("panel"), 1);
    assert_eq!(titles("other"), 0);
    assert!(host.with_registry(|r| r.keybindings.iter().all(|k| r.when(&k.when, &[]))));
    host.execute_command_wait("ctx.toggle", vec![], "test")
        .unwrap();
    assert!(!host.when("ctx.enabled", &[]));
    // 插件重新加载后它的上下文键被清除。
    host.execute_command_wait("ctx.toggle", vec![], "test")
        .unwrap();
    assert!(host.when("ctx.enabled", &[]));
    host.reload("ctx").unwrap();
    assert!(!host.when("ctx.enabled", &[]));
    host.shutdown();
}

#[test]
fn view_state_and_prompts_round_trip() {
    let f = Fixture::new("state");
    f.plugin(
        "form",
        json!({
            "activationEvents": ["onStartup"],
            "permissions": ["plugin-storage"],
            "contributes": {"views": [{"id": "main", "slot": "right-sidebar", "title": "表单"}]}
        }),
        &[(
            "main.js",
            r#"exports.activate = () => {
                const view = mochi.ui.registerView('main', {
                    render(state) {
                        return mochi.ui.h('column', null,
                            mochi.ui.h('input', { name: 'title', placeholder: '标题' }),
                            mochi.ui.h('text', { text: 'title=' + (state.title || '') }));
                    },
                    async onAction(action, value, state) {
                        if (action === 'save') mochi.storage.set('saved', { value, state });
                        if (action === 'ask') {
                            const name = await mochi.ui.showInputBox({ title: '名称', value: state.title });
                            const pick = await mochi.ui.showQuickPick([{ label: '甲', id: 1 }, '乙'], { placeholder: '选一个' });
                            const ok = await mochi.ui.showConfirm('确定？', { danger: true });
                            mochi.storage.set('answers', { name, pick, ok });
                        }
                    },
                });
                view.setState({ title: '初始' });
            };"#,
        )],
    );
    let host = f.start();
    assert!(wait_until(
        || state(&host, "form") == Some(PluginState::Active)
    ));
    let tree = || {
        host.with_registry(|r| r.views[0].tree.clone())
            .map(|t| t.to_string())
            .unwrap_or_default()
    };
    assert!(wait_until(|| tree().contains("title=初始")), "{}", tree());
    // 界面写入控件值（不经插件），动作携带完整状态，渲染读取最新状态。
    host.set_view_state("form", "main", "title", json!("新标题"));
    assert_eq!(host.view_state("form", "main"), json!({"title": "新标题"}));
    host.view_action("form", "main", "save", json!(7));
    let storage = storage::Storage::new(&f.root, "form");
    assert!(wait_until(|| storage.get("saved").unwrap() != Value::Null));
    assert_eq!(
        storage.get("saved").unwrap(),
        json!({"value": 7, "state": {"title": "新标题"}})
    );
    assert!(wait_until(|| tree().contains("title=新标题")));

    // 对话框：宿主发出 Prompt 请求，应用回答后兑现插件的 Promise。
    host.view_action("form", "main", "ask", Value::Null);
    let mut answered = Vec::new();
    assert!(wait_until(|| {
        for request in host.drain_requests() {
            if let UiRequest::Prompt {
                plugin,
                ticket,
                kind,
                options,
            } = request
            {
                let answer = match kind.as_str() {
                    "input" => {
                        assert_eq!(options["value"], "新标题");
                        json!("回答")
                    }
                    "pick" => {
                        assert_eq!(options["items"][1]["label"], "乙");
                        json!(0)
                    }
                    _ => {
                        assert_eq!(options["danger"], true);
                        json!(true)
                    }
                };
                answered.push(kind);
                host.resolve_prompt(&plugin, ticket, answer);
            }
        }
        storage.get("answers").unwrap() != Value::Null
    }));
    assert_eq!(answered, ["input", "pick", "confirm"]);
    assert_eq!(
        storage.get("answers").unwrap(),
        json!({"name": "回答", "pick": {"label": "甲", "id": 1}, "ok": true})
    );
    host.shutdown();
}

mod platform;

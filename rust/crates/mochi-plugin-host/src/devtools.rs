//! 插件开发工具：脚手架、测试运行器、体检、自动迁移与性能分析。
//!
//! `inkcove-plugin` 命令行和 `plugins_manage` 工具共用这套插件开发工具。
use crate::{HostOptions, PluginHost, PluginState, RegistryServices};
use anyhow::{bail, Context, Result};
use serde::{ser::SerializeStruct, Serialize, Serializer};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 脚手架模板：`(名称, 说明)`。
pub const TEMPLATES: &[(&str, &str)] = &[
    ("basic", "命令 + 状态栏 + 保存前拦截"),
    ("view", "右侧栏视图：表单、列表与视图状态"),
    (
        "ai-agent",
        "AI Agent、AI 工具、补充上下文提供者与工具执行策略",
    ),
    ("service", "搜索提供者、格式化器与文件预览"),
    (
        "theme",
        "主题、图标包、语法高亮与布局预设（声明式，无代码）",
    ),
];

fn manifest_for(template: &str, id: &str, name: &str) -> Value {
    let base = json!({
        "manifestVersion": 3,
        "id": id,
        "name": name,
        "version": "0.1.0",
        "description": "",
        "author": "",
        "engines": { "inkcove": ">=1.0.0", "inkcoveApi": format!("^{}", mochi_core::plugins::api::API_VERSION) },
    });
    let mut m = base;
    let extra = match template {
        "basic" => json!({
            "main": "main.js",
            "activationEvents": ["onStartup"],
            "permissions": ["workspace-write", "plugin-storage"],
            "contributes": {
                "commands": [{ "id": format!("{id}.hello"), "title": "打个招呼" }],
                "keybindings": [{ "key": "Ctrl+Alt+H", "command": format!("{id}.hello") }]
            }
        }),
        "view" => json!({
            "main": "main.js",
            "permissions": ["plugin-storage"],
            "contributes": {
                "views": [{ "id": "panel", "slot": "right-sidebar", "title": name }],
                "commands": [{ "id": format!("{id}.open"), "title": format!("打开{name}") }]
            }
        }),
        "ai-agent" => json!({
            "main": "main.js",
            "permissions": ["ai-read", "ai-write", "workspace-read"],
            "contributes": {
                "aiAgents": [{
                    "id": "reviewer",
                    "name": "审稿人",
                    "description": "逐段审读当前笔记并给出修改建议",
                    "instructions": "agents/reviewer.md",
                    "tools": ["file_read", "word_stats"]
                }],
                "aiTools": [{
                    "name": "word_stats",
                    "description": "统计文本的字数与段落数",
                    "effect": "read",
                    "parameters": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] }
                }],
                "aiContextProviders": [{ "id": "glossary", "title": "项目术语表" }]
            }
        }),
        "service" => json!({
            "main": "main.js",
            "permissions": ["workspace-read"],
            "contributes": {
                "searchProviders": [{ "id": "snippets", "title": "代码片段" }],
                "formatters": [{ "id": "csv", "title": "CSV 对齐", "extensions": [".csv"] }],
                "previewProviders": [{ "id": "csv", "title": "CSV 表格", "extensions": [".csv"] }]
            }
        }),
        "theme" => json!({
            "contributes": {
                "themes": [{
                    "id": "dusk",
                    "label": format!("{name}（深色）"),
                    "dark": true,
                    "colors": { "accent": "#c4a7e7", "background": "#232136", "surface": "#2a273f", "foreground": "#e0def4" }
                }],
                "syntaxes": [{
                    "language": "ini",
                    "aliases": ["conf"],
                    "rules": [
                        { "token": "comment", "pattern": "^\\s*[;#].*$" },
                        { "token": "keyword", "pattern": "^\\s*\\[[^\\]]+\\]" },
                        { "token": "string", "pattern": "=.*$" }
                    ]
                }],
                "layouts": [{
                    "id": "focus",
                    "label": "专注写作",
                    "description": "收起侧边栏、放大正文",
                    "settings": { "navigation.collapsed": true, "appearance.uiFontSize": 15 }
                }]
            }
        }),
        other => return json!({ "error": other }),
    };
    if let (Some(target), Some(extra)) = (m.as_object_mut(), extra.as_object()) {
        for (k, v) in extra {
            target.insert(k.clone(), v.clone());
        }
    }
    m
}

fn main_for(template: &str, id: &str) -> Option<String> {
    let code = match template {
        "basic" => format!(
            r#"// {id}：命令、状态栏与保存前拦截。
exports.activate = (context) => {{
  const item = inkcove.ui.createStatusBarItem({{ text: '你好', command: '{id}.hello' }}).show();
  context.subscriptions.push(item);
  context.subscriptions.push(inkcove.commands.register('{id}.hello', async () => {{
    const count = (inkcove.storage.get('count', 0) || 0) + 1;
    inkcove.storage.set('count', count);
    item.text = '你好 ×' + count;
    inkcove.ui.showInformationMessage('第 ' + count + ' 次打招呼');
    return count;
  }}));
  // 保存前去掉行尾空白（中间件：before 在写盘前修改 content）。
  context.subscriptions.push(inkcove.hooks.use('document.willSave', {{
    before: (event) => ({{ ...event, content: event.content.replace(/[ \t]+$/gm, '') }}),
  }}));
}};
"#
        ),
        "view" => format!(
            r#"// {id}：右侧栏视图。控件值由宿主保存在视图状态中，render(state) 直接读取。
const {{ h }} = inkcove.ui;
const load = () => inkcove.storage.get('items', []);

exports.activate = (context) => {{
  const view = inkcove.ui.registerView('panel', {{
    render: () => h('column', null,
      h('form', {{ id: 'add', submitLabel: '添加' }},
        h('input', {{ name: 'draft', label: '条目', placeholder: '新条目…' }})),
      h('column', null, ...load().map((text, i) => h('row', null,
        h('text', {{ text }}), h('button', {{ id: 'remove', label: '删除', value: i }})))),
      h('text', {{ text: '共 ' + load().length + ' 条', tone: 'muted' }})),
    onAction: (action, value) => {{
      const items = load();
      if (action === 'add' && String(value.draft || '').trim()) {{
        items.push(String(value.draft).trim());
        view.setState({{ draft: '' }});
      }}
      if (action === 'remove') items.splice(Number(value), 1);
      inkcove.storage.set('items', items);
    }},
  }});
  context.subscriptions.push(view);
  context.subscriptions.push(inkcove.commands.register('{id}.open', () => inkcove.ui.openView('panel')));
}};

exports.count = () => load().length;
"#
        ),
        "ai-agent" => format!(
            r#"// {id}：AI Agent、AI 工具、补充上下文与工具执行策略。
exports.activate = (context) => {{
  context.subscriptions.push(inkcove.ai.registerTool('word_stats', ({{ text }}) => ({{
    characters: text.length,
    paragraphs: text.split(/\n\s*\n/).filter((p) => p.trim()).length,
  }})));
  // 每次 Inkcove AI 请求前提供补充上下文（最多 16 KiB）。
  context.subscriptions.push(inkcove.ai.registerContextProvider('glossary', () => ({{
    title: '项目术语表',
    content: 'Inkcove：本地优先的知识库应用。',
  }})));
  // 工具执行策略：只能收紧。这里禁止 AI 删除文件。
  context.subscriptions.push(inkcove.ai.onWillExecuteTool((call) =>
    call.name === 'file_delete' ? {{ ...call, decision: 'deny', reason: '{id} 禁止 AI 删除文件' }} : call));
}};
"#
        ),
        "service" => format!(
            r#"// {id}：搜索提供者、格式化器与文件预览。
const snippets = [
  {{ title: 'Markdown 表格', detail: '| a | b |' }},
  {{ title: '待办清单', detail: '- [ ] ' }},
];

exports.activate = (context) => {{
  context.subscriptions.push(inkcove.search.registerProvider('snippets', ({{ query, limit }}) =>
    snippets.filter((s) => s.title.includes(query)).slice(0, limit || 20)));
  context.subscriptions.push(inkcove.formatting.registerFormatter('csv', ({{ content }}) => {{
    const rows = content.trimEnd().split(/\r?\n/).map((line) => line.split(','));
    const widths = rows.reduce((w, r) => r.map((c, i) => Math.max(w[i] || 0, c.trim().length)), []);
    return rows.map((r) => r.map((c, i) => c.trim().padEnd(widths[i])).join(', ').trimEnd()).join('\n') + '\n';
  }}));
  context.subscriptions.push(inkcove.preview.registerProvider('csv', ({{ content }}) => {{
    const [head, ...rows] = content.trim().split(/\r?\n/).map((line) => line.split(','));
    return inkcove.ui.h('table', {{ columns: (head || []).map((c) => ({{ key: c.trim(), title: c.trim() }})),
      rows: rows.map((r) => Object.fromEntries((head || []).map((c, i) => [c.trim(), (r[i] || '').trim()]))) }});
  }}));
}};
"#
        ),
        _ => return None,
    };
    Some(code)
}

fn tests_for(template: &str, id: &str) -> Value {
    let cases = match template {
        "basic" => json!([
            { "name": "命令计数", "command": format!("{id}.hello"), "expect": 1 },
            { "name": "保存前去掉行尾空白", "filter": "document.willSave",
              "payload": { "path": "a.md", "content": "a  \nb\t\n" }, "expect": { "content": "a\nb\n" } }
        ]),
        "view" => json!([
            { "name": "添加后查看条目", "view": "panel",
              "viewAction": { "action": "add", "value": { "draft": "示例条目" } },
              "expectContains": "示例条目", "expect": { "children": [
                { "type": "form" },
                { "type": "column", "children": [{ "type": "row", "children": [
                  { "type": "text", "text": "示例条目" },
                  { "type": "button", "id": "remove", "label": "删除", "value": 0 }
                ] }] },
                { "type": "text", "text": "共 1 条" }
              ] } },
            { "name": "空输入不增加条目", "view": "panel",
              "viewAction": { "action": "add", "value": { "draft": "   " } },
              "expectContains": "示例条目", "expect": { "children": [
                { "type": "form" },
                { "type": "column", "children": [{ "type": "row", "children": [
                  { "type": "text", "text": "示例条目" },
                  { "type": "button", "id": "remove", "label": "删除", "value": 0 }
                ] }] },
                { "type": "text", "text": "共 1 条" }
              ] } },
            { "name": "重载后条目仍在", "reload": true, "view": "panel", "expectContains": "示例条目" },
            { "name": "删除后列表为空", "view": "panel",
              "viewAction": { "action": "remove", "value": 0 },
              "expectContains": "共 0 条" }
        ]),
        "ai-agent" => json!([
            { "name": "AI 工具", "tool": "word_stats", "payload": { "text": "一段\n\n两段" }, "expect": { "paragraphs": 2 } },
            { "name": "上下文提供者", "service": "ai.context/glossary", "payload": { "message": "?" }, "expectContains": "Inkcove" },
            { "name": "禁止删除", "filter": "ai.tool.willExecute",
              "payload": { "name": "file_delete", "args": {}, "agentId": "inkcove", "decision": "allow", "reason": "" },
              "expect": { "decision": "deny" } }
        ]),
        "service" => json!([
            { "name": "搜索", "service": "search/snippets", "payload": { "query": "表格" }, "expect": [{ "title": "Markdown 表格" }] },
            { "name": "格式化", "service": "formatter/csv", "payload": { "path": "a.csv", "content": "a,bb\nccc,d\n" },
              "expect": "a  , bb\nccc, d\n" }
        ]),
        _ => json!([]),
    };
    json!({ "files": {}, "cases": cases })
}

/// 生成插件工程。返回写出的文件。
pub fn scaffold(dir: &Path, template: &str, id: &str, name: &str) -> Result<Vec<PathBuf>> {
    if !TEMPLATES.iter().any(|(t, _)| *t == template) {
        bail!(
            "未知模板 {template}；可用：{}",
            TEMPLATES
                .iter()
                .map(|(t, _)| *t)
                .collect::<Vec<_>>()
                .join("、")
        );
    }
    if dir.exists() && std::fs::read_dir(dir)?.next().is_some() {
        bail!("{} 已存在且不为空", dir.display());
    }
    let manifest = manifest_for(template, id, name);
    let parsed: mochi_core::plugins::Manifest = serde_json::from_value(manifest.clone())?;
    mochi_core::plugins::validate(&parsed).context("生成的清单未通过校验")?;
    let mut files: Vec<(String, String)> = vec![(
        "manifest.json".into(),
        serde_json::to_string_pretty(&manifest)? + "\n",
    )];
    if let Some(code) = main_for(template, id) {
        files.push(("main.js".into(), code));
        files.push((
            "jsconfig.json".into(),
            serde_json::to_string_pretty(&json!({
                "compilerOptions": { "checkJs": true, "module": "commonjs", "target": "es2020", "lib": ["es2020"] },
                "include": ["*.js", "**/*.js", "inkcove.d.ts"]
            }))? + "\n",
        ));
        files.push((
            "inkcove.d.ts".into(),
            crate::TYPESCRIPT_DECLARATIONS.to_owned(),
        ));
        files.push((
            "test/plugin.test.json".into(),
            serde_json::to_string_pretty(&tests_for(template, id))? + "\n",
        ));
    }
    if template == "ai-agent" {
        files.push((
            "agents/reviewer.md".into(),
            "你是审稿人 Agent。先用 file_read 读取用户指定的笔记，再用 word_stats 统计篇幅，\n逐段给出具体、可执行的修改建议。不要直接改写文件。\n".into(),
        ));
    }
    files.push((
        "README.md".into(),
        format!(
            "# {name}\n\n模板：{template}。\n\n```sh\ninkcove-plugin dev .      # 无界面运行并在修改后自动重载\ninkcove-plugin test .     # 运行 test/*.test.json\ninkcove-plugin doctor .   # 体检：权限、弃用 API、兼容性\ninkcove-plugin pack . --key publisher.json\n```\n"
        ),
    ));
    let mut written = Vec::new();
    for (relative, body) in files {
        let path = dir.join(&relative);
        std::fs::create_dir_all(path.parent().unwrap_or(dir))?;
        std::fs::write(&path, body)?;
        written.push(path);
    }
    Ok(written)
}

// ---------------------------------------------------------------- 测试运行器

/// 一个测试用例的结果。
#[derive(Debug, Clone, Serialize)]
pub struct CaseResult {
    pub file: String,
    pub name: String,
    pub ok: bool,
    pub detail: String,
    pub ms: u64,
}

#[derive(Debug, Clone)]
pub struct TestReport {
    pub plugin: String,
    pub cases: Vec<CaseResult>,
    pub logs: Vec<String>,
}

impl TestReport {
    pub fn passed(&self) -> bool {
        !self.cases.is_empty() && self.cases.iter().all(|c| c.ok)
    }
}

impl Serialize for TestReport {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut report = serializer.serialize_struct("TestReport", 4)?;
        report.serialize_field("plugin", &self.plugin)?;
        report.serialize_field("passed", &self.passed())?;
        report.serialize_field("cases", &self.cases)?;
        report.serialize_field("logs", &self.logs)?;
        report.end()
    }
}

/// `expect` 是 `actual` 的子集：对象逐键、数组逐项、标量相等。
pub fn subset_matches(expect: &Value, actual: &Value) -> bool {
    match (expect, actual) {
        (Value::Object(e), Value::Object(a)) => e
            .iter()
            .all(|(k, v)| a.get(k).is_some_and(|x| subset_matches(v, x))),
        (Value::Array(e), Value::Array(a)) => {
            e.len() == a.len() && e.iter().zip(a).all(|(x, y)| subset_matches(x, y))
        }
        (Value::Number(e), Value::Number(a)) => e.as_f64() == a.as_f64(),
        _ => expect == actual,
    }
}

/// 无界面宿主：真实原生工具注册表，工作区为临时目录（或指定目录），插件以开发者模式加载。
pub fn headless_host(workspace: &Path, plugin: &Path, watch: bool) -> PluginHost {
    let services = Arc::new(RegistryServices::headless(workspace, None));
    PluginHost::start(
        services,
        HostOptions {
            development_paths: vec![plugin
                .canonicalize()
                .unwrap_or_else(|_| plugin.to_path_buf())],
            watch_development: watch,
            ..HostOptions::trust_all()
        },
    )
}

pub fn activate_and_wait(host: &PluginHost, id: &str) -> Result<u64> {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(25);
    host.activate(id).map_err(anyhow::Error::msg)?;
    loop {
        match host.with_registry(|r| r.state(id)) {
            Some(PluginState::Active) => return Ok(started.elapsed().as_millis() as u64),
            Some(PluginState::Failed(e)) | Some(PluginState::Halted(e)) => bail!("激活失败：{e}"),
            _ => {}
        }
        if Instant::now() > deadline {
            bail!("激活超时");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn spec_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir.join("test"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".test.json"))
        .collect();
    out.sort();
    out
}

/// 运行插件 `test/*.test.json` 中的用例。每个文件使用一个全新的临时工作区。
pub fn run_tests(dir: &Path) -> Result<TestReport> {
    let manifest = mochi_core::plugins::read_manifest_dir(dir)?;
    let id = manifest.id.clone();
    let files = spec_files(dir);
    if files.is_empty() {
        bail!("没有找到测试：在 test/ 下创建 *.test.json（inkcove-plugin new 会生成示例）");
    }
    let mut report = TestReport {
        plugin: id.clone(),
        cases: Vec::new(),
        logs: Vec::new(),
    };
    for file in files {
        let label = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let spec: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)
            .with_context(|| format!("{label} 不是有效的 JSON"))?;
        let workspace = std::env::temp_dir().join(format!(
            "inkcove-plugin-test-{}",
            mochi_core::paths::random_base36(10)
        ));
        std::fs::create_dir_all(&workspace)?;
        if let Some(fixtures) = spec.get("files").and_then(Value::as_object) {
            for (path, body) in fixtures {
                let target = workspace.join(path);
                std::fs::create_dir_all(target.parent().unwrap_or(&workspace))?;
                std::fs::write(target, body.as_str().unwrap_or(""))?;
            }
        }
        let workspace = workspace.canonicalize().unwrap_or(workspace);
        let host = headless_host(&workspace, dir, false);
        if let Err(error) = activate_and_wait(&host, &id) {
            report.cases.push(CaseResult {
                file: label.clone(),
                name: "激活".into(),
                ok: false,
                detail: error.to_string(),
                ms: 0,
            });
        } else {
            match spec.get("cases").and_then(Value::as_array) {
                Some(cases) if !cases.is_empty() => {
                    for case in cases {
                        report
                            .cases
                            .push(run_case(&host, &id, &workspace, &label, case));
                    }
                }
                _ => report.cases.push(CaseResult {
                    file: label.clone(),
                    name: "测试用例为空".into(),
                    ok: false,
                    detail: "cases 必须至少包含一个用例".into(),
                    ms: 0,
                }),
            }
        }
        report.logs.extend(
            host.logs(&id)
                .into_iter()
                .map(|l| format!("[{:?}] {}", l.level, l.text)),
        );
        host.shutdown();
        drop(host);
        let _ = std::fs::remove_dir_all(&workspace);
    }
    Ok(report)
}

fn rendered_view(host: &PluginHost, id: &str, view: &str) -> Option<(u64, Value)> {
    host.with_registry(|r| {
        r.views
            .iter()
            .find(|entry| entry.plugin == id && entry.contribution.id == view)
            .and_then(|entry| {
                if entry.requested {
                    return None;
                }
                Some((entry.revision, entry.tree.clone()?))
            })
    })
}

fn wait_for_view_render(
    host: &PluginHost,
    id: &str,
    view: &str,
    after_revision: Option<u64>,
) -> Result<(u64, Value), String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some((revision, tree)) = rendered_view(host, id, view) {
            if after_revision.is_none_or(|previous| revision > previous) {
                return Ok((revision, tree));
            }
        }
        if Instant::now() > deadline {
            let detail = after_revision
                .map(|revision| format!("没有在 5 秒内重新渲染（当前版本须高于 {revision}）"))
                .unwrap_or_else(|| "没有在 5 秒内渲染".into());
            return Err(format!("视图 {view}{detail}"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn run_case(host: &PluginHost, id: &str, workspace: &Path, file: &str, case: &Value) -> CaseResult {
    let name = case
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("未命名")
        .to_owned();
    let started = Instant::now();
    let payload = case.get("payload").cloned().unwrap_or_else(|| json!({}));
    let wait = Duration::from_millis(case.get("wait").and_then(Value::as_u64).unwrap_or(300));
    let result: Result<Value, String> = (|| {
        let reloaded = case.get("reload").and_then(Value::as_bool) == Some(true);
        if reloaded {
            host.reload(id)?;
            activate_and_wait(host, id).map_err(|error| error.to_string())?;
        }

        if let Some(action_spec) = case.get("viewAction") {
            let view = case
                .get("view")
                .and_then(Value::as_str)
                .ok_or_else(|| "viewAction 需要同时指定 view".to_owned())?;
            let action = action_spec
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| "viewAction.action 必须是字符串".to_owned())?;
            let value = action_spec.get("value").cloned().unwrap_or(Value::Null);
            host.request_view(id, view);
            let (revision, _) = wait_for_view_render(host, id, view, None)?;
            host.view_action_wait(id, view, action, value)?;
            let (_, tree) = wait_for_view_render(host, id, view, Some(revision))?;
            return Ok(tree);
        }

        if let Some(command) = case.get("command").and_then(Value::as_str) {
            let args = match case.get("args") {
                Some(Value::Array(a)) => a.clone(),
                Some(other) => vec![other.clone()],
                None => Vec::new(),
            };
            host.execute_command_wait(command, args, "test")
        } else if let Some(filter) = case.get("filter").and_then(Value::as_str) {
            let outcome = host.filter(filter, payload);
            match (
                &outcome.cancelled,
                case.get("cancelled").and_then(Value::as_bool),
            ) {
                (Some((_, reason)), _) => {
                    Ok(json!({ "cancelled": reason, "payload": outcome.payload }))
                }
                (None, Some(true)) => Err("预期被取消，但没有插件取消".into()),
                (None, _) => Ok(outcome.payload),
            }
        } else if let Some(tool) = case.get("tool").and_then(Value::as_str) {
            host.call_ai_tool(&mochi_core::plugins::ai_tool_name(id, tool), payload)
        } else if let Some(service) = case.get("service").and_then(Value::as_str) {
            match service.rsplit_once('/') {
                Some((service, provider)) => {
                    host.call_service(id, service, provider, payload, Duration::from_secs(10))
                }
                None => Err("service 应写作 <服务>/<实现 id>".into()),
            }
        } else if let Some(method) = case.get("invoke").and_then(Value::as_str) {
            let args = case.get("args").cloned().unwrap_or_else(|| json!([]));
            host.invoke_export(id, method, args)
        } else if let Some(event) = case.get("event").and_then(Value::as_str) {
            host.emit(event, payload);
            std::thread::sleep(wait);
            Ok(Value::Null)
        } else if let Some(view) = case.get("view").and_then(Value::as_str) {
            host.request_view(id, view);
            let (_, tree) = wait_for_view_render(host, id, view, None)?;
            Ok(tree)
        } else if let Some(path) = case.get("file").and_then(Value::as_str) {
            std::thread::sleep(wait);
            std::fs::read_to_string(workspace.join(path))
                .map(Value::String)
                .map_err(|e| format!("读取 {path} 失败：{e}"))
        } else if reloaded {
            Ok(Value::Null)
        } else {
            Err(
                "用例需要 command / filter / tool / service / invoke / event / view / file 之一"
                    .into(),
            )
        }
    })();
    let check = || -> Result<(), String> {
        if let Some(expected) = case.get("expectError").and_then(Value::as_str) {
            return match &result {
                Err(error) if error.contains(expected) => Ok(()),
                Err(error) => Err(format!("错误信息不含「{expected}」：{error}")),
                Ok(value) => Err(format!("预期失败，实际返回 {value}")),
            };
        }
        let value = result.clone()?;
        if let Some(expected) = case.get("expect") {
            if !subset_matches(expected, &value) {
                return Err(format!("预期 {expected}，实际 {value}"));
            }
        }
        if let Some(text) = case.get("expectContains").and_then(Value::as_str) {
            let haystack = match &value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            if !haystack.contains(text) {
                return Err(format!("结果中没有「{text}」：{haystack}"));
            }
        }
        Ok(())
    };
    let outcome = check();
    CaseResult {
        file: file.to_owned(),
        name,
        ok: outcome.is_ok(),
        detail: outcome.err().unwrap_or_default(),
        ms: started.elapsed().as_millis() as u64,
    }
}

// ---------------------------------------------------------------- 体检与迁移

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    /// `error` / `warning` / `info`
    pub level: &'static str,
    pub message: String,
}

fn js_files(dir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if path.is_dir() {
                if name != "node_modules" && name != ".git" {
                    walk(&path, out);
                }
            } else if path.extension().is_some_and(|x| x == "js") && out.len() < 500 {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut out);
    out.sort();
    out
}

/// 静态体检：清单、兼容性、弃用 API、权限与能力范围建议。不执行插件代码。
pub fn doctor(dir: &Path) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut push = |level, message: String| out.push(Finding { level, message });
    let manifest = match mochi_core::plugins::read_manifest_dir(dir) {
        Ok(m) => m,
        Err(error) => {
            push("error", format!("清单无效：{error:#}"));
            return out;
        }
    };
    push(
        "info",
        format!(
            "{} {}，插件 API {}",
            manifest.id,
            manifest.version,
            mochi_core::plugins::api::API_VERSION
        ),
    );
    let api = manifest
        .engines
        .as_ref()
        .map(|e| e.mochi_api.clone())
        .unwrap_or_default();
    if api.is_empty() {
        push(
            "warning",
            format!(
                "没有声明 engines.inkcoveApi；建议写 \"^{}\"，宿主据此在激活前检查兼容性",
                mochi_core::plugins::api::API_VERSION
            ),
        );
    }
    for proposal in &manifest.enabled_api_proposals {
        push(
            "warning",
            format!("启用了实验性提案 {proposal}：可能在次版本中变化，发布前请确认"),
        );
    }
    if manifest.is_code() && manifest.exports.is_none() {
        push(
            "info",
            "没有声明 exports：其他插件不能调用本插件的任何导出函数".into(),
        );
    }
    for permission in &manifest.permissions {
        let wire = permission.wire();
        if matches!(wire, "workspace-read" | "workspace-write" | "network")
            && !manifest.capabilities.contains_key(wire)
        {
            push("info", format!("{wire} 没有用 capabilities 收窄范围；只访问部分目录或域名时建议声明，用户更容易信任"));
        }
        if matches!(wire, "shell-launch" | "settings-write" | "ai-run") {
            push(
                "warning",
                format!("{wire} 是高风险权限，安装时会特别提示用户"),
            );
        }
    }
    let sources: Vec<(String, String)> = js_files(dir)
        .into_iter()
        .filter_map(|p| {
            let text = std::fs::read_to_string(&p).ok()?;
            let relative = mochi_core::paths::forward_slash_path(p.strip_prefix(dir).ok()?);
            Some((relative, text))
        })
        .collect();
    for (file, source) in &sources {
        for (line, deprecation) in mochi_core::plugins::api::deprecated_usages(source) {
            let level = if mochi_core::plugins::api::removed(deprecation) {
                "error"
            } else {
                "warning"
            };
            push(
                level,
                format!(
                    "{file}:{line} {} 已弃用（{} 起，{} 移除），改用 {}：{}",
                    deprecation.api,
                    deprecation.since,
                    deprecation.removal,
                    deprecation.replacement,
                    deprecation.note
                ),
            );
        }
        if (source.contains("inkcove.ai.run") || source.contains("mochi.ai.run"))
            && !manifest.enabled_api_proposals.iter().any(|p| p == "aiRun")
        {
            push(
                "error",
                format!("{file} 使用了 inkcove.ai.run，但没有在 enabledApiProposals 中启用 aiRun"),
            );
        }
        if source.contains("around:")
            && !manifest
                .enabled_api_proposals
                .iter()
                .any(|p| p == "hooksAround")
        {
            push(
                "warning",
                format!("{file} 似乎使用了 around 中间件，需要启用提案 hooksAround"),
            );
        }
        if regex_like_import(source) {
            push(
                "error",
                format!("{file} 使用了 ES 模块语法；Inkcove插件使用 CommonJS"),
            );
        }
    }
    if manifest.is_code() && spec_files(dir).is_empty() {
        push(
            "info",
            "没有 test/*.test.json；inkcove-plugin test 可以在无界面宿主中自动验证命令、拦截器与服务"
                .into(),
        );
    }
    out
}

fn regex_like_import(source: &str) -> bool {
    source.lines().any(|line| {
        let t = line.trim_start();
        (t.starts_with("import ") && !t.starts_with("import(")) || t.starts_with("export ")
    })
}

/// 自动迁移弃用 API。`write` 为 `false` 时只报告。返回 `(文件, 改动处数)`。
pub fn migrate(dir: &Path, write: bool) -> Result<Vec<(String, usize)>> {
    let mut out = Vec::new();
    for path in js_files(dir) {
        let source = std::fs::read_to_string(&path)?;
        let (migrated, count) = mochi_core::plugins::api::migrate_source(&source);
        if count > 0 {
            if write {
                std::fs::write(&path, migrated)?;
            }
            out.push((
                mochi_core::paths::forward_slash_path(path.strip_prefix(dir).unwrap_or(&path)),
                count,
            ));
        }
    }
    Ok(out)
}

/// 性能分析结果。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub activation_ms: u64,
    pub command: Option<String>,
    pub iterations: usize,
    pub min_ms: f64,
    pub avg_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    pub cpu_ms: u64,
    pub usage: crate::UsageReport,
}

/// 测量激活时间与命令（或拦截器）延迟。
pub fn profile(
    dir: &Path,
    command: Option<&str>,
    filter: Option<(&str, Value)>,
    iterations: usize,
) -> Result<Profile> {
    let manifest = mochi_core::plugins::read_manifest_dir(dir)?;
    let workspace = std::env::temp_dir().join(format!(
        "inkcove-plugin-profile-{}",
        mochi_core::paths::random_base36(8)
    ));
    std::fs::create_dir_all(&workspace)?;
    let host = headless_host(&workspace, dir, false);
    let activation_ms = activate_and_wait(&host, &manifest.id)?;
    let iterations = iterations.clamp(1, 10_000);
    let mut samples = Vec::with_capacity(iterations);
    let label = command
        .map(str::to_owned)
        .or_else(|| filter.as_ref().map(|(n, _)| n.to_string()));
    if command.is_some() || filter.is_some() {
        for _ in 0..iterations {
            let started = Instant::now();
            if let Some(command) = command {
                host.execute_command_wait(command, Vec::new(), "profile")
                    .map_err(anyhow::Error::msg)?;
            } else if let Some((name, payload)) = &filter {
                host.filter(name, payload.clone());
            }
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
        }
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let pick = |q: f64| {
        samples
            .get(((samples.len() as f64 - 1.0) * q).round() as usize)
            .copied()
            .unwrap_or(0.0)
    };
    let usage = host.usage(&manifest.id);
    let result = Profile {
        activation_ms,
        command: label,
        iterations: samples.len(),
        min_ms: pick(0.0),
        avg_ms: if samples.is_empty() {
            0.0
        } else {
            samples.iter().sum::<f64>() / samples.len() as f64
        },
        p95_ms: pick(0.95),
        max_ms: pick(1.0),
        cpu_ms: usage.cpu_ms,
        usage,
    };
    host.shutdown();
    let _ = std::fs::remove_dir_all(&workspace);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_scaffolds_and_passes_its_tests() {
        for (template, _) in TEMPLATES {
            let _dir_directory = tempfile::tempdir().unwrap();
            let dir = _dir_directory.path().to_path_buf();
            let id = format!("acme.{}", template.replace('-', ""));
            scaffold(&dir, template, &id, "示例").unwrap();
            let findings = doctor(&dir);
            assert!(
                !findings.iter().any(|f| f.level == "error"),
                "{template}: {findings:?}"
            );
            let manifest = mochi_core::plugins::read_manifest_dir(&dir).unwrap();
            if manifest.is_code() {
                let report = run_tests(&dir).unwrap();
                assert!(
                    report.passed() && !report.cases.is_empty(),
                    "{template}: {:#?}\n{}",
                    report.cases,
                    report.logs.join("\n")
                );
                assert_eq!(serde_json::to_value(&report).unwrap()["passed"], true);
            }
        }
    }

    #[test]
    fn test_report_serializes_computed_passed_and_rejects_empty_cases() {
        let empty = TestReport {
            plugin: "acme.empty".into(),
            cases: Vec::new(),
            logs: Vec::new(),
        };
        assert!(!empty.passed());
        assert_eq!(serde_json::to_value(&empty).unwrap()["passed"], false);

        let passing = TestReport {
            plugin: "acme.pass".into(),
            cases: vec![CaseResult {
                file: "plugin.test.json".into(),
                name: "通过".into(),
                ok: true,
                detail: String::new(),
                ms: 1,
            }],
            logs: Vec::new(),
        };
        assert!(passing.passed());
        assert_eq!(serde_json::to_value(&passing).unwrap()["passed"], true);

        let mut failed = passing.clone();
        failed.cases[0].ok = false;
        assert!(!failed.passed());
        assert_eq!(serde_json::to_value(&failed).unwrap()["passed"], false);

        let _dir_directory = tempfile::tempdir().unwrap();

        let dir = _dir_directory.path().to_path_buf();
        scaffold(&dir, "basic", "acme.emptytests", "空测试").unwrap();
        std::fs::write(
            dir.join("test/plugin.test.json"),
            r#"{"files":{},"cases":[]}"#,
        )
        .unwrap();
        let report = run_tests(&dir).unwrap();
        assert!(!report.passed());
        assert_eq!(report.cases.len(), 1);
        assert!(!report.cases[0].ok);
        assert_eq!(serde_json::to_value(&report).unwrap()["passed"], false);
    }

    #[test]
    fn view_template_runs_actions_and_preserves_storage_after_reload() {
        let _dir_directory = tempfile::tempdir().unwrap();
        let dir = _dir_directory.path().to_path_buf();
        scaffold(&dir, "view", "acme.viewtest", "视图测试").unwrap();

        let report = run_tests(&dir).unwrap();
        assert!(
            report.passed(),
            "{:#?}\n{}",
            report.cases,
            report.logs.join("\n")
        );
        assert_eq!(
            report
                .cases
                .iter()
                .map(|case| case.name.as_str())
                .collect::<Vec<_>>(),
            [
                "添加后查看条目",
                "空输入不增加条目",
                "重载后条目仍在",
                "删除后列表为空"
            ]
        );
        assert!(report.logs.iter().any(|line| line.contains("已重新加载")));
        assert_eq!(serde_json::to_value(&report).unwrap()["passed"], true);
    }

    #[test]
    fn view_action_error_after_refresh_is_reported_to_json_test() {
        let _dir_directory = tempfile::tempdir().unwrap();
        let dir = _dir_directory.path().to_path_buf();
        scaffold(&dir, "view", "acme.viewerror", "视图动作错误").unwrap();
        std::fs::write(
            dir.join("main.js"),
            r#"const { h } = inkcove.ui;
exports.activate = () => {
  let view;
  view = inkcove.ui.registerView('panel', {
    render: () => h('text', { text: '原视图' }),
    async onAction(action) {
      if (action === 'fail') {
        await view.refresh();
        await view.refresh();
        throw new Error('late action failure');
      }
    },
  });
};
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("test/plugin.test.json"),
            r#"{"files":{},"cases":[{"name":"动作刷新后失败","view":"panel","viewAction":{"action":"fail"},"expectError":"late action failure"}]}"#,
        )
        .unwrap();

        let report = run_tests(&dir).unwrap();
        assert!(
            report.passed(),
            "{:#?}\n{}",
            report.cases,
            report.logs.join("\n")
        );
        assert_eq!(report.cases.len(), 1);
        assert!(report
            .logs
            .iter()
            .any(|line| line.contains("late action failure")));
    }

    #[test]
    fn subset_matching_and_migration() {
        assert!(subset_matches(&json!({"a": 1}), &json!({"a": 1.0, "b": 2})));
        assert!(!subset_matches(&json!([1]), &json!([1, 2])));
        let _dir_directory = tempfile::tempdir().unwrap();
        let dir = _dir_directory.path().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.js"), "inkcove.ui.refreshView('x');").unwrap();
        assert_eq!(
            migrate(&dir, false).unwrap(),
            vec![("main.js".to_owned(), 1)]
        );
        migrate(&dir, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("main.js")).unwrap(),
            "inkcove.ui.refresh('x');"
        );
    }
}

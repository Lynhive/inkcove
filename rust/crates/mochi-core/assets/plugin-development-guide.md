# 插件创作

把用户要的插件做成可操作、能保存数据的功能。使用 CommonJS `main.js` 编写逻辑，通过 `inkcove.ui.registerView` 实现交互，通过 `inkcove.storage` 持久保存数据。清单格式和接口参数从当前宿主的开发参考中获取。

## 当前 API 与交付目标

- 开始或接续旧会话时，先调用 `plugins_manage` `action:"guide"`。结果中的 `hostVersion`、`apiVersion`、`capabilities` 来自当前安装程序；旧工作区文档、历史工具说明和过去回复的能力结论不能代表当前宿主。
- `guide` 的 `data.topic` 可取 `overview`、`manifest`、`views`、`api`、`tests`、`example`、`workflow`。需要完整实例时用 `data:{"topic":"example","example":"reading-board"}`；也可读 `task-board`、`word-count`。参考与代码随程序返回，无需用户寻找源码目录或模板。
- 用户要求可交互插件时使用代码插件；明确要求维护已有静态展示时沿用指定格式。需求确认后保持用户目标，不能自行换成静态说明卡片、不能保存状态的文档演示或另一种产品。
- 将核心目标落实为可操作行为和可验证结果。例如英语复习插件需要词条管理、实际日期计算的到期队列、记得/忘了推进复习状态，以及关闭重开后保留进度。示例词、固定日期或内存数组只能作测试数据，不能代替业务实现。
- 区分业务数据和临时界面状态：记录、复习进度、设置写入 `inkcove.storage`；输入草稿、当前筛选等用视图 `setState`。写入后重载验证，不能仅凭一次渲染就宣称完成。
- 插件界面只放必要的标题、控件和业务内容。算法说明、开发过程、能力边界与验证记录留在开发文档，不塞进界面，不用长篇解释替代缺失功能。

## 工作流程

1. 根据用户目标确定触发时机（钩子）、入口（命令 / 状态栏 / 视图 / AI 工具）和所需数据（权限）。需求足够时直接生成工程；常规实现细节自行选择，仅在缺少影响结果的关键信息时询问。插件 API 以本指南及工具实际返回为准。
2. 在用户指定的工程目录生成工程；未指定时使用当前工作区的开发文件夹，先查询实际路径，不写进 `.mochi/plugins`。调用 `plugins_manage` `action:"scaffold"` `data.path` `data.template`（`basic` / `view` / `ai-agent` / `service` / `theme`）`data.id` `data.name`，再用 `file_write` 修改 `manifest.json`、`main.js`（以及 `lib/*.js`、Skill、`test/*.test.json`）。
   写完先 `action:"validate"` `data.path` 校验清单，`action:"doctor"` `data.path` 检查弃用 API、未登记的贡献与权限问题。
3. `plugins_manage` `action:"develop"` `data.path:"<工程绝对路径>"`：加入开发者目录，免信任加载并自动热重载（需要用户允许“执行命令”）。
4. `plugins_manage` `action:"runtime"` 看状态（`active` / `failed` / `halted`…），`action:"logs"` `id` 看 console 输出与错误堆栈。
5. `plugins_manage` `action:"run"` `data.command` `data.args` 执行命令验证，然后看 logs。修改文件后约 1.5 秒自动重载，重复 4–5 直到没有错误。
   为关键行为写 `test/*.test.json`（用 `guide data.topic:"tests"` 读当前格式），用 `action:"test"` `data.path` 在临时工作区中运行，覆盖表单动作、状态更新、重载后的持久化和错误输入。`status:"completed"` 只表示任务结束；必须检查 `result.passed:true`、实际用例与 logs，失败则修复后重测。旧插件用 `action:"migrate"` `data.path` 预览弃用 API 的改写，`data.write:true` 写回。
6. 用户要求安装时，直接调用 `plugins_manage` `action:"install"` `path:"<工程目录或 ZIP 文件>"`，按返回的任务 ID 查询 `action:"status"` 至完成。需要分发包时用 `action:"package"` 打包 ZIP。用户明确要求运行该插件时可调用 `action:"trust"`，再查询运行状态和实际入口。

纯声明式主题或用户指定的静态展示以清单校验、资源完整性和实际加载效果验收，执行与交互测试针对包含代码的插件。

工具未披露时先加载对应 Skill；路径或清单错误按具体原因修复后继续。只有工具明确返回权限不足或 pending 时才处理授权，不把缺文件、路径类型错误或旧版开发说明当成无权完成任务。

交付时简短说明已实现功能、打开入口和验证结果。安装成功与业务可用分别核验；若遇到阻断，指出具体工具、操作和错误，并继续完成其余可完成部分，不反复请求已经给出的需求确认。

## 清单模板

```json
{
  "manifestVersion": 3,
  "id": "author.plugin-name",
  "name": "显示名",
  "version": "1.0.0",
  "description": "一句话说明",
  "main": "main.js",
  "engines": { "inkcove": ">=1.4.0" },
  "activationEvents": [],
  "permissions": [],
  "contributes": {
    "commands": [{ "id": "author.plugin-name.doThing", "title": "做某事", "category": "分组" }],
    "keybindings": [{ "command": "author.plugin-name.doThing", "key": "Ctrl+Alt+D" }],
    "views": [{ "id": "panel", "slot": "right-sidebar", "title": "面板" }],
    "configuration": [{ "key": "enabled", "type": "boolean", "default": true, "title": "启用" }],
    "aiTools": [{ "name": "my_tool", "description": "何时用、返回什么", "effect": "read",
                  "parameters": { "type": "object", "properties": {} } }],
    "aiSkills": [{ "file": "skills/guide.md" }]
  }
}
```

硬性规则（违反会校验失败）：

- `id`：ASCII 字母、数字、`.`、`_`、`-`。命令 ID 必须以 `<id>.` 开头。
- 声明了 commands / views / aiTools 就必须有 `main`；每个声明的命令和 AI 工具都要在 `activate` 中登记。
- 快捷键必须含 Ctrl 或 Alt，且指向本插件声明的命令。
- 视图 `slot`：`right-sidebar`、`navigation`、`sidebar`（不能是 `editor-toolbar`）。
- 配置 `type`：`boolean` / `number` / `string` / `enum`（`enum` 用 `options`）。
- AI 工具：`name` 为 `[a-z0-9_]` ≤ 40；`parameters.type` 必须是 `object`；`effect` 为 `read` 或 `write`；需要 `ai-write` 权限。
- `limits`：`memoryMb` 8–256（默认 48），`timeoutMs` 100–30000（默认 3000）。

激活事件：`onStartup` / `*`（启动即激活）、`onCommand:<id>`、`onView:<id>`、`onAiTool:<name>`（声明的贡献点自动包含）、`onEvent:<模式>`、`onHook:<拦截钩子>`（启动激活以便登记拦截器）。没有贡献点也没有激活事件时启动激活。优先懒激活。

## 权限

| 权限 | 允许 |
| --- | --- |
| `workspace-read` | 读文件 / 文件夹 / 搜索 / 活动文档；`document.*`、`file.*` 事件；`ui.openFile` |
| `workspace-write` | 写入 / 创建 / 删除 / 重命名；`document.willSave` 拦截器；`ui.insertText` |
| `plugin-storage` | `inkcove.storage` |
| `network` | `inkcove.fetch` 与联网的原生工具 |
| `shell-launch` | 执行外部命令的原生工具 |
| `ai-read` | `ai.messageSent`、`ai.responseCompleted`、`ai.tool.executed` 事件；AI 上下文提供者 |
| `ai-write` | 贡献 AI 工具与模型服务；`ai.willSendMessage`、`ai.willSelectModel`、`ai.tool.willExecute`、`ai.responseWillComplete` 拦截器 |
| `settings-write` | `inkcove.settings.update` |
| `ai-run` | `inkcove.ai.run` 无界面运行 Agent（还要 `"enabledApiProposals": ["aiRun"]`） |

能力范围（`capabilities`）把权限收窄到路径或域名，例如 `"capabilities": { "workspace-write": ["日记/**"], "network": ["api.example.com"] }`；能收窄就收窄。允许其他插件调用的函数必须列在清单 `exports` 中。用户可以随时撤销单项权限，代码要能处理“权限已被撤销”的错误。每分钟预算：工具 600 次、网络 120 次 / 64 MiB、`ai.run` 6 次；脚本 CPU 60 秒内最多 30 秒。

只申请需要的权限。插件写文件同样受用户的 AI 文件夹权限约束，可能返回待批准提案。

## 钩子

事件（`inkcove.events.on(name, (payload, name) => …)`，支持 `前缀.*` 与 `*`）与中间件（`inkcove.hooks.use(name, { before(payload, ctx), after(payload, ctx), onError(err, payload, ctx), priority })`；`around(payload, next, ctx)` 需要提案 `hooksAround`）。载荷中 `*` 字段可被修改。`inkcove.hooks.intercept` 已弃用，新代码一律用 `use`。

| 钩子 | 类型 | 权限 | 载荷 |
| --- | --- | --- | --- |
| `workspace.opened` | event | — | `root: string` |
| `workspace.willClose` | event | — | `root: string` |
| `document.opened` | event | workspace-read | `path: string, title: string` |
| `document.closed` | event | workspace-read | `path: string` |
| `document.activated` | event | workspace-read | `path: string \| null, title: string` |
| `document.willSave` | filter（不可取消） | workspace-write | `path: string, *content: string` |
| `document.saved` | event | workspace-read | `path: string` |
| `file.created` | event | workspace-read | `path: string, directory: boolean` |
| `file.changed` | event | workspace-read | `path: string` |
| `file.deleted` | event | workspace-read | `path: string, directory: boolean` |
| `file.renamed` | event | workspace-read | `oldPath: string, path: string, directory: boolean` |
| `settings.changed` | event | — | `revision: number` |
| `command.willExecute` | filter（可取消） | — | `id: string, args: any, source: string` |
| `command.executed` | event | — | `id: string, source: string` |
| `ai.willSendMessage` | filter（可取消） | ai-write | `*text: string, sessionId: string \| null` |
| `ai.messageSent` | event | ai-read | `text: string, sessionId: string \| null` |
| `ai.responseCompleted` | event | ai-read | `text: string, sessionId: string \| null, finishReason: string` |
| `ai.willSelectModel` | filter（不可取消） | ai-write | `*provider: string, *model: string, agentId: string, message: string` |
| `ai.tool.willExecute` | filter（不可取消） | ai-write | `name: string, args: object, agentId: string, *decision: string, *reason: string` |
| `ai.tool.executed` | event | ai-read | `name: string, agentId: string, ok: boolean, durationMs: number` |
| `ai.responseWillComplete` | filter（不可取消） | ai-write | `*content: string, sessionId: string \| null, agentId: string` |
| `navigation.changed` | event | — | `mainView: string, path: string \| null` |
| `window.focusChanged` | event | — | `focused: boolean` |
| `search.willQuery` | filter（不可取消） | workspace-read | `*query: string, scope: string` |
| `search.performed` | event | workspace-read | `query: string, results: number` |
| `notification.willShow` | filter（可取消） | — | `*message: string, level: string, source: string` |
| `terminal.commandExecuted` | event | shell-launch | `command: string, exitCode: number \| null, cwd: string` |
| `schedule.changed` | event | workspace-read | `source: string` |
| `workflow.runCompleted` | event | — | `workflowId: string, runId: string, status: string` |
| `hook.failed` | event | — | `hook: string, plugin: string, error: string` |

拦截器规则：每个 250 ms、整条链 1200 ms；**不能**调用 `tools.call`、`fetch`、`commands.execute`、`plugins.invoke`、`ui.openFile/openView/insertText`（会立即报错）；只做快速纯计算；就地修改 payload 或返回新对象；`ctx.cancel(reason)` 只对可取消钩子有效。插件自己发起的动作不触发自己的拦截器。

自定义事件：`inkcove.events.emit('<id>.名称', payload)`，名称必须以插件 id 开头，载荷 ≤ 1 MiB。

## API 速查

```js
exports.activate = async (context, mochi) => { context.subscriptions.push(/* Disposable */); };
exports.deactivate = async () => {};

inkcove.plugin                // { id, name, version, path, dataPath }
inkcove.commands.register(id, fn, { title?, category? })      inkcove.commands.execute(id, ...args) → Promise
inkcove.commands.list()
// 内置命令：inkcove.newFile newFolder newLinkFile newBase toggleSidebar toggleSourceMode splitRight
//          splitDown paneAi nextPane closeSplit quickOpen globalSearch toggleAiPanel versionHistory settings save formatDocument
inkcove.ui.showInformationMessage(t) / showWarningMessage / showErrorMessage
inkcove.ui.createStatusBarItem({ id, text, tooltip, command, alignment:'left'|'right', priority }).show()  // 赋值 item.text 即更新
inkcove.ui.registerView(id, { render(state) → 节点树, onAction(action, value, state) })  → { state, setState(patch, {replace}), refresh(), dispose() }
inkcove.ui.showInputBox({ title, prompt, placeholder, value }) → string|undefined   showQuickPick(items, { placeholder }) → 原始项|undefined
inkcove.ui.showConfirm(message, { title, confirmLabel, cancelLabel, danger }) → boolean
inkcove.context.set(key, value)  // 自动加 <插件 id>. 前缀   get(key)   evaluate(whenExpression) → boolean
inkcove.ui.openView(id)  inkcove.ui.openFile(path)  inkcove.ui.insertText(text)  inkcove.ui.h(type, props, ...children)
inkcove.workspace.root  readFile(p)  writeFile(p, c, { overwrite })  createFile(p, c)  list(p?) → { path, children }
inkcove.workspace.createFolder(p)  deleteFile(p)  deleteFolder(p)  rename(p, newP)  search(query)
inkcove.workspace.onDidCreateFile / onDidChangeFile / onDidDeleteFile / onDidRenameFile
inkcove.documents.active() → { path, title, content, … }   onDidOpen / onDidClose / onDidActivate / onDidSave / onWillSave
inkcove.tools.call(name, args) → data      inkcove.tools.list()   // 与 Inkcove AI 相同的原生工具
inkcove.settings.get(key)  update(key, value)  list(category?)  onDidChange
inkcove.storage.get(key, fallback)  set(key, value)  delete(key)  keys()       // 同步，≤ 4 MiB
inkcove.config.get(key)  all()  set(key, value)
inkcove.fetch(url, { method, headers, body, timeoutMs }) → { ok, status, headers, text(), json() }
inkcove.ai.registerTool(name, async (args) => result)  onWillSendMessage  onDidSendMessage  onDidCompleteResponse
inkcove.ai.onWillSelectModel(p => { p.provider = 'plugin:<id>/<服务>'; p.model = '…' })   onWillExecuteTool(p => { p.decision = 'deny'|'ask'; p.reason })
inkcove.ai.onDidExecuteTool  onWillCompleteResponse(p => { p.content = … })
inkcove.ai.registerContextProvider(id, ({ message, path }) => string | { title, content } | null)     // 清单 aiContextProviders
inkcove.ai.registerModelProvider(id, async ({ model, messages, tools }) => ({ content, toolCalls? }))  // 清单 aiModelProviders
inkcove.ai.agents()   await inkcove.ai.run({ agent:'plugin:<id>/<agent>', prompt, tools, maxTurns }) → { content, finishReason, toolCalls, usage }
inkcove.workflows.registerNode(id, async ({ input, config, runId }) => output)          // 清单 workflowNodes
inkcove.search.registerProvider(id, ({ query, limit }) => [{ title, detail, path, line }])  // 清单 searchProviders
inkcove.preview.registerProvider(id, ({ path, content }) => 视图节点)                      // 清单 previewProviders
inkcove.formatting.registerFormatter(id, ({ path, content }) => 新全文)                  // 清单 formatters；命令 inkcove.formatDocument
inkcove.services.register(service, id, impl)   inkcove.audit.list(limit)   inkcove.api.version / proposals   inkcove.ui.refresh(viewId)
inkcove.plugins.list()  inkcove.plugins.invoke(id, exportedFn, ...args)  // 调用期间对方只能使用双方都有的权限
inkcove.assets.readText(relativePath)
console.log/info/warn/error   setTimeout/setInterval/clearTimeout/clearInterval   require('./相对路径')
```

所有 `register*` / `on*` / `intercept` 返回 Disposable，放进 `context.subscriptions`。参数和返回值经 JSON 传递。

`inkcove.tools.call` 可以调用 Inkcove AI 的几乎所有原生工具（日程、多维表格、Git、模板、导出、搜索等，参数与 AI 使用的完全一致），以下除外：`skill_list`、`skill_load`、`agent_plan`、`agenda_apply_change`、`console_input`、`plugins_manage`、`marketplace_manage`、`agent_definitions_manage`、`updates_manage`、`workspace_transfer`、`console_workspace`、`plugin__*`。

## 扩展平台 2.0 贡献点

清单 `contributes` 还可以声明（都需要对应的代码登记，外观类除外）：

- `aiAgents`：`{ id, name, description, instructions（文字或包内 .md）, tools, skills, modelProvider, model, maxTurns }`，出现在 AI 面板的 Agent 选择器中，id 为 `plugin:<插件 id>/<agent id>`。
- `aiContextProviders` / `searchProviders`：`{ id, title, description }`；`aiModelProviders`：`{ id, name, models }`；`workflowNodes`：`{ id, title, inputs, config }`；`previewProviders` / `formatters`：`{ id, title, extensions: [".csv"] }`。
- 外观（纯数据，无需代码与权限）：`themes`（`{ id, label, dark, colors: { 令牌: "#rrggbb" } }`，令牌 background foreground muted surface surfaceMuted surfaceElevated border accent accentForeground danger warning navigationBackground sidebarBackground mainBackground aiPanelBackground）、`iconPacks`（`{ id, label, icons: { 图标名: "icons/x.svg" } }`）、`syntaxes`（`{ language, aliases, rules: [{ token, pattern }] }`）、`layouts`（`{ id, label, description, settings }`，只能改 `appearance.` `chrome.` `layout.` `navigation.` 开头的设置）。

清单顶层：`"engines": { "inkcoveApi": "^1.2.0" }`、`"enabledApiProposals": [...]`、`"capabilities": {...}`、`"exports": [...]`。

## 视图节点

展示：`column{children}`、`section{title, children}`、`row{children}`、`text{text, style: title|heading|body|caption|code, tone: default|muted|accent|success|warning|danger}`、`badge{text, tone}`、`button{id, label, variant: primary|secondary|danger, value, disabled}`、`list{items:[{id, label, description, badge, value}]}`、`keyValue{items:[{key, value}]}`、`progress{value 0–1, label}`、`divider`。

控件（值存在视图状态的 `name` 键里，界面直接更新并重绘，不经插件）：`input{name, label, placeholder, value, multiline, rows, id}`（回车 → 有 id 时 onAction(id, 文字)，否则提交表单）、`checkbox|toggle{name, label, checked, id}`、`select{name, label, options:[字符串|{value,label}], value, id}`、`form{id, submitLabel, children}`（提交 → onAction(id, {name: 值…})）、`tabs{name, tabs:[{id, label, children}]}`、`table{columns:[{key,title,width}], rows, name, sortable, rowAction}`（行点击 → onAction(rowAction, row.value ?? 行号)）、`tree{name, items:[{id,label,description,value,expanded,children}], action}`。带 id 的控件在值变化时也触发 onAction(id, 新值, state)。

点击 button 或带 id 的 list 项 → `onAction(id, value, state)`，完成后自动重新 render。视图树 ≤ 256 KiB、≤ 2000 节点、≤ 12 层。需要用户输入时优先用 form + input，一次性问题用 showInputBox / showQuickPick / showConfirm。

## 上下文键、when 与菜单

清单字段：命令 `enablement`、快捷键 `when`、视图 `when`，以及 `contributes.menus`：`commandPalette`（`"when": "false"` 隐藏命令）、`editor/context`（参数 `{ path }`）、`explorer/context`（参数 `{ path, directory }`）、`view/title`（视图顶部按钮，`when: "view == <视图 id>"`，参数 `{ view }`）。菜单项 `{ command, when, group }`，command 必须是本插件声明的命令。

when 语法：`!`、`&&`、`||`、括号、`==` / `!=`（右侧字面量，单词可不加引号）、`> >= < <=`、`=~ /正则/i`、`in` / `not in`。应用键：workspaceOpen、mainView（editor/home/schedule/mochiAi/plugin/…）、editorOpen、editorFocus、editorDirty、editorHasSelection、resourcePath、resourceFilename、resourceExtname（如 .md）、rightPanel、aiRunning、isDark、platform、locale；菜单额外有 menuPath、menuExtname、menuDirectory。插件键写全名 `<插件 id>.<键>`，用 `inkcove.context.set('键', 值)` 设置。

## AI 工具与 Skill

模型看到的工具名为 `plugin__<id 中非字母数字换成 _ 并小写>__<name>`。工具处理器收到参数对象，返回可 JSON 序列化的结果，抛错即工具错误。插件 Skill（`aiSkills` 指向的 Markdown，可带 `name` / `description` frontmatter）出现在 `skill_list` 中，加载后其工具对模型可见。Skill 正文写清何时用哪个工具。

## 代码规范

- CommonJS：`exports.activate`、`module.exports`、`require('./lib/x')`。不要用 `import`/`export`；npm 依赖需先用 esbuild `--bundle --format=cjs` 合并成单文件，且不能依赖 Node 内置模块。
- `activate` 只登记处理器，不做耗时 I/O。高频事件（`document.activated`、`file.changed`）要防抖。
- 异步处理器 `try/catch`；可预期的失败（没有活动文档、文件不存在）用 `console.warn` 记录。
- 视图是数据的函数：数据存在 `inkcove.storage` 或模块变量中，`render()` 不调用耗时工具。
- 修改用户内容的功能要有配置开关。
- 业务逻辑写成不依赖 `mochi` 的纯函数模块，便于测试。

## 排错

| 现象 | 处理 |
| --- | --- |
| `插件缺少权限 x` | 在 `permissions` 中添加 |
| `使用了 ES 模块语法` | 改成 CommonJS |
| `只能 require 插件包内的相对路径` | 打包依赖或去掉 Node 模块 |
| `插件没有注册命令处理器` | 在 `activate` 中 `inkcove.commands.register` |
| `拦截器中不能调用 …` | 把数据提前在事件里缓存 |
| `执行超时` / `超过内存上限`（state halted） | 修复后 `plugins_manage` `reload` |
| state `untrusted` | 工程未在开发者目录中，且用户尚未信任 |
| 视图显示“正在加载” | `registerView` 的 id 与清单不一致，或 `render` 抛错（看 logs） |
| `正在为插件 X 执行跨插件调用，而 X 没有权限 …` | 调用方也需要声明该权限；或把操作留在被调用插件自己的命令里由用户触发 |
| 安装 / 卸载后界面没变化 | 调用 `plugins_manage` `reload`（设置页操作会自动重新加载） |

插件 API 不支持的能力（新的钩子点、新的界面位置）需要修改Inkcove源码：在 `crates/mochi-plugin-host/src/catalog.rs` 登记钩子并在应用中调用一次，详见手册 `plugins/docs/11-extending-the-host.md`。

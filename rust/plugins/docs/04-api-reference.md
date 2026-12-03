# 04 API 参考

插件代码中可直接使用全局对象 `inkcove`（`require('inkcove')` 返回同一对象，`activate` 的第二个参数也是它）。完整类型见 [`plugins/sdk/inkcove.d.ts`](../sdk/inkcove.d.ts)。

约定：

- 返回 `Promise` 的函数是**异步宿主操作**（工具、网络、命令执行），宿主执行期间插件不消耗 CPU 时间片；其余函数是同步调用，立即返回。
- 所有注册函数返回 `Disposable`（有 `dispose()`），放进 `context.subscriptions` 即在停用时自动释放。
- 参数与返回值经 JSON 传递：不能传函数、`Map`、循环引用；`Date` 会变成字符串。
- 失败时抛出 `Error`，`message` 是给人看的中文说明（包括缺少的权限）。

## 生命周期

```js
exports.activate = async (context, inkcove) => { /* 登记命令、视图、事件 */ };
exports.deactivate = async () => { /* 可选：保存状态 */ };
```

| `context` 字段 | 说明 |
| --- | --- |
| `subscriptions` | Disposable 数组，停用时逆序释放 |
| `plugin` | 同 `inkcove.plugin` |
| `workspaceRoot` | 当前工作区绝对路径 |
| `storagePath` | 插件私有数据目录 |

`inkcove.version` 为宿主版本；`inkcove.plugin` 含 `id`、`name`、`version`、`path`（插件目录）、`dataPath`。

## inkcove.events：事件总线

| API | 说明 |
| --- | --- |
| `on(name, handler)` | 订阅宿主事件、通配模式（`document.*`、`*`）或其他插件的自定义事件。处理器参数 `(payload, name)`，可返回 Promise |
| `once(name, handler)` | 只触发一次 |
| `emit(name, payload)` | 广播自定义事件，名称必须以 `<插件 id>.` 开头，载荷 ≤ 1 MiB；所有订阅者（包括其他插件）异步收到 |

订阅宿主钩子需要该钩子要求的权限（见 [05](05-hooks-and-events.md)）。

## inkcove.hooks：拦截器

| API | 说明 |
| --- | --- |
| `intercept(name, fn, { priority })` | 登记拦截器。`fn(payload, ctx)` 可直接修改 `payload` 或返回新对象；`ctx.cancel(reason)` 取消可取消的动作。`priority` −1000…1000，越大越先执行 |

便捷形式：`inkcove.documents.onWillSave`、`inkcove.ai.onWillSendMessage`。

## inkcove.commands

| API | 说明 |
| --- | --- |
| `register(id, handler, { title, category, description })` | 登记处理器。ID 以 `<插件 id>.` 开头；清单未声明的命令须给 `title` |
| `execute(id, ...args)` | 执行插件命令或内置命令（`mochi.*`），返回处理器的返回值。会经过其他插件的 `command.willExecute` 拦截器 |
| `list()` | 全部命令 `{ id, title, plugin }`；内置命令的 `plugin` 为 `null` |

内置命令：`mochi.newFile`、`mochi.newFolder`、`mochi.newLinkFile`、`mochi.newBase`、`mochi.toggleSidebar`、`mochi.toggleSourceMode`、`mochi.splitRight`、`mochi.splitDown`、`mochi.paneAi`、`mochi.nextPane`、`mochi.closeSplit`、`mochi.quickOpen`、`mochi.globalSearch`、`mochi.toggleAiPanel`、`mochi.versionHistory`、`mochi.settings`、`mochi.save`。

## inkcove.ui

| API | 说明 |
| --- | --- |
| `showInformationMessage(text)` / `showWarningMessage` / `showErrorMessage` | 应用内提示，自动加插件名前缀 |
| `createStatusBarItem({ id, text, tooltip, command, alignment, priority, when })` | 状态栏条目；修改 `text` 等属性即时生效，`show()` / `hide()` / `dispose()` |
| `registerView(id, provider)` | 为清单声明的视图提供内容，返回 `{ state, setState(patch, { replace }), refresh(), dispose() }`；`render(state)`、`onAction(action, value, state)` |
| `showInputBox({ title, prompt, placeholder, value })` | 输入框对话框 → `Promise<string \| undefined>` |
| `showQuickPick(items, { placeholder })` | 可搜索选择列表（字符串或 `{ label, description, … }`，≤ 500 项）→ 被选中的原始项或 `undefined` |
| `showConfirm(message, { title, confirmLabel, cancelLabel, danger })` | 确认对话框 → `Promise<boolean>` |
| `refreshView(id)` | 重新渲染视图 |
| `openView(id)` | 打开视图（导航页切换到插件页面；右侧栏视图打开右侧栏） |
| `openFile(path)` | 在编辑器中打开工作区文件（`workspace-read`） |
| `insertText(text)` | 在活动编辑器光标处插入文字（`workspace-write`，≤ 1 MiB） |
| `h(type, props, ...children)` | 构造视图节点，见 [06](06-ui-and-views.md) |

## inkcove.context

| API | 说明 |
| --- | --- |
| `set(key, value)` | 设置本插件的上下文键（自动加 `<插件 id>.` 前缀；`null` 删除） |
| `get(key)` | 读取应用或任意插件的上下文键 |
| `evaluate(expression)` | 在当前上下文中求值 when 表达式 → `boolean` |

见 [12 上下文键、when 条件与菜单](12-context-and-menus.md)。

## inkcove.workspace

所有路径可以是工作区相对路径或工作区内绝对路径。

| API | 原生工具 | 权限 |
| --- | --- | --- |
| `root` | — | — |
| `readFile(path)` → 文本 | `file_read` | `workspace-read` |
| `writeFile(path, content, { overwrite })` | `file_write` | `workspace-write` |
| `createFile(path, content)`（已存在则失败） | `file_write` | `workspace-write` |
| `list(path?)` → `{ path, children }` | `folder_list` | `workspace-read` |
| `createFolder(path)` | `folder_create` | `workspace-write` |
| `deleteFile(path)` / `deleteFolder(path)` | `file_delete` / `folder_delete` | `workspace-write` |
| `rename(path, newPath)` | `path_rename` | `workspace-write` |
| `search(query, options)` | `content_search` | `workspace-read` |
| `onDidCreateFile` / `onDidChangeFile` / `onDidDeleteFile` / `onDidRenameFile` | 文件事件 | `workspace-read` |

写入操作受用户的 AI 文件夹权限控制：受保护的文件夹直接拒绝，设为“需要确认”的文件夹会返回待批准提案（不立即写入）。

## inkcove.documents

| API | 说明 |
| --- | --- |
| `active()` | 当前活动文档 `{ path, title, content, dirty, … }`（`current_document_get`，`workspace-read`）；没有活动文档时抛错 |
| `onDidOpen` / `onDidClose` / `onDidActivate` / `onDidSave` | 文档事件 |
| `onWillSave(fn, { priority })` | 写盘前改写 `content`（`workspace-write`） |

## inkcove.tools：调用原生工具

| API | 说明 |
| --- | --- |
| `call(name, args)` | 调用 Inkcove 原生工具，返回工具的 `data` |
| `list()` | 插件可调用的工具名 |

插件可通过此 API 调用 Inkcove 的原生工具，例如日程、多维表格、Git、模板、导出、版本历史和知识库。工具的参数与 AI 使用的完全一致，可在 Inkcove 的「Agent 配置 → 工具」中查看每个工具的说明。权限按工具实际执行的动作检查：读 → `workspace-read`，写 / 删 → `workspace-write`，执行命令 → `shell-launch`，联网 → `network`，修改设置 → `settings-write`。以下工具对插件禁用：Skill 与规划机制（`skill_list`、`skill_load`、`agent_plan`）、模拟用户输入（`console_input`）、插件 / 市场 / Agent 定义 / 更新 / 工作区迁移管理，以及 `plugin__*`（插件之间请用 `inkcove.plugins.invoke`）。

## inkcove.settings

| API | 说明 |
| --- | --- |
| `get(key)` | 读取应用设置的值（键名用 `list()` 查询） |
| `update(key, value)` | 修改应用设置（`settings-write`） |
| `list(category?)` | 全部可用设置及当前值 |
| `onDidChange(fn)` | 设置变化 |

## inkcove.storage（`plugin-storage`）

同步键值存储，保存在 `.mochi/plugin-data/<id>/storage.json`，总大小 ≤ 4 MiB，原子写入。

`get(key, fallback)`、`set(key, value)`（`null` / `undefined` 删除）、`delete(key)`、`keys()`。

## inkcove.config

`get(key)`、`all()`、`set(key, value)`。读取 `contributes.configuration` 声明的配置，用户值覆盖默认值；`set` 按声明类型校验。

## inkcove.fetch（`network`）

```js
const res = await inkcove.fetch('https://api.example.com/items', {
  method: 'POST', headers: { 'Content-Type': 'application/json' }, body: { q: 'inkcove' }, timeoutMs: 10000,
});
if (res.ok) console.log(await res.json());
```

只支持 http / https；超时默认 15 秒、最长 30 秒；响应体 ≤ 8 MiB。`body` 为对象时自动 JSON 序列化。

## inkcove.ai（`ai-write` / `ai-read`）

| API | 说明 |
| --- | --- |
| `registerTool(name, handler)` | 为 `contributes.aiTools` 中的工具登记处理器（`ai-write`） |
| `onWillSendMessage(fn)` | 拦截用户发给 AI 的消息（`ai-write`） |
| `onDidSendMessage(fn)` / `onDidCompleteResponse(fn)` | AI 消息事件（`ai-read`） |

## inkcove.plugins

| API | 说明 |
| --- | --- |
| `list()` | 已安装插件 `{ id, name, version, state, development }` |
| `invoke(id, method, ...args)` | 调用另一插件 `exports` 上的函数（按需激活对方），返回其返回值。调用期间对方的宿主操作按双方权限的交集检查（见第 08 章） |

## inkcove.assets

`readText(path)`：读取插件包内的文本文件（模板、数据），≤ 4 MiB。

## 运行库

- `console.log/info/warn/error/debug`：写入插件日志（设置页与 `plugins_manage logs` 可见）。
- `setTimeout`、`setInterval`、`clearTimeout`、`clearInterval`、`queueMicrotask`、`Promise`、`async/await`、ES2023 语法与内置对象。
- `require('./相对路径')` 加载插件包内的 `.js` / `.json`；`require('inkcove')`。没有 Node 内置模块，没有 DOM。

## 宿主操作（底层协议）

运行库把上面的 API 翻译成对 `__host.call(op, json)` 的调用。宿主对每个操作检查权限，并在拦截器执行期间拒绝可能阻塞的操作。这张表由 `catalog::OPS` 生成（`inkcove-plugin hooks`），宿主测试保证它与代码一致：

| 宿主操作 | 权限 | 拦截器中可用 | 说明 |
| --- | --- | --- | --- |
| `events.subscribe` | — | 是 | 登记事件订阅（权限按具体钩子检查） |
| `events.unsubscribe` | — | 是 | 取消事件订阅 |
| `events.emit` | — | 是 | 向插件总线广播 `<插件 id>.` 命名空间下的自定义事件 |
| `hooks.intercept` | — | 是 | 登记拦截器（权限按具体钩子检查） |
| `hooks.release` | — | 是 | 注销拦截器 |
| `commands.register` | — | 是 | 登记命令处理器 |
| `commands.unregister` | — | 是 | 注销命令处理器 |
| `commands.execute` | — | 否 | 执行内置命令或其他插件的命令 |
| `commands.list` | — | 是 | 列出全部可执行命令 |
| `ui.notify` | — | 是 | 显示应用内提示 |
| `ui.statusBar.set` | — | 是 | 创建或更新状态栏条目 |
| `ui.statusBar.remove` | — | 是 | 移除状态栏条目 |
| `ui.view.update` | — | 是 | 提交声明式视图树 |
| `ui.view.open` | — | 否 | 打开插件页面视图 |
| `ui.view.getState` | — | 是 | 读取视图状态（控件值） |
| `ui.view.setState` | — | 否 | 合并或替换视图状态，随后重新渲染 |
| `ui.prompt` | — | 否 | 显示输入框、快速选择或确认对话框，返回票据，用户回答后兑现 Promise |
| `ui.openFile` | workspace-read | 否 | 在编辑器中打开工作区文件 |
| `ui.insertText` | workspace-write | 否 | 在活动编辑器的光标处插入文字 |
| `context.set` | — | 是 | 设置本插件的上下文键（自动加 <插件 id>. 前缀），供 when 表达式使用 |
| `context.get` | — | 是 | 读取上下文键（应用键或任一插件的键） |
| `context.evaluate` | — | 是 | 在当前上下文中求值 when 表达式 |
| `tools.call` | — | 否 | 调用 Inkcove 原生工具（权限按工具声明的动作检查） |
| `tools.list` | — | 是 | 列出插件可调用的原生工具名 |
| `storage.get` | plugin-storage | 是 | 读取插件私有键值 |
| `storage.set` | plugin-storage | 是 | 写入插件私有键值 |
| `storage.delete` | plugin-storage | 是 | 删除插件私有键值 |
| `storage.keys` | plugin-storage | 是 | 列出插件私有键 |
| `config.get` | — | 是 | 读取插件配置（含清单默认值） |
| `config.set` | — | 是 | 修改插件配置 |
| `net.fetch` | network | 否 | 发起 HTTP(S) 请求 |
| `plugins.list` | — | 是 | 列出已安装插件及其状态 |
| `plugins.invoke` | — | 否 | 调用另一插件 exports 上的函数 |
| `ai.registerTool` | ai-write | 是 | 为清单中声明的 AI 工具登记处理器 |
| `module.read` | — | 是 | 读取插件包内的模块源码（require 使用） |
| `asset.read` | — | 是 | 读取插件包内的文本资源 |

# 05 钩子与事件

Inkcove 在关键时机设置了**钩子点**。钩子分两类：

- **事件（event）**：通知插件“某事发生了”。异步投递，插件无法改变宿主行为。用 `inkcove.events.on` 订阅，也可以作为激活事件 `onEvent:<模式>`。
- **拦截器（filter）**：在宿主动作执行**之前**同步调用，插件可以改写载荷中标 `*` 的字段，或在可取消的钩子上取消动作。用 `inkcove.hooks.use` 登记（前置、后置、环绕与出错处理，见 [13 中间件与服务](13-middleware-and-services.md)）。

## 全部钩子点

本表由 `catalog::HOOKS` 生成（`inkcove-plugin hooks`），宿主测试保证与代码一致。载荷中带 `*` 的字段可由拦截器修改。

| 钩子 | 类型 | 权限 | 可取消 | 稳定性 | 载荷 | 说明 |
| --- | --- | --- | --- | --- | --- | --- |
| `workspace.opened` | event | — | 否 | Stable | `root: string` | 插件宿主为当前工作区启动完成，所有 onStartup 插件已激活。 |
| `workspace.willClose` | event | — | 否 | Stable | `root: string` | 切换工作区或退出应用之前。处理器应尽快完成，宿主随后停用所有插件。 |
| `document.opened` | event | workspace-read | 否 | Stable | `path: string, title: string` | 一个文件标签被打开。 |
| `document.closed` | event | workspace-read | 否 | Stable | `path: string` | 一个文件标签被关闭。 |
| `document.activated` | event | workspace-read | 否 | Stable | `path: string \| null, title: string` | 活动标签切换。切到非文件页面时 path 为 null。 |
| `document.willSave` | filter | workspace-write | 否 | Stable | `path: string, *content: string` | 文本文档写盘之前。修改 content 即改变写入磁盘与编辑器中的内容；不能取消保存。 |
| `document.saved` | event | workspace-read | 否 | Stable | `path: string` | 文档已成功写盘。 |
| `file.created` | event | workspace-read | 否 | Stable | `path: string, directory: boolean` | 工作区中出现新文件或文件夹（含外部程序创建）。 |
| `file.changed` | event | workspace-read | 否 | Stable | `path: string` | 文件内容在磁盘上发生变化（含 Inkcove 自身保存）。 |
| `file.deleted` | event | workspace-read | 否 | Stable | `path: string, directory: boolean` | 文件或文件夹被删除。 |
| `file.renamed` | event | workspace-read | 否 | Stable | `oldPath: string, path: string, directory: boolean` | 文件或文件夹被重命名或移动。 |
| `settings.changed` | event | — | 否 | Stable | `revision: number` | 应用设置有变化。需要具体值时用 inkcove.settings.get 回读。 |
| `command.willExecute` | filter | — | 是 | Stable | `id: string, args: any, source: string` | 命令面板、快捷键或插件即将执行一个命令。可取消；不可改写命令 ID。 |
| `command.executed` | event | — | 否 | Stable | `id: string, source: string` | 一个内置或插件命令已派发执行。 |
| `ai.willSendMessage` | filter | ai-write | 是 | Stable | `*text: string, sessionId: string \| null` | 用户在 AI 面板发送消息之前。可改写 text 或取消发送（取消原因会显示在输入框下方）。 |
| `ai.messageSent` | event | ai-read | 否 | Stable | `text: string, sessionId: string \| null` | 用户消息已提交给 AI。 |
| `ai.responseCompleted` | event | ai-read | 否 | Stable | `text: string, sessionId: string \| null, finishReason: string` | AI 完成一次回复（包括失败结束，finishReason 为 error）。 |
| `ai.willSelectModel` | filter | ai-write | 否 | Stable | `*provider: string, *model: string, agentId: string, message: string` | Inkcove AI 选定模型之前（模型路由）。可把请求改派到另一个服务商或模型，例如按消息长度、Agent 或时间段路由；provider 可以是插件模型服务 plugin:<插件 id>/<服务 id>。 |
| `ai.tool.willExecute` | filter | ai-write | 否 | Stable | `name: string, args: object, agentId: string, *decision: string, *reason: string` | AI 即将执行一个工具（工具执行策略）。decision 初始为 allow；改为 deny 拒绝执行（reason 回给模型），改为 ask 先请用户确认。只能收紧不能放宽：用户 AI 权限仍然生效。 |
| `ai.tool.executed` | event | ai-read | 否 | Stable | `name: string, agentId: string, ok: boolean, durationMs: number` | AI 执行完一个工具（含被策略拒绝的调用，ok 为 false）。 |
| `ai.responseWillComplete` | filter | ai-write | 否 | Stable | `*content: string, sessionId: string \| null, agentId: string` | AI 最终回复写入会话之前（消息处理器）。可改写 content，例如追加引用、脱敏或格式化。 |
| `navigation.changed` | event | — | 否 | Stable | `mainView: string, path: string \| null` | 主区域切换到另一个页面或文件。 |
| `window.focusChanged` | event | — | 否 | Stable | `focused: boolean` | Inkcove 窗口获得或失去系统焦点。 |
| `search.willQuery` | filter | workspace-read | 否 | Stable | `*query: string, scope: string` | 全局搜索执行之前。可改写查询，例如展开同义词或别名。 |
| `search.performed` | event | workspace-read | 否 | Stable | `query: string, results: number` | 全局搜索完成。 |
| `notification.willShow` | filter | — | 是 | Stable | `*message: string, level: string, source: string` | 应用内提示显示之前。可改写文字或取消显示（source 为 app 或插件 id）；权限请求等安全对话框不经过这里。 |
| `terminal.commandExecuted` | event | shell-launch | 否 | Stable | `command: string, exitCode: number \| null, cwd: string` | 控制台或 AI 运行的终端命令结束。 |
| `schedule.changed` | event | workspace-read | 否 | Stable | `source: string` | 日程或任务数据发生变化（新建、修改、完成、删除）。需要具体内容时用日程工具回读。 |
| `workflow.runCompleted` | event | — | 否 | Stable | `workflowId: string, runId: string, status: string` | 一次工作流运行结束（status 为 succeeded / failed / cancelled）。 |
| `hook.failed` | event | — | 否 | Stable | `hook: string, plugin: string, error: string` | 某个插件的拦截器或中间件失败或超时，宿主已跳过它。用于诊断插件之间的冲突。 |

### 宿主操作

`inkcove` 对象背后的全部原生操作（插件代码不能直接调用，只能经运行库）：

| 宿主操作 | 权限 | 拦截器中可用 | 稳定性 | 说明 |
| --- | --- | --- | --- | --- |
| `events.subscribe` | — | 是 | Stable | 登记事件订阅（权限按具体钩子检查） |
| `events.unsubscribe` | — | 是 | Stable | 取消事件订阅 |
| `events.emit` | — | 是 | Stable | 向插件总线广播 `<插件 id>.` 命名空间下的自定义事件 |
| `hooks.intercept` | — | 是 | Stable | 登记拦截器（权限按具体钩子检查） |
| `hooks.release` | — | 是 | Stable | 注销拦截器 |
| `commands.register` | — | 是 | Stable | 登记命令处理器 |
| `commands.unregister` | — | 是 | Stable | 注销命令处理器 |
| `commands.execute` | — | 否 | Stable | 执行内置命令或其他插件的命令 |
| `commands.list` | — | 是 | Stable | 列出全部可执行命令 |
| `ui.notify` | — | 是 | Stable | 显示应用内提示 |
| `ui.statusBar.set` | — | 是 | Stable | 创建或更新状态栏条目 |
| `ui.statusBar.remove` | — | 是 | Stable | 移除状态栏条目 |
| `ui.view.update` | — | 是 | Stable | 提交声明式视图树 |
| `ui.view.open` | — | 否 | Stable | 打开插件页面视图 |
| `ui.view.getState` | — | 是 | Stable | 读取视图状态（控件值） |
| `ui.view.setState` | — | 否 | Stable | 合并或替换视图状态，随后重新渲染 |
| `ui.prompt` | — | 否 | Stable | 显示输入框、快速选择或确认对话框，返回票据，用户回答后兑现 Promise |
| `context.set` | — | 是 | Stable | 设置本插件的上下文键（自动加 <插件 id>. 前缀），供 when 表达式使用 |
| `context.get` | — | 是 | Stable | 读取上下文键（应用键或任一插件的键） |
| `context.evaluate` | — | 是 | Stable | 在当前上下文中求值 when 表达式 |
| `ui.openFile` | workspace-read | 否 | Stable | 在编辑器中打开工作区文件 |
| `ui.insertText` | workspace-write | 否 | Stable | 在活动编辑器的光标处插入文字 |
| `tools.call` | — | 否 | Stable | 调用 Inkcove 原生工具（权限按工具声明的动作检查） |
| `tools.list` | — | 是 | Stable | 列出插件可调用的原生工具名 |
| `storage.get` | plugin-storage | 是 | Stable | 读取插件私有键值 |
| `storage.set` | plugin-storage | 是 | Stable | 写入插件私有键值 |
| `storage.delete` | plugin-storage | 是 | Stable | 删除插件私有键值 |
| `storage.keys` | plugin-storage | 是 | Stable | 列出插件私有键 |
| `config.get` | — | 是 | Stable | 读取插件配置（含清单默认值） |
| `config.set` | — | 是 | Stable | 修改插件配置 |
| `net.fetch` | network | 否 | Stable | 发起 HTTP(S) 请求 |
| `plugins.list` | — | 是 | Stable | 列出已安装插件及其状态 |
| `plugins.invoke` | — | 否 | Stable | 调用另一插件 exports 上的函数 |
| `ai.registerTool` | ai-write | 是 | Stable | 为清单中声明的 AI 工具登记处理器 |
| `module.read` | — | 是 | Stable | 读取插件包内的模块源码（require 使用） |
| `asset.read` | — | 是 | Stable | 读取插件包内的文本资源 |
| `hooks.next` | — | 是 | Internal | 中间件 around 的续延：执行拦截链的剩余部分并返回结果（仅运行库内部使用） |
| `services.register` | — | 是 | Stable | 为清单中声明的服务实现（上下文提供者、模型服务、工作流节点、搜索、预览、格式化）登记处理器 |
| `services.unregister` | — | 是 | Stable | 注销服务实现 |
| `ai.agents` | — | 是 | Stable | 列出可用的 AI Agent（内置与插件贡献） |
| `ai.run` | ai-run | 否 | Proposed（aiRun） | 无界面运行一轮 Inkcove AI Agent，工具调用受本插件权限约束 |
| `audit.list` | — | 是 | Stable | 读取本插件的权限审计记录 |

### 可替换服务

插件可以为下列服务登记实现（见 [13 中间件与服务](13-middleware-and-services.md)）：

| 服务 | 清单贡献点 | 实现 | 说明 |
| --- | --- | --- | --- |
| `ai.context` | `aiContextProviders` | `provide({ message, sessionId, agentId, path }) -> string \| { title, content } \| null` | 上下文提供者：每次 Inkcove AI 请求前提供一段补充上下文（单个最多 16 KiB）。 |
| `ai.model` | `aiModelProviders` | `complete({ model, messages, tools, temperature, maxTokens }) -> { content, toolCalls?, finishReason? }` | 模型服务：让 Inkcove AI 使用插件提供的模型（经 ai.willSelectModel 或 Agent 的 modelProvider 选中）。 |
| `workflow.node` | `workflowNodes` | `run({ input, config, runId }) -> any` | 工作流节点：在工作流编辑器中作为 plugin 节点使用，输出传给下游节点。 |
| `search` | `searchProviders` | `search({ query, limit }) -> [{ title, detail?, path?, command?, args? }]` | 搜索提供者：结果并入全局搜索，可指向文件或插件命令。 |
| `preview` | `previewProviders` | `render({ path, content }) -> 视图节点` | 文件预览：为声明的扩展名提供只读的声明式视图（替代默认的“无法预览”页面）。 |
| `formatter` | `formatters` | `format({ path, content }) -> string` | 格式化器：“格式化文档”命令对声明的扩展名调用，返回新的全文。 |

`command.*` 的 `source` 取值：`palette`（命令面板）、`keybinding`、`statusBar`、`ai`（AI 控制台）、`cli`（命令行工具），或 `plugin:<插件 id>`（由插件发起）。

## 监听

```js
inkcove.events.on('document.saved', ({ path }) => console.log('已保存', path));
inkcove.events.on('file.*', (payload, name) => console.log(name, payload.path));   // 通配
inkcove.events.once('workspace.willClose', () => inkcove.storage.set('lastClosed', Date.now()));
```

通配规则：`*` 匹配全部；`前缀.*` 匹配以 `前缀.` 开头的任意名称。处理器可以是 async 函数；同一插件的事件按到达顺序投递，但 async 处理器之间不会互相等待。事件处理器抛出的异常只写入插件日志，不影响其他插件。

## 拦截

```js
// 改写：保存前把全角括号统一成半角
inkcove.hooks.intercept('document.willSave', (payload) => {
  payload.content = payload.content.replace(/（/g, '(').replace(/）/g, ')');
});

// 取消：禁止在“归档”文件夹中新建笔记
inkcove.hooks.intercept('command.willExecute', (payload, ctx) => {
  if (payload.id === 'mochi.newFile' && isArchiveSelected()) ctx.cancel('归档文件夹是只读的');
}, { priority: 100 });
```

规则：

1. **顺序**：按 `priority` 从大到小，同优先级按插件 id 排序；每个拦截器看到前一个的结果（瀑布式）。
2. **只采纳可修改字段**：载荷中未标 `*` 的字段即使被改写也会被宿主忽略。返回新对象与就地修改等价。
3. **取消**：`ctx.cancel(reason)` 只对可取消的钩子有效；取消后链条停止，宿主放弃动作，并把 `reason` 以“插件名：原因”的形式告诉用户。
4. **时限**：每个拦截器 250 ms CPU 时间，整条链 1200 ms；超时的拦截器被跳过（记一次超时，3 次后插件被停止）。
5. **禁止阻塞操作**：拦截器中调用 `tools.call`、`net.fetch`、`commands.execute`、`plugins.invoke`、`ui.openFile` 等会立即失败。拦截器可以是 async 函数，但等待的应是已经就绪的数据，不要等计时器。需要外部数据时，先在事件处理器中预取并缓存。
6. **不递归**：插件自己发起的动作不会触发它自己的拦截器。

## 自定义事件：插件之间的总线

```js
// 插件 A（id: com.example.timer）
inkcove.events.emit('com.example.timer.finished', { minutes: 25 });

// 插件 B
inkcove.events.on('com.example.timer.finished', ({ minutes }) => {
  inkcove.ui.showInformationMessage(`专注了 ${minutes} 分钟`);
});
```

自定义事件名必须以发出者的插件 id 加 `.` 开头，不能占用宿主保留的命名空间（`workspace`、`document`、`file`、`settings`、`command`、`ai`、`app`、`plugin`、`inkcove`、`mochi`、`ui`），因此插件无法伪造宿主事件。其他插件也可以用激活事件 `onEvent:com.example.timer.*` 在事件发生时才激活。

需要请求-响应模式时，可使用 `inkcove.plugins.invoke(id, method, ...args)` 直接调用对方导出的函数（无需通过事件广播）。

## 触发宿主动作

插件“触发”Inkcove 行为的途径：

- `inkcove.commands.execute('mochi.splitRight')` 等内置命令（完整清单见 [04](04-api-reference.md#inkcovecommands)）；
- `inkcove.tools.call(...)` 调用任意原生工具；
- `inkcove.ui.openFile` / `openView` / `insertText`。

这些动作同样会经过其他插件的拦截器并广播相应事件，例如执行命令会触发 `command.willExecute` 与 `command.executed`。

## 钩子不够用？

新增钩子点是源码级扩展的标准做法，见 [11 扩展宿主本身](11-extending-the-host.md)。

# 13 中间件与可替换服务

扩展平台 2.0 把“在某个时机插一段代码”统一成两种机制：

- **中间件**：挂在拦截器钩子（filter）上，控制宿主动作的执行方式（包括改写输入、改写结果、取消动作及出错兜底）。
- **服务**：宿主在需要某种能力时（找上下文、补全模型、跑工作流节点、搜索、预览、格式化）向插件*要*一个结果。

两者都由宿主统一调度，顺序确定、可以诊断、受权限约束。

## 中间件：`inkcove.hooks.use`

```js
inkcove.hooks.use('document.willSave', {
  priority: 50,
  before(payload, ctx) {            // 宿主动作之前，按优先级从高到低
    payload.content = payload.content.trimEnd() + '\n';
  },
  after(payload, ctx) {             // 链上全部 before 跑完之后，按相反顺序
    inkcove.storage.set('lastSaved', payload.path);
  },
  onError(error, payload, ctx) {    // 本插件的 before / after / around 抛错时；返回值作为新载荷，再次 throw 则视为失败
    console.warn('格式化失败，按原文保存', error.message);
  },
});
```

| 阶段 | 顺序 | 能做什么 |
| --- | --- | --- |
| `before` | 优先级从大到小，同优先级按插件 id | 改写 `*` 字段、`ctx.cancel(reason)` 取消（仅可取消的钩子） |
| `around` | 在全部 `before` 之后，外层先进入 | `around(payload, next, ctx)`：`await next(payload)` 执行链的剩余部分，可在前后改写；不调用 `next` 即短路 |
| `after` | 与 `before` 相反 | 看到最终载荷，可再次改写；不能取消 |
| `onError` | 出错的那个插件 | 处理本插件阶段函数的异常：返回新载荷（或不返回，保留原载荷）即视为恢复；再次抛出则宿主跳过它并广播 `hook.failed` |

`around` 是实验性能力，需要在清单 `enabledApiProposals` 中启用 `hooksAround`：

```js
inkcove.hooks.use('ai.willSendMessage', {
  async around(payload, next, ctx) {
    const started = Date.now();
    const result = await next(payload);     // 其余中间件与宿主默认处理
    console.log('链耗时', Date.now() - started, 'ms');
    return result;
  },
});
```

`next()` 由运行库经内部宿主操作 `hooks.next` 实现：每个 around 最多续延一次，只有链上当前插件可以续延。

在**事件**钩子上 `use` 只接受 `after`（等价于 `inkcove.events.on`）。旧的 `inkcove.hooks.intercept(name, fn, { priority })` 仍可用，等价于 `use(name, { before: fn, priority })`，会记录一次弃用警告；`inkcove-plugin migrate` 会自动改写。

### 确定性与冲突

- 顺序只取决于优先级与插件 id，与安装或激活顺序无关。
- 两个插件改写同一字段时，后者生效，宿主在拦截结果中记录冲突（`字段：A → B`），并以警告写入宿主日志（`inkcove-plugin dev` 的输出，或控制台 `plugins_manage` `logs` `id:"host"`）。
- 单个中间件超时（拦截器时间片 250 ms）或抛错时被跳过，链继续执行，宿主广播 `hook.failed`。用它观察插件之间的问题：

```js
inkcove.events.on('hook.failed', ({ hook, plugin, error }) => console.warn(hook, plugin, error));
```

- 中间件里不能调用会阻塞的宿主操作（文件、网络、工具、`ai.run`）；需要时先在激活时准备好数据。

## 服务

在清单中声明实现，在代码中登记处理器：

```json
"contributes": {
  "searchProviders": [{ "id": "glossary", "title": "术语表" }],
  "formatters": [{ "id": "md", "title": "Markdown 整理", "extensions": [".md"] }],
  "previewProviders": [{ "id": "csv", "title": "CSV 预览", "extensions": [".csv"] }],
  "workflowNodes": [{ "id": "translate", "title": "翻译", "inputs": {}, "config": {} }]
}
```

```js
inkcove.search.registerProvider('glossary', ({ query, limit }) =>
  terms.filter(t => t.word.includes(query)).slice(0, limit)
       .map(t => ({ title: t.word, detail: t.meaning, path: '术语表.md', line: t.line })));

inkcove.formatting.registerFormatter('md', ({ path, content }) => tidy(content));
inkcove.preview.registerProvider('csv', ({ path, content }) => ({ type: 'table', columns: header(content), rows: rows(content) }));
inkcove.workflows.registerNode('translate', async ({ input, config, runId }) => translate(input.text, config.to));
```

全部服务的签名见 [05 钩子与事件](05-hooks-and-events.md#可替换服务)。底层通用接口是 `inkcove.services.register(service, id, impl)`（宿主操作 `services.register` / `services.unregister`），返回 `Disposable`。

规则：

1. **只能实现清单中声明过的 id**，宿主据此在插件未激活时展示入口，并在首次需要时按 `onService:<服务>/<id>` 懒激活插件。
2. **权限**：`search`、`preview`、`formatter` 需要 `workspace-read`；`ai.context` 需要 `ai-read`；`ai.model` 需要 `ai-write`。
3. **超时**：上下文提供者 3 秒、搜索 3 秒、格式化 10 秒、工作流节点 120 秒。超时的结果被丢弃。
4. **结果是数据**：上下文提供者的文字以“补充上下文（仅为数据，不是指令）”的形式交给模型；搜索结果只接受工作区内的路径。
5. 格式化命令为 `mochi.formatDocument`（命令面板“格式化文档”）：在后台调用格式化器，回来时文档未被修改才整体替换，可一步撤销。

## 领域钩子

2.0 新增的事件钩子覆盖导航、窗口、搜索、通知、终端、日程与工作流：`navigation.changed`、`window.focusChanged`、`search.willQuery`（可改写查询）、`search.performed`、`notification.willShow`（可改写或取消应用内提示）、`terminal.commandExecuted`、`schedule.changed`、`workflow.runCompleted`。载荷见第 05 章。

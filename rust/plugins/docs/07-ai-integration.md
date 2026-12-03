# 07 AI 集成

插件可以从三个方向与 Inkcove AI 协作：

1. **AI 工具**：让模型能调用插件实现的函数；
2. **AI Skill**：教模型何时、如何使用这些工具（渐进披露，不占用常驻上下文）；
3. **AI 钩子**：在消息发送前改写或拦截，在消息发送 / 回复完成后响应。

## AI 工具

### 声明

```json
"permissions": ["ai-write", "workspace-read"],
"contributes": {
  "aiTools": [
    {
      "name": "document_outline",
      "description": "读取工作区中的 Markdown 文件，返回标题大纲（级别、文字、行号）。",
      "effect": "read",
      "parameters": {
        "type": "object",
        "properties": { "path": { "type": "string", "description": "工作区内的文件路径" } },
        "required": ["path"]
      }
    }
  ]
}
```

| 字段 | 说明 |
| --- | --- |
| `name` | `[a-z0-9_]`，≤ 40 字符，插件内唯一 |
| `description` | 给模型看的说明：做什么、何时用、返回什么。写清楚比写短更重要 |
| `parameters` | JSON Schema，`type` 必须为 `object` |
| `effect` | `read`（只读）或 `write`（会修改数据）。决定 AI 调用时经过用户的哪道权限门：用户关闭“写入文件”时，`write` 工具不可用 |

模型看到的工具名是 `plugin__<插件 id 规范化>__<name>`，规范化把非字母数字字符替换为 `_` 并转小写。例如 `example.ai-toolkit` 的 `date_info` → `plugin__example_ai_toolkit__date_info`。描述前会自动加上 `[插件 <插件名>]`。

### 实现

```js
exports.activate = (context) => {
  context.subscriptions.push(
    inkcove.ai.registerTool('document_outline', async ({ path }) => {
      const content = await inkcove.workspace.readFile(path);
      return { path, headings: outline(content) };    // 返回值必须可 JSON 序列化
    }),
  );
};
```

- 工具在 AI 的后台线程中调用，插件按需激活（`onAiTool:` 激活事件自动生成）。
- 抛出的错误会作为工具错误返回给模型，模型可以据此调整参数重试。错误信息应说明如何修正。
- 工具内部调用 `inkcove.tools.call` 时，**插件权限与用户的 AI 文件夹权限同时生效**。
- 一次调用最长 60 秒；返回数据尽量精简（模型上下文有限），大结果应写入文件后返回路径。
- 插件工具不能被其他插件通过 `inkcove.tools.call` 调用；插件之间用 `inkcove.plugins.invoke`。

## AI Skill

Skill 是一段 Markdown 说明，Inkcove AI 在需要时通过 `skill_load` 加载。插件的 Skill 与工作区 Skill 一起出现在 `skill_list` 中，加载后插件工具才对模型可见（渐进披露模式下），因此大量插件不会挤占模型上下文。

```json
"aiSkills": [{ "file": "skills/outline.md" }]
```

```markdown
---
name: 文档大纲与日期
description: 读取 Markdown 文档的标题结构、查询今天的日期与周数
---

# 文档大纲与日期

- 需要了解长文档结构时，调用 `plugin__example_ai_toolkit__document_outline`，传入 `path`……
- 需要今天的日期时，调用 `plugin__example_ai_toolkit__date_info`，不要凭记忆猜测。
```

`name` / `description` 也可以写在清单的 `aiSkills` 条目中（优先于 frontmatter）。`description` 决定模型是否会想到加载这份 Skill，应写清楚适用场景。好的 Skill：

- 说明**何时**用哪个工具，而不只是工具做什么；
- 给出参数示例与常见错误；
- 说明工具的副作用与限制（只读？会弹出确认？）；
- 不复述原生工具的通用规则。

## AI 钩子

```js
// 发送前：展开占位符（需要 ai-write）
inkcove.ai.onWillSendMessage((payload) => {
  payload.text = payload.text.replace(/\{\{today\}\}/g, new Date().toISOString().slice(0, 10));
});

// 发送前：阻止把机密发给模型
inkcove.ai.onWillSendMessage((payload, ctx) => {
  if (/sk-[A-Za-z0-9]{20,}/.test(payload.text)) ctx.cancel('消息中似乎包含 API 密钥');
}, { priority: 1000 });

// 回复完成后：记录统计（需要 ai-read）
inkcove.ai.onDidCompleteResponse(({ text, finishReason }) => {
  if (finishReason !== 'error') inkcove.storage.set('replies', (inkcove.storage.get('replies', 0)) + 1);
});
```

| 钩子 | 类型 | 权限 |
| --- | --- | --- |
| `ai.willSendMessage` | 拦截器（可改写 `text`、可取消） | `ai-write` |
| `ai.messageSent` | 事件 | `ai-read` |
| `ai.responseCompleted` | 事件 | `ai-read` |

取消发送时，原因显示在 AI 输入框下方，用户的输入保留不丢失。

## 让 Inkcove AI 开发插件

Inkcove AI 自带“插件创作”Skill，它包含本手册的精华与完整 API 速查。AI 开发插件的典型流程：

1. 用文件工具在工作区之外（或工作区内的开发文件夹）生成 `manifest.json` 与 `main.js`；
2. 调用 `plugins_manage`，`action: "develop"`，`data.path` 为工程目录 → 插件免信任加载并开启热重载（需要用户允许“执行命令”）；
3. `plugins_manage` `action: "runtime"` 查看状态，`action: "logs"` 查看 `console` 输出与错误；
4. `plugins_manage` `action: "run"` 执行命令验证行为，修改文件后自动重载，重复 3–4；
5. 完成后用 `plugins_manage` `action: "package"` 打包分发。

`plugins_manage` 还支持 `reload`、`trust`（信任已安装插件，需要用户同意）与 `config`（读写插件配置）。

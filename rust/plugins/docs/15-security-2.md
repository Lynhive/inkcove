# 15 安全 2.0：能力范围、撤销、限额与审计

第 08 章的四层防护（沙箱、权限、信任、限额）仍然成立。2.0 在此之上把权限从“有或没有”细化为**能力范围**，让用户可以**收回**已同意的权限，并为所有出口加上**预算**与**审计**。所有检查都在宿主侧完成，无论插件经由宿主操作、原生工具、AI 工具、`inkcove.ai.run` 还是跨插件调用，走的都是同一道门。

## 新权限

| 权限 | 允许 |
| --- | --- |
| `ai-run` | `inkcove.ai.run`：无界面运行 Inkcove AI Agent（消耗用户的模型额度）。还需启用 API 提案 `aiRun` |

2.0 的钩子和服务沿用已有权限：`ai.willSelectModel`、`ai.tool.willExecute`、`ai.responseWillComplete` 与模型服务需要 `ai-write`；`ai.tool.executed` 与上下文提供者需要 `ai-read`；`search.*`、`schedule.changed`、搜索 / 预览 / 格式化服务需要 `workspace-read`；`terminal.commandExecuted` 需要 `shell-launch`。

## 能力范围（capabilities）

在清单中把权限收窄到具体路径或域名：

```json
"permissions": ["workspace-read", "workspace-write", "network"],
"capabilities": {
  "workspace-write": ["日记/**", "收件箱.md"],
  "network": ["api.example.com", "*.example.org"]
}
```

- `workspace-read` / `workspace-write` 的范围是工作区相对路径通配：`*` 匹配一段路径，`**` 匹配任意层级，`目录/**` 同时包含目录本身。
- `network` 的范围是域名或 `*.域名`，对 `inkcove.fetch` 与需要联网的原生工具都生效。
- 有范围的权限，每次调用都检查**本次调用涉及的所有路径或 URL**；工具调用没有可检查的路径时直接拒绝（宁可拒绝也不放行）。
- 没有列在 `capabilities` 中的权限不受范围限制。
- 「管理」菜单在每项权限后显示它的范围。

## 权限变化需要重新同意

用户信任插件时，宿主记录当时的内容指纹与**声明的权限**。插件更新后指纹变化，插件回到“需要信任”状态；插件列表中的状态文字会列出与上次相比**新增**的权限（“需要信任 · 新增权限：…”），用户点击“信任”后才重新激活。

## 撤销权限

在「设置 → 插件」中点击插件行的“管理”，取消勾选某项权限即在本机撤销它，无需卸载或修改插件；再次勾选即恢复。被撤销的权限：

- 立即生效：插件再调用相应宿主操作或工具会得到“用户已在本机撤销插件的 … 权限”的错误，相应的钩子不再投递；
- 对依赖它的贡献同样生效（例如撤销 `ai-read` 后上下文提供者不再被调用，撤销 `ai-write` 后模型服务不可选）；
- 保存在本机（设置 `app.plugins.revokedPermissions`），不随插件更新而丢失；“取消信任”会一并清除。

## 跨插件调用：导出白名单

`inkcove.plugins.invoke(id, method)` 只能调用对方清单 `exports` 中列出的函数。未声明 `exports` 的插件不接受任何跨插件调用。调用期间仍按第 08 章的“权限交集”检查，并写入双方的审计日志。

```json
"exports": ["format", "outline"]
```

## 预算

每个插件每分钟的额度：

| 资源 | 额度 |
| --- | --- |
| 原生工具调用（`tools.call` 与 `inkcove.ai.run` 内的工具） | 600 次 |
| 网络请求 | 120 次、64 MiB |
| `inkcove.ai.run` | 6 次 |
| CPU 时间 | 60 秒窗口内 30 秒脚本时间（不含等待宿主的时间） |

超出额度的调用失败并返回说明；CPU 超额的插件被停止并标记为失败。`inkcove-plugin profile` 会显示用量。

## 审计

以下操作写入工作区 `.mochi/plugin-data/<插件 id>/audit.jsonl`（超过 512 KiB 时轮转）：

- 原生工具调用（工具名与参数摘要）、网络请求（域名）、`inkcove.ai.run`；
- 跨插件调用；
- 所有被拒绝的操作（权限不足、范围不符、已撤销、超出预算）。

插件可以读取自己的记录：`await inkcove.audit.list(50)`（宿主操作 `audit.list`）。用户在「管理」菜单中点击“打开审计日志”查看，开发者用 `inkcove-plugin audit <工作区> <插件 id>`。

## 不可绕过

| 途径 | 检查 |
| --- | --- |
| 宿主操作 | 权限 → 撤销 → 能力范围 → 预算 → 审计 |
| `tools.call` | 按工具实际动作映射权限，再走上一行；受限工具一律拒绝 |
| AI 调用插件 AI 工具 | 插件处理器内的每个宿主操作仍按插件自己的权限检查 |
| `inkcove.ai.run` | 模型发起的每次工具调用按发起插件的权限、范围、预算检查，并经过全部插件的工具策略 |
| 跨插件调用 | 导出白名单 + 调用链权限交集 |
| 工具执行策略（`ai.tool.willExecute`） | 只能收紧，不能放行用户 AI 权限禁止的操作 |

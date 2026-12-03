# 审稿助手

演示扩展平台 2.0 的 AI 能力（手册第 14 章）：

| 能力 | 位置 |
| --- | --- |
| 插件 Agent “审稿人”“改写者” | `contributes.aiAgents`，人设在 `agents/*.md`；在 AI 面板的 Agent 选择器中选用 |
| 补充上下文 | `inkcove.ai.registerContextProvider('glossary')`：消息中出现术语时附上定义 |
| 工具执行策略 | `onWillExecuteTool`：拒绝删除，写入 `合同/` 前请用户确认 |
| 模型路由 | `onWillSelectModel`：短问题改用配置项 `quickModel` 指定的模型 |
| 回复后处理 | `onWillCompleteResponse`：可选的署名 |
| 多 Agent 编排 | 命令“审稿助手：审读当前笔记”用 `inkcove.ai.run` 先审后改；同一函数作为导出 `review` 供其他插件调用 |

`inkcove.ai.run` 是实验性 API，清单启用了提案 `aiRun` 并申请 `ai-run` 权限；`capabilities` 把读取范围收窄到 Markdown 文件与术语表。

```sh
inkcove-plugin test plugins/examples/ai-reviewer
```

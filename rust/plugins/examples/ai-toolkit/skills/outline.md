---
name: 文档大纲与日期
description: 读取 Markdown 文档的标题结构、查询今天的日期与周数
---

# 文档大纲与日期

本 Skill 由“AI 工具箱”示例插件提供。

- 需要了解一篇长文档的结构、定位章节或检查标题层级时，调用 `plugin__example_ai_toolkit__document_outline`，传入工作区内的 `path`。返回的 `headings` 含 `level`、`text`、`line`。
- 需要今天的日期、星期或 ISO 周数（写周报、日记标题）时，调用 `plugin__example_ai_toolkit__date_info`，不要凭记忆猜测日期。
- 工具只读，不修改文件。修改文档仍使用Inkcove原生的文档编辑工具。

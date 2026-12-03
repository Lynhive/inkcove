# Markdown 服务

演示可替换服务与中间件（手册第 13 章）：

| 能力 | 位置 |
| --- | --- |
| 搜索提供者 | `inkcove.search.registerProvider('snippets')`：常用 Markdown 写法并入全局搜索 |
| 格式化器 | `inkcove.formatting.registerFormatter('csv')`：命令面板“格式化文档”对齐 CSV 列 |
| 文件预览 | `inkcove.preview.registerProvider('csv')`：`.csv` / `.tsv` 显示为表格 |
| 工作流节点 | `inkcove.workflows.registerNode('word-count')`：在工作流编辑器中添加“插件节点”，`node` 选 `plugin:example.markdown-services/word-count` |
| 搜索前中间件 | `search.willQuery`：`md` → `Markdown` |
| 保存前中间件 | `document.willSave` 的 `before` / `after` / `onError` |

```sh
inkcove-plugin test plugins/examples/markdown-services
```

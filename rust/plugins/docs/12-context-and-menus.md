# 12 上下文键、when 条件与菜单

插件的贡献不必总是可见。和 VS Code 一样，Inkcove 用 **上下文键**（context keys）描述应用当前的状态，用 **when 表达式** 决定命令、快捷键、视图、状态栏项和菜单项何时出现，用 **enablement** 决定命令何时可执行。

## when 表达式

| 写法 | 含义 |
| --- | --- |
| `editorOpen` | 键的值为真（JS 语义：`false`、`0`、`""`、`null`、不存在都为假） |
| `!editorDirty` | 取反 |
| `a && b`、`a \|\| b`、`( … )` | 与、或、分组；`&&` 优先于 `\|\|` |
| `resourceExtname == .md`、`mainView != editor` | 相等比较；右侧是字面量：`'带空格的字符串'`、数字、`true` / `false`，或不带引号的单词 |
| `example.count > 3`（`>=` `<` `<=`） | 数值比较 |
| `resourceFilename =~ /^draft-.*\.md$/i` | 正则匹配（支持 `i` 标志） |
| `menuPath in example.trackedFiles`、`not in` | 左侧键的值是否包含在右侧键的值中（数组元素或对象键） |
| `true`、`false` | 常量；`"when": "false"` 可以把命令从命令面板中隐藏 |

表达式最长 1024 个字符、嵌套不超过 32 层。语法错误会在加载清单时报告，`inkcove-plugin validate` 也会检查。

## 应用上下文键

| 键 | 说明 |
| --- | --- |
| `workspaceOpen` | 已打开工作区 |
| `mainView` | 主区域视图：`editor`、`home`、`recent`、`templates`、`marketplace`、`desktopCards`、`plugin`、`agentConfig`、`automations`、`schedule`、`mochiAi`、`quickNote`、`inbox` |
| `editorOpen` | 当前标签页是一个可编辑的文件 |
| `editorFocus` | 键盘焦点在编辑器正文 |
| `editorDirty` | 当前文件有未保存修改 |
| `editorHasSelection` | 编辑器中有选中文字 |
| `resourcePath` | 当前文件的绝对路径 |
| `resourceFilename` | 当前文件名（含扩展名） |
| `resourceExtname` | 当前文件扩展名（小写，带点，如 `.md`） |
| `rightPanel` | 右侧栏当前页签：`outline`、`assistant`、`comments`、`plugin` 等；右侧栏关闭时为空字符串 |
| `aiRunning` | Inkcove AI 正在生成回复 |
| `isDark` | 深色主题 |
| `platform` | 操作系统：`windows` |
| `locale` | 界面语言，如 `zh-CN`、`en` |

菜单还提供菜单目标的额外键：`menuPath`（目标文件路径）、`menuExtname`（目标扩展名）、`menuDirectory`（文件栏中目标是否为文件夹）；`view/title` 提供 `view`（视图 id）。

## 插件上下文键

```js
inkcove.context.set('busy', true);          // 实际键名：<插件 id>.busy
inkcove.context.get('example.task-board.busy');
inkcove.context.get('resourceExtname');     // 也能读应用键
inkcove.context.evaluate('editorOpen && example.task-board.count > 0');
inkcove.context.set('busy', null);          // 删除
```

键名只能含字母、数字、`.`、`_`、`-`，最长 64 个字符；值必须可 JSON 序列化且不超过 16 KiB；每个插件最多 200 个键。插件只能写入自己命名空间（自动加前缀），但可以读取所有键。插件停用、重新加载或卸载时，它的键会被清除。

对应的宿主操作是 `context.set`、`context.get` 和 `context.evaluate`。设置相同的值不会触发重绘。

## 在清单中使用

```json
"commands": [
  { "id": "example.task-board.clearDone", "title": "清除已完成任务", "enablement": "example.task-board.doneCount > 0" }
],
"keybindings": [
  { "command": "example.task-board.quickAdd", "key": "Ctrl+Alt+K", "when": "workspaceOpen" }
],
"views": [
  { "id": "tasks", "slot": "right-sidebar", "title": "任务看板", "when": "workspaceOpen" }
]
```

- `enablement` 不成立时，命令在菜单中显示为禁用、不出现在命令面板中，快捷键不触发，`inkcove.commands.execute` 返回错误“当前不可用”。
- 快捷键的 `when` 不成立时，该组合交还给其他处理者。
- 视图的 `when` 不成立时，视图入口（右侧栏标签、导航入口、文件栏入口）不显示。
- 状态栏项可以在代码中设置 `when`：`createStatusBarItem({ text, when: 'editorOpen' })` 或 `item.when = '…'`。

## 菜单 `contributes.menus`

| 位置 | 显示在 | 命令收到的参数 |
| --- | --- | --- |
| `commandPalette` | 命令面板 | 无。只用来控制命令是否出现：没有条目的命令总是出现；有条目时任一条目的 `when` 成立才出现 |
| `editor/context` | 编辑器右键菜单 | `{ path }`：当前文档路径 |
| `explorer/context` | 文件栏右键菜单 | `{ path, directory }`：被右键的文件或文件夹 |
| `view/title` | 插件视图顶部右侧的按钮（最多 4 个） | `{ view }`：视图 id |

```json
"menus": {
  "editor/context": [
    { "command": "example.task-board.addFile", "when": "resourceExtname == .md", "group": "task" }
  ],
  "explorer/context": [
    { "command": "example.task-board.addFile", "when": "!menuDirectory" }
  ],
  "view/title": [
    { "command": "example.task-board.clearDone", "when": "view == tasks" }
  ],
  "commandPalette": [
    { "command": "example.task-board.addFile", "when": "false" }
  ]
}
```

每个菜单项：`command`（必须是本插件声明的命令）、`when`（可选）、`group`（可选，按字符串排序）。插件菜单项画在内置菜单项之后，以分隔线隔开，显示命令的 `title`；`enablement` 不成立时显示为禁用。每个位置最多 50 项。

完整示例见 [`examples/task-board`](../examples/task-board)。

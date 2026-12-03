# 03 清单参考（manifest.json）

插件根目录必须有 `manifest.json`（UTF-8，可带 BOM）。下面是一个使用了全部字段的清单：

```json
{
  "manifestVersion": 3,
  "id": "com.example.reading",
  "name": "阅读助手",
  "version": "1.2.0",
  "description": "阅读清单、摘录与 AI 摘要",
  "author": "Example",
  "homepage": "https://example.com/reading",
  "icon": "BookOpen",
  "main": "dist/main.js",
  "engines": { "inkcove": ">=1.4.0" },
  "activationEvents": ["onStartup", "onEvent:document.saved", "onHook:document.willSave"],
  "permissions": ["workspace-read", "plugin-storage", "ai-write"],
  "dependencies": { "com.example.core": "^1.0.0" },
  "limits": { "memoryMb": 64, "timeoutMs": 5000 },
  "contributes": {
    "commands": [
      { "id": "com.example.reading.add", "title": "加入阅读清单", "category": "阅读", "description": "把当前文档加入清单", "enablement": "editorOpen" }
    ],
    "keybindings": [
      { "command": "com.example.reading.add", "key": "Ctrl+Alt+R", "args": { "source": "keyboard" }, "when": "editorFocus" }
    ],
    "views": [
      { "id": "list", "slot": "right-sidebar", "title": "阅读清单" },
      { "id": "stats", "slot": "navigation", "title": "阅读统计", "icon": "BookOpen", "when": "workspaceOpen" }
    ],
    "menus": {
      "editor/context": [{ "command": "com.example.reading.add", "when": "resourceExtname == .md" }],
      "explorer/context": [{ "command": "com.example.reading.add", "when": "!menuDirectory" }]
    },
    "configuration": [
      { "key": "dailyGoal", "type": "number", "default": 30, "title": "每日目标（分钟）" },
      { "key": "theme", "type": "enum", "default": "warm", "options": ["warm", "cool"], "title": "卡片配色" }
    ],
    "aiTools": [
      {
        "name": "reading_list",
        "description": "返回用户的阅读清单",
        "effect": "read",
        "parameters": { "type": "object", "properties": { "unreadOnly": { "type": "boolean" } } }
      }
    ],
    "aiSkills": [{ "file": "skills/reading.md" }]
  }
}
```

## 顶层字段

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `manifestVersion` | 是 | 代码插件为 `3`；`2` 为只含 JSON 界面的声明式插件 |
| `id` | 是 | 全局唯一，ASCII 字母、数字、`.`、`_`、`-`，建议反向域名 |
| `name` / `version` | 是 | 显示名与语义化版本（`1.2.0`） |
| `main` | 代码插件必填 | 入口 `.js`，相对插件目录，CommonJS |
| `description`、`author`、`homepage`、`icon` | 否 | 显示信息；`icon` 为 Inkcove 图标名 |
| `engines.inkcove` | 否 | 宿主版本要求，如 `>=1.4.0`、`^1.4`；不满足时拒绝加载 |
| `engines.inkcoveApi` | 否 | 插件 API 版本要求，见 [18 API 稳定性契约](18-api-stability.md) |
| `activationEvents` | 否 | 见下文 |
| `permissions` | 否 | 见 [08 安全与权限](08-security-and-permissions.md) |
| `dependencies` | 否 | `插件 id → 版本要求`；依赖先激活，可用 `inkcove.plugins.invoke` 调用其导出 |
| `limits.memoryMb` | 否 | 堆上限，默认 48，范围 8–256 |
| `limits.timeoutMs` | 否 | 单次调用 CPU 时间片，默认 3000，范围 100–30000（拦截器固定 250 ms） |

旧清单的 `engines.mochi` 与 `engines.mochiApi` 字段仍可读取。

版本要求支持 `1.2.3`（精确）、`>=`、`>`、`<=`、`<`、`^`（同主版本）、`~`（同次版本）和 `*`，可用空格组合多个条件。

## 激活事件

| 事件 | 何时激活 |
| --- | --- |
| `*` / `onStartup` | 工作区打开后立即激活 |
| `onCommand:<命令 id>` | 执行该命令时（清单中声明的命令自动包含） |
| `onView:<视图 id>` | 首次显示该视图时（声明的视图自动包含） |
| `onAiTool:<工具名>` | AI 首次调用该工具时（声明的 AI 工具自动包含） |
| `onEvent:<事件模式>` | 发生匹配的事件时，如 `onEvent:document.saved`、`onEvent:file.*` |
| `onHook:<拦截钩子>` | 工作区打开时激活，以便及时登记拦截器，如 `onHook:document.willSave` |

没有任何贡献点也没有激活事件的代码插件在启动时激活。尽量依赖懒激活：只有确实需要监听全局事件或拦截器的插件才使用 `onStartup` / `onHook`。

## 贡献点 `contributes`

### commands

| 字段 | 说明 |
| --- | --- |
| `id` | 必须以 `<插件 id>.` 开头，插件内唯一 |
| `title` | 命令面板中显示的标题（必填） |
| `category` | 命令面板分组，缺省为插件名 |
| `description`、`icon` | 可选 |
| `enablement` | 可选 when 表达式；不成立时命令不可执行，见 [12](12-context-and-menus.md) |

声明的命令立即出现在命令面板（`Ctrl+Shift+P`）中，执行时才激活插件。代码中必须用 `inkcove.commands.register` 登记同 ID 的处理器，`inkcove-plugin validate` 会检查。也可以在运行时注册未声明的命令（需提供 `title`），它只在本次会话中存在。

### keybindings

`key` 写作 `Ctrl+Alt+K`、`Ctrl+Shift+F7`、`Alt+Up` 等：修饰键 `Ctrl` / `Shift` / `Alt`，主键为字母、数字、`F1`–`F24`、方向键、`Enter`、`Space`、`Tab`、`Esc`、`Home`、`End`、`PageUp`、`PageDown`、`Delete`、`Insert`、`Backspace` 及常见符号。**必须带 Ctrl 或 Alt**，避免劫持文字输入。插件快捷键只在 Inkcove 自身没有占用该组合时生效；`command` 必须是本插件声明的命令，`args` 会作为参数传给处理器（数组按位置展开）。可选的 `when` 表达式不成立时快捷键不生效。

### views

| 字段 | 说明 |
| --- | --- |
| `id` | 插件内唯一，代码中 `inkcove.ui.registerView(id, provider)` |
| `slot` | `right-sidebar`（右侧栏插件标签）、`navigation`（全局导航入口 + 独立页面）、`sidebar`（文件栏底部入口） |
| `title`、`icon` | 显示名与图标 |
| `when` | 可选 when 表达式；不成立时不显示视图入口 |

视图内容是声明式 JSON 树，见 [06 界面与视图](06-ui-and-views.md)。`editor-toolbar` 不接受视图，请用命令。

### menus

`菜单位置 → [{ command, when, group }]`。位置有 `commandPalette`、`editor/context`、`explorer/context`、`view/title`，详见 [12 上下文键、when 条件与菜单](12-context-and-menus.md)。

### configuration

| 字段 | 说明 |
| --- | --- |
| `key` | 配置键（字母、数字、`.`、`_`、`-`） |
| `type` | `boolean`、`number`、`string`、`enum` |
| `default` | 默认值 |
| `options` | `enum` 的可选值 |
| `title`、`description` | 显示信息 |

代码中用 `inkcove.config.get(key)` 读取，`inkcove.config.set(key, value)` 修改（按类型校验，`null` 恢复默认）。用户值保存在 `.mochi/plugin-data/<id>/config.json`。

### aiTools / aiSkills

见 [07 AI 集成](07-ai-integration.md)。贡献 AI 工具需要 `ai-write` 权限；`effect` 为 `read` 或 `write`，决定 AI 调用时经过用户的哪道权限门。

## 声明式插件（manifestVersion 2）

v2 插件没有 `main`，以 `contributions`（注意不是 `contributes`）声明静态界面：`navigation`、`commands`（标题数组）、`ui`（`ui.json` 路径）和 `slots`。v2 插件不执行任何代码，也不需要信任确认。新插件请使用 v3；v3 插件同时有 `contributions.slots` 时，以 v3 视图为准。

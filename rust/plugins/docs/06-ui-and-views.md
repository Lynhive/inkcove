# 06 界面与视图

插件不能绘制像素、不能创建窗口、不能注入 HTML。插件**描述**界面，Inkcove 用原生控件和当前主题**绘制**。插件界面会随深浅色主题与缩放适配。

| 位置 | 如何贡献 |
| --- | --- |
| 命令面板（`Ctrl+Shift+P`） | `contributes.commands`，或运行时 `inkcove.commands.register(id, fn, { title })` |
| 快捷键 | `contributes.keybindings` |
| 状态栏 | `inkcove.ui.createStatusBarItem()` |
| 右侧栏“插件”标签 | `contributes.views`，`slot: "right-sidebar"` |
| 全局导航入口 + 独立页面 | `contributes.views`，`slot: "navigation"` |
| 文件栏底部入口 | `contributes.views`，`slot: "sidebar"`（点击后在右侧栏打开该视图） |
| 提示消息 | `inkcove.ui.showInformationMessage` 等 |
| 编辑器 | `inkcove.ui.openFile`、`inkcove.ui.insertText`、`inkcove.documents.onWillSave` |
| 右键菜单、视图标题栏按钮 | `contributes.menus`，见 [12](12-context-and-menus.md) |
| 对话框 | `inkcove.ui.showInputBox`、`showQuickPick`、`showConfirm` |

## 命令面板与快捷键

命令面板中插件命令带拼图图标，按 `category`（缺省为插件名）分组，支持标题、描述和分组名的模糊搜索。快捷键只补充 Inkcove 没有占用的组合，冲突时内置快捷键优先。

## 状态栏

```js
const item = inkcove.ui.createStatusBarItem({
  id: 'timer', text: '🍅 25:00', tooltip: '点击开始专注', command: 'com.example.pomodoro.toggle',
  alignment: 'right', priority: 10,
}).show();
item.text = '🍅 24:59';   // 赋值即更新
context.subscriptions.push(item);
```

插件条目绘制在内置控件之间的空白区：`left` 从左侧控件后开始，`right` 从右侧控件前开始，`priority` 大的先占位。空间不足时低优先级条目不显示。有 `command` 的条目可点击。文字最长约 220 像素，超出部分省略。

## 声明式视图

### 注册

```js
const view = inkcove.ui.registerView('board', {
  render() {                       // 可以是 async
    return inkcove.ui.h('column', null,
      inkcove.ui.h('text', { text: '今日待办', style: 'heading' }),
      inkcove.ui.h('list', { items: todos.map((t, i) => ({ id: 'toggle', label: t.title, badge: t.done ? '完成' : '', value: i })) }),
      inkcove.ui.h('button', { id: 'add', label: '添加', variant: 'primary' }),
    );
  },
  async onAction(action, value) {  // 点击 button 或带 id 的 list 项
    if (action === 'toggle') todos[value].done = !todos[value].done;
  },                               // 处理完成后宿主自动重新 render
});
context.subscriptions.push(view);
// 数据在别处变化时：view.refresh()
```

视图首次显示时宿主调用 `render()`（必要时先激活插件），之后只在 `onAction` 完成或调用 `refresh()` 时重新渲染。视图树会被缓存，切换面板不会重复调用插件。

### 节点类型

**布局与展示**

| `type` | 属性 | 说明 |
| --- | --- | --- |
| `column` | `children` | 纵向排列 |
| `section` | `title`、`children` | 带标题的分组卡片 |
| `row` | `children` | 横向排列，放不下时换行 |
| `text` | `text`、`style`（`title` / `heading` / `body` / `caption` / `code`）、`tone`（`default` / `muted` / `accent` / `success` / `warning` / `danger`） | 自动换行 |
| `badge` | `text`、`tone` | 小标签 |
| `button` | `id`（动作名）、`label`、`variant`（`primary` / `secondary` / `danger`）、`value`、`disabled` | 点击 → `onAction(id, value)` |
| `list` | `items: [{ id, label, description, badge, value, disabled }]` | 带 `id` 的项可点击 → `onAction(item.id, item.value)` |
| `keyValue` | `items: [{ key, value }]` | 两列属性表 |
| `progress` | `value`（0–1）、`label` | 进度条 |
| `divider` | — | 分隔线 |

**控件**（值保存在视图状态的 `name` 键中）

| `type` | 属性 | 说明 |
| --- | --- | --- |
| `input` | `name`、`label`、`placeholder`、`value`（初始值）、`multiline`、`rows`（2–20）、`width`（行内宽度）、`id`、`disabled` | 文本输入。回车：有 `id` 时 `onAction(id, 文字)`，否则提交所在表单；多行输入框中回车换行、`Ctrl+Enter` 提交。`Tab` / `Shift+Tab` 在视图的输入框间切换，`Esc` 退出输入 |
| `checkbox` / `toggle` | `name`、`label`、`checked`（初始值）、`id`、`disabled` | 勾选框 / 开关，值为布尔 |
| `select` | `name`、`label`、`options`（字符串或 `{ value, label }`）、`value`（初始值）、`placeholder`、`id`、`disabled` | 点击弹出选项菜单 |
| `form` | `id`、`submitLabel`、`title`、`disabled`、`children` | 子树中的具名控件组成表单；提交按钮 → `onAction(id, { name: 值, … })` |
| `tabs` | `name`、`id`、`tabs: [{ id, label, children }]` | 状态保存当前标签 id，缺省为第一个 |
| `table` | `columns: [{ key, title, width }]`、`rows`、`name`、`sortable`、`rowAction`、`id` | `sortable` 时点击表头排序（状态为 `{ key, desc }`）；`rowAction` 时点击行 → `onAction(rowAction, row.value ?? 行号)`；最多 1000 行 |
| `tree` | `name`、`items: [{ id, label, description, value, expanded, children }]`、`action` | 状态保存展开的节点 id 数组（缺省按 `expanded`）；`action` 时点击节点 → `onAction(action, item.value ?? item.id)` |

`inkcove.ui.h(type, props, ...children)` 是构造节点的简写：字符串子节点自动变为 `text` 节点，`null` / `false` 子节点被忽略（便于条件渲染）。

### 视图状态

每个视图有一份由宿主保存的 **视图状态**（JSON 对象）。控件按 `name` 读写其中的键：用户输入文字、勾选、选择、切换标签页、展开树或排序时，宿主直接更新状态并立即重绘，**不需要插件参与**，因此输入不会有延迟。带 `id` 的控件在值变化时额外触发 `onAction(id, 新值, state)`。

```js
const view = inkcove.ui.registerView('tasks', {
  render(state) {                          // state 是当前视图状态
    return h('form', { id: 'add', submitLabel: '添加' },
      h('input', { name: 'title', placeholder: '要做什么？' }),
      h('select', { name: 'priority', options: ['高', '普通', '低'], value: '普通' }),
      state.title ? h('text', { text: `将添加：${state.title}`, tone: 'muted' }) : null);
  },
  onAction(action, value, state) {
    if (action === 'add') { save(value.title, value.priority); view.setState({ title: '' }); }
  },
});
view.state;                                // 同步读取
view.setState({ tab: 'files' });           // 合并并重新渲染；值为 null 的键被删除
view.setState({}, { replace: true });      // 清空
```

注意：用户输入时宿主只更新状态，不会调用 `render`；只有动作处理完成、`refresh()` 或 `setState()` 后才重新渲染。所以依赖输入值的派生内容会在下一次渲染时更新。视图状态在插件重新加载后清空；需要持久保存的数据请放进 `inkcove.storage`。对应的宿主操作是 `ui.view.getState` 与 `ui.view.setState`，状态 JSON ≤ 256 KiB。

### 限制

- 视图树 JSON ≤ 256 KiB，节点 ≤ 2000 个，嵌套 ≤ 12 层；超出部分不绘制。
- 文字会被截断到合理长度；未知节点类型被忽略。
- 内容超过区域高度时可以用滚轮滚动。

## 对话框

```js
const name = await inkcove.ui.showInputBox({ title: '重命名', prompt: '新的标题', value: old });  // 取消 → undefined
const pick = await inkcove.ui.showQuickPick([{ label: '高', value: 3 }, { label: '低', value: 1 }], { placeholder: '优先级' });
if (await inkcove.ui.showConfirm('删除 3 项？', { danger: true, confirmLabel: '删除' })) { /* … */ }
```

对话框是模态的，由宿主用原生控件绘制；多个插件同时请求时排队，一次只显示一个。快速选择支持搜索，返回被选中的**原始项**。用户按 `Esc`、点击空白或关闭按钮时，输入框和快速选择得到 `undefined`，确认框得到 `false`。等待用户回答不计入插件的 CPU 时间片。底层操作是 `ui.prompt`，它在拦截器中不可用。

## 视图标题栏按钮

在 `contributes.menus["view/title"]` 中声明的命令显示为视图顶部右侧的按钮（最多 4 个），用 `when: "view == <视图 id>"` 指定显示在哪个视图上，命令收到 `{ view }` 参数。见 [12](12-context-and-menus.md)。

## 打开视图与文件

```js
inkcove.ui.openView('board');               // right-sidebar / sidebar 视图 → 打开右侧栏；navigation 视图 → 切换到插件页面
inkcove.ui.openFile('读书笔记/三体.md');      // 需要 workspace-read
inkcove.ui.insertText('> 摘录\n');           // 需要 workspace-write，插入到活动编辑器光标处
```

## 设计建议

- 视图是**状态的函数**：把数据放在 `inkcove.storage` 或模块变量里，把界面状态（输入中的文字、当前标签页）放在视图状态里，`render(state)` 只负责把两者变成节点树。
- 给需要提交的输入放进 `form`，让用户可以回车提交；只在确实需要即时响应时给控件加 `id`。
- 列表很长时只显示前若干项，并提供“打开完整列表”的按钮（打开一个生成的 Markdown 文件往往比在侧栏里展示几百行更好用）。
- 状态栏文字保持简短（≤ 12 个汉字），把细节放在 `tooltip` 或点击后打开的视图里。插件项画在内置控件之间最宽的空隙中；空间不足时文字被截断（悬停显示完整文字或 `tooltip`），连 40 像素都没有时暂不显示。
- 不要在 `render()` 中调用耗时的工具或网络：先在命令或事件中取数据并缓存，再 `refresh()`。

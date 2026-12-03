# 01 架构

## 总览

```text
┌──────────────────────────── Inkcove 应用（界面线程） ────────────────────────────┐
│ 命令面板 · 快捷键 · 状态栏 · 右侧栏 / 导航页视图 · 保存 · AI 面板 · 文件监视   │
│            │ 事件 / 拦截                       ▲ UiRequest（WM_APP_PLUGINS 唤醒） │
└────────────┼───────────────────────────────────┼───────────────────────────────┘
             ▼                                   │
┌─────────────────────── mochi-plugin-host（Rust）───────────────────────────────┐
│ 发现与信任 · 注册表（命令/视图/状态栏/拦截器/订阅/AI 工具） · 激活调度          │
│ 权限门：每个 __host.call(op, json) 先查 catalog::OPS 与清单权限                 │
│ 原生服务：与 Inkcove AI 同一套 ToolRegistry（受用户的 AI 文件夹权限约束）          │
└──────┬──────────────────────┬──────────────────────┬────────────────────────────┘
       ▼                      ▼                      ▼
  QuickJS 隔离线程        QuickJS 隔离线程        QuickJS 隔离线程   … 每个插件一个
  （插件 A：48 MiB 上限）  （插件 B）              （插件 C）
```

| 组件 | 位置 | 职责 |
| --- | --- | --- |
| 清单与校验 | `crates/mochi-core/src/extensions/plugins/` | `Manifest`、贡献点、版本与快捷键解析、内容指纹 |
| 插件宿主 | `crates/mochi-plugin-host/src/host.rs` | 发现、信任、激活、事件路由、拦截链、宿主操作实现 |
| 登记表 | `crates/mochi-plugin-host/src/catalog.rs` | 全部钩子点、宿主操作、内置命令的唯一来源 |
| 隔离线程 | `crates/mochi-plugin-host/src/isolate.rs` | QuickJS 运行时、内存与 CPU 限额、计时器、任务队列 |
| JS 运行库 | `crates/mochi-plugin-host/src/prelude.js` | 全局 `inkcove` 对象、CommonJS 加载器、console、计时器 |
| AI 衔接 | `crates/mochi-plugin-host/src/ai_bridge.rs` | 插件 AI 工具执行器与 Skill 注入 |
| 应用衔接 | `crates/mochi-app/src/app/plugin_runtime.rs` | 把界面事件翻译成钩子、执行插件界面请求、绘制状态栏项与视图 |
| 视图渲染 | `crates/mochi-app/src/ui/plugin_view.rs` | 声明式视图树 → 原生绘制与命中区域 |
| 类型声明 | `plugins/sdk/inkcove.d.ts` | TypeScript 声明（`inkcove-plugin types` 输出同一份） |

## 为什么是 JavaScript + QuickJS

- JavaScript 可直接用于插件开发，TypeScript 可编译为 CommonJS 后运行。
- **低内存**：QuickJS 运行时只有几百 KiB；每个插件的堆有硬上限（默认 48 MiB）。Inkcove 不使用 WebView，也不为插件启动浏览器进程。
- **可中断**：宿主通过中断回调为每次调用设置 CPU 时间片，超时调用会被终止。
- **可控边界**：插件没有 `require('fs')`、没有网络套接字、没有进程 API。一切能力只能经由 `inkcove` 对象调用宿主，每次调用都过权限门。

自研语言也能提供隔离，但作者需要学习新语言；WebAssembly 插件需要额外工具链。QuickJS 在运行隔离与开发门槛之间做了折中。

## 一次调用的路径

以 `await inkcove.workspace.readFile('笔记/a.md')` 为例：

1. 运行库把它变成 `tools.call('file_read', { path })`，再调用原生函数 `__host.call('tools.call', json)`。
2. 宿主在 `catalog::OPS` 中查到 `tools.call`；该操作在拦截器中禁用，当前不在拦截器里，继续。
3. 宿主询问原生工具注册表：`file_read` 需要 `read_file` 动作 → 映射为插件权限 `workspace-read`。清单没有声明就立即拒绝。
4. 调用 Inkcove 原生 `ToolRegistry`。这与 Inkcove AI 使用的是**同一套注册表**：用户在 AI 设置中关闭的路径或动作，插件也无法访问；写入可能变成待用户批准的提案。
5. 结果以 JSON 返回。异步 API 在宿主执行原生操作期间暂停插件的 CPU 计时。

## 激活模型

插件默认**懒激活**：宿主读取清单后立即登记命令、视图、快捷键和 AI 工具（命令面板里马上可见），但不执行任何代码。直到：

- 用户执行它的命令、打开它的视图、AI 调用它的工具；
- 发生它在 `activationEvents` 中声明的事件；
- 它声明了 `onStartup`、`*`，或没有任何贡献点和激活事件（视为启动激活）。

激活即运行 `main` 入口并调用其导出的 `activate(context, inkcove)`。激活期间到达的任务（事件、命令）排队，激活完成后按顺序处理。`activate` 抛出异常或超时（5 秒 CPU / 20 秒总时长），插件进入 `failed` 状态并在设置页显示原因。

状态机：

```text
inactive ──激活──▶ activating ──成功──▶ active ──超时 3 次 / 内存不足──▶ halted
    │                   └──失败──▶ failed
 untrusted（代码插件未获信任）   disabled（用户停用）   declarative（v2 无代码）
```

## 线程与时序

- 每个插件一个线程、一个 QuickJS 运行时，插件之间互不阻塞。
- **事件（event）** 异步投递：宿主把任务放进插件队列后立即返回，界面不等待。
- **拦截器（filter）** 同步执行：界面线程在保存、发送 AI 消息、执行命令前等待拦截链完成。单个拦截器 250 ms CPU 时间片，整条链 1200 ms 总预算，超出的插件被跳过。拦截器中禁止调用可能阻塞的操作（见 04 中“拦截器中可用”一列）。
- 插件的界面请求（提示、打开文件、插入文字、执行内置命令、打开视图）进入宿主发件箱，由 `WM_APP_PLUGINS` 唤醒界面线程处理。插件从不直接触碰窗口。
- 插件对自己发起的动作不会触发自己的拦截器（例如插件 A 执行命令时，A 的 `command.willExecute` 拦截器不运行），避免递归。

## 数据位置

| 内容 | 位置 |
| --- | --- |
| 已安装插件 | `<工作区>/.mochi/plugins/<id>/` |
| 插件私有存储 | `<工作区>/.mochi/plugin-data/<id>/storage.json`（≤ 4 MiB） |
| 插件配置 | `<工作区>/.mochi/plugin-data/<id>/config.json` |
| 本机信任记录 | 应用设置 `app.plugins.trustedCode`（不随工作区同步） |
| 开发者目录 | 应用设置 `app.plugins.developmentPaths` |

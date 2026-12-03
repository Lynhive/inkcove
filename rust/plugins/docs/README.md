# Inkcove 插件开发手册

Inkcove 的插件系统支持使用 JavaScript（或编译为 JavaScript 的 TypeScript）扩展编辑器，可注册命令和快捷键、监听与拦截应用事件、添加状态栏和侧栏界面、调用受权限控制的原生工具，并为 Inkcove AI 提供工具和 Skill。

设计参考了 VS Code 扩展体系：**清单声明贡献点，代码按需激活，所有能力经由一个受权限约束的 API 对象 `inkcove` 暴露**。插件代码运行在内存受限的 QuickJS 沙箱中，界面由宿主使用原生控件绘制。

## 目录

| 章节 | 内容 |
| --- | --- |
| [01 架构](01-architecture.md) | 宿主、隔离线程、权限门、激活模型、线程与时序 |
| [02 快速开始](02-getting-started.md) | 十分钟写出第一个插件、调试、打包、安装 |
| [03 清单参考](03-manifest.md) | `manifest.json` 的每个字段、激活事件、贡献点 |
| [04 API 参考](04-api-reference.md) | `inkcove` 对象的全部命名空间与宿主操作 |
| [05 钩子与事件](05-hooks-and-events.md) | 全部钩子点、载荷、订阅 / 拦截 / 触发自定义事件 |
| [06 界面与视图](06-ui-and-views.md) | 命令面板、快捷键、状态栏、声明式视图 |
| [07 AI 集成](07-ai-integration.md) | 为 Inkcove AI 提供工具与 Skill，拦截 AI 消息 |
| [08 安全与权限](08-security-and-permissions.md) | 权限清单、信任模型、资源限额 |
| [09 测试与调试](09-testing-and-debugging.md) | `inkcove-plugin` 命令行、开发者目录热重载、日志 |
| [10 最佳实践](10-best-practices.md) | 性能、可靠性、发布清单 |
| [11 扩展宿主本身](11-extending-the-host.md) | 源码级定制：新增钩子点、宿主操作与内置命令 |
| [12 上下文键、when 条件与菜单](12-context-and-menus.md) | 上下文键、when 表达式、enablement、右键菜单与视图标题栏按钮 |
| [13 中间件与可替换服务](13-middleware-and-services.md) | before / after / around / onError 中间件、冲突诊断、搜索 / 预览 / 格式化 / 工作流节点服务、领域钩子 |
| [14 AI 工作流](14-ai-workflows.md) | 插件 Agent、上下文提供者、模型服务与路由、工具执行策略、`inkcove.ai.run` 多 Agent 编排 |
| [15 安全 2.0](15-security-2.md) | 能力范围、权限变化与撤销、导出白名单、预算、审计 |
| [16 SDK、打包与发布](16-sdk-and-publishing.md) | `inkcove-plugin` 命令行、测试文件、`.inkcove-plugin` 包与签名、私有仓库、更新与回滚 |
| [17 主题、图标包、语法与布局](17-themes-icons-layouts.md) | 外观类声明式贡献 |
| [18 API 稳定性契约](18-api-stability.md) | 版本、提案、弃用与迁移、兼容承诺 |

## 示例插件

[`plugins/examples/`](../examples) 中的示例由宿主测试（`bundled_examples_validate_and_activate`）校验清单和激活流程：

| 示例 | 演示内容 |
| --- | --- |
| [`hello-world`](../examples/hello-world) | 命令、快捷键、配置项、提示消息、懒激活 |
| [`word-count`](../examples/word-count) | 启动激活、状态栏、文档事件、原生工具、`require` 拆分模块 |
| [`save-formatter`](../examples/save-formatter) | `document.willSave` 拦截器、配置开关、导出函数供其他插件调用 |
| [`ai-toolkit`](../examples/ai-toolkit) | AI 工具、AI Skill、`ai.willSendMessage` 拦截器 |
| [`reading-board`](../examples/reading-board) | 右侧栏与导航页视图、视图交互、私有存储、自定义事件、文件事件 |
| [`task-board`](../examples/task-board) | 表单、输入框、选择、开关、标签页、表格、树、视图状态、对话框、菜单、上下文键与 when |
| [`ai-reviewer`](../examples/ai-reviewer) | 插件 Agent、补充上下文、工具执行策略、模型路由、回复后处理、`inkcove.ai.run` 双 Agent 流水线 |
| [`markdown-services`](../examples/markdown-services) | 搜索提供者、格式化器、文件预览、工作流节点、`before` / `after` / `onError` 中间件 |
| [`dusk-theme`](../examples/dusk-theme) | 纯声明式外观：主题、图标包、语法高亮、布局预设 |

## 三种扩展层次

1. **声明式插件（manifestVersion 2）**：只有 JSON，没有代码，展示静态界面。适合简单入口。
2. **代码插件（manifestVersion 3）**：本手册的主体。几乎所有日常定制都在这一层完成。
3. **源码级扩展**：Inkcove 是开源的。当插件 API 尚缺少所需扩展点时，可参照 [11 扩展宿主本身](11-extending-the-host.md) 在 Rust 源码中新增钩子点或宿主操作（通常仅需十几行代码，且会自动同步到 TypeScript 声明、手册校验与 AI Skill 中）。

## 让 Inkcove AI 帮你写插件

Inkcove AI 内置“插件创作”Skill（来源：`crates/mochi-core/assets/plugin-development-guide.md`）。可使用该 Skill 生成工程，并通过控制台工具 `plugins_manage` 将工程加入开发者目录、查看运行日志和迭代修改。

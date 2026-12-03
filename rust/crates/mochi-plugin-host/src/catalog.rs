//! 钩子点、宿主 API 操作与内置命令的唯一登记表。
//!
//! 文档、TypeScript 声明、AI Skill 和权限检查都以这里为准；
//! `tests` 会校验手册与 `inkcove.d.ts` 覆盖了每一项，新增条目时必须同步文档。
pub use mochi_core::plugins::api::Stability;
use mochi_core::plugins::Permission;

/// 钩子种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookKind {
    /// 通知：异步投递，插件无法改变宿主行为。
    Event,
    /// 拦截器：同步瀑布式调用，按优先级依次修改载荷，可声明取消。
    Filter,
}

impl HookKind {
    pub fn wire(self) -> &'static str {
        match self {
            HookKind::Event => "event",
            HookKind::Filter => "filter",
        }
    }
}

/// 一个宿主钩子点。
#[derive(Debug, Clone, Copy)]
pub struct HookSpec {
    pub name: &'static str,
    pub kind: HookKind,
    /// 订阅或拦截所需的插件权限。
    pub permission: Option<Permission>,
    /// 拦截器能否取消宿主动作。
    pub cancellable: bool,
    /// 载荷字段说明（`字段: 类型`，逗号分隔）；`*` 表示拦截器可修改的字段。
    pub payload: &'static str,
    pub description: &'static str,
    pub stability: Stability,
}

pub const HOOKS: &[HookSpec] = &[
    HookSpec {
        name: "workspace.opened",
        kind: HookKind::Event,
        permission: None,
        cancellable: false,
        payload: "root: string",
        description: "插件宿主为当前工作区启动完成，所有 onStartup 插件已激活。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "workspace.willClose",
        kind: HookKind::Event,
        permission: None,
        cancellable: false,
        payload: "root: string",
        description: "切换工作区或退出应用之前。处理器应尽快完成，宿主随后停用所有插件。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "document.opened",
        kind: HookKind::Event,
        permission: Some(Permission::WorkspaceRead),
        cancellable: false,
        payload: "path: string, title: string",
        description: "一个文件标签被打开。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "document.closed",
        kind: HookKind::Event,
        permission: Some(Permission::WorkspaceRead),
        cancellable: false,
        payload: "path: string",
        description: "一个文件标签被关闭。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "document.activated",
        kind: HookKind::Event,
        permission: Some(Permission::WorkspaceRead),
        cancellable: false,
        payload: "path: string | null, title: string",
        description: "活动标签切换。切到非文件页面时 path 为 null。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "document.willSave",
        kind: HookKind::Filter,
        permission: Some(Permission::WorkspaceWrite),
        cancellable: false,
        payload: "path: string, *content: string",
        description:
            "文本文档写盘之前。修改 content 即改变写入磁盘与编辑器中的内容；不能取消保存。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "document.saved",
        kind: HookKind::Event,
        permission: Some(Permission::WorkspaceRead),
        cancellable: false,
        payload: "path: string",
        description: "文档已成功写盘。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "file.created",
        kind: HookKind::Event,
        permission: Some(Permission::WorkspaceRead),
        cancellable: false,
        payload: "path: string, directory: boolean",
        description: "工作区中出现新文件或文件夹（含外部程序创建）。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "file.changed",
        kind: HookKind::Event,
        permission: Some(Permission::WorkspaceRead),
        cancellable: false,
        payload: "path: string",
        description: "文件内容在磁盘上发生变化（含Inkcove自身保存）。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "file.deleted",
        kind: HookKind::Event,
        permission: Some(Permission::WorkspaceRead),
        cancellable: false,
        payload: "path: string, directory: boolean",
        description: "文件或文件夹被删除。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "file.renamed",
        kind: HookKind::Event,
        permission: Some(Permission::WorkspaceRead),
        cancellable: false,
        payload: "oldPath: string, path: string, directory: boolean",
        description: "文件或文件夹被重命名或移动。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "settings.changed",
        kind: HookKind::Event,
        permission: None,
        cancellable: false,
        payload: "revision: number",
        description: "应用设置有变化。需要具体值时用 inkcove.settings.get 回读。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "command.willExecute",
        kind: HookKind::Filter,
        permission: None,
        cancellable: true,
        payload: "id: string, args: any, source: string",
        description: "命令面板、快捷键或插件即将执行一个命令。可取消；不可改写命令 ID。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "command.executed",
        kind: HookKind::Event,
        permission: None,
        cancellable: false,
        payload: "id: string, source: string",
        description: "一个内置或插件命令已派发执行。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "ai.willSendMessage",
        kind: HookKind::Filter,
        permission: Some(Permission::AiWrite),
        cancellable: true,
        payload: "*text: string, sessionId: string | null",
        description:
            "用户在 AI 面板发送消息之前。可改写 text 或取消发送（取消原因会显示在输入框下方）。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "ai.messageSent",
        kind: HookKind::Event,
        permission: Some(Permission::AiRead),
        cancellable: false,
        payload: "text: string, sessionId: string | null",
        description: "用户消息已提交给 AI。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "ai.responseCompleted",
        kind: HookKind::Event,
        permission: Some(Permission::AiRead),
        cancellable: false,
        payload: "text: string, sessionId: string | null, finishReason: string",
        description: "AI 完成一次回复（包括失败结束，finishReason 为 error）。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "ai.willSelectModel",
        kind: HookKind::Filter,
        permission: Some(Permission::AiWrite),
        cancellable: false,
        payload: "*provider: string, *model: string, agentId: string, message: string",
        description: "Inkcove AI 选定模型之前（模型路由）。可把请求改派到另一个服务商或模型，例如按消息长度、Agent 或时间段路由；provider 可以是插件模型服务 plugin:<插件 id>/<服务 id>。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "ai.tool.willExecute",
        kind: HookKind::Filter,
        permission: Some(Permission::AiWrite),
        cancellable: false,
        payload: "name: string, args: object, agentId: string, *decision: string, *reason: string",
        description: "AI 即将执行一个工具（工具执行策略）。decision 初始为 allow；改为 deny 拒绝执行（reason 回给模型），改为 ask 先请用户确认。只能收紧不能放宽：用户 AI 权限仍然生效。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "ai.tool.executed",
        kind: HookKind::Event,
        permission: Some(Permission::AiRead),
        cancellable: false,
        payload: "name: string, agentId: string, ok: boolean, durationMs: number",
        description: "AI 执行完一个工具（含被策略拒绝的调用，ok 为 false）。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "ai.responseWillComplete",
        kind: HookKind::Filter,
        permission: Some(Permission::AiWrite),
        cancellable: false,
        payload: "*content: string, sessionId: string | null, agentId: string",
        description: "AI 最终回复写入会话之前（消息处理器）。可改写 content，例如追加引用、脱敏或格式化。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "navigation.changed",
        kind: HookKind::Event,
        permission: None,
        cancellable: false,
        payload: "mainView: string, path: string | null",
        description: "主区域切换到另一个页面或文件。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "window.focusChanged",
        kind: HookKind::Event,
        permission: None,
        cancellable: false,
        payload: "focused: boolean",
        description: "Inkcove窗口获得或失去系统焦点。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "search.willQuery",
        kind: HookKind::Filter,
        permission: Some(Permission::WorkspaceRead),
        cancellable: false,
        payload: "*query: string, scope: string",
        description: "全局搜索执行之前。可改写查询，例如展开同义词或别名。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "search.performed",
        kind: HookKind::Event,
        permission: Some(Permission::WorkspaceRead),
        cancellable: false,
        payload: "query: string, results: number",
        description: "全局搜索完成。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "notification.willShow",
        kind: HookKind::Filter,
        permission: None,
        cancellable: true,
        payload: "*message: string, level: string, source: string",
        description: "应用内提示显示之前。可改写文字或取消显示（source 为 app 或插件 id）；权限请求等安全对话框不经过这里。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "terminal.commandExecuted",
        kind: HookKind::Event,
        permission: Some(Permission::ShellLaunch),
        cancellable: false,
        payload: "command: string, exitCode: number | null, cwd: string",
        description: "控制台或 AI 运行的终端命令结束。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "schedule.changed",
        kind: HookKind::Event,
        permission: Some(Permission::WorkspaceRead),
        cancellable: false,
        payload: "source: string",
        description: "日程或任务数据发生变化（新建、修改、完成、删除）。需要具体内容时用日程工具回读。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "workflow.runCompleted",
        kind: HookKind::Event,
        permission: None,
        cancellable: false,
        payload: "workflowId: string, runId: string, status: string",
        description: "一次工作流运行结束（status 为 succeeded / failed / cancelled）。",
        stability: Stability::Stable,
    },
    HookSpec {
        name: "hook.failed",
        kind: HookKind::Event,
        permission: None,
        cancellable: false,
        payload: "hook: string, plugin: string, error: string",
        description: "某个插件的拦截器或中间件失败或超时，宿主已跳过它。用于诊断插件之间的冲突。",
        stability: Stability::Stable,
    },
];

pub fn hook(name: &str) -> Option<&'static HookSpec> {
    HOOKS.iter().find(|h| h.name == name)
}

/// 订阅模式是否匹配：精确名、`前缀.*` 或 `*`。
pub fn pattern_matches(pattern: &str, name: &str) -> bool {
    pattern == "*"
        || pattern == name
        || pattern.strip_suffix(".*").is_some_and(|prefix| {
            name.len() > prefix.len()
                && name.starts_with(prefix)
                && name.as_bytes()[prefix.len()] == b'.'
        })
}

/// JavaScript 侧可调用的宿主操作（`__host.call(op, json)`）。
#[derive(Debug, Clone, Copy)]
pub struct OpSpec {
    pub op: &'static str,
    /// 宿主在执行前强制检查的插件权限；`None` 表示总是允许。
    pub permission: Option<Permission>,
    /// 拦截器执行期间是否禁止调用（可能阻塞界面线程或耗时较长的操作）。
    pub blocked_in_filter: bool,
    pub description: &'static str,
    pub stability: Stability,
}

pub const OPS: &[OpSpec] = &[
    OpSpec {
        op: "events.subscribe",
        permission: None,
        blocked_in_filter: false,
        description: "登记事件订阅（权限按具体钩子检查）",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "events.unsubscribe",
        permission: None,
        blocked_in_filter: false,
        description: "取消事件订阅",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "events.emit",
        permission: None,
        blocked_in_filter: false,
        description: "向插件总线广播 `<插件 id>.` 命名空间下的自定义事件",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "hooks.intercept",
        permission: None,
        blocked_in_filter: false,
        description: "登记拦截器（权限按具体钩子检查）",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "hooks.release",
        permission: None,
        blocked_in_filter: false,
        description: "注销拦截器",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "commands.register",
        permission: None,
        blocked_in_filter: false,
        description: "登记命令处理器",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "commands.unregister",
        permission: None,
        blocked_in_filter: false,
        description: "注销命令处理器",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "commands.execute",
        permission: None,
        blocked_in_filter: true,
        description: "执行内置命令或其他插件的命令",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "commands.list",
        permission: None,
        blocked_in_filter: false,
        description: "列出全部可执行命令",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ui.notify",
        permission: None,
        blocked_in_filter: false,
        description: "显示应用内提示",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ui.statusBar.set",
        permission: None,
        blocked_in_filter: false,
        description: "创建或更新状态栏条目",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ui.statusBar.remove",
        permission: None,
        blocked_in_filter: false,
        description: "移除状态栏条目",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ui.view.update",
        permission: None,
        blocked_in_filter: false,
        description: "提交声明式视图树",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ui.view.open",
        permission: None,
        blocked_in_filter: true,
        description: "打开插件页面视图",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ui.view.getState",
        permission: None,
        blocked_in_filter: false,
        description: "读取视图状态（控件值）",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ui.view.setState",
        permission: None,
        blocked_in_filter: true,
        description: "合并或替换视图状态，随后重新渲染",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ui.prompt",
        permission: None,
        blocked_in_filter: true,
        description: "显示输入框、快速选择或确认对话框，返回票据，用户回答后兑现 Promise",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "context.set",
        permission: None,
        blocked_in_filter: false,
        description: "设置本插件的上下文键（自动加 <插件 id>. 前缀），供 when 表达式使用",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "context.get",
        permission: None,
        blocked_in_filter: false,
        description: "读取上下文键（应用键或任一插件的键）",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "context.evaluate",
        permission: None,
        blocked_in_filter: false,
        description: "在当前上下文中求值 when 表达式",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ui.openFile",
        permission: Some(Permission::WorkspaceRead),
        blocked_in_filter: true,
        description: "在编辑器中打开工作区文件",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ui.insertText",
        permission: Some(Permission::WorkspaceWrite),
        blocked_in_filter: true,
        description: "在活动编辑器的光标处插入文字",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "tools.call",
        permission: None,
        blocked_in_filter: true,
        description: "调用Inkcove原生工具（权限按工具声明的动作检查）",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "tools.list",
        permission: None,
        blocked_in_filter: false,
        description: "列出插件可调用的原生工具名",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "storage.get",
        permission: Some(Permission::PluginStorage),
        blocked_in_filter: false,
        description: "读取插件私有键值",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "storage.set",
        permission: Some(Permission::PluginStorage),
        blocked_in_filter: false,
        description: "写入插件私有键值",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "storage.delete",
        permission: Some(Permission::PluginStorage),
        blocked_in_filter: false,
        description: "删除插件私有键值",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "storage.keys",
        permission: Some(Permission::PluginStorage),
        blocked_in_filter: false,
        description: "列出插件私有键",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "config.get",
        permission: None,
        blocked_in_filter: false,
        description: "读取插件配置（含清单默认值）",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "config.set",
        permission: None,
        blocked_in_filter: false,
        description: "修改插件配置",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "net.fetch",
        permission: Some(Permission::Network),
        blocked_in_filter: true,
        description: "发起 HTTP(S) 请求",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "plugins.list",
        permission: None,
        blocked_in_filter: false,
        description: "列出已安装插件及其状态",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "plugins.invoke",
        permission: None,
        blocked_in_filter: true,
        description: "调用另一插件 exports 上的函数",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ai.registerTool",
        permission: Some(Permission::AiWrite),
        blocked_in_filter: false,
        description: "为清单中声明的 AI 工具登记处理器",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "module.read",
        permission: None,
        blocked_in_filter: false,
        description: "读取插件包内的模块源码（require 使用）",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "asset.read",
        permission: None,
        blocked_in_filter: false,
        description: "读取插件包内的文本资源",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "hooks.next",
        permission: None,
        blocked_in_filter: false,
        description: "中间件 around 的续延：执行拦截链的剩余部分并返回结果（仅运行库内部使用）",
        stability: Stability::Internal,
    },
    OpSpec {
        op: "services.register",
        permission: None,
        blocked_in_filter: false,
        description: "为清单中声明的服务实现（上下文提供者、模型服务、工作流节点、搜索、预览、格式化）登记处理器",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "services.unregister",
        permission: None,
        blocked_in_filter: false,
        description: "注销服务实现",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ai.agents",
        permission: None,
        blocked_in_filter: false,
        description: "列出已启用插件贡献的 AI Agent",
        stability: Stability::Stable,
    },
    OpSpec {
        op: "ai.run",
        permission: Some(Permission::AiRun),
        blocked_in_filter: true,
        description: "无界面运行一轮 Inkcove AI Agent，工具调用受本插件权限约束",
        stability: Stability::Proposed("aiRun"),
    },
    OpSpec {
        op: "audit.list",
        permission: None,
        blocked_in_filter: false,
        description: "读取本插件的权限审计记录",
        stability: Stability::Stable,
    },
];

pub fn op(name: &str) -> Option<&'static OpSpec> {
    OPS.iter().find(|o| o.op == name)
}

/// 可替换或装饰的核心服务。插件在清单对应的贡献点声明实现，激活后用
/// `inkcove.services.register(service, id, impl)` 登记处理器；宿主按需激活插件并调用 `method`。
#[derive(Debug, Clone, Copy)]
pub struct ServiceSpec {
    pub name: &'static str,
    /// 清单 `contributes` 中声明实现的键。
    pub contribution: &'static str,
    /// 实现方法：`方法(参数) -> 返回`。
    pub method: &'static str,
    pub signature: &'static str,
    pub description: &'static str,
    /// 调用实现时插件仍须持有的权限（用户撤销后宿主不再调用它）。
    pub permission: Option<Permission>,
}

pub const SERVICES: &[ServiceSpec] = &[
    ServiceSpec {
        name: "ai.context",
        contribution: "aiContextProviders",
        method: "provide",
        signature: "provide({ message, sessionId, agentId, path }) -> string | { title, content } | null",
        description: "上下文提供者：每次 Inkcove AI 请求前提供一段补充上下文（单个最多 16 KiB）。",
        permission: Some(Permission::AiRead),
    },
    ServiceSpec {
        name: "ai.model",
        contribution: "aiModelProviders",
        method: "complete",
        signature: "complete({ model, messages, tools, temperature, maxTokens }) -> { content, toolCalls?, finishReason? }",
        description: "模型服务：让 Inkcove AI 使用插件提供的模型（经 ai.willSelectModel 或 Agent 的 modelProvider 选中）。",
        permission: Some(Permission::AiWrite),
    },
    ServiceSpec {
        name: "workflow.node",
        contribution: "workflowNodes",
        method: "run",
        signature: "run({ input, config, runId }) -> any",
        description: "工作流节点：在工作流编辑器中作为 plugin 节点使用，输出传给下游节点。",
        permission: None,
    },
    ServiceSpec {
        name: "search",
        contribution: "searchProviders",
        method: "search",
        signature: "search({ query, limit }) -> [{ title, detail?, path?, command?, args? }]",
        description: "搜索提供者：结果并入全局搜索，可指向文件或插件命令。",
        permission: Some(Permission::WorkspaceRead),
    },
    ServiceSpec {
        name: "preview",
        contribution: "previewProviders",
        method: "render",
        signature: "render({ path, content }) -> 视图节点",
        description: "文件预览：为声明的扩展名提供只读的声明式视图（替代默认的“无法预览”页面）。",
        permission: Some(Permission::WorkspaceRead),
    },
    ServiceSpec {
        name: "formatter",
        contribution: "formatters",
        method: "format",
        signature: "format({ path, content }) -> string",
        description: "格式化器：“格式化文档”命令对声明的扩展名调用，返回新的全文。",
        permission: Some(Permission::WorkspaceRead),
    },
];

pub fn service(name: &str) -> Option<&'static ServiceSpec> {
    SERVICES.iter().find(|s| s.name == name)
}

/// 插件可通过 `inkcove.commands.execute` 调用的内置命令，与命令面板一一对应。
pub const BUILTIN_COMMANDS: &[(&str, &str)] = &[
    ("mochi.newFile", "新建笔记（打开模板选择）"),
    ("mochi.newFolder", "新建文件夹"),
    ("mochi.newLinkFile", "新建链接文件"),
    ("mochi.newBase", "新建多维表格"),
    ("mochi.toggleSidebar", "显示/隐藏侧边栏"),
    ("mochi.toggleSourceMode", "切换源码模式"),
    ("mochi.splitRight", "向右拆分"),
    ("mochi.splitDown", "向下拆分"),
    ("mochi.paneAi", "在新窗格打开 AI"),
    ("mochi.nextPane", "聚焦下一个窗格"),
    ("mochi.closeSplit", "关闭拆分"),
    ("mochi.quickOpen", "快速打开文件"),
    ("mochi.globalSearch", "全局搜索"),
    ("mochi.toggleAiPanel", "显示/隐藏 AI 面板"),
    ("mochi.versionHistory", "版本历史"),
    ("mochi.settings", "打开设置"),
    ("mochi.save", "保存当前文档"),
    ("mochi.formatDocument", "用插件格式化器格式化当前文档"),
];

/// 插件不可经 `tools.call` 调用的工具：AI 会话内部机制、模拟用户输入与插件自管理
/// （防止插件给自己或其他插件提权）。
/// 应用提供给 when 表达式的上下文键。应用每帧同步这些键（只在变化时通知插件宿主）。
pub const CONTEXT_KEYS: &[(&str, &str)] = &[
    ("workspaceOpen", "已打开工作区"),
    (
        "mainView",
        "主区域：editor / home / recent / schedule / mochiAi / plugin / inbox / …",
    ),
    ("editorOpen", "主区域显示的是一个文件"),
    ("editorFocus", "键盘焦点在编辑器正文"),
    ("editorDirty", "当前文件有未保存修改"),
    ("editorHasSelection", "编辑器中有选中文字"),
    ("resourcePath", "当前文件的绝对路径"),
    ("resourceFilename", "当前文件名（含扩展名）"),
    ("resourceExtname", "当前文件扩展名，如 .md"),
    (
        "rightPanel",
        "右侧栏当前页签：outline / assistant / comments / plugin / …（未打开为空）",
    ),
    ("aiRunning", "Inkcove AI 正在生成回复"),
    ("isDark", "深色主题"),
    ("platform", "操作系统：windows"),
    ("locale", "界面语言：zh-CN / en"),
];

pub const DENIED_TOOLS: &[&str] = &[
    "skill_list",
    "skill_load",
    "agent_plan",
    "agenda_apply_change",
    "console_input",
    "plugins_manage",
    "marketplace_manage",
    "agent_definitions_manage",
    "updates_manage",
    "workspace_transfer",
    "console_workspace",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_patterns_match_namespaces() {
        let mut names: Vec<_> = HOOKS.iter().map(|h| h.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), HOOKS.len());
        let mut ops: Vec<_> = OPS.iter().map(|o| o.op).collect();
        ops.sort();
        ops.dedup();
        assert_eq!(ops.len(), OPS.len());
        assert!(pattern_matches("*", "file.created"));
        assert!(pattern_matches("file.*", "file.created"));
        assert!(!pattern_matches("file.*", "files.created"));
        assert!(!pattern_matches("file.*", "file"));
        assert!(pattern_matches("file.created", "file.created"));
    }

    #[test]
    fn only_filters_can_be_cancellable() {
        for hook in HOOKS {
            assert!(
                !hook.cancellable || hook.kind == HookKind::Filter,
                "{}",
                hook.name
            );
        }
    }
}

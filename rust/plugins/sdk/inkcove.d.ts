// Inkcove插件 API 类型声明（manifestVersion 3）。
//
// 用法：把本文件放进插件工程，在 tsconfig.json 中 "types": [] 并
//   /// <reference path="./inkcove.d.ts" />
// 编译目标：CommonJS、ES2020，例如 `esbuild src/main.ts --bundle --format=cjs --outfile=main.js`。
// 运行时全局对象 `inkcove` 与 `require('inkcove')` 等价；`mochi` 与 `require('mochi')` 保留为兼容别名。宿主版本：1.4。

declare namespace inkcove {
  /** 宿主版本，例如 "1.4.0"。 */
  const version: string;

  /** 插件 API 版本与本插件启用的实验性提案（见手册第 18 章）。 */
  const api: { readonly version: string; readonly proposals: readonly string[] };

  /** 当前插件的信息。 */
  const plugin: {
    readonly id: string;
    readonly name: string;
    readonly version: string;
    /** 插件包所在目录（只读）。 */
    readonly path: string;
    /** 插件私有数据目录：<工作区>/.mochi/plugin-data/<id>。 */
    readonly dataPath: string;
  };

  /** 可释放资源。所有注册函数都返回 Disposable；放进 context.subscriptions 即可在停用时自动释放。 */
  class Disposable {
    constructor(dispose: () => void);
    dispose(): void;
    static from(...items: Array<{ dispose(): void } | undefined>): Disposable;
  }

  /** activate(context) 收到的上下文。 */
  interface PluginContext {
    readonly subscriptions: Array<{ dispose(): void }>;
    readonly plugin: typeof plugin;
    readonly workspaceRoot: string;
    readonly storagePath: string;
  }

  // ------------------------------------------------------------------ 钩子载荷

  interface HookPayloads {
    'workspace.opened': { root: string };
    'workspace.willClose': { root: string };
    'document.opened': { path: string; title: string };
    'document.closed': { path: string };
    'document.activated': { path: string | null; title: string };
    'document.willSave': { path: string; content: string };
    'document.saved': { path: string };
    'file.created': { path: string; directory: boolean };
    'file.changed': { path: string };
    'file.deleted': { path: string; directory: boolean };
    'file.renamed': { oldPath: string; path: string; directory: boolean };
    'settings.changed': { revision: number };
    'command.willExecute': { id: string; args: unknown[]; source: string };
    'command.executed': { id: string; source: string };
    'ai.willSendMessage': { text: string; sessionId: string | null };
    'ai.messageSent': { text: string; sessionId: string | null };
    'ai.responseCompleted': { text: string; sessionId: string | null; finishReason: string };
    /** 改写 provider（空为用户的模型服务，或 plugin:<插件 id>/<服务 id>）与 model。 */
    'ai.willSelectModel': { provider: string; model: string; agentId: string; message: string };
    /** decision：allow（默认）、deny 或 ask（请用户确认）；reason 交给模型或显示给用户。 */
    'ai.tool.willExecute': { name: string; args: Record<string, any>; agentId: string; decision: 'allow' | 'deny' | 'ask'; reason: string };
    'ai.tool.executed': { name: string; agentId: string; ok: boolean; durationMs: number };
    'ai.responseWillComplete': { content: string; sessionId: string | null; agentId: string };
    'navigation.changed': { mainView: string; path: string | null };
    'window.focusChanged': { focused: boolean };
    'search.willQuery': { query: string; scope: string };
    'search.performed': { query: string; results: number };
    /** 可改写 message 或取消（不显示这条提示）。 */
    'notification.willShow': { message: string; level: string; source: string };
    'terminal.commandExecuted': { command: string; exitCode: number | null; cwd: string };
    'schedule.changed': { source: string };
    'workflow.runCompleted': { workflowId: string; runId: string; status: string };
    'hook.failed': { hook: string; plugin: string; error: string };
  }

  /** 可拦截（filter）的钩子。 */
  type FilterHook =
    | 'document.willSave' | 'command.willExecute' | 'ai.willSendMessage' | 'ai.willSelectModel'
    | 'ai.tool.willExecute' | 'ai.responseWillComplete' | 'search.willQuery' | 'notification.willShow';
  /** 通知（event）钩子。 */
  type EventHook = Exclude<keyof HookPayloads, FilterHook>;

  interface FilterContext {
    readonly hook: FilterHook;
    /** 当前阶段。 */
    readonly phase: 'before' | 'after';
    /** 取消宿主动作（仅 command.willExecute、ai.willSendMessage、notification.willShow 可取消）。 */
    cancel(reason?: string): void;
    readonly cancelled: boolean;
  }

  /**
   * 拦截器：可以直接修改 payload，或返回一个新对象。只有钩子文档中标 * 的字段会被宿主采纳。
   * 必须在 250 ms 内完成，不能调用 tools/net/commands.execute 等可能阻塞的 API，也不能等待计时器。
   */
  type Interceptor<K extends FilterHook> = (
    payload: HookPayloads[K],
    ctx: FilterContext,
  ) => void | HookPayloads[K] | Promise<void | HookPayloads[K]>;

  namespace events {
    /** 订阅宿主事件、`前缀.*` 通配或其他插件的自定义事件。 */
    function on<K extends EventHook>(name: K, handler: (payload: HookPayloads[K], name: K) => unknown): Disposable;
    function on(name: string, handler: (payload: any, name: string) => unknown): Disposable;
    function once<K extends EventHook>(name: K, handler: (payload: HookPayloads[K]) => unknown): Disposable;
    function once(name: string, handler: (payload: any) => unknown): Disposable;
    /** 广播自定义事件。名称必须以 `<插件 id>.` 开头；载荷须可 JSON 序列化（≤ 1 MiB）。 */
    function emit(name: string, payload?: unknown): void;
  }

  /** 中间件（手册第 13 章）。 */
  interface Middleware<K extends FilterHook> {
    /** 越大越先执行（-1000…1000，默认 0）；after 按相反顺序执行。 */
    priority?: number;
    before?: Interceptor<K>;
    after?: Interceptor<K>;
    /** 包裹链的剩余部分（需要提案 hooksAround）。不调用 next 即短路。 */
    around?: (payload: HookPayloads[K], next: (payload?: HookPayloads[K]) => Promise<HookPayloads[K]>, ctx: FilterContext) => HookPayloads[K] | void | Promise<HookPayloads[K] | void>;
    /** 本插件阶段函数抛错时调用；返回新载荷即恢复，再次抛出则宿主跳过并广播 hook.failed。 */
    onError?: (error: Error, payload: HookPayloads[K], ctx: FilterContext) => HookPayloads[K] | void | Promise<HookPayloads[K] | void>;
  }

  namespace hooks {
    /** 登记中间件。事件钩子上只接受 after（等价于 events.on）。 */
    function use<K extends FilterHook>(name: K, middleware: Middleware<K>): Disposable;
    function use<K extends EventHook>(name: K, middleware: { after: (payload: HookPayloads[K]) => unknown }): Disposable;
    /** @deprecated 自 API 1.2 起改用 use(name, { before, priority })；2.0 移除。 */
    function intercept<K extends FilterHook>(name: K, interceptor: Interceptor<K>, options?: { priority?: number }): Disposable;
  }

  // ------------------------------------------------------------------ 命令

  type BuiltinCommand =
    | 'mochi.newFile' | 'mochi.newFolder' | 'mochi.newLinkFile' | 'mochi.newBase'
    | 'mochi.toggleSidebar' | 'mochi.toggleSourceMode' | 'mochi.splitRight' | 'mochi.splitDown'
    | 'mochi.paneAi' | 'mochi.nextPane' | 'mochi.closeSplit' | 'mochi.quickOpen'
    | 'mochi.globalSearch' | 'mochi.toggleAiPanel' | 'mochi.versionHistory' | 'mochi.settings'
    | 'mochi.save' | 'mochi.formatDocument';

  namespace commands {
    /**
     * 为命令登记处理器。ID 必须以 `<插件 id>.` 开头；清单中未声明的命令须提供 title，
     * 它会在本次会话内出现在命令面板中。
     */
    function register(
      id: string,
      handler: (...args: any[]) => unknown,
      options?: { title?: string; category?: string; description?: string },
    ): Disposable;
    /** 执行内置命令（兼容命令 ID mochi.*）或任意插件命令；返回处理器的返回值（内置命令为 null）。 */
    function execute<T = unknown>(id: BuiltinCommand | string, ...args: unknown[]): Promise<T>;
    function list(): Array<{ id: string; title: string; plugin: string | null }>;
  }

  // ------------------------------------------------------------------ 界面

  type Tone = 'default' | 'muted' | 'accent' | 'success' | 'warning' | 'danger';
  /** 选项：字符串，或带显示文字的任意值。 */
  type ViewOption = string | { value: unknown; label?: string };
  /** 视图状态：控件按 name 保存的值（输入文字、勾选、选择、当前标签页、树展开、表格排序）。 */
  type ViewState = Record<string, any>;

  /**
   * 声明式视图节点。宿主用Inkcove原生控件和主题绘制，不执行 HTML/CSS。
   * 控件的值保存在视图状态中（按 name）：界面直接更新状态并重绘，带 id 的控件在值变化时
   * 额外触发 onAction(id, 新值, 状态)。
   */
  type ViewNode =
    | { type: 'column' | 'section'; title?: string; children?: ViewNode[] }
    | { type: 'row'; children?: ViewNode[] }
    | { type: 'text'; text: string; style?: 'title' | 'heading' | 'body' | 'caption' | 'code'; tone?: Tone }
    | { type: 'badge'; text: string; tone?: Tone }
    | { type: 'button'; id: string; label: string; variant?: 'primary' | 'secondary' | 'danger'; value?: unknown; disabled?: boolean }
    | { type: 'list'; items: Array<{ id?: string; label: string; description?: string; badge?: string; value?: unknown; disabled?: boolean }> }
    | { type: 'keyValue'; items: Array<{ key: string; value: string }> }
    | { type: 'progress'; value: number; label?: string }
    | { type: 'divider' }
    /** 输入框。回车：有 id 时触发 onAction(id, 文字)，否则提交所在表单。多行输入框中 Ctrl+Enter 提交。 */
    | { type: 'input'; name: string; id?: string; label?: string; placeholder?: string; value?: string; multiline?: boolean; rows?: number; width?: number; disabled?: boolean }
    | { type: 'checkbox' | 'toggle'; name: string; id?: string; label?: string; checked?: boolean; disabled?: boolean }
    | { type: 'select'; name: string; id?: string; label?: string; options: ViewOption[]; value?: unknown; placeholder?: string; width?: number; disabled?: boolean }
    /** 表单：提交按钮触发 onAction(id, { 表单内各控件 name: 值 })。 */
    | { type: 'form'; id: string; submitLabel?: string; title?: string; disabled?: boolean; children?: ViewNode[] }
    /** 标签页：状态 name 保存当前标签 id。 */
    | { type: 'tabs'; name: string; id?: string; tabs: Array<{ id: string; label: string; children?: ViewNode[] }> }
    /** 表格：sortable 时点击表头排序（状态 name 保存 { key, desc }）；rowAction 时点击行触发 onAction(rowAction, row.value ?? 行号)。 */
    | { type: 'table'; name?: string; id?: string; sortable?: boolean; rowAction?: string; columns: Array<{ key: string; title: string; width?: number }>; rows: Array<Record<string, unknown>> }
    /** 树：状态 name 保存展开的节点 id 数组；action 时点击节点触发 onAction(action, item.value ?? item.id)。 */
    | { type: 'tree'; name: string; action?: string; items: TreeItem[] };

  interface TreeItem {
    id: string;
    label: string;
    description?: string;
    value?: unknown;
    /** 没有保存的展开状态时是否默认展开。 */
    expanded?: boolean;
    children?: TreeItem[];
  }

  interface ViewProvider {
    /** 返回视图树；可异步。宿主首次显示视图、调用 refresh() / setState() 或处理完动作后调用。 */
    render(state: ViewState): ViewNode | Promise<ViewNode>;
    /** 用户点击 button、带 id 的 list 项或控件值变化。处理完成后宿主自动重新 render。 */
    onAction?(action: string, value: any, state: ViewState): unknown;
  }

  interface ViewHandle extends Disposable {
    readonly id: string;
    /** 当前视图状态（同步读取）。 */
    readonly state: ViewState;
    /** 合并（或 replace 时替换）视图状态并重新渲染；值为 null 的键被删除。 */
    setState(patch: ViewState, options?: { replace?: boolean }): void;
    refresh(): unknown;
  }

  interface QuickPickItem {
    label: string;
    description?: string;
    [key: string]: unknown;
  }

  interface StatusBarItem {
    readonly id: string;
    text: string;
    tooltip: string;
    /** 点击时执行的命令 ID。 */
    command: string | null;
    /** when 表达式；不成立时不显示。 */
    when: string;
    show(): StatusBarItem;
    hide(): StatusBarItem;
    dispose(): void;
  }

  namespace ui {
    /** 构造视图节点：h('button', { id: 'go', label: '开始' })，字符串子节点会变为 text。 */
    function h(type: ViewNode['type'], props?: Record<string, unknown> | null, ...children: Array<ViewNode | string | null | undefined | false>): ViewNode;
    function showInformationMessage(message: string): void;
    function showWarningMessage(message: string): void;
    function showErrorMessage(message: string): void;
    function createStatusBarItem(options?: { id?: string; text?: string; tooltip?: string; command?: string; alignment?: 'left' | 'right'; priority?: number; when?: string }): StatusBarItem;
    /** 为清单 contributes.views 中声明的视图提供内容。 */
    function registerView(id: string, provider: ViewProvider | ((state: ViewState) => ViewNode | Promise<ViewNode>)): ViewHandle;
    /** 输入框对话框；用户取消时为 undefined。 */
    function showInputBox(options?: { title?: string; prompt?: string; placeholder?: string; value?: string }): Promise<string | undefined>;
    /** 可搜索的选择列表；返回被选中的原始项，取消时为 undefined。最多 500 项。 */
    function showQuickPick<T extends string | QuickPickItem>(items: T[], options?: { placeholder?: string }): Promise<T | undefined>;
    /** 确认对话框；确认为 true，取消或关闭为 false。 */
    function showConfirm(message: string, options?: { title?: string; confirmLabel?: string; cancelLabel?: string; danger?: boolean }): Promise<boolean>;
    /** 重新渲染视图。 */
    function refresh(id: string): unknown;
    /** @deprecated 自 API 1.2 起改用 refresh(id) 或 view.refresh()；2.0 移除。 */
    function refreshView(id: string): unknown;
    /** 打开插件视图（navigation 视图切换到插件页面，right-sidebar 视图打开右侧栏）。 */
    function openView(id: string): void;
    /** 在编辑器中打开工作区文件（需要 workspace-read）。 */
    function openFile(path: string): void;
    /** 在活动编辑器光标处插入文字（需要 workspace-write）。 */
    function insertText(text: string): void;
  }

  // ------------------------------------------------------------------ 上下文键与 when

  /**
   * 清单中的菜单位置（contributes.menus 的键）：
   * - 'commandPalette'：用 when 控制命令是否出现在命令面板
   * - 'editor/context'：编辑器右键菜单，命令参数 { path }
   * - 'explorer/context'：文件栏右键菜单，命令参数 { path, directory }
   * - 'view/title'：插件视图标题栏按钮，命令参数 { view }
   */
  type MenuLocation = 'commandPalette' | 'editor/context' | 'explorer/context' | 'view/title';

  /** 应用提供的上下文键（when 表达式可直接引用）。 */
  type AppContextKey =
    | 'workspaceOpen' | 'mainView' | 'editorOpen' | 'editorFocus' | 'editorDirty' | 'editorHasSelection'
    | 'resourcePath' | 'resourceFilename' | 'resourceExtname' | 'rightPanel' | 'aiRunning' | 'isDark'
    | 'platform' | 'locale';

  namespace context {
    /** 设置插件自己的上下文键；键名自动加上 `<插件 id>.` 前缀。值为 null 时删除。 */
    function set(key: string, value: unknown): void;
    /** 读取上下文键（应用键或任意插件的键，插件键需写完整名称）。 */
    function get(key: AppContextKey | string): unknown;
    /** 在当前上下文中求值 when 表达式。 */
    function evaluate(expression: string): boolean;
  }

  // ------------------------------------------------------------------ 原生工具与工作区

  namespace tools {
    /**
     * 调用Inkcove原生工具（与 Inkcove AI 使用的同一套工具），返回工具的 data。
     * 插件须声明工具动作对应的权限：读取 → workspace-read，写入/删除 → workspace-write，
     * 命令 → shell-launch，网络 → network，设置修改 → settings-write。
     * 写入同样受用户的 AI 文件夹权限约束：受限目录下可能返回待批准提案（pending），不会直接落盘。
     */
    function call<T = any>(name: string, args?: Record<string, unknown>): Promise<T>;
    function list(): string[];
  }

  namespace workspace {
    const root: string;
    function readFile(path: string): Promise<string>;
    /** 默认覆盖已有文件；options.overwrite=false 时只允许新建。 */
    function writeFile(path: string, content: string, options?: { overwrite?: boolean }): Promise<any>;
    function createFile(path: string, content?: string): Promise<any>;
    function list(path?: string): Promise<any>;
    function createFolder(path: string): Promise<any>;
    function deleteFile(path: string): Promise<any>;
    function deleteFolder(path: string): Promise<any>;
    function rename(path: string, newPath: string): Promise<any>;
    /** 结构化搜索，语法同全局搜索（如 `tag:课程 -path:归档`）。 */
    function search(query: string, options?: Record<string, unknown>): Promise<any>;
    function onDidCreateFile(handler: (e: HookPayloads['file.created']) => unknown): Disposable;
    function onDidChangeFile(handler: (e: HookPayloads['file.changed']) => unknown): Disposable;
    function onDidDeleteFile(handler: (e: HookPayloads['file.deleted']) => unknown): Disposable;
    function onDidRenameFile(handler: (e: HookPayloads['file.renamed']) => unknown): Disposable;
  }

  namespace documents {
    /** 当前活动文档（路径、标题、是否未保存与正文）。 */
    function active(): Promise<any>;
    function onDidOpen(handler: (e: HookPayloads['document.opened']) => unknown): Disposable;
    function onDidClose(handler: (e: HookPayloads['document.closed']) => unknown): Disposable;
    function onDidActivate(handler: (e: HookPayloads['document.activated']) => unknown): Disposable;
    function onDidSave(handler: (e: HookPayloads['document.saved']) => unknown): Disposable;
    /** 写盘前改写内容（需要 workspace-write）。 */
    function onWillSave(interceptor: Interceptor<'document.willSave'>, options?: { priority?: number }): Disposable;
  }

  namespace settings {
    /** 读取应用设置（键名见 settings_list）。 */
    function get(key: string): Promise<any>;
    /** 修改应用设置（需要 settings-write）。 */
    function update(key: string, value: unknown): Promise<any>;
    function list(category?: string): Promise<any>;
    function onDidChange(handler: (e: HookPayloads['settings.changed']) => unknown): Disposable;
  }

  // ------------------------------------------------------------------ 存储、配置、网络

  /** 插件私有键值存储（需要 plugin-storage）。值须可 JSON 序列化，整体 ≤ 4 MiB。 */
  namespace storage {
    function get<T = unknown>(key: string, fallback?: T): T;
    /** value 为 null/undefined 时删除。 */
    function set(key: string, value: unknown): void;
    function delete_(key: string): void;
    export { delete_ as delete };
    function keys(): string[];
  }

  /** 插件配置：清单 contributes.configuration 声明的键。用户值覆盖默认值。 */
  namespace config {
    function get<T = unknown>(key: string): T;
    function all(): Record<string, unknown>;
    /** 按声明类型校验；null 恢复默认值。 */
    function set(key: string, value: unknown): void;
  }

  interface FetchResponse {
    readonly ok: boolean;
    readonly status: number;
    readonly headers: Record<string, string>;
    text(): Promise<string>;
    json<T = any>(): Promise<T>;
  }

  /** HTTP(S) 请求（需要 network）。超时 ≤ 30 秒，响应体 ≤ 8 MiB。 */
  function fetch(
    url: string,
    init?: { method?: string; headers?: Record<string, string>; body?: string | object; timeoutMs?: number },
  ): Promise<FetchResponse>;

  // ------------------------------------------------------------------ AI

  namespace ai {
    /** 为 contributes.aiTools 中声明的工具登记处理器（需要 ai-write）。返回值须可 JSON 序列化。 */
    function registerTool(name: string, handler: (args: any) => unknown): Disposable;
    /** 改写或取消用户即将发送给 AI 的消息（需要 ai-write）。 */
    function onWillSendMessage(interceptor: Interceptor<'ai.willSendMessage'>, options?: { priority?: number }): Disposable;
    function onDidSendMessage(handler: (e: HookPayloads['ai.messageSent']) => unknown): Disposable;
    function onDidCompleteResponse(handler: (e: HookPayloads['ai.responseCompleted']) => unknown): Disposable;
    /** 模型路由（需要 ai-write）。 */
    function onWillSelectModel(interceptor: Interceptor<'ai.willSelectModel'>, options?: { priority?: number }): Disposable;
    /** 工具执行策略（需要 ai-write）：只能收紧，不能放行用户已禁止的操作。 */
    function onWillExecuteTool(interceptor: Interceptor<'ai.tool.willExecute'>, options?: { priority?: number }): Disposable;
    function onDidExecuteTool(handler: (e: HookPayloads['ai.tool.executed']) => unknown): Disposable;
    /** 改写最终回复（需要 ai-write）。 */
    function onWillCompleteResponse(interceptor: Interceptor<'ai.responseWillComplete'>, options?: { priority?: number }): Disposable;

    interface ContextRequest { message: string; sessionId: string | null; agentId: string | null; path: string | null }
    /** contributes.aiContextProviders 声明的上下文提供者（需要 ai-read）。3 秒内返回，最多 16 KiB。 */
    function registerContextProvider(
      id: string,
      provide: (request: ContextRequest) => string | { title?: string; content: string } | null | Promise<string | { title?: string; content: string } | null>,
    ): Disposable;

    interface ChatMessage { role: 'system' | 'user' | 'assistant' | 'tool'; content: string; [key: string]: unknown }
    interface ModelRequest { model: string; messages: ChatMessage[]; tools: unknown[]; temperature: number | null; maxTokens: number | null }
    interface ModelResponse { content: string; toolCalls?: Array<{ id?: string; name: string; arguments: string | object }>; finishReason?: string }
    /** contributes.aiModelProviders 声明的模型服务（需要 ai-write）。 */
    function registerModelProvider(
      id: string,
      provider: ((request: ModelRequest) => string | ModelResponse | Promise<string | ModelResponse>) | { complete(request: ModelRequest): string | ModelResponse | Promise<string | ModelResponse> },
    ): Disposable;

    interface AgentInfo {
      id: string; plugin: string; name: string; description: string; instructions: string;
      tools: string[]; skills: string[]; modelProvider: string; model: string; maxTurns: number | null;
    }
    /** 已启用插件贡献的 Agent。 */
    function agents(): AgentInfo[];

    interface RunOptions {
      prompt?: string;
      messages?: Array<{ role: 'user' | 'assistant'; content: string }>;
      /** 插件 Agent id：plugin:<插件 id>/<agent id>。 */
      agent?: string;
      system?: string;
      /** 允许的原生工具名。 */
      tools?: string[];
      /** 模型服务 plugin:<插件 id>/<服务 id>；省略为用户的模型。 */
      provider?: string;
      model?: string;
      /** 默认 6，最多 20。 */
      maxTurns?: number;
      temperature?: number;
    }
    interface RunResult {
      content: string;
      finishReason: string;
      toolCalls: number;
      usage: Record<string, number>;
    }
    /** 无界面运行一轮 Inkcove AI Agent（需要 ai-run 与提案 aiRun；每分钟 6 次）。 */
    function run(options: RunOptions | string): Promise<RunResult>;
  }

  // ------------------------------------------------------------------ 服务

  /** 可替换服务名（手册第 13 章）。 */
  type ServiceName = 'ai.context' | 'ai.model' | 'workflow.node' | 'search' | 'preview' | 'formatter';

  namespace services {
    /** 为清单中声明的服务实现登记处理器。 */
    function register(service: ServiceName, id: string, impl: Record<string, (...args: any[]) => unknown> | ((...args: any[]) => unknown)): Disposable;
  }

  namespace workflows {
    /** contributes.workflowNodes 声明的节点；返回值作为节点输出。120 秒超时。 */
    function registerNode(id: string, run: (request: { input: any; config: any; runId: string }) => unknown): Disposable;
  }

  namespace search {
    interface Result { title: string; detail?: string; path?: string; line?: number; command?: string; args?: unknown[] }
    /** contributes.searchProviders 声明的搜索提供者（需要 workspace-read）。3 秒超时。 */
    function registerProvider(id: string, search: (request: { query: string; limit: number }) => Result[] | Promise<Result[]>): Disposable;
  }

  namespace preview {
    /** contributes.previewProviders 声明的文件预览（需要 workspace-read）。 */
    function registerProvider(id: string, render: (request: { path: string; content: string }) => ViewNode | Promise<ViewNode>): Disposable;
  }

  namespace formatting {
    /** contributes.formatters 声明的格式化器（需要 workspace-read）。返回新的全文；10 秒超时。 */
    function registerFormatter(id: string, format: (request: { path: string; content: string }) => string | Promise<string>): Disposable;
  }

  namespace audit {
    /** 本插件最近的审计记录（手册第 15 章）。 */
    function list(limit?: number): Array<{ at: number; action: string; detail: unknown; ok: boolean; error?: string }>;
  }

  // ------------------------------------------------------------------ 插件间协作

  namespace plugins {
    function list(): Array<{ id: string; name: string; version: string; state: unknown; development: boolean }>;
    /** 调用另一插件 module.exports 上、且列在其清单 exports 中的函数；参数与返回值经 JSON 传递。 */
    function invoke<T = unknown>(id: string, method: string, ...args: unknown[]): Promise<T>;
  }

  namespace assets {
    /** 读取插件包内的文本文件（模板、数据）。 */
    function readText(path: string): string;
  }
}

declare module 'inkcove' {
  export = inkcove;
}

/** Compatibility alias for existing plugins. */
import mochi = inkcove;
declare module 'mochi' {
  export = inkcove;
}

/** 插件入口模块可导出的生命周期函数。 */
interface InkcovePluginModule {
  activate?(context: inkcove.PluginContext, api: typeof inkcove): void | Promise<void>;
  deactivate?(): void | Promise<void>;
}

/** Compatibility type for existing plugins. */
interface MochiPluginModule extends InkcovePluginModule {}

declare function setTimeout(handler: (...args: any[]) => void, ms?: number, ...args: any[]): number;
declare function setInterval(handler: (...args: any[]) => void, ms?: number, ...args: any[]): number;
declare function clearTimeout(id?: number): void;
declare function clearInterval(id?: number): void;
declare function queueMicrotask(fn: () => void): void;
declare const console: {
  debug(...args: unknown[]): void;
  log(...args: unknown[]): void;
  info(...args: unknown[]): void;
  warn(...args: unknown[]): void;
  error(...args: unknown[]): void;
};
declare const module: { exports: any };
declare const exports: any;
declare function require(id: 'inkcove' | 'mochi'): typeof inkcove;
declare function require(id: string): any;

//! 插件宿主：发现与信任、懒激活、事件/拦截器路由、命令与 AI 工具调用、宿主操作的权限门。
use crate::catalog::{self, HookKind};
use crate::isolate::{Isolate, Job, Kind, PluginMeta, FILTER_SLICE};
use crate::registry::*;
use crate::services::{permission_for_action, HostServices};
use crate::storage::{Config, Storage};
use mochi_core::plugins::{Manifest, Permission, PluginService};
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

mod chain;
mod extend;
mod guard;
mod helpers;
mod net;
mod operations;
#[allow(unused_imports)]
pub use guard::{
    UsageReport, AI_RUNS_PER_MINUTE, FETCHES_PER_MINUTE, FETCH_BYTES_PER_MINUTE,
    TOOL_CALLS_PER_MINUTE,
};
use helpers::*;

const DEFAULT_SLICE_MS: u64 = 3000;
const DEFAULT_MEMORY_MB: u32 = 48;
const COMMAND_WAIT: Duration = Duration::from_secs(60);
const EVENT_WAIT: Duration = Duration::from_secs(30);
const RPC_WAIT: Duration = Duration::from_secs(30);
/// 拦截器总链路预算：再多插件也不能让一次保存或发送卡住超过这个时间。
const FILTER_CHAIN_BUDGET: Duration = Duration::from_millis(1200);
const VIEW_TREE_LIMIT: usize = 256 * 1024;
const RESERVED_NAMESPACES: &[&str] = &[
    "workspace",
    "document",
    "file",
    "settings",
    "command",
    "ai",
    "app",
    "plugin",
    "inkcove",
    "mochi",
    "ui",
    "navigation",
    "window",
    "search",
    "notification",
    "terminal",
    "schedule",
    "workflow",
    "hook",
];

pub type TrustCheck = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;
pub type RevokedCheck = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>;

/// 宿主启动参数。
pub struct HostOptions {
    /// `(插件 id, 内容指纹)` 是否已被本机用户信任。
    pub trusted: TrustCheck,
    /// 开发者模式目录。
    pub development_paths: Vec<PathBuf>,
    /// 插件提交界面请求或贡献变化时调用，应用借此唤醒界面线程。
    pub waker: Arc<dyn Fn() + Send + Sync>,
    /// 轮询开发者目录并在变化时自动重载。
    pub watch_development: bool,
    /// 用户在本机撤销的权限（插件 id → 权限线名）。
    pub revoked: RevokedCheck,
}

impl HostOptions {
    /// 测试与命令行使用：信任所有插件，不唤醒任何界面。
    pub fn trust_all() -> Self {
        Self {
            trusted: Arc::new(|_, _| true),
            development_paths: Vec::new(),
            waker: Arc::new(|| {}),
            watch_development: false,
            revoked: Arc::new(|_| Vec::new()),
        }
    }
}

/// 拦截器链的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct FilterOutcome {
    pub payload: Value,
    /// `(插件 id, 原因)`：某个插件取消了宿主动作。
    pub cancelled: Option<(String, String)>,
    /// 多个插件改写了同一字段（`字段：先 → 后`），后执行者生效。
    pub conflicts: Vec<String>,
}

struct Handle {
    tx: Sender<Job>,
    generation: u64,
    finished: std::sync::mpsc::Receiver<()>,
}

pub struct HostShared {
    pub root: PathBuf,
    services: Arc<dyn HostServices>,
    registry: Mutex<Registry>,
    outbox: Mutex<Vec<UiRequest>>,
    isolates: Mutex<HashMap<String, Handle>>,
    metas: Mutex<HashMap<String, Arc<PluginMeta>>>,
    options: HostOptions,
    generation: AtomicU64,
    closing: AtomicBool,
    /// 进行中的跨插件调用：被调用插件 → 调用方帧列表（按唯一 id 移除，避免并发或超时乱序破坏栈）。
    /// 调用期间被调用插件的宿主操作按“自身权限 ∩ 全部调用方（递归）权限”检查，防止借道其他插件提升权限。
    delegations: Mutex<HashMap<String, Vec<DelegationEntry>>>,
    delegation_seq: AtomicU64,
    prompt_ticket: AtomicU64,
    /// 进行中的拦截链（around 中间件经 `hooks.next` 继续执行）。
    chains: Mutex<HashMap<u64, chain::ChainRef>>,
    chain_seq: AtomicU64,
    usage: Mutex<HashMap<String, guard::Usage>>,
    /// 宿主自己发起的确认对话框（工具执行策略的 ask）。
    host_prompts: Mutex<HashMap<u64, Sender<Value>>>,
    trace: AtomicBool,
}

#[derive(Clone)]
struct DelegationEntry {
    id: u64,
    caller: String,
}

/// 跨插件调用期间登记调用方；离开作用域（含出错或乱序结束）时精确撤销自身帧。
struct Delegation<'a> {
    shared: &'a HostShared,
    target: String,
    id: u64,
}

impl Drop for Delegation<'_> {
    fn drop(&mut self) {
        let mut map = self
            .shared
            .delegations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(stack) = map.get_mut(&self.target) {
            if let Some(pos) = stack.iter().rposition(|entry| entry.id == self.id) {
                stack.remove(pos);
            }
            if stack.is_empty() {
                map.remove(&self.target);
            }
        }
    }
}

/// 应用持有的插件宿主句柄。可跨线程共享（AI 工具调用在后台线程上执行）。
#[derive(Clone)]
pub struct PluginHost {
    shared: Arc<HostShared>,
}

/// 不延长宿主生命周期的弱引用：登记到全局表（如工作流节点执行器）时使用，宿主停止后自然失效。
#[derive(Clone)]
pub struct WeakPluginHost(std::sync::Weak<HostShared>);

impl WeakPluginHost {
    pub fn upgrade(&self) -> Option<PluginHost> {
        self.0.upgrade().map(|shared| PluginHost { shared })
    }
}

struct Discovered {
    manifest: Manifest,
    directory: PathBuf,
    enabled: bool,
    development: bool,
}

impl PluginHost {
    /// 扫描工作区插件与开发者目录、激活启动插件并广播 `workspace.opened`。
    pub fn start(services: Arc<dyn HostServices>, options: HostOptions) -> Self {
        let root = services.workspace_root().to_path_buf();
        let shared = Arc::new(HostShared {
            root,
            services,
            registry: Mutex::new(Registry::default()),
            outbox: Mutex::new(Vec::new()),
            isolates: Mutex::new(HashMap::new()),
            metas: Mutex::new(HashMap::new()),
            options,
            generation: AtomicU64::new(0),
            closing: AtomicBool::new(false),
            delegations: Mutex::new(HashMap::new()),
            delegation_seq: AtomicU64::new(1),
            prompt_ticket: AtomicU64::new(0),
            chains: Mutex::new(HashMap::new()),
            chain_seq: AtomicU64::new(0),
            usage: Mutex::new(HashMap::new()),
            host_prompts: Mutex::new(HashMap::new()),
            trace: AtomicBool::new(false),
        });
        shared.scan_all();
        shared.activate_startup(None);
        let root = shared.root.clone();
        shared.emit("workspace.opened", json!({ "root": root }), None);
        if shared.options.watch_development && !shared.options.development_paths.is_empty() {
            spawn_watcher(Arc::downgrade(&shared));
        }
        PluginHost { shared }
    }

    pub fn root(&self) -> &Path {
        &self.shared.root
    }

    pub fn downgrade(&self) -> WeakPluginHost {
        WeakPluginHost(Arc::downgrade(&self.shared))
    }

    /// 立即激活插件（不等待激活完成）。用于开发工具与“立即运行”操作。
    pub fn activate(&self, id: &str) -> Result<(), String> {
        self.shared.sender(id, 0).map(|_| ())
    }

    /// 广播一个宿主事件（异步，不等待插件）。
    pub fn emit(&self, name: &str, payload: Value) {
        self.shared.emit(name, payload, None);
    }

    /// 是否有插件订阅了该事件（或会因它激活）。用于跳过昂贵的轮询或载荷构造。
    pub fn wants(&self, name: &str) -> bool {
        self.with_registry(|r| {
            r.subscribers(name).iter().any(|id| {
                r.plugins
                    .get(id)
                    .is_some_and(|p| HostShared::permitted(p, name))
            }) || r.plugins.values().any(|p| {
                p.state == PluginState::Inactive
                    && HostShared::activation_events(&p.manifest).iter().any(|e| {
                        e.strip_prefix("onEvent:")
                            .is_some_and(|pattern| catalog::pattern_matches(pattern, name))
                    })
            })
        })
    }

    /// 同步运行拦截器链。没有拦截器时几乎零开销。
    pub fn filter(&self, name: &str, payload: Value) -> FilterOutcome {
        self.shared.filter(name, payload, None)
    }

    /// 是否有插件可能拦截该钩子（用于跳过构造昂贵载荷）。
    pub fn has_interceptors(&self, name: &str) -> bool {
        !self.shared.filter_candidates(name, None).is_empty()
    }

    /// 执行插件命令（不等待结果；错误写入插件日志）。内置命令由应用自行执行。
    pub fn execute_command(&self, id: &str, args: Vec<Value>, source: &str) -> Result<(), String> {
        self.shared
            .run_command(id, args, source, None, None)
            .map(|_| ())
    }

    /// 执行命令并等待返回值（命令行工具与测试使用）。
    pub fn execute_command_wait(
        &self,
        id: &str,
        args: Vec<Value>,
        source: &str,
    ) -> Result<Value, String> {
        self.shared
            .run_command(id, args, source, Some(COMMAND_WAIT), None)
    }

    /// AI 调用插件贡献的工具（阻塞，在 AI 后台线程上调用）。
    pub fn call_ai_tool(&self, full_name: &str, args: Value) -> Result<Value, String> {
        self.shared.call_ai_tool(full_name, args)
    }

    pub fn request_view(&self, plugin: &str, view: &str) {
        self.shared.request_view(plugin, view);
    }

    pub fn view_action(&self, plugin: &str, view: &str, action: &str, value: Value) {
        let state = self.view_state(plugin, view);
        self.shared.dispatch_async(
            plugin,
            Kind::ViewAction,
            view,
            json!({ "action": action, "value": value, "state": state }),
        );
    }

    /// 执行视图动作并等待 onAction 与其后的视图渲染完成。
    pub fn view_action_wait(
        &self,
        plugin: &str,
        view: &str,
        action: &str,
        value: Value,
    ) -> Result<Value, String> {
        let state = self.view_state(plugin, view);
        self.shared.dispatch_wait(
            plugin,
            Kind::ViewAction,
            view,
            json!({ "action": action, "value": value, "state": state }),
            COMMAND_WAIT,
        )
    }

    /// 视图状态（控件值）。未知视图返回空对象。
    pub fn view_state(&self, plugin: &str, view: &str) -> Value {
        self.with_registry(|r| {
            r.views
                .iter()
                .find(|v| v.plugin == plugin && v.contribution.id == view)
                .map(|v| Value::Object(v.state.clone()))
                .unwrap_or_else(|| json!({}))
        })
    }

    /// 界面线程写入控件值（输入、开关、选择等），不触发插件重新渲染。
    pub fn set_view_state(&self, plugin: &str, view: &str, key: &str, value: Value) {
        self.shared.with_registry(|r| {
            if let Some(entry) = r
                .views
                .iter_mut()
                .find(|v| v.plugin == plugin && v.contribution.id == view)
            {
                if value.is_null() {
                    entry.state.remove(key);
                } else {
                    entry.state.insert(key.to_owned(), value);
                }
            }
        });
    }

    /// 回答插件的对话框（`UiRequest::Prompt`）；取消时传 `Value::Null`。
    pub fn resolve_prompt(&self, plugin: &str, ticket: u64, value: Value) {
        if self.shared.answer_host_prompt(ticket, &value) {
            return;
        }
        self.shared.dispatch_async(
            plugin,
            Kind::Resolve,
            &ticket.to_string(),
            json!({ "value": value }),
        );
    }

    /// 某个核心服务的全部插件实现（只含可运行的插件）。
    pub fn service_providers(&self, service: &str) -> Vec<crate::registry::ServiceEntry> {
        self.shared.service_entries(service)
    }

    /// 调用插件服务实现（阻塞；不要在界面线程上等待耗时服务）。
    pub fn call_service(
        &self,
        plugin: &str,
        service: &str,
        id: &str,
        args: Value,
        wait: Duration,
    ) -> Result<Value, String> {
        self.shared.call_service(plugin, service, id, args, wait)
    }

    /// 直接调用插件导出函数（开发工具与测试使用，不检查 exports 白名单）。
    pub fn invoke_export(&self, id: &str, method: &str, args: Value) -> Result<Value, String> {
        self.shared
            .dispatch_wait(id, Kind::Invoke, method, json!({ "args": args }), RPC_WAIT)
    }

    /// 调试追踪：开启后每个宿主操作（参数摘要、耗时、结果）都记入插件日志。
    pub fn set_trace(&self, enabled: bool) {
        self.shared.trace.store(enabled, Ordering::SeqCst);
    }

    /// 插件贡献的 AI Agent。
    pub fn ai_agents(&self) -> Vec<crate::ai_workflow::PluginAgent> {
        self.shared.plugin_agents()
    }

    /// 工具执行策略：`Err` 为拒绝原因。可能弹出确认框并阻塞，必须在后台线程调用。
    pub fn tool_policy(&self, name: &str, args: &Value, agent: &str) -> Result<(), String> {
        self.shared.tool_policy(name, args, agent, None)
    }

    /// 插件最近的审计记录（旧 → 新）。
    pub fn audit_log(&self, id: &str, limit: usize) -> Vec<Value> {
        self.shared.audit_log(id, limit)
    }

    /// 当前统计窗口内的资源使用量。
    pub fn usage(&self, id: &str) -> UsageReport {
        self.shared.usage_report(id)
    }

    /// 更新用户撤销的权限，立即生效（下一次宿主操作、事件与拦截器都按新权限检查）。
    pub fn set_revoked_permissions(&self, id: &str, revoked: Vec<String>) {
        self.shared.with_registry(|r| {
            if let Some(info) = r.plugins.get_mut(id) {
                if info.revoked != revoked {
                    info.revoked = revoked;
                    r.bump();
                }
            }
        });
        self.shared.wake();
    }

    /// 替换应用提供的上下文键；有变化时递增修订号。
    pub fn set_app_context(&self, context: std::collections::BTreeMap<String, Value>) {
        self.shared.with_registry(|r| {
            if r.app_context != context {
                r.app_context = context;
                r.bump();
            }
        });
    }

    /// 在当前上下文中求值 when 表达式。
    pub fn when(&self, expression: &str, extra: &[(&str, Value)]) -> bool {
        self.with_registry(|r| r.when(expression, extra))
    }

    pub fn drain_requests(&self) -> Vec<UiRequest> {
        std::mem::take(&mut *self.shared.outbox.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn with_registry<R>(&self, f: impl FnOnce(&Registry) -> R) -> R {
        let registry = self
            .shared
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        f(&registry)
    }

    pub fn revision(&self) -> u64 {
        self.with_registry(|r| r.revision)
    }

    pub fn plugins(&self) -> Vec<PluginInfo> {
        self.with_registry(|r| r.plugins.values().cloned().collect())
    }

    pub fn logs(&self, id: &str) -> Vec<LogLine> {
        self.with_registry(|r| {
            r.logs
                .get(id)
                .map(|l| l.iter().cloned().collect())
                .unwrap_or_default()
        })
    }

    /// AI 可见的插件工具定义（已登记处理器与否均包含，调用时按需激活）。
    pub fn ai_tool_definitions(&self) -> Vec<mochi_core::ai::models::AiToolDefinition> {
        self.with_registry(|r| {
            r.ai_tools
                .iter()
                .filter_map(|tool| {
                    let plugin = r.plugins.get(&tool.plugin)?;
                    serde_json::from_value(json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": if crate::is_en() { format!("[Plugin {}] {}", plugin.name, tool.contribution.description) } else { format!("[插件 {}] {}", plugin.name, tool.contribution.description) },
                            "parameters": tool.contribution.parameters,
                        }
                    }))
                    .ok()
                })
                .collect()
        })
    }

    /// AI 工具的写入效果（`read`/`write`），供 AI 权限门使用。
    pub fn ai_tool_effect(&self, full_name: &str) -> Option<String> {
        self.with_registry(|r| {
            r.ai_tools
                .iter()
                .find(|t| t.name == full_name)
                .map(|t| t.contribution.effect.clone())
        })
    }

    pub fn ai_skills(&self) -> Vec<AiSkillEntry> {
        self.with_registry(|r| r.ai_skills.clone())
    }

    /// 重新加载一个插件（停用、重新读取清单、按需激活）。
    pub fn reload(&self, id: &str) -> Result<(), String> {
        self.shared.reload(id)
    }

    /// 重新扫描全部插件（安装、卸载、信任变化后调用）。
    pub fn reload_all(&self) {
        self.shared.stop_all(Duration::from_millis(1500));
        let logs = std::mem::take(
            &mut self
                .shared
                .registry
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .logs,
        );
        {
            let mut r = self
                .shared
                .registry
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *r = Registry {
                logs,
                revision: r.revision.wrapping_add(1),
                ..Registry::default()
            };
        }
        self.shared.scan_all();
        self.shared.activate_startup(None);
        self.shared.wake();
    }

    /// 广播 `workspace.willClose` 并停用全部插件。
    pub fn shutdown(&self) {
        if self.shared.closing.swap(true, Ordering::SeqCst) {
            return;
        }
        let root = self.shared.root.clone();
        self.shared
            .emit("workspace.willClose", json!({ "root": root }), None);
        self.shared.stop_all(Duration::from_millis(2000));
    }

    /// 修改插件配置（设置页面与控制台工具使用）。
    pub fn set_config(&self, id: &str, key: &str, value: Value) -> Result<(), String> {
        let manifest = self
            .with_registry(|r| r.plugins.get(id).map(|p| p.manifest.clone()))
            .ok_or(crate::tr("插件不存在", "Plugin not found"))?;
        Config::new(&self.shared.root, &manifest)
            .set(key, value)
            .map_err(|e| e.to_string())
    }

    pub fn config(&self, id: &str) -> Result<Map<String, Value>, String> {
        let manifest = self
            .with_registry(|r| r.plugins.get(id).map(|p| p.manifest.clone()))
            .ok_or(crate::tr("插件不存在", "Plugin not found"))?;
        Config::new(&self.shared.root, &manifest)
            .all()
            .map_err(|e| e.to_string())
    }
}

impl HostShared {
    pub fn with_registry<R>(&self, f: impl FnOnce(&mut Registry) -> R) -> R {
        let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut registry)
    }

    pub fn wake(&self) {
        (self.options.waker)();
    }

    pub fn notify(&self, plugin: &str, level: &str, message: &str) {
        self.post(UiRequest::Notify {
            plugin: plugin.into(),
            level: level.into(),
            message: mochi_core::text_util::truncate_chars(message, 2000).to_owned(),
        });
    }

    fn post(&self, request: UiRequest) {
        self.outbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(request);
        self.wake();
    }

    pub fn isolate_exited(&self, id: &str, generation: u64) {
        let mut isolates = self.isolates.lock().unwrap_or_else(|e| e.into_inner());
        if isolates.get(id).is_some_and(|h| h.generation == generation) {
            isolates.remove(id);
        }
    }

    // ------------------------------------------------------------ 发现与注册

    fn discover(&self) -> Vec<Discovered> {
        let mut found: Vec<Discovered> = Vec::new();
        match PluginService::new(&self.root).list() {
            Ok(list) => found.extend(list.into_iter().map(|p| Discovered {
                manifest: p.manifest,
                directory: p.directory,
                enabled: p.enabled,
                development: false,
            })),
            Err(error) => self.with_registry(|r| {
                r.log(
                    "host",
                    LogLevel::Error,
                    if crate::is_en() {
                        format!("Failed to load installed plugins: {error}")
                    } else {
                        format!("读取已安装插件失败：{error}")
                    },
                )
            }),
        }
        for path in &self.options.development_paths {
            match mochi_core::plugins::read_manifest_dir(path) {
                Ok(manifest) => {
                    found.retain(|p| p.manifest.id != manifest.id);
                    found.push(Discovered {
                        manifest,
                        directory: path.clone(),
                        enabled: true,
                        development: true,
                    });
                }
                Err(error) => self.with_registry(|r| {
                    r.log(
                        "host",
                        LogLevel::Error,
                        if crate::is_en() {
                            format!(
                                "Failed to load developer plugin {}: {error:#}",
                                path.display()
                            )
                        } else {
                            format!("开发者插件 {} 无法加载：{error:#}", path.display())
                        },
                    )
                }),
            }
        }
        found
    }

    fn scan_all(&self) {
        for plugin in self.discover() {
            self.register(plugin);
        }
    }

    fn register(&self, plugin: Discovered) {
        let Discovered {
            manifest,
            directory,
            enabled,
            development,
        } = plugin;
        let id = manifest.id.clone();
        let fingerprint = if manifest.is_code() {
            mochi_core::plugins::content_fingerprint(&directory).unwrap_or_default()
        } else {
            String::new()
        };
        let state = if !manifest.is_code() {
            PluginState::Declarative
        } else if !enabled {
            PluginState::Disabled
        } else if !development && !(self.options.trusted)(&id, &fingerprint) {
            PluginState::Untrusted
        } else {
            PluginState::Inactive
        };
        let runnable = state == PluginState::Inactive;
        let slice = manifest
            .limits
            .as_ref()
            .and_then(|l| l.timeout_ms)
            .unwrap_or(DEFAULT_SLICE_MS)
            .clamp(100, 30_000);
        let memory = manifest
            .limits
            .as_ref()
            .and_then(|l| l.memory_mb)
            .unwrap_or(DEFAULT_MEMORY_MB)
            .clamp(8, 256) as usize
            * 1024
            * 1024;
        self.metas.lock().unwrap_or_else(|e| e.into_inner()).insert(
            id.clone(),
            Arc::new(PluginMeta {
                id: id.clone(),
                manifest: manifest.clone(),
                directory: directory.clone(),
                slice: Duration::from_millis(slice),
                memory,
            }),
        );
        let skills = if runnable {
            load_skills(&manifest, &directory)
        } else {
            Vec::new()
        };
        let agents = if runnable {
            extend::load_agents(&manifest, &directory)
        } else {
            Vec::new()
        };
        let deprecations = if manifest.is_code() {
            scan_deprecations(&directory)
        } else {
            Vec::new()
        };
        let removed: Vec<String> = deprecations
            .iter()
            .filter(|d| {
                mochi_core::plugins::api::DEPRECATIONS
                    .iter()
                    .any(|x| x.api == d.2 && mochi_core::plugins::api::removed(x))
            })
            .map(|d| format!("{}:{} {}", d.0, d.1, d.2))
            .collect();
        let state = if runnable && !removed.is_empty() {
            PluginState::Failed(if crate::is_en() {
                format!(
                    "Uses removed plugin API(s): {} (run `inkcove-plugin migrate` to migrate)",
                    removed.join(", ")
                )
            } else {
                format!(
                    "使用了已移除的插件 API：{}（运行 inkcove-plugin migrate 自动迁移）",
                    removed.join("，")
                )
            })
        } else {
            state
        };
        let runnable = state == PluginState::Inactive;
        let revoked = (self.options.revoked)(&id);
        self.with_registry(|r| {
            r.plugins.insert(
                id.clone(),
                PluginInfo {
                    id: id.clone(),
                    name: manifest.name.clone(),
                    version: manifest.version.clone(),
                    description: manifest.description.clone(),
                    directory: directory.clone(),
                    state,
                    development,
                    fingerprint,
                    permissions: manifest
                        .permissions
                        .iter()
                        .map(|p| p.wire().to_owned())
                        .collect(),
                    activation_ms: None,
                    timeouts: 0,
                    errors: 0,
                    revoked,
                    cpu_us: 0,
                    deprecations: deprecations.clone(),
                    manifest: manifest.clone(),
                },
            );
            for (file, line, api, replacement) in &deprecations {
                r.log(
                    &id,
                    LogLevel::Warn,
                    if crate::is_en() { format!("{file}:{line} uses deprecated {api}; use {replacement} instead (`inkcove-plugin migrate` can rewrite it)") } else { format!("{file}:{line} 使用了弃用的 {api}，请改用 {replacement}（inkcove-plugin migrate 可自动改写）") },
                );
            }
            if runnable {
                let c = manifest.contributes();
                for command in &c.commands {
                    r.commands.push(CommandEntry {
                        id: command.id.clone(),
                        title: command.title.clone(),
                        category: if command.category.is_empty() {
                            manifest.name.clone()
                        } else {
                            command.category.clone()
                        },
                        description: command.description.clone(),
                        icon: command.icon.clone(),
                        plugin: id.clone(),
                        registered: false,
                        dynamic: false,
                        enablement: command.enablement.clone(),
                    });
                }
                for binding in &c.keybindings {
                    if let Ok(chord) = mochi_core::plugins::parse_key_chord(&binding.key) {
                        r.keybindings.push(KeyBinding {
                            chord,
                            command: binding.command.clone(),
                            args: binding.args.clone().unwrap_or(Value::Null),
                            plugin: id.clone(),
                            when: binding.when.clone(),
                        });
                    }
                }
                for view in &c.views {
                    r.views.push(ViewEntry {
                        plugin: id.clone(),
                        contribution: view.clone(),
                        tree: None,
                        revision: 0,
                        requested: false,
                        state: Default::default(),
                    });
                }
                for (location, items) in &c.menus {
                    for item in items {
                        r.menus.push(MenuEntry {
                            plugin: id.clone(),
                            location: location.clone(),
                            command: item.command.clone(),
                            when: item.when.clone(),
                            group: item.group.clone(),
                        });
                    }
                }
                for tool in &c.ai_tools {
                    r.ai_tools.push(AiToolEntry {
                        name: mochi_core::plugins::ai_tool_name(&id, &tool.name),
                        plugin: id.clone(),
                        contribution: tool.clone(),
                        registered: false,
                    });
                }
                r.ai_skills.extend(skills);
                r.agents.extend(agents);
                for (service, service_id, title, description, contribution) in
                    extend::service_contributions(&manifest)
                {
                    r.services.push(crate::registry::ServiceEntry {
                        service,
                        id: service_id,
                        plugin: id.clone(),
                        title,
                        description,
                        contribution,
                        registered: false,
                    });
                }
            }
            r.bump();
        });
    }

    fn activation_events(manifest: &Manifest) -> Vec<String> {
        let mut events = manifest.activation_events.clone();
        let c = manifest.contributes();
        events.extend(c.commands.iter().map(|c| format!("onCommand:{}", c.id)));
        events.extend(c.views.iter().map(|v| format!("onView:{}", v.id)));
        events.extend(c.ai_tools.iter().map(|t| format!("onAiTool:{}", t.name)));
        events.extend(
            extend::service_contributions(manifest)
                .into_iter()
                .map(|(service, id, ..)| format!("onService:{service}/{id}")),
        );
        if events.is_empty() {
            events.push("onStartup".into());
        }
        events
    }

    fn is_startup(manifest: &Manifest) -> bool {
        Self::activation_events(manifest)
            .iter()
            .any(|e| e == "*" || e == "onStartup" || e.starts_with("onHook:"))
    }

    fn activate_startup(self: &Arc<Self>, only: Option<&str>) {
        let ids: Vec<String> = self.with_registry(|r| {
            r.plugins
                .values()
                .filter(|p| p.state == PluginState::Inactive)
                .filter(|p| only.is_none_or(|id| id == p.id))
                .filter(|p| Self::is_startup(&p.manifest))
                .map(|p| p.id.clone())
                .collect()
        });
        for id in ids {
            let _ = self.sender(&id, 0);
        }
    }

    /// 取得插件任务队列；未激活时按需启动隔离线程并排入激活任务。
    fn sender(self: &Arc<Self>, id: &str, depth: usize) -> Result<Sender<Job>, String> {
        if depth > 8 {
            return Err(crate::tr(
                "插件依赖层级过深或存在循环",
                "Plugin dependency depth exceeded or cyclic",
            )
            .into());
        }
        if let Some(handle) = self
            .isolates
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
        {
            return Ok(handle.tx.clone());
        }
        if self.closing.load(Ordering::SeqCst) {
            return Err(crate::tr("插件宿主正在关闭", "Plugin host is shutting down").into());
        }
        let (state, dependencies) = self.with_registry(|r| {
            r.plugins
                .get(id)
                .map(|p| (p.state.clone(), p.manifest.dependencies.clone()))
                .ok_or_else(|| {
                    if crate::is_en() {
                        format!("Plugin {id} not found")
                    } else {
                        format!("插件 {id} 不存在")
                    }
                })
        })?;
        match state {
            PluginState::Inactive => {}
            PluginState::Active | PluginState::Activating => {}
            PluginState::Untrusted => {
                return Err(if crate::is_en() {
                    format!("Plugin {id} is not trusted on this device yet")
                } else {
                    format!("插件 {id} 尚未在本机确认信任")
                })
            }
            PluginState::Disabled => {
                return Err(if crate::is_en() {
                    format!("Plugin {id} is disabled")
                } else {
                    format!("插件 {id} 已停用")
                })
            }
            PluginState::Declarative => {
                return Err(if crate::is_en() {
                    format!("Plugin {id} is declarative and has no script entry")
                } else {
                    format!("插件 {id} 是声明式插件，没有代码")
                })
            }
            PluginState::Failed(e) | PluginState::Halted(e) => {
                return Err(if crate::is_en() {
                    format!("Plugin {id} is unavailable: {e}")
                } else {
                    format!("插件 {id} 不可用：{e}")
                })
            }
        }
        for (dependency, requirement) in &dependencies {
            let version =
                self.with_registry(|r| r.plugins.get(dependency).map(|p| p.version.clone()));
            match version {
                Some(v) if mochi_core::plugins::version_satisfies(&v, requirement) => {
                    self.sender(dependency, depth + 1).map_err(|e| {
                        if crate::is_en() {
                            format!("Dependency {dependency} failed to activate: {e}")
                        } else {
                            format!("依赖 {dependency} 无法激活：{e}")
                        }
                    })?;
                }
                Some(v) => {
                    let error = if crate::is_en() {
                        format!(
                            "Dependency {dependency} version {v} does not satisfy {requirement}"
                        )
                    } else {
                        format!("依赖 {dependency} 版本 {v} 不满足 {requirement}")
                    };
                    self.with_registry(|r| {
                        r.log(id, LogLevel::Error, error.clone());
                        r.set_state(id, PluginState::Failed(error.clone()));
                    });
                    return Err(error);
                }
                None => {
                    let error = if crate::is_en() {
                        format!("Missing dependency plugin {dependency}")
                    } else {
                        format!("缺少依赖插件 {dependency}")
                    };
                    self.with_registry(|r| {
                        r.log(id, LogLevel::Error, error.clone());
                        r.set_state(id, PluginState::Failed(error.clone()));
                    });
                    return Err(error);
                }
            }
        }
        let meta = self
            .metas
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
            .ok_or(crate::tr("插件元数据缺失", "Plugin metadata is missing"))?;
        let mut isolates = self.isolates.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(handle) = isolates.get(id) {
            return Ok(handle.tx.clone());
        }
        let (tx, rx) = channel();
        let generation = self.generation.fetch_add(1, Ordering::SeqCst);
        tx.send(Job::Activate).map_err(|e| e.to_string())?;
        // 先标记再启动线程，避免快速完成的激活被覆盖回 Activating。
        self.with_registry(|r| r.set_state(id, PluginState::Activating));
        let (finished, completion) = channel();
        Isolate::spawn(meta, self.clone(), rx, generation, finished).map_err(|error| {
            self.with_registry(|r| r.set_state(id, PluginState::Failed(error.to_string())));
            error.to_string()
        })?;
        isolates.insert(
            id.to_owned(),
            Handle {
                tx: tx.clone(),
                generation,
                finished: completion,
            },
        );
        Ok(tx)
    }

    fn dispatch_async(self: &Arc<Self>, plugin: &str, kind: Kind, name: &str, payload: Value) {
        match self.sender(plugin, 0) {
            Ok(tx) => {
                let _ = tx.send(Job::Dispatch {
                    kind,
                    name: name.to_owned(),
                    payload,
                    reply: None,
                    wait: EVENT_WAIT,
                });
            }
            Err(error) => self.with_registry(|r| r.log(plugin, LogLevel::Warn, error)),
        }
    }

    fn dispatch_wait(
        self: &Arc<Self>,
        plugin: &str,
        kind: Kind,
        name: &str,
        payload: Value,
        wait: Duration,
    ) -> Result<Value, String> {
        let tx = self.sender(plugin, 0)?;
        let (reply, rx) = channel();
        tx.send(Job::Dispatch {
            kind,
            name: name.to_owned(),
            payload,
            reply: Some(reply),
            wait,
        })
        .map_err(|_| {
            if crate::is_en() {
                format!("Plugin {plugin} has stopped")
            } else {
                format!("插件 {plugin} 已停止")
            }
        })?;
        // 首次调用可能包含激活时间。
        rx.recv_timeout(wait + crate::isolate::ACTIVATION_WAIT)
            .map_err(|_| {
                if crate::is_en() {
                    format!("Plugin {plugin} call timed out")
                } else {
                    format!("插件 {plugin} 处理超时")
                }
            })?
    }

    // ------------------------------------------------------------ 事件与拦截器

    fn emit(self: &Arc<Self>, name: &str, payload: Value, origin: Option<&str>) {
        let targets: BTreeSet<String> = self.with_registry(|r| {
            let mut targets: BTreeSet<String> = r
                .subscribers(name)
                .into_iter()
                .filter(|id| r.plugins.get(id).is_some_and(|p| Self::permitted(p, name)))
                .collect();
            for plugin in r.plugins.values() {
                if plugin.state != PluginState::Inactive || !Self::permitted(plugin, name) {
                    continue;
                }
                if Self::activation_events(&plugin.manifest).iter().any(|e| {
                    e.strip_prefix("onEvent:")
                        .is_some_and(|p| catalog::pattern_matches(p, name))
                }) {
                    targets.insert(plugin.id.clone());
                }
            }
            targets
        });
        let _ = origin;
        for id in targets {
            self.dispatch_async(&id, Kind::Event, name, payload.clone());
        }
    }

    // ------------------------------------------------------------ 命令、AI 工具、视图

    fn run_command(
        self: &Arc<Self>,
        id: &str,
        args: Vec<Value>,
        source: &str,
        wait: Option<Duration>,
        origin: Option<&str>,
    ) -> Result<Value, String> {
        let outcome = self.filter(
            "command.willExecute",
            json!({ "id": id, "args": args, "source": source }),
            origin,
        );
        if let Some((plugin, reason)) = outcome.cancelled {
            return Err(if crate::is_en() {
                format!("Command {id} was cancelled by plugin {plugin}: {reason}")
            } else {
                format!("命令 {id} 已被插件 {plugin} 取消：{reason}")
            });
        }
        let result = if catalog::BUILTIN_COMMANDS.iter().any(|(c, _)| *c == id) {
            self.post(UiRequest::ExecuteBuiltin {
                plugin: origin.unwrap_or("host").to_owned(),
                command: id.to_owned(),
                args: Value::Array(args),
            });
            Ok(Value::Null)
        } else {
            let (owner, enabled) = self
                .with_registry(|r| {
                    r.command_owner(id)
                        .map(|c| (c.plugin.clone(), r.command_enabled(id)))
                })
                .ok_or_else(|| {
                    if crate::is_en() {
                        format!("Unknown command {id}")
                    } else {
                        format!("未知命令 {id}")
                    }
                })?;
            if !enabled {
                return Err(if crate::is_en() {
                    format!("Command {id} is currently unavailable (enablement condition not met)")
                } else {
                    format!("命令 {id} 当前不可用（enablement 条件不成立）")
                });
            }
            let payload = json!({ "args": args });
            let _delegation = origin
                .filter(|caller| *caller != owner)
                .map(|caller| self.delegate(&owner, caller));
            match wait {
                Some(wait) => self.dispatch_wait(&owner, Kind::Command, id, payload, wait),
                None => {
                    self.dispatch_async(&owner, Kind::Command, id, payload);
                    Ok(Value::Null)
                }
            }
        };
        if result.is_ok() {
            self.emit(
                "command.executed",
                json!({ "id": id, "source": source }),
                None,
            );
        }
        result
    }

    fn call_ai_tool(self: &Arc<Self>, full_name: &str, args: Value) -> Result<Value, String> {
        let (plugin, name) = self
            .with_registry(|r| {
                r.ai_tools
                    .iter()
                    .find(|t| t.name == full_name)
                    .map(|t| (t.plugin.clone(), t.contribution.name.clone()))
            })
            .ok_or_else(|| {
                if crate::is_en() {
                    format!("Unknown plugin tool {full_name}")
                } else {
                    format!("未知插件工具 {full_name}")
                }
            })?;
        self.dispatch_wait(&plugin, Kind::AiTool, &name, args, COMMAND_WAIT)
    }

    fn request_view(self: &Arc<Self>, plugin: &str, view: &str) {
        let known = self.with_registry(|r| {
            let Some(entry) = r
                .views
                .iter_mut()
                .find(|v| v.plugin == plugin && v.contribution.id == view)
            else {
                return false;
            };
            entry.requested = true;
            true
        });
        if known {
            self.dispatch_async(plugin, Kind::Render, view, Value::Null);
        }
    }

    // ------------------------------------------------------------ 生命周期

    fn stop(&self, id: &str, wait: Duration) {
        let handle = self
            .isolates
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        if let Some(handle) = handle {
            let _ = handle.tx.send(Job::Stop);
            let _ = handle.finished.recv_timeout(wait);
        }
    }

    fn stop_all(&self, wait: Duration) {
        let handles: Vec<(String, Handle)> = self
            .isolates
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .collect();
        let mut replies = Vec::new();
        for (_, handle) in handles {
            let _ = handle.tx.send(Job::Stop);
            replies.push(handle.finished);
        }
        let deadline = std::time::Instant::now() + wait;
        for rx in replies {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let _ = rx.recv_timeout(left);
        }
    }

    fn reload(self: &Arc<Self>, id: &str) -> Result<(), String> {
        self.stop(id, Duration::from_millis(1500));
        self.with_registry(|r| r.remove_plugin(id));
        let plugin = self
            .discover()
            .into_iter()
            .find(|p| p.manifest.id == id)
            .ok_or_else(|| {
                if crate::is_en() {
                    format!("Plugin {id} no longer exists")
                } else {
                    format!("插件 {id} 已不存在")
                }
            })?;
        self.register(plugin);
        self.with_registry(|r| r.log(id, LogLevel::Info, crate::tr("已重新加载", "Reloaded")));
        self.activate_startup(Some(id));
        self.wake();
        Ok(())
    }

    // ------------------------------------------------------------ 宿主操作（权限门）

    fn delegate(&self, target: &str, caller: &str) -> Delegation<'_> {
        let id = self.delegation_seq.fetch_add(1, Ordering::Relaxed);
        self.delegations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(target.to_owned())
            .or_default()
            .push(DelegationEntry {
                id,
                caller: caller.to_owned(),
            });
        Delegation {
            shared: self,
            target: target.to_owned(),
            id,
        }
    }

    /// 插件自身声明了权限，且（若正在为其他插件服务）调用链上的每个插件也都有该权限。
    fn require_effective(&self, meta: &PluginMeta, permission: &Permission) -> Result<(), String> {
        self.require(meta, permission)?;
        let delegations = self
            .delegations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if delegations.is_empty() {
            return Ok(());
        }
        let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        let mut pending: Vec<&str> = vec![meta.id.as_str()];
        let mut seen: Vec<&str> = Vec::new();
        while let Some(plugin) = pending.pop() {
            if seen.contains(&plugin) {
                continue;
            }
            seen.push(plugin);
            for entry in delegations.get(plugin).into_iter().flatten() {
                let caller = entry.caller.as_str();
                let allowed = registry
                    .plugins
                    .get(caller)
                    .is_some_and(|p| p.has(permission));
                if !allowed {
                    return Err(if crate::is_en() {
                        format!("Cross-plugin call on behalf of {caller} denied: {caller} lacks permission {} (callee cannot elevate caller privileges)", permission.wire())
                    } else {
                        format!("正在为插件 {caller} 执行跨插件调用，而 {caller} 没有权限 {}；被调用的插件不能代替调用方使用自己的权限", permission.wire())
                    });
                }
                pending.push(caller);
            }
        }
        Ok(())
    }

    /// 处理插件脚本的一次 `__host.call`。在插件隔离线程上执行。
    pub fn op(
        self: &Arc<Self>,
        meta: &PluginMeta,
        op: &str,
        args: Value,
        in_filter: bool,
    ) -> Result<Value, String> {
        if !self.trace.load(Ordering::Relaxed) || op == "module.read" {
            return self.op_inner(meta, op, args, in_filter);
        }
        let summary: String =
            mochi_core::text_util::truncate_chars(&args.to_string(), 300).to_owned();
        let started = std::time::Instant::now();
        let result = self.op_inner(meta, op, args, in_filter);
        let outcome: String = match &result {
            Ok(value) => mochi_core::text_util::truncate_chars(&value.to_string(), 300).to_owned(),
            Err(error) => {
                if crate::is_en() {
                    format!("Error: {error}")
                } else {
                    format!("错误：{error}")
                }
            }
        };
        self.with_registry(|r| {
            r.log(
                &meta.id,
                LogLevel::Debug,
                format!(
                    "⟶ {op} {summary} ⟵ {outcome}（{:.1} ms）",
                    started.elapsed().as_secs_f64() * 1000.0
                ),
            )
        });
        result
    }

    fn workspace_path(&self, raw: &str) -> Result<PathBuf, String> {
        let path = Path::new(raw);
        let joined = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        if joined
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
            || !joined.starts_with(&self.root)
        {
            return Err(crate::tr(
                "路径必须位于当前工作区内",
                "Path must be inside the current workspace",
            )
            .into());
        }
        Ok(joined)
    }
}

#[cfg(test)]
mod delegation_tests {
    use super::*;
    use crate::services::RegistryServices;

    #[test]
    fn out_of_order_delegation_drop_removes_only_matching_frame() {
        let dir = tempfile::tempdir().unwrap();
        let services: Arc<dyn HostServices> =
            Arc::new(RegistryServices::headless(dir.path(), None));
        let host = PluginHost::start(services, HostOptions::trust_all());
        let shared = &host.shared;

        let first = shared.delegate("target-plugin", "caller-a");
        let second = shared.delegate("target-plugin", "caller-b");
        let third = shared.delegate("target-plugin", "caller-c");

        // 模拟并发/超时导致的乱序释放：先 drop first，栈中应保留 caller-b 与 caller-c。
        drop(first);
        {
            let map = shared.delegations.lock().unwrap();
            let callers: Vec<&str> = map["target-plugin"]
                .iter()
                .map(|e| e.caller.as_str())
                .collect();
            assert_eq!(callers, vec!["caller-b", "caller-c"]);
        }

        // 再 drop third，仅剩 caller-b。
        drop(third);
        {
            let map = shared.delegations.lock().unwrap();
            let callers: Vec<&str> = map["target-plugin"]
                .iter()
                .map(|e| e.caller.as_str())
                .collect();
            assert_eq!(callers, vec!["caller-b"]);
        }

        // 最后 drop second，target-plugin 条目应被清理干净。
        drop(second);
        assert!(shared.delegations.lock().unwrap().is_empty());
    }
}

//! 插件贡献点的运行时注册表。界面线程读取它来绘制命令、状态栏与视图。
use mochi_core::plugins::{AiToolContribution, KeyChord, Manifest, Permission, ViewContribution};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;

pub const LOG_LIMIT: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "detail", rename_all = "camelCase")]
pub enum PluginState {
    /// 已加载贡献点，尚未执行代码（懒激活）。
    Inactive,
    Activating,
    Active,
    /// 激活失败；修复后需要重新加载。
    Failed(String),
    /// 运行中超时或内存不足，本次会话内停止调度。
    Halted(String),
    /// 代码插件尚未在本机确认信任，或内容已变化需要重新确认。
    Untrusted,
    Disabled,
    /// 声明式 v2 插件：不执行代码。
    Declarative,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub directory: PathBuf,
    pub state: PluginState,
    /// 从开发者目录直接加载（修改文件后自动重载）。
    pub development: bool,
    pub fingerprint: String,
    pub permissions: Vec<String>,
    pub activation_ms: Option<u64>,
    pub timeouts: u32,
    pub errors: u32,
    /// 用户在本机撤销的权限（清单仍声明，但宿主按未授予处理）。
    pub revoked: Vec<String>,
    /// 累计脚本 CPU 时间（微秒）。
    pub cpu_us: u64,
    /// 使用了即将移除的 API：`(行号, 旧写法, 替代写法)`。
    pub deprecations: Vec<(String, usize, String, String)>,
    #[serde(skip)]
    pub manifest: Manifest,
}

impl PluginInfo {
    /// 清单声明了该权限且用户没有撤销。
    pub fn has(&self, permission: &Permission) -> bool {
        self.manifest.has_permission(permission)
            && !self.revoked.iter().any(|p| p == permission.wire())
    }
}

/// 插件声明的核心服务实现（`catalog::SERVICES`）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceEntry {
    pub service: String,
    pub id: String,
    pub plugin: String,
    pub title: String,
    pub description: String,
    /// 清单中的完整贡献项（模型列表、扩展名、节点输入等）。
    pub contribution: Value,
    /// 代码已登记实现（否则调用时先激活插件）。
    pub registered: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandEntry {
    pub id: String,
    pub title: String,
    pub category: String,
    pub description: String,
    pub icon: String,
    pub plugin: String,
    /// 代码已登记处理器（否则执行时先激活插件）。
    pub registered: bool,
    /// 由 `inkcove.commands.register` 动态创建，而非清单声明。
    pub dynamic: bool,
    /// 何时可执行（when 表达式，空为总是）。
    pub enablement: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Alignment {
    Left,
    Right,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusItem {
    pub plugin: String,
    pub id: String,
    pub text: String,
    pub tooltip: String,
    pub command: Option<String>,
    pub alignment: Alignment,
    pub priority: i32,
    /// 何时显示（when 表达式，空为总是）。
    pub when: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewEntry {
    pub plugin: String,
    pub contribution: ViewContribution,
    /// 最近一次 `ui.view.update` 提交的声明式视图树。
    pub tree: Option<Value>,
    pub revision: u64,
    /// 已向插件请求渲染、等待回复。
    pub requested: bool,
    /// 宿主持有的视图状态：输入框、开关、选择、标签页、树展开等控件按 `name` 读写，
    /// 不必往返插件；`render(state)` 与 `onAction(action, value, state)` 都能拿到它。
    pub state: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone)]
pub struct KeyBinding {
    pub chord: KeyChord,
    pub command: String,
    pub args: Value,
    pub plugin: String,
    pub when: String,
}

/// 插件贡献的菜单项（`contributes.menus`）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuEntry {
    pub plugin: String,
    pub location: String,
    pub command: String,
    pub when: String,
    pub group: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiToolEntry {
    /// 对模型公开的完整名称。
    pub name: String,
    pub plugin: String,
    pub contribution: AiToolContribution,
    pub registered: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSkillEntry {
    pub plugin: String,
    pub id: String,
    pub name: String,
    pub description: String,
    pub body: String,
    /// 该插件贡献的 AI 工具完整名称（加载 Skill 时一并披露）。
    pub tools: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Interceptor {
    pub hook: String,
    pub plugin: String,
    pub priority: i32,
    /// 登记的中间件阶段：`before` / `after` / `around`。
    pub phases: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    /// Unix 毫秒。
    pub at: i64,
    pub level: LogLevel,
    pub text: String,
}

/// 插件请求界面线程执行的动作。应用在收到唤醒后用 `PluginHost::drain_requests` 取出。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum UiRequest {
    Notify {
        plugin: String,
        level: String,
        message: String,
    },
    ExecuteBuiltin {
        plugin: String,
        command: String,
        args: Value,
    },
    OpenFile {
        plugin: String,
        path: PathBuf,
    },
    OpenView {
        plugin: String,
        view: String,
    },
    InsertText {
        plugin: String,
        text: String,
    },
    /// 对话框：`kind` 为 `input` / `pick` / `confirm`；用户回答后调用
    /// `PluginHost::resolve_prompt(plugin, ticket, value)`（取消时传 `null`）。
    Prompt {
        plugin: String,
        ticket: u64,
        kind: String,
        options: Value,
    },
}

#[derive(Default)]
pub struct Registry {
    pub plugins: BTreeMap<String, PluginInfo>,
    pub commands: Vec<CommandEntry>,
    pub status: Vec<StatusItem>,
    pub views: Vec<ViewEntry>,
    pub keybindings: Vec<KeyBinding>,
    pub ai_tools: Vec<AiToolEntry>,
    pub ai_skills: Vec<AiSkillEntry>,
    pub subscriptions: HashMap<String, BTreeSet<String>>,
    pub interceptors: Vec<Interceptor>,
    pub logs: HashMap<String, VecDeque<LogLine>>,
    /// 任一贡献变化时递增；界面据此判断是否需要重新布局。
    pub revision: u64,
    pub menus: Vec<MenuEntry>,
    /// 应用提供的上下文键（见 `catalog::CONTEXT_KEYS`）。
    pub app_context: BTreeMap<String, Value>,
    /// 插件设置的上下文键，总是 `<插件 id>.<键>`。
    pub plugin_context: BTreeMap<String, Value>,
    pub services: Vec<ServiceEntry>,
    pub agents: Vec<crate::ai_workflow::PluginAgent>,
}

impl Registry {
    /// 上下文键的值：应用键优先，其次插件键。
    pub fn context_value(&self, key: &str) -> Option<Value> {
        self.app_context
            .get(key)
            .or_else(|| self.plugin_context.get(key))
            .cloned()
    }

    /// 求值 when 表达式；`extra` 中的键优先（例如 view/title 菜单中的 `view`）。
    pub fn when(&self, source: &str, extra: &[(&str, Value)]) -> bool {
        if source.trim().is_empty() {
            return true;
        }
        crate::when_cache::compiled(source).is_some_and(|w| {
            w.eval(&|key| {
                extra
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| v.clone())
                    .or_else(|| self.context_value(key))
            })
        })
    }

    /// 插件命令当前是否可执行（未知命令视为可执行，由调用方报告“未知命令”）。
    pub fn command_enabled(&self, id: &str) -> bool {
        self.command_owner(id)
            .is_none_or(|c| self.when(&c.enablement, &[]))
    }

    /// 某位置当前可见的菜单项（插件已启用并获得信任、命令可执行、when 成立）。
    pub fn visible_menu(&self, location: &str, extra: &[(&str, Value)]) -> Vec<MenuEntry> {
        let mut items: Vec<MenuEntry> = self
            .menus
            .iter()
            .filter(|m| m.location == location)
            .filter(|m| self.plugin_runs(&m.plugin))
            .filter(|m| self.command_enabled(&m.command) && self.when(&m.when, extra))
            .cloned()
            .collect();
        items.sort_by(|a, b| a.group.cmp(&b.group));
        items
    }

    /// 插件已启用、已信任、没有失败。
    pub fn plugin_runs(&self, plugin: &str) -> bool {
        self.plugins.get(plugin).is_some_and(|p| {
            matches!(
                p.state,
                PluginState::Inactive | PluginState::Activating | PluginState::Active
            )
        })
    }

    pub fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn log(&mut self, plugin: &str, level: LogLevel, text: impl Into<String>) {
        let lines = self.logs.entry(plugin.to_owned()).or_default();
        if lines.len() >= LOG_LIMIT {
            lines.pop_front();
        }
        let text: String = text.into();
        let text: String = mochi_core::text_util::truncate_chars(&text, 8000).to_owned();
        lines.push_back(LogLine {
            at: mochi_core::jstime::now_millis(),
            level,
            text,
        });
        if level == LogLevel::Error {
            if let Some(info) = self.plugins.get_mut(plugin) {
                info.errors += 1;
            }
        }
    }

    pub fn set_state(&mut self, plugin: &str, state: PluginState) {
        if let Some(info) = self.plugins.get_mut(plugin) {
            if info.state != state {
                info.state = state;
                self.bump();
            }
        }
    }

    pub fn state(&self, plugin: &str) -> Option<PluginState> {
        self.plugins.get(plugin).map(|p| p.state.clone())
    }

    /// 清除一个插件运行期登记的全部内容；保留清单静态声明的命令、视图和 AI 工具。
    pub fn clear_runtime(&mut self, plugin: &str) {
        self.commands.retain(|c| c.plugin != plugin || !c.dynamic);
        for command in self.commands.iter_mut().filter(|c| c.plugin == plugin) {
            command.registered = false;
        }
        self.status.retain(|s| s.plugin != plugin);
        for view in self.views.iter_mut().filter(|v| v.plugin == plugin) {
            view.tree = None;
            view.requested = false;
        }
        for tool in self.ai_tools.iter_mut().filter(|t| t.plugin == plugin) {
            tool.registered = false;
        }
        for service in self.services.iter_mut().filter(|s| s.plugin == plugin) {
            service.registered = false;
        }
        self.subscriptions.remove(plugin);
        self.interceptors.retain(|i| i.plugin != plugin);
        let prefix = format!("{plugin}.");
        self.plugin_context.retain(|k, _| !k.starts_with(&prefix));
        self.bump();
    }

    /// 移除一个插件的所有痕迹（卸载或重新扫描前）。
    pub fn remove_plugin(&mut self, plugin: &str) {
        self.clear_runtime(plugin);
        self.commands.retain(|c| c.plugin != plugin);
        self.views.retain(|v| v.plugin != plugin);
        self.keybindings.retain(|k| k.plugin != plugin);
        self.menus.retain(|m| m.plugin != plugin);
        self.ai_tools.retain(|t| t.plugin != plugin);
        self.ai_skills.retain(|s| s.plugin != plugin);
        self.services.retain(|s| s.plugin != plugin);
        self.agents.retain(|a| a.plugin != plugin);
        self.plugins.remove(plugin);
        self.bump();
    }

    pub fn command_owner(&self, id: &str) -> Option<&CommandEntry> {
        self.commands.iter().find(|c| c.id == id)
    }

    /// 匹配该事件名的已订阅插件。
    pub fn subscribers(&self, name: &str) -> Vec<String> {
        self.subscriptions
            .iter()
            .filter(|(_, patterns)| {
                patterns
                    .iter()
                    .any(|p| crate::catalog::pattern_matches(p, name))
            })
            .map(|(plugin, _)| plugin.clone())
            .collect()
    }
}

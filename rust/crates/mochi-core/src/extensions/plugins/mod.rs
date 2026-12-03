//! 插件包的清单、安装、打包与启用状态。
//!
//! - `manifestVersion: 2`：纯声明式插件，宿主解释 `ui.json`，不执行代码。
//! - `manifestVersion: 3`：代码插件。`main` 指向的 JavaScript 由
//!   `mochi-plugin-host` 在隔离的 QuickJS 运行时中执行，能力由 `permissions` 限定。
//!
//! 本模块只负责磁盘格式与校验，不执行插件代码。
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub mod api;
mod extensions;
pub mod package;
pub use extensions::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub manifest_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub permissions: Vec<Permission>,
    #[serde(default)]
    pub contributions: Contributions,
    #[serde(default)]
    pub module: Option<String>,
    /// v3：插件入口脚本（相对插件目录的 `.js`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main: Option<String>,
    /// v3：何时激活插件。缺省为按贡献点懒激活；`*` 或 `onStartup` 为启动即激活。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub activation_events: Vec<String>,
    /// v3：静态贡献点。宿主无需运行插件即可展示命令、视图与 AI 工具。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contributes: Option<Contributes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engines: Option<Engines>,
    /// v3：依赖的其他插件 `id → 版本要求`。依赖先激活，可通过 `inkcove.plugins.invoke` 调用其导出。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Limits>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub homepage: String,
    /// 启用的实验性 API 提案（见 [`api::PROPOSALS`]）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enabled_api_proposals: Vec<String>,
    /// 细粒度能力范围：把权限收窄到具体路径或网络域名。
    /// `workspace-read` / `workspace-write` → 工作区相对路径通配（`知识库/**`），
    /// `network` → 域名（`api.example.com`、`*.example.com`）。没有列出的权限不受限。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub capabilities: BTreeMap<String, Vec<String>>,
    /// 允许其他插件经 `inkcove.plugins.invoke` 调用的导出函数。未声明时不允许任何跨插件调用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exports: Option<Vec<String>>,
}

impl Manifest {
    /// 是否为执行 JavaScript 的代码插件。
    pub fn is_code(&self) -> bool {
        self.manifest_version >= 3 && self.main.is_some()
    }
    pub fn has_permission(&self, permission: &Permission) -> bool {
        self.permissions.contains(permission)
    }
    pub fn contributes(&self) -> &Contributes {
        static EMPTY: std::sync::OnceLock<Contributes> = std::sync::OnceLock::new();
        self.contributes
            .as_ref()
            .unwrap_or_else(|| EMPTY.get_or_init(Contributes::default))
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum Permission {
    WorkspaceRead,
    WorkspaceWrite,
    PluginStorage,
    Network,
    ShellLaunch,
    AiRead,
    AiWrite,
    /// v3：修改应用设置（经 `settings_update` 等工具）。
    SettingsWrite,
    /// v3：在插件中运行 Inkcove AI（`inkcove.ai.run`），消耗用户的模型额度。
    AiRun,
}

impl Permission {
    pub const ALL: &'static [Permission] = &[
        Permission::WorkspaceRead,
        Permission::WorkspaceWrite,
        Permission::PluginStorage,
        Permission::Network,
        Permission::ShellLaunch,
        Permission::AiRead,
        Permission::AiWrite,
        Permission::SettingsWrite,
        Permission::AiRun,
    ];
    pub fn wire(&self) -> &'static str {
        match self {
            Permission::WorkspaceRead => "workspace-read",
            Permission::WorkspaceWrite => "workspace-write",
            Permission::PluginStorage => "plugin-storage",
            Permission::Network => "network",
            Permission::ShellLaunch => "shell-launch",
            Permission::AiRead => "ai-read",
            Permission::AiWrite => "ai-write",
            Permission::SettingsWrite => "settings-write",
            Permission::AiRun => "ai-run",
        }
    }
    pub fn from_wire(value: &str) -> Option<Permission> {
        Permission::ALL.iter().find(|p| p.wire() == value).cloned()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Engines {
    /// 例如 `>=1.4.0`。宿主版本不满足时拒绝安装。
    #[serde(default, rename = "inkcove", alias = "mochi")]
    pub mochi: String,
    /// 支持的插件 API 版本范围，例如 `^1.2`（见 [`api::API_VERSION`]）。
    #[serde(
        default,
        rename = "inkcoveApi",
        alias = "mochiApi",
        skip_serializing_if = "String::is_empty"
    )]
    pub mochi_api: String,
}

/// 运行时限额。缺省值由宿主决定，插件只能在宿主允许的上限内调整。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    #[serde(default)]
    pub memory_mb: Option<u32>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// v3 静态贡献点。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Contributes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<CommandContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keybindings: Vec<KeybindingContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<ViewContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configuration: Vec<ConfigurationContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_tools: Vec<AiToolContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_skills: Vec<AiSkillContribution>,
    /// 菜单位置 → 菜单项。位置见 [`MENU_LOCATIONS`]。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub menus: BTreeMap<String, Vec<MenuContribution>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_agents: Vec<AiAgentContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_context_providers: Vec<ProviderContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ai_model_providers: Vec<ModelProviderContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workflow_nodes: Vec<WorkflowNodeContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search_providers: Vec<ProviderContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preview_providers: Vec<FileProviderContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub formatters: Vec<FileProviderContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<ThemeContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub icon_packs: Vec<IconPackContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub syntaxes: Vec<SyntaxContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layouts: Vec<LayoutContribution>,
}

/// 插件可以贡献菜单项的位置。
pub const MENU_LOCATIONS: &[(&str, &str)] = &[
    (
        "commandPalette",
        "命令面板：用 when 控制命令何时出现（默认所有命令都出现）",
    ),
    ("editor/context", "编辑器右键菜单；命令收到参数 { path }"),
    (
        "explorer/context",
        "文件栏右键菜单；命令收到参数 { path, directory }",
    ),
    (
        "view/title",
        "插件视图标题栏按钮；when 中可用 view == '<视图 id>'",
    ),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuContribution {
    pub command: String,
    /// 何时显示，见 `plugin_when`。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub when: String,
    /// 分组排序键；不同分组之间画分隔线。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandContribution {
    /// 全局唯一，必须以 `<插件 id>.` 开头。
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// 命令何时可执行（when 表达式）。不成立时命令面板、菜单与快捷键都不会执行它。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub enablement: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeybindingContribution {
    pub command: String,
    /// `Ctrl+Alt+K`、`Ctrl+Shift+F7` 形式；至少带 Ctrl 或 Alt。
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
    /// 何时生效（when 表达式）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub when: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewContribution {
    /// 插件内唯一。代码中以 `inkcove.ui.registerView(id, provider)` 提供内容。
    pub id: String,
    pub slot: PluginSlot,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// 何时显示（when 表达式）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub when: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigurationContribution {
    /// 插件内唯一的配置键，例如 `greeting`。
    pub key: String,
    /// `boolean` | `number` | `string` | `enum`
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub default: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiToolContribution {
    /// 插件内唯一，`[a-z0-9_]`。暴露给 AI 的完整名称见 `ai_tool_name`。
    pub name: String,
    pub description: String,
    /// JSON Schema（type=object）。
    #[serde(default = "empty_object_schema")]
    pub parameters: Value,
    /// `read` 或 `write`；决定 AI 调用时经过的用户权限门。
    #[serde(default = "default_effect")]
    pub effect: String,
}

fn empty_object_schema() -> Value {
    serde_json::json!({"type":"object","properties":{}})
}
fn default_effect() -> String {
    "read".into()
}

/// 插件 AI 工具对模型公开的名称：`plugin__<id 规范化>__<name>`，只含 `[a-z0-9_]`。
pub fn ai_tool_name(plugin_id: &str, tool: &str) -> String {
    let id: String = plugin_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("plugin__{id}__{tool}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSkillContribution {
    /// 相对插件目录的 Markdown 文件；可带 `name`/`description` frontmatter。
    pub file: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Contributions {
    #[serde(default)]
    pub navigation: bool,
    #[serde(default)]
    pub commands: Vec<String>,
    #[serde(default)]
    pub tools: Option<String>,
    #[serde(default)]
    pub ui: Option<String>,
    /// 将插件的宿主渲染界面注册到指定容器。`navigation` 是早期 v2
    /// 简写的兼容字段；新插件应使用 `slots`，以便同一插件贡献多个位置。
    #[serde(default)]
    pub slots: Vec<SlotContribution>,
}

/// Inkcove明确提供给第三方插件的界面容器。插件只能向这些受控插槽贡献内容，
/// 不可注入任意 HTML、Win32 句柄或宿主内部布局。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PluginSlot {
    Navigation,
    Sidebar,
    RightSidebar,
    EditorToolbar,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotContribution {
    pub slot: PluginSlot,
    pub title: String,
    #[serde(default)]
    pub icon: String,
    /// 默认复用 `contributions.ui`；可指定该容器专用的声明式界面文件。
    #[serde(default)]
    pub ui: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RegisteredSlot {
    pub plugin: Installed,
    pub contribution: SlotContribution,
}
#[derive(Debug, Clone)]
pub struct Installed {
    pub manifest: Manifest,
    pub directory: PathBuf,
    pub enabled: bool,
}
/// 宿主渲染的最小界面描述；插件不能注入 HTML/JS。
#[derive(Debug, Clone, Deserialize)]
pub struct UiSchema {
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default)]
    pub sections: Vec<UiSection>,
}
#[derive(Debug, Clone, Deserialize)]
pub struct UiSection {
    pub title: String,
    #[serde(default)]
    pub cards: Vec<String>,
    #[serde(default)]
    pub actions: Vec<String>,
}
pub struct PluginService {
    root: PathBuf,
}

impl PluginService {
    pub fn new(workspace: impl AsRef<Path>) -> Self {
        Self {
            root: workspace.as_ref().join(".mochi").join("plugins"),
        }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn list(&self) -> Result<Vec<Installed>> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let disabled = self.disabled()?;
        let mut result = Vec::new();
        for entry in fs::read_dir(&self.root)?.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            if let Ok(manifest) = read_manifest(&entry.path()) {
                let enabled = !disabled.contains(&manifest.id);
                result.push(Installed {
                    manifest,
                    directory: entry.path(),
                    enabled,
                });
            }
        }
        result.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
        Ok(result)
    }
    pub fn load_ui(&self, plugin: &Installed) -> Result<Option<UiSchema>> {
        self.load_ui_path(plugin, plugin.manifest.contributions.ui.as_deref())
    }
    pub fn load_slot_ui(&self, slot: &RegisteredSlot) -> Result<Option<UiSchema>> {
        self.load_ui_path(
            &slot.plugin,
            slot.contribution
                .ui
                .as_deref()
                .or(slot.plugin.manifest.contributions.ui.as_deref()),
        )
    }
    fn load_ui_path(&self, plugin: &Installed, relative: Option<&str>) -> Result<Option<UiSchema>> {
        let Some(relative) = relative else {
            return Ok(None);
        };
        let path = safe_join(&plugin.directory, relative)?;
        if !path.is_file() {
            bail!("插件 UI 文件不存在：{relative}");
        }
        Ok(Some(serde_json::from_slice(&fs::read(path)?)?))
    }
    /// 所有已启用插件的声明式容器贡献。旧 `navigation: true` 自动投影为
    /// 一个导航插槽，以保证最早的 v2 包仍能运行。
    pub fn registered_slots(&self) -> Result<Vec<RegisteredSlot>> {
        let mut slots = Vec::new();
        for plugin in self.list()?.into_iter().filter(|plugin| plugin.enabled) {
            let mut declared = plugin.manifest.contributions.slots.clone();
            if plugin.manifest.contributions.navigation
                && !declared
                    .iter()
                    .any(|slot| slot.slot == PluginSlot::Navigation)
            {
                declared.push(SlotContribution {
                    slot: PluginSlot::Navigation,
                    title: plugin.manifest.name.clone(),
                    icon: plugin.manifest.icon.clone(),
                    ui: None,
                });
            }
            slots.extend(
                declared
                    .into_iter()
                    .filter(|slot| !slot.title.trim().is_empty())
                    .map(|contribution| RegisteredSlot {
                        plugin: plugin.clone(),
                        contribution,
                    }),
            );
        }
        Ok(slots)
    }
    pub fn install_zip(&self, archive: impl AsRef<Path>) -> Result<Installed> {
        const MAX_ZIP_ENTRIES: usize = 5000;
        const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
        const MAX_ZIP_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
        const MAX_ZIP_TOTAL_BYTES: u64 = 64 * 1024 * 1024;

        let file = fs::File::open(archive)?;
        let mut zip = zip::ZipArchive::new(file).context("无效插件 ZIP")?;
        if zip.len() > MAX_ZIP_ENTRIES {
            bail!("插件 ZIP 文件过多（最多 {MAX_ZIP_ENTRIES} 项）");
        }
        let mut manifest_entry = None;
        for i in 0..zip.len() {
            let name = crate::paths::to_forward_slashes(zip.by_index(i)?.name());
            if name.ends_with("manifest.json") && manifest_entry.replace(name).is_some() {
                bail!("ZIP 中只能有一个 manifest.json");
            }
        }
        let entry = manifest_entry.ok_or_else(|| anyhow::anyhow!("插件包缺少 manifest.json"))?;
        let prefix = entry.trim_end_matches("manifest.json");
        let manifest: Manifest = {
            let mut f = zip.by_name(&entry)?;
            let mut text = String::new();
            (&mut f)
                .take(MAX_MANIFEST_BYTES + 1)
                .read_to_string(&mut text)?;
            if text.len() as u64 > MAX_MANIFEST_BYTES {
                bail!("插件 manifest.json 超过 1 MiB 上限");
            }
            serde_json::from_str(text.trim_start_matches('\u{feff}'))?
        };
        validate(&manifest)?;
        fs::create_dir_all(&self.root)?;
        let staging = self.root.join(format!(".install-{}", manifest.id));
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::create_dir(&staging)?;
        let extract_result = (|| -> Result<()> {
            let mut total_written: u64 = 0;
            for i in 0..zip.len() {
                let mut file = zip.by_index(i)?;
                let name = crate::paths::to_forward_slashes(file.name());
                let Some(relative) = name.strip_prefix(prefix) else {
                    continue;
                };
                if relative.is_empty() {
                    continue;
                }
                let target = safe_join(&staging, relative)?;
                if file.is_dir() {
                    fs::create_dir_all(target)?;
                } else {
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    let remaining = MAX_ZIP_TOTAL_BYTES.saturating_sub(total_written);
                    let entry_limit = MAX_ZIP_ENTRY_BYTES.min(remaining);
                    let mut output = fs::File::create(target)?;
                    let copied =
                        std::io::copy(&mut (&mut file).take(entry_limit + 1), &mut output)?;
                    if copied > MAX_ZIP_ENTRY_BYTES {
                        bail!("插件 ZIP 中文件 {relative} 超过 32 MiB 上限");
                    }
                    total_written = total_written
                        .checked_add(copied)
                        .ok_or_else(|| anyhow::anyhow!("插件 ZIP 解压大小溢出"))?;
                    if total_written > MAX_ZIP_TOTAL_BYTES {
                        bail!("插件 ZIP 解压总大小超过 64 MiB 上限");
                    }
                }
            }
            Ok(())
        })();
        if let Err(err) = extract_result {
            let _ = fs::remove_dir_all(&staging);
            return Err(err);
        }
        let checked = read_manifest(&staging)?;
        validate(&checked)?;
        let target = self.root.join(&manifest.id);
        self.replace_with(&manifest.id, &staging)?;
        Ok(Installed {
            manifest: checked,
            directory: target,
            enabled: true,
        })
    }
    /// 将一个已校验的 v2 插件工程打成可导入 ZIP。
    ///
    /// 这让创作者不必安装 Node/Electron 工具链；宿主只接受同一份
    /// `manifest.json`，因此“创作 → 打包 → 导入”的校验边界一致。
    pub fn package_dir(
        &self,
        directory: impl AsRef<Path>,
        destination: impl AsRef<Path>,
    ) -> Result<()> {
        let directory = directory.as_ref();
        let manifest = read_manifest(directory)?;
        validate(&manifest)?;
        let destination = destination.as_ref();
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = fs::File::create(destination)?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        write_plugin_tree(&mut zip, directory, directory, options)?;
        zip.finish()?;
        Ok(())
    }
    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let manifest = read_manifest(&self.root.join(id))?;
        let mut disabled = self.disabled()?;
        if enabled {
            disabled.remove(&manifest.id);
        } else {
            disabled.insert(manifest.id);
        }
        fs::create_dir_all(&self.root)?;
        mochi_platform::fs_atomic::write_atomic(
            self.root.join(".state.json"),
            &serde_json::to_vec_pretty(&State { disabled })?,
        )?;
        Ok(())
    }
    pub fn uninstall(&self, id: &str) -> Result<()> {
        validate_id(id)?;
        let path = self.root.join(id);
        if path.exists() {
            fs::remove_dir_all(path)?;
        }
        let mut disabled = self.disabled()?;
        disabled.remove(id);
        mochi_platform::fs_atomic::write_atomic(
            self.root.join(".state.json"),
            &serde_json::to_vec_pretty(&State { disabled })?,
        )?;
        Ok(())
    }
    fn disabled(&self) -> Result<BTreeSet<String>> {
        let path = self.root.join(".state.json");
        if !path.exists() {
            return Ok(BTreeSet::new());
        }
        Ok(serde_json::from_slice::<State>(&fs::read(path)?)?.disabled)
    }
}
#[derive(Serialize, Deserialize, Default)]
struct State {
    #[serde(default)]
    disabled: BTreeSet<String>,
}
fn read_manifest(dir: &Path) -> Result<Manifest> {
    let bytes = fs::read(dir.join("manifest.json"))?;
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    validate(&manifest)?;
    Ok(manifest)
}
/// 校验一份已解析的清单。安装、打包、开发者模式加载共用同一套规则。
pub fn validate_manifest(m: &Manifest) -> Result<()> {
    validate(m)
}

pub fn validate(m: &Manifest) -> Result<()> {
    if !matches!(m.manifest_version, 2 | 3) {
        bail!("仅支持插件 manifestVersion: 2（声明式）或 3（代码插件）");
    }
    validate_id(&m.id)?;
    if m.manifest_version == 2 && (m.main.is_some() || m.contributes.is_some()) {
        bail!("main 与 contributes 需要 manifestVersion: 3");
    }
    if let Some(main) = &m.main {
        validate_relative(main)?;
        if !main.ends_with(".js") {
            bail!("插件入口 main 必须是 .js 文件");
        }
    }
    if let Some(engines) = &m.engines {
        if !version_satisfies(HOST_VERSION, &engines.mochi) {
            bail!(
                "插件需要Inkcove {}，当前版本为 {HOST_VERSION}",
                engines.mochi.trim()
            );
        }
    }
    api::check_compatibility(
        m.engines
            .as_ref()
            .map(|e| e.mochi_api.as_str())
            .unwrap_or(""),
        &m.enabled_api_proposals,
    )?;
    validate_capabilities(m)?;
    if let Some(exports) = &m.exports {
        if exports.len() > 200
            || exports.iter().any(|name| {
                name.is_empty()
                    || name.len() > 64
                    || matches!(name.as_str(), "activate" | "deactivate")
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
            })
        {
            bail!("exports 只能列出普通函数名（不能是 activate / deactivate）");
        }
    }
    for dependency in m.dependencies.keys() {
        validate_id(dependency)?;
        if dependency == &m.id {
            bail!("插件不能依赖自己");
        }
    }
    validate_contributes(m)?;
    extensions::validate(m)?;
    if m.name.trim().is_empty() {
        bail!("插件名称为空");
    }
    validate_version(&m.version)?;
    if let Some(module) = &m.module {
        if !module.ends_with(".wasm") {
            bail!("插件模块必须是 .wasm");
        }
    }
    for slot in &m.contributions.slots {
        if slot.title.trim().is_empty() {
            bail!("插件容器贡献必须有标题");
        }
        if let Some(ui) = &slot.ui {
            validate_relative(ui)?;
        }
    }
    if let Some(ui) = &m.contributions.ui {
        validate_relative(ui)?;
    }
    Ok(())
}
/// 校验插件版本字符串：仅允许安全 ASCII 版本字符，拒绝路径遍历与分隔符。
pub fn validate_version(version: &str) -> Result<()> {
    if version.is_empty()
        || version.len() > 64
        || version == "."
        || version == ".."
        || version.contains("..")
        || !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
    {
        bail!("插件版本格式无效：{version}");
    }
    Ok(())
}

/// 插件 API 对应的宿主版本，与工作区包版本一致。
pub const HOST_VERSION: &str = env!("CARGO_PKG_VERSION");

fn validate_contributes(m: &Manifest) -> Result<()> {
    let Some(c) = &m.contributes else {
        return Ok(());
    };
    let prefix = format!("{}.", m.id);
    let mut commands = BTreeSet::new();
    for command in &c.commands {
        if !command.id.starts_with(&prefix) || command.id.len() == prefix.len() {
            bail!("命令 {} 必须以 {prefix} 开头", command.id);
        }
        if command.title.trim().is_empty() {
            bail!("命令 {} 缺少标题", command.id);
        }
        if !commands.insert(command.id.as_str()) {
            bail!("命令 {} 重复声明", command.id);
        }
        check_when(
            &command.enablement,
            &format!("命令 {} 的 enablement", command.id),
        )?;
    }
    for binding in &c.keybindings {
        if !commands.contains(binding.command.as_str()) {
            bail!("快捷键指向未声明的命令 {}", binding.command);
        }
        parse_key_chord(&binding.key)?;
        check_when(&binding.when, &format!("快捷键 {} 的 when", binding.key))?;
    }
    let mut views = BTreeSet::new();
    for view in &c.views {
        if !valid_local_name(&view.id) || !views.insert(view.id.as_str()) {
            bail!("视图 ID 无效或重复：{}", view.id);
        }
        if view.slot == PluginSlot::EditorToolbar {
            bail!("视图不能放在 editor-toolbar，请改用命令");
        }
        if view.title.trim().is_empty() {
            bail!("视图 {} 缺少标题", view.id);
        }
        check_when(&view.when, &format!("视图 {} 的 when", view.id))?;
    }
    for (location, items) in &c.menus {
        if !MENU_LOCATIONS.iter().any(|(id, _)| id == location) {
            bail!(
                "未知的菜单位置 {location}，可用：{}",
                MENU_LOCATIONS
                    .iter()
                    .map(|(id, _)| *id)
                    .collect::<Vec<_>>()
                    .join("、")
            );
        }
        if items.len() > 50 {
            bail!("菜单 {location} 的项目过多（最多 50 个）");
        }
        for item in items {
            if !commands.contains(item.command.as_str()) {
                bail!("菜单 {location} 指向未声明的命令 {}", item.command);
            }
            check_when(
                &item.when,
                &format!("菜单 {location} 中 {} 的 when", item.command),
            )?;
        }
    }
    let mut keys = BTreeSet::new();
    for config in &c.configuration {
        if !valid_local_name(&config.key) || !keys.insert(config.key.as_str()) {
            bail!("配置键无效或重复：{}", config.key);
        }
        if !matches!(
            config.kind.as_str(),
            "boolean" | "number" | "string" | "enum"
        ) {
            bail!("配置 {} 的类型应为 boolean/number/string/enum", config.key);
        }
    }
    let mut tools = BTreeSet::new();
    for tool in &c.ai_tools {
        if tool.name.is_empty()
            || tool.name.len() > 40
            || !tool
                .name
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
            || !tools.insert(tool.name.as_str())
        {
            bail!("AI 工具名无效或重复：{}", tool.name);
        }
        if tool.description.trim().is_empty() {
            bail!("AI 工具 {} 缺少描述", tool.name);
        }
        if tool.parameters.get("type").and_then(Value::as_str) != Some("object") {
            bail!(
                "AI 工具 {} 的 parameters 必须是 type=object 的 JSON Schema",
                tool.name
            );
        }
        if !matches!(tool.effect.as_str(), "read" | "write") {
            bail!("AI 工具 {} 的 effect 应为 read 或 write", tool.name);
        }
    }
    if !c.ai_tools.is_empty() && !m.has_permission(&Permission::AiWrite) {
        bail!("贡献 AI 工具需要 ai-write 权限");
    }
    for skill in &c.ai_skills {
        validate_relative(&skill.file)?;
        if !skill.file.ends_with(".md") {
            bail!("AI Skill 文件必须是 .md：{}", skill.file);
        }
    }
    if (!c.commands.is_empty() || !c.views.is_empty() || !c.ai_tools.is_empty()) && m.main.is_none()
    {
        bail!("声明命令、视图或 AI 工具的插件必须提供 main 入口");
    }
    Ok(())
}

fn validate_capabilities(m: &Manifest) -> Result<()> {
    for (permission, scopes) in &m.capabilities {
        let parsed = Permission::from_wire(permission)
            .filter(|p| {
                matches!(
                    p,
                    Permission::WorkspaceRead | Permission::WorkspaceWrite | Permission::Network
                )
            })
            .ok_or_else(|| {
                anyhow::anyhow!("capabilities 只能收窄 workspace-read、workspace-write 或 network：{permission}")
            })?;
        if !m.has_permission(&parsed) {
            bail!("capabilities.{permission} 需要先在 permissions 中声明该权限");
        }
        if scopes.is_empty() || scopes.len() > 64 {
            bail!("capabilities.{permission} 应列出 1–64 项");
        }
        for scope in scopes {
            if parsed == Permission::Network {
                let host = scope.strip_prefix("*.").unwrap_or(scope);
                if host.is_empty()
                    || host.len() > 253
                    || !host
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
                {
                    bail!("网络范围必须是域名或 *.域名：{scope}");
                }
            } else {
                validate_relative(scope)?;
                if scope.trim().is_empty() {
                    bail!("路径范围不能为空");
                }
            }
        }
    }
    Ok(())
}

/// 工作区相对路径是否落在能力范围内。`**` 匹配任意多级，`*` 匹配一级中的任意字符。
pub fn scope_allows_path(scopes: &[String], relative: &str) -> bool {
    let path = crate::paths::to_forward_slashes(relative);
    let path = path.trim_start_matches("./").trim_end_matches('/');
    scopes.iter().any(|scope| {
        let scope = crate::paths::to_forward_slashes(scope);
        let scope = scope.trim_end_matches('/');
        glob_match(scope, path)
            // 列出目录本身也允许（例如范围 `知识库/**` 允许读取 `知识库`）。
            || scope.strip_suffix("/**").is_some_and(|dir| dir == path)
    })
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').collect();
    let t: Vec<&str> = if text.is_empty() {
        Vec::new()
    } else {
        text.split('/').collect()
    };
    fn segment(p: &str, t: &str) -> bool {
        let pc: Vec<char> = p.chars().collect();
        let tc: Vec<char> = t.chars().collect();
        let (mut pi, mut ti) = (0usize, 0usize);
        let mut star_pi: Option<usize> = None;
        let mut star_ti = 0usize;
        while ti < tc.len() {
            if pi < pc.len() && pc[pi] == '*' {
                star_pi = Some(pi);
                star_ti = ti;
                pi += 1;
            } else if pi < pc.len() && pc[pi] == tc[ti] {
                pi += 1;
                ti += 1;
            } else if let Some(sp) = star_pi {
                pi = sp + 1;
                star_ti += 1;
                ti = star_ti;
            } else {
                return false;
            }
        }
        while pi < pc.len() && pc[pi] == '*' {
            pi += 1;
        }
        pi == pc.len()
    }
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;
    while ti < t.len() {
        if pi < p.len() && p[pi] == "**" {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if pi < p.len() && segment(p[pi], t[ti]) {
            pi += 1;
            ti += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == "**" {
        pi += 1;
    }
    pi == p.len()
}

/// 主机名是否落在网络范围内（`*.example.com` 匹配子域名，不匹配 `example.com` 本身）。
pub fn scope_allows_host(scopes: &[String], host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    scopes.iter().any(|scope| {
        let scope = scope.to_ascii_lowercase();
        match scope.strip_prefix("*.") {
            Some(suffix) => host.ends_with(&format!(".{suffix}")),
            None => host == scope,
        }
    })
}

fn check_when(source: &str, what: &str) -> Result<()> {
    crate::plugin_when::parse(source)
        .map(|_| ())
        .map_err(|e| anyhow::anyhow!("{what} 无效：{e}"))
}

fn valid_local_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// 解析后的快捷键：Windows 虚拟键码与修饰键。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub key: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// `Ctrl+Alt+K` → `KeyChord`。必须带 Ctrl 或 Alt，避免插件劫持普通文字输入。
pub fn parse_key_chord(text: &str) -> Result<KeyChord> {
    let mut chord = KeyChord {
        key: 0,
        ctrl: false,
        shift: false,
        alt: false,
    };
    for part in text.split('+').map(str::trim) {
        let lower = part.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => chord.ctrl = true,
            "shift" => chord.shift = true,
            "alt" => chord.alt = true,
            key if chord.key == 0 => {
                chord.key = match key {
                    k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => {
                        k.as_bytes()[0].to_ascii_uppercase() as u16
                    }
                    k if k.starts_with('f') && k.len() <= 3 => match k[1..].parse::<u16>() {
                        Ok(n @ 1..=24) => 0x6F + n,
                        _ => bail!("无法识别的按键 {part}"),
                    },
                    "enter" => 0x0D,
                    "space" => 0x20,
                    "tab" => 0x09,
                    "up" => 0x26,
                    "down" => 0x28,
                    "left" => 0x25,
                    "right" => 0x27,
                    "esc" | "escape" => 0x1B,
                    "backspace" => 0x08,
                    "home" => 0x24,
                    "end" => 0x23,
                    "pageup" => 0x21,
                    "pagedown" => 0x22,
                    "insert" => 0x2D,
                    "delete" | "del" => 0x2E,
                    ";" => 0xBA,
                    "=" => 0xBB,
                    "," => 0xBC,
                    "-" => 0xBD,
                    "." => 0xBE,
                    "/" => 0xBF,
                    "`" => 0xC0,
                    "[" => 0xDB,
                    "\\" => 0xDC,
                    "]" => 0xDD,
                    "'" => 0xDE,
                    _ => bail!("无法识别的按键 {part}"),
                }
            }
            _ => bail!("快捷键 {text} 只能有一个主键"),
        }
    }
    if chord.key == 0 {
        bail!("快捷键 {text} 缺少主键");
    }
    if !chord.ctrl && !chord.alt {
        bail!("快捷键 {text} 必须包含 Ctrl 或 Alt");
    }
    Ok(chord)
}

/// 精简的 semver 判断：支持 `>=x.y.z`、`>`、`<=`、`<`、`^`、`~`、`=`、`*` 与空要求。
pub fn version_satisfies(version: &str, requirement: &str) -> bool {
    fn parse(v: &str) -> Option<(u64, u64, u64)> {
        let mut it = v.trim().trim_start_matches('v').split(['.', '-', '+']);
        let major = it.next()?.parse().ok()?;
        let minor = it.next().unwrap_or("0").parse().ok()?;
        let patch = it.next().unwrap_or("0").parse().ok()?;
        Some((major, minor, patch))
    }
    let requirement = requirement.trim();
    if requirement.is_empty() || requirement == "*" {
        return true;
    }
    // `>=1.4 <2` 形式：空格分隔的多个条件须同时满足。
    if requirement.contains(char::is_whitespace) {
        return requirement
            .split_whitespace()
            .all(|part| version_satisfies(version, part));
    }
    let Some(have) = parse(version) else {
        return false;
    };
    let (op, rest) = [">=", "<=", "^", "~", ">", "<", "="]
        .iter()
        .find_map(|op| requirement.strip_prefix(op).map(|rest| (*op, rest)))
        .unwrap_or(("=", requirement));
    let Some(want) = parse(rest) else {
        return false;
    };
    match op {
        ">=" => have >= want,
        ">" => have > want,
        "<=" => have <= want,
        "<" => have < want,
        "^" if want.0 > 0 => have.0 == want.0 && have >= want,
        "^" => have.0 == 0 && have.1 == want.1 && have >= want,
        "~" => have.0 == want.0 && have.1 == want.1 && have >= want,
        _ => have == want,
    }
}

/// 插件目录内容指纹（排序后的相对路径 + 字节）。代码插件的本机信任绑定到该值，
/// 同步或他人修改插件文件后需要重新确认。
pub fn content_fingerprint(directory: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let path = entry.path();
            if ty.is_symlink() {
                bail!("插件目录不能包含符号链接：{}", path.display());
            }
            if ty.is_dir() {
                walk(root, &path, out)?;
            } else if ty.is_file() {
                let rel = crate::paths::forward_slash_path(
                    path.strip_prefix(root).context("插件文件不在目录中")?,
                );
                out.push((rel, path));
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(directory, directory, &mut files)?;
    files.sort();
    let mut hash = Sha256::new();
    for (rel, path) in files {
        hash.update(rel.as_bytes());
        hash.update([0]);
        hash.update(fs::read(path)?);
        hash.update([0]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// 从磁盘读取并校验一个插件目录的清单（开发者模式与安装共用）。
pub fn read_manifest_dir(dir: &Path) -> Result<Manifest> {
    read_manifest(dir)
}

fn validate_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        bail!("无效插件 ID");
    }
    Ok(())
}
fn safe_join(root: &Path, relative: &str) -> Result<PathBuf> {
    validate_relative(relative)?;
    Ok(root.join(relative))
}
fn validate_relative(relative: &str) -> Result<()> {
    let path = Path::new(relative);
    if path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!("插件包包含越界路径");
    }
    Ok(())
}

fn write_plugin_tree(
    zip: &mut zip::ZipWriter<fs::File>,
    root: &Path,
    current: &Path,
    options: zip::write::SimpleFileOptions,
) -> Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let ty = entry.file_type()?;
        if ty.is_symlink() {
            bail!("插件工程不能包含符号链接：{}", path.display());
        }
        if ty.is_dir() {
            write_plugin_tree(zip, root, &path, options)?;
            continue;
        }
        if !ty.is_file() {
            continue;
        }
        let relative = crate::paths::forward_slash_path(
            path.strip_prefix(root).context("插件文件不在工程目录中")?,
        );
        safe_join(root, &relative)?;
        zip.start_file(relative, options)?;
        let mut input = fs::File::open(path)?;
        std::io::copy(&mut input, zip)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v3(extra: serde_json::Value) -> Result<Manifest> {
        let mut base = serde_json::json!({"manifestVersion":3,"id":"demo","name":"Demo","version":"1.0.0","main":"main.js"});
        if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
            for (k, v) in extra {
                base.insert(k.clone(), v.clone());
            }
        }
        let manifest: Manifest = serde_json::from_value(base)?;
        validate(&manifest).map(|_| manifest)
    }

    #[test]
    fn v3_manifests_validate_contributions() {
        let ok = v3(serde_json::json!({
            "permissions": ["ai-write", "settings-write"],
            "activationEvents": ["onStartup"],
            "contributes": {
                "commands": [{"id": "demo.run", "title": "Run"}],
                "keybindings": [{"command": "demo.run", "key": "Ctrl+Alt+R"}],
                "views": [{"id": "panel", "slot": "right-sidebar", "title": "Panel"}],
                "configuration": [{"key": "level", "type": "number", "default": 1}],
                "aiTools": [{"name": "count_words", "description": "Count", "parameters": {"type": "object"}}],
                "aiSkills": [{"file": "skills/guide.md"}]
            }
        }))
        .unwrap();
        assert!(ok.is_code());
        assert_eq!(
            ai_tool_name(&ok.id, "count_words"),
            "plugin__demo__count_words"
        );
        let menus = v3(serde_json::json!({
            "contributes": {
                "commands": [{"id": "demo.run", "title": "Run", "enablement": "editorOpen && demo.ready"}],
                "keybindings": [{"command": "demo.run", "key": "Ctrl+Alt+R", "when": "!editorFocus"}],
                "views": [{"id": "panel", "slot": "right-sidebar", "title": "Panel", "when": "workspaceOpen"}],
                "menus": {
                    "commandPalette": [{"command": "demo.run", "when": "false"}],
                    "editor/context": [{"command": "demo.run", "when": "resourceExtname == .md", "group": "a"}],
                    "explorer/context": [{"command": "demo.run", "when": "!menuDirectory"}],
                    "view/title": [{"command": "demo.run", "when": "view == panel"}]
                }
            }
        }))
        .unwrap();
        let c = menus.contributes.as_ref().unwrap();
        assert_eq!(c.menus.len(), 4);
        assert_eq!(c.menus["editor/context"][0].group, "a");
        assert_eq!(c.commands[0].enablement, "editorOpen && demo.ready");
        for bad in [
            serde_json::json!({"main": "main.ts"}),
            serde_json::json!({"main": "../escape.js"}),
            serde_json::json!({"engines": {"mochi": ">=99.0.0"}}),
            serde_json::json!({"dependencies": {"demo": "1"}}),
            serde_json::json!({"contributes": {"commands": [{"id": "other.run", "title": "x"}]}}),
            serde_json::json!({"contributes": {"commands": [{"id": "demo.run", "title": "x"}], "keybindings": [{"command": "demo.run", "key": "K"}]}}),
            serde_json::json!({"contributes": {"views": [{"id": "v", "slot": "editor-toolbar", "title": "x"}]}}),
            serde_json::json!({"contributes": {"aiTools": [{"name": "t", "description": "d", "parameters": {"type": "object"}}]}}),
            serde_json::json!({"permissions": ["ai-write"], "contributes": {"aiTools": [{"name": "Bad-Name", "description": "d"}]}}),
            serde_json::json!({"contributes": {"configuration": [{"key": "x", "type": "date"}]}}),
            // when / enablement 语法错误、未知菜单位置、菜单指向未声明的命令
            serde_json::json!({"contributes": {"commands": [{"id": "demo.run", "title": "x", "enablement": "a &&"}]}}),
            serde_json::json!({"contributes": {"commands": [{"id": "demo.run", "title": "x"}], "keybindings": [{"command": "demo.run", "key": "Ctrl+K", "when": "(a"}]}}),
            serde_json::json!({"contributes": {"views": [{"id": "v", "slot": "right-sidebar", "title": "x", "when": "a =~ b"}]}}),
            serde_json::json!({"contributes": {"commands": [{"id": "demo.run", "title": "x"}], "menus": {"editor/title": [{"command": "demo.run"}]}}}),
            serde_json::json!({"contributes": {"commands": [{"id": "demo.run", "title": "x"}], "menus": {"editor/context": [{"command": "demo.other"}]}}}),
            serde_json::json!({"contributes": {"commands": [{"id": "demo.run", "title": "x"}], "menus": {"view/title": [{"command": "demo.run", "when": "view == "}]}}}),
        ] {
            assert!(v3(bad.clone()).is_err(), "should reject {bad}");
        }
        let declarative: Manifest = serde_json::from_value(serde_json::json!({"manifestVersion":2,"id":"d","name":"D","version":"1","main":"main.js"})).unwrap();
        assert!(validate(&declarative).is_err());
    }

    #[test]
    fn versions_and_key_chords_parse() {
        assert!(version_satisfies("1.4.0", ">=1.4"));
        assert!(version_satisfies("1.4.2", "^1.2.0"));
        assert!(!version_satisfies("2.0.0", "^1.2.0"));
        assert!(version_satisfies("1.4.9", "~1.4.0"));
        assert!(!version_satisfies("1.5.0", "~1.4.0"));
        assert!(version_satisfies("1.0.0", "*"));
        assert!(version_satisfies("1.0.0", "1.0.0"));
        assert!(version_satisfies("1.4.0", ">=1.4 <2"));
        assert!(!version_satisfies("2.1.0", ">=1.4 <2"));
        assert_eq!(parse_key_chord("Ctrl+Alt+PageDown").unwrap().key, 0x22);
        assert_eq!(parse_key_chord("Ctrl+/").unwrap().key, 0xBF);
        let chord = parse_key_chord("Ctrl+Shift+F7").unwrap();
        assert_eq!(
            (chord.key, chord.ctrl, chord.shift, chord.alt),
            (0x76, true, true, false)
        );
        assert_eq!(parse_key_chord("alt+k").unwrap().key, b'K' as u16);
        assert!(parse_key_chord("Shift+K").is_err());
        assert!(parse_key_chord("Ctrl+K+J").is_err());
    }

    #[test]
    fn fingerprint_changes_with_content() {
        let dir = crate::test_support::TempWorkspace::new("mochi-plugin-fp-");
        fs::create_dir_all(dir.join("lib")).unwrap();
        fs::write(dir.join("main.js"), "a").unwrap();
        fs::write(dir.join("lib/x.js"), "b").unwrap();
        let first = content_fingerprint(&dir).unwrap();
        assert_eq!(first, content_fingerprint(&dir).unwrap());
        fs::write(dir.join("lib/x.js"), "c").unwrap();
        assert_ne!(first, content_fingerprint(&dir).unwrap());
    }

    #[test]
    fn imports_a_v2_zip_and_persists_enabled_state() {
        let workspace = crate::test_support::TempWorkspace::new("mochi-plugin-");
        let archive = workspace.join("sample.zip");
        let file = std::fs::File::create(&archive).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("manifest.json", options).unwrap();
        std::io::Write::write_all(&mut zip, br#"{"manifestVersion":2,"id":"sample","name":"Sample","version":"1.0.0","permissions":["plugin-storage"],"contributions":{"navigation":true}}"#).unwrap();
        zip.finish().unwrap();
        let service = PluginService::new(&workspace);
        let installed = service.install_zip(&archive).unwrap();
        assert_eq!(installed.manifest.id, "sample");
        assert!(installed.directory.join("manifest.json").is_file());
        service.set_enabled("sample", false).unwrap();
        assert!(!service.list().unwrap()[0].enabled);
        service.uninstall("sample").unwrap();
        assert!(service.list().unwrap().is_empty());
    }

    #[test]
    fn bundled_legacy_migrations_are_valid_native_plugin_packages() {
        let workspace = crate::test_support::TempWorkspace::new("mochi-plugin-migration-");
        let service = PluginService::new(&workspace);
        let bundles = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        // Test the checked-in examples without depending on ignored packaging output.
        let archive = workspace.join("quick-navigation-v2.zip");
        service
            .package_dir(bundles.join("quick-navigation"), &archive)
            .unwrap();
        service.install_zip(archive).unwrap();
        let installed = service.list().unwrap();
        assert_eq!(installed.len(), 1);
        assert!(installed.iter().all(|plugin| plugin.enabled));
        assert!(installed
            .iter()
            .any(|plugin| plugin.manifest.id == "quick-navigation"));
        assert!(service
            .registered_slots()
            .unwrap()
            .iter()
            .any(|slot| slot.contribution.slot == PluginSlot::RightSidebar));
    }

    #[test]
    fn packages_a_plugin_folder_that_can_be_imported_again() {
        let workspace = crate::test_support::TempWorkspace::new("mochi-plugin-package-");
        let source = workspace.join("source");
        fs::create_dir_all(source.join("assets")).unwrap();
        fs::write(
            source.join("manifest.json"),
            br#"{"manifestVersion":2,"id":"roundtrip","name":"Roundtrip","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(source.join("assets/readme.txt"), "native plugin").unwrap();
        let archive = workspace.join("roundtrip.zip");
        let service = PluginService::new(&workspace);
        service.package_dir(&source, &archive).unwrap();
        let installed = service.install_zip(&archive).unwrap();
        assert_eq!(installed.manifest.id, "roundtrip");
        assert_eq!(
            fs::read_to_string(installed.directory.join("assets/readme.txt")).unwrap(),
            "native plugin"
        );
    }

    #[test]
    fn exposes_only_enabled_declared_slots_and_keeps_legacy_navigation() {
        let workspace = crate::test_support::TempWorkspace::new("mochi-plugin-slots-");
        let archive = workspace.join("slots.zip");
        let file = fs::File::create(&archive).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("manifest.json", options).unwrap();
        std::io::Write::write_all(&mut zip, br#"{"manifestVersion":2,"id":"slots","name":"Slots","version":"1","contributions":{"navigation":true,"slots":[{"slot":"sidebar","title":"Sidebar"},{"slot":"right-sidebar","title":"Inspector","ui":"ui.json"},{"slot":"editor-toolbar","title":"Insert"}]}}"#).unwrap();
        zip.start_file("ui.json", options).unwrap();
        std::io::Write::write_all(&mut zip, br#"{"kind":"panel","title":"Inspector"}"#).unwrap();
        zip.finish().unwrap();
        let service = PluginService::new(&workspace);
        service.install_zip(&archive).unwrap();
        let slots = service.registered_slots().unwrap();
        assert_eq!(slots.len(), 4);
        assert!(slots
            .iter()
            .any(|slot| slot.contribution.slot == PluginSlot::Navigation));
        assert!(slots
            .iter()
            .any(|slot| slot.contribution.slot == PluginSlot::Sidebar));
        assert!(slots
            .iter()
            .any(|slot| slot.contribution.slot == PluginSlot::EditorToolbar));
        let right = slots
            .iter()
            .find(|slot| slot.contribution.slot == PluginSlot::RightSidebar)
            .unwrap();
        assert_eq!(
            service.load_slot_ui(right).unwrap().unwrap().title,
            "Inspector"
        );
        service.set_enabled("slots", false).unwrap();
        assert!(service.registered_slots().unwrap().is_empty());
    }

    #[test]
    fn rejects_path_traversal_in_plugin_version() {
        for bad in [
            "",
            ".",
            "..",
            "../../evil",
            "1.0.0/../../evil",
            "1.0.0\\evil",
            "1.0..2",
            "1.0:evil",
            "1.0\0evil",
            "1.0.0 beta",
            &"1".repeat(65),
        ] {
            assert!(
                validate_version(bad).is_err(),
                "should reject version: {bad:?}"
            );
            let m: Manifest = serde_json::from_value(serde_json::json!({
                "manifestVersion": 2,
                "id": "demo-plugin",
                "name": "Demo",
                "version": bad
            }))
            .unwrap();
            assert!(
                validate(&m).is_err(),
                "manifest validate should reject: {bad:?}"
            );
        }
        for good in ["1.0.0", "0.2.3-beta.1+build_42", "v2.1.0", "2026.11.30"] {
            assert!(
                validate_version(good).is_ok(),
                "should accept version: {good}"
            );
        }
    }

    #[test]
    fn glob_match_avoids_catastrophic_backtracking() {
        let start = std::time::Instant::now();
        let bad_seg = "*a*a*a*a*a*a*a*a*a*a*a*a*b";
        let text_seg = "a".repeat(64);
        assert!(!glob_match(bad_seg, &text_seg));

        let bad_dirs = "**/**/**/**/**/**/**/**/x";
        let text_dirs = vec!["dir"; 40].join("/");
        assert!(!glob_match(bad_dirs, &text_dirs));

        assert!(
            start.elapsed() < std::time::Duration::from_millis(50),
            "glob_match took too long: {:?}",
            start.elapsed()
        );
        // 正常通配语义不受影响
        assert!(glob_match("知识库/**/*.md", "知识库/a/b/note.md"));
        assert!(glob_match("知识库/**/*.md", "知识库/note.md"));
        assert!(!glob_match("知识库/**/*.md", "日记/note.md"));
    }
}

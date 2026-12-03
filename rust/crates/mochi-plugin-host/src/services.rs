//! 宿主为插件提供的服务边界。
//!
//! 插件宿主不直接接触窗口或编辑器：工作区与应用能力全部经由Inkcove原生工具注册表，
//! 这样插件与 AI 共用同一套路径权限、审批提案和备份机制。界面请求通过
//! [`crate::UiRequest`] 交给应用在界面线程上执行。
use mochi_core::ai::agent_runner::ModelClient;
use mochi_core::ai::{
    models::{AiToolCall, AiToolFunction},
    permission::AiToolAction,
    tools::{ToolArgs, ToolRegistry},
};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub trait HostServices: Send + Sync {
    fn workspace_root(&self) -> &Path;
    /// 插件可见的原生工具名（已排除 [`crate::catalog::DENIED_TOOLS`] 之外的筛选由宿主完成）。
    fn tool_names(&self) -> Vec<String>;
    /// 工具在执行前要求的权限动作；未知工具返回 `None`。
    fn tool_required_actions(&self, name: &str, args: &Value) -> Option<Vec<AiToolAction>>;
    /// 执行原生工具。`Ok` 为工具返回的 `data`，`Err` 为工具错误。
    fn call_tool(&self, name: &str, args: &Value) -> Result<Value, String>;
    /// 用户当前配置的 AI 模型（`inkcove.ai.run` 使用）。没有配置或宿主不支持时为 `None`。
    fn model_client(&self) -> Option<Box<dyn ModelClient>> {
        None
    }
}

/// 创建模型客户端的工厂（每次 `ai.run` 调用一次）。
pub type ModelFactory = Arc<dyn Fn() -> Option<Box<dyn ModelClient>> + Send + Sync>;

/// 以Inkcove原生 [`ToolRegistry`] 实现的服务。应用与命令行测试工具共用。
pub struct RegistryServices {
    root: PathBuf,
    registry: ToolRegistry,
    model: Option<ModelFactory>,
}

impl RegistryServices {
    pub fn new(root: impl AsRef<Path>, registry: ToolRegistry) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            registry,
            model: None,
        }
    }

    /// 提供 `inkcove.ai.run` 使用的模型客户端。
    pub fn with_model(mut self, factory: ModelFactory) -> Self {
        self.model = Some(factory);
        self
    }

    /// 不依赖界面的服务：文件、文档、日程、多维表格、Git、设置等工具可用，
    /// 控制台类工具（需要窗口）返回“当前宿主不支持”。供 `inkcove-plugin run` 与测试使用。
    pub fn headless(root: impl AsRef<Path>, settings_file: Option<PathBuf>) -> Self {
        use mochi_core::ai::tools::registry::{self, ToolServices};
        let root = root.as_ref().to_path_buf();
        let index = Arc::new(mochi_core::metadata_index::MetadataIndexService::new(&root));
        let _ = index.open();
        let settings = Arc::new(mochi_core::settings::SettingsService::new(Some(
            settings_file.unwrap_or_else(|| root.join(".mochi").join("plugin-dev-settings.json")),
        )));
        let services = ToolServices {
            host: Arc::new(mochi_core::ai::tools::host::HeadlessHost::new(&root)),
            permissions: Arc::new(mochi_core::ai::permission::AiPermissionService::new(&root)),
            git: Arc::new(mochi_core::git::GitService::new(&root)),
            agenda: Arc::new(mochi_core::agenda::AgendaStore::new(&root)),
            settings: Arc::new(mochi_core::app_settings::AppSettings::new(settings)),
            search: Arc::new(mochi_core::search::SearchService::new(&root, index)),
            memory: None,
        };
        Self::new(&root, registry::build(&services))
    }
}

impl HostServices for RegistryServices {
    fn workspace_root(&self) -> &Path {
        &self.root
    }
    fn tool_names(&self) -> Vec<String> {
        mochi_core::ai::tools::definitions::names()
            .into_iter()
            .chain(
                mochi_core::ai::tools::console_tools::SPECS
                    .iter()
                    .map(|spec| spec.0),
            )
            .filter(|name| self.registry.handles(name))
            .map(str::to_owned)
            .collect()
    }
    fn tool_required_actions(&self, name: &str, args: &Value) -> Option<Vec<AiToolAction>> {
        self.registry
            .required_actions(name, &ToolArgs::from_value(args.clone()))
            .map(|actions| actions.into_iter().map(|(action, _)| action).collect())
    }
    fn call_tool(&self, name: &str, args: &Value) -> Result<Value, String> {
        let output = self.registry.execute(&AiToolCall {
            id: "plugin".into(),
            function: AiToolFunction {
                name: name.into(),
                arguments: args.to_string(),
            },
            ..Default::default()
        });
        let mut result: Value = serde_json::from_str(&output).map_err(|e| e.to_string())?;
        if result["ok"] == true {
            Ok(result["data"].take())
        } else {
            Err(result["error"]
                .as_str()
                .unwrap_or(crate::tr("工具执行失败", "Tool execution failed"))
                .to_owned())
        }
    }
    fn model_client(&self) -> Option<Box<dyn ModelClient>> {
        self.model.as_ref().and_then(|f| f())
    }
}

/// 插件声明的权限是否覆盖某个工具动作。
pub fn permission_for_action(action: AiToolAction) -> mochi_core::plugins::Permission {
    use mochi_core::plugins::Permission;
    match action {
        AiToolAction::ReadFile => Permission::WorkspaceRead,
        AiToolAction::WriteFile | AiToolAction::DeleteFile => Permission::WorkspaceWrite,
        AiToolAction::ExecuteCommand => Permission::ShellLaunch,
        AiToolAction::NetworkAccess => Permission::Network,
        AiToolAction::ModifySettings => Permission::SettingsWrite,
    }
}

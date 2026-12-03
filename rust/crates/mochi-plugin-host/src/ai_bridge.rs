//! 把插件贡献的 AI 工具与 Skill 接入Inkcove AI 的工具注册表。
use crate::PluginHost;
use mochi_core::ai::{
    agent_config::SkillDefinition,
    permission::AiToolAction,
    tools::{ToolArgs, ToolExecutor, ToolOutcome, ToolRegistry},
};

/// 执行 `plugin__<id>__<name>` 工具的执行器。权限动作由清单中的 `effect` 声明：
/// `read` 需要读取权限，`write` 需要写入权限；用户在 AI 设置里关闭的动作同样会拦住插件工具。
pub struct PluginToolExecutor {
    host: PluginHost,
}

impl PluginToolExecutor {
    pub fn new(host: PluginHost) -> Self {
        Self { host }
    }
}

impl ToolExecutor for PluginToolExecutor {
    fn handles(&self, name: &str) -> bool {
        name.starts_with("plugin__") && self.host.ai_tool_effect(name).is_some()
    }

    fn required_actions(&self, name: &str, _: &ToolArgs) -> Vec<(AiToolAction, Option<String>)> {
        match self.host.ai_tool_effect(name).as_deref() {
            Some("read") => vec![(AiToolAction::ReadFile, None)],
            _ => vec![(AiToolAction::WriteFile, None)],
        }
    }

    fn call(&self, name: &str, args: &ToolArgs) -> ToolOutcome {
        self.host.call_ai_tool(name, args.value().clone())
    }
}

impl PluginHost {
    /// 把插件 AI 工具与 Skill 挂到一次 AI 运行的注册表上，返回需要对模型公开的工具定义。
    /// 必须在 `restrict_to` / `enable_progressive` 之前调用。
    pub fn install_into(
        &self,
        registry: &mut ToolRegistry,
    ) -> Vec<mochi_core::ai::models::AiToolDefinition> {
        let definitions = self.ai_tool_definitions();
        if !definitions.is_empty() {
            registry.register(std::sync::Arc::new(PluginToolExecutor::new(self.clone())));
        }
        let skills = self
            .ai_skills()
            .into_iter()
            .map(|skill| SkillDefinition {
                id: skill.id.clone(),
                name: skill.name,
                description: Some(skill.description),
                aliases: vec![skill.id],
                tools: skill.tools,
                mcps: Vec::new(),
                body: skill.body,
                source_path: format!("plugin:{}", skill.plugin),
            })
            .collect();
        registry.add_skills(skills);
        definitions
    }
}

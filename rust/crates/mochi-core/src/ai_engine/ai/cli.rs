//! 由外部 CLI 管理账号与 Agent 运行时的公共配置与分发逻辑。
use super::{
    agent_runner::{AgentEvent, AgentRequest, AgentResult, ToolRunner},
    claude::{self, ClaudeOptions},
    codex::{self, CodexModel, CodexOptions, CodexStatus},
    grok::{self, GrokOptions},
    models::{AiError, AiProvider},
};
use crate::settings::SettingsService;
use std::{
    path::Path,
    sync::{atomic::AtomicBool, Arc},
};

#[derive(Debug, Clone)]
pub enum CliOptions {
    Codex(CodexOptions),
    Claude(ClaudeOptions),
    Grok(GrokOptions),
}

impl CliOptions {
    pub fn model(&self) -> &str {
        match self {
            Self::Codex(options) => &options.model,
            Self::Claude(options) => &options.model,
            Self::Grok(options) => &options.model,
        }
    }

    pub fn set_model(&mut self, model: String) {
        match self {
            Self::Codex(options) => options.model = model,
            Self::Claude(options) => options.model = model,
            Self::Grok(options) => options.model = model,
        }
    }

    pub fn matches_provider(&self, provider: &AiProvider) -> bool {
        match self {
            Self::Codex(_) => provider.is_codex_subscription(),
            Self::Claude(_) => provider.is_claude_code(),
            Self::Grok(_) => provider.is_grok_cli(),
        }
    }
}

pub fn model_setting(provider: &AiProvider) -> &'static str {
    if provider.is_claude_code() {
        "ai.claude.model"
    } else if provider.is_grok_cli() {
        "ai.grok.model"
    } else {
        super::codex_settings::MODEL
    }
}

pub fn effort_setting(provider: &AiProvider) -> &'static str {
    if provider.is_claude_code() {
        "ai.claude.reasoningEffort"
    } else if provider.is_grok_cli() {
        "ai.grok.reasoningEffort"
    } else {
        super::codex_settings::EFFORT
    }
}

pub fn service_tier_setting(provider: &AiProvider) -> &'static str {
    if provider.is_claude_code() {
        "ai.claude.serviceTier"
    } else if provider.is_grok_cli() {
        "ai.grok.serviceTier"
    } else {
        super::codex_settings::SERVICE_TIER
    }
}

pub fn login_hint(provider: &AiProvider) -> &'static str {
    if provider.is_claude_code() {
        "请先运行 claude auth login 并登录 Claude 账户"
    } else if provider.is_grok_cli() {
        "请先运行 grok login 并登录 Grok 账户"
    } else {
        "请先运行 codex login 并使用 ChatGPT 账户登录"
    }
}

pub fn options(
    settings: &SettingsService,
    provider: &AiProvider,
    cwd: &Path,
) -> Option<CliOptions> {
    let mut result = default_options(provider, cwd)?;
    let nonempty = |key| {
        settings
            .get(key)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    if let Some(model) = nonempty(model_setting(provider)) {
        result.set_model(model);
    }
    let effort = nonempty(effort_setting(provider));
    let tier = nonempty(service_tier_setting(provider));
    match &mut result {
        CliOptions::Codex(options) => {
            options.reasoning_effort = effort;
            options.service_tier = tier;
            options.automatic_execution =
                settings.get("app.ai.editApplyMode").as_deref() == Some("auto");
        }
        CliOptions::Claude(options) => {
            options.reasoning_effort = effort;
            options.service_tier = tier;
            options.automatic_execution =
                settings.get("app.ai.editApplyMode").as_deref() == Some("auto");
        }
        CliOptions::Grok(options) => {
            options.reasoning_effort = effort;
            options.service_tier = tier;
        }
    }
    Some(result)
}

pub fn default_options(provider: &AiProvider, cwd: &Path) -> Option<CliOptions> {
    if provider.is_codex_subscription() {
        Some(CliOptions::Codex(CodexOptions {
            executable: provider.base_url.clone(),
            model: provider.model.clone(),
            reasoning_effort: None,
            service_tier: None,
            automatic_execution: false,
            cwd: cwd.to_path_buf(),
        }))
    } else if provider.is_claude_code() {
        Some(CliOptions::Claude(ClaudeOptions {
            executable: provider.base_url.clone(),
            model: provider.model.clone(),
            reasoning_effort: None,
            service_tier: None,
            automatic_execution: false,
            cwd: cwd.to_path_buf(),
        }))
    } else if provider.is_grok_cli() {
        Some(CliOptions::Grok(GrokOptions {
            executable: provider.base_url.clone(),
            model: provider.model.clone(),
            reasoning_effort: None,
            service_tier: None,
            cwd: cwd.to_path_buf(),
        }))
    } else {
        None
    }
}

/// Normalize each CLI's supported catalog into the existing menu model.
pub fn probe(provider: &AiProvider, cancellation: Arc<AtomicBool>) -> Result<CodexStatus, AiError> {
    if provider.is_codex_subscription() {
        codex::probe(&provider.base_url, cancellation)
    } else if provider.is_claude_code() {
        let status = claude::probe(&provider.base_url, cancellation)?;
        Ok(CodexStatus {
            logged_in: status.logged_in,
            plan_type: status.plan_type,
            models: status
                .models
                .into_iter()
                .map(|model| CodexModel {
                    id: model.id,
                    display_name: model.display_name,
                    default_reasoning_effort: model.default_reasoning_effort,
                    supported_reasoning_efforts: model.supported_reasoning_efforts,
                    supported_service_tiers: model.supported_service_tiers,
                    is_default: model.is_default,
                })
                .collect(),
        })
    } else if provider.is_grok_cli() {
        let status = grok::probe(&provider.base_url, cancellation)?;
        Ok(CodexStatus {
            logged_in: status.logged_in,
            plan_type: status.plan_type,
            models: status
                .models
                .into_iter()
                .map(|model| CodexModel {
                    id: model.id,
                    display_name: model.display_name,
                    default_reasoning_effort: model.default_reasoning_effort,
                    supported_reasoning_efforts: model.supported_reasoning_efforts,
                    supported_service_tiers: model.supported_service_tiers,
                    is_default: model.is_default,
                })
                .collect(),
        })
    } else {
        Err(AiError::new("当前服务方不是 CLI 后端", "UNSUPPORTED_API"))
    }
}

pub fn run(
    options: &CliOptions,
    request: AgentRequest,
    tools: &dyn ToolRunner,
    cancellation: Arc<AtomicBool>,
    emit: &mut dyn FnMut(AgentEvent<'_>),
) -> Result<AgentResult, AiError> {
    match options {
        CliOptions::Codex(options) => codex::run(options, request, tools, cancellation, emit),
        CliOptions::Claude(options) => claude::run(options, request, tools, cancellation, emit),
        CliOptions::Grok(options) => grok::run(options, request, tools, cancellation, emit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_and_claude_capture_the_explicit_automatic_execution_setting() {
        let _path_directory = crate::test_support::TempWorkspace::new("mochi-test-file-");
        let path = _path_directory.join("fixture.json");
        let settings = SettingsService::new(Some(path.clone()));
        for protocol in [
            super::super::models::CODEX_SUBSCRIPTION_PROTOCOL,
            super::super::models::CLAUDE_CODE_PROTOCOL,
        ] {
            let provider = AiProvider {
                protocol: protocol.into(),
                ..Default::default()
            };
            let is_automatic = |options: CliOptions| match options {
                CliOptions::Codex(options) => options.automatic_execution,
                CliOptions::Claude(options) => options.automatic_execution,
                CliOptions::Grok(_) => panic!("wrong CLI options"),
            };
            assert!(!is_automatic(
                default_options(&provider, Path::new("workspace")).unwrap()
            ));
            settings.set("app.ai.editApplyMode", "approve");
            assert!(!is_automatic(
                options(&settings, &provider, Path::new("workspace")).unwrap()
            ));
            settings.set("app.ai.editApplyMode", "auto");
            let captured = options(&settings, &provider, Path::new("workspace")).unwrap();
            settings.set("app.ai.editApplyMode", "approve");
            assert!(is_automatic(captured));
            assert!(!is_automatic(
                options(&settings, &provider, Path::new("workspace")).unwrap()
            ));
        }
        drop(settings);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn cli_settings_and_option_variants_are_isolated() {
        let protocols = [
            super::super::models::CODEX_SUBSCRIPTION_PROTOCOL,
            super::super::models::CLAUDE_CODE_PROTOCOL,
            super::super::models::GROK_CLI_PROTOCOL,
        ];
        let mut keys = std::collections::HashSet::new();
        for protocol in protocols {
            let provider = AiProvider {
                protocol: protocol.into(),
                model: "configured-model".into(),
                ..Default::default()
            };
            assert!(keys.insert(model_setting(&provider)));
            assert!(keys.insert(effort_setting(&provider)));
            assert!(keys.insert(service_tier_setting(&provider)));
            let mut options = default_options(&provider, Path::new("workspace")).unwrap();
            assert!(options.matches_provider(&provider));
            assert_eq!(options.model(), "configured-model");
            options.set_model("chat-selection".into());
            assert_eq!(options.model(), "chat-selection");
            assert!(!options.matches_provider(&AiProvider::default()));
        }
        assert!(default_options(&AiProvider::default(), Path::new("workspace")).is_none());
    }
}

//! 用户选定的 Claude Code CLI 默认配置，在每次请求启动时捕获一次。
use super::{claude::ClaudeOptions, cli_settings, models::AiProvider};
use crate::settings::SettingsService;
use std::path::Path;

pub const MODEL: &str = "ai.claude.model";
pub const EFFORT: &str = "ai.claude.reasoningEffort";
pub const SERVICE_TIER: &str = "ai.claude.serviceTier";

pub fn options(settings: &SettingsService, provider: &AiProvider, cwd: &Path) -> ClaudeOptions {
    let shared = cli_settings::capture(settings, provider, MODEL, EFFORT, SERVICE_TIER);
    ClaudeOptions {
        executable: provider.base_url.trim().to_owned(),
        model: shared.model,
        reasoning_effort: shared.reasoning_effort,
        service_tier: shared.service_tier,
        automatic_execution: cli_settings::automatic_execution(settings),
        cwd: cwd.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_execution_follows_the_edit_apply_setting() {
        let _path_directory = crate::test_support::TempWorkspace::new("mochi-test-file-");
        let path = _path_directory.join("fixture.json");
        let settings = SettingsService::new(Some(path.clone()));
        let provider = AiProvider {
            model: "provider-model".into(),
            ..Default::default()
        };

        assert!(!options(&settings, &provider, Path::new("workspace")).automatic_execution);
        settings.set("app.ai.editApplyMode", "auto");
        assert!(options(&settings, &provider, Path::new("workspace")).automatic_execution);
        settings.set("app.ai.editApplyMode", "approve");
        assert!(!options(&settings, &provider, Path::new("workspace")).automatic_execution);

        drop(settings);
        std::fs::remove_file(path).unwrap();
    }
}

//! 用户选定的 Codex 默认配置，在请求启动时捕获一次。
use super::{cli_settings, codex::CodexOptions, models::AiProvider};
use crate::settings::SettingsService;
use std::path::Path;

pub const MODEL: &str = "ai.codex.model";
pub const EFFORT: &str = "ai.codex.reasoningEffort";
pub const SERVICE_TIER: &str = "ai.codex.serviceTier";

pub fn options(settings: &SettingsService, provider: &AiProvider, cwd: &Path) -> CodexOptions {
    let shared = cli_settings::capture(settings, provider, MODEL, EFFORT, SERVICE_TIER);
    CodexOptions {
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
    fn captures_overrides_and_distinguishes_standard_from_inherited_speed() {
        let _path_directory = crate::test_support::TempWorkspace::new("mochi-test-file-");
        let path = _path_directory.join("fixture.json");
        let settings = SettingsService::new(Some(path.clone()));
        let provider = AiProvider {
            model: "provider-model".into(),
            ..Default::default()
        };
        let original = options(&settings, &provider, Path::new("workspace"));
        assert_eq!(original.model, "provider-model");
        assert_eq!(original.service_tier, None);
        assert!(!original.automatic_execution);
        settings.set("app.ai.editApplyMode", "auto");
        settings.set(MODEL, "selected-model");
        settings.set(EFFORT, "high");
        settings.set(SERVICE_TIER, "default");
        let captured = options(&settings, &provider, Path::new("workspace"));
        settings.set(SERVICE_TIER, "fast");
        assert_eq!(captured.model, "selected-model");
        assert!(captured.automatic_execution);
        settings.set("app.ai.editApplyMode", "approve");
        assert!(!options(&settings, &provider, Path::new("workspace")).automatic_execution);
        assert!(captured.automatic_execution);
        assert_eq!(captured.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(captured.service_tier.as_deref(), Some("default"));
        assert_eq!(original.service_tier, None);
        drop(settings);
        std::fs::remove_file(path).unwrap();
    }
}

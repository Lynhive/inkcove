//! 用户选定的 Grok CLI 默认配置，在请求启动时捕获一次。
use super::{cli_settings, grok::GrokOptions, models::AiProvider};
use crate::settings::SettingsService;
use std::path::Path;

pub const MODEL: &str = "ai.grok.model";
pub const EFFORT: &str = "ai.grok.reasoningEffort";
pub const SERVICE_TIER: &str = "ai.grok.serviceTier";

pub fn options(settings: &SettingsService, provider: &AiProvider, cwd: &Path) -> GrokOptions {
    let shared = cli_settings::capture(settings, provider, MODEL, EFFORT, SERVICE_TIER);
    GrokOptions {
        executable: provider.base_url.trim().to_owned(),
        model: shared.model,
        reasoning_effort: shared.reasoning_effort,
        service_tier: shared.service_tier,
        cwd: cwd.to_path_buf(),
    }
}

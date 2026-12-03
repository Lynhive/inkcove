//! Shared settings snapshot for the native CLI providers.

use super::models::AiProvider;
use crate::settings::SettingsService;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CliSettings {
    pub model: String,
    pub reasoning_effort: Option<String>,
    pub service_tier: Option<String>,
}

pub(crate) fn capture(
    settings: &SettingsService,
    provider: &AiProvider,
    model_key: &str,
    effort_key: &str,
    service_tier_key: &str,
) -> CliSettings {
    CliSettings {
        model: nonempty(settings, model_key).unwrap_or_else(|| provider.model.clone()),
        reasoning_effort: nonempty(settings, effort_key),
        service_tier: nonempty(settings, service_tier_key),
    }
}

pub(crate) fn automatic_execution(settings: &SettingsService) -> bool {
    settings.get("app.ai.editApplyMode").as_deref() == Some("auto")
}

fn nonempty(settings: &SettingsService, key: &str) -> Option<String> {
    settings
        .get(key)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

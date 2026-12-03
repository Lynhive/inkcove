use super::*;
use crate::ui::navigation_preferences::{Entry, Preferences};
use mochi_core::ai::models::AiProvider;
use mochi_core::peers::{PeerAgent, PeerAiMode};

#[test]
fn peers_order_is_preserved_without_exposing_an_unavailable_entry() {
    let fresh = Preferences::parse("", "");
    assert!(!fresh.items.contains(&NavItem::Peers));
    let p_idx = fresh
        .entries
        .iter()
        .position(|entry| *entry == Entry::Fixed(NavItem::Peers))
        .unwrap();
    let s_idx = fresh
        .entries
        .iter()
        .position(|entry| *entry == Entry::Fixed(NavItem::Schedule))
        .unwrap();
    assert_eq!(p_idx + 1, s_idx);

    let legacy = Preferences::parse("home,inbox,favorites,schedule,mochi-ai,notes", "");
    assert!(!legacy.items.contains(&NavItem::Peers));
    let ep = legacy
        .entries
        .iter()
        .position(|e| *e == Entry::Fixed(NavItem::Peers))
        .unwrap();
    let es = legacy
        .entries
        .iter()
        .position(|e| *e == Entry::Fixed(NavItem::Schedule))
        .unwrap();
    assert_eq!(ep + 1, es);
}

#[test]
fn agent_provider_inherits_global_and_supports_per_agent_override() {
    let tmp_dir = tempfile::tempdir().unwrap();
    let tmp = tmp_dir.path().join("fixture.json");
    let settings = SettingsService::new(Some(tmp.clone()));
    providers::save(
        &settings,
        AiProvider {
            id: "global-ds".into(),
            name: "DeepSeek Global".into(),
            base_url: "https://api.deepseek.com/v1".into(),
            api_key: "sk-global-123".into(),
            model: "deepseek-chat".into(),
            stream: true,
            protocol: "openai-completions".into(),
        },
    )
    .unwrap();

    let mut agent = PeerAgent {
        id: "custom-bp-1".into(),
        name: "定制角色".into(),
        ..Default::default()
    };
    let inherited = peers::resolve_agent_provider(&settings, &agent).unwrap();
    assert_eq!(inherited.model, "deepseek-chat");
    assert_eq!(inherited.api_key, "sk-global-123");

    let _ = settings.set_secret(&peers::custom_agent_secret_key(&agent.id), "sk-private-999");
    agent.ai_mode = PeerAiMode::CustomProvider {
        name: "专属推理源".into(),
        protocol: "anthropic-messages".into(),
        base_url: "https://api.anthropic.com".into(),
        model: "claude-sonnet-4-5".into(),
    };
    let custom = peers::resolve_agent_provider(&settings, &agent).unwrap();
    assert_eq!(custom.protocol, "anthropic-messages");
    assert_eq!(custom.model, "claude-sonnet-4-5");
    assert_eq!(custom.api_key, "sk-private-999");
}

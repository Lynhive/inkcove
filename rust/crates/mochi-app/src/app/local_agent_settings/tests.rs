use super::*;
use mochi_core::ai::{models::AiProvider, providers as saved_providers};
use mochi_core::settings::SettingsService;
use std::sync::Arc;

fn settings_fixture() -> (tempfile::TempDir, std::path::PathBuf, Arc<SettingsService>) {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let parent_dir = tempfile::tempdir().unwrap();
    let parent = parent_dir.path().to_path_buf();
    let settings = Arc::new(SettingsService::new(Some(parent.join("settings.json"))));
    (parent_dir, parent, settings)
}

fn api_provider() -> AiProvider {
    AiProvider {
        id: "local-agent-settings-api".into(),
        name: "Fixture API".into(),
        base_url: "https://api.example.test/v1".into(),
        api_key: "fixture-key".into(),
        model: "fixture-model".into(),
        stream: true,
        protocol: providers::OPENAI_PROTOCOL.into(),
    }
}

#[test]
fn fixed_candidates_are_read_without_saving_or_switching() {
    let (_temp_dir, _parent, settings) = settings_fixture();
    let mut app = App::with_settings(settings.clone()).unwrap();
    let expected = [
        providers::CODEX_PROTOCOL,
        providers::CLAUDE_CODE_PROTOCOL,
        providers::GROK_CLI_PROTOCOL,
    ];
    assert_eq!(app.prefs.providers.local_agents.len(), expected.len());
    assert_eq!(
        app.prefs
            .providers
            .local_agents
            .iter()
            .map(|agent| agent.protocol.as_str())
            .collect::<Vec<_>>(),
        expected
    );

    for protocol in expected {
        let candidate = app.local_agent_provider(protocol).unwrap();
        assert_eq!(candidate.protocol, protocol);
        assert_eq!(candidate.id, format!("local-agent-{protocol}"));
    }
    assert!(saved_providers::list(&settings).is_empty());
    assert!(saved_providers::selected(&settings).is_none());

    // Exercise the result handoff without starting a detector or a CLI process.
    let (sender, receiver) = std::sync::mpsc::channel();
    let generation = 8;
    app.prefs.local_agents.generation = generation;
    app.prefs.local_agents.receiver = Some(receiver);
    sender
        .send((
            generation,
            expected
                .iter()
                .map(|protocol| ((*protocol).to_owned(), String::new(), true))
                .collect(),
        ))
        .unwrap();
    app.take_local_agent_installations();

    assert!(app
        .prefs
        .providers
        .local_agents
        .iter()
        .all(|agent| agent.installed == Some(true)));
    assert!(saved_providers::list(&settings).is_empty());
    assert!(saved_providers::selected(&settings).is_none());

    drop(app);
    drop(settings);
}

#[test]
fn selecting_an_installed_card_saves_once_and_preserves_api_provider() {
    let (_temp_dir, _parent, settings) = settings_fixture();
    let api = api_provider();
    saved_providers::save(&settings, api.clone()).unwrap();
    saved_providers::select(&settings, &api.id).unwrap();

    let mut app = App::with_settings(settings.clone()).unwrap();
    let index = app
        .prefs
        .providers
        .local_agents
        .iter()
        .position(|agent| agent.protocol == providers::CLAUDE_CODE_PROTOCOL)
        .unwrap();
    app.prefs.providers.local_agents[index].installed = Some(true);

    app.select_local_agent(index).unwrap();
    app.select_local_agent(index).unwrap();

    let all = saved_providers::list(&settings);
    assert_eq!(
        all.len(),
        2,
        "reselecting must not duplicate the CLI provider"
    );
    let retained_api = all.iter().find(|provider| provider.id == api.id).unwrap();
    assert_eq!(retained_api, &api);
    let cli = all
        .iter()
        .find(|provider| provider.protocol == providers::CLAUDE_CODE_PROTOCOL)
        .unwrap();
    assert_eq!(
        cli.id,
        format!("local-agent-{}", providers::CLAUDE_CODE_PROTOCOL)
    );
    assert_eq!(
        saved_providers::selected(&settings)
            .as_ref()
            .map(|provider| provider.id.as_str()),
        Some(cli.id.as_str())
    );
    assert_eq!(app.prefs.providers.all.len(), 2);

    drop(app);
    drop(settings);
}

#[test]
fn successful_unsaved_cli_test_updates_only_its_local_card() {
    let (_temp_dir, _parent, settings) = settings_fixture();
    let api = api_provider();
    saved_providers::save(&settings, api.clone()).unwrap();
    saved_providers::select(&settings, &api.id).unwrap();
    let before = saved_providers::list(&settings);

    let mut app = App::with_settings(settings.clone()).unwrap();
    let protocol = providers::CLAUDE_CODE_PROTOCOL;
    let cli = app.local_agent_provider(protocol).unwrap();
    let index = app
        .prefs
        .providers
        .local_agents
        .iter()
        .position(|agent| agent.protocol == protocol)
        .unwrap();
    app.prefs.providers.local_agents[index].testing = true;
    app.prefs.providers.local_agents[index].status = "正在测试本地连接…".into();
    app.prefs.local_agents.tested_provider = Some(cli.clone());
    app.prefs.providers.test_provider_id = Some(cli.id);

    let generation = 17;
    let (sender, receiver) = std::sync::mpsc::channel();
    app.prefs.provider_generation = generation;
    app.prefs.provider_rx = Some(receiver);
    sender
        .send((
            generation,
            super::super::provider_settings::ProviderTestResult::Response(true, None),
        ))
        .unwrap();
    app.take_provider_test();

    assert_eq!(
        app.prefs.providers.status,
        "本地连接正常 · 已检测到登录配置"
    );
    assert_eq!(
        app.prefs.providers.local_agents[index].status,
        "本地连接正常 · 已检测到登录配置"
    );
    assert!(!app.prefs.providers.local_agents[index].testing);
    assert_eq!(saved_providers::list(&settings), before);
    assert_eq!(
        saved_providers::selected(&settings)
            .as_ref()
            .map(|provider| provider.id.as_str()),
        Some(api.id.as_str())
    );

    drop(app);
    drop(settings);
}

#[test]
fn stale_local_agent_test_result_is_rejected_after_provider_model_changes() {
    let (_temp_dir, _parent, settings) = settings_fixture();
    let protocol = providers::CLAUDE_CODE_PROTOCOL;
    let provider = AiProvider {
        id: "local-agent-test-stale-model".into(),
        name: "Claude fixture".into(),
        model: "claude-before-test".into(),
        stream: true,
        protocol: protocol.into(),
        ..Default::default()
    };
    saved_providers::save(&settings, provider.clone()).unwrap();
    saved_providers::select(&settings, &provider.id).unwrap();

    let mut app = App::with_settings(settings.clone()).unwrap();
    let tested = app.available_local_agent_provider(protocol).unwrap();
    let index = app
        .prefs
        .providers
        .local_agents
        .iter()
        .position(|agent| agent.protocol == protocol)
        .unwrap();
    app.prefs.providers.local_agents[index].testing = true;
    app.prefs.providers.local_agents[index].status = "正在测试本地连接…".into();
    app.prefs.local_agents.tested_provider = Some(tested.clone());
    app.prefs.providers.test_provider_id = Some(tested.id.clone());

    let mut updated = tested.clone();
    updated.model = "claude-after-test-started".into();
    saved_providers::save(&settings, updated.clone()).unwrap();

    let generation = 31;
    let (sender, receiver) = std::sync::mpsc::channel();
    app.prefs.provider_generation = generation;
    app.prefs.provider_rx = Some(receiver);
    sender
        .send((
            generation,
            super::super::provider_settings::ProviderTestResult::Response(
                false,
                Some("旧配置的连接失败".into()),
            ),
        ))
        .unwrap();
    app.take_provider_test();

    let status = "本机 Agent 配置已变化，请重新测试连接";
    assert_eq!(app.prefs.providers.status, status);
    assert_eq!(app.prefs.providers.local_agents[index].status, status);
    assert!(!app.prefs.providers.local_agents[index].testing);
    assert!(app.prefs.providers.test_provider_id.is_none());
    assert_eq!(
        saved_providers::selected(&settings).unwrap().model,
        updated.model
    );

    drop(app);
    drop(settings);
}

#[test]
fn stale_detection_generation_and_executable_do_not_overwrite_card_state() {
    let (_temp_dir, _parent, settings) = settings_fixture();
    let protocol = providers::CLAUDE_CODE_PROTOCOL;
    let old_executable = r"C:\fixture\old-claude.exe";
    let provider = AiProvider {
        id: "configured-claude-fixture".into(),
        name: "Claude fixture".into(),
        base_url: old_executable.into(),
        model: "claude-fixture".into(),
        stream: true,
        protocol: protocol.into(),
        ..Default::default()
    };
    saved_providers::save(&settings, provider.clone()).unwrap();

    let mut app = App::with_settings(settings.clone()).unwrap();
    let index = app
        .prefs
        .providers
        .local_agents
        .iter()
        .position(|agent| agent.protocol == protocol)
        .unwrap();
    app.prefs.providers.local_agents[index].installed = Some(false);
    app.prefs.providers.local_agents[index].status = "保留当前状态".into();
    let generation = 23;
    app.prefs.local_agents.generation = generation;

    let (sender, receiver) = std::sync::mpsc::channel();
    app.prefs.local_agents.receiver = Some(receiver);
    sender
        .send((
            generation - 1,
            vec![(protocol.into(), old_executable.into(), true)],
        ))
        .unwrap();
    app.take_local_agent_installations();
    assert_eq!(
        app.prefs.providers.local_agents[index].installed,
        Some(false)
    );
    assert_eq!(
        app.prefs.providers.local_agents[index].status,
        "保留当前状态"
    );

    let mut updated = provider;
    updated.base_url = r"C:\fixture\new-claude.exe".into();
    saved_providers::save(&settings, updated.clone()).unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    app.prefs.local_agents.receiver = Some(receiver);
    sender
        .send((
            generation,
            vec![(protocol.into(), old_executable.into(), true)],
        ))
        .unwrap();
    app.take_local_agent_installations();

    assert_eq!(
        app.prefs.providers.local_agents[index].installed,
        Some(false)
    );
    assert_eq!(
        app.prefs.providers.local_agents[index].status,
        "保留当前状态"
    );
    assert_eq!(
        saved_providers::selected(&settings).unwrap().base_url,
        updated.base_url
    );
    assert!(app.prefs.local_agents.inputs.is_none());

    drop(app);
    drop(settings);
}

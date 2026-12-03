use super::*;
use std::sync::Mutex;

#[test]
fn probe_recognizes_supported_cli_account_and_api_auth_modes() {
    for status in [
        json!({"loggedIn":true,"authMethod":"api_key","apiProvider":"firstParty"}),
        json!({"loggedIn":true,"authMethod":"oauth_token","apiProvider":"bedrock"}),
        json!({"loggedIn":false,"authMethod":"oauth_token","apiProvider":"firstParty"}),
    ] {
        assert!(!parse_subscription_login(&status));
    }
    assert!(parse_subscription_login(&json!({
        "loggedIn":true,"authMethod":"oauth_token","apiProvider":"firstParty"
    })));
    assert!(parse_cli_auth_status(&json!({
        "loggedIn":true,"authMethod":"api_key","apiProvider":"firstParty"
    })));
    assert!(!parse_cli_auth_status(&json!({
        "loggedIn":false,"authMethod":"api_key","apiProvider":"firstParty"
    })));
    assert!(process::ConfiguredAuth {
        auth_token: true,
        ..Default::default()
    }
    .is_configured());
}

#[test]
fn custom_endpoint_is_not_reported_as_a_claude_subscription() {
    let status = json!({
        "loggedIn": true,
        "authMethod": "oauth_token",
        "apiProvider": "firstParty",
        "subscriptionType": "max"
    });
    let configured_auth = process::ConfiguredAuth {
        auth_token: true,
        custom_endpoint: true,
        ..Default::default()
    };
    assert_eq!(
        probe_plan_type(&status, configured_auth).as_deref(),
        Some("自定义服务")
    );
    assert_eq!(
        probe_plan_type(
            &json!({"loggedIn":false}),
            process::ConfiguredAuth {
                api_key: true,
                ..Default::default()
            }
        )
        .as_deref(),
        Some("API 认证")
    );
}

#[test]
fn model_catalog_exposes_only_known_fast_and_effort_combinations() {
    let opus = model_capabilities_for_id("claude-opus-5-5").unwrap();
    assert!(opus
        .supported_service_tiers
        .iter()
        .any(|tier| tier == "fast"));
    assert_eq!(opus.default_reasoning_effort, "medium");
    let older_opus = model_capabilities_for_id("claude-opus-4-6[1m]").unwrap();
    assert!(!older_opus
        .supported_service_tiers
        .iter()
        .any(|tier| tier == "fast"));
    assert!(!older_opus
        .supported_reasoning_efforts
        .iter()
        .any(|effort| effort == "xhigh"));
    assert!(model_capabilities_for_id("sonnet")
        .unwrap()
        .supported_service_tiers
        .is_empty());
    assert!(model_catalog_default().supported_service_tiers.is_empty());
    assert!(model_catalog().iter().all(|model| {
        model.supported_service_tiers.is_empty()
            || model.supported_service_tiers == ["standard", "fast"]
    }));
    assert!(model_capabilities_for_id("org-custom-model").is_none());
}

#[test]
fn cli_permission_bypass_is_limited_to_automatic_agent_runs() {
    assert!(bypass_cli_permissions(true, AgentMode::Agent));
    assert!(!bypass_cli_permissions(false, AgentMode::Agent));
    assert!(!bypass_cli_permissions(true, AgentMode::QuestionAnswer));
}

struct EchoTools {
    calls: Mutex<Vec<AiToolCall>>,
}

impl ToolRunner for EchoTools {
    fn execute(&self, call: &AiToolCall) -> String {
        self.calls.lock().unwrap().push(call.clone());
        r#"{"ok":true,"data":{"echo":"MOCHI_CLAUDE_SMOKE"}}"#.into()
    }
}

#[derive(Default)]
struct FakeTransport {
    sent: Vec<Value>,
}

impl Transport for FakeTransport {
    fn send(&mut self, message: &Value) -> Result<(), AiError> {
        self.sent.push(message.clone());
        Ok(())
    }

    fn receive(
        &mut self,
        _cancellation: &AtomicBool,
        _deadline: Instant,
    ) -> Result<Value, AiError> {
        Err(AiError::new("unexpected fake read", "TEST_ERROR"))
    }
}

#[test]
fn mcp_echo_round_trip_uses_only_request_authorized_tool() {
    assert_mcp_echo_round_trip(TOOL_SERVER_NAME);
}

#[test]
fn mcp_echo_round_trip_accepts_the_legacy_server_alias() {
    assert_mcp_echo_round_trip(LEGACY_TOOL_SERVER_NAME);
}

fn assert_mcp_echo_round_trip(server_name: &str) {
    let tools = EchoTools {
        calls: Mutex::new(Vec::new()),
    };
    let echo_tool = AiToolDefinition::function(
        "claude_smoke_echo",
        "Harmless test echo with no side effects.",
        json!({
            "type": "object",
            "properties": {"marker": {"type": "string"}},
            "required": ["marker"],
            "additionalProperties": false
        }),
    );
    let allowed = HashMap::from([("claude_smoke_echo".into(), echo_tool.clone())]);
    let mut transport = FakeTransport::default();
    let mut transcript = vec![AiMessage::new("user", "please echo")];
    let mut state = RunState::default();
    handle_control_request(
        &mut transport,
        &json!({
            "type": "control_request",
            "request_id": "control-1",
            "request": {
                "subtype": "mcp_message",
                "server_name": server_name,
                "message": {
                    "jsonrpc": "2.0",
                    "id": 17,
                    "method": "tools/call",
                    "params": {
                        "name": "claude_smoke_echo",
                        "arguments": {"marker": "MOCHI_CLAUDE_SMOKE"}
                    }
                }
            }
        }),
        &allowed,
        &[echo_tool],
        AgentMode::Agent,
        2,
        100_000,
        &tools,
        &Arc::new(AtomicBool::new(false)),
        &mut transcript,
        &mut state,
        &mut |_| {},
    )
    .unwrap();

    let calls = tools.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].function.name, "claude_smoke_echo");
    assert!(calls[0].function.arguments.contains("MOCHI_CLAUDE_SMOKE"));
    assert_eq!(transport.sent[0]["response"]["request_id"], "control-1");
    assert_eq!(
        transport.sent[0]["response"]["response"]["mcp_response"]["result"]["isError"],
        false
    );
    assert_eq!(
        transcript[1].tool_calls.as_ref().unwrap()[0].function.name,
        "claude_smoke_echo"
    );
    assert_eq!(transcript[2].role, "tool");
}

#[test]
#[ignore = "requires a logged-in Claude Code subscription; invokes one Standard, low-effort request"]
fn live_smoke_claude_subscription_history_and_tool_bridge() {
    if std::env::var_os("MOCHI_CLAUDE_RUN_SMOKE").is_none() {
        panic!("set MOCHI_CLAUDE_RUN_SMOKE=1 to explicitly enable the live smoke test");
    }
    let executable = std::env::var("MOCHI_CLAUDE_EXECUTABLE").unwrap_or_default();
    let cancellation = Arc::new(AtomicBool::new(false));
    let status = probe(&executable, cancellation.clone()).unwrap();
    assert!(status.logged_in && !status.models.is_empty());

    let tools = EchoTools {
        calls: Mutex::new(Vec::new()),
    };
    let echo_tool = AiToolDefinition::function(
        "claude_smoke_echo",
        "Harmless smoke-test tool that echoes its marker; it has no side effects.",
        json!({
            "type": "object",
            "properties": {"marker": {"type": "string"}},
            "required": ["marker"],
            "additionalProperties": false
        }),
    );
    let cwd = std::env::var_os("MOCHI_CLAUDE_TEST_TEMP_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let result = run(
            &ClaudeOptions {
                executable,
                model: std::env::var("MOCHI_CLAUDE_MODEL").unwrap_or_else(|_| "sonnet".into()),
                reasoning_effort: Some("low".into()),
                service_tier: Some("standard".into()),
                automatic_execution: false,
                cwd,
            },
            AgentRequest {
                messages: vec![
                    AiMessage::new("user", "Remember this history marker: MOCHI_HISTORY_SMOKE."),
                    AiMessage::new("assistant", "I will remember MOCHI_HISTORY_SMOKE."),
                    AiMessage::new(
                        "user",
                        "Call claude_smoke_echo exactly once using the marker I asked you to remember earlier, then reply with exactly OK.",
                    ),
                ],
                max_tool_iterations: 2,
                tools: vec![echo_tool],
                mode: AgentMode::Agent,
                ..Default::default()
            },
            &tools,
            cancellation,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(result.response.content.trim(), "OK");
    let calls = tools.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].function.name, "claude_smoke_echo");
    assert!(calls[0].function.arguments.contains("MOCHI_HISTORY_SMOKE"));
    assert_eq!(
        result.transcript[1].content.as_deref(),
        Some("Remember this history marker: MOCHI_HISTORY_SMOKE.")
    );
}

#[test]
fn custom_model_can_use_only_explicitly_selected_valid_effort() {
    validate_options(&ClaudeOptions {
        executable: "claude".into(),
        model: "my-company-custom-model".into(),
        reasoning_effort: Some("high".into()),
        service_tier: Some("standard".into()),
        automatic_execution: false,
        cwd: PathBuf::from("."),
    })
    .unwrap();
    let invalid = validate_options(&ClaudeOptions {
        executable: "claude".into(),
        model: "claude-haiku-4".into(),
        reasoning_effort: Some("high".into()),
        service_tier: None,
        automatic_execution: false,
        cwd: PathBuf::from("."),
    });
    assert_eq!(invalid.unwrap_err().code, "UNSUPPORTED_OPTION");
}

#[test]
fn transcript_history_and_current_multimodal_message_are_distinct() {
    let history = vec![AiMessage::new("assistant", "以前的回答")];
    let current = AiMessage {
        role: "user".into(),
        content: Some("现在的问题".into()),
        images: vec!["data:image/png;base64,YQ==".into()],
        ..Default::default()
    };
    let frame = user_input_message(&current, &history).unwrap();
    assert_eq!(frame["type"], "user");
    let blocks = frame
        .pointer("/message/content")
        .unwrap()
        .as_array()
        .unwrap();
    assert!(blocks[0]["text"].as_str().unwrap().contains("以前的回答"));
    assert!(blocks.iter().any(|block| block["type"] == "image"));
    assert!(blocks.last().unwrap()["text"]
        .as_str()
        .unwrap()
        .contains("现在的问题"));
    assert_eq!(frame["client_composed"], true);
}

#[test]
fn mcp_tool_list_never_exports_cli_builtins_and_validates_names() {
    let tools = vec![
        AiToolDefinition::function("note.search", "Search notes", json!({"type":"object"})),
        AiToolDefinition::function("bad,name", "unsafe", json!({"type":"object"})),
    ];
    let exposed = tools
        .iter()
        .filter(|tool| valid_tool_name(&tool.function.name))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(mcp_tool_definitions(&exposed).len(), 1);
    assert_eq!(mcp_tool_definitions(&exposed)[0]["name"], "note.search");
    assert!(valid_tool_name("note.search"));
    assert!(!valid_tool_name("--model"));
}

#[test]
fn unsupported_file_types_fail_instead_of_silently_dropping_data() {
    let file = AiFile {
        filename: "archive.zip".into(),
        file_data: "YQ==".into(),
    };
    assert_eq!(
        file_content_blocks(&file).unwrap_err().code,
        "UNSUPPORTED_ATTACHMENT"
    );
    assert!(file_content_blocks(&AiFile {
        filename: "notes.txt".into(),
        file_data: "hello".into(),
    })
    .is_ok());
}

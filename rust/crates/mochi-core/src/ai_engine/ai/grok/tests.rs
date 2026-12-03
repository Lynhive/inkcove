use super::*;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Clone, Default)]
struct FakeTransport {
    sent: Arc<Mutex<Vec<Value>>>,
    completed: Arc<Mutex<Vec<(u64, Value)>>>,
}

impl Transport for FakeTransport {
    fn send(&mut self, message: &Value) -> Result<(), AiError> {
        self.sent.lock().unwrap().push(message.clone());
        Ok(())
    }

    fn receive(
        &mut self,
        _cancellation: &AtomicBool,
        _deadline: Instant,
    ) -> Result<Value, AiError> {
        Err(AiError::new(
            "unexpected fake receive",
            "TEST_UNEXPECTED_RECEIVE",
        ))
    }

    fn complete_mcp_request(&mut self, id: u64, response: Value) -> Result<(), AiError> {
        self.completed.lock().unwrap().push((id, response));
        Ok(())
    }
}

#[derive(Default)]
struct EchoRunner(Mutex<Vec<AiToolCall>>);

impl ToolRunner for EchoRunner {
    fn execute(&self, call: &AiToolCall) -> String {
        self.0.lock().unwrap().push(call.clone());
        json!({"ok":true,"value":"approved"}).to_string()
    }
}

fn echo_tool() -> AiToolDefinition {
    AiToolDefinition::function(
        "echo",
        "Returns an approved echo result.",
        json!({"type":"object","properties":{"value":{"type":"string"}}}),
    )
}

fn tool_call(name: &str) -> Value {
    json!({
        "params": {
            "httpId": 41,
            "request": {
                "method": "tools/call",
                "params": {"name":name,"arguments":{"value":"test"}}
            }
        }
    })
}

fn invoke_mcp(
    name: &str,
    mode: AgentMode,
    allowed: HashMap<String, AiToolDefinition>,
    max_tool_iterations: usize,
    initial_tool_calls: usize,
    cancellation: Arc<AtomicBool>,
) -> (RunState, EchoRunner, FakeTransport) {
    let transport = FakeTransport::default();
    let mut peer = new_peer(transport.clone());
    let runner = EchoRunner::default();
    let mut state = RunState {
        tool_calls: initial_tool_calls,
        ..Default::default()
    };
    let mut transcript = Vec::new();
    let mut emit = |_event: AgentEvent<'_>| {};
    handle_mcp_request(
        &mut peer,
        tool_call(name),
        "session-test",
        &allowed,
        mode,
        max_tool_iterations,
        100_000,
        &runner,
        &cancellation,
        &mut transcript,
        &mut state,
        &mut emit,
    )
    .unwrap();
    (state, runner, transport)
}

#[test]
fn auth_catalog_marks_only_cached_token_as_logged_in() {
    let response = json!({
        "_meta": {
            "defaultAuthMethodId":"api_key",
            "modelState":{"currentModelId":"model-a","availableModels":[
                {"modelId":"model-a","_meta":{"supportsReasoningEffort":false}}
            ]}
        }
    });
    let status = parse_status(&response).unwrap();
    assert!(!status.logged_in);
    assert_eq!(status.plan_type, None);
    assert_eq!(
        status.models[0].supported_reasoning_efforts,
        Vec::<String>::new()
    );
}

#[test]
fn mcp_calls_execute_only_tools_in_the_request_allowlist() {
    for name in ["inkcove__echo", "mochi__echo"] {
        let allowed = HashMap::from([("echo".into(), echo_tool())]);
        let (state, runner, transport) = invoke_mcp(
            name,
            AgentMode::Agent,
            allowed,
            2,
            0,
            Arc::new(AtomicBool::new(false)),
        );
        let calls = runner.0.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].function.name, "echo");
        assert_eq!(state.tool_calls, 1);
        let completed = transport.completed.lock().unwrap();
        assert_eq!(completed[0].0, 41);
        assert_eq!(completed[0].1.pointer("/isError"), Some(&json!(false)));
    }
}

#[test]
fn mcp_namespace_normalization_strips_only_one_recognized_prefix() {
    assert_eq!(normalize_mcp_tool_name("inkcove__echo"), "echo");
    assert_eq!(normalize_mcp_tool_name("mochi__echo"), "echo");
    assert_eq!(normalize_mcp_tool_name("echo"), "echo");
    assert_eq!(normalize_mcp_tool_name("other__echo"), "other__echo");
    assert_eq!(
        normalize_mcp_tool_name("inkcove__mochi__echo"),
        "mochi__echo"
    );
    assert_eq!(
        normalize_mcp_tool_name("mochi__inkcove__echo"),
        "inkcove__echo"
    );
}

#[test]
fn mcp_dispatch_accepts_current_and_legacy_internal_methods() {
    for method in [MOCHI_MCP_REQUEST, "mochi/mcp/request"] {
        let transport = FakeTransport::default();
        let mut peer = new_peer(transport.clone());
        let runner = EchoRunner::default();
        let mut state = RunState::default();
        let mut transcript = Vec::new();
        let mut emit = |_event: AgentEvent<'_>| {};
        let mut message = tool_call("inkcove__echo");
        message["method"] = json!(method);
        handle_message(
            &mut peer,
            message,
            "session-test",
            &HashMap::from([("echo".into(), echo_tool())]),
            AgentMode::Agent,
            2,
            100_000,
            &runner,
            &Arc::new(AtomicBool::new(false)),
            &mut transcript,
            &mut state,
            &mut emit,
        )
        .unwrap();
        assert_eq!(runner.0.lock().unwrap().len(), 1);
        assert_eq!(transport.completed.lock().unwrap().len(), 1);
    }
}

#[test]
fn mcp_calls_reject_unrequested_tools_and_question_answer_mode() {
    let (state, runner, transport) = invoke_mcp(
        "inkcove__unrequested",
        AgentMode::Agent,
        HashMap::new(),
        2,
        0,
        Arc::new(AtomicBool::new(false)),
    );
    assert_eq!(state.tool_calls, 1);
    assert!(runner.0.lock().unwrap().is_empty());
    let denied = transport.completed.lock().unwrap();
    assert_eq!(denied[0].1.pointer("/isError"), Some(&json!(true)));
    drop(denied);

    let (state, runner, transport) = invoke_mcp(
        "inkcove__echo",
        AgentMode::QuestionAnswer,
        HashMap::from([("echo".into(), echo_tool())]),
        2,
        0,
        Arc::new(AtomicBool::new(false)),
    );
    assert_eq!(state.tool_calls, 1);
    assert!(runner.0.lock().unwrap().is_empty());
    let completed = transport.completed.lock().unwrap();
    let response = &completed[0].1;
    assert_eq!(response.pointer("/isError"), Some(&json!(true)));
    assert!(response["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("问答模式不执行工具"));
}

#[test]
fn cancellation_and_tool_limit_stop_mcp_execution_and_cancel_the_session() {
    let (state, runner, transport) = invoke_mcp(
        "mochi__echo",
        AgentMode::Agent,
        HashMap::from([("echo".into(), echo_tool())]),
        2,
        0,
        Arc::new(AtomicBool::new(true)),
    );
    assert_eq!(state.tool_calls, 1);
    assert!(runner.0.lock().unwrap().is_empty());
    assert!(transport
        .sent
        .lock()
        .unwrap()
        .iter()
        .any(|message| message["method"] == "session/cancel"));

    let (state, runner, transport) = invoke_mcp(
        "mochi__echo",
        AgentMode::Agent,
        HashMap::from([("echo".into(), echo_tool())]),
        1,
        1,
        Arc::new(AtomicBool::new(false)),
    );
    assert!(state.limited);
    assert_eq!(state.tool_calls, 1);
    assert!(runner.0.lock().unwrap().is_empty());
    assert!(transport
        .sent
        .lock()
        .unwrap()
        .iter()
        .any(|message| message["method"] == "session/cancel"));
}

#[test]
fn cli_permission_requests_without_structured_host_identity_are_denied() {
    let transport = FakeTransport::default();
    let sent = transport.sent.clone();
    let mut peer = new_peer(transport);
    let mut transcript = Vec::new();
    let mut state = RunState::default();
    let mut emit = |_event: AgentEvent<'_>| {};
    handle_message(
        &mut peer,
        json!({"id":8,"method":"session/request_permission","params":{}}),
        "session-test",
        &HashMap::new(),
        AgentMode::Agent,
        1,
        10_000,
        &EchoRunner::default(),
        &Arc::new(AtomicBool::new(false)),
        &mut transcript,
        &mut state,
        &mut emit,
    )
    .unwrap();
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["result"]["outcome"]["outcome"], "cancelled");
}

#[test]
fn permission_approval_requires_exact_inline_host_use_tool_and_allow_once() {
    let allowed = HashMap::from([("echo".into(), echo_tool())]);
    let safe = json!({
        "params": {
            "sessionId":"session-test",
            "toolCall": {
                "toolCallId":"call-safe",
                "kind":"other",
                "_meta":{"x.ai/tool":{"namespace":"grok_build","name":"use_tool"}},
                "rawInput":{"variant":"UseTool","tool_name":"inkcove__echo","tool_input":{"value":"private"}}
            },
            "options":[
                {"optionId":"allow-once","kind":"allow_once","name":"Allow once"},
                {"optionId":"always","kind":"allow_always","name":"Always"}
            ]
        }
    });
    assert_eq!(
        permission_outcome(&safe, &allowed, AgentMode::Agent, "session-test"),
        json!({"outcome":{"outcome":"selected","optionId":"allow-once"}})
    );
    assert_eq!(
        permission_outcome(&safe, &allowed, AgentMode::QuestionAnswer, "session-test"),
        json!({"outcome":{"outcome":"cancelled"}})
    );

    let mut legacy = safe.clone();
    legacy["params"]["toolCall"]["rawInput"]["tool_name"] = json!("mochi__echo");
    assert_eq!(
        permission_outcome(&legacy, &allowed, AgentMode::Agent, "session-test"),
        json!({"outcome":{"outcome":"selected","optionId":"allow-once"}})
    );

    let unsafe_title_only = json!({
        "params": {
            "sessionId":"session-test",
            "toolCall":{"toolCallId":"call-unsafe","title":"echo","kind":"execute","rawInput":{"command":"echo"}},
            "options":[{"optionId":"allow-once","kind":"allow_once"}]
        }
    });
    assert_eq!(
        permission_outcome(
            &unsafe_title_only,
            &allowed,
            AgentMode::Agent,
            "session-test"
        ),
        json!({"outcome":{"outcome":"cancelled"}})
    );

    let allow_always_only = json!({
        "params": {
            "sessionId":"session-test",
            "toolCall":{
                "kind":"other",
                "_meta":{"x.ai/tool":{"namespace":"grok_build","name":"use_tool"}},
                "rawInput":{"variant":"UseTool","tool_name":"mochi__echo","tool_input":{"value":"private"}}
            },
            "options":[{"optionId":"always","kind":"allow_always"}]
        }
    });
    assert_eq!(
        permission_outcome(
            &allow_always_only,
            &allowed,
            AgentMode::Agent,
            "session-test"
        ),
        json!({"outcome":{"outcome":"cancelled"}})
    );

    for raw_input in [
        json!({"variant":"UseTool","tool_name":"inkcove__echo","tool_input_file":"C:\\private.txt"}),
        json!({"variant":"UseTool","tool_name":"echo","tool_input":{"value":"x"}}),
        json!({"variant":"UseTool","tool_name":"inkcove__mochi__echo","tool_input":{"value":"x"}}),
        json!({"variant":"UseTool","tool_name":"mochi__inkcove__echo","tool_input":{"value":"x"}}),
        json!({"variant":"UseTool","tool_name":"inkcove__unrequested","tool_input":{"value":"x"}}),
        json!({"variant":"UseTool","tool_name":"inkcove__echo","tool_input":{"value":"x"},"extra":true}),
        json!({"variant":"UseTool","tool_name":"inkcove__echo","tool_input":"not-an-object"}),
        json!({"variant":"UseTool","tool_name":"mochi__echo","tool_input_file":"C:\\private.txt"}),
        json!({"variant":"UseTool","file":"C:\\private.txt"}),
        json!({"variant":"Unknown","tool_name":"mochi__echo","tool_input":{"value":"x"}}),
        json!({"variant":"UseTool","tool_name":"unrelated__echo","tool_input":{"value":"x"}}),
        json!({"variant":"UseTool","tool_name":"mochi__unrequested","tool_input":{"value":"x"}}),
        json!({"variant":"UseTool","tool_name":"mochi__echo","tool_input":{"value":"x"},"extra":true}),
        json!({"variant":"UseTool","tool_name":"mochi__echo","tool_input":"not-an-object"}),
        json!({"tool_name":"mochi__echo","tool_input":{"value":"x"}}),
    ] {
        let request = json!({
            "params": {
                "sessionId":"session-test",
                "toolCall":{
                    "kind":"other",
                    "_meta":{"x.ai/tool":{"namespace":"grok_build","name":"use_tool"}},
                    "rawInput":raw_input
                },
                "options":[{"optionId":"allow-once","kind":"allow_once"}]
            }
        });
        assert_eq!(
            permission_outcome(&request, &allowed, AgentMode::Agent, "session-test"),
            json!({"outcome":{"outcome":"cancelled"}})
        );
    }

    let mut wrong_session = safe.clone();
    wrong_session["params"]["sessionId"] = json!("other-session");
    assert_eq!(
        permission_outcome(&wrong_session, &allowed, AgentMode::Agent, "session-test"),
        json!({"outcome":{"outcome":"cancelled"}})
    );
}

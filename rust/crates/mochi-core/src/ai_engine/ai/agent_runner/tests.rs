use super::*;
use crate::ai::models::AiToolFunction;
use std::cell::RefCell;

#[test]
fn native_agent_backend_bypasses_http_completion_loop() {
    struct AgentBackend;
    impl ModelClient for AgentBackend {
        fn run_agent(
            &self,
            _: &dyn ToolRunner,
            request: &AgentRequest,
            emit: &mut dyn FnMut(AgentEvent<'_>),
        ) -> Option<Result<AgentResult, AiError>> {
            assert_eq!(request.messages[0].content.as_deref(), Some("hello"));
            emit(AgentEvent::ContentDelta {
                delta: "native response",
            });
            Some(Ok(AgentResult {
                response: AiCompletionResponse {
                    content: "native response".into(),
                    ..Default::default()
                },
                trace: Vec::new(),
                transcript: request.messages.clone(),
            }))
        }
        fn complete(
            &self,
            _: &AiCompletionRequest,
            _: &mut dyn FnMut(AiStreamChunk),
        ) -> Result<AiCompletionResponse, AiError> {
            panic!("agent backend must not enter HTTP-style tool loop")
        }
    }
    let tools = ScriptedTools::new(vec![]);
    let request = AgentRequest {
        messages: vec![AiMessage::new("user", "hello")],
        ..Default::default()
    };
    let mut streamed = String::new();
    let result = run(&AgentBackend, &tools, &request, |event| {
        if let AgentEvent::ContentDelta { delta } = event {
            streamed.push_str(delta);
        }
    })
    .unwrap();
    assert_eq!(result.response.content, streamed);
    assert!(tools.calls.borrow().is_empty());
}

/// 按脚本逐轮吐出预设响应的假模型，并记录每轮实际收到的 transcript。
struct ScriptedModel {
    script: RefCell<Vec<AiCompletionResponse>>,
    seen: RefCell<Vec<Vec<AiMessage>>>,
    seen_tools: RefCell<Vec<(Vec<AiToolDefinition>, Option<String>)>>,
    /// 每轮要推给回调的流式分片
    chunks: Vec<AiStreamChunk>,
}

impl ScriptedModel {
    fn new(script: Vec<AiCompletionResponse>) -> Self {
        Self {
            script: RefCell::new(script),
            seen: RefCell::new(Vec::new()),
            seen_tools: RefCell::new(Vec::new()),
            chunks: Vec::new(),
        }
    }
    fn with_chunks(mut self, chunks: Vec<AiStreamChunk>) -> Self {
        self.chunks = chunks;
        self
    }
    fn rounds(&self) -> usize {
        self.seen.borrow().len()
    }
}

impl ModelClient for ScriptedModel {
    fn complete(
        &self,
        request: &AiCompletionRequest,
        on_chunk: &mut dyn FnMut(AiStreamChunk),
    ) -> Result<AiCompletionResponse, AiError> {
        self.seen.borrow_mut().push(request.messages.clone());
        self.seen_tools
            .borrow_mut()
            .push((request.tools.clone(), request.tool_choice.clone()));
        for chunk in &self.chunks {
            on_chunk(chunk.clone());
        }
        let mut script = self.script.borrow_mut();
        if script.is_empty() {
            // 脚本用尽还在请求 = 循环没按预期停下来，让它变成显式失败
            return Err(AiError::new("脚本用尽", "API_ERROR"));
        }
        Ok(script.remove(0))
    }
}

/// 回声工具：把收到的调用记下来，按预设返回。
struct ScriptedTools {
    replies: RefCell<Vec<String>>,
    calls: RefCell<Vec<AiToolCall>>,
}

impl ScriptedTools {
    fn new(replies: Vec<&str>) -> Self {
        Self {
            replies: RefCell::new(replies.into_iter().map(str::to_owned).collect()),
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl ToolRunner for ScriptedTools {
    fn execute(&self, call: &AiToolCall) -> String {
        self.calls.borrow_mut().push(call.clone());
        let mut replies = self.replies.borrow_mut();
        if replies.is_empty() {
            r#"{"ok":true,"data":{}}"#.to_owned()
        } else {
            replies.remove(0)
        }
    }
}

fn tool_call(id: &str, name: &str, arguments: &str) -> AiToolCall {
    AiToolCall {
        id: id.into(),
        kind: "function".into(),
        function: AiToolFunction {
            name: name.into(),
            arguments: arguments.into(),
        },
    }
}

#[test]
fn cancelling_on_tool_start_never_executes_the_tool() {
    struct CancelModel {
        cancelled: std::cell::Cell<bool>,
    }
    impl ModelClient for CancelModel {
        fn is_cancelled(&self) -> bool {
            self.cancelled.get()
        }
        fn complete(
            &self,
            _: &AiCompletionRequest,
            _: &mut dyn FnMut(AiStreamChunk),
        ) -> Result<AiCompletionResponse, AiError> {
            Ok(AiCompletionResponse {
                tool_calls: vec![
                    tool_call("1", "file_write", "{}"),
                    tool_call("2", "file_delete", "{}"),
                ],
                ..Default::default()
            })
        }
    }
    let model = CancelModel {
        cancelled: std::cell::Cell::new(false),
    };
    let tools = ScriptedTools::new(vec![]);
    let error = run(&model, &tools, &AgentRequest::default(), |event| {
        if matches!(event, AgentEvent::ToolStart { .. }) {
            model.cancelled.set(true)
        }
    })
    .unwrap_err();
    assert_eq!(error.code, "CANCELLED");
    assert!(tools.calls.borrow().is_empty());
}

fn says(content: &str) -> AiCompletionResponse {
    AiCompletionResponse {
        content: content.into(),
        ..Default::default()
    }
}

fn calls(content: &str, tool_calls: Vec<AiToolCall>) -> AiCompletionResponse {
    AiCompletionResponse {
        content: content.into(),
        finish_reason: "tool_calls".into(),
        tool_calls,
        ..Default::default()
    }
}

fn ask(text: &str) -> AgentRequest {
    AgentRequest {
        messages: vec![AiMessage::new("user", text)],
        ..Default::default()
    }
}

fn silent(_: AgentEvent) {}

// ---------- 基本循环 ----------

#[test]
fn a_reply_without_tool_calls_ends_the_loop_immediately() {
    let model = ScriptedModel::new(vec![says("你好")]);
    let tools = ScriptedTools::new(vec![]);
    let out = run(&model, &tools, &ask("在吗"), silent).unwrap();

    assert_eq!(out.response.content, "你好");
    assert_eq!(model.rounds(), 1);
    assert!(tools.calls.borrow().is_empty());
    assert!(out.trace.is_empty(), "没工具没思维链就不该有轨迹");
}

#[test]
fn question_answer_mode_never_advertises_or_executes_returned_tools() {
    let model = ScriptedModel::new(vec![calls(
        "",
        vec![tool_call("write-1", "file_write", r#"{"path":"a.md"}"#)],
    )]);
    let tools = ScriptedTools::new(vec![r#"{"ok":true}"#]);
    let mut request = ask("请更新 a.md");
    request.mode = AgentMode::QuestionAnswer;
    request.tools.push(AiToolDefinition::function(
        "file_write",
        "写文件",
        serde_json::json!({"type":"object"}),
    ));

    let result = run(&model, &tools, &request, silent).unwrap();

    assert_eq!(model.rounds(), 1);
    assert!(model.seen_tools.borrow()[0].0.is_empty());
    assert_eq!(model.seen_tools.borrow()[0].1.as_deref(), Some("none"));
    assert!(tools.calls.borrow().is_empty());
    assert!(result.response.tool_calls.is_empty());
    assert_eq!(result.response.finish_reason, "stop");
    assert!(result.response.content.contains("问答模式"));
    assert!(result
        .transcript
        .iter()
        .all(|message| message.role != "tool"));
}

/// 内置提示词默认注入，且排在最前。
#[test]
fn the_builtin_system_prompt_leads_the_transcript() {
    let model = ScriptedModel::new(vec![says("ok")]);
    run(&model, &ScriptedTools::new(vec![]), &ask("在吗"), silent).unwrap();

    let seen = &model.seen.borrow()[0];
    assert_eq!(seen[0].role, "system");
    assert_eq!(seen[0].content.as_deref(), Some(SYSTEM_PROMPT));
    assert_eq!(seen[1].role, "user");
}

#[test]
fn a_custom_system_prompt_replaces_the_builtin_one() {
    let model = ScriptedModel::new(vec![says("ok")]);
    let request = AgentRequest {
        system_prompt: Some("  你是测试助手  ".into()),
        ..ask("在吗")
    };
    run(&model, &ScriptedTools::new(vec![]), &request, silent).unwrap();
    assert_eq!(
        model.seen.borrow()[0][0].content.as_deref(),
        Some("你是测试助手"),
        "自定义提示词应被 trim"
    );
}

/// 空白的自定义提示词回退到内置提示词，避免清空 Agent 的默认行为约束。
#[test]
fn a_blank_custom_prompt_falls_back_to_the_builtin() {
    let model = ScriptedModel::new(vec![says("ok")]);
    let request = AgentRequest {
        system_prompt: Some("   ".into()),
        ..ask("在吗")
    };
    run(&model, &ScriptedTools::new(vec![]), &request, silent).unwrap();
    assert_eq!(
        model.seen.borrow()[0][0].content.as_deref(),
        Some(SYSTEM_PROMPT)
    );
}

// ---------- 工具往返 ----------

#[test]
fn a_tool_call_round_trips_into_the_next_request() {
    let model = ScriptedModel::new(vec![
        calls("", vec![tool_call("c1", "file_read", r#"{"path":"a.md"}"#)]),
        says("读完了"),
    ]);
    let tools = ScriptedTools::new(vec![r#"{"ok":true,"data":{"content":"正文"}}"#]);
    let out = run(&model, &tools, &ask("读 a.md"), silent).unwrap();

    assert_eq!(out.response.content, "读完了");
    assert_eq!(model.rounds(), 2);
    assert_eq!(tools.calls.borrow()[0].function.name, "file_read");

    // 第二轮请求里必须能看到助手的工具调用和工具回执，否则模型不知道自己干过什么
    let second = &model.seen.borrow()[1];
    let assistant = second.iter().find(|m| m.role == "assistant").unwrap();
    assert_eq!(assistant.tool_calls.as_ref().unwrap()[0].id, "c1");
    let tool_msg = second.iter().find(|m| m.role == "tool").unwrap();
    assert_eq!(tool_msg.tool_call_id.as_deref(), Some("c1"));
    assert_eq!(tool_msg.name.as_deref(), Some("file_read"));
    assert!(tool_msg.content.as_deref().unwrap().contains("正文"));
}

/// 一轮里的多个工具调用要按序全部执行。
#[test]
fn every_tool_call_in_a_round_is_executed() {
    let model = ScriptedModel::new(vec![
        calls(
            "",
            vec![
                tool_call("c1", "file_read", r#"{"path":"a.md"}"#),
                tool_call("c2", "file_read", r#"{"path":"b.md"}"#),
            ],
        ),
        says("都读完了"),
    ]);
    let tools = ScriptedTools::new(vec![
        r#"{"ok":true,"data":{"n":1}}"#,
        r#"{"ok":true,"data":{"n":2}}"#,
    ]);
    run(&model, &tools, &ask("读两篇"), silent).unwrap();

    assert_eq!(tools.calls.borrow().len(), 2);
    let second = &model.seen.borrow()[1];
    assert_eq!(second.iter().filter(|m| m.role == "tool").count(), 2);
}

/// 工具执行失败时不中断循环，以便模型根据错误信息调整策略重试。
#[test]
fn a_failing_tool_is_reported_but_does_not_abort_the_run() {
    let model = ScriptedModel::new(vec![
        calls("", vec![tool_call("c1", "file_read", "{}")]),
        says("那我换个办法"),
    ]);
    let tools = ScriptedTools::new(vec![r#"{"ok":false,"error":"文件不存在"}"#]);
    let out = run(&model, &tools, &ask("读"), silent).unwrap();

    assert_eq!(out.response.content, "那我换个办法");
    let AgentTraceStep::Tool {
        ok, result_preview, ..
    } = &out.trace[0]
    else {
        panic!("{:?}", out.trace)
    };
    assert!(!ok);
    assert_eq!(
        result_preview.as_deref(),
        Some("文件不存在"),
        "失败要取 error"
    );
}

/// Multiple failed calls remain serial and correlated even when a provider
/// reuses IDs within a batch and across model turns.
#[test]
fn repeated_tool_failures_with_reused_ids_still_reach_a_final_reply() {
    let model = ScriptedModel::new(vec![
        calls(
            "",
            vec![
                tool_call("same", "file_read", r#"{"path":"a.md"}"#),
                tool_call("same", "file_read", r#"{"path":"b.md"}"#),
            ],
        ),
        calls(
            "",
            vec![
                tool_call("same", "file_read", r#"{"path":"c.md"}"#),
                tool_call("", "file_read", r#"{"path":"d.md"}"#),
            ],
        ),
        says("两轮工具失败后仍已完成核对。"),
    ]);
    let tools = ScriptedTools::new(vec![
        r#"{"ok":false,"error":"a 不存在"}"#,
        r#"{"ok":false,"error":"b 不存在"}"#,
        r#"{"ok":false,"error":"c 不存在"}"#,
        r#"{"ok":false,"error":"d 不存在"}"#,
    ]);

    let result = run(&model, &tools, &ask("逐个读取文件"), silent).unwrap();

    assert_eq!(result.response.content, "两轮工具失败后仍已完成核对。");
    assert_eq!(model.rounds(), 3);
    assert_eq!(tools.calls.borrow().len(), 4);
    assert_eq!(
        tools
            .calls
            .borrow()
            .iter()
            .map(|call| call.function.arguments.as_str())
            .collect::<Vec<_>>(),
        [
            r#"{"path":"a.md"}"#,
            r#"{"path":"b.md"}"#,
            r#"{"path":"c.md"}"#,
            r#"{"path":"d.md"}"#,
        ],
        "工具仍须按模型给出的顺序逐个执行"
    );

    let mut pending = std::collections::HashSet::new();
    let mut replies = 0;
    for message in &result.transcript {
        if let Some(calls) = &message.tool_calls {
            for call in calls {
                assert!(pending.insert(call.id.clone()), "重复工具 ID: {}", call.id);
            }
        } else if message.role == "tool" {
            let id = message.tool_call_id.as_deref().expect("tool reply ID");
            assert!(pending.remove(id), "孤立或重复的工具回执: {id}");
            assert!(message
                .content
                .as_deref()
                .unwrap_or("")
                .contains("\"ok\":false"));
            replies += 1;
        }
    }
    assert!(pending.is_empty(), "每个调用都应收到回执");
    assert_eq!(replies, 4);
    assert_eq!(
        result
            .trace
            .iter()
            .filter(|step| matches!(step, AgentTraceStep::Tool { ok: false, .. }))
            .count(),
        4,
        "每次失败都留在轨迹中"
    );
    let third_turn = &model.seen.borrow()[2];
    assert_eq!(
        third_turn
            .iter()
            .filter(|message| message.role == "tool")
            .count(),
        4
    );
}

/// 工具返回的不是合法 JSON 时按失败处理，且不能 panic。
#[test]
fn a_non_json_tool_reply_is_treated_as_failure() {
    let model = ScriptedModel::new(vec![
        calls("", vec![tool_call("c1", "file_read", "{}")]),
        says("好"),
    ]);
    let tools = ScriptedTools::new(vec!["这不是 JSON"]);
    let out = run(&model, &tools, &ask("读"), silent).unwrap();
    let AgentTraceStep::Tool { ok, .. } = &out.trace[0] else {
        panic!()
    };
    assert!(!ok);
    // 原始文本仍要原样回给模型，别替它加工
    let tool_msg = model.seen.borrow()[1]
        .iter()
        .find(|m| m.role == "tool")
        .cloned()
        .unwrap();
    assert_eq!(tool_msg.content.as_deref(), Some("这不是 JSON"));
}

// ---------- 轨迹 ----------

#[test]
fn intermediate_prose_is_not_misreported_as_a_thinking_step() {
    let model = ScriptedModel::new(vec![
        calls("我先看看文件", vec![tool_call("c1", "file_read", "{}")]),
        says("最终答案"),
    ]);
    let out = run(&model, &ScriptedTools::new(vec![]), &ask("干活"), silent).unwrap();

    assert_eq!(
        out.response.content, "最终答案",
        "中间轮正文不该混进最终回答"
    );
    assert!(
        out.trace
            .iter()
            .all(|step| !matches!(step, AgentTraceStep::Thinking { .. })),
        "普通 content 不是 provider reasoning，不应伪装成思维链: {:?}",
        out.trace
    );
    assert!(out
        .trace
        .iter()
        .any(|step| matches!(step, AgentTraceStep::Tool { .. })));
}

#[test]
fn reasoning_lands_in_the_trace_with_a_duration() {
    let model = ScriptedModel::new(vec![AiCompletionResponse {
        content: "答案".into(),
        reasoning: Some("  想了想  ".into()),
        ..Default::default()
    }]);
    let out = run(&model, &ScriptedTools::new(vec![]), &ask("问"), silent).unwrap();
    let AgentTraceStep::Thinking { text, duration_ms } = &out.trace[0] else {
        panic!()
    };
    assert_eq!(text, "想了想");
    assert!(duration_ms.is_some(), "模型轮的思维链要带耗时");
}

/// 只保留最新一份计划，否则改过五次计划的任务轨迹里会有五份几乎一样的清单。
#[test]
fn only_the_newest_plan_snapshot_is_kept_in_the_trace() {
    let model = ScriptedModel::new(vec![
        calls("", vec![tool_call("c1", AGENT_PLAN_TOOL, "{}")]),
        calls("", vec![tool_call("c2", AGENT_PLAN_TOOL, "{}")]),
        says("完成"),
    ]);
    let tools = ScriptedTools::new(vec![
        r#"{"ok":true,"data":{"steps":[{"title":"第一版","status":"pending"}]}}"#,
        r#"{"ok":true,"data":{"steps":[{"title":"第二版","status":"done"}],"note":"改了"}}"#,
    ]);
    let out = run(&model, &tools, &ask("规划"), silent).unwrap();

    let plans: Vec<_> = out
        .trace
        .iter()
        .filter_map(|s| match s {
            AgentTraceStep::Plan { steps, note } => Some((steps, note)),
            _ => None,
        })
        .collect();
    assert_eq!(plans.len(), 1, "轨迹里只该有一份计划: {:?}", out.trace);
    assert_eq!(plans[0].0[0]["title"], "第二版");
    assert_eq!(plans[0].1.as_deref(), Some("改了"));

    // 两次计划调用本身需保留在工具轨迹中，以记录计划的变更次数
    let tool_steps = out
        .trace
        .iter()
        .filter(|s| matches!(s, AgentTraceStep::Tool { .. }))
        .count();
    assert_eq!(tool_steps, 2);
}

/// 失败的 agent_plan 不产生计划快照。
#[test]
fn a_rejected_plan_does_not_enter_the_trace() {
    let model = ScriptedModel::new(vec![
        calls("", vec![tool_call("c1", AGENT_PLAN_TOOL, "{}")]),
        says("好"),
    ]);
    let tools = ScriptedTools::new(vec![r#"{"ok":false,"error":"steps 需要至少一个步骤"}"#]);
    let out = run(&model, &tools, &ask("规划"), silent).unwrap();
    assert!(!out
        .trace
        .iter()
        .any(|s| matches!(s, AgentTraceStep::Plan { .. })));
}

// ---------- 事件 ----------

#[test]
fn events_are_emitted_in_order() {
    let model = ScriptedModel::new(vec![
        calls("", vec![tool_call("c1", "file_read", r#"{"path":"a.md"}"#)]),
        says("好了"),
    ])
    .with_chunks(vec![AiStreamChunk {
        delta: Some("片".into()),
        reasoning_delta: Some("思".into()),
        finish_reason: None,
    }]);

    let mut log: Vec<String> = Vec::new();
    run(
        &model,
        &ScriptedTools::new(vec![r#"{"ok":true,"data":{}}"#]),
        &ask("读"),
        |e| {
            log.push(match e {
                AgentEvent::ModelStart { iteration } => format!("model_start:{iteration}"),
                AgentEvent::ReasoningDelta { delta } => format!("reasoning:{delta}"),
                AgentEvent::ContentDelta { delta } => format!("content:{delta}"),
                AgentEvent::ToolStart { name, summary } => {
                    format!("tool_start:{name}:{}", summary.unwrap_or("-"))
                }
                AgentEvent::ToolResult { name, ok, .. } => format!("tool_result:{name}:{ok}"),
                AgentEvent::TraceStep { .. } => "trace".into(),
                AgentEvent::Final { content } => format!("final:{content}"),
                AgentEvent::Error { error } => format!("error:{error}"),
            });
        },
    )
    .unwrap();

    assert_eq!(
        log,
        [
            "model_start:0",
            "reasoning:思",
            "content:片",
            "tool_start:file_read:a.md",
            "tool_result:file_read:true",
            "trace",
            "model_start:1",
            "reasoning:思",
            "content:片",
            "final:好了",
        ]
    );
}

// ---------- 轮次上限 ----------

/// 模型持续调用工具时必须在达到轮次上限后终止，防止无限循环耗尽请求配额。
#[test]
fn the_iteration_cap_stops_a_runaway_loop() {
    let script = (0..10)
        .map(|i| calls("", vec![tool_call(&format!("c{i}"), "file_read", "{}")]))
        .collect();
    let model = ScriptedModel::new(script);
    let request = AgentRequest {
        max_tool_iterations: 3,
        ..ask("死循环")
    };

    let mut errors = Vec::new();
    let out = run(&model, &ScriptedTools::new(vec![]), &request, |e| {
        if let AgentEvent::Error { error } = e {
            errors.push(error.to_owned());
        }
    })
    .unwrap();

    assert_eq!(model.rounds(), 3, "不能超过上限");
    assert_eq!(out.response.finish_reason, "error");
    assert!(out.response.content.contains("轮次过多"));
    assert_eq!(errors.len(), 1, "要发一次 error 事件让 UI 知道为什么停了");
    assert_eq!(out.trace.len(), 3, "已完成的工作要留在轨迹里，不能整个丢掉");
}

// ---------- 上下文预算 ----------

#[test]
fn the_budget_has_a_floor_so_a_tiny_window_still_works() {
    let request = AgentRequest {
        context_window_tokens: 100,
        ..Default::default()
    };
    assert_eq!(context_budget(&request), MIN_CONTEXT_BUDGET);
}

#[test]
fn the_budget_reserves_room_for_the_reply() {
    let request = AgentRequest {
        context_window_tokens: 1_000_000,
        max_tokens: Some(50_000),
        ..Default::default()
    };
    assert_eq!(context_budget(&request), 800_000 - 50_000);

    // 没给 max_tokens 时按 2000 预留
    let default = AgentRequest {
        context_window_tokens: 1_000_000,
        ..Default::default()
    };
    assert_eq!(context_budget(&default), 800_000 - ASSUMED_MAX_TOKENS);
}

/// 初始上下文已超预算时应直接中止，不发出任何模型请求。
#[test]
fn an_oversized_transcript_aborts_before_calling_the_model() {
    let model = ScriptedModel::new(vec![says("不该被调用")]);
    let request = AgentRequest {
        messages: vec![AiMessage::new("user", &"啊".repeat(200_000))],
        context_window_tokens: 1_000,
        ..Default::default()
    };
    let out = run(&model, &ScriptedTools::new(vec![]), &request, silent).unwrap();

    assert_eq!(model.rounds(), 0, "超预算就不该发请求");
    assert_eq!(out.response.finish_reason, "error");
    assert!(out.response.content.contains("超过安全预算"));
}

/// 历史工具结果压缩为引用摘要，最新一条原样保留供模型继续推理。
#[test]
fn compaction_shrinks_old_tool_results_and_spares_the_newest() {
    let bulky = |n: usize| {
        let items: Vec<Value> = (0..n)
            .map(|i| json!({ "path": format!("第{i}篇笔记.md") }))
            .collect();
        json!({ "ok": true, "data": { "scanId": "s-1", "files": items } }).to_string()
    };
    let mut messages = vec![
        AiMessage::new("system", "sys"),
        AiMessage::tool_result("c1", "folder_list", &bulky(400)),
        AiMessage::tool_result("c2", "folder_list", &bulky(400)),
    ];
    let newest_before = messages[2].content.clone();

    let before = transcript_tokens(&messages, &[]);
    let after = compact_transcript(&mut messages, &[], 2_000);

    assert!(after < before, "{before} → {after} 应该变小");
    assert_eq!(
        messages[2].content, newest_before,
        "最新一条工具结果不能被压"
    );

    let compacted: Value = serde_json::from_str(messages[1].content.as_deref().unwrap()).unwrap();
    assert_eq!(compacted["compacted"], true);
    assert_eq!(compacted["ok"], true);
    assert_eq!(compacted["tool"], "folder_list");
    assert_eq!(compacted["scanId"], "s-1", "引用型字段要留下，模型靠它回查");
    assert_eq!(compacted["filesCount"], 400, "数组换成计数");
    assert!(compacted.get("files").is_none(), "数组本身要被丢掉");
}

/// 未超出上下文预算时不做任何修改，避免不必要的有损压缩。
#[test]
fn nothing_is_compacted_while_under_budget() {
    let payload = json!({"ok": true, "data": {"files": ["a", "b"]}}).to_string();
    let mut messages = vec![
        AiMessage::tool_result("c1", "folder_list", &payload),
        AiMessage::tool_result("c2", "folder_list", &payload),
    ];
    compact_transcript(&mut messages, &[], 1_000_000);
    assert_eq!(messages[0].content.as_deref(), Some(payload.as_str()));
}

/// 短工具结果即使在超预算时也保留原样，因为压缩收益低且会丢失关键细节。
#[test]
fn short_tool_results_are_left_alone_even_over_budget() {
    let short = json!({"ok": true, "data": {"n": 1}}).to_string();
    let mut messages = vec![
        AiMessage::tool_result("c1", "t", &short),
        AiMessage::new("user", &"啊".repeat(50_000)),
        AiMessage::tool_result("c2", "t", &short),
    ];
    compact_transcript(&mut messages, &[], 100);
    assert_eq!(messages[0].content.as_deref(), Some(short.as_str()));
}

#[test]
fn a_non_json_tool_result_compacts_to_a_length_reference() {
    let message = AiMessage::tool_result("c1", "shell_run", &"字".repeat(2000));
    let compacted: Value = serde_json::from_str(&compact_tool_result(&message)).unwrap();
    assert_eq!(compacted["compacted"], true);
    assert_eq!(compacted["tool"], "shell_run");
    assert_eq!(compacted["originalCharacters"], 2000);
}

/// 空工具列表与每条消息的固定开销都计入预算。
#[test]
fn message_budget_includes_fixed_cost_and_empty_tool_calls() {
    // estimateTokens('') = 0，JSON.stringify([]) = "[]" → 1 个 Token，再加 8
    assert_eq!(message_tokens(&AiMessage::new("user", "")), 9);
    assert_eq!(
        message_tokens(&AiMessage::new("user", "hello world")),
        3 + 1 + 8
    );
}

// ---------- 摘要与预览 ----------

#[test]
fn arg_summaries_prefer_the_most_telling_field() {
    // path 排在 query 前面
    assert_eq!(
        summarize_tool_args(&json!({"query": "找什么", "path": "笔记/a.md"})).as_deref(),
        Some("笔记/a.md")
    );
    assert_eq!(
        summarize_tool_args(&json!({"query": "找什么"})).as_deref(),
        Some("找什么")
    );
    // 都不在偏好表里就退回第一个字段
    assert_eq!(
        summarize_tool_args(&json!({"limit": 5})).as_deref(),
        Some("limit=5")
    );
    assert_eq!(
        summarize_tool_args(&json!({"items": [1, 2, 3]})).as_deref(),
        Some("items ×3")
    );
    assert_eq!(summarize_tool_args(&json!({})), None);
    // 偏好字段为空白时跳过偏好分支，回退到“第一个字段”的备用分支并生成 `path=  `。
    // 该结果与 TS 版本一致（`value.trim()` 仅用于过滤偏好分支，备用分支直接使用未 `trim()` 的原值）；
    // 此处仅作轨迹标签展示，保留该行为以兼容 JavaScript 端的参数摘要输出。
    assert_eq!(
        summarize_tool_args(&json!({"path": "  "})).as_deref(),
        Some("path=  ")
    );
}

#[test]
fn long_summaries_are_truncated_with_an_ellipsis() {
    let long = "字".repeat(200);
    let summary = summarize_tool_args(&json!({ "path": long })).unwrap();
    assert_eq!(summary.chars().count(), 81, "80 字 + 省略号");
    assert!(summary.ends_with('…'));
}

/// 按 char 切，永远不会把代理对劈成两半产生乱码。
#[test]
fn truncation_never_splits_a_surrogate_pair() {
    let emoji = "🌸".repeat(10);
    assert_eq!(truncate_text(&emoji, 3), "🌸🌸🌸…");
    assert_eq!(truncate_text("短", 10), "短", "不超长就原样返回");
}

#[test]
fn result_previews_cover_success_failure_and_empty() {
    assert_eq!(
        preview_tool_result(&json!({"ok": true, "data": {"n": 1}})).as_deref(),
        Some(r#"{"n":1}"#)
    );
    assert_eq!(
        preview_tool_result(&json!({"ok": false, "error": "炸了"})).as_deref(),
        Some("炸了")
    );
    assert_eq!(
        preview_tool_result(&json!({"ok": false})).as_deref(),
        Some("失败"),
        "失败但没给 error 时也要有个说法"
    );
    assert_eq!(preview_tool_result(&json!({"ok": true})), None);
    assert_eq!(
        preview_tool_result(&json!({"ok": true, "data": null})),
        None
    );
}

// ---------- 返回的 transcript ----------

/// 返回完整 transcript（含工具往返）供调用方持久化会话，
/// 以确保续聊时模型能读取上一轮的操作记录。
#[test]
fn the_result_carries_the_full_transcript_for_persistence() {
    let model = ScriptedModel::new(vec![
        calls("", vec![tool_call("c1", "file_read", "{}")]),
        says("好了"),
    ]);
    let out = run(
        &model,
        &ScriptedTools::new(vec![r#"{"ok":true,"data":{}}"#]),
        &ask("读"),
        silent,
    )
    .unwrap();

    let roles: Vec<&str> = out.transcript.iter().map(|m| m.role.as_str()).collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool"]);
    assert!(
        out.transcript[2].hidden && out.transcript[3].hidden,
        "工具往返在 UI 里默认折叠"
    );
}

#[test]
fn a_model_error_after_a_tool_round_keeps_the_tool_receipt() {
    let model = ScriptedModel::new(vec![calls(
        "",
        vec![tool_call("batch", "agenda_batch", "{}")],
    )]);
    let receipt =
        r#"{"ok":true,"data":{"pendingScheduleDiff":{"id":"agenda-1","status":"pending"}}}"#;
    let tools = ScriptedTools::new(vec![receipt]);
    let out = run(&model, &tools, &ask("修改日程"), silent).unwrap();

    assert_eq!(model.rounds(), 2);
    assert_eq!(tools.calls.borrow().len(), 1);
    assert_eq!(out.response.finish_reason, "error");
    assert!(out.response.content.contains("API_ERROR"));
    assert_eq!(
        out.transcript.last().unwrap().content.as_deref(),
        Some(receipt)
    );
}

#[test]
fn a_large_pending_edit_keeps_full_ui_data_without_filling_model_context() {
    let raw = json!({"ok":true,"data":{
        "status":"pending", "inboxId":"inbox-batch", "operationId":"op-batch",
        "pendingEdit":{
            "status":"pending", "inboxId":"inbox-batch", "operationId":"op-batch",
            "path":"note.mc", "startLine":1, "endLine":476, "summary":"37处标题调整",
            "oldText":"旧正文\n".repeat(40000), "newText":"新正文\n".repeat(40000)
        }
    }})
    .to_string();
    let model = ScriptedModel::new(vec![
        calls(
            "",
            vec![tool_call("batch", "document_range_propose_edit", "{}")],
        ),
        says("已提交审批"),
    ]);
    let request = AgentRequest {
        context_window_tokens: 40000,
        ..ask("整理标题")
    };
    let out = run(&model, &ScriptedTools::new(vec![&raw]), &request, silent).unwrap();
    assert_eq!(model.rounds(), 2);
    assert_eq!(out.response.content, "已提交审批");
    let saved = out
        .transcript
        .iter()
        .find(|message| message.role == "tool")
        .unwrap();
    assert_eq!(saved.content.as_deref(), Some(raw.as_str()));
    let seen = model.seen.borrow();
    let compact = seen[1]
        .iter()
        .find(|message| message.role == "tool")
        .unwrap();
    let data: Value = serde_json::from_str(compact.content.as_deref().unwrap()).unwrap();
    assert_eq!(data["data"]["status"], "pending");
    assert_eq!(data["data"]["pendingEdit"]["inboxId"], "inbox-batch");
    assert_eq!(data["data"]["pendingEdit"]["previewOmitted"], true);
    assert!(data["data"]["pendingEdit"].get("oldText").is_none());
}

#[test]
fn large_schedule_diff_keeps_full_approval_data_and_a_bounded_model_receipt() {
    let operation = json!({
        "type": "delete", "collection": "task", "id": "task-1",
        "before": {"note": "旧任务备注".repeat(1000)},
        "after": {"deleted_at": "2026-11-25"}, "summary": "删除任务"
    });
    let raw = json!({"ok":true,"data":{
        "pendingScheduleDiff": {
            "id": "agenda-1", "status": "pending", "operations": vec![operation; 272]
        },
        "changes": vec!["删除任务"; 272]
    }})
    .to_string();
    let model = ScriptedModel::new(vec![
        calls("", vec![tool_call("batch", "agenda_batch", "{}")]),
        says("已提交审批"),
    ]);
    let out = run(
        &model,
        &ScriptedTools::new(vec![&raw]),
        &ask("清理待办"),
        silent,
    )
    .unwrap();
    assert_eq!(out.response.content, "已提交审批");
    assert_eq!(
        out.transcript.last().unwrap().content.as_deref(),
        Some(raw.as_str())
    );
    let seen = model.seen.borrow();
    let receipt = seen[1]
        .iter()
        .find(|message| message.role == "tool")
        .unwrap();
    let data: Value = serde_json::from_str(receipt.content.as_deref().unwrap()).unwrap();
    let proposal = &data["data"]["pendingScheduleDiff"];
    assert_eq!(proposal["status"], "pending");
    assert_eq!(proposal["id"], "agenda-1");
    assert_eq!(proposal["operationCount"], 272);
    assert_eq!(
        proposal["operations"].as_array().unwrap().len(),
        SCHEDULE_RECEIPT_SAMPLE
    );
    assert!(proposal["operations"][0].get("before").is_none());
    assert_eq!(
        data["data"]["changes"].as_array().unwrap().len(),
        SCHEDULE_RECEIPT_SAMPLE
    );
}

/// `hidden` 是Inkcove内部字段，绝不能出现在发给服务方的报文中。
#[test]
fn the_hidden_flag_never_reaches_the_provider() {
    let model = ScriptedModel::new(vec![
        calls("", vec![tool_call("c1", "file_read", "{}")]),
        says("好"),
    ]);
    run(&model, &ScriptedTools::new(vec![]), &ask("读"), silent).unwrap();
    let payload = serde_json::to_string(&model.seen.borrow()[1]).unwrap();
    assert!(!payload.contains("hidden"), "{payload}");
}

// ---------- 硬失败 ----------

/// 网络/鉴权错误直接向上抛，不伪装成一次「回答」。
#[test]
fn a_transport_error_propagates_instead_of_becoming_an_answer() {
    struct Broken;
    impl ModelClient for Broken {
        fn complete(
            &self,
            _: &AiCompletionRequest,
            _: &mut dyn FnMut(AiStreamChunk),
        ) -> Result<AiCompletionResponse, AiError> {
            Err(AiError::api("鉴权失败", 401))
        }
    }
    let err = run(&Broken, &ScriptedTools::new(vec![]), &ask("问"), silent).unwrap_err();
    assert_eq!(err.status_code, Some(401));
}

// ---------- 系统提示词资源 ----------

/// 提示词由脚本从 TS 抽取，正面/反面 LaTeX 示例都必须在。
/// 手抄最容易把两者抹平成同一个，那样这段规则就变成自相矛盾的废话。
#[test]
fn the_extracted_prompt_keeps_both_latex_examples() {
    assert!(SYSTEM_PROMPT.contains("你是Inkcove内置 AI 助手"));
    assert!(SYSTEM_PROMPT.contains(r"\frac"), "缺正面示例");
    assert!(SYSTEM_PROMPT.contains(r"\\frac"), "缺反面示例");
    assert!(!SYSTEM_PROMPT.contains('\r'), "提示词必须是 LF");
}

/// 提示词里点名的工具必须真的存在，否则模型会去调一个不存在的名字。
#[test]
fn every_tool_named_in_the_prompt_exists() {
    for name in [
        "current_document_get",
        "document_range_propose_edit",
        "file_write",
        "agenda_overview",
        "agenda_list",
        "agenda_batch",
        "shell_run",
        "web_search",
        "http_request",
        "memory_search",
        "memory_write",
        "agent_plan",
        "inkcove_docs",
        "settings_list",
        "settings_update",
        "settings_reset",
        "kb_create",
        "folder_create",
        "path_rename",
    ] {
        assert!(
            SYSTEM_PROMPT.contains(name),
            "提示词没提到 {name}？抽取可能过时了"
        );
        assert!(
            crate::ai::tools::definitions::find(name).is_some(),
            "提示词点名了不存在的工具 {name}"
        );
    }
}

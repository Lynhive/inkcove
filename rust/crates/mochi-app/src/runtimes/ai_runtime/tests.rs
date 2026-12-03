use super::*;

#[test]
fn temporary_document_host_keeps_recovery_content_and_guards_open_edits() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let store = mochi_core::ai::temporary_documents::TemporaryDocumentStore::new(&root);
    let draft = store.write("session-a", None, "恢复稿", "旧投影").unwrap();
    let metadata = root
        .join(".mochi")
        .join("ai-drafts")
        .join(format!("{}.json", draft.id));
    let mut record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&metadata).unwrap()).unwrap();
    record["content"] = serde_json::json!("恢复副本完整内容");
    record["projectionPending"] = serde_json::json!(true);
    std::fs::write(&metadata, serde_json::to_vec(&record).unwrap()).unwrap();

    let unrelated = HostSnapshot {
        session_id: Some("session-a".into()),
        active_document: Some(ActiveDocument {
            id: "other".into(),
            title: "other.mc".into(),
            path: root.join("other.mc").to_string_lossy().into_owned(),
            is_dirty: true,
        }),
        active_text: Some("别的文档未保存文本".into()),
        ..Default::default()
    };
    let host = AppHost::new(
        &root,
        Arc::new(Mutex::new(unrelated)),
        Arc::new(AiPermissionService::new(&root)),
        || {},
    );
    let recovered = host.read_temporary_document(&draft.id).unwrap();
    assert_eq!(recovered["content"], "恢复副本完整内容");
    assert!(host
        .write_temporary_document(Some(&draft.id), "恢复稿", "继续写入")
        .is_ok());
    assert_eq!(
        store.read("session-a", &draft.id).unwrap().content,
        "继续写入"
    );

    let current = store.read("session-a", &draft.id).unwrap();
    let path = current.path.to_string_lossy().into_owned();
    let dirty = HostSnapshot {
        session_id: Some("session-a".into()),
        active_document: Some(ActiveDocument {
            id: path.clone(),
            title: "draft.mc".into(),
            path: path.clone(),
            is_dirty: true,
        }),
        active_text: Some("编辑器未保存版本".into()),
        ..Default::default()
    };
    let host = AppHost::new(
        &root,
        Arc::new(Mutex::new(dirty)),
        Arc::new(AiPermissionService::new(&root)),
        || {},
    );
    let read = host.read_temporary_document(&draft.id).unwrap();
    assert_eq!(read["content"], "编辑器未保存版本");
    let error = host
        .write_temporary_document(Some(&draft.id), "恢复稿", "不能覆盖")
        .unwrap_err();
    assert!(error.contains("未保存"));
    assert_eq!(
        store.read("session-a", &draft.id).unwrap().content,
        "继续写入"
    );

    let composing = HostSnapshot {
        session_id: Some("session-a".into()),
        composing_documents: vec![path.clone()],
        active_document: Some(ActiveDocument {
            id: path.clone(),
            title: "draft.mc".into(),
            path,
            is_dirty: false,
        }),
        ..Default::default()
    };
    let host = AppHost::new(
        &root,
        Arc::new(Mutex::new(composing)),
        Arc::new(AiPermissionService::new(&root)),
        || {},
    );
    assert!(host
        .read_temporary_document(&draft.id)
        .unwrap_err()
        .contains("输入法组合"));
    assert!(host
        .write_temporary_document(Some(&draft.id), "恢复稿", "不能覆盖")
        .unwrap_err()
        .contains("输入法组合"));
}

#[test]
fn only_current_explicit_images_enter_request() {
    use mochi_core::ai::session::{AiConversation, AiStoredMessage};
    let mut old = AiStoredMessage::new("user", "");
    old.set("images", serde_json::json!(["assets/private.png"]));
    let mut current = AiStoredMessage::new("user", "");
    current.set("images", serde_json::json!(["assets/current.png"]));
    let mut c = AiConversation {
        messages: vec![old, AiStoredMessage::new("assistant", "reply"), current],
        ..Default::default()
    };
    let m = messages_with_current_images(&c, vec!["data:image/png;base64,YQ==".into()]).unwrap();
    assert_eq!(m.len(), 3);
    assert_eq!(m[0].role, "user");
    assert!(m[0].images.is_empty());
    assert_eq!(m[2].images.len(), 1);
    c.messages
        .push(AiStoredMessage::new("assistant", "changed"));
    assert!(messages_with_current_images(&c, vec!["image".into()]).is_err());
}

#[test]
fn selected_agent_is_sent_to_model_and_unadvertised_write_is_rejected() {
    verify_scoped_model(true);
}
#[test]
fn broken_memory_database_does_not_interrupt_the_main_chat() {
    verify_scoped_model(false);
}
fn verify_scoped_model(healthy_memory: bool) {
    use std::io::{Read, Write};
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("Agent配置/Agents")).unwrap();
    std::fs::write(root.join("Agent配置/Agents/reader.md"),"---\nname: Reader\ntools: [file_read]\nmodel: scoped-model\nmaxTurns: 3\n---\nselected-agent-sentinel").unwrap();
    if healthy_memory {
        MemoryStore::open(&root)
            .unwrap()
            .write(mochi_core::memory::MemoryWriteInput {
                kind: Some(mochi_core::memory::MemoryKind::Pinned),
                title: "测试偏好".into(),
                content: "pinned-memory-sentinel".into(),
                ..Default::default()
            })
            .unwrap();
    } else {
        std::fs::create_dir_all(root.join(".mochi")).unwrap();
        std::fs::write(MemoryStore::db_path(&root), "broken-memory-sentinel").unwrap();
    }
    let target = root.join("must-not-exist.md");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let destination = target.to_string_lossy().into_owned();
    let server = std::thread::spawn(move || {
        let mut bodies = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        for turn in 0..2 {
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "model request timed out"
                        );
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(e) => panic!("{e}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            let body = loop {
                let mut buf = [0u8; 4096];
                let n = socket.read(&mut buf).unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&buf[..n]);
                assert!(bytes.len() < 1024 * 1024);
                if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&bytes[..end]);
                    let size = headers
                        .lines()
                        .find_map(|l| {
                            l.split_once(':')
                                .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                                .map(|(_, v)| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap();
                    if bytes.len() >= end + 4 + size {
                        break serde_json::from_slice::<serde_json::Value>(
                            &bytes[end + 4..end + 4 + size],
                        )
                        .unwrap();
                    }
                }
            };
            bodies.push(body);
            let message = if turn == 0 {
                serde_json::json!({"role":"assistant","content":"","tool_calls":[{"id":"forbidden","type":"function","function":{"name":"file_write","arguments":serde_json::json!({"path":destination,"content":"forbidden"}).to_string()}}]})
            } else {
                serde_json::json!({"role":"assistant","content":"scope verified"})
            };
            let response=serde_json::json!({"choices":[{"index":0,"message":message,"finish_reason":if turn==0{"tool_calls"}else{"stop"}}]}).to_string();
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",response.len(),response).unwrap();
        }
        bodies
    });
    let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
    let snapshot = Arc::new(Mutex::new(HostSnapshot {
        selected_agent_id: Some("reader".into()),
        edit_apply_mode: "auto".into(),
        ..Default::default()
    }));
    let host = Arc::new(AppHost::new(
        &root,
        snapshot,
        Arc::new(AiPermissionService::new(&root)),
        || {},
    ));
    let handle = spawn_run(
        &root,
        AiProvider {
            base_url: format!("http://{address}/v1"),
            model: "wrong-default".into(),
            stream: false,
            protocol: "openai-completions".into(),
            ..Default::default()
        },
        vec![AiMessage {
            role: "user".into(),
            content: Some("review only".into()),
            ..Default::default()
        }],
        host,
        settings,
        Arc::new(MetadataIndexService::new(&root)),
        Arc::new(GitService::new(&root)),
        || {},
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut done = false;
    while std::time::Instant::now() < deadline {
        match handle
            .rx
            .recv_timeout(std::time::Duration::from_millis(100))
        {
            Ok(RunEvent::Done { content, .. }) => {
                assert_eq!(content, "scope verified");
                done = true;
                break;
            }
            Ok(RunEvent::Failed(error)) => panic!("{error}"),
            _ => {}
        }
    }
    let bodies = server.join().unwrap();
    assert!(done);
    assert_eq!(bodies[0]["model"], "scoped-model");
    assert!(bodies[0]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .contains("selected-agent-sentinel"));
    assert_eq!(
        bodies[0]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("pinned-memory-sentinel"),
        healthy_memory
    );
    if !healthy_memory {
        assert_eq!(
            std::fs::read_to_string(MemoryStore::db_path(&root)).unwrap(),
            "broken-memory-sentinel"
        );
        assert!(bodies[0]["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("长期记忆暂不可用"));
        assert!(!bodies[0].to_string().contains("broken-memory-sentinel"));
    }
    let names = bodies[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names, ["file_read"]);
    assert!(bodies[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["role"] == "tool"
            && m["content"]
                .as_str()
                .is_some_and(|s| s.contains("当前 Agent 未启用工具"))));
    assert!(!target.exists());
    assert!(AgentInboxService::new(&root).list_pending().is_empty());
    drop(handle);
}

#[test]
fn failed_mcp_discovery_does_not_block_the_model_request() {
    use mochi_core::ai::permission::ActionPermissions;
    use std::io::{Read, Write};

    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("Agent配置/Agents")).unwrap();
    std::fs::create_dir_all(root.join("Agent配置/MCPs/broken")).unwrap();
    std::fs::write(
        root.join("Agent配置/Agents/reader.md"),
        "---\nname: Reader\ntools: [file_read]\nmcps: [broken]\nmodel: mcp-runtime-test\nmaxTurns: 1\n---\n只读审阅",
    )
    .unwrap();
    std::fs::write(
        root.join("Agent配置/MCPs/broken/MCP.md"),
        "---\nname: broken\ntransport: stdio\ncommand: mochi-command-that-does-not-exist\nenabled: true\n---\n",
    )
    .unwrap();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "model request timed out"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(error) => panic!("{error}"),
            }
        };
        // Windows 上接受的 socket 会继承非阻塞模式。mock 服务器
        // 读的是完整请求，所以用有界的阻塞读。
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut bytes = Vec::new();
        let body = loop {
            let mut chunk = [0_u8; 4096];
            let size = socket.read(&mut chunk).unwrap();
            assert!(size > 0);
            bytes.extend_from_slice(&chunk[..size]);
            let Some(headers_end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
                continue;
            };
            let headers = String::from_utf8_lossy(&bytes[..headers_end]);
            let content_length = headers
                .lines()
                .find_map(|line| {
                    line.split_once(':')
                        .filter(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                })
                .unwrap();
            if bytes.len() >= headers_end + 4 + content_length {
                break serde_json::from_slice::<serde_json::Value>(
                    &bytes[headers_end + 4..headers_end + 4 + content_length],
                )
                .unwrap();
            }
        };
        assert_eq!(body["model"], "mcp-runtime-test");
        let response = serde_json::json!({
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "模型继续完成"},
                "finish_reason": "stop"
            }]
        })
        .to_string();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response.len(),
            response
        )
        .unwrap();
        socket.flush().unwrap();
    });

    let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
    let snapshot = Arc::new(Mutex::new(HostSnapshot {
        selected_agent_id: Some("reader".into()),
        edit_apply_mode: "auto".into(),
        ..Default::default()
    }));
    let permissions = Arc::new(AiPermissionService::new(&root));
    let mut actions = ActionPermissions::default();
    actions.set(
        mochi_core::ai::permission::AiToolAction::ExecuteCommand,
        true,
    );
    actions.set(
        mochi_core::ai::permission::AiToolAction::NetworkAccess,
        true,
    );
    permissions.set_action_permissions(actions);
    let host = Arc::new(AppHost::new(&root, snapshot, permissions, || {}));
    let handle = spawn_run(
        &root,
        AiProvider {
            base_url: format!("http://{address}/v1"),
            model: "wrong-default".into(),
            stream: false,
            protocol: "openai-completions".into(),
            ..Default::default()
        },
        vec![AiMessage::new("user", "请继续")],
        host,
        settings,
        Arc::new(MetadataIndexService::new(&root)),
        Arc::new(GitService::new(&root)),
        || {},
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut saw_failure = false;
    let mut saw_continue = false;
    let mut done = false;
    while std::time::Instant::now() < deadline {
        match handle
            .rx
            .recv_timeout(std::time::Duration::from_millis(100))
        {
            Ok(RunEvent::Tool {
                name,
                ok: Some(false),
                summary: Some(summary),
            }) if name == "MCP 连接" => {
                saw_failure = summary.contains("MCP 进程启动失败");
            }
            Ok(RunEvent::Status(status)) if status.contains("继续请求 AI") => {
                saw_continue = true;
            }
            Ok(RunEvent::Done { content, .. }) => {
                assert_eq!(content, "模型继续完成");
                done = true;
                break;
            }
            Ok(RunEvent::Failed(error)) => panic!("{error}"),
            _ => {}
        }
    }
    assert!(
        saw_failure,
        "MCP failure should be surfaced as a tool event"
    );
    assert!(
        saw_continue,
        "the base AI request should continue after MCP failure"
    );
    assert!(done, "the model should receive a request after MCP failure");
    server.join().unwrap();
    drop(handle);
}

#[test]
fn conversation_round_trips_tool_protocol_without_internal_trace_or_orphans() {
    use mochi_core::ai::session::{AiConversation, AiStoredMessage};
    let mut call = AiStoredMessage::new("assistant", "");
    call.set("hidden", true.into());
    call.set("tool_calls",serde_json::json!([{"id":"c1","type":"function","function":{"name":"file_read","arguments":"{}"}},{"id":"missing","type":"function","function":{"name":"file_read","arguments":"{}"}}]));
    let mut result = AiStoredMessage::new("tool", "读取结果");
    result.set("tool_call_id", "c1".into());
    result.set("name", "file_read".into());
    result.set("hidden", true.into());
    let mut trace = AiStoredMessage::new("assistant", "内部轨迹");
    trace.set("hidden", true.into());
    let mut orphan = AiStoredMessage::new("tool", "孤立回执");
    orphan.set("tool_call_id", "orphan".into());
    let c = AiConversation {
        id: "c".into(),
        title: "测试".into(),
        created_at: 0,
        updated_at: 0,
        messages: vec![
            AiStoredMessage::new("user", "读取文件"),
            call,
            result,
            trace,
            orphan,
            AiStoredMessage::new("assistant", "已读取"),
        ],
    };
    let messages = conversation_messages(&c);
    assert_eq!(
        messages.iter().map(|m| m.role.as_str()).collect::<Vec<_>>(),
        ["user", "assistant", "tool", "assistant"]
    );
    assert_eq!(messages[1].tool_calls.as_ref().unwrap().len(), 1);
    assert_eq!(messages[2].tool_call_id.as_deref(), Some("c1"));
}

#[test]
fn a_provider_needs_at_least_a_base_url_and_a_model() {
    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    let settings = SettingsService::new(Some(dir.join("settings.json")));
    assert!(load_provider(&settings).is_none());
    settings.set(KEY_BASE_URL, "https://api.example.com/v1");
    assert!(load_provider(&settings).is_none(), "还缺 model");
    settings.set(KEY_MODEL, "gpt-4o-mini");
    let p = load_provider(&settings).expect("配齐了");
    assert_eq!(p.model, "gpt-4o-mini");
    assert!(p.stream);
    assert_eq!(p.name, "默认");
}

#[test]
fn the_host_reads_ui_state_through_the_snapshot() {
    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    let snapshot = Arc::new(Mutex::new(HostSnapshot::default()));
    let permissions = Arc::new(AiPermissionService::new(&dir));
    let runtime_settings = Arc::new(SettingsService::new(Some(dir.join("settings.json"))));
    permissions
        .save_permissions(vec![mochi_core::domain::AiFolderPermission {
            path: "/".into(),
            level: "suggest".into(),
            inherited: None,
        }])
        .unwrap();
    let host = AppHost::new(&dir, Arc::clone(&snapshot), permissions, || {})
        .with_runtime_settings(Arc::clone(&runtime_settings));
    assert!(host.selected_knowledge_base().is_none());
    snapshot.lock().unwrap().selected_knowledge_base = Some(dir.join("知识库"));
    snapshot.lock().unwrap().session_id = Some("s1".into());
    assert_eq!(host.selected_knowledge_base(), Some(dir.join("知识库")));
    assert_eq!(host.active_session_id(), Some("s1".into()));
    assert!(
        host.should_propose(&dir.join("note.md").to_string_lossy()),
        "默认改动必须生成提案"
    );
    snapshot.lock().unwrap().edit_apply_mode = "auto".into();
    assert!(
        !host.should_propose(&dir.join("note.md").to_string_lossy()),
        "用户确认自动执行后，suggest 路径不能再次生成审批"
    );
    runtime_settings.set("app.ai.editApplyMode", "approve");
    assert!(
        host.should_propose(&dir.join("note.md").to_string_lossy()),
        "持久化的批准模式应覆盖快照"
    );
    runtime_settings.set("app.ai.editApplyMode", "auto");
    assert!(
        !host.should_propose(&dir.join("note.md").to_string_lossy()),
        "运行时必须读取共享设置中的自动执行模式"
    );
}

#[test]
fn automatic_mode_applies_one_base_batch_under_suggest_and_still_blocks_readonly() {
    use mochi_core::ai::models::{AiToolCall, AiToolFunction};
    use mochi_core::ai::permission::AiPermissionLevel;
    use mochi_core::ai::tools::base_tools::BaseToolExecutor;
    use mochi_core::ai::tools::ToolRegistry;

    const SOURCE: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/fixtures/base-v1.mcb"
    ));
    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    let path = dir.join("记录.mcb");
    std::fs::write(&path, SOURCE).unwrap();
    let settings = Arc::new(SettingsService::new(Some(dir.join("settings.json"))));
    settings.set("app.ai.editApplyMode", "auto");
    let permissions = Arc::new(AiPermissionService::new(&dir));
    permissions
        .save_permissions(vec![mochi_core::domain::AiFolderPermission {
            path: "/".into(),
            level: "suggest".into(),
            inherited: None,
        }])
        .unwrap();
    let mut browsed = crate::ui::base_view::State::parse(SOURCE.into()).unwrap();
    browsed.document.active_table_id = Some("table_secondary".into());
    assert!(
        !browsed.has_unsaved_changes(),
        "table navigation must not disable auto mode"
    );
    let snapshot = Arc::new(Mutex::new(HostSnapshot {
        edit_apply_mode: "auto".into(),
        active_document: Some(ActiveDocument {
            id: "base".into(),
            title: "记录".into(),
            path: path.to_string_lossy().into_owned(),
            is_dirty: browsed.has_unsaved_changes(),
        }),
        ..Default::default()
    }));
    let host = Arc::new(
        AppHost::new(&dir, snapshot, Arc::clone(&permissions), || {})
            .with_runtime_settings(settings),
    );
    let registry = ToolRegistry::new(Arc::clone(&permissions))
        .with(Arc::new(BaseToolExecutor::new(host.clone())));
    let call = |record_ids: &[&str]| AiToolCall {
        id: "batch".into(),
        kind: "function".into(),
        function: AiToolFunction {
            name: "base_create_records".into(),
            arguments: serde_json::json!({
                "tableId": "table_secondary",
                "records": record_ids
                    .iter()
                    .map(|id| serde_json::json!({"recordId": id, "values": {"name": id}}))
                    .collect::<Vec<_>>()
            })
            .to_string(),
        },
    };

    let applied: serde_json::Value =
        serde_json::from_str(&registry.execute(&call(&["auto_a", "auto_b"]))).unwrap();
    assert_eq!(applied["ok"], true, "{applied}");
    assert_eq!(applied["data"]["applied"], true, "{applied}");
    assert_eq!(
        mochi_core::base::parse_base_document(&std::fs::read_to_string(&path).unwrap())
            .unwrap()
            .tables[1]
            .records
            .len(),
        2
    );
    assert!(host.inbox.list_pending().is_empty());

    permissions
        .set_folder_permission(&path.to_string_lossy(), AiPermissionLevel::ReadOnly)
        .unwrap();
    let before = std::fs::read_to_string(&path).unwrap();
    let denied: serde_json::Value =
        serde_json::from_str(&registry.execute(&call(&["blocked_a", "blocked_b"]))).unwrap();
    assert_eq!(denied["ok"], false, "{denied}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn a_proposal_lands_in_the_agent_inbox_as_pending() {
    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    let notified = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let n = Arc::clone(&notified);
    let host = AppHost::new(
        &dir,
        Arc::new(Mutex::new(HostSnapshot::default())),
        Arc::new(AiPermissionService::new(&dir)),
        move || {
            n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        },
    );
    let out = host
        .submit_proposal(PendingFileOperation {
            kind: "write".into(),
            path: dir.join("a.md").to_string_lossy().into_owned(),
            new_path: None,
            title: "写入 a.md".into(),
            summary: "新建 a.md".into(),
            content: Some("# a".into()),
            previous_content: None,
            entries: Vec::new(),
            reason: "permission-suggest".into(),
        })
        .unwrap();
    assert_eq!(out["status"], "pending");
    let pending = AgentInboxService::new(&dir).list_pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].title(), "写入 a.md");
    assert_eq!(pending[0].task_name(), Some("AI 助手"));
    assert_eq!(
        notified.load(std::sync::atomic::Ordering::Relaxed),
        1,
        "提案落盘后要叫 UI 刷新"
    );
}

#[test]
fn a_range_edit_with_stale_conversion_backup_returns_a_pending_edit() {
    use mochi_core::ai::tools::host::ToolHost;
    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    let path = dir.join("note.md");
    std::fs::write(&path, "第一行\n第二行\n").unwrap();
    std::fs::write(
        mochi_core::document_blocks::conversion_backup_path(&path),
        "转换前内容\n",
    )
    .unwrap();
    let snapshot = Arc::new(Mutex::new(HostSnapshot {
        active_document: Some(ActiveDocument {
            id: "tab".into(),
            title: "note.md".into(),
            path: path.to_string_lossy().into_owned(),
            is_dirty: false,
        }),
        active_text: Some("第一行\n第二行\n".into()),
        ..Default::default()
    }));
    let host = AppHost::new(
        &dir,
        snapshot,
        Arc::new(AiPermissionService::new(&dir)),
        || {},
    );
    let edit = mochi_core::document_range::PendingDocumentEdit {
        id: "edit-1".into(),
        path: path.to_string_lossy().into_owned(),
        title: Some("note.md".into()),
        start_line: 2,
        end_line: 2,
        old_text: "第二行".into(),
        new_text: "替换行".into(),
        summary: "替换第二行".into(),
        original_hash: mochi_core::document_range::hash_text("第二行"),
        status: "pending".into(),
        error: None,
        preserve_replacement_endings: false,
        exact_replacements: Vec::new(),
    };
    let out = host.propose_document_edit(edit).unwrap();
    assert_eq!(out["status"], "pending");
    assert_eq!(out["pendingEdit"]["id"], "edit-1");
    let inbox_id = out["pendingEdit"]["inboxId"].as_str().unwrap();
    assert_eq!(out["inboxId"].as_str(), Some(inbox_id));
    let pending = AgentInboxService::new(&dir).list_pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].to_value()["operation"]["documentEdit"]["startLine"],
        2
    );
    assert_eq!(pending[0].previous_content(), Some("第一行\n第二行\n"));
    assert!(!path.exists() || std::fs::read_to_string(&path).unwrap() == "第一行\n第二行\n");
}

#[test]
fn automatic_mode_applies_clean_range_edits_sequentially_under_suggest_and_still_blocks_readonly() {
    use mochi_core::ai::models::{AiToolCall, AiToolFunction};
    use mochi_core::ai::permission::AiPermissionLevel;
    use mochi_core::ai::tools::range_edit_tools::RangeEditToolExecutor;
    use mochi_core::ai::tools::ToolRegistry;

    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    let path = dir.join("note.md");
    let path_text = path.to_string_lossy().into_owned();
    let source = "标题\n第一行\n第二行\n第三行\n";
    std::fs::write(&path, source).unwrap();
    let other_path = dir.join("other.md");
    let other_path_text = other_path.to_string_lossy().into_owned();
    let other_source = "旁支一\n旁支二\n";
    std::fs::write(&other_path, other_source).unwrap();
    std::fs::write(
        mochi_core::document_blocks::conversion_backup_path(&path),
        "转换前内容\n",
    )
    .unwrap();
    let settings = Arc::new(SettingsService::new(Some(dir.join("settings.json"))));
    settings.set("app.ai.editApplyMode", "auto");
    let permissions = Arc::new(AiPermissionService::new(&dir));
    permissions
        .save_permissions(vec![mochi_core::domain::AiFolderPermission {
            path: dir.to_string_lossy().into_owned(),
            level: "suggest".into(),
            inherited: None,
        }])
        .unwrap();
    let snapshot = Arc::new(Mutex::new(HostSnapshot {
        edit_apply_mode: "auto".into(),
        active_document: Some(ActiveDocument {
            id: "tab".into(),
            title: "note.md".into(),
            path: path_text.clone(),
            is_dirty: false,
        }),
        active_text: Some(source.into()),
        buffered_documents: vec![BufferedDocument {
            document: ActiveDocument {
                id: "other-tab".into(),
                title: "other.md".into(),
                path: other_path_text.clone(),
                is_dirty: false,
            },
            text: other_source.into(),
        }],
        ..Default::default()
    }));
    let host = Arc::new(
        AppHost::new(&dir, snapshot.clone(), permissions.clone(), || {})
            .with_runtime_settings(settings),
    );
    let registry = ToolRegistry::new(permissions.clone())
        .with(Arc::new(RangeEditToolExecutor::new(host.clone())));
    let call = |id: &str, target: &str, start_line: i64, replacement: &str| {
        let current = std::fs::read_to_string(target).unwrap();
        let old_text = mochi_core::document_range::line_range_text(
            &current,
            start_line as usize,
            start_line as usize,
        );
        AiToolCall {
            id: id.into(),
            kind: "function".into(),
            function: AiToolFunction {
                name: "document_range_propose_edit".into(),
                arguments: serde_json::json!({
                    "path": target,
                    "startLine": start_line,
                    "endLine": start_line,
                    "oldText": old_text,
                    "replacement": replacement,
                })
                .to_string(),
            },
        }
    };

    for (id, line, replacement) in [("first", 2, "第一行已更新"), ("second", 3, "第二行已更新")]
    {
        let result: serde_json::Value =
            serde_json::from_str(&registry.execute(&call(id, &path_text, line, replacement)))
                .unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["data"]["status"], "applied", "{result}");
        assert_eq!(result["data"]["applied"], true, "{result}");
    }
    let expected = "标题\n第一行已更新\n第二行已更新\n第三行\n";
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    assert_eq!(
        snapshot.lock().unwrap().active_text.as_deref(),
        Some(expected)
    );
    assert!(AgentInboxService::new(&dir).list_pending().is_empty());

    for (id, line, replacement) in [
        ("buffer-first", 1, "旁支一已更新"),
        ("buffer-second", 2, "旁支二已更新"),
    ] {
        let result: serde_json::Value =
            serde_json::from_str(&registry.execute(&call(id, &other_path_text, line, replacement)))
                .unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["data"]["applied"], true, "{result}");
    }
    let other_expected = "旁支一已更新\n旁支二已更新\n";
    assert_eq!(
        std::fs::read_to_string(&other_path).unwrap(),
        other_expected
    );
    assert_eq!(
        snapshot.lock().unwrap().buffered_documents[0].text,
        other_expected
    );

    permissions
        .set_folder_permission(&path_text, AiPermissionLevel::ReadOnly)
        .unwrap();
    let denied: serde_json::Value =
        serde_json::from_str(&registry.execute(&call("readonly", &path_text, 1, "不可写入")))
            .unwrap();
    assert_eq!(denied["ok"], false, "{denied}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    assert!(AgentInboxService::new(&dir).list_pending().is_empty());
}

#[test]
fn automatic_large_rewrite_and_snapshot_restore_do_not_request_approval() {
    use mochi_core::ai::tools::host::ToolHost;
    use mochi_core::ai::tools::{ToolArgs, ToolExecutor};
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let path = root.join("note.md");
    let source = (0..126)
        .map(|i| format!("{i}: A long original article paragraph.\r\n"))
        .collect::<String>();
    std::fs::write(&path, &source).unwrap();
    let snapshot = Arc::new(Mutex::new(HostSnapshot {
        edit_apply_mode: "auto".into(),
        ..Default::default()
    }));
    let host = Arc::new(AppHost::new(
        &root,
        snapshot,
        Arc::new(AiPermissionService::new(&root)),
        || {},
    ));
    let replacement = "A concise version.";
    let normalized = mochi_core::document_range::normalize_text(&source);
    let result = host
        .propose_document_edit(mochi_core::document_range::PendingDocumentEdit {
            id: "large-rewrite".into(),
            path: path.to_string_lossy().into_owned(),
            title: None,
            start_line: 1,
            end_line: mochi_core::document_range::line_count(&source),
            old_text: normalized.clone(),
            original_hash: mochi_core::document_range::hash_text(&normalized),
            new_text: replacement.into(),
            summary: "按请求精简全文".into(),
            status: "pending".into(),
            error: None,
            preserve_replacement_endings: false,
            exact_replacements: Vec::new(),
        })
        .unwrap();
    assert_eq!(result["applied"], true, "{result}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), replacement);
    assert!(AgentInboxService::new(&root).list_pending().is_empty());
    let backup_id = result["backup"]["id"].as_str().unwrap();
    let recovery =
        mochi_core::ai::tools::document_backup_tools::DocumentBackupToolExecutor::new(host);
    let listed = recovery
        .call(
            "document_backup_list",
            &ToolArgs::from_value(serde_json::json!({"path":"note.md"})),
        )
        .unwrap();
    assert_eq!(listed["count"], 1);
    let restored = recovery
        .call(
            "document_backup_restore",
            &ToolArgs::from_value(serde_json::json!({
                "path":"note.md", "snapshotId":backup_id,
                "originalHash":mochi_core::document_range::hash_text(replacement)
            })),
        )
        .unwrap();
    assert_eq!(restored["applied"], true, "{restored}");
    assert_eq!(std::fs::read(&path).unwrap(), source.as_bytes());
    assert!(AgentInboxService::new(&root).list_pending().is_empty());
}

#[test]
fn automatic_exact_replacements_replay_on_crlf_disk_from_normalized_editor_buffer() {
    use mochi_core::ai::models::{AiToolCall, AiToolFunction};
    use mochi_core::ai::tools::range_edit_tools::RangeEditToolExecutor;
    use mochi_core::ai::tools::ToolRegistry;

    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let path = root.join("note.md");
    let path_text = path.to_string_lossy().into_owned();
    let disk_source = "# 资源\r\n[图片](./assets/a.png)\r\n尾注\r\n";
    let editor_source = mochi_core::document_range::normalize_text(disk_source);
    std::fs::write(&path, disk_source).unwrap();

    let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
    settings.set("app.ai.editApplyMode", "auto");
    let permissions = Arc::new(AiPermissionService::new(&root));
    permissions
        .save_permissions(vec![mochi_core::domain::AiFolderPermission {
            path: root.to_string_lossy().into_owned(),
            level: "suggest".into(),
            inherited: None,
        }])
        .unwrap();
    let snapshot = Arc::new(Mutex::new(HostSnapshot {
        edit_apply_mode: "auto".into(),
        active_document: Some(ActiveDocument {
            id: "tab".into(),
            title: "note.md".into(),
            path: path_text.clone(),
            is_dirty: false,
        }),
        active_text: Some(editor_source.clone()),
        ..Default::default()
    }));
    let host = Arc::new(
        AppHost::new(&root, snapshot.clone(), permissions.clone(), || {})
            .with_runtime_settings(settings),
    );
    let registry = ToolRegistry::new(permissions).with(Arc::new(RangeEditToolExecutor::new(host)));
    let call = AiToolCall {
        id: "exact-eol".into(),
        kind: "function".into(),
        function: AiToolFunction {
            name: "document_range_propose_edit".into(),
            arguments: serde_json::json!({
                "path": path_text,
                "summary": "转换图片链接",
                "originalHash": mochi_core::document_range::hash_text(&editor_source),
                "replacements": [{
                    "oldText": "](./assets/",
                    "replacement": "](inkcove://open?path=assets%2F"
                }]
            })
            .to_string(),
        },
    };
    let result: serde_json::Value = serde_json::from_str(&registry.execute(&call)).unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["data"]["status"], "applied", "{result}");
    assert_eq!(result["data"]["applied"], true, "{result}");
    let expected_disk = "# 资源\r\n[图片](inkcove://open?path=assets%2Fa.png)\r\n尾注\r\n";
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected_disk);
    assert_eq!(
        snapshot.lock().unwrap().active_text.as_deref(),
        Some(expected_disk)
    );
}

#[test]
fn automatic_range_edits_keep_unsaved_and_composing_buffers_pending() {
    use mochi_core::ai::models::{AiToolCall, AiToolFunction};
    use mochi_core::ai::tools::range_edit_tools::RangeEditToolExecutor;
    use mochi_core::ai::tools::ToolRegistry;

    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    let settings = Arc::new(SettingsService::new(Some(dir.join("settings.json"))));
    settings.set("app.ai.editApplyMode", "auto");
    let permissions = Arc::new(AiPermissionService::new(&dir));
    permissions
        .save_permissions(vec![mochi_core::domain::AiFolderPermission {
            path: dir.to_string_lossy().into_owned(),
            level: "suggest".into(),
            inherited: None,
        }])
        .unwrap();
    let cases = [
        ("dirty.md", true, false, "本地未保存内容"),
        ("composing.md", false, true, "输入法组合内容"),
    ];
    for (name, dirty, composing, buffer_text) in cases {
        let path = dir.join(name);
        let path_text = path.to_string_lossy().into_owned();
        let disk_source = "第一行\n第二行\n";
        let buffered_source = format!("第一行\n{buffer_text}\n");
        std::fs::write(&path, disk_source).unwrap();
        let snapshot = Arc::new(Mutex::new(HostSnapshot {
            edit_apply_mode: "auto".into(),
            active_document: Some(ActiveDocument {
                id: name.into(),
                title: name.into(),
                path: path_text.clone(),
                is_dirty: dirty,
            }),
            active_text: Some(buffered_source.clone()),
            composing_documents: if composing {
                vec![path_text.clone()]
            } else {
                Vec::new()
            },
            ..Default::default()
        }));
        let host = Arc::new(
            AppHost::new(&dir, snapshot, permissions.clone(), || {})
                .with_runtime_settings(settings.clone()),
        );
        let registry =
            ToolRegistry::new(permissions.clone()).with(Arc::new(RangeEditToolExecutor::new(host)));
        let call = AiToolCall {
            id: name.into(),
            kind: "function".into(),
            function: AiToolFunction {
                name: "document_range_propose_edit".into(),
                arguments: serde_json::json!({
                    "path": path_text,
                    "startLine": 2,
                    "endLine": 2,
                    "oldText": buffer_text,
                    "replacement": "AI修改",
                })
                .to_string(),
            },
        };
        let result: serde_json::Value = serde_json::from_str(&registry.execute(&call)).unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["data"]["status"], "pending", "{result}");
        assert!(result["data"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("未保存或输入法组合"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), disk_source);
    }
    let pending = AgentInboxService::new(&dir).list_pending();
    assert_eq!(pending.len(), 2);
    assert!(pending.iter().all(|entry| {
        entry.to_value()["operation"]["reason"] == "document-range-unsaved-buffer"
    }));
}

#[test]
fn a_range_edit_with_stale_hash_never_enqueues_a_write() {
    use mochi_core::ai::tools::host::ToolHost;
    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    let path = dir.join("note.md");
    let source = "第一行\n已被修改的第二行\n";
    std::fs::write(&path, source).unwrap();
    let host = AppHost::new(
        &dir,
        Arc::new(Mutex::new(HostSnapshot::default())),
        Arc::new(AiPermissionService::new(&dir)),
        || {},
    );
    let edit = mochi_core::document_range::PendingDocumentEdit {
        id: "stale-edit".into(),
        path: path.to_string_lossy().into_owned(),
        title: Some("note.md".into()),
        start_line: 2,
        end_line: 2,
        old_text: "原来的第二行".into(),
        new_text: "替换行".into(),
        summary: "不应写入".into(),
        original_hash: mochi_core::document_range::hash_text("原来的第二行"),
        status: "pending".into(),
        error: None,
        preserve_replacement_endings: false,
        exact_replacements: Vec::new(),
    };
    let error = host.propose_document_edit(edit).unwrap_err();
    assert!(error.contains("原文已变化"), "{error}");
    assert!(AgentInboxService::new(&dir).list_pending().is_empty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
}

#[test]
fn auto_mode_cannot_route_persisted_blocks_through_file_or_range_tools() {
    use mochi_core::ai::models::{AiToolCall, AiToolFunction};
    use mochi_core::ai::tools::core::CoreToolExecutor;
    use mochi_core::ai::tools::host::ToolHost;
    use mochi_core::ai::tools::range_edit_tools::RangeEditToolExecutor;
    use mochi_core::ai::tools::ToolRegistry;

    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    let path = dir.join("note.md");
    // 保留一个块标记和一个新插入的无标记块。即使文档只转换了一部分、
    // `has_persisted_ids()` 因此为 false，整文件工具也必须继续被拦。
    let source =
        "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->\n第一块。\n\n第二块。\n";
    std::fs::write(&path, source).unwrap();
    let snapshot = Arc::new(Mutex::new(HostSnapshot {
        edit_apply_mode: "auto".into(),
        active_document: Some(ActiveDocument {
            id: "tab-1".into(),
            title: "note.md".into(),
            path: path.to_string_lossy().into_owned(),
            is_dirty: false,
        }),
        active_text: Some(source.to_owned()),
        ..Default::default()
    }));
    let permissions = Arc::new(AiPermissionService::new(&dir));
    let host = Arc::new(AppHost::new(&dir, snapshot, permissions.clone(), || {}));
    assert!(host.should_propose(&path.to_string_lossy()));
    let registry = ToolRegistry::new(permissions)
        .with(Arc::new(CoreToolExecutor::new(host.clone())))
        .with(Arc::new(RangeEditToolExecutor::new(host.clone())));

    let call = |name: &str, args: serde_json::Value| AiToolCall {
        id: format!("call-{name}"),
        kind: "function".into(),
        function: AiToolFunction {
            name: name.into(),
            arguments: args.to_string(),
        },
    };
    let file_result: serde_json::Value = serde_json::from_str(&registry.execute(&call(
        "file_write",
        serde_json::json!({
            "path": path.to_string_lossy(),
            "mode": "overwrite",
            "content": "整篇覆盖不应发生"
        }),
    )))
    .unwrap();
    assert_eq!(file_result["ok"], false, "{file_result}");
    assert!(file_result["error"]
        .as_str()
        .unwrap_or_default()
        .contains("遗留 mochi:block"));

    let range_result: serde_json::Value = serde_json::from_str(&registry.execute(&call(
        "document_range_propose_edit",
        serde_json::json!({
            "path": path.to_string_lossy(),
            "startLine": 1,
            "endLine": 1,
            "oldText": "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->",
            "replacement": "行工具绕过不应发生"
        }),
    )))
    .unwrap();
    assert_eq!(range_result["ok"], false, "{range_result}");
    assert!(range_result["error"]
        .as_str()
        .unwrap_or_default()
        .contains("遗留 mochi:block"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    assert!(AgentInboxService::new(&dir).list_pending().is_empty());
}

#[test]
fn malformed_marker_blocks_auto_overwrite_but_stale_backup_does_not() {
    use mochi_core::ai::models::{AiToolCall, AiToolFunction};
    use mochi_core::ai::tools::core::CoreToolExecutor;
    use mochi_core::ai::tools::ToolRegistry;

    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();
    let path = dir.join("note.md");
    let path_text = path.to_string_lossy().into_owned();
    let malformed = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001\n损坏的块\n";
    std::fs::write(&path, malformed).unwrap();
    let snapshot = Arc::new(Mutex::new(HostSnapshot {
        edit_apply_mode: "auto".into(),
        active_document: Some(ActiveDocument {
            id: "tab-1".into(),
            title: "note.md".into(),
            path: path_text.clone(),
            is_dirty: false,
        }),
        active_text: Some(malformed.to_owned()),
        ..Default::default()
    }));
    let permissions = Arc::new(AiPermissionService::new(&dir));
    let host = Arc::new(AppHost::new(
        &dir,
        snapshot.clone(),
        permissions.clone(),
        || {},
    ));
    assert!(!host.has_persisted_blocks(&dir.join("new-document.md").to_string_lossy()));
    let registry =
        ToolRegistry::new(permissions).with(Arc::new(CoreToolExecutor::new(host.clone())));
    let call = |content: &str| AiToolCall {
        id: "malformed-file-write".into(),
        kind: "function".into(),
        function: AiToolFunction {
            name: "file_write".into(),
            arguments: serde_json::json!({
                "path": path_text.clone(),
                "mode": "overwrite",
                "content": content,
            })
            .to_string(),
        },
    };
    let malformed_result: serde_json::Value =
        serde_json::from_str(&registry.execute(&call("损坏文档也不能整篇覆盖"))).unwrap();
    assert_eq!(malformed_result["ok"], false, "{malformed_result}");
    assert!(malformed_result["error"]
        .as_str()
        .unwrap_or_default()
        .contains("遗留 mochi:block"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), malformed);

    // 当前源码没有块标记时，遗留转换备份不应阻止正常写入。
    let plain = "当前正文没有 marker\n";
    std::fs::write(&path, plain).unwrap();
    std::fs::write(
        mochi_core::document_blocks::conversion_backup_path(&path),
        "转换前正文\n",
    )
    .unwrap();
    snapshot.lock().unwrap().active_text = Some(plain.to_owned());
    assert!(!host.has_persisted_blocks(&path_text));
    let backup_result: serde_json::Value =
        serde_json::from_str(&registry.execute(&call("允许覆盖干净文档"))).unwrap();
    assert_eq!(backup_result["ok"], true, "{backup_result}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "允许覆盖干净文档");
}

#[test]
fn dirty_host_queues_each_block_edit_as_an_independent_inbox_entry() {
    use mochi_core::ai::tools::host::ToolHost;

    let dir_dir = tempfile::tempdir().unwrap();
    let dir = dir_dir.path().to_path_buf();

    let path = dir.join("note.md");
    // 编辑器缓冲是含持久化 ID 的源码，磁盘上的文件则刻意是旧的。
    // 宿主的每次读取都必须用脏缓冲。
    let disk_source = "磁盘上的旧内容\n";
    std::fs::write(&path, disk_source).unwrap();
    let dirty_source =
        mochi_core::document_blocks::prepare_conversion(&path, "第一块。\n\n第二块。\n")
            .unwrap()
            .converted_source;
    let snapshot = Arc::new(Mutex::new(HostSnapshot {
        active_document: Some(ActiveDocument {
            id: "tab-1".into(),
            title: "note.md".into(),
            path: path.to_string_lossy().into_owned(),
            is_dirty: true,
        }),
        active_text: Some(dirty_source.clone()),
        ..Default::default()
    }));
    let host = AppHost::new(
        &dir,
        snapshot,
        Arc::new(AiPermissionService::new(&dir)),
        || {},
    );

    let path_text = path.to_string_lossy().into_owned();
    let listed = host.list_document_blocks(&path_text).unwrap();
    assert_eq!(listed["hasPersistedIds"], true);
    assert_eq!(listed["needsConversion"], false);
    let blocks = listed["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), 2);

    let proposal_for = |block: &serde_json::Value, replacement: &str| BlockEditProposal {
        block_id: block["blockId"].as_str().unwrap().into(),
        original_hash: block["originalHash"].as_str().unwrap().into(),
        old_text: block["text"].as_str().unwrap().into(),
        new_text: replacement.into(),
        path: path_text.clone(),
        summary: format!("修改 {}", block["blockId"].as_str().unwrap()),
    };
    let first = proposal_for(&blocks[0], "第一块（建议）");
    let second = proposal_for(&blocks[1], "第二块（建议）");

    // 真实的 AppHost 每次宿主调用持久化一条收件箱条目，
    // 且绝不写活动缓冲或过期文件。
    let first_result = host.propose_block_edit(first.clone()).unwrap();
    let second_result = host.propose_block_edit(second.clone()).unwrap();
    assert_eq!(first_result["status"], "pending");
    assert_eq!(second_result["status"], "pending");
    assert_ne!(first_result["inboxId"], second_result["inboxId"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), disk_source);

    let inbox = AgentInboxService::new(&dir);
    let pending = inbox.list_pending();
    assert_eq!(pending.len(), 2);
    for (entry, expected) in pending.iter().zip([first, second]) {
        assert_eq!(entry.kind(), "block-edit");
        assert_eq!(entry.path(), path_text);
        let operation = entry.to_value()["operation"].clone();
        assert_eq!(operation["status"], "pending");
        assert_eq!(operation["kind"], "block-edit");
        assert_eq!(operation["blockEdit"]["blockId"], expected.block_id);
        assert_eq!(
            operation["blockEdit"]["originalHash"],
            expected.original_hash
        );
        assert_eq!(operation["blockEdit"]["oldText"], expected.old_text);
        assert_eq!(operation["blockEdit"]["newText"], expected.new_text);
        assert_eq!(operation["blockEdit"]["path"], expected.path);
        assert_eq!(operation["blockId"], operation["blockEdit"]["blockId"]);
    }

    // 处理一条后，另一条必须仍可独立审批；
    // 重启后的服务从磁盘读到同样的待处理状态。
    let rejected_id = pending[0].id().to_owned();
    inbox.resolve(&rejected_id, "rejected", None).unwrap();
    let after_restart = AgentInboxService::new(&dir).list_pending();
    assert_eq!(after_restart.len(), 1);
    assert_ne!(after_restart[0].id(), rejected_id);
    assert_eq!(after_restart[0].kind(), "block-edit");
    assert_eq!(after_restart[0].status(), "pending");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), disk_source);
}

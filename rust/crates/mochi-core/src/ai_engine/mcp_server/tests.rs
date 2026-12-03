use super::*;
use crate::ai::agent_inbox::AgentInboxService;
use crate::ai::permission::{AiPermissionLevel, AiPermissionService};
use crate::document_range::{apply_document_edit, PendingDocumentEdit};
use serde_json::{json, Value};

fn temp_dir(tag: &str) -> crate::test_support::TempWorkspace {
    crate::test_support::TempWorkspace::tagged("inkcove-mcp-test", tag)
}

fn call_mcp_tool(server: &McpServer, tool: &str, args: Value) -> Result<String, String> {
    let req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": tool,
            "arguments": args
        }
    });
    let raw = server
        .handle_line(&req.to_string())
        .expect("JSON-RPC response expected");
    let parsed: Value = serde_json::from_str(&raw).unwrap();
    if let Some(err) = parsed.get("error") {
        Err(err["message"].as_str().unwrap_or_default().to_string())
    } else {
        Ok(parsed["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string())
    }
}

#[test]
fn advertises_inkcove_tools_and_accepts_legacy_tool_names() {
    let workspace = temp_dir("advertise");
    let server = McpServer::new(workspace.as_path());
    let initialized = server.dispatch("initialize", &json!({})).unwrap();
    assert_eq!(initialized["serverInfo"]["name"], "inkcove-mcp");
    let listed = server.dispatch("tools/list", &json!({})).unwrap();
    let expected = [
        "search_notes",
        "read_note",
        "propose_write",
        "propose_patch",
        "create_todo",
    ];
    assert_eq!(listed["tools"].as_array().unwrap().len(), expected.len());
    for (tool, suffix) in listed["tools"].as_array().unwrap().iter().zip(expected) {
        let canonical = format!("inkcove_{suffix}");
        assert_eq!(tool["name"], canonical);
        assert_eq!(
            call_mcp_tool(&server, &canonical, json!({})),
            call_mcp_tool(&server, &format!("mochi_{suffix}"), json!({})),
            "legacy alias must follow the same validation and execution path"
        );
    }
}

#[test]
fn propose_write_lands_in_agent_inbox_for_new_and_existing_notes() {
    let ws = temp_dir("propose-write");
    let existing = ws.join("notes").join("daily.md");
    std::fs::create_dir_all(existing.parent().unwrap()).unwrap();
    std::fs::write(&existing, "# 旧标题\n原始内容\n").unwrap();

    let server = McpServer::new(ws.as_path());

    // 1. 新建文档提案 -> kind: "write", previousContent: None
    let msg_new = call_mcp_tool(
        &server,
        "inkcove_propose_write",
        json!({
            "path": "notes/roadmap.md",
            "content": "# 路线图\n- 里程碑 A\n",
            "reason": "整理外部架构草案"
        }),
    )
    .expect("new file proposal should succeed");
    assert!(msg_new.contains(".mochi/ai-agent/inbox.json"));
    assert!(!ws.join("notes/roadmap.md").exists(), "审批前严禁直接落盘");
    assert!(
        !ws.join(".mochi/approvals/pending").exists(),
        "提案不应写入已停用的 .mochi/approvals/pending 目录"
    );

    // 2. 覆盖既有文档提案 -> kind: "overwrite", previousContent: Some(...)
    let msg_overwrite = call_mcp_tool(
        &server,
        "inkcove_propose_write",
        json!({
            "path": "notes/daily.md",
            "content": "# 新标题\n更新内容\n",
            "reason": "同步外部会议纪要"
        }),
    )
    .expect("overwrite proposal should succeed");
    assert!(msg_overwrite.contains("overwrite"));
    assert_eq!(
        std::fs::read_to_string(&existing).unwrap(),
        "# 旧标题\n原始内容\n"
    );

    let pending = AgentInboxService::new(&ws).list_pending();
    assert_eq!(pending.len(), 2);

    let first = pending[0].to_value();
    assert_eq!(first["operation"]["kind"], "write");
    assert!(first["operation"].get("previousContent").is_none());
    assert_eq!(first["operation"]["source"], "inkcove-mcp");
    let first_path = PathBuf::from(first["operation"]["path"].as_str().unwrap());
    assert!(
        first_path.is_absolute(),
        "mochi-app validate_file_proposal 要求绝对路径"
    );
    assert!(!first["operation"]["path"]
        .as_str()
        .unwrap()
        .starts_with(r"\\?\"));

    let second = pending[1].to_value();
    assert_eq!(second["operation"]["kind"], "overwrite");
    assert_eq!(
        second["operation"]["previousContent"],
        "# 旧标题\n原始内容\n"
    );
    assert_eq!(second["operation"]["content"], "# 新标题\n更新内容\n");
}

#[test]
fn propose_patch_supports_line_range_unique_snippet_and_eof_append_on_thousand_line_log() {
    let ws = temp_dir("propose-patch");
    let log_path = ws.join("journal").join("thousand.md");
    std::fs::create_dir_all(log_path.parent().unwrap()).unwrap();
    let original_lines: Vec<String> = (1..=1000)
        .map(|idx| format!("Line {idx:04}: 既有日志记录 #{idx}"))
        .collect();
    let original_with_nl = format!("{}\n", original_lines.join("\n"));
    std::fs::write(&log_path, &original_with_nl).unwrap();

    let server = McpServer::new(ws.as_path());

    // 先验证按行区间读取（带行号）
    let sliced = call_mcp_tool(
        &server,
        "inkcove_read_note",
        json!({
            "path": "journal/thousand.md",
            "start_line": 500,
            "end_line": 501,
            "with_line_numbers": true
        }),
    )
    .unwrap();
    assert_eq!(
        sliced,
        " 500 | Line 0500: 既有日志记录 #500\n 501 | Line 0501: 既有日志记录 #501"
    );

    // 模式 A：千行日志末尾追加 3 句话（无需重传整篇文档）
    call_mcp_tool(
        &server,
        "inkcove_propose_patch",
        json!({
            "path": "journal/thousand.md",
            "append": true,
            "new_text": "- 新增复盘结论 1\n- 新增复盘结论 2\n- 新增复盘结论 3",
            "reason": "追加三条今日复盘"
        }),
    )
    .expect("append patch should succeed");

    // 模式 B：行区间替换 + old_text 乐观锁校验
    let mismatch = call_mcp_tool(
        &server,
        "inkcove_propose_patch",
        json!({
            "path": "journal/thousand.md",
            "start_line": 10,
            "end_line": 10,
            "old_text": "错误的旧文本",
            "new_text": "Line 0010: 已修订",
        }),
    );
    assert!(mismatch.is_err(), "old_text 不匹配时必须拦截");

    call_mcp_tool(
        &server,
        "inkcove_propose_patch",
        json!({
            "path": "journal/thousand.md",
            "start_line": 10,
            "end_line": 11,
            "old_text": "Line 0010: 既有日志记录 #10\nLine 0011: 既有日志记录 #11",
            "new_text": "Line 0010: 已合并修订 #10-11",
            "reason": "合并第 10-11 行"
        }),
    )
    .expect("line-range patch should succeed");

    // 模式 C：唯一片段替换（无需行号）
    call_mcp_tool(
        &server,
        "inkcove_propose_patch",
        json!({
            "path": "journal/thousand.md",
            "old_text": "既有日志记录 #777",
            "new_text": "唯一片段精准替换 #777",
            "reason": "局部修正 777 条目"
        }),
    )
    .expect("unique snippet patch should succeed");

    // 验证无尾换行文件的 append 也能保持精准行锚定
    let no_nl_path = ws.join("journal/no_trailing_nl.md");
    std::fs::write(&no_nl_path, "第一行\n第二行").unwrap();
    call_mcp_tool(
        &server,
        "inkcove_propose_patch",
        json!({
            "path": "journal/no_trailing_nl.md",
            "append": true,
            "new_text": "第三行\n第四行",
        }),
    )
    .expect("append without trailing newline should succeed");

    let pending = AgentInboxService::new(&ws).list_pending();
    assert_eq!(pending.len(), 4);

    // 校验模式 A（千行日志末尾追加）生成的 PendingDocumentEdit 与结果
    let append_op = pending[0].to_value();
    assert_eq!(append_op["operation"]["reason"], "document-range");
    let edit_a: PendingDocumentEdit =
        serde_json::from_value(append_op["operation"]["documentEdit"].clone()).unwrap();
    let applied_a = apply_document_edit(&original_with_nl, &edit_a).unwrap();
    assert!(applied_a.ends_with(
        "Line 1000: 既有日志记录 #1000\n- 新增复盘结论 1\n- 新增复盘结论 2\n- 新增复盘结论 3\n"
    ));

    // 校验模式 C（唯一片段替换）
    let snippet_op = pending[2].to_value();
    let edit_c: PendingDocumentEdit =
        serde_json::from_value(snippet_op["operation"]["documentEdit"].clone()).unwrap();
    assert_eq!(edit_c.start_line, 777);
    assert_eq!(edit_c.end_line, 777);
    let applied_c = apply_document_edit(&original_with_nl, &edit_c).unwrap();
    assert!(applied_c.contains("\nLine 0777: 唯一片段精准替换 #777\n"));

    // 校验无尾换行文件追加
    let no_nl_op = pending[3].to_value();
    let edit_d: PendingDocumentEdit =
        serde_json::from_value(no_nl_op["operation"]["documentEdit"].clone()).unwrap();
    let applied_d = apply_document_edit("第一行\n第二行", &edit_d).unwrap();
    assert_eq!(applied_d, "第一行\n第二行\n第三行\n第四行");
}

#[test]
fn propose_write_and_patch_respect_readonly_and_hidden_folder_permissions() {
    let ws = temp_dir("permissions");
    let readonly_dir = ws.join("readonly-dir");
    let hidden_dir = ws.join("secret-dir");
    std::fs::create_dir_all(&readonly_dir).unwrap();
    std::fs::create_dir_all(&hidden_dir).unwrap();
    std::fs::write(readonly_dir.join("doc.md"), "只读内容\n").unwrap();
    std::fs::write(hidden_dir.join("secret.md"), "绝密内容\n").unwrap();

    let perms = AiPermissionService::new(&ws);
    let ro_abs = strip_verbatim_prefix(readonly_dir.canonicalize().unwrap());
    let hid_abs = strip_verbatim_prefix(hidden_dir.canonicalize().unwrap());
    perms
        .set_folder_permission(&ro_abs.to_string_lossy(), AiPermissionLevel::ReadOnly)
        .unwrap();
    perms
        .set_folder_permission(&hid_abs.to_string_lossy(), AiPermissionLevel::Invisible)
        .unwrap();

    let server = McpServer::new(ws.as_path());
    assert!(call_mcp_tool(
        &server,
        "inkcove_read_note",
        json!({ "path": "readonly-dir/doc.md" })
    )
    .is_ok());
    assert!(call_mcp_tool(
        &server,
        "inkcove_read_note",
        json!({ "path": "secret-dir/secret.md" })
    )
    .is_err());
    assert!(call_mcp_tool(
        &server,
        "inkcove_propose_write",
        json!({ "path": "readonly-dir/doc.md", "content": "越权修改" })
    )
    .is_err());
    assert!(call_mcp_tool(
        &server,
        "inkcove_propose_patch",
        json!({ "path": "readonly-dir/doc.md", "append": true, "new_text": "越权追加" })
    )
    .is_err());
    assert!(AgentInboxService::new(&ws).list_pending().is_empty());
}

#[test]
fn configure_external_clients_preserves_jsonc_trailing_commas_and_writes_codex_toml() {
    let home = temp_dir("ext-home");
    let ws = temp_dir("ext-ws");
    let mcp_bin = ws.join("Program Files/Inkcove/inkcove-mcp.exe");
    std::fs::create_dir_all(mcp_bin.parent().unwrap()).unwrap();
    std::fs::write(&mcp_bin, b"test MCP executable").unwrap();

    // 构造带 UTF-8 BOM、单行/多行注释、URL 双斜杠、以及多处尾随逗号 + 12 个既有 MCP 服务的 ~/.cursor/mcp.json
    let cursor_dir = home.join(".cursor");
    std::fs::create_dir_all(&cursor_dir).unwrap();
    let mut existing_servers = String::new();
    for idx in 1..=12 {
        existing_servers.push_str(&format!(
            "    // 第 {idx} 个用户自定义 MCP 服务\n    \"srv-{idx}\": {{ \"url\": \"https://mcp.example.com/{idx}//sse\", \"args\": [\"--flag\",], }},\n"
        ));
    }
    let cursor_jsonc = format!(
        "\u{feff}{{\n  /* 顶部注释：请勿清空！ */\n  \"customFlag\": true,\n  \"mcpServers\": {{\n{existing_servers}  }},\n}}\n"
    );
    std::fs::write(cursor_dir.join("mcp.json"), &cursor_jsonc).unwrap();

    // 构造既有 ~/.codex/config.toml（带注释、顶层配置、多行字符串及其他 MCP 服务表）
    let codex_dir = home.join(".codex");
    std::fs::create_dir_all(&codex_dir).unwrap();
    let existing_codex_toml = r#"# 用户自定义 Codex 全局配置
model = "gpt-5-codex"
instructions = """
Keep comments intact # inside multiline
[not_a_table_inside_multiline]
"""

[mcp_servers.github]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"] # 行尾注释
"#;
    std::fs::write(codex_dir.join("config.toml"), existing_codex_toml).unwrap();

    let configured = configure_external_mcp_clients_in_home(&home, &mcp_bin, &ws)
        .expect("JSONC + TOML merge should succeed");
    assert_eq!(configured.len(), 3);
    assert!(
        !codex_dir.join("mcp.json").exists(),
        "Codex CLI 使用 config.toml 而非 mcp.json"
    );

    // 验证 Cursor 的 12 个原有 MCP 服务与顶层字段完整保留，且新增了 inkcove
    let merged_cursor: Value =
        serde_json::from_str(&std::fs::read_to_string(cursor_dir.join("mcp.json")).unwrap())
            .unwrap();
    assert_eq!(merged_cursor["customFlag"], true);
    let cursor_servers = merged_cursor["mcpServers"].as_object().unwrap();
    assert_eq!(cursor_servers.len(), 13);
    for idx in 1..=12 {
        assert_eq!(
            cursor_servers[&format!("srv-{idx}")]["url"],
            format!("https://mcp.example.com/{idx}//sse")
        );
    }
    assert_eq!(
        cursor_servers["inkcove"]["command"],
        mcp_bin.to_string_lossy().as_ref()
    );

    // 验证 Codex config.toml 完整保留注释、多行字符串与 [mcp_servers.github]，并追加 [mcp_servers.inkcove]
    let merged_toml = std::fs::read_to_string(codex_dir.join("config.toml")).unwrap();
    assert!(merged_toml.contains("# 用户自定义 Codex 全局配置"));
    assert!(merged_toml.contains("[not_a_table_inside_multiline]"));
    assert!(merged_toml.contains("[mcp_servers.github]"));
    assert!(merged_toml.contains("# 行尾注释"));
    assert!(merged_toml.contains("[mcp_servers.inkcove]"));
    assert!(merged_toml.contains(&format!(
        "command = {}",
        serde_json::to_string(&mcp_bin.to_string_lossy()).unwrap()
    )));

    // 再次同步配置（更新工作区路径）应原位替换 [mcp_servers.inkcove]，不重复追加
    let ws2 = temp_dir("ext-ws-2");
    configure_external_mcp_clients_in_home(&home, &mcp_bin, &ws2).unwrap();
    let updated_toml = std::fs::read_to_string(codex_dir.join("config.toml")).unwrap();
    assert_eq!(updated_toml.matches("[mcp_servers.inkcove]").count(), 1);
    assert!(updated_toml.contains(&ws2.to_string_lossy().replace('\\', "\\\\")));

    // 旧键和新键同时存在时，更新新键并移除旧键，保留其他服务及多行文本。
    let mut with_legacy = merged_cursor.clone();
    with_legacy["mcpServers"]["mochi"] = json!({ "command": "old-mochi" });
    std::fs::write(
        cursor_dir.join("mcp.json"),
        serde_json::to_string(&with_legacy).unwrap(),
    )
    .unwrap();
    std::fs::write(
        codex_dir.join("config.toml"),
        format!("{updated_toml}\n[mcp_servers.mochi]\ncommand = \"old-mochi\"\n"),
    )
    .unwrap();
    configure_external_mcp_clients_in_home(&home, &mcp_bin, &ws).unwrap();
    let migrated_cursor: Value =
        serde_json::from_str(&std::fs::read_to_string(cursor_dir.join("mcp.json")).unwrap())
            .unwrap();
    assert!(migrated_cursor["mcpServers"].get("mochi").is_none());
    assert_eq!(migrated_cursor["mcpServers"].as_object().unwrap().len(), 13);
    assert_eq!(
        migrated_cursor["mcpServers"]["inkcove"]["command"],
        mcp_bin.to_string_lossy().as_ref()
    );
    let migrated_toml = std::fs::read_to_string(codex_dir.join("config.toml")).unwrap();
    assert!(!migrated_toml.contains("[mcp_servers.mochi]"));
    assert_eq!(migrated_toml.matches("[mcp_servers.inkcove]").count(), 1);
    assert!(migrated_toml.contains(existing_codex_toml.trim_end()));

    // 同名表仍视为损坏配置；失败后不写入其他客户端文件。
    for duplicate in ["inkcove", "mochi"] {
        let invalid = format!(
            "[mcp_servers.{duplicate}]\ncommand = \"first\"\n\n[mcp_servers.{duplicate}]\ncommand = \"second\"\n"
        );
        std::fs::write(codex_dir.join("config.toml"), &invalid).unwrap();
        let cursor_before = std::fs::read_to_string(cursor_dir.join("mcp.json")).unwrap();
        let err = configure_external_mcp_clients_in_home(&home, &mcp_bin, &ws).unwrap_err();
        assert!(format!("{err:#}").contains("存在重复的"));
        assert_eq!(
            std::fs::read_to_string(codex_dir.join("config.toml")).unwrap(),
            invalid
        );
        assert_eq!(
            std::fs::read_to_string(cursor_dir.join("mcp.json")).unwrap(),
            cursor_before
        );
    }
}

#[test]
fn configure_external_clients_aborts_without_touching_any_file_on_corrupted_config() {
    let home = temp_dir("corrupt-home");
    let ws = temp_dir("corrupt-ws");
    let mcp_bin = ws.join("inkcove-mcp.exe");
    std::fs::write(&mcp_bin, b"test MCP executable").unwrap();

    let claude_path = home.join(".claude.json");
    let cursor_path = home.join(".cursor/mcp.json");
    std::fs::create_dir_all(cursor_path.parent().unwrap()).unwrap();

    let intact_claude =
        "{\n  \"mcpServers\": {\n    \"important\": { \"command\": \"node\" }\n  }\n}\n";
    let broken_cursor = "{\n  \"mcpServers\": {\n    \"precious-1\": { \"command\": \"npx\" },\n    \"precious-2\": ";
    std::fs::write(&claude_path, intact_claude).unwrap();
    std::fs::write(&cursor_path, broken_cursor).unwrap();

    let err = configure_external_mcp_clients_in_home(&home, &mcp_bin, &ws)
        .expect_err("corrupted JSON must never be silently replaced with {}");
    let msg = format!("{err:#}");
    assert!(msg.contains("已拒绝覆盖"));

    // 关键不变量：损坏的 ~/.cursor/mcp.json 保持不变，兄弟文件 ~/.claude.json 也未发生部分写入
    assert_eq!(
        std::fs::read_to_string(&cursor_path).unwrap(),
        broken_cursor
    );
    assert_eq!(
        std::fs::read_to_string(&claude_path).unwrap(),
        intact_claude
    );
    assert!(!home.join(".codex/config.toml").exists());
}

#[test]
fn configure_external_clients_rejects_missing_or_non_file_binary_without_changes() {
    let home = temp_dir("missing-bin-home");
    let ws = temp_dir("missing-bin-ws");
    let existing = home.join(".claude.json");
    let original = "{\"mcpServers\":{\"existing\":{\"command\":\"node\"}}}\n";
    std::fs::write(&existing, original).unwrap();

    for (locale, missing, absolute_required) in [
        ("zh-CN", "找不到 MCP 程序", "必须是绝对路径"),
        ("en", "MCP executable missing", "requires an absolute path"),
    ] {
        mochi_i18n::with_locale(locale, || {
            for (mcp_bin, expected) in [
                (ws.join("missing-mcp.exe"), missing),
                (ws.clone(), missing),
                (PathBuf::from("inkcove-mcp.exe"), absolute_required),
            ] {
                let err = configure_external_mcp_clients_in_home(&home, &mcp_bin, &ws).unwrap_err();
                assert!(format!("{err:#}").contains(expected));
                assert_eq!(std::fs::read_to_string(&existing).unwrap(), original);
                assert_eq!(
                    std::fs::read_dir(&home).unwrap().count(),
                    1,
                    "no configs or backups may be created"
                );
            }
        });
    }
}

#[test]
fn mcp_resources_use_inkcove_uri_exclusively() {
    let ws = temp_dir("mcp-uri");
    let note = ws.join("notes").join("hello.md");
    std::fs::create_dir_all(note.parent().unwrap()).unwrap();
    std::fs::write(&note, "# Hello Inkcove\n").unwrap();

    let server = McpServer::new(ws.as_path());
    let list_raw = server
        .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"resources/list","params":{}}"#)
        .unwrap();
    let list: Value = serde_json::from_str(&list_raw).unwrap();
    let uri = list["result"]["resources"][0]["uri"].as_str().unwrap();
    assert!(uri.starts_with("inkcove://open?path="), "got {uri}");

    let req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "resources/read",
        "params": { "uri": uri }
    });
    let resp: Value = serde_json::from_str(&server.handle_line(&req.to_string()).unwrap()).unwrap();
    assert_eq!(
        resp["result"]["contents"][0]["text"].as_str(),
        Some("# Hello Inkcove\n")
    );

    let legacy_req = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "resources/read",
        "params": { "uri": uri.replacen("inkcove://", "mochi://", 1) }
    });
    let legacy_resp: Value =
        serde_json::from_str(&server.handle_line(&legacy_req.to_string()).unwrap()).unwrap();
    assert!(
        legacy_resp.get("error").is_some(),
        "legacy mochi:// URI must be rejected"
    );

    let search = call_mcp_tool(
        &server,
        "inkcove_search_notes",
        json!({ "query": "Inkcove" }),
    )
    .expect("search should succeed");
    assert!(search.contains("inkcove://open?path="), "got {search}");
}

#[test]
fn resolve_workspace_file_handles_case_folding_unicode_length_changes_without_panic() {
    // 'İ' (2 UTF-8 bytes) -> lowercase "i\u{0307}" (3 UTF-8 bytes)
    // 'K' (3 UTF-8 bytes) -> lowercase "k" (1 UTF-8 byte)
    let base = temp_dir("unicode-case");
    let ws = base.join("ws-İ-K");
    std::fs::create_dir_all(&ws).unwrap();
    let note = ws.join("note.md");
    std::fs::write(&note, "hello").unwrap();

    let server = McpServer::new(&ws);
    let resolved = server.resolve_workspace_file("note.md").unwrap();
    assert_eq!(resolved.rel_display, "note.md");

    let abs = strip_verbatim_prefix(note.canonicalize().unwrap());
    let abs_str = crate::paths::forward_slash_path(&abs);
    let resolved_abs = server.resolve_workspace_file(&abs_str).unwrap();
    assert_eq!(resolved_abs.rel_display, "note.md");

    // 传入大小写折叠后字节长度不同的路径：不应发生 UTF-8 字节索引切片 panic
    let folded_abs = abs_str.replace('K', "k").replace('İ', "i\u{0307}");
    let _ = server.resolve_workspace_file(&folded_abs);

    let stripped = strip_workspace_prefix(
        Path::new("C:/ws-i\u{0307}-k/sub/doc.md"),
        Path::new("C:/ws-İ-K"),
    );
    if cfg!(windows) {
        assert_eq!(stripped, Some(PathBuf::from("sub/doc.md")));
    }
}

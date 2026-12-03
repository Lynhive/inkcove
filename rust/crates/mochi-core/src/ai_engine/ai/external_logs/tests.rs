use std::fs;
use std::sync::atomic::AtomicBool;

use rusqlite::Connection;

use super::{
    discover_agent_index, external_session_matches_query, load_external_session, ExternalAgentKind,
};

struct TempDir(crate::test_support::TempWorkspace);

impl TempDir {
    fn new(tag: &str) -> Self {
        Self(crate::test_support::TempWorkspace::tagged(
            "mochi-ext-logs",
            tag,
        ))
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

#[test]
fn codex_sqlite_and_rollout_parse_messages_thinking_and_tools() {
    let tmp = TempDir::new("codex");
    let sqlite_dir = tmp.path().join("sqlite");
    let sess_dir = tmp.path().join("sessions/2026/11/14");
    fs::create_dir_all(&sqlite_dir).unwrap();
    fs::create_dir_all(&sess_dir).unwrap();

    let rollout = sess_dir.join("rollout-1.jsonl");
    let lines = [
        r#"{"timestamp":"2026-11-14T10:00:00Z","type":"session_meta","payload":{"id":"t-1","cwd":"D:\\proj\\demo"}}"#,
        r#"{"timestamp":"2026-11-14T10:00:01Z","type":"turn_context","payload":{"model":"gpt-5-codex"}}"#,
        r#"{"timestamp":"2026-11-14T10:00:02Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"帮我重构外部日志解析器"}]}}"#,
        r#"{"timestamp":"2026-11-14T10:00:03Z","type":"response_item","payload":{"type":"reasoning","summary":[{"text":"先检查目录结构"}]}}"#,
        r#"{"timestamp":"2026-11-14T10:00:04Z","type":"response_item","payload":{"type":"function_call","call_id":"c1","name":"shell_command","arguments":"{\"command\":\"cargo test\"}"}}"#,
        r#"{"timestamp":"2026-11-14T10:00:05Z","type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"{\"output\":\"test result: ok\",\"metadata\":{\"exit_code\":0}}"}}"#,
        r#"{"timestamp":"2026-11-14T10:00:06Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"已完成重构并通过测试。"}]}}"#,
    ];
    fs::write(&rollout, lines.join("\n")).unwrap();

    let db = sqlite_dir.join("state_5.sqlite");
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE threads (id TEXT PRIMARY KEY, rollout_path TEXT, title TEXT, created_at INTEGER, updated_at INTEGER, cwd TEXT);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO threads VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (
            "t-1",
            rollout.to_string_lossy().as_ref(),
            "外部日志解析器重构",
            1763114400i64,
            1763114406i64,
            r"D:\proj\demo",
        ),
    )
    .unwrap();
    drop(conn);

    let cancel = AtomicBool::new(false);
    let idx = discover_agent_index(
        ExternalAgentKind::Codex,
        Some(&tmp.path().to_string_lossy()),
        &cancel,
    )
    .unwrap();
    assert!(!idx.is_path_missing());
    assert_eq!(idx.sessions.len(), 1);
    assert_eq!(idx.sessions[0].title, "外部日志解析器重构");
    assert_eq!(idx.projects.len(), 1);
    assert_eq!(idx.projects[0].name, "demo");

    let sid = &idx.sessions[0].id;
    let conv = load_external_session(
        ExternalAgentKind::Codex,
        sid,
        idx.locators.get(sid).unwrap(),
        &cancel,
    )
    .unwrap();
    assert_eq!(conv.messages.len(), 2);
    assert_eq!(conv.messages[0].role(), "user");
    assert_eq!(conv.messages[0].content(), "帮我重构外部日志解析器");
    assert_eq!(conv.messages[1].role(), "assistant");
    assert_eq!(conv.messages[1].content(), "已完成重构并通过测试。");
    let trace = conv.messages[1].get("trace").unwrap().as_array().unwrap();
    assert_eq!(trace.len(), 2);
    assert_eq!(trace[0]["kind"], "thinking");
    assert_eq!(trace[1]["kind"], "tool");
    assert_eq!(trace[1]["resultPreview"], "test result: ok");
}

#[test]
fn claude_code_pairs_tool_result_without_fake_user_bubbles() {
    let tmp = TempDir::new("claude");
    let proj = tmp.path().join("projects/c--Projects-mochi");
    fs::create_dir_all(&proj).unwrap();
    let file = proj.join("sess-claude.jsonl");
    let lines = [
        r#"{"type":"ai-title","aiTitle":"Claude 调试会话"}"#,
        r#"{"type":"user","cwd":"C:\\Projects\\mochi","timestamp":"2026-11-14T11:00:00Z","message":{"role":"user","content":"查看 Cargo.toml"}}"#,
        r#"{"type":"assistant","timestamp":"2026-11-14T11:00:02Z","message":{"model":"claude-sonnet-4-5","usage":{"input_tokens":120,"output_tokens":40},"content":[{"type":"thinking","thinking":"准备读取文件"},{"type":"tool_use","id":"tu_1","name":"Read","input":{"file_path":"Cargo.toml"}}]}}"#,
        r#"{"type":"user","timestamp":"2026-11-14T11:00:03Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu_1","content":"[workspace]\nresolver = \"2\"","is_error":false}]}}"#,
        r#"{"type":"assistant","timestamp":"2026-11-14T11:00:05Z","message":{"model":"claude-sonnet-4-5","content":[{"type":"text","text":"已读取工作区配置。"}]}}"#,
    ];
    fs::write(&file, lines.join("\n")).unwrap();

    let cancel = AtomicBool::new(false);
    let idx = discover_agent_index(
        ExternalAgentKind::ClaudeCode,
        Some(&tmp.path().to_string_lossy()),
        &cancel,
    )
    .unwrap();
    assert_eq!(idx.sessions.len(), 1);
    assert_eq!(idx.sessions[0].title, "Claude 调试会话");
    let sid = &idx.sessions[0].id;
    let conv = load_external_session(
        ExternalAgentKind::ClaudeCode,
        sid,
        idx.locators.get(sid).unwrap(),
        &cancel,
    )
    .unwrap();
    assert_eq!(conv.messages.len(), 2);
    assert_eq!(conv.messages[0].content(), "查看 Cargo.toml");
    assert_eq!(conv.messages[1].content(), "已读取工作区配置。");
    let trace = conv.messages[1].get("trace").unwrap().as_array().unwrap();
    assert_eq!(trace.len(), 2);
    assert_eq!(trace[1]["name"], "Read");
    assert!(trace[1]["resultPreview"]
        .as_str()
        .unwrap()
        .contains("resolver"));
}

#[test]
fn deepseek_harness_multiframe_zstd_decompresses_and_parses() {
    let tmp = TempDir::new("dsh");
    let dir = tmp.path().join("sessions/proj-a/sess-dsh-1");
    fs::create_dir_all(&dir).unwrap();
    let f1 = concat!(
        r#"{"type":"session","id":"dsh-1","createdAt":1763118000000,"cwd":"D:\\proj\\dsh"}"#,
        "\n",
        r#"{"type":"session/title","data":{"title":"Zstd 多帧日志测试"}}"#,
        "\n",
    );
    let f2 = concat!(
        r#"{"type":"request/context","data":{"model":"deepseek-reasoner"}}"#,
        "\n",
        r#"{"type":"user/message","time":1763118001000,"data":{"content":[{"type":"text","text":"测试多帧 zstd 解压"}]}}"#,
        "\n",
        r#"{"type":"assistant/message","time":1763118003000,"data":{"usage":{"inputTokens":10,"outputTokens":20,"totalTokens":30},"message":{"content":[{"type":"reasoning","text":"正在验证解码器"},{"type":"text","text":"多帧解压正常！"}]}}}"#,
        "\n",
    );
    let mut compressed = ruzstd::encoding::compress_to_vec(
        f1.as_bytes(),
        ruzstd::encoding::CompressionLevel::Fastest,
    );
    compressed.extend(ruzstd::encoding::compress_to_vec(
        f2.as_bytes(),
        ruzstd::encoding::CompressionLevel::Fastest,
    ));
    let zstd_path = dir.join("session_001.jsonl.zstd");
    fs::write(&zstd_path, compressed).unwrap();

    let cancel = AtomicBool::new(false);
    let idx = discover_agent_index(
        ExternalAgentKind::DeepseekHarness,
        Some(&tmp.path().to_string_lossy()),
        &cancel,
    )
    .unwrap();
    assert_eq!(idx.sessions.len(), 1);
    assert_eq!(idx.sessions[0].title, "Zstd 多帧日志测试");
    let sid = &idx.sessions[0].id;
    let locator = idx.locators.get(sid).unwrap();
    let conv =
        load_external_session(ExternalAgentKind::DeepseekHarness, sid, locator, &cancel).unwrap();
    assert_eq!(conv.messages.len(), 2);
    assert_eq!(conv.messages[1].content(), "多帧解压正常！");
    assert!(external_session_matches_query(
        ExternalAgentKind::DeepseekHarness,
        sid,
        locator,
        "多帧解压",
        &cancel
    ));
}

#[test]
fn cursor_antigravity_grok_zcode_kimi_and_workbuddy_all_parse() {
    let cancel = AtomicBool::new(false);

    // Cursor
    let cur_tmp = TempDir::new("cursor");
    let cur_dir = cur_tmp
        .path()
        .join("projects/mochi/agent-transcripts/uuid-1");
    fs::create_dir_all(&cur_dir).unwrap();
    fs::write(
        cur_dir.join("uuid-1.jsonl"),
        concat!(
            r#"{"role":"user","message":{"content":[{"type":"text","text":"<user_query>\n修复圆角样式\n</user_query>"}]}}"#,
            "\n",
            r#"{"role":"assistant","message":{"content":[{"type":"thinking","thinking":"检查 RADIUS"},{"type":"text","text":"已全部改为方角。"}]}}"#,
        ),
    )
    .unwrap();
    let cur_idx = discover_agent_index(
        ExternalAgentKind::Cursor,
        Some(&cur_tmp.path().to_string_lossy()),
        &cancel,
    )
    .unwrap();
    assert_eq!(cur_idx.sessions.len(), 1);
    assert_eq!(cur_idx.sessions[0].title, "修复圆角样式");
    let cur_conv = load_external_session(
        ExternalAgentKind::Cursor,
        &cur_idx.sessions[0].id,
        cur_idx.locators.get(&cur_idx.sessions[0].id).unwrap(),
        &cancel,
    )
    .unwrap();
    assert_eq!(cur_conv.messages.len(), 2);
    assert_eq!(cur_conv.messages[0].content(), "修复圆角样式");

    // Antigravity
    let agy_tmp = TempDir::new("agy");
    let agy_logs = agy_tmp.path().join("brain/conv-1/.system_generated/logs");
    fs::create_dir_all(&agy_logs).unwrap();
    fs::write(
        agy_logs.join("transcript.jsonl"),
        concat!(
            r#"{"type":"USER_INPUT","created_at":"2026-11-14T12:00:00Z","content":"<USER_REQUEST>\n支持切换外部 Agent\n</USER_REQUEST>\n<ADDITIONAL_METADATA>meta</ADDITIONAL_METADATA>"}"#,
            "\n",
            r#"{"type":"PLANNER_RESPONSE","created_at":"2026-11-14T12:00:05Z","thinking":"先设计枚举","tool_calls":[{"name":"read_file","args":{"Path":"mod.rs"}}],"content":"已支持 9 种 Agent。"}"#,
        ),
    )
    .unwrap();
    let agy_idx = discover_agent_index(
        ExternalAgentKind::Antigravity,
        Some(&agy_tmp.path().to_string_lossy()),
        &cancel,
    )
    .unwrap();
    assert_eq!(agy_idx.sessions.len(), 1);
    assert_eq!(agy_idx.sessions[0].title, "支持切换外部 Agent");
    let agy_conv = load_external_session(
        ExternalAgentKind::Antigravity,
        &agy_idx.sessions[0].id,
        agy_idx.locators.get(&agy_idx.sessions[0].id).unwrap(),
        &cancel,
    )
    .unwrap();
    assert_eq!(agy_conv.messages.len(), 2);
    assert_eq!(agy_conv.messages[1].content(), "已支持 9 种 Agent。");

    // Grok Build
    let grok_tmp = TempDir::new("grok");
    let grok_dir = grok_tmp
        .path()
        .join("sessions/C%3A%5CProjects%5Cmochi/grok-s1");
    fs::create_dir_all(&grok_dir).unwrap();
    fs::write(
        grok_dir.join("chat_history.jsonl"),
        concat!(
            r#"{"type":"user","content":"检查 Grok 日志"}"#,
            "\n",
            r#"{"type":"reasoning","summary":["分析字段"]}"#,
            "\n",
            r#"{"type":"assistant","model_id":"grok-4","content":"Grok 日志格式验证完毕。"}"#,
        ),
    )
    .unwrap();
    let grok_idx = discover_agent_index(
        ExternalAgentKind::GrokBuild,
        Some(&grok_tmp.path().to_string_lossy()),
        &cancel,
    )
    .unwrap();
    assert_eq!(grok_idx.sessions.len(), 1);
    assert_eq!(grok_idx.projects[0].name, "mochi");

    // ZCode SQLite
    let zc_tmp = TempDir::new("zcode");
    let zc_db_dir = zc_tmp.path().join("cli/db");
    fs::create_dir_all(&zc_db_dir).unwrap();
    let zc_db = zc_db_dir.join("db.sqlite");
    let conn = Connection::open(&zc_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT, title TEXT, time_created INTEGER, time_updated INTEGER, time_deleted INTEGER);
         CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, sequence INTEGER, data TEXT);
         CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT, time_created INTEGER, sequence INTEGER, data TEXT);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session VALUES ('zs1', 'C:\\Projects\\mochi', 'ZCode SQLite 会话', 1763119000000, 1763119010000, NULL)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO message VALUES ('m1', 'zs1', 1763119001000, 1, '{\"role\":\"user\"}')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO part VALUES ('p1', 'm1', 'zs1', 1763119001000, 1, '{\"type\":\"text\",\"text\":\"你好 ZCode\"}')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO message VALUES ('m2', 'zs1', 1763119005000, 2, '{\"role\":\"assistant\",\"modelID\":\"glm-4.6\"}')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO part VALUES ('p2', 'm2', 'zs1', 1763119005000, 1, '{\"type\":\"text\",\"text\":\"ZCode 已连接只读视图\"}')",
        [],
    )
    .unwrap();
    drop(conn);
    let zc_idx = discover_agent_index(
        ExternalAgentKind::ZCode,
        Some(&zc_tmp.path().to_string_lossy()),
        &cancel,
    )
    .unwrap();
    assert_eq!(zc_idx.sessions.len(), 1);
    let zc_conv = load_external_session(
        ExternalAgentKind::ZCode,
        &zc_idx.sessions[0].id,
        zc_idx.locators.get(&zc_idx.sessions[0].id).unwrap(),
        &cancel,
    )
    .unwrap();
    assert_eq!(zc_conv.messages.len(), 2);
    assert_eq!(zc_conv.messages[1].content(), "ZCode 已连接只读视图");

    // Kimi Code
    let kimi_tmp = TempDir::new("kimi");
    let kimi_dir = kimi_tmp.path().join("sessions/ws1/ks1");
    fs::create_dir_all(&kimi_dir).unwrap();
    fs::write(
        kimi_dir.join("wire.jsonl"),
        concat!(
            r#"{"timestamp":1763120000.5,"message":{"type":"TurnBegin","payload":{"user_input":"Kimi 请总结项目"}}}"#,
            "\n",
            r#"{"timestamp":1763120001.0,"message":{"type":"ThinkPart","payload":{"think":"阅读目录"}}}"#,
            "\n",
            r#"{"timestamp":1763120002.0,"message":{"type":"ContentPart","payload":{"type":"text","text":"这是 Kimi 的总结。"}}}"#,
            "\n",
            r#"{"timestamp":1763120003.0,"message":{"type":"TurnEnd","payload":{}}}"#,
        ),
    )
    .unwrap();
    let kimi_idx = discover_agent_index(
        ExternalAgentKind::KimiCode,
        Some(&kimi_tmp.path().to_string_lossy()),
        &cancel,
    )
    .unwrap();
    assert_eq!(kimi_idx.sessions.len(), 1);
    let kimi_conv = load_external_session(
        ExternalAgentKind::KimiCode,
        &kimi_idx.sessions[0].id,
        kimi_idx.locators.get(&kimi_idx.sessions[0].id).unwrap(),
        &cancel,
    )
    .unwrap();
    assert_eq!(kimi_conv.messages.len(), 2);
    assert_eq!(kimi_conv.messages[1].content(), "这是 Kimi 的总结。");

    // WorkBuddy
    let wb_tmp = TempDir::new("wb");
    let wb_dir = wb_tmp.path().join("projects/mochi");
    fs::create_dir_all(&wb_dir).unwrap();
    fs::write(
        wb_dir.join("wb-1.jsonl"),
        concat!(
            r#"{"type":"ai-title","aiTitle":"WorkBuddy 示例会话","cwd":"C:\\Projects\\mochi"}"#,
            "\n",
            r#"{"type":"message","role":"user","timestamp":1763121000000,"content":[{"type":"input_text","text":"读取项目说明"}]}"#,
            "\n",
            r#"{"type":"function_call","callId":"fc1","name":"read_file","arguments":"{\"path\":\"README.md\"}"}"#,
            "\n",
            r##"{"type":"function_call_result","callId":"fc1","status":"completed","output":"# Mochi"}"##,
            "\n",
            r#"{"type":"message","role":"assistant","timestamp":1763121005000,"content":[{"type":"output_text","text":"已完成读取。"}]}"#,
        ),
    )
    .unwrap();
    let wb_idx = discover_agent_index(
        ExternalAgentKind::WorkBuddy,
        Some(&wb_tmp.path().to_string_lossy()),
        &cancel,
    )
    .unwrap();
    assert_eq!(wb_idx.sessions.len(), 1);
    assert_eq!(wb_idx.sessions[0].title, "WorkBuddy 示例会话");
    let wb_conv = load_external_session(
        ExternalAgentKind::WorkBuddy,
        &wb_idx.sessions[0].id,
        wb_idx.locators.get(&wb_idx.sessions[0].id).unwrap(),
        &cancel,
    )
    .unwrap();
    assert_eq!(wb_conv.messages.len(), 2);
    assert_eq!(wb_conv.messages[1].content(), "已完成读取。");
}

#[test]
fn missing_custom_path_is_flagged_cleanly() {
    let cancel = AtomicBool::new(false);
    let idx = discover_agent_index(
        ExternalAgentKind::Codex,
        Some("D:/nonexistent-mochi-agent-logs-path-xyz"),
        &cancel,
    )
    .unwrap();
    assert!(idx.is_path_missing());
    assert!(idx.sessions.is_empty());
}

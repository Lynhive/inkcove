use super::*;
use mochi_core::ai::permission::AiPermissionLevel;
use std::io::{Read, Write};
use std::net::TcpListener;

struct TempWorkspace(tempfile::TempDir);

impl TempWorkspace {
    fn new() -> Self {
        let path_dir = tempfile::tempdir().unwrap();
        Self(path_dir)
    }

    fn path(&self) -> &Path {
        self.0.path()
    }
}

#[test]
fn retrieval_respects_invisible_folder_permissions() {
    let dir = TempWorkspace::new();
    let root = dir.path();
    let public_dir = root.join("Notes");
    let secret_dir = root.join("PrivateDiary");
    std::fs::create_dir_all(&public_dir).unwrap();
    std::fs::create_dir_all(&secret_dir).unwrap();

    std::fs::write(
        public_dir.join("rust.md"),
        "Rust 异步运行时与 Direct2D 渲染架构",
    )
    .unwrap();
    std::fs::write(secret_dir.join("diary.md"), "私密日记：秘密密码与私人想法").unwrap();

    let perms = AiPermissionService::new(root);
    perms
        .set_folder_permission(&secret_dir.to_string_lossy(), AiPermissionLevel::Invisible)
        .unwrap();

    let lib = Library {
        id: "l1".into(),
        name: "Notes".into(),
        kind: "notes".into(),
        path: root.to_string_lossy().into_owned(),
        icon: None,
        sidebar_config: None,
        created_at: String::new(),
        updated_at: String::new(),
    };

    let count = sync_workspace_retrieval(root, &[lib], &perms).unwrap();
    assert_eq!(count, 1);

    let secret_hits = query_workspace_retrieval(root, &perms, "私密日记 密码", 5);
    assert!(
        secret_hits
            .iter()
            .all(|h| h.title != "diary" && !h.rel_path.contains("PrivateDiary")),
        "invisible folder must never be indexed or returned: {secret_hits:?}"
    );

    let public_hits = query_workspace_retrieval(root, &perms, "Direct2D 渲染", 5);
    assert!(!public_hits.is_empty());
    assert_eq!(public_hits[0].title, "rust");
}

#[test]
fn incremental_sync_indexes_added_modified_and_purges_deleted_notes() {
    let dir = TempWorkspace::new();
    let root = dir.path();
    let notes = root.join("Notes");
    std::fs::create_dir_all(&notes).unwrap();

    std::fs::write(notes.join("day1.md"), "第一天：初始架构草案").unwrap();
    std::fs::write(notes.join("obsolete.md"), "旧版废弃接口说明").unwrap();

    let perms = AiPermissionService::new(root);

    // 第 1 次查询：自动建库
    let initial = query_workspace_retrieval(root, &perms, "初始架构草案", 5);
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].title, "day1");
    assert!(db_path(root).exists());

    // 建库后持续新建、覆写（等字节长度极速覆写）、删除笔记
    std::fs::write(notes.join("day1.md"), "第二天：增量同步引擎").unwrap();
    std::fs::write(notes.join("day2_new.md"), "新增笔记：零延迟增量检索验证").unwrap();
    std::fs::remove_file(notes.join("obsolete.md")).unwrap();

    // 无需删库重建，下一次查询即可反映新建、修改与删除。
    let added = query_workspace_retrieval(root, &perms, "零延迟增量检索验证", 5);
    assert!(!added.is_empty());
    assert_eq!(added[0].title, "day2_new");

    let updated = query_workspace_retrieval(root, &perms, "增量同步引擎", 5);
    assert!(!updated.is_empty());
    assert_eq!(updated[0].title, "day1");

    let stale_old = query_workspace_retrieval(root, &perms, "初始架构草案", 5);
    assert!(
        stale_old.is_empty(),
        "overwritten content must not linger in retrieval.db: {stale_old:?}"
    );

    let deleted = query_workspace_retrieval(root, &perms, "旧版废弃接口说明", 5);
    assert!(
        deleted.is_empty(),
        "deleted files must be purged from retrieval.db: {deleted:?}"
    );
}

#[test]
fn heading_stack_prefix_preserves_section_context_and_ignores_code_fence_comments() {
    let dir = TempWorkspace::new();
    let root = dir.path();
    let notes = root.join("Notes");
    std::fs::create_dir_all(&notes).unwrap();

    let markdown = "\
---
title: Async Notes
---

# Rust异步

总体背景介绍。

## 取消安全

```rust
# 代码块里的井号绝不能污染标题栈
#[tokio::main]
async fn demo() {}
```

当 select! 分支被丢弃时，未完成的 Future 会被直接析构。

## 超时控制

使用 timeout 限制等待时长。
";
    std::fs::write(notes.join("tokio_guide.md"), markdown).unwrap();
    let perms = AiPermissionService::new(root);

    // 正文第 17 行本身不含「取消安全」四个字，通过标题栈 `[Rust异步 > 取消安全]` 召回。
    let hits = query_workspace_retrieval(
        root,
        &perms,
        "请问Rust异步的取消安全在select分支丢弃时会怎样？",
        5,
    );
    assert!(!hits.is_empty(), "expected heading-prefixed paragraph hit");
    let top = &hits[0];
    assert_eq!(top.title, "tokio_guide");
    assert!(
        top.snippet.starts_with("[Rust异步 > 取消安全]"),
        "expected [Rust异步 > 取消安全] prefix, got snippet: {:?}",
        top.snippet
    );
    assert!(
        top.snippet.contains("select!")
            || hits.iter().any(|h| {
                h.snippet.starts_with("[Rust异步 > 取消安全]") && h.snippet.contains("select!")
            }),
        "expected select! body chunk with heading stack, got: {hits:?}"
    );
}

#[test]
fn retrieval_markdown_helpers_keep_frontmatter_scan_limit_and_heading_syntax() {
    let within_limit = format!(
        "---\n{}...\n# Body\n",
        (0..39).map(|_| "key: value\n").collect::<String>()
    );
    assert_eq!(detect_yaml_frontmatter_end(&within_limit), 41);

    let beyond_limit = format!(
        "---\n{}---\n# Body\n",
        (0..40).map(|_| "key: value\n").collect::<String>()
    );
    assert_eq!(detect_yaml_frontmatter_end(&beyond_limit), 0);

    assert_eq!(
        parse_atx_heading("   ## Heading ###"),
        Some((2, "Heading".to_owned()))
    );
    assert_eq!(parse_atx_heading("##No separator"), None);
    assert_eq!(parse_atx_heading("####### Too many markers"), None);
}

#[test]
fn reuses_configured_openai_compatible_embeddings_and_falls_back_to_bm25_offline() {
    invalidate_embedding_probe_cache();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_server = Arc::clone(&stop);

    // 启动本地 Mock OpenAI `/v1/embeddings` 服务：
    // 将零字符重合的「内存泄漏」与「OOM」映射到同一语义方向 [1, 0, 0, 0]
    let server = std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stop_server.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            let Ok(mut stream) = stream else {
                break;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut req_buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut header_end = None;
            let mut content_len = 0usize;
            while let Ok(n) = stream.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                req_buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let h_end = pos + 4;
                        header_end = Some(h_end);
                        let headers = String::from_utf8_lossy(&req_buf[..h_end]);
                        for line in headers.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(h_end) = header_end {
                    if req_buf.len() >= h_end + content_len {
                        break;
                    }
                }
            }
            let req_str = String::from_utf8_lossy(&req_buf);
            let first_line = req_str.lines().next().unwrap_or("");
            if first_line.starts_with("GET ") && first_line.contains("/models") {
                let body = r#"{"object":"list","data":[{"id":"bge-m3:latest","object":"model"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
                continue;
            }

            let body_slice = header_end
                .and_then(|i| req_buf.get(i..i + content_len))
                .unwrap_or(&[]);
            let json: serde_json::Value = serde_json::from_slice(body_slice).unwrap_or_default();
            let semantic_vec = |text: &str| -> [f32; 4] {
                if text.contains("内存泄漏") || text.contains("OOM") {
                    [1.0, 0.0, 0.0, 0.0]
                } else if text.contains("动画") || text.contains("阴影") {
                    [0.0, 1.0, 0.0, 0.0]
                } else {
                    [0.0, 0.0, 1.0, 0.0]
                }
            };
            let data: Vec<serde_json::Value> = match json.get("input") {
                Some(serde_json::Value::Array(items)) => items
                    .iter()
                    .enumerate()
                    .map(|(idx, v)| {
                        let vec = semantic_vec(v.as_str().unwrap_or(""));
                        serde_json::json!({
                            "object": "embedding",
                            "index": idx,
                            "embedding": vec,
                        })
                    })
                    .collect(),
                Some(serde_json::Value::String(s)) => {
                    let vec = semantic_vec(s);
                    vec![serde_json::json!({
                        "object": "embedding",
                        "index": 0,
                        "embedding": vec,
                    })]
                }
                _ => Vec::new(),
            };
            let resp_body = serde_json::json!({
                "object": "list",
                "model": "bge-m3:latest",
                "data": data,
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let dir = TempWorkspace::new();
    let root = dir.path();
    let notes = root.join("Notes");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::write(
        notes.join("memory_bug.md"),
        "线上服务排查内存泄漏与连接池句柄未释放",
    )
    .unwrap();
    std::fs::write(
        notes.join("ui_polish.md"),
        "桌面卡片圆角过渡动画与毛玻璃阴影调优",
    )
    .unwrap();

    let settings_fixture = crate::test_support::SettingsFixture::new();
    let settings = settings_fixture.service();
    mochi_core::ai::providers::save(
        &settings,
        AiProvider {
            id: "local-ollama".into(),
            name: "Local Gateway".into(),
            base_url: format!("http://{addr}/v1/chat/completions"),
            api_key: "test-token".into(),
            model: "qwen2.5-coder".into(),
            stream: true,
            protocol: "openai-completions".into(),
        },
    )
    .unwrap();

    let perms = AiPermissionService::new(root);

    // 查询 "OOM" 与 "线上服务排查内存泄漏..." 无字面重合，通过 Embedding 近邻检索召回。
    let semantic_hits =
        query_workspace_retrieval_with_settings(root, &perms, Some(&settings), "OOM", 5);
    assert!(!semantic_hits.is_empty(), "expected neural synonym recall");
    assert_eq!(semantic_hits[0].title, "memory_bug");

    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = std::net::TcpStream::connect(addr);
    let _ = server.join();

    // 模拟断网（将端点改为不可达端口并清空探测缓存），新增离线笔记仍能平滑退回 CJK FTS5 BM25
    invalidate_embedding_probe_cache();
    mochi_core::ai::providers::save(
        &settings,
        AiProvider {
            id: "local-ollama".into(),
            name: "Offline Gateway".into(),
            base_url: "http://127.0.0.1:9/v1".into(),
            api_key: String::new(),
            model: "bge-m3".into(),
            stream: true,
            protocol: "openai-completions".into(),
        },
    )
    .unwrap();
    std::fs::write(
        notes.join("airplane_note.md"),
        "飞行模式下记录的混合检索离线兜底验证",
    )
    .unwrap();

    let offline_hits = query_workspace_retrieval_with_settings(
        root,
        &perms,
        Some(&settings),
        "混合检索离线兜底",
        5,
    );
    assert!(
        !offline_hits.is_empty(),
        "expected offline BM25 fallback hit"
    );
    assert_eq!(offline_hits[0].title, "airplane_note");
    drop(settings);
}

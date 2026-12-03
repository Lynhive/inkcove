use super::*;

pub fn discover_workbuddy(
    roots: &[PathBuf],
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> Result<()> {
    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let mut scan_dirs = Vec::new();
        if root.is_file() {
            scan_dirs.push(root.clone());
        } else {
            let p = root.join("projects");
            let s = root.join("sessions");
            if p.is_dir() {
                scan_dirs.push(p);
            }
            if s.is_dir() {
                scan_dirs.push(s);
            }
            if scan_dirs.is_empty() {
                scan_dirs.push(root.clone());
            }
        }

        for dir in scan_dirs {
            walk_files_bounded(&dir, 4, cancel, |path| {
                if !is_jsonl_or_zst(path) {
                    return;
                }
                index_workbuddy_file(path, builder, cancel);
            });
        }
    }
    Ok(())
}

fn index_workbuddy_file(path: &Path, builder: &mut IndexBuilder, cancel: &AtomicBool) {
    let head = peek_jsonl_head(path, 40, 96 * 1024, cancel);
    if head.is_empty() {
        return;
    }
    let (fs_created, fs_updated) = file_times_ms(path);
    let stem = file_stem_clean(path);
    let mut explicit_title: Option<String> = None;
    let mut first_user: Option<String> = None;
    let mut cwd: Option<String> = None;
    let mut created_at = fs_created;
    let mut has_message = false;

    for val in &head {
        if cwd.is_none() {
            if let Some(dir) = val.get("cwd").and_then(Value::as_str) {
                if !dir.trim().is_empty() {
                    cwd = Some(dir.to_owned());
                }
            }
        }
        if created_at == fs_created {
            if let Some(ts) = parse_ts_ms(val.get("timestamp")) {
                created_at = ts;
            }
        }
        match val.get("type").and_then(Value::as_str).unwrap_or("") {
            "ai-title" | "custom-title" => {
                if let Some(t) = val
                    .get("aiTitle")
                    .or_else(|| val.get("customTitle"))
                    .or_else(|| val.get("title"))
                    .and_then(Value::as_str)
                {
                    if !t.trim().is_empty() {
                        explicit_title = Some(t.trim().to_owned());
                    }
                }
            }
            "message" => {
                let role = val.get("role").and_then(Value::as_str).unwrap_or("");
                if role == "user" {
                    if let Some(c) = val.get("content") {
                        let text = extract_text_from_content_value(c);
                        if !text.trim().is_empty() && !is_synthetic_system_prompt(&text) {
                            has_message = true;
                            if first_user.is_none() {
                                first_user = Some(text);
                            }
                        }
                    }
                } else if role == "assistant" {
                    has_message = true;
                }
            }
            "user" | "assistant" => {
                has_message = true;
            }
            _ => {}
        }
    }

    if !has_message && explicit_title.is_none() {
        return;
    }

    let title =
        explicit_title.unwrap_or_else(|| derive_title(first_user.as_deref().unwrap_or(""), &stem));
    let id = format!("workbuddy:{stem}");
    builder.add_session(
        id,
        title.clone(),
        created_at,
        fs_updated,
        1,
        ExternalSessionLocator::File {
            path: path.to_path_buf(),
            title,
            cwd,
            created_at,
            updated_at: fs_updated,
        },
    );
}

pub fn load_workbuddy_file(
    path: &Path,
    session_id: &str,
    fallback_title: &str,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let values = read_jsonl_values(path, cancel)?;
    let mut turns = TurnAssembler::default();
    let mut title_override: Option<String> = None;

    for val in &values {
        let ts = parse_ts_ms(val.get("timestamp"));
        match val.get("type").and_then(Value::as_str).unwrap_or("") {
            "ai-title" | "custom-title" => {
                if let Some(t) = val
                    .get("aiTitle")
                    .or_else(|| val.get("customTitle"))
                    .or_else(|| val.get("title"))
                    .and_then(Value::as_str)
                {
                    if !t.trim().is_empty() {
                        title_override = Some(t.trim().to_owned());
                    }
                }
            }
            "reasoning" => {
                if let Some(arr) = val
                    .get("content")
                    .or_else(|| val.get("rawContent"))
                    .or_else(|| val.get("summary"))
                    .and_then(Value::as_array)
                {
                    for item in arr {
                        if let Some(t) = item
                            .as_str()
                            .or_else(|| item.get("text").and_then(Value::as_str))
                        {
                            turns.push_thinking(t, ts);
                        }
                    }
                } else if let Some(t) = val.get("text").and_then(Value::as_str) {
                    turns.push_thinking(t, ts);
                }
            }
            "function_call" => {
                let cid = val
                    .get("callId")
                    .or_else(|| val.get("call_id"))
                    .or_else(|| val.get("id"))
                    .and_then(Value::as_str);
                let name = val.get("name").and_then(Value::as_str).unwrap_or("tool");
                let args = val
                    .get("arguments")
                    .or_else(|| val.get("input"))
                    .unwrap_or(&Value::Null);
                turns.push_tool_call(cid, name, &summarize_tool_args(args), None, true, None, ts);
            }
            "function_call_result" | "function_call_output" => {
                let cid = val
                    .get("callId")
                    .or_else(|| val.get("call_id"))
                    .and_then(Value::as_str);
                let status = val
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("completed");
                let ok = status != "error" && status != "failed";
                let out = val
                    .get("output")
                    .or_else(|| val.get("result"))
                    .map(extract_text_from_content_value)
                    .unwrap_or_default();
                turns.attach_tool_result(cid, &out, ok);
            }
            "message" => {
                let role = val.get("role").and_then(Value::as_str).unwrap_or("");
                if let Some(m) = val.get("message") {
                    if let Some(model) = m.get("model").and_then(Value::as_str) {
                        turns.set_model(model);
                    }
                    if let Some(usage) = m.get("usage") {
                        let input = usage
                            .get("input_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let output = usage
                            .get("output_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        turns.set_usage(input, output, input + output);
                    }
                }
                let text = val
                    .get("content")
                    .or_else(|| val.get("message").and_then(|m| m.get("content")))
                    .map(extract_text_from_content_value)
                    .unwrap_or_default();
                if role == "user" {
                    turns.push_user(&text, ts);
                } else if role == "assistant" {
                    turns.push_assistant(&text, ts);
                }
            }
            "user" | "assistant" => {
                let text = val
                    .get("content")
                    .or_else(|| val.get("message").and_then(|m| m.get("content")))
                    .map(extract_text_from_content_value)
                    .unwrap_or_default();
                if val.get("type").and_then(Value::as_str) == Some("user") {
                    turns.push_user(&text, ts);
                } else {
                    turns.push_assistant(&text, ts);
                }
            }
            _ => {}
        }
    }

    Ok(turns.finish(
        session_id,
        title_override.as_deref().unwrap_or(fallback_title),
    ))
}

// ============================================================================
// 10. 通用兜底解析（支持用户手动填写任意 .jsonl / .json / .log 目录或文件）
// ============================================================================

pub fn discover_generic_files(
    roots: &[PathBuf],
    builder: &mut IndexBuilder,
    cancel: &AtomicBool,
) -> Result<()> {
    for root in roots {
        walk_files_bounded(root, 4, cancel, |path| {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let supported = name.ends_with(".jsonl")
                || name.ends_with(".jsonl.zst")
                || name.ends_with(".jsonl.zstd")
                || name.ends_with(".json")
                || name.ends_with(".log");
            if !supported {
                return;
            }
            let (created_at, updated_at) = file_times_ms(path);
            let stem = file_stem_clean(path);
            let title = derive_title("", &stem);
            builder.add_session(
                format!("generic:{}:{}", stem, path.to_string_lossy()),
                title.clone(),
                created_at,
                updated_at,
                1,
                ExternalSessionLocator::File {
                    path: path.to_path_buf(),
                    title,
                    cwd: path.parent().map(|p| p.to_string_lossy().into_owned()),
                    created_at,
                    updated_at,
                },
            );
        });
    }
    Ok(())
}

pub fn load_generic_file(
    path: &Path,
    session_id: &str,
    fallback_title: &str,
    cancel: &AtomicBool,
) -> Result<AiConversation> {
    let values = read_jsonl_values(path, cancel).unwrap_or_default();
    let mut turns = TurnAssembler::default();

    if !values.is_empty() {
        let mut expanded = Vec::new();
        for val in values {
            if let Some(msgs) = val.get("messages").and_then(Value::as_array) {
                expanded.extend(msgs.iter().cloned());
            } else {
                expanded.push(val);
            }
        }
        for val in &expanded {
            let ts = parse_ts_ms(
                val.get("timestamp")
                    .or_else(|| val.get("created_at"))
                    .or_else(|| val.get("time")),
            );
            let role = val
                .get("role")
                .or_else(|| val.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let content = val
                .get("content")
                .or_else(|| val.get("text"))
                .or_else(|| val.get("message"))
                .map(extract_text_from_content_value)
                .unwrap_or_default();
            if role.contains("user") || role == "human" {
                turns.push_user(&content, ts);
            } else if role.contains("assistant") || role == "ai" || role == "model" {
                turns.push_assistant(&content, ts);
            }
        }
    }

    let mut conv = turns.finish(session_id, fallback_title);
    if conv.messages.is_empty() {
        let raw = read_text_limited(path, 256 * 1024, cancel)?;
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let mut single = TurnAssembler::default();
            single.push_assistant(&format!("```text\n{trimmed}\n```"), None);
            conv = single.finish(session_id, fallback_title);
        }
    }
    Ok(conv)
}

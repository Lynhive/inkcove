//! 外部 MCP 客户端（Claude Code / Cursor / Codex CLI）配置文件解析与合并写入。
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

use crate::document_range::normalize_text;
use crate::files::FileService;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TomlMultiline {
    None,
    BasicTriple,
    LiteralTriple,
}

/// 将 `inkcove-mcp` 服务条目合并写入 Claude Code / Cursor / Codex CLI 的本地 MCP 配置文件。
/// - Claude Code: `~/.claude.json`（兼容 JSONC 注释与尾随逗号；语法损坏时拒绝覆盖）
/// - Cursor: `~/.cursor/mcp.json`（兼容 JSONC 注释与尾随逗号；语法损坏时拒绝覆盖）
/// - Codex CLI: `~/.codex/config.toml`（原位更新/追加 `[mcp_servers.inkcove]` 并迁移旧 `mochi` 条目，保留既有注释与其他表）
pub fn configure_external_mcp_clients(mcp_bin: &Path, workspace: &Path) -> Result<Vec<String>> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .context("Cannot locate user home directory")?;
    configure_external_mcp_clients_in_home(&home, mcp_bin, workspace)
}

pub fn configure_external_mcp_clients_in_home(
    home: &Path,
    mcp_bin: &Path,
    workspace: &Path,
) -> Result<Vec<String>> {
    if !mcp_bin.is_absolute() {
        bail!(
            "{}",
            mochi_i18n::message(
                "app.agent_config.mcp.absolute_path_required",
                &[("path", mcp_bin.display().to_string())],
            )
        );
    }
    if !mcp_bin.is_file() {
        bail!(
            "{}",
            mochi_i18n::message(
                "app.agent_config.mcp.executable_missing",
                &[("path", mcp_bin.display().to_string())],
            )
        );
    }
    let entry = json!({
        "command": mcp_bin.to_string_lossy(),
        "args": ["--workspace", workspace.to_string_lossy()],
    });
    let claude_path = home.join(".claude.json");
    let cursor_path = home.join(".cursor").join("mcp.json");
    let codex_path = home.join(".codex").join("config.toml");

    // 第一阶段：全部在内存中完成校验与合并；任一既有配置存在无法修复的语法损坏时立即中止，避免覆盖用户原文件。
    let claude_rendered = prepare_json_mcp_config(&claude_path, &entry)?;
    let cursor_rendered = prepare_json_mcp_config(&cursor_path, &entry)?;
    let codex_rendered = prepare_codex_toml_config(&codex_path, mcp_bin, workspace)?;

    // 第二阶段：通过带备份与原子重命名的 FileService::write_file_safe 落盘。
    let fs_svc = FileService::new();
    let planned = [
        ("Claude Code", claude_path, claude_rendered),
        ("Cursor", cursor_path, cursor_rendered),
        ("Codex", codex_path, codex_rendered),
    ];
    let mut configured = Vec::new();
    for (name, path, content) in planned {
        fs_svc
            .write_file_safe(&path, &content)
            .with_context(|| format!("写入 {name} 配置失败 ({})", path.display()))?;
        configured.push(format!("{name} ({})", path.display()));
    }
    Ok(configured)
}

fn prepare_json_mcp_config(path: &Path, inkcove_entry: &Value) -> Result<String> {
    let mut root = if path.exists() {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("无法读取既有配置文件 {}", path.display()))?;
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        if raw.trim().is_empty() {
            json!({})
        } else {
            let sanitized = strip_jsonc_comments_and_trailing_commas(raw).with_context(|| {
                format!(
                    "配置文件 {} 存在语法错误，已拒绝覆盖以保护既有 MCP 配置",
                    path.display()
                )
            })?;
            serde_json::from_str::<Value>(&sanitized).with_context(|| {
                format!(
                    "配置文件 {} 不是合法的 JSON/JSONC，已拒绝覆盖以保护既有 MCP 配置",
                    path.display()
                )
            })?
        }
    } else {
        json!({})
    };

    let Some(root_obj) = root.as_object_mut() else {
        bail!(
            "配置文件 {} 顶层不是 JSON 对象，已拒绝覆盖以保护既有内容",
            path.display()
        );
    };
    if matches!(root_obj.get("mcpServers"), Some(Value::Null)) {
        root_obj.insert("mcpServers".into(), json!({}));
    }
    let servers = root_obj.entry("mcpServers").or_insert_with(|| json!({}));
    let Some(servers_obj) = servers.as_object_mut() else {
        bail!(
            "配置文件 {} 中的 `mcpServers` 不是对象，已拒绝覆盖以保护既有内容",
            path.display()
        );
    };
    servers_obj.remove("mochi");
    servers_obj.insert("inkcove".into(), inkcove_entry.clone());
    Ok(format!("{}\n", serde_json::to_string_pretty(&root)?))
}

pub(super) fn strip_jsonc_comments_and_trailing_commas(input: &str) -> Result<String> {
    let mut without_comments = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;

    while let Some(ch) = chars.next() {
        if in_string {
            without_comments.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                without_comments.push(ch);
            }
            '/' => match chars.peek().copied() {
                Some('/') => {
                    chars.next();
                    while let Some(&next) = chars.peek() {
                        if next == '\n' {
                            break;
                        }
                        chars.next();
                    }
                }
                Some('*') => {
                    chars.next();
                    let mut closed = false;
                    while let Some(c) = chars.next() {
                        if c == '\n' {
                            without_comments.push('\n');
                        } else if c == '*' && chars.peek() == Some(&'/') {
                            chars.next();
                            without_comments.push(' ');
                            closed = true;
                            break;
                        }
                    }
                    if !closed {
                        bail!("Unterminated block comment `/*`");
                    }
                }
                _ => without_comments.push('/'),
            },
            _ => without_comments.push(ch),
        }
    }
    if in_string {
        bail!("Unterminated string literal");
    }

    let bytes = without_comments.as_bytes();
    let mut out = String::with_capacity(without_comments.len());
    let mut idx = 0;
    let mut str_mode = false;
    let mut str_esc = false;
    while idx < bytes.len() {
        let ch = without_comments[idx..]
            .chars()
            .next()
            .expect("UTF-8 boundary");
        let step = ch.len_utf8();
        if str_mode {
            out.push(ch);
            if str_esc {
                str_esc = false;
            } else if ch == '\\' {
                str_esc = true;
            } else if ch == '"' {
                str_mode = false;
            }
            idx += step;
            continue;
        }
        if ch == '"' {
            str_mode = true;
            out.push(ch);
            idx += step;
            continue;
        }
        if ch == ',' {
            let mut look = idx + 1;
            while look < bytes.len() && matches!(bytes[look], b' ' | b'\t' | b'\r' | b'\n') {
                look += 1;
            }
            if look < bytes.len() && matches!(bytes[look], b'}' | b']') {
                idx += 1;
                continue;
            }
        }
        out.push(ch);
        idx += step;
    }
    Ok(out)
}

fn prepare_codex_toml_config(path: &Path, mcp_bin: &Path, workspace: &Path) -> Result<String> {
    let section_block = format!(
        "[mcp_servers.inkcove]\ncommand = {}\nargs = [\"--workspace\", {}]",
        toml_basic_string(&mcp_bin.to_string_lossy()),
        toml_basic_string(&workspace.to_string_lossy()),
    );
    if !path.exists() {
        return Ok(format!("{section_block}\n"));
    }
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("无法读取既有 Codex 配置 {}", path.display()))?;
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
    if raw.trim().is_empty() {
        return Ok(format!("{section_block}\n"));
    }

    let ending = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let norm = normalize_text(raw);
    let mut lines: Vec<String> = norm.split('\n').map(str::to_owned).collect();
    if norm.ends_with('\n') && lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }

    let mut ml = TomlMultiline::None;
    let mut current_table: Vec<String> = Vec::new();
    let mut server_ranges: Vec<(String, usize, usize)> = Vec::new();
    let mut inline_server_lines: Vec<usize> = Vec::new();
    let mut seen_servers = std::collections::HashSet::new();

    for (line_idx, line) in lines.iter().enumerate() {
        let prev_ml = ml;
        ml = advance_toml_line_state(line, ml).with_context(|| {
            format!(
                "Codex 配置文件 {} 第 {} 行存在语法错误，已拒绝覆盖以保护既有配置",
                path.display(),
                line_idx + 1
            )
        })?;
        if prev_ml != TomlMultiline::None {
            continue;
        }
        let code = strip_toml_line_comment(line);
        let trimmed = code.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') {
            if let Some((_, _start, end)) = server_ranges.last_mut() {
                if *end == usize::MAX {
                    *end = line_idx;
                }
            }
            let header = parse_toml_table_header(trimmed).with_context(|| {
                format!(
                    "Codex 配置文件 {} 第 {} 行表头语法无效，已拒绝覆盖以保护既有配置",
                    path.display(),
                    line_idx + 1
                )
            })?;
            if header.len() == 2
                && header[0] == "mcp_servers"
                && matches!(header[1].as_str(), "inkcove" | "mochi")
            {
                let name = &header[1];
                if !seen_servers.insert(name.clone()) {
                    bail!(
                        "Codex 配置文件 {} 存在重复的 [mcp_servers.{name}] 表，已拒绝自动覆盖",
                        path.display(),
                    );
                }
                server_ranges.push((name.clone(), line_idx, usize::MAX));
            }
            current_table = header;
            continue;
        }

        if let Some((key, rhs)) = split_toml_assignment(trimmed) {
            if current_table.is_empty() && key == "mcp_servers" {
                bail!(
                    "Codex 配置文件 {} 将 `mcp_servers` 定义为内联值而非 `[mcp_servers.*]` 表，已拒绝覆盖以保护既有配置",
                    path.display()
                );
            }
            if current_table.as_slice() == ["mcp_servers"] && matches!(key, "inkcove" | "mochi") {
                if !seen_servers.insert(key.to_owned()) {
                    bail!(
                        "Codex 配置文件 {} 存在重复的 [mcp_servers.{key}] 表，已拒绝自动覆盖",
                        path.display(),
                    );
                }
                if rhs.starts_with('{') && !rhs.ends_with('}') {
                    bail!(
                        "Codex 配置文件 {} 中 `mcp_servers.{key}` 为多行内联表，请手动调整后再试",
                        path.display()
                    );
                }
                inline_server_lines.push(line_idx);
            }
        }
    }

    if ml != TomlMultiline::None {
        bail!(
            "Codex 配置文件 {} 存在未闭合的多行字符串，已拒绝覆盖以保护既有配置",
            path.display()
        );
    }

    for &idx in inline_server_lines.iter().rev() {
        lines.remove(idx);
        for (_, start, end) in &mut server_ranges {
            if idx < *start {
                *start -= 1;
            }
            if *end != usize::MAX && idx < *end {
                *end -= 1;
            }
        }
    }

    let replacement_lines: Vec<String> = section_block.split('\n').map(str::to_owned).collect();
    if !server_ranges.is_empty() {
        let replacement_start = server_ranges
            .iter()
            .find(|(name, _, _)| name == "inkcove")
            .unwrap_or(&server_ranges[0])
            .1;
        for (_, start, raw_end) in server_ranges.into_iter().rev() {
            let end = raw_end.min(lines.len());
            let mut block = Vec::new();
            if start == replacement_start {
                block = replacement_lines.clone();
                if end < lines.len() {
                    block.push(String::new());
                }
            }
            lines.splice(start..end, block);
        }
    } else {
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.extend(replacement_lines);
    }

    Ok(format!("{}{ending}", lines.join(ending)))
}

fn toml_basic_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn advance_toml_line_state(line: &str, mut mode: TomlMultiline) -> Result<TomlMultiline> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match mode {
            TomlMultiline::BasicTriple => {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i..].starts_with(b"\"\"\"") {
                    i += 3;
                    while i < bytes.len() && bytes[i] == b'"' {
                        i += 1;
                    }
                    mode = TomlMultiline::None;
                    continue;
                }
                i += 1;
            }
            TomlMultiline::LiteralTriple => {
                if bytes[i..].starts_with(b"'''") {
                    i += 3;
                    while i < bytes.len() && bytes[i] == b'\'' {
                        i += 1;
                    }
                    mode = TomlMultiline::None;
                    continue;
                }
                i += 1;
            }
            TomlMultiline::None => {
                if bytes[i] == b'#' {
                    break;
                }
                if bytes[i..].starts_with(b"\"\"\"") {
                    mode = TomlMultiline::BasicTriple;
                    i += 3;
                    continue;
                }
                if bytes[i..].starts_with(b"'''") {
                    mode = TomlMultiline::LiteralTriple;
                    i += 3;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    let mut closed = false;
                    while i < bytes.len() {
                        if bytes[i] == b'\\' {
                            i += 2;
                            continue;
                        }
                        if bytes[i] == b'"' {
                            closed = true;
                            i += 1;
                            break;
                        }
                        i += 1;
                    }
                    if !closed {
                        bail!("Unterminated basic string");
                    }
                    continue;
                }
                if bytes[i] == b'\'' {
                    i += 1;
                    let mut closed = false;
                    while i < bytes.len() {
                        if bytes[i] == b'\'' {
                            closed = true;
                            i += 1;
                            break;
                        }
                        i += 1;
                    }
                    if !closed {
                        bail!("Unterminated literal string");
                    }
                    continue;
                }
                i += 1;
            }
        }
    }
    Ok(mode)
}

fn strip_toml_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'#' => return &line[..i],
            b'"' => {
                if bytes[i..].starts_with(b"\"\"\"") {
                    return line;
                }
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            b'\'' => {
                if bytes[i..].starts_with(b"'''") {
                    return line;
                }
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\'' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }
    line
}

fn parse_toml_table_header(trimmed: &str) -> Result<Vec<String>> {
    let inner = if let Some(rest) = trimmed.strip_prefix("[[") {
        rest.strip_suffix("]]")
            .context("Malformed TOML array-of-tables header")?
    } else if let Some(rest) = trimmed.strip_prefix('[') {
        rest.strip_suffix(']')
            .context("Malformed TOML table header")?
    } else {
        bail!("Not a TOML table header");
    };
    let mut segments = Vec::new();
    let mut cur = String::new();
    let mut chars = inner.trim().chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '.' => {
                let seg = cur.trim();
                if seg.is_empty() {
                    bail!("Empty TOML key segment");
                }
                segments.push(seg.to_owned());
                cur.clear();
            }
            '"' => {
                let mut s = String::new();
                let mut esc = false;
                let mut closed = false;
                for c in chars.by_ref() {
                    if esc {
                        s.push(c);
                        esc = false;
                    } else if c == '\\' {
                        esc = true;
                    } else if c == '"' {
                        closed = true;
                        break;
                    } else {
                        s.push(c);
                    }
                }
                if !closed {
                    bail!("Unterminated quoted TOML key");
                }
                cur.push_str(&s);
            }
            '\'' => {
                let mut s = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == '\'' {
                        closed = true;
                        break;
                    }
                    s.push(c);
                }
                if !closed {
                    bail!("Unterminated literal TOML key");
                }
                cur.push_str(&s);
            }
            c => cur.push(c),
        }
    }
    let tail = cur.trim();
    if tail.is_empty() {
        bail!("Empty TOML table header");
    }
    segments.push(tail.to_owned());
    Ok(segments)
}

fn split_toml_assignment(trimmed: &str) -> Option<(&str, &str)> {
    let eq = trimmed.find('=')?;
    let key = trimmed[..eq].trim().trim_matches('"').trim_matches('\'');
    let rhs = trimmed[eq + 1..].trim();
    (!key.is_empty()).then_some((key, rhs))
}

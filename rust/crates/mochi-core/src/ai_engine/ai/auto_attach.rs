//! AI 读取或修改文档后自动挂载：从一次运行的工具往返中找出被引用 / 被修改的文档。
//!
//! 只认成功的工具结果；只挂载工作区内真实存在的文件，`.mochi` 等内部目录与
//! 工作区外的路径一律跳过，避免把模型自行拼出的路径关联到会话上。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::models::AiMessage;

/// 自动挂载的两种类型，写在挂载记录的 `attachmentType` 字段里。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AttachmentType {
    /// AI 读取或使用了文档内容。
    Reference,
    /// AI 修改了文档。
    Modification,
}

impl AttachmentType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Modification => "modification",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "reference" => Some(Self::Reference),
            "modification" => Some(Self::Modification),
            _ => None,
        }
    }
}

/// 工具名 → (类型, 参数中的路径字段)。
fn classify(tool: &str) -> Option<(AttachmentType, &'static [&'static str])> {
    use AttachmentType::*;
    Some(match tool {
        "file_read"
        | "base_get_schema"
        | "base_query_records"
        | "comment_list"
        | "annotation_list"
        | "document_blocks_list"
        | "document_block_read" => (Reference, &["path"]),
        "file_write"
        | "base_create_record"
        | "base_create_records"
        | "base_update_record"
        | "document_stream_edit" => (Modification, &["path"]),
        "path_rename" => (Modification, &["newPath"]),
        "subdocument_create" => (Modification, &[]),
        _ => return None,
    })
}

fn succeeded(result: &str) -> Option<Value> {
    let value = serde_json::from_str::<Value>(result).unwrap_or(Value::Null);
    if value.get("ok").and_then(Value::as_bool) == Some(false) || value.get("error").is_some() {
        return None;
    }
    Some(value)
}

/// 把工具给出的路径解析为工作区内存在的文件；不满足条件时返回 `None`。
pub fn resolve_document(workspace: &Path, raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() || raw.contains("://") {
        return None;
    }
    let candidate = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        workspace.join(raw)
    };
    let root = workspace.canonicalize().ok()?;
    let file = candidate.canonicalize().ok()?;
    if !file.is_file() || !crate::paths::path_is_within(&root, &file) {
        return None;
    }
    let relative = file.strip_prefix(&root).ok()?;
    if relative
        .components()
        .any(|part| part.as_os_str().to_string_lossy().starts_with(".mochi"))
    {
        return None;
    }
    // 保留工具给出的写法（未经 `\\?\` 规范化），与手动挂载记录的路径形态一致。
    Some(if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        workspace.join(raw)
    })
}

/// 从一次运行的往返记录收集要自动挂载的文档。同一文档既被读取又被修改时只记「修改」。
pub fn collect(
    transcript: &[AiMessage],
    workspace: &Path,
    enabled: &[AttachmentType],
) -> Vec<(PathBuf, AttachmentType)> {
    let mut calls: HashMap<&str, (&str, Value)> = HashMap::new();
    for message in transcript {
        for call in message.tool_calls.iter().flatten() {
            let args =
                serde_json::from_str::<Value>(&call.function.arguments).unwrap_or(Value::Null);
            calls.insert(call.id.as_str(), (call.function.name.as_str(), args));
        }
    }
    let mut found: Vec<(PathBuf, AttachmentType)> = Vec::new();
    for message in transcript.iter().filter(|m| m.role == "tool") {
        let Some((name, args)) = message.tool_call_id.as_deref().and_then(|id| calls.get(id))
        else {
            continue;
        };
        let Some((kind, keys)) = classify(name) else {
            continue;
        };
        if !enabled.contains(&kind) {
            continue;
        }
        let Some(result) = succeeded(message.content.as_deref().unwrap_or("")) else {
            continue;
        };
        let raw_paths = keys
            .iter()
            .filter_map(|key| args.get(*key).and_then(Value::as_str))
            .chain(
                result
                    .get("path")
                    .and_then(Value::as_str)
                    .filter(|_| keys.is_empty()),
            )
            .map(str::to_owned)
            .collect::<Vec<_>>();
        for raw in raw_paths {
            let Some(path) = resolve_document(workspace, &raw) else {
                continue;
            };
            let key = crate::paths::to_forward_slashes(&path.to_string_lossy()).to_lowercase();
            match found.iter_mut().find(|(existing, _)| {
                crate::paths::to_forward_slashes(&existing.to_string_lossy()).to_lowercase() == key
            }) {
                Some((_, existing)) => *existing = (*existing).max(kind),
                None => found.push((path, kind)),
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::models::{AiToolCall, AiToolFunction};

    fn call(id: &str, name: &str, args: Value) -> AiMessage {
        let mut message = AiMessage::new("assistant", "");
        message.tool_calls = Some(vec![AiToolCall {
            id: id.into(),
            function: AiToolFunction {
                name: name.into(),
                arguments: args.to_string(),
            },
            ..Default::default()
        }]);
        message
    }
    fn result(id: &str, content: &str) -> AiMessage {
        let mut message = AiMessage::new("tool", content);
        message.tool_call_id = Some(id.into());
        message
    }

    #[test]
    fn collects_successful_reads_and_writes_inside_the_workspace_only() {
        let root = crate::test_support::TempWorkspace::new("mochi-auto-attach-");
        std::fs::create_dir_all(root.join(".mochi")).unwrap();
        for name in ["a.md", "b.md", ".mochi/internal.md"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        let _outside_directory = crate::test_support::TempWorkspace::new("mochi-test-file-");
        let outside = _outside_directory.join("fixture.md");
        std::fs::write(&outside, "x").unwrap();
        let transcript = vec![
            call("1", "file_read", serde_json::json!({"path": "a.md"})),
            result("1", r#"{"ok":true,"content":"x"}"#),
            call("2", "file_read", serde_json::json!({"path": "b.md"})),
            result("2", r#"{"ok":false,"error":"denied"}"#),
            call("3", "file_write", serde_json::json!({"path": "a.md"})),
            result("3", r#"{"ok":true}"#),
            call(
                "4",
                "file_read",
                serde_json::json!({"path": ".mochi/internal.md"}),
            ),
            result("4", r#"{"ok":true}"#),
            call(
                "5",
                "file_read",
                serde_json::json!({"path": outside.to_string_lossy()}),
            ),
            result("5", r#"{"ok":true}"#),
            call("6", "file_read", serde_json::json!({"path": "missing.md"})),
            result("6", r#"{"ok":true}"#),
            call("7", "web_search", serde_json::json!({"path": "b.md"})),
            result("7", r#"{"ok":true}"#),
        ];
        let all = [AttachmentType::Reference, AttachmentType::Modification];
        let found = collect(&transcript, &root, &all);
        assert_eq!(
            found,
            vec![(root.join("a.md"), AttachmentType::Modification)]
        );
        let references = collect(&transcript, &root, &[AttachmentType::Reference]);
        assert_eq!(
            references,
            vec![(root.join("a.md"), AttachmentType::Reference)]
        );
        assert!(collect(&transcript, &root, &[]).is_empty());

        let _ = std::fs::remove_file(&outside);
    }
}

#[cfg(test)]
mod mount_tests {
    use super::AttachmentType;
    use crate::ai::document_mounts::{AiDocumentMountService, CreateMountInput, MountScope};

    fn input(root: &std::path::Path, name: &str, message: &str) -> CreateMountInput {
        CreateMountInput {
            session_id: "s1".into(),
            scope: MountScope::Message,
            message_id: Some(message.into()),
            user_message_id: None,
            document_path: root.join(name).to_string_lossy().into_owned(),
            session_title: "会话".into(),
            snippet: String::new(),
            created_at: Some(1),
        }
    }

    #[test]
    fn typed_mounts_deduplicate_upgrade_and_leave_manual_mounts_alone() {
        let root = crate::test_support::TempWorkspace::new("mochi-typed-mounts-");
        let service = AiDocumentMountService::new(&root);
        service
            .add_mounts(vec![input(&root, "manual.md", "m1")])
            .unwrap();
        let created = service
            .add_typed_mounts(vec![
                (input(&root, "a.md", "m1"), AttachmentType::Reference),
                (
                    input(&root, "manual.md", "m1"),
                    AttachmentType::Modification,
                ),
            ])
            .unwrap();
        assert_eq!(created.len(), 1);
        assert_eq!(
            created[0].attachment_type(),
            Some(AttachmentType::Reference)
        );
        // Repeating is a no-op; modifying the referenced document upgrades it.
        assert!(service
            .add_typed_mounts(vec![(
                input(&root, "a.md", "m1"),
                AttachmentType::Reference
            )])
            .unwrap()
            .is_empty());
        let upgraded = service
            .add_typed_mounts(vec![(
                input(&root, "a.md", "m1"),
                AttachmentType::Modification,
            )])
            .unwrap();
        assert_eq!(upgraded.len(), 1);
        let index = service.load();
        assert_eq!(index.mounts.len(), 2);
        let manual = index
            .mounts
            .iter()
            .find(|m| m.document_relative_path().ends_with("manual.md"))
            .unwrap();
        assert_eq!(manual.attachment_type(), None);
        let auto = index
            .mounts
            .iter()
            .find(|m| m.document_relative_path().ends_with("a.md"))
            .unwrap();
        assert_eq!(auto.attachment_type(), Some(AttachmentType::Modification));
    }
}

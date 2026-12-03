//! 临时文档只写入会话隔离的草稿区；正式工作区的创建由 UI 采用入口审批。

use super::{ToolArgs, ToolExecutor, ToolOutcome};
use crate::ai::{models::AiToolDefinition, permission::AiToolAction, tools::host::ToolHost};
use serde_json::json;
use std::sync::Arc;

pub const WRITE_TOOL: &str = "temporary_document_write";
pub const READ_TOOL: &str = "temporary_document_read";

pub struct TemporaryDocumentToolExecutor {
    host: Arc<dyn ToolHost>,
}

impl TemporaryDocumentToolExecutor {
    pub fn new(host: Arc<dyn ToolHost>) -> Self {
        Self { host }
    }
}

impl ToolExecutor for TemporaryDocumentToolExecutor {
    fn handles(&self, name: &str) -> bool {
        self.host.supports_temporary_documents() && matches!(name, WRITE_TOOL | READ_TOOL)
    }

    fn required_actions(
        &self,
        name: &str,
        _args: &ToolArgs,
    ) -> Vec<(AiToolAction, Option<String>)> {
        match name {
            WRITE_TOOL => vec![(AiToolAction::WriteFile, None)],
            READ_TOOL => vec![(AiToolAction::ReadFile, None)],
            _ => Vec::new(),
        }
    }

    fn call(&self, name: &str, args: &ToolArgs) -> ToolOutcome {
        match name {
            WRITE_TOOL => {
                let title = args.str_required("title")?.trim();
                let content = args.str_required("content")?;
                let draft_id = args.str_opt("draftId");
                self.host.write_temporary_document(draft_id, title, content)
            }
            READ_TOOL => self
                .host
                .read_temporary_document(args.str_required("draftId")?),
            _ => Err(format!("未知临时文档工具：{name}")),
        }
    }
}

pub fn definitions() -> Vec<AiToolDefinition> {
    serde_json::from_value(json!([
        {"type":"function","function":{"name":WRITE_TOOL,"description":"把中间产出或草稿创建/更新到当前 AI 会话隔离的临时文档区；不会写入正式工作区。新建时省略 draftId，更新前先用 temporary_document_read 读取该草稿并复用返回的 draftId。用户可在对话卡片中继续编辑、采用或丢弃。","parameters":{"type":"object","properties":{"draftId":{"type":"string","description":"更新现有草稿时使用 temporary_document_write/read 返回的 ID；省略则新建"},"title":{"type":"string","description":"草稿标题"},"content":{"type":"string","description":"完整 Markdown 草稿内容"}},"required":["title","content"],"additionalProperties":false}}},
        {"type":"function","function":{"name":READ_TOOL,"description":"读取当前 AI 会话中的一份临时文档草稿。修改草稿前先读取完整内容，并将返回的 draftId 交给 temporary_document_write。","parameters":{"type":"object","properties":{"draftId":{"type":"string","description":"temporary_document_write 返回的临时文档 ID"}},"required":["draftId"],"additionalProperties":false}}}
    ]))
    .expect("temporary document schemas")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{
        models::{AiToolCall, AiToolFunction},
        permission::AiPermissionService,
        temporary_documents::TemporaryDocumentStore,
        tools::{host::ToolHost, ToolRegistry},
    };
    use std::path::{Path, PathBuf};

    struct DraftHost {
        root: PathBuf,
    }

    impl ToolHost for DraftHost {
        fn workspace_root(&self) -> &Path {
            &self.root
        }

        fn active_session_id(&self) -> Option<String> {
            Some("session-a".into())
        }

        fn supports_temporary_documents(&self) -> bool {
            true
        }

        fn write_temporary_document(
            &self,
            draft_id: Option<&str>,
            title: &str,
            content: &str,
        ) -> Result<serde_json::Value, String> {
            let draft = TemporaryDocumentStore::new(&self.root).write(
                "session-a",
                draft_id,
                title,
                content,
            )?;
            Ok(json!({"draftId":draft.id,"title":draft.title,"updatedAt":draft.updated_at}))
        }

        fn read_temporary_document(&self, draft_id: &str) -> Result<serde_json::Value, String> {
            let draft = TemporaryDocumentStore::new(&self.root).read("session-a", draft_id)?;
            Ok(json!({"draftId":draft.id,"title":draft.title,"content":draft.content}))
        }
    }

    #[test]
    fn temporary_document_tools_create_update_and_read_without_formal_file_write() {
        let root = crate::test_support::TempWorkspace::new("mochi-temp-tool-");
        let host = Arc::new(DraftHost { root: root.clone() });
        let registry = ToolRegistry::new(Arc::new(AiPermissionService::new(&root)))
            .with(Arc::new(TemporaryDocumentToolExecutor::new(host)));
        let run = |name: &str, args: serde_json::Value| {
            let call = AiToolCall {
                id: "call".into(),
                kind: "function".into(),
                function: AiToolFunction {
                    name: name.into(),
                    arguments: args.to_string(),
                },
            };
            serde_json::from_str::<serde_json::Value>(&registry.execute(&call)).unwrap()
        };
        let created = run(WRITE_TOOL, json!({"title":"分析草稿","content":"第一版"}));
        assert_eq!(created["ok"], true, "{created}");
        let id = created["data"]["draftId"].as_str().unwrap();
        let read = run(READ_TOOL, json!({"draftId":id}));
        assert_eq!(read["data"]["content"], "第一版");
        let updated = run(
            WRITE_TOOL,
            json!({"draftId":id,"title":"分析草稿","content":"第二版"}),
        );
        assert_eq!(updated["ok"], true, "{updated}");
        assert_eq!(
            TemporaryDocumentStore::new(&root)
                .read("session-a", id)
                .unwrap()
                .content,
            "第二版"
        );
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    }
}

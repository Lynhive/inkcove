//! 恢复快照归属于源文档并遵循其访问权限。
use std::sync::Arc;

use serde_json::json;

use super::host::{
    agent_path_basename, resolve_workspace_path, FileChange, PendingFileOperation, ResolveOptions,
    ToolHost,
};
use super::{ToolArgs, ToolExecutor, ToolOutcome};
use crate::ai::models::AiToolDefinition;
use crate::ai::permission::AiToolAction;
use crate::document_backup::DocumentBackupService;

pub fn definitions() -> Vec<AiToolDefinition> {
    serde_json::from_value(json!([
        {"type":"function","function":{
            "name":"document_backup_list",
            "description":"列出文档在 AI 修改前保存的本地恢复快照，含 id、原路径、时间、字节数，并返回当前文档的 currentOriginalHash。恢复时可直接把它作为 originalHash，无需读取大文档全文。用于核实和恢复误改，独立于 Git 历史。path 必须是工作区文档路径。",
            "parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}
        }},
        {"type":"function","function":{
            "name":"document_backup_restore",
            "description":"将文档恢复到 document_backup_list 返回的指定 snapshotId。先从 document_backup_list 取得 currentOriginalHash 并作为 originalHash 传入，或采用当前全文读取返回的 originalHash；无需把大文档全文送入模型。恢复前自动备份当前版本，所以恢复也可撤回。按已有自动执行/手动模式处理，不改变设置。仅 applied 表示已恢复。误改后应使用真实快照恢复，不写入 test、占位说明或编造原文。",
            "parameters":{"type":"object","properties":{"path":{"type":"string"},"snapshotId":{"type":"string"},"originalHash":{"type":"string","description":"document_backup_list 返回的 currentOriginalHash，或当前文档全文读取返回的 originalHash"}},"required":["path","snapshotId","originalHash"],"additionalProperties":false}
        }}
    ])).expect("document backup tool definitions")
}

pub struct DocumentBackupToolExecutor {
    host: Arc<dyn ToolHost>,
}

impl DocumentBackupToolExecutor {
    pub fn new(host: Arc<dyn ToolHost>) -> Self {
        Self { host }
    }

    fn resolve(&self, args: &ToolArgs) -> Result<String, String> {
        resolve_workspace_path(
            self.host.as_ref(),
            Some(args.str_required("path")?),
            ResolveOptions {
                fallback_to_selection: false,
                allow_mochi_dir: false,
            },
        )
    }
}

impl ToolExecutor for DocumentBackupToolExecutor {
    fn handles(&self, name: &str) -> bool {
        matches!(name, "document_backup_list" | "document_backup_restore")
    }

    fn required_actions(&self, name: &str, args: &ToolArgs) -> Vec<(AiToolAction, Option<String>)> {
        let action = if name == "document_backup_restore" {
            AiToolAction::WriteFile
        } else {
            AiToolAction::ReadFile
        };
        vec![(action, self.resolve(args).ok())]
    }

    fn call(&self, name: &str, args: &ToolArgs) -> ToolOutcome {
        let target = self.resolve(args)?;
        let service = DocumentBackupService::new(self.host.workspace_root())
            .map_err(|error| error.to_string())?;
        match name {
            "document_backup_list" => {
                let snapshots = service.list(&target).map_err(|error| error.to_string())?;
                let source = self.host.read_document_text(&target)?;
                let current_hash = crate::document_range::hash_text(
                    &crate::document_range::normalize_text(&source),
                );
                Ok(
                    json!({"path": target, "count": snapshots.len(), "snapshots": snapshots,
                    "currentOriginalHash": current_hash}),
                )
            }
            "document_backup_restore" => {
                let id = args.str_required("snapshotId")?;
                let hash = args.str_required("originalHash")?;
                let source = self.host.read_document_text(&target)?;
                if crate::document_range::hash_text(&crate::document_range::normalize_text(&source))
                    != hash
                {
                    return Err(
                        "当前文档已变化，未恢复；请重新调用 document_backup_list 后采用 currentOriginalHash，或重新读取全文后采用 originalHash".into(),
                    );
                }
                if self.host.should_propose(&target) {
                    let content = service
                        .read_text(&target, id)
                        .map_err(|error| error.to_string())?;
                    return self.host.submit_proposal(PendingFileOperation {
                        kind: "overwrite".into(),
                        path: target.clone(),
                        new_path: None,
                        title: agent_path_basename(&target),
                        summary: format!("恢复文档快照 {id}"),
                        content: Some(content),
                        previous_content: Some(source),
                        entries: Vec::new(),
                        reason: "document-backup-restore".into(),
                    });
                }
                let disk = std::fs::read_to_string(&target).map_err(|error| error.to_string())?;
                if crate::document_range::normalize_text(&disk)
                    != crate::document_range::normalize_text(&source)
                {
                    return Err("磁盘原文与读取版本不一致，未恢复；请重新读取文档".into());
                }
                let backup = service
                    .restore(&target, id, &disk)
                    .map_err(|error| error.to_string())?;
                self.host.notify_change(FileChange::Write {
                    path: target.clone(),
                });
                Ok(json!({"status":"applied", "applied":true, "path":target,
                    "restoredFrom":id, "backup":backup, "message":"已恢复快照；恢复前版本也已备份"}))
            }
            _ => Err(format!("未知文档备份工具: {name}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::models::{AiToolCall, AiToolFunction};
    use crate::ai::permission::{AiPermissionLevel, AiPermissionService};
    use crate::ai::tools::ToolRegistry;
    use serde_json::Value;
    use std::path::{Path, PathBuf};

    struct AutoHost(PathBuf);
    impl ToolHost for AutoHost {
        fn workspace_root(&self) -> &Path {
            &self.0
        }
        fn should_propose(&self, _: &str) -> bool {
            false
        }
    }

    struct TestWorkspace(crate::test_support::TempWorkspace);
    impl TestWorkspace {
        fn new() -> Self {
            let root = crate::test_support::TempWorkspace::new("mochi-backup-tools-large-test-");
            Self(root.canonicalized())
        }
    }

    #[test]
    fn large_document_list_supplies_hash_for_automatic_restore_without_full_read() {
        let workspace = TestWorkspace::new();
        let root = &workspace.0;
        let path = root.join("large.md");
        let mut original = "a\r\nb\nc\rd\n".repeat((2 * 1024 * 1024) / 9);
        original.push_str(&"a".repeat(2 * 1024 * 1024 - original.len()));
        let current = original.replace('a', "x");
        assert_eq!(current.len(), 2 * 1024 * 1024);
        std::fs::write(&path, &original).unwrap();
        let service = DocumentBackupService::new(root).unwrap();
        let snapshot = service
            .replace(&path, &original, &current)
            .unwrap()
            .unwrap();
        let registry = ToolRegistry::new(Arc::new(AiPermissionService::new(root))).with(Arc::new(
            DocumentBackupToolExecutor::new(Arc::new(AutoHost(root.to_path_buf()))),
        ));
        let run = |name: &str, args: Value| -> Value {
            serde_json::from_str(&registry.execute(&AiToolCall {
                id: "large-backup-test".into(),
                kind: "function".into(),
                function: AiToolFunction {
                    name: name.into(),
                    arguments: args.to_string(),
                },
            }))
            .unwrap()
        };
        let listed = run("document_backup_list", json!({"path":"large.md"}));
        assert_eq!(listed["ok"], true, "{listed}");
        assert_eq!(
            listed["data"]["currentOriginalHash"],
            crate::document_range::hash_text(&crate::document_range::normalize_text(&current))
        );
        assert!(listed["data"].get("content").is_none());
        let restored = run(
            "document_backup_restore",
            json!({
                "path":"large.md", "snapshotId": snapshot.id,
                "originalHash": listed["data"]["currentOriginalHash"],
            }),
        );
        assert_eq!(restored["ok"], true, "{restored}");
        assert_eq!(restored["data"]["applied"], true, "{restored}");
        assert_eq!(restored["data"]["status"], "applied");
        assert!(restored["data"].get("pendingFileOperation").is_none());
        assert_eq!(std::fs::read(&path).unwrap(), original.as_bytes());
        let current_id = restored["data"]["backup"]["id"].as_str().unwrap();
        assert_eq!(service.read_text(&path, current_id).unwrap(), current);
    }

    #[test]
    fn recovery_tools_bind_snapshots_to_document_and_preserve_current_version() {
        let workspace = TestWorkspace::new();
        let root = &workspace.0;
        let path = root.join("a.md");
        std::fs::write(&path, "原文\r\n").unwrap();
        std::fs::write(root.join("other.md"), "其他文章").unwrap();
        let service = DocumentBackupService::new(root).unwrap();
        let snapshot = service.replace(&path, "原文\r\n", "new").unwrap().unwrap();
        let permissions = Arc::new(AiPermissionService::new(root));
        let registry = ToolRegistry::new(permissions.clone()).with(Arc::new(
            DocumentBackupToolExecutor::new(Arc::new(AutoHost(root.to_path_buf()))),
        ));
        let run = |name: &str, args: Value| -> Value {
            serde_json::from_str(&registry.execute(&AiToolCall {
                id: "backup-test".into(),
                kind: "function".into(),
                function: AiToolFunction {
                    name: name.into(),
                    arguments: args.to_string(),
                },
            }))
            .unwrap()
        };
        let id = serde_json::to_value(&snapshot).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            run("document_backup_list", json!({"path":"a.md"}))["data"]["count"],
            1
        );
        assert_eq!(
            run("document_backup_list", json!({"path":"../escape.md"}))["ok"],
            false
        );
        assert_eq!(
            run(
                "document_backup_restore",
                json!({"path":"a.md","snapshotId":id,"originalHash":"stale"})
            )["ok"],
            false
        );
        assert_eq!(
            run(
                "document_backup_restore",
                json!({"path":"other.md","snapshotId":id,"originalHash":crate::document_range::hash_text("其他文章")})
            )["ok"],
            false
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        let restored = run(
            "document_backup_restore",
            json!({"path":"a.md","snapshotId":id,"originalHash":crate::document_range::hash_text("new")}),
        );
        assert_eq!(restored["data"]["applied"], true, "{restored}");
        assert_eq!(std::fs::read(&path).unwrap(), "原文\r\n".as_bytes());
        let current_id = restored["data"]["backup"]["id"].as_str().unwrap();
        assert_eq!(service.read_text(&path, current_id).unwrap(), "new");
        permissions
            .set_folder_permission(&path.to_string_lossy(), AiPermissionLevel::ReadOnly)
            .unwrap();
        assert_eq!(
            run(
                "document_backup_restore",
                json!({"path":"a.md","snapshotId":current_id,"originalHash":crate::document_range::hash_text("原文\n")})
            )["ok"],
            false
        );
        assert_eq!(std::fs::read(&path).unwrap(), "原文\r\n".as_bytes());
    }
}

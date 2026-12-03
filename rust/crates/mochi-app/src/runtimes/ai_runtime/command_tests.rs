use super::*;
use mochi_core::ai::permission::{ActionPermissions, AiToolAction};
use mochi_core::ai::tools::{
    script_tools::ScriptToolExecutor, shell_tools::ShellToolExecutor, ToolArgs, ToolExecutor,
};
use serde_json::{json, Value};

struct Fixture {
    host: Arc<AppHost>,
    settings: Arc<SettingsService>,
    queue: Arc<crate::export_requests::Queue>,
    // Drop settings/queue before cleaning their files; SettingsService flushes on drop.
    _scratch: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
        settings.set("app.ai.editApplyMode", "auto");
        let permissions = Arc::new(AiPermissionService::new(&root));
        let mut actions = ActionPermissions::default();
        actions.set(AiToolAction::ExecuteCommand, true);
        permissions.set_action_permissions(actions);
        let queue = Arc::new(crate::export_requests::Queue::new(&root, &root).unwrap());
        // A stale approval snapshot must not override the live automatic setting.
        let host = Arc::new(
            AppHost::new(
                &root,
                Arc::new(Mutex::new(HostSnapshot {
                    edit_apply_mode: "approve".into(),
                    ..Default::default()
                })),
                permissions,
                || {},
            )
            .with_runtime_settings(settings.clone())
            .with_export_queue(Some(queue.clone())),
        );
        Self {
            host,
            settings,
            queue,
            _scratch: root_dir,
        }
    }

    fn script(&self, code: &str, intent: &str) -> Result<Value, String> {
        ScriptToolExecutor::new(self.host.clone()).call(
            "script_run",
            &ToolArgs::from_value(json!({
                "language":"cmd", "code":code, "summary":"test output",
                "intent":intent, "timeoutMs":5000
            })),
        )
    }
}

#[test]
fn automatic_commands_return_outputs_without_pending_cards() {
    let f = Fixture::new();
    let tool = ScriptToolExecutor::new(f.host.clone());
    let environment = tool
        .call("script_environment", &ToolArgs::from_value(json!({})))
        .unwrap();
    assert_eq!(environment["requiresApproval"], false);
    for intent in ["inspect", "preview", "apply"] {
        let result = f
            .script("@echo off\necho automatic-script-result", intent)
            .unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["exitCode"], 0);
        assert_eq!(result["autoApproved"], true);
        assert!(result["stdout"]
            .as_str()
            .unwrap()
            .contains("automatic-script-result"));
        assert!(result.get("pendingShellCommand").is_none());
        assert!(result.get("message").is_none());
    }
    let result = ShellToolExecutor::new(f.host.clone())
        .call(
            "shell_run",
            &ToolArgs::from_value(
                json!({"command":"Write-Output 'automatic-shell-result'", "timeoutMs":5000}),
            ),
        )
        .unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert!(result["stdout"]
        .as_str()
        .unwrap()
        .contains("automatic-shell-result"));
    assert!(result.get("pendingShellCommand").is_none());
    assert!(f.queue.pending().is_empty());

    // Changing the setting during a run must apply to the next tool invocation.
    f.settings.set("app.ai.editApplyMode", "approve");
    let environment = tool
        .call("script_environment", &ToolArgs::from_value(json!({})))
        .unwrap();
    assert_eq!(environment["requiresApproval"], true);
    let pending = f.script("echo should-wait", "inspect").unwrap();
    assert_eq!(pending["pendingShellCommand"]["status"], "pending");
    assert!(pending.get("stdout").is_none());
    assert_eq!(f.queue.pending().len(), 1);
}

#[test]
fn automatic_commands_preserve_failures_permissions_and_cancellation() {
    let f = Fixture::new();
    let result = f
        .script("@echo off\necho failed-output\nexit /b 7", "inspect")
        .unwrap();
    assert_eq!(result["ok"], false);
    assert_eq!(result["exitCode"], 7);
    assert!(result["stdout"].as_str().unwrap().contains("failed-output"));
    assert!(result.get("pendingShellCommand").is_none());

    f.host
        .command_cancel
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let cancelled = f.script("echo should-not-run", "inspect").unwrap();
    assert_eq!(cancelled["ok"], false);
    assert_eq!(cancelled["stdout"], "");
    f.host
        .permissions
        .set_action_permissions(ActionPermissions::default());
    assert!(f.script("echo forbidden", "inspect").is_err());
    assert!(f.queue.pending().is_empty());
}

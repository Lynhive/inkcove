//! 将 Codex 原生执行策略映射至 Inkcove 显式指定的执行模式。
use crate::ai::agent_runner::AgentMode;
use serde_json::{json, Value};

pub(super) const BUILTIN_TOOL_POLICY: &str = "\
Use only the dynamic tools explicitly supplied by Inkcove. Never use native shell, patch, MCP, app, \
browser, subagent, or permission-request tools. Inkcove executes its supplied tools in the host \
and enforces its own action permissions, path permissions, and automatic/manual approval mode. \
All dynamic tools supplied in this turn are already available; after skill_load, continue \
the requested work without waiting for another user message. \
Native Codex sandbox labels do not describe the permissions of Inkcove's host tools. \
When the user requests a supported file action, call the supplied Inkcove tool and use its actual \
result; do not claim a file is read-only or request write access merely from native sandbox labels. \
A pending result is an unapproved proposal, not a completed write. Report success only after \
the tool confirms execution. If the action has no Inkcove tool, explain that it is unavailable.";

#[derive(Clone, Copy)]
pub(super) struct ExecutionPolicy {
    bypass: bool,
}

impl ExecutionPolicy {
    pub(super) fn new(automatic_execution: bool, mode: AgentMode) -> Self {
        Self {
            bypass: automatic_execution && mode == AgentMode::Agent,
        }
    }

    pub(super) fn apply_thread(self, params: &mut Value) {
        params["approvalPolicy"] = json!("never");
        // app-server uses the config enum here, not the turn policy enum.
        params["sandbox"] = json!(if self.bypass {
            "danger-full-access"
        } else {
            "read-only"
        });
    }

    pub(super) fn apply_turn(self, params: &mut Value) {
        params["approvalPolicy"] = json!("never");
        params["sandboxPolicy"] = json!({
            "type": if self.bypass { "dangerFullAccess" } else { "readOnly" }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_automatic_agent_requests_bypass_both_native_permission_layers() {
        for (automatic, mode, sandbox, kind) in [
            (
                true,
                AgentMode::Agent,
                "danger-full-access",
                "dangerFullAccess",
            ),
            (false, AgentMode::Agent, "read-only", "readOnly"),
            (true, AgentMode::QuestionAnswer, "read-only", "readOnly"),
            (false, AgentMode::QuestionAnswer, "read-only", "readOnly"),
        ] {
            let policy = ExecutionPolicy::new(automatic, mode);
            let mut thread = json!({"dynamicTools": [{"name":"file_write"}], "cwd":"workspace"});
            let mut turn = json!({"threadId":"thread-1", "approvalPolicy":"on-request"});
            policy.apply_thread(&mut thread);
            policy.apply_turn(&mut turn);
            assert_eq!(thread["approvalPolicy"], "never");
            assert_eq!(turn["approvalPolicy"], "never");
            assert_eq!(thread["sandbox"], sandbox);
            assert_eq!(turn["sandboxPolicy"], json!({"type":kind}));
            assert_eq!(thread["dynamicTools"][0]["name"], "file_write");
            assert_eq!(turn["threadId"], "thread-1");
        }
    }
}

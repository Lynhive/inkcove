use super::protocol::Transport;
use crate::ai::cli_common::{
    kill_and_reap, spawn_jsonl_reader, spawn_stderr_drain, write_jsonl_value, JsonlLine,
};
use crate::ai::models::AiError;
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(100);
const MAX_LINE_BYTES: usize = 64 * 1024 * 1024;

/// One app-server child and only that child. Dropping a request never searches
/// for or terminates another process named `codex`.
pub(super) struct ProcessTransport {
    child: Child,
    stdin: ChildStdin,
    stdout: Receiver<JsonlLine>,
}

impl ProcessTransport {
    pub(super) fn spawn(executable: &str) -> Result<Self, AiError> {
        let executable = resolve_executable(executable)?;
        let mut command = Command::new(&executable);
        command
            .args([
                "app-server",
                "--listen",
                "stdio://",
                "--disable",
                "shell_tool",
                "--disable",
                "multi_agent",
                "--disable",
                "hooks",
                "--disable",
                "remote_plugin",
                "--disable",
                "apps",
                "--disable",
                "plugins",
                "--disable",
                "browser_use",
                "--disable",
                "computer_use",
                "--disable",
                "view_image",
                "--disable",
                "sleep_tool",
                "--disable",
                "web_search_request",
                "--config",
                "model_provider=\"openai\"",
                "--config",
                "forced_login_method=\"chatgpt\"",
                "--config",
                "mcp_servers={}",
                "--config",
                "plugins={}",
                "--config",
                "apps._default.enabled=false",
                "--config",
                "web_search=\"disabled\"",
            ])
            .env_remove("OPENAI_API_KEY")
            .env_remove("CODEX_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use mochi_platform::process::HiddenCommandExt;
            command.hide_window();
        }

        let mut child = command.spawn().map_err(|_| {
            AiError::new(
                "无法启动 Codex CLI，请检查可执行文件路径和安装状态",
                "CODEX_START_FAILED",
            )
        })?;

        let Some(stdin) = child.stdin.take() else {
            kill_and_reap(&mut child);
            return Err(AiError::new(
                "Codex app-server 未打开标准输入",
                "CODEX_START_FAILED",
            ));
        };
        let Some(stdout) = child.stdout.take() else {
            kill_and_reap(&mut child);
            return Err(AiError::new(
                "Codex app-server 未打开标准输出",
                "CODEX_START_FAILED",
            ));
        };
        let Some(stderr) = child.stderr.take() else {
            kill_and_reap(&mut child);
            return Err(AiError::new(
                "Codex app-server 未打开标准错误输出",
                "CODEX_START_FAILED",
            ));
        };

        let receiver =
            spawn_jsonl_reader(stdout, "mochi-codex-stdout", MAX_LINE_BYTES).map_err(|_| {
                kill_and_reap(&mut child);
                AiError::new("无法启动 Codex app-server 输出读取器", "CODEX_START_FAILED")
            })?;
        let _ = spawn_stderr_drain(stderr, "mochi-codex-stderr");

        Ok(Self {
            child,
            stdin,
            stdout: receiver,
        })
    }
}

impl Transport for ProcessTransport {
    fn send(&mut self, message: &Value) -> Result<(), AiError> {
        write_jsonl_value(
            &mut self.stdin,
            message,
            "无法写入 Codex app-server 请求",
            "Codex app-server 输入管道已关闭",
            "CODEX_IO_ERROR",
        )
    }

    fn receive(&mut self, cancellation: &AtomicBool, deadline: Instant) -> Result<Value, AiError> {
        loop {
            if cancellation.load(Ordering::Relaxed) {
                return Err(AiError::new("请求已取消", "CANCELLED"));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(AiError::new("Codex app-server 请求超时", "TIMEOUT"));
            }
            if let Some(status) = self
                .child
                .try_wait()
                .map_err(|_| AiError::new("无法检查 Codex app-server 状态", "CODEX_IO_ERROR"))?
            {
                return Err(AiError::new(
                    format!("Codex app-server 已退出（{status}）"),
                    "CODEX_PROCESS_EXITED",
                ));
            }
            let wait = deadline.saturating_duration_since(now).min(POLL_INTERVAL);
            match self.stdout.recv_timeout(wait) {
                Ok(JsonlLine::Line(line)) => {
                    return serde_json::from_str(line.trim_end_matches(['\r', '\n'])).map_err(
                        |_| {
                            AiError::new(
                                "Codex app-server 输出了无效的 JSONL 消息",
                                "CODEX_PROTOCOL_ERROR",
                            )
                        },
                    );
                }
                Ok(JsonlLine::Closed) => {
                    return Err(AiError::new(
                        "Codex app-server 输出管道已关闭",
                        "CODEX_PROCESS_EXITED",
                    ));
                }
                Ok(JsonlLine::Failed) => {
                    return Err(AiError::new(
                        "读取 Codex app-server 输出失败或单条消息超出限制",
                        "CODEX_IO_ERROR",
                    ));
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(AiError::new(
                        "Codex app-server 输出读取器已关闭",
                        "CODEX_PROCESS_EXITED",
                    ));
                }
            }
        }
    }
}

impl Drop for ProcessTransport {
    fn drop(&mut self) {
        kill_and_reap(&mut self.child);
    }
}

pub(super) fn installed_executable(executable: &str) -> Option<PathBuf> {
    crate::ai::cli_installation::resolve(
        crate::ai::cli_installation::CODEX_SUBSCRIPTION,
        executable,
    )
}

fn resolve_executable(executable: &str) -> Result<PathBuf, AiError> {
    installed_executable(executable).ok_or_else(|| {
        AiError::new(
            "找不到 Codex CLI；请配置 codex.exe 的完整路径或将其加入 PATH",
            "CODEX_NOT_FOUND",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_explicit_missing_executable_never_falls_back_to_another_installation() {
        let _missing_directory = crate::test_support::TempWorkspace::new("missing-path-");
        let missing = _missing_directory.join("missing");
        assert_eq!(
            resolve_executable(&missing.to_string_lossy())
                .unwrap_err()
                .code,
            "CODEX_NOT_FOUND"
        );
    }
}

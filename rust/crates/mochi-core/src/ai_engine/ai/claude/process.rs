use super::protocol::Transport;
use super::TOOL_SERVER_NAME;
use crate::ai::cli_common::kill_and_reap;
use crate::ai::cli_installation::user_home_directory;
use crate::ai::models::AiError;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::fs::OpenOptions;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(100);
const MAX_LINE_BYTES: usize = 64 * 1024 * 1024;
const MAX_STATUS_BYTES: usize = 1024 * 1024;
const MAX_SETTINGS_BYTES: usize = 2 * 1024 * 1024;
const MAX_SETTINGS_ENV_VALUE_BYTES: usize = 16 * 1024;
const AUTH_TIMEOUT: Duration = Duration::from_secs(15);

const EXTERNAL_AUTH_ENV: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_PROXY",
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_BEDROCK_BASE_URL",
    "ANTHROPIC_VERTEX_BASE_URL",
    "ANTHROPIC_FOUNDRY_BASE_URL",
    "ANTHROPIC_CUSTOM_HEADERS",
    "CLAUDECODE",
];
/// Only user-level environment entries that select Claude authentication,
/// Anthropic routing, or model aliases are imported. Hooks, tools, plugins,
/// proxy helpers, and arbitrary user settings are never forwarded.
const SETTINGS_ENV_ALLOWLIST: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_REFRESH_TOKEN",
    "ANTHROPIC_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_DEFAULT_FABLE_MODEL",
];

enum ReaderMessage {
    Line(String),
    Closed,
    Failed,
}

/// Owns one Claude CLI process and only that process. It never scans for or
/// terminates other Claude sessions.
pub(super) struct ProcessTransport {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Receiver<ReaderMessage>,
    _system_prompt_file: SystemPromptFile,
}

impl ProcessTransport {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn spawn(
        executable: &str,
        cwd: &Path,
        system_prompt: &str,
        model: &str,
        effort: Option<&str>,
        fast_mode: Option<bool>,
        bypass_permissions: bool,
        max_output_tokens: Option<i32>,
    ) -> Result<Self, AiError> {
        let executable = resolve_executable(executable)?;
        let system_prompt_file = SystemPromptFile::create(system_prompt)?;
        let mut command = Command::new(executable);
        command
            .args(run_arguments(
                &system_prompt_file.file,
                model,
                effort,
                fast_mode,
                bypass_permissions,
            ))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(cwd);

        if let Some(tokens) = max_output_tokens.filter(|tokens| *tokens > 0) {
            command.env("CLAUDE_CODE_MAX_OUTPUT_TOKENS", tokens.to_string());
        }

        apply_restricted_environment(&mut command)?;
        #[cfg(windows)]
        {
            use mochi_platform::process::HiddenCommandExt;
            command.hide_window();
        }

        let mut child = command.spawn().map_err(|_| {
            AiError::new(
                mochi_i18n::text("core.ai.claude.error.cli_start_failed"),
                "CLAUDE_START_FAILED",
            )
        })?;
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AiError::new(
                mochi_i18n::text("core.ai.claude.error.stdin_unavailable"),
                "CLAUDE_START_FAILED",
            ));
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AiError::new(
                mochi_i18n::text("core.ai.claude.error.stdout_unavailable"),
                "CLAUDE_START_FAILED",
            ));
        };
        let Some(mut stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AiError::new(
                mochi_i18n::text("core.ai.claude.error.stderr_unavailable"),
                "CLAUDE_START_FAILED",
            ));
        };

        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("mochi-claude-stdout".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    match read_bounded_line(&mut reader) {
                        Ok(None) => {
                            let _ = sender.send(ReaderMessage::Closed);
                            break;
                        }
                        Ok(Some(line)) => {
                            if sender.send(ReaderMessage::Line(line)).is_err() {
                                break;
                            }
                        }
                        Err(_) => {
                            let _ = sender.send(ReaderMessage::Failed);
                            break;
                        }
                    }
                }
            })
            .map_err(|_| {
                let _ = child.kill();
                let _ = child.wait();
                AiError::new(
                    mochi_i18n::text("core.ai.claude.error.stdout_reader_start_failed"),
                    "CLAUDE_START_FAILED",
                )
            })?;

        // Stderr may include paths, prompt fragments, or auth diagnostics.
        // Drain it to avoid blocking the CLI, but never expose or log it.
        thread::Builder::new()
            .name("mochi-claude-stderr".into())
            .spawn(move || {
                let _ = io::copy(&mut stderr, &mut io::sink());
            })
            .map_err(|_| {
                let _ = child.kill();
                let _ = child.wait();
                AiError::new(
                    mochi_i18n::text("core.ai.claude.error.stderr_reader_start_failed"),
                    "CLAUDE_START_FAILED",
                )
            })?;

        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout: receiver,
            _system_prompt_file: system_prompt_file,
        })
    }

    pub(super) fn close_input(&mut self) {
        self.stdin.take();
    }

    pub(super) fn send(&mut self, value: &Value) -> Result<(), AiError> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(AiError::new(
                mochi_i18n::text("core.ai.claude.error.stdin_closed"),
                "CLAUDE_IO_ERROR",
            ));
        };
        serde_json::to_writer(&mut *stdin, value).map_err(|_| {
            AiError::new(
                mochi_i18n::text("core.ai.claude.error.encode_message_failed"),
                "CLAUDE_IO_ERROR",
            )
        })?;
        stdin
            .write_all(b"\n")
            .and_then(|_| stdin.flush())
            .map_err(|_| {
                AiError::new(
                    mochi_i18n::text("core.ai.claude.error.stdin_closed"),
                    "CLAUDE_IO_ERROR",
                )
            })
    }
}

fn run_arguments(
    system_prompt_file: &Path,
    model: &str,
    effort: Option<&str>,
    fast_mode: Option<bool>,
    bypass_permissions: bool,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--print",
        "--verbose",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--no-session-persistence",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if bypass_permissions {
        args.push("--dangerously-skip-permissions".into());
    } else {
        args.push("--restricted".into());
    }
    args.extend(
        ["--strict-mcp-config", "--tools", ""]
            .into_iter()
            .map(OsString::from),
    );
    if !bypass_permissions {
        args.push("--permission-mode".into());
        args.push("dontAsk".into());
    }
    args.extend(
        [
            "--permission-prompts",
            "host",
            "--setting-sources=",
            "--append-system-prompt-file",
        ]
        .into_iter()
        .map(OsString::from),
    );
    args.push(system_prompt_file.as_os_str().to_owned());
    // This is the only MCP server allowed for this request. CLI-stored
    // servers, hooks, plugins and built-in tools are disabled above.
    args.push(
        format!(
            "--mcp-config={}",
            json!({"mcpServers":{(TOOL_SERVER_NAME):{"type":"sdk","name":TOOL_SERVER_NAME}}})
        )
        .into(),
    );

    let model = model.trim();
    if !model.is_empty() && !model.eq_ignore_ascii_case("default") {
        // Bind a possibly dash-leading model id to this flag, rather than
        // letting it be reparsed as another CLI option.
        args.push(format!("--model={model}").into());
    }
    if let Some(effort) = effort.map(str::trim).filter(|value| !value.is_empty()) {
        args.push(format!("--effort={effort}").into());
    }
    if let Some(fast_mode) = fast_mode {
        let settings = json!({"fastMode": fast_mode}).to_string();
        args.push(format!("--settings={settings}").into());
    }

    // The configured SDK MCP server is the only non-built-in tool source.
    // Its `tools/list` response is already reduced to this turn's explicit
    // authorization snapshot, and ToolRunner enforces the exact name again.
    args.push(format!("--allowedTools=mcp__{TOOL_SERVER_NAME}__*").into());
    args
}

impl Transport for ProcessTransport {
    fn send(&mut self, message: &Value) -> Result<(), AiError> {
        ProcessTransport::send(self, message)
    }

    fn receive(&mut self, cancellation: &AtomicBool, deadline: Instant) -> Result<Value, AiError> {
        loop {
            if cancellation.load(Ordering::Relaxed) {
                return Err(AiError::new(
                    mochi_i18n::text("core.ai.claude.error.request_cancelled"),
                    "CANCELLED",
                ));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(AiError::new(
                    mochi_i18n::text("core.ai.claude.error.request_timeout"),
                    "TIMEOUT",
                ));
            }
            match self
                .stdout
                .recv_timeout(deadline.saturating_duration_since(now).min(POLL_INTERVAL))
            {
                Ok(ReaderMessage::Line(line)) => {
                    let line = line.trim_end_matches(['\r', '\n']);
                    return serde_json::from_str(line).map_err(|_| {
                        AiError::new(
                            mochi_i18n::text("core.ai.claude.error.output_invalid_jsonl"),
                            "CLAUDE_PROTOCOL_ERROR",
                        )
                    });
                }
                Ok(ReaderMessage::Closed) => {
                    return Err(AiError::new(
                        mochi_i18n::text("core.ai.claude.error.output_closed"),
                        "CLAUDE_PROCESS_EXITED",
                    ));
                }
                Ok(ReaderMessage::Failed) => {
                    return Err(AiError::new(
                        mochi_i18n::text("core.ai.claude.error.output_read_failed"),
                        "CLAUDE_IO_ERROR",
                    ));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(status) = self.child.try_wait().map_err(|_| {
                        AiError::new(
                            mochi_i18n::text("core.ai.claude.error.process_status_check_failed"),
                            "CLAUDE_IO_ERROR",
                        )
                    })? {
                        // Give the stdout reader a chance to deliver buffered
                        // result frames before reporting an early process exit.
                        match self.stdout.try_recv() {
                            Ok(ReaderMessage::Line(line)) => {
                                return serde_json::from_str(line.trim_end_matches(['\r', '\n']))
                                    .map_err(|_| {
                                        AiError::new(
                                            mochi_i18n::text(
                                                "core.ai.claude.error.output_invalid_jsonl",
                                            ),
                                            "CLAUDE_PROTOCOL_ERROR",
                                        )
                                    });
                            }
                            Ok(ReaderMessage::Closed) | Err(_) => {
                                let _ = status;
                                return Err(AiError::new(
                                    mochi_i18n::text("core.ai.claude.error.process_exited"),
                                    "CLAUDE_PROCESS_EXITED",
                                ));
                            }
                            Ok(ReaderMessage::Failed) => {
                                return Err(AiError::new(
                                    mochi_i18n::text("core.ai.claude.error.output_read_failed"),
                                    "CLAUDE_IO_ERROR",
                                ));
                            }
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(AiError::new(
                        mochi_i18n::text("core.ai.claude.error.output_reader_closed"),
                        "CLAUDE_PROCESS_EXITED",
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

/// Private system prompt input. It lives in a newly created, unique directory
/// under the OS temporary directory and deletes only the exact file and empty
/// directory after the owned CLI child exits.
struct SystemPromptFile {
    directory: PathBuf,
    file: PathBuf,
    owns_file: bool,
}

impl SystemPromptFile {
    fn create(prompt: &str) -> Result<Self, AiError> {
        Self::create_under(prompt, &env::temp_dir())
    }

    fn create_under(prompt: &str, temporary_root: &Path) -> Result<Self, AiError> {
        if prompt.contains('\0') {
            return Err(AiError::new(
                mochi_i18n::text("core.ai.claude.error.system_prompt_invalid"),
                "INVALID_REQUEST",
            ));
        }
        let mut created = None;
        for _ in 0..8 {
            let directory = temporary_root.join(format!(
                "mochi-claude-prompt-{}-{}",
                std::process::id(),
                crate::paths::random_base36(16)
            ));
            match fs::create_dir(&directory) {
                Ok(()) => {
                    let file = directory.join("system-prompt.txt");
                    created = Some(Self {
                        directory,
                        file,
                        owns_file: false,
                    });
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => {
                    return Err(AiError::new(
                        mochi_i18n::text(
                            "core.ai.claude.error.system_prompt_directory_create_failed",
                        ),
                        "CLAUDE_START_FAILED",
                    ));
                }
            }
        }
        let mut prompt_file = created.ok_or_else(|| {
            AiError::new(
                mochi_i18n::text("core.ai.claude.error.system_prompt_directory_allocate_failed"),
                "CLAUDE_START_FAILED",
            )
        })?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&prompt_file.file)
            .map_err(|_| {
                AiError::new(
                    mochi_i18n::text("core.ai.claude.error.system_prompt_write_failed"),
                    "CLAUDE_START_FAILED",
                )
            })?;
        prompt_file.owns_file = true;
        if file
            .write_all(prompt.as_bytes())
            .and_then(|_| file.sync_all())
            .is_err()
        {
            drop(file);
            return Err(AiError::new(
                mochi_i18n::text("core.ai.claude.error.system_prompt_write_failed"),
                "CLAUDE_START_FAILED",
            ));
        }
        Ok(prompt_file)
    }
}

impl Drop for SystemPromptFile {
    fn drop(&mut self) {
        if self.owns_file {
            let _ = fs::remove_file(&self.file);
        }
        let _ = fs::remove_dir(&self.directory);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ConfiguredAuth {
    pub api_key: bool,
    pub auth_token: bool,
    pub oauth_token: bool,
    pub custom_endpoint: bool,
}

impl ConfiguredAuth {
    pub(super) fn is_configured(self) -> bool {
        self.api_key || self.auth_token || self.oauth_token
    }
}

pub(super) fn auth_status(
    executable: &str,
    cancellation: &AtomicBool,
) -> Result<(Value, ConfiguredAuth), AiError> {
    if cancellation.load(Ordering::Relaxed) {
        return Err(AiError::new(
            mochi_i18n::text("core.ai.claude.error.request_cancelled"),
            "CANCELLED",
        ));
    }
    let executable = resolve_executable(executable)?;
    let mut command = Command::new(executable);
    command
        .arg("--restricted")
        .arg("--setting-sources=")
        .arg("auth")
        .arg("status")
        .arg("--json")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        // Auth status diagnostics are never needed; discard them to avoid
        // exposing account identifiers or local paths.
        .stderr(Stdio::null());
    let configured_auth = apply_restricted_environment(&mut command)?;
    #[cfg(windows)]
    {
        use mochi_platform::process::HiddenCommandExt;
        command.hide_window();
    }

    let mut child = command.spawn().map_err(|_| {
        AiError::new(
            mochi_i18n::text("core.ai.claude.error.cli_start_failed"),
            "CLAUDE_START_FAILED",
        )
    })?;
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(AiError::new(
            mochi_i18n::text("core.ai.claude.error.auth_stdout_unavailable"),
            "CLAUDE_START_FAILED",
        ));
    };
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name("mochi-claude-auth".into())
        .spawn(move || {
            let mut output = Vec::new();
            let read = stdout
                .by_ref()
                .take((MAX_STATUS_BYTES + 1) as u64)
                .read_to_end(&mut output);
            let _ = sender.send(read.map(|_| output));
        })
        .map_err(|_| {
            let _ = child.kill();
            let _ = child.wait();
            AiError::new(
                mochi_i18n::text("core.ai.claude.error.auth_reader_start_failed"),
                "CLAUDE_START_FAILED",
            )
        })?;

    let deadline = Instant::now() + AUTH_TIMEOUT;
    let status = loop {
        if cancellation.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AiError::new(
                mochi_i18n::text("core.ai.claude.error.request_cancelled"),
                "CANCELLED",
            ));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AiError::new(
                mochi_i18n::text("core.ai.claude.error.auth_timeout"),
                "TIMEOUT",
            ));
        }
        let exit = match child.try_wait() {
            Ok(exit) => exit,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AiError::new(
                    mochi_i18n::text("core.ai.claude.error.auth_status_check_failed"),
                    "CLAUDE_IO_ERROR",
                ));
            }
        };
        if let Some(exit) = exit {
            let bytes = match receiver.recv_timeout(Duration::from_secs(1)) {
                Ok(Ok(bytes)) if bytes.len() <= MAX_STATUS_BYTES => bytes,
                Ok(Ok(_)) => {
                    return Err(AiError::new(
                        mochi_i18n::text("core.ai.claude.error.auth_response_too_large"),
                        "CLAUDE_PROTOCOL_ERROR",
                    ));
                }
                _ => {
                    return Err(AiError::new(
                        mochi_i18n::message(
                            "core.ai.claude.error.auth_command_failed",
                            &[(
                                "code",
                                exit.code()
                                    .map_or_else(|| "unknown".into(), |code| code.to_string()),
                            )],
                        ),
                        "CLAUDE_AUTH_STATUS_FAILED",
                    ));
                }
            };
            break serde_json::from_slice(&bytes).map_err(|_| {
                AiError::new(
                    mochi_i18n::text("core.ai.claude.error.auth_invalid_json"),
                    "CLAUDE_PROTOCOL_ERROR",
                )
            })?;
        }
        thread::sleep(POLL_INTERVAL);
    };
    Ok((status, configured_auth))
}

fn apply_restricted_environment(command: &mut Command) -> Result<ConfiguredAuth, AiError> {
    let configured = effective_settings_environment()?;
    for key in EXTERNAL_AUTH_ENV {
        command.env_remove(key);
    }
    for (key, value) in &configured.values {
        command.env(key, value);
    }
    Ok(configured.auth)
}

#[derive(Debug, Default)]
struct EffectiveSettingsEnvironment {
    values: HashMap<&'static str, OsString>,
    auth: ConfiguredAuth,
}

fn effective_settings_environment() -> Result<EffectiveSettingsEnvironment, AiError> {
    let settings = read_user_settings_environment()?;
    Ok(merge_settings_environment(&settings, |key| {
        env::var_os(key)
    }))
}

fn merge_settings_environment(
    settings: &HashMap<&'static str, String>,
    mut inherited_value: impl FnMut(&str) -> Option<OsString>,
) -> EffectiveSettingsEnvironment {
    let mut effective = EffectiveSettingsEnvironment::default();
    for key in SETTINGS_ENV_ALLOWLIST {
        let inherited = inherited_value(key);
        let value = inherited.or_else(|| settings.get(key).map(OsString::from));
        let Some(value) = value else {
            continue;
        };
        let Some(text) = value.to_str() else {
            continue;
        };
        let nonempty = !text.trim().is_empty();
        if nonempty {
            match *key {
                "ANTHROPIC_API_KEY" => effective.auth.api_key = true,
                "ANTHROPIC_AUTH_TOKEN" => effective.auth.auth_token = true,
                "CLAUDE_CODE_OAUTH_TOKEN" => effective.auth.oauth_token = true,
                "ANTHROPIC_BASE_URL" => effective.auth.custom_endpoint = true,
                _ => {}
            }
        }
        effective.values.insert(key, value);
    }
    effective
}

fn read_user_settings_environment() -> Result<HashMap<&'static str, String>, AiError> {
    let Some(home) = user_home_directory() else {
        return Ok(HashMap::new());
    };
    let settings_dir = home.join(".claude");
    let settings_file = settings_dir.join("settings.json");
    let metadata = match fs::symlink_metadata(&settings_file) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(_) => {
            return Err(AiError::new(
                mochi_i18n::text("core.ai.claude.error.settings_read_failed"),
                "CLAUDE_CONFIG_UNAVAILABLE",
            ));
        }
    };
    if metadata.file_type().is_symlink()
        || !metadata.is_file()
        || metadata.len() > MAX_SETTINGS_BYTES as u64
    {
        return Err(AiError::new(
            mochi_i18n::text("core.ai.claude.error.settings_file_unsupported"),
            "CLAUDE_CONFIG_UNAVAILABLE",
        ));
    }
    // Keep the file anchored to the known profile's `.claude` directory.
    // Refuse a redirected configuration directory instead of following it.
    let canonical_home = fs::canonicalize(&home).map_err(|_| {
        AiError::new(
            mochi_i18n::text("core.ai.claude.error.settings_read_failed"),
            "CLAUDE_CONFIG_UNAVAILABLE",
        )
    })?;
    let canonical_dir = fs::canonicalize(&settings_dir).map_err(|_| {
        AiError::new(
            mochi_i18n::text("core.ai.claude.error.settings_read_failed"),
            "CLAUDE_CONFIG_UNAVAILABLE",
        )
    })?;
    if canonical_dir.parent() != Some(canonical_home.as_path()) {
        return Err(AiError::new(
            mochi_i18n::text("core.ai.claude.error.settings_directory_invalid"),
            "CLAUDE_CONFIG_UNAVAILABLE",
        ));
    }
    let canonical_file = fs::canonicalize(&settings_file).map_err(|_| {
        AiError::new(
            mochi_i18n::text("core.ai.claude.error.settings_read_failed"),
            "CLAUDE_CONFIG_UNAVAILABLE",
        )
    })?;
    if canonical_file.parent() != Some(canonical_dir.as_path()) {
        return Err(AiError::new(
            mochi_i18n::text("core.ai.claude.error.settings_path_invalid"),
            "CLAUDE_CONFIG_UNAVAILABLE",
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    fs::File::open(&canonical_file)
        .and_then(|file| {
            file.take((MAX_SETTINGS_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
        })
        .map_err(|_| {
            AiError::new(
                mochi_i18n::text("core.ai.claude.error.settings_read_failed"),
                "CLAUDE_CONFIG_UNAVAILABLE",
            )
        })?;
    if bytes.len() > MAX_SETTINGS_BYTES {
        return Err(AiError::new(
            mochi_i18n::text("core.ai.claude.error.settings_too_large"),
            "CLAUDE_CONFIG_UNAVAILABLE",
        ));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| {
        AiError::new(
            mochi_i18n::text("core.ai.claude.error.settings_environment_invalid"),
            "CLAUDE_CONFIG_UNAVAILABLE",
        )
    })?;
    Ok(extract_settings_environment(&value))
}

fn extract_settings_environment(value: &Value) -> HashMap<&'static str, String> {
    let mut imported = HashMap::new();
    let Some(environment) = value.get("env").and_then(Value::as_object) else {
        return imported;
    };
    let mut imported_bytes = 0usize;
    for key in SETTINGS_ENV_ALLOWLIST {
        let Some(value) = environment.get(*key).and_then(Value::as_str) else {
            continue;
        };
        if value.len() > MAX_SETTINGS_ENV_VALUE_BYTES || value.contains('\0') {
            continue;
        }
        imported_bytes = imported_bytes
            .saturating_add(key.len())
            .saturating_add(value.len());
        if imported_bytes > 64 * 1024 {
            break;
        }
        imported.insert(*key, value.to_owned());
    }
    imported
}

/// Bounded JSONL framing without allowing an unterminated child line to grow
/// an unbounded String before its size is checked.
fn read_bounded_line(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    read_bounded_line_with_limit(reader, MAX_LINE_BYTES)
}

fn read_bounded_line_with_limit(
    reader: &mut impl BufRead,
    max_bytes: usize,
) -> io::Result<Option<String>> {
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if bytes.is_empty() {
                return Ok(None);
            }
            break;
        }
        let chunk_len = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(available.len(), |position| position + 1);
        if bytes.len().saturating_add(chunk_len) > max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Claude CLI JSONL line exceeded the size limit",
            ));
        }
        let has_newline = available.get(chunk_len.saturating_sub(1)) == Some(&b'\n');
        bytes.extend_from_slice(&available[..chunk_len]);
        reader.consume(chunk_len);
        if has_newline {
            break;
        }
    }
    String::from_utf8(bytes).map(Some).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Claude CLI output was not UTF-8",
        )
    })
}

fn resolve_executable(executable: &str) -> Result<PathBuf, AiError> {
    installed_executable(executable).ok_or_else(|| {
        AiError::new(
            mochi_i18n::text("core.ai.claude.error.cli_not_found"),
            "CLAUDE_NOT_FOUND",
        )
    })
}

pub(super) fn installed_executable(executable: &str) -> Option<PathBuf> {
    crate::ai::cli_installation::resolve(crate::ai::cli_installation::CLAUDE_CODE, executable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argument_strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    fn has_empty_tools_argument(args: &[OsString]) -> bool {
        argument_strings(args)
            .windows(2)
            .any(|pair| pair[0] == "--tools" && pair[1].is_empty())
    }

    #[test]
    fn automatic_agent_arguments_skip_cli_prompts_but_keep_the_mochi_tool_boundary() {
        let args = run_arguments(
            Path::new("system-prompt.txt"),
            "sonnet",
            Some("low"),
            None,
            true,
        );
        let values = argument_strings(&args);

        assert!(values.contains(&"--dangerously-skip-permissions".into()));
        assert!(!values.contains(&"--restricted".into()));
        assert!(!values.contains(&"--permission-mode".into()));
        assert!(!values.contains(&"dontAsk".into()));
        assert!(values.contains(&"--permission-prompts".into()));
        assert!(values.contains(&"host".into()));
        assert!(has_empty_tools_argument(&args));
        assert!(values.contains(&"--strict-mcp-config".into()));
        assert!(values.contains(&"--allowedTools=mcp__inkcove__*".into()));
        assert!(!values.contains(&"--json-schema".into()));

        let mcp_config = values
            .iter()
            .find_map(|arg| arg.strip_prefix("--mcp-config="))
            .expect("the Inkcove SDK MCP server must be configured");
        let config: Value = serde_json::from_str(mcp_config).unwrap();
        let servers = config["mcpServers"].as_object().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers["inkcove"]["type"], "sdk");
        assert_eq!(servers["inkcove"]["name"], "inkcove");
        assert!(!servers.contains_key("mochi"));
    }

    #[test]
    fn manual_arguments_keep_restricted_dont_ask_and_the_empty_tools_argument() {
        let args = run_arguments(Path::new("system-prompt.txt"), "sonnet", None, None, false);
        let values = argument_strings(&args);

        assert!(!values.contains(&"--dangerously-skip-permissions".into()));
        assert!(values.contains(&"--restricted".into()));
        let permission_mode = values
            .iter()
            .position(|arg| arg == "--permission-mode")
            .expect("manual CLI sessions retain a permission mode");
        assert_eq!(values[permission_mode + 1], "dontAsk");
        assert!(has_empty_tools_argument(&args));
        assert!(values.contains(&"--strict-mcp-config".into()));
        assert!(values.contains(&"--allowedTools=mcp__inkcove__*".into()));
    }

    #[test]
    fn explicitly_configured_missing_cli_does_not_fall_back_to_path() {
        let _missing_directory = crate::test_support::TempWorkspace::new("missing-path-");
        let missing = _missing_directory.join("missing");
        assert_eq!(
            resolve_executable(&missing.to_string_lossy())
                .unwrap_err()
                .code,
            "CLAUDE_NOT_FOUND"
        );
    }

    #[test]
    fn auth_override_list_does_not_remove_network_proxy_settings() {
        assert!(EXTERNAL_AUTH_ENV.contains(&"ANTHROPIC_API_KEY"));
        assert!(EXTERNAL_AUTH_ENV.contains(&"ANTHROPIC_BASE_URL"));
        assert!(!EXTERNAL_AUTH_ENV.contains(&"HTTPS_PROXY"));
        assert!(!EXTERNAL_AUTH_ENV.contains(&"CLAUDE_CODE_OAUTH_TOKEN"));
    }

    #[test]
    fn user_settings_environment_imports_only_auth_routing_and_model_keys() {
        let settings = json!({
            "env": {
                "ANTHROPIC_AUTH_TOKEN": "synthetic-file-token",
                "ANTHROPIC_BASE_URL": "https://relay.example.invalid",
                "ANTHROPIC_DEFAULT_OPUS_MODEL": "synthetic-opus-route",
                "ANTHROPIC_DEFAULT_FABLE_MODEL": "synthetic-fable-route",
                "CLAUDE_CODE_OAUTH_TOKEN": "synthetic-oauth-token",
                "CLAUDE_CODE_EXECUTABLE": "must-not-import",
                "PATH": "must-not-import",
                "CLAUDE_CODE_USE_BEDROCK": "must-not-import"
            },
            "hooks": {"PreToolUse": "must-not-import"},
            "permissions": {"allow": ["must-not-import"]}
        });
        let imported = extract_settings_environment(&settings);
        assert_eq!(imported.len(), 5);
        assert_eq!(imported["ANTHROPIC_AUTH_TOKEN"], "synthetic-file-token");
        assert_eq!(
            imported["ANTHROPIC_BASE_URL"],
            "https://relay.example.invalid"
        );
        assert_eq!(
            imported["ANTHROPIC_DEFAULT_OPUS_MODEL"],
            "synthetic-opus-route"
        );
        assert_eq!(
            imported["ANTHROPIC_DEFAULT_FABLE_MODEL"],
            "synthetic-fable-route"
        );
        assert_eq!(imported["CLAUDE_CODE_OAUTH_TOKEN"], "synthetic-oauth-token");
        assert!(!imported.contains_key("CLAUDE_CODE_EXECUTABLE"));
        assert!(!imported.contains_key("PATH"));
        assert!(!imported.contains_key("CLAUDE_CODE_USE_BEDROCK"));
    }

    #[test]
    fn inherited_allowlisted_environment_wins_over_user_settings() {
        let settings = HashMap::from([
            ("ANTHROPIC_AUTH_TOKEN", "synthetic-file-token".to_owned()),
            (
                "ANTHROPIC_BASE_URL",
                "https://relay.example.invalid".to_owned(),
            ),
        ]);
        let effective = merge_settings_environment(&settings, |key| {
            (key == "ANTHROPIC_AUTH_TOKEN").then(|| OsString::from("synthetic-inherited-token"))
        });
        assert_eq!(
            effective.values["ANTHROPIC_AUTH_TOKEN"],
            OsString::from("synthetic-inherited-token")
        );
        assert_eq!(
            effective.values["ANTHROPIC_BASE_URL"],
            OsString::from("https://relay.example.invalid")
        );
        assert_eq!(
            effective.auth,
            ConfiguredAuth {
                auth_token: true,
                custom_endpoint: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn user_settings_environment_ignores_invalid_or_oversized_values() {
        let oversized = "x".repeat(MAX_SETTINGS_ENV_VALUE_BYTES + 1);
        let settings = json!({
            "env": {
                "ANTHROPIC_AUTH_TOKEN": 17,
                "ANTHROPIC_BASE_URL": "invalid\u{0000}value",
                "ANTHROPIC_MODEL": oversized
            }
        });
        assert!(extract_settings_environment(&settings).is_empty());
    }

    #[test]
    fn line_framing_rejects_an_oversized_unterminated_line() {
        let input = b"12345";
        let error = read_bounded_line_with_limit(&mut input.as_slice(), 4).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn system_prompt_file_preserves_large_prompts_and_removes_only_its_own_files() {
        let temporary_root = env::var_os("MOCHI_CLAUDE_TEST_TEMP_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir);
        let prompt = "Inkcove system prompt regression — ".repeat(32 * 1024);
        let prompt_file = SystemPromptFile::create_under(&prompt, &temporary_root).unwrap();
        let directory = prompt_file.directory.clone();
        let file = prompt_file.file.clone();
        assert!(file.starts_with(&temporary_root));
        assert_eq!(fs::read_to_string(&file).unwrap(), prompt);
        drop(prompt_file);
        assert!(!file.exists());
        assert!(!directory.exists());
    }
}

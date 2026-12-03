//! 各 CLI Agent 共享服务层分发逻辑，同时保留各自独立的进程通信协议。
use super::*;
use crate::ai::{
    agent_runner::{AgentEvent, AgentMode, AgentRequest, AgentResult, ToolRunner},
    cli::{self, CliOptions},
    codex::CodexOptions,
};
use crate::settings::SettingsService;
use std::path::Path;

struct NoTools;
impl ToolRunner for NoTools {
    fn execute(&self, _: &AiToolCall) -> String {
        r#"{"ok":false,"error":"本次文本补全没有授权工具"}"#.into()
    }
}

impl AiService {
    pub fn with_runtime_settings(mut self, settings: &SettingsService, cwd: &Path) -> Self {
        if let Some(options) = cli::options(settings, &self.provider, cwd) {
            self.provider.model = options.model().to_owned();
            self.cli_options = Some(options);
        }
        self
    }

    pub fn with_codex_options(self, options: CodexOptions) -> Self {
        self.with_cli_options(CliOptions::Codex(options))
    }

    pub fn with_cli_options(mut self, options: CliOptions) -> Self {
        if options.matches_provider(&self.provider) {
            self.provider.model = options.model().to_owned();
            self.cli_options = Some(options);
        }
        self
    }

    fn resolved_cli_options(&self) -> Result<CliOptions, AiError> {
        self.cli_options
            .clone()
            .or_else(|| {
                cli::default_options(
                    &self.provider,
                    &std::env::current_dir().unwrap_or_else(|_| ".".into()),
                )
            })
            .ok_or_else(|| AiError::new("当前服务方不是 CLI 后端", "UNSUPPORTED_API"))
    }

    pub fn run_cli_agent(
        &self,
        tools: &dyn ToolRunner,
        request: &AgentRequest,
        on_event: &mut dyn FnMut(AgentEvent<'_>),
    ) -> Option<Result<AgentResult, AiError>> {
        self.provider
            .is_cli_backend()
            .then(|| self.run_cli(request.clone(), tools, on_event))
    }

    fn run_cli(
        &self,
        request: AgentRequest,
        tools: &dyn ToolRunner,
        on_event: &mut dyn FnMut(AgentEvent<'_>),
    ) -> Result<AgentResult, AiError> {
        if self.is_cancelled() {
            return Err(AiError::new("请求已取消", "CANCELLED"));
        }
        let options = self.resolved_cli_options()?;
        let Some(timeout) = self.cli_timeout else {
            return cli::run(
                &options,
                request,
                tools,
                Arc::clone(&self.cancelled),
                on_event,
            );
        };
        let started = std::time::Instant::now();
        let local_cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&local_cancel);
        let parent_cancel = Arc::clone(&self.cancelled);
        let (done, receiver) = std::sync::mpsc::channel::<()>();
        let watcher = std::thread::spawn(move || loop {
            if parent_cancel.load(Ordering::Relaxed) || started.elapsed() >= timeout {
                worker_cancel.store(true, Ordering::Relaxed);
                break;
            }
            if !matches!(
                receiver.recv_timeout(Duration::from_millis(25)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                break;
            }
        });
        let result = cli::run(&options, request, tools, local_cancel, on_event);
        drop(done);
        let _ = watcher.join();
        if !self.is_cancelled() && started.elapsed() >= timeout {
            Err(AiError::new(
                format!(
                    "{} 请求超过配置的等待时限",
                    self.provider.cli_display_name()
                ),
                "TIMEOUT",
            ))
        } else {
            result
        }
    }

    pub(super) fn complete_cli(
        &self,
        request: &AiCompletionRequest,
        mut on_chunk: Option<&mut dyn FnMut(AiStreamChunk)>,
    ) -> Result<AiCompletionResponse, AiError> {
        if !request.tools.is_empty() {
            return Err(AiError::new(
                "CLI 工具请求必须通过 Agent 执行器运行",
                "UNSUPPORTED_API",
            ));
        }
        let mut messages = request.messages.clone();
        let system = messages
            .iter()
            .filter(|message| message.role == "system")
            .filter_map(|message| message.content.as_deref())
            .collect::<Vec<_>>()
            .join("\n\n");
        messages.retain(|message| message.role != "system");
        let agent_request = AgentRequest {
            messages,
            system_prompt: (!system.is_empty()).then_some(system),
            mode: AgentMode::QuestionAnswer,
            max_tokens: request.max_tokens,
            ..Default::default()
        };
        self.run_cli(agent_request, &NoTools, &mut |event| {
            let chunk = match event {
                AgentEvent::ContentDelta { delta } => Some(AiStreamChunk {
                    delta: Some(delta.to_owned()),
                    reasoning_delta: None,
                    finish_reason: None,
                }),
                AgentEvent::ReasoningDelta { delta } => Some(AiStreamChunk {
                    delta: None,
                    reasoning_delta: Some(delta.to_owned()),
                    finish_reason: None,
                }),
                _ => None,
            };
            if let (Some(callback), Some(chunk)) = (on_chunk.as_mut(), chunk) {
                callback(chunk);
            }
        })
        .map(|result| result.response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider() -> AiProvider {
        AiProvider {
            protocol: CODEX_SUBSCRIPTION_PROTOCOL.into(),
            base_url: "missing-codex-executable-for-offline-test.exe".into(),
            ..Default::default()
        }
    }

    #[test]
    fn cancelled_codex_completion_does_not_start_a_process() {
        let service = AiService::with_cancel(provider(), Arc::new(AtomicBool::new(true)));
        let request = AiCompletionRequest {
            messages: vec![AiMessage::new("user", "hello")],
            ..Default::default()
        };
        assert_eq!(
            service.complete_once(&request).unwrap_err().code,
            "CANCELLED"
        );
    }

    #[test]
    fn codex_is_rejected_at_the_http_transport_boundary() {
        let service = AiService::new(provider());
        let result = service.fetch_with_retry(&AiCompletionRequest::default(), false);
        assert!(matches!(result, Err(AiError { code, .. }) if code == "UNSUPPORTED_API"));
    }

    #[test]
    fn codex_completion_with_tools_requires_the_permission_aware_agent_runner() {
        let service = AiService::new(provider());
        let request = AiCompletionRequest {
            tools: vec![AiToolDefinition::function(
                "test",
                "test",
                json!({"type":"object"}),
            )],
            ..Default::default()
        };
        assert_eq!(
            service.complete_once(&request).unwrap_err().code,
            "UNSUPPORTED_API"
        );
    }

    #[test]
    fn claude_and_grok_cannot_fall_through_to_http_or_bypass_tool_approvals() {
        for protocol in [CLAUDE_CODE_PROTOCOL, GROK_CLI_PROTOCOL] {
            let mut provider = provider();
            provider.protocol = protocol.into();
            let service = AiService::new(provider.clone());
            assert_eq!(
                service
                    .fetch_with_retry(&AiCompletionRequest::default(), false)
                    .unwrap_err()
                    .code,
                "UNSUPPORTED_API"
            );
            let request = AiCompletionRequest {
                tools: vec![AiToolDefinition::function(
                    "test",
                    "test",
                    json!({"type":"object"}),
                )],
                ..Default::default()
            };
            assert_eq!(
                service.complete_once(&request).unwrap_err().code,
                "UNSUPPORTED_API"
            );
            let service = AiService::with_cancel(provider, Arc::new(AtomicBool::new(true)));
            assert_eq!(
                service
                    .complete_once(&AiCompletionRequest::default())
                    .unwrap_err()
                    .code,
                "CANCELLED"
            );
        }
    }

    #[test]
    fn each_cli_uses_native_agent_dispatch_and_rejects_another_provider_options() {
        for protocol in [
            CODEX_SUBSCRIPTION_PROTOCOL,
            CLAUDE_CODE_PROTOCOL,
            GROK_CLI_PROTOCOL,
        ] {
            let provider = AiProvider {
                protocol: protocol.into(),
                model: "original".into(),
                ..Default::default()
            };
            let mut options = cli::default_options(&provider, Path::new("workspace")).unwrap();
            options.set_model("chat-selected".into());
            let mut other_provider = provider.clone();
            other_provider.protocol = if protocol == CODEX_SUBSCRIPTION_PROTOCOL {
                CLAUDE_CODE_PROTOCOL
            } else {
                CODEX_SUBSCRIPTION_PROTOCOL
            }
            .into();
            let service = AiService::with_cancel(provider, Arc::new(AtomicBool::new(true)))
                .with_cli_options(options)
                .with_cli_options(
                    cli::default_options(&other_provider, Path::new("elsewhere")).unwrap(),
                );
            assert_eq!(service.provider().model, "chat-selected");
            let result = crate::ai::agent_runner::ModelClient::run_agent(
                &service,
                &NoTools,
                &AgentRequest::default(),
                &mut |_| {},
            );
            assert_eq!(result.unwrap().unwrap_err().code, "CANCELLED");
        }
    }
}

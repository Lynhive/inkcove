//! 本地 CLI Agent 预设选项管理，将可执行文件发现与登录鉴权状态解耦。
use super::*;
use mochi_core::ai::models::AiProvider;
use mochi_core::foundation::work_pool;

type DetectionInputs = Vec<(String, String)>;
type DetectionResult = (u64, Vec<(String, String, bool)>);

#[derive(Default)]
pub(super) struct State {
    pub(super) suspended: bool,
    pub(super) reveal_form: bool,
    inputs: Option<DetectionInputs>,
    generation: u64,
    receiver: Option<Receiver<DetectionResult>>,
    cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub(super) tested_provider: Option<AiProvider>,
}

impl App {
    /// Existing CLI choices keep their configuration. A fixed card does not
    /// create a saved provider until the user explicitly selects it.
    pub(super) fn local_agent_provider(&self, protocol: &str) -> Option<AiProvider> {
        if !providers::is_cli_protocol(protocol) {
            return None;
        }
        let selected = mochi_core::ai::providers::selected(&self.settings);
        if let Some(provider) = selected.filter(|provider| provider.protocol == protocol) {
            return Some(provider);
        }
        if let Some(provider) = mochi_core::ai::providers::list(&self.settings)
            .into_iter()
            .find(|provider| provider.protocol == protocol)
        {
            return Some(provider);
        }
        Some(AiProvider {
            id: format!("local-agent-{protocol}"),
            name: providers::protocol_label(protocol).into(),
            protocol: protocol.into(),
            stream: true,
            ..Default::default()
        })
    }

    /// Keep working legacy paths; a moved installation can be selected again
    /// from its fixed card without bringing back a CLI configuration form.
    /// Only an explicit selection persists this repaired executable setting.
    pub(super) fn available_local_agent_provider(&self, protocol: &str) -> Option<AiProvider> {
        let mut provider = self.local_agent_provider(protocol)?;
        if !provider.base_url.trim().is_empty()
            && mochi_core::ai::cli_installation::detect(protocol, &provider.base_url).is_none()
            && mochi_core::ai::cli_installation::detect(protocol, "").is_some()
        {
            provider.base_url.clear();
        }
        Some(provider)
    }

    pub(super) fn ensure_local_agent_installations(&mut self) {
        if self.prefs.local_agents.suspended || self.hwnd_raw == 0 {
            return;
        }
        let inputs = self
            .prefs
            .providers
            .local_agents
            .iter()
            .filter_map(|agent| {
                self.local_agent_provider(&agent.protocol)
                    .map(|provider| (agent.protocol.clone(), provider.base_url))
            })
            .collect::<DetectionInputs>();
        if self.prefs.local_agents.inputs.as_ref() == Some(&inputs) {
            return;
        }
        self.cancel_local_agent_detection();
        self.prefs.local_agents.inputs = Some(inputs.clone());
        let generation = self.prefs.local_agents.generation;
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (sender, receiver) = channel();
        self.prefs.local_agents.cancel = Some(cancel.clone());
        self.prefs.local_agents.receiver = Some(receiver);
        for agent in &mut self.prefs.providers.local_agents {
            agent.installed = None;
            if !agent.testing {
                agent.status = mochi_i18n::text("app.provider.checking_installation").into();
                agent.status_tone = providers::StatusTone::Neutral;
            }
        }
        let hwnd = self.hwnd_raw;
        work_pool::interactive()
            .spawn(move || {
                let mut results = Vec::with_capacity(inputs.len());
                for (protocol, executable) in inputs {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return;
                    }
                    let installed = std::panic::catch_unwind(|| {
                        mochi_core::ai::cli_installation::detect(&protocol, &executable).is_some()
                            || (!executable.trim().is_empty()
                                && mochi_core::ai::cli_installation::detect(&protocol, "")
                                    .is_some())
                    })
                    .unwrap_or(false);
                    results.push((protocol, executable, installed));
                }
                if !cancel.load(std::sync::atomic::Ordering::Relaxed)
                    && sender.send((generation, results)).is_ok()
                {
                    // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            platform::WM_APP_PROVIDER_MODELS_READY,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            })
            .expect("submit worker task");
    }

    pub(super) fn cancel_local_agent_detection(&mut self) {
        if let Some(cancel) = self.prefs.local_agents.cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.prefs.local_agents.receiver = None;
        self.prefs.local_agents.inputs = None;
        self.prefs.local_agents.generation = self.prefs.local_agents.generation.wrapping_add(1);
    }

    pub(super) fn refresh_local_agent_installations(&mut self) {
        self.cancel_provider_test();
        self.cancel_local_agent_detection();
        self.ensure_local_agent_installations();
    }

    pub(super) fn take_local_agent_installations(&mut self) {
        let result = self
            .prefs
            .local_agents
            .receiver
            .as_ref()
            .and_then(|receiver| receiver.try_recv().ok());
        let Some((generation, results)) = result else {
            return;
        };
        if generation != self.prefs.local_agents.generation {
            return;
        }
        self.prefs.local_agents.receiver = None;
        self.prefs.local_agents.cancel = None;
        for (protocol, executable, installed) in results {
            if self
                .local_agent_provider(&protocol)
                .is_none_or(|provider| provider.base_url != executable)
            {
                self.prefs.local_agents.inputs = None;
                continue;
            }
            if let Some(agent) = self
                .prefs
                .providers
                .local_agents
                .iter_mut()
                .find(|agent| agent.protocol == protocol)
            {
                agent.installed = Some(installed);
                if !agent.testing {
                    agent.status = if installed {
                        mochi_i18n::text("app.provider.installed_local_auth").into()
                    } else {
                        mochi_i18n::text("app.provider.installation_not_found").into()
                    };
                    agent.status_tone = if installed {
                        providers::StatusTone::Success
                    } else {
                        providers::StatusTone::Neutral
                    };
                }
            }
        }
    }

    pub(super) fn select_local_agent(&mut self, index: usize) -> anyhow::Result<()> {
        let Some(agent) = self.prefs.providers.local_agents.get(index) else {
            return Ok(());
        };
        anyhow::ensure!(
            agent.installed == Some(true),
            mochi_i18n::text("app.provider.install_and_detect")
        );
        let Some(provider) = self.available_local_agent_provider(&agent.protocol) else {
            return Ok(());
        };
        if !mochi_core::ai::providers::list(&self.settings)
            .iter()
            .any(|saved| saved == &provider)
        {
            mochi_core::ai::providers::save(&self.settings, provider.clone())?;
        }
        mochi_core::ai::providers::select(&self.settings, &provider.id)?;
        self.cancel_provider_test();
        self.cancel_provider_models();
        self.reload_providers();
        Ok(())
    }

    pub(super) fn test_local_agent(&mut self, index: usize) {
        let Some(agent) = self.prefs.providers.local_agents.get(index) else {
            return;
        };
        if agent.testing {
            let protocol = agent.protocol.clone();
            self.cancel_provider_test();
            if let Some(agent) = self
                .prefs
                .providers
                .local_agents
                .iter_mut()
                .find(|agent| agent.protocol == protocol)
            {
                agent.status = mochi_i18n::text("app.provider.test_cancelled").into();
                agent.status_tone = providers::StatusTone::Neutral;
            }
            return;
        }
        if agent.installed != Some(true) {
            return;
        }
        if let Some(provider) = self.available_local_agent_provider(&agent.protocol) {
            self.start_provider_test(provider);
        }
    }
}

#[cfg(test)]
mod tests;

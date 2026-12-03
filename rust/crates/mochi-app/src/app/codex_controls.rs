//! 会话级模型服务与本地 CLI 偏好设置菜单。
use super::*;
use mochi_core::ai::codex::CodexStatus;
use mochi_core::foundation::work_pool;

#[derive(Default)]
pub(super) struct State {
    #[allow(clippy::type_complexity)]
    probe_rx: Option<
        Receiver<(
            u64,
            String,
            String,
            String,
            std::result::Result<CodexStatus, mochi_core::ai::models::AiError>,
        )>,
    >,
    probe_generation: u64,
    probe_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    probe_provider_id: Option<String>,
    probe_protocol: Option<String>,
    catalog_provider_id: Option<String>,
    catalog_executable: Option<String>,
    catalog_protocol: Option<String>,
    catalog: Option<CodexStatus>,
    error: Option<String>,
    error_provider_id: Option<String>,
    error_executable: Option<String>,
    error_protocol: Option<String>,
    chat_anchor: Option<Rect>,
}

impl App {
    pub(super) fn cli_menu_anchor(&self) -> Rect {
        self.prefs
            .codex
            .chat_anchor
            .unwrap_or_else(|| self.renderer.viewport())
    }
    /// Seed a deterministic, offline CLI catalog for the native snapshot
    /// harness. Production flows populate this state only through `probe`.
    pub(super) fn seed_codex_catalog_for_snapshot(
        &mut self,
        provider: &mochi_core::ai::models::AiProvider,
        status: CodexStatus,
    ) {
        self.prefs.codex.catalog_provider_id = Some(provider.id.clone());
        self.prefs.codex.catalog_executable = Some(provider.base_url.clone());
        self.prefs.codex.catalog_protocol = Some(provider.protocol.clone());
        self.prefs.codex.catalog = Some(status);
        self.prefs.codex.error = None;
        self.prefs.codex.error_provider_id = None;
        self.prefs.codex.error_executable = None;
        self.prefs.codex.error_protocol = None;
    }

    pub(super) fn open_chat_provider_settings(&mut self, anchor: Rect) {
        self.prefs.codex.chat_anchor = Some(anchor);
        self.open_chat_provider_menu();
    }

    fn open_chat_provider_menu(&mut self) {
        let selected = mochi_core::ai::providers::selected(&self.settings);
        if let Some(provider) = selected.as_ref().filter(|p| p.is_cli_backend()) {
            self.ensure_codex_catalog(provider.clone());
        } else {
            self.clear_codex_catalog_if_provider_changed(None);
        }

        let provider_list = mochi_core::ai::providers::list(&self.settings);
        let selected_id = selected.as_ref().map(|provider| provider.id.as_str());
        let mut items = vec![MenuItem::new(
            mochi_i18n::text("app.ai.providers.label"),
            MenuAction::OpenCodexModelMenu,
        )
        .hint()];
        for provider in provider_list
            .iter()
            .filter(|provider| !provider.is_cli_backend())
        {
            let label = format!(
                "{} · {}",
                provider.name,
                providers::protocol_label(&provider.protocol)
            );
            let mut item =
                MenuItem::new(label, MenuAction::SelectChatProvider(provider.id.clone()));
            if selected_id == Some(provider.id.as_str()) {
                item = item.icon(Icon::CHECK);
            }
            items.push(item);
        }
        for (protocol, label_key) in [
            (
                providers::CODEX_PROTOCOL,
                "app.provider.protocol.codex_subscription",
            ),
            (
                providers::CLAUDE_CODE_PROTOCOL,
                "app.provider.protocol.claude_code",
            ),
            (
                providers::GROK_CLI_PROTOCOL,
                "app.provider.protocol.grok_cli",
            ),
        ] {
            let action = if protocol == providers::CODEX_PROTOCOL {
                MenuAction::AddCodexProvider
            } else {
                MenuAction::AddCliProvider(protocol.into())
            };
            let mut item = MenuItem::new(mochi_i18n::text(label_key), action);
            if selected
                .as_ref()
                .is_some_and(|provider| provider.protocol == protocol)
            {
                item = item.icon(Icon::CHECK);
            }
            items.push(item);
        }

        if let Some(provider) = selected.filter(|provider| provider.is_cli_backend()) {
            items.push(
                MenuItem::new(
                    mochi_i18n::message(
                        "app.provider.model_label",
                        &[("model", self.codex_model_label(&provider.id))],
                    ),
                    MenuAction::OpenCodexModelMenu,
                )
                .separated(),
            );
            if self
                .active_cli_model()
                .is_some_and(|model| !model.supported_service_tiers.is_empty())
            {
                items.push(MenuItem::new(
                    mochi_i18n::message(
                        "app.provider.service_tier_label",
                        &[("tier", self.codex_tier_label())],
                    ),
                    MenuAction::OpenCodexServiceTierMenu,
                ));
            }
            if self
                .active_cli_model()
                .is_some_and(|model| !model.supported_reasoning_efforts.is_empty())
            {
                items.push(MenuItem::new(
                    mochi_i18n::message(
                        "app.provider.reasoning_effort_label",
                        &[("effort", self.codex_effort_label())],
                    ),
                    MenuAction::OpenCodexReasoningMenu,
                ));
            }
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.provider.local_agent_and_connection_status"),
                    MenuAction::OpenCodexProviderSettings,
                )
                .separated(),
            );

            if self.prefs.codex.probe_rx.is_some() {
                items.push(
                    MenuItem::new(
                        mochi_i18n::message(
                            "app.provider.checking_cli_catalog",
                            &[("name", provider.cli_display_name().to_owned())],
                        ),
                        MenuAction::CancelCodexProbe,
                    )
                    .hint()
                    .separated(),
                );
                items.push(MenuItem::new(
                    mochi_i18n::text("app.provider.cancel_check"),
                    MenuAction::CancelCodexProbe,
                ));
            } else if self.codex_error_matches(&provider) {
                let message = self.prefs.codex.error.as_deref().unwrap_or_default();
                items.push(
                    MenuItem::new(message, MenuAction::RefreshCodexCatalog)
                        .hint()
                        .separated(),
                );
                items.push(MenuItem::new(
                    mochi_i18n::text("app.provider.retry_check"),
                    MenuAction::RefreshCodexCatalog,
                ));
            } else if let Some(status) = self.codex_catalog_for(&provider) {
                if status.logged_in {
                    let plan = status
                        .plan_type
                        .as_deref()
                        .filter(|plan| !plan.trim().is_empty())
                        .map(|plan| format!(" · {plan}"))
                        .unwrap_or_default();
                    let readiness_key = if provider.is_claude_code() {
                        "app.provider.cli.ready"
                    } else {
                        "app.provider.cli.signed_in"
                    };
                    items.push(
                        MenuItem::new(
                            mochi_i18n::message(
                                "app.provider.cli_status_with_plan",
                                &[
                                    ("name", provider.cli_display_name().to_owned()),
                                    ("status", mochi_i18n::text(readiness_key).to_owned()),
                                    ("plan", plan),
                                ],
                            ),
                            MenuAction::RefreshCodexCatalog,
                        )
                        .hint()
                        .separated(),
                    );
                    items.push(MenuItem::new(
                        mochi_i18n::message(
                            "app.provider.refresh_cli_catalog",
                            &[("name", provider.cli_display_name().to_owned())],
                        ),
                        MenuAction::RefreshCodexCatalog,
                    ));
                } else {
                    items.push(
                        MenuItem::new(
                            Self::cli_login_message(&provider),
                            MenuAction::RefreshCodexCatalog,
                        )
                        .hint()
                        .separated(),
                    );
                    items.push(MenuItem::new(
                        mochi_i18n::text("app.provider.redetect_login"),
                        MenuAction::RefreshCodexCatalog,
                    ));
                }
            } else {
                items.push(
                    MenuItem::new(
                        mochi_i18n::message(
                            "app.provider.cli_catalog_not_loaded",
                            &[("name", provider.cli_display_name().to_owned())],
                        ),
                        MenuAction::RefreshCodexCatalog,
                    )
                    .hint()
                    .separated(),
                );
                items.push(MenuItem::new(
                    mochi_i18n::message(
                        "app.provider.check_cli",
                        &[("name", provider.cli_display_name().to_owned())],
                    ),
                    MenuAction::RefreshCodexCatalog,
                ));
            }
            if self.cli_has_faster_tier() {
                items.push(
                    MenuItem::new(
                        self.cli_service_tier_warning(&provider),
                        MenuAction::OpenCodexServiceTierMenu,
                    )
                    .hint(),
                );
            }
        }

        let anchor = self
            .prefs
            .codex
            .chat_anchor
            .unwrap_or_else(|| self.renderer.viewport());
        self.open_assistant_picker(items, anchor);
    }

    fn clear_codex_catalog_if_provider_changed(
        &mut self,
        provider: Option<&mochi_core::ai::models::AiProvider>,
    ) {
        let same_provider = provider.is_some_and(|provider| {
            self.prefs.codex.catalog_provider_id.as_deref() == Some(provider.id.as_str())
                && self.prefs.codex.catalog_executable.as_deref()
                    == Some(provider.base_url.as_str())
                && self.prefs.codex.catalog_protocol.as_deref() == Some(provider.protocol.as_str())
        });
        if same_provider {
            return;
        }
        self.cancel_codex_probe_internal();
        self.prefs.codex.catalog_provider_id = provider.map(|provider| provider.id.clone());
        self.prefs.codex.catalog_executable = provider.map(|provider| provider.base_url.clone());
        self.prefs.codex.catalog_protocol = provider.map(|provider| provider.protocol.clone());
        self.prefs.codex.catalog = None;
        self.prefs.codex.error = None;
        self.prefs.codex.error_provider_id = None;
        self.prefs.codex.error_executable = None;
        self.prefs.codex.error_protocol = None;
    }

    fn ensure_codex_catalog(&mut self, provider: mochi_core::ai::models::AiProvider) {
        self.clear_codex_catalog_if_provider_changed(Some(&provider));
        let has_catalog = self.codex_catalog_for(&provider).is_some();
        let has_error = self.codex_error_matches(&provider);
        let is_probing = self.prefs.codex.probe_rx.is_some()
            && self.prefs.codex.probe_provider_id.as_deref() == Some(provider.id.as_str())
            && self.prefs.codex.probe_protocol.as_deref() == Some(provider.protocol.as_str());
        if !has_catalog && !has_error && !is_probing {
            self.start_codex_probe(provider);
        }
    }

    fn start_codex_probe(&mut self, provider: mochi_core::ai::models::AiProvider) {
        self.cancel_codex_probe_internal();
        let generation = self.prefs.codex.probe_generation.wrapping_add(1);
        self.prefs.codex.probe_generation = generation;
        let cancellation = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = channel();
        let provider_id = provider.id.clone();
        let executable = provider.base_url.clone();
        let protocol = provider.protocol.clone();
        let probe_provider = provider.clone();
        self.prefs.codex.probe_cancel = Some(cancellation.clone());
        self.prefs.codex.probe_rx = Some(rx);
        self.prefs.codex.probe_provider_id = Some(provider_id.clone());
        self.prefs.codex.probe_protocol = Some(protocol.clone());
        self.prefs.codex.error = None;
        self.prefs.codex.error_provider_id = None;
        self.prefs.codex.error_executable = None;
        self.prefs.codex.error_protocol = None;
        let hwnd = self.hwnd_raw;
        work_pool::interactive()
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    mochi_core::ai::cli::probe(&probe_provider, cancellation.clone())
                }))
                .unwrap_or_else(|_| {
                    Err(mochi_core::ai::models::AiError::new(
                        "CLI probe failed internally",
                        "INTERNAL_PANIC",
                    ))
                });
                if !cancellation.load(std::sync::atomic::Ordering::Relaxed)
                    && tx
                        .send((generation, provider_id, executable, protocol, result))
                        .is_ok()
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

    fn cancel_codex_probe_internal(&mut self) {
        if let Some(cancel) = self.prefs.codex.probe_cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.prefs.codex.probe_rx = None;
        self.prefs.codex.probe_provider_id = None;
        self.prefs.codex.probe_protocol = None;
        self.prefs.codex.probe_generation = self.prefs.codex.probe_generation.wrapping_add(1);
    }

    pub(super) fn cancel_codex_probe(&mut self) {
        self.cancel_codex_probe_internal();
        self.prefs.codex.error =
            Some(mochi_i18n::text("app.provider.codex_check_cancelled").into());
        if let Some(provider) = mochi_core::ai::providers::selected(&self.settings)
            .filter(|provider| provider.is_cli_backend())
        {
            self.prefs.codex.error_provider_id = Some(provider.id.clone());
            self.prefs.codex.error_executable = Some(provider.base_url.clone());
            self.prefs.codex.error_protocol = Some(provider.protocol.clone());
            self.prefs.codex.error = Some(mochi_i18n::message(
                "app.provider.cli_check_cancelled",
                &[("name", provider.cli_display_name().to_owned())],
            ));
            self.open_chat_provider_menu();
        }
    }

    pub(super) fn refresh_codex_catalog(&mut self) {
        let Some(provider) = mochi_core::ai::providers::selected(&self.settings)
            .filter(|provider| provider.is_cli_backend())
        else {
            return;
        };
        self.clear_codex_catalog_if_provider_changed(Some(&provider));
        self.start_codex_probe(provider);
        self.open_chat_provider_menu();
    }

    pub(super) fn take_codex_probe(&mut self) {
        let Some(rx) = &self.prefs.codex.probe_rx else {
            return;
        };
        let Ok((generation, provider_id, executable, protocol, result)) = rx.try_recv() else {
            return;
        };
        if generation != self.prefs.codex.probe_generation {
            return;
        }
        self.prefs.codex.probe_rx = None;
        self.prefs.codex.probe_cancel = None;
        self.prefs.codex.probe_provider_id = None;
        self.prefs.codex.probe_protocol = None;
        let selected = mochi_core::ai::providers::selected(&self.settings);
        let Some(provider) = selected.filter(|provider| {
            provider.id == provider_id
                && provider.is_cli_backend()
                && provider.base_url == executable
                && provider.protocol == protocol
        }) else {
            return;
        };
        match result {
            Ok(status) => {
                self.prefs.codex.catalog_provider_id = Some(provider.id.clone());
                self.prefs.codex.catalog_executable = Some(provider.base_url.clone());
                self.prefs.codex.catalog_protocol = Some(provider.protocol.clone());
                self.prefs.codex.catalog = Some(status);
                self.prefs.codex.error = None;
                self.prefs.codex.error_provider_id = None;
                self.prefs.codex.error_executable = None;
                self.prefs.codex.error_protocol = None;
            }
            Err(error) => {
                self.prefs.codex.catalog = None;
                self.prefs.codex.error = Some(Self::cli_probe_error_message(&provider, &error));
                self.prefs.codex.error_provider_id = Some(provider.id.clone());
                self.prefs.codex.error_executable = Some(provider.base_url.clone());
                self.prefs.codex.error_protocol = Some(provider.protocol.clone());
            }
        }
        let loading_menu_is_open = self.overlays.menu.as_ref().is_some_and(|menu| {
            menu.items
                .iter()
                .any(|item| item.action == MenuAction::CancelCodexProbe)
        });
        if loading_menu_is_open {
            self.open_chat_provider_menu();
        }
        self.invalidate_main();
    }

    pub(super) fn select_chat_provider(&mut self, provider_id: &str) {
        let Some(provider) = mochi_core::ai::providers::list(&self.settings)
            .into_iter()
            .find(|provider| provider.id == provider_id)
        else {
            return;
        };
        if let Err(error) = mochi_core::ai::providers::select(&self.settings, provider_id) {
            self.show_global_error_in(
                crate::ui::notifications::Category::Assistant,
                mochi_i18n::message(
                    "app.provider.select_failed",
                    &[("error", error.to_string())],
                ),
            );
            return;
        }
        let _ = self.settings.flush();
        self.reload_providers();
        self.state.status_text = mochi_i18n::message(
            "app.provider.selected_for_next_message",
            &[("name", provider.name.clone())],
        );
        if provider.is_cli_backend() {
            self.ensure_codex_catalog(provider);
            self.open_chat_provider_menu();
        } else {
            self.clear_codex_catalog_if_provider_changed(None);
            self.open_chat_provider_menu();
        }
        self.invalidate_main();
    }

    pub(super) fn add_codex_provider_from_chat(&mut self) {
        self.add_cli_provider_from_chat(providers::CODEX_PROTOCOL);
    }

    pub(super) fn add_cli_provider_from_chat(&mut self, protocol: &str) {
        let Some(provider) = self.available_local_agent_provider(protocol) else {
            return;
        };
        if mochi_core::ai::cli_installation::detect(protocol, &provider.base_url).is_none() {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Assistant,
                mochi_i18n::message(
                    "app.provider.install_cli_required",
                    &[("name", provider.cli_display_name().to_owned())],
                ),
            );
            self.open_settings("ai");
            self.refresh_local_agent_installations();
            return;
        }
        if !mochi_core::ai::providers::list(&self.settings)
            .iter()
            .any(|saved| saved == &provider)
        {
            if let Err(error) = mochi_core::ai::providers::save(&self.settings, provider.clone()) {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Assistant,
                    mochi_i18n::message(
                        "app.provider.select_cli_failed",
                        &[
                            ("name", provider.cli_display_name().to_owned()),
                            ("error", error.to_string()),
                        ],
                    ),
                );
                return;
            }
        }
        self.select_chat_provider(&provider.id);
    }

    pub(super) fn open_codex_provider_settings(&mut self) {
        self.ai.panel.show_gear = false;
        self.open_settings("ai");
    }

    pub(super) fn open_codex_model_menu(&mut self) {
        let Some(provider) = mochi_core::ai::providers::selected(&self.settings)
            .filter(|provider| provider.is_cli_backend())
        else {
            self.open_chat_provider_menu();
            return;
        };
        let Some(status) = self.codex_catalog_for(&provider) else {
            self.open_chat_provider_menu();
            return;
        };
        if !status.logged_in {
            self.open_chat_provider_menu();
            return;
        }
        let current = self
            .settings
            .get(mochi_core::ai::cli::model_setting(&provider))
            .unwrap_or_default();
        let default_model_label = if provider.model.trim().is_empty() {
            mochi_i18n::message(
                "app.provider.follow_cli_default_model",
                &[("name", provider.cli_display_name().to_owned())],
            )
        } else {
            mochi_i18n::message(
                "app.provider.follow_configured_default_model",
                &[("model", provider.model.clone())],
            )
        };
        let mut items = vec![MenuItem::new(
            default_model_label,
            MenuAction::SelectCodexModel(String::new()),
        )];
        if current.is_empty() {
            items[0].icon = Some(Icon::CHECK);
        }
        for model in &status.models {
            let mut item = MenuItem::new(
                format!("{} · {}", model.display_name, model.id),
                MenuAction::SelectCodexModel(model.id.clone()),
            );
            if current == model.id {
                item = item.icon(Icon::CHECK);
            }
            items.push(item);
        }
        let placeholder = mochi_i18n::message(
            "app.provider.search_cli_models",
            &[("name", provider.cli_display_name().to_owned())],
        );
        self.open_cli_choice_menu(items, MenuAction::OpenCodexModelMenu, Some(&placeholder));
    }

    pub(super) fn open_codex_service_tier_menu(&mut self) {
        let Some(model) = self.active_cli_model() else {
            self.open_chat_provider_menu();
            return;
        };
        let Some(provider) = mochi_core::ai::providers::selected(&self.settings) else {
            return;
        };
        let current = self
            .settings
            .get(mochi_core::ai::cli::service_tier_setting(&provider))
            .unwrap_or_default();
        if model.supported_service_tiers.is_empty() {
            self.open_chat_provider_menu();
            return;
        }
        let mut items = vec![MenuItem::new(
            mochi_i18n::message(
                "app.provider.follow_default_service_tier",
                &[("name", provider.cli_display_name().to_owned())],
            ),
            MenuAction::SelectCodexServiceTier(String::new()),
        )];
        for tier in &model.supported_service_tiers {
            if items
                .iter()
                .any(|item| item.action == MenuAction::SelectCodexServiceTier(tier.clone()))
            {
                continue;
            }
            items.push(MenuItem::new(
                Self::service_tier_label(tier),
                MenuAction::SelectCodexServiceTier(tier.clone()),
            ));
        }
        if current.is_empty() {
            items[0].icon = Some(Icon::CHECK);
        } else if let Some(item) = items
            .iter_mut()
            .find(|item| item.action == MenuAction::SelectCodexServiceTier(current.clone()))
        {
            item.icon = Some(Icon::CHECK);
        }
        if self.cli_has_faster_tier() {
            items.push(
                MenuItem::new(
                    self.cli_service_tier_warning(&provider),
                    MenuAction::OpenCodexServiceTierMenu,
                )
                .hint(),
            );
        }
        self.open_cli_choice_menu(items, MenuAction::OpenCodexServiceTierMenu, None);
    }

    pub(super) fn open_codex_reasoning_menu(&mut self) {
        let Some(model) = self.active_cli_model() else {
            self.open_chat_provider_menu();
            return;
        };
        let Some(provider) = mochi_core::ai::providers::selected(&self.settings) else {
            return;
        };
        if model.supported_reasoning_efforts.is_empty() {
            self.open_chat_provider_menu();
            return;
        }
        let current = self
            .settings
            .get(mochi_core::ai::cli::effort_setting(&provider))
            .unwrap_or_default();
        let mut items = vec![MenuItem::new(
            mochi_i18n::message(
                "app.provider.follow_default_reasoning_effort",
                &[("name", provider.cli_display_name().to_owned())],
            ),
            MenuAction::SelectCodexReasoningEffort(String::new()),
        )];
        if current.is_empty() {
            items[0].icon = Some(Icon::CHECK);
        }
        for effort in &model.supported_reasoning_efforts {
            let mut item = MenuItem::new(
                Self::reasoning_effort_label(effort),
                MenuAction::SelectCodexReasoningEffort(effort.clone()),
            );
            if current == *effort {
                item = item.icon(Icon::CHECK);
            }
            items.push(item);
        }
        self.open_cli_choice_menu(items, MenuAction::OpenCodexReasoningMenu, None);
    }

    pub(super) fn select_codex_model(&mut self, model_id: &str) {
        if !self.chat_codex_is_current() {
            return;
        }
        let Some(provider) = mochi_core::ai::providers::selected(&self.settings) else {
            return;
        };
        if !model_id.is_empty()
            && !self.prefs.codex.catalog.as_ref().is_some_and(|status| {
                status.logged_in && status.models.iter().any(|model| model.id == model_id)
            })
        {
            return;
        }
        self.settings
            .set(mochi_core::ai::cli::model_setting(&provider), model_id);
        self.settings
            .set(mochi_core::ai::cli::effort_setting(&provider), "");
        self.settings
            .set(mochi_core::ai::cli::service_tier_setting(&provider), "");
        let _ = self.settings.flush();
        self.state.status_text = mochi_i18n::message(
            "app.provider.model_updated_next_message",
            &[("name", provider.cli_display_name().to_owned())],
        );
    }

    pub(super) fn select_codex_service_tier(&mut self, tier: &str) {
        let Some(model) = self.active_cli_model() else {
            return;
        };
        let Some(provider) = mochi_core::ai::providers::selected(&self.settings) else {
            return;
        };
        if !tier.is_empty()
            && !model
                .supported_service_tiers
                .iter()
                .any(|supported| supported == tier)
        {
            return;
        }
        self.settings
            .set(mochi_core::ai::cli::service_tier_setting(&provider), tier);
        let _ = self.settings.flush();
        let message = if tier == "fast" || tier == "ultrafast" {
            mochi_i18n::message(
                "app.provider.service_tier_updated_with_warning",
                &[
                    ("name", provider.cli_display_name().to_owned()),
                    ("warning", self.cli_service_tier_warning(&provider)),
                ],
            )
        } else {
            mochi_i18n::message(
                "app.provider.service_tier_updated_next_message",
                &[("name", provider.cli_display_name().to_owned())],
            )
        };
        if tier == "fast" || tier == "ultrafast" {
            self.show_global_notice_in(crate::ui::notifications::Category::Assistant, message);
        } else {
            self.state.status_text = message;
        }
    }

    pub(super) fn select_codex_reasoning_effort(&mut self, effort: &str) {
        let Some(model) = self.active_cli_model() else {
            return;
        };
        let Some(provider) = mochi_core::ai::providers::selected(&self.settings) else {
            return;
        };
        if !effort.is_empty()
            && !model
                .supported_reasoning_efforts
                .iter()
                .any(|supported| supported == effort)
        {
            return;
        }
        self.settings
            .set(mochi_core::ai::cli::effort_setting(&provider), effort);
        let _ = self.settings.flush();
        self.state.status_text = mochi_i18n::message(
            "app.provider.reasoning_effort_updated_next_message",
            &[("name", provider.cli_display_name().to_owned())],
        );
    }

    fn active_cli_model(&self) -> Option<mochi_core::ai::codex::CodexModel> {
        let provider = mochi_core::ai::providers::selected(&self.settings)?;
        if !provider.is_cli_backend() {
            return None;
        }
        let status = self.codex_catalog_for(&provider)?;
        if !status.logged_in {
            return None;
        }
        let chosen = self
            .settings
            .get(mochi_core::ai::cli::model_setting(&provider))
            .unwrap_or_default();
        if !chosen.is_empty() {
            // An explicit selection that disappeared from the refreshed
            // catalog must not silently inherit another model's reasoning or
            // speed capabilities. Let the main menu guide the user to choose
            // a model that is currently available.
            return Self::cli_model_from_status(&provider, status, &chosen);
        }
        if !provider.model.trim().is_empty() {
            return Self::cli_model_from_status(&provider, status, &provider.model);
        }
        status
            .models
            .iter()
            .find(|model| model.is_default)
            .or_else(|| status.models.first())
            .cloned()
    }

    fn cli_model_from_status(
        provider: &mochi_core::ai::models::AiProvider,
        status: &CodexStatus,
        model_id: &str,
    ) -> Option<mochi_core::ai::codex::CodexModel> {
        if let Some(model) = status.models.iter().find(|model| model.id == model_id) {
            return Some(model.clone());
        }
        if !provider.is_claude_code() {
            return None;
        }
        let model = mochi_core::ai::claude::model_capabilities_for_id(model_id)?;
        Some(mochi_core::ai::codex::CodexModel {
            id: model_id.trim().to_owned(),
            display_name: model.display_name,
            default_reasoning_effort: model.default_reasoning_effort,
            supported_reasoning_efforts: model.supported_reasoning_efforts,
            supported_service_tiers: model.supported_service_tiers,
            is_default: model.is_default,
        })
    }

    fn cli_has_faster_tier(&self) -> bool {
        self.active_cli_model().is_some_and(|model| {
            model
                .supported_service_tiers
                .iter()
                .any(|tier| !matches!(tier.as_str(), "default" | "standard"))
        })
    }

    fn codex_catalog_for(
        &self,
        provider: &mochi_core::ai::models::AiProvider,
    ) -> Option<&CodexStatus> {
        (self.prefs.codex.catalog_provider_id.as_deref() == Some(provider.id.as_str())
            && self.prefs.codex.catalog_executable.as_deref() == Some(provider.base_url.as_str())
            && self.prefs.codex.catalog_protocol.as_deref() == Some(provider.protocol.as_str()))
        .then_some(self.prefs.codex.catalog.as_ref())
        .flatten()
    }

    fn codex_error_matches(&self, provider: &mochi_core::ai::models::AiProvider) -> bool {
        self.prefs.codex.error.is_some()
            && self.prefs.codex.error_provider_id.as_deref() == Some(provider.id.as_str())
            && self.prefs.codex.error_executable.as_deref() == Some(provider.base_url.as_str())
            && self.prefs.codex.error_protocol.as_deref() == Some(provider.protocol.as_str())
    }

    fn chat_codex_is_current(&self) -> bool {
        mochi_core::ai::providers::selected(&self.settings)
            .is_some_and(|provider| provider.is_cli_backend())
    }

    fn codex_model_label(&self, provider_id: &str) -> String {
        let provider = mochi_core::ai::providers::selected(&self.settings)
            .filter(|provider| provider.id == provider_id);
        let setting = provider
            .as_ref()
            .map(mochi_core::ai::cli::model_setting)
            .unwrap_or(mochi_core::ai::codex_settings::MODEL);
        let chosen = self.settings.get(setting).unwrap_or_default();
        if chosen.is_empty() {
            let configured_default = provider
                .map(|provider| provider.model)
                .filter(|model| !model.trim().is_empty());
            return configured_default
                .map(|model| {
                    mochi_i18n::message(
                        "app.provider.configured_default_model",
                        &[("model", model)],
                    )
                })
                .unwrap_or_else(|| mochi_i18n::text("app.provider.follow_cli_default").into());
        }
        self.prefs
            .codex
            .catalog
            .as_ref()
            .filter(|_| self.prefs.codex.catalog_provider_id.as_deref() == Some(provider_id))
            .and_then(|status| status.models.iter().find(|model| model.id == chosen))
            .map(|model| model.display_name.clone())
            .unwrap_or(chosen)
    }

    fn codex_tier_label(&self) -> String {
        let setting = mochi_core::ai::providers::selected(&self.settings)
            .map(|provider| mochi_core::ai::cli::service_tier_setting(&provider))
            .unwrap_or(mochi_core::ai::codex_settings::SERVICE_TIER);
        let value = self.settings.get(setting).unwrap_or_default();
        if value.is_empty() {
            mochi_i18n::text("app.provider.follow_default").into()
        } else if value == "default" || value == "standard" {
            mochi_i18n::text("app.provider.service_tier.standard").into()
        } else {
            Self::service_tier_label(&value)
        }
    }

    fn codex_effort_label(&self) -> String {
        let setting = mochi_core::ai::providers::selected(&self.settings)
            .map(|provider| mochi_core::ai::cli::effort_setting(&provider))
            .unwrap_or(mochi_core::ai::codex_settings::EFFORT);
        let value = self.settings.get(setting).unwrap_or_default();
        if value.is_empty() {
            let effort = self.active_cli_model().and_then(|model| {
                (!model.default_reasoning_effort.is_empty())
                    .then_some(model.default_reasoning_effort)
            });
            return effort
                .map(|effort| {
                    mochi_i18n::message(
                        "app.provider.follow_default_with_value",
                        &[("value", effort)],
                    )
                })
                .unwrap_or_else(|| mochi_i18n::text("app.provider.follow_default").into());
        }
        Self::reasoning_effort_label(&value)
    }

    fn service_tier_label(value: &str) -> String {
        match value {
            "fast" => mochi_i18n::text("app.provider.service_tier.fast").into(),
            "ultrafast" => mochi_i18n::text("app.provider.service_tier.ultrafast").into(),
            "default" | "standard" => mochi_i18n::text("app.provider.service_tier.standard").into(),
            _ => value.replace(['-', '_'], " ").to_string(),
        }
    }

    fn cli_service_tier_warning(&self, provider: &mochi_core::ai::models::AiProvider) -> String {
        if provider.is_claude_code() {
            mochi_i18n::text("app.provider.claude_fast_uses_extra_credits").into()
        } else {
            mochi_i18n::text("app.provider.faster_tier_may_cost_more").into()
        }
    }

    fn reasoning_effort_label(value: &str) -> String {
        match value {
            "none" => mochi_i18n::text("app.provider.reasoning.none").into(),
            "minimal" => mochi_i18n::text("app.provider.reasoning.minimal").into(),
            "low" => mochi_i18n::text("app.provider.reasoning.low").into(),
            "medium" => mochi_i18n::text("app.provider.reasoning.medium").into(),
            "high" => mochi_i18n::text("app.provider.reasoning.high").into(),
            "xhigh" => mochi_i18n::text("app.provider.reasoning.xhigh").into(),
            "max" => mochi_i18n::text("app.provider.reasoning.max").into(),
            _ => value.to_owned(),
        }
    }

    pub(super) fn cli_probe_error_message(
        provider: &mochi_core::ai::models::AiProvider,
        error: &mochi_core::ai::models::AiError,
    ) -> String {
        let name = provider.cli_display_name();
        match error.code.as_str() {
            "CODEX_NOT_FOUND"
            | "CODEX_START_FAILED"
            | "CLAUDE_NOT_FOUND"
            | "CLAUDE_START_FAILED"
            | "GROK_EXECUTABLE_NOT_FOUND"
            | "GROK_START_FAILED" => {
                mochi_i18n::message("app.provider.cli_not_found", &[("name", name.to_owned())])
            }
            "AUTH_REQUIRED" => Self::cli_login_message(provider),
            _ => mochi_i18n::message(
                "app.provider.cli_probe_failed",
                &[("name", name.to_owned()), ("error", error.message.clone())],
            ),
        }
    }

    fn cli_login_message(provider: &mochi_core::ai::models::AiProvider) -> String {
        let hint = mochi_i18n::text(if provider.is_claude_code() {
            "app.provider.login_hint.claude_code"
        } else if provider.is_grok_cli() {
            "app.provider.login_hint.grok"
        } else {
            "app.provider.login_hint.codex"
        });
        mochi_i18n::message(
            "app.provider.cli_not_logged_in",
            &[
                ("name", provider.cli_display_name().to_owned()),
                ("hint", hint.to_owned()),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deepest_choice_items(app: &App) -> &[MenuItem<MenuAction>] {
        let mut menu = app
            .overlays
            .menu
            .as_ref()
            .expect("chat menu should be open");
        while let Some(submenu) = menu.submenu.as_deref() {
            menu = submenu;
        }
        &menu.items
    }

    fn activate_root_action(app: &mut App, action: &MenuAction) {
        let index = app
            .overlays
            .menu
            .as_ref()
            .expect("provider menu should be open")
            .items
            .iter()
            .position(|item| !item.disabled && &item.action == action)
            .expect("provider menu should contain an enabled action");
        app.activate_menu_item(0, index);
    }

    fn catalog_model(
        id: &str,
        display_name: &str,
        is_default: bool,
        efforts: &[&str],
        tiers: &[&str],
    ) -> mochi_core::ai::codex::CodexModel {
        mochi_core::ai::codex::CodexModel {
            id: id.into(),
            display_name: display_name.into(),
            default_reasoning_effort: efforts.first().copied().unwrap_or_default().into(),
            supported_reasoning_efforts: efforts.iter().map(|value| (*value).into()).collect(),
            supported_service_tiers: tiers.iter().map(|value| (*value).into()).collect(),
            is_default,
        }
    }

    #[test]
    fn codex_menus_follow_provider_default_and_persist_dynamic_choices() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let parent_dir = tempfile::tempdir().unwrap();
        let parent = parent_dir.path().to_path_buf();
        let settings_path = parent.join("settings.json");
        let settings = Arc::new(SettingsService::new(Some(settings_path.clone())));
        let mut app = App::with_settings(settings.clone()).unwrap();
        let provider = mochi_core::ai::models::AiProvider {
            id: "codex-ui-test".into(),
            name: "Codex 订阅".into(),
            base_url: "codex.exe".into(),
            model: "codex-configured".into(),
            protocol: providers::CODEX_PROTOCOL.into(),
            stream: true,
            ..Default::default()
        };
        mochi_core::ai::providers::save(&settings, provider.clone()).unwrap();
        mochi_core::ai::providers::select(&settings, &provider.id).unwrap();
        let status = CodexStatus {
            logged_in: true,
            plan_type: Some("Plus".into()),
            models: vec![
                catalog_model(
                    "codex-configured",
                    "Codex 配置默认",
                    false,
                    &["medium", "high"],
                    &["default", "fast"],
                ),
                catalog_model(
                    "codex-catalog-default",
                    "Codex 目录默认",
                    true,
                    &["low", "max"],
                    &["default", "ultrafast"],
                ),
                catalog_model(
                    "codex-no-effort",
                    "Codex 无可选力度",
                    false,
                    &[],
                    &["default"],
                ),
            ],
        };
        app.seed_codex_catalog_for_snapshot(&provider, status);

        assert_eq!(app.active_cli_model().unwrap().id, "codex-configured");
        app.open_codex_model_menu();
        assert!(app.overlays.menu.as_ref().unwrap().submenu.is_none());
        assert!(deepest_choice_items(&app)[0]
            .label
            .contains("跟随已配置的默认模型"));

        app.open_codex_service_tier_menu();
        let configured_tiers = deepest_choice_items(&app);
        assert!(configured_tiers
            .iter()
            .any(|item| { item.action == MenuAction::SelectCodexServiceTier("fast".into()) }));
        assert!(!configured_tiers
            .iter()
            .any(|item| { item.action == MenuAction::SelectCodexServiceTier("ultrafast".into()) }));

        settings.set(mochi_core::ai::codex_settings::EFFORT, "high");
        settings.set(mochi_core::ai::codex_settings::SERVICE_TIER, "fast");
        app.select_codex_model("codex-catalog-default");
        assert_eq!(
            settings
                .get(mochi_core::ai::codex_settings::MODEL)
                .as_deref(),
            Some("codex-catalog-default")
        );
        assert_eq!(
            settings
                .get(mochi_core::ai::codex_settings::EFFORT)
                .as_deref(),
            Some("")
        );
        assert_eq!(
            settings
                .get(mochi_core::ai::codex_settings::SERVICE_TIER)
                .as_deref(),
            Some("")
        );

        app.open_codex_service_tier_menu();
        assert!(deepest_choice_items(&app)
            .iter()
            .any(|item| { item.action == MenuAction::SelectCodexServiceTier("ultrafast".into()) }));
        app.select_codex_service_tier("ultrafast");
        app.open_codex_reasoning_menu();
        assert!(deepest_choice_items(&app)
            .iter()
            .any(|item| { item.action == MenuAction::SelectCodexReasoningEffort("max".into()) }));
        app.select_codex_reasoning_effort("max");

        // This model omits reasoning but still advertises the default service
        // tier, so only the reasoning row is hidden.
        app.select_codex_model("codex-no-effort");
        app.open_chat_provider_menu();
        assert!(!app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|item| item.action == MenuAction::OpenCodexReasoningMenu));
        assert!(app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|item| item.action == MenuAction::OpenCodexServiceTierMenu));
        app.open_codex_reasoning_menu();
        assert!(!app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|item| item.action == MenuAction::OpenCodexReasoningMenu));
        assert!(app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|item| item.action == MenuAction::OpenCodexServiceTierMenu));

        drop(app);
        let persisted = SettingsService::new(Some(settings_path));
        assert_eq!(
            persisted
                .get(mochi_core::ai::codex_settings::MODEL)
                .as_deref(),
            Some("codex-no-effort")
        );
        // Choosing a new model resets model-specific effort and speed. Empty
        // is the persisted representation of following the model default.
        assert_eq!(
            persisted
                .get(mochi_core::ai::codex_settings::EFFORT)
                .as_deref(),
            Some("")
        );
        assert_eq!(
            persisted
                .get(mochi_core::ai::codex_settings::SERVICE_TIER)
                .as_deref(),
            Some("")
        );
        drop(persisted);
        drop(settings);
    }

    #[test]
    fn cli_menus_use_provider_scoped_settings_and_only_supported_model_options() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let parent_dir = tempfile::tempdir().unwrap();
        let parent = parent_dir.path().to_path_buf();
        let settings_path = parent.join("settings.json");
        let settings = Arc::new(SettingsService::new(Some(settings_path)));
        let mut app = App::with_settings(settings.clone()).unwrap();
        let claude = mochi_core::ai::models::AiProvider {
            id: "claude-ui-test".into(),
            name: "Claude Code".into(),
            base_url: "claude.exe".into(),
            model: "opus".into(),
            protocol: providers::CLAUDE_CODE_PROTOCOL.into(),
            stream: true,
            ..Default::default()
        };
        let grok = mochi_core::ai::models::AiProvider {
            id: "grok-ui-test".into(),
            name: "Grok".into(),
            base_url: "grok.exe".into(),
            model: "grok-4.6".into(),
            protocol: providers::GROK_CLI_PROTOCOL.into(),
            stream: true,
            ..Default::default()
        };
        mochi_core::ai::providers::save(&settings, claude.clone()).unwrap();
        mochi_core::ai::providers::save(&settings, grok.clone()).unwrap();
        mochi_core::ai::providers::select(&settings, &claude.id).unwrap();

        let claude_status = CodexStatus {
            logged_in: true,
            plan_type: Some("API 认证".into()),
            models: vec![
                catalog_model(
                    "opus",
                    "Opus",
                    true,
                    &["low", "medium", "high", "max"],
                    &["standard", "fast"],
                ),
                catalog_model("sonnet", "Sonnet", false, &["low", "medium", "high"], &[]),
                catalog_model("haiku", "Haiku", false, &[], &[]),
            ],
        };
        app.seed_codex_catalog_for_snapshot(&claude, claude_status);
        settings.set("ai.claude.reasoningEffort", "high");
        settings.set("ai.claude.serviceTier", "fast");
        app.open_chat_provider_menu();
        let actions = |app: &App| {
            app.overlays
                .menu
                .as_ref()
                .unwrap()
                .items
                .iter()
                .map(|item| item.action.clone())
                .collect::<Vec<_>>()
        };
        assert!(actions(&app).contains(&MenuAction::OpenCodexServiceTierMenu));
        assert!(actions(&app).contains(&MenuAction::OpenCodexReasoningMenu));
        assert!(app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|item| { item.label.contains("额外 usage credits") }));
        assert!(app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|item| { item.label.contains("Claude Code 已就绪 · API 认证") }));

        settings.set("ai.claude.model", "sonnet");
        app.open_chat_provider_menu();
        assert!(!actions(&app).contains(&MenuAction::OpenCodexServiceTierMenu));
        assert!(actions(&app).contains(&MenuAction::OpenCodexReasoningMenu));
        settings.set("ai.claude.model", "haiku");
        app.open_chat_provider_menu();
        assert!(!actions(&app).contains(&MenuAction::OpenCodexServiceTierMenu));
        assert!(!actions(&app).contains(&MenuAction::OpenCodexReasoningMenu));

        // Known full Claude IDs may not be part of the CLI's curated alias
        // picker. Their documented capabilities still drive the chat menu;
        // arbitrary custom IDs remain capability-free.
        settings.set("ai.claude.model", "claude-opus-5-5");
        app.open_chat_provider_menu();
        assert_eq!(app.active_cli_model().unwrap().id, "claude-opus-5-5");
        assert!(actions(&app).contains(&MenuAction::OpenCodexServiceTierMenu));
        assert!(actions(&app).contains(&MenuAction::OpenCodexReasoningMenu));
        activate_root_action(&mut app, &MenuAction::OpenCodexServiceTierMenu);
        assert!(app.overlays.menu.as_ref().unwrap().submenu.is_some());
        assert!(actions(&app).contains(&MenuAction::OpenCodexReasoningMenu));
        assert!(deepest_choice_items(&app)
            .iter()
            .any(|item| { item.action == MenuAction::SelectCodexServiceTier("fast".into()) }));
        activate_root_action(&mut app, &MenuAction::OpenCodexReasoningMenu);
        assert!(deepest_choice_items(&app)
            .iter()
            .any(|item| { item.action == MenuAction::SelectCodexReasoningEffort("xhigh".into()) }));
        settings.set("ai.claude.model", "claude-custom-model");
        app.open_chat_provider_menu();
        assert!(app.active_cli_model().is_none());
        assert!(!actions(&app).contains(&MenuAction::OpenCodexServiceTierMenu));
        assert!(!actions(&app).contains(&MenuAction::OpenCodexReasoningMenu));

        app.seed_codex_catalog_for_snapshot(
            &grok,
            CodexStatus {
                logged_in: true,
                plan_type: None,
                models: vec![
                    catalog_model(
                        "grok-4.6",
                        "Grok 4.6",
                        true,
                        &["xhigh", "high", "medium", "low"],
                        &[],
                    ),
                    catalog_model(
                        "grok-4.7-build-fast",
                        "Grok 4.7 Build Fast",
                        false,
                        &["xhigh", "high", "medium", "low"],
                        &[],
                    ),
                ],
            },
        );
        settings.set("ai.grok.model", "grok-4.6");
        settings.set("ai.grok.reasoningEffort", "xhigh");
        settings.set("ai.grok.serviceTier", "unsupported-stale-value");
        app.select_chat_provider(&grok.id);
        assert!(!actions(&app).contains(&MenuAction::OpenCodexServiceTierMenu));
        assert!(actions(&app).contains(&MenuAction::OpenCodexReasoningMenu));
        assert!(!app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|item| item.label.contains("速度：")));
        activate_root_action(&mut app, &MenuAction::OpenCodexModelMenu);
        assert!(app.overlays.menu.as_ref().unwrap().submenu.is_some());
        assert!(actions(&app).contains(&MenuAction::OpenCodexReasoningMenu));
        assert!(deepest_choice_items(&app)
            .iter()
            .any(|item| { item.label.contains("grok-4.7-build-fast") }));
        activate_root_action(&mut app, &MenuAction::OpenCodexReasoningMenu);
        assert!(deepest_choice_items(&app)
            .iter()
            .any(|item| item.action == MenuAction::SelectCodexReasoningEffort("xhigh".into())));
        app.select_codex_service_tier("fast");
        assert_eq!(
            settings.get("ai.grok.serviceTier").as_deref(),
            Some("unsupported-stale-value")
        );

        // A model from one CLI only clears that CLI's model-specific options.
        settings.set("ai.claude.model", "opus");
        settings.set("ai.claude.reasoningEffort", "medium");
        settings.set("ai.claude.serviceTier", "fast");
        app.select_codex_model("grok-4.7-build-fast");
        assert_eq!(
            settings.get("ai.grok.model").as_deref(),
            Some("grok-4.7-build-fast")
        );
        assert_eq!(settings.get("ai.grok.reasoningEffort").as_deref(), Some(""));
        assert_eq!(settings.get("ai.grok.serviceTier").as_deref(), Some(""));
        assert_eq!(settings.get("ai.claude.model").as_deref(), Some("opus"));
        assert_eq!(
            settings.get("ai.claude.reasoningEffort").as_deref(),
            Some("medium")
        );
        assert_eq!(
            settings.get("ai.claude.serviceTier").as_deref(),
            Some("fast")
        );

        // A cached catalog never crosses protocol identity, even when the
        // provider id and executable path are otherwise unchanged.
        let mut wrong_protocol = grok.clone();
        wrong_protocol.protocol = providers::CLAUDE_CODE_PROTOCOL.into();
        assert!(app.codex_catalog_for(&wrong_protocol).is_none());

        // Simulate changing a provider's protocol while its async probe is in
        // flight. The response has the same provider id and executable, so
        // only protocol identity prevents the stale Claude result from being
        // installed for Grok.
        mochi_core::ai::providers::save(&settings, wrong_protocol.clone()).unwrap();
        mochi_core::ai::providers::select(&settings, &wrong_protocol.id).unwrap();
        let (tx, rx) = channel();
        app.prefs.codex.probe_generation = 77;
        app.prefs.codex.probe_rx = Some(rx);
        app.prefs.codex.probe_provider_id = Some(wrong_protocol.id.clone());
        app.prefs.codex.probe_protocol = Some(wrong_protocol.protocol.clone());
        app.prefs.codex.catalog = None;
        tx.send((
            77,
            wrong_protocol.id.clone(),
            wrong_protocol.base_url.clone(),
            wrong_protocol.protocol.clone(),
            Ok(CodexStatus {
                logged_in: true,
                plan_type: None,
                models: vec![catalog_model("opus", "Opus", true, &["high"], &[])],
            }),
        ))
        .unwrap();
        mochi_core::ai::providers::save(&settings, grok.clone()).unwrap();
        mochi_core::ai::providers::select(&settings, &grok.id).unwrap();
        app.take_codex_probe();
        assert!(app.codex_catalog_for(&grok).is_none());
        assert!(app.prefs.codex.catalog.is_none());

        settings.flush().unwrap();
        drop(app);
        drop(settings);
    }
}

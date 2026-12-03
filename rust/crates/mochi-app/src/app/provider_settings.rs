//! 管理 AI 服务配置，并处理连通性测试。
use super::*;
use mochi_core::foundation::work_pool;

#[derive(Debug)]
pub(super) enum ProviderTestResult {
    Response(bool, Option<String>),
    Panicked,
}

pub(super) fn catch_provider_test(
    work: impl FnOnce() -> (bool, Option<String>),
) -> ProviderTestResult {
    // The process panic hook records thread details and the backtrace before this
    // catch converts the failure into a UI result.
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok((ok, error)) => ProviderTestResult::Response(ok, error),
        Err(_) => ProviderTestResult::Panicked,
    }
}

impl App {
    pub(super) fn reload_providers(&mut self) {
        self.prefs.providers.actions = self
            .settings
            .get("ai.actionPermissions")
            .map(|raw| mochi_core::ai::permission::ActionPermissions::from_setting(&raw))
            .unwrap_or_default();
        self.prefs.providers.inline_enabled = self.inline_completion_enabled();
        self.prefs.providers.all = mochi_core::ai::providers::list(&self.settings);
        self.prefs.providers.selected =
            mochi_core::ai::providers::selected(&self.settings).map(|p| p.id);
        self.prefs.providers.loaded = true;
        self.ai.panel.provider_missing = ai_runtime::load_provider(&self.settings).is_none();
        crate::app::retrieval_engine::invalidate_embedding_probe_cache();
    }

    pub(super) fn paint_provider_settings(&mut self, area: Rect, p: &Palette) {
        self.paint_provider_settings_with(area, false, p);
    }

    pub(super) fn paint_provider_settings_in_modal(&mut self, area: Rect, p: &Palette) {
        self.paint_provider_settings_with(area, true, p);
    }

    fn paint_provider_settings_with(&mut self, area: Rect, in_modal: bool, p: &Palette) {
        let compute_layout = |s: &providers::State| {
            if in_modal {
                providers::layout_in_modal(s, area)
            } else {
                providers::layout(s, area)
            }
        };
        if !self.prefs.providers.loaded {
            self.reload_providers();
        }
        self.ensure_local_agent_installations();
        self.take_local_agent_installations();
        let reveal_form = std::mem::take(&mut self.prefs.local_agents.reveal_form);
        let s = &mut self.prefs.providers;
        s.interaction.tick(Self::now_ms());
        let mut lay = compute_layout(s);
        if reveal_form {
            if let Some(card) = lay.form_card {
                s.scroll = (s.scroll + card.top - lay.body.top - 16.0).clamp(0.0, lay.max_scroll());
                lay = compute_layout(s);
            }
        }
        if s.scroll > lay.max_scroll() {
            s.scroll = lay.max_scroll();
            lay = compute_layout(s);
        }
        providers::paint(
            &mut self.list,
            area,
            s,
            &lay,
            self.focus == Focus::ProviderField,
            p,
        );
        self.prefs.provider_layout = lay;
    }

    pub(super) fn save_provider_form(&mut self) -> anyhow::Result<()> {
        let Some(form) = &self.prefs.providers.form else {
            return Ok(());
        };
        let current = mochi_core::ai::providers::list(&self.settings)
            .into_iter()
            .find(|provider| provider.id == form.id);
        let value = match current {
            Some(current) => form.merge_edited_fields(current),
            None if form.editing_existing => {
                anyhow::bail!(
                    "{}",
                    mochi_i18n::text("app.provider.deleted_in_another_window")
                )
            }
            None => form.value(),
        };
        mochi_core::ai::providers::save(&self.settings, value)?;
        // 保存会关闭编辑器。先停掉进行中的提供方探测，避免它完成时更新
        // 一个已经不存在的表单。
        self.cancel_provider_test();
        self.cancel_provider_models();
        self.prefs.providers.form = None;
        self.focus = Focus::Main;
        self.reload_providers();
        Ok(())
    }

    pub(super) fn on_provider_click(&mut self, x: f32, y: f32) {
        if self
            .prefs
            .provider_layout
            .scrollbar_hotzone()
            .contains(x, y)
        {
            self.focus = Focus::Main;
            let lay = &self.prefs.provider_layout;
            if lay.scrollbar_thumb.contains(x, y) {
                self.drag = Some(Drag {
                    target: DragTarget::SettingsContent,
                    grab_offset: y - lay.scrollbar_thumb.top,
                });
            } else {
                let grab = lay.scrollbar_thumb.height() * 0.5;
                self.prefs.providers.scroll = settings::scrollbar_scroll_from_pointer(
                    lay.scrollbar_track,
                    lay.scrollbar_thumb,
                    lay.max_scroll(),
                    y,
                    grab,
                );
                self.drag = Some(Drag {
                    target: DragTarget::SettingsContent,
                    grab_offset: grab,
                });
                self.invalidate_main();
            }
            return;
        }
        let Some(hit) = self.prefs.provider_layout.hit(x, y) else {
            return;
        };
        self.prefs.providers.interaction.reduce_motion =
            !platform::client_area_animations_enabled();
        self.prefs.providers.interaction.press(hit, Self::now_ms());
        let result = match hit {
            providers::Hit::Protocol => {
                if let Some(form) = &self.prefs.providers.form {
                    let mut items = Vec::with_capacity(providers::API_PROTOCOLS.len());
                    for (protocol, label) in providers::API_PROTOCOLS {
                        let mut item = MenuItem::new(
                            mochi_i18n::text(label),
                            MenuAction::SelectProviderProtocol(
                                form.id.clone(),
                                protocol.to_owned(),
                            ),
                        );
                        if form.protocol == protocol {
                            item = item.icon(Icon::CHECK);
                        }
                        items.push(item);
                    }
                    let anchor = self
                        .prefs
                        .provider_layout
                        .entries
                        .iter()
                        .find(|(_, entry)| *entry == hit)
                        .map(|(rect, _)| *rect)
                        .unwrap_or_else(|| self.renderer.viewport());
                    self.overlays.menu =
                        Some(Menu::open_anchored(items, anchor, self.renderer.viewport()));
                }
                return;
            }
            providers::Hit::Preset => {
                if let Some(form) = &self.prefs.providers.form {
                    let mut items = vec![MenuItem::new(
                        mochi_i18n::text("app.provider.custom"),
                        MenuAction::SelectProviderPreset(form.id.clone(), None),
                    )];
                    for supported in [true, false] {
                        for (i, p) in mochi_core::ai::provider_presets::all()
                            .iter()
                            .enumerate()
                            .filter(|(_, p)| p.supported == supported)
                        {
                            let label = if supported {
                                p.name.clone()
                            } else {
                                mochi_i18n::message(
                                    "app.provider.unsupported_preset",
                                    &[("name", p.name.clone()), ("protocol", p.protocol.clone())],
                                )
                            };
                            items.push(
                                MenuItem::new(
                                    label,
                                    MenuAction::SelectProviderPreset(form.id.clone(), Some(i)),
                                )
                                .disabled(!supported),
                            );
                        }
                    }
                    let anchor = self
                        .prefs
                        .provider_layout
                        .entries
                        .iter()
                        .find(|(_, h)| *h == hit)
                        .unwrap()
                        .0;
                    self.overlays.menu = Some(Menu::open_searchable_anchored(
                        items,
                        anchor,
                        self.renderer.viewport(),
                        mochi_i18n::text("app.provider.search_placeholder"),
                    ));
                }
                return;
            }
            providers::Hit::Options => {
                self.overlays.settings_overlay = Some(("ai".into(), "parameters".into()));
                self.prefs.scroll = 0.0;
                self.focus = Focus::Main;
                self.invalidate_main();
                Ok(())
            }
            providers::Hit::AgentLogs => {
                self.overlays.settings_overlay = Some(("ai".into(), "agent-logs".into()));
                self.prefs.scroll = 0.0;
                self.focus = Focus::Main;
                self.invalidate_main();
                Ok(())
            }
            providers::Hit::Permission(i) => {
                let action = mochi_core::ai::permission::AiToolAction::ALL[i];
                let allowed = !self.prefs.providers.actions.is_allowed(action);
                self.prefs.providers.actions.set(action, allowed);
                self.settings.set(
                    "ai.actionPermissions",
                    &self.prefs.providers.actions.to_setting(),
                );
                self.sync_ai_action_permissions();
                self.settings.flush()
            }
            providers::Hit::ToggleInline => {
                let enabled = !self.prefs.providers.inline_enabled;
                self.set_inline_completion_enabled(enabled)
            }
            providers::Hit::Add => {
                self.cancel_provider_models();
                self.prefs.providers.form =
                    Some(providers::Form::new(mochi_core::ai::models::AiProvider {
                        id: uuid_v4(),
                        base_url: providers::OPENAI_BASE_URL.into(),
                        model: providers::OPENAI_DEFAULT_MODEL.into(),
                        stream: true,
                        protocol: providers::OPENAI_PROTOCOL.into(),
                        ..Default::default()
                    }));
                self.prefs.providers.scroll = 0.0;
                self.prefs.local_agents.reveal_form = true;
                self.focus = Focus::ProviderField;
                Ok(())
            }
            providers::Hit::Edit(i) => {
                self.cancel_provider_models();
                if let Some(p) = self
                    .prefs
                    .providers
                    .all
                    .get(i)
                    .filter(|p| !p.is_cli_backend())
                    .cloned()
                {
                    let mut form = providers::Form::new(p);
                    form.editing_existing = true;
                    self.prefs.providers.form = Some(form);
                    self.prefs.providers.scroll = 0.0;
                    self.prefs.local_agents.reveal_form = true;
                    self.focus = Focus::ProviderField;
                }
                Ok(())
            }
            providers::Hit::Field(i) => {
                if let (Some(form), Some(r)) = (
                    &mut self.prefs.providers.form,
                    self.prefs.provider_layout.field(i),
                ) {
                    form.focus = i;
                    if i == 3 {
                        form.fields[i].click_masked(x - r.left - 12.0, shift_down());
                    } else {
                        form.fields[i].click(x - r.left - 12.0, shift_down());
                    }
                    self.drag = Some(Drag {
                        target: DragTarget::ProviderFieldSelect,
                        grab_offset: 0.0,
                    });
                    self.focus = Focus::ProviderField;
                }
                Ok(())
            }
            providers::Hit::Stream => {
                if let Some(f) = self.prefs.providers.form.as_mut() {
                    f.stream = !f.stream;
                }
                Ok(())
            }
            providers::Hit::Cancel => {
                self.cancel_provider_models();
                self.prefs.providers.form = None;
                self.focus = Focus::Main;
                Ok(())
            }
            providers::Hit::Save => self.save_provider_form(),
            providers::Hit::Select(i) => {
                self.cancel_provider_test();
                self.cancel_provider_models();
                let p = self.prefs.providers.all.get(i).cloned();
                if let Some(p) = p {
                    let r = mochi_core::ai::providers::select(&self.settings, &p.id);
                    self.reload_providers();
                    r
                } else {
                    Ok(())
                }
            }
            providers::Hit::Delete(i) => {
                if let Some(p) = self.prefs.providers.all.get(i) {
                    self.overlays.dialog = Some(Dialog {
                        title: mochi_i18n::text("app.provider.delete_title").into(),
                        description: mochi_i18n::message(
                            "app.provider.delete_confirmation",
                            &[("name", p.name.clone())],
                        ),
                        field: None,
                        fields: Vec::new(),
                        active_field: 0,
                        error: String::new(),
                        note: None,
                        buttons: vec![
                            DialogButton {
                                label: mochi_i18n::text("app.common.cancel").into(),
                                kind: ButtonKind::Ghost,
                                action: DialogAction::Dismiss,
                            },
                            DialogButton {
                                label: mochi_i18n::text("app.menu.delete").into(),
                                kind: ButtonKind::Danger,
                                action: DialogAction::DeleteProvider(p.id.clone()),
                            },
                        ],
                        dismiss: DialogAction::Dismiss,
                        hover: None,
                    });
                    self.focus = Focus::Dialog;
                }
                Ok(())
            }
            providers::Hit::Test(i) => {
                if let Some(p) = self.prefs.providers.all.get(i).cloned() {
                    if self.prefs.providers.test_provider_id.as_deref() == Some(p.id.as_str()) {
                        self.cancel_provider_test();
                        self.prefs.providers.status =
                            mochi_i18n::text("app.provider.test_cancelled").into();
                        self.prefs.providers.status_tone = providers::StatusTone::Neutral;
                    } else {
                        self.start_provider_test(p);
                    }
                }
                return;
            }
            providers::Hit::LocalAgentSelect(index) => self.select_local_agent(index),
            providers::Hit::LocalAgentTest(index) => {
                self.test_local_agent(index);
                return;
            }
            providers::Hit::LocalAgentDetect => {
                self.refresh_local_agent_installations();
                return;
            }
            providers::Hit::Models => {
                if self.prefs.providers.models_provider_id.is_some() {
                    self.cancel_provider_models();
                    self.prefs.providers.status =
                        mochi_i18n::text("app.provider.models_cancelled").into();
                    self.prefs.providers.status_tone = providers::StatusTone::Neutral;
                } else if let Some(form) = self.prefs.providers.form.as_ref() {
                    self.start_provider_models(form.value());
                }
                return;
            }
        };
        self.prefs.providers.status_tone = match &result {
            Err(_) => providers::StatusTone::Error,
            Ok(())
                if matches!(
                    hit,
                    providers::Hit::Save
                        | providers::Hit::Select(_)
                        | providers::Hit::LocalAgentSelect(_)
                ) =>
            {
                providers::StatusTone::Success
            }
            Ok(()) => providers::StatusTone::Neutral,
        };
        self.prefs.providers.status = match result {
            Ok(()) if hit == providers::Hit::Save => mochi_i18n::text("app.provider.saved").into(),
            Ok(())
                if matches!(
                    hit,
                    providers::Hit::Select(_) | providers::Hit::LocalAgentSelect(_)
                ) =>
            {
                mochi_i18n::text("app.provider.selected").into()
            }
            Ok(()) => String::new(),
            Err(e) => {
                mochi_i18n::message("app.provider.action_failed", &[("error", e.to_string())])
            }
        };
    }

    pub(super) fn cancel_provider_test(&mut self) {
        if let Some(cancel) = self.prefs.provider_cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.prefs.provider_rx = None;
        self.prefs.provider_generation = self.prefs.provider_generation.wrapping_add(1);
        self.prefs.providers.test_provider_id = None;
        self.prefs.local_agents.tested_provider = None;
        for agent in &mut self.prefs.providers.local_agents {
            if agent.testing {
                agent.testing = false;
                agent.status = mochi_i18n::text("app.provider.test_cancelled").into();
                agent.status_tone = providers::StatusTone::Neutral;
            }
        }
    }

    pub(super) fn start_provider_test(&mut self, provider: mochi_core::ai::models::AiProvider) {
        self.cancel_provider_models();
        self.cancel_provider_test();
        let generation = self.prefs.provider_generation;
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = channel();
        let is_cli = provider.is_cli_backend();
        self.prefs.local_agents.tested_provider = Some(provider.clone());
        if let Some(agent) = self
            .prefs
            .providers
            .local_agents
            .iter_mut()
            .find(|agent| agent.protocol == provider.protocol)
        {
            agent.testing = true;
            agent.status = mochi_i18n::text("app.provider.testing_local_connection").into();
            agent.status_tone = providers::StatusTone::Neutral;
        }
        self.prefs.provider_cancel = Some(cancel.clone());
        self.prefs.provider_rx = Some(rx);
        self.prefs.providers.test_provider_id = Some(provider.id.clone());
        self.prefs.providers.status = if is_cli {
            mochi_i18n::message(
                "app.provider.connecting_local_agent",
                &[("name", provider.cli_display_name().to_owned())],
            )
        } else {
            mochi_i18n::message(
                "app.provider.testing_connection",
                &[(
                    "seconds",
                    mochi_core::ai::service::CONNECTION_TIMEOUT_SECONDS.to_string(),
                )],
            )
        };
        self.prefs.providers.status_tone = providers::StatusTone::Neutral;
        let hwnd = self.hwnd_raw;
        work_pool::interactive()
            .spawn(move || {
                let result = catch_provider_test(|| {
                    mochi_core::ai::service::AiService::with_cancel_timeout(
                        provider,
                        cancel.clone(),
                        std::time::Duration::from_secs(
                            mochi_core::ai::service::CONNECTION_TIMEOUT_SECONDS,
                        ),
                    )
                    .test_connection()
                });
                if !cancel.load(std::sync::atomic::Ordering::Relaxed)
                    && tx.send((generation, result)).is_ok()
                {
                    // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            platform::WM_APP_PROVIDER_READY,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            })
            .expect("submit worker task");
    }

    pub fn take_provider_test(&mut self) {
        let Some(rx) = &self.prefs.provider_rx else {
            return;
        };
        let Ok((generation, result)) = rx.try_recv() else {
            return;
        };
        if generation != self.prefs.provider_generation {
            return;
        }
        let test_provider_id = self.prefs.providers.test_provider_id.clone();
        let tested_provider = self.prefs.local_agents.tested_provider.take().or_else(|| {
            self.prefs
                .providers
                .all
                .iter()
                .find(|provider| test_provider_id.as_deref() == Some(provider.id.as_str()))
                .cloned()
        });
        self.prefs.provider_rx = None;
        self.prefs.provider_cancel = None;
        self.prefs.providers.test_provider_id = None;
        let stale_cli_test = tested_provider
            .as_ref()
            .filter(|provider| provider.is_cli_backend())
            .is_some_and(|tested| {
                self.available_local_agent_provider(&tested.protocol)
                    .is_none_or(|current| {
                        current.id != tested.id
                            || current.protocol != tested.protocol
                            || current.base_url != tested.base_url
                            || current.model != tested.model
                    })
            });
        if stale_cli_test {
            let status = mochi_i18n::text("app.provider.local_agent_changed_retest");
            self.prefs.providers.status = status.into();
            self.prefs.providers.status_tone = providers::StatusTone::Neutral;
            if let Some(provider) = tested_provider
                .as_ref()
                .filter(|provider| provider.is_cli_backend())
            {
                if let Some(agent) = self
                    .prefs
                    .providers
                    .local_agents
                    .iter_mut()
                    .find(|agent| agent.protocol == provider.protocol)
                {
                    agent.testing = false;
                    agent.status = status.into();
                    agent.status_tone = providers::StatusTone::Neutral;
                }
            }
            return;
        }
        let provider_is_cli = tested_provider
            .as_ref()
            .is_some_and(|provider| provider.is_cli_backend());
        let ok = matches!(&result, ProviderTestResult::Response(true, _));
        self.prefs.providers.status = if ok {
            if provider_is_cli {
                mochi_i18n::text("app.provider.local_connection_ok").into()
            } else {
                mochi_i18n::text("app.provider.connection_succeeded").into()
            }
        } else {
            match result {
                ProviderTestResult::Panicked => {
                    mochi_i18n::text("app.provider.test_internal_error").into()
                }
                ProviderTestResult::Response(_, error) => {
                    let message = error.unwrap_or_else(|| {
                        mochi_i18n::text("app.provider.no_usable_response").into()
                    });
                    mochi_i18n::message("app.provider.connection_failed", &[("message", message)])
                }
            }
        };
        self.prefs.providers.status_tone = if ok {
            providers::StatusTone::Success
        } else {
            providers::StatusTone::Error
        };
        if let Some(provider) = tested_provider
            .as_ref()
            .filter(|provider| provider.is_cli_backend())
        {
            if let Some(agent) = self
                .prefs
                .providers
                .local_agents
                .iter_mut()
                .find(|agent| agent.protocol == provider.protocol)
            {
                agent.testing = false;
                agent.status = self.prefs.providers.status.clone();
                agent.status_tone = self.prefs.providers.status_tone;
            }
        }
    }

    pub(super) fn cancel_provider_models(&mut self) {
        if let Some(cancel) = self.prefs.provider_models_cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.prefs.provider_models_rx = None;
        self.prefs.provider_models_generation =
            self.prefs.provider_models_generation.wrapping_add(1);
        self.prefs.providers.models_provider_id = None;
    }

    pub(super) fn start_provider_models(&mut self, provider: mochi_core::ai::models::AiProvider) {
        self.cancel_provider_test();
        self.cancel_provider_models();
        let generation = self.prefs.provider_models_generation;
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = channel();
        let provider_id = provider.id.clone();
        let base_url = provider.base_url.clone();
        let is_cli = provider.is_cli_backend();
        self.prefs.provider_models_cancel = Some(cancel.clone());
        self.prefs.provider_models_rx = Some(rx);
        self.prefs.providers.models_provider_id = Some(provider_id.clone());
        self.prefs.providers.status = if is_cli {
            mochi_i18n::message(
                "app.provider.reading_cli_models",
                &[("name", provider.cli_display_name().to_owned())],
            )
        } else {
            mochi_i18n::message(
                "app.provider.fetching_models",
                &[(
                    "seconds",
                    mochi_core::ai::service::CONNECTION_TIMEOUT_SECONDS.to_string(),
                )],
            )
        };
        self.prefs.providers.status_tone = providers::StatusTone::Neutral;
        let hwnd = self.hwnd_raw;
        work_pool::interactive()
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    mochi_core::ai::service::AiService::with_cancel_timeout(
                        provider,
                        cancel.clone(),
                        std::time::Duration::from_secs(
                            mochi_core::ai::service::CONNECTION_TIMEOUT_SECONDS,
                        ),
                    )
                    .list_models()
                    .map_err(|error| error.to_string())
                }))
                .unwrap_or_else(|_| {
                    Err(mochi_i18n::text("app.provider.models_internal_error").to_owned())
                });
                if !cancel.load(std::sync::atomic::Ordering::Relaxed)
                    && tx.send((generation, provider_id, base_url, result)).is_ok()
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

    pub fn take_provider_models(&mut self) {
        self.take_local_agent_installations();
        let response = self
            .prefs
            .provider_models_rx
            .as_ref()
            .and_then(|rx| rx.try_recv().ok());
        if let Some((generation, provider_id, base_url, result)) = response {
            if generation == self.prefs.provider_models_generation {
                self.prefs.provider_models_rx = None;
                self.prefs.provider_models_cancel = None;
                self.prefs.providers.models_provider_id = None;
                match result {
                    Ok(models) => {
                        let Some(form) = self.prefs.providers.form.as_ref().filter(|form| {
                            form.id == provider_id && form.value().base_url == base_url
                        }) else {
                            self.take_codex_probe();
                            return;
                        };
                        let current = form.fields[2].text().trim().to_owned();
                        let value = form.value();
                        let is_cli = value.is_cli_backend();
                        let mut items =
                            Vec::with_capacity(models.len() + if is_cli { 1 } else { 0 });
                        if is_cli {
                            let mut item = MenuItem::new(
                                mochi_i18n::message(
                                    "app.provider.follow_cli_default_model",
                                    &[("name", value.cli_display_name().to_owned())],
                                ),
                                MenuAction::SelectProviderModel(provider_id.clone(), String::new()),
                            );
                            if current.is_empty() {
                                item = item.icon(Icon::CHECK);
                            }
                            items.push(item);
                        }
                        items.extend(models.into_iter().map(|model| {
                            let mut item = MenuItem::new(
                                model.clone(),
                                MenuAction::SelectProviderModel(provider_id.clone(), model.clone()),
                            );
                            if current == model {
                                item = item.icon(Icon::CHECK);
                            }
                            item
                        }));
                        let count = items.len();
                        let anchor = self
                            .prefs
                            .provider_layout
                            .field(2)
                            .unwrap_or_else(|| self.renderer.viewport());
                        self.overlays.menu =
                            Some(Menu::open_anchored(items, anchor, self.renderer.viewport()));
                        self.prefs.providers.status = mochi_i18n::message(
                            "app.provider.models_loaded",
                            &[("count", count.to_string())],
                        );
                        self.prefs.providers.status_tone = providers::StatusTone::Success;
                    }
                    Err(error) => {
                        self.prefs.providers.status = mochi_i18n::message(
                            "app.provider.models_failed",
                            &[("message", error)],
                        );
                        self.prefs.providers.status_tone = providers::StatusTone::Error;
                    }
                }
            }
        }
        self.take_codex_probe();
    }
}

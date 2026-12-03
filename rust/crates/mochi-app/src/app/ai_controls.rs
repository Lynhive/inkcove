//! Agent 选择、审批模式和会话挂载点；界面选择只影响下一次固定请求，
//! 不会扩大正在运行的工具注册表。
use super::*;
impl App {
    pub(super) fn reload_ai_agents(&mut self) {
        let Some(ws) = self.shell.workspace() else {
            return;
        };
        let agents = mochi_core::ai::agent_config::AgentConfigService::new(&ws.root).load_agents();
        let requested = self
            .ai
            .panel
            .selected_agent_id
            .clone()
            .or_else(|| self.settings.get("ai.selectedAgentId"));
        let chosen = requested
            .as_ref()
            .and_then(|id| agents.iter().find(|a| &a.id == id))
            .or_else(|| {
                agents
                    .iter()
                    .find(|a| a.id == mochi_core::ai::agent_config::GENERAL_ASSISTANT_ID)
            });
        // 插件贡献的 Agent（`plugin:<插件 id>/<agent id>`）排在工作区 Agent 之后。
        let plugin_agents = self
            .plugin_host()
            .map(|host| host.ai_agents())
            .unwrap_or_default();
        let plugin_choice = requested
            .as_ref()
            .filter(|id| id.starts_with("plugin:"))
            .and_then(|id| plugin_agents.iter().find(|a| &a.id == id));
        if let Some(agent) = plugin_choice {
            self.ai.panel.selected_agent_id = Some(agent.id.clone());
            self.ai.panel.agent_name = agent.name.clone();
            self.ai.panel.follow_up_frequency = mochi_core::ai::FollowUpFrequency::Medium;
        } else {
            self.ai.panel.selected_agent_id = chosen.map(|a| a.id.clone());
            self.ai.panel.agent_name = chosen
                .map(|a| a.name.clone())
                .unwrap_or_else(|| mochi_i18n::text("app.ai.general_assistant").into());
            self.ai.panel.follow_up_frequency = chosen
                .map(|a| a.follow_up_frequency)
                .unwrap_or(mochi_core::ai::FollowUpFrequency::Medium);
        }
        self.ai.panel.agents = agents.into_iter().map(|a| (a.id, a.name)).collect();
        self.ai.panel.agents.extend(
            plugin_agents
                .into_iter()
                .map(|a| (a.id, format!("{}（插件）", a.name))),
        );
    }
    pub(super) fn ai_pick_agent(&mut self, rect: Rect) {
        if self.ai.panel.is_streaming() {
            return;
        }
        self.reload_ai_agents();
        let mut items = self
            .ai
            .panel
            .agents
            .iter()
            .map(|(id, name)| {
                let item = MenuItem::new(name, MenuAction::SelectAgent(id.clone()));
                if self.ai.panel.selected_agent_id.as_ref() == Some(id) {
                    item.icon(Icon::CHECK)
                } else {
                    item
                }
            })
            .collect::<Vec<_>>();
        if items.is_empty() {
            items.push(MenuItem::new(
                mochi_i18n::text("app.ai.configure_agent"),
                MenuAction::OpenAgentDefinitions,
            ));
        }
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.ai.follow_up_frequency"),
                MenuAction::OpenAgentDefinitions,
            )
            .hint()
            .separated(),
        );
        let current_freq = self.ai.panel.follow_up_frequency;
        let frequencies = [
            (
                mochi_core::ai::FollowUpFrequency::Never,
                "app.ai.frequency.never",
            ),
            (
                mochi_core::ai::FollowUpFrequency::Low,
                "app.ai.frequency.low",
            ),
            (
                mochi_core::ai::FollowUpFrequency::Medium,
                "app.ai.frequency.medium",
            ),
            (
                mochi_core::ai::FollowUpFrequency::High,
                "app.ai.frequency.high",
            ),
            (
                mochi_core::ai::FollowUpFrequency::Aggressive,
                "app.ai.frequency.aggressive",
            ),
        ];
        for (freq, label_key) in frequencies {
            let mut item = MenuItem::new(
                mochi_i18n::text(label_key),
                MenuAction::SetAgentFollowUpFrequency(freq),
            );

            if current_freq == freq {
                item = item.icon(Icon::CHECK);
            }
            items.push(item);
        }
        self.open_assistant_picker(items, rect);
    }
    pub(super) fn ai_select_agent(&mut self, id: &str) {
        if self.ai.panel.is_streaming() {
            return;
        }
        self.settings.set("ai.selectedAgentId", id);
        let _ = self.settings.flush();
        self.ai.panel.selected_agent_id = Some(id.to_string());
        self.reload_ai_agents();
        if self.ai.panel.follow_up_frequency == mochi_core::ai::FollowUpFrequency::Never {
            self.cancel_follow_up_jobs();
        }
        self.ai.panel.loaded_skills.clear();
    }
    pub(super) fn ai_set_apply_mode(&mut self, automatic: bool) {
        if self.ai.panel.is_streaming() {
            return;
        }
        if let Some(index) = app_settings::descriptors()
            .iter()
            .position(|d| d.key == "ai.editApplyMode")
        {
            self.run_menu_action(MenuAction::SetEnum(
                index,
                if automatic { "auto" } else { "approve" }.into(),
            ));
        }
    }
    pub(super) fn ai_set_question_answer_mode(&mut self, question_answer: bool) {
        if self.ai.panel.is_streaming() {
            return;
        }
        if let Some(index) = app_settings::descriptors()
            .iter()
            .position(|descriptor| descriptor.key == "ai.mode")
        {
            self.run_menu_action(MenuAction::SetEnum(
                index,
                if question_answer { "qa" } else { "agent" }.into(),
            ));
        }
    }
    /// 切换回复中的互动内容或图片。两项独立保存；关闭互动内容会停止正在运行的演示。
    pub(super) fn ai_toggle_rich_rendering(&mut self, key: &str) {
        let Some(descriptor) = app_settings::descriptor(key) else {
            return;
        };
        let enabled = !crate::ui::settings_values::boolean(key, true);
        self.app_settings
            .write(descriptor, &app_settings::SettingValue::Bool(enabled));
        let _ = self.app_settings.flush();
        self.apply_setting_side_effects(key);
        if key == mochi_core::ai::rich_response::HTML_SETTING && !enabled {
            self.ai.panel.embeds.clear();
            if let Some(inactive) = self.ai_surfaces.inactive.as_deref() {
                inactive.panel.embeds.clear();
            }
        }
        self.invalidate_main();
    }

    pub(super) fn ai_set_voice_enabled(&mut self, enabled: bool) {
        if self.ai.panel.voice_recording || self.ai.panel.voice_busy {
            return;
        }
        if let Some(descriptor) = app_settings::descriptor("ai.voice.enabled") {
            self.app_settings
                .write(descriptor, &app_settings::SettingValue::Bool(enabled));
            let _ = self.app_settings.flush();
            self.apply_setting_side_effects("ai.voice.enabled");
            self.ai.panel.voice_enabled = enabled;
        }
    }
    pub(super) fn ai_pick_mount(&mut self, rect: Rect) {
        let Some(sid) = self
            .ai
            .panel
            .active
            .as_ref()
            .filter(|c| !c.messages.is_empty())
            .map(|c| c.id.clone())
        else {
            return;
        };
        let mounted_rels: std::collections::HashSet<String> = self
            .shell
            .workspace()
            .map(|ws| {
                let svc = AiDocumentMountService::new(&ws.root);
                svc.load()
                    .mounts
                    .into_iter()
                    .filter(|m| {
                        m.session_id() == sid
                            && m.scope() == mochi_core::ai::document_mounts::MountScope::Session
                            && m.object_url().is_none()
                    })
                    .map(|m| m.document_relative_path().to_lowercase())
                    .collect()
            })
            .unwrap_or_default();
        let ws_root = self
            .shell
            .workspace()
            .map(|ws| ws.root.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut seen_paths = std::collections::HashSet::new();
        let mut items = Vec::new();
        for t in self.shell.tabs() {
            let Some(path) = t.path() else {
                continue;
            };
            let key = mochi_core::paths::forward_slash_path(path).to_lowercase();
            if !seen_paths.insert(key) {
                continue;
            }
            let rel = mochi_core::ai::document_mounts::document_relative_path(
                &ws_root,
                &path.to_string_lossy(),
            )
            .to_lowercase();
            let checked = !rel.is_empty() && mounted_rels.contains(&rel);
            items.push(
                MenuItem::new(
                    t.display_title(),
                    MenuAction::MountAiSession(path.to_path_buf()),
                )
                .checked(checked),
            );
        }
        let has_tabs = !items.is_empty();
        let mut pick_item = MenuItem::new(
            mochi_i18n::text("app.ai.select_another_document"),
            MenuAction::PickAiMountDocument,
        );
        if has_tabs {
            pick_item = pick_item.separated();
        }
        items.push(pick_item);
        self.overlays.menu = Some(Menu::open_anchored(items, rect, self.renderer.viewport()));
    }
    pub(super) fn ai_toggle_mount_session(&mut self, path: &Path) {
        self.ai_activate_surface(self.ai_surfaces.focused);
        if let (Some(ws), Some(sid)) = (
            self.shell.workspace(),
            self.ai.panel.active.as_ref().map(|c| c.id.clone()),
        ) {
            let svc = AiDocumentMountService::new(&ws.root);
            let rel = mochi_core::ai::document_mounts::document_relative_path(
                &ws.root.to_string_lossy(),
                &path.to_string_lossy(),
            )
            .to_lowercase();
            if let Some(existing) = svc.load().mounts.into_iter().find(|m| {
                m.session_id() == sid
                    && m.scope() == mochi_core::ai::document_mounts::MountScope::Session
                    && m.object_url().is_none()
                    && m.document_relative_path().to_lowercase() == rel
            }) {
                if let Err(e) = svc.remove_mount(existing.id()) {
                    self.ai.panel.error = e.to_string();
                    self.show_global_error_in(
                        crate::ui::notifications::Category::Assistant,
                        e.to_string(),
                    );
                } else {
                    self.refresh_right_panel();
                    let msg = "已取消挂载当前会话";
                    self.state.status_text = msg.into();
                    self.show_global_feedback_in(
                        crate::ui::notifications::Category::Assistant,
                        status::NoticeKind::Silent,
                        msg,
                    );
                }
                return;
            }
        }
        self.ai_mount_session(path);
    }
    pub(super) fn ai_mount_session(&mut self, path: &Path) {
        self.ai_activate_surface(self.ai_surfaces.focused);
        let result = (|| -> anyhow::Result<()> {
            let ws_root = self
                .shell
                .workspace()
                .ok_or_else(|| anyhow::anyhow!(mochi_i18n::text("app.workspace.not_open")))?
                .root
                .clone();
            let root = ws_root.canonicalize()?;
            let target = path.canonicalize()?;
            anyhow::ensure!(
                mochi_core::paths::path_is_within(&root, &target) && target.is_file(),
                mochi_i18n::text("app.ai.mount_document_workspace_only")
            );
            let session = self
                .ai
                .panel
                .active
                .as_ref()
                .filter(|c| !c.messages.is_empty())
                .ok_or_else(|| anyhow::anyhow!(mochi_i18n::text("app.ai.mount_session_empty")))?;
            let snippet = session
                .messages
                .iter()
                .rev()
                .find(|m| !m.is_hidden() && !m.content().is_empty())
                .map(|m| mochi_core::text_util::truncate_chars(m.content(), 160).to_owned())
                .unwrap_or_default();
            let rel = target
                .strip_prefix(&root)
                .map(mochi_core::paths::forward_slash_path)
                .unwrap_or_else(|_| {
                    mochi_core::ai::document_mounts::document_relative_path(
                        &root.to_string_lossy(),
                        &target.to_string_lossy(),
                    )
                });
            let clean_path = mochi_core::paths::forward_slash_path(
                &ws_root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)),
            );
            AiDocumentMountService::new(&ws_root).add_mounts(vec![
                mochi_core::ai::document_mounts::CreateMountInput {
                    session_id: session.id.clone(),
                    scope: mochi_core::ai::document_mounts::MountScope::Session,
                    message_id: None,
                    user_message_id: None,
                    document_path: clean_path,
                    session_title: session.title.clone(),
                    snippet,
                    created_at: None,
                },
            ])?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.refresh_right_panel();
                let msg = mochi_i18n::text("app.ai.session_mounted_document_unchanged");
                self.state.status_text = msg.into();
                self.show_global_feedback_in(
                    crate::ui::notifications::Category::Assistant,
                    status::NoticeKind::Silent,
                    msg,
                );
            }
            Err(error) => {
                self.ai.panel.error = error.to_string();
                self.show_global_error_in(
                    crate::ui::notifications::Category::Assistant,
                    error.to_string(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn agent_switching_approval_confirmation_and_mounting_preserve_boundaries() {
        let parent_dir = tempfile::tempdir().unwrap();
        let parent = parent_dir.path().to_path_buf();
        let root = parent.join("workspace");
        std::fs::create_dir_all(&root).unwrap();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                parent.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.setup_ai(HWND::default(), &root);
            // 专用的内置 Agent 已停用；仍可选择用户创建的 Agent。
            std::fs::write(
                root.join("Agent配置/Agents/学习助手.md"),
                "---\nname: 学习助手\n---\n测试自定义 Agent",
            )
            .unwrap();
            app.reload_ai_agents();
            app.ai_select_agent("学习助手");
            assert_eq!(app.ai.panel.selected_agent_id.as_deref(), Some("学习助手"));
            assert_eq!(
                app.settings.get("ai.selectedAgentId").as_deref(),
                Some("学习助手")
            );
            app.ai.panel.streaming = Some(assistant::Streaming::default());
            app.ai_select_agent("日程助手");
            assert_eq!(app.ai.panel.selected_agent_id.as_deref(), Some("学习助手"));
            app.ai_set_apply_mode(true);
            assert!(app.overlays.dialog.is_none());
            app.ai.panel.streaming = None;
            let setting = app_settings::descriptor("ai.editApplyMode").unwrap();
            app.ai_set_apply_mode(true);
            assert!(app.overlays.dialog.is_some());
            assert_ne!(app.app_settings.read(setting).to_storage(), "auto");
            app.run_dialog_action(DialogAction::Dismiss);
            app.ai_set_apply_mode(true);
            app.run_dialog_action(DialogAction::EnableAutomaticAiEdits);
            assert_eq!(app.app_settings.read(setting).to_storage(), "auto");
            app.ai_set_apply_mode(false);
            assert_eq!(app.app_settings.read(setting).to_storage(), "approve");
            let mode = app_settings::descriptor("ai.mode").unwrap();
            app.ai.panel.streaming = Some(assistant::Streaming::default());
            app.ai_set_question_answer_mode(true);
            assert_ne!(app.app_settings.read(mode).to_storage(), "qa");
            app.ai.panel.streaming = None;
            app.ai_set_question_answer_mode(true);
            assert_eq!(app.app_settings.read(mode).to_storage(), "qa");
            app.ai_set_question_answer_mode(false);
            assert_eq!(app.app_settings.read(mode).to_storage(), "agent");
            let path = root.join("原文.md");
            std::fs::write(&path, "# 原始正文\r\n").unwrap();
            app.ai_new_session();
            app.ai
                .panel
                .active
                .as_mut()
                .unwrap()
                .messages
                .push(AiStoredMessage::new("user", "测试会话"));
            app.ai_persist_active();
            app.ai_mount_session(&path);
            assert_eq!(
                AiDocumentMountService::new(&root)
                    .mounts_for_document(&path.to_string_lossy())
                    .len(),
                1
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "# 原始正文\r\n");
            let outside = parent.join("外部.md");
            std::fs::write(&outside, "不能挂载").unwrap();
            app.ai_mount_session(&outside);
            assert!(app.ai.panel.error.contains("工作区内"));
            assert!(AiDocumentMountService::new(&root)
                .mounts_for_document(&outside.to_string_lossy())
                .is_empty());
        }
    }
}

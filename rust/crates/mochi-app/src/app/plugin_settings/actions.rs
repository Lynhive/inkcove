use super::*;

impl App {
    pub(in crate::app) fn on_plugin_settings_click(&mut self, x: f32, y: f32) {
        if self.prefs.content_layout.scrollbar_hotzone().contains(x, y) {
            let lay = &self.prefs.content_layout;
            if lay.scrollbar_thumb.contains(x, y) {
                self.drag = Some(Drag {
                    target: DragTarget::SettingsContent,
                    grab_offset: y - lay.scrollbar_thumb.top,
                });
            } else {
                let grab = lay.scrollbar_thumb.height() * 0.5;
                self.prefs.scroll = settings::scrollbar_scroll_from_pointer(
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
        let Some((rect, action)) = self
            .plugins
            .manage
            .settings
            .buttons
            .iter()
            .find(|(rect, _)| rect.contains(x, y))
            .cloned()
        else {
            return;
        };
        match action {
            Action::Import => self.run_plugin_settings_action("", "import"),
            Action::More => {
                let items = [
                    ("app.plugins.open_plugin_folder", "folder"),
                    ("app.plugins.authoring_guide", "guide"),
                    ("app.plugins.package_project", "package"),
                ]
                .into_iter()
                .map(|(key, action)| {
                    MenuItem::new(
                        mochi_i18n::text(key),
                        MenuAction::PluginManage(String::new(), format!("settings:{action}")),
                    )
                })
                .collect();
                self.overlays.menu =
                    Some(Menu::open_anchored(items, rect, self.renderer.viewport()));
            }
            Action::Manage(id) => self.open_plugin_manage_menu(&id, rect),
            Action::Open(id) => self.run_plugin_settings_action(&id, "open"),
            Action::Toggle(id) => self.run_plugin_settings_action(&id, "toggle"),
            Action::Trust(id) => self.run_plugin_settings_action(&id, "trust"),
            Action::OfficialInstall(pack) => self.install_official_pack_action(pack),
            Action::OfficialUninstall(pack) => self.uninstall_official_pack_action(pack),
            Action::OfficialOpen(pack) => self.open_official_pack_action(pack),
        }
    }

    pub(in crate::app) fn run_plugin_settings_action(&mut self, id: &str, action: &str) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            self.show_global_notice_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("common.plugin.workspace_manage"),
            );
            return;
        };
        let service = mochi_core::plugins::PluginService::new(&root);
        let result: anyhow::Result<()> = (|| {
            match action {
                "import" => {
                    if let Some(path) = platform::pick_file(HWND(self.hwnd_raw as *mut _)) {
                        self.state.status_text = self
                            .install_plugin_file(&root, &path)
                            .map_err(anyhow::Error::msg)?;
                        self.reload_plugins();
                    }
                }
                "folder" => {
                    std::fs::create_dir_all(service.root())?;
                    platform::open_external(&service.root().to_string_lossy());
                }
                "guide" => {
                    let path = root.join(".mochi").join("plugin-development-guide.md");
                    std::fs::write(
                        &path,
                        mochi_core::ai::agent_config::skill_catalog::PLUGIN_GUIDE,
                    )?;
                    self.close_settings();
                    self.open_file_from_ui(&path);
                }
                "package" => {
                    let Some(source) = platform::pick_folder(HWND(self.hwnd_raw as *mut _)) else {
                        return Ok(());
                    };
                    let name = format!(
                        "{}.zip",
                        source
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or("inkcove-plugin")
                    );
                    if let Some(target) = platform::save_file(HWND(self.hwnd_raw as *mut _), &name)
                    {
                        anyhow::ensure!(!target.starts_with(&source), "打包目标不能位于插件目录内");
                        service.package_dir(&source, &target)?;
                        self.state.status_text = mochi_i18n::message(
                            "common.plugin.packaged",
                            &[("path", target.display().to_string())],
                        );
                    }
                }
                "open" | "toggle" | "trust" | "uninstall" | "uninstall-confirmed" => {
                    let plugin = service
                        .list()?
                        .into_iter()
                        .find(|plugin| plugin.manifest.id == id)
                        .ok_or_else(|| {
                            anyhow::anyhow!(mochi_i18n::text("app.plugins.page_unavailable"))
                        })?;
                    match action {
                        "open" => {
                            if !plugin.enabled {
                                return Ok(());
                            }
                            if plugin.manifest.is_code() {
                                if self.open_first_plugin_view(id) {
                                    self.close_settings();
                                } else {
                                    anyhow::bail!(mochi_i18n::text("app.plugins.page_unavailable"));
                                }
                            } else {
                                self.close_settings();
                                self.plugins.set_workspace(id.to_owned());
                                self.state.view = WorkspaceView::Plugin;
                                self.invalidate_main();
                            }
                        }
                        "toggle" => {
                            if self.is_plugin_untrusted(&plugin) {
                                return Ok(());
                            }
                            service.set_enabled(id, !plugin.enabled)?;
                            self.reload_plugins();
                        }
                        "trust" => self.trust_plugin(id),
                        "uninstall" => {
                            self.overlays.dialog = Some(Dialog {
                                title: mochi_i18n::message(
                                    "app.plugins.uninstall_title",
                                    &[("name", plugin.manifest.name.clone())],
                                ),
                                description: String::new(),
                                field: None,
                                fields: Vec::new(),
                                active_field: 0,
                                error: String::new(),
                                note: None,
                                buttons: vec![
                                    DialogButton {
                                        label: mochi_i18n::text("common.action.cancel").into(),
                                        kind: ButtonKind::Ghost,
                                        action: DialogAction::Dismiss,
                                    },
                                    DialogButton {
                                        label: mochi_i18n::text("app.plugins.remove").into(),
                                        kind: ButtonKind::Danger,
                                        action: DialogAction::UninstallPlugin {
                                            workspace: root.clone(),
                                            id: id.to_owned(),
                                        },
                                    },
                                ],
                                dismiss: DialogAction::Dismiss,
                                hover: None,
                            });
                            self.focus = Focus::Dialog;
                        }
                        _ => {
                            service.uninstall(id)?;
                            self.revoke_plugin_trust(id);
                            self.reload_plugins();
                            if self.plugins.preview_id() == Some(id) {
                                self.plugins.set_preview(None);
                            }
                        }
                    }
                }
                _ => {}
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                format!("{error:#}"),
            );
        }
    }
}

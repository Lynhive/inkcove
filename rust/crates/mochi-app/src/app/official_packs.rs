//! 应用侧官方插件的按需挂载与热卸载；AI 与日程属于主线能力。

use mochi_core::official_packs::{self, InstalledPacks, OfficialPackId};

use super::*;

impl App {
    /// 读取已安装的官方功能包，设置版本未变时复用缓存。
    pub(super) fn installed_packs(&self) -> InstalledPacks {
        #[cfg(test)]
        official_packs::set_test_assume_all_when_unset(true);
        let rev = self.settings.revision();
        if let Some((cached_rev, packs)) = self.plugins.pack_cache.get() {
            if cached_rev == rev {
                return packs;
            }
        }
        let packs = official_packs::read_installed_packs_for_runtime(&self.settings);
        self.plugins.pack_cache.set(Some((rev, packs)));
        packs
    }

    pub(super) fn has_pack(&self, pack: OfficialPackId) -> bool {
        self.installed_packs().supports(pack)
    }

    pub(super) fn has_mochi_ai(&self) -> bool {
        self.has_pack(OfficialPackId::MochiAi)
    }

    pub(super) fn has_peers(&self) -> bool {
        self.has_pack(OfficialPackId::Peers)
    }

    pub(super) fn has_agenda(&self) -> bool {
        self.has_pack(OfficialPackId::Agenda)
    }

    pub(super) fn has_pomodoro(&self) -> bool {
        self.has_pack(OfficialPackId::Pomodoro)
    }

    pub(super) fn has_desktop_cards(&self) -> bool {
        self.has_pack(OfficialPackId::DesktopCards)
    }

    pub(super) fn has_automations(&self) -> bool {
        self.has_pack(OfficialPackId::Automations)
    }

    pub(super) fn has_llm_providers(&self) -> bool {
        self.installed_packs().needs_llm_providers()
    }

    /// 当用户触发某个未安装官方扩展的入口或链接时，给出温和引导通知。
    pub(super) fn notify_pack_required(&mut self, pack: OfficialPackId) {
        if !pack.is_available() {
            return;
        }
        let name = mochi_i18n::text(pack.title_key()).to_owned();
        let msg = mochi_i18n::message(
            "settings.official_packs.require_pack_notice",
            &[("name", name)],
        );
        self.show_global_notice_in(crate::ui::notifications::Category::System, msg);
        self.invalidate_main();
    }

    /// 热安装并立即挂载一个官方功能模块，无需重启应用。
    pub(super) fn install_official_pack_action(&mut self, pack: OfficialPackId) {
        if !pack.is_available() {
            return;
        }
        // Release Win32 module handles before replacing installed package files.
        self.plugins.surfaces = Default::default();
        if let Err(err) = official_packs::install_official_pack(&self.settings, pack) {
            self.reload_native_surface_dlls();
            self.show_global_error_in(crate::ui::notifications::Category::System, err.to_string());
            return;
        }
        self.plugins.pack_cache.set(None);
        crate::ui::settings_values::set_installed_packs(self.installed_packs());
        self.reload_native_surface_dlls();

        match pack {
            OfficialPackId::MochiAi | OfficialPackId::Agenda => return,
            OfficialPackId::Peers => {
                // 伙伴在用户切入页面或下一次后台轮询时按需打开存储，此处无需提前占内存。
            }
            OfficialPackId::Pomodoro => self.pomodoro_pack_changed(true),
            OfficialPackId::DesktopCards => {
                self.ensure_plugin_host();
                self.desktop_workspace_changed();
            }
            OfficialPackId::Automations => {
                self.ensure_plugin_host();
                self.workflows_sync();
                if self.has_desktop_cards() {
                    self.desktop_workspace_changed();
                }
            }
        }

        let name = mochi_i18n::text(pack.title_key()).to_owned();
        self.show_global_notice_in(
            crate::ui::notifications::Category::System,
            mochi_i18n::message("settings.official_packs.installed_toast", &[("name", name)]),
        );
        self.invalidate_main();
    }

    /// 热卸载一个官方功能模块：立即释放内存状态、关停后台线程/桌面窗口，但保留工作区 `.mochi/` 数据。
    pub(super) fn uninstall_official_pack_action(&mut self, pack: OfficialPackId) {
        if !pack.is_available() {
            return;
        }
        self.plugins.surfaces = Default::default();
        let uninstall_error = official_packs::uninstall_official_pack(&self.settings, pack).err();
        if let Some(error) = &uninstall_error {
            if official_packs::parse_installed_packs(
                self.settings
                    .get(official_packs::INSTALLED_PACKS_KEY)
                    .as_deref(),
            )
            .is_installed(pack)
            {
                self.reload_native_surface_dlls();
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    error.to_string(),
                );
                return;
            }
        }
        self.plugins.pack_cache.set(None);
        crate::ui::settings_values::set_installed_packs(self.installed_packs());
        self.reload_native_surface_dlls();

        match pack {
            OfficialPackId::MochiAi | OfficialPackId::Agenda => return,
            OfficialPackId::Peers => {
                if let Some(cancel) = self.peers.active_cancel.take() {
                    cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                self.peers = peers::State::default();
                if self.state.view == WorkspaceView::Peers {
                    self.state.view = WorkspaceView::Editor;
                }
                if matches!(self.focus, Focus::PeerInput | Focus::PeerSearch) {
                    self.focus = Focus::Main;
                }
            }
            OfficialPackId::Pomodoro => self.pomodoro_pack_changed(false),
            OfficialPackId::DesktopCards => {
                self.desktop_shutdown_for_uninstall();
                if self.state.right_panel == RightPanel::Cards {
                    self.state.right_panel = RightPanel::Outline;
                }
                if self.state.view == WorkspaceView::DesktopCards {
                    self.state.view = WorkspaceView::Editor;
                }
                self.ensure_plugin_host();
            }
            OfficialPackId::Automations => {
                self.workflows_persist_draft();
                self.workflows = workflows::State::default();
                self.automation = base_automation::State::default();
                if self.state.view == WorkspaceView::Automations {
                    self.state.view = WorkspaceView::Editor;
                }
                self.ensure_plugin_host();
                if self.has_desktop_cards() {
                    self.desktop_workspace_changed();
                }
            }
        }

        self.sync_input_scopes();
        if let Some(error) = uninstall_error {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                error.to_string(),
            );
            self.invalidate_main();
            return;
        }
        let name = mochi_i18n::text(pack.title_key()).to_owned();
        self.show_global_notice_in(
            crate::ui::notifications::Category::System,
            mochi_i18n::message(
                "settings.official_packs.uninstalled_toast",
                &[("name", name)],
            ),
        );
        self.invalidate_main();
    }

    /// 从设置页一键跳转到已安装的官方功能模块。
    pub(super) fn open_official_pack_action(&mut self, pack: OfficialPackId) {
        if !self.has_pack(pack) {
            return;
        }
        self.close_settings();
        match pack {
            OfficialPackId::MochiAi => {
                self.state.view = WorkspaceView::MochiAi;
            }
            OfficialPackId::Peers => {
                self.state.view = WorkspaceView::Peers;
                self.acknowledge_active_peer_chat();
            }
            OfficialPackId::Agenda => {
                self.state.view = WorkspaceView::Schedule;
            }
            OfficialPackId::Pomodoro => self.set_right_panel(RightPanel::Pomodoro),
            OfficialPackId::DesktopCards => {
                self.open_desktop_manager();
            }
            OfficialPackId::Automations => {
                self.workflows_open();
            }
        }
        self.invalidate_main();
    }
}

#[cfg(test)]
mod tests;

//! 脚本保护的设置引导与信任对象管理。
use super::*;
use mochi_core::script_security::{self, TargetKind};

impl App {
    pub(super) fn open_document_script_security_settings(&mut self) {
        self.close_dialog();
        self.open_settings("customization");
        self.overlays.settings_overlay = Some(("customization".into(), "script-security".into()));
        // 搜索会跨分区定位这四个控件，避免受上次设置滚动位置影响。
        self.prefs
            .search
            .set_text(mochi_i18n::text("app.script_security.setting_query"));
        self.prefs.scroll = 0.0;
        self.focus = Focus::Main;
        self.invalidate_main();
    }

    pub(super) fn set_document_script_trust(&mut self, path: &Path, trusted: bool) {
        match script_security::set_trusted(&self.settings, path, trusted) {
            Ok(()) => {
                self.apply_setting_side_effects(script_security::TRUSTED_TARGETS_KEY);
                self.set_local_status(if trusted {
                    mochi_i18n::text("app.script_security.target_trusted")
                } else {
                    mochi_i18n::text("app.script_security.target_untrusted")
                });
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.script_security.update_failed",
                    &[("error", format!("{error:#}"))],
                ),
            ),
        }
    }

    pub(super) fn show_document_script_trusted_targets(&mut self, anchor: Rect) {
        let targets = script_security::trusted_targets(&self.settings);
        if targets.is_empty() {
            self.show_global_notice(mochi_i18n::text("app.script_security.no_trusted_targets"));
            return;
        }
        let items = targets
            .into_iter()
            .map(|target| {
                let kind = match target.kind {
                    TargetKind::File => mochi_i18n::text("app.script_security.file"),
                    TargetKind::Folder => mochi_i18n::text("app.script_security.folder"),
                };
                MenuItem::new(
                    mochi_i18n::message(
                        "app.script_security.revoke_target",
                        &[
                            ("kind", kind.to_owned()),
                            ("path", target.path.display().to_string()),
                        ],
                    ),
                    MenuAction::SetScriptTrust(target.path, false),
                )
                .icon(Icon::X)
            })
            .collect();
        self.overlays.menu = Some(Menu::open_at(
            items,
            anchor.left,
            anchor.bottom + 4.0,
            self.renderer.viewport(),
        ));
    }

    /// 这是阻拦提示；只有用户自己在设置中改变等级才改变执行权。
    pub(super) fn block_document_script(&mut self, reason: String) {
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text("app.script_security.blocked_title").into(),
            description: mochi_i18n::message(
                "app.script_security.blocked_description",
                &[("reason", reason)],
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
                    label: mochi_i18n::text("app.script_security.open_settings").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::ScriptSecuritySettings,
                },
            ],
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_script_explains_protection_and_opens_security_controls() {
        let settings_fixture = crate::test_support::SettingsFixture::new();
        let settings = settings_fixture.service();
        let mut app = App::with_settings(settings.clone()).unwrap();
        app.block_document_script("文档脚本已完全禁用".into());
        let dialog = app.overlays.dialog.as_ref().unwrap();
        assert!(dialog.description.contains("官方渠道"));
        assert!(dialog
            .buttons
            .iter()
            .any(|button| button.action == DialogAction::ScriptSecuritySettings));
        app.run_dialog_action(DialogAction::ScriptSecuritySettings);
        assert!(app.overlays.dialog.is_none());
        assert_eq!(
            app.overlays
                .settings_overlay
                .as_ref()
                .map(|(tab, _)| tab.as_str()),
            Some("customization")
        );
        assert_eq!(app.prefs.search.text(), "脚本安全");
        assert_eq!(
            mochi_core::script_security::level(&settings),
            mochi_core::script_security::Level::Disabled
        );
        assert!(
            !settings.file_path().exists(),
            "引导设置不写文件，也不自动启用脚本"
        );
    }
}

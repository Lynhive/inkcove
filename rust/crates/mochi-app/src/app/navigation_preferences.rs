//! 保存导航栏设置时，不影响当前打开的文档。
use super::*;
use crate::ui::navigation_preferences::{Action, Preferences, HIDDEN_KEY, ORDER_KEY};

impl App {
    pub(super) fn edit_navigation_preferences(&mut self, action: Action) {
        if let Err(error) = self.settings.reload() {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.navigation.preferences_read_failed",
                    &[("error", error.to_string())],
                ),
            );
            return;
        }
        crate::ui::settings_values::load(&self.app_settings);
        let mut preferences = Preferences::read();
        if !preferences.apply(action) {
            return;
        }
        let changes = match action {
            Action::Toggle(_) => vec![(HIDDEN_KEY, preferences.hidden_value())],
            Action::Up(_) | Action::Down(_) => vec![(ORDER_KEY, preferences.order_value())],
            Action::Reset => vec![
                (ORDER_KEY, preferences.order_value()),
                (HIDDEN_KEY, preferences.hidden_value()),
            ],
        };
        for (key, value) in changes {
            if let Some(descriptor) = app_settings::descriptor(key) {
                self.app_settings
                    .write(descriptor, &SettingValue::Text(value));
            }
        }
        if let Err(error) = self.app_settings.flush() {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "app.navigation.preferences_save_failed",
                    &[("error", error.to_string())],
                ),
            );
            return;
        }
        self.apply_setting_side_effects(ORDER_KEY);
        self.focus = Focus::Main;
    }
}

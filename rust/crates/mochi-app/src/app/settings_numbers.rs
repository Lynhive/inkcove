//! 数值设置保留小数，并支持方向键精调；计数项沿用描述表的整数步长。
use super::*;

pub(super) fn step(d: &app_settings::SettingDescriptor) -> f64 {
    if d.unit.as_deref() == Some("px") {
        d.step.unwrap_or(1.0).min(0.1)
    } else {
        d.step.unwrap_or(1.0)
    }
}

fn adjusted(
    d: &app_settings::SettingDescriptor,
    current: &str,
    direction: f64,
    fine: bool,
) -> Option<String> {
    let value = current
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())?;
    let step = step(d) / if fine && step(d) < 1.0 { 10.0 } else { 1.0 };
    let next = value + direction * step;
    // Round arithmetic noise, while preserving finer values the user entered manually.
    let next = (next * 1e9).round() / 1e9;
    app_settings::coerce(d, &serde_json::json!(next))
        .ok()
        .map(|v| v.value.to_storage())
}

impl App {
    pub(super) fn adjust_numeric_setting(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if ctrl || !matches!(key, 0x26 | 0x28) {
            return false;
        }
        let Some(edit) = self.prefs.editing.as_mut() else {
            return false;
        };
        let Some(d) = app_settings::descriptors()
            .get(edit.index)
            .filter(|d| d.value_type == SettingValueType::Number)
        else {
            return false;
        };
        if let Some(next) = adjusted(
            d,
            edit.field.text(),
            if key == 0x26 { 1.0 } else { -1.0 },
            shift,
        ) {
            edit.field.set_text(&next);
            edit.field.select_all();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_settings_fractional_width_steps_preserve_precision_and_bounds() {
        let d = app_settings::descriptor("sidebar.width").unwrap();
        assert_eq!(adjusted(d, "260.25", 1.0, false).as_deref(), Some("260.35"));
        assert_eq!(adjusted(d, "260.25", -1.0, true).as_deref(), Some("260.24"));
        assert_eq!(adjusted(d, "599.99", 1.0, false).as_deref(), Some("600"));
        assert_eq!(adjusted(d, "NaN", 1.0, false), None);
    }
    #[test]
    fn numeric_settings_decimal_input_survives_save_and_reload() {
        let fixture = crate::test_support::SettingsFixture::new();
        let service = fixture.service();
        let mut app = App::with_settings(service.clone()).unwrap();
        let index = app_settings::descriptors()
            .iter()
            .position(|d| d.key == "sidebar.width")
            .unwrap();
        let mut field = TextField::new("");
        field.set_text("283.75");
        app.prefs.editing = Some(EditingField { index, field });
        app.focus = Focus::SettingsField;
        app.commit_settings_field();
        assert_eq!(app.state.sidebar_width, 283.75);
        let reloaded = SettingsService::new(Some(service.file_path().to_path_buf()));
        assert_eq!(reloaded.get("app.sidebar.width").as_deref(), Some("283.75"));
    }
}

//! 设置页多字体选择器：实时读取 Windows DirectWrite 已安装系统字体，
//! 按用途分组推荐并支持中英文/等宽搜索与真实字形预览。

use std::collections::HashSet;

use crate::gfx::fonts::{self, FontRole, SystemFont};

use super::*;

impl App {
    pub(super) fn apply_font_family_setting(&mut self, index: usize, value: String) {
        if let Some(d) = app_settings::descriptors().get(index) {
            self.app_settings.write(d, &SettingValue::Text(value));
            if let Err(error) = self.app_settings.flush() {
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "common.settings.save_failed",
                        &[("error", error.to_string())],
                    ),
                );
            }
            let key = d.key.clone();
            self.apply_setting_side_effects(&key);
        }
    }

    pub(super) fn open_font_picker(&mut self, index: usize, anchor: Rect) {
        let Some(d) = app_settings::descriptors().get(index) else {
            return;
        };
        let Some(role) = FontRole::from_setting_key(&d.key) else {
            return;
        };
        let catalog = fonts::refresh_catalog();
        let raw_current = self.app_settings.read(d).to_storage();
        let ui_resolved = fonts::active_ui_font_family();
        let active_canonical = if raw_current.trim().is_empty() {
            String::new()
        } else {
            catalog
                .find(&raw_current)
                .map(|font| font.family.clone())
                .unwrap_or_default()
        };
        let default_family = catalog.resolve_family(&d.default_value.to_storage(), role, None);
        let default_display = catalog
            .find(&default_family)
            .map(|font| font.display_name().to_owned())
            .unwrap_or_else(|| default_family.clone());
        let is_doc_inherit =
            d.key == fonts::DOCUMENT_FONT_SETTING_KEY && raw_current.trim().is_empty();

        let mut items: Vec<MenuItem<MenuAction>> = Vec::new();
        if d.key == fonts::DOCUMENT_FONT_SETTING_KEY {
            let ui_display = catalog
                .find(&ui_resolved)
                .map(|font| font.display_name().to_owned())
                .unwrap_or_else(|| ui_resolved.clone());
            items.push(
                MenuItem::new(
                    mochi_i18n::text("settings.fonts.followInterface"),
                    MenuAction::SetFontFamily(index, String::new()),
                )
                .font_family(ui_resolved.clone())
                .shortcut(ui_display.clone())
                .search_terms(format!(
                    "跟随界面 默认 follow interface default {} {}",
                    ui_display, ui_resolved
                ))
                .checked(is_doc_inherit),
            );
        } else {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("settings.fonts.defaultOption"),
                    MenuAction::SetFontFamily(index, default_family.clone()),
                )
                .font_family(default_family.clone())
                .shortcut(default_display.clone())
                .search_terms(format!(
                    "默认 恢复 default reset {} {}",
                    default_display, default_family
                ))
                .checked(raw_current.trim().is_empty()),
            );
        }

        let mut shown = HashSet::new();
        let recommended = catalog.recommended_for(role);
        if !recommended.is_empty() {
            items.push(
                MenuItem::new(
                    mochi_i18n::text("settings.fonts.sectionRecommended"),
                    MenuAction::SetFontFamily(index, active_canonical.clone()),
                )
                .hint()
                .separated(),
            );
            for font in recommended {
                shown.insert(font.family.to_ascii_lowercase());
                items.push(build_font_menu_item(
                    index,
                    font,
                    role,
                    &default_family,
                    !is_doc_inherit && active_canonical.eq_ignore_ascii_case(&font.family),
                ));
            }
        }

        if role == FontRole::Code {
            let extra_mono = catalog.other_monospaced(&shown);
            if !extra_mono.is_empty() {
                items.push(
                    MenuItem::new(
                        mochi_i18n::text("settings.fonts.sectionMonospaced"),
                        MenuAction::SetFontFamily(index, active_canonical.clone()),
                    )
                    .hint()
                    .separated(),
                );
                for font in extra_mono {
                    shown.insert(font.family.to_ascii_lowercase());
                    items.push(build_font_menu_item(
                        index,
                        font,
                        role,
                        &default_family,
                        active_canonical.eq_ignore_ascii_case(&font.family),
                    ));
                }
            }
        }

        let prefer_cjk = !mochi_i18n::is_english() && role != FontRole::Code;
        let remaining = catalog.remaining_fonts(&shown, prefer_cjk);
        if !remaining.is_empty() {
            items.push(
                MenuItem::new(
                    mochi_i18n::message(
                        "settings.fonts.sectionAll",
                        &[("count", remaining.len().to_string())],
                    ),
                    MenuAction::SetFontFamily(index, active_canonical.clone()),
                )
                .hint()
                .separated(),
            );
            for font in remaining {
                items.push(build_font_menu_item(
                    index,
                    font,
                    role,
                    &default_family,
                    !is_doc_inherit && active_canonical.eq_ignore_ascii_case(&font.family),
                ));
            }
        }

        let viewport = self.renderer.viewport();
        let placeholder = mochi_i18n::text("settings.fonts.searchPlaceholder");
        self.overlays.menu = Some(
            Menu::open_searchable_anchored(items, anchor, viewport, placeholder)
                .with_min_width(anchor.width().max(340.0), viewport),
        );
    }
}

fn build_font_menu_item(
    setting_index: usize,
    font: &SystemFont,
    role: FontRole,
    default_family: &str,
    checked: bool,
) -> MenuItem<MenuAction> {
    let mut item = MenuItem::new(
        font.display_name(),
        MenuAction::SetFontFamily(setting_index, font.family.clone()),
    )
    .font_family(font.family.clone())
    .search_terms(font.search_terms())
    .checked(checked);
    if let Some(badge) = font_item_badge(font, role, default_family) {
        item = item.shortcut(badge);
    }
    item
}

fn font_item_badge(font: &SystemFont, role: FontRole, default_family: &str) -> Option<String> {
    let mono = mochi_i18n::text("settings.fonts.badgeMono");
    let cjk = mochi_i18n::text("settings.fonts.badgeCjk");
    let default_tag = mochi_i18n::text("settings.fonts.badgeDefault");

    if !mochi_i18n::is_english() && font.zh_name.is_some() {
        return Some(if font.monospaced {
            format!("{mono} · {}", font.family)
        } else {
            font.family.clone()
        });
    }
    if font.monospaced {
        return Some(if font.supports_cjk {
            format!("{mono} · {cjk}")
        } else {
            mono.to_owned()
        });
    }
    if font.supports_cjk && role != FontRole::Code {
        return Some(cjk.to_owned());
    }
    if font.family.eq_ignore_ascii_case(default_family) {
        return Some(default_tag.to_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawCmd;
    use crate::ui::text::Emphasis;

    #[test]
    fn clicking_font_setting_opens_searchable_verified_font_picker_with_previews() {
        let dir_dir = tempfile::tempdir().unwrap();
        let dir = dir_dir.path().to_path_buf();
        let mut app =
            App::with_settings(Arc::new(SettingsService::new(Some(dir.join("s.json"))))).unwrap();
        app.load_chrome_settings();
        let _snapshot = app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();

        let catalog = fonts::refresh_catalog();
        let doc_index = app_settings::descriptors()
            .iter()
            .position(|d| d.key == fonts::DOCUMENT_FONT_SETTING_KEY)
            .unwrap();
        app.open_font_picker(doc_index, Rect::from_size(400.0, 200.0, 228.0, 34.0));

        let menu = app
            .overlays
            .menu
            .as_ref()
            .expect("font picker menu should open");
        assert!(menu.search.is_some(), "font picker must support search");
        assert!(
            menu.rect.width() >= 340.0 && menu.rect.height() > 100.0,
            "font picker menu should have visible geometry inside the viewport"
        );

        let selectable: Vec<&MenuItem<MenuAction>> =
            menu.items.iter().filter(|item| !item.disabled).collect();
        assert!(
            selectable.len() >= 5,
            "picker should list multiple installed system fonts"
        );
        for item in &selectable {
            assert!(
                item.font_family.is_some(),
                "every selectable font item should carry a live preview family: {}",
                item.label
            );
            if let MenuAction::SetFontFamily(_, ref family) = item.action {
                if !family.is_empty() {
                    assert!(
                        catalog.is_installed(family),
                        "picker must never offer uninstalled font {family:?}"
                    );
                }
            } else {
                panic!("unexpected action in font picker");
            }
        }

        // 绘制菜单应输出带真实字体族的 FontText 预览指令，并经真实 D2D/DirectWrite 回放成功
        let mut list = DrawList::new();
        menu.paint(&mut list, theme::tokens().palette(false));
        assert!(
            list.cmds()
                .iter()
                .any(|cmd| matches!(cmd, DrawCmd::FontText { .. })),
            "font picker menu should emit FontText preview commands"
        );
        app.renderer.render_snapshot(0xFFFFFF, &list).unwrap();
    }

    #[test]
    fn selecting_installed_font_updates_setting_and_directwrite_metrics() {
        let dir_dir = tempfile::tempdir().unwrap();
        let dir = dir_dir.path().to_path_buf();
        let mut app =
            App::with_settings(Arc::new(SettingsService::new(Some(dir.join("s.json"))))).unwrap();
        app.load_chrome_settings();

        let catalog = fonts::catalog();
        let doc_index = app_settings::descriptors()
            .iter()
            .position(|d| d.key == fonts::DOCUMENT_FONT_SETTING_KEY)
            .unwrap();

        // 选取本机确定存在的不同字体（优先对比等宽与比例字体以验证字形宽度变化）
        let mono_font = catalog
            .recommended_for(FontRole::Code)
            .into_iter()
            .next()
            .unwrap()
            .family
            .clone();
        let prop_font = catalog
            .recommended_for(FontRole::Document)
            .into_iter()
            .find(|f| !f.monospaced)
            .unwrap()
            .family
            .clone();

        app.run_menu_action(MenuAction::SetFontFamily(doc_index, prop_font.clone()));
        assert_eq!(
            crate::ui::settings_values::text(fonts::DOCUMENT_FONT_SETTING_KEY, ""),
            prop_font
        );
        let prop_i = crate::ui::measurement::shape("iiii", TextStyle::Document, Emphasis::None)
            .unwrap()
            .width;
        let prop_w = crate::ui::measurement::shape("WWWW", TextStyle::Document, Emphasis::None)
            .unwrap()
            .width;
        assert!(
            prop_w > prop_i * 1.5,
            "proportional font {prop_font} should shape W much wider than i"
        );

        app.run_menu_action(MenuAction::SetFontFamily(doc_index, mono_font.clone()));
        assert_eq!(
            crate::ui::settings_values::text(fonts::DOCUMENT_FONT_SETTING_KEY, ""),
            mono_font
        );
        let mono_i = crate::ui::measurement::shape("iiii", TextStyle::Document, Emphasis::None)
            .unwrap()
            .width;
        let mono_w = crate::ui::measurement::shape("WWWW", TextStyle::Document, Emphasis::None)
            .unwrap()
            .width;
        assert!(
            (mono_w - mono_i).abs() < 1.0,
            "monospaced font {mono_font} should shape iiii ({mono_i}) and WWWW ({mono_w}) identically"
        );

        // 选择“跟随界面字体”写入空串并继承界面字体
        app.run_menu_action(MenuAction::SetFontFamily(doc_index, String::new()));
        assert_eq!(
            crate::ui::settings_values::text(fonts::DOCUMENT_FONT_SETTING_KEY, "fallback"),
            ""
        );
        assert_eq!(
            fonts::active_document_font_family(),
            fonts::active_ui_font_family()
        );
    }

    #[test]
    fn searching_font_picker_hides_section_headers_and_filters_by_alias() {
        let dir_dir = tempfile::tempdir().unwrap();
        let dir = dir_dir.path().to_path_buf();
        let mut app =
            App::with_settings(Arc::new(SettingsService::new(Some(dir.join("s.json"))))).unwrap();
        app.load_chrome_settings();

        let code_index = app_settings::descriptors()
            .iter()
            .position(|d| d.key == fonts::CODE_FONT_SETTING_KEY)
            .unwrap();
        app.open_font_picker(code_index, Rect::from_size(400.0, 200.0, 228.0, 34.0));

        let menu = app.overlays.menu.as_mut().unwrap();
        menu.search_mut().unwrap().set_text("等宽");
        menu.search_changed();
        menu.move_selection(1);
        let selected_idx = menu
            .hover
            .expect("searching '等宽' should match installed monospaced fonts");
        assert!(
            !menu.items[selected_idx].hint,
            "section hint headers must not be selectable during search"
        );
    }
}

//! 处理设置页面导航、字段提交和设置变更后的副作用。
use super::*;

impl App {
    /// 进入「个性化」页面时自动展开分区；之后切换页面保持展开，直到手动收起。
    pub(super) fn settings_customization_expanded(&mut self, tab: &str) -> bool {
        if tab == "customization" && self.prefs.nav_painted_tab != "customization" {
            self.prefs.customization_expanded = true;
        }
        if self.prefs.nav_painted_tab != tab {
            self.prefs.nav_painted_tab = tab.to_owned();
        }
        self.prefs.customization_expanded
    }

    pub(super) fn edit_context_menu_preferences(
        &mut self,
        action: crate::ui::context_menu_preferences::Action,
    ) {
        use crate::ui::context_menu_preferences::{Action, Hidden, HIDDEN_KEY};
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
        let mut hidden = Hidden::read();
        match action {
            Action::Toggle(module, id) => hidden.toggle(&module, &id),
            Action::Reset => hidden = Hidden::default(),
        }
        if let Some(descriptor) = app_settings::descriptor(HIDDEN_KEY) {
            self.app_settings
                .write(descriptor, &SettingValue::Text(hidden.value()));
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
        crate::ui::settings_values::load(&self.app_settings);
        self.focus = Focus::Main;
        self.invalidate_main();
    }

    pub(super) fn on_settings_nav_click(&mut self, x: f32, y: f32) {
        self.commit_settings_field();
        let Some(hit) = self.prefs.nav_layout.hit(x, y) else {
            return;
        };
        if hit == settings::NavHit::Scrollbar {
            let Some(bar) = self.prefs.nav_layout.scrollbar else {
                return;
            };
            if bar.thumb.contains(x, y) {
                self.drag = Some(Drag {
                    target: DragTarget::SettingsNav,
                    grab_offset: y - bar.thumb.top,
                });
            } else {
                let travel = (bar.track.height() - bar.thumb.height()).max(1.0);
                let ratio =
                    ((y - bar.track.top - bar.thumb.height() / 2.0) / travel).clamp(0.0, 1.0);
                self.prefs.nav_scroll = bar.max * ratio;
                self.invalidate_main();
            }
            return;
        }
        if hit == settings::NavHit::ToggleCustomization {
            self.prefs.customization_expanded = !self.prefs.customization_expanded;
            self.invalidate_main();
            return;
        }
        let Some((current_tab, current_section)) = self.overlays.settings_overlay.clone() else {
            return;
        };
        let (tab, section, scroll) = match hit {
            settings::NavHit::Scrollbar | settings::NavHit::ToggleCustomization => {
                unreachable!("handled above")
            }
            settings::NavHit::Tab(i) => {
                self.prefs.search.set_text("");
                if self.focus == Focus::SettingsSearch {
                    self.focus = Focus::Main;
                }
                let tab = settings::TABS[i].0.to_owned();
                let section = if tab == "customization"
                    && settings::is_customization_section(&current_section)
                {
                    current_section
                } else {
                    "appearance".to_owned()
                };
                let scroll = if tab == "customization" && current_tab == "customization" {
                    self.prefs
                        .content_layout
                        .section_scroll(&section)
                        .unwrap_or(0.0)
                } else {
                    0.0
                };
                (tab, section, scroll)
            }
            settings::NavHit::Section(i) => {
                self.prefs.search.set_text("");
                if self.focus == Focus::SettingsSearch {
                    self.focus = Focus::Main;
                }
                let section = settings::CUSTOMIZATION_SECTIONS[i].0.to_owned();
                let scroll = self
                    .prefs
                    .content_layout
                    .section_scroll(&section)
                    .unwrap_or(0.0);
                ("customization".to_owned(), section, scroll)
            }
        };
        self.overlays.settings_overlay = Some((tab, section));
        self.prefs.scroll = scroll.clamp(0.0, self.prefs.content_layout.max_scroll());
        self.invalidate_main();
    }

    pub(super) fn on_settings_content_click(&mut self, x: f32, y: f32) {
        if mochi_core::distribution::is_store()
            && self
                .settings_tab()
                .is_some_and(|(tab, _)| tab == "web-clipper")
            && self.prefs.content_layout.body.contains(x, y)
        {
            self.show_global_notice(mochi_i18n::text("common.clipper.store_unavailable"));
            return;
        }
        if !self.prefs.search.text().is_empty()
            && self.prefs.content_layout.search_clear_rect.contains(x, y)
        {
            self.commit_settings_field();
            self.prefs.search.set_text("");
            self.prefs.scroll = 0.0;
            self.focus = Focus::SettingsSearch;
            self.invalidate_main();
            return;
        }
        if self.prefs.content_layout.search_rect.contains(x, y) {
            self.commit_settings_field();
            let rect = self.prefs.content_layout.search_rect;
            self.prefs
                .search
                .click(x - (rect.left + 32.0), shift_down());
            self.prefs.scroll = 0.0;
            self.focus = Focus::SettingsSearch;
            self.invalidate_main();
            return;
        }
        if self.settings_tab().is_some_and(|(tab, _)| tab == "plugins") {
            self.on_plugin_settings_click(x, y);
            return;
        }
        if self
            .settings_tab()
            .is_some_and(|(tab, section)| Self::is_provider_settings(&tab, &section))
        {
            self.on_provider_click(x, y);
            return;
        }
        if self
            .settings_tab()
            .is_some_and(|(tab, _)| Self::is_cloud_settings(&tab))
        {
            self.on_cloud_sync_click(x, y);
            return;
        }
        if self.prefs.content_layout.scrollbar_hotzone().contains(x, y) {
            self.commit_settings_field();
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
                self.sync_settings_section();
                self.drag = Some(Drag {
                    target: DragTarget::SettingsContent,
                    grab_offset: grab,
                });
                self.invalidate_main();
            }
            return;
        }
        if self.settings_tab().is_some_and(|(tab, _)| tab == "general")
            && self.prefs.content_layout.update_check_rect.contains(x, y)
        {
            self.start_update_check(true);
            return;
        }
        if self.settings_tab().is_some_and(|(tab, _)| tab == "general")
            && self.prefs.content_layout.body.contains(x, y)
        {
            if self.prefs.content_layout.shell_menu_rect.contains(x, y) {
                self.toggle_windows_context_menu_from_card();
                return;
            }
            if self.prefs.content_layout.default_apps_rect.contains(x, y) {
                self.open_windows_default_apps();
                return;
            }
        }
        if self
            .settings_tab()
            .is_some_and(|(tab, _)| tab == "web-clipper")
            && self.prefs.content_layout.body.contains(x, y)
            && self
                .prefs
                .content_layout
                .clipper_ext_folder_rect
                .contains(x, y)
        {
            self.open_bundled_browser_extension_folder();
            return;
        }
        if self.prefs.content_layout.body.contains(x, y) {
            if let Some(action) = self.prefs.content_layout.navigation.hit(x, y) {
                self.commit_settings_field();
                self.edit_navigation_preferences(action);
                return;
            }
            if let Some(action) = self.prefs.content_layout.context_menus.hit(x, y) {
                self.commit_settings_field();
                self.edit_context_menu_preferences(action);
                return;
            }
        }
        if self
            .settings_tab()
            .is_some_and(|(tab, _)| tab == "customization")
            && self.prefs.content_layout.body.contains(x, y)
        {
            if let Some((index, _)) = self
                .prefs
                .content_layout
                .background_buttons
                .iter()
                .enumerate()
                .find(|(_, (r, _))| r.contains(x, y))
            {
                if index == 0 {
                    if let Some(path) = platform::pick_file(HWND(self.hwnd_raw as *mut _)) {
                        let save = (|| -> anyhow::Result<()> {
                            let meta = std::fs::metadata(&path)?;
                            if meta.len() > 16 * 1024 * 1024 {
                                anyhow::bail!(mochi_i18n::text("common.background.file_size"))
                            };
                            let size = crate::ui::imginfo::dimensions(&path).ok_or_else(|| {
                                anyhow::anyhow!(mochi_i18n::text("common.background.format"))
                            })?;
                            if u64::from(size.0) * u64::from(size.1) > 32_000_000 {
                                anyhow::bail!(mochi_i18n::text("common.background.dimensions"))
                            }
                            let reference = self.settings.store_background_image(&path)?;
                            self.settings.set("background.imagePath", &reference);
                            self.settings.set("app.background.enabled", "true");
                            Ok(())
                        })();
                        if let Err(error) = save {
                            self.show_global_error_in(
                                crate::ui::notifications::Category::System,
                                error.to_string(),
                            );
                        }
                    }
                } else {
                    self.settings.remove("background.imagePath");
                    self.settings.set("app.background.enabled", "false");
                }
                let _ = self.settings.flush();
                self.apply_setting_side_effects("background.enabled");
                return;
            }
        }
        if self
            .settings_tab()
            .is_some_and(|(tab, _)| tab == "shortcuts")
            && self.prefs.content_layout.body.contains(x, y)
        {
            if let Some((_, i)) = self
                .prefs
                .content_layout
                .shortcuts
                .iter()
                .find(|(r, _)| r.contains(x, y))
            {
                let (key, description, _) = settings::GLOBAL_SHORTCUTS[*i];
                let mut field = TextField::new(key);
                field.set_text(&crate::ui::shortcuts::binding(key));
                field.select_all();
                self.overlays.dialog = Some(Dialog {
                    title: mochi_i18n::message(
                        "common.shortcut.title",
                        &[("description", mochi_i18n::text(description).to_owned())],
                    ),
                    description: mochi_i18n::text("common.shortcut.help").into(),
                    field: Some(field),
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
                            label: mochi_i18n::text("common.action.save").into(),
                            kind: ButtonKind::Primary,
                            action: DialogAction::SetShortcut(key),
                        },
                    ],
                    dismiss: DialogAction::Dismiss,
                    hover: None,
                });
                self.focus = Focus::Dialog;
                return;
            }
        }
        if let Some(index) = self.prefs.content_layout.reset_hit(x, y) {
            if let Some(d) = app_settings::descriptors().get(index) {
                if self.app_settings.read(d) != d.default_value {
                    self.commit_settings_field();
                    self.app_settings.reset(d);
                    if let Err(error) = self.app_settings.flush() {
                        self.show_global_error_in(
                            crate::ui::notifications::Category::System,
                            mochi_i18n::message(
                                "common.settings.save_failed",
                                &[("error", error.to_string())],
                            ),
                        );
                    }
                    self.apply_setting_side_effects(&d.key);
                    return;
                }
            }
        }
        let hit = self.prefs.content_layout.hit(x, y);
        // 点到别处：先把正在编辑的框提交掉
        if self
            .prefs
            .editing
            .as_ref()
            .map(|e| Some(e.index) != hit)
            .unwrap_or(false)
        {
            self.commit_settings_field();
        }
        let Some(index) = hit else {
            self.focus = Focus::Main;
            return;
        };
        let Some(d) = app_settings::descriptors().get(index) else {
            return;
        };
        if d.key == crate::ui::tree_preferences::HIDDEN_LIBRARIES_KEY {
            if let Some(rect) = self.prefs.content_layout.control_rect(index) {
                self.open_hidden_libraries(rect);
            }
            return;
        }
        if d.key == crate::ui::tree_preferences::MODULE_ICONS_KEY {
            if let Some(rect) = self.prefs.content_layout.control_rect(index) {
                self.open_tree_module_icons(rect);
            }
            return;
        }
        if d.key == mochi_core::script_security::TRUSTED_TARGETS_KEY {
            if let Some(anchor) = self.prefs.content_layout.control_rect(index) {
                self.show_document_script_trusted_targets(anchor);
            }
            return;
        }
        if crate::gfx::fonts::is_font_family_setting(&d.key) {
            self.commit_settings_field();
            if let Some(anchor) = self.prefs.content_layout.control_rect(index) {
                self.open_font_picker(index, anchor);
            }
            return;
        }
        // 点击色块可打开预设颜色，旁边的十六进制值支持自定义输入。
        let value_type = if d.value_type == SettingValueType::Color
            && self
                .prefs
                .content_layout
                .control_rect(index)
                .is_some_and(|r| x >= r.left + 34.0)
        {
            SettingValueType::String
        } else {
            d.value_type
        };
        match value_type {
            SettingValueType::Boolean => {
                let on = matches!(self.app_settings.read(d), SettingValue::Bool(true));
                self.app_settings.write(d, &SettingValue::Bool(!on));
                let _ = self.app_settings.flush();
                self.apply_setting_side_effects(&d.key);
            }
            SettingValueType::Enum => {
                let Some(r) = self.prefs.content_layout.control_rect(index) else {
                    return;
                };
                let current = self.app_settings.read(d).to_storage();
                let items: Vec<MenuItem<MenuAction>> = d
                    .options
                    .iter()
                    .flatten()
                    .map(|o| {
                        MenuItem::new(
                            settings::enum_option_label(d, o),
                            MenuAction::SetEnum(index, o.clone()),
                        )
                        .checked(*o == current)
                    })
                    .collect();
                self.overlays.menu = Some(Menu::open_at(
                    items,
                    r.left,
                    r.bottom + 4.0,
                    self.renderer.viewport(),
                ));
            }
            SettingValueType::Color => {
                self.commit_settings_field();
                let Some(r) = self.prefs.content_layout.control_rect(index) else {
                    return;
                };
                let current = self.app_settings.read(d).to_storage();
                let current = crate::ui::styles::color(&current);
                let items = Self::color_picker_items(
                    super::color_picker::ColorChoices::Text,
                    current,
                    MenuItem::new(
                        mochi_i18n::text("common.color.reset"),
                        MenuAction::SetColorSetting(index, d.default_value.to_storage()),
                    ),
                    MenuAction::SetColorSetting(index, String::new()),
                );
                let config = self.color_palette_config_for(&items, current);
                let viewport = self.renderer.viewport();
                self.overlays.menu = Some(
                    Menu::open_anchored(items, r, viewport).with_color_palette_config(
                        current,
                        Self::color_picker_action,
                        config,
                        viewport,
                    ),
                );
            }
            SettingValueType::Number | SettingValueType::String => {
                if d.value_type == SettingValueType::Number && settings::is_slider_setting(&d.key) {
                    if let Some(r) = self.prefs.content_layout.control_rect(index) {
                        if r.width() >= 150.0 {
                            let (slider_r, num_r) = settings::slider_split(r);
                            if x <= slider_r.right + 4.0 {
                                self.commit_settings_field();
                                self.apply_settings_slider(index, x, false);
                                self.drag = Some(Drag {
                                    target: DragTarget::SettingsSlider(index),
                                    grab_offset: 0.0,
                                });
                                return;
                            }
                            let _ = num_r;
                        }
                    }
                }
                let input_left = |r: Rect| {
                    if d.value_type == SettingValueType::Number
                        && settings::is_slider_setting(&d.key)
                        && r.width() >= 150.0
                    {
                        settings::slider_split(r).1.left
                    } else {
                        r.left
                    }
                };
                if self.prefs.editing.as_ref().map(|e| e.index) == Some(index) {
                    // 已经在编辑这个框：定位光标
                    if let (Some(e), Some(r)) = (
                        self.prefs.editing.as_mut(),
                        self.prefs.content_layout.control_rect(index),
                    ) {
                        let left = input_left(r);
                        if d.key == "ai.voice.api_key" {
                            e.field.click_masked(x - (left + 10.0), shift_down());
                        } else {
                            e.field.click(x - (left + 10.0), shift_down());
                        }
                        self.drag = Some(Drag {
                            target: DragTarget::SettingsFieldSelect,
                            grab_offset: 0.0,
                        });
                    }
                    return;
                }
                let mut field = TextField::new("");
                field.style = TextStyle::Label;
                let initial = match self.app_settings.read(d) {
                    SettingValue::Number(n) => settings::format_setting_number(d, n),
                    other => other.to_storage(),
                };
                field.set_text(&initial);
                if let Some(r) = self.prefs.content_layout.control_rect(index) {
                    let left = input_left(r);
                    if d.key == "ai.voice.api_key" {
                        field.click_masked(x - left - 10.0, shift_down());
                    } else {
                        field.click(x - left - 10.0, shift_down());
                    }
                }
                self.prefs.editing = Some(EditingField { index, field });
                self.focus = Focus::SettingsField;
                if d.value_type == SettingValueType::Number {
                    self.state.status_text = mochi_i18n::message(
                        "common.settings.number_hint",
                        &[("step", super::settings_numbers::step(d).to_string())],
                    );
                }
                self.drag = Some(Drag {
                    target: DragTarget::SettingsFieldSelect,
                    grab_offset: 0.0,
                });
            }
        }
    }

    /// 拖动设置滑块时实时写入数值并刷新界面圆角/外观，松手时再统一落盘。
    pub(super) fn apply_settings_slider(&mut self, index: usize, x: f32, flush: bool) -> bool {
        let Some(d) = app_settings::descriptors().get(index) else {
            return false;
        };
        let Some(r) = self.prefs.content_layout.control_rect(index) else {
            return false;
        };
        let (slider_r, _) = settings::slider_split(r);
        let next = settings::slider_value_from_x(d, slider_r, x);
        let changed = match self.app_settings.read(d) {
            SettingValue::Number(cur) => (cur - next).abs() > 1e-6,
            _ => true,
        };
        if changed {
            self.app_settings.write(d, &SettingValue::Number(next));
            crate::ui::settings_values::load(&self.app_settings);
        }
        if flush {
            let _ = self.app_settings.flush();
            self.apply_setting_side_effects(&d.key);
        }
        changed
    }

    /// 提交设置输入框：按描述符校验或夹取后写入。非法输入直接丢弃并保留原值，
    /// 与 `coerce` 的语义一致，避免静默改为其他值。
    pub(super) fn commit_settings_field(&mut self) {
        let Some(e) = self.prefs.editing.take() else {
            return;
        };
        if self.focus == Focus::SettingsField {
            self.focus = Focus::Main;
        }
        let Some(d) = app_settings::descriptors().get(e.index) else {
            return;
        };
        let raw = e.field.text().trim().to_owned();
        let json = match d.value_type {
            SettingValueType::Number => match raw.parse::<f64>() {
                Ok(n) => serde_json::json!(n),
                Err(_) => {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::text("common.settings.invalid_number"),
                    );
                    self.invalidate_main();
                    return;
                }
            },
            _ => serde_json::json!(raw),
        };
        match app_settings::coerce(d, &json) {
            Ok(coerced) => {
                self.app_settings.write(d, &coerced.value);
                if let Err(error) = self.app_settings.flush() {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::message(
                            "common.settings.save_failed",
                            &[("error", error.to_string())],
                        ),
                    );
                }
                self.apply_setting_side_effects(&d.key);
                if coerced.clamped {
                    self.show_global_notice_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::message(
                            "common.settings.clamped",
                            &[
                                ("label", app_settings::label(d).into()),
                                ("value", coerced.value.to_storage()),
                            ],
                        ),
                    );
                }
            }
            Err(error) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message("common.settings.kept", &[("error", error.to_string())]),
                );
                self.invalidate_main();
            }
        }
    }

    /// 少数设置改完要立刻反映到外壳上（其余的由各面板在读取时生效）。
    pub(super) fn apply_setting_side_effects(&mut self, key: &str) {
        if key.starts_with("webClipper.") && mochi_core::distribution::is_store() {
            self.settings.set("webClipper.enabled", "false");
            let _ = self.settings.flush();
            self.show_global_notice(mochi_i18n::text("common.clipper.store_disabled"));
            return;
        }
        if key.starts_with("webClipper.") {
            match mochi_core::web_clipper::native::register(&self.settings) {
                Ok(()) => self.state.status_text = mochi_i18n::text("common.clipper.saved").into(),
                Err(error) => self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message("common.clipper.error", &[("error", error.to_string())]),
                ),
            }
        }
        if key.starts_with("notifications.") {
            self.refresh_notification_preferences();
        }
        if key == "ai.memoryAutoExtract" {
            self.memory_cancel_if_disabled();
        }
        if key.starts_with("ai.externalAgentPath.") {
            self.on_external_agent_path_setting_changed(key);
        }
        let previous_locale = mochi_i18n::locale();
        crate::ui::settings_values::load(&self.app_settings);
        if key == "security.loadRemoteImages" && !crate::ui::settings_values::boolean(key, true) {
            self.disable_remote_images();
        }
        if key == mochi_i18n::SETTING_KEY && previous_locale != mochi_i18n::locale() {
            self.overlays.menu = None;
            self.overlays.command = None;
            self.prefs.scroll = 0.0;
            self.prefs.nav_scroll = 0.0;
            self.prefs.search.placeholder = mochi_i18n::text("common.settings.search").into();
            self.state.status_text = mochi_i18n::text("common.language.changed").into();
            self.doc.invalidate();
            self.invalidate_workspace_panes();
            self.source.invalidate();
            self.editor_ai.invalidate();
            self.desktop_refresh_language();
            self.last_window_title.clear();
            self.sync_native_window_title();
            if let Some(capture) = &self.capture {
                capture.refresh_theme(self.state.dark);
            }
            if crate::ui::settings_values::boolean("general.windowsContextMenu", false) {
                self.sync_windows_shell_integration(false);
            }
        }
        if key == "schedule.panelPlacement" {
            self.sched.view.panel_placement_override = None;
        }
        if key.starts_with("background.") {
            match self.settings.background_image_path() {
                Ok(path) => {
                    self.background = path.and_then(|path| {
                        crate::ui::imginfo::dimensions(&path)
                            .map(|size| (path.to_string_lossy().into_owned(), size))
                    })
                }
                Err(error) => self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "common.background.read_failed",
                        &[("error", error.to_string())],
                    ),
                ),
            }
        }
        if key.starts_with("git.") {
            self.shell.apply_git_settings();
            self.panels.version.source = None;
        }
        if key.starts_with("recovery.") {
            self.shell.apply_recovery_settings();
            self.panels.version.source = None;
        }
        if [
            "appearance.",
            "assistant.",
            "typography.",
            "headings.",
            "code.",
            "tables.",
            "lists.",
            "editorLayout.",
        ]
        .iter()
        .any(|prefix| key.starts_with(prefix))
        {
            crate::ui::editor_preferences::set(crate::ui::editor_preferences::Preferences::read(
                &self.app_settings,
            ));
            if let Err(e) = self.renderer.refresh_text_formats() {
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message("common.settings.font_failed", &[("error", e.to_string())]),
                );
            }
            self.desktop_refresh_fonts();
            if let Some(capture) = &self.capture {
                capture.refresh_fonts();
            }
            self.doc.invalidate();
            self.invalidate_workspace_panes();
            self.source.invalidate();
            self.editor_ai.invalidate();
        }
        match key {
            mochi_core::script_security::LEVEL_KEY
            | mochi_core::script_security::TRUSTED_TARGETS_KEY => {
                self.cancel_disallowed_document_script();
            }
            "general.startAtLogin" => self.sync_login_startup(true),
            "general.windowsContextMenu" => self.sync_windows_shell_integration(true),
            "navigation.itemOrder" | "navigation.hiddenItems" => {
                self.nav.scroll = 0.0;
            }
            "sidebar.sortOrder" => {
                let mode = crate::ui::settings_values::text(key, "manual");
                self.shell.set_sort_mode(&mode);
            }
            "sidebar.showFavoriteParents" => {
                let enabled = crate::ui::settings_values::boolean(key, false);
                let changed = self.shell.show_favorite_parents() != enabled;
                self.shell.set_favorite_show_parents(enabled);
                if changed && self.shell.favorites_selected() {
                    self.side.scroll = 0.0;
                }
            }
            "editorLayout.aiPanelWidth" | "editorLayout.splitRatio" => {
                if let Some(SettingValue::Number(n)) =
                    app_settings::descriptor(key).map(|d| self.app_settings.read(d))
                {
                    if key.ends_with("aiPanelWidth") {
                        self.state.ai_panel_width = n as f32;
                    } else {
                        self.split.ratio = (n as f32).clamp(0.2, 0.8);
                    }
                }
            }
            "appearance.themeMode" => {
                // system 跟随 Windows 的「应用模式」
                let v = app_settings::descriptor(key)
                    .map(|d| self.app_settings.read(d).to_storage())
                    .unwrap_or_default();
                self.state.dark = match v.as_str() {
                    "dark" => true,
                    "light" => false,
                    _ => platform::system_prefers_dark(),
                };
            }
            "navigation.collapsed" => {
                let v = app_settings::descriptor(key).map(|d| self.app_settings.read(d));
                self.state.navigation_collapsed = matches!(v, Some(SettingValue::Bool(true)));
            }
            "navigation.width" | "sidebar.width" => {
                if let Some(SettingValue::Number(n)) =
                    app_settings::descriptor(key).map(|d| self.app_settings.read(d))
                {
                    if key == "navigation.width" {
                        self.state.navigation_width = n as f32;
                    } else {
                        self.state.sidebar_width = n as f32;
                    }
                }
            }
            "tabs.compact" => {
                let v = app_settings::descriptor(key).map(|d| self.app_settings.read(d));
                self.state.compact_tab_bar = matches!(v, Some(SettingValue::Bool(true)));
            }
            "outline.visible" => {
                // A settings-page change updates the single view immediately.
                // With multiple panes it only changes the default for new views.
                let visible = self.outline_default_visible();
                self.outline.default_visible = Some(visible);
                if self.split.layout.pane_ids().len() == 1 {
                    self.outline.viewport.visible = Some(visible);
                    self.persist_workspace_layout();
                }
            }
            "outline.placement" => {
                let placement = app_settings::descriptor(key)
                    .map(|d| self.app_settings.read(d).to_storage())
                    .unwrap_or_default();
                self.state.outline_in_ai_sidebar = placement == "ai-sidebar";
                self.outline.sidebar_active = placement == "left-sidebar";
                if placement == "ai-sidebar" {
                    self.state.right_panel = RightPanel::Outline;
                }
                self.refresh_right_panel_if_stale();
            }
            _ => {}
        }
        if key.starts_with("appearance.") {
            self.desktop_refresh_theme();
            if let Some(capture) = &self.capture {
                capture.refresh_theme(self.state.dark);
            }
        }
        self.invalidate_main();
    }

    /// 启动时把会影响外壳几何/主题的设置读进 `ChromeState`。
    pub(super) fn load_chrome_settings(&mut self) {
        if self
            .settings
            .get("app.general.windowsContextMenu")
            .is_none()
            && platform::shell_integration::is_context_menu_registered()
        {
            if let Some(descriptor) = app_settings::descriptor("general.windowsContextMenu") {
                self.app_settings
                    .write(descriptor, &SettingValue::Bool(true));
                let _ = self.settings.flush();
            }
        }
        self.apply_setting_side_effects(mochi_i18n::SETTING_KEY);
        self.sync_ai_action_permissions();
        self.cancel_disallowed_document_script();
        self.refresh_notification_preferences();
        self.apply_setting_side_effects("background.enabled");
        crate::ui::shortcuts::load(self.settings.get("keyboard.shortcuts").as_deref());
        self.apply_setting_side_effects("typography.fontSize");
        self.apply_setting_side_effects("editorLayout.aiPanelWidth");
        self.apply_setting_side_effects("editorLayout.splitRatio");
        self.apply_setting_side_effects("sidebar.sortOrder");
        self.apply_setting_side_effects("sidebar.showFavoriteParents");
        for key in [
            "appearance.themeMode",
            "navigation.collapsed",
            "navigation.width",
            "sidebar.width",
            "tabs.compact",
            "tabs.fixedWidth",
            "outline.placement",
        ] {
            self.apply_setting_side_effects(key);
        }
        let outline_default = self.outline_default_visible();
        if self
            .outline
            .default_visible
            .is_some_and(|previous| previous != outline_default)
        {
            self.apply_setting_side_effects("outline.visible");
        } else {
            self.outline.default_visible = Some(outline_default);
        }
        self.settings_revision = self.settings.revision();
    }

    /// 重新应用共享偏好设置时，不要替换当前工作区、
    /// 对话、服务方表单或文档编辑内容。
    pub fn refresh_shared_settings(&mut self) -> bool {
        if let Err(error) = self.settings.reload() {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "common.settings.reload_failed",
                    &[("error", error.to_string())],
                ),
            );
            return true;
        }
        if self.settings.revision() == self.settings_revision {
            // 另一个工作区关闭后重新取得所有权，或重试启动时遇到的冲突。
            // 重复注册不会产生额外影响；仅切换焦点不会创建通知。
            if let Ok(chord) = crate::ui::shortcuts::Chord::parse(&crate::ui::shortcuts::binding(
                "Ctrl+Shift+Space",
            )) {
                let _ = self.register_capture_key(chord);
            }
            self.force_agent_inbox_metadata_probe();
            if self.sync_agent_inbox_state(true) {
                self.sync_right_panel_context();
                self.invalidate_main();
                return true;
            }
            return false;
        }
        self.load_chrome_settings();
        self.shell.apply_git_settings();
        self.shell.apply_recovery_settings();
        self.panels.version.source = None;
        self.reload_providers();
        self.sync_ai_action_permissions();
        self.search_history = self
            .settings
            .get("search.history")
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        self.editor_ai.invalidate();
        self.memory_cancel_if_disabled();
        let key = crate::ui::shortcuts::binding("Ctrl+Shift+Space");
        if let Ok(chord) = crate::ui::shortcuts::Chord::parse(&key) {
            let _ = self.register_capture_key(chord);
        }
        self.force_agent_inbox_metadata_probe();
        let _ = self.sync_agent_inbox_state(true);
        self.sync_right_panel_context();
        self.invalidate_main();
        true
    }

    pub(super) fn persist_chrome_setting(&mut self, key: &str, value: SettingValue) {
        if let Some(descriptor) = app_settings::descriptor(key) {
            self.app_settings.write(descriptor, &value);
            if let Err(error) = self.settings.flush() {
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "common.settings.save_failed",
                        &[("error", error.to_string())],
                    ),
                );
            }
        }
    }

    fn toggle_windows_context_menu_from_card(&mut self) {
        let Some(descriptor) = app_settings::descriptor("general.windowsContextMenu") else {
            return;
        };
        let next = !matches!(self.app_settings.read(descriptor), SettingValue::Bool(true));
        self.app_settings
            .write(descriptor, &SettingValue::Bool(next));
        if let Err(error) = self.app_settings.flush() {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "common.settings.save_failed",
                    &[("error", error.to_string())],
                ),
            );
        }
        self.apply_setting_side_effects("general.windowsContextMenu");
    }

    pub(super) fn sync_windows_shell_integration(&mut self, manual: bool) {
        let enabled = crate::ui::settings_values::boolean("general.windowsContextMenu", false);
        match platform::shell_integration::sync(enabled, true) {
            Ok(_) => {
                if manual {
                    self.show_global_notice_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::text(if enabled {
                            "settings.shell_integration.enabled_toast"
                        } else {
                            "settings.shell_integration.disabled_toast"
                        }),
                    );
                }
            }
            Err(error) => {
                if enabled {
                    if let Some(descriptor) = app_settings::descriptor("general.windowsContextMenu")
                    {
                        self.app_settings
                            .write(descriptor, &SettingValue::Bool(false));
                        let _ = self.app_settings.flush();
                        crate::ui::settings_values::load(&self.app_settings);
                    }
                }
                if manual {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::System,
                        mochi_i18n::message(
                            "settings.shell_integration.sync_failed",
                            &[("error", error.to_string())],
                        ),
                    );
                }
            }
        }
        self.invalidate_main();
    }

    fn open_windows_default_apps(&mut self) {
        let keep_menu = crate::ui::settings_values::boolean("general.windowsContextMenu", false);
        if let Err(error) = platform::shell_integration::open_default_apps_settings(keep_menu) {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message(
                    "settings.shell_integration.sync_failed",
                    &[("error", error.to_string())],
                ),
            );
        }
    }

    fn open_bundled_browser_extension_folder(&mut self) {
        let Some(dir) = mochi_core::web_clipper::native::bundled_extension_dir() else {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("settings.web_clipper_ext.missing_folder"),
            );
            return;
        };
        if !platform::open_external(&dir.to_string_lossy()) {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("settings.web_clipper_ext.missing_folder"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nav_click_clears_search_and_provider_cloud_pages_reset_stale_search_rect() {
        let settings = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(settings.service()).unwrap();
        app.renderer.prepare_snapshot(1280, 820, 96.0).unwrap();

        app.open_settings("general");
        app.prefs.search.set_text("font");
        app.focus = Focus::SettingsSearch;
        app.paint(HWND::default()).unwrap();
        assert!(!app.prefs.content_layout.search_rect.is_empty());

        // Click on the 4th tab ("shortcuts") in left Settings nav -> clears search.
        let nav_item = app
            .prefs
            .nav_layout
            .rect_of(settings::NavHit::Tab(3))
            .unwrap();
        app.on_settings_nav_click(
            (nav_item.left + nav_item.right) * 0.5,
            (nav_item.top + nav_item.bottom) * 0.5,
        );
        assert_eq!(app.prefs.search.text(), "");
        assert_ne!(app.focus, Focus::SettingsSearch);

        // Switching to cloud-sync and AI provider pages must clear `prefs.content_layout.search_rect`.
        app.overlays.settings_overlay = Some(("cloud-sync".into(), String::new()));
        app.paint(HWND::default()).unwrap();
        assert!(app.prefs.content_layout.search_rect.is_empty());

        app.prefs.search.set_text("temp");
        app.overlays.settings_overlay = Some(("general".into(), String::new()));
        app.paint(HWND::default()).unwrap();
        assert!(!app.prefs.content_layout.search_rect.is_empty());

        app.overlays.settings_overlay = Some(("ai".into(), "providers".into()));
        app.paint(HWND::default()).unwrap();
        assert!(app.prefs.content_layout.search_rect.is_empty());
    }
}

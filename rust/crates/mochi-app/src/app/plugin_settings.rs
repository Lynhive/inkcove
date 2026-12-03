//! 插件设置的绘制与命中共用布局，操作绑定插件 ID。
use super::*;
#[path = "plugin_settings/actions.rs"]
mod actions;
const OFFICIAL_HEADER_HEIGHT: f32 = 28.0;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Action {
    Import,
    More,
    Open(String),
    Toggle(String),
    Trust(String),
    Manage(String),
    OfficialInstall(mochi_core::official_packs::OfficialPackId),
    OfficialUninstall(mochi_core::official_packs::OfficialPackId),
    OfficialOpen(mochi_core::official_packs::OfficialPackId),
}
#[derive(Default)]
pub(super) struct SettingsLayout {
    pub(super) buttons: Vec<(Rect, Action)>,
}

#[cfg(test)]
impl SettingsLayout {
    pub(super) fn button_rect(&self, action: &Action) -> Option<Rect> {
        self.buttons
            .iter()
            .find(|(_, candidate)| candidate == action)
            .map(|(rect, _)| *rect)
    }
}
#[derive(Clone, Copy)]
struct RowLayout {
    row: Rect,
    name: Rect,
    detail: Rect,
    open: Rect,
    toggle: Rect,
    more: Rect,
}
fn row_height(width: f32) -> f32 {
    if width < 520.0 {
        112.0
    } else {
        80.0
    }
}
fn row_layout(body: Rect, index: usize, scroll: f32) -> RowLayout {
    let height = row_height(body.width());
    let top = body.top + index as f32 * height - scroll;
    let row = Rect::new(body.left, top, body.right, top + height);
    let compact = body.width() < 520.0;
    let more = Rect::from_size(
        row.right - 36.0,
        top + if compact { 12.0 } else { 20.0 },
        32.0,
        32.0,
    );
    let controls_top = if compact { top + 68.0 } else { top + 20.0 };
    let toggle = Rect::from_size(
        if compact {
            row.right - 48.0
        } else {
            more.left - 56.0
        },
        controls_top,
        44.0,
        32.0,
    );
    let open = Rect::from_size(
        if body.width() < 240.0 {
            row.left
        } else if compact {
            row.left + 44.0
        } else {
            toggle.left - 88.0
        },
        controls_top,
        76.0,
        32.0,
    );
    let text_right = if compact {
        more.left - 12.0
    } else {
        open.left - 20.0
    };
    RowLayout {
        row,
        name: Rect::new(
            row.left + if body.width() < 240.0 { 0.0 } else { 44.0 },
            top + 12.0,
            text_right,
            top + 38.0,
        ),
        detail: Rect::new(
            row.left + if body.width() < 240.0 { 0.0 } else { 44.0 },
            top + 40.0,
            text_right,
            top + 60.0,
        ),
        open,
        toggle,
        more,
    }
}
impl App {
    pub(super) fn paint_plugin_settings(&mut self, area: Rect, p: &Palette) {
        self.plugins.manage.settings.buttons.clear();
        let dark = crate::ui::theme::is_dark(p);
        self.list.push_clip(area);
        self.list.rounded_rect(
            Rect::new(area.left - 48.0, area.top, area.right, area.bottom),
            crate::ui::theme::RADIUS_DIALOG,
            p.surface,
        );
        let sub = settings::paint_subpage_header(
            &mut self.list,
            area,
            mochi_i18n::text("app.plugins.title"),
            p,
        );
        let import = Rect::from_size(
            area.left + 24.0,
            sub.top + 16.0,
            (area.width() - 96.0).min(136.0),
            34.0,
        );
        let more = Rect::from_size(area.right - 60.0, sub.top + 16.0, 34.0, 34.0);
        self.plugin_settings_button(import, "app.plugins.import_native_zip", true, p);
        self.plugin_settings_more(more, p);
        self.plugins
            .manage
            .settings
            .buttons
            .extend([(import, Action::Import), (more, Action::More)]);
        let body = Rect::new(
            area.left + 24.0,
            sub.top + 64.0,
            area.right - 24.0,
            area.bottom - 16.0,
        );
        let scroll_host = Rect::new(area.left, body.top, area.right, body.bottom);
        let plugins = self
            .shell
            .workspace()
            .map(|ws| mochi_core::plugins::PluginService::new(&ws.root).list())
            .unwrap_or_else(|| Ok(Vec::new()));
        let count = plugins.as_ref().map_or(0, Vec::len);
        let rh = row_height(body.width());
        let official_block_height = OFFICIAL_HEADER_HEIGHT
            + mochi_core::official_packs::OfficialPackId::AVAILABLE.len() as f32 * rh;
        let third_party_height = if count == 0 { 116.0 } else { count as f32 * rh };
        let content_height = official_block_height + 20.0 + third_party_height;
        self.prefs.content_layout = SettingsContentLayout {
            body: scroll_host,
            content_height,
            ..Default::default()
        };
        self.prefs.scroll = self
            .prefs
            .scroll
            .clamp(0.0, self.prefs.content_layout.max_scroll());
        (
            self.prefs.content_layout.scrollbar_track,
            self.prefs.content_layout.scrollbar_thumb,
        ) = settings::scrollbar_for(scroll_host, content_height, self.prefs.scroll);
        self.list.push_clip(body);
        let card_fill = if dark { p.surface_elevated } else { 0xffffff };
        let card_border = p.border;
        let official_y = if count == 0 {
            body.top - self.prefs.scroll
        } else {
            body.top - self.prefs.scroll + third_party_height + 20.0
        };
        let empty_third_party_y = official_y + official_block_height + 20.0;
        self.paint_official_packs_section(body, official_y, card_fill, card_border, dark, p);
        match plugins {
            Ok(plugins) if plugins.is_empty() => {
                let hdr = Rect::new(
                    body.left,
                    empty_third_party_y,
                    body.right,
                    empty_third_party_y + 24.0,
                );
                if hdr.bottom > body.top && hdr.top < body.bottom {
                    self.list.text_run(
                        hdr,
                        mochi_i18n::text("settings.official_packs.third_party_title"),
                        TextStyle::Label,
                        p.foreground,
                        crate::ui::draw::Align::Leading,
                        crate::ui::text::Emphasis::Bold,
                    );
                }
                let empty = Rect::new(
                    body.left,
                    empty_third_party_y + 28.0,
                    body.right,
                    empty_third_party_y + 116.0,
                );
                if empty.bottom > body.top && empty.top < body.bottom && !empty.is_empty() {
                    self.list.rounded_rect_alpha(
                        empty,
                        crate::ui::theme::RADIUS_CONTROL,
                        card_fill,
                        if dark { 0.96 } else { 0.98 },
                    );
                    self.list
                        .rounded_border(empty, crate::ui::theme::RADIUS_CONTROL, card_border);
                    self.list.text_aligned(
                        empty,
                        mochi_i18n::text("app.plugins.none_installed"),
                        TextStyle::Label,
                        p.muted,
                        crate::ui::draw::Align::Center,
                    );
                }
            }
            Ok(plugins) => {
                let list_card = Rect::new(
                    body.left,
                    body.top - self.prefs.scroll,
                    body.right,
                    body.top - self.prefs.scroll + plugins.len() as f32 * row_height(body.width()),
                );
                self.list.rounded_rect_alpha(
                    list_card,
                    crate::ui::theme::RADIUS_CONTROL,
                    card_fill,
                    if dark { 0.96 } else { 0.98 },
                );
                self.list
                    .rounded_border(list_card, crate::ui::theme::RADIUS_CONTROL, card_border);
                for (index, plugin) in plugins.iter().enumerate() {
                    let lay = row_layout(body, index, self.prefs.scroll);
                    if lay.row.bottom <= body.top || lay.row.top >= body.bottom {
                        continue;
                    }
                    let id = &plugin.manifest.id;
                    let runtime = plugin
                        .manifest
                        .is_code()
                        .then(|| self.plugin_state_label(id))
                        .flatten();
                    let untrusted = self.is_plugin_untrusted(plugin);
                    let status = if untrusted {
                        mochi_i18n::text("app.plugins.state_untrusted").to_owned()
                    } else if !plugin.enabled {
                        mochi_i18n::text("app.plugins.disabled").to_owned()
                    } else {
                        runtime
                            .map(|(label, _)| label)
                            .unwrap_or_else(|| mochi_i18n::text("app.plugins.enabled").to_owned())
                    };
                    if body.width() >= 240.0 {
                        let badge =
                            Rect::from_size(lay.row.left + 10.0, lay.row.top + 16.0, 28.0, 28.0);
                        self.list.rounded_rect(
                            badge,
                            crate::ui::theme::RADIUS_CONTROL,
                            p.selection_background(),
                        );
                        self.list.rounded_border(
                            badge,
                            crate::ui::theme::RADIUS_CONTROL,
                            p.selection_border(),
                        );
                        self.list
                            .icon_centered(badge, Icon::PUZZLE, 16.0, p.accent_text());
                    }
                    self.list.push_clip(lay.name);
                    self.list.text_run(
                        lay.name,
                        crate::ui::text::ellipsize(
                            &plugin.manifest.name,
                            TextStyle::Label,
                            lay.name.width(),
                        ),
                        TextStyle::Label,
                        p.foreground,
                        crate::ui::draw::Align::Leading,
                        crate::ui::text::Emphasis::Bold,
                    );
                    self.list.pop_clip();
                    self.list.push_clip(lay.detail);
                    self.list.text(
                        lay.detail,
                        crate::ui::text::ellipsize(
                            &format!("v{} · {status}", plugin.manifest.version),
                            TextStyle::Small,
                            lay.detail.width(),
                        ),
                        TextStyle::Small,
                        p.muted,
                    );
                    self.list.pop_clip();
                    let runtime_openable = !plugin.manifest.is_code()
                        || self.plugin_host().is_some_and(|host| {
                            host.with_registry(|registry| {
                                registry.state(id).is_some_and(|state| {
                                    matches!(
                                        state,
                                        mochi_plugin_host::PluginState::Inactive
                                            | mochi_plugin_host::PluginState::Activating
                                            | mochi_plugin_host::PluginState::Active
                                    )
                                })
                            })
                        });
                    let can_open = plugin.enabled
                        && runtime_openable
                        && (plugin.manifest.contributions.ui.is_some()
                            || plugin.manifest.contributions.navigation
                            || !plugin.manifest.contributes().views.is_empty());
                    if untrusted || can_open {
                        self.plugin_settings_button(
                            lay.open,
                            if untrusted {
                                "app.plugins.trust"
                            } else {
                                "app.plugins.open"
                            },
                            untrusted,
                            p,
                        );
                        self.plugins.manage.settings.buttons.push((
                            lay.open,
                            if untrusted {
                                Action::Trust(id.clone())
                            } else {
                                Action::Open(id.clone())
                            },
                        ));
                    }
                    let switch_rect = Rect::new(
                        lay.toggle.left,
                        lay.toggle.top + 4.0,
                        lay.toggle.right,
                        lay.toggle.bottom - 4.0,
                    );
                    self.list.toggle_switch_enabled(
                        switch_rect,
                        plugin.enabled && !untrusted,
                        !untrusted,
                        p,
                    );
                    self.plugin_settings_more(lay.more, p);
                    if !untrusted {
                        self.plugins
                            .manage
                            .settings
                            .buttons
                            .push((lay.toggle, Action::Toggle(id.clone())));
                    }
                    self.plugins
                        .manage
                        .settings
                        .buttons
                        .push((lay.more, Action::Manage(id.clone())));
                    if index + 1 < plugins.len() {
                        self.list.hline(
                            body.left + 14.0,
                            body.right - 14.0,
                            lay.row.bottom - 1.0,
                            card_border,
                        );
                    }
                }
            }
            Err(error) => self.list.text(
                Rect::new(body.left, body.top, body.right, body.top + 40.0),
                mochi_i18n::message("app.plugins.read_failed", &[("error", error.to_string())]),
                TextStyle::Caption,
                p.danger,
            ),
        }
        self.list.pop_clip();
        self.plugins
            .manage
            .settings
            .buttons
            .retain_mut(|(rect, action)| {
                if matches!(action, Action::Import | Action::More) {
                    return true;
                }
                rect.top = rect.top.max(body.top);
                rect.bottom = rect.bottom.min(body.bottom);
                !rect.is_empty()
            });
        if !self.prefs.content_layout.scrollbar_track.is_empty() {
            self.list.rect_alpha(
                self.prefs.content_layout.scrollbar_track,
                p.foreground,
                0.06,
            );
            self.list
                .rect_alpha(self.prefs.content_layout.scrollbar_thumb, p.muted, 0.55);
        }
        self.list.pop_clip();
    }
    fn plugin_settings_button(&mut self, rect: Rect, key: &str, primary: bool, p: &Palette) {
        let hovered = self
            .window_motion
            .pointer_pos
            .or(self.block_pointer)
            .is_some_and(|(x, y)| rect.contains(x, y));
        crate::ui::workspace_ui::button(
            &mut self.list,
            rect,
            mochi_i18n::text(key),
            None,
            primary,
            hovered,
            p,
        );
    }

    fn paint_official_packs_section(
        &mut self,
        body: Rect,
        top: f32,
        card_fill: u32,
        card_border: u32,
        dark: bool,
        p: &Palette,
    ) {
        use mochi_core::official_packs::OfficialPackId;
        let title_rect = Rect::new(body.left, top, body.right, top + 22.0);
        if title_rect.bottom > body.top && title_rect.top < body.bottom {
            self.list.text_run(
                title_rect,
                mochi_i18n::text("settings.official_packs.section_title"),
                TextStyle::Label,
                p.foreground,
                crate::ui::draw::Align::Leading,
                crate::ui::text::Emphasis::Bold,
            );
        }
        let rh = row_height(body.width());
        let card_top = top + OFFICIAL_HEADER_HEIGHT;
        let card = Rect::new(
            body.left,
            card_top,
            body.right,
            card_top + OfficialPackId::AVAILABLE.len() as f32 * rh,
        );
        if card.bottom <= body.top || card.top >= body.bottom {
            return;
        }
        self.list.rounded_rect_alpha(
            card,
            crate::ui::theme::RADIUS_CONTROL,
            card_fill,
            if dark { 0.96 } else { 0.98 },
        );
        self.list
            .rounded_border(card, crate::ui::theme::RADIUS_CONTROL, card_border);

        let installed = self.installed_packs();
        let compact = body.width() < 520.0;
        for (idx, pack) in OfficialPackId::AVAILABLE.into_iter().enumerate() {
            let row_top = card_top + idx as f32 * rh;
            let row = Rect::new(body.left, row_top, body.right, row_top + rh);
            if row.bottom <= body.top || row.top >= body.bottom {
                continue;
            }
            let is_installed = installed.is_installed(pack);
            let controls_top = if compact {
                row_top + 68.0
            } else {
                row_top + 22.0
            };
            let primary_btn = Rect::from_size(row.right - 88.0, controls_top, 74.0, 32.0);
            let open_btn = Rect::from_size(primary_btn.left - 82.0, controls_top, 74.0, 32.0);
            let text_right = if compact {
                row.right - 14.0
            } else if is_installed {
                open_btn.left - 16.0
            } else {
                primary_btn.left - 16.0
            };
            if body.width() >= 240.0 {
                let badge = Rect::from_size(row.left + 10.0, row_top + 16.0, 28.0, 28.0);
                self.list.rounded_rect(
                    badge,
                    crate::ui::theme::RADIUS_CONTROL,
                    if is_installed {
                        p.selection_background()
                    } else {
                        p.surface_muted
                    },
                );
                self.list.rounded_border(
                    badge,
                    crate::ui::theme::RADIUS_CONTROL,
                    if is_installed {
                        p.selection_border()
                    } else {
                        p.border
                    },
                );
                let icon = crate::ui::icons::named(pack.icon_name()).unwrap_or(Icon::PUZZLE);
                self.list.icon_centered(
                    badge,
                    icon,
                    16.0,
                    if is_installed {
                        p.accent_text()
                    } else {
                        p.muted
                    },
                );
            }
            let left_pad = row.left + if body.width() < 240.0 { 8.0 } else { 46.0 };
            let name_rect = Rect::new(
                left_pad,
                row_top + 12.0,
                text_right.max(left_pad),
                row_top + 38.0,
            );
            let detail_rect = Rect::new(
                left_pad,
                row_top + 40.0,
                text_right.max(left_pad),
                row_top + 62.0,
            );
            let badge_label = mochi_i18n::text(if is_installed {
                "settings.official_packs.installed_badge"
            } else {
                "settings.official_packs.not_installed_badge"
            });
            let title_text = format!("{} · {badge_label}", mochi_i18n::text(pack.title_key()));
            self.list.push_clip(name_rect);
            self.list.text_run(
                name_rect,
                crate::ui::text::ellipsize(&title_text, TextStyle::Label, name_rect.width()),
                TextStyle::Label,
                p.foreground,
                crate::ui::draw::Align::Leading,
                crate::ui::text::Emphasis::Bold,
            );
            self.list.pop_clip();
            self.list.push_clip(detail_rect);
            self.list.text(
                detail_rect,
                crate::ui::text::ellipsize(
                    mochi_i18n::text(pack.summary_key()),
                    TextStyle::Small,
                    detail_rect.width(),
                ),
                TextStyle::Small,
                p.muted,
            );
            self.list.pop_clip();

            if is_installed {
                self.plugin_settings_button(open_btn, "settings.official_packs.open", false, p);
                self.plugin_settings_button(
                    primary_btn,
                    "settings.official_packs.uninstall",
                    false,
                    p,
                );
                self.plugins
                    .manage
                    .settings
                    .buttons
                    .push((open_btn, Action::OfficialOpen(pack)));
                self.plugins
                    .manage
                    .settings
                    .buttons
                    .push((primary_btn, Action::OfficialUninstall(pack)));
            } else {
                self.plugin_settings_button(
                    primary_btn,
                    "settings.official_packs.install",
                    true,
                    p,
                );
                self.plugins
                    .manage
                    .settings
                    .buttons
                    .push((primary_btn, Action::OfficialInstall(pack)));
            }

            if idx + 1 < OfficialPackId::AVAILABLE.len() {
                self.list.hline(
                    body.left + 14.0,
                    body.right - 14.0,
                    row.bottom - 1.0,
                    card_border,
                );
            }
        }
    }
    fn plugin_settings_more(&mut self, rect: Rect, p: &Palette) {
        let hovered = self
            .window_motion
            .pointer_pos
            .or(self.block_pointer)
            .is_some_and(|(x, y)| rect.contains(x, y));
        self.list.rounded_rect(
            rect,
            crate::ui::theme::RADIUS_CONTROL,
            if hovered {
                p.hover_background()
            } else {
                p.surface
            },
        );
        self.list.rounded_border(
            rect,
            crate::ui::theme::RADIUS_CONTROL,
            if hovered {
                p.selection_border()
            } else {
                p.border
            },
        );
        self.list.icon_centered(
            rect,
            Icon::MORE_HORIZONTAL,
            18.0,
            if hovered { p.foreground } else { p.muted },
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plugin_rows_separate_names_and_actions_at_all_settings_widths() {
        for width in [
            140.0, 158.0, 180.0, 210.0, 260.0, 320.0, 500.0, 520.0, 800.0,
        ] {
            let body = Rect::from_size(24.0, 120.0, width, 450.0);
            let row = row_layout(body, 0, 0.0);
            assert!(row.name.width() >= 80.0, "width={width}");
            assert!(row.name.right <= row.more.left);
            assert!(row.open.right < row.toggle.left);
            assert!(row.toggle.right <= body.right);
            if width >= 520.0 {
                assert!(row.name.right < row.open.left);
            } else {
                assert!(row.detail.bottom < row.open.top);
            }
            let scrolled = row_layout(body, 2, 75.0);
            assert_eq!(scrolled.row.top, body.top + 2.0 * row_height(width) - 75.0);
        }
    }
}

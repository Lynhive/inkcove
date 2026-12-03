//! 绘制设置浮层并计算其布局区域。
use super::*;

impl App {
    pub(super) fn settings_overlay_rect(&self) -> Rect {
        let viewport = self.renderer.viewport();
        let width = (viewport.width() - 48.0)
            .min(1120.0_f32)
            .max(520.0_f32.min(viewport.width()));
        let height = (viewport.height() - 48.0)
            .min(760.0_f32)
            .max(420.0_f32.min(viewport.height()));
        Rect::from_size(
            viewport.left + (viewport.width() - width) / 2.0,
            viewport.top + (viewport.height() - height) / 2.0,
            width,
            height,
        )
    }

    pub(super) fn paint_settings_overlay(&mut self, p: &Palette) {
        let Some((tab, section)) = self.overlays.settings_overlay.clone() else {
            return;
        };
        let viewport = self.renderer.viewport();
        let modal = self.settings_overlay_rect();
        let pointer = self.window_motion.pointer_pos.or(self.block_pointer);
        let modal_radius = crate::ui::theme::RADIUS_DIALOG;
        self.list.rect_alpha(viewport, 0x000000, 0.45);
        self.list
            .elevation(modal, modal_radius, crate::ui::draw::Elevation::Dialog, p);
        self.list
            .rounded_rect(modal, modal_radius, p.surface_elevated);
        let nav = Rect::new(
            modal.left,
            modal.top,
            modal.left + 232.0_f32.min(modal.width() * 0.34),
            modal.bottom,
        );
        let content = Rect::new(nav.right + 1.0, modal.top, modal.right, modal.bottom);
        let expanded = self.settings_customization_expanded(&tab);
        let nav_lay = settings::nav_layout_with(nav, &tab, expanded, self.prefs.nav_scroll);
        settings::paint_nav(&mut self.list, nav, &nav_lay, &tab, &section, pointer, p);
        self.prefs.nav_scroll = nav_lay.scroll;
        self.prefs.nav_layout = nav_lay;
        if Self::is_provider_settings(&tab, &section) {
            self.prefs.content_layout = Default::default();
            self.paint_provider_settings_in_modal(content, p);
            self.list.rounded_border(modal, modal_radius, p.border);
            settings::paint_close_button(&mut self.list, modal, pointer, p);
            return;
        }
        if Self::is_cloud_settings(&tab) {
            self.prefs.content_layout = Default::default();
            let sub = settings::paint_subpage_header(
                &mut self.list,
                content,
                mochi_i18n::text("cloud_sync.title"),
                p,
            );
            self.paint_cloud_sync_settings(
                Rect::new(sub.left, sub.top + 4.0, sub.right, sub.bottom - 8.0),
                p,
            );
            self.list.rounded_border(modal, modal_radius, p.border);
            settings::paint_close_button(&mut self.list, modal, pointer, p);
            return;
        }
        if tab == "plugins" {
            self.paint_plugin_settings(content, p);
            self.list.rounded_border(modal, modal_radius, p.border);
            settings::paint_close_button(&mut self.list, modal, pointer, p);
            return;
        }
        let section_opt = if matches!(tab.as_str(), "customization" | "ai") {
            Some(section.as_str())
        } else {
            None
        };
        let mut lay = settings::content_layout_filtered(
            content,
            &tab,
            section_opt,
            self.prefs.scroll,
            self.prefs.search.text(),
        );
        let max = lay.max_scroll();
        let clamped = self.prefs.scroll.clamp(0.0, max);
        if clamped != self.prefs.scroll {
            self.prefs.scroll = clamped;
            lay = settings::content_layout_filtered(
                content,
                &tab,
                section_opt,
                clamped,
                self.prefs.search.text(),
            );
        }
        settings::sync_editing_scroll(&lay, self.prefs.editing.as_mut());
        let app_settings = &self.app_settings;
        let read = |d: &app_settings::SettingDescriptor| app_settings.read(d);
        let model = settings::ContentModel {
            tab: &tab,
            section: section_opt,
            query: self.prefs.search.text(),
            read: &read,
            editing: self.prefs.editing.as_ref(),
            pointer,
        };
        settings::paint_content(&mut self.list, content, &lay, &model, self.prefs.scroll, p);
        settings::paint_search_bar(
            &mut self.list,
            &lay,
            &self.prefs.search,
            self.focus == Focus::SettingsSearch,
            pointer,
            p,
        );
        self.prefs.content_layout = lay;
        self.sync_settings_section();
        self.list.rounded_border(modal, modal_radius, p.border);
        settings::paint_close_button(&mut self.list, modal, pointer, p);
    }
}

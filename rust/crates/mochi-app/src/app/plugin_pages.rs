//! 绘制插件提供的工作区页面。
use super::*;

impl App {
    /// 第三方插件的独立主区。导航只负责切换到这里，绝不绕回设置页。
    pub(super) fn paint_plugin_workspace(&mut self, area: Rect, p: &Palette) {
        let Some(id) = self.plugins.workspace_id().map(str::to_owned) else {
            crate::view::placeholder(
                &mut self.list,
                area,
                mochi_i18n::text("app.plugins.page_choose_plugin"),
                p,
            );
            return;
        };
        if id == "quick-navigation" {
            self.paint_quick_navigation(area, p);
            return;
        }
        if self.paint_native_surface_page(&id, area, p) {
            return;
        }
        // 代码插件（v3）的导航视图由插件宿主渲染。
        let nav_views: Vec<String> = self
            .plugin_slots()
            .iter()
            .filter(|slot| {
                slot.plugin.manifest.id == id
                    && slot.contribution.slot == mochi_core::plugins::PluginSlot::Navigation
            })
            .filter_map(|slot| Self::slot_view_id(slot).map(str::to_owned))
            .collect();
        let selected_view = self
            .plugins
            .workspace_view_id()
            .filter(|view| nav_views.iter().any(|candidate| candidate == view))
            .map(str::to_owned)
            .or_else(|| nav_views.into_iter().next());
        if let Some(view) = selected_view {
            self.paint_plugin_view(
                &id,
                &view,
                area.inset(crate::ui::layout::Edges::xy(24.0, 16.0)),
                p,
            );
            return;
        }
        let id = id.as_str();
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            crate::view::placeholder(
                &mut self.list,
                area,
                mochi_i18n::text("app.workspace.open_first"),
                p,
            );
            return;
        };
        let service = mochi_core::plugins::PluginService::new(root);
        let plugins = match service.list() {
            Ok(plugins) => plugins,
            Err(error) => {
                let text =
                    mochi_i18n::message("app.plugins.read_failed", &[("error", error.to_string())]);
                crate::view::placeholder(&mut self.list, area, &text, p);
                return;
            }
        };
        let Some(plugin) = plugins
            .iter()
            .find(|plugin| plugin.enabled && plugin.manifest.id == id)
        else {
            crate::view::placeholder(
                &mut self.list,
                area,
                mochi_i18n::text("app.plugins.page_unavailable"),
                p,
            );
            return;
        };
        match service.load_ui(plugin) {
            Ok(Some(ui)) => {
                self.list.text(
                    Rect::new(
                        area.left + 32.0,
                        area.top + 24.0,
                        area.right - 32.0,
                        area.top + 58.0,
                    ),
                    ui.title,
                    TextStyle::Large,
                    p.foreground,
                );
                self.list.text(
                    Rect::new(
                        area.left + 32.0,
                        area.top + 64.0,
                        area.right - 32.0,
                        area.top + 88.0,
                    ),
                    plugin.manifest.description.clone(),
                    TextStyle::Caption,
                    p.muted,
                );
                let mut y = area.top + 112.0;
                for section in &ui.sections {
                    self.list.rounded_rect(
                        Rect::new(area.left + 32.0, y, area.right - 32.0, y + 84.0),
                        8.0,
                        p.surface,
                    );
                    self.list.text(
                        Rect::new(area.left + 48.0, y + 12.0, area.right - 48.0, y + 36.0),
                        &section.title,
                        TextStyle::Label,
                        p.foreground,
                    );
                    self.list.text(
                        Rect::new(area.left + 48.0, y + 42.0, area.right - 48.0, y + 66.0),
                        section.cards.join("  ·  "),
                        TextStyle::Caption,
                        p.muted,
                    );
                    y += 96.0;
                }
                if ui.sections.is_empty() {
                    self.list.text(
                        Rect::new(area.left + 32.0, y, area.right - 32.0, y + 28.0),
                        mochi_i18n::text("app.plugins.no_content_sections"),
                        TextStyle::Caption,
                        p.muted,
                    );
                }
            }
            Ok(None) => crate::view::placeholder(
                &mut self.list,
                area,
                mochi_i18n::text("app.plugins.no_declarative_ui"),
                p,
            ),
            Err(error) => {
                let text = mochi_i18n::message(
                    "app.plugins.load_ui_failed",
                    &[("error", error.to_string())],
                );
                crate::view::placeholder(&mut self.list, area, &text, p);
            }
        }
    }
}

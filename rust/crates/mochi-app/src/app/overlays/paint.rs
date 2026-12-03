//! 按统一层序绘制浮层；组件继续负责自身布局与外观。
use super::*;

impl App {
    pub(in crate::app) fn paint_overlay_range(
        &mut self,
        first: Layer,
        last: Layer,
        palette: &Palette,
    ) {
        let viewport = self.renderer.viewport();
        for layer in Layer::ORDER
            .into_iter()
            .filter(|layer| *layer >= first && *layer <= last)
        {
            match layer {
                Layer::Automation => {
                    if self.automation.panel.is_some() {
                        self.list.clear_carets();
                    }
                    self.paint_automations(palette);
                }
                Layer::AgendaRead => {
                    self.paint_agenda_read_popup(palette);
                }
                Layer::Wiki => {
                    self.refresh_wiki_suggestion();
                    if let Some(s) = self.wiki_suggestions.suggestion.as_mut() {
                        s.menu.constrain_to_viewport(self.renderer.viewport());
                        s.menu.paint(&mut self.list, palette);
                    }
                }
                Layer::Settings => {
                    if self.overlays.settings_overlay.is_some() {
                        self.list.clear_carets();
                    }
                    let start = self.list.cmds().len();
                    self.paint_settings_overlay(palette);
                    self.list.fade_since(
                        start,
                        self.renderer.viewport(),
                        self.window_motion.opacity(0),
                    );
                }
                Layer::Menu => {
                    let assistant_gear = self.assistant_menu_gear_rect();
                    if let Some(menu) = &mut self.overlays.menu {
                        Self::sync_menu_branch_hints(menu);
                        // 窗口缩放后已打开的菜单要继续可用。锚定菜单在打开时就完成了布局，
                        // 所以绘制前把矩形（含所有打开的子菜单）夹紧到当前视口，帧绘制
                        // 是最后的安全时机。
                        menu.constrain_to_viewport(self.renderer.viewport());
                        if let Some(gear) = assistant_gear {
                            Self::avoid_assistant_gear_submenus(
                                menu,
                                gear,
                                self.renderer.viewport(),
                            );
                        }
                        if self.overlays.slash_trigger.is_none() || menu.search.is_some() {
                            self.list.clear_carets();
                        }
                        menu.paint(&mut self.list, palette);
                    }
                }
                Layer::TablePicker => {
                    if let Some(picker) = &self.overlays.table_picker {
                        self.list.clear_carets();
                        picker.paint(&mut self.list, palette);
                    }
                }
                Layer::TableBorders => {
                    if let Some(popup) = &self.overlays.table_borders_popup {
                        self.list.clear_carets();
                        popup.paint(&mut self.list, self.renderer.viewport(), palette);
                    }
                }
                Layer::ImagePreview => {
                    if let Some(src) = &self.overlays.image_preview {
                        self.list.clear_carets();
                        let viewport = self.renderer.viewport();
                        self.list.rect_alpha(viewport, 0x000000, 0.8);
                        self.list.image(
                            Rect::new(
                                viewport.left + 48.0,
                                viewport.top + 48.0,
                                viewport.right - 48.0,
                                viewport.bottom - 48.0,
                            ),
                            src,
                            mochi_i18n::text("app.frame.image_preview"),
                        );
                        self.list.icon_centered(
                            Rect::from_size(viewport.right - 46.0, 12.0, 32.0, 32.0),
                            Icon::X,
                            24.0,
                            0xffffff,
                        );
                    }
                }
                Layer::Search => {
                    if let Some(s) = self.overlays.search.as_mut() {
                        let layout = search::layout(s, viewport);
                        s.scroll = s.scroll.min(layout.max_scroll());
                        search::paint(&mut self.list, s, &layout, viewport, palette);
                        self.overlays.search_layout = layout;
                    }
                }
                Layer::Command => {
                    if let Some(c) = self.overlays.command.as_mut() {
                        // 行矩形带着滚动偏移：先夹住滚动，再按夹住后的值排一次
                        let max = command::layout(viewport, c).max_scroll();
                        c.scroll = c.scroll.min(max);
                        let layout = command::layout(viewport, c);
                        command::paint(&mut self.list, viewport, &layout, c, palette);
                        self.overlays.command_layout = layout;
                    }
                }
                Layer::MappedFolder => {
                    if let Some(dialog) = self.overlays.mapped_folder.as_mut() {
                        self.list.clear_carets();
                        let start = self.list.cmds().len();
                        dialog.paint(&mut self.list, viewport, palette);
                        self.list
                            .fade_since(start, viewport, self.window_motion.opacity(3));
                    }
                }
                Layer::Dialog => {
                    if let Some(dialog) = self.overlays.dialog.as_mut() {
                        self.list.clear_carets();
                        let start = self.list.cmds().len();
                        dialog.paint(&mut self.list, viewport, palette);
                        self.list
                            .fade_since(start, viewport, self.window_motion.opacity(4));
                    }
                }
                Layer::Export => {
                    if let Some(form) = &self.overlays.export_form {
                        self.list.clear_carets();
                        let start = self.list.cmds().len();
                        form.paint(&mut self.list, viewport, palette);
                        self.list
                            .fade_since(start, viewport, self.window_motion.opacity(5));
                    }
                }
                Layer::TemplatePicker => {
                    if let Some(picker) = &self.overlays.template_picker {
                        self.list.clear_carets();
                        let start = self.list.cmds().len();
                        picker.paint(&mut self.list, viewport, palette);
                        self.list
                            .fade_since(start, viewport, self.window_motion.opacity(7));
                    }
                }
                Layer::CommandReview => {
                    if let Some(review) = self.commands.review.as_mut() {
                        self.list.clear_carets();
                        crate::ui::command_review::paint(&mut self.list, viewport, review, palette);
                    }
                }
                Layer::Notifications => {
                    if self.notification_open() {
                        self.list.clear_carets();
                    }
                    let start = self.list.cmds().len();
                    self.paint_notifications(palette);

                    self.list
                        .fade_since(start, viewport, self.window_motion.opacity(6));
                }
                Layer::ObjectPicker => {
                    if let Some(dialog) = self.overlays.object_picker.as_mut() {
                        self.list.clear_carets();
                        let start = self.list.cmds().len();
                        crate::ui::object_picker::paint(
                            &mut dialog.state,
                            &mut self.list,
                            self.renderer.viewport(),
                            palette,
                        );
                        self.list.fade_since(
                            start,
                            self.renderer.viewport(),
                            self.window_motion.opacity(1),
                        );
                    }
                }
                Layer::Import => {
                    if let Some(pending) = &self.overlays.global_import {
                        self.list.clear_carets();
                        let start = self.list.cmds().len();
                        pending.view.paint(&mut self.list, viewport, palette);
                        self.list
                            .fade_since(start, viewport, self.window_motion.opacity(7));
                    }
                }
                // Workspace-owned popups and toast details are painted by their hosts.
                _ => {}
            }
        }
    }
}

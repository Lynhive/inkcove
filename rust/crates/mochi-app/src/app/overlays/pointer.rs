//! 指针按绘制顺序从最上层分派，模态边界截断下层事件。
use super::*;

impl App {
    pub(in crate::app) fn overlay_click(&mut self, x: f32, y: f32) -> bool {
        for layer in Layer::ORDER.into_iter().rev() {
            if !self.overlay_active(layer) {
                continue;
            }
            match layer {
                Layer::Import => {
                    let pending = self.overlays.global_import.as_ref().unwrap();
                    let hit = pending.view.hit(self.renderer.viewport(), x, y);
                    self.import_picker_action(hit);
                }
                Layer::ObjectPicker => self.object_picker_click(x, y),
                Layer::Notifications => self.notification_click(x, y),
                Layer::CommandReview => self.command_review_click(x, y),
                Layer::TemplatePicker => self.on_template_picker_click(x, y),
                Layer::Export => {
                    let form = self.overlays.export_form.as_mut().unwrap();
                    let action = form
                        .hit(self.renderer.viewport(), x, y)
                        .and_then(|i| form.activate(i));
                    self.export_form_action(action);
                }
                Layer::Dialog => self.on_dialog_click(x, y),
                Layer::MappedFolder => self.on_mapped_folder_click(x, y),
                Layer::Command => self.on_command_click(x, y),
                Layer::Search => self.on_search_click(x, y),
                Layer::ImagePreview => self.overlays.image_preview = None,
                Layer::TableBorders => {
                    self.on_table_borders_down(x, y);
                }
                Layer::TablePicker => {
                    self.on_table_picker_down(x, y);
                }
                Layer::Menu => self.menu_click(x, y),
                Layer::Settings => {
                    let modal = self.settings_overlay_rect();
                    if !modal.contains(x, y) || settings::close_rect(modal).contains(x, y) {
                        self.close_settings();
                    } else if x < modal.left + 232.0_f32.min(modal.width() * 0.34) {
                        self.on_settings_nav_click(x, y);
                    } else {
                        self.on_settings_content_click(x, y);
                    }
                }
                Layer::Wiki => {
                    if self.wiki_click(x, y) {
                        return true;
                    }
                    // Dismissing a suggestion still allows the underlying click.
                    self.sync_input_scopes();
                    continue;
                }
                Layer::AgendaRead => self.agenda_read_popup_click(x, y),
                Layer::Automation => self.automation_click(x, y),
                Layer::ToastDetails => return true,
                _ => continue,
            }
            return true;
        }
        false
    }

    pub(in crate::app) fn overlay_pointer_move(&mut self, x: f32, y: f32) -> Option<bool> {
        let viewport = self.renderer.viewport();
        let layer = self.top_overlay_layer()?;
        Some(match layer {
            Layer::Import => {
                let pending = self.overlays.global_import.as_mut().unwrap();
                let hit = pending.view.hit(viewport, x, y);
                let changed = pending.view.hover != Some(hit);
                pending.view.hover = Some(hit);
                changed
            }
            Layer::ObjectPicker => {
                let dialog = self.overlays.object_picker.as_mut().unwrap();
                let layout = crate::ui::object_picker::layout(&dialog.state, viewport);
                if self
                    .drag
                    .is_some_and(|d| d.target == DragTarget::ObjectPickerQuery)
                {
                    dialog.state.query.click(x - layout.query.left - 12.0, true);
                    true
                } else {
                    dialog.state.hover(&layout, x, y)
                }
            }
            Layer::Notifications => self.notification_pointer(x, y),
            Layer::TemplatePicker => {
                let picker = self.overlays.template_picker.as_mut().unwrap();
                let hit = picker.hit(viewport, x, y);
                let hover = (!matches!(
                    hit,
                    crate::ui::template_picker::Hit::Inside
                        | crate::ui::template_picker::Hit::Outside
                ))
                .then_some(hit);
                let changed = picker.hover != hover;
                picker.hover = hover;
                changed
            }
            Layer::Export => {
                let form = self.overlays.export_form.as_mut().unwrap();
                let hit = form
                    .rect(viewport)
                    .contains(x, y)
                    .then(|| form.hit(viewport, x, y))
                    .flatten();
                let changed = form.hover != hit;
                form.hover = hit;
                changed
            }
            Layer::Dialog => self
                .overlays
                .dialog
                .as_mut()
                .unwrap()
                .set_hover(viewport, x, y),
            Layer::MappedFolder => self
                .overlays
                .mapped_folder
                .as_mut()
                .unwrap()
                .set_hover(viewport, x, y),
            Layer::Command => {
                let command = self.overlays.command.as_mut().unwrap();
                if let command::Hit::Row(index) = self.overlays.command_layout.hit(x, y) {
                    let changed = command.selected != index;
                    command.selected = index;
                    changed
                } else {
                    false
                }
            }
            Layer::Search => {
                let search = self.overlays.search.as_mut().unwrap();
                let changed = search.pointer_move(&self.overlays.search_layout, x, y);
                if let SearchHit::Row(index) = self.overlays.search_layout.hit(x, y) {
                    let selected_changed = search.selected != index;
                    search.selected = index;
                    changed || selected_changed
                } else {
                    changed
                }
            }
            Layer::TableBorders => self.on_table_borders_move(x, y),
            Layer::TablePicker => self.on_table_picker_move(x, y),
            Layer::Menu => {
                let gear_hover = if self.assistant_gear_parent_hit(x, y)
                    && !self.overlays.menu.as_ref().unwrap().contains_tree(x, y)
                {
                    self.ai.layout.hit(x, y)
                } else {
                    self.open_mount_menu_hover_hit()
                };
                let changed = self.ai.panel.hover_hit != gear_hover;
                self.ai.panel.hover_hit = gear_hover;
                self.move_assistant_gear_scrollbar(x, y)
                    | self.overlays.menu.as_mut().unwrap().pointer_move(x, y)
                    | changed
            }
            Layer::Wiki => {
                let suggestion = self.wiki_suggestions.suggestion.as_mut().unwrap();
                if suggestion.menu.is_scrollbar_dragging() || suggestion.menu.rect.contains(x, y) {
                    suggestion.menu.pointer_move(x, y)
                } else {
                    return None;
                }
            }
            Layer::AgendaRead => self.agenda_read_popup_hover(x, y),
            Layer::Automation => self.automation_hover(x, y),
            Layer::CommandReview | Layer::ImagePreview | Layer::ToastDetails => false,
            // Settings and workspace-hosted popups retain their drag/hover handlers.
            _ => return None,
        })
    }

    pub(in crate::app) fn overlay_wheel(&mut self, x: f32, y: f32, delta: i16, step: f32) -> bool {
        let viewport = self.renderer.viewport();
        for layer in Layer::ORDER.into_iter().rev() {
            if !self.overlay_active(layer) {
                continue;
            }
            match layer {
                Layer::Import => {
                    let pending = self.overlays.global_import.as_mut().unwrap();
                    let layout = pending.view.layout(viewport);
                    if layout.tree.contains(x, y) {
                        pending.view.scroll =
                            (pending.view.scroll - step).clamp(0.0, layout.max_scroll);
                        pending.view.hover = None;
                    }
                }
                Layer::ObjectPicker => {
                    let dialog = self.overlays.object_picker.as_mut().unwrap();
                    let layout = crate::ui::object_picker::layout(&dialog.state, viewport);
                    dialog.state.scroll =
                        (dialog.state.scroll - step).clamp(0.0, layout.max_scroll());
                    dialog.state.hover = None;
                }
                Layer::Notifications => {
                    // A popover occupies its frame; the full center captures
                    // the viewport. Wheel input outside a popover stays with
                    // the visible surface beneath it.
                    if self.notifications.view.mode == crate::ui::notifications::Mode::Popover
                        && !self.notification_layout().frame.contains(x, y)
                    {
                        continue;
                    }
                    self.notification_wheel(x, y, delta);
                }
                Layer::CommandReview => {
                    let layout = crate::ui::command_review::layout(viewport);
                    self.commands
                        .review
                        .as_mut()
                        .unwrap()
                        .field
                        .scroll_multiline(layout.field, step);
                }
                Layer::TemplatePicker => {
                    let picker = self.overlays.template_picker.as_mut().unwrap();
                    let layout = picker.layout(viewport);
                    picker.scroll = (picker.scroll - step).clamp(0.0, layout.max_scroll);
                }
                Layer::Dialog => {
                    let dialog = self.overlays.dialog.as_mut().unwrap();
                    if matches!(
                        dialog.note,
                        Some(crate::ui::widgets::DialogNote::Markdown { .. })
                    ) {
                        dialog.scroll_note(viewport, x, y, step);
                    } else if dialog.is_multiline_editor() {
                        if let Some(rect) = dialog
                            .field_rect(viewport)
                            .filter(|rect| rect.contains(x, y))
                        {
                            if let Some(field) = dialog.field.as_mut() {
                                field.scroll_multiline(rect, step);
                            }
                        }
                    }
                }
                Layer::Command => {
                    let command = self.overlays.command.as_mut().unwrap();
                    if self.overlays.command_layout.list.contains(x, y) {
                        command.scroll = (command.scroll - step)
                            .clamp(0.0, self.overlays.command_layout.max_scroll());
                    }
                }
                Layer::Search => {
                    let search = self.overlays.search.as_mut().unwrap();
                    if self.overlays.search_layout.list.contains(x, y) {
                        search.scroll = (search.scroll - step)
                            .clamp(0.0, self.overlays.search_layout.max_scroll());
                    }
                }
                Layer::Menu => {
                    if !self.scroll_assistant_gear_menu(x, y, step) {
                        self.overlays.menu.as_mut().unwrap().scroll_at(x, y, step);
                    }
                }
                Layer::Settings => self.scroll_settings_surface(x, y, step),
                Layer::Wiki => {
                    if self
                        .wiki_suggestions
                        .suggestion
                        .as_mut()
                        .unwrap()
                        .menu
                        .scroll_at(x, y, step)
                    {
                        return true;
                    }
                    continue;
                }
                Layer::AgendaRead => self.agenda_read_popup_scroll(step),
                Layer::Automation => self.automation_wheel(delta),
                Layer::Export
                | Layer::MappedFolder
                | Layer::ImagePreview
                | Layer::TableBorders
                | Layer::TablePicker
                | Layer::ToastDetails => {}
                _ => continue,
            }
            return true;
        }
        false
    }
}

impl App {
    pub(in crate::app) fn overlay_cursor(&self, x: f32, y: f32) -> Option<PCWSTR> {
        use windows::Win32::UI::WindowsAndMessaging::IDC_ARROW;
        match self.top_overlay_layer()? {
            Layer::AgendaRead => {
                if self.agenda_read_popup_frontmost() {
                    use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_HAND, IDC_IBEAM};
                    return Some(match self.sched.inspector_layout.hit(x, y) {
                        Some(crate::ui::agenda::Hit::Panel(
                            crate::ui::agenda::panel::Hit::Field(_),
                        )) => IDC_IBEAM,
                        Some(crate::ui::agenda::Hit::Panel(_)) => IDC_HAND,
                        _ => IDC_ARROW,
                    });
                }
            }
            Layer::Import => {
                if let Some(pending) = self.overlays.global_import.as_ref() {
                    return Some(
                        if matches!(
                            pending.view.hit(self.renderer.viewport(), x, y),
                            crate::ui::import_picker::Hit::Inside
                                | crate::ui::import_picker::Hit::Outside
                        ) {
                            windows::Win32::UI::WindowsAndMessaging::IDC_ARROW
                        } else {
                            windows::Win32::UI::WindowsAndMessaging::IDC_HAND
                        },
                    );
                }
            }
            Layer::Notifications => {
                if self.notification_open() {
                    return Some(if self.notification_layout().hit(x, y).is_some() {
                        windows::Win32::UI::WindowsAndMessaging::IDC_HAND
                    } else {
                        windows::Win32::UI::WindowsAndMessaging::IDC_ARROW
                    });
                }
            }
            Layer::TemplatePicker => {
                if let Some(picker) = self.overlays.template_picker.as_ref() {
                    return Some(
                        if matches!(
                            picker.hit(self.renderer.viewport(), x, y),
                            crate::ui::template_picker::Hit::Blank
                                | crate::ui::template_picker::Hit::Template(_)
                                | crate::ui::template_picker::Hit::Cancel
                        ) {
                            windows::Win32::UI::WindowsAndMessaging::IDC_HAND
                        } else {
                            windows::Win32::UI::WindowsAndMessaging::IDC_ARROW
                        },
                    );
                }
            }
            Layer::ObjectPicker => {
                if let Some(dialog) = self.overlays.object_picker.as_ref() {
                    let layout =
                        crate::ui::object_picker::layout(&dialog.state, self.renderer.viewport());
                    return Some(match layout.hit(x, y) {
                        crate::ui::object_picker::Hit::Query => {
                            windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM
                        }
                        crate::ui::object_picker::Hit::Inside
                        | crate::ui::object_picker::Hit::Backdrop => {
                            windows::Win32::UI::WindowsAndMessaging::IDC_ARROW
                        }
                        _ => windows::Win32::UI::WindowsAndMessaging::IDC_HAND,
                    });
                }
            }
            Layer::Dialog => {
                if let Some(dialog) = self.overlays.dialog.as_ref() {
                    use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_HAND, IDC_IBEAM};
                    let viewport = self.renderer.viewport();
                    if self.drag.is_some_and(|d| {
                        matches!(
                            d.target,
                            DragTarget::DialogFieldScrollbar | DragTarget::DialogNoteScrollbar
                        )
                    }) || dialog.multiline_scrollbar_hit(viewport, x, y)
                        || dialog.note_scrollbar_hit(viewport, x, y)
                    {
                        return Some(IDC_ARROW);
                    }
                    if dialog.note_link_at(viewport, x, y).is_some() {
                        return Some(IDC_HAND);
                    }
                    return Some(match dialog.hit(viewport, x, y) {
                        DialogHit::Field(_) => IDC_IBEAM,
                        DialogHit::Close | DialogHit::Button(_) => IDC_HAND,
                        _ => IDC_ARROW,
                    });
                }
            }
            Layer::Settings => {
                if self.overlays.settings_overlay.is_some() {
                    if self.drag.is_some_and(|d| {
                        matches!(
                            d.target,
                            DragTarget::SettingsNav | DragTarget::SettingsContent
                        )
                    }) || self.prefs.nav_layout.hit(x, y) == Some(settings::NavHit::Scrollbar)
                        || self
                            .settings_content_scrollbar_hotzone()
                            .is_some_and(|r| r.contains(x, y))
                    {
                        return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
                    }
                    if !self.prefs.search.text().is_empty()
                        && self.prefs.content_layout.search_clear_rect.contains(x, y)
                    {
                        return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
                    }
                    if self.prefs.content_layout.search_rect.contains(x, y) {
                        return Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM);
                    }
                    if self
                        .settings_tab()
                        .is_some_and(|(tab, _)| Self::is_cloud_settings(&tab))
                    {
                        return match self.cloud_sync_cursor(x, y) {
                            Some(crate::ui::cloud_sync::Hit::Field(_)) => {
                                Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM)
                            }
                            Some(_) => Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND),
                            None => None,
                        };
                    }
                    let provider = self
                        .settings_tab()
                        .is_some_and(|(tab, section)| Self::is_provider_settings(&tab, &section));
                    let text_hit = if provider {
                        if self
                            .prefs
                            .provider_layout
                            .hit(x, y)
                            .is_some_and(|h| !matches!(h, providers::Hit::Field(_)))
                        {
                            return Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND);
                        }
                        (0..4).any(|i| {
                            self.prefs
                                .provider_layout
                                .field(i)
                                .is_some_and(|r| r.contains(x, y))
                        })
                    } else {
                        self.prefs
                            .content_layout
                            .hit(x, y)
                            .and_then(|i| {
                                let d = app_settings::descriptors().get(i)?;
                                let r = self.prefs.content_layout.control_rect(i)?;
                                Some((d, r))
                            })
                            .is_some_and(|(d, r)| match d.value_type {
                                SettingValueType::Number | SettingValueType::String => !matches!(
                                    d.key.as_str(),
                                    crate::ui::tree_preferences::MODULE_ICONS_KEY
                                        | crate::ui::tree_preferences::HIDDEN_LIBRARIES_KEY
                                        | mochi_core::script_security::TRUSTED_TARGETS_KEY
                                ),
                                SettingValueType::Color => x >= r.left + 34.0,
                                _ => false,
                            })
                    };
                    return if text_hit {
                        Some(windows::Win32::UI::WindowsAndMessaging::IDC_IBEAM)
                    } else {
                        self.window_hover_rect(x, y)
                            .map(|_| windows::Win32::UI::WindowsAndMessaging::IDC_HAND)
                    };
                }
            }
            Layer::MappedFolder | Layer::Export | Layer::Search => {
                return self.specialized_dialog_cursor(x, y)
            }
            Layer::Menu
            | Layer::Command
            | Layer::CommandReview
            | Layer::ImagePreview
            | Layer::TablePicker
            | Layer::TableBorders
            | Layer::Automation
            | Layer::ToastDetails => return Some(IDC_ARROW),
            _ => return None,
        }
        Some(IDC_ARROW)
    }
}

impl App {
    pub(in crate::app) fn overlay_double_click(&mut self, x: f32, y: f32) -> bool {
        match self.top_overlay_layer() {
            Some(Layer::Dialog) => {
                if let Some(dialog) = self.overlays.dialog.as_mut() {
                    let viewport = self.renderer.viewport();
                    if dialog.multiline_scrollbar_hit(viewport, x, y)
                        || dialog.note_scrollbar_hit(viewport, x, y)
                    {
                        return true;
                    }
                    if let DialogHit::Field(idx) = dialog.hit(viewport, x, y) {
                        dialog.focus_field(idx);
                        if dialog.is_multiline_editor() {
                            if let (Some(rect), Some(field)) =
                                (dialog.field_rect(viewport), dialog.field.as_mut())
                            {
                                field.multiline_select(rect, x, y, false);
                                field.buffer.select_word();
                                field.sync_multiline_scroll(rect);
                            }
                        } else if let (Some(left), Some(field)) = (
                            dialog.field_text_left_at(viewport, idx),
                            dialog.field_at_mut(idx),
                        ) {
                            field.click(x - left, false);
                            field.buffer.select_word();
                        }
                        self.focus = Focus::Dialog;
                        self.drag = None;
                    }
                    return true;
                }
            }
            Some(Layer::ObjectPicker) => {
                self.overlays
                    .object_picker
                    .as_mut()
                    .unwrap()
                    .state
                    .query
                    .buffer
                    .select_word();
            }
            Some(Layer::Settings) => {
                self.on_click(x, y);
                if let Some(field) = self.focused_field_mut() {
                    field.buffer.select_word();
                }
            }
            Some(Layer::Wiki) => {
                return self
                    .wiki_suggestions
                    .suggestion
                    .as_ref()
                    .unwrap()
                    .menu
                    .rect
                    .contains(x, y)
            }
            Some(
                Layer::DesktopManager | Layer::BaseDetail | Layer::BaseDateTime | Layer::BaseMenu,
            )
            | None => return false,
            Some(_) => {}
        }
        true
    }
}

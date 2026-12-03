//! 按键事件自当前活动输入作用域向上冒泡，并在模态边界处截断未处理输入。
use super::*;

fn field_paste_is_plain(target: TextTarget, focus: Focus) -> bool {
    target != TextTarget::Focused || !matches!(focus, Focus::AiInput | Focus::TableCell)
}

impl App {
    /// Programmatic key actions do not synthesize a following native WM_CHAR.
    /// Keep native ownership leases only in on_key_down, which the WndProc uses.
    pub(in crate::app) fn dispatch_key_action(
        &mut self,
        hwnd: HWND,
        key: u16,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) -> bool {
        let handled = self.on_key_down(hwnd, key, shift, ctrl, alt);
        self.input_scopes.character_owner = None;
        handled
    }

    /// One native keydown gets one top-to-parent traversal. Modal Pass becomes
    /// Blocked; editor Pass deliberately continues to workspace/window bindings.
    pub fn on_key_down(
        &mut self,
        hwnd: HWND,
        key: u16,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) -> bool {
        self.window_motion.keyboard = true;
        if key == 0x1b && self.status_bar.details.is_none() && self.clear_link_preview() {
            return true;
        }
        self.suppress_alt_char = false;
        self.sync_input_scopes();
        let owner = self.current_input_owner();
        let mut result = KeyResult::Pass;
        let mut handled_scope = None;
        for scope in self.input_scopes.stack.route_snapshot() {
            result = self.scope_key(scope.kind, hwnd, key, shift, ctrl, alt);
            if result == KeyResult::Pass
                && ((scope.kind.modal()
                    && !(scope.kind == ScopeKind::Menu && self.overlays.slash_trigger.is_some()))
                    || (scope.kind == ScopeKind::DesktopManager && self.desktop_manager_modal()))
            {
                result = KeyResult::Blocked;
            }
            if result != KeyResult::Pass {
                handled_scope = Some(scope.kind);
                break;
            }
        }
        let skip_slash_sync =
            handled_scope == Some(ScopeKind::Menu) && matches!(key, 0x26 | 0x28 | 0x1b | 0x0d);
        if self.overlays.slash_trigger.is_some() && !skip_slash_sync {
            self.sync_slash_menu_from_buffer();
        }
        self.sync_input_scopes();
        // TranslateMessage queues WM_CHAR before dispatching this key. Retain
        // its original owner so closing a dialog cannot type into its parent.
        self.input_scopes.character_owner = Some(owner);
        self.suppress_alt_char = alt && result != KeyResult::Pass;
        result != KeyResult::Pass
    }

    fn scope_key(
        &mut self,
        scope: ScopeKind,
        hwnd: HWND,
        key: u16,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) -> KeyResult {
        use ScopeKind::*;
        if !ctrl
            && !alt
            && matches!(scope, Window | Workspace | Editor | Field)
            && self.assistant_gear_key(hwnd, key)
        {
            return KeyResult::Handled;
        }
        let close = key == 0x1b || (alt && key == 0x73);
        let handled = match scope {
            Window => self.window_accelerator(hwnd, key, shift, ctrl, alt),
            Workspace => self.workspace_shortcut(key, shift, ctrl, alt),
            Editor => return self.editor_scope_key(key, shift, ctrl, alt),
            Field => {
                if alt
                    || Self::window_owns_chord(key, shift, ctrl, alt)
                    || matches!(
                        self.focus,
                        Focus::Main | Focus::CanvasText | Focus::Workflow
                    )
                {
                    false
                } else {
                    self.field_scope_key(key, shift, ctrl)
                }
            }
            DesktopManager => self.desktop_manager_key(key, shift, ctrl, alt),
            BaseDetail => {
                if matches!(self.focus, Focus::BaseCell | Focus::BaseDetailBody)
                    && !alt
                    && !Self::window_owns_chord(key, shift, ctrl, alt)
                {
                    let _ = self.field_scope_key(key, shift, ctrl);
                    return KeyResult::Handled;
                }
                if close {
                    let _ = self.commit_active_base_detail_body();
                    if let Some(state) = self.active_base_state_mut() {
                        state.close_popup();
                    }
                }
                true
            }
            BaseDateTime => self.base_date_time_scope_key(key, shift, ctrl),
            BaseMenu => self.base_menu_scope_key(key, ctrl, alt),
            Automation => {
                if alt && key == 0x73 {
                    self.automation_key(0x1b, false);
                    true
                } else {
                    !alt && !ctrl && self.automation_key(key, shift)
                }
            }
            Settings => {
                if key == 0x1b && !alt && !ctrl && !shift {
                    match self.focus {
                        Focus::SettingsField if self.prefs.editing.is_some() => {
                            self.prefs.editing = None;
                            self.focus = Focus::Main;
                            self.invalidate_main();
                            return KeyResult::Handled;
                        }
                        Focus::ProviderField if self.prefs.providers.form.is_some() => {
                            self.prefs.providers.form = None;
                            self.focus = Focus::Main;
                            self.invalidate_main();
                            return KeyResult::Handled;
                        }
                        Focus::SettingsSearch => {
                            if !self.prefs.search.is_empty() {
                                self.prefs.search.clear();
                                self.prefs.scroll = 0.0;
                            }
                            self.focus = Focus::Main;
                            self.invalidate_main();
                            return KeyResult::Handled;
                        }
                        Focus::CloudSyncField => {
                            self.cloud.focus = None;
                            self.focus = Focus::Main;
                            self.invalidate_main();
                            return KeyResult::Handled;
                        }
                        _ => {}
                    }
                }
                if close {
                    self.close_settings();
                    true
                } else if !alt
                    && matches!(
                        self.focus,
                        Focus::SettingsSearch
                            | Focus::SettingsField
                            | Focus::ProviderField
                            | Focus::CloudSyncField
                    )
                {
                    self.field_scope_key(key, shift, ctrl)
                } else {
                    false
                }
            }
            Wiki => !alt && !ctrl && self.wiki_key(key),
            Menu => {
                if self.overlays.slash_trigger.is_some() {
                    if alt && key == 0x73 {
                        self.dismiss_slash_menu_silently();
                        true
                    } else if !alt {
                        let digit_shortcut = !ctrl
                            && !shift
                            && self.slash_query_is_empty()
                            && (0x30..=0x39).contains(&key);
                        if matches!(key, 0x1b | 0x26 | 0x28 | 0x0d) || digit_shortcut {
                            self.menu_key(key, shift, ctrl);
                            true
                        } else {
                            return KeyResult::Pass;
                        }
                    } else {
                        return KeyResult::Pass;
                    }
                } else if alt && key == 0x73 {
                    self.overlays.menu = None;
                    self.overlays.slash_trigger = None;
                    true
                } else if !alt {
                    if !self.field_clipboard_key(key, shift, ctrl) {
                        self.menu_key(key, shift, ctrl);
                    }
                    true
                } else {
                    false
                }
            }
            TablePicker => {
                if close {
                    self.overlays.table_picker = None;
                } else if !ctrl && !alt {
                    let picker = self.overlays.table_picker.as_mut().unwrap();
                    match key {
                        0x0d => {
                            let (rows, cols) = (picker.rows, picker.cols);
                            self.overlays.table_picker = None;
                            self.insert_editor_table(rows, cols);
                        }
                        0x25 => picker.cols = picker.cols.saturating_sub(1).max(1),
                        0x27 => picker.cols = (picker.cols + 1).min(10),
                        0x26 => picker.rows = picker.rows.saturating_sub(1).max(1),
                        0x28 => picker.rows = (picker.rows + 1).min(10),
                        _ => {}
                    }
                }
                true
            }
            TableBorders => {
                if close {
                    self.overlays.table_borders_popup = None;
                    self.invalidate_main();
                } else if !ctrl && !alt && key == 0x0d {
                    self.apply_table_borders_popup();
                }
                true
            }
            ImagePreview => {
                if close {
                    self.overlays.image_preview = None;
                }
                true
            }
            Search | Command => {
                if alt && key == 0x73 {
                    if scope == Search {
                        self.close_search();
                    } else {
                        self.close_command();
                    }
                    true
                } else if scope == Search
                    && self.focus == Focus::Search
                    && ctrl
                    && !shift
                    && !alt
                    && key == 0x53
                {
                    self.save_current_search();
                    true
                } else if scope == Search
                    && self.focus == Focus::Search
                    && !ctrl
                    && !shift
                    && !alt
                    && key == 0x70
                {
                    if let Some(search) = self.overlays.search.as_mut() {
                        search.syntax_help_open = !search.syntax_help_open;
                    }
                    true
                } else if scope == Search && !alt && !ctrl && !shift {
                    let empty_query = self
                        .overlays
                        .search
                        .as_ref()
                        .is_some_and(|search| search.trimmed_query().is_empty());
                    if empty_query {
                        match key {
                            0x26 | 0x28 => {
                                let list_height = self.overlays.search_layout.list.height();
                                let max_scroll = self.overlays.search_layout.max_scroll();
                                let moved = self.overlays.search.as_mut().is_some_and(|search| {
                                    let moved = search.move_empty_selection(if key == 0x28 {
                                        1
                                    } else {
                                        -1
                                    });
                                    if moved {
                                        search
                                            .keep_empty_selection_visible(list_height, max_scroll);
                                    }
                                    moved
                                });
                                if moved {
                                    true
                                } else {
                                    self.focus = Focus::Search;
                                    self.field_scope_key(key, shift, ctrl)
                                }
                            }
                            0x0d => {
                                let item =
                                    self.overlays.search.as_ref().and_then(|search| {
                                        search.empty_item_at(search.empty_selected)
                                    });
                                if let Some(item) = item {
                                    self.activate_empty_search_item(item);
                                    true
                                } else {
                                    self.focus = Focus::Search;
                                    self.field_scope_key(key, shift, ctrl)
                                }
                            }
                            _ => {
                                self.focus = Focus::Search;
                                self.field_scope_key(key, shift, ctrl)
                            }
                        }
                    } else {
                        self.focus = Focus::Search;
                        self.field_scope_key(key, shift, ctrl)
                    }
                } else if !alt {
                    self.focus = if scope == Search {
                        Focus::Search
                    } else {
                        Focus::Command
                    };
                    self.field_scope_key(key, shift, ctrl)
                } else {
                    false
                }
            }
            Dialog | MappedFolder => {
                if alt && key != 0x73 {
                    false
                } else {
                    let key = if alt { 0x1b } else { key };
                    self.focus = Focus::Dialog;
                    if self.field_clipboard_key(key, shift, ctrl) {
                        true
                    } else {
                        match scope {
                            Dialog => self.dialog_scope_key(key, shift, ctrl),
                            _ => self.mapped_folder_scope_key(key, shift, ctrl),
                        }
                    }
                }
            }
            Export => {
                let action = if alt && key == 0x73 {
                    Some(crate::ui::export_dialog::Action::Cancel)
                } else if !alt && !ctrl {
                    self.overlays
                        .export_form
                        .as_mut()
                        .and_then(|form| form.key(key, shift))
                } else {
                    None
                };
                self.export_form_action(action);
                true
            }
            TemplatePicker => {
                if close {
                    self.overlays.template_picker = None;
                } else if !alt && !ctrl && key == 9 {
                    let viewport = self.renderer.viewport();
                    self.overlays
                        .template_picker
                        .as_mut()
                        .unwrap()
                        .navigate(viewport, shift);
                } else if !alt && !ctrl && matches!(key, 0x0d | 0x20) {
                    if let Some(hit) = self
                        .overlays
                        .template_picker
                        .as_ref()
                        .and_then(|picker| picker.focused)
                    {
                        self.activate_template_picker(hit);
                    }
                }
                true
            }
            CommandReview => {
                if alt && key == 0x73 {
                    self.commands.review = None;
                    true
                } else {
                    !alt && self.command_review_key(key, ctrl)
                }
            }
            Notifications => {
                if alt && key == 0x73 {
                    self.close_notifications();
                    true
                } else {
                    !alt && !ctrl && self.notification_key(key, shift, ctrl)
                }
            }
            ObjectPicker => {
                if alt && key == 0x73 {
                    self.finish_object_picker(None);
                    true
                } else {
                    !alt && (self.field_clipboard_key(key, shift, ctrl)
                        || self.object_picker_key(key, shift, ctrl))
                }
            }
            AgendaRead => {
                if close {
                    self.agenda_read_popup_key(0x1b, shift, ctrl)
                } else if !alt {
                    self.field_clipboard_key(key, shift, ctrl)
                        || self.agenda_read_popup_key(key, shift, ctrl)
                } else {
                    false
                }
            }
            Import => self.import_picker_key(key, shift, ctrl, alt),
            ToastDetails => {
                let action = if close {
                    Some(crate::ui::toast_details::Hit::Close)
                } else if !alt {
                    let viewport = self.renderer.viewport();
                    self.status_bar
                        .details
                        .as_mut()
                        .and_then(|details| details.key(viewport, key, shift, ctrl))
                } else {
                    None
                };
                if let Some(action) = action {
                    self.toast_details_action(action);
                }
                true
            }
        };
        handled.into()
    }

    fn base_date_time_scope_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        let (handled, document_changed) = match self.active_base_state_mut() {
            Some(state) => {
                let handled = state.date_time_key(key, shift, ctrl);
                let changed_on_confirm = key == 0x0d && handled && state.has_unsaved_changes();
                (handled, changed_on_confirm)
            }
            None => (false, false),
        };
        if document_changed {
            self.after_active_base_mutation();
            self.sync_state();
        }
        handled
    }

    fn field_clipboard_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        let target = self.input_text_target();
        let table_cell_active = target == TextTarget::Focused && self.focus == Focus::TableCell;
        if table_cell_active
            && ctrl
            && !shift
            && matches!(key, 0x43 | 0x58)
            && self
                .table_editing
                .as_ref()
                .is_some_and(|e| e.multi_range.is_some())
        {
            return self.copy_table_multi_range(key == 0x58);
        }
        if ctrl && matches!(key, 0x5a | 0x59) {
            if table_cell_active && self.undo_table_multi_range(key == 0x59 || shift) {
                return true;
            }
            if let Some(field) = self.focused_field_mut() {
                if key == 0x59 || shift {
                    field.buffer.redo();
                } else {
                    field.buffer.undo();
                }
                self.after_field_edit();
                return true;
            }
        }
        if !ctrl || self.focused_field_mut().is_none() {
            return false;
        }
        match (key, shift) {
            (0x43, false) | (0x58, false) => {
                let cut = key == 0x58;
                if target != TextTarget::Focused {
                    self.clipboard_copy_focused_field(cut);
                } else {
                    self.clipboard_copy(cut);
                }
                true
            }
            (0x56, true) => {
                self.clipboard_paste_mode(true);
                true
            }
            (0x56, false) => {
                self.clipboard_paste_mode(field_paste_is_plain(target, self.focus));
                true
            }
            _ => false,
        }
    }

    fn field_scope_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if self.input_text_target() == TextTarget::Focused
            && self.focus == Focus::TableCell
            && self.handle_table_multi_range_key(key, shift, ctrl)
        {
            return true;
        }
        if self.field_clipboard_key(key, shift, ctrl) {
            return true;
        }
        self.edit_focused_key(key, shift, ctrl)
    }

    fn window_owns_chord(key: u16, shift: bool, ctrl: bool, alt: bool) -> bool {
        use crate::ui::shortcuts::{Chord, Mapping};
        !matches!(
            crate::ui::shortcuts::translate(Chord {
                key,
                ctrl,
                alt,
                shift
            }),
            Mapping::Unchanged
        )
    }

    fn editor_scope_key(&mut self, key: u16, shift: bool, ctrl: bool, alt: bool) -> KeyResult {
        if alt && !ctrl && matches!(key, 0x26 | 0x28) && self.mindmap_input_active() {
            return KeyResult::from(self.mindmap_move_sibling(if key == 0x26 { -1 } else { 1 }));
        }
        if alt {
            return KeyResult::Pass;
        }
        if self.focus == Focus::Main && self.stream_preview_active() {
            if key == 0x1b {
                self.document_stream.session = None;
            }
            return KeyResult::Blocked;
        }
        if key == 0x1b
            && (self.cancel_navigation_library_drag()
                || self.cancel_sidebar_tree_drag()
                || self.cancel_mindmap_reparent_drag()
                || self.clear_image_ocr_highlight())
        {
            return KeyResult::Handled;
        }
        if key == 0x1b && self.document_scripts.pending() {
            self.cancel_document_script();
            return KeyResult::Handled;
        }
        if self.mindmap_key(key, shift, ctrl)
            || self.presentation_key(key, shift, ctrl)
            || self.canvas_key(key, shift, ctrl)
            || self.interactive_key(key, shift, ctrl)
        {
            return KeyResult::Handled;
        }
        if self.workflows_active() && matches!(self.focus, Focus::Workflow | Focus::Main) {
            if self.field_clipboard_key(key, shift, ctrl) || self.workflows_key(key, shift, ctrl) {
                return KeyResult::Handled;
            }
            return if ctrl {
                KeyResult::Blocked
            } else {
                KeyResult::Pass
            };
        }
        if self.focus != Focus::Main {
            return KeyResult::Pass;
        }
        // Ctrl+Tab is tab navigation, never indentation. Both the old and the
        // remapped chord must reach the window's configurable binding table.
        if Self::window_owns_chord(key, shift, ctrl, alt) {
            return KeyResult::Pass;
        }
        if !ctrl && self.marketplace_key(key, shift) {
            return KeyResult::Handled;
        }
        if ctrl && key == 0x0d && self.on_shortcut(HWND(self.hwnd_raw as *mut _), key, shift, ctrl)
        {
            return KeyResult::Handled;
        }
        // Document undo/redo is a configurable window command, unlike field undo.
        if ctrl && matches!(key, 0x5a | 0x59) {
            return KeyResult::Pass;
        }
        self.edit_focused_key(key, shift, ctrl).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app(name: &str) -> (tempfile::TempDir, PathBuf, App) {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::Builder::new()
            .prefix(&format!("mochi-key-routing-{name}-"))
            .tempdir()
            .unwrap();
        let root = root_dir.path().to_path_buf();
        let app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        (root_dir, root, app)
    }

    #[test]
    fn ctrl_v_keeps_plain_paste_for_fields_and_enables_ai_and_table_cell_rich_paste() {
        assert!(!field_paste_is_plain(TextTarget::Focused, Focus::AiInput));
        assert!(!field_paste_is_plain(TextTarget::Focused, Focus::TableCell));
        assert!(field_paste_is_plain(TextTarget::Focused, Focus::Search));
        assert!(field_paste_is_plain(TextTarget::Menu, Focus::AiInput));
        assert!(field_paste_is_plain(TextTarget::Menu, Focus::TableCell));
        assert!(field_paste_is_plain(
            TextTarget::ObjectPicker,
            Focus::TableCell
        ));
    }

    #[test]
    fn table_cell_rich_url_paste_and_multi_range_clear_work_without_leaking_through_menu() {
        let (_temp_dir, root, mut app) = test_app("table-menu");
        {
            app.shell.open_workspace(&root, || {}).unwrap();
            let note = root.join("table.md");
            std::fs::write(&note, "| A | B |\n| --- | --- |\n| 文档 | 待办 |\n").unwrap();
            assert!(app.shell.open_file(&note));
            app.state.view = WorkspaceView::Editor;
            app.sync_state();
            app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            let cells = app.doc.table_cells(
                app.editor_area,
                app.shell.active().unwrap().buffer().unwrap().text(),
                app.shell.active_scroll(),
            );
            app.begin_table_cell(cells[2].clone(), cells[2].rect.left + 12.0);
            app.table_editing.as_mut().unwrap().multi_range = Some(((1, 0), (1, 1)));
            app.table_editing.as_mut().unwrap().multi_rects = vec![cells[2].rect, cells[3].rect];
            app.table_editing
                .as_mut()
                .unwrap()
                .field
                .buffer
                .select_all();

            // Rich URL paste over selected cell text wraps as Markdown link and clears multi_range
            assert!(app.clipboard_paste_mode_with(
                false,
                || Some("https://mochi.local/spec".into()),
                || None,
                || Ok(None),
                || Ok(None),
            ));
            let edit = app.table_editing.as_ref().unwrap();
            assert_eq!(edit.multi_range, None);
            assert!(edit.multi_rects.is_empty());
            assert_eq!(edit.field.text(), "[文档](https://mochi.local/spec)");

            // Opening a searchable Menu over Focus::TableCell routes paste & copy to Menu search, NOT TableCell
            app.overlays.menu = Some(Menu::open_searchable(
                vec![MenuItem::new("项", MenuAction::Refresh)],
                40.0,
                40.0,
                Rect::new(0.0, 0.0, 800.0, 600.0),
                "搜索",
            ));
            assert!(app.clipboard_paste_mode_with(
                false,
                || Some("#FF5500\nextra".into()),
                || Some("<strong>bold</strong>".into()),
                || Ok(None),
                || Ok(None),
            ));
            assert_eq!(
                app.overlays
                    .menu
                    .as_mut()
                    .unwrap()
                    .search_mut()
                    .unwrap()
                    .text(),
                "#FF5500 extra"
            );
            assert_eq!(
                app.table_editing.as_ref().unwrap().field.text(),
                "[文档](https://mochi.local/spec)"
            );
            app.overlays
                .menu
                .as_mut()
                .unwrap()
                .search_mut()
                .unwrap()
                .select_all();
            let mut copied = String::new();
            assert!(app.clipboard_copy_formatted_with(true, |plain, html| {
                copied = plain.to_owned();
                assert!(html.is_none());
                true
            }));
            assert_eq!(copied, "#FF5500 extra");
            assert_eq!(
                app.overlays
                    .menu
                    .as_mut()
                    .unwrap()
                    .search_mut()
                    .unwrap()
                    .text(),
                ""
            );
            assert_eq!(
                app.table_editing.as_ref().unwrap().field.text(),
                "[文档](https://mochi.local/spec)"
            );
        }
        drop(app);
    }

    #[test]
    fn settings_escape_cancels_active_input_before_closing_modal() {
        let (_temp_dir, _root, mut app) = test_app("settings-esc");
        {
            app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
            app.open_settings("general");
            app.paint(HWND::default()).unwrap();
            assert!(app.overlays.settings_overlay.is_some());

            // 1. SettingsField: Esc discards un-committed draft without closing Settings
            let idx = app_settings::descriptors()
                .iter()
                .position(|d| d.key == "general.toastDuration")
                .unwrap();
            let original = app.app_settings.read(&app_settings::descriptors()[idx]);
            let mut field = TextField::new("");
            field.set_text("9999");
            app.prefs.editing = Some(EditingField { index: idx, field });
            app.focus = Focus::SettingsField;

            assert!(app.on_key_down(HWND::default(), 0x1b, false, false, false));
            assert!(
                app.overlays.settings_overlay.is_some(),
                "Settings must remain open"
            );
            assert!(app.prefs.editing.is_none(), "Active field edit must cancel");
            assert_eq!(
                app.app_settings.read(&app_settings::descriptors()[idx]),
                original,
                "Cancelled edit must not overwrite saved setting"
            );

            // 2. ProviderField: Esc cancels provider form without closing Settings
            app.prefs.providers.form = Some(providers::Form::new(Default::default()));
            app.focus = Focus::ProviderField;
            assert!(app.on_key_down(HWND::default(), 0x1b, false, false, false));
            assert!(app.overlays.settings_overlay.is_some());
            assert!(app.prefs.providers.form.is_none());

            // 3. SettingsSearch: Esc clears & exits search first, second Esc closes Settings
            app.prefs.search.set_text("theme");
            app.focus = Focus::SettingsSearch;
            assert!(app.on_key_down(HWND::default(), 0x1b, false, false, false));
            assert!(app.overlays.settings_overlay.is_some());
            assert_eq!(app.prefs.search.text(), "");
            assert_eq!(app.focus, Focus::Main);

            assert!(app.on_key_down(HWND::default(), 0x1b, false, false, false));
            assert!(app.overlays.settings_overlay.is_none());
        }
        drop(app);
    }

    #[test]
    fn secondary_multiline_editors_preserve_newlines_on_paste() {
        let (_temp_dir, root, mut app) = test_app("multiline-paste");
        {
            app.shell.open_workspace(&root, || {}).unwrap();

            // InboxEdit preserves newlines
            let item = mochi_core::capture::CaptureItem {
                id: "cap-1".into(),
                content: "原始".into(),
                created_at: 1,
                updated_at: 1,
                source: "quick-capture".into(),
                status: "inbox".into(),
                archived_path: None,
                archived_at: None,
                web_clip: None,
            };
            app.views.inbox.start_edit(&item);
            app.views.inbox.editing.as_mut().unwrap().1.select_all();
            app.focus = Focus::InboxEdit;
            assert!(app.insert_clipboard_content("第一行\r\n第二行\n第三行", true));
            assert_eq!(
                app.views.inbox.editing.as_ref().unwrap().1.text(),
                "第一行\n第二行\n第三行"
            );

            // AgentSource preserves newlines and marks dirty
            let agent_file = root.join("SKILL.md");
            std::fs::write(&agent_file, "init").unwrap();
            app.open_agent_source(&agent_file.to_string_lossy());
            app.agent.source_editor.as_mut().unwrap().field.select_all();
            assert!(app.insert_clipboard_content("line1\nline2", true));
            assert_eq!(
                app.agent.source_editor.as_ref().unwrap().field.text(),
                "line1\nline2"
            );
            assert!(app.agent.source_editor.as_ref().unwrap().dirty);

            // Workflow parameter field preserves newlines when not searching, flattens when searching
            app.workflows.view.searching = false;
            app.workflows.view.editor = Some(crate::ui::workflows::Editor::Parameter);
            app.workflows.view.field.clear();
            app.focus = Focus::Workflow;
            assert!(app.insert_clipboard_content("step1\nstep2", true));
            assert_eq!(app.workflows.view.field.text(), "step1\nstep2");

            app.workflows.view.searching = true;
            app.workflows.view.search.clear();
            assert!(app.insert_clipboard_content("q1\nq2", true));
            assert_eq!(app.workflows.view.search.text(), "q1 q2");
        }
        drop(app);
    }
}

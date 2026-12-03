use super::*;

fn with_code_app(test: impl FnOnce(&mut App, &str)) {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let source = format!("```text\n{}\n```", "0123456789".repeat(600));
    let path = workspace.join("code.md");
    std::fs::write(&path, &source).unwrap();
    {
        let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
        let mut app = App::with_settings(settings).unwrap();
        app.shell.open_workspace(&workspace, || {}).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.focus = Focus::Main;
        app.editor_engaged = true;
        app.doc.set_code_document(&path);

        let overflow = app_settings::descriptor("code.overflow").unwrap();
        app.app_settings
            .write(overflow, &SettingValue::Text("scroll".into()));
        app.apply_setting_side_effects("code.overflow");

        app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        assert_eq!(app.content(), MainContent::Document);
        assert_eq!(
            app.doc
                .code_scrollbars(app.editor_area, app.shell.active_scroll())
                .len(),
            1
        );
        test(&mut app, &source);
    }
}

fn code_track(app: &App) -> (usize, Rect, Rect, f32) {
    app.doc
        .code_scrollbars(app.editor_area, app.shell.active_scroll())
        .into_iter()
        .next()
        .expect("the long code row should have a horizontal scrollbar")
}

fn code_body_y(track: Rect) -> f32 {
    let preferences = crate::ui::editor_preferences::current();
    track.top - preferences.code_padding - TextStyle::DocumentMono.line_height() / 2.0 - 4.0
}

#[test]
fn code_title_edits_in_the_header_with_ime_clipboard_and_one_undo() {
    with_code_app(|app, source| {
        let header = app
            .doc
            .code_header_rect(app.editor_area, app.shell.active_scroll(), 0)
            .unwrap();
        let rect = code_blocks::title_rect(header);
        app.on_click(rect.left + 12.0, (rect.top + rect.bottom) / 2.0);
        assert_eq!(app.focus, Focus::CodeTitle);
        assert!(app.overlays.dialog.is_none());
        app.on_ime_start();
        app.on_ime_composition("代码标题", "代码标题".len());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        app.on_ime_commit("代码标题");
        assert!(app.insert_clipboard_content("\n示例", false));
        assert!(app.on_edit_key(13, false, false));
        assert!(app.code_title_editing.is_none());
        let buffer = app.shell.active_buffer_mut().unwrap();
        let start = buffer.text().find("```text").unwrap();
        assert_eq!(
            code_blocks::metadata(buffer.text(), start).1.title,
            "代码标题 示例"
        );
        assert!(buffer.text().ends_with(source));
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
    });
}

#[test]
fn code_title_escape_rejects_a_late_ime_commit() {
    with_code_app(|app, source| {
        app.begin_code_title_edit(0, 0.0);
        assert!(app.insert_clipboard_content("取消的标题", false));
        app.on_ime_start();
        app.on_ime_composition("未提交", "未提交".len());
        assert!(app.on_edit_key(27, false, false));
        app.on_ime_commit("未提交");
        assert!(app.code_title_editing.is_none());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
    });
}

#[test]
fn code_title_commits_on_outside_click_and_document_scroll() {
    with_code_app(|app, _| {
        app.begin_code_title_edit(0, 0.0);
        app.code_title_editing
            .as_mut()
            .unwrap()
            .field
            .set_text("点击提交");
        app.on_click(app.editor_area.left + 2.0, app.editor_area.bottom - 8.0);
        assert!(app.code_title_editing.is_none());
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        let start = buffer.text().find("```text").unwrap();
        assert_eq!(
            code_blocks::metadata(buffer.text(), start).1.title,
            "点击提交"
        );
        app.begin_code_title_edit(start, 0.0);
        app.code_title_editing
            .as_mut()
            .unwrap()
            .field
            .set_text("滚轮提交");
        app.on_wheel(
            app.editor_area.left + 100.0,
            app.editor_area.top + 100.0,
            -120,
        );
        assert!(app.code_title_editing.is_none());
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        let start = buffer.text().find("```text").unwrap();
        assert_eq!(
            code_blocks::metadata(buffer.text(), start).1.title,
            "滚轮提交"
        );
    });
}

#[test]
fn code_title_does_not_overwrite_a_fence_after_external_source_changes() {
    with_code_app(|app, source| {
        app.begin_code_title_edit(0, 0.0);
        app.code_title_editing
            .as_mut()
            .unwrap()
            .field
            .set_text("过期标题");
        let buffer = app.shell.active_buffer_mut().unwrap();
        buffer.set_cursor(0, false);
        buffer.insert("前文\n");
        app.sync_input_scopes();
        assert!(app.code_title_editing.is_none());
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            format!("前文\n{source}")
        );
    });
}

#[test]
fn code_title_commits_to_its_own_tab_when_the_active_file_changes() {
    with_code_app(|app, _| {
        let first_path = app.active_file_path().unwrap();
        app.begin_code_title_edit(0, 0.0);
        app.code_title_editing
            .as_mut()
            .unwrap()
            .field
            .set_text("原文档标题");
        let second_path = first_path.with_file_name("second.md");
        let second = "```rust\nfn main() {}\n```";
        std::fs::write(&second_path, second).unwrap();
        assert!(app.shell.open_file(&second_path));
        app.sync_input_scopes();
        assert!(app.code_title_editing.is_none());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), second);
        let first = app
            .shell
            .tabs()
            .iter()
            .find(|tab| tab.path() == Some(first_path.as_path()))
            .unwrap()
            .buffer()
            .unwrap();
        let start = first.text().find("```text").unwrap();
        assert_eq!(
            code_blocks::metadata(first.text(), start).1.title,
            "原文档标题"
        );
    });
}

#[test]
fn code_language_picker_checks_current_language_and_search_enter_selects() {
    with_code_app(|app, _| {
        app.open_code_language_menu(0);
        let menu = app.overlays.menu.as_ref().unwrap();
        let selected = menu.hover.unwrap();
        assert_eq!(menu.items[selected].label, "text");
        assert!(menu.items[selected].checked);
        let viewport = app.renderer.viewport();
        assert!(menu.rect.left >= viewport.left && menu.rect.right <= viewport.right);
        assert!(menu.rect.top >= viewport.top && menu.rect.bottom <= viewport.bottom);
        assert!(app.on_edit_key(40, false, false));
        assert_ne!(app.overlays.menu.as_ref().unwrap().hover, Some(selected));
        for ch in "rust".chars() {
            assert!(app.on_char(ch));
        }
        assert!(app.on_edit_key(13, false, false));
        assert!(app.overlays.menu.is_none());
        assert!(app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .starts_with("```rust\n"));
    });
}

#[test]
fn code_language_remains_clickable_when_titles_are_hidden() {
    with_code_app(|app, _| {
        let descriptor = app_settings::descriptor("code.showTitle").unwrap();
        app.app_settings
            .write(descriptor, &SettingValue::Bool(true));
        let padding = app_settings::descriptor("code.padding").unwrap();
        app.app_settings.write(padding, &SettingValue::Number(64.0));
        app.apply_setting_side_effects("code.padding");
        app.paint(HWND::default()).unwrap();
        let header = app
            .doc
            .code_header_rect(app.editor_area, app.shell.active_scroll(), 0)
            .unwrap();
        assert_eq!(header.height(), crate::ui::document::code_header_height());
        assert!(
            app.doc
                .code_header_at(
                    app.editor_area,
                    app.shell.active_scroll(),
                    header.right - 20.0,
                    header.bottom + 4.0
                )
                .is_none(),
            "body padding must not become a header control"
        );
        app.app_settings
            .write(descriptor, &SettingValue::Bool(false));
        app.apply_setting_side_effects("code.showTitle");
        app.paint(HWND::default()).unwrap();
        let header = app
            .doc
            .code_header_rect(app.editor_area, app.shell.active_scroll(), 0)
            .unwrap();
        assert_eq!(header.height(), 64.0);
        let rect = code_blocks::language_rect(header);
        app.on_click(
            (rect.left + rect.right) / 2.0,
            (rect.top + rect.bottom) / 2.0,
        );
        assert!(app.overlays.menu.is_some());
        assert!(app.code_title_editing.is_none());
    });
}

fn scroll_offset(app: &App) -> f32 {
    let (_, track, thumb, max) = code_track(app);
    ((thumb.left - track.left) / (track.width() - thumb.width()).max(1.0) * max).clamp(0.0, max)
}

#[test]
fn mouse_up_samples_the_final_scrollbar_and_code_selection_coordinates() {
    with_code_app(|app, source| {
        let (start, track, _, max) = code_track(app);
        let track_y = (track.top + track.bottom) / 2.0;
        app.on_click(track.left + 1.0, track_y);
        assert_eq!(
            app.drag.map(|drag| drag.target),
            Some(DragTarget::EditorCode)
        );
        app.end_drag_at(track.right - 1.0, track_y);
        assert!(app.drag.is_none());
        assert!(app.editor_pointer.code_drag.is_none());
        assert!(
            scroll_offset(app) > max * 0.9,
            "mouse-up should move the thumb to its final x"
        );

        app.doc.set_code_scroll(start, 0.0);
        let (_, track, _, _) = code_track(app);
        let body_y = code_body_y(track);
        let body_x = track.left + 72.0;
        app.on_click(body_x, body_y);
        assert_eq!(
            app.drag.map(|drag| drag.target),
            Some(DragTarget::EditorSelect)
        );
        let anchor = app.shell.active().unwrap().buffer().unwrap().cursor();
        app.end_drag_at(track.right - 10.0, body_y);
        assert!(app.editor_pointer.select_pointer.is_none());
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert!(
            buffer.cursor() > anchor,
            "release coordinates extend the code selection"
        );
        assert_eq!(buffer.selection().0, anchor);
        assert_eq!(buffer.text(), source, "selecting code must not edit it");
        assert!(app.drag.is_none());
    });
}

#[test]
fn selection_timer_keeps_scrolling_at_both_code_viewport_edges() {
    with_code_app(|app, source| {
        let (_, track, _, _) = code_track(app);
        let body_y = code_body_y(track);
        app.on_click(track.left + 72.0, body_y);
        assert_eq!(
            app.drag.map(|drag| drag.target),
            Some(DragTarget::EditorSelect)
        );
        let anchor = app.shell.active().unwrap().buffer().unwrap().cursor();

        let right_edge = track.right + 35.0;
        app.on_mouse_move(right_edge, body_y);
        let initial_offset = scroll_offset(app);
        for _ in 0..4 {
            assert!(app
                .take_timer_requests()
                .iter()
                .any(|(id, _)| *id == platform::TIMER_EDITOR_SELECTION));
            app.on_timer(HWND::default(), platform::TIMER_EDITOR_SELECTION);
        }
        let right_offset = scroll_offset(app);
        let right_cursor = app.shell.active().unwrap().buffer().unwrap().cursor();
        assert!(right_offset > initial_offset + 20.0);
        assert!(right_cursor > anchor);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().selection().0,
            anchor
        );

        app.on_mouse_move(track.left - 35.0, body_y);
        app.on_timer(HWND::default(), platform::TIMER_EDITOR_SELECTION);
        assert!(
            scroll_offset(app) < right_offset,
            "the left edge should scroll back"
        );
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert!(buffer.cursor() < right_cursor);
        assert_eq!(
            buffer.selection().0,
            anchor,
            "edge autoscroll must preserve its anchor"
        );
        assert_eq!(buffer.text(), source);
        assert!(app
            .drag
            .is_some_and(|drag| drag.target == DragTarget::EditorSelect));
    });
}

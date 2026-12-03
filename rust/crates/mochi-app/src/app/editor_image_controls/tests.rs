use super::*;

const MARKER: &str = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";

#[test]
fn four_corner_resize_projects_both_axes_and_respects_content_width() {
    let image = Rect::from_size(30.0, 60.0, 200.0, 100.0);
    for (corner, delta) in [
        (Corner::TopLeft, (-40.0, -20.0)),
        (Corner::TopRight, (40.0, -20.0)),
        (Corner::BottomLeft, (-40.0, 20.0)),
        (Corner::BottomRight, (40.0, 20.0)),
    ] {
        assert_eq!(resized_width(image, corner, delta, 500.0), 240.0);
    }
    assert_eq!(
        resized_width(image, Corner::BottomRight, (0.0, 50.0), 500.0),
        220.0
    );
    assert_eq!(
        resized_width(image, Corner::BottomRight, (1000.0, 1000.0), 300.0),
        300.0
    );
    assert_eq!(
        resized_width(image, Corner::BottomRight, (-1000.0, -1000.0), 500.0),
        48.0
    );
    assert_eq!(
        resized_width(image, Corner::BottomRight, (-1000.0, -1000.0), 32.0),
        32.0
    );
}

#[test]
fn atomic_image_selection_includes_crlf_without_selecting_neighbor_text() {
    let source = "前文\r\n![示意图](./assets/原图.png)\r\n后文";
    let start = source.find("![").unwrap();
    let parsed = crate::ui::document::parse_ranged(source);
    let mut buffer = TextBuffer::new(source);
    assert!(select_image(&mut buffer, &parsed, start));
    assert_eq!(buffer.selected_text(), "![示意图](./assets/原图.png)\r\n");
    assert_eq!(buffer.text(), source);
    assert!(!buffer.dirty());
    assert!(!buffer.undo());
}

#[test]
fn moving_image_down_keeps_raw_attributes_and_has_one_undo() {
    let image =
        "<img src=\"./assets/猫.png\" alt=\"猫 &amp; 狗\" width=\"50%\" data-original=\"kept\">";
    let source = format!("前文\r\n{image}\r\n后文");
    let mut buffer = TextBuffer::new(&source);
    let start = source.find("<img").unwrap();
    assert!(move_image(&mut buffer, start, source.len()));
    assert_eq!(buffer.text(), format!("前文\r\n后文\r\n{image}\r\n"));
    assert_eq!(buffer.selected_text(), format!("{image}\r\n"));
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
    assert!(!buffer.undo());
    assert!(buffer.redo());
    assert_eq!(buffer.text(), format!("前文\r\n后文\r\n{image}\r\n"));
}

#[test]
fn moving_final_image_up_supplies_required_newline_and_restores_exact_eof_on_undo() {
    let source = "第一段\n第二段\n![原图](./assets/photo.jpg)";
    let mut buffer = TextBuffer::new(source);
    let start = source.find("![").unwrap();
    assert!(move_image(&mut buffer, start, 0));
    assert_eq!(
        buffer.text(),
        "![原图](./assets/photo.jpg)\n第一段\n第二段\n"
    );
    assert_eq!(buffer.selected_text(), "![原图](./assets/photo.jpg)\n");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
    assert!(!buffer.undo());
}

#[test]
fn moving_image_keeps_its_stable_marker_attached() {
    let source = format!("上文\n{MARKER}\n![标记图片](./assets/a.png)\n下文\n");
    let mut buffer = TextBuffer::new(&source);
    let start = source.find("![").unwrap();
    assert!(move_image(&mut buffer, start, 0));
    assert_eq!(
        buffer.text(),
        format!("{MARKER}\n![标记图片](./assets/a.png)\n上文\n下文\n")
    );
    let moved = buffer.selection().0;
    assert_eq!(
        crate::ui::block_markers::stable_id_before(buffer.text(), moved),
        Some("block_00000000-0000-4000-8000-000000000001".into())
    );
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
}

#[test]
fn move_rejects_own_position_and_code_or_container_interiors() {
    let source = "![图](a.png)\n\n```rust\nlet x = 1;\n```\n\n:::mochi-highlight title=\"panel\"\n内容\n:::\n";
    let mut buffer = TextBuffer::new(source);
    for target in [
        0,
        source.find("```rust").unwrap(),
        source.find("let x").unwrap(),
        source.find("内容").unwrap(),
    ] {
        assert!(!move_image(&mut buffer, 0, target));
        assert_eq!(buffer.text(), source);
        assert!(!buffer.undo());
    }
    let nested = ":::mochi-highlight title=\"panel\"\n![图](a.png)\n:::\n后文";
    let mut buffer = TextBuffer::new(nested);
    assert!(!move_image(
        &mut buffer,
        nested.find("![").unwrap(),
        nested.len()
    ));
    assert_eq!(buffer.text(), nested);
}

#[test]
fn moving_two_adjacent_images_changes_order_without_touching_links() {
    let source = "![甲](./assets/a.png)\n![乙](https://example.test/b.png)\n正文";
    let mut buffer = TextBuffer::new(source);
    let first = source.find("![甲]").unwrap();
    let paragraph = source.find("正文").unwrap();
    assert!(move_image(&mut buffer, first, paragraph));
    assert_eq!(
        buffer.text(),
        "![乙](https://example.test/b.png)\n![甲](./assets/a.png)\n正文"
    );
    assert_eq!(buffer.selected_text(), "![甲](./assets/a.png)\n");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
}

#[test]
fn image_hit_rect_and_drop_targets_use_the_rendered_document() {
    let source = "前文\n<img src=\"missing.png\" width=\"120\">\n后文";
    let start = source.find("<img").unwrap();
    let area = Rect::from_size(60.0, 80.0, 700.0, 600.0);
    let mut doc = DocPane::default();
    doc.ensure(area, Some(0), Some(source), None);
    let rect = doc.image_rect(area, 0.0, start).unwrap();
    assert_eq!(rect.width(), 120.0);
    assert_eq!(
        doc.image_at(area, 0.0, rect.left + 10.0, rect.top + 10.0),
        Some(start)
    );
    assert_eq!(
        doc.image_at(area, 0.0, rect.right + 20.0, rect.top + 10.0),
        None
    );
    assert_eq!(doc.image_drop_target(area, 0.0, area.top).unwrap().0, 0);
    assert_eq!(
        doc.image_drop_target(area, 0.0, area.bottom).unwrap().0,
        source.len()
    );
}

#[test]
fn final_container_drop_line_is_below_its_visible_children() {
    let source = "前文\n:::mochi-highlight title=\"panel\"\n内容\n第二行\n:::";
    let area = Rect::from_size(0.0, 0.0, 700.0, 600.0);
    let mut doc = DocPane::default();
    doc.ensure(area, Some(0), Some(source), None);
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(source.find("第二行").unwrap(), false);
    let caret = doc.caret_rect(area, &buffer, 0.0).unwrap();
    let (at, line) = doc.image_drop_target(area, 0.0, area.bottom).unwrap();
    assert_eq!(at, source.len());
    assert!(line.top >= caret.top);
}

fn with_image_app(test: impl FnOnce(&mut App, &crate::gfx::Snapshot, &Path, &str)) {
    with_image_app_extension("md", test);
}

fn with_image_app_extension(
    extension: &str,
    test: impl FnOnce(&mut App, &crate::gfx::Snapshot, &Path, &str),
) {
    // SAFETY: 测试线程按单线程套间（STA）初始化 COM，同模式下重复调用是幂等的。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let explicit_fixture_dir = std::env::var_os("MOCHI_IMAGE_FIXTURE_DIR").map(PathBuf::from);
    let temporary_root = explicit_fixture_dir
        .is_none()
        .then(|| tempfile::tempdir().unwrap());
    let root = explicit_fixture_dir
        .map(|directory| {
            let root = directory.join(format!(
                "mochi-editor-image-native-{}",
                mochi_core::paths::random_base36(12)
            ));
            std::fs::create_dir_all(&root).unwrap();
            root
        })
        .unwrap_or_else(|| temporary_root.as_ref().unwrap().path().to_path_buf());
    let settings = Arc::new(SettingsService::new(Some(root.join(".settings.json"))));
    let mut app = App::with_settings(settings).unwrap();
    let image_snapshot = app.renderer.prepare_snapshot(320, 180, 96.0).unwrap();
    let mut pattern = DrawList::new();
    pattern.rect(Rect::from_size(0.0, 0.0, 320.0, 180.0), 0xe7edf5);
    pattern.rounded_rect(Rect::from_size(25.0, 22.0, 270.0, 136.0), 12.0, 0x80a3cc);
    pattern.text_aligned(
        Rect::from_size(25.0, 60.0, 270.0, 40.0),
        "IMAGE",
        TextStyle::Large,
        0xffffff,
        Align::Center,
    );
    app.renderer
        .present(HWND::default(), 0xe7edf5, &pattern)
        .unwrap();
    let fixture = root.join("image-fixture.png");
    app.renderer
        .save_snapshot(&image_snapshot, &fixture)
        .unwrap();
    let source = format!(
        "# 图片直接编辑\n\n选中图片后，直接拖动四角调整大小。\n\n![示意图](./image-fixture.png)\n\n下面的正文保留原始 Markdown。\n\n{}",
        (1..=18).map(|i| format!("第 {i} 段：图片移动后仍保持段落和图片路径。\n\n")).collect::<String>()
    );
    let path = root.join(format!("image.{extension}"));
    std::fs::write(&path, &source).unwrap();
    app.shell.attach_test_workspace(&root).unwrap();
    assert!(app.shell.open_file(&path));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.focus = Focus::Main;
    app.editor_engaged = true;
    let snapshot = app.renderer.prepare_snapshot(1280, 850, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    assert_eq!(app.content(), MainContent::Document);
    test(&mut app, &snapshot, &fixture, &source);
}

fn app_image_rect(app: &App) -> Rect {
    let start = app
        .shell
        .active()
        .unwrap()
        .buffer()
        .unwrap()
        .text()
        .find("![示意图]")
        .or_else(|| {
            app.shell
                .active()
                .unwrap()
                .buffer()
                .unwrap()
                .text()
                .find("<img")
        })
        .unwrap();
    app.doc
        .image_rect(app.editor_area, app.shell.active_scroll(), start)
        .unwrap()
}

fn optional_image_preview(app: &mut App, snapshot: &crate::gfx::Snapshot, name: &str) {
    if let Some(directory) = std::env::var_os("MOCHI_EDITOR_FEEL_PREVIEW_DIR") {
        let directory = PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        app.paint(HWND::default()).unwrap();
        app.renderer
            .save_snapshot(snapshot, &directory.join(format!("{name}.png")))
            .unwrap();
    }
}

#[test]
fn native_pointer_resizes_four_corners_and_uses_toolbar_and_atomic_block_move() {
    with_image_app(|app, snapshot, fixture, source| {
        let image_bytes = std::fs::read(fixture).unwrap();
        for corner in CORNERS {
            app.shell.set_active_scroll(36.0);
            app.paint(HWND::default()).unwrap();
            let rect = app_image_rect(app);
            let point = corner.position(rect);
            let original_scroll = app.shell.active_scroll();
            app.on_mouse_move(point.0, point.1);
            assert_eq!(app.cursor_for(point.0, point.1), Some(corner.cursor()));
            app.on_click(point.0, point.1);
            assert_eq!(app.drag.map(|d| d.target), Some(DragTarget::EditorImage));
            let delta = match corner {
                Corner::TopLeft => (-40.0, -22.5),
                Corner::TopRight => (40.0, -22.5),
                Corner::BottomLeft => (-40.0, 22.5),
                Corner::BottomRight => (40.0, 22.5),
            };
            app.on_mouse_move(point.0 + delta.0 * 0.5, point.1 + delta.1 * 0.5);
            app.end_drag_at(point.0 + delta.0, point.1 + delta.1);
            assert_eq!(app.shell.active_scroll(), original_scroll);
            assert!(app_image_rect(app).width() > rect.width() + 35.0);
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert!(buffer.selected_text().starts_with("<img "));
            assert!(buffer.selected_text().ends_with('\n'));
            assert!(app.editor_pointer.image_drag.is_none());
            assert!(app.shell.active_buffer_mut().unwrap().undo());
            assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
            assert!(
                !app.shell.active_buffer_mut().unwrap().undo(),
                "one corner gesture is one undo"
            );
            app.after_doc_edit(false);
        }

        app.shell.set_active_scroll(0.0);
        app.paint(HWND::default()).unwrap();
        let rect = app_image_rect(app);
        let body = (
            rect.left + rect.width() / 2.0,
            rect.top + rect.height() / 2.0,
        );
        app.on_click(body.0, body.1);
        app.end_drag_at(body.0 + 2.0, body.1 + 2.0);
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        assert!(
            !app.shell.active_buffer_mut().unwrap().undo(),
            "below-threshold click never edits source"
        );
        app.paint(HWND::default()).unwrap();
        let rect = app_image_rect(app);
        let image_borders = app
            .list
            .cmds()
            .iter()
            .filter(|cmd| {
                matches!(cmd, crate::ui::draw::DrawCmd::RoundedBorder { rect: painted, radius, .. }
                if *painted == rect && *radius == 3.0)
            })
            .count();
        assert_eq!(
            image_borders, 1,
            "selection must have exactly one accurate image border"
        );
        optional_image_preview(app, snapshot, "image-selected-light");
        app.state.dark = true;
        optional_image_preview(app, snapshot, "image-selected-dark");
        app.state.dark = false;

        let buttons = app.editor_image_toolbar(app.selected_editor_image().unwrap(), rect);
        assert!(
            buttons[0].1.top >= rect.top,
            "the narrow gap above the image must keep the toolbar inside its pixels"
        );
        assert!(buttons[0].1.bottom < rect.bottom);
        let preview = buttons[0].1;
        app.on_click(
            (preview.left + preview.right) / 2.0,
            (preview.top + preview.bottom) / 2.0,
        );
        assert!(app.overlays.image_preview.is_some());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        app.overlays.image_preview = None;
        let width = buttons[1].1;
        app.on_click(
            (width.left + width.right) / 2.0,
            (width.top + width.bottom) / 2.0,
        );
        assert!(app.overlays.dialog.is_some());
        assert_eq!(app.overlays.dialog.as_ref().unwrap().title, "调整图片宽度");
        app.close_dialog();
        app.focus = Focus::Main;
        let more = buttons[2].1;
        app.on_click(
            (more.left + more.right) / 2.0,
            (more.top + more.bottom) / 2.0,
        );
        assert!(app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|item| item.label == "复制图片"));
        app.overlays.menu = None;

        let rect = app_image_rect(app);
        let body = (
            rect.left + rect.width() / 2.0,
            rect.top + rect.height() / 2.0,
        );
        let target = source.find("第 2 段").unwrap();
        let drop_y = (app.editor_area.top as i32..app.editor_area.bottom as i32)
            .map(|y| y as f32)
            .find(|y| {
                app.doc
                    .image_drop_target(app.editor_area, app.shell.active_scroll(), *y)
                    .is_some_and(|(at, _)| at == target)
            })
            .expect("second paragraph has a visible drop boundary");
        app.on_click(body.0, body.1);
        app.on_mouse_move(body.0, drop_y);
        assert!(matches!(
            app.editor_pointer.image_drag.as_ref().unwrap().gesture,
            ImageGesture::Move {
                activated: true,
                ..
            }
        ));
        optional_image_preview(app, snapshot, "image-drag-light");
        app.state.dark = true;
        optional_image_preview(app, snapshot, "image-drag-dark");
        app.state.dark = false;
        app.end_drag_at(body.0, drop_y);
        let moved = app.shell.active().unwrap().buffer().unwrap().text();
        assert!(moved.find("第 1 段").unwrap() < moved.find("![示意图]").unwrap());
        assert!(moved.find("![示意图]").unwrap() < moved.find("第 2 段").unwrap());
        assert_eq!(std::fs::read(fixture).unwrap(), image_bytes);
        assert!(app.shell.active_buffer_mut().unwrap().undo());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        assert!(
            !app.shell.active_buffer_mut().unwrap().undo(),
            "block move is one undo"
        );
    });
}

#[test]
fn native_image_gesture_cannot_edit_source_mode_or_another_workspace_pane() {
    with_image_app(|app, _, _, source| {
        let rect = app_image_rect(app);
        app.on_click(rect.right - 2.0, rect.bottom - 2.0);
        assert_eq!(app.drag.map(|d| d.target), Some(DragTarget::EditorImage));
        if let Some(TabKind::File { source_mode, .. }) =
            app.shell.active_mut().map(|tab| &mut tab.kind)
        {
            *source_mode = true;
        }
        app.sync_state();
        app.paint(HWND::default()).unwrap();
        assert_eq!(app.content(), MainContent::Source);
        app.on_mouse_move(rect.right + 50.0, rect.bottom + 30.0);
        app.end_drag_at(rect.right + 50.0, rect.bottom + 30.0);
        assert!(app.editor_pointer.image_drag.is_none());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);

        if let Some(TabKind::File { source_mode, .. }) =
            app.shell.active_mut().map(|tab| &mut tab.kind)
        {
            *source_mode = false;
        }
        app.sync_state();
        app.paint(HWND::default()).unwrap();
        let rect = app_image_rect(app);
        let old_pane = app.split.layout.focused_pane;
        let tab = app.shell.active().unwrap().id;
        app.on_click(rect.right - 2.0, rect.bottom - 2.0);
        assert!(app.split_workspace(crate::workspace_layout::SplitDirection::Right, Some(tab)));
        assert_ne!(app.split.layout.focused_pane, old_pane);
        app.paint(HWND::default()).unwrap();
        app.on_mouse_move(rect.right + 50.0, rect.bottom + 30.0);
        app.end_drag_at(rect.right + 50.0, rect.bottom + 30.0);
        assert!(app.editor_pointer.image_drag.is_none());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
    });
}

#[test]
fn native_escape_cancels_image_resize_and_move_without_reverting_external_edits() {
    with_image_app(|app, _, _, source| {
        let rect = app_image_rect(app);
        app.on_click(rect.right - 2.0, rect.bottom - 2.0);
        app.on_mouse_move(rect.right + 38.0, rect.bottom + 20.5);
        assert_ne!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        assert!(app.on_edit_key(0x1b, false, false));
        assert!(app.editor_pointer.image_drag.is_none());
        app.end_drag_at(rect.right + 70.0, rect.bottom + 40.0);
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        assert!(!app.shell.active_buffer_mut().unwrap().undo());

        app.paint(HWND::default()).unwrap();
        let rect = app_image_rect(app);
        let body = (
            rect.left + rect.width() / 2.0,
            rect.top + rect.height() / 2.0,
        );
        app.on_click(body.0, body.1);
        app.on_mouse_move(body.0, rect.bottom + 80.0);
        assert!(matches!(
            app.editor_pointer.image_drag.as_ref().unwrap().gesture,
            ImageGesture::Move {
                activated: true,
                ..
            }
        ));
        assert!(app.on_edit_key(0x1b, false, false));
        app.end_drag_at(body.0, app.editor_area.bottom - 10.0);
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        assert!(!app.shell.active_buffer_mut().unwrap().undo());

        app.paint(HWND::default()).unwrap();
        let rect = app_image_rect(app);
        app.on_click(rect.right - 2.0, rect.bottom - 2.0);
        app.on_mouse_move(rect.right + 38.0, rect.bottom + 20.5);
        let end = app.shell.active().unwrap().buffer().unwrap().text().len();
        app.shell
            .active_buffer_mut()
            .unwrap()
            .replace_range(end..end, "外部修改");
        let externally_changed = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(app.on_edit_key(0x1b, false, false));
        app.end_drag_at(rect.right + 70.0, rect.bottom + 40.0);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            externally_changed,
            "Escape must not restore an old buffer over a later edit"
        );
    });
}

#[test]
fn native_image_resize_autosave_waits_for_release_or_escape() {
    for cancel in [false, true] {
        with_image_app(|app, _, _, source| {
            let path = app.active_file_path().unwrap();
            let rect = app_image_rect(app);
            let point = Corner::BottomRight.position(rect);
            app.on_click(point.0, point.1);
            app.on_mouse_move(point.0 + 40.0, point.1 + 22.5);
            app.on_autosave_timer();
            assert!(app.autosave.pending());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
            assert_eq!(app.active_file_path().as_ref(), Some(&path));

            if cancel {
                assert!(app.on_edit_key(0x1b, false, false));
            } else {
                app.end_drag_at(point.0 + 70.0, point.1 + 39.375);
            }
            assert!(app.editor_pointer.image_drag.is_none());
            app.on_autosave_timer();
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert!(!buffer.dirty());
            let current_path = app.active_file_path().unwrap();
            assert_eq!(
                std::fs::read_to_string(&current_path).unwrap(),
                buffer.text()
            );
            assert!(!app.shell.has_disk_conflict(&current_path));
            if cancel {
                assert_eq!(current_path, path);
                assert_eq!(buffer.text(), source);
                assert!(!app.shell.active_buffer_mut().unwrap().undo());
            } else {
                assert_eq!(current_path.extension().unwrap(), "mc");
                assert!(app.shell.active_buffer_mut().unwrap().undo());
                assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
                assert!(!app.shell.active_buffer_mut().unwrap().undo());
            }
        });
    }
}

#[test]
fn native_image_resize_manual_save_commits_before_markdown_format_migration() {
    with_image_app(|app, _, _, source| {
        let path = app.active_file_path().unwrap();
        let rect = app_image_rect(app);
        app.on_click(rect.right, rect.bottom);
        app.on_mouse_move(rect.right + 40.0, rect.bottom + 22.5);
        let preview = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(app.save_active());
        assert!(app.editor_pointer.image_drag.is_none());
        assert!(app.drag.is_none());
        let current_path = app.active_file_path().unwrap();
        assert_eq!(current_path, path.with_extension("mc"));
        assert_eq!(std::fs::read_to_string(&current_path).unwrap(), preview);
        app.on_mouse_move(rect.right + 70.0, rect.bottom + 39.375);
        app.end_drag_at(rect.right + 70.0, rect.bottom + 39.375);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            preview
        );
        assert!(app.shell.active_buffer_mut().unwrap().undo());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        assert!(!app.shell.active_buffer_mut().unwrap().undo());
        app.on_autosave_timer();
        assert_eq!(std::fs::read_to_string(&current_path).unwrap(), source);
    });
}

#[test]
fn native_image_resize_keeps_written_baseline_across_preview_commit_cancel_and_origin() {
    for outcome in ["commit", "cancel", "origin"] {
        with_image_app_extension("mc", |app, _, _, source| {
            let path = app.active_file_path().unwrap();
            let rect = app_image_rect(app);
            let point = Corner::BottomRight.position(rect);
            app.on_click(point.0, point.1);
            app.on_mouse_move(point.0 + 40.0, point.1 + 22.5);
            assert!(app.shell.save_active());
            let first_written = std::fs::read_to_string(&path).unwrap();
            assert_ne!(first_written, source);

            app.on_mouse_move(point.0 + 70.0, point.1 + 39.375);
            assert!(app
                .shell
                .active()
                .unwrap()
                .buffer()
                .unwrap()
                .matches_saved(&first_written));
            assert!(!app.shell.has_disk_conflict(&path));
            assert!(
                !app.shell.reload_written_file(&path),
                "our write echo is not an external conflict"
            );

            match outcome {
                "commit" => app.end_drag_at(point.0 + 70.0, point.1 + 39.375),
                "cancel" => assert!(app.on_edit_key(0x1b, false, false)),
                "origin" => app.end_drag_at(point.0, point.1),
                _ => unreachable!(),
            }
            assert!(app.editor_pointer.image_drag.is_none());
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert!(buffer.dirty(), "saved preview and final result differ");
            if outcome != "commit" {
                assert_eq!(buffer.text(), source);
            }
            app.on_autosave_timer();
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), buffer.text());
            assert!(!buffer.dirty());
            assert!(!app.shell.has_disk_conflict(&path));
            if outcome == "commit" {
                assert!(app.shell.active_buffer_mut().unwrap().undo());
                assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
            }
            assert!(!app.shell.active_buffer_mut().unwrap().undo());
        });
    }
}

#[test]
fn native_image_resize_reconciles_external_writes_without_losing_real_conflicts() {
    with_image_app_extension("mc", |app, _, _, source| {
        let path = app.active_file_path().unwrap();
        let rect = app_image_rect(app);
        let point = Corner::BottomRight.position(rect);
        app.on_click(point.0, point.1);
        app.on_mouse_move(point.0 + 40.0, point.1 + 22.5);
        let preview = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        std::fs::write(&path, &preview).unwrap();
        assert!(!app.shell.reload_written_file(&path));
        app.on_mouse_move(point.0 + 70.0, point.1 + 39.375);
        assert!(app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .matches_saved(&preview));

        let external = format!("{source}\n外部新增正文");
        std::fs::write(&path, &external).unwrap();
        assert!(app.shell.reload_written_file(&path));
        let draft = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(!app.shell.save_active());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), draft);
        assert!(app.on_edit_key(0x1b, false, false));
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(buffer.text(), source);
        assert!(
            buffer.dirty(),
            "cancelled text still differs from the written preview"
        );
        assert!(!app.shell.save_active());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), external);
    });

    with_image_app_extension("mc", |app, _, _, source| {
        let path = app.active_file_path().unwrap();
        let rect = app_image_rect(app);
        app.on_click(rect.right, rect.bottom);
        app.on_mouse_move(rect.right + 40.0, rect.bottom + 22.5);
        let external = format!("{source}\n外部新增正文");
        std::fs::write(&path, &external).unwrap();
        assert!(app.shell.reload_written_file(&path));
        assert!(app.on_edit_key(0x1b, false, false));
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(
            buffer.text(),
            external,
            "a clean cancelled gesture adopts the external version"
        );
        assert!(!buffer.dirty());
        assert!(!app.shell.has_disk_conflict(&path));
    });
}

#[test]
fn native_image_resize_stale_gesture_does_not_block_autosave_after_mode_switch() {
    with_image_app_extension("mc", |app, _, _, _| {
        let path = app.active_file_path().unwrap();
        let rect = app_image_rect(app);
        app.on_click(rect.right, rect.bottom);
        app.on_mouse_move(rect.right + 40.0, rect.bottom + 22.5);
        if let Some(TabKind::File { source_mode, .. }) =
            app.shell.active_mut().map(|tab| &mut tab.kind)
        {
            *source_mode = true;
        }
        app.sync_state();
        assert_eq!(app.content(), MainContent::Source);
        app.on_autosave_timer();
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert!(!buffer.dirty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), buffer.text());
        app.end_drag_at(rect.right + 70.0, rect.bottom + 39.375);
        assert!(app.editor_pointer.image_drag.is_none());
    });
}

#[test]
fn native_image_resize_focus_loss_cancels_and_autosaves_against_written_preview() {
    with_image_app_extension("mc", |app, _, _, source| {
        let path = app.active_file_path().unwrap();
        let rect = app_image_rect(app);
        app.on_click(rect.right, rect.bottom);
        app.on_mouse_move(rect.right + 40.0, rect.bottom + 22.5);
        assert!(app.shell.save_active());
        app.input_window_focus(false);
        assert!(app.editor_pointer.image_drag.is_none());
        assert!(app.drag.is_none());
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(buffer.text(), source);
        assert!(buffer.dirty());
        assert!(app.autosave.pending());
        app.on_autosave_timer();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        assert!(!app.shell.active().unwrap().buffer().unwrap().dirty());
        app.end_drag_at(rect.right + 70.0, rect.bottom + 39.375);
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
    });
}

#[test]
fn native_image_width_dialog_rejects_new_revisions_and_identical_replacement_buffers() {
    with_image_app_extension("mc", |app, _, _, source| {
        let start = source.find("![").unwrap();
        app.open_image_width(start);
        let action = app.overlays.dialog.as_ref().unwrap().buttons[1]
            .action
            .clone();
        app.overlays
            .dialog
            .as_mut()
            .unwrap()
            .field
            .as_mut()
            .unwrap()
            .set_text("400");
        let end = app.shell.active().unwrap().buffer().unwrap().text().len();
        app.shell
            .active_buffer_mut()
            .unwrap()
            .replace_range(end..end, "后续修改");
        app.run_dialog_action(action.clone());
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            format!("{source}后续修改")
        );
        *app.shell.active_buffer_mut().unwrap() = TextBuffer::new(source);
        app.run_dialog_action(action);
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        assert!(!app.shell.active_buffer_mut().unwrap().undo());

        app.close_dialog();
        app.open_image_width(start);
        app.overlays
            .dialog
            .as_mut()
            .unwrap()
            .field
            .as_mut()
            .unwrap()
            .set_text("400");
        let action = app.overlays.dialog.as_ref().unwrap().buttons[1]
            .action
            .clone();
        app.run_dialog_action(action);
        assert!(app.overlays.dialog.is_none());
        assert!(app.shell.save_active());
        let revision = app.shell.active().unwrap().buffer().unwrap().revision();
        app.open_image_width(start);
        let action = app.overlays.dialog.as_ref().unwrap().buttons[1]
            .action
            .clone();
        app.run_dialog_action(action);
        assert!(app.overlays.dialog.is_none());
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(buffer.revision(), revision);
        assert!(!buffer.dirty());
        assert!(app.shell.active_buffer_mut().unwrap().undo());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        assert!(!app.shell.active_buffer_mut().unwrap().undo());
    });
}

use super::super::*;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_PACKET;

const MARKER: &str = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";

fn fixture() -> (tempfile::TempDir, App, PathBuf) {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
    (root_dir, app, root)
}

fn open_fixture(app: &mut App, root: &Path, name: &str, source: &str) {
    let path = root.join(format!("{name}.md"));
    std::fs::write(&path, source).unwrap();
    assert!(app.shell.open_file(&path));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.paint(HWND::default()).unwrap();
}

fn caret_at(app: &mut App, offset: usize) -> Rect {
    app.shell
        .active_buffer_mut()
        .unwrap()
        .set_cursor(offset, false);
    app.doc
        .caret_rect(
            app.editor_area,
            app.shell.active().unwrap().buffer().unwrap(),
            app.shell.active_scroll(),
        )
        .unwrap()
}

#[test]
fn capture_loss_cancels_editor_selection_drag() {
    let (_temp_dir, mut app, root) = fixture();
    let source = "# Title\n\nfirst line of document.\n\nsecond line of document.\n";
    open_fixture(&mut app, &root, "selection", source);

    let start = source.find("first line").unwrap() + 3;
    let end = source.find("second line").unwrap() + 6;
    let end_caret = caret_at(&mut app, end);
    let start_caret = caret_at(&mut app, start);
    let (end_x, end_y) = (
        end_caret.left + 0.1,
        (end_caret.top + end_caret.bottom) * 0.5,
    );
    let (start_x, start_y) = (
        start_caret.left + 0.1,
        (start_caret.top + start_caret.bottom) * 0.5,
    );

    app.on_click(end_x, end_y);
    assert!(app
        .drag
        .is_some_and(|drag| drag.target == DragTarget::EditorSelect));
    app.on_mouse_move(start_x, start_y);
    let selected = app.shell.active_buffer_mut().unwrap().selection();
    assert_ne!(selected.0, selected.1);

    assert!(app.cancel_pointer_interactions());
    assert!(!app.is_dragging());
    app.on_mouse_move(end_x, end_y);
    assert_eq!(app.shell.active_buffer_mut().unwrap().selection(), selected);
}

#[test]
fn pointer_enter_before_a_heading_keeps_its_hashes_format_and_marker_on_the_heading() {
    let (_temp_dir, mut app, root) = fixture();
    for (ending, newline) in ["\n", "\r\n"].into_iter().enumerate() {
        for (index, heading) in [
            "# 标题",
            "### **标题**",
            "<h2 style=\"text-align: center\"><u>标题</u></h2>",
        ]
        .into_iter()
        .enumerate()
        {
            let prefix = format!("前文{newline}");
            let source = format!("{prefix}{MARKER}{newline}{heading}{newline}后文");
            open_fixture(
                &mut app,
                &root,
                &format!("heading-{ending}-{index}"),
                &source,
            );
            let parsed = crate::ui::document::parse_ranged(&source);
            let block = parsed
                .blocks
                .iter()
                .find(|block| {
                    matches!(
                        block.block,
                        crate::ui::document::Block::Heading { .. }
                            | crate::ui::document::Block::Aligned { level: 1..=6, .. }
                    )
                })
                .unwrap();
            let at = crate::ui::rich::Mapping::block(block, &source).start;
            app.shell.active_buffer_mut().unwrap().set_cursor(at, false);
            app.after_doc_selection_change(false);
            let caret = app
                .doc
                .caret_rect(
                    app.editor_area,
                    app.shell.active().unwrap().buffer().unwrap(),
                    app.shell.active_scroll(),
                )
                .unwrap();
            let (x, y) = (caret.left + 0.1, (caret.top + caret.bottom) / 2.0);
            app.on_click(x, y);
            assert!(app
                .drag
                .is_some_and(|drag| drag.target == DragTarget::EditorSelect));
            assert!(app.craft.block_drag.is_none());
            app.end_drag_at(x, y);
            assert!(app.overlays.menu.is_none());
            assert!(app.drag.is_none());
            assert_eq!(
                app.shell.active().unwrap().buffer().unwrap().cursor(),
                at,
                "ending={ending}, heading={index}"
            );
            assert!(app.on_key_down(HWND::default(), 13, false, false, false));
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert_eq!(
                buffer.text(),
                format!("{prefix}{newline}{MARKER}{newline}{heading}{newline}后文")
            );
            let parsed = crate::ui::document::parse_ranged(buffer.text());
            assert!(matches!(
                parsed.blocks[parsed.block_at(buffer.cursor()).unwrap()].block,
                crate::ui::document::Block::Blank
            ));
            assert!(app.on_char('新'));
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert_eq!(
                buffer.text(),
                format!("{prefix}新{newline}{MARKER}{newline}{heading}{newline}后文")
            );
            let parsed = crate::ui::document::parse_ranged(buffer.text());
            let heading_block = parsed
                .blocks
                .iter()
                .find(|block| {
                    matches!(
                        block.block,
                        crate::ui::document::Block::Heading { .. }
                            | crate::ui::document::Block::Aligned { level: 1..=6, .. }
                    )
                })
                .unwrap();
            assert_eq!(
                crate::ui::block_markers::stable_id_before(buffer.text(), heading_block.start)
                    .as_deref(),
                Some("block_00000000-0000-4000-8000-000000000001")
            );
        }
    }
    drop(app);
}

#[test]
fn table_cell_and_outer_enter_create_a_normal_paragraph_that_keeps_pipe_text_outside_the_table() {
    let (_temp_dir, mut app, root) = fixture();
    for (ending, newline) in ["\n", "\r\n"].into_iter().enumerate() {
        for (kind, table) in [
            "| 标题 | 数量 |\n| --- | --- |\n| 苹果 | 2 |",
            "<table><tr><th>标题</th><th>数量</th></tr><tr><td>苹果</td><td>2</td></tr></table>",
        ]
        .into_iter()
        .enumerate()
        {
            for after in [false, true] {
                for mode in ["outer", "header", "last"] {
                    let table = table.replace('\n', newline);
                    let tail = if after {
                        format!("{newline}后文")
                    } else {
                        String::new()
                    };
                    let source = format!("{MARKER}{newline}{table}{tail}");
                    open_fixture(
                        &mut app,
                        &root,
                        &format!("table-{ending}-{kind}-{after}-{mode}"),
                        &source,
                    );
                    let cells =
                        app.doc
                            .table_cells(app.editor_area, &source, app.shell.active_scroll());
                    let cell = if mode == "header" {
                        cells.first().unwrap()
                    } else {
                        cells.last().unwrap()
                    };
                    let padding = crate::ui::editor_preferences::current().table_padding;
                    let (x, y) = if mode == "outer" {
                        (
                            cell.rect.right + 4.0,
                            cell.rect.top + cell.rect.height() / 2.0,
                        )
                    } else {
                        (
                            cell.rect.left + padding + 5.0,
                            cell.rect.top + padding + 2.0,
                        )
                    };
                    assert!(!app.scrollbar_hit(x, y));
                    app.on_click(x, y);
                    app.end_drag_at(x, y);
                    if mode != "outer" {
                        assert_eq!(app.focus, Focus::TableCell);
                        assert!(app.on_key_down(HWND::default(), 0x41, false, true, false));
                        app.on_key_down(HWND::default(), VK_PACKET.0, false, false, false);
                        assert!(app.on_char('改'));
                        assert_eq!(app.table_editing.as_ref().unwrap().field.text(), "改");
                    }
                    // 单元格以 Ctrl+Enter 跳出；表格外沿以普通 Enter 新建段落。
                    assert!(app.on_key_down(HWND::default(), 13, false, mode != "outer", false));
                    assert_eq!(app.focus, Focus::Main);
                    assert!(app.editor_engaged);
                    assert!(app.table_editing.is_none());
                    let buffer = app.shell.active().unwrap().buffer().unwrap();
                    let entered = buffer.text().to_owned();
                    let parsed = crate::ui::document::parse_ranged(buffer.text());
                    assert!(matches!(
                        parsed.blocks[parsed.block_at(buffer.cursor()).unwrap()].block,
                        crate::ui::document::Block::Blank
                    ));
                    app.on_char('\r');
                    assert_eq!(
                        app.shell.active().unwrap().buffer().unwrap().text(),
                        entered,
                        "the native Enter character must not create a second paragraph"
                    );
                    assert!(app.shell.active_buffer_mut().unwrap().undo());
                    assert_eq!(
                        app.shell.active().unwrap().buffer().unwrap().text(),
                        source,
                        "cell commit and leaving the table are one undo"
                    );
                    assert!(app.shell.active_buffer_mut().unwrap().redo());
                    assert_eq!(
                        app.shell.active().unwrap().buffer().unwrap().text(),
                        entered
                    );
                    app.after_doc_edit(true);
                    for ch in "普通 | 文本".chars() {
                        // 每条原生字符消息都由它自己的 keydown 建立输入所有权。
                        app.on_key_down(HWND::default(), VK_PACKET.0, false, false, false);
                        assert!(app.on_char(ch));
                        let buffer = app.shell.active().unwrap().buffer().unwrap();
                        let parsed = crate::ui::document::parse_ranged(buffer.text());
                        assert!(matches!(
                            parsed.blocks[parsed.block_at(buffer.cursor()).unwrap()].block,
                            crate::ui::document::Block::Paragraph(_)
                        ), "ending={ending}, kind={kind}, after={after}, mode={mode}, char={ch:?}, cursor={}, source={:?}", buffer.cursor(), buffer.text());
                    }
                    let buffer = app.shell.active().unwrap().buffer().unwrap();
                    let parsed = crate::ui::document::parse_ranged(buffer.text());
                    assert!(
                        matches!(&parsed.blocks[parsed.block_at(buffer.cursor()).unwrap()].block,
                        crate::ui::document::Block::Paragraph(text) if text == "普通 | 文本")
                    );
                    let table = parsed
                        .blocks
                        .iter()
                        .find(|block| {
                            matches!(block.block, crate::ui::document::Block::Table { .. })
                        })
                        .unwrap();
                    assert!(
                        matches!(&table.block, crate::ui::document::Block::Table { rows, .. } if rows.len() == 2 && rows.iter().all(|row| row.len() == 2))
                    );
                    let caret = app
                        .doc
                        .caret_rect(app.editor_area, buffer, app.shell.active_scroll())
                        .unwrap();
                    let cells = app.doc.table_cells(
                        app.editor_area,
                        buffer.text(),
                        app.shell.active_scroll(),
                    );
                    assert!(caret.top >= cells.last().unwrap().rect.bottom);
                    if after {
                        assert!(buffer.text().ends_with("后文"));
                    }
                }
            }
        }
    }
    drop(app);
}

#[test]
fn table_cell_tab_still_commits_and_moves_to_the_next_cell() {
    let (_temp_dir, mut app, root) = fixture();
    let source = "| 标题 | 数量 |\n| --- | --- |\n| 苹果 | 2 |";
    open_fixture(&mut app, &root, "table-tab", source);
    let cells = app
        .doc
        .table_cells(app.editor_area, source, app.shell.active_scroll());
    let first = &cells[0];
    app.on_click(first.rect.left + 20.0, first.rect.top + 14.0);
    let start = app.table_editing.as_ref().unwrap().cell.range.start;
    assert!(app.on_key_down(HWND::default(), 9, false, false, false));
    assert_eq!(app.focus, Focus::TableCell);
    assert!(app.table_editing.as_ref().unwrap().cell.range.start > start);
    assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
    drop(app);
}

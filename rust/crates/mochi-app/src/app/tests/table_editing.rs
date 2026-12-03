//! 渲染态文档中的表格单元格编辑交互测试。
use super::super::*;

#[test]
fn blank_table_row_from_the_cell_menu_starts_editing_the_new_row() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("表格.md");
        std::fs::write(
            &path,
            "# 表格\n\n| 甲 | 乙 |\n| --- | --- |\n| a | b |\n| c | d |\n",
        )
        .unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();

        let at = std::fs::read_to_string(&path).unwrap().find('b').unwrap();
        app.run_menu_action(MenuAction::TableBlankRow(at, true));
        app.paint(HWND::default()).unwrap();
        let text = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        let edit = app.table_editing.as_ref().expect("new row is being edited");
        assert_eq!(app.focus, Focus::TableCell);
        assert!(edit.cell.range.start > text.find("| a |").unwrap());
        assert!(edit.cell.range.start < text.find("| c |").unwrap());
        assert_eq!(edit.original.trim(), "");
        let line_start = text[..edit.cell.range.start].rfind('\n').unwrap() + 1;
        assert_eq!(
            text[line_start..edit.cell.range.start].matches('|').count(),
            2,
            "same column as the clicked cell"
        );
    }
}

#[test]
fn clicking_beside_a_table_places_the_caret_and_enter_inserts_a_line_below_it() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("块.md");
        let source = "# 块\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n后文\n";
        std::fs::write(&path, source).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1400, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();

        let text = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        let cells = app
            .doc
            .table_cells(app.editor_area, &text, app.shell.active_scroll());
        let last = cells.last().unwrap().rect;
        // The empty gutter between the table's right edge and the editor edge.
        let (x, y) = (
            (last.right + app.editor_area.right) / 2.0 + 3.0,
            (last.top + last.bottom) / 2.0,
        );
        assert!(x < app.editor_area.right);
        let scroll = app.shell.active_scroll();
        assert!(app
            .doc
            .trailing_block_at(app.editor_area, scroll, x, y)
            .is_some());
        // Clicking a cell itself is unaffected.
        assert!(app
            .doc
            .trailing_block_at(app.editor_area, scroll, (last.left + last.right) / 2.0, y)
            .is_none());

        app.on_mouse_move(x, y);
        app.on_click(x, y);
        app.end_drag_at(x, y);
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        let table_end = source.find("| 1 | 2 |").unwrap() + "| 1 | 2 |".len();
        assert_eq!(buffer.text(), source, "clicking only moves the caret");
        assert_eq!(buffer.cursor(), table_end);
        app.on_key_down(HWND::default(), 0x0d, false, false, false);
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        let after = buffer.text().to_owned();
        let table_end = after.find("| 1 | 2 |").unwrap() + "| 1 | 2 |".len();
        assert!(after.len() > source.len(), "a line was inserted");
        assert!(buffer.cursor() > table_end, "cursor moves below the table");
        assert!(buffer.cursor() < after.find("后文").unwrap());
        assert!(after.contains("| 1 | 2 |"));
        assert_eq!(app.focus, Focus::Main);
    }
}

#[test]
fn html_table_cell_drag_selection_copies_visible_text_and_keeps_source_markup() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("表格.html.md");
        let source = concat!(
            "# 表格\n\n",
            "<table>\n<tbody>\n",
            "<tr><th>字段</th><th>内容</th></tr>\n",
            "<tr><td>名称</td><td><p>复制 <strong>可见</strong> &amp; 内容<br>下一行</p></td></tr>\n",
            "</tbody>\n</table>\n",
        );
        std::fs::write(&path, source).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();

        let cell = app
            .doc
            .table_cells(app.editor_area, source, app.shell.active_scroll())
            .into_iter()
            .find(|cell| {
                cell.html_content
                    .as_ref()
                    .is_some_and(|content| content.text.starts_with("复制"))
            })
            .expect("HTML cell should expose its visible source range");
        assert_eq!(
            &source[cell.range.clone()],
            "<p>复制 <strong>可见</strong> &amp; 内容<br>下一行</p>"
        );
        let visible = "复制 可见 & 内容\n下一行";
        let padding = crate::ui::editor_preferences::current().table_padding;
        let start = (
            cell.rect.left + padding + 4.0,
            cell.rect.top + padding + 2.0,
        );
        app.on_click(start.0, start.1);
        assert_eq!(app.focus, Focus::TableCell);
        assert_eq!(app.table_editing.as_ref().unwrap().field.text(), visible);
        let end = (cell.rect.right + 30.0, cell.rect.bottom + 20.0);
        app.on_mouse_move(end.0, end.1);
        app.end_drag_at(end.0, end.1);
        let edit = app.table_editing.as_ref().unwrap();
        assert_eq!(edit.selected_text(), visible);

        let mut copied = String::new();
        assert!(app.clipboard_copy_formatted_with(false, |plain, html| {
            copied = plain.to_owned();
            html.is_some()
        }));
        assert_eq!(copied, visible);
        assert!(app.commit_table_cell());
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            source,
            "selection and copy must not rewrite the original HTML"
        );
    }
}

#[test]
fn code_right_gutter_click_and_release_keep_the_outer_caret_in_scroll_mode() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.app_settings.write(
            app_settings::descriptor("code.overflow").unwrap(),
            &SettingValue::Text("scroll".into()),
        );
        app.apply_setting_side_effects("code.overflow");
        assert!(!crate::ui::editor_preferences::current().code_wrap);
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("代码.md");
        let source = format!("```text\n{}\n```", "0123456789".repeat(80));
        std::fs::write(&path, &source).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        let scroll = app.shell.active_scroll();
        let header = app
            .doc
            .code_header_rect(app.editor_area, scroll, 0)
            .unwrap();
        let (x, y) = (
            header.right + 4.0,
            header.bottom
                + crate::ui::document::code_pad_y()
                + TextStyle::DocumentMono.line_height() / 2.0,
        );
        assert!(app.editor_area.contains(x, y));
        assert!(
            !app.scrollbar_hit(x, y),
            "the fixture must click outside the scrollbar hotzone"
        );
        app.on_click(x, y);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().cursor(),
            source.len()
        );
        app.end_drag_at(x, y);
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(buffer.cursor(), source.len());
        assert!(!buffer.has_selection());
        assert_eq!(buffer.text(), source);
        assert!(app.on_key_down(HWND::default(), 0x0d, false, false, false));
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            format!("{source}\n")
        );
    }
}

#[test]
fn table_enter_moves_down_shift_enter_adds_br_and_last_cell_tab_appends_row() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("表格按键.md");
        let source = "# 表格\n\n| 姓名 | 备注 |\n| --- | --- |\n| 张三 | 一行 |\n| 李四 | 二行 |\n";
        std::fs::write(&path, source).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();

        // 点击第 1 数据行第 2 列（"一行"）
        let cells = app.doc.table_cells(
            app.editor_area,
            app.shell.active().unwrap().buffer().unwrap().text(),
            app.shell.active_scroll(),
        );
        let row1_col2 = cells[3].clone();
        app.begin_table_cell(row1_col2.clone(), row1_col2.rect.right - 6.0);
        app.table_editing
            .as_mut()
            .unwrap()
            .field
            .buffer
            .set_cursor("一行".len(), false);

        // 1. Shift+Enter 在单元格内软换行，不跳出表格。
        assert!(app.on_edit_key(13, true, false));
        assert_eq!(app.focus, Focus::TableCell);
        assert!(app.on_char('续'));
        assert_eq!(app.table_editing.as_ref().unwrap().field.text(), "一行\n续");

        // 2. 按普通 Enter：提交 `<br>` 并下移到第 2 数据行同列（"二行"），不跳出表格。
        assert!(app.on_edit_key(13, false, false));
        app.paint(HWND::default()).unwrap();
        assert_eq!(app.focus, Focus::TableCell);
        assert_eq!(app.table_editing.as_ref().unwrap().field.text(), "二行");
        assert!(app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .contains("| 张三 | 一行<br>续 |"));

        // 3. 在表格最后一格（"二行"）按 Tab：在表底续建新行并落入新行第 1 列。
        assert!(app.on_edit_key(9, false, false));
        app.paint(HWND::default()).unwrap();
        assert_eq!(app.focus, Focus::TableCell);
        assert!(app.on_char('王'));
        assert!(app.commit_table_cell());
        let final_text = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(
            final_text.contains("| 李四 | 二行 |\n| 王 |  |"),
            "Tab on last cell must append a new row and focus col 0: {final_text}"
        );

        // 4. 再次点击含 `<br>` 的单元格，解码回可见换行 `\n` 而非暴露原始 `<br>`
        app.paint(HWND::default()).unwrap();
        let updated_cells =
            app.doc
                .table_cells(app.editor_area, &final_text, app.shell.active_scroll());
        let br_cell = updated_cells[3].clone();
        app.begin_table_cell(br_cell.clone(), br_cell.rect.left + 12.0);
        assert_eq!(app.table_editing.as_ref().unwrap().field.text(), "一行\n续");

        // 5. Ctrl+Enter 显式跳出表格并在表底插入新段落
        assert!(app.on_edit_key(13, false, true));
        assert_eq!(app.focus, Focus::Main);
    }
}

#[test]
fn code_block_multiline_selection_tab_indents_and_shift_tab_outdents_without_deleting_code() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("代码缩进.md");
        let code_lines: String = (1..=15).map(|i| format!("let line_{i} = {i};\n")).collect();
        let source = format!("```rust\n{code_lines}```\n");
        std::fs::write(&path, &source).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.focus = Focus::Main;
        app.editor_engaged = true;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();

        // 选中全部 15 行代码正文
        {
            let buf = app.shell.active_buffer_mut().unwrap();
            let start = buf.text().find("let line_1 =").unwrap();
            let end = buf.text().find("let line_15 = 15;").unwrap() + "let line_15 = 15;".len();
            buf.set_cursor(start, false);
            buf.set_cursor(end, true);
        }

        // 按 Tab：15 行统一右移两格，绝不清空代码，且选区保持激活
        assert!(app.on_edit_key(9, false, false));
        {
            let buf = app.shell.active().unwrap().buffer().unwrap();
            for i in 1..=15 {
                assert!(
                    buf.text().contains(&format!("\n  let line_{i} = {i};")),
                    "line {i} must be indented by 2 spaces: {}",
                    buf.text()
                );
            }
            assert!(buf.has_selection(), "selection must stay active after Tab");
        }

        // 再按 Tab 一次（共 4 格），随后按 Shift+Tab 反缩进回 2 格
        assert!(app.on_edit_key(9, false, false));
        assert!(app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .contains("\n    let line_1 = 1;"));

        assert!(app.on_edit_key(9, true, false));
        assert!(app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .contains("\n  let line_1 = 1;"));
        assert!(app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .contains("\n  let line_15 = 15;"));

        // 再次按 Shift+Tab 后，文本应恢复到缩进前的内容。
        assert!(app.on_edit_key(9, true, false));
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
    }
}

fn minimal_png_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&width.to_be_bytes());
    png.extend_from_slice(&height.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0]);
    png
}

#[test]
fn table_cell_paste_image_stores_asset_and_renders_image_in_draw_list() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("图表格.mc");
        let original = "| 名称 | 预览 |\n| --- | --- |\n| 截图 |  |\n";
        std::fs::write(&path, original).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();

        let cells = app
            .doc
            .table_cells(app.editor_area, original, app.shell.active_scroll());
        let target = cells.last().unwrap().clone();
        app.begin_table_cell_at(
            target.clone(),
            target.rect.left + 8.0,
            target.rect.top + 8.0,
        );
        app.sync_input_scopes();
        assert_eq!(app.focus, Focus::TableCell);

        let png = minimal_png_bytes(120, 80);
        assert!(app.clipboard_paste_mode_with(
            false,
            || None,
            || None,
            || Ok(Some(png.clone())),
            || Ok(None),
        ));
        app.paint(HWND::default()).unwrap();

        let after = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(
            after.contains("![](./assets/") && after.contains(".png)"),
            "expected pasted image markdown inside table cell, got: {after}"
        );
        // 排版层产出单元格图片（inline_images 或旧字段 image），绘制层提交 DrawCmd::Image
        let has_cell_image = app.doc.layout_lines().iter().any(|line| {
            line.table_cells.iter().any(|c| {
                c.lines
                    .iter()
                    .any(|l| l.image.is_some() || !l.inline_images.is_empty())
            })
        });
        assert!(has_cell_image, "expected table cell image in layout");
        let has_draw_image = app.list.cmds().iter().any(|cmd| {
            matches!(cmd, crate::ui::draw::DrawCmd::Image { src, .. } if src.contains("assets"))
        });
        assert!(
            has_draw_image,
            "expected DrawCmd::Image emitted for table cell"
        );

        // 单步撤销回到原始表格源码
        assert!(app.shell.active_buffer_mut().unwrap().undo());
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            original
        );
    }
}

#[test]
fn table_borders_popup_applies_custom_borders_and_preserves_future_metadata() {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("框线.mc");
        let source = concat!(
            "# 样式测试\n\n",
            "<!-- mochi-future-ext mode=\"experimental\" -->\n",
            "<!-- mochi-table v=\"2\" borders=\"all\" zebra=\"true\" -->\n",
            "| A | B |\n",
            "| --- | --- |\n",
            "| 1 | 2 |\n",
        );
        std::fs::write(&path, source).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.sync_state();
        app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();

        // 未知的未来扩展注释不会作为正文段落渲染
        assert!(!app.doc.parsed().blocks.iter().any(|b| {
            matches!(&b.block, crate::ui::document::Block::Paragraph(s) if s.contains("mochi-"))
        }));

        let at = source.find("| A | B |").unwrap();
        app.run_menu_action(MenuAction::TableBorders(at));
        app.sync_input_scopes();
        assert!(app.overlays.table_borders_popup.is_some());

        let viewport = app.renderer.viewport();
        let three_line = app
            .overlays
            .table_borders_popup
            .as_ref()
            .unwrap()
            .preset_rects(viewport)
            .into_iter()
            .find(|(p, _)| *p == mochi_core::table_style::TableBorderPreset::ThreeLine)
            .unwrap()
            .1;
        assert!(app.on_table_borders_down(
            (three_line.left + three_line.right) * 0.5,
            (three_line.top + three_line.bottom) * 0.5,
        ));
        let left_edge = app
            .overlays
            .table_borders_popup
            .as_ref()
            .unwrap()
            .edge_rects(viewport)
            .into_iter()
            .find(|(e, _)| *e == crate::ui::table_borders_popup::EdgeKind::Left)
            .unwrap()
            .1;
        assert!(app.on_table_borders_down(
            (left_edge.left + left_edge.right) * 0.5,
            (left_edge.top + left_edge.bottom) * 0.5,
        ));
        let (_, _, apply) = app
            .overlays
            .table_borders_popup
            .as_ref()
            .unwrap()
            .footer_rects(viewport);
        assert!(app.on_table_borders_down(
            (apply.left + apply.right) * 0.5,
            (apply.top + apply.bottom) * 0.5,
        ));
        assert!(app.overlays.table_borders_popup.is_none());
        app.paint(HWND::default()).unwrap();

        let after = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(after.contains("<!-- mochi-future-ext mode=\"experimental\" -->"));
        assert!(after.contains("v=\"2\""));
        assert!(after.contains("borders=\"top,bottom,left,header\""));
        assert!(after.contains("zebra=\"true\""));
        assert!(mochi_core::document_format::requires_mochi_format(&after));

        // 布局中的 TableRow 装饰携带精确的新框线配置
        let row_borders = app
            .doc
            .layout_lines()
            .iter()
            .find_map(|line| match line.decoration {
                crate::ui::document::Decoration::TableRow { borders, .. } => Some(borders),
                _ => None,
            });
        assert_eq!(
            row_borders,
            Some(mochi_core::table_style::TableBorders {
                top: true,
                bottom: true,
                left: true,
                right: false,
                header: true,
                inner_h: false,
                inner_v: false,
            })
        );

        // mochi-blocks 块 ID 转换将 block marker 放在表格扩展元数据之前，不拆分注释与表格
        let converted = mochi_blocks::model::Document::import("table-style", &after)
            .unwrap()
            .render_with_ids();
        let table_meta_at = converted.find("<!-- mochi-table").unwrap();
        let last_block_marker_before = converted[..table_meta_at]
            .rfind("<!-- mochi:block")
            .unwrap();
        assert!(last_block_marker_before < table_meta_at);
    }
}

use super::*;

fn with_editor(source: &str, test: impl FnOnce(&mut App)) {
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    {
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            root.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&root, || {}).unwrap();
        let path = root.join("note.md");
        std::fs::write(&path, source).unwrap();
        assert!(app.shell.open_file(&path));
        app.state.view = WorkspaceView::Editor;
        app.focus = Focus::Main;
        app.editor_engaged = true;
        app.sync_state();
        test(&mut app);
    }
}

#[test]
fn formatted_clipboard_html_resolves_reference_fragments_without_copying_definitions() {
    let original = "[full][id] [id][] [id] [missing] [inline](/local)\n\n[id]: https://example.test/doc?a=1&amp;b=2 \"A &amp; B\"\n";
    let mut buffer = crate::ui::editor::TextBuffer::new(original);
    buffer.set_cursor(0, false);
    buffer.set_cursor(original.find('\n').unwrap(), true);
    let selected = crate::ui::rich::selected_markdown(&buffer);
    assert_eq!(selected, original.lines().next().unwrap());
    let parsed = crate::ui::document::parse_ranged(original);
    let html = formatted_clipboard_html(&selected, &parsed.references);
    assert_eq!(
        html.matches("href=\"https://example.test/doc?a=1&amp;b=2\"")
            .count(),
        3
    );
    assert_eq!(html.matches("title=\"A &amp; B\"").count(), 3);
    assert!(html.contains(">full</a>"));
    assert!(html.contains("[missing]"));
    assert!(html.contains("href=\"/local\">inline</a>"));
    assert_eq!(buffer.text(), original);
}

#[test]
fn formatted_table_cell_clipboard_html_uses_its_parent_document_context() {
    let original = "| Link |\n| --- |\n| [cell][id] |\n\n[id]: /parent \"Parent title\"\n";
    let parsed = crate::ui::document::parse_ranged(original);
    let html = formatted_clipboard_html("[cell][id]", &parsed.references);
    assert_eq!(
        html,
        "<p><a href=\"/parent\" title=\"Parent title\">cell</a></p>\n"
    );
}

#[test]
fn formatted_copy_restores_partial_marks_and_failed_cut_keeps_source() {
    with_editor("前 **中文😀加粗** 后", |app| {
        let buffer = app.shell.active_buffer_mut().unwrap();
        let start = buffer.text().find("中文").unwrap();
        buffer.set_cursor(start, false);
        buffer.set_cursor(start + "中文😀".len(), true);
        let before = buffer.text().to_owned();
        let area = Rect::new(0.0, 0.0, 800.0, 600.0);
        app.doc
            .ensure(area, app.shell.active_tab(), Some(&before), None);
        assert!(app.clipboard_copy_formatted_with(true, |plain, html| {
            assert_eq!(plain, "中文😀");
            assert!(html.unwrap().contains("<strong>中文😀</strong>"));
            false
        }));
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), before);
        let error_message = app.status_bar.toast.message.clone();
        let history_count = app.notifications.view.history.entries.len();
        app.take_timer_requests();
        assert!(app.clipboard_copy_formatted_with(true, |_, _| true));
        assert_eq!(app.status_bar.toast.message, error_message);
        assert_eq!(app.notifications.view.history.entries.len(), history_count);
        assert!(!app
            .take_timer_requests()
            .iter()
            .any(|(id, _)| *id == platform::TIMER_TOAST));
        assert!(!app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .contains("中文😀"));
        assert!(app.shell.active_buffer_mut().unwrap().undo());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), before);
    });
}

#[test]
fn repeated_formatted_copy_stays_quiet() {
    with_editor("x", |app| {
        app.shell.active_buffer_mut().unwrap().select_all();
        let history_count = app.notifications.view.history.entries.len();
        app.take_timer_requests();
        for _ in 0..2 {
            assert!(app.clipboard_copy_formatted_with(false, |_, _| true));
            assert!(app.status_bar.toast.message.is_empty());
            assert!(app.status_bar.timer.is_none());
            assert_eq!(app.notifications.view.history.entries.len(), history_count);
            assert!(!app
                .take_timer_requests()
                .iter()
                .any(|(id, _)| *id == platform::TIMER_TOAST));
        }
    });
}

#[test]
fn multiline_paste_preserves_spacing_and_undo_for_lf_and_crlf() {
    for newline in ["\n", "\r\n"] {
        let original = format!("前文后文{newline}");
        with_editor(&original, |app| {
            for (text, plain, html) in [
                ("甲\n乙\n\n丙", false, false),
                ("甲\r\n乙\r\n\r\n丙", true, false),
                ("<p>甲</p><p>乙</p><p><br></p><p>丙</p>", false, true),
            ] {
                app.shell
                    .active_buffer_mut()
                    .unwrap()
                    .set_cursor("前文".len(), false);
                if html {
                    let source = crate::ui::paste::from_html(text).unwrap();
                    assert!(app.insert_formatted_clipboard_content(&source));
                } else {
                    assert!(app.insert_clipboard_content(text, plain));
                }
                let buffer = app.shell.active_buffer_mut().unwrap();
                assert_eq!(
                    buffer.text(),
                    format!("前文甲{newline}乙{newline}{newline}丙后文{newline}")
                );
                assert!(buffer.undo());
                assert_eq!(buffer.text(), original);
            }
        });
    }
}

#[test]
fn rich_paste_preserves_html_structure_and_is_one_undo_step() {
    with_editor("原文\r\n", |app| {
        app.shell.active_buffer_mut().unwrap().set_cursor(0, false);
        let source = crate::ui::paste::from_html(
            "<p><strong>中文</strong> <em>格式</em></p><ul><li>条目</li></ul>",
        )
        .unwrap();
        assert!(app.insert_formatted_clipboard_content(&source));
        let buffer = app.shell.active_buffer_mut().unwrap();
        assert!(crate::ui::text::parse_inline(buffer.text())
            .iter()
            .any(|run| run.text.contains("中文")
                && run.emphasis.base() == crate::ui::text::Emphasis::Bold));
        assert!(buffer.text().contains("条目"));
        assert!(!buffer.text().replace("\r\n", "").contains('\n'));
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "原文\r\n");
    });
}

#[test]
fn formula_paste_creates_a_block_between_paragraphs_and_undo_restores_crlf() {
    with_editor("前文后文\r\n", |app| {
        app.shell
            .active_buffer_mut()
            .unwrap()
            .set_cursor("前文".len(), false);
        let tex = r"S = \sum\_{i=1}^{n} w\_i s\_i, \qquad \sum\_{i=1}^{n} w\_i = 1";
        assert!(app.insert_clipboard_content(tex, false));
        let buffer = app.shell.active_buffer_mut().unwrap();
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        assert!(parsed.blocks.iter().any(|block| matches!(&block.block,
            crate::ui::document::Block::Math(value) if value.contains(r"\sum_{i=1}^{n} w_i"))));
        assert!(buffer.text().starts_with("前文\r\n\r\n$$\r\n"));
        assert!(buffer.text().ends_with("\r\n$$\r\n\r\n后文\r\n"));
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "前文后文\r\n");
    });
}

#[test]
fn formula_paste_leaves_plain_source_code_and_form_fields_literal() {
    let tex = r"\sum_{i=1}^{n} w_i";
    with_editor("", |app| {
        app.insert_clipboard_content(tex, true);
        assert!(!crate::ui::document::parse_ranged(
            app.shell.active().unwrap().buffer().unwrap().text()
        )
        .blocks
        .iter()
        .any(|block| matches!(block.block, crate::ui::document::Block::Math(_))));
    });
    with_editor("```latex\n\n```", |app| {
        app.shell.active_buffer_mut().unwrap().set_cursor(9, false);
        app.insert_clipboard_content(tex, false);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            format!("```latex\n{tex}\n```")
        );
    });
    with_editor("", |app| {
        if let TabKind::File { source_mode, .. } = &mut app.shell.active_mut().unwrap().kind {
            *source_mode = true;
        }
        app.insert_clipboard_content(tex, false);
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), tex);
        app.focus = Focus::AiInput;
        app.insert_clipboard_content(tex, false);
        assert_eq!(app.ai.panel.input.text(), tex);
    });
}

fn open_formula(app: &mut App) {
    app.paint(HWND::default()).unwrap();
    let rect = app
        .list
        .cmds()
        .iter()
        .find_map(|cmd| match cmd {
            crate::ui::draw::DrawCmd::Math { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("rendered formula");
    app.on_click(
        rect.left + rect.width() / 2.0,
        rect.top + rect.height() / 2.0,
    );
    assert!(app.overlays.dialog.is_none());
    assert_eq!(app.focus, Focus::Math);
    assert!(app.math_editing.is_some());
}

#[test]
fn inline_formula_editor_saves_multiline_drafts_and_cancels_without_losing_source() {
    let original = "$$\r\nx^2\r\n$$\r\n";
    with_editor(original, |app| {
        app.renderer.prepare_snapshot(1280, 900, 96.0).unwrap();
        open_formula(app);
        app.math_editing.as_mut().unwrap().field.select_all();
        let draft = "\\begin{aligned}\nS &= \\sum_i w_i s_i \\\\\n\\sum_i w_i &= 1\n\\end{aligned}";
        assert!(app.insert_clipboard_content(draft, false));
        assert_eq!(app.math_editing.as_ref().unwrap().field.text(), draft);
        // 在多行 $$ 公式中普通 Enter 直接换行（不踢出编辑态），底部同时绘出实时公式预览卡
        assert!(app.on_edit_key(13, false, false));
        assert!(app.math_editing.is_some());
        assert_eq!(
            app.math_editing.as_ref().unwrap().field.text(),
            format!("{draft}\n")
        );
        app.paint(HWND::default()).unwrap();
        assert!(app.math_edit_rect().is_some());
        let field_rect = app.math_edit_rect().unwrap();
        assert!(
            app.list.cmds().iter().any(|cmd| matches!(
                cmd,
                crate::ui::draw::DrawCmd::Math { rect, .. } if rect.top > field_rect.bottom
            )),
            "live preview card must render math below the multiline formula editor"
        );
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            original
        );
        assert!(app.on_edit_key(8, false, false));
        // Ctrl+Enter 确认提交多行公式
        assert!(app.on_edit_key(13, false, true));
        let saved = format!("$$\r\n{}\r\n$$\r\n", draft.replace('\n', "\r\n"));
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), saved);
        open_formula(app);
        app.math_editing.as_mut().unwrap().field.set_text(r"\frac{");
        assert!(app.on_edit_key(27, false, false));
        assert!(app.math_editing.is_none());
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), saved);
        assert!(app.shell.active_buffer_mut().unwrap().undo());
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            original
        );
    });
}

#[test]
fn inline_formula_editor_supports_pointer_selection_scroll_and_keyboard_navigation() {
    with_editor("$$\nx^2\n$$", |app| {
        app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
        open_formula(app);
        let lines = (0..50)
            .map(|i| format!("x_{i} + y_{i}\n"))
            .collect::<String>();
        app.math_editing.as_mut().unwrap().field.set_text(&lines);
        app.on_edit_key(36, false, true);
        app.paint(HWND::default()).unwrap();
        let rect = app.math_edit_rect().unwrap();
        app.on_click(rect.left + 12.0, rect.top + 12.0);
        app.on_mouse_move(rect.left + 80.0, rect.top + 60.0);
        assert!(app
            .math_editing
            .as_ref()
            .unwrap()
            .field
            .buffer
            .has_selection());
        app.drag = None;
        app.on_edit_key(36, false, true);
        app.on_edit_key(40, false, false);
        assert_eq!(
            app.math_editing.as_ref().unwrap().field.buffer.cursor(),
            lines.find('\n').unwrap() + 1
        );
        app.on_wheel(rect.left + 30.0, rect.top + 30.0, -480);
        app.paint(HWND::default()).unwrap();
        app.on_click(rect.left + 12.0, rect.top + 12.0);
        assert!(app.math_editing.as_ref().unwrap().field.buffer.cursor() > 40);
        app.on_edit_key(27, false, false);
        assert!(app.drag.is_none());
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "$$\nx^2\n$$"
        );
    });
}

#[test]
fn inline_formula_text_input_and_ime_keep_dollars_and_one_paragraph() {
    let source = "前 $x$ 后";
    with_editor(source, |app| {
        app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
        open_formula(app);
        assert!(app.on_edit_key(0x41, false, true));
        app.on_ime_start();
        app.on_ime_composition("y", 1);
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
        app.on_ime_commit("y");
        assert!(app.on_edit_key(13, false, false));
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "前 $y$ 后"
        );
        assert!(app.on_char('z'));
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "前 $y$z 后"
        );
    });
}

#[test]
fn shortening_formula_source_covers_the_entire_original_formula_before_painting() {
    let tex = ["x"; 8].join("+");
    let source = format!("前 ${tex}$ 后");
    with_editor(&source, |app| {
        app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        let range = source.find('$').unwrap()..source.rfind('$').unwrap() + 1;
        let anchor = app
            .doc
            .math_rect(
                app.editor_area,
                &source,
                app.shell.active_scroll(),
                range.clone(),
            )
            .unwrap();
        assert!(anchor.width() > 96.0);
        app.begin_math_edit(range, &tex, false);
        app.math_editing.as_mut().unwrap().field.set_text("y");
        let field_rect = app.math_edit_rect().unwrap();
        assert!(field_rect.width() >= anchor.width());
        app.paint(HWND::default()).unwrap();
        let commands = app.list.cmds();
        let original = commands
            .iter()
            .position(|cmd| {
                matches!(cmd,
            crate::ui::draw::DrawCmd::Math { tex: original, .. } if original == &tex)
            })
            .unwrap();
        let background = theme::configured_palette(app.state.dark).area_main_default;
        let mask = commands
            .iter()
            .enumerate()
            .skip(original + 1)
            .find_map(|(index, cmd)| {
                matches!(cmd, crate::ui::draw::DrawCmd::Rect { rect, color }
                if *rect == anchor && *color == background)
                .then_some(index)
            })
            .expect("original formula is covered with the document background");
        assert!(commands.iter().skip(mask + 1).any(|cmd| matches!(cmd,
            crate::ui::draw::DrawCmd::Surface { rect, .. } if *rect == field_rect)));
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
    });
}

#[test]
fn formula_external_changes_discard_stale_edits_and_release_focus() {
    with_editor("前 $x$ 后", |app| {
        app.begin_math_edit("前 ".len().."前 $x$".len(), "x", false);
        app.math_editing.as_mut().unwrap().field.set_text("draft");
        app.shell
            .active_buffer_mut()
            .unwrap()
            .replace_range(0.."前".len(), "外部更新");
        let changed = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(app.math_edit_rect().is_none());
        app.sync_input_scopes();
        assert!(app.math_editing.is_none());
        assert_eq!(app.focus, Focus::Main);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            changed
        );
    });
}

#[test]
fn formula_tab_switch_and_close_never_leave_a_hidden_field_focused() {
    for close in [false, true] {
        with_editor("前 $x$ 后", |app| {
            let first = app.shell.active_tab().unwrap();
            let first_id = app.shell.active_tab_id().unwrap();
            app.begin_math_edit("前 ".len().."前 $x$".len(), "x", false);
            app.math_editing.as_mut().unwrap().field.set_text("y");
            let second = app.active_file_path().unwrap().with_file_name("other.md");
            std::fs::write(&second, "新文档").unwrap();
            assert!(app.shell.open_file(&second));
            if close {
                app.shell.close_tab(first);
            }
            app.sync_input_scopes();
            assert!(app.math_editing.is_none());
            assert_eq!(app.focus, Focus::Main);
            assert_eq!(
                app.shell.active().unwrap().buffer().unwrap().text(),
                "新文档"
            );
            if !close {
                let buffer = app
                    .shell
                    .tabs()
                    .iter()
                    .find(|tab| tab.id == first_id)
                    .unwrap()
                    .buffer()
                    .unwrap();
                assert_eq!(buffer.text(), "前 $y$ 后");
            }
        });
    }
}

#[test]
fn direct_save_commits_the_active_formula_field() {
    with_editor("前 $x$ 后", |app| {
        app.begin_math_edit("前 ".len().."前 $x$".len(), "x", false);
        app.math_editing.as_mut().unwrap().field.set_text("y");
        assert!(app.save_active());
        assert!(app.math_editing.is_none());
        assert_eq!(
            std::fs::read_to_string(app.active_file_path().unwrap()).unwrap(),
            "前 $y$ 后"
        );
    });
}

#[test]
fn details_header_title_and_empty_space_toggle_but_menu_still_opens() {
    let source = "<details open>\n<summary>标题</summary>\n\n内容\n\n</details>\n";
    with_editor(source, |app| {
        let _snapshot = app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        let area = app.editor_area;
        let x = area.left + crate::ui::editor_preferences::current().padding_left + 80.0;
        let y = (area.top as i32..area.bottom as i32)
            .map(|y| y as f32)
            .find(|y| {
                app.doc
                    .container_at(area, app.shell.active_scroll(), x, *y)
                    .is_some()
            })
            .unwrap();
        app.on_click(x, y);
        assert!(
            !crate::ui::containers::scan(app.shell.active().unwrap().buffer().unwrap().text())[0]
                .open
        );
        assert!(app.overlays.menu.is_none());
        app.paint(HWND::default()).unwrap();
        let right = area.left
            + crate::ui::editor_preferences::current().padding_left
            + crate::ui::document::content_width(area);
        app.on_click(right - 70.0, y);
        assert!(
            crate::ui::containers::scan(app.shell.active().unwrap().buffer().unwrap().text())[0]
                .open
        );
        app.paint(HWND::default()).unwrap();
        app.on_click(right - 18.0, y);
        assert!(app.overlays.menu.is_some());
        assert!(
            crate::ui::containers::scan(app.shell.active().unwrap().buffer().unwrap().text())[0]
                .open
        );
    });
}

#[test]
fn plain_paste_is_literal_in_rendered_document_but_code_keeps_raw_bytes() {
    with_editor("", |app| {
        assert!(app.insert_clipboard_content("# 标题\n**文字**", true));
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert!(!matches!(
            crate::ui::document::parse_ranged(buffer.text()).blocks[0].block,
            crate::ui::document::Block::Heading { .. }
        ));
        assert!(buffer.text().contains("文字"));
    });
    with_editor("```text\n\n```", |app| {
        app.shell.active_buffer_mut().unwrap().set_cursor(8, false);
        assert!(app.insert_clipboard_content("**literal**", true));
        assert!(app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .contains("\n**literal**\n"));
    });
}

#[test]
fn source_and_form_paste_are_plain_and_menu_exposes_both_actions() {
    with_editor("", |app| {
        if let TabKind::File { source_mode, .. } = &mut app.shell.active_mut().unwrap().kind {
            *source_mode = true;
        }
        app.insert_clipboard_content("**source**", true);
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "**source**"
        );
        app.focus = Focus::AiInput;
        app.insert_clipboard_content("# 原样\n第二行", true);
        assert_eq!(app.ai.panel.input.text(), "# 原样\n第二行");
    });
    let items = App::clipboard_menu_items();
    assert!(items
        .iter()
        .any(|item| matches!(item.action, MenuAction::EditorPaste)));
    assert!(items
        .iter()
        .any(|item| matches!(item.action, MenuAction::EditorPastePlain)));
}

#[test]
fn one_character_paste_does_not_merge_with_adjacent_typing() {
    with_editor("", |app| {
        app.shell.active_buffer_mut().unwrap().insert("a");
        app.insert_clipboard_content("b", true);
        app.shell.active_buffer_mut().unwrap().insert("c");
        let buffer = app.shell.active_buffer_mut().unwrap();
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "ab");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "a");
    });
}

#[test]
fn rich_paste_renders_with_the_native_document_renderer() {
    with_editor("", |app| {
        let html = r#"<h2>格式粘贴验证</h2><p>普通文字 <strong>粗体</strong> <em>斜体</em> <u>下划线</u> <span style="color:#de4a49">颜色</span></p><ul><li>保留列表结构</li><li>中文与 emoji 😀</li></ul><pre><code class="language-rust">let message = "保留代码缩进";
println!("{}", message);</code></pre><table><tr><th>项目</th><th>状态</th></tr><tr><td>格式粘贴</td><td><strong>保留格式</strong></td></tr></table>"#;
        let source = crate::ui::paste::from_html(html).unwrap();
        assert!(app.insert_formatted_clipboard_content(&source));
        let snapshot = app.renderer.prepare_snapshot(1200, 1050, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/paste-block-acceptance/rich-paste.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        app.renderer.save_snapshot(&snapshot, &path).unwrap();
    });
}

#[test]
fn formatted_block_paste_keeps_surrounding_paragraphs_and_one_undo() {
    with_editor("前文后文", |app| {
        app.shell
            .active_buffer_mut()
            .unwrap()
            .set_cursor("前文".len(), false);
        let source =
            crate::ui::paste::from_html("<pre><code class='language-rust'>let x = 1;</code></pre>")
                .unwrap();
        assert!(app.insert_formatted_clipboard_content(&source));
        let buffer = app.shell.active_buffer_mut().unwrap();
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        assert!(parsed.blocks.iter().any(|block|matches!(&block.block,crate::ui::document::Block::Code { lang, lines } if lang=="rust" && lines==&vec!["let x = 1;".to_owned()])));
        assert!(buffer.text().starts_with("前文\n\n"));
        assert!(buffer.text().ends_with("\n\n后文"));
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "前文后文");
    });
}

#[test]
fn table_context_paste_targets_the_clicked_cell_and_undo_restores_document() {
    let original = "| 名称 | 状态 |\n| --- | --- |\n| 文档 | 待办 |\n";
    with_editor(original, |app| {
        let _snapshot = app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        let cell = app
            .doc
            .table_cells(app.editor_area, original, app.shell.active_scroll())
            .pop()
            .unwrap();
        app.on_right_click(cell.rect.right - 8.0, cell.rect.top + 12.0);
        assert_eq!(app.focus, Focus::TableCell);
        // Menu dispatch takes the menu before delivering paste to the selected cell.
        assert!(app
            .overlays
            .menu
            .take()
            .unwrap()
            .items
            .iter()
            .any(|item| matches!(item.action, MenuAction::EditorPastePlain)));
        app.table_editing
            .as_mut()
            .unwrap()
            .field
            .buffer
            .select_all();
        assert!(app.insert_clipboard_content("**原样** | $x$", true));
        assert!(app.commit_table_cell());
        let buffer = app.shell.active_buffer_mut().unwrap();
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        let crate::ui::document::Block::Table { rows, .. } = &parsed.blocks[0].block else {
            panic!("paste must preserve table structure")
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].len(), 2);
        let visible = crate::ui::text::parse_inline(&rows[1][1])
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>();
        assert_eq!(visible, "**原样** | $x$");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), original);
    });
}

#[test]
fn native_context_menus_hit_real_function_blocks_and_plain_paste() {
    with_editor("```rust\nlet n = 1;\n```\n\n---\n\n$$\nx^2\n$$\n", |app| {
        let snapshot = app.renderer.prepare_snapshot(1200, 900, 96.0).unwrap();
        app.state.sidebar_visible = false;
        app.state.ai_panel_open = false;
        app.paint(HWND::default()).unwrap();
        let target = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/paste-block-acceptance/native-context-menu.png");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        app.renderer.save_snapshot(&snapshot, &target).unwrap();
        let mut hits = std::collections::BTreeMap::new();
        let area = app.editor_area;
        for y in (area.top as usize..area.bottom as usize).step_by(3) {
            let x = area.left + 100.0;
            if let Some((_, start, false)) =
                app.doc
                    .block_handle(area, app.shell.active_scroll(), x, y as f32)
            {
                hits.entry(start).or_insert((x, y as f32));
            }
        }
        let starts =
            crate::ui::document::parse_ranged(app.shell.active().unwrap().buffer().unwrap().text())
                .blocks
                .into_iter()
                .filter(|block| {
                    matches!(
                        block.block,
                        crate::ui::document::Block::Code { .. }
                            | crate::ui::document::Block::Divider
                            | crate::ui::document::Block::Math(_)
                    )
                })
                .map(|block| block.start)
                .collect::<Vec<_>>();
        assert_eq!(starts.len(), 3);
        for start in starts {
            let (x,y)=*hits.get(&start).unwrap_or_else(||panic!("function block {start} must be visible and hittable; actual {hits:?}; area {area:?}"));
            app.shell.active_buffer_mut().unwrap().set_cursor(0, false);
            app.overlays.menu = None;
            app.on_right_click(x, y);
            let menu = app
                .overlays
                .menu
                .as_ref()
                .expect("right-click must open a native menu");
            assert!(menu
                .items
                .iter()
                .any(|item| matches!(item.action,MenuAction::Block(s,super::editor_blocks::BlockEdit::Delete) if s==start)));
            assert!(menu
                .items
                .iter()
                .any(|item| matches!(item.action,MenuAction::Block(s,super::editor_blocks::BlockEdit::InsertBelow) if s==start)));
        }
        app.overlays.menu = None;
        app.shell.active_buffer_mut().unwrap().select_all();
        app.on_right_click(area.right - 30.0, area.bottom - 30.0);
        assert!(app
            .overlays
            .menu
            .as_ref()
            .unwrap()
            .items
            .iter()
            .any(|item| matches!(item.action, MenuAction::EditorPastePlain)));
        app.paint(HWND::default()).unwrap();
        app.renderer.save_snapshot(&snapshot, &target).unwrap();
    });
}

#[test]
fn pasting_vscode_html_into_code_or_math_forces_plain_text_and_preserves_indentation() {
    let vscode_html = r#"<div style="color:#cccccc;background-color:#1f1f1f"><span style="color:#569cd6">    let</span> <span style="color:#9cdcfe">indent</span> = 1;</div>"#;
    let raw_code = "    let indent = 1;\n        let nested = 2;";

    with_editor("```rust\n\n```\n", |app| {
        app.shell.active_buffer_mut().unwrap().set_cursor(8, false);
        assert!(app.clipboard_paste_mode_with(
            false,
            || Some(raw_code.to_owned()),
            || Some(vscode_html.to_owned()),
            || Ok(None),
            || Ok(None),
        ));
        let text = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(
            !text.contains("<span"),
            "code block must never receive HTML spans: {text}"
        );
        assert_eq!(text, format!("```rust\n{raw_code}\n```\n"));
    });

    with_editor("$$\n\n$$\n", |app| {
        app.shell.active_buffer_mut().unwrap().set_cursor(3, false);
        assert!(app.clipboard_paste_mode_with(
            false,
            || Some("    x_1 + x_2".to_owned()),
            || Some("<span style=\"color:#f00\">    x_1 + x_2</span>".to_owned()),
            || Ok(None),
            || Ok(None),
        ));
        let text = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert_eq!(text, "$$\n    x_1 + x_2\n$$\n");
    });
}

#[test]
fn browser_copy_single_image_prefers_local_png_bitmap_over_remote_img_html() {
    // 合法 1x1 PNG 头（通过 imginfo::dimensions_from_bytes 校验）
    let minimal_png: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, // sig
        0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R', // IHDR len + tag
        0x00, 0x00, 0x00, 0x01, // width = 1
        0x00, 0x00, 0x00, 0x01, // height = 1
        0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89,
    ];
    with_editor("", |app| {
        let png = minimal_png.clone();
        assert!(app.clipboard_paste_mode_with(
            false,
            || None,
            || Some(r#"<img src="https://hotlink.example.com/secret.webp" alt="pic"/>"#.to_owned()),
            move || Ok(Some(png)),
            || Ok(None),
        ));
        let text = app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .to_owned();
        assert!(
            text.contains("./assets/") && !text.contains("hotlink.example.com"),
            "single-img clipboard with bitmap must store local PNG: {text}"
        );

        // 验证跨目录移动笔记后，本地 `./assets/*.png` 随笔记迁往目标文件夹。
        assert!(app.save_active());
        let note_path = app.active_file_path().unwrap();
        let root = note_path.parent().unwrap().to_path_buf();
        let target_dir = root.join("项目").join("2026");
        std::fs::create_dir_all(&target_dir).unwrap();
        let moved_note = target_dir.join("架构.md");
        app.shell.move_path(&note_path, &moved_note).unwrap();

        let assets_in_target: Vec<_> = std::fs::read_dir(target_dir.join("assets"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(
            assets_in_target.len(),
            1,
            "local image must follow moved note"
        );
    });
}

#[test]
fn pasting_url_over_selection_links_it_and_typing_delimiters_pair_wraps_selection() {
    with_editor("请查阅官方文档了解详情", |app| {
        {
            let buf = app.shell.active_buffer_mut().unwrap();
            let start = buf.text().find("官方文档").unwrap();
            buf.set_cursor(start, false);
            buf.set_cursor(start + "官方文档".len(), true);
        }
        assert!(app.clipboard_paste_mode_with(
            false,
            || Some("https://docs.mochi.local/guide".to_owned()),
            || None,
            || Ok(None),
            || Ok(None),
        ));
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "请查阅[官方文档](https://docs.mochi.local/guide)了解详情"
        );
        assert!(app.shell.active_buffer_mut().unwrap().undo());
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "请查阅官方文档了解详情"
        );

        // 选中「详情」连续按 `*` 两次得到 `**详情**`，按 `（` 得到 `（**详情**）` 或分别包裹
        {
            let buf = app.shell.active_buffer_mut().unwrap();
            let start = buf.text().find("详情").unwrap();
            buf.set_cursor(start, false);
            buf.set_cursor(start + "详情".len(), true);
        }
        assert!(app.on_char('*'));
        assert!(app.on_char('*'));
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            "请查阅官方文档了解**详情**"
        );

        // 中文输入法提交全角括号 `（` 与引号 `“` 同样成对包裹选区而非删除选区
        {
            let buf = app.shell.active_buffer_mut().unwrap();
            let start = buf.text().find("查阅").unwrap();
            buf.set_cursor(start, false);
            buf.set_cursor(start + "查阅".len(), true);
        }
        app.on_ime_commit("（");
        assert!(app
            .shell
            .active()
            .unwrap()
            .buffer()
            .unwrap()
            .text()
            .contains("请（查阅）官方文档"));
    });
}

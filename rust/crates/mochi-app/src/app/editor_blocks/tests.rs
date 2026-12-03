use super::*;
use crate::ui::{
    document::{self, Block},
    editor::TextBuffer,
};

#[derive(Clone, Copy)]
enum BlockKind {
    Code,
    Container,
    Table,
    Math,
    Divider,
}

fn block_for(parsed: &document::Parsed, kind: BlockKind) -> &document::RangedBlock {
    parsed
        .blocks
        .iter()
        .find(|block| {
            matches!(
                (&block.block, kind),
                (Block::Code { .. }, BlockKind::Code)
                    | (Block::Container(_), BlockKind::Container)
                    | (Block::Table { .. }, BlockKind::Table)
                    | (Block::Math(_), BlockKind::Math)
                    | (Block::Divider, BlockKind::Divider)
            )
        })
        .expect("fixture block missing")
}

#[test]
fn block_menu_items_share_the_two_requested_actions() {
    let items = App::editor_block_items(37);
    assert!(items
        .iter()
        .any(|item| item.action == MenuAction::BlockParagraphMenu));
    assert!(items
        .iter()
        .any(|item| item.action == MenuAction::BlockFormatMenu));
    assert!(items
        .iter()
        .any(|item| item.action == MenuAction::BlockAiMenu));
    assert!(items.iter().any(|item| item.label == "删除功能块"
        && item.action == MenuAction::Block(37, BlockEdit::Delete)));
    assert!(items.iter().any(|item| {
        item.label == "在功能块下追加一行"
            && item.action == MenuAction::Block(37, BlockEdit::InsertBelow)
    }));
    assert!(items.iter().any(|item| {
        item.label == "在功能块上新增一行"
            && item.action == MenuAction::Block(37, BlockEdit::InsertAbove)
    }));
}

#[test]
fn insert_above_keeps_block_content_and_places_caret_on_empty_row() {
    for newline in ["\n", "\r\n"] {
        let blocks = [
            "# 标题😀",
            "正文😀",
            "- 列表😀",
            "> 引用😀",
            "![图片](picture.png)",
            "---",
            "$$\n公式😀\n$$",
            "```rust\n内容😀\n```",
            "<!-- mochi-code-block title=\"代码\" collapsed=\"true\" -->\n```rust\n内容😀\n```",
            "| 表头 | 状态 |\n| --- | --- |\n| 😀 | 好 |",
            ":::mochi-highlight title=\"提示\"\n内容😀\n:::",
        ];
        for raw in blocks {
            // 用文档头部同时覆盖块是第一个正文块时的边界。
            let header = format!("---{newline}title: 测试{newline}---{newline}");
            let source = format!(
                "{header}{}{newline}{newline}尾部",
                raw.replace('\n', newline)
            );
            let parsed = document::parse_ranged(&source);
            let selected = parsed
                .blocks
                .iter()
                .find(|block| !matches!(block.block, Block::Blank))
                .unwrap();
            let mut buffer = TextBuffer::new(&source);
            assert!(apply_block_edit(
                &mut buffer,
                selected.start,
                BlockEdit::InsertAbove
            ));
            assert_eq!(
                buffer.text(),
                format!("{header}{newline}{}", &source[header.len()..])
            );
            assert_eq!(buffer.selection(), (header.len(), header.len()));
            let parsed = document::parse_ranged(buffer.text());
            assert!(matches!(
                parsed.blocks[parsed.block_at(buffer.cursor()).unwrap()].block,
                Block::Blank
            ));
            assert!(buffer.undo());
            assert_eq!(buffer.text(), source);
            assert!(buffer.redo());
            assert_eq!(buffer.cursor(), header.len());
        }
    }
}

#[test]
fn insert_above_container_child_does_not_split_container() {
    let source = "前文\n:::mochi-highlight title=\"提示\"\n容器内正文\n:::\n后文";
    let parsed = document::parse_ranged(source);
    let child = parsed
        .blocks
        .iter()
        .find(|block| matches!(&block.block, Block::Paragraph(text) if text == "容器内正文"))
        .unwrap();
    let at = source.find(":::mochi-highlight").unwrap();
    let mut buffer = TextBuffer::new(source);
    assert!(apply_block_edit(
        &mut buffer,
        child.start,
        BlockEdit::InsertAbove
    ));
    assert_eq!(
        buffer.text(),
        format!("{}\n{}", &source[..at], &source[at..])
    );
    assert_eq!(buffer.cursor(), at);
    assert_eq!(containers::scan(buffer.text()).len(), 1);
}

#[test]
fn insert_above_preserves_stable_block_identity_and_code_metadata() {
    let marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
    for newline in ["\n", "\r\n"] {
        for block in [
            "# 标题",
            "<!-- mochi-code-block title=\"代码\" -->\n```rust\n内容\n```",
        ] {
            let source = format!(
                "前文{newline}{marker}{newline}{}",
                block.replace('\n', newline)
            );
            let parsed = document::parse_ranged(&source);
            let selected = parsed
                .blocks
                .iter()
                .find(|block| matches!(block.block, Block::Heading { .. } | Block::Code { .. }))
                .unwrap();
            let at = source.find(marker).unwrap();
            let mut buffer = TextBuffer::new(&source);
            assert!(apply_block_edit(
                &mut buffer,
                selected.start,
                BlockEdit::InsertAbove
            ));
            assert_eq!(
                buffer.text(),
                format!("{}{newline}{}", &source[..at], &source[at..])
            );
            assert_eq!(buffer.cursor(), at);
            assert!(buffer.undo());
            assert_eq!(buffer.text(), source);
        }
    }
}

#[test]
fn block_row_shortcuts_use_same_edit_and_do_not_edit_through_settings() {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.open_workspace(&root, || {}).unwrap();
    let source = "# 标题\n\n正文";
    let path = root.join("test.mc");
    std::fs::write(&path, source).unwrap();
    assert!(app.shell.open_file(&path));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.focus = Focus::Main;
    app.editor_engaged = true;
    assert!(app.on_shortcut(HWND::default(), 13, true, true));
    assert!(app
        .shell
        .active_buffer_mut()
        .unwrap()
        .text()
        .starts_with("\n# 标题"));
    app.undo_redo(false);
    assert_eq!(app.shell.active_buffer_mut().unwrap().text(), source);
    assert!(app.on_shortcut(HWND::default(), 13, false, true));
    assert!(app
        .shell
        .active_buffer_mut()
        .unwrap()
        .text()
        .starts_with("# 标题\n\n\n正文"));
    app.undo_redo(false);
    app.open_settings("editor");
    assert!(!app.insert_row_at_active_block(true));
    assert_eq!(app.shell.active_buffer_mut().unwrap().text(), source);
    drop(app);
}

#[test]
fn enter_after_a_fence_creates_a_closed_editable_code_block() {
    let mut buffer = TextBuffer::new("```rust");
    buffer.set_cursor(buffer.text().len(), false);
    assert!(complete_code_fence_on_newline(&mut buffer));
    assert_eq!(buffer.text(), "````rust\n\n````");
    assert_eq!(buffer.cursor(), "````rust\n".len());
    assert!(matches!(
        document::parse(buffer.text()).as_slice(),
        [Block::Code { lang, lines }] if lang == "rust" && lines == &vec![String::new()]
    ));
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "```rust");
    assert_eq!(buffer.cursor(), "```rust".len());
    assert!(!buffer.can_undo());

    let mut closing = TextBuffer::new("````\nbody\n````");
    closing.set_cursor(closing.text().len(), false);
    assert!(!complete_code_fence_on_newline(&mut closing));
}

#[test]
fn undoing_a_typed_code_fence_preserves_surrounding_text_and_prior_edits() {
    for trigger in ["```rust", "···rust", "~~~rust"] {
        let mut buffer = TextBuffer::new("\n后文");
        buffer.insert("前文");
        buffer.insert("\n");
        let start = buffer.cursor();
        for ch in trigger.chars() {
            buffer.expire_undo_coalesce_window();
            buffer.insert(&ch.to_string());
        }
        assert!(complete_code_fence_on_newline(&mut buffer));
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "前文\n\n后文");
        assert_eq!(buffer.selection(), (start, start));
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "前文\n后文");
    }
}

#[test]
fn completing_a_partially_typed_fence_respects_cursor_navigation() {
    let mut buffer = TextBuffer::new("");
    buffer.insert("`");
    buffer.insert("`");
    buffer.set_cursor(0, false);
    buffer.set_cursor(2, false);
    buffer.insert("`");
    assert!(complete_code_fence_on_newline(&mut buffer));
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "``");
    assert_eq!(buffer.cursor(), 2);
}

#[test]
fn completing_an_indented_fence_preserves_existing_markers_when_undone() {
    for existing in ["", "`", "``"] {
        let source = format!("  {existing}原文");
        let cursor = 2 + existing.len();
        let mut buffer = TextBuffer::new(&source);
        buffer.set_cursor(cursor, false);
        for _ in existing.len()..3 {
            buffer.expire_undo_coalesce_window();
            buffer.insert("`");
        }
        assert!(complete_code_fence_on_newline(&mut buffer));
        assert_eq!(buffer.text(), "````\n\n````\n原文");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
        assert_eq!(buffer.selection(), (cursor, cursor));
        assert!(!buffer.can_undo());
        assert!(buffer.redo());
        assert_eq!(buffer.text(), "````\n\n````\n原文");
        assert_eq!(buffer.selection(), (5, 5));
    }
}

#[test]
fn chinese_middle_dot_fence_is_equivalent_to_three_backticks() {
    let mut buffer = TextBuffer::new("···python");
    buffer.set_cursor(buffer.text().len(), false);
    assert!(complete_code_fence_on_newline(&mut buffer));
    assert_eq!(buffer.text(), "````python\n\n````");
    assert!(matches!(
        document::parse(buffer.text()).as_slice(),
        [Block::Code { lang, lines }] if lang == "python" && lines == &vec![String::new()]
    ));

    // 在已打开的代码块中，输入会规范化为闭合围栏。
    let mut closing = TextBuffer::new("````\nbody\n····");
    closing.set_cursor(closing.text().len(), false);
    assert!(!complete_code_fence_on_newline(&mut closing));
    assert_eq!(closing.text(), "````\nbody\n````");
}

#[test]
fn triple_backticks_inside_an_auto_completed_block_are_literal_code() {
    let mut buffer = TextBuffer::new("```");
    buffer.set_cursor(3, false);
    assert!(complete_code_fence_on_newline(&mut buffer));
    buffer.insert("pasted body\n```\nmore body");

    let parsed = document::parse(buffer.text());
    assert!(matches!(
        parsed.as_slice(),
        [Block::Code { lines, .. }]
            if lines == &vec![
                "pasted body".to_owned(),
                "```".to_owned(),
                "more body".to_owned(),
            ]
    ));
}

#[test]
fn an_existing_four_tick_fence_does_not_autocomplete_inner_triples() {
    let mut buffer = TextBuffer::new("````\nbody\n```\n````");
    buffer.set_cursor("````\nbody\n```".len(), false);
    assert!(!complete_code_fence_on_newline(&mut buffer));
    buffer.insert("\nnext");
    assert!(matches!(
        document::parse(buffer.text()).as_slice(),
        [Block::Code { lines, .. }]
            if lines == &vec![
                "body".to_owned(),
                "```".to_owned(),
                "next".to_owned(),
            ]
    ));
}

#[test]
fn inline_code_waits_for_enter_before_hiding_its_two_markers() {
    assert_eq!(
        crate::ui::text::parse_inline("``"),
        vec![crate::ui::text::Run::plain("``")]
    );
    let mut buffer = TextBuffer::new("``");
    buffer.set_cursor(2, false);
    assert!(complete_inline_code_on_newline(&mut buffer));
    assert_eq!(buffer.text(), "````");
    assert_eq!(buffer.cursor(), 2);
    buffer.insert("value");
    let code = crate::ui::text::parse_inline(buffer.text());
    assert!(
        matches!(code.as_slice(), [run] if run.text == "value" && run.emphasis == crate::ui::text::Emphasis::Code)
    );
}

fn fence_typing_fixture(source: &str, cursor: usize) -> (tempfile::TempDir, App) {
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path();
    let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
        root.join("settings.json"),
    ))))
    .unwrap();
    app.shell.open_workspace(root, || {}).unwrap();
    let path = root.join("fence.md");
    std::fs::write(&path, source).unwrap();
    assert!(app.shell.open_file(&path));
    app.state.view = WorkspaceView::Editor;
    app.sync_state();
    app.focus = Focus::Main;
    app.editor_engaged = true;
    app.shell
        .active_buffer_mut()
        .unwrap()
        .set_cursor(cursor, false);
    app.after_doc_selection_change(false);
    (root_dir, app)
}

fn type_fence_characters(app: &mut App, text: &str) {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_PACKET;

    for ch in text.chars() {
        app.on_key_down(HWND::default(), VK_PACKET.0, false, false, false);
        assert!(app.on_char(ch));
    }
}

fn press_fence_enter(app: &mut App) {
    assert!(app.on_key_down(HWND::default(), 13, false, false, false));
    assert!(!app.on_char('\r'), "native Enter must be handled only once");
}

#[test]
fn typing_two_backticks_inside_a_fence_and_pressing_enter_keeps_them_literal() {
    for newline in ["\n", "\r\n"] {
        for fence in ["```", "````", "~~~"] {
            let prefix = format!("{fence}rust{newline}前文{newline}");
            let tail = format!("{newline}后文{newline}{fence}{newline}块后");
            let source = format!("{prefix}{tail}");
            let (_root_dir, mut app) = fence_typing_fixture(&source, prefix.len());
            type_fence_characters(&mut app, "``");
            press_fence_enter(&mut app);

            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert_eq!(buffer.text(), format!("{prefix}``{newline}{tail}"));
            assert_eq!(buffer.cursor(), prefix.len() + 2 + newline.len());
            assert!(matches!(
                document::parse(buffer.text()).as_slice(),
                [Block::Code { lines, .. }, Block::Paragraph(after)]
                    if lines == &vec!["前文", "``", "", "后文"] && after == "块后"
            ));
        }
    }
}

#[test]
fn typing_a_fence_before_existing_text_keeps_the_text_after_a_closed_block() {
    for newline in ["\n", "\r\n"] {
        for (trigger, fence) in [("```", "````"), ("···", "````"), ("~~~", "~~~")] {
            let prefix = format!("前文{newline}");
            let tail = format!("原文字😀{newline}后文");
            let source = format!("{prefix}{tail}");
            let (_root_dir, mut app) = fence_typing_fixture(&source, prefix.len());
            type_fence_characters(&mut app, trigger);
            press_fence_enter(&mut app);

            let expected = format!("{prefix}{fence}{newline}{newline}{fence}{newline}{tail}");
            let caret = prefix.len() + fence.len() + newline.len();
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert_eq!(buffer.text(), expected);
            assert_eq!(buffer.selection(), (caret, caret));
            assert!(matches!(
                document::parse(buffer.text()).as_slice(),
                [Block::Paragraph(before), Block::Code { lines, .. }, Block::Paragraph(after), Block::Paragraph(last)]
                    if before == "前文" && lines == &vec![String::new()] && after == "原文字😀" && last == "后文"
            ));

            assert!(app.on_key_down(HWND::default(), 0x5a, false, true, false));
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert_eq!(buffer.text(), source);
            assert_eq!(buffer.selection(), (prefix.len(), prefix.len()));
            assert!(!buffer.can_undo());

            assert!(app.on_key_down(HWND::default(), 0x59, false, true, false));
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert_eq!(buffer.text(), expected);
            assert_eq!(buffer.selection(), (caret, caret));
            type_fence_characters(&mut app, "代码");
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert_eq!(
                buffer.text(),
                expected.replacen(
                    &format!("{newline}{newline}"),
                    &format!("{newline}代码{newline}"),
                    1
                )
            );
        }
    }
}

#[test]
fn undoing_a_typed_fence_after_tab_keeps_the_indentation_as_a_separate_edit() {
    for newline in ["\n", "\r\n"] {
        let prefix = format!("前文{newline}");
        let source = format!("{prefix}{newline}后文");
        let (_root_dir, mut app) = fence_typing_fixture(&source, prefix.len());
        assert!(app.on_key_down(HWND::default(), 9, false, false, false));
        let indented = format!("{prefix}  {newline}后文");
        assert_eq!(
            app.shell.active().unwrap().buffer().unwrap().text(),
            indented
        );
        type_fence_characters(&mut app, "```");
        press_fence_enter(&mut app);

        let expected = format!("{prefix}````{newline}{newline}````{newline}后文");
        let caret = prefix.len() + 4 + newline.len();
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(buffer.text(), expected);
        assert_eq!(buffer.cursor(), caret);

        assert!(app.on_key_down(HWND::default(), 0x5a, false, true, false));
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(buffer.text(), indented);
        assert_eq!(buffer.cursor(), prefix.len() + 2);
        assert!(buffer.can_undo(), "Tab must retain its own undo step");

        assert!(app.on_key_down(HWND::default(), 0x59, false, true, false));
        let buffer = app.shell.active().unwrap().buffer().unwrap();
        assert_eq!(buffer.text(), expected);
        assert_eq!(buffer.cursor(), caret);

        assert!(app.on_key_down(HWND::default(), 0x5a, false, true, false));
        assert!(app.on_key_down(HWND::default(), 0x5a, false, true, false));
        assert_eq!(app.shell.active().unwrap().buffer().unwrap().text(), source);
    }
}

#[test]
fn slash_menu_exposes_digit_accelerators_and_a_noninteractive_escape_hint() {
    let items = App::slash_insert_items();
    for (index, item) in items.iter().take(items.len() - 1).take(10).enumerate() {
        let expected = if index < 9 {
            (index + 1).to_string()
        } else {
            "0".to_owned()
        };
        assert_eq!(item.shortcut.as_deref(), Some(expected.as_str()));
    }
    let hint = items.last().unwrap();
    assert_eq!(hint.label, "Esc 退出");
    assert!(hint.disabled && hint.hint);
}

#[test]
fn slash_trigger_is_removed_only_by_explicit_activation() {
    let mut buffer = TextBuffer::new("正文/");
    let offset = buffer.text().len() - 1;
    assert!(App::remove_slash_at(&mut buffer, offset));
    assert_eq!(buffer.text(), "正文");
    assert_eq!(buffer.cursor(), offset);

    let mut ordinary = TextBuffer::new("正文");
    assert!(!App::remove_slash_at(&mut ordinary, offset));
    assert_eq!(ordinary.text(), "正文");
}

#[test]
fn append_block_row_preserves_unicode_following_blocks_and_one_undo() {
    let fixtures=[
        ("前文\n<!-- mochi-code-block title=\"代码\" collapsed=\"true\" -->\n```rust\n内容😀\n```\n后文",BlockKind::Code),
        ("前文\r\n:::mochi-highlight color=\"blue\" title=\"提示\"\r\n内容😀\r\n:::\r\n后文",BlockKind::Container),
        ("前文\n| 表头 | 状态 |\n| --- | --- |\n| 😀 | 好 |\n后文",BlockKind::Table),
        ("前文\r\n$$\r\n公式😀\r\n$$\r\n后文",BlockKind::Math),
        ("前文\n\n---\n后文",BlockKind::Divider),
    ];
    for (source, kind) in fixtures {
        let parsed = document::parse_ranged(source);
        let block = block_for(&parsed, kind);
        let end = block_end(block);
        let newline = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let expected = format!("{}{}{}", &source[..end], newline, &source[end..]);
        let mut buffer = TextBuffer::new(source);
        assert!(apply_block_edit(
            &mut buffer,
            block.start,
            BlockEdit::InsertBelow
        ));
        assert_eq!(buffer.text(), expected, "append changed fixture");
        assert_eq!(
            buffer.selection(),
            (end + newline.len(), end + newline.len())
        );
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source, "append did not undo in one step");
    }
}

#[test]
fn delete_block_removes_code_metadata_and_container_footer_without_swallowing_tail() {
    let fixtures=[
        ("前文\r\n<!-- mochi-code-block title=\"代码\" collapsed=\"true\" -->\r\n```rust\r\n内容😀\r\n```\r\n后文",BlockKind::Code),
        ("前文\n:::mochi-highlight color=\"blue\" title=\"提示\"\n内容😀\n:::\n后文",BlockKind::Container),
        ("前文\r\n| 表头 | 状态 |\r\n| --- | --- |\r\n| 😀 | 好 |\r\n后文",BlockKind::Table),
        ("前文\n$$\n公式😀\n$$\n后文",BlockKind::Math),
        ("前文\r\n\r\n---\r\n后文",BlockKind::Divider),
    ];
    for (source, kind) in fixtures {
        let parsed = document::parse_ranged(source);
        let block = block_for(&parsed, kind);
        let start = if matches!(block.block, Block::Code { .. }) {
            crate::ui::code_blocks::metadata(source, block.start)
                .0
                .start
        } else {
            block.start
        };
        let end = block_end(block);
        let delete_end = end + line_break_len(source, end);
        let expected = format!("{}{}", &source[..start], &source[delete_end..]);
        let mut buffer = TextBuffer::new(source);
        assert!(apply_block_edit(
            &mut buffer,
            block.start,
            BlockEdit::Delete
        ));
        assert_eq!(buffer.text(), expected, "delete changed fixture");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source, "delete did not undo in one step");
    }
}

#[test]
fn append_at_eof_uses_document_newline_and_keeps_the_empty_row_editable() {
    for source in ["末行😀", "末行😀\n", "末行😀\r\n"] {
        let parsed = document::parse_ranged(source);
        let block = parsed
            .blocks
            .iter()
            .find(|block| matches!(block.block, Block::Paragraph(_)))
            .unwrap();
        let end = block_end(block);
        let newline = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let expected = format!("{}{}{}", &source[..end], newline, &source[end..]);
        let mut buffer = TextBuffer::new(source);
        assert!(apply_block_edit(
            &mut buffer,
            block.start,
            BlockEdit::InsertBelow
        ));
        assert_eq!(buffer.text(), expected);
        assert_eq!(buffer.cursor(), end + newline.len());
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
    }
}

#[test]
fn append_from_a_container_child_lands_below_the_complete_functional_block() {
    for source in [
        "前文\n:::mochi-highlight title=\"提示\"\n容器内正文\n:::\n后文",
        "前文\r\n:::mochi-highlight title=\"提示\"\r\n容器内正文\r\n:::\r\n后文",
    ] {
        let parsed = document::parse_ranged(source);
        let child = parsed
            .blocks
            .iter()
            .find(|block| matches!(&block.block, Block::Paragraph(text) if text == "容器内正文"))
            .expect("container child missing");
        let panel = parsed
            .blocks
            .iter()
            .find_map(|block| match &block.block {
                Block::Container(panel) => Some(panel.clone()),
                _ => None,
            })
            .expect("container missing");
        let newline = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let expected = format!(
            "{}{}{}",
            &source[..panel.footer.end],
            newline,
            &source[panel.footer.end..]
        );
        let mut buffer = TextBuffer::new(source);
        assert!(apply_block_edit(
            &mut buffer,
            child.start,
            BlockEdit::InsertBelow
        ));
        assert_eq!(buffer.text(), expected);
        assert_eq!(buffer.cursor(), panel.footer.end + newline.len());

        let next = containers::scan(buffer.text()).remove(0);
        assert!(
            buffer.cursor() > next.footer.end,
            "the appended row was still mapped inside the container"
        );
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
    }
}

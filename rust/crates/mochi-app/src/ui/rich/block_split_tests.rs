use super::*;

const MARKER: &str = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";

#[test]
fn enter_before_visible_heading_moves_its_syntax_formatting_and_identity_together() {
    for newline in ["\n", "\r\n"] {
        for heading in [
            "# 标题",
            "### **标题**",
            "  ## <u>标题</u>",
            "<h2 style=\"text-align: center\"><strong>标题</strong></h2>",
        ] {
            for marked in [false, true] {
                let identity = if marked {
                    format!("{MARKER}{newline}")
                } else {
                    String::new()
                };
                let prefix = format!("前文{newline}");
                let source = format!("{prefix}{identity}{heading}{newline}后文");
                let parsed = crate::ui::document::parse_ranged(&source);
                let block = parsed
                    .blocks
                    .iter()
                    .find(|block| {
                        matches!(
                            block.block,
                            Block::Heading { .. } | Block::Aligned { level: 1..=6, .. }
                        )
                    })
                    .unwrap();
                let at = Mapping::block(block, &source).start;
                let mut buffer = TextBuffer::new(&source);
                buffer.set_cursor(at, false);
                enter(&mut buffer, false);
                assert_eq!(
                    buffer.text(),
                    format!("{prefix}{newline}{identity}{heading}{newline}后文")
                );
                assert_eq!(buffer.cursor(), prefix.len());
                let parsed = crate::ui::document::parse_ranged(buffer.text());
                assert!(matches!(
                    parsed.blocks[parsed.block_at(buffer.cursor()).unwrap()].block,
                    Block::Blank
                ));
                let heading_block = parsed
                    .blocks
                    .iter()
                    .find(|block| {
                        matches!(
                            block.block,
                            Block::Heading { .. } | Block::Aligned { level: 1..=6, .. }
                        )
                    })
                    .unwrap();
                assert_eq!(
                    &buffer.text()[heading_block.start..heading_block.end],
                    heading
                );
                if marked {
                    assert_eq!(
                        crate::ui::block_markers::stable_id_before(
                            buffer.text(),
                            heading_block.start
                        )
                        .as_deref(),
                        Some("block_00000000-0000-4000-8000-000000000001")
                    );
                }
                let live =
                    crate::ui::live::layout(buffer.text(), Some(buffer.cursor()), 600.0, &|_| None);
                let caret = live.caret(buffer.cursor()).unwrap();
                assert_eq!(
                    live.hit(buffer.text(), caret.left, (caret.top + caret.bottom) / 2.0),
                    Some(buffer.cursor())
                );
                assert!(buffer.undo());
                assert_eq!(buffer.text(), source);
                assert_eq!(buffer.cursor(), at);
                assert!(!buffer.undo());
            }
        }
    }
}

#[test]
fn setext_heading_mapping_outline_and_identity_survive_enter_at_visible_start() {
    for newline in ["\n", "\r\n"] {
        let source = format!(
            "前文{newline}{MARKER}{newline}  Heading **body**  {newline}  === \t{newline}后文"
        );
        let parsed = crate::ui::document::parse_ranged(&source);
        let heading = parsed
            .blocks
            .iter()
            .find(|block| matches!(block.block, Block::Heading { .. }))
            .unwrap();
        let title_start = source.find("  Heading").unwrap();
        let underline_start = source.find("  ===").unwrap();
        let underline_end = source[underline_start..].find(newline).unwrap() + underline_start;
        assert_eq!(heading.start, title_start);
        assert_eq!(heading.end, underline_end);
        assert_eq!(
            &source[heading.start..heading.end],
            format!("  Heading **body**  {newline}  === \t")
        );

        let body = body_range(heading, &source);
        assert_eq!(&source[body], "Heading **body**");
        let map = Mapping::block(heading, &source);
        assert_eq!(map.start, source.find("Heading **body**").unwrap());
        assert_eq!(
            map.units
                .iter()
                .map(|unit| unit.text.as_str())
                .collect::<String>(),
            "Heading body"
        );

        let outline = crate::ui::live::layout(&source, None, 600.0, &|_| None).layout;
        assert_eq!(outline.headings.len(), 1);
        assert_eq!(outline.headings[0].level, 1);
        assert_eq!(outline.headings[0].text, "Heading body");
        assert_eq!(
            outline.headings[0].id.as_deref(),
            Some("block_00000000-0000-4000-8000-000000000001")
        );

        let mut buffer = TextBuffer::new(&source);
        buffer.set_cursor(map.start, false);
        enter(&mut buffer, false);
        assert_eq!(
            buffer.text(),
            format!("前文{newline}{newline}{MARKER}{newline}  Heading **body**  {newline}  === \t{newline}后文")
        );
        let after = crate::ui::document::parse_ranged(buffer.text());
        let moved_heading = after
            .blocks
            .iter()
            .find(|block| matches!(block.block, Block::Heading { .. }))
            .unwrap();
        assert_eq!(
            crate::ui::block_markers::StableIdIndex::new(buffer.text())
                .id_before(buffer.text(), moved_heading.start)
                .as_deref(),
            Some("block_00000000-0000-4000-8000-000000000001")
        );
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
    }
}

#[test]
fn backspace_at_setext_heading_start_removes_underline_and_keeps_title_text() {
    let source = "  Setext **title**  \r\n  ---\t";
    let parsed = crate::ui::document::parse_ranged(source);
    let heading = parsed
        .blocks
        .iter()
        .find(|block| matches!(block.block, Block::Heading { .. }))
        .unwrap();
    let map = Mapping::block(heading, source);
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(map.start, false);

    delete(&mut buffer, true, &parsed);

    assert_eq!(buffer.text(), "  Setext **title**");
    let after = crate::ui::document::parse_ranged(buffer.text());
    assert!(matches!(
        after.blocks[0].block,
        Block::Paragraph(ref text) if text == "  Setext **title**"
    ));
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
}

#[test]
fn table_enter_from_header_body_or_outer_end_keeps_the_new_paragraph_outside_the_table() {
    for newline in ["\n", "\r\n"] {
        for raw in [
            "| 标题 | 数量 |\n| --- | --- |\n| 苹果 | 2 |",
            "<table><tr><th>标题</th><th>数量</th></tr><tr><td>苹果</td><td>2</td></tr></table>",
        ] {
            let table = raw.replace('\n', newline);
            for tail in [
                String::new(),
                format!("{newline}后文"),
                format!("{newline}{newline}后文"),
                newline.to_owned(),
            ] {
                let source = format!("{MARKER}{newline}{table}{tail}");
                let parsed = crate::ui::document::parse_ranged(&source);
                let original = parsed
                    .blocks
                    .iter()
                    .find(|block| matches!(block.block, Block::Table { .. }))
                    .unwrap();
                for at in [
                    source.find("标题").unwrap(),
                    source.find("苹果").unwrap(),
                    original.end,
                ] {
                    let mut buffer = TextBuffer::new(&source);
                    buffer.set_cursor(at, false);
                    enter(&mut buffer, false);
                    let after = crate::ui::document::parse_ranged(buffer.text());
                    let current = after
                        .blocks
                        .iter()
                        .find(|block| matches!(block.block, Block::Table { .. }))
                        .unwrap();
                    assert_eq!(current.block, original.block);
                    assert_eq!(&buffer.text()[current.start..current.end], table);
                    assert!(buffer.cursor() >= current.end + newline.len() * 2);
                    assert!(matches!(
                        after.blocks[after.block_at(buffer.cursor()).unwrap()].block,
                        Block::Blank
                    ));
                    for text in ["普通段落", "| 普通段落 |"] {
                        let mut typed = buffer.preview();
                        insert(&mut typed, text);
                        let parsed = crate::ui::document::parse_ranged(typed.text());
                        let paragraph = &parsed.blocks[parsed.block_at(typed.cursor()).unwrap()];
                        assert!(
                            matches!(&paragraph.block, Block::Paragraph(value) if value == text)
                        );
                        assert_eq!(
                            parsed
                                .blocks
                                .iter()
                                .find(|block| matches!(block.block, Block::Table { .. }))
                                .unwrap()
                                .block,
                            original.block
                        );
                        let live = crate::ui::live::layout(
                            typed.text(),
                            Some(typed.cursor()),
                            600.0,
                            &|_| None,
                        );
                        let (line, _) = live.locate(typed.cursor()).unwrap();
                        assert_eq!(
                            live.layout.lines[line].block,
                            parsed.block_at(typed.cursor()).unwrap()
                        );
                    }
                    assert!(buffer.undo());
                    assert_eq!(buffer.text(), source);
                    assert_eq!(buffer.cursor(), at);
                }
            }
        }
    }
}

#[test]
fn typing_in_a_legacy_single_newline_after_a_table_adds_a_persistent_separator() {
    for newline in ["\n", "\r\n"] {
        let table = format!("| 标题 |{newline}| --- |{newline}| 苹果 |");
        for tail in ["", "已有段落"] {
            let source = format!("{table}{newline}{tail}");
            let mut buffer = TextBuffer::new(&source);
            buffer.set_cursor(source.len(), false);
            insert(&mut buffer, "| 文本 |");
            assert_eq!(
                buffer.text(),
                format!("{table}{newline}{newline}{tail}| 文本 |")
            );
            let parsed = crate::ui::document::parse_ranged(buffer.text());
            assert!(matches!(
                parsed.blocks[parsed.block_at(buffer.cursor()).unwrap()].block,
                Block::Paragraph(_)
            ));
            assert_eq!(
                parsed
                    .blocks
                    .iter()
                    .filter(|block| matches!(block.block, Block::Table { .. }))
                    .count(),
                1
            );
        }
    }
}

#[test]
fn typing_or_pasting_beside_a_table_keeps_pipe_text_outside_the_complete_table() {
    for newline in ["\n", "\r\n"] {
        let table = format!("| 标题 |{newline}| --- |{newline}| 苹果 |");
        for tail in [
            String::new(),
            format!("{newline}后文"),
            format!("{newline}{newline}后文"),
        ] {
            let source = format!("{table}{tail}");
            for at in [
                source.find("标题").unwrap(),
                source.find("苹果").unwrap(),
                table.len(),
            ] {
                for text in ["普通段落", "| 普通段落 |"] {
                    let mut buffer = TextBuffer::new(&source);
                    buffer.set_cursor(at, false);
                    insert(&mut buffer, text);
                    assert_eq!(
                        buffer.text(),
                        format!("{table}{newline}{newline}{text}{tail}")
                    );
                    let parsed = crate::ui::document::parse_ranged(buffer.text());
                    assert!(
                        matches!(&parsed.blocks[parsed.block_at(buffer.cursor()).unwrap()].block,
                        Block::Paragraph(value) if value == text)
                    );
                    assert_eq!(
                        &buffer.text()[parsed.blocks[0].start..parsed.blocks[0].end],
                        table
                    );
                    assert!(buffer.undo());
                    assert_eq!(buffer.text(), source);
                    assert_eq!(buffer.cursor(), at);
                    assert!(!buffer.undo());
                }
            }
        }
    }
}

#[test]
fn enter_inside_a_legacy_paragraph_after_table_normalizes_its_separator_before_splitting() {
    for newline in ["\n", "\r\n"] {
        let table = format!("| 标题 |{newline}| --- |{newline}| 苹果 |");
        let source = format!("{table}{newline}普通段落");
        let mut buffer = TextBuffer::new(&source);
        buffer.set_cursor(source.len(), false);
        enter(&mut buffer, false);
        assert_eq!(
            buffer.text(),
            format!("{table}{newline}{newline}普通段落{newline}")
        );
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        assert!(matches!(
            parsed.blocks[parsed.block_at(buffer.cursor()).unwrap()].block,
            Block::Blank
        ));
        insert(&mut buffer, "| 下一段 |");
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        assert!(
            matches!(&parsed.blocks[parsed.block_at(buffer.cursor()).unwrap()].block,
            Block::Paragraph(text) if text == "| 下一段 |")
        );
    }
}

#[test]
fn deleting_the_new_empty_table_paragraph_removes_the_visible_row_and_keeps_valid_source() {
    for newline in ["\n", "\r\n"] {
        for tail in [String::new(), format!("{newline}{newline}后文")] {
            let table = format!("| 标题 |{newline}| --- |{newline}| 苹果 |");
            let source = format!("{table}{tail}");
            let mut buffer = TextBuffer::new(&source);
            buffer.set_cursor(table.len(), false);
            enter(&mut buffer, false);
            let before =
                crate::ui::live::layout(buffer.text(), Some(buffer.cursor()), 600.0, &|_| None);
            let parsed = crate::ui::document::parse_ranged(buffer.text());
            delete(&mut buffer, true, &parsed);
            assert_eq!(buffer.text(), source);
            let after =
                crate::ui::live::layout(buffer.text(), Some(buffer.cursor()), 600.0, &|_| None);
            assert_eq!(before.layout.lines.len(), after.layout.lines.len() + 1);
            assert!(after.caret(buffer.cursor()).is_some());
        }
    }
}

#[test]
fn deleting_a_blank_after_table_preserves_the_marker_of_the_following_paragraph() {
    for newline in ["\n", "\r\n"] {
        let table = format!("| 标题 |{newline}| --- |{newline}| 苹果 |");
        let source = format!("{table}{newline}{MARKER}{newline}{newline}下一段");
        for backward in [false, true] {
            let mut buffer = TextBuffer::new(&source);
            let parsed = crate::ui::document::parse_ranged(&source);
            let blank = parsed
                .blocks
                .iter()
                .find(|block| matches!(block.block, Block::Blank))
                .unwrap();
            buffer.set_cursor(blank.start, false);
            delete(&mut buffer, backward, &parsed);
            assert_eq!(
                buffer.text(),
                format!("{table}{newline}{MARKER}{newline}下一段")
            );
            let paragraph = buffer.text().find("下一段").unwrap();
            assert_eq!(
                crate::ui::block_markers::stable_id_before(buffer.text(), paragraph).as_deref(),
                Some("block_00000000-0000-4000-8000-000000000001")
            );
        }
    }
}

#[test]
fn enter_over_a_whole_selected_table_remains_an_explicit_replacement() {
    let source = "| 标题 |\n| --- |\n| 苹果 |";
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(source.len(), true);
    enter(&mut buffer, false);
    assert_eq!(buffer.text(), "\n");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
}

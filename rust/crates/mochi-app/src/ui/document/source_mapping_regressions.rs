use super::*;
#[test]
fn active_block_crlf_and_soft_spaces_keep_exact_source_ranges() {
    let source = "  first words words 中文 😀\r\nsecond  words and tail\r\nthird line";
    let parsed = parse_ranged(source);
    let laid = layout_live(&parsed.blocks, source, Some(0), 65.0, &|_| None);
    for line in &laid.lines {
        if let Some((start, end)) = line.source {
            assert_eq!(
                line.runs
                    .iter()
                    .map(|r| r.text.as_str())
                    .collect::<String>(),
                &source[start..end]
            );
        }
    }
}
#[test]
fn rendered_paragraph_wrap_offsets_include_skipped_spaces() {
    let value = "first words words 中文 and tail";
    let parsed = parse_ranged(value);
    let laid = layout_live(&parsed.blocks, value, None, 65.0, &|_| None);
    let chars = value.chars().collect::<Vec<_>>();
    for line in &laid.lines {
        let drawn = line
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect::<String>();
        assert_eq!(
            drawn,
            chars
                .iter()
                .skip(line.visible_start)
                .take(drawn.chars().count())
                .collect::<String>()
        );
    }
}

#[test]
fn editable_blank_rows_between_components_keep_their_exact_physical_offsets() {
    for newline in ["\n", "\r\n"] {
        let source = format!(
            "```rs{newline}中文代码{newline}```{newline}{newline}{newline}![图](photo.png)"
        );
        let parsed = parse_ranged(&source);
        let blank_offsets = parsed
            .blocks
            .iter()
            .filter(|block| matches!(block.block, Block::Blank))
            .map(|block| block.start)
            .collect::<Vec<_>>();
        assert_eq!(blank_offsets.len(), 2);
        for width in [60.0, 600.0] {
            let laid = layout_editor(&parsed.blocks, &source, None, width, &|_| Some((120, 80)));
            for &offset in &blank_offsets {
                let block = parsed.block_at(offset).unwrap();
                let lines = laid.lines_for_block(block);
                assert_eq!(lines.len(), 1);
                assert_eq!(lines[0].source, Some((offset, offset)));
                assert!(lines[0].height > 0.0);
            }
        }
    }
}

#[test]
fn compact_heading_separators_keep_carets_hits_navigation_and_typing_offsets() {
    for newline in ["\n", "\r\n"] {
        let source = format!(
            "## 运行态{newline}{newline}进程正在占用 CPU{newline}{newline}## 就绪态{newline}{newline}{newline}正文{newline}"
        );
        let baseline = crate::ui::live::layout(&source, None, 600.0, &|_| None);
        for (bi, block) in baseline.parsed.blocks.iter().enumerate() {
            if !matches!(block.block, Block::Blank) {
                continue;
            }
            let live = crate::ui::live::layout(&source, Some(block.start), 600.0, &|_| None);
            assert_eq!(live.layout.lines, baseline.layout.lines);
            assert_eq!(live.layout.height, baseline.layout.height);
            let rows = live.layout.lines_for_block(bi);
            assert_eq!(rows.len(), 1);
            let row = &rows[0];
            assert_eq!(row.source, Some((block.start, block.end)));
            let caret = live.caret(block.start).unwrap();
            assert!(caret.height() >= TextStyle::Document.font_size());
            assert_eq!(
                live.hit(&source, caret.left, (caret.top + caret.bottom) / 2.0),
                Some(block.start)
            );
            let (line, _) = live.locate(block.start).unwrap();
            if line > 0 {
                let previous = &live.layout.lines[line - 1];
                assert!(caret.top + 0.001 >= previous.y + previous.height);
                let offset = live.move_vertical(&source, block.start, -1, 0.0);
                assert_eq!(live.parsed.block_at(offset), Some(previous.block));
            }
            if let Some(next) = live.layout.lines.get(line + 1) {
                assert!(caret.bottom <= next.y + 0.001);
                let offset = live.move_vertical(&source, block.start, 1, 0.0);
                assert_eq!(live.parsed.block_at(offset), Some(next.block));
            }

            let mut buffer = crate::ui::editor::TextBuffer::new(&source);
            buffer.set_cursor(block.start, false);
            crate::ui::rich::insert(&mut buffer, "补充");
            let expected = format!("{}补充{}", &source[..block.start], &source[block.start..]);
            assert_eq!(buffer.text(), expected);
            assert_eq!(buffer.cursor(), block.start + "补充".len());
            let typed =
                crate::ui::live::layout(buffer.text(), Some(buffer.cursor()), 600.0, &|_| None);
            assert!(typed.caret(buffer.cursor()).is_some());
        }
    }
}

#[test]
fn table_separator_is_structural_and_the_following_empty_paragraph_has_its_own_range() {
    for newline in ["\n", "\r\n"] {
        let table = format!("| 标题 |{newline}| --- |{newline}| 苹果 |");
        let source = format!("{table}{newline}{newline}{newline}| 普通段落 |");
        let parsed = parse_ranged(&source);
        assert_eq!(parsed.blocks.len(), 3);
        assert!(matches!(parsed.blocks[0].block, Block::Table { .. }));
        assert_eq!(parsed.blocks[0].end, table.len());
        let blank = &parsed.blocks[1];
        assert!(matches!(blank.block, Block::Blank));
        assert_eq!(
            (blank.start, blank.end),
            (
                table.len() + newline.len() * 2,
                table.len() + newline.len() * 2
            )
        );
        assert!(
            matches!(&parsed.blocks[2].block, Block::Paragraph(text) if text == "| 普通段落 |")
        );
        let live = crate::ui::live::layout(&source, Some(blank.start), 600.0, &|_| None);
        let (line, _) = live.locate(blank.start).unwrap();
        assert_eq!(live.layout.lines[line].block, 1);
        assert_eq!(
            live.layout.lines[line].source,
            Some((blank.start, blank.end))
        );
        let caret = live.caret(blank.start).unwrap();
        assert_eq!(
            live.hit(&source, caret.left, (caret.top + caret.bottom) / 2.0),
            Some(blank.start)
        );
    }
}

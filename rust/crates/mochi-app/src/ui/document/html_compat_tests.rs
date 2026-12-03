use super::*;
use crate::ui::{comment_anchors, rich::Mapping, text};

fn visible(source: &str) -> String {
    text::parse_inline(source)
        .into_iter()
        .map(|run| run.text)
        .collect()
}

fn mapped_text(mapping: &Mapping) -> String {
    mapping
        .units
        .iter()
        .map(|unit| unit.text.as_str())
        .collect()
}

#[test]
fn code_metadata_names_are_read_before_generic_comment_projection() {
    for keyword in ["mochi-code", "mochi-code-block"] {
        let source =
            format!("<!-- {keyword} title=\"例子\" collapsed=\"true\" -->\r\n```rust\r\nx\r\n```");
        let parsed = parse_ranged(&source);
        assert_eq!(parsed.blocks.len(), 1);
        let start = parsed.blocks[0].start;
        assert!(matches!(parsed.blocks[0].block, Block::Code { .. }));
        let (range, mut attrs) = crate::ui::code_blocks::metadata(&source, start);
        assert_eq!(range, 0..start);
        assert_eq!(attrs.title, "例子");
        assert!(attrs.collapsed);
        attrs.collapsed = false;
        let mut buffer = crate::ui::editor::TextBuffer::new(&source);
        crate::ui::code_blocks::update(&mut buffer, start, attrs);
        assert_eq!(buffer.text(), source.replace("true", "false"));
    }
}

#[test]
fn html_comments_hide_complete_rows_and_keep_following_ranges() {
    for newline in ["\n", "\r\n"] {
        let source = format!(
            "before{newline}<!-- note -->{newline}  <!-- multiline{newline}## hidden{newline}-->  {newline}after🙂"
        );
        let parsed = parse_ranged(&source);
        assert_eq!(parsed.blocks.len(), 2);
        for (block, expected) in parsed.blocks.iter().zip(["before", "after🙂"]) {
            assert!(matches!(&block.block, Block::Paragraph(value) if value == expected));
            assert_eq!(&source[block.start..block.end], expected);
            assert!(source.is_char_boundary(block.start));
            assert!(source.is_char_boundary(block.end));
        }
    }
}

#[test]
fn mixed_multiline_comments_keep_exact_mapping_and_comment_anchors() {
    for newline in ["\n", "\r\n"] {
        let source =
            format!("前🙂 <!-- **hidden**{newline}[fake](bad.md) --> 后**目标😀**{newline}next");
        let parsed = parse_ranged(&source);
        assert_eq!(parsed.blocks.len(), 2);
        let block = &parsed.blocks[0];
        assert_eq!(
            &source[block.start..block.end],
            source.split("next").next().unwrap().trim_end()
        );
        let mapping = Mapping::block(block, &source);
        assert_eq!(mapped_text(&mapping), "前🙂  后目标😀");
        let hidden = source.find("<!--").unwrap()..source.find("-->").unwrap() + 3;
        for unit in mapping.units.iter() {
            assert!(source.is_char_boundary(unit.source.start));
            assert!(source.is_char_boundary(unit.source.end));
            assert!(unit.source.end <= hidden.start || unit.source.start >= hidden.end);
        }
        let start = source.find("目标😀").unwrap();
        let selected = start..start + "目标😀".len();
        let anchor = comment_anchors::create(&source, selected.clone(), "text").unwrap();
        assert_eq!(anchor.selected_text, "目标😀");
        assert_eq!(anchor.block_text, "前🙂  后目标😀");
        assert_eq!(
            anchor.start_offset,
            "前🙂  后".encode_utf16().count() as i64
        );
        assert_eq!(comment_anchors::resolve(&source, &anchor), Some(selected));
    }
}

#[test]
fn mixed_multiline_comments_preserve_the_visible_block_type() {
    for (prefix, kind) in [("# ", "heading"), ("> ", "quote"), ("- ", "list")] {
        for newline in ["\n", "\r\n"] {
            let source = format!("{prefix}标题 <!-- note{newline}hidden -->尾🙂{newline}after");
            let parsed = parse_ranged(&source);
            assert_eq!(parsed.blocks.len(), 2);
            let block = &parsed.blocks[0];
            match kind {
                "heading" => assert!(matches!(block.block, Block::Heading { .. })),
                "quote" => assert!(matches!(block.block, Block::Quote { .. })),
                _ => assert!(matches!(block.block, Block::ListItem { .. })),
            }
            assert_eq!(mapped_text(&Mapping::block(block, &source)), "标题 尾🙂");
            assert_eq!(
                &source[parsed.blocks[1].start..parsed.blocks[1].end],
                "after"
            );
        }
    }
}

#[test]
fn footnote_definitions_own_complete_multiline_comments_and_exact_edit_ranges() {
    for newline in ["\n", "\r\n"] {
        let body = format!("before <!-- note{newline}secret🙂{newline}--> after😀");
        let definition = format!("  [^a😀]:\t{body}");
        let source = format!("{definition}{newline}next");
        let parsed = parse_ranged(&source);
        assert_eq!(parsed.blocks.len(), 2);
        let block = &parsed.blocks[0];
        assert!(
            matches!(&block.block, Block::FootnoteDefinition { label, text } if label == "a😀" && text == &body)
        );
        assert_eq!(&source[block.start..block.end], definition);
        assert_eq!(&source[crate::ui::rich::body_range(block, &source)], body);
        let mapping = Mapping::block(block, &source);
        assert_eq!(mapped_text(&mapping), "before  after😀");
        let comment = source.find("<!--").unwrap()..source.find("-->").unwrap() + 3;
        for unit in mapping.units.iter() {
            assert!(source.is_char_boundary(unit.source.start));
            assert!(source.is_char_boundary(unit.source.end));
            assert!(unit.source.end <= comment.start || unit.source.start >= comment.end);
        }
        let start = source.find("after😀").unwrap();
        let selected = start..start + "after😀".len();
        let anchor = comment_anchors::create(&source, selected.clone(), "text").unwrap();
        assert_eq!(anchor.block_text, "before  after😀");
        assert_eq!(
            comment_anchors::resolve(&source, &anchor),
            Some(selected.clone())
        );
        let mut buffer = crate::ui::editor::TextBuffer::new(&source);
        buffer.set_cursor(selected.start, false);
        buffer.set_cursor(selected.end, true);
        crate::ui::rich::insert(&mut buffer, "edited");
        assert_eq!(buffer.text(), source.replace("after😀", "edited"));
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
        assert_eq!(
            &source[parsed.blocks[1].start..parsed.blocks[1].end],
            "next"
        );
    }
}

#[test]
fn pipe_table_rows_do_not_partially_consume_multiline_comments() {
    for newline in ["\n", "\r\n"] {
        let header = format!("| A |{newline}| --- |");
        let row = format!("| before <!-- note{newline}secret🙂{newline}--> after😀 |");
        let source = format!("{header}{newline}{row}{newline}next");
        let parsed = parse_ranged(&source);
        assert_eq!(parsed.blocks.len(), 3);
        assert!(
            matches!(&parsed.blocks[0].block, Block::Table { rows, .. } if rows == &[vec!["A".to_owned()]])
        );
        assert_eq!(
            &source[parsed.blocks[0].start..parsed.blocks[0].end],
            header
        );
        let block = &parsed.blocks[1];
        assert!(matches!(&block.block, Block::Paragraph(text) if text == &row));
        assert_eq!(&source[block.start..block.end], row);
        assert_eq!(
            mapped_text(&Mapping::block(block, &source)),
            "| before  after😀 |"
        );
        let start = source.find("after😀").unwrap();
        let mut buffer = crate::ui::editor::TextBuffer::new(&source);
        buffer.set_cursor(start, false);
        buffer.set_cursor(start + "after😀".len(), true);
        crate::ui::rich::insert(&mut buffer, "edited");
        assert_eq!(buffer.text(), source.replace("after😀", "edited"));
        assert_eq!(
            &source[parsed.blocks[2].start..parsed.blocks[2].end],
            "next"
        );
    }
}

#[test]
fn dedicated_first_line_blocks_do_not_expose_a_continuing_comment() {
    for first in [
        "<p style='text-align: center'>before <!--</p>",
        "inkcove://ai-locate?session=s&message=m&title=<!--",
        ":::mochi-base source='<!--' :::",
    ] {
        let grouped = format!("{first}\nsecret🙂\n--> after😀");
        let source = format!("{grouped}\nnext");
        let parsed = parse_ranged(&source);
        assert_eq!(parsed.blocks.len(), 2, "{source}");
        let block = &parsed.blocks[0];
        assert!(matches!(block.block, Block::Paragraph(_)), "{source}");
        assert_eq!(&source[block.start..block.end], grouped);
        let mapped = mapped_text(&Mapping::block(block, &source));
        assert!(
            !mapped.contains("secret"),
            "source: {source}\nmapped: {mapped:?}"
        );
        assert_eq!(
            &source[parsed.blocks[1].start..parsed.blocks[1].end],
            "next"
        );
    }
}

#[test]
fn complete_math_blocks_keep_literal_comments_and_later_blocks_visible() {
    for newline in ["\n", "\r\n"] {
        for math in ["$$before <!--$$", "\\[before <!--\\]"] {
            let source = format!("{math}{newline}secret🙂{newline}--> after😀{newline}<!-- actual{newline}hidden{newline}-->{newline}next");
            let parsed = parse_ranged(&source);
            assert_eq!(parsed.blocks.len(), 4, "{source}");
            assert!(matches!(&parsed.blocks[0].block, Block::Math(body) if body == "before <!--"));
            assert_eq!(&source[parsed.blocks[0].start..parsed.blocks[0].end], math);
            for (block, expected) in
                parsed.blocks[1..]
                    .iter()
                    .zip(["secret🙂", "--> after😀", "next"])
            {
                assert!(matches!(&block.block, Block::Paragraph(text) if text == expected));
                assert_eq!(mapped_text(&Mapping::block(block, &source)), expected);
                assert_eq!(&source[block.start..block.end], expected);
            }
            let table = "<table><tr><td>visible</td></tr></table>";
            let source = format!("{math}{newline}{table}{newline}<!-- actual -->{newline}next");
            let parsed = parse_ranged(&source);
            assert_eq!(parsed.blocks.len(), 3);
            assert!(matches!(parsed.blocks[0].block, Block::Math(_)));
            assert!(
                matches!(&parsed.blocks[1].block, Block::Table { rows, .. } if rows == &[vec!["visible".to_owned()]])
            );
            assert_eq!(&source[parsed.blocks[1].start..parsed.blocks[1].end], table);
        }
    }
}

#[test]
fn complete_image_tag_attributes_keep_literal_comment_spellings() {
    for newline in ["\n", "\r\n"] {
        let image = "<img src='x.png' alt='<!--'>";
        let source = format!("{image}{newline}secret🙂{newline}--> after😀{newline}next");
        let parsed = parse_ranged(&source);
        assert_eq!(parsed.blocks.len(), 4);
        assert!(
            matches!(&parsed.blocks[0].block, Block::Image { src, alt, .. } if src == "x.png" && alt == "<!--")
        );
        assert_eq!(&source[parsed.blocks[0].start..parsed.blocks[0].end], image);
        for (block, expected) in parsed.blocks[1..]
            .iter()
            .zip(["secret🙂", "--> after😀", "next"])
        {
            assert!(matches!(&block.block, Block::Paragraph(text) if text == expected));
            assert_eq!(&source[block.start..block.end], expected);
            assert_eq!(mapped_text(&Mapping::block(block, &source)), expected);
        }
    }
}

#[test]
fn inline_comment_syntax_does_not_pair_with_visible_links_or_styles() {
    let source = "**前<!-- ** [bad](bad.md) -->后** <strong>甲<!-- </strong> -->乙</strong> [x<!-- ](bad.md) -->y](ok.md)";
    assert_eq!(visible(source), "前后 甲乙 xy");
    let links = text::scan_links(source);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target, "ok.md");
    let mapping = Mapping::inline(source, 0..source.len());
    assert_eq!(mapped_text(&mapping), "前后 甲乙 xy");
    for span in text::parse_inline_spans(source) {
        assert!(source.is_char_boundary(span.source.start));
        assert!(source.is_char_boundary(span.source.end));
    }
}

#[test]
fn comments_inside_code_and_unclosed_comments_remain_literal() {
    let inline = "`<!-- keep -->` <code><!-- code --></code> <kbd><!-- key --></kbd>";
    assert_eq!(visible(inline), "<!-- keep --> <!-- code --> <!-- key -->");
    let fenced = "```html\n<!-- keep -->\n<img src='literal.png'>\n<hr>\n```\nafter";
    let parsed = parse_ranged(fenced);
    assert!(
        matches!(&parsed.blocks[0].block, Block::Code { lines, .. } if lines == &["<!-- keep -->", "<img src='literal.png'>", "<hr>"])
    );
    assert_eq!(
        &fenced[parsed.blocks[1].start..parsed.blocks[1].end],
        "after"
    );

    let unclosed = "<!-- unfinished\n## next\nafter";
    let parsed = parse_ranged(unclosed);
    assert_eq!(parsed.blocks.len(), 3);
    assert_eq!(visible("before <!-- unfinished"), "before <!-- unfinished");
    assert!(
        matches!(&parsed.blocks[0].block, Block::Paragraph(value) if value == "<!-- unfinished")
    );
    assert!(matches!(&parsed.blocks[1].block, Block::Heading { text, .. } if text == "next"));
    for malformed in ["<!-->", "<!--->", "<!--", "<!--\n"] {
        let parsed = parse_ranged(malformed);
        assert!(
            matches!(&parsed.blocks[0].block, Block::Paragraph(value) if value.starts_with("<!--"))
        );
    }
}

#[test]
fn mochi_comment_extensions_keep_priority_over_generic_comments() {
    let source = concat!(
        "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->\n",
        "<!-- mochi-highlight color=\"blue\" title=\"Panel\" -->\n",
        "body\n",
        "<!-- /mochi-highlight -->\n",
        "<!-- mochi-code-block title=\"Code\" collapsed=\"true\" -->\n",
        "```rs\nx\n```\n",
        "<!-- mochi-table v=\"2\" borders=\"all\" -->\n",
        "<!-- mochi-ext\nfuture=true\n-->\n",
        "| A |\n| - |\n| B |"
    );
    let parsed = parse_ranged(source);
    assert!(
        matches!(&parsed.blocks[0].block, Block::Container(panel) if panel.title == "Panel" && panel.color == "blue")
    );
    assert!(matches!(&parsed.blocks[1].block, Block::Paragraph(value) if value == "body"));
    let code = parsed
        .blocks
        .iter()
        .find(|block| matches!(block.block, Block::Code { .. }))
        .unwrap();
    let (_, metadata) = crate::ui::code_blocks::metadata(source, code.start);
    assert_eq!(metadata.title, "Code");
    assert!(metadata.collapsed);
    assert!(parsed
        .blocks
        .iter()
        .any(|block| matches!(block.block, Block::Table { .. })));
    assert!(!parsed
        .blocks
        .iter()
        .any(|block| matches!(&block.block, Block::Paragraph(value) if value.contains("<!--"))));
}

#[test]
fn multiline_html_images_and_html_rules_keep_exact_source_ranges() {
    let example = "<img\n  src=\"./assets/demo.png\"\n  alt=\"Demo\"\n  width=\"320\"\n>";
    assert!(
        matches!(&parse_ranged(example).blocks[0].block, Block::Image { src, alt, width } if src == "./assets/demo.png" && alt == "Demo" && width.as_deref() == Some("320"))
    );
    for newline in ["\n", "\r\n"] {
        let tag = format!(
            "<IMG{newline} src=\"photo.png\"{newline} alt=\"图 > 🙂\" width=\"40%\"{newline}/>"
        );
        let source =
            format!("{tag}{newline}<HR class=\"wide\" data-note=\"a > b\" />{newline}after");
        let parsed = parse_ranged(&source);
        assert_eq!(parsed.blocks.len(), 3);
        assert!(
            matches!(&parsed.blocks[0].block, Block::Image { alt, src, width } if alt == "图 > 🙂" && src == "photo.png" && width.as_deref() == Some("40%"))
        );
        assert_eq!(&source[parsed.blocks[0].start..parsed.blocks[0].end], tag);
        assert!(matches!(parsed.blocks[1].block, Block::Divider));
        assert_eq!(
            &source[parsed.blocks[2].start..parsed.blocks[2].end],
            "after"
        );
    }
    for rule in ["<hr>", "<HR/>", "<hR class='wide'>"] {
        assert!(matches!(parse_ranged(rule).blocks[0].block, Block::Divider));
    }
    for paragraph in [
        "<hr> after",
        "<href>",
        "<img src='x.png'> after",
        "<img src='x.png'><img src='y.png'>",
    ] {
        assert!(matches!(
            parse_ranged(paragraph).blocks[0].block,
            Block::Paragraph(_)
        ));
    }
}

#[test]
fn malformed_or_excessive_html_image_candidates_leave_following_blocks() {
    for source in [
        "<img src='unfinished\n## following\nbody".to_owned(),
        "<img src='x.png'\n# preserved\n>\n## following".to_owned(),
        "<img\n src=\"unfinished\n>\n## following".to_owned(),
        format!(
            "<img\n{}src='x.png'>\n## following",
            " data-x='1'\n".repeat(32)
        ),
    ] {
        let parsed = parse_ranged(&source);
        assert!(matches!(parsed.blocks[0].block, Block::Paragraph(_)));
        assert!(parsed.blocks.iter().any(
            |block| matches!(&block.block, Block::Heading { text, .. } if text == "following")
        ));
        assert!(!parsed
            .blocks
            .iter()
            .any(|block| matches!(block.block, Block::Image { .. })));
    }
    let quoted = "<img\n alt='a > b < c'\n src='x.png' width='20%'>";
    assert!(
        matches!(&parse_ranged(quoted).blocks[0].block, Block::Image { alt, src, width } if alt == "a > b < c" && src == "x.png" && width.as_deref() == Some("20%"))
    );
}

#[test]
fn html_table_comments_do_not_leak_or_shift_visible_cell_ranges() {
    let html = "<table><tr data-note='a > b'><td>A<!-- > <td>fake</td> -->B<br title='c > d'>尾🙂</td></tr></table>";
    let (rows, _) = parse_html_table_cells(html).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].len(), 1);
    assert_eq!(rows[0][0].content.text, "AB\n尾🙂");
    let raw = &html[rows[0][0].range.clone()];
    for range in &rows[0][0].content.source_map {
        assert!(raw.is_char_boundary(range.start));
        assert!(raw.is_char_boundary(range.end));
    }
    let malformed = html_cell_content("A<!-- unfinished > B");
    assert_eq!(malformed.text, "A<!-- unfinished > B");
    let source = "<table>\n<!-- unfinished\n## following\nbody";
    let parsed = parse_ranged(source);
    assert!(parsed
        .blocks
        .iter()
        .any(|block| matches!(&block.block, Block::Heading { text, .. } if text == "following")));

    let raw = "`<!-- literal -->`";
    assert_eq!(html_cell_content(raw).text, raw);
    assert_eq!(visible(&html_cell_content(raw).text), "<!-- literal -->");
    let custom =
        "<table><tr><td><x-panel title='<tr><td>fake</td></tr>'>甲</x-panel></td></tr></table>";
    let (rows, _) = parse_html_table_cells(custom).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].len(), 1);
    assert_eq!(rows[0][0].content.text, "甲");
}

#[test]
fn explicit_html_cell_breaks_keep_leading_trailing_and_repeated_rows() {
    for (raw, expected) in [
        ("<br>", "\n"),
        ("<br><br/>", "\n\n"),
        ("<br>尾", "\n尾"),
        ("前<br>", "前\n"),
        (" \n<br>尾🙂<BR />\n ", "\n尾🙂\n"),
    ] {
        let content = html_cell_content(raw);
        assert_eq!(content.text, expected, "{raw}");
        assert_eq!(content.source_map.len(), expected.chars().count());
        for (visible, source) in expected.char_indices().zip(&content.source_map) {
            assert_eq!(content.source_offset(visible.0, raw.len()), source.start);
            assert!(raw.is_char_boundary(source.start));
            assert!(raw.is_char_boundary(source.end));
        }
        assert_eq!(
            content.source_offset(expected.len(), raw.len()),
            content.source_map.last().unwrap().end
        );
    }
    let repeated = html_cell_content("<br><br/>");
    assert_eq!(repeated.source_map, vec![0..4, 4..9]);
    assert_eq!(repeated.source_offset(0, 9), 0);
    assert_eq!(repeated.source_offset(1, 9), 4);
    assert_eq!(repeated.source_offset(2, 9), 9);
}

#[test]
fn html_table_collection_ignores_closing_tags_in_comments_and_attributes() {
    for newline in ["\n", "\r\n"] {
        let table = format!("<table><tr><td title=\"</tr> </td> </table>\"><!-- </table> -->甲</td></tr>{newline}<tr><td>乙</td></tr>{newline}</table>");
        let source = format!("{table}{newline}after");
        let parsed = parse_ranged(&source);
        assert_eq!(parsed.blocks.len(), 2);
        assert!(
            matches!(&parsed.blocks[0].block, Block::Table { rows, .. } if rows == &[vec!["甲".to_owned()], vec!["乙".to_owned()]])
        );
        assert_eq!(&source[parsed.blocks[0].start..parsed.blocks[0].end], table);
        assert_eq!(
            &source[parsed.blocks[1].start..parsed.blocks[1].end],
            "after"
        );
    }
    let source =
        "```html\n<!-- no close in example\n```\n<table><tr><td>甲</td></tr></table>\nafter";
    let parsed = parse_ranged(source);
    assert!(matches!(parsed.blocks[0].block, Block::Code { .. }));
    assert!(matches!(parsed.blocks[1].block, Block::Table { .. }));
    assert_eq!(
        &source[parsed.blocks[2].start..parsed.blocks[2].end],
        "after"
    );
    let mixed = "<table><tr><td>A</td></tr></table>tail";
    assert!(
        matches!(&parse_ranged(mixed).blocks[0].block, Block::Paragraph(value) if value == mixed)
    );
}

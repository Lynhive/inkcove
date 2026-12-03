use super::*;

#[test]
fn typing_beside_an_image_or_divider_preserves_the_block_and_undo() {
    for atom in [
        "![图](photo.png)",
        "<img src=\"photo.png\" width=\"200\">",
        "---",
    ] {
        for ending in ["", "\n后文", "\r\n后文"] {
            let source = format!("{atom}{ending}");
            let newline = if ending.starts_with("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            for before in [true, false] {
                let mut buffer = TextBuffer::new(&source);
                buffer.set_cursor(if before { 0 } else { atom.len() }, false);
                insert(&mut buffer, "文字");
                assert_eq!(
                    buffer.text(),
                    if before {
                        format!("文字{newline}{source}")
                    } else {
                        format!("{atom}{newline}文字{ending}")
                    }
                );
                assert_eq!(
                    &buffer.text()[buffer.cursor() - "文字".len()..buffer.cursor()],
                    "文字"
                );
                assert!(buffer.undo());
                assert_eq!(buffer.text(), source);
                assert!(!buffer.undo(), "typing beside an image must be one edit");
            }
        }
    }
}

#[test]
fn image_boundary_composition_preview_is_reversible_and_matches_committed_text() {
    let source = "![图](photo.png)";
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(source.len(), false);
    compose(&mut buffer, "中文", "中文".len());
    assert_eq!(buffer.text(), source);
    assert_eq!(buffer.display_text().0, format!("{source}\n中文"));
    buffer.cancel_composition();
    assert_eq!(buffer.display_text().0, source);
    insert(&mut buffer, "中文");
    assert_eq!(buffer.text(), format!("{source}\n中文"));
}

#[test]
fn replacing_a_selected_image_remains_an_explicit_replacement() {
    let source = "![图](photo.png)\n";
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(source.len(), true);
    insert(&mut buffer, "替换");
    assert_eq!(buffer.text(), "替换");
}

#[test]
fn typing_before_a_marked_image_keeps_its_identity_on_the_image() {
    let marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
    let source = format!("{marker}\n![图](photo.png)");
    let mut buffer = TextBuffer::new(&source);
    buffer.set_cursor(source.find("![").unwrap(), false);
    insert(&mut buffer, "前文");
    assert_eq!(buffer.text(), format!("前文\n{source}"));
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
}

#[test]
fn enter_at_a_rendered_block_end_creates_an_empty_paragraph_without_touching_its_source() {
    for newline in ["\n", "\r\n"] {
        for atom in [
            "```rs\nlet value = 1;\n```",
            "![图](photo.png)",
            "$$\nx+y\n$$",
            "---",
        ] {
            let atom = atom.replace('\n', newline);
            for tail in [String::new(), format!("{newline}后文"), newline.to_owned()] {
                let source = format!("{atom}{tail}");
                // 无物理换行的单行文档使用默认 LF；其余用例保留现有行尾。
                let inserted_newline = if source.contains('\n') { newline } else { "\n" };
                let mut buffer = TextBuffer::new(&source);
                buffer.set_cursor(atom.len(), false);
                enter(&mut buffer, false);
                assert_eq!(
                    buffer.text(),
                    format!("{atom}{inserted_newline}{tail}"),
                    "{source}"
                );
                assert_eq!(buffer.cursor(), atom.len() + inserted_newline.len());
                let parsed = crate::ui::document::parse_ranged(buffer.text());
                let original = parsed
                    .blocks
                    .iter()
                    .find(|block| block.block.has_outer_caret())
                    .unwrap();
                assert_eq!(&buffer.text()[original.start..original.end], atom);
                assert!(matches!(
                    parsed.blocks[parsed.block_at(buffer.cursor()).unwrap()].block,
                    Block::Blank
                ));
                assert!(buffer.undo());
                assert_eq!(buffer.text(), source);
                assert_eq!(buffer.cursor(), atom.len());
                assert!(!buffer.undo());
            }
        }
    }
}

#[test]
fn blank_lines_between_code_and_images_delete_one_at_a_time_in_both_directions() {
    for newline in ["\n", "\r\n"] {
        let code = "```rs\nlet value = 1;\n```".replace('\n', newline);
        let image = "![图](photo.png)";
        for (before, after) in [(code.as_str(), image), (image, code.as_str())] {
            for backward in [false, true] {
                let source = format!("{before}{}{after}", newline.repeat(3));
                let mut buffer = TextBuffer::new(&source);
                for remaining in [2, 1] {
                    let parsed = crate::ui::document::parse_ranged(buffer.text());
                    let blank = parsed
                        .blocks
                        .iter()
                        .find(|block| matches!(block.block, Block::Blank))
                        .unwrap();
                    buffer.set_cursor(blank.start, false);
                    let before_delete = buffer.text().to_owned();
                    delete(&mut buffer, backward, &parsed);
                    assert_eq!(
                        buffer.text(),
                        format!("{before}{}{after}", newline.repeat(remaining))
                    );
                    let reparsed = crate::ui::document::parse_ranged(buffer.text());
                    assert!(reparsed
                        .blocks
                        .iter()
                        .any(|block| matches!(block.block, Block::Code { .. })));
                    assert!(reparsed
                        .blocks
                        .iter()
                        .any(|block| matches!(block.block, Block::Image { .. })));
                    assert!(buffer.undo());
                    assert_eq!(buffer.text(), before_delete);
                    assert!(buffer.redo());
                }
            }
        }
    }
}

#[test]
fn code_outer_delete_keys_enter_the_body_without_erasing_either_fence() {
    let source = "```rs\n中文\n```";
    let parsed = crate::ui::document::parse_ranged(source);
    let block = &parsed.blocks[0];
    let body = code_body(block, source);
    for (at, backward, target) in [
        (block.end, true, body.end),
        (block.start, false, body.start),
    ] {
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(at, false);
        delete(&mut buffer, backward, &parsed);
        assert_eq!(buffer.text(), source);
        assert_eq!(buffer.cursor(), target);
        delete(&mut buffer, backward, &parsed);
        assert!(buffer.text().starts_with("```rs\n"));
        assert!(buffer.text().ends_with("\n```"));
        assert_eq!(
            crate::ui::document::parse_ranged(buffer.text())
                .blocks
                .len(),
            1
        );
    }
}

#[test]
fn deleting_a_blank_after_code_then_backspace_keeps_the_closing_fence() {
    let source = "```rs\nvalue\n```\n\n![图](photo.png)";
    let mut buffer = TextBuffer::new(source);
    let parsed = crate::ui::document::parse_ranged(source);
    let blank = parsed
        .blocks
        .iter()
        .find(|block| matches!(block.block, Block::Blank))
        .unwrap();
    buffer.set_cursor(blank.start, false);
    delete(&mut buffer, true, &parsed);
    let after = "```rs\nvalue\n```\n![图](photo.png)";
    assert_eq!(buffer.text(), after);
    let parsed = crate::ui::document::parse_ranged(after);
    delete(&mut buffer, true, &parsed);
    assert_eq!(buffer.text(), after);
    assert_eq!(buffer.cursor(), code_body(&parsed.blocks[0], after).end);
}

#[test]
fn component_boundary_edits_preserve_code_metadata_and_the_following_image_identity() {
    let metadata = "<!-- mochi-code-block title=\"示例\" collapsed=\"false\" -->";
    let marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
    let code = "```rs\nvalue\n```";
    let source = format!("{metadata}\n{code}\n\n{marker}\n![图](photo.png)");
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
            format!("{metadata}\n{code}\n{marker}\n![图](photo.png)")
        );
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        let image = parsed
            .blocks
            .iter()
            .find(|block| matches!(block.block, Block::Image { .. }))
            .unwrap();
        assert!(
            crate::ui::block_markers::standalone_marker_before(buffer.text(), image.start)
                .is_some()
        );
    }
    let mut buffer = TextBuffer::new(&source);
    buffer.set_cursor(source.find("```rs").unwrap(), false);
    insert(&mut buffer, "前文");
    assert_eq!(buffer.text(), format!("前文\n{source}"));
}

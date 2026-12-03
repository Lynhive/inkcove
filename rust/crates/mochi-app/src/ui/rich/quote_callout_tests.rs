use super::*;

#[test]
fn nested_quote_mapping_editing_and_copy_preserve_prefixes_and_unicode() {
    let source = "> > **中文🙂** and tail";
    let parsed = crate::ui::document::parse_ranged(source);
    let rb = &parsed.blocks[0];
    let map = Mapping::block(rb, source);
    assert_eq!(map.source_at(0), source.find("中文").unwrap());
    assert!(map
        .units
        .iter()
        .all(|u| source.is_char_boundary(u.source.start) && source.is_char_boundary(u.source.end)));
    let mut buffer = TextBuffer::new(source);
    let start = source.find("中文").unwrap();
    buffer.set_cursor(start, false);
    buffer.set_cursor(start + "中文🙂".len(), true);
    assert_eq!(selected_markdown(&buffer), "> > **中文🙂**");
    insert(&mut buffer, "替换");
    assert_eq!(buffer.text(), "> > 替换 and tail");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
}

#[test]
fn nested_quote_enter_continues_and_backspace_outdents_one_level() {
    let source = "> > 中文🙂";
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(source.len(), false);
    enter(&mut buffer, false);
    assert_eq!(buffer.text(), "> > 中文🙂\n> > ");
    enter(&mut buffer, false);
    assert_eq!(buffer.text(), "> > 中文🙂\n> ");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "> > 中文🙂\n> > ");
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor("> > ".len(), false);
    delete(
        &mut buffer,
        true,
        &crate::ui::document::parse_ranged(source),
    );
    assert_eq!(buffer.text(), "> 中文🙂");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
}

#[test]
fn callout_title_and_body_mapping_keep_the_type_and_fold_markers() {
    let source = "> [!warning]- **标题🙂**\r\n> 正文";
    let parsed = crate::ui::document::parse_ranged(source);
    let title = Mapping::block(&parsed.blocks[0], source);
    let body = Mapping::block(&parsed.blocks[1], source);
    assert_eq!(title.source_at(0), source.find("标题").unwrap());
    assert_eq!(body.source_at(0), source.find("正文").unwrap());
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(title.source_at(0), false);
    insert(&mut buffer, "新");
    assert_eq!(buffer.text(), "> [!warning]- **新标题🙂**\r\n> 正文");
    assert!(buffer.undo());
    buffer.set_cursor(parsed.blocks[0].end, false);
    enter(&mut buffer, false);
    assert_eq!(buffer.text(), "> [!warning]- **标题🙂**\r\n> \r\n> 正文");
}

#[test]
fn default_callout_label_is_a_source_backed_atom_for_hits_copy_and_anchors() {
    for source in ["> [!NOTE]", "> [!tip]+", "> [!FAQ]- "] {
        let parsed = crate::ui::document::parse_ranged(source);
        let map = Mapping::block(&parsed.blocks[0], source);
        let (label, syntax) = crate::ui::document::callout_label_ranges(source).unwrap();
        let name = &source[label.clone()];
        assert_eq!(map.units.len(), 1);
        let unit = map.units.first().unwrap();
        assert_eq!(unit.source, label);
        assert_eq!(unit.text.as_str(), name);
        assert_eq!(map.start, label.start);
        assert_eq!(map.end, label.end);
        assert_eq!(map.source_at(0), label.start);
        assert_eq!(map.source_at(1), label.end);
        assert_eq!(
            Mapping::obvious_block_text(&parsed.blocks[0], source),
            Some(true)
        );
        assert_eq!(Mapping::block_text(&parsed.blocks[0], source), name);
        let live = crate::ui::live::layout(source, None, 600.0, &|_| None);
        let line = &live.layout.lines[0];
        assert_eq!(
            line.runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>(),
            name
        );
        let width = crate::ui::text::measure_runs(&line.runs, line.style);
        let y = line.y + line.height * 0.5;
        assert_eq!(
            live.hit(source, line.x + width * 0.25, y),
            Some(label.start)
        );
        assert_eq!(live.hit(source, line.x + width * 0.75, y), Some(label.end));
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(label.start, false);
        live.move_horizontal(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), label.end);
        live.move_horizontal(&mut buffer, false, false);
        assert_eq!(buffer.cursor(), label.start);
        buffer.set_cursor(label.start, false);
        buffer.set_cursor(label.end, true);
        assert_eq!(live.selected_text(&buffer), name);
        assert_eq!(selected_markdown(&buffer), source.trim_end());
        let anchor = crate::ui::comment_anchors::create(source, label.clone(), "comment").unwrap();
        assert_eq!(anchor.selected_text, name);
        assert_eq!(anchor.block_text, name);
        assert_eq!(
            crate::ui::comment_anchors::resolve(source, &anchor),
            Some(label.clone())
        );
        assert_eq!(buffer.text(), source);
        buffer.set_cursor(label.end, false);
        insert(&mut buffer, "新标题");
        let separator = if source.ends_with(' ') { "" } else { " " };
        assert_eq!(buffer.text(), format!("{source}{separator}新标题"));
        let result = crate::ui::document::parse_ranged(buffer.text());
        assert!(
            matches!(&result.blocks[0].block, Block::Callout { text, header: true, .. } if text == "新标题")
        );
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
        buffer.set_cursor(label.end, false);
        enter(&mut buffer, false);
        assert_eq!(buffer.text(), format!("{source}\n> "));
        assert!(buffer.undo());
        buffer.set_cursor(label.start, false);
        buffer.set_cursor(label.end, true);
        apply_format(&mut buffer, crate::ui::format::Format::Bold);
        assert_eq!(
            buffer.text(),
            source,
            "the structural type atom does not accept inline formatting"
        );
        insert(&mut buffer, "ordinary");
        assert_eq!(
            buffer.text(),
            format!(
                "{}ordinary{}",
                &source[..syntax.start],
                &source[syntax.end..]
            )
        );
        assert!(buffer.undo());
        buffer.set_cursor(label.end, false);
        delete(&mut buffer, true, &parsed);
        assert_eq!(
            buffer.text(),
            format!("{}{}", &source[..syntax.start], &source[syntax.end..])
        );
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
    }
}

#[test]
fn default_callout_label_ranges_rebase_after_unicode_and_crlf() {
    let source = "前文🙂\r\n\r\n> > [!nOtE]-\r\n> > 正文";
    let parsed = crate::ui::document::parse_ranged(source);
    let header = parsed
        .blocks
        .iter()
        .find(|block| matches!(block.block, Block::Callout { header: true, .. }))
        .unwrap();
    let map = Mapping::block(header, source);
    let start = source.find("nOtE").unwrap();
    let label = start..start + 4;
    assert_eq!(map.units.first().unwrap().source, label);
    assert_eq!(map.units.first().unwrap().text.as_str(), "nOtE");
    let anchor = crate::ui::comment_anchors::create(source, label.clone(), "comment").unwrap();
    assert_eq!(anchor.selected_text, "nOtE");
    assert_eq!(
        crate::ui::comment_anchors::resolve(source, &anchor),
        Some(label)
    );
    let moved_source = format!("inserted\r\n{source}");
    let moved_start = moved_source.find("nOtE").unwrap();
    assert_eq!(
        crate::ui::comment_anchors::resolve(&moved_source, &anchor),
        Some(moved_start..moved_start + 4)
    );
}

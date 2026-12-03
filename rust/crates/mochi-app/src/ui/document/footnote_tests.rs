use super::*;
use crate::ui::{draw::DrawCmd, editor::TextBuffer, rich, text};

#[test]
fn footnote_definitions_keep_source_and_map_repeated_unicode_labels_by_prefix() {
    let source = "前🙂[^标😀]\r\n\r\n  [^标😀]:\t **标😀** &amp; 后  \r\n尾";
    let parsed = parse_ranged(source);
    let definition = parsed
        .blocks
        .iter()
        .find(|block| matches!(block.block, Block::FootnoteDefinition { .. }))
        .unwrap();
    assert_eq!(
        &source[definition.start..definition.end],
        "  [^标😀]:\t **标😀** &amp; 后  "
    );
    assert!(
        matches!(&definition.block, Block::FootnoteDefinition { label, text }
        if label == "标😀" && text == "**标😀** &amp; 后  ")
    );
    let body = rich::body_range(definition, source);
    assert_eq!(&source[body.clone()], "**标😀** &amp; 后  ");
    let map = rich::Mapping::block(definition, source);
    assert_eq!(
        map.units
            .iter()
            .map(|unit| unit.text.as_str().to_owned())
            .collect::<String>(),
        "标😀 & 后  "
    );
    assert_eq!(&source[map.units.iter().next().unwrap().source], "标");
    let entity = map.units.iter().find(|unit| unit.text == "&").unwrap();
    assert_eq!(&source[entity.source], "&amp;");
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(body.start, false);
    buffer.set_cursor(body.end, true);
    assert_eq!(
        rich::selected_markdown(&buffer),
        "  [^标😀]:\t **标😀** &amp; 后  "
    );
}

#[test]
fn footnote_reference_mapping_and_real_layout_hits_use_whole_unicode_tokens() {
    let source = "前🙂[^标😀]后文";
    let live = crate::ui::live::layout(source, None, 600.0, &|_| None);
    let map = live.mapping(0);
    let note = map.units.iter().find(|unit| unit.text == "标😀").unwrap();
    assert_eq!(&source[note.source.clone()], "[^标😀]");
    assert_eq!(note.visible.end - note.visible.start, 1);
    let line = &live.layout.lines[0];
    let prefix = text::measure("前🙂", line.style);
    let run = line
        .runs
        .iter()
        .find(|run| run.emphasis == Emphasis::Footnote)
        .unwrap();
    let width = text::run_width(run, line.style);
    let y = line.y + line.height / 2.0;
    assert_eq!(
        live.hit(source, prefix + width * 0.2, y),
        Some(note.source.start)
    );
    assert_eq!(
        live.hit(source, prefix + width * 0.8, y),
        Some(note.source.end)
    );
    let mut painted = DrawList::new();
    paint(
        &mut painted,
        Rect::from_size(0.0, 0.0, 640.0, 640.0),
        &live.layout,
        0.0,
        theme::tokens().palette(false),
    );
    assert!(painted.cmds().iter().any(|command| matches!(command,
        DrawCmd::Text { text, style: TextStyle::Caption, rect, .. }
        if text == "标😀" && rect.height() < line.height)));
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(note.source.end, false);
    rich::delete(&mut buffer, true, &live.parsed);
    assert_eq!(buffer.text(), "前🙂后文");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
}

#[test]
fn definition_layout_paints_subtle_label_and_body_without_markdown_markers() {
    let source = "[^a😀]: **正文🙂** 后文 后文 后文 后文";
    let parsed = parse_ranged(source);
    let layout = layout_live(&parsed.blocks, source, None, 105.0, &|_| None);
    let lines = layout.lines_for_block(0);
    assert!(lines.len() > 2);
    assert_eq!(lines[0].visible_start, usize::MAX);
    assert_eq!(lines[0].runs[0].text, "a😀");
    let (label_start, label_end) = lines[0].source.unwrap();
    assert_eq!(&source[label_start..label_end], "a😀");
    assert!(lines.iter().all(|line| line.style == TextStyle::Caption
        && line.decoration == Decoration::FootnoteDefinition));
    assert!(lines[1..].iter().all(|line| line.x == lines[1].x));
    let palette = theme::tokens().palette(false);
    let mut list = DrawList::new();
    paint(
        &mut list,
        Rect::from_size(0.0, 0.0, 640.0, 640.0),
        &layout,
        0.0,
        palette,
    );
    let text = list
        .cmds()
        .iter()
        .filter_map(|command| match command {
            DrawCmd::Text { text, color, .. } => {
                assert_eq!(*color, palette.muted);
                Some(text.as_str())
            }
            _ => None,
        })
        .collect::<String>();
    assert!(text.starts_with("a😀正文🙂"));
    assert!(!text.contains("[^"));
    let raw = layout_live(&parsed.blocks, source, Some(0), 105.0, &|_| None);
    for line in raw.lines {
        let (start, end) = line.source.unwrap();
        assert_eq!(
            line.runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>(),
            &source[start..end]
        );
    }
}

#[test]
fn definition_body_hits_follow_wrapped_unicode_source_without_selecting_the_label() {
    let source = "  [^a😀]: 正文🙂 后文 后文 后文 后文";
    let live = crate::ui::live::layout(source, None, 105.0, &|_| None);
    let body = rich::body_range(&live.parsed.blocks[0], source);
    let map = live.mapping(0);
    assert_eq!(map.source_at(0), body.start);
    assert_eq!(
        live.offset_in_line(source, 0, 0.0),
        live.layout.lines[0].source.unwrap().0
    );
    for (index, line) in live.layout.lines.iter().enumerate().skip(1) {
        assert_eq!(
            live.offset_in_line(source, index, line.x),
            map.source_at(line.visible_start)
        );
        let first = map.source_at(line.visible_start);
        assert!(first >= body.start && first <= body.end);
        assert!(source.is_char_boundary(first));
    }
}

#[test]
fn definition_label_hits_and_selection_own_the_original_identifier_bytes() {
    let source = "前文\r\n\r\n  [^标😀]:\t **正文🙂** &amp; 后  ";
    let live = crate::ui::live::layout(source, None, 400.0, &|_| None);
    let (label_index, label) = live
        .layout
        .lines
        .iter()
        .enumerate()
        .find(|(_, line)| {
            line.decoration == Decoration::FootnoteDefinition && line.source.is_some()
        })
        .unwrap();
    let (start, end) = label.source.unwrap();
    assert_eq!(&source[start..end], "标😀");
    assert_eq!(start, source.find("[^标😀]").unwrap() + 2);
    let y = label.y + label.height / 2.0;
    for (offset, ch) in "标😀".char_indices() {
        let left = text::caret_x("标😀", offset, label.style);
        let right = text::caret_x("标😀", offset + ch.len_utf8(), label.style);
        assert_eq!(
            live.hit(source, label.x + left + (right - left) * 0.2, y),
            Some(start + offset),
        );
        assert_eq!(
            live.hit(source, label.x + left + (right - left) * 0.8, y),
            Some(start + offset + ch.len_utf8()),
        );
        let located = live.locate(start + offset).unwrap();
        assert_eq!(located.0, label_index);
        assert!((located.1 - left).abs() < 0.01);
    }
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(start + "标".len(), false);
    buffer.set_cursor(end, true);
    assert_eq!(live.selected_text(&buffer), "😀");
    assert_eq!(rich::selected_markdown(&buffer), "😀");
    let mut selected = DrawList::new();
    crate::ui::live::paint_selection(
        &mut selected,
        Rect::from_size(0.0, 0.0, 640.0, 640.0),
        &live,
        buffer.selection().0..buffer.selection().1,
        0.0,
        theme::tokens().palette(false),
    );
    let bands = selected
        .cmds()
        .iter()
        .filter_map(|command| match command {
            DrawCmd::RectAlpha { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(bands.len(), 1);
    assert_eq!(bands[0].top, label.y);
    assert!((bands[0].width() - text::measure("😀", label.style)).abs() < 0.01);
}

#[test]
fn definition_plain_copy_includes_source_label_and_preserves_body_editing_boundaries() {
    let source = "  [^标😀]:\t **正文🙂** &amp; 后  ";
    let live = crate::ui::live::layout(source, None, 400.0, &|_| None);
    let body = rich::body_range(&live.parsed.blocks[0], source);
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(source.len(), true);
    assert_eq!(live.selected_text(&buffer), "标😀\t 正文🙂 & 后  ");
    assert_eq!(rich::selected_markdown(&buffer), source);
    buffer.set_cursor(body.start, false);
    buffer.set_cursor(body.end, true);
    assert_eq!(live.selected_text(&buffer), "正文🙂 & 后  ");
    assert_eq!(rich::selected_markdown(&buffer), source);
    let first_body = live.mapping(0).start;
    buffer.set_cursor(first_body, false);
    rich::delete(&mut buffer, true, &live.parsed);
    assert_eq!(buffer.text(), "**正文🙂** &amp; 后  ");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
}

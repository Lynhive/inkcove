use super::*;
use crate::ui::draw::DrawCmd;

#[test]
fn nested_quote_lines_preserve_depth_and_crlf_byte_ranges() {
    let source = "> 一🙂\r\n> > **二**\r\n>>> 三\r\n> 四";
    let parsed = parse_ranged(source);
    assert_eq!(parsed.blocks.len(), 4);
    for (block, (depth, text)) in
        parsed
            .blocks
            .iter()
            .zip([(1, "一🙂"), (2, "**二**"), (3, "三"), (1, "四")])
    {
        assert!(
            matches!(&block.block, Block::Quote { depth: actual, text: actual_text }
            if *actual == depth && actual_text == text)
        );
        assert_eq!(source[block.start..block.end].lines().count(), 1);
    }
    let layout = layout_live(&parsed.blocks, source, None, 600.0, &|_| None);
    let step = quote_bar() + quote_indent();
    for (line, depth) in layout.lines.iter().zip([1, 2, 3, 1]) {
        assert_eq!(line.x, depth as f32 * step);
        assert_eq!(line.decoration, Decoration::QuoteBar { depth });
    }
    assert!(layout
        .lines
        .windows(2)
        .all(|pair| pair[1].y == pair[0].y + pair[0].height));
    let mut list = DrawList::new();
    let p = theme::tokens().palette(false);
    paint(
        &mut list,
        Rect::new(0.0, 0.0, 900.0, 600.0),
        &layout,
        0.0,
        p,
    );
    let bars = list
        .cmds()
        .iter()
        .filter(|cmd| {
            matches!(cmd,
        DrawCmd::Rect { rect, .. } if (rect.width() - quote_bar()).abs() < 0.01)
        })
        .count();
    assert_eq!(bars, 7);
    assert!(list.finish().is_ok());
}

#[test]
fn callouts_recognize_every_known_alias_case_insensitively() {
    for (names, kind) in [
        ("note", CalloutKind::Note),
        ("abstract summary tldr", CalloutKind::Abstract),
        ("info", CalloutKind::Info),
        ("todo", CalloutKind::Todo),
        ("tip hint", CalloutKind::Tip),
        ("important", CalloutKind::Important),
        ("success check done", CalloutKind::Success),
        ("question help faq", CalloutKind::Question),
        ("warning attention", CalloutKind::Warning),
        ("caution", CalloutKind::Caution),
        ("failure fail missing", CalloutKind::Failure),
        ("danger error", CalloutKind::Danger),
        ("bug", CalloutKind::Bug),
        ("example", CalloutKind::Example),
        ("quote cite", CalloutKind::Quote),
    ] {
        for name in names.split_whitespace() {
            for name in [name.to_owned(), name.to_ascii_uppercase()] {
                let source = format!("> [!{name}]+ Custom **title**\n> body");
                let parsed = parse_ranged(&source);
                assert!(matches!(&parsed.blocks[0].block,
                    Block::Callout { kind: actual, text, header: true, fold: Some(true), .. }
                    if *actual == kind && text == "Custom **title**"));
                assert!(matches!(&parsed.blocks[1].block,
                    Block::Callout { kind: actual, text, header: false, .. } if *actual == kind && text == "body"));
                assert_eq!(
                    &source[parsed.blocks[0].start..parsed.blocks[0].end],
                    source.lines().next().unwrap()
                );
            }
        }
    }
    assert!(matches!(
        &parse("> [!unknown] text")[0],
        Block::Quote { depth: 1, .. }
    ));
}

#[test]
fn folded_callout_is_editable_and_pdf_keeps_title_body_and_tint() {
    let source = "> [!WARNING]- Custom title\r\n> **Body** 🙂\r\nplain";
    let parsed = parse_ranged(source);
    let editor = layout_editor(&parsed.blocks, source, None, 600.0, &|_| None);
    assert!(editor.lines.iter().any(|line| line.block == 0));
    assert!(!editor.lines.iter().any(|line| line.block == 1));
    assert!(editor.lines.iter().any(|line| line.block == 2));
    let pdf = layout_live(&parsed.blocks, source, None, 600.0, &|_| None);
    assert!(pdf.lines.iter().any(|line| line.block == 1));
    let mut list = DrawList::new();
    let p = theme::tokens().palette(false);
    paint_export_in(
        &mut list,
        Rect::new(0.0, 0.0, 900.0, 600.0),
        &pdf,
        0.0,
        None,
        p,
    );
    assert!(list.cmds().iter().any(|cmd| matches!(cmd,
        DrawCmd::Rect { color, rect } if *color == CalloutKind::Warning.background(p) && rect.width() > 100.0)));
    assert!(list.cmds().iter().any(|cmd| matches!(cmd,
        DrawCmd::Rect { color, rect } if *color == CalloutKind::Warning.accent(p) && rect.width() == quote_bar())));
    assert!(list.cmds().iter().any(|cmd| matches!(cmd,
        DrawCmd::Text { text, color, emphasis, .. }
            if text == "Custom title" && *color == CalloutKind::Warning.accent(p) && emphasis.base() == Emphasis::Bold)));
    assert!(list
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == "Body")));
    assert!(list.finish().is_ok());
    assert_eq!(
        &source[parsed.blocks[1].start..parsed.blocks[1].end],
        "> **Body** 🙂"
    );
}

#[test]
fn callout_nesting_returns_to_the_outer_kind() {
    let source = "> [!note] Outer\n> > [!tip]+ Inner\n> > detail\n> outer body\n\n> ordinary";
    let parsed = parse_ranged(source);
    assert!(matches!(
        parsed.blocks[2].block,
        Block::Callout {
            kind: CalloutKind::Tip,
            depth: 2,
            header: false,
            ..
        }
    ));
    assert!(matches!(
        parsed.blocks[3].block,
        Block::Callout {
            kind: CalloutKind::Note,
            depth: 1,
            header: false,
            ..
        }
    ));
    assert!(matches!(
        parsed.blocks[5].block,
        Block::Quote { depth: 1, .. }
    ));
    let parsed = parse_ranged("> [!TIP]\n[ref]: target\n> ordinary");
    assert!(matches!(
        parsed.blocks.last().unwrap().block,
        Block::Quote { depth: 1, .. }
    ));
}

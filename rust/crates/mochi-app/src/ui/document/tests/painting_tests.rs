use super::*;

#[test]
fn only_the_visible_slice_is_painted() {
    // 一篇几千行的笔记，画完整篇会把每帧拖垮
    let long = (0..2000)
        .map(|i| format!("第 {i} 行"))
        .collect::<Vec<_>>()
        .join("\n");
    let doc = layout(&parse(&long), content_width(AREA));
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(&mut list, AREA, &doc, 0.0, &p);

    let drawn = texts(&list).len();
    assert!(drawn > 0);
    assert!(drawn < 60, "只该画视口内的行，实际画了 {drawn} 行");
}

#[test]
fn scrolling_moves_which_lines_are_visible() {
    let long = (0..500)
        .map(|i| format!("第 {i} 行"))
        .collect::<Vec<_>>()
        .join("\n");
    let doc = layout(&parse(&long), content_width(AREA));
    let p = *theme::tokens().palette(false);

    let mut top = DrawList::new();
    paint(&mut top, AREA, &doc, 0.0, &p);
    let mut scrolled = DrawList::new();
    paint(&mut scrolled, AREA, &doc, 2000.0, &p);

    assert!(texts(&top).contains(&"第 0 行".to_owned()));
    assert!(!texts(&scrolled).contains(&"第 0 行".to_owned()));
    assert!(!texts(&scrolled).is_empty());
}

#[test]
fn clipped_paint_keeps_nested_backgrounds_and_text_equivalent() {
    let source = ":::mochi-highlight color=\"blue\" title=\"外层\"\n外层中文\n<details open>\n<summary>内层</summary>\n内层中文 😀\n</details>\n```rust\nlet 中文 = \"😀\";\n```\n:::";
    let parsed = parse_ranged(source);
    let layout = layout_live(&parsed.blocks, source, None, content_width(AREA), &|_| None);
    let code_header = layout
        .lines
        .iter()
        .find(|line| matches!(line.decoration, Decoration::CodeHeader { .. }))
        .unwrap();
    let viewport = Rect::new(0.0, 0.0, 720.0, 180.0);
    let scroll = code_header.y + code_header.height + code_pad_y() * 0.5;
    let full_area = Rect::new(
        viewport.left,
        viewport.top,
        viewport.right,
        viewport.top + layout.height + viewport.height(),
    );
    let palette = theme::tokens().palette(false);
    let mut full = DrawList::new();
    paint(&mut full, full_area, &layout, 0.0, palette);
    let mut clipped = DrawList::new();
    paint(&mut clipped, viewport, &layout, scroll, palette);

    let expected_window = Rect::new(
        viewport.left,
        viewport.top + scroll,
        viewport.right,
        viewport.bottom + scroll,
    );
    assert_eq!(
        text_payloads_in_window(&clipped, viewport),
        text_payloads_in_window(&full, expected_window),
        "clipped text should match the full render's visible slice"
    );
    assert!(
        text_payloads_in_window(&clipped, viewport)
            .iter()
            .any(|text| text.contains("中文") || text.contains("😀")),
        "the CJK/emoji body should remain visible after scrolling"
    );
    assert!(clipped.cmds().iter().any(
        |command| matches!(command, DrawCmd::RoundedRect { color, .. } if *color == 0xeaf3ff)
    ));
    assert!(clipped
        .cmds()
        .iter()
        .any(|command| matches!(command, DrawCmd::RoundedRect { color, .. } if *color == CODE_BG)));
    assert!(full.finish().is_ok());
    assert!(clipped.finish().is_ok());
}

#[test]
fn scrolling_is_bounded_by_the_document_height() {
    let doc = layout(&parse("只有一行"), content_width(AREA));
    // 内容不足一屏时根本不该能滚
    assert_eq!(max_scroll(&doc, AREA), 0.0);

    let long = (0..500)
        .map(|i| format!("第 {i} 行"))
        .collect::<Vec<_>>()
        .join("\n");
    let big = layout(&parse(&long), content_width(AREA));
    assert!(max_scroll(&big, AREA) > 0.0);
    assert!(max_scroll(&big, AREA) < big.height);
}

#[test]
fn a_quote_gets_a_bar_and_code_gets_a_card_with_a_header() {
    let doc = layout(
        &parse("> 引用\n\n```rust\nlet a = 1; // hi\n```"),
        content_width(AREA),
    );
    let header = doc
        .lines
        .iter()
        .find(|l| matches!(l.decoration, Decoration::CodeHeader { .. }))
        .unwrap();
    assert_eq!(
        header.decoration,
        Decoration::CodeHeader {
            body_lines: 1,
            collapsed: false
        }
    );
    assert_eq!(header.height, CODE_HEADER_H);
    let code = doc
        .lines
        .iter()
        .find(|l| matches!(l.decoration, Decoration::CodeBackground { .. }))
        .unwrap();
    assert_eq!(
        code.y,
        header.y + CODE_HEADER_H + code_pad_y(),
        "正文在头部 + 20px 留白之后"
    );
    assert_eq!(code.x, code_pad_x() + code_line_number_width(1));
    assert!(
        code.tokens
            .iter()
            .any(|t| t.kind == highlight::Token::Keyword),
        "`let` 要着色"
    );
    assert!(code
        .tokens
        .iter()
        .any(|t| t.kind == highlight::Token::Comment));

    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(&mut list, AREA, &doc, 0.0, &p);
    // 卡片底色是 CSS 写死的 #f8f9fa；语言名与着色文字都画了出来
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::RoundedRect { color, .. } if *color == CODE_BG)));
    let t = texts(&list);
    assert!(t.contains(&"rust".to_owned()));
    assert!(
        t.contains(&"let".to_owned()) && t.contains(&"// hi".to_owned()),
        "{t:?}"
    );
    assert!(list.cmds().iter().any(|c| matches!(c, DrawCmd::Text { color, .. } if *color == highlight::color(highlight::Token::Keyword, false))));
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Rect { rect, color }
            if *color == p.border && rect.width() <= quote_bar() + 0.01)));
    assert!(list.finish().is_ok());
}

#[test]
fn code_card_without_title_keeps_only_a_top_right_language_label() {
    let old = super::super::super::editor_preferences::current();
    let _restore = PreferencesGuard(old.clone());
    let mut prefs = old;
    prefs.code_show_title = false;
    super::super::super::editor_preferences::set(prefs);

    let doc = layout(&parse("```rust\nlet value = 1;\n```"), content_width(AREA));
    let header = doc
        .lines
        .iter()
        .find(|line| matches!(line.decoration, Decoration::CodeHeader { .. }))
        .unwrap();
    let code = doc
        .lines
        .iter()
        .find(|line| matches!(line.decoration, Decoration::CodeBackground { .. }))
        .unwrap();
    assert_eq!(header.height, 0.0);
    assert_eq!(code.y, header.y + code_pad_y());

    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(&mut list, AREA, &doc, 0.0, &p);
    assert!(texts(&list).contains(&"rust".to_owned()));
    assert!(!texts(&list).contains(&"代码块名称".to_owned()));
}

#[test]
fn an_empty_document_paints_nothing_and_balances_the_clip_stack() {
    let doc = layout(&parse(""), content_width(AREA));
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(&mut list, AREA, &doc, 0.0, &p);
    assert!(texts(&list).is_empty());
    assert!(list.finish().is_ok());
}

#[test]
fn a_zero_sized_area_is_skipped_entirely() {
    let doc = layout(&parse("内容"), 300.0);
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(&mut list, Rect::new(0.0, 0.0, 0.0, 0.0), &doc, 0.0, &p);
    assert!(list.is_empty());
    assert!(list.finish().is_ok());
}

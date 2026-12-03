use super::*;

#[test]
fn editor_heading_separators_share_margins_and_keep_a_single_heading_line() {
    let _restore = PreferencesGuard(super::super::super::editor_preferences::current());
    for (font_size, line_height, top, bottom, paragraph) in [
        (14.0, 1.75, 16.0, 4.0, 0.0),
        (18.0, 2.5, 40.0, 30.0, 12.0),
        (18.0, 1.1, 9.0, 2.0, 36.0),
        (14.0, 1.75, 0.0, 0.0, 0.0),
    ] {
        let mut prefs = super::super::super::editor_preferences::Preferences::default();
        prefs.font_size = font_size;
        prefs.line_height = line_height;
        prefs.heading_top[1] = top;
        prefs.heading_bottom[1] = bottom;
        prefs.paragraph_spacing = paragraph;
        super::super::super::editor_preferences::set(prefs);
        for newline in ["\n", "\r\n"] {
            let source =
                format!("前文{newline}{newline}## 运行态{newline}{newline}进程正在占用 CPU");
            let parsed = parse_ranged(&source);
            let mut cache = LayoutCache::default();
            let laid =
                layout_editor_cached(&parsed.blocks, &source, None, 600.0, &|_| None, &mut cache);
            assert_eq!(laid.lines.len(), 5);
            let before = &laid.lines_for_block(0)[0];
            let heading = laid.lines_for_block(2);
            assert_eq!(heading.len(), 1);
            assert_eq!(heading[0].height, TextStyle::Heading2.line_height());
            let after = &laid.lines_for_block(4)[0];
            let minimum = font_size.min(TextStyle::Document.line_height());
            assert!(
                (heading[0].y - before.y - before.height - paragraph.max(top).max(minimum)).abs()
                    < 0.001
            );
            assert!(
                (after.y - heading[0].y - heading[0].height - bottom.max(paragraph).max(minimum))
                    .abs()
                    < 0.001
            );
            for blank in [1, 3] {
                let focused = layout_editor_cached(
                    &parsed.blocks,
                    &source,
                    Some(blank),
                    600.0,
                    &|_| None,
                    &mut cache,
                );
                assert_eq!(focused.lines, laid.lines);
                assert_eq!(focused.height, laid.height);
            }
        }
    }
}

#[test]
fn editor_heading_separators_preserve_every_additional_and_trailing_blank_line() {
    let _restore = PreferencesGuard(super::super::super::editor_preferences::current());
    let mut prefs = super::super::super::editor_preferences::Preferences::default();
    prefs.heading_top[1] = 35.0;
    prefs.heading_bottom[1] = 8.0;
    prefs.paragraph_spacing = 20.0;
    super::super::super::editor_preferences::set(prefs);
    for newline in ["\n", "\r\n"] {
        let baseline_source =
            format!("前文{newline}{newline}## 运行态{newline}{newline}正文{newline}{newline}");
        let parsed = parse_ranged(&baseline_source);
        let baseline = layout_editor(&parsed.blocks, &baseline_source, None, 600.0, &|_| None);
        let baseline_body = baseline.lines_for_block(4)[0].y;
        for before in 1..=4 {
            for after in 1..=4 {
                let source = format!(
                    "前文{}## 运行态{}正文{newline}{newline}",
                    newline.repeat(before + 1),
                    newline.repeat(after + 1),
                );
                let parsed = parse_ranged(&source);
                let laid = layout_editor(&parsed.blocks, &source, None, 600.0, &|_| None);
                let body = before + after + 2;
                let extra_height = (before + after - 2) as f32 * TextStyle::Document.line_height();
                assert!(
                    (laid.lines_for_block(body)[0].y - baseline_body - extra_height).abs() < 0.001
                );
                assert!((laid.height - baseline.height - extra_height).abs() < 0.001);
                for blank in 2..=before {
                    assert_eq!(
                        laid.lines_for_block(blank)[0].height,
                        TextStyle::Document.line_height()
                    );
                }
                for blank in before + 3..body {
                    assert_eq!(
                        laid.lines_for_block(blank)[0].height,
                        TextStyle::Document.line_height()
                    );
                }
                for blank in body + 1..parsed.blocks.len() {
                    assert_eq!(
                        laid.lines_for_block(blank)[0].height,
                        TextStyle::Document.line_height()
                    );
                }
            }
        }
    }
}

#[test]
fn live_source_single_line_keeps_following_block_geometry_stable() {
    let old = super::super::super::editor_preferences::current();
    let _restore = PreferencesGuard(old.clone());
    let mut prefs = old;
    prefs.live_line_source = true;
    // 下划线让位置跳动更明显：源码原本没有预留已渲染标题下划线所占的空间。
    //
    prefs.heading_underline[0] = true;
    super::super::super::editor_preferences::set(prefs);

    let source = "# 标题\n\n后续段落";
    let parsed = parse_ranged(source);
    let mut cache = LayoutCache::default();
    let rendered = layout_editor_cached(&parsed.blocks, source, None, 600.0, &|_| None, &mut cache);
    let source_layout = layout_editor_cached(
        &parsed.blocks,
        source,
        Some(0),
        600.0,
        &|_| None,
        &mut cache,
    );
    let y_for = |layout: &Layout, block| {
        layout
            .lines
            .iter()
            .find(|line| line.block == block)
            .map(|line| line.y)
            .unwrap()
    };
    assert_eq!(rendered.height, source_layout.height);
    assert_eq!(y_for(&rendered, 2), y_for(&source_layout, 2));
    assert!(source_layout.lines.iter().any(|line| {
        line.block == 0 && line.source.is_some() && line.runs[0].text == "# 标题"
    }));
}

#[test]
fn ordered_list_numbers_leave_space_before_wrapped_text() {
    let _prefs = electron_spacing_preferences();
    let source =
        "9. 九\n10. 番茄钟\n99. 九十九\n100. 一百\n    1000. 嵌套列表的长正文需要换行并且保持对齐";
    let parsed = parse_ranged(source);
    let layout = layout_editor(&parsed.blocks, source, None, 240.0, &|_| None);
    for bi in 0..parsed.blocks.len() {
        let rows = layout.lines_for_block(bi);
        let marker = &rows[0];
        let body = &rows[1..];
        assert!(!body.is_empty());
        let marker_end = marker.x + text::measure_runs(&marker.runs, marker.style);
        assert!(body[0].x >= marker_end + marker.style.font_size() * 0.35 - 0.001);
        assert!(body.iter().all(|line| line.x == body[0].x));
    }
    assert!(
        layout.lines_for_block(4).len() > 2,
        "nested item should wrap"
    );
}

#[test]
fn cached_rich_layout_keeps_empty_rows_stable_across_focus_changes() {
    let _prefs = electron_spacing_preferences();
    let source = "- 一\n\n- 二\n\n- 三";
    let parsed = parse_ranged(source);
    let mut cache = LayoutCache::default();
    let layout = layout_editor_cached(&parsed.blocks, source, None, 600.0, &|_| None, &mut cache);
    let items = layout
        .lines
        .iter()
        .filter(|line| line.visible_start == usize::MAX)
        .collect::<Vec<_>>();
    assert_eq!(items.len(), 3, "each bullet has one marker row");
    assert_eq!(
        layout
            .lines
            .iter()
            .filter(|line| matches!(parsed.blocks[line.block].block, Block::Blank))
            .count(),
        2
    );

    // 聚焦空行时，不能增删其他行或移动无关
    // 内容。之前的正式缓存会折叠除当前行以外的所有行，
    // 导致连续按 Enter 看起来没有效果。
    let blank = parsed
        .blocks
        .iter()
        .position(|block| matches!(block.block, Block::Blank))
        .unwrap();
    let source_layout = layout_editor_cached(
        &parsed.blocks,
        source,
        Some(blank),
        600.0,
        &|_| None,
        &mut cache,
    );
    assert_eq!(
        source_layout
            .lines
            .iter()
            .filter(|line| {
                line.source.is_some() && matches!(parsed.blocks[line.block].block, Block::Blank)
            })
            .count(),
        2
    );
    assert_eq!(layout.height, source_layout.height);
    let first_item_y = layout
        .lines
        .iter()
        .find(|line| line.block == 0 && line.visible_start == usize::MAX)
        .map(|line| line.y)
        .unwrap();
    let active_first_item_y = source_layout
        .lines
        .iter()
        .find(|line| line.block == 0 && line.visible_start == usize::MAX)
        .map(|line| line.y)
        .unwrap();
    assert_eq!(
        first_item_y, active_first_item_y,
        "entering a later blank must not move preceding blocks"
    );

    // 源码行模式保留相同的空行几何位置，同时显示
    // 当前非空块的 Markdown 标记。
    let mut source_prefs = super::super::super::editor_preferences::current();
    source_prefs.live_line_source = true;
    super::super::super::editor_preferences::set(source_prefs);
    let source_layout = layout_editor_cached(
        &parsed.blocks,
        source,
        Some(blank),
        600.0,
        &|_| None,
        &mut cache,
    );
    assert_eq!(
        source_layout
            .lines
            .iter()
            .filter(|line| {
                line.source.is_some() && matches!(parsed.blocks[line.block].block, Block::Blank)
            })
            .count(),
        2
    );
}

#[test]
fn persisted_marker_lines_and_crlf_do_not_split_a_visual_list() {
    let _prefs = electron_spacing_preferences();
    let marker =
        |id: u8| format!("<!-- mochi:block block_00000000-0000-4000-8000-00000000000{id} -->");
    let marked = format!(
        "{}\r\n- one\r\n{}\r\n- two\r\n{}\r\n- three",
        marker(1),
        marker(2),
        marker(3)
    );
    let plain = "- one\r\n- two\r\n- three";
    let parsed = parse_ranged(&marked);
    assert_eq!(
        parsed
            .blocks
            .iter()
            .filter(|block| matches!(block.block, Block::ListItem { .. }))
            .count(),
        3
    );
    assert!(parsed.blocks.iter().all(|block| {
        !matches!(&block.block, Block::Paragraph(text) if text.contains("mochi:block"))
    }));

    let mut marked_cache = LayoutCache::default();
    let marked_layout = layout_editor_cached(
        &parsed.blocks,
        &marked,
        None,
        600.0,
        &|_| None,
        &mut marked_cache,
    );
    let plain_parsed = parse_ranged(plain);
    let mut plain_cache = LayoutCache::default();
    let plain_layout = layout_editor_cached(
        &plain_parsed.blocks,
        plain,
        None,
        600.0,
        &|_| None,
        &mut plain_cache,
    );
    assert_eq!(marked_layout.height, plain_layout.height);
    assert_eq!(
        marked_layout
            .lines
            .iter()
            .map(|line| line.y)
            .collect::<Vec<_>>(),
        plain_layout
            .lines
            .iter()
            .map(|line| line.y)
            .collect::<Vec<_>>()
    );
}

#[test]
fn reading_layout_collapses_repeated_markdown_blank_lines_but_separates_blocks() {
    let _prefs = electron_spacing_preferences();
    let one = "- one\r\n\r\n- two";
    let many = "- one\r\n\r\n\r\n\r\n- two";
    let one_parsed = parse_ranged(one);
    let many_parsed = parse_ranged(many);
    let one_layout = layout_live(&one_parsed.blocks, one, None, 600.0, &|_| None);
    let many_layout = layout_live(&many_parsed.blocks, many, None, 600.0, &|_| None);
    assert_eq!(one_layout.height, many_layout.height);
    assert_eq!(
        one_layout
            .lines
            .iter()
            .map(|line| line.y)
            .collect::<Vec<_>>(),
        many_layout
            .lines
            .iter()
            .map(|line| line.y)
            .collect::<Vec<_>>()
    );

    let paragraph = layout_live(
        &parse_ranged("甲\n\n乙").blocks,
        "甲\n\n乙",
        None,
        600.0,
        &|_| None,
    );
    let first = &paragraph.lines[0];
    let second = &paragraph.lines[1];
    assert_eq!(
        second.y - (first.y + first.height),
        8.0,
        "one Markdown separator keeps one paragraph margin"
    );
}

#[test]
fn block_margins_collapse_against_previous_paragraph_like_css_margins() {
    let _prefs = electron_spacing_preferences();
    let source = "段落\n\n> 引用\n\n```text\n代码\n```\n\n| a | b |\n| --- | --- |\n| 1 | 2 |";
    let parsed = parse_ranged(source);
    let layout = layout_live(&parsed.blocks, source, None, 600.0, &|_| None);
    let paragraph = layout
        .lines
        .iter()
        .find(|line| line.runs.first().is_some_and(|run| run.text == "段落"))
        .unwrap();
    let quote = layout
        .lines
        .iter()
        .find(|line| matches!(line.decoration, Decoration::QuoteBar { .. }))
        .unwrap();
    assert_eq!(
        quote.y - (paragraph.y + paragraph.height),
        20.0,
        "blockquote margin should collapse with paragraph margin"
    );
    let code = layout
        .lines
        .iter()
        .find(|line| matches!(line.decoration, Decoration::CodeHeader { .. }))
        .unwrap();
    assert_eq!(
        code.y - (quote.y + quote.height),
        20.0,
        "code card margin should be one block margin"
    );
    let table = layout
        .lines
        .iter()
        .find(|line| matches!(line.decoration, Decoration::TableRow { .. }))
        .unwrap();
    let code_end = layout
        .lines
        .iter()
        .rfind(|line| matches!(line.decoration, Decoration::CodeBackground { .. }))
        .unwrap();
    assert_eq!(
        table.y - (code_end.y + code_end.height),
        code_pad_y() + 1.0 + CODE_MARGIN,
        "table should not add a second block margin after the code card"
    );
}

#[test]
fn a_long_paragraph_is_wrapped_into_several_visual_lines() {
    let long = "墨池是一个 AI 原生的桌面笔记应用".repeat(6);
    let doc = layout(&parse(&long), 400.0);
    assert!(
        doc.lines.len() > 3,
        "应当断成多行，实际 {}",
        doc.lines.len()
    );
    // 每一行都在最大行宽以内
    for line in &doc.lines {
        assert!(text::measure_runs(&line.runs, line.style) <= max_line_width() + 1.0);
    }
}

#[test]
fn lines_advance_monotonically_and_never_overlap() {
    let doc = layout(
        &parse("# 标题\n\n段落一\n\n- 列表\n- 列表二\n\n> 引用\n\n```\n代码\n```\n\n---\n\n结尾"),
        600.0,
    );
    // 布局最容易错的地方：某个块忘了推进 y，后面的内容叠上去。
    //
    // 仅列表项的「符号 + 首行文字」允许共享 y（两者位于同一基线并由 x 区分）；
    // 因此校验判据为 y 单调不减，且同 y 的两行其 x 坐标必须不同。
    assert!(doc.lines.len() > 5);
    for pair in doc.lines.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        assert!(b.y >= a.y - 0.01, "行 {:?} 的 y 倒退了", plain(b));
        if b.y < a.y + a.height - 0.01 {
            assert!(
                (b.x - a.x).abs() > 0.01,
                "行 {:?} 与 {:?} 完全重叠在 y={}",
                plain(b),
                plain(a),
                b.y
            );
        }
    }
    let last = doc.lines.last().unwrap();
    assert!(doc.height > last.y + last.height - 0.01);
}

#[test]
fn a_heading_takes_more_vertical_space_than_a_paragraph() {
    let h = layout(&parse("# 标题"), 600.0);
    let p = layout(&parse("标题"), 600.0);
    assert!(h.height > p.height);
}

#[test]
fn code_lines_wrap_by_default_and_keep_their_code_indent() {
    let long_code = format!("```\n{}\n```", "x".repeat(400));
    let doc = layout(&parse(&long_code), 300.0);
    let code: Vec<&LaidOutLine> = doc
        .lines
        .iter()
        .filter(|l| matches!(l.decoration, Decoration::CodeBackground { .. }))
        .collect();
    assert!(code.len() > 1, "默认应在代码卡片内自动换行");
    assert_eq!(
        code.iter()
            .map(|line| line
                .runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>())
            .collect::<String>(),
        "x".repeat(400)
    );
    assert_eq!(
        code.first().unwrap().decoration,
        Decoration::CodeBackground {
            line_number: Some(1)
        }
    );
}

#[test]
fn code_overflow_and_line_number_preferences_change_the_layout() {
    let old = super::super::super::editor_preferences::current();
    let _restore = PreferencesGuard(old.clone());
    let long_code = format!("```\n{}\n```", "x".repeat(400));
    let mut prefs = old;
    prefs.code_wrap = false;
    prefs.code_show_line_numbers = false;
    super::super::super::editor_preferences::set(prefs);

    let doc = layout(&parse(&long_code), 300.0);
    let code = doc
        .lines
        .iter()
        .filter(|line| matches!(line.decoration, Decoration::CodeBackground { .. }))
        .collect::<Vec<_>>();
    assert_eq!(code.len(), 1, "横向滚动模式不应改写代码结构");
    assert_eq!(code[0].x, code_pad_x(), "隐藏行号后正文应贴回内边距");
    assert_eq!(
        code[0].decoration,
        Decoration::CodeBackground { line_number: None }
    );
    assert!(code_horizontal_overflow(&doc, 0, 300.0) > 0.0);

    let mut scrolled = doc.clone();
    for line in &mut scrolled.lines {
        if matches!(line.decoration, Decoration::CodeBackground { .. }) {
            line.x -= 40.0;
        }
    }
    let mut list = DrawList::new();
    paint(
        &mut list,
        AREA,
        &scrolled,
        0.0,
        theme::tokens().palette(false),
    );
    let code_y = code[0].y;
    assert!(list.cmds().iter().any(|command| {
        matches!(command, DrawCmd::PushClip { rect }
            if (rect.top - (AREA.top + code_y)).abs() < 0.01
                && (rect.left - (AREA.left + padding_x() + code_pad_x())).abs() < 0.01)
    }));
    assert!(list.finish().is_ok());
}
#[test]
fn editor_block_separators_share_margins_between_paragraphs_and_images() {
    let _restore = PreferencesGuard(super::super::super::editor_preferences::current());
    let mut prefs = super::super::super::editor_preferences::Preferences::default();
    prefs.font_size = 14.0;
    prefs.line_height = 1.75;
    prefs.paragraph_spacing = 12.0;
    prefs.block_spacing = 10.0;
    super::super::super::editor_preferences::set(prefs);

    let source = "第一段\n\n第二段\n\n![图](shot.webp)";
    let parsed = parse_ranged(source);
    let laid = layout_editor(&parsed.blocks, source, None, 600.0, &|_| Some((400, 200)));
    let p1 = &laid.lines_for_block(0)[0];
    let p2 = &laid.lines_for_block(2)[0];
    let img = &laid.lines_for_block(4)[0];
    let minimum = 14.0f32.min(TextStyle::Document.line_height());
    // 单个标准 Markdown 空行复用块间距，不再叠加一整行正文 + 双倍边距
    assert!((p2.y - (p1.y + p1.height) - 12.0f32.max(minimum)).abs() < 0.001);
    assert!((img.y - (p2.y + p2.height) - 12.0f32.max(10.0).max(minimum)).abs() < 0.001);
}

#[test]
fn aligned_div_wrapper_centers_readme_header_and_hides_wrapper_tags() {
    let source = concat!(
        "<div align='center'>\n",
        "\n",
        "<img src='public/logo.svg' alt='' width='64' height='64'>\n",
        "\n",
        "# 墨池 · Inkcove\n",
        "\n",
        "简介文本\n",
        "\n",
        "</div>\n",
        "\n",
        "![截图](docs/screenshots/study-editor.webp)\n",
        "\n",
        "按 <kbd>Ctrl+N</kbd> 新建笔记。\n",
    );
    let parsed = parse_ranged(source);
    assert!(
        !parsed
            .blocks
            .iter()
            .any(|b| matches!(&b.block, Block::Paragraph(t) if t.contains("<div") || t.contains("</div>"))),
        "aligned div wrapper tags should not render as literal paragraphs"
    );
    assert!(
        matches!(parsed.blocks[0].block, Block::Image { .. }),
        "leading structural blank inside <div align='center'> should not create an empty top row"
    );
    let laid = layout_editor(&parsed.blocks, source, None, 600.0, &|src| {
        if src.ends_with("logo.svg") {
            Some((512, 512))
        } else {
            Some((1200, 600))
        }
    });
    let logo_line = &laid.lines_for_block(0)[0];
    assert!(
        (logo_line.x - (600.0 - 64.0) / 2.0).abs() < 0.5,
        "expected centered 64px logo, got x={}",
        logo_line.x
    );
    let heading_bi = parsed
        .blocks
        .iter()
        .position(|b| matches!(b.block, Block::Heading { level: 1, .. }))
        .unwrap();
    assert!(laid.lines_for_block(heading_bi)[0].x > 50.0);

    let after_bi = parsed
        .blocks
        .iter()
        .position(|b| matches!(&b.block, Block::Paragraph(t) if t.contains("新建笔记")))
        .unwrap();
    let after_line = &laid.lines_for_block(after_bi)[0];
    assert_eq!(
        after_line.x, 0.0,
        "blocks after </div> must return to left alignment"
    );
    let visible = plain(after_line);
    assert!(visible.contains("Ctrl+N"));
    assert!(!visible.contains("<kbd>"));
}

use super::*;
use crate::ui::document::LaidOutLine;
use crate::ui::draw::TextStyle;

const W: f32 = 600.0;
const SRC: &str =
    "# 标题\n\n这是**粗体**和普通。\n\n- 第一项\n- 第二项\n\n```rs\nlet a = 1;\n```\n";

#[test]
fn inline_break_rows_keep_carets_hits_bounds_and_atomic_navigation() {
    let source = "前<br><br/>**后🙂**<BR />";
    for live in [
        layout(source, None, W, &|_| None),
        inline_layout(source, W, TextStyle::Document),
        inline_cell_layout(source, W, TextStyle::Table, false),
    ] {
        let rows = &live.layout.lines;
        assert_eq!(
            rows.iter()
                .map(|line| line
                    .runs
                    .iter()
                    .map(|run| run.text.as_str())
                    .collect::<String>())
                .collect::<Vec<_>>(),
            vec!["前", "", "后🙂", ""]
        );
        assert_eq!(
            rows.iter()
                .map(|line| line.visible_start)
                .collect::<Vec<_>>(),
            vec![0, 2, 3, 6]
        );
        let map = live.mapping(0);
        for visible in 0..=6 {
            let at = map.source_at(visible);
            let caret = live.caret(at).unwrap();
            assert_eq!(
                live.hit(source, caret.left, (caret.top + caret.bottom) / 2.0),
                Some(at)
            );
        }
        let first_break = source.find("<br>").unwrap();
        let second_break = first_break + "<br>".len();
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(first_break, false);
        live.move_horizontal(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), second_break);
        assert_eq!(live.locate(buffer.cursor()).unwrap().0, 1);
        assert_eq!(
            live.line_bounds(buffer.cursor()),
            (second_break, second_break)
        );
        live.move_horizontal(&mut buffer, false, false);
        assert_eq!(buffer.cursor(), first_break);
        assert_eq!(live.locate(buffer.cursor()).unwrap().0, 0);
        let after_blank = live.move_vertical(source, second_break, 1, 0.0);
        assert_eq!(after_blank, source.find('后').unwrap());
        assert_eq!(
            live.move_vertical(source, after_blank, -1, 0.0),
            second_break
        );

        buffer.set_cursor(0, false);
        buffer.set_cursor(source.len(), true);
        assert_eq!(live.selected_text(&buffer), "前\n\n后🙂\n");
        assert_eq!(crate::ui::rich::selected_markdown(&buffer), source);
        buffer.set_cursor(live.offset_in_line(source, 1, 0.0), false);
        crate::ui::rich::insert(&mut buffer, "中");
        assert_eq!(buffer.text(), "前<br>中<br/>**后🙂**<BR />");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
    }
}

#[test]
fn comment_range_geometry_matches_selection_without_copying_document() {
    let source = format!("{}\n{}", SRC, SRC.repeat(30));
    let live = layout(&source, None, W, &|_| None);
    let area = Rect::from_size(15.0, 20.0, 700.0, 280.0);
    let palette = theme::tokens().palette(false);
    let mut buffer = TextBuffer::new(&source);
    let start = source.find("粗体").unwrap();
    let end = source.len() - 1;
    buffer.set_cursor(start, false);
    buffer.set_cursor(end, true);
    for scroll in [0.0, 150.0, live.layout.height - 250.0] {
        let mut selection = DrawList::new();
        paint_overlay(
            &mut selection,
            area,
            &live,
            &buffer,
            scroll,
            true,
            false,
            palette,
        );
        let mut comment = DrawList::new();
        paint_selection(&mut comment, area, &live, start..end, scroll, palette);
        let rectangles = |list: &DrawList| {
            list.cmds()
                .iter()
                .filter_map(|cmd| {
                    if let crate::ui::draw::DrawCmd::RectAlpha { rect, .. } = cmd {
                        Some(*rect)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(rectangles(&comment), rectangles(&selection));
        assert!(!rectangles(&comment).is_empty());
    }
}

#[test]
fn blocks_carry_their_source_ranges() {
    let p = document::parse_ranged(SRC);
    let heading = &p.blocks[0];
    assert_eq!(&SRC[heading.start..heading.end], "# 标题");
    let para = p
        .blocks
        .iter()
        .find(|b| matches!(b.block, Block::Paragraph(_)))
        .unwrap();
    assert_eq!(&SRC[para.start..para.end], "这是**粗体**和普通。");
    let code = p
        .blocks
        .iter()
        .find(|b| matches!(b.block, Block::Code { .. }))
        .unwrap();
    assert_eq!(&SRC[code.start..code.end], "```rs\nlet a = 1;\n```");
    // 以换行结尾：末尾还有一个空块，光标能停在文末
    assert_eq!(p.blocks.last().unwrap().start, SRC.len());
    assert_eq!(p.block_at(0), Some(0));
    assert_eq!(p.block_at(heading.end), Some(0), "块末尾的位置归该块");
    assert_eq!(p.block_at(heading.end + 1), Some(1), "换行之后是下一个块");
}

#[test]
fn frontmatter_moves_the_body_start() {
    let p = document::parse_ranged("---\ntitle: x\n---\n正文");
    assert_eq!(p.body_start, "---\ntitle: x\n---\n".len());
    assert_eq!(p.blocks.len(), 1);
    assert_eq!(p.blocks[0].block, Block::Paragraph("正文".into()));
}

#[test]
fn the_active_block_keeps_its_rich_text_and_hidden_syntax() {
    let para_start = SRC.find("这是").unwrap();
    let live = layout(SRC, Some(para_start + 3), W, &|_| None);
    let bi = live.parsed.block_at(para_start + 3).unwrap();
    assert!(matches!(live.parsed.blocks[bi].block, Block::Paragraph(_)));
    let raw: Vec<&LaidOutLine> = live.layout.lines.iter().filter(|l| l.block == bi).collect();
    assert_eq!(raw.len(), 1);
    let shown: String = raw[0].runs.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(shown, "这是粗体和普通。", "编辑时仍然保持富文本");
    assert!(raw[0].source.is_none());
    // 标题仍是渲染态：不带 `# `
    let heading_line = live.layout.lines.iter().find(|l| l.block == 0).unwrap();
    assert_eq!(heading_line.runs[0].text, "标题");
    assert!(heading_line.source.is_none());
}

#[test]
fn locating_the_cursor_inside_the_raw_block_measures_the_prefix() {
    let para_start = SRC.find("这是").unwrap();
    let live = layout(SRC, Some(para_start), W, &|_| None);
    let (i0, x0) = live.locate(para_start).unwrap();
    let (i1, x1) = live.locate(para_start + "这是".len()).unwrap();
    assert_eq!(i0, i1);
    assert_eq!(x0, 0.0);
    assert_eq!(x1, text::measure("这是", TextStyle::Body));
    let caret = live.caret(para_start + "这是".len()).unwrap();
    assert_eq!(caret.width(), CARET_WIDTH);
}

#[test]
fn rendered_paragraph_keeps_trailing_spaces_in_the_caret_geometry() {
    let before = layout("文字", Some("文字".len()), W, &|_| None);
    let after = layout("文字 ", Some("文字 ".len()), W, &|_| None);

    // 仍是富文本布局，不因输入空格而切换成源码行；但光标必须立即前移。
    assert!(after.layout.lines[0].source.is_none());
    assert!(after.caret("文字 ".len()).unwrap().left > before.caret("文字".len()).unwrap().left);
}

#[test]
fn clicking_a_rendered_block_maps_visible_characters_back_past_the_markers() {
    // 光标在标题里，段落是渲染态：显示「这是粗体和普通。」
    let live = layout(SRC, Some(2), W, &|_| None);
    let para = live
        .parsed
        .blocks
        .iter()
        .position(|b| matches!(b.block, Block::Paragraph(_)))
        .unwrap();
    let line_i = live
        .layout
        .lines
        .iter()
        .position(|l| l.block == para)
        .unwrap();
    let line = &live.layout.lines[line_i];
    assert!(line.source.is_none());
    let para_start = live.parsed.blocks[para].start;
    // 点在「粗」字前（可见第 2 个字之后）：源码里要越过 `**`
    let x = text::measure("这是", TextStyle::Body) + 1.0;
    let off = live.offset_in_line(SRC, line_i, x);
    assert_eq!(
        &SRC[off..off + "粗体".len()],
        "粗体",
        "落点应在星号之后、粗字之前"
    );
    // 点在行首
    assert_eq!(live.offset_in_line(SRC, line_i, 0.0), para_start);
    // 点在行尾之外：块末
    assert_eq!(
        live.offset_in_line(SRC, line_i, 9999.0),
        live.parsed.blocks[para].end
    );
}

#[test]
fn rendered_cjk_clicks_and_carets_stay_on_character_boundaries() {
    // 回归测试：中文字符的光标位置曾会穿过“也”字。
    // 渲染出的文档必须把可见位置映射回真实的 UTF-8 边界，
    // 后续输入才能插在同一个点上。
    let src = "当然，也可以在下方的设置中调节自定义背景的透明度";
    let live = layout(src, Some(src.len()), W, &|_| None);
    let line = &live.layout.lines[0];
    let before_ye = src.find('也').unwrap();
    let x = text::measure("当然，", line.style) + 0.1;
    let offset = live.offset_in_line(src, 0, x);
    assert_eq!(offset, before_ye);
    assert!(src.is_char_boundary(offset));
    let caret = live.caret(offset).unwrap();
    let expected_x = text::measure("当然，", line.style);
    assert!(
        (caret.left - expected_x).abs() < 0.01,
        "caret must use the boundary before 「也」, not its glyph center"
    );

    let mut buffer = TextBuffer::new(src);
    buffer.set_cursor(offset, false);
    buffer.insert("X");
    assert_eq!(
        buffer.text(),
        "当然，X也可以在下方的设置中调节自定义背景的透明度"
    );
}

#[test]
fn list_items_and_headings_skip_their_prefixes_when_mapped() {
    let live = layout(SRC, Some(SRC.len()), W, &|_| None);
    let item = live
        .parsed
        .blocks
        .iter()
        .position(|b| matches!(b.block, Block::ListItem { .. }))
        .unwrap();
    let rb = &live.parsed.blocks[item];
    let src = &SRC[rb.start..rb.end];
    assert_eq!(src, "- 第一项");
    assert_eq!(visible_to_source(&rb.block, src, 0), 2, "跳过 `- `");
    assert_eq!(visible_to_source(&rb.block, src, 1), 2 + "第".len());
    let h = &live.parsed.blocks[0];
    assert_eq!(
        visible_to_source(&h.block, &SRC[h.start..h.end], 0),
        2,
        "跳过 `# `"
    );
}

#[test]
fn clicking_on_a_formula_lands_before_or_after_it_and_text_after_it_still_maps() {
    let src = "前 $x^2$ 后文";
    let block = Block::Paragraph(src.to_owned());
    // 可见文本「前 x² 后文」：序号 0 前，1 空格，2 x，3 ²，4 空格，5 后，6 文
    assert_eq!(
        visible_to_source(&block, src, 2),
        "前 ".len(),
        "点在公式开头：落在 `$` 前"
    );
    assert_eq!(
        visible_to_source(&block, src, 3),
        "前 $x^2$".len(),
        "点在公式中间：落到公式之后"
    );
    assert_eq!(
        visible_to_source(&block, src, 5),
        "前 $x^2$ ".len(),
        "公式后面的字照常对齐"
    );
    assert_eq!(visible_to_source(&block, src, 7), src.len());
}

#[test]
fn formula_hit_testing_uses_native_box_width_and_preserves_following_chinese_offsets() {
    let src = r"前 $\frac{a+b}{c+d}$ 后文";
    let live = layout(src, None, 600.0, &|_| None);
    let line = &live.layout.lines[0];
    let prefix = text::measure("前 ", line.style);
    let formula = line
        .runs
        .iter()
        .find(|r| r.emphasis == text::Emphasis::Math)
        .unwrap();
    let width = text::run_width(formula, line.style);
    let y = line.y + line.height / 2.0;
    assert_eq!(live.hit(src, prefix + width * 0.2, y), Some("前 ".len()));
    assert_eq!(
        live.hit(src, prefix + width * 0.8, y),
        Some(src.rfind('$').unwrap() + 1)
    );
    assert_eq!(
        live.hit(
            src,
            prefix + width + text::measure(" ", line.style) + 1.0,
            y
        ),
        Some(src.find('后').unwrap())
    );
}

#[test]
fn wrapped_formula_does_not_shift_source_offsets_when_separator_spaces_are_removed() {
    let src = r"prefix $\frac{a+b+c}{d+e+f}$ 中文结尾";
    let width = crate::ui::math_layout::size(
        r"\frac{a+b+c}{d+e+f}",
        TextStyle::Document.font_size() * text::MATH_SCALE,
    )
    .unwrap()
    .0 + 1.0;
    let live = layout(src, None, width, &|_| None);
    let line = live
        .layout
        .lines
        .iter()
        .find(|l| l.runs.iter().any(|r| r.text.starts_with('中')))
        .unwrap();
    assert_eq!(
        live.hit(src, line.x + 0.1, line.y + line.height / 2.0),
        Some(src.find('中').unwrap())
    );
}

#[test]
fn vertical_movement_crosses_block_boundaries() {
    let para_start = SRC.find("这是").unwrap();
    let live = layout(SRC, Some(para_start), W, &|_| None);
    let up = live.move_vertical(SRC, para_start, -1, 0.0);
    assert!(up < para_start, "向上应进入前一个块（空行或标题）");
    let down = live.move_vertical(SRC, para_start, 1, 0.0);
    assert!(down > para_start);
    // 顶部再向上：不动
    let live0 = layout(SRC, Some(0), W, &|_| None);
    assert_eq!(live0.move_vertical(SRC, 0, -1, 0.0), 0);
}

#[test]
fn code_block_lines_have_exact_ranges_even_when_not_active() {
    let live = layout(SRC, Some(0), W, &|_| None);
    let code_line = live
        .layout
        .lines
        .iter()
        .find(|l| {
            l.runs
                .first()
                .map(|r| r.text == "let a = 1;")
                .unwrap_or(false)
        })
        .unwrap();
    let (s, e) = code_line.source.unwrap();
    assert_eq!(&SRC[s..e], "let a = 1;");
}

#[test]
fn home_and_end_use_the_raw_line_bounds() {
    let para_start = SRC.find("这是").unwrap();
    let live = layout(SRC, Some(para_start + 3), W, &|_| None);
    let (s, e) = live.line_bounds(para_start + 3);
    assert_eq!(s, para_start);
    assert_eq!(e, para_start + "这是**粗体**和普通。".len());
}

#[test]
fn the_overlay_paints_a_caret_only_when_focused() {
    let para_start = SRC.find("这是").unwrap();
    let live = layout(SRC, Some(para_start), W, &|_| None);
    let mut buffer = TextBuffer::new(SRC);
    buffer.set_cursor(para_start, false);
    let area = Rect::new(0.0, 0.0, 700.0, 500.0);
    // 只数真正画出来的矩形；裁剪的 push/pop 不算
    let count = |active: bool, caret: bool| {
        let mut list = DrawList::new();
        paint_overlay(
            &mut list,
            area,
            &live,
            &buffer,
            0.0,
            active,
            caret,
            theme::tokens().palette(false),
        );
        list.cmds()
            .iter()
            .filter(|c| matches!(c, crate::ui::draw::DrawCmd::Caret { .. }))
            .count()
    };
    assert!(count(true, true) > 0);
    assert_eq!(count(false, true), 0);
    // 只显示选区不画光标（查找条聚焦时）：没有选区就没东西画
    assert_eq!(count(true, false), 0);
}

#[test]
fn an_empty_document_still_has_somewhere_to_put_the_caret() {
    let live = layout("", Some(0), W, &|_| None);
    assert_eq!(live.parsed.blocks.len(), 1);
    assert!(live.caret(0).is_some());
    assert_eq!(live.hit("", 10.0, 10.0), Some(0));
}

#[test]
fn consecutive_enters_keep_every_blank_line_editable() {
    for source in [
        "",
        "正文",
        "**正文**",
        "# 标题",
        "前文\r\n正文",
        "---\ntitle: 保留\n---\n",
    ] {
        for shift in [false, true] {
            let mut buffer = TextBuffer::new(source);
            buffer.set_cursor(source.len(), false);
            let mut before = layout(buffer.text(), Some(buffer.cursor()), W, &|_| None);
            for count in 1..=4 {
                super::super::rich::enter(&mut buffer, shift);
                let after = layout(buffer.text(), Some(buffer.cursor()), W, &|_| None);
                assert_eq!(
                    after.layout.lines.len(),
                    before.layout.lines.len() + 1,
                    "{source:?}, Enter {count}"
                );
                let caret = after.caret(buffer.cursor()).unwrap();
                let previous = before.layout.lines.last().unwrap();
                assert!(
                    caret.top >= previous.y + previous.height - 0.01,
                    "Enter {count} did not advance a full line in {source:?}"
                );
                if count > 1 {
                    assert!(
                        (after.layout.height
                            - before.layout.height
                            - TextStyle::Document.line_height())
                        .abs()
                            < 0.01
                    );
                }
                before = after;
            }
            super::super::rich::insert(&mut buffer, "后文");
            let typed = layout(buffer.text(), Some(buffer.cursor()), W, &|_| None);
            assert_eq!(
                typed.layout.lines.len(),
                before.layout.lines.len(),
                "typing must not collapse the preceding blank lines"
            );
        }
    }
}

#[test]
fn blank_line_geometry_and_navigation_do_not_depend_on_focus() {
    for source in ["前\n\n\n后\n", "前\r\n\r\n\r\n后\r\n", "\n\n\n"] {
        let baseline = layout(source, None, W, &|_| None);
        let offsets = baseline
            .parsed
            .blocks
            .iter()
            .map(|b| b.start)
            .collect::<Vec<_>>();
        assert_eq!(baseline.layout.lines.len(), offsets.len());
        for &cursor in &offsets {
            let live = layout(source, Some(cursor), W, &|_| None);
            assert_eq!(live.layout.height, baseline.layout.height);
            for (i, &offset) in offsets.iter().enumerate() {
                let caret = live.caret(offset).expect("every blank line needs a caret");
                assert_eq!(caret, baseline.caret(offset).unwrap());
                assert_eq!(
                    live.hit(source, 0.0, caret.top + caret.height() / 2.0),
                    Some(offset)
                );
                if i > 0 {
                    assert_eq!(live.move_vertical(source, offset, -1, 0.0), offsets[i - 1]);
                }
                if i + 1 < offsets.len() {
                    assert_eq!(live.move_vertical(source, offset, 1, 0.0), offsets[i + 1]);
                }
            }
        }
    }
}

#[test]
fn rich_copy_preserves_selected_blank_lines_and_line_endings() {
    for newline in ["\n", "\r\n"] {
        let source = format!(
            "{newline}**前文**{}{tail}{newline}",
            newline.repeat(3),
            tail = "后文"
        );
        let live = layout(&source, None, W, &|_| None);
        let mut buffer = TextBuffer::new(&source);
        buffer.select_all();
        assert_eq!(live.selected_text(&buffer), source.replace("**", ""));
        let start = source.find("**前文**").unwrap() + "**前文**".len();
        let end = source.find("后文").unwrap();
        buffer.set_cursor(start, false);
        buffer.set_cursor(end, true);
        assert_eq!(live.selected_text(&buffer), newline.repeat(3));
    }
}

#[test]
fn arrows_skip_hidden_syntax_and_selection_overlay_is_translucent() {
    struct Restore(crate::ui::editor_preferences::Preferences);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::ui::editor_preferences::set(self.0.clone());
        }
    }
    let old = crate::ui::editor_preferences::current();
    let _restore = Restore(old.clone());
    let mut prefs = old;
    prefs.live_line_source = false;
    crate::ui::editor_preferences::set(prefs);
    let source = "**中😀**尾";
    let live = layout(source, Some(2), W, &|_| None);
    let mut b = TextBuffer::new(source);
    b.set_cursor(2, false);
    live.move_horizontal(&mut b, true, true);
    assert_eq!(b.cursor(), 5);
    live.move_horizontal(&mut b, true, true);
    assert_eq!(b.cursor(), 9);
    let mut list = DrawList::new();
    paint_overlay(
        &mut list,
        Rect::new(0.0, 0.0, 700.0, 500.0),
        &live,
        &b,
        0.0,
        true,
        false,
        theme::tokens().palette(false),
    );
    assert!(list.cmds().iter().any(
        |c| matches!(c,crate::ui::draw::DrawCmd::RectAlpha{alpha,..} if *alpha>0.0&&*alpha<0.5)
    ));
    assert!(!list
        .cmds()
        .iter()
        .any(|c| matches!(c, crate::ui::draw::DrawCmd::Rect { .. })));
    live.move_horizontal(&mut b, true, true);
    assert_eq!(b.cursor(), source.len());
}

#[test]
fn closed_code_fences_have_exact_editable_body_ranges() {
    for source in [
        "```rust\r\nlet a = 1;\r\nlet b = 2;\r\n```",
        "```rust\nlet a = 1;\n```",
    ] {
        let live = layout(source, Some(source.find("let").unwrap()), W, &|_| None);
        let lines = live
            .layout
            .lines
            .iter()
            .filter(|l| l.source.is_some())
            .collect::<Vec<_>>();
        assert!(!lines.is_empty());
        for line in lines {
            let (a, b) = line.source.unwrap();
            assert_eq!(line.runs[0].text, &source[a..b]);
            assert!(live.caret(a).is_some());
        }
        let body = crate::ui::rich::code_body(&live.parsed.blocks[0], source);
        assert!(source[body].ends_with(';'));
    }
}

#[test]
fn unclosed_fences_keep_the_following_paragraph_visible_and_editable() {
    // 解析器不会将后续笔记吞入未闭合的代码块，后续段落继续使用富文本映射（无精确 `line.source`）。
    let source = "```rust\nlet a = 1;\n\n末尾中文🙂";
    let live = layout(source, Some(8), W, &|_| None);
    assert!(live
        .parsed
        .blocks
        .iter()
        .all(|rb| !matches!(rb.block, Block::Code { .. })));
    for offset in [
        source.find("let").unwrap(),
        source.find("末尾").unwrap(),
        source.len(),
    ] {
        assert!(live.caret(offset).is_some());
    }
    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(source.len(), false);
    super::super::rich::insert_parsed(&mut buffer, "追加", &live.parsed);
    assert_eq!(buffer.text(), format!("{source}追加"));
    buffer.undo();
    assert_eq!(buffer.text(), source);
}

#[test]
fn current_block_source_is_an_opt_in_preference() {
    struct Restore(crate::ui::editor_preferences::Preferences);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::ui::editor_preferences::set(self.0.clone());
        }
    }
    let old = crate::ui::editor_preferences::current();
    let _restore = Restore(old.clone());
    let mut prefs = old;
    prefs.live_line_source = true;
    crate::ui::editor_preferences::set(prefs);
    let live = layout("**text**", Some(2), W, &|_| None);
    assert_eq!(live.layout.lines[0].runs[0].text, "**text**");
    assert_eq!(live.layout.lines[0].source, Some((0, 8)));
}

#[test]
fn mapping_cache_rebases_unchanged_inline_blocks_after_prefix_insertion() {
    let source = "前文\n\n**稳定** 与 `代码`\n\n后文";
    let parsed = document::parse_ranged(source);
    let cache = MappingCache::default();
    let stable = parsed
        .blocks
        .iter()
        .find(|block| matches!(&block.block, Block::Paragraph(text) if text.contains("稳定")))
        .unwrap();
    let before = cache.get(stable, source);
    let before_start = stable.start;

    let edited = format!("新增内容\n{source}");
    let next = document::parse_ranged(&edited);
    let stable_next = next
        .blocks
        .iter()
        .find(|block| matches!(&block.block, Block::Paragraph(text) if text.contains("稳定")))
        .unwrap();
    let after = cache.get(stable_next, &edited);
    assert_eq!(cache.stats().1, 1, "相同块源码应命中映射缓存");
    let delta = stable_next.start - before_start;
    assert_eq!(after.start, before.start + delta);
    assert_eq!(after.end, before.end + delta);
    assert_eq!(
        after
            .units
            .iter()
            .map(|unit| unit.text.as_str())
            .collect::<String>(),
        before
            .units
            .iter()
            .map(|unit| unit.text.as_str())
            .collect::<String>()
    );
    for (old, rebased) in before.units.iter().zip(after.units.iter()) {
        assert_eq!(rebased.source.start, old.source.start + delta);
        assert_eq!(rebased.source.end, old.source.end + delta);
    }
}

#[test]
fn source_mappings_are_lazy_and_still_cover_the_last_block() {
    let source = "**中文🙂** and `code`\n\n".repeat(2_000);
    let live = layout(&source, None, W, &|_| None);
    assert!(live.maps.iter().all(|mapping| mapping.get().is_none()));
    let offset = source.rfind("中文").unwrap();
    let block = live.parsed.block_at(offset).unwrap();
    assert!(live.caret(offset).is_some());
    assert_eq!(
        live.maps
            .iter()
            .filter(|mapping| mapping.get().is_some())
            .count(),
        1
    );
    assert_eq!(live.mapping(block).source_at(0), offset);
    // 新布局持有自己的快照，旧布局仍可用，缓存的映射随之
    // 平移到新的源码位置。
    let edited = format!("prefix\n{source}");
    let next = layout(&edited, None, W, &|_| None);
    assert!(next.caret(offset + 7).is_some());
    assert_eq!(live.mapping(block).source_at(0), offset);
}

#[test]
fn local_inline_reflow_matches_full_layout_and_rebases_later_source_ranges() {
    for width in [160.0, 600.0] {
        let mut source = "# Heading\n\n中文 **stable** and `code` words words words words\n\n## Later\n\n```rust\nlet a = 1;\n```\n\ntail 🙂".to_owned();
        let mut live = layout(&source, None, width, &|_| None);
        assert!(live.caret(source.rfind("tail").unwrap()).is_some());
        for (from, to) in [
            ("stable", "changed text 中文🙂"),
            ("changed text 中文🙂", "x"),
            ("Heading", "Heading updated"),
            ("tail 🙂", "tail **完整**🙂"),
        ] {
            let at = source.find(from).unwrap();
            source.replace_range(at..at + from.len(), to);
            assert!(live.update_inline(&source, width));
            let full = layout(&source, None, width, &|_| None);
            assert_eq!(live.parsed, full.parsed);
            assert_eq!(live.layout.lines.len(), full.layout.lines.len());
            for (actual, expected) in live.layout.lines.iter().zip(&full.layout.lines) {
                assert!((actual.y - expected.y).abs() < 0.001);
                let mut actual = actual.clone();
                actual.y = expected.y;
                assert_eq!(&actual, expected);
            }
            for (actual, expected) in live.layout.headings.iter().zip(&full.layout.headings) {
                assert!((actual.y - expected.y).abs() < 0.001);
                assert_eq!(
                    (&actual.text, actual.level),
                    (&expected.text, expected.level)
                );
            }
            assert!((live.layout.height - full.layout.height).abs() < 0.01);
            for rb in &full.parsed.blocks {
                assert_eq!(live.locate(rb.start), full.locate(rb.start));
            }
        }
    }
}

#[test]
fn local_reflow_rejects_edits_that_can_change_neighbouring_markdown_blocks() {
    for (source, replacement) in [
        ("text\n\nnext", "text\nnew\n\nnext"),
        ("text\n\nnext", "```rust\n\nnext"),
        ("| a |\ntext", "| a |\n| - |"),
        ("$$\ntext\nclose", "$$\ntext\n$$"),
        (
            ":::mochi-highlight\ntext\nclose",
            ":::mochi-highlight\ntext\n:::",
        ),
    ] {
        let mut live = layout(source, None, W, &|_| None);
        assert!(!live.update_inline(replacement, W), "{replacement}");
        assert_eq!(live.source.as_ref(), source);
    }
}

#[test]
fn inline_reflow_rejects_edits_that_create_or_remove_setext_boundaries() {
    for (before, after) in [
        ("Title\n==x", "Title\n==="),
        ("    Title\n===", "   Title\n==="),
        ("Title\n===", "Title\n==x"),
    ] {
        let mut live = layout(before, None, W, &|_| None);
        assert!(!live.update_inline(after, W), "{before:?} → {after:?}");
        assert_eq!(live.source(), before);

        let full = layout(after, None, W, &|_| None);
        assert_eq!(live.parsed, document::parse_ranged(before));
        assert_eq!(full.parsed, document::parse_ranged(after));
        if after.ends_with("===") {
            assert_eq!(full.layout.headings.len(), 1);
            assert_eq!(full.layout.headings[0].text, "Title");
        } else {
            assert!(full.layout.headings.is_empty());
        }
    }

    let mut live = layout("Title\n===\nparagraph", None, W, &|_| None);
    assert!(live.update_inline("Title\n===\nparagraph longer", W));
    assert_eq!(
        live.parsed,
        document::parse_ranged("Title\n===\nparagraph longer")
    );
}

#[test]
fn multiline_math_and_comment_boundaries_fall_back_to_full_relayout() {
    for (before, after) in [
        ("\\[\nx\n\\", "\\[\nx\n\\]"),
        ("\\[\nx\n\\]", "\\[\nx\n\\"),
        ("<!--\n上行\n备注 --", "<!--\n上行\n备注 -->"),
        ("<!--\n上行\n备注 -->", "<!--\n上行\n备注 --"),
    ] {
        let mut live = layout(before, None, W, &|_| None);
        let used_inline = live.update_inline(after, W);
        assert!(!used_inline, "{before:?} → {after:?}");
        assert_eq!(live.source(), before);
        let full = layout(after, None, W, &|_| None);

        if after.starts_with("\\[") && after.ends_with("\\]") {
            assert!(matches!(
                full.parsed.blocks.first().map(|block| &block.block),
                Some(Block::Math(body)) if body == "x"
            ));
        } else if after.starts_with("\\[") {
            assert!(full
                .parsed
                .blocks
                .iter()
                .all(|block| matches!(block.block, Block::Paragraph(_))));
        } else if after.contains("-->") {
            let visible = full
                .layout
                .lines
                .iter()
                .flat_map(|line| &line.runs)
                .map(|run| run.text.as_str())
                .collect::<String>();
            assert!(!visible.contains("上行"));
            assert!(!visible.contains("备注"));
        } else {
            let visible = full
                .layout
                .lines
                .iter()
                .flat_map(|line| &line.runs)
                .map(|run| run.text.as_str())
                .collect::<String>();
            assert!(visible.contains("上行"));
            assert!(visible.contains("备注 --"));
        }
    }
}

#[test]
fn ordinary_paragraph_edits_still_use_the_inline_fast_path() {
    let before = "first paragraph\n\nsecond paragraph";
    let after = "first paragraph updated\n\nsecond paragraph";
    let mut live = layout(before, None, W, &|_| None);
    document::reset_parse_count();

    assert!(live.update_inline(after, W));
    assert_eq!(document::parse_count(), 1);

    let full = layout(after, None, W, &|_| None);
    assert_eq!(live.parsed, full.parsed);
    assert_eq!(live.layout.lines, full.layout.lines);
    assert_eq!(live.layout.height, full.layout.height);
}

#[test]
fn mapping_cache_admission_keeps_existing_entries_when_the_byte_limit_is_reached() {
    // 放进第一个条目后，模拟整个字节预算的分配。这样可以在与映射
    // 压缩无关的情况下测试准入策略（纯文本现在用区间表示，
    // 不再每字符一次大分配）。
    let first_source = "稳定 **中文🙂**".to_owned();
    let second_source = "另一个 `block`".to_owned();
    let first = document::RangedBlock {
        block: Block::Paragraph(first_source.clone()),
        start: 0,
        end: first_source.len(),
    };
    let second = document::RangedBlock {
        block: Block::Paragraph(second_source.clone()),
        start: 0,
        end: second_source.len(),
    };
    let cache = MappingCache::default();
    cache.get(&first, &first_source);
    cache.0.borrow_mut().bytes = MAX_MAPPING_BYTES;
    cache.get(&second, &second_source);
    let before = cache.stats();
    cache.get(&first, &first_source);
    let after = cache.stats();
    assert_eq!(
        before.0, 1,
        "the second block should be rejected once the byte budget is full"
    );
    assert_eq!(
        after.1,
        before.1 + 1,
        "an admitted entry must remain reusable after a rejected miss"
    );
}

#[test]
fn vertical_navigation_skips_bullets_and_code_headers() {
    let source = "- first\n- second\n\n```rust\ncode\n```";
    let live = layout(source, Some(2), W, &|_| None);
    let second = source.find("second").unwrap();
    let code = source.find("code").unwrap();
    assert_eq!(live.move_vertical(source, second, -1, 22.0), 2);
    assert_eq!(live.move_vertical(source, 2, 1, 22.0), second);
    let blank = source.find("\n\n").unwrap() + 1;
    assert_eq!(live.move_vertical(source, second, 1, 0.0), blank);
    assert_eq!(live.move_vertical(source, blank, 1, 0.0), code);
}

#[test]
fn copy_omits_container_delimiters_and_code_metadata() {
    let source = ":::mochi-highlight title=\"Tips\"\n**正文**\n:::\n\n<!-- mochi-code-block title=\"Demo\" collapsed=\"false\" -->\n```rs\ncode\n```";
    let live = layout(source, None, W, &|_| None);
    let mut buffer = TextBuffer::new(source);
    buffer.select_all();
    let copied = live.selected_text(&buffer);
    assert!(copied.contains("Tips\n正文"), "{copied}");
    assert!(copied.contains("code"));
    for syntax in [":::", "<!--", "mochi-code-block", "```", "**"] {
        assert!(!copied.contains(syntax), "{copied}");
    }
}

#[test]
fn ime_underline_follows_every_wrapped_line() {
    let mut b = TextBuffer::new("**前后**");
    b.set_cursor(5, false);
    b.set_composition("中文中文中文中文", 24);
    let shown = b.display_text().0;
    let live = layout(&shown, Some(b.display_cursor()), 65.0, &|_| None);
    let mut list = DrawList::new();
    paint_overlay(
        &mut list,
        Rect::new(0.0, 0.0, 200.0, 600.0),
        &live,
        &b,
        0.0,
        true,
        false,
        theme::tokens().palette(false),
    );
    assert!(
        list.cmds()
            .iter()
            .filter(|c| matches!(c, crate::ui::draw::DrawCmd::RectAlpha { .. }))
            .count()
            > 1
    );
    assert_eq!(b.text(), "**前后**");
}

#[test]
fn object_reference_card_selection_paints_uniform_full_card_without_split_seam() {
    let source = "前文\n\n[KMP算法](inkcove://open?path=%E7%AE%97%E6%B3%95%2FKMP.md)\n\n后文\n";
    let area = Rect::from_size(0.0, 0.0, 720.0, 600.0);
    let live = layout(source, None, document::content_width(area), &|_| None);
    let card_block = live
        .parsed
        .blocks
        .iter()
        .find(|b| matches!(b.block, Block::ObjectReference(_)))
        .expect("object reference block missing");
    let mut list = DrawList::new();
    paint_selection(
        &mut list,
        area,
        &live,
        card_block.start..card_block.end,
        0.0,
        theme::tokens().palette(false),
    );
    assert!(
        !list
            .cmds()
            .iter()
            .any(|c| matches!(c, crate::ui::draw::DrawCmd::RectAlpha { .. })),
        "卡片选中不应绘制局部平直 RectAlpha 分块接缝"
    );
    let borders: Vec<Rect> = list
        .cmds()
        .iter()
        .filter_map(|c| match c {
            crate::ui::draw::DrawCmd::RoundedBorder { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(borders.len(), 1);
    assert_eq!(borders[0].width(), document::content_width(area));
}

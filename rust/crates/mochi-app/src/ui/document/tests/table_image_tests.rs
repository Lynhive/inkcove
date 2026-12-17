use super::*;

#[test]
fn a_table_lays_out_one_row_per_line_with_the_css_geometry() {
    let lay = layout(&parse("| 名 | 值 |\n| --- | --- |\n| a | 1 |"), 700.0);
    let rows: Vec<&LaidOutLine> = lay
        .lines
        .iter()
        .filter(|l| matches!(l.decoration, Decoration::TableRow { .. }))
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].decoration,
        Decoration::TableRow {
            cols: 2,
            header: true,
            first_row: true,
            last_row: false,
            borders: mochi_core::table_style::TableBorders::all(),
        }
    );
    assert_eq!(
        rows[1].decoration,
        Decoration::TableRow {
            cols: 2,
            header: false,
            first_row: false,
            last_row: true,
            borders: mochi_core::table_style::TableBorders::all(),
        }
    );
    assert_eq!(rows[0].height, TABLE_ROW_HEIGHT);
    assert_eq!(rows[1].y - rows[0].y, TABLE_ROW_HEIGHT);
    assert_eq!(
        rows[0].y,
        padding_top() + TABLE_MARGIN,
        "表格上方 20px 外边距"
    );
    assert_eq!(table_column_width(2, 700.0), 350.0, "两列均分填满");
    assert_eq!(table_column_width(8, 700.0), 160.0, "列太多时不低于 160");
    let mut list = DrawList::new();
    paint(&mut list, AREA, &lay, 0.0, theme::tokens().palette(false));
    let t = texts(&list);
    assert!(t.contains(&"名".to_owned()) && t.contains(&"1".to_owned()));
    assert!(list.finish().is_ok());
}

#[test]
fn table_wrapping_grows_rows_and_paints_all_content_inside_each_column() {
    let long = "甲乙丙丁戊己庚辛壬癸。".repeat(6);
    let source = format!("| A | B |\n| --- | --- |\n| {long} | short |\n| tail | end |");
    let prefs = crate::ui::editor_preferences::current();
    let area = Rect::from_size(
        0.0,
        0.0,
        320.0 + prefs.padding_left + prefs.padding_right,
        1000.0,
    );
    let lay = layout(&parse(&source), content_width(area));
    let rows = lay
        .lines
        .iter()
        .filter(|line| matches!(line.decoration, Decoration::TableRow { .. }))
        .collect::<Vec<_>>();
    assert_eq!(
        rows.len(),
        3,
        "one layout line must still represent one source row"
    );
    assert!(rows[1].height > rows[0].height);
    assert!(rows[1].table_cells[0].lines.len() > 1);
    for pair in rows.windows(2) {
        assert_eq!(pair[1].y, pair[0].y + pair[0].height);
    }
    for row in &rows {
        for cell in &row.table_cells {
            let text_width = cell.width - (prefs.table_padding + 4.0) * 2.0;
            let content_height = cell.lines.iter().map(|line| line.height).sum::<f32>();
            assert!(content_height + prefs.table_padding * 2.0 + prefs.table_border <= row.height);
            assert!(
                cell.lines.iter().all(|line| {
                    text::measure_runs(&line.runs, TextStyle::Table) <= text_width + 0.01
                }),
                "punctuation must not hang outside the cell's text clip"
            );
        }
    }
    let mut list = DrawList::new();
    paint(&mut list, area, &lay, 0.0, theme::tokens().palette(false));
    let painted = list
        .cmds()
        .iter()
        .filter_map(|command| {
            if let crate::ui::draw::DrawCmd::Text {
                text,
                style: TextStyle::Table,
                ..
            } = command
            {
                Some(text.as_str())
            } else {
                None
            }
        })
        .collect::<String>();
    assert_eq!(painted, format!("AB{long}shorttailend"));
    assert!(list.finish().is_ok());
}

#[test]
fn table_wrapping_keeps_inline_styles_and_breaks_long_identifiers() {
    let source = "| heading |\n| --- |\n| **加粗文字跨越多行显示** `abcdefghijklmnopqrstuvwxyz0123456789` [链接文字跨越多行显示](https://example.com) |";
    let lay = layout(&parse(source), 160.0);
    let rows = lay
        .lines
        .iter()
        .filter(|line| matches!(line.decoration, Decoration::TableRow { .. }))
        .collect::<Vec<_>>();
    let cell = &rows[1].table_cells[0];
    assert!(cell.lines.len() > 3);
    let runs = cell
        .lines
        .iter()
        .flat_map(|line| line.runs.iter())
        .collect::<Vec<_>>();
    assert!(runs.iter().any(|run| run.emphasis == Emphasis::Bold));
    assert!(runs.iter().any(|run| run.emphasis == Emphasis::Code));
    assert!(runs.iter().any(|run| run.emphasis == Emphasis::Link));
    let actual = runs
        .iter()
        .flat_map(|run| run.text.chars())
        .filter(|c| !c.is_whitespace())
        .collect::<String>();
    let expected = text::parse_inline(&rows[1].runs[0].text)
        .iter()
        .flat_map(|run| run.text.chars())
        .filter(|c| !c.is_whitespace())
        .collect::<String>();
    assert_eq!(
        actual, expected,
        "wrapping must keep every visible character"
    );
    assert!(rows[0].table_cells[0]
        .lines
        .iter()
        .flat_map(|line| &line.runs)
        .all(|run| run.emphasis == Emphasis::Bold));
}

#[test]
fn table_column_reflow_updates_headings_height_and_is_reversible() {
    let close = |actual: f32, expected: f32| {
        assert!(
            (actual - expected).abs() < 0.001,
            "expected {expected}, got {actual}"
        );
    };
    let long = "甲乙丙丁戊己庚辛壬癸".repeat(4);
    let source =
        format!("# before\n\n| A | B |\n| --- | --- |\n| {long} | short |\n\n# after\n\ntail");
    let parsed = parse_ranged(&source);
    let table = parsed
        .blocks
        .iter()
        .position(|block| matches!(block.block, Block::Table { .. }))
        .unwrap();
    let original = layout_live(&parsed.blocks, &source, None, 420.0, &|_| None);
    let mut changed = original.clone();
    changed.table_widths.insert(table, vec![72.0, 348.0]);
    changed.reflow_tables(420.0);
    let delta = changed.height - original.height;
    assert!(delta > 0.0);
    assert_eq!(changed.headings[0].y, original.headings[0].y);
    close(changed.headings[1].y, original.headings[1].y + delta);
    close(
        changed.lines.last().unwrap().y,
        original.lines.last().unwrap().y + delta,
    );
    let once = changed.clone();
    changed.reflow_tables(420.0);
    assert_eq!(
        changed.lines, once.lines,
        "reflow at unchanged widths must not keep adding height"
    );
    assert_eq!(changed.height, once.height);
    changed.table_widths.remove(&table);
    changed.reflow_tables(420.0);
    // 加减行高会有亚像素舍入；文本、样式和单元格换行结果仍须完全恢复。
    assert_eq!(changed.lines.len(), original.lines.len());
    for (mut restored, expected) in changed.lines.iter().cloned().zip(&original.lines) {
        close(restored.y, expected.y);
        restored.y = expected.y;
        assert_eq!(&restored, expected);
    }
    assert_eq!(changed.headings.len(), original.headings.len());
    for (mut restored, expected) in changed.headings.iter().cloned().zip(&original.headings) {
        close(restored.y, expected.y);
        restored.y = expected.y;
        assert_eq!(&restored, expected);
    }
    close(changed.height, original.height);
}

#[test]
fn task_markers_paint_as_boxes_not_glyphs_and_table_cells_honour_inline_markup() {
    let lay = layout(
        &parse("- [ ] 待办\n- [x] 完成\n\n| h |\n| - |\n| **粗** |"),
        700.0,
    );
    let mut list = DrawList::new();
    paint(&mut list, AREA, &lay, 0.0, theme::tokens().palette(false));
    let t = texts(&list);
    assert!(
        !t.iter().any(|s| s == "☐" || s == "☑"),
        "勾选框不该当文字画：{t:?}"
    );
    assert!(t.contains(&"待办".to_owned()));
    assert_eq!(
        list.cmds()
            .iter()
            .filter(|c| matches!(c, DrawCmd::Icon { .. }))
            .count(),
        1,
        "只有已完成的那个画勾"
    );
    assert!(
        t.contains(&"粗".to_owned()) && !t.iter().any(|s| s.contains("**")),
        "单元格里的星号要被吃掉：{t:?}"
    );
    assert!(list.finish().is_ok());
}

#[test]
fn standalone_images_become_image_blocks_sized_from_the_probe() {
    let b = parse("![示意图](./a.png \"标题\")\n文字 ![行内](x.png) 后面");
    assert_eq!(
        b[0],
        Block::Image {
            alt: "示意图".into(),
            src: "./a.png".into(),
            width: None
        }
    );
    assert!(
        matches!(b[1], Block::Paragraph(_)),
        "行内图片不独占一行，仍是段落"
    );
    let ranged = parse_ranged("![a](pic.png)");
    let sized = layout_live(&ranged.blocks, "![a](pic.png)", None, 600.0, &|src| {
        (src == "pic.png").then_some((1200, 300))
    });
    let img = sized
        .lines
        .iter()
        .find(|l| l.decoration == Decoration::Image)
        .unwrap();
    assert_eq!(img.height, 150.0, "1200 宽缩到 600，高按比例 300 → 150");
    assert_eq!(
        img.runs[2].text, "600",
        "绘制/命中宽度应与缩放后的实际宽度一致"
    );
    let natural = layout_live(&ranged.blocks, "![a](pic.png)", None, 600.0, &|src| {
        (src == "pic.png").then_some((200, 100))
    });
    let natural_img = natural
        .lines
        .iter()
        .find(|l| l.decoration == Decoration::Image)
        .unwrap();
    assert_eq!(natural_img.runs[2].text, "200", "小图不应被拉到整行宽度");
    assert_eq!(natural_img.height, 100.0);
    let unknown = layout_live(&ranged.blocks, "![a](pic.png)", None, 600.0, &|_| None);
    assert_eq!(
        unknown
            .lines
            .iter()
            .find(|l| l.decoration == Decoration::Image)
            .unwrap()
            .height,
        IMAGE_PLACEHOLDER_HEIGHT
    );
    // 相对路径按文档目录解析，URL 原样
    let image_base = std::path::Path::new("ws").join("笔记");
    assert_eq!(
        std::path::Path::new(&resolve_image_src("./a%20b.png", Some(&image_base))),
        image_base.join("a b.png")
    );
    assert_eq!(
        resolve_image_src("https://x/y.png", Some(std::path::Path::new(r"D:\ws"))),
        "https://x/y.png"
    );
}

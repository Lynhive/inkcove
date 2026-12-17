use super::*;

#[test]
fn indexed_block_and_line_ranges_match_linear_lookup() {
    for source in [
        ":::mochi-highlight\n<details open>\n<summary>x</summary>\ninner\n</details>\ntail\n:::",
        ":::mochi-highlight\n:::\n\n<details>\n<summary>empty</summary>\n</details>",
        "---\ntitle: doc\n---\n# 中文🙂\r\n\r\n```rs\r\nlet a=1;\r\n```\r\n\r\n- item\n- next",
        "<!-- mochi-code-block title=\"test\" -->\n```rs\ncode\n```\n\n| a | b |\n| - | - |\n| x | y |\n",
    ] {
        let parsed = parse_ranged(source);
        assert!(parsed.blocks.windows(2).all(|pair| pair[0].end <= pair[1].end));
        for offset in 0..=source.len() {
            let expected = parsed.blocks.iter().position(|b| b.start <= offset && offset <= b.end)
                .or_else(|| parsed.blocks.iter().rposition(|b| matches!(&b.block, Block::Container(p) if p.header.start <= offset && offset <= p.footer.end)));
            assert_eq!(parsed.block_at(offset), expected, "{source:?} at {offset}");
        }
        let layout = layout_editor(&parsed.blocks, source, None, 300.0, &|_| None);
        for block in 0..=parsed.blocks.len() {
            let expected = layout.lines.iter().filter(|line| line.block == block).cloned().collect::<Vec<_>>();
            assert_eq!(layout.lines_for_block(block), expected);
        }
    }
}

#[test]
fn display_math_fences_preserve_exact_source_and_leave_unclosed_text_alone() {
    let source = "前文\r\n$$\r\n\\alpha + x^2\r\n$$\r\n后文";
    let parsed = parse_ranged(source);
    let rb = &parsed.blocks[1];
    assert!(matches!(&rb.block,Block::Math(t) if t=="\\alpha + x^2"));
    assert_eq!(&source[rb.start..rb.end], "$$\r\n\\alpha + x^2\r\n$$");
    assert!(matches!(&parse("\\[x^2\\]")[0],Block::Math(t) if t=="x^2"));
    assert!(matches!(&parse("$$x^2$$")[0],Block::Math(t) if t=="x^2"));
    assert!(matches!(&parse("$$\n未闭合\n后文")[0], Block::Paragraph(_)));
    assert!(matches!(&parse("```\n$$x$$\n```")[0], Block::Code { .. }));
}

#[test]
fn display_math_matches_electron_inline_node_alignment_and_preserves_source() {
    let source = "$$\n\\alpha + x^2\n$$";
    let parsed = parse_ranged(source);
    let lay = layout_live(&parsed.blocks, source, None, 600.0, &|_| None);
    assert_eq!(lay.lines[0].x, 0.0);
    assert_eq!(lay.lines[0].decoration, Decoration::Math);
    assert_eq!(lay.lines[0].runs[0].text, "\\alpha + x^2");
    let raw = layout_live(&parsed.blocks, source, Some(0), 600.0, &|_| None);
    for line in raw.lines {
        let (start, end) = line.source.unwrap();
        assert_eq!(
            line.runs
                .iter()
                .map(|r| r.text.as_str())
                .collect::<String>(),
            &source[start..end]
        );
    }
}

#[test]
fn rendered_markdown_separators_collapse_without_losing_active_blank_source() {
    let source = "# Title\n\nparagraph\n\n## Section\n\nbody";
    let spacious = source.replace("\n\n", "\n\n\n\n");
    let parsed = parse_ranged(source);
    let layout = layout_live(&parsed.blocks, source, None, 600.0, &|_| None);
    let other = parse_ranged(&spacious);
    assert_eq!(
        layout.height,
        layout_live(&other.blocks, &spacious, None, 600.0, &|_| None).height
    );
    assert_eq!(
        layout.lines[0].y,
        padding_top(),
        "first-child heading has zero top margin"
    );
    let h2 = layout
        .lines
        .iter()
        .find(|l| l.style == TextStyle::Heading2)
        .unwrap();
    assert_eq!(h2.decoration, Decoration::None);
    assert_eq!(h2.height, TextStyle::Heading2.line_height());
    let blank = other
        .blocks
        .iter()
        .position(|b| matches!(b.block, Block::Blank))
        .unwrap();
    let active = layout_live(&other.blocks, &spacious, Some(blank), 600.0, &|_| None);
    assert!(active
        .lines
        .iter()
        .any(|l| l.block == blank && l.source.is_some()));
}

#[test]
fn cached_rendered_editor_keeps_every_hittable_trailing_blank_row() {
    for source in [
        "正文\n",
        "正文\n\n",
        "正文\n\n\n",
        "正文\n   \n",
        "正文\r\n",
        "正文\r\n\r\n",
        ":::mochi-highlight title=\"提示\"\r\n内容\r\n:::\r\n",
        "",
    ] {
        let parsed = parse_ranged(source);
        let first_trailing = parsed
            .blocks
            .iter()
            .rposition(|block| !matches!(block.block, Block::Blank))
            .map(|index| index + 1)
            .unwrap_or(0);
        let expected = first_trailing..parsed.blocks.len();
        let mut cache = LayoutCache::default();
        let layout =
            layout_editor_cached(&parsed.blocks, source, None, 600.0, &|_| None, &mut cache);
        let blank_rows = layout
            .lines
            .iter()
            .filter(|line| matches!(parsed.blocks[line.block].block, Block::Blank))
            .collect::<Vec<_>>();
        assert_eq!(
            blank_rows.len(),
            expected.len(),
            "cached production layout swallowed a trailing empty paragraph in {source:?}"
        );
        assert_eq!(
            blank_rows.iter().map(|line| line.block).collect::<Vec<_>>(),
            expected.collect::<Vec<_>>()
        );
        assert!(blank_rows.iter().all(|line| line.source.is_some()));
    }
}

#[test]
fn cached_rendered_editor_keeps_physical_middle_empty_rows() {
    for newline in ["\n", "\r\n"] {
        let one = format!("前{newline}{newline}后");
        let many = format!("前{newline}{newline}{newline}{newline}后");
        for (source, expected_visible_blanks) in [(one, 1), (many, 3)] {
            let parsed = parse_ranged(&source);
            let mut cache = LayoutCache::default();
            let layout =
                layout_editor_cached(&parsed.blocks, &source, None, 600.0, &|_| None, &mut cache);
            assert_eq!(
                layout
                    .lines
                    .iter()
                    .filter(|line| matches!(parsed.blocks[line.block].block, Block::Blank))
                    .count(),
                expected_visible_blanks,
                "cached rich layout swallowed a middle empty row in {source:?}"
            );
        }
    }
}
#[test]
fn pipe_tables_need_a_separator_row_and_pad_ragged_rows() {
    let source = "| 名 | 值 |\n| --- | :-: |\n| a | 1 |\n| b |\n\n后文";
    let b = parse(source);
    assert_eq!(
        b[0],
        Block::Table {
            rows: vec![
                vec!["名".into(), "值".into()],
                vec!["a".into(), "1".into()],
                vec!["b".into(), String::new()]
            ],
            header: true,
            alignments: vec![
                crate::ui::draw::Align::Leading,
                crate::ui::draw::Align::Center,
            ],
        }
    );
    assert_eq!(
        b.len(),
        2,
        "the Markdown separator does not add an editable paragraph"
    );
    assert_eq!(b[1], Block::Paragraph("后文".into()));
    let parsed = parse_ranged(source);
    let paragraph = &parsed.blocks[1];
    assert_eq!(
        (paragraph.start, paragraph.end),
        (source.find("后文").unwrap(), source.len())
    );
    assert_eq!(parsed.block_at(paragraph.start), Some(1));
    let with_blank = source.replace("\n\n后文", "\n\n\n后文");
    let parsed = parse_ranged(&with_blank);
    assert!(matches!(parsed.blocks[1].block, Block::Blank));
    assert_eq!(
        (parsed.blocks[1].start, parsed.blocks[1].end),
        (parsed.blocks[0].end + 2, parsed.blocks[0].end + 2)
    );
    assert_eq!(parsed.block_at(parsed.blocks[1].start), Some(1));
    assert_eq!(parsed.blocks[2].block, Block::Paragraph("后文".into()));
    // 没有分隔行就只是带竖线的段落
    assert_eq!(parse("a | b\nc | d")[0], Block::Paragraph("a | b".into()));
    // 转义的竖线留在格子里
    assert_eq!(
        split_table_row(r"| x \| y | z |"),
        vec!["x | y".to_owned(), "z".to_owned()]
    );
    assert_eq!(
        split_table_row(r"| `x|y` | z \| q |"),
        vec!["`x|y`".to_owned(), "z | q".to_owned()]
    );
    assert_eq!(
        split_table_row(r"| `x\|y` | z |"),
        vec!["`x\\|y`".to_owned(), "z".to_owned()],
        "backslashes inside code spans are literal"
    );
    assert_eq!(
        split_table_row("| a <!-- hidden | stuff --> | b |"),
        vec!["a <!-- hidden | stuff -->".to_owned(), "b".to_owned()]
    );
}

#[test]
fn markdown_table_columns_keep_alignment_and_code_pipes_in_one_cell() {
    let source = "| Left | Center | Right |\n| :--- | :---: | ---: |\n| `a|b` | x \\| y | 42 |";
    let parsed = parse_ranged(source);
    let Block::Table {
        rows, alignments, ..
    } = &parsed.blocks[0].block
    else {
        panic!("expected pipe table")
    };
    assert_eq!(
        rows[1],
        vec!["`a|b`".to_owned(), "x | y".to_owned(), "42".to_owned()]
    );
    assert_eq!(
        alignments,
        &[
            crate::ui::draw::Align::Leading,
            crate::ui::draw::Align::Center,
            crate::ui::draw::Align::Trailing,
        ]
    );
    let mut layout = layout(&[parsed.blocks[0].block.clone()], 600.0);
    assert_eq!(
        layout.table_alignments[&0].as_slice(),
        alignments.as_slice()
    );
    let row = layout
        .lines
        .iter()
        .find(|line| matches!(line.decoration, Decoration::TableRow { header: false, .. }))
        .unwrap();
    let laid_out_alignments = row
        .table_cells
        .iter()
        .map(|cell| cell.align)
        .collect::<Vec<_>>();
    assert_eq!(laid_out_alignments.as_slice(), alignments.as_slice());
    layout.reflow_tables(420.0);
    let row = layout
        .lines
        .iter()
        .find(|line| matches!(line.decoration, Decoration::TableRow { header: false, .. }))
        .unwrap();
    let laid_out_alignments = row
        .table_cells
        .iter()
        .map(|cell| cell.align)
        .collect::<Vec<_>>();
    assert_eq!(laid_out_alignments.as_slice(), alignments.as_slice());

    let row = r"| `a|b` | x \| y |";
    let ranges = crate::ui::table_edit::ranges(row, 100);
    assert_eq!(ranges.len(), 2);
    assert_eq!(&row[ranges[0].start - 100..ranges[0].end - 100], "`a|b`");
    assert_eq!(&row[ranges[1].start - 100..ranges[1].end - 100], r"x \| y");
}

#[test]
fn table_cell_images_ignore_comments_and_inline_code() {
    assert!(extract_cell_image_srcs(
        "<!-- ![hidden](comment.png) <img src='comment-img.png'> --> `![code](code.png)` ` <img src='code-img.png'> `"
    )
    .is_empty());
    assert_eq!(
        extract_cell_image_srcs("![visible](shown.png) <img src='shown-img.png'>"),
        vec!["shown.png".to_owned(), "shown-img.png".to_owned()]
    );

    let parsed =
        parse_ranged("| A | B |\n| --- | --- |\n| before <!-- hidden | stuff --> after | value |");
    let Block::Table { rows, .. } = &parsed.blocks[0].block else {
        panic!("expected table")
    };
    assert_eq!(rows[1][1], "value");
}
#[test]
fn local_image_resolution_is_lexical_and_preserves_uri_payloads() {
    use std::path::{Path, PathBuf};
    let base = if cfg!(windows) {
        PathBuf::from(r"D:\notes\drafts")
    } else {
        PathBuf::from("/notes/drafts")
    };
    let base = base.as_path();
    let parent = base.parent().unwrap();
    let file_url_expected = if cfg!(windows) {
        PathBuf::from(r"D:\assets\icon.ico")
    } else {
        PathBuf::from("/D:/assets/icon.ico")
    };
    for (target, expected) in [
        (
            "public/logo.svg#gh-dark-mode-only",
            base.join("public").join("logo.svg"),
        ),
        ("./docs/shot.png?raw=true", base.join("docs").join("shot.png")),
        (
            "../assets/unused/../a%20b.webp?v=2#center",
            parent.join("assets").join("a b.webp"),
        ),
        ("a%23b.png#fragment", base.join("a#b.png")),
        ("file:///D:/assets/icon.ico?raw=true#here", file_url_expected),
        (
            "./pictures/./icons/../logo.svg?raw",
            base.join("pictures").join("logo.svg"),
        ),
    ] {
        assert_eq!(
            Path::new(&resolve_image_src(target, Some(base))),
            expected,
            "{target}"
        );
    }
    let outside = Path::new("..").join("..").join("b.png");
    assert_eq!(
        Path::new(&resolve_image_src("../../a/../b.png", None)),
        outside
    );
    for url in [
        "https://img.shields.io/badge/license-MIT?style=flat#badge",
        "HTTP://example.org/a%20b.png?raw=true#hero",
        "data:image/svg+xml,%3Csvg%20fill='%23fff'%3E?x#y",
    ] {
        assert_eq!(resolve_image_src(url, Some(base)), url);
    }
}

#[test]
fn headings_are_recognised_by_level() {
    let b = parse("# 一级\n## 二级\n### 三级\n#### 四级");
    assert_eq!(
        b,
        vec![
            Block::Heading {
                level: 1,
                text: "一级".into()
            },
            Block::Heading {
                level: 2,
                text: "二级".into()
            },
            Block::Heading {
                level: 3,
                text: "三级".into()
            },
            Block::Heading {
                level: 4,
                text: "四级".into()
            },
        ]
    );
}

#[test]
fn atx_indentation_and_tab_separators_match_the_note_index_and_source_mapping() {
    let source = concat!(
        "# Plain\n # One space\n  ## Two spaces\n   ###\tTabbed title\n\n",
        "    # Code\n\n\t# Tab code\n\n  \t# Mixed code\n\n",
        "####### Legacy\n#Tag\n#\u{a0}Text\n",
    );
    let parsed = parse_ranged(source);
    let indexed = mochi_core::note_parser::parse_note("test.md", source);
    let projected: Vec<_> = parsed
        .blocks
        .iter()
        .filter_map(|block| {
            let Block::Heading { level, text } = &block.block else {
                return None;
            };
            let body = crate::ui::rich::body_range(block, source);
            assert_eq!(&source[body], text);
            let line = source[..block.start]
                .bytes()
                .filter(|&byte| byte == b'\n')
                .count()
                + 1;
            Some((u32::from(*level), text.as_str(), line as u32))
        })
        .collect();
    let indexed: Vec<_> = indexed
        .headings
        .iter()
        .map(|heading| (heading.level, heading.text.as_str(), heading.line))
        .collect();
    assert_eq!(projected, indexed);
    assert_eq!(
        projected,
        [
            (1, "Plain", 1),
            (1, "One space", 2),
            (2, "Two spaces", 3),
            (3, "Tabbed title", 4),
            (6, "Legacy", 12),
        ]
    );
    for active in [None, Some(3)] {
        let outline = layout_live(&parsed.blocks, source, active, 600.0, &|_| None);
        let headings: Vec<_> = outline
            .headings
            .iter()
            .map(|heading| (u32::from(heading.level), heading.text.as_str()))
            .collect();
        assert_eq!(
            headings,
            projected
                .iter()
                .map(|&(level, text, _)| (level, text))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn setext_headings_keep_exact_crlf_ranges_map_only_the_title_and_appear_in_outline() {
    let source = "---\r\ntitle: 测试🙂\r\n---\r\n\r\n  Heading **with** spaces   \r\n   === \t\r\n";
    let parsed = parse_ranged(source);
    assert_eq!(parsed.body_start, source.find("\r\n\r\n").unwrap() + 2);
    let heading = parsed
        .blocks
        .iter()
        .find(|block| matches!(block.block, Block::Heading { .. }))
        .unwrap();
    let title_start = source.find("  Heading").unwrap();
    let underline_start = source.find("   ===").unwrap();
    let underline_end = source[underline_start..].find("\r\n").unwrap() + underline_start;
    assert_eq!(heading.start, title_start);
    assert_eq!(heading.end, underline_end);
    assert_eq!(
        &source[heading.start..heading.end],
        "  Heading **with** spaces   \r\n   === \t"
    );
    assert!(matches!(
        heading.block,
        Block::Heading {
            level: 1,
            ref text
        } if text == "Heading **with** spaces"
    ));

    let body = crate::ui::rich::body_range(heading, source);
    assert_eq!(&source[body.clone()], "Heading **with** spaces");
    let mapping = crate::ui::rich::Mapping::block(heading, source);
    assert_eq!(mapping.start, body.start);
    assert_eq!(
        mapping
            .units
            .iter()
            .map(|unit| unit.text.as_str())
            .collect::<String>(),
        "Heading with spaces"
    );

    let outline = layout_live(&parsed.blocks, source, None, 600.0, &|_| None);
    assert_eq!(outline.headings.len(), 1);
    assert_eq!(outline.headings[0].level, 1);
    assert_eq!(outline.headings[0].text, "Heading with spaces");
}

#[test]
fn setext_headings_do_not_capture_frontmatter_or_divider_and_block_syntax() {
    let source = "---\r\ntitle: 测试🙂\r\n---\r\nTitle\r\n---";
    let parsed = parse_ranged(source);
    assert_eq!(parsed.body_start, source.find("Title").unwrap());
    assert!(matches!(
        parsed.blocks[0].block,
        Block::Heading { level: 2, ref text } if text == "Title"
    ));

    let unmatched_frontmatter = parse("---\n正文不是元数据");
    assert!(matches!(
        unmatched_frontmatter.first(),
        Some(Block::Divider)
    ));
    assert!(unmatched_frontmatter.contains(&Block::Paragraph("正文不是元数据".into())));

    for source in [
        "- item\n---",
        "1. item\n---",
        "> quote\n---",
        "***\n---",
        "```text\n---",
        "$$\n---",
        "\\[\n---",
        "===\n---",
        "<HR>\n---",
        "<p align=\"center\">Title</p>\n---",
        "| a | b |\n| - | - |",
        "[ref]: /url\n---",
        "    indented\n---",
        "\tindented\n---",
        "<!-- comment -->\n---",
    ] {
        assert!(
            !parse(source)
                .iter()
                .any(|block| matches!(block, Block::Heading { .. })),
            "{source:?}"
        );
    }
}

#[test]
fn outline_headings_strip_escaped_punctuation_and_inline_html_tags() {
    let src = "\
# Web1
### 1\\. 漏洞成因与考察本质
### <strong>《Go 秘匣：碎片密钥与内嵌资源》</strong>
#### 1\\. 核心考点拆解
### 阶段三：提取 <code>embed.FS</code> / <code>//go:embed</code> 内嵌密文
### <strong>1\\. Two-Time Pad 漏洞原理</strong>
";
    let parsed = parse_ranged(src);
    let inactive = layout_live(&parsed.blocks, src, None, 720.0, &|_| None);
    let titles: Vec<&str> = inactive.headings.iter().map(|h| h.text.as_str()).collect();
    assert_eq!(
        titles,
        vec![
            "Web1",
            "1. 漏洞成因与考察本质",
            "《Go 秘匣：碎片密钥与内嵌资源》",
            "1. 核心考点拆解",
            "阶段三：提取 embed.FS / //go:embed 内嵌密文",
            "1. Two-Time Pad 漏洞原理",
        ]
    );

    // 即使光标落入某个标题进入源码编辑态，大纲标题也绝不闪回原始转义或 HTML 标签。
    let active = layout_live(&parsed.blocks, src, Some(2), 720.0, &|_| None);
    assert_eq!(active.headings[2].text, "《Go 秘匣：碎片密钥与内嵌资源》");
}

#[test]
fn outline_headings_keep_projected_text_literal_and_preserve_run_spacing() {
    let cases = [
        ("a_b_c **one** **two**", "a_b_c one two"),
        ("中文_内_容", "中文_内_容"),
        (
            r"\*literal\* \_under\_ \![label](url)",
            "*literal* _under_ !label",
        ),
        ("one&nbsp;<br>two &amp; &#x1F600;", "one\u{00a0} two & 😀"),
        (
            "![**image**](picture.png) ![[note|caption]]",
            "image caption",
        ),
        (
            "before <!-- **hidden** -->after <sup>up</sup> ###",
            "before after up",
        ),
        (
            "`<em>x_y</em> &amp;` <code>a_b &amp;</code> $x_y$",
            "<em>x_y</em> &amp; a_b &amp; x_y",
        ),
        (r"&lt;strong&gt; \<em> literal", "<strong> <em> literal"),
    ];
    let source = cases
        .iter()
        .map(|(body, _)| format!("# {body}"))
        .collect::<Vec<_>>()
        .join("\n");
    let parsed = parse_ranged(&source);
    let expected = cases.iter().map(|(_, title)| *title).collect::<Vec<_>>();
    for active in [None, Some(0)] {
        let layout = layout_live(&parsed.blocks, &source, active, 720.0, &|_| None);
        let titles = layout
            .headings
            .iter()
            .map(|heading| heading.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(titles, expected, "active heading: {active:?}");
    }
}

#[test]
fn a_hash_without_a_space_is_a_tag_not_a_heading() {
    // 墨池的笔记里 `#标签` 很常见，误判成标题会把整行放大成一级标题
    let b = parse("#标签 在句首");
    assert_eq!(b, vec![Block::Paragraph("#标签 在句首".into())]);
}

#[test]
fn frontmatter_is_skipped_entirely() {
    let b = parse("---\ntitle: 测试\ntags: [a, b]\n---\n\n正文");
    assert!(!b
        .iter()
        .any(|x| matches!(x, Block::Paragraph(p) if p.contains("title"))));
    assert!(b.contains(&Block::Paragraph("正文".into())));
}

#[test]
fn an_unclosed_frontmatter_fence_is_treated_as_content() {
    // 单行 `---` 应识别为分隔线；若误判为未闭合的文档头部，将导致整篇文档被吞并。
    let b = parse("---\n这是正文不是元数据");
    assert!(b.contains(&Block::Paragraph("这是正文不是元数据".into())));
}

#[test]
fn a_fenced_code_block_keeps_its_lines_verbatim() {
    let b = parse("```rust\nfn main() {\n    println!(\"hi\");\n}\n```");
    assert_eq!(
        b,
        vec![Block::Code {
            lang: "rust".into(),
            lines: vec![
                "fn main() {".into(),
                "    println!(\"hi\");".into(),
                "}".into()
            ],
        }]
    );
}

#[test]
fn markdown_inside_a_code_block_is_not_parsed() {
    // 代码块里的 `# 注释` 是注释，不是标题
    let b = parse("```sh\n# 这是注释\n- 这不是列表\n```");
    assert_eq!(b.len(), 1);
    assert!(matches!(&b[0], Block::Code { lines, .. } if lines.len() == 2));
}

#[test]
fn an_unclosed_code_fence_stays_literal_and_does_not_swallow_the_rest() {
    let b = parse("```\n没有闭合\n还有一行");
    assert_eq!(
        b,
        vec![
            Block::Paragraph("```".into()),
            Block::Paragraph("没有闭合".into()),
            Block::Paragraph("还有一行".into()),
        ]
    );
}

#[test]
fn shared_markdown_boundaries_preserve_document_parser_rules() {
    assert_eq!(fence_open("~~~~ rust"), Some(('~', 4, "rust")));
    assert_eq!(fence_open("```bad`info"), None);

    let frontmatter = parse_ranged("--- \t\ntitle: hidden\n--- \t\nbody");
    assert!(
        !frontmatter.blocks.iter().any(|block| matches!(&block.block,
            Block::Paragraph(text) | Block::Heading { text, .. } if text.contains("title")))
    );
    assert!(frontmatter
        .blocks
        .iter()
        .any(|block| matches!(&block.block, Block::Paragraph(text) if text == "body")));

    // 文档解析器只认 `---` 作为闭合符，并且开头不允许缩进。
    // 第二例的正文是合法 Setext 标题，仍必须保持可见。
    let unclosed = parse_ranged("---\ntitle: visible\n...\nbody");
    assert!(unclosed.blocks.iter().any(|block| matches!(
        &block.block, Block::Paragraph(text) if text == "title: visible"
    )));
    let indented = parse_ranged(" ---\ntitle: visible\n---\nbody");
    assert!(matches!(indented.blocks[0].block, Block::Divider));
    assert!(matches!(
        &indented.blocks[1].block,
        Block::Heading { level: 2, text } if text == "title: visible"
    ));

    // 闭合围栏必须与开启围栏使用同一 marker，并达到开启长度。
    let code = parse("~~~~rust\nfirst\n```\n~~~\nlast\n~~~~");
    assert!(matches!(
        code.as_slice(),
        [Block::Code { lang, lines }]
            if lang == "rust"
                && lines.len() == 4
                && lines[0] == "first"
                && lines[1] == "```"
                && lines[2] == "~~~"
                && lines[3] == "last"
    ));
}

#[test]
fn a_fence_becomes_code_only_after_the_user_starts_the_next_line() {
    assert!(matches!(parse("```" ).as_slice(), [Block::Paragraph(value)] if value == "```"));
    assert!(
        matches!(parse("```\n").as_slice(), [Block::Paragraph(value), Block::Blank] if value == "```")
    );
}

#[test]
fn task_list_items_are_detected_before_plain_bullets() {
    let b = parse("- [ ] 未完成\n- [x] 已完成\n- 普通项");
    let markers: Vec<&str> = b
        .iter()
        .filter_map(|x| match x {
            Block::ListItem { marker, .. } => Some(marker.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(markers, vec!["☐", "☑", "•"]);
}

#[test]
fn ordered_list_markers_follow_the_source_not_a_recount() {
    // 手写 1. 1. 1. 是常见写法，自动重编号会和原文对不上
    let b = parse("1. 甲\n1. 乙\n1. 丙");
    let markers: Vec<&str> = b
        .iter()
        .filter_map(|x| match x {
            Block::ListItem { marker, .. } => Some(marker.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(markers, vec!["1.", "1.", "1."]);
}

#[test]
fn nested_list_items_carry_their_depth() {
    let b = parse("- 顶层\n  - 二层\n    - 三层");
    let depths: Vec<usize> = b
        .iter()
        .filter_map(|x| match x {
            Block::ListItem { depth, .. } => Some(*depth),
            _ => None,
        })
        .collect();
    assert_eq!(depths, vec![0, 1, 2]);
}

#[test]
fn dividers_and_quotes_are_recognised() {
    let b = parse("---\n\n> 引用一句\n\n***");
    assert!(b.contains(&Block::Divider));
    assert!(b.contains(&Block::Quote {
        depth: 1,
        text: "引用一句".into()
    }));
    assert_eq!(b.iter().filter(|x| **x == Block::Divider).count(), 2);
}

#[test]
fn blank_lines_survive_so_paragraphs_keep_their_breathing_room() {
    let b = parse("甲\n\n乙");
    assert_eq!(b.len(), 3);
    assert_eq!(b[1], Block::Blank);
}
#[test]
fn electron_html_tables_render_as_native_tables() {
    let source = r#"<table class="border-collapse"><colgroup><col style="width:25px"></colgroup><tbody><tr><th><p>标题</p></th><th>说明</th></tr><tr><td>1</td><td>a &amp; b</td></tr></tbody></table>"#;
    let parsed = parse(source);
    let expected: Vec<Vec<String>> = vec![
        vec!["标题".to_owned(), "说明".to_owned()],
        vec!["1".to_owned(), "a & b".to_owned()],
    ];
    assert!(matches!(&parsed[0], Block::Table { rows, header: true, .. } if rows == &expected));
}

#[test]
fn html_table_cells_map_visible_text_without_dropping_formatting_source() {
    let html = "<table><tr><th>标题</th><th>说明</th></tr><tr><td>一</td><td><p><strong>甲</strong><em>乙</em><br>&amp;</p></td></tr><tr><td>只有一格</td></tr></table>";
    let (rows, header) = parse_html_table_cells(html).unwrap();
    assert!(header);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].len(), 2);
    assert_eq!(rows[1][1].content.text, "甲乙\n&");
    assert_eq!(
        &html[rows[1][1].range.clone()],
        "<p><strong>甲</strong><em>乙</em><br>&amp;</p>"
    );
    assert_eq!(
        rows[2].len(),
        1,
        "missing HTML cells have no editable source range"
    );

    let content = &rows[1][1].content;
    let raw = &html[rows[1][1].range.clone()];
    let edited = content.edit_source(&content.text, raw, "新乙\n&");
    assert_eq!(edited, "<p><strong>新</strong><em>乙</em><br>&amp;</p>");

    let edited = content.edit_source(&content.text, raw, "丙");
    assert_eq!(edited, "<p><strong>丙</strong><em></em></p>");
}

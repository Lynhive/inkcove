use super::*;

#[test]
fn adjacent_html_paragraphs_do_not_create_blank_lines() {
    let lines = [
        "事实上，市面上的笔记软件数不胜数，无论是开源还是闭源，每款软件都有自己的设计理念和侧重点，也形成了各具特色的使用体验。",
        "在不断尝试的过程中，我逐渐萌生了一个想法：如果能够融合不同产品中的优秀设计与操作方式，或许可以构建出一个更符合自己期待的个人工作台。",
        "以及，由此衍生出的各类其他的问题：数据是否真正地可控？Agent 是否能够深度理解笔记软件本身并且操作内容？用户能否按照自己的习惯自由配置和使用？",
        "因而，基于不同笔记软件的设计理念与操作特色，也融入了自己对个人工作台的期待，借助AI，我创作了【墨池】。",
        "墨池不仅是一个记录内容的工具，也期望能成为一个更加开放、智能、自由的个人工作空间；让知识真正属于用户，也让 Agent 更自然地参与到学习与工作之中。",
    ];
    for tag in ["p", "div"] {
        let html = lines
            .iter()
            .map(|line| format!("<{tag}>{line}</{tag}>"))
            .collect::<Vec<_>>()
            .join("\r\n");
        let source = from_html(&format!("<section>{html}</section>")).unwrap();
        assert_eq!(source, lines.join("\n"));
        let parsed = crate::ui::document::parse_ranged(&source);
        assert_eq!(parsed.blocks.len(), lines.len());
        assert!(parsed
            .blocks
            .iter()
            .all(|block| matches!(block.block, crate::ui::document::Block::Paragraph(_))));
    }
}

#[test]
fn html_paste_keeps_explicit_blank_lines() {
    for html in [
        "<p>第一行</p><p><br></p><p>第二行</p><p></p><p></p><p>第三行</p>",
        "<div>第一行</div><div><br></div><div>第二行</div><div></div><div></div><div>第三行</div>",
        "<p>第一行<br><br>第二行<br><br><br>第三行</p>",
    ] {
        assert_eq!(from_html(html).unwrap(), "第一行\n\n第二行\n\n\n第三行");
    }
    assert_eq!(
        from_html("<blockquote><p>甲</p><p>乙</p></blockquote>").unwrap(),
        "> 甲\n> 乙"
    );
}

#[test]
fn nested_styles_and_entities_are_converted() {
    let source = from_html(
        r#"<p><strong>粗 <em>斜</em></strong> <del>删</del> <u>下</u> <mark>标记</mark> &amp; 中文😀</p>"#,
    )
    .unwrap();
    assert!(source.contains("<strong>"));
    assert!(source.contains("<em>"));
    assert!(source.contains("<del>删</del>"));
    assert!(source.contains("<u>下</u>"));
    assert!(source.contains("#fff2cc"));
    assert!(source.contains("& 中文😀"));
}

#[test]
fn inline_boundary_spaces_and_block_alignment_are_preserved() {
    let source = from_html(
        r#"<p>甲 <strong>乙</strong> 丙</p><p style="text-align:center">中间</p><h2 style="text-align:right">右侧</h2>"#,
    )
    .unwrap();
    assert_eq!(visible_inline(source.lines().next().unwrap()), "甲 乙 丙");
    assert!(source.contains("<p style=\"text-align: center\">中间</p>"));
    assert!(source.contains("<h2 style=\"text-align: right\">右侧</h2>"));
}

#[test]
fn links_keep_nested_styles_and_do_not_drop_wrapped_images() {
    let source = from_html(
        r#"<p><a href="HTTPS://example.test"><strong>粗 <em>斜</em></strong></a> <a href="https://image.test"><img src="https://image.test/a.png" alt="图"></a></p>"#,
    )
    .unwrap();
    assert!(source.contains("<strong>[粗](https://example.test)"));
    assert!(crate::ui::text::parse_inline(&source).iter().any(
        |run| run.text == "斜" && run.emphasis.base() == crate::ui::text::Emphasis::BoldItalic
    ));
    assert_eq!(
        crate::ui::text::scan_links(&source)
            .iter()
            .filter(|link| link.target == "https://example.test")
            .count(),
        2
    );
    assert!(source.contains("![图](https://image.test/a.png)"));
}

#[test]
fn external_table_is_emitted_as_native_pipe_table() {
    let source = from_html(
        r#"<table><thead><tr><th>名称</th><th>值</th></tr></thead><tbody><tr><td>A</td><td>1 &amp; 2</td></tr></tbody></table>"#,
    )
    .unwrap();
    assert_eq!(source, "| 名称 | 值 |\n| --- | --- |\n| A | 1 & 2 |");
}

#[test]
fn html_wrappers_do_not_change_list_nesting() {
    let source = from_html(
        "<div><section><ul><li>一<ul><li>子项</li></ul></li><li>二</li></ul></section></div>",
    )
    .unwrap();
    assert_eq!(source, "- 一\n  - 子项\n- 二");
}

#[test]
fn html_table_spans_expand_into_empty_native_cells() {
    let source = from_html(
        r#"<table><tr><th colspan="2">合并</th><th>尾</th></tr><tr><td rowspan="2">纵向</td><td>B</td><td>C</td></tr><tr><td>D</td><td>E</td></tr></table>"#,
    )
    .unwrap();
    assert_eq!(
        source,
        "| 合并 |  | 尾 |\n| --- | --- | --- |\n| 纵向 | B | C |\n|  | D | E |"
    );
}

#[test]
fn code_block_preserves_indentation_and_language() {
    let source = from_html(
        r#"<pre><code class="language-rust">fn main() {
    println!("hi");
}</code></pre>"#,
    )
    .unwrap();
    assert!(source.starts_with("```rust\nfn main() {\n    println!"));
    assert!(source.ends_with("\n}\n```"));
}

#[test]
fn word_styles_and_task_lists_survive() {
    let source = from_html(
            r#"<ul><li><input type="checkbox" checked> <span style="font-weight:700;color:#abc;text-decoration: underline">完成</span></li><li><span style="mso-highlight:yellow">待办</span></li></ul>"#,
        )
        .unwrap();
    assert!(source.contains("- [x]"));
    assert!(source.contains("font-weight") || source.contains("<strong>"));
    assert!(source.contains("#aabbcc"));
    assert!(source.contains("#ffff00"));
}

#[test]
fn malicious_elements_and_urls_are_removed() {
    let source = from_html(
            r#"<script>alert(1)</script><p>ok <a href="javascript:alert(2)">bad</a> <a href="https://safe.example">good</a></p><img src="data:text/html,evil" alt="x">"#,
        )
        .unwrap();
    assert!(!source.contains("alert"));
    assert!(source.contains("bad"));
    assert!(source.contains("[good](https://safe.example)"));
    assert!(!source.contains("data:text"));
}

#[test]
fn plain_text_escapes_fake_markdown() {
    let source =
        plain_text_source("# title\n- item\n1. ordered\n**bold** [link](javascript:x) `code`");
    assert_eq!(
        source,
        "\\# title\n\\- item\n1\\. ordered\n\\*\\*bold\\*\\* \\[link\\](javascript:x) \\`code\\`"
    );
}

fn visible_inline(source: &str) -> String {
    crate::ui::text::parse_inline(source)
        .into_iter()
        .map(|run| run.text)
        .collect()
}

#[test]
fn plain_text_is_visible_literal_for_math_tables_and_html_like_text() {
    let source = plain_text_source("$x$\n| 表格 |\n|---|\n<b>标签</b>");
    let lines: Vec<_> = source.lines().map(visible_inline).collect();
    assert_eq!(lines, vec!["$x$", "| 表格 |", "|---|", "<b>标签</b>"]);
    let parsed = crate::ui::document::parse_ranged(&source);
    assert!(parsed
        .blocks
        .iter()
        .all(|block| !matches!(block.block, crate::ui::document::Block::Table { .. })));
    assert!(parsed
        .blocks
        .iter()
        .all(|block| !matches!(block.block, crate::ui::document::Block::Math(_))));
}

#[test]
fn plain_text_keeps_leading_prefixes_and_multidigit_ordered_markers_literal() {
    let source = plain_text_source("  # 标题\n  - 项目\n  12. 双位\n  123) 三位");
    let visible: Vec<_> = source.lines().map(visible_inline).collect();
    assert_eq!(
        visible,
        vec!["  # 标题", "  - 项目", "  12. 双位", "  123) 三位"]
    );
    let parsed = crate::ui::document::parse_ranged(&source);
    assert!(parsed.blocks.iter().all(|block| {
        !matches!(
            block.block,
            crate::ui::document::Block::Heading { .. }
                | crate::ui::document::Block::ListItem { .. }
        )
    }));
}

#[test]
fn converted_function_blocks_remain_native_code_blocks() {
    let source = from_html(
        r#"<pre><code class="language-rust"># not a heading
- not a list
    keep spaces</code></pre>"#,
    )
    .unwrap();
    let parsed = crate::ui::document::parse_ranged(&source);
    assert!(matches!(
        parsed.blocks.first().map(|block| &block.block),
        Some(crate::ui::document::Block::Code { lang, lines })
            if lang == "rust"
                && lines.as_slice()
                    == [
                        "# not a heading".to_owned(),
                        "- not a list".to_owned(),
                        "    keep spaces".to_owned(),
                    ]
                    .as_slice()
    ));
}

#[test]
fn over_limit_input_is_rejected() {
    let input = "x".repeat(MAX_INPUT_BYTES + 1);
    assert!(from_html(&input).is_none());
}

#[test]
fn executable_urls_are_case_insensitive() {
    assert!(safe_link_url("JaVaScRiPt:alert(1)").is_none());
    assert_eq!(
        safe_link_url("HTTPS://example.test").as_deref(),
        Some("https://example.test")
    );
    assert!(parse_color("#éé").is_none());
}

#[test]
fn plain_text_container_markers_stay_literal_in_the_native_parser() {
    let source = plain_text_source(":::mochi-highlight title=\"x\"\n:::mochi-details");
    let visible: Vec<_> = source.lines().map(visible_inline).collect();
    assert_eq!(
        visible,
        vec![":::mochi-highlight title=\"x\"", ":::mochi-details"]
    );
    let parsed = crate::ui::document::parse_ranged(&source);
    assert!(parsed
        .blocks
        .iter()
        .all(|block| !matches!(block.block, crate::ui::document::Block::Container(_))));
}

#[test]
fn wechat_and_web_default_ink_and_white_background_are_stripped_while_highlights_survive() {
    let html = r#"<section style="background-color:#ffffff;color:#333333"><p style="color: rgb(31, 35, 41); background-color: #f7f7f7">普通微信正文</p><p><span style="color:#de4a49;background-color:#fff2cc">重点红字黄底</span> <span style="color:#2563eb;background-color:#dbeafe">蓝色高亮</span></p></section>"#;
    let source = from_html(html).unwrap();
    assert!(
        !source.contains("#ffffff")
            && !source.contains("#f7f7f7")
            && !source.contains("#333333")
            && !source.contains("#1f2329"),
        "default web ink/canvas colors must be stripped: {source}"
    );
    assert!(source.contains("普通微信正文"));
    assert!(source.contains("#de4a49"));
    assert!(source.contains("#fff2cc"));
    assert!(source.contains("#2563eb"));
    assert!(source.contains("#dbeafe"));
}

#[test]
fn vscode_preformatted_div_converts_to_clean_code_block_without_color_spans() {
    let vscode_html = r#"<div style="color: #cccccc; background-color: #1f1f1f; font-family: Consolas, 'Courier New', monospace; white-space: pre;"><div><span style="color: #569cd6;">fn</span> <span style="color: #dcdcaa;">demo</span>() {</div><div>    <span style="color: #c586c0;">let</span> x = 42;</div><div>}</div></div>"#;
    let source = from_html(vscode_html).unwrap();
    assert!(
        !source.contains("<span"),
        "must not emit color spans: {source}"
    );
    assert!(source.contains("fn demo() {\n    let x = 42;\n}"));
}

#[test]
fn single_image_html_detection_distinguishes_copied_image_from_rich_article() {
    assert!(is_single_image_html(
        r#"<html><body><!--StartFragment--><img src="https://cdn.example.com/a.webp" alt="x"/><!--EndFragment--></body></html>"#
    ));
    assert!(!is_single_image_html(
        r#"<p>正文说明 <img src="https://cdn.example.com/a.webp"/></p>"#
    ));
    assert!(!is_single_image_html(
        r#"<img src="https://a.test/1.png"/><img src="https://a.test/2.png"/>"#
    ));
}

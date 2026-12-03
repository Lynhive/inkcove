use super::*;

#[test]
fn ellipsize_trims_trailing_dot_before_ellipsis() {
    let full = "保留的笔记.md";
    let max_width = measure("保留的笔记.", TextStyle::Caption) + measure("…", TextStyle::Caption);
    let result = ellipsize(full, TextStyle::Caption, max_width);
    assert!(result.ends_with('…'));
    assert!(!result.ends_with(".…"), "unexpected double dot: {result}");
}

#[test]
fn markdown_links_render_their_label_and_keep_the_target_for_lookup() {
    let runs = parse_inline("看 [文档](https://a.b/c) 和 **粗**");
    assert_eq!(
        runs[1],
        Run {
            text: "文档".into(),
            emphasis: Emphasis::Link
        }
    );
    assert_eq!(
        runs[3],
        Run {
            text: "粗".into(),
            emphasis: Emphasis::Bold
        }
    );
    let links = scan_links("看 [文档](https://a.b/c) 和 **粗**");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target, "https://a.b/c");
    assert_eq!(
        &"看 [文档](https://a.b/c) 和 **粗**"[links[0].start..links[0].end],
        "[文档](https://a.b/c)"
    );
    // 偏移落在 URL 上也算这条链接
    assert_eq!(
        link_at("看 [文档](https://a.b/c)", 14).map(|l| l.target),
        Some("https://a.b/c".to_owned())
    );
    assert!(link_at("看 [文档](https://a.b/c)", 0).is_none());
}

#[test]
fn inline_math_follows_the_tiptap_input_rule_and_carries_its_source_span() {
    let line = "能量 $E = mc^2$ 与 $\\alpha$。";
    let spans = parse_inline_spans(line);
    assert_eq!(
        spans[1].run,
        Run {
            text: "E = mc^2".into(),
            emphasis: Emphasis::Math
        }
    );
    assert_eq!(&line[spans[1].start..spans[1].end], "$E = mc^2$");
    assert_eq!(spans[3].run.text, "\\alpha");
    // `$ 5` 开头带空格、`5 $` 结尾带空格：不是公式（与 TipTap 的正则一致）
    assert_eq!(
        parse_inline("花了 $ 5 和 6 $ 元"),
        vec![Run::plain("花了 $ 5 和 6 $ 元")]
    );
    assert_eq!(parse_inline("$$"), vec![Run::plain("$$")]);
    // 普通 run 的范围含标记符
    let spans = parse_inline_spans("a **b** c");
    assert_eq!((spans[1].start, spans[1].end), (2, 7));
    assert_eq!((spans[2].start, spans[2].end), (7, 9));
}

#[test]
fn inline_math_preserves_escaped_dollars_and_even_backslash_boundaries() {
    let spans = parse_inline_spans(r"前 $a\$b$ 后 $c\\$尾");
    let math = spans
        .iter()
        .filter(|span| span.run.emphasis == Emphasis::Math)
        .collect::<Vec<_>>();
    assert_eq!(math.len(), 2);
    assert_eq!(math[0].run.text, r"a\$b");
    assert_eq!(math[1].run.text, r"c\\");
    let escaped = parse_inline(r"\$x$");
    assert!(escaped.iter().all(|run| run.emphasis == Emphasis::None));
    assert_eq!(
        escaped
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>(),
        "$x$"
    );
    let body = crate::ui::math_editor::encode_body(r"a+$b+\$c+\\$d", false, "\n");
    let source = format!("${body}$");
    let spans = parse_inline_spans(&source);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].run.emphasis, Emphasis::Math);
    assert_eq!(spans[0].run.text, body);
    assert_eq!(spans[0].end, source.len());
}

#[test]
fn inline_formulas_are_atomic_when_wrapping_and_adjacent_formulas_stay_separate() {
    let runs = parse_inline(r"中文 $\frac{a+b}{c+d}$ 后面 $x^2$$y^2$。");
    let wrapped = wrap_runs(&runs, TextStyle::Document, 100.0);
    let math = wrapped
        .iter()
        .flatten()
        .filter(|r| r.emphasis == Emphasis::Math)
        .map(|r| r.text.as_str())
        .collect::<Vec<_>>();
    assert_eq!(math, vec![r"\frac{a+b}{c+d}", "x^2", "y^2"]);
    let tall = parse_inline(r"文字 $\begin{pmatrix}a\\b\\c\end{pmatrix}$ 结尾");
    assert!(runs_height(&tall, TextStyle::Document) > TextStyle::Document.line_height());
}

#[test]
fn inline_images_use_resolved_metrics_and_keep_atomic_caret_offsets() {
    let emphasis = Emphasis::Image {
        width: 73,
        height: 45,
    };
    let image = Run {
        text: "\u{fffc}".into(),
        emphasis,
    };

    assert_eq!(run_width(&image, TextStyle::Document), 73.0);
    assert_eq!(
        runs_height(std::slice::from_ref(&image), TextStyle::Document),
        45.0f32.max(TextStyle::Document.line_height())
    );
    assert_eq!(
        visible_len(&Run {
            text: "a long alternative label".into(),
            emphasis,
        }),
        1
    );

    let value = image.text.as_str();
    assert_eq!(
        caret_x_with_emphasis(value, 0, TextStyle::Document, emphasis),
        0.0
    );
    assert_eq!(
        caret_x_with_emphasis(value, value.len(), TextStyle::Document, emphasis),
        73.0
    );
    assert_eq!(
        offset_at_x_with_emphasis(value, TextStyle::Document, emphasis, 0.0),
        0
    );
    assert_eq!(
        offset_at_x_with_emphasis(value, TextStyle::Document, emphasis, 73.0),
        value.len()
    );

    let adjacent = crate::ui::math_runs::wrap_mapped(
        &[image.clone(), image.clone()],
        TextStyle::Document,
        200.0,
    );
    assert_eq!(adjacent.len(), 1);
    assert_eq!(adjacent[0].0, vec![image.clone(), image]);
}

#[test]
fn wiki_links_bare_urls_and_task_brackets_are_told_apart() {
    let runs = parse_inline("[[笔记|别名]] 与 https://x.y/z。");
    assert_eq!(
        runs[0],
        Run {
            text: "别名".into(),
            emphasis: Emphasis::Link
        }
    );
    assert_eq!(
        runs[2],
        Run {
            text: "https://x.y/z".into(),
            emphasis: Emphasis::Link
        },
        "句号不算进 URL"
    );
    assert_eq!(scan_links("[[笔记|别名]]")[0].target, "笔记");
    // `[ ]` 是任务框不是链接；没有 `(url)` 的方括号是普通文字
    assert!(scan_links("- [ ] 事项 [备注] 文字").is_empty());
    assert_eq!(parse_inline("[备注] 文字"), vec![Run::plain("[备注] 文字")]);
    // 链接里的下划线不是斜体
    let runs = parse_inline("[a_b](https://h/x_y_z)");
    assert_eq!(
        runs,
        vec![Run {
            text: "a_b".into(),
            emphasis: Emphasis::Link
        }]
    );
}

#[test]
fn link_index_keeps_malformed_nested_escaped_and_bare_url_semantics() {
    let nested = "[outer [inner]](https://x/y)";
    assert_eq!(
        parse_inline(nested),
        vec![Run {
            text: "outer [inner]".into(),
            emphasis: Emphasis::Link,
        }]
    );
    assert_eq!(scan_links(nested)[0].target, "https://x/y");

    // 行内解析器把转义的起始方括号当作普通文字；
    // 它后面的链接不能被意外拼到那段文字上。
    let escaped = parse_inline(r"\[literal](url)");
    assert_eq!(
        escaped
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>(),
        "[literal](url)"
    );
    assert!(escaped.iter().all(|run| run.emphasis == Emphasis::None));

    let wiki = scan_links("[[target|alias]]").pop().unwrap();
    assert_eq!(
        &"[[target|alias]]"[wiki.start..wiki.end],
        "[[target|alias]]"
    );
    assert_eq!(wiki.target, "target");

    let bare = scan_links("see https://x/y.").pop().unwrap();
    assert_eq!(bare.target, "https://x/y");
    assert!(scan_links("[missing](bad url)").is_empty());
}

#[test]
fn many_unclosed_brackets_remain_literal_without_rescanning_each_suffix() {
    // 这里过去会对每个起始方括号在剩余后缀上跑一遍 find("](")。
    // 输入保持足够大，才能捕获二次方复杂度的退化；
    // 同时又足够小，不影响日常单元测试的运行。
    let mut source = String::with_capacity(20_000 + 8);
    source.extend(std::iter::repeat_n('[', 20_000));
    source.push_str(" tail");

    let spans = parse_inline_spans(&source);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].run.emphasis, Emphasis::None);
    assert_eq!(spans[0].run.text, source);
    assert!(scan_links(&source).is_empty());
}

fn reference_inline_code_close(source: &str, start: usize) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let delimiter = bytes[start..]
        .iter()
        .take_while(|byte| **byte == b'`')
        .count();
    if delimiter == 0 {
        return None;
    }
    let mut at = start + delimiter;
    while at < bytes.len() {
        if bytes[at] == b'`' {
            let closing = bytes[at..].iter().take_while(|byte| **byte == b'`').count();
            if closing == delimiter {
                return Some((delimiter, at));
            }
            at += closing;
        } else {
            at += source[at..].chars().next().map(char::len_utf8).unwrap_or(1);
        }
    }
    (delimiter == 4).then_some((2, start + 2))
}

fn assert_index_matches_reference(source: &str) {
    let closings = CodeClosings::new(source, 0);
    for (start, _) in source.char_indices().filter(|(_, ch)| *ch == '`') {
        assert_eq!(
            inline_code_close(&closings, source, 0, start),
            reference_inline_code_close(source, start),
            "source={source:?}, start={start}"
        );
    }
}

#[test]
fn code_closing_index_matches_exact_run_scan_on_exhaustive_unicode_inputs() {
    fn visit(source: &mut String, remaining: usize) {
        assert_index_matches_reference(source);
        if remaining == 0 {
            return;
        }
        for ch in ['`', 'a', '中', '🙂'] {
            source.push(ch);
            visit(source, remaining - 1);
            source.pop();
        }
    }

    visit(&mut String::new(), 5);

    // 第二组确定性样本覆盖更长的 Unicode 正文和分隔符 run，
    // 而不引入测试期 RNG 依赖。
    let alphabet = ['`', 'x', '界', '😀', '\u{301}'];
    let mut state = 0x9e37_79b9_u64;
    for _ in 0..256 {
        let length = (next_test_state(&mut state) % 48) as usize;
        let mut source = String::new();
        for _ in 0..length {
            source.push(alphabet[(next_test_state(&mut state) % alphabet.len() as u64) as usize]);
        }
        assert_index_matches_reference(&source);
    }
}

#[test]
fn shared_code_index_matches_local_slices_at_utf8_and_run_boundaries() {
    let source = "前``a```中`🙂``尾````后";
    let closings = CodeClosings::new(source, 0);
    let mut boundaries = source.char_indices().map(|(at, _)| at).collect::<Vec<_>>();
    boundaries.push(source.len());
    for (start_index, start) in boundaries.iter().copied().enumerate() {
        for end in boundaries.iter().copied().skip(start_index + 1) {
            let slice = &source[start..end];
            let local = CodeClosings::new(slice, 0);
            for (at, _) in slice.char_indices().filter(|(_, ch)| *ch == '`') {
                assert_eq!(
                    inline_code_close(&closings, slice, start, at),
                    inline_code_close(&local, slice, 0, at),
                    "slice={slice:?}, start={start}, at={at}, end={end}"
                );
            }
        }
    }
}

fn next_test_state(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1);
    *state
}

#[test]
fn a_million_unclosed_backticks_do_not_rescan_the_suffix() {
    let count = 1_000_000;
    let mut source = "`".repeat(count);
    source.push_str("🙂尾");
    let spans = parse_inline_spans(&source);

    // 一个未闭合长 run 不会从内部重试，最后四个也不能变成空代码。
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].run, Run::plain(&source));
    assert_eq!(spans[0].source, 0..source.len());
}

#[test]
fn many_unequal_backtick_runs_do_not_rescan_the_suffix() {
    let mut source = String::new();
    // 每种长度都只出现一次，跳过产品允许的四反引号空代码形态。
    for width in 5..=1028 {
        source.extend(std::iter::repeat_n('`', width));
        source.push('中');
    }
    assert_eq!(parse_inline(&source), vec![Run::plain(&source)]);
}

/// 无样式文字的断行，直接复用产品路径 `wrap_runs` 实现。
/// 断行规则：CJK 逐字可断、拉丁按空格断、塞不下的长单词硬切。
fn wrap(text: &str, style: TextStyle, max_width: f32) -> Vec<String> {
    wrap_runs(&[Run::plain(text)], style, max_width)
        .iter()
        .map(|line| line.iter().map(|r| r.text.as_str()).collect())
        .collect()
}

#[test]
fn a_short_line_is_not_wrapped() {
    assert_eq!(wrap("短", TextStyle::Body, 500.0), vec!["短"]);
}

#[test]
fn an_empty_string_still_yields_one_line() {
    // 空段落也要占一行高，否则连续空行会被折叠掉
    assert_eq!(wrap("", TextStyle::Body, 500.0), vec![""]);
}

#[test]
fn chinese_wraps_per_character_because_it_has_no_spaces() {
    // 13px 正文、全角 1em：宽 65px 放得下 5 个字
    let lines = wrap("一二三四五六七八九十", TextStyle::Body, 65.0);
    assert_eq!(lines, vec!["一二三四五", "六七八九十"]);
}

#[test]
fn latin_wraps_at_spaces_not_mid_word() {
    let lines = wrap("the quick brown fox", TextStyle::Body, 80.0);
    assert!(lines.len() > 1);
    // 没有哪一行是从半个单词开始的
    for line in &lines {
        assert!(!line.starts_with(' '), "行首不该留空格: {line:?}");
    }
    assert_eq!(lines.join(" "), "the quick brown fox");
}

#[test]
fn a_single_word_too_long_to_fit_is_hard_broken() {
    // 没有可断点时必须硬切，否则这一行会无限撑出去
    let lines = wrap("supercalifragilistic", TextStyle::Body, 40.0);
    assert!(lines.len() > 1);
    assert_eq!(lines.concat(), "supercalifragilistic");
}

#[test]
fn a_width_narrower_than_one_character_does_not_hang() {
    // 面板被拖到极窄时会走到这里；死循环比画错严重得多
    let lines = wrap("一二三", TextStyle::Body, 2.0);
    assert_eq!(lines, vec!["一二三"]);
}

#[test]
fn wide_characters_count_as_a_full_em_and_latin_as_about_half() {
    let body = TextStyle::Body;
    assert_eq!(body.advance_em('中'), 1.0);
    assert!(body.advance_em('a') < 0.6);
    // 同样字数，中文比英文宽
    assert!(measure("中中中", body) > measure("aaa", body));
}

#[test]
fn headings_are_larger_and_taller_than_body_text() {
    assert!(TextStyle::Heading1.font_size() > TextStyle::Heading2.font_size());
    assert!(TextStyle::Heading2.font_size() > TextStyle::Heading3.font_size());
    assert!(TextStyle::Heading3.font_size() > TextStyle::Body.font_size());
    assert!(TextStyle::Heading1.line_height() > TextStyle::Body.line_height());
}

#[test]
fn ellipsize_leaves_short_text_alone() {
    assert_eq!(ellipsize("笔记.md", TextStyle::Body, 500.0), "笔记.md");
}

#[test]
fn ellipsize_truncates_and_appends_the_ellipsis() {
    let out = ellipsize("一二三四五六七八九十", TextStyle::Body, 65.0);
    assert!(out.ends_with('…'));
    assert!(out.chars().count() < 10);
    assert!(measure(&out, TextStyle::Body) <= 65.0);
}

#[test]
fn ellipsize_degrades_to_just_the_ellipsis_when_there_is_no_room() {
    assert_eq!(ellipsize("很长的标题", TextStyle::Body, 3.0), "…");
}

#[test]
fn wrapping_never_loses_or_duplicates_characters() {
    // 断行是最容易吞字/重字的地方，用一段中英混排兜住
    let src = "墨池 Mochi 是一个 AI 原生的桌面笔记应用，本地优先、Git 版本控制。";
    for width in [40.0, 77.0, 120.0, 333.0] {
        let joined: String = wrap(src, TextStyle::Body, width).concat();
        let a: String = joined.chars().filter(|c| !c.is_whitespace()).collect();
        let b: String = src.chars().filter(|c| !c.is_whitespace()).collect();
        assert_eq!(a, b, "宽度 {width} 处断行丢字了");
    }
}

// ---------- 行内标记 ----------

fn plain_text(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

#[test]
fn bold_markers_are_consumed_not_rendered() {
    // 剥离行内 ** 标记符，仅保留渲染后的文本内容
    let runs = parse_inline("这是**原生渲染**的示例");
    assert_eq!(plain_text(&runs), "这是原生渲染的示例");
    assert_eq!(
        runs.iter()
            .find(|r| r.text == "原生渲染")
            .map(|r| r.emphasis),
        Some(Emphasis::Bold)
    );
}

#[test]
fn italic_and_code_are_recognised() {
    let runs = parse_inline("普通 *斜体* 和 `代码`");
    assert_eq!(plain_text(&runs), "普通 斜体 和 代码");
    assert_eq!(
        runs.iter().find(|r| r.text == "斜体").map(|r| r.emphasis),
        Some(Emphasis::Italic)
    );
    assert_eq!(
        runs.iter().find(|r| r.text == "代码").map(|r| r.emphasis),
        Some(Emphasis::Code)
    );
}

#[test]
fn double_backticks_need_a_completed_span_before_becoming_inline_code() {
    assert_eq!(parse_inline("``"), vec![Run::plain("``")]);
    assert_eq!(
        parse_inline("``value``"),
        vec![Run {
            text: "value".into(),
            emphasis: Emphasis::Code,
        }]
    );
}

#[test]
fn inline_code_closes_only_with_an_equal_backtick_run() {
    for (source, body) in [
        ("`a``b`", "a``b"),
        ("``a`b``", "a`b"),
        ("``a```b``", "a```b"),
        ("```a``b```", "a``b"),
        ("````a```b````", "a```b"),
        ("`中``🙂e\u{301}`", "中``🙂e\u{301}"),
    ] {
        let spans = parse_inline_spans(source);
        assert_eq!(spans.len(), 1, "{source:?}");
        assert_eq!(spans[0].run.text, body, "{source:?}");
        assert_eq!(spans[0].run.emphasis, Emphasis::Code, "{source:?}");
        assert_eq!(&source[spans[0].source.clone()], body, "{source:?}");
        assert_eq!(spans[0].start..spans[0].end, 0..source.len());
    }
}

#[test]
fn unmatched_backtick_runs_cannot_retry_their_shorter_suffixes() {
    for source in [
        "```",
        "`````",
        "`a``",
        "``a`",
        "`a``b```",
        "```a``b`",
        "`````中``🙂",
    ] {
        assert_eq!(parse_inline(source), vec![Run::plain(source)], "{source:?}");
    }
    assert_eq!(
        parse_inline("``a`b`"),
        vec![
            Run::plain("``a"),
            Run {
                text: "b".into(),
                emphasis: Emphasis::Code,
            },
        ]
    );
    assert_eq!(
        parse_inline("``a```b``c```"),
        vec![
            Run {
                text: "a```b".into(),
                emphasis: Emphasis::Code,
            },
            Run::plain("c```"),
        ]
    );
}

#[test]
fn nested_inline_code_protects_markup_past_unequal_backtick_runs() {
    let source = "**`中``[literal](hidden) <i>🙂</i>b`** [visible](target)";
    let parsed = parse_inline_document(source);
    assert_eq!(parsed.spans[0].run.text, "中``[literal](hidden) <i>🙂</i>b");
    assert_eq!(parsed.spans[0].run.emphasis.base(), Emphasis::Code);
    assert_eq!(
        &source[parsed.spans[0].source.clone()],
        parsed.spans[0].run.text
    );
    assert_eq!(parsed.links.len(), 1);
    assert_eq!(parsed.links[0].target, "target");
    assert_eq!(
        plain_heading(source),
        "中``[literal](hidden) <i>🙂</i>b visible"
    );
}

#[test]
fn bold_is_matched_before_italic() {
    // 先试斜体的话，`**` 会被当成一对空斜体，加粗就永远匹配不上
    let runs = parse_inline("**粗**");
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].emphasis, Emphasis::Bold);
    assert_eq!(runs[0].text, "粗");
}

#[test]
fn an_unpaired_marker_stays_literal() {
    // `a * b` 里的星号是乘号
    let runs = parse_inline("2 * 3 = 6");
    assert_eq!(plain_text(&runs), "2 * 3 = 6");
    assert!(runs.iter().all(|r| r.emphasis == Emphasis::None));
}

#[test]
fn markup_inside_inline_code_is_left_alone() {
    // `` `**x**` `` 里的星号是代码内容
    let runs = parse_inline("写作 `**粗**` 时");
    let code = runs.iter().find(|r| r.emphasis == Emphasis::Code).unwrap();
    assert_eq!(code.text, "**粗**");
}

#[test]
fn a_line_without_any_markup_is_a_single_plain_run() {
    let runs = parse_inline("完全没有标记");
    assert_eq!(runs, vec![Run::plain("完全没有标记")]);
}

#[test]
fn an_empty_line_yields_one_empty_run() {
    assert_eq!(parse_inline(""), vec![Run::plain("")]);
}

#[test]
fn wrapping_runs_keeps_the_emphasis_attached_to_the_right_characters() {
    let runs = parse_inline("一二三**四五六**七八九");
    let lines = wrap_runs(&runs, TextStyle::Body, 65.0); // 5 个全角字一行
    assert!(lines.len() > 1);

    let joined: String = lines
        .iter()
        .flat_map(|l| l.iter().map(|r| r.text.as_str()))
        .collect();
    assert_eq!(joined, "一二三四五六七八九");

    // "四五六" 三个字无论落在哪一行都必须还是粗体
    let bold: String = lines
        .iter()
        .flat_map(|l| l.iter())
        .filter(|r| r.emphasis == Emphasis::Bold)
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(bold, "四五六");
}

#[test]
fn wrapping_runs_never_loses_characters() {
    let src = "墨池 **Mochi** 是一个 `AI` 原生的*桌面*笔记应用，本地优先。";
    let runs = parse_inline(src);
    let expected: String = plain_text(&runs)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    for width in [40.0, 90.0, 200.0] {
        let got: String = wrap_runs(&runs, TextStyle::Body, width)
            .iter()
            .flat_map(|l| l.iter().map(|r| r.text.as_str()))
            .collect::<String>()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert_eq!(got, expected, "宽度 {width} 处丢字");
    }
}

#[test]
fn adjacent_runs_with_the_same_emphasis_are_merged_back_together() {
    // 摊平再聚合时如果不合并，一行会碎成几十条绘制指令
    let runs = parse_inline("一段完全没有标记的长文字");
    let lines = wrap_runs(&runs, TextStyle::Body, 1000.0);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].len(), 1);
}

#[test]
fn inline_code_is_measured_with_the_monospace_advance() {
    // 等宽字比正文宽，测量用错档会让断行位置系统性偏移
    let code = vec![Run {
        text: "aaaa".into(),
        emphasis: Emphasis::Code,
    }];
    let plain = vec![Run::plain("aaaa")];
    assert!(measure_runs(&code, TextStyle::Body) > measure_runs(&plain, TextStyle::Body));
}

#[test]
fn a_cjk_run_after_a_space_breaks_in_place_not_back_at_the_space() {
    // 若仅将空格记为断点，「以及深度的 AI 集成；这一段…」溢出时会回退到
    // "AI" 后的空格处折行，导致首行宽度过短。
    let src = "以及深度的 AI 集成；这一段特意写长一些好看看效果";
    let lines = wrap(src, TextStyle::Body, 156.0); // 约 12 个全角字
    assert!(lines.len() >= 2);
    // 首行应在接近行宽上限处折行并基本填满
    let first = &lines[0];
    assert!(
        measure(first, TextStyle::Body) > 156.0 * 0.75,
        "首行只填了 {:.0}px（上限 156），断早了：{first:?}",
        measure(first, TextStyle::Body)
    );
}

#[test]
fn latin_still_breaks_at_spaces_and_drops_them() {
    // CJK 断点加进来之后，纯拉丁文的行为不能跟着变
    let lines = wrap("the quick brown fox jumps", TextStyle::Body, 80.0);
    assert!(lines.len() > 1);
    for line in &lines {
        assert!(!line.starts_with(' '), "行首留了空格: {line:?}");
        assert!(!line.ends_with(' '), "行尾留了空格: {line:?}");
    }
    assert_eq!(lines.join(" "), "the quick brown fox jumps");
}

#[test]
fn a_line_never_starts_with_closing_punctuation() {
    // 「。」孤零零挂在行首是中文排版里最扎眼的错误
    for width in [60.0, 78.0, 91.0, 104.0, 130.0] {
        let lines = wrap(
            "这是一句话。这是第二句话，还有第三句。",
            TextStyle::Body,
            width,
        );
        for line in lines.iter().skip(1) {
            let first = line.chars().next().unwrap_or('x');
            assert!(
                !CLOSING_PUNCTUATION.contains(first),
                "宽度 {width} 时行首出现了 {first:?}：{lines:?}"
            );
        }
    }
}

#[test]
fn pushing_punctuation_back_never_empties_a_line_or_hangs() {
    // 一段纯标点是病态输入：禁则规则在这里必然让步（每行只肯往上挤两个字），
    // 但必须保证不死循环、不丢字。内容正确优先于排版好看。
    let lines = wrap("。。。。。。。。", TextStyle::Body, 40.0);
    assert!(!lines.is_empty());
    assert_eq!(lines.concat(), "。。。。。。。。");
    assert!(
        lines.iter().all(|l| !l.is_empty()),
        "不该留下空行: {lines:?}"
    );
}

#[test]
fn emphasis_delimiters_respect_whitespace_cjk_and_intraword_rules() {
    for source in [
        "foo_bar_baz",
        "snake_case_name",
        "a__b__c",
        "a___b___c",
        "test_1_2",
        "中_文_字",
        "a * b * c",
        "2 * 3 * 4",
    ] {
        assert_eq!(parse_inline(source), vec![Run::plain(source)]);
    }
    for marker in ["*", "**", "***", "_", "__", "___", "~~", "=="] {
        for body in [" word", "word ", "\tword", "word\u{3000}"] {
            let source = format!("{marker}{body}{marker}");
            assert_eq!(parse_inline(&source), vec![Run::plain(source)]);
        }
    }
    for (source, body, emphasis) in [
        ("**中文（括号）**", "中文（括号）", Emphasis::Bold),
        ("*“引用”*", "“引用”", Emphasis::Italic),
        ("中**文**字", "文", Emphasis::Bold),
        ("**中😀**尾", "中😀", Emphasis::Bold),
        ("foo**bar**baz", "bar", Emphasis::Bold),
        ("中文*斜体*尾", "斜体", Emphasis::Italic),
        ("（___强调___）", "强调", Emphasis::BoldItalic),
    ] {
        let span = parse_inline_spans(source)
            .into_iter()
            .find(|s| s.run.text == body)
            .unwrap();
        assert_eq!(span.run.emphasis, emphasis, "{source}");
        assert_eq!(&source[span.source], body);
    }
}

#[test]
fn strikethrough_and_highlight_delimiters_keep_their_styles() {
    let source = "~~removed~~ ==marked== <mark>also marked</mark>";
    let runs = parse_inline(source);
    assert_eq!(plain_text(&runs), "removed marked also marked");

    let removed = runs.iter().find(|run| run.text == "removed").unwrap();
    assert!(matches!(removed.emphasis, Emphasis::Styled { flags, .. } if flags & 8 != 0));

    let marked = runs.iter().find(|run| run.text == "marked").unwrap();
    let html_marked = runs.iter().find(|run| run.text == "also marked").unwrap();
    let mark_bg = match marked.emphasis {
        Emphasis::Styled { bg, .. } => bg,
        other => panic!("highlight should carry a styled background: {other:?}"),
    };
    assert_eq!(mark_bg, Some(0xfff2cc));
    assert_eq!(
        match html_marked.emphasis {
            Emphasis::Styled { bg, .. } => bg,
            other => panic!("<mark> should carry a styled background: {other:?}"),
        },
        mark_bg
    );
}

#[test]
fn malformed_highlight_delimiters_do_not_consume_each_other() {
    let unclosed = "==open == still open";
    let runs = parse_inline(unclosed);
    assert_eq!(plain_text(&runs), unclosed);
    assert!(runs.iter().all(|run| run.emphasis == Emphasis::None));

    let unescaped_inner = "==outer == inner== end";
    let runs = parse_inline(unescaped_inner);
    assert_eq!(plain_text(&runs), unescaped_inner);
    assert!(runs.iter().all(|run| run.emphasis == Emphasis::None));

    let escaped_inner = parse_inline(r"==outer \== inner== end");
    assert_eq!(plain_text(&escaped_inner), "outer == inner end");
    let highlighted = escaped_inner
        .iter()
        .filter(|run| {
            matches!(
                run.emphasis,
                Emphasis::Styled {
                    bg: Some(0xfff2cc),
                    ..
                }
            )
        })
        .map(|run| run.text.as_str())
        .collect::<String>();
    assert_eq!(highlighted, "outer == inner");
}

#[test]
fn emphasized_urls_keep_the_url_and_consume_only_the_delimiters() {
    for (source, expected_flags) in [("**https://x.y**", 33), ("==https://x.y==", 32)] {
        let runs = parse_inline(source);
        let url = runs.iter().find(|run| run.text == "https://x.y").unwrap();
        assert!(
            matches!(url.emphasis, Emphasis::Styled { flags, .. } if flags & expected_flags == expected_flags)
        );
        assert!(!plain_text(&runs).contains("**"));
        assert!(!plain_text(&runs).contains("=="));
    }

    let literal = "https://x.y/path==";
    let runs = parse_inline(literal);
    assert!(runs
        .iter()
        .any(|run| run.text == literal && run.emphasis.base() == Emphasis::Link));
    assert_eq!(scan_links(literal)[0].target, literal);
}

#[test]
fn huge_emphasis_delimiter_runs_remain_literal() {
    let source = format!("{} tail", "*".repeat(24_000));
    let spans = parse_inline_spans(&source);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].run.text, source);
    assert_eq!(spans[0].run.emphasis, Emphasis::None);
    assert_eq!(spans[0].source, 0..source.len());

    let source = format!("{} tail", "_".repeat(24_000));
    let spans = parse_inline_spans(&source);
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].run.text, source);
    assert_eq!(spans[0].run.emphasis, Emphasis::None);
    assert_eq!(spans[0].source, 0..source.len());
}

#[test]
fn markdown_link_targets_balance_parentheses_and_ignore_titles() {
    let source = r#"go [the \[page\]](https://example.test/a_(b(c)) "a title") now"#;
    let runs = parse_inline(source);
    let label = runs
        .iter()
        .filter(|run| run.emphasis.is_link())
        .map(|run| run.text.as_str())
        .collect::<String>();
    assert_eq!(label, "the [page]");

    let spans = parse_inline_spans(source);
    let escaped_open = spans
        .iter()
        .find(|span| span.run.text == "[" && span.run.emphasis.is_link())
        .unwrap();
    assert_eq!(&source[escaped_open.source.clone()], r"\[");
    let escaped_close = spans
        .iter()
        .find(|span| span.run.text == "]" && span.run.emphasis.is_link())
        .unwrap();
    assert_eq!(&source[escaped_close.source.clone()], r"\]");

    let links = scan_links(source);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target, "https://example.test/a_(b(c))");
    assert_eq!(
        &source[links[0].start..links[0].end],
        r#"[the \[page\]](https://example.test/a_(b(c)) "a title")"#
    );

    let escaped_target = r#"[open](https://example.test/a\(b\) 'single title')"#;
    assert_eq!(
        scan_links(escaped_target)[0].target,
        "https://example.test/a(b)"
    );
    let parenthesized_title = "[open](https://example.test/path (title))";
    assert_eq!(
        scan_links(parenthesized_title)[0].target,
        "https://example.test/path"
    );
}

#[test]
fn formatted_markdown_link_leaves_keep_exact_source_and_legacy_envelopes() {
    let source = "[**bold** and *italic* `code` &amp;](https://example.test)";
    let spans = parse_inline_spans(source);
    let bold = spans.iter().find(|span| span.run.text == "bold").unwrap();
    assert!(matches!(bold.run.emphasis, Emphasis::Styled { flags, .. } if flags & 33 == 33));
    assert_eq!(&source[bold.source.clone()], "bold");
    let bold_envelope = source.find("**bold**").unwrap();
    assert_eq!(
        (bold.start, bold.end),
        (bold_envelope, bold_envelope + "**bold**".len())
    );

    let italic = spans.iter().find(|span| span.run.text == "italic").unwrap();
    assert!(matches!(italic.run.emphasis, Emphasis::Styled { flags, .. } if flags & 34 == 34));
    assert_eq!(&source[italic.source.clone()], "italic");
    let italic_envelope = source.find("*italic*").unwrap();
    assert_eq!(
        (italic.start, italic.end),
        (italic_envelope, italic_envelope + "*italic*".len())
    );

    let entity = spans.iter().find(|span| span.run.text == "&").unwrap();
    let code = spans.iter().find(|span| span.run.text == "code").unwrap();
    assert!(matches!(code.run.emphasis, Emphasis::Styled { flags, .. } if flags & 48 == 48));
    assert_eq!(&source[code.source.clone()], "code");
    assert_eq!(&source[entity.source.clone()], "&amp;");
    let entity_start = source.find("&amp;").unwrap();
    assert_eq!(
        (entity.start, entity.end),
        (entity_start, entity_start + "&amp;".len())
    );
}

#[test]
fn html_anchors_combine_link_flags_with_inner_formatting() {
    let source =
        r#"<a href="https://example.test" style="color:#123456"><strong>bold</strong></a>"#;
    let spans = parse_inline_spans(source);
    let bold = spans.iter().find(|span| span.run.text == "bold").unwrap();
    assert!(matches!(
        bold.run.emphasis,
        Emphasis::Styled { fg: Some(0x123456), flags, .. } if flags & 33 == 33
    ));
    assert_eq!(&source[bold.source.clone()], "bold");
    assert_eq!(scan_links(source)[0].target, "https://example.test");
}

#[test]
fn angle_autolinks_emails_and_inkcove_urls_share_link_lookup() {
    let source = "<https://example.test/a_(b)> <person@example.test> <inkcove://open?path=a.md> inkcove://agenda.";
    let links = scan_links(source);
    assert_eq!(links.len(), 4);
    assert_eq!(links[0].target, "https://example.test/a_(b)");
    assert_eq!(links[1].target, "mailto:person@example.test");
    assert_eq!(links[2].target, "inkcove://open?path=a.md");
    assert_eq!(links[3].target, "inkcove://agenda");

    let runs = parse_inline(source);
    for label in [
        "https://example.test/a_(b)",
        "person@example.test",
        "inkcove://open?path=a.md",
        "inkcove://agenda",
    ] {
        assert!(
            runs.iter()
                .any(|run| run.text == label && run.emphasis.base() == Emphasis::Link),
            "{label:?}"
        );
    }
}

#[test]
fn link_at_matches_every_source_byte_inside_the_link() {
    let line = "before [标签](https://example.test/a_(b) \"title\") after";
    let link = scan_links(line).pop().unwrap();
    assert!(link.start > 0 && link.end < line.len());
    for offset in link.start..link.end {
        let found =
            link_at(line, offset).unwrap_or_else(|| panic!("missing link at byte {offset}"));
        assert_eq!((found.start, found.end), (link.start, link.end));
        assert_eq!(found.target, link.target);
    }
    assert!(link_at(line, link.start - 1).is_none());
    assert!(link_at(line, link.end).is_none());
    assert!(link_at(line, line.len()).is_none());
}

#[test]
fn raw_code_kbd_math_and_entities_keep_their_source_mapping() {
    let nested = parse_inline("<b>before `</b>` and $</b>$ after</b>");
    assert_eq!(plain_text(&nested), "before </b> and </b> after");
    assert!(nested
        .iter()
        .any(|run| run.text == "</b>" && run.emphasis.base() == Emphasis::Code));
    assert!(nested
        .iter()
        .any(|run| run.text == "</b>" && run.emphasis.base() == Emphasis::Math));
    for source in [
        "<code>[a](b) $math$ &amp;</code>",
        "<kbd>**[a](b)**</kbd>",
        "`[a](b) &amp;`",
        "$[a](b) &amp;$",
    ] {
        assert!(scan_links(source).is_empty());
        assert!(parse_inline(source)[0].text.contains("[a](b)"));
    }
    let source = "<code>**literal** &amp;</code> <kbd>Ctrl&amp;K</kbd> $x+y$ &amp;";
    let spans = parse_inline_spans(source);

    let code = spans
        .iter()
        .find(|span| span.run.text == "**literal** &amp;")
        .unwrap();
    assert_eq!(code.run.emphasis.base(), Emphasis::Code);
    assert_eq!(&source[code.source.clone()], "**literal** &amp;");

    let kbd = spans
        .iter()
        .find(|span| span.run.text == "Ctrl&amp;K")
        .unwrap();
    assert_eq!(kbd.run.emphasis.base(), Emphasis::Code);
    assert_eq!(&source[kbd.source.clone()], "Ctrl&amp;K");

    let math = spans
        .iter()
        .find(|span| span.run.emphasis.base() == Emphasis::Math)
        .unwrap();
    assert_eq!(math.run.text, "x+y");
    assert_eq!(&source[math.source.clone()], "$x+y$");
    assert_eq!(
        (math.start, math.end),
        (
            source.find("$x+y$").unwrap(),
            source.find("$x+y$").unwrap() + 5
        )
    );

    let entity = spans.iter().find(|span| span.run.text == "&").unwrap();
    assert_eq!(&source[entity.source.clone()], "&amp;");
}

#[test]
fn superscript_subscript_and_br_tags_do_not_leak_markup() {
    let source = "a<sup>2</sup><sub>i</sub><br>b";
    let spans = parse_inline_spans(source);
    let runs = spans
        .iter()
        .map(|span| span.run.clone())
        .collect::<Vec<_>>();
    assert_eq!(plain_text(&runs), "a2i\nb");
    assert!(runs
        .iter()
        .all(|run| !run.text.contains('<') && !run.text.contains('>')));
    let superscript = spans.iter().find(|span| span.run.text == "2").unwrap();
    assert_eq!(&source[superscript.source.clone()], "2");
    let line_break = spans.iter().find(|span| span.run.text == "\n").unwrap();
    assert_eq!(&source[line_break.source.clone()], "<br>");
}

#[test]
fn br_spellings_own_their_source_and_keep_code_literal() {
    for tag in ["<br>", "<br/>", "<BR />", "<br class=\"line\">"] {
        let source = format!("**甲{tag}乙**");
        let spans = parse_inline_spans(&source);
        let line_break = spans.iter().find(|span| span.run.text == "\n").unwrap();
        assert_eq!(&source[line_break.source.clone()], tag);
        assert_eq!(line_break.run.emphasis.base(), Emphasis::Bold);
        assert_eq!(plain_heading(&source), "甲 乙");
    }
    for source in ["`<br>`", "<code><br></code>", "<kbd><br></kbd>"] {
        assert_eq!(plain_text(&parse_inline(source)), "<br>");
    }
}

#[test]
fn explicit_breaks_keep_blank_rows_and_never_move_punctuation_across_them() {
    let runs = parse_inline("<br>甲<br><br>，乙<br>");
    let expected = vec!["", "甲", "", "，乙", ""];
    for style in [
        TextStyle::Body,
        TextStyle::Ai {
            kind: 0,
            standalone: false,
        },
    ] {
        let lines = wrap_runs(&runs, style, 900.0);
        assert_eq!(
            lines
                .iter()
                .map(|runs| plain_text(runs))
                .collect::<Vec<_>>(),
            expected
        );
        for wrapped in [
            crate::ui::math_runs::wrap_mapped(&runs, style, 900.0),
            crate::ui::math_runs::wrap_cell_mapped(&runs, style, 900.0),
        ] {
            assert_eq!(
                wrapped
                    .iter()
                    .map(|(runs, _)| plain_text(runs))
                    .collect::<Vec<_>>(),
                expected
            );
            assert_eq!(
                wrapped.iter().map(|(_, start)| *start).collect::<Vec<_>>(),
                vec![0, 1, 3, 4, 7]
            );
        }
    }
    let source = "\n甲\n\n乙\n";
    assert_eq!(
        wrap_source(source, TextStyle::Body, 900.0)
            .iter()
            .map(|runs| plain_text(runs))
            .collect::<Vec<_>>(),
        vec!["", "甲", "", "乙", ""]
    );
}

#[test]
fn narrow_wrapping_keeps_explicit_breaks_separate_from_soft_wraps() {
    let runs = parse_inline("甲乙丙<br>，丁戊己<br><br>末尾");
    for style in [
        TextStyle::Body,
        TextStyle::Ai {
            kind: 0,
            standalone: false,
        },
    ] {
        let lines = crate::ui::math_runs::wrap_mapped(&runs, style, 30.0);
        let second_segment = lines.iter().position(|(_, start)| *start == 4).unwrap();
        assert!(second_segment > 0);
        assert!(plain_text(&lines[second_segment].0).starts_with('，'));
        assert_eq!(
            lines[..second_segment]
                .iter()
                .map(|(runs, _)| plain_text(runs))
                .collect::<String>(),
            "甲乙丙"
        );
        let blank = lines.iter().find(|(_, start)| *start == 9).unwrap();
        assert_eq!(plain_text(&blank.0), "");
        assert_eq!(
            lines
                .iter()
                .map(|(runs, _)| plain_text(runs))
                .collect::<String>(),
            "甲乙丙，丁戊己末尾"
        );
    }
}

#[test]
fn wiki_links_markers_and_progress_keep_compatible_spans() {
    let wiki_source = "[[target|alias]]";
    let wiki = parse_inline_spans(wiki_source);
    assert_eq!(wiki.len(), 1);
    assert_eq!(wiki[0].run.text, "alias");
    assert_eq!(wiki[0].run.emphasis.base(), Emphasis::Link);
    assert_eq!((wiki[0].start, wiki[0].end), (0, wiki_source.len()));
    assert_eq!(&wiki_source[wiki[0].source.clone()], "alias");
    assert_eq!(scan_links(wiki_source)[0].target, "target");

    let marker = format!(
        "{}block_12345678-1234-4234-8234-123456789abc{}",
        mochi_blocks::model::BLOCK_MARKER_PREFIX,
        mochi_blocks::model::BLOCK_MARKER_SUFFIX
    );
    let marked_source = format!("left {marker} right");
    let marked = parse_inline_spans(&marked_source);
    assert_eq!(
        plain_text(
            &marked
                .iter()
                .map(|span| span.run.clone())
                .collect::<Vec<_>>()
        ),
        "left  right"
    );
    assert_eq!(&marked_source[marked[0].source.clone()], "left ");
    assert_eq!(&marked_source[marked[1].source.clone()], " right");

    let progress_source = crate::ui::document_progress::markdown(42);
    let progress = parse_inline_spans(&progress_source);
    assert_eq!(progress.len(), 1);
    assert_eq!(progress[0].run.text, "42%");
    assert!(matches!(progress[0].run.emphasis, Emphasis::Progress(_)));
    assert_eq!(progress[0].source, 0..progress_source.len());
}

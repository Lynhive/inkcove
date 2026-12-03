//! Raw and wrapped document line layout, source ranges, and code tokens.
use super::*;

/// 活动的 Markdown 源码能在一行内放下时，保持渲染块的范围不变。
/// 多行源码刻意不加约束：藏字或压字，比让一次真正扩大的编辑
/// 撑高它的块更糟。
pub(super) fn stabilize_single_line_source_block(
    layout: &mut Layout,
    stable: &Layout,
    active: usize,
) {
    let source_lines: Vec<usize> = layout
        .lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            (line.block == active && line.source.is_some()).then_some(index)
        })
        .collect();
    if source_lines.len() != 1 {
        return;
    }

    let next_y = |layout: &Layout| {
        layout
            .lines
            .iter()
            .filter(|line| line.block > active)
            .map(|line| line.y)
            .min_by(f32::total_cmp)
            .unwrap_or(layout.height)
    };
    let delta = next_y(stable) - next_y(layout);
    if delta.abs() < 0.01 {
        return;
    }
    let line = &mut layout.lines[source_lines[0]];
    // 光标所在行绝不能缩成不可命中的细条。delta 为负说明源码
    // 真的需要更多空间，因此保留其高度。
    if line.height + delta < TextStyle::Document.line_height() * 0.75 {
        return;
    }
    line.height += delta;
    let source_y = line.y;
    for later in layout.lines.iter_mut().filter(|line| line.block > active) {
        later.y += delta;
    }
    for heading in layout
        .headings
        .iter_mut()
        .filter(|heading| heading.y > source_y)
    {
        heading.y += delta;
    }
    layout.height += delta;
}

/// 活动块：源码逐行原样排版。每个视觉行带精确的字节范围。
pub(super) fn push_raw(
    out: &mut Vec<LaidOutLine>,
    rb: &RangedBlock,
    bi: usize,
    source: &str,
    width: f32,
    mut y: f32,
) -> f32 {
    let (style, x, decoration) = match &rb.block {
        Block::Heading { level: 1, .. } => (TextStyle::Heading1, 0.0, Decoration::None),
        Block::Heading { level: 2, .. } => (TextStyle::Heading2, 0.0, Decoration::None),
        Block::Heading { level: 3, .. } => (TextStyle::Heading3, 0.0, Decoration::None),
        Block::Heading { level: 4, .. } => (TextStyle::Heading4, 0.0, Decoration::None),
        Block::Heading { level: 5, .. } => (TextStyle::Heading5, 0.0, Decoration::None),
        Block::Heading { .. } => (TextStyle::Heading6, 0.0, Decoration::None),
        Block::Code { .. } => (
            TextStyle::DocumentMono,
            code_pad_x(),
            Decoration::CodeBackground { line_number: None },
        ),
        Block::Quote { depth, .. } => (
            TextStyle::Document,
            *depth as f32 * (quote_bar() + quote_indent()),
            Decoration::QuoteBar { depth: *depth },
        ),
        Block::Callout { quote_depth, .. } => (
            TextStyle::Document,
            *quote_depth as f32 * (quote_bar() + quote_indent()),
            Decoration::QuoteBar {
                depth: *quote_depth,
            },
        ),
        _ => (TextStyle::Document, 0.0, Decoration::None),
    };
    let text = source.get(rb.start..rb.end).unwrap_or("");
    // 活动的代码块：围栏行也露出来，整体仍套在卡片里（头部留空，语言名就在围栏行上）
    let is_code = matches!(rb.block, Block::Code { .. });
    let (lang, colored) = match &rb.block {
        Block::Code { lang, .. } => {
            let raw_lines: Vec<String> = text
                .split('\n')
                .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
                .collect();
            let last_idx = raw_lines.len().saturating_sub(1);
            let has_open_fence = raw_lines
                .first()
                .is_some_and(|l| fence_open(l.trim_start()).is_some());
            let has_close_fence = raw_lines.len() > 1
                && raw_lines.last().is_some_and(|l| {
                    l.trim_start().starts_with("```") || l.trim_start().starts_with("~~~")
                });
            let body_start = usize::from(has_open_fence);
            let body_end = if has_close_fence {
                last_idx
            } else {
                raw_lines.len()
            };
            let body_spans = highlight::highlight(lang, &raw_lines[body_start..body_end]);
            let mut spans = Vec::with_capacity(raw_lines.len());
            if has_open_fence {
                spans.push(vec![highlight::Span {
                    start: 0,
                    end: raw_lines[0].len(),
                    kind: highlight::Token::Meta,
                }]);
            }
            spans.extend(body_spans);
            if has_close_fence {
                spans.push(vec![highlight::Span {
                    start: 0,
                    end: raw_lines[last_idx].len(),
                    kind: highlight::Token::Meta,
                }]);
            }
            (lang.clone(), spans)
        }
        _ => (String::new(), Vec::new()),
    };
    let mermaid_lang = lang.clone();
    if is_code {
        let n = text.split('\n').count();
        y += code_margin();
        out.push(LaidOutLine {
            table_cells: Vec::new(),
            inline_images: Vec::new(),
            runs: vec![Run::plain(lang)],
            style: TextStyle::Caption,
            x: 0.0,
            y,
            height: code_header_height(),
            decoration: Decoration::CodeHeader {
                body_lines: n,
                collapsed: false,
            },
            block: bi,
            source: None,
            visible_start: usize::MAX,
            tokens: Vec::new(),
        });
        y += code_header_height() + code_pad_y();
    }
    let code_line_count = text.split('\n').count();
    let line_number_width = code_line_number_width(code_line_count);
    let show_line_numbers = crate::ui::editor_preferences::current().code_show_line_numbers;
    let code_width = (width - code_pad_x() * 2.0 - line_number_width).max(1.0);
    let code_header_index = is_code.then(|| out.len() - 1);
    let mut code_visual_lines = 0usize;
    let mut offset = rb.start;
    for (i, para) in text.split('\n').enumerate() {
        if i > 0 {
            offset += 1;
        }
        let source_len = para.len();
        let para = para.strip_suffix('\r').unwrap_or(para);
        // 代码也遵循用户的换行偏好；源码范围和高亮范围都按视觉行拆分。
        let wrapped = if is_code {
            if crate::ui::editor_preferences::current().code_wrap {
                text::wrap_source(para, style, code_width)
            } else {
                vec![vec![Run::plain(para)]]
            }
        } else {
            text::wrap_source(para, style, (width - x).max(40.0))
        };
        let mut local = 0usize;
        for (visual, line_runs) in wrapped.into_iter().enumerate() {
            let len: usize = line_runs.iter().map(|r| r.text.len()).sum();
            out.push(LaidOutLine {
                table_cells: Vec::new(),
                inline_images: Vec::new(),
                runs: line_runs,
                style,
                x: if is_code { x + line_number_width } else { x },
                y,
                height: style.line_height(),
                decoration: if is_code {
                    Decoration::CodeBackground {
                        line_number: (visual == 0 && show_line_numbers).then_some(i + 1),
                    }
                } else {
                    decoration
                },
                block: bi,
                source: Some((offset + local, offset + local + len)),
                visible_start: 0,
                tokens: if is_code {
                    code_tokens_in_range(
                        colored.get(i).map(Vec::as_slice).unwrap_or_default(),
                        local,
                        local + len,
                    )
                } else {
                    Vec::new()
                },
            });
            local += len;
            y += style.line_height();
            code_visual_lines += usize::from(is_code);
        }
        offset += source_len;
    }
    if is_code {
        if let Some(header) = code_header_index.and_then(|index| out.get_mut(index)) {
            header.decoration = Decoration::CodeHeader {
                body_lines: code_visual_lines,
                collapsed: false,
            };
        }
        y += code_pad_y() + code_scrollbar_height() + 1.0;
        if let Block::Code { lines: body, .. } = &rb.block {
            if crate::ui::mermaid::is_mermaid(&mermaid_lang) {
                let mmd_src = body.join("\n");
                let mmd_h = crate::ui::mermaid::diagram_height(&mmd_src, width);
                y += 8.0;
                out.push(LaidOutLine {
                    table_cells: Vec::new(),
                    inline_images: Vec::new(),
                    runs: vec![Run::plain(mmd_src)],
                    style: TextStyle::Caption,
                    x: 0.0,
                    y,
                    height: mmd_h,
                    decoration: Decoration::Mermaid,
                    block: bi,
                    source: None,
                    visible_start: usize::MAX,
                    tokens: Vec::new(),
                });
                y += mmd_h;
            }
        }
        y += code_margin();
    }
    y
}

#[allow(clippy::too_many_arguments)]
pub(super) fn push_wrapped_cached(
    out: &mut Vec<LaidOutLine>,
    text: &str,
    style: TextStyle,
    x: f32,
    width: f32,
    mut y: f32,
    decoration: Decoration,
    block: usize,
    cache: &mut Option<&mut LayoutCache>,
    references: &text::ReferenceContext,
    images: ImageSizer,
    source_origin: usize,
) -> f32 {
    // Image dimensions may become available after the text cache was filled.
    // Rebuild those few lines against the current resolver on every reflow.
    if (text.contains("![") || text.contains('<'))
        && !text::inline_images_with_references(text, references).is_empty()
    {
        for line in wrap_inline_images(
            text,
            style,
            width,
            images,
            references,
            source_origin,
            false,
            false,
        ) {
            let height = line.height;
            out.push(LaidOutLine {
                table_cells: Vec::new(),
                inline_images: line.inline_images,
                runs: line.runs,
                style,
                x,
                y,
                height,
                decoration,
                block,
                source: None,
                visible_start: line.visible_start,
                tokens: Vec::new(),
            });
            y += height;
        }
        return y;
    }
    let wrapped = if let Some(cache) = cache.as_deref_mut() {
        cache.wrapped(text, style, width)
    } else {
        let runs = text::parse_inline_with_references(text, references);
        crate::ui::math_runs::wrap_mapped(&runs, style, width)
            .into_iter()
            .map(|(runs, visible_start)| WrappedLine {
                height: text::runs_height(&runs, style),
                runs,
                visible_start,
            })
            .collect()
    };
    for mut line in wrapped {
        if let Some((last, prefix)) = line.runs.split_last_mut() {
            if matches!(last.emphasis, Emphasis::Progress(_)) {
                let remaining = width - text::measure_runs(prefix, style);
                last.emphasis = Emphasis::Progress(remaining.round() as u16);
            }
        }
        out.push(LaidOutLine {
            table_cells: Vec::new(),
            inline_images: Vec::new(),
            runs: line.runs,
            style,
            x,
            y,
            height: line.height,
            decoration,
            block,
            source: None,
            visible_start: line.visible_start,
            tokens: Vec::new(),
        });
        y += line.height;
    }
    y
}

pub(super) fn inline_source_origin(source: &str, block: &RangedBlock, body: &str) -> usize {
    block.start
        + source
            .get(block.start..block.end)
            .and_then(|raw| raw.find(body))
            .unwrap_or(0)
}

/// 将原始代码行的着色范围裁到一个视觉续行，并把字节下标改成续行内坐标。
pub(super) fn code_tokens_in_range(
    tokens: &[highlight::Span],
    start: usize,
    end: usize,
) -> Vec<highlight::Span> {
    tokens
        .iter()
        .filter_map(|token| {
            let left = token.start.max(start);
            let right = token.end.min(end);
            (left < right).then(|| highlight::Span {
                start: left - start,
                end: right - start,
                kind: token.kind,
            })
        })
        .collect()
}

#[cfg(test)]
mod code_token_tests {
    use super::*;

    #[test]
    fn wrapped_code_tokens_skip_ranges_before_and_after_the_visual_line() {
        let tokens = [
            highlight::Span {
                start: 0,
                end: 3,
                kind: highlight::Token::Keyword,
            },
            highlight::Span {
                start: 6,
                end: 12,
                kind: highlight::Token::String,
            },
            highlight::Span {
                start: 20,
                end: 24,
                kind: highlight::Token::Comment,
            },
        ];
        assert_eq!(
            code_tokens_in_range(&tokens, 8, 16),
            vec![highlight::Span {
                start: 0,
                end: 4,
                kind: highlight::Token::String
            },]
        );
        assert!(code_tokens_in_range(&tokens, 12, 20).is_empty());
    }
}

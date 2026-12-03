//! 解析文档行和内容块，并识别表格、代码块及文档头部。
use super::*;
use mochi_core::markdown_lite::{
    frontmatter_boundary, is_code_fence_close, parse_code_fence_open, setext_underline_level,
    CodeFence, FrontmatterBoundary, FrontmatterPolicy,
};

/// 把 Markdown 源码切成带范围的块。编辑器要知道每个块对应源码的哪一段。
pub fn parse_ranged(source: &str) -> Parsed {
    #[cfg(test)]
    PARSE_CALLS.with(|calls| calls.set(calls.get() + 1));
    // 每行的起点字节。`lines()` 会吃掉 `\r`，范围按不含 `\r` 的内容算
    let references = mochi_core::markdown_scan::parse_reference_definitions(source);
    let reference_context = text::ReferenceContext::from_definitions(references.definitions);
    let visible_source: &str = &references.masked_source;
    let mut starts = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    let mut pos = 0;
    for raw in visible_source.split_inclusive('\n') {
        starts.push(pos);
        let content = raw.strip_suffix('\n').unwrap_or(raw);
        let content = content.strip_suffix('\r').unwrap_or(content);
        lines.push(content);
        pos += raw.len();
    }
    // 以换行结尾的文档还有一个空的末行，光标能停在那里
    if source.is_empty() || source.ends_with('\n') {
        starts.push(source.len());
        lines.push("");
    }
    let body = match frontmatter_boundary(
        source,
        FrontmatterPolicy {
            closing: &["---"],
            trim_opening_end: true,
            trim_closing_end: true,
            require_opening_newline: false,
            ..FrontmatterPolicy::markdown()
        },
    ) {
        FrontmatterBoundary::Closed { line_count, .. } => lines.get(line_count..).unwrap_or(&[]),
        FrontmatterBoundary::Absent | FrontmatterBoundary::Unclosed { .. } => lines.as_slice(),
    };
    let body = &body[body
        .iter()
        .take_while(|line| crate::ui::block_markers::standalone(line))
        .count()..];
    let skipped = lines.len() - body.len();
    let body_start = starts.get(skipped).copied().unwrap_or(source.len());
    let mut ordinals = Vec::new();
    let mut blocks: Vec<RangedBlock> = parse_lines(
        source,
        body,
        &starts[skipped..],
        &mut ordinals,
        &reference_context,
    )
    .into_iter()
    .map(|(block, first, count)| {
        let first = first + skipped;
        let last = first + count.max(1) - 1;
        RangedBlock {
            block,
            start: starts[first],
            end: starts[last] + lines[last].len(),
        }
    })
    .collect();
    let code_metadata = blocks
        .iter()
        .filter(|b| matches!(b.block, Block::Code { .. }))
        .map(|b| crate::ui::code_blocks::metadata(source, b.start).0)
        .filter(|r| !r.is_empty())
        .collect::<Vec<_>>();
    let mut metadata_index = 0;
    blocks.retain(|block| {
        while code_metadata
            .get(metadata_index)
            .is_some_and(|range| range.end <= block.start)
        {
            metadata_index += 1;
        }
        !code_metadata
            .get(metadata_index)
            .is_some_and(|range| range.contains(&block.start))
    });
    crate::ui::containers::project(source, &mut blocks);
    if blocks.is_empty() {
        blocks.push(RangedBlock {
            block: Block::Blank,
            start: body_start,
            end: body_start,
        });
    }
    Parsed {
        blocks,
        body_start,
        references: reference_context,
    }
}

/// 逐行切块，返回 (块, 首行下标, 行数) 供编辑器按行号反推源码范围。
pub fn fence_open(line: &str) -> Option<(char, usize, &str)> {
    let fence = parse_code_fence_open(line)?;
    Some((fence.marker, fence.length, line[fence.length..].trim()))
}

fn fence_close(line: &str, marker: char, count: usize) -> bool {
    is_code_fence_close(
        line.trim(),
        CodeFence {
            marker,
            length: count,
        },
    )
}

fn parse_lines(
    source: &str,
    lines: &[&str],
    starts: &[usize],
    ordinals: &mut Vec<usize>,
    references: &text::ReferenceContext,
) -> Vec<(Block, usize, usize)> {
    let mut blocks = Vec::new();
    let comments = mochi_core::markdown_scan::html_comment_ranges(source);
    let html_tables = super::html_blocks::table_ranges(source);
    let mut callouts: Vec<(usize, CalloutKind)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i];
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        let first = i;
        let (quote_depth, quote_prefix) = super::callouts::quote_prefix(raw);
        if quote_depth == 0 {
            callouts.clear();
        } else {
            callouts.retain(|(depth, _)| *depth <= quote_depth);
        }
        // Definition lines retain their exact byte slots but create no visible block.
        if raw.trim().is_empty()
            && source
                .get(starts[i]..starts[i] + raw.len())
                .is_some_and(|original| !original.trim().is_empty())
        {
            i += 1;
            continue;
        }

        if crate::ui::block_markers::standalone(trimmed) {
            i += 1;
            continue;
        }

        // Mochi 表格样式与未来版本的扩展元数据注释：当前版本不认识的扩展默认静默忽略不渲染，
        // 源码中完整保留；已知的 `mochi-table` / `mochi-ext` 由后续块排版按偏移定向解析。
        if mochi_core::table_style::is_ignorable_extension_comment_line(trimmed) {
            i += 1;
            continue;
        }
        if mochi_core::table_style::is_multiline_extension_open(trimmed) {
            if let Some(rel_end) = lines[i + 1..].iter().position(|l| l.contains("-->")) {
                i = i + 1 + rel_end + 1;
                continue;
            }
        }

        // Mochi code/highlight comments are interpreted by the metadata and
        // container passes after block parsing. Keep them available to those
        // passes before applying ordinary HTML comment projection.
        let mut text_count = 1;
        if !super::html_blocks::is_mochi_metadata(trimmed) {
            if let Some((last, hidden)) =
                super::html_blocks::comment_block(source, lines, starts, i, &comments)
            {
                if hidden {
                    i = last + 1;
                    continue;
                }
                text_count = last - first + 1;
            }
        }
        let text_end = starts[i + text_count - 1] + lines[i + text_count - 1].len();
        let text_raw = &source[starts[i]..text_end];

        // TipTap/Electron 可能把表格持久化成 HTML。这里接受这种形式，
        // 打开旧的 Electron 笔记时就不会露出原始标签。
        if trimmed
            .get(..6)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("<table"))
        {
            let tag_start = starts[i] + raw.len() - raw.trim_start().len();
            let table = html_tables
                .get(html_tables.partition_point(|range| range.start < tag_start))
                .filter(|range| range.start == tag_start)
                .filter(|range| {
                    let last = starts
                        .partition_point(|start| *start < range.end)
                        .saturating_sub(1);
                    source[range.end..starts[last] + lines[last].len()]
                        .trim()
                        .is_empty()
                });
            if let Some(table) = table {
                let last = starts
                    .partition_point(|start| *start < table.end)
                    .saturating_sub(1);
                i = last + 1;
            }
            if let Some((rows, header)) =
                table.and_then(|table| parse_html_table(&source[table.clone()]))
            {
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                blocks.push((
                    Block::Table {
                        rows,
                        header,
                        alignments: vec![crate::ui::draw::Align::Leading; cols],
                    },
                    first,
                    i - first,
                ));
                ordinals.clear();
                continue;
            }
            i = first;
        }

        if let Some((source, view_id)) = (text_count == 1)
            .then(|| parse_linked_base_single_line(trimmed))
            .flatten()
        {
            blocks.push((Block::LinkedBase { source, view_id }, first, 1));
            ordinals.clear();
            i += 1;
            continue;
        }
        if text_count == 1 && trimmed.starts_with(":::mochi-base") && i + 1 < lines.len() {
            let mut end = i + 1;
            while end < lines.len() && lines[end].trim() != ":::" {
                end += 1;
            }
            if end < lines.len() {
                let body = lines[i..=end].join("\n");
                if let Some((source, view_id)) = parse_linked_base_block(&body) {
                    i = end + 1;
                    blocks.push((Block::LinkedBase { source, view_id }, first, i - first));
                    ordinals.clear();
                    continue;
                }
            }
        }

        // 围栏代码块必须有闭合围栏。未闭合的 Markdown 不是一个可编辑的
        // CodeBlock：若把它吞到文件末尾，用户在卡片下方插行也会继续落进代码。
        // 所见即所得的输入规则会在 Enter 时补上闭合围栏，见 editor_blocks；
        // 这里因此只负责忠实渲染已经结构完整的源码。
        if i + 1 < lines.len() {
            if let Some((marker, count, lang)) = fence_open(trimmed) {
                let lang = lang.trim().to_owned();
                let mut body = Vec::new();
                let mut end = i + 1;
                while end < lines.len() && !fence_close(lines[end], marker, count) {
                    body.push(lines[end].to_owned());
                    end += 1;
                }
                if end < lines.len() {
                    // 吃掉闭合围栏；未闭合时回落到普通段落，绝不吞后文。
                    i = end + 1;
                    let joined = body.join("\n");
                    let is_gen_ui = crate::ui::generative_ui::is_generative_fence(&lang, &joined)
                        && crate::ui::generative_ui::is_spec_ready(&joined);
                    let is_html_interactive = (lang.eq_ignore_ascii_case("mochi-interactive")
                        || lang.eq_ignore_ascii_case("html"))
                        && (lang.eq_ignore_ascii_case("mochi-interactive")
                            || crate::ui::interactive::is_interactive_source(&joined))
                        && mochi_core::ai::rich_response::embed_complete(&joined);
                    let interactive = (is_gen_ui || is_html_interactive).then_some(joined);
                    let block = interactive
                        .map(Block::Interactive)
                        .unwrap_or_else(|| Block::Code { lang, lines: body });
                    blocks.push((block, first, i - first));
                    ordinals.clear();
                    continue;
                }
            }
        }

        if trimmed.is_empty() {
            // 表格后的第一道空白行是 Markdown 的段落分隔。后面还有
            // 一行时，它不再额外占一个编辑行；真正的空段落仍保留精确范围。
            let table_separator = blocks.last().is_some_and(|(block, start, count)| {
                matches!(block, Block::Table { .. }) && *start + *count == i
            });
            if table_separator && i + 1 < lines.len() {
                i += 1;
                continue;
            }
            blocks.push((Block::Blank, first, 1));
            ordinals.clear();
            i += 1;
            continue;
        }

        if let Some((label, body_start)) = crate::ui::text::footnotes::definition(text_raw) {
            blocks.push((
                Block::FootnoteDefinition {
                    label: label.to_owned(),
                    text: text_raw[body_start..].to_owned(),
                },
                first,
                text_count,
            ));
            ordinals.clear();
            i += text_count;
            continue;
        }

        // 独占段落的 $$ / \[ \]；未闭合围栏保持普通文本，不吞掉后文。
        let math_delimiter = if trimmed.starts_with("$$") {
            Some(("$$", "$$"))
        } else if trimmed.starts_with("\\[") {
            Some(("\\[", "\\]"))
        } else {
            None
        };
        if let Some((open, close)) = math_delimiter.filter(|_| text_count == 1) {
            let rest = &trimmed[open.len()..];
            if let Some(body) = rest.strip_suffix(close) {
                blocks.push((Block::Math(body.trim().to_owned()), first, 1));
                i += 1;
                continue;
            }
            if rest.trim().is_empty() {
                if let Some(end) = lines[i + 1..].iter().position(|l| l.trim() == close) {
                    let end = i + 1 + end;
                    blocks.push((
                        Block::Math(lines[i + 1..end].join("\n")),
                        first,
                        end - i + 1,
                    ));
                    i = end + 1;
                    ordinals.clear();
                    continue;
                }
            }
        }

        if text_count == 1 && !raw.starts_with("    ") && !raw.starts_with('\t') {
            if let Some(reference) = crate::ui::object_link::ObjectLink::parse(trimmed) {
                // 保留旧版 AI 卡片的预览行为，同时共用普通文本的展示样式。
                if mochi_core::ai::locator::Locator::parse(trimmed).is_none()
                    || reference.text_style
                {
                    blocks.push((Block::ObjectReference(reference), first, 1));
                    i += 1;
                    ordinals.clear();
                    continue;
                }
            }
            if let Some(locator) = mochi_core::ai::locator::Locator::parse(trimmed) {
                blocks.push((Block::AiLocator(locator), first, 1));
                i += 1;
                ordinals.clear();
                continue;
            }
        }
        // 分隔线：--- / *** / ___
        if let Some((align, level, text)) = (text_count == 1)
            .then(|| crate::ui::styles::aligned(trimmed))
            .flatten()
        {
            blocks.push((Block::Aligned { align, level, text }, first, 1));
            i += 1;
            continue;
        }
        if text_count == 1 && (is_divider(trimmed) || super::html_blocks::is_hr(trimmed)) {
            blocks.push((Block::Divider, first, 1));
            i += 1;
            continue;
        }

        // 编辑器和索引用同一组缩进、分隔符与历史级别规则。
        if let Some(heading) = mochi_core::markdown_lite::parse_atx_heading(text_raw) {
            blocks.push((
                Block::Heading {
                    level: heading.level as u8,
                    text: heading.text.to_owned(),
                },
                first,
                text_count,
            ));
            ordinals.clear();
            i += text_count;
            continue;
        }

        if quote_depth > 0 {
            let body = text_raw[quote_prefix..].trim();
            let block =
                if let Some((kind, text, fold, label)) = super::callouts::callout_header(body) {
                    callouts.retain(|(depth, _)| *depth < quote_depth);
                    callouts.push((quote_depth, kind));
                    Block::Callout {
                        kind,
                        text,
                        depth: quote_depth,
                        quote_depth,
                        header: true,
                        fold,
                        label,
                    }
                } else if let Some(&(depth, kind)) = callouts.last() {
                    Block::Callout {
                        kind,
                        text: body.to_owned(),
                        depth,
                        quote_depth,
                        header: false,
                        fold: None,
                        label: String::new(),
                    }
                } else {
                    Block::Quote {
                        depth: quote_depth,
                        text: body.to_owned(),
                    }
                };
            blocks.push((block, first, text_count));
            ordinals.clear();
            i += text_count;
            continue;
        }

        let depth = indent_depth(line);
        if let Some(item) = parse_list_item(text_raw.trim_start(), depth, ordinals) {
            blocks.push((item, first, text_count));
            i += text_count;
            continue;
        }

        // 表格：本行有管道，下一行是分隔行 `| --- | :-: |`
        if text_count == 1 && !pipe_delimiters(trimmed).is_empty() && i + 1 < lines.len() {
            if let Some(mut alignments) = parse_table_separator(lines[i + 1].trim()) {
                let mut rows = vec![split_table_row(trimmed)];
                i += 2;
                while i < lines.len()
                    && !lines[i].trim().is_empty()
                    && !pipe_delimiters(lines[i]).is_empty()
                    && super::html_blocks::comment_block(source, lines, starts, i, &comments)
                        .is_none()
                {
                    rows.push(split_table_row(lines[i].trim()));
                    i += 1;
                }
                let cols = rows
                    .iter()
                    .map(Vec::len)
                    .max()
                    .unwrap_or(0)
                    .max(alignments.len());
                for r in &mut rows {
                    r.resize(cols, String::new());
                }
                alignments.resize(cols, crate::ui::draw::Align::Leading);
                blocks.push((
                    Block::Table {
                        rows,
                        header: true,
                        alignments,
                    },
                    first,
                    i - first,
                ));
                ordinals.clear();
                continue;
            }
        }

        // 独占一行的图片（HTML `<img>`、Obsidian `![[img.png|400]]` 或标准 Markdown `![alt](<my pic.png>)`）
        if let Some((alt, src, width, count)) =
            super::html_blocks::image(lines, i).filter(|(_, _, _, count)| *count >= text_count)
        {
            blocks.push((Block::Image { alt, src, width }, first, count));
            ordinals.clear();
            i += count;
            continue;
        }
        if let Some((alt, src, width)) = (text_count == 1)
            .then(|| {
                crate::ui::editor_images::wiki(trimmed).or_else(|| {
                    text::standalone_image_with_references(trimmed, references)
                        .map(|image| (image.alt, image.src, image.width))
                })
            })
            .flatten()
        {
            blocks.push((Block::Image { alt, src, width }, first, 1));
            ordinals.clear();
            i += 1;
            continue;
        }

        if text_count == 1 && i + 1 < lines.len() {
            if let Some(level) = setext_underline_level(lines[i + 1]) {
                if mochi_core::markdown_lite::setext_title_candidate(raw) {
                    let title = mochi_core::markdown_lite::trim_up_to_three_spaces(raw)
                        .trim()
                        .to_owned();
                    blocks.push((
                        Block::Heading {
                            level: level as u8,
                            text: title,
                        },
                        first,
                        2,
                    ));
                    ordinals.clear();
                    i += 2;
                    continue;
                }
            }
        }

        ordinals.clear();
        // `trimmed` 只用于识别 Markdown 结构；段落正文必须保留原始空格。
        // 否则光标停在行尾输入一个空格时，解析和映射都会把它裁掉，直到下一个
        // 非空白字符出现才突然显示出来。
        blocks.push((Block::Paragraph(text_raw.to_owned()), first, text_count));
        i += text_count;
    }
    blocks
}

/// `| --- | :---: | ---: |`（首尾管道可省）。每格是若干个 `-`（GFM 允许一个，如 `:-:`），
/// 可带冒号对齐标记。
fn parse_table_separator(line: &str) -> Option<Vec<crate::ui::draw::Align>> {
    let cells = split_table_row(line);
    if cells.is_empty() {
        return None;
    }
    cells
        .into_iter()
        .map(|cell| {
            let cell = cell.trim();
            let left = cell.starts_with(':');
            let right = cell.ends_with(':');
            let core = cell.strip_prefix(':').unwrap_or(cell);
            let core = core.strip_suffix(':').unwrap_or(core);
            (!core.is_empty() && core.bytes().all(|ch| ch == b'-')).then_some(match (left, right) {
                (true, true) => crate::ui::draw::Align::Center,
                (false, true) => crate::ui::draw::Align::Trailing,
                _ => crate::ui::draw::Align::Leading,
            })
        })
        .collect()
}

pub(crate) fn inline_comment_spans(text: &str) -> Vec<std::ops::Range<usize>> {
    if text.contains("<!--") {
        mochi_core::markdown_scan::html_comment_ranges(text)
    } else {
        Vec::new()
    }
}

pub(crate) fn inline_code_spans(text: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    let comments = inline_comment_spans(text);
    let mut comment_index = 0;
    let mut runs = Vec::<(usize, usize, usize, bool)>::new();
    let mut i = 0usize;
    let mut slashes = 0usize;
    while i < bytes.len() {
        while comments
            .get(comment_index)
            .is_some_and(|range| i >= range.end)
        {
            comment_index += 1;
        }
        if comments
            .get(comment_index)
            .is_some_and(|range| range.start <= i && i < range.end)
        {
            i = comments[comment_index].end;
            slashes = 0;
            continue;
        }
        if bytes[i] == b'\\' {
            slashes += 1;
            i += 1;
        } else if bytes[i] == b'`' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            runs.push((start, i, i - start, slashes % 2 == 1));
            slashes = 0;
        } else {
            slashes = 0;
            i += 1;
        }
    }
    if runs.is_empty() {
        return Vec::new();
    }

    let mut has_later_match = vec![false; runs.len()];
    let mut later_lengths = std::collections::HashSet::new();
    for index in (0..runs.len()).rev() {
        has_later_match[index] = later_lengths.contains(&runs[index].2);
        later_lengths.insert(runs[index].2);
    }

    let mut spans = Vec::new();
    let mut opener: Option<(usize, usize)> = None;
    for (index, &(start, end, count, escaped)) in runs.iter().enumerate() {
        if let Some((open_end, open_count)) = opener {
            if count == open_count {
                spans.push(open_end..start);
                opener = None;
            }
        } else if !escaped && has_later_match[index] {
            opener = Some((end, count));
        }
    }
    spans
}

fn pipe_delimiters(line: &str) -> Vec<usize> {
    let code_spans = inline_code_spans(line);
    let comment_spans = inline_comment_spans(line);
    let mut code_index = 0;
    let mut comment_index = 0;
    let mut slashes = 0usize;
    let mut pipes = Vec::new();
    for (index, ch) in line.char_indices() {
        while code_spans
            .get(code_index)
            .is_some_and(|span| index >= span.end)
        {
            code_index += 1;
        }
        let in_code = code_spans
            .get(code_index)
            .is_some_and(|span| span.start <= index && index < span.end);
        while comment_spans
            .get(comment_index)
            .is_some_and(|span| index >= span.end)
        {
            comment_index += 1;
        }
        let in_comment = comment_spans
            .get(comment_index)
            .is_some_and(|span| span.start <= index && index < span.end);
        if ch == '|' && !in_code && !in_comment && slashes % 2 == 0 {
            pipes.push(index);
        }
        if ch == '\\' {
            slashes += 1;
        } else {
            slashes = 0;
        }
    }
    pipes
}

/// Source ranges for table cells. Backtick spans and escaped pipes are opaque to the splitter.
pub(crate) fn table_cell_ranges(line: &str) -> Vec<std::ops::Range<usize>> {
    let pipes = pipe_delimiters(line);
    let mut ranges = Vec::with_capacity(pipes.len() + 1);
    let mut start = 0;
    for &pipe in &pipes {
        ranges.push(start..pipe);
        start = pipe + 1;
    }
    ranges.push(start..line.len());

    if pipes
        .first()
        .is_some_and(|&pipe| line[..pipe].trim().is_empty())
    {
        ranges.remove(0);
    }
    if pipes
        .last()
        .is_some_and(|&pipe| line[pipe + 1..].trim().is_empty())
    {
        ranges.pop();
    }

    ranges
        .into_iter()
        .map(|range| {
            let text = &line[range.clone()];
            if text.trim().is_empty() {
                let padding_midpoint = text
                    .char_indices()
                    .nth(text.chars().count() / 2)
                    .map_or(text.len(), |(offset, _)| offset);
                let start = range.start + padding_midpoint;
                return start..start;
            }
            let start = range.start + text.len() - text.trim_start().len();
            let end = range.end - (text.len() - text.trim_end().len());
            start..end.max(start)
        })
        .collect()
}

fn unescape_table_pipes(cell: &str) -> String {
    let code_spans = inline_code_spans(cell);
    let comment_spans = inline_comment_spans(cell);
    let mut code_index = 0;
    let mut comment_index = 0;
    let mut slashes = 0usize;
    let mut out = String::with_capacity(cell.len());
    for (index, ch) in cell.char_indices() {
        while code_spans
            .get(code_index)
            .is_some_and(|span| index >= span.end)
        {
            code_index += 1;
        }
        let in_code = code_spans
            .get(code_index)
            .is_some_and(|span| span.start <= index && index < span.end);
        while comment_spans
            .get(comment_index)
            .is_some_and(|span| index >= span.end)
        {
            comment_index += 1;
        }
        let in_comment = comment_spans
            .get(comment_index)
            .is_some_and(|span| span.start <= index && index < span.end);
        if ch == '|' && !in_code && !in_comment && slashes % 2 == 1 {
            out.pop();
        }
        out.push(ch);
        if ch == '\\' {
            slashes += 1;
        } else {
            slashes = 0;
        }
    }
    out
}

/// Split table source while keeping pipes inside inline code spans and escaped pipes in their cells.
pub(super) fn split_table_row(line: &str) -> Vec<String> {
    table_cell_ranges(line)
        .into_iter()
        .map(|range| unescape_table_pipes(&line[range]).trim().to_owned())
        .collect()
}

fn is_divider(s: &str) -> bool {
    let c = s.chars().next().unwrap_or(' ');
    matches!(c, '-' | '*' | '_') && s.len() >= 3 && s.chars().all(|x| x == c)
}

/// 缩进层级。遵循 CommonMark 常见约定：四个空格或一个 Tab 算一级。
fn indent_depth(line: &str) -> usize {
    let mut spaces = 0;
    for ch in line.chars() {
        match ch {
            ' ' => spaces += 1,
            '\t' => spaces += 4,
            _ => break,
        }
    }
    spaces / 2 // 两个空格一级：实际笔记里两空格缩进比四空格常见得多
}

fn parse_list_item(trimmed: &str, depth: usize, ordinals: &mut Vec<usize>) -> Option<Block> {
    // 优先判断任务列表，因为 `- [ ] x` 同样匹配无序列表前缀
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(bullet) {
            let (marker, text) = if let Some(t) = rest.strip_prefix("[ ] ") {
                ("☐".to_owned(), t)
            } else if let Some(t) = rest
                .strip_prefix("[x] ")
                .or_else(|| rest.strip_prefix("[X] "))
            {
                ("☑".to_owned(), t)
            } else {
                ("•".to_owned(), rest)
            };
            return Some(Block::ListItem {
                marker,
                text: text.trim().to_owned(),
                depth,
            });
        }
    }

    // 有序列表：`1. ` / `1) `
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        let after = &trimmed[digits.len()..];
        if let Some(text) = after
            .strip_prefix(". ")
            .or_else(|| after.strip_prefix(") "))
        {
            // 序号直接沿用源码写法（如手写的 1. 1. 1.），不自动重编号以保持与原文一致
            ordinals.resize(depth + 1, 0);
            ordinals[depth] += 1;
            return Some(Block::ListItem {
                marker: format!("{digits}."),
                text: text.trim().to_owned(),
                depth,
            });
        }
    }
    None
}

fn parse_linked_base_single_line(trimmed: &str) -> Option<(String, Option<String>)> {
    let rest = trimmed.strip_prefix(":::mochi-base")?.trim();
    let inner = rest.strip_suffix(":::")?.trim();
    parse_linked_base_attrs(inner)
}

fn parse_linked_base_block(body: &str) -> Option<(String, Option<String>)> {
    let inner = body
        .trim()
        .strip_prefix(":::mochi-base")?
        .strip_suffix(":::")?
        .trim();
    parse_linked_base_attrs(inner)
}

fn parse_linked_base_attrs(inner: &str) -> Option<(String, Option<String>)> {
    let cleaned = inner.trim().trim_start_matches('{').trim_end_matches('}');
    let mut source = None;
    let mut view_id = None;
    for part in cleaned.split([',', '\n', ';']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((k, v)) = part.split_once(':').or_else(|| part.split_once('=')) {
            let key = k.trim().trim_matches('"').trim_matches('\'');
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if key.eq_ignore_ascii_case("source") && !val.is_empty() {
                source = Some(val.to_string());
            } else if (key.eq_ignore_ascii_case("viewId") || key.eq_ignore_ascii_case("view_id"))
                && !val.is_empty()
            {
                view_id = Some(val.to_string());
            }
        }
    }
    source.map(|s| (s, view_id))
}

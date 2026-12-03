//! Source-preserving Markdown projections shared by the editor and Vault indexes.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use mochi_blocks::model::{code_ranges, mask_ranges, SourceSpan};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceDefinition {
    pub label: String,
    pub destination: String,
    pub title: Option<String>,
    /// Complete source lines occupied by this definition, including their line endings.
    pub range: Range<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct ReferenceDefinitions<'a> {
    pub definitions: HashMap<String, ReferenceDefinition>,
    /// Only definition lines are blanked. UTF-8 byte offsets and CR/LF are unchanged.
    pub masked_source: Cow<'a, str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceLink {
    pub range: Range<usize>,
    pub destination: String,
    pub text: String,
    pub is_image: bool,
}

/// Reference labels ignore surrounding/repeated whitespace and letter case.
pub fn normalize_reference_label(label: &str) -> String {
    let collapsed = label
        .split(|ch: char| matches!(ch, ' ' | '\t' | '\r' | '\n'))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    unicase::UniCase::new(collapsed).to_folded_case()
}

/// Resolves full, collapsed, and shortcut reference links in an already-masked source line.
/// The caller retains the source's code/comment/definition masking policy.
pub fn reference_links(
    line: &str,
    definitions: &HashMap<String, ReferenceDefinition>,
) -> Vec<ReferenceLink> {
    if definitions.is_empty() {
        return Vec::new();
    }
    let bytes = line.as_bytes();
    let closings = delimiter_closings(line);
    let mut links = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes[cursor] != b'[' || escaped_at(line, cursor) {
            cursor += 1;
            continue;
        }
        if bytes.get(cursor + 1) == Some(&b'[') {
            cursor = line[cursor + 2..]
                .find("]]")
                .map_or(bytes.len(), |at| cursor + 2 + at + 2);
            continue;
        }
        let Some(&close) = closings.get(&cursor) else {
            cursor += 1;
            continue;
        };
        if bytes.get(close + 1) == Some(&b'(') {
            if let Some(&end) = closings.get(&(close + 1)) {
                cursor = end + 1;
                continue;
            }
        }
        let text = &line[cursor + 1..close];
        let (label, end) = if bytes.get(close + 1) == Some(&b'[') {
            let Some(&end) = closings.get(&(close + 1)) else {
                cursor = close + 1;
                continue;
            };
            let explicit = &line[close + 2..end];
            (if explicit.is_empty() { text } else { explicit }, end + 1)
        } else {
            (text, close + 1)
        };
        if !label.starts_with('^') {
            if let Some(definition) = definitions.get(&normalize_reference_label(label)) {
                let is_image =
                    cursor > 0 && bytes[cursor - 1] == b'!' && !escaped_at(line, cursor - 1);
                links.push(ReferenceLink {
                    range: if is_image { cursor - 1 } else { cursor }..end,
                    destination: definition.destination.clone(),
                    text: text.trim().to_owned(),
                    is_image,
                });
            }
        }
        cursor = end;
    }
    links
}

fn delimiter_closings(source: &str) -> HashMap<usize, usize> {
    let mut brackets = Vec::new();
    let mut parentheses = Vec::new();
    let mut closings = HashMap::new();
    let mut cursor = 0;
    let bytes = source.as_bytes();
    while cursor < bytes.len() {
        if bytes[cursor] == b'\\' {
            cursor += 2;
            continue;
        }
        let opening = match bytes[cursor] {
            b'[' => {
                brackets.push(cursor);
                None
            }
            b'(' => {
                parentheses.push(cursor);
                None
            }
            b']' => brackets.pop(),
            b')' => parentheses.pop(),
            _ => None,
        };
        if let Some(opening) = opening {
            closings.insert(opening, cursor);
        }
        cursor += 1;
    }
    closings
}

/// Complete generic HTML comments outside Markdown code, complete math blocks,
/// and YAML frontmatter.
///
/// Marker-like `mochi:block` comments retain their existing validation/identity path.
/// An unclosed comment remains visible while the user is editing its source.
pub fn html_comment_ranges(source: &str) -> Vec<Range<usize>> {
    if !source.contains("<!--") {
        return Vec::new();
    }
    html_syntax_ranges(source).0
}

fn html_syntax_ranges(source: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if !source.contains("<!--") && !source.contains("$$") && !source.contains("\\[") {
        return (Vec::new(), Vec::new());
    }
    let mut protected = code_ranges(source);
    if let crate::markdown_lite::FrontmatterBoundary::Closed { end, .. } =
        crate::markdown_lite::frontmatter_boundary(
            source,
            crate::markdown_lite::FrontmatterPolicy::markdown(),
        )
    {
        protected.push(SourceSpan::new(0, end));
    }
    protected.sort_unstable_by_key(|range| (range.start, range.end));

    let quote_closings = html_quote_closings(source);
    let math_blocks = math_block_candidates(source);
    let mut math_index = 0;
    let mut tag_tails = HashMap::new();
    let mut ranges = Vec::new();
    let mut literal_math = Vec::new();
    let mut cursor = 0;
    let mut protected_index = 0;
    let mut next_angle = source.find('<');
    loop {
        while math_blocks
            .get(math_index)
            .is_some_and(|range| range.start < cursor)
        {
            math_index += 1;
        }
        if next_angle.is_some_and(|start| start < cursor) {
            next_angle = source[cursor..].find('<').map(|relative| cursor + relative);
        }
        if let Some(math) = math_blocks
            .get(math_index)
            .filter(|range| range.start <= next_angle.unwrap_or(source.len()))
        {
            math_index += 1;
            while protected_index < protected.len() && protected[protected_index].end <= math.start
            {
                protected_index += 1;
            }
            if !protected
                .get(protected_index)
                .is_some_and(|range| range.start <= math.start)
            {
                literal_math.push(math.clone());
                cursor = math.end;
            }
            continue;
        }
        let Some(start) = next_angle else {
            break;
        };
        while protected_index < protected.len() && protected[protected_index].end <= start {
            protected_index += 1;
        }
        if let Some(range) = protected
            .get(protected_index)
            .filter(|range| range.start <= start)
        {
            cursor = range.end;
            continue;
        }
        if escaped_at(source, start) {
            cursor = start + 1;
            continue;
        }
        if !source[start..].starts_with("<!--") {
            // Only the tag token is skipped, never its body. An incomplete tag
            // protects nothing, so a later visible comment remains discoverable.
            cursor = complete_html_tag_end(source, start, &quote_closings, &mut tag_tails)
                .unwrap_or(start + 1);
            continue;
        }
        let Some(close) = source[start + 4..].find("-->") else {
            break;
        };
        let end = start + 4 + close + 3;
        let body = source[start + 4..end - 3].trim_start();
        let marker = body.strip_prefix("mochi:block").is_some_and(|rest| {
            rest.is_empty() || rest.chars().next().is_some_and(char::is_whitespace)
        });
        if !marker {
            ranges.push(start..end);
        }
        cursor = end;
    }
    (ranges, literal_math)
}

/// Candidates stay independent until the source scan reaches them: an opener
/// inside an earlier comment cannot protect text beyond that comment's close.
fn math_block_candidates(source: &str) -> Vec<Range<usize>> {
    if !source.contains("$$") && !source.contains("\\[") {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut start = 0;
    let mut dollar_closes = Vec::new();
    let mut bracket_closes = Vec::new();
    for raw in source.split_inclusive('\n') {
        let content = raw.strip_suffix('\n').unwrap_or(raw);
        let content = content.strip_suffix('\r').unwrap_or(content);
        let trimmed = content.trim();
        let index = lines.len();
        if trimmed == "$$" {
            dollar_closes.push(index);
        }
        if trimmed == "\\]" {
            bracket_closes.push(index);
        }
        lines.push((start, start + content.len(), trimmed));
        start += raw.len();
    }
    let mut candidates = Vec::new();
    for (index, &(start, end, line)) in lines.iter().enumerate() {
        let (rest, close, closings) = if let Some(rest) = line.strip_prefix("$$") {
            (rest, "$$", &dollar_closes)
        } else if let Some(rest) = line.strip_prefix("\\[") {
            (rest, "\\]", &bracket_closes)
        } else {
            continue;
        };
        if rest.strip_suffix(close).is_some() {
            candidates.push(start..end);
        } else if rest.trim().is_empty() {
            if let Some(&last) = closings.get(closings.partition_point(|close| *close <= index)) {
                candidates.push(start..lines[last].1);
            }
        }
    }
    candidates
}

fn html_quote_closings(source: &str) -> HashMap<usize, usize> {
    let mut closings = HashMap::new();
    let mut single = None;
    let mut double = None;
    for (offset, byte) in source.bytes().enumerate().rev() {
        let next = match byte {
            b'\'' => &mut single,
            b'"' => &mut double,
            _ => continue,
        };
        if let Some(end) = next.replace(offset) {
            closings.insert(offset, end);
        }
    }
    closings
}

/// Quote jumps and memoized attribute tails keep malformed/nested tag attempts linear.
fn complete_html_tag_end(
    source: &str,
    start: usize,
    quote_closings: &HashMap<usize, usize>,
    tails: &mut HashMap<usize, Option<usize>>,
) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut cursor = start + 1;
    let closing = bytes.get(cursor) == Some(&b'/');
    cursor += usize::from(closing);
    if !bytes.get(cursor).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    cursor += 1;
    while bytes
        .get(cursor)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b':' | b'_'))
    {
        cursor += 1;
    }
    if closing {
        cursor = skip_html_whitespace(bytes, cursor);
        return (bytes.get(cursor) == Some(&b'>')).then_some(cursor + 1);
    }
    let mut path = Vec::new();
    let result = loop {
        if let Some(&cached) = tails.get(&cursor) {
            break cached;
        }
        path.push(cursor);
        let tail_start = cursor;
        cursor = skip_html_whitespace(bytes, cursor);
        if bytes.get(cursor) == Some(&b'>') {
            break Some(cursor + 1);
        }
        if bytes.get(cursor..cursor + 2) == Some(b"/>") {
            break Some(cursor + 2);
        }
        if cursor == tail_start {
            break None;
        }
        let name_start = cursor;
        while bytes.get(cursor).is_some_and(|byte| {
            !byte.is_ascii_whitespace()
                && !matches!(byte, b'/' | b'>' | b'=' | b'<' | b'\'' | b'"' | b'`')
        }) {
            cursor += 1;
        }
        if cursor == name_start {
            break None;
        }
        let name_end = cursor;
        cursor = skip_html_whitespace(bytes, cursor);
        if bytes.get(cursor) != Some(&b'=') {
            cursor = name_end;
            continue;
        }
        cursor = skip_html_whitespace(bytes, cursor + 1);
        if matches!(bytes.get(cursor), Some(b'\'' | b'"')) {
            let Some(&end) = quote_closings.get(&cursor) else {
                break None;
            };
            cursor = end + 1;
        } else {
            let value_start = cursor;
            while bytes.get(cursor).is_some_and(|byte| {
                !byte.is_ascii_whitespace()
                    && !matches!(byte, b'>' | b'<' | b'=' | b'\'' | b'"' | b'`')
            }) {
                cursor += 1;
            }
            if cursor == value_start {
                break None;
            }
        }
    };
    for offset in path {
        tails.insert(offset, result);
    }
    result
}

fn skip_html_whitespace(bytes: &[u8], mut cursor: usize) -> usize {
    while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
        cursor += 1;
    }
    cursor
}

/// Blanks comments without changing offsets, line numbers, or literal code examples.
pub fn mask_html_comments(source: &str) -> String {
    mask_ranges(source, to_source_spans(html_comment_ranges(source)))
}

/// Metadata scans ignore Markdown code, complete math blocks, and generic comments.
pub fn mask_code_and_comments(source: &str) -> String {
    let mut ranges = code_ranges(source);
    let (comments, literal_math) = html_syntax_ranges(source);
    ranges.extend(to_source_spans(comments));
    ranges.extend(to_source_spans(literal_math));
    mask_ranges(source, ranges)
}

/// Heading titles retain inline code, while block code, tables, and block HTML stay structural.
pub fn heading_scan_source(source: &str) -> String {
    let visible = mask_html_comments(source);
    let mut ranges = Vec::new();
    let mut block_start = None;
    for (event, range) in Parser::new_ext(&visible, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Table(_)) => block_start = Some(range.start),
            Event::End(TagEnd::CodeBlock | TagEnd::Table) => {
                if let Some(start) = block_start.take() {
                    ranges.push(SourceSpan::new(start, range.end));
                }
            }
            Event::Html(html) if !html.trim_start().starts_with("<!--") => {
                ranges.push(SourceSpan::new(range.start, range.end));
            }
            _ => {}
        }
    }
    mask_ranges(&visible, ranges)
}

/// Parses CommonMark reference definitions, accepting destinations/titles on continuation lines.
/// Code, comments, and leading YAML are never definition sources. First definitions win.
pub fn parse_reference_definitions(source: &str) -> ReferenceDefinitions<'_> {
    if !source.lines().any(definition_line_candidate) {
        return ReferenceDefinitions {
            definitions: HashMap::new(),
            masked_source: Cow::Borrowed(source),
        };
    }
    let mut visible = mask_code_and_comments(source);
    if let crate::markdown_lite::FrontmatterBoundary::Closed { end, .. } =
        crate::markdown_lite::frontmatter_boundary(
            source,
            crate::markdown_lite::FrontmatterPolicy::markdown(),
        )
    {
        visible = mask_ranges(&visible, vec![SourceSpan::new(0, end)]);
    }
    let mut definitions = HashMap::new();
    let mut ranges = Vec::new();
    let mut offset = 0;
    let mut candidates = Vec::new();
    for line in visible.split_inclusive('\n') {
        if definition_line_candidate(line) {
            candidates.push((offset, line.len()));
        }
        offset += line.len();
    }
    // Parse disjoint candidate partitions. Definitions can follow visible paragraph text,
    // and duplicate definitions are all hidden while the first destination wins.
    for (index, &(start, first_line_len)) in candidates.iter().enumerate() {
        let end = candidates
            .get(index + 1)
            .map_or(visible.len(), |&(start, _)| start);
        let parser = Parser::new(&visible[start..end]);
        for (label, definition) in parser.reference_definitions().iter() {
            if definition.span.start >= first_line_len {
                continue;
            }
            let label = normalize_reference_label(label);
            let range = complete_lines(
                source,
                start + definition.span.start..start + definition.span.end,
            );
            ranges.push(SourceSpan::new(range.start, range.end));
            definitions
                .entry(label.clone())
                .or_insert_with(|| ReferenceDefinition {
                    label,
                    destination: definition.dest.to_string(),
                    title: definition.title.as_ref().map(ToString::to_string),
                    range,
                });
        }
    }
    ReferenceDefinitions {
        definitions,
        masked_source: if ranges.is_empty() {
            Cow::Borrowed(source)
        } else {
            Cow::Owned(mask_ranges(source, ranges))
        },
    }
}

fn definition_line_candidate(line: &str) -> bool {
    let line = crate::markdown_lite::trim_up_to_three_spaces(line);
    if !line.starts_with('[') || line.starts_with("[^") {
        return false;
    }
    let mut cursor = 1;
    while let Some(relative) = line[cursor..].find(']') {
        let close = cursor + relative;
        if !escaped_at(line, close) {
            return line.as_bytes().get(close + 1) == Some(&b':');
        }
        cursor = close + 1;
    }
    false
}

fn complete_lines(source: &str, range: Range<usize>) -> Range<usize> {
    let start = source[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let end = if range.end == 0 || source.as_bytes().get(range.end - 1) == Some(&b'\n') {
        range.end
    } else {
        source[range.end..]
            .find('\n')
            .map_or(source.len(), |at| range.end + at + 1)
    };
    start..end
}

fn to_source_spans(ranges: Vec<Range<usize>>) -> Vec<SourceSpan> {
    ranges
        .into_iter()
        .map(|range| SourceSpan::new(range.start, range.end))
        .collect()
}

fn escaped_at(source: &str, at: usize) -> bool {
    source.as_bytes()[..at]
        .iter()
        .rev()
        .take_while(|&&byte| byte == b'\\')
        .count()
        % 2
        == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_math_blocks_own_literal_comment_openers_without_hiding_later_content() {
        for newline in ["\n", "\r\n"] {
            for math in ["$$before <!--$$", "\\[before <!--\\]"] {
                let source = format!("{math}{newline}# visible #tag [[target]]{newline}<!-- actual -->{newline}# tail");
                let comments = html_comment_ranges(&source);
                assert_eq!(comments.len(), 1, "{source}");
                assert_eq!(&source[comments[0].clone()], "<!-- actual -->");
                let visible = mask_html_comments(&source);
                assert!(visible.starts_with(math));
                assert!(visible.contains("# visible #tag [[target]]"));
                assert!(visible.contains("# tail"));
                let metadata = mask_code_and_comments(&source);
                assert!(!metadata.contains("<!--"));
                assert!(metadata.contains("# visible #tag [[target]]"));
                assert_eq!(metadata.len(), source.len());
            }
            let source = format!("<!-- actual{newline}$${newline}-->{newline}$${newline}<!-- literal{newline}$${newline}<!-- later -->");
            let comments = html_comment_ranges(&source);
            assert_eq!(comments.len(), 2, "{source}");
            assert_eq!(&source[comments[1].clone()], "<!-- later -->");
            let source =
                format!("\\[{newline}<!-- literal -->{newline}\\]{newline}<!-- actual -->");
            let comments = html_comment_ranges(&source);
            assert_eq!(comments.len(), 1);
            assert_eq!(&source[comments[0].clone()], "<!-- actual -->");
        }
    }

    #[test]
    fn math_candidates_do_not_rescan_the_same_pending_angle_suffix() {
        let source = format!("{}<!-- actual -->", "$$x$$\n".repeat(20_000));
        let comments = html_comment_ranges(&source);
        assert_eq!(comments.len(), 1);
        assert_eq!(&source[comments[0].clone()], "<!-- actual -->");
    }

    #[test]
    fn comments_keep_code_yaml_markers_unclosed_text_and_byte_offsets() {
        let source = concat!(
            "---\r\ntitle: '<!-- yaml -->'\r\n---\r\n",
            "`<!-- code -->`\r\n~~~\r\n<!-- fence -->\r\n~~~\r\n",
            "<!-- mochi:block malformed -->\r\n",
            "左<!-- 中文\r\n#hidden [[target]] -->右\r\n",
            "\\<!-- escaped -->\r\n<!-- unclosed",
        );
        let ranges = html_comment_ranges(source);
        assert_eq!(ranges.len(), 1);
        assert_eq!(
            &source[ranges[0].clone()],
            "<!-- 中文\r\n#hidden [[target]] -->"
        );
        let masked = mask_html_comments(source);
        assert_eq!(masked.len(), source.len());
        assert_eq!(masked.matches('\n').count(), source.matches('\n').count());
        assert!(masked.contains("<!-- mochi:block malformed -->"));
        assert!(masked.contains("<!-- unclosed"));
        assert!(masked.contains("<!-- code -->"));
        assert!(!masked.contains("#hidden"));
    }

    #[test]
    fn definitions_normalize_labels_preserve_titles_and_hide_source_lines() {
        let source = concat!(
            "[Text][MY id]\r\n\r\n",
            "[ My  ID ]: <./目录/笔记 (1).md#章节>\r\n  '标题'\r\n",
            "[my id]: ignored.md\r\n",
            "<!-- [hidden]: hidden.md -->\r\n",
            "```\r\n[code]: code.md\r\n```\r\n",
            "正文\r\n",
        );
        let parsed = parse_reference_definitions(source);
        assert_eq!(parsed.definitions.len(), 1);
        let definition = &parsed.definitions["my id"];
        assert_eq!(definition.destination, "./目录/笔记 (1).md#章节");
        assert_eq!(definition.title.as_deref(), Some("标题"));
        assert_eq!(parsed.masked_source.len(), source.len());
        assert!(!parsed.masked_source.contains("目录"));
        assert!(!parsed.masked_source.contains("ignored.md"));
        assert!(parsed.masked_source.contains("[code]: code.md"));
        assert!(parsed.masked_source.ends_with("正文\r\n"));
    }

    #[test]
    fn definitions_can_follow_paragraphs_and_do_not_capture_footnotes_or_code() {
        let source = "[ref]\n[ref]: ./target.md\n[^note]: a footnote\n`[inline]: no.md`\n~~~\n[fenced]: no.md\n~~~\n";
        let parsed = parse_reference_definitions(source);
        assert_eq!(parsed.definitions.len(), 1);
        assert_eq!(parsed.definitions["ref"].destination, "./target.md");
        assert!(parsed.masked_source.starts_with("[ref]\n"));
        assert!(parsed.masked_source.contains("[^note]: a footnote"));
    }

    #[test]
    fn comments_do_not_pair_their_ticks_with_visible_code() {
        let source = "text <!-- ` --> after <!-- y --> ` tail";
        let ranges = html_comment_ranges(source);
        assert_eq!(
            ranges
                .iter()
                .map(|range| &source[range.clone()])
                .collect::<Vec<_>>(),
            ["<!-- ` -->", "<!-- y -->"]
        );
        assert!(html_comment_ranges("`<!-- literal -->` then <!-- hidden -->").len() == 1);
    }

    #[test]
    fn complete_html_attributes_keep_literal_comment_openers_and_later_rows() {
        for newline in ["\n", "\r\n"] {
            let source = [
                "<img alt='<!--' src='x.png'>",
                "visible🙂",
                "--> after😀",
                "<span title='<!-- attribute -->'>text</span>",
                "<img\n alt=\"<!--\"\n src='x.png' />",
                "<!-- real -->tail",
            ]
            .join(newline);
            let ranges = html_comment_ranges(&source);
            assert_eq!(ranges.len(), 1);
            assert_eq!(&source[ranges[0].clone()], "<!-- real -->");
            let masked = mask_html_comments(&source);
            assert!(masked.contains("visible🙂"));
            assert!(masked.contains("--> after😀"));
            assert!(masked.contains("title='<!-- attribute -->'"));
            assert_eq!(masked.len(), source.len());
        }
    }

    #[test]
    fn tags_protect_attributes_without_protecting_table_bodies_or_visible_comments() {
        let source = concat!(
            "<table title='<!-- attribute -->'>",
            "<!-- table comment --><tr><td>visible <!-- cell comment --></td></tr></table>",
            "<span title=\"<!-- attribute -->\">visible <!-- text comment --></span>",
        );
        let comments: Vec<_> = html_comment_ranges(source)
            .into_iter()
            .map(|range| &source[range])
            .collect();
        assert_eq!(
            comments,
            [
                "<!-- table comment -->",
                "<!-- cell comment -->",
                "<!-- text comment -->"
            ]
        );
    }

    #[test]
    fn malformed_tag_candidates_do_not_swallow_later_tags_or_visible_comments() {
        for source in [
            "<table\n<!-- visible comment --><tr><td>text</td></tr>",
            "<span title='unclosed\nvisible <!-- visible comment --> text",
            "<span broken=\n<!-- visible comment --> text",
            "<span title='unclosed\n<img alt=\"<!--\" src='x.png'>\n<!-- visible comment -->",
        ] {
            let comments: Vec<_> = html_comment_ranges(source)
                .into_iter()
                .map(|range| &source[range])
                .collect();
            assert_eq!(comments, ["<!-- visible comment -->"], "{source}");
        }
    }

    #[test]
    fn malformed_quoted_tag_attempts_share_their_tail_scan() {
        let source = format!(
            "{}<!-- visible comment -->",
            "<span title='\"".repeat(20_000)
        );
        let comments = html_comment_ranges(&source);
        assert_eq!(comments.len(), 1);
        assert_eq!(&source[comments[0].clone()], "<!-- visible comment -->");
    }

    #[test]
    fn references_resolve_forms_without_reinterpreting_wiki_or_inline_links() {
        let parsed = parse_reference_definitions("[id]: ./target.md\n");
        let links = reference_links(
            "[text][ID] [id][] [id] ![image][id] [[id]] [id](inline.md) \\[id]",
            &parsed.definitions,
        );
        assert_eq!(links.len(), 4);
        assert_eq!(links[0].text, "text");
        assert!(links[3].is_image);
        assert!(links.iter().all(|link| link.destination == "./target.md"));
    }

    #[test]
    fn reference_label_casefold_and_escapes_match_definition_keys() {
        let parsed = parse_reference_definitions("[Straße]: first.md\n[a\\]b]: escaped.md\n");
        assert_eq!(
            reference_links("[x][STRASSE]", &parsed.definitions)[0].destination,
            "first.md"
        );
        assert_eq!(
            reference_links("[x][a\\]b]", &parsed.definitions)[0].destination,
            "escaped.md"
        );
        assert_ne!(
            normalize_reference_label("a\\]b"),
            normalize_reference_label("a]b")
        );
        assert!(matches!(
            parse_reference_definitions("plain text").masked_source,
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn unmatched_bracket_runs_do_not_repeatedly_scan_the_suffix() {
        let parsed = parse_reference_definitions("[id]: target.md\n");
        let source = "[a".repeat(20_000);
        assert!(reference_links(&source, &parsed.definitions).is_empty());
        assert!(delimiter_closings(&source).is_empty());
    }
}

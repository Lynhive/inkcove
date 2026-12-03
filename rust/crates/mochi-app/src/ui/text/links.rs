use crate::ui::styles::HtmlSpans;
use std::ops::Range;

/// Link syntax and label bounds shared by rendering and source hit testing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MatchedLink {
    pub(super) label: Range<usize>,
    pub(super) end: usize,
    pub(super) target: String,
    pub(super) recursive: bool,
}

#[derive(Debug)]
struct MarkdownLink {
    start: usize,
    label_end: usize,
    destination: Range<usize>,
    end: usize,
}

/// Bracket and destination work is done once per source, including malformed
/// candidates. Looking up another unmatched `[` never rescans its suffix.
#[derive(Debug, Default)]
pub(super) struct Links {
    wiki_closes: Vec<usize>,
    line_breaks: Vec<usize>,
    markdown: Vec<MarkdownLink>,
    references: Vec<(usize, MatchedLink)>,
    angle_boundaries: Vec<usize>,
}

impl Links {
    #[cfg(test)]
    pub(super) fn new(line: &str) -> Self {
        Self::indexed(
            line,
            &super::CodeClosings::new(line, 0),
            &HtmlSpans::new(line),
        )
    }

    #[cfg(test)]
    pub(super) fn indexed(line: &str, code: &super::CodeClosings, html: &HtmlSpans) -> Self {
        Self::indexed_with_references(line, code, html, &super::ReferenceContext::default())
    }

    pub(super) fn indexed_with_references(
        line: &str,
        code: &super::CodeClosings,
        html: &HtmlSpans,
        references: &super::ReferenceContext,
    ) -> Self {
        let bytes = line.as_bytes();
        let has_bracket = bytes.contains(&b'[');
        let has_angle = bytes.contains(&b'<');
        if !has_bracket && !has_angle {
            return Self::default();
        }
        let mut links = Self::default();
        if has_angle {
            links.angle_boundaries = line
                .char_indices()
                .filter_map(|(at, ch)| {
                    (matches!(ch, '<' | '>') || ch.is_whitespace() || ch.is_control()).then_some(at)
                })
                .collect();
        }
        if !has_bracket {
            return links;
        }

        let syntax = Syntax::new(line);
        links.wiki_closes = bytes
            .windows(2)
            .enumerate()
            .filter_map(|(at, pair)| (pair == b"]]").then_some(at))
            .collect();
        let mut brackets = Vec::new();
        let mut bracket_pairs = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            if let Some(end) = super::literal_end(code, line, at) {
                at = end;
                continue;
            }
            if bytes[at] == b'<' {
                if let Some(span) = html.at(line, at, line.len()) {
                    if span.flags & 16 != 0 {
                        at += span.end;
                        continue;
                    }
                }
                if let Some(link) = links.angle(line, at, line.len()) {
                    at = link.end;
                    continue;
                }
                if let Some(length) = super::super::styles::html_tag_length(&line[at..]) {
                    at += length;
                    continue;
                }
            }
            match bytes[at] {
                b'[' => {
                    if bytes.get(at + 1) == Some(&b'[') {
                        if let Some(close) =
                            wiki_close(&links.wiki_closes, &syntax.line_breaks, at, line.len())
                        {
                            at = close + 2;
                            continue;
                        }
                    }
                    brackets.push(at);
                }
                b']' => {
                    if let Some(start) = brackets.pop() {
                        if !references.is_empty() {
                            bracket_pairs.push((start, at));
                        }
                        if bytes.get(at + 1) == Some(&b'(') {
                            if let Some((destination, end)) = syntax.destination(line, at + 1) {
                                links.markdown.push(MarkdownLink {
                                    start,
                                    label_end: at,
                                    destination,
                                    end,
                                });
                                at = end;
                                continue;
                            }
                        }
                    }
                }
                _ => {}
            }
            at += 1;
        }
        links.markdown.sort_unstable_by_key(|link| link.start);
        if !references.is_empty() {
            bracket_pairs.sort_unstable_by_key(|pair| pair.0);
            for &(start, close) in &bracket_pairs {
                if bytes.get(start + 1) == Some(&b'^') || escaped_at(line, start) {
                    continue;
                }
                if links
                    .markdown
                    .binary_search_by_key(&start, |link| link.start)
                    .is_ok()
                {
                    continue;
                }
                let mut end = close + 1;
                let label = if bytes.get(end) == Some(&b'[') {
                    let Ok(index) = bracket_pairs.binary_search_by_key(&end, |pair| pair.0) else {
                        continue;
                    };
                    let reference_close = bracket_pairs[index].1;
                    let reference = &line[end + 1..reference_close];
                    end = reference_close + 1;
                    if reference.is_empty() {
                        &line[start + 1..close]
                    } else {
                        reference
                    }
                } else {
                    &line[start + 1..close]
                };
                // Link text may contain brackets; reference labels may only contain
                // escaped brackets, and never become footnote references.
                if label.starts_with('^')
                    || label
                        .char_indices()
                        .any(|(at, ch)| matches!(ch, '[' | ']') && !escaped_at(label, at))
                {
                    continue;
                }
                let label = mochi_core::markdown_scan::normalize_reference_label(label);
                if let Some(definition) = references.get(&label) {
                    links.references.push((
                        start,
                        MatchedLink {
                            label: start + 1..close,
                            end,
                            target: definition.destination.clone(),
                            recursive: true,
                        },
                    ));
                }
            }
        }
        links.line_breaks = syntax.line_breaks;
        links
    }

    /// All offsets refer to the complete source used to construct this index.
    /// A recursive label may set a smaller `limit`; syntax cannot cross it.
    pub(super) fn at(&self, line: &str, start: usize, limit: usize) -> Option<MatchedLink> {
        if start >= limit
            || limit > line.len()
            || !line.is_char_boundary(start)
            || !line.is_char_boundary(limit)
        {
            return None;
        }
        let rest = &line[start..limit];
        if rest.starts_with('[') {
            if escaped_at(line, start) {
                return None;
            }
            if rest.starts_with("[[") {
                let close = wiki_close(&self.wiki_closes, &self.line_breaks, start, limit)?;
                let body = &line[start + 2..close];
                let target = body.split('|').next().unwrap_or(body).trim().to_owned();
                let label_start = body.rfind('|').map_or(start + 2, |at| start + 3 + at);
                return Some(MatchedLink {
                    label: trimmed_range(line, label_start..close),
                    end: close + 2,
                    target,
                    recursive: false,
                });
            }
            let index = self.markdown.partition_point(|link| link.start < start);
            let Some(link) = self.markdown.get(index).filter(|link| link.start == start) else {
                let index = self.references.partition_point(|(at, _)| *at < start);
                return self
                    .references
                    .get(index)
                    .filter(|(at, link)| *at == start && link.end <= limit)
                    .map(|(_, link)| link.clone());
            };
            if link.end > limit {
                return None;
            }
            return Some(MatchedLink {
                label: start + 1..link.label_end,
                end: link.end,
                target: decode_destination(&line[link.destination.clone()]),
                recursive: true,
            });
        }
        if rest.starts_with('<') && !escaped_at(line, start) {
            return self.angle(line, start, limit);
        }
        bare(line, start, limit)
    }

    fn angle(&self, line: &str, start: usize, limit: usize) -> Option<MatchedLink> {
        let close = first(&self.angle_boundaries, start + 1)?;
        if close >= limit || line.as_bytes()[close] != b'>' {
            return None;
        }
        let body = &line[start + 1..close];
        let url = ["https://", "http://", "inkcove://", "mailto:"]
            .iter()
            .any(|scheme| {
                body.get(..scheme.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
                    && body.len() > scheme.len()
            });
        let target = if url {
            body.to_owned()
        } else if email(body) {
            format!("mailto:{body}")
        } else {
            return None;
        };
        Some(MatchedLink {
            label: start + 1..close,
            end: close + 1,
            target,
            recursive: false,
        })
    }
}

/// Indices used only while constructing the Markdown candidates. Parentheses
/// and title delimiters are queried without rescanning a failed destination.
#[derive(Debug, Default)]
struct Syntax {
    parens: Vec<Paren>,
    whitespace: Vec<usize>,
    angles: Vec<usize>,
    double_quotes: Vec<usize>,
    single_quotes: Vec<usize>,
    line_breaks: Vec<usize>,
    carriage_returns: Vec<usize>,
}

#[derive(Debug)]
struct Paren {
    at: usize,
    depth: isize,
    close: Option<usize>,
}

impl Syntax {
    fn new(line: &str) -> Self {
        let mut syntax = Self::default();
        let mut parens = Vec::new();
        let mut depth = 0;
        let mut backslashes = 0;
        for (at, ch) in line.char_indices() {
            let escaped = backslashes % 2 == 1 && ch.is_ascii_punctuation();
            backslashes = if ch == '\\' { backslashes + 1 } else { 0 };
            if ch.is_whitespace() || ch.is_control() {
                syntax.whitespace.push(at);
            }
            if ch == '\n' {
                syntax.line_breaks.push(at);
            } else if ch == '\r' {
                syntax.carriage_returns.push(at);
            }
            if escaped {
                continue;
            }
            match ch {
                '(' => {
                    parens.push(syntax.parens.len());
                    depth += 1;
                    syntax.parens.push(Paren {
                        at,
                        depth,
                        close: None,
                    });
                }
                ')' => {
                    if let Some(open) = parens.pop() {
                        syntax.parens[open].close = Some(at);
                    }
                    depth -= 1;
                    syntax.parens.push(Paren {
                        at,
                        depth,
                        close: None,
                    });
                }
                '<' | '>' => syntax.angles.push(at),
                '"' => syntax.double_quotes.push(at),
                '\'' => syntax.single_quotes.push(at),
                _ => {}
            }
        }
        syntax
    }

    fn depth_before(&self, at: usize) -> isize {
        let index = self.parens.partition_point(|paren| paren.at < at);
        index
            .checked_sub(1)
            .map_or(0, |previous| self.parens[previous].depth)
    }

    fn matching_paren(&self, at: usize) -> Option<usize> {
        let index = self.parens.partition_point(|paren| paren.at < at);
        self.parens
            .get(index)
            .filter(|paren| paren.at == at)
            .and_then(|paren| paren.close)
    }

    fn destination(&self, line: &str, open: usize) -> Option<(Range<usize>, usize)> {
        let bytes = line.as_bytes();
        let start = skip_whitespace(line, open + 1);
        if bytes.get(start) == Some(&b'<') {
            let close = first(&self.angles, start + 1)?;
            if bytes[close] != b'>'
                || first(&self.line_breaks, start + 1).is_some_and(|at| at < close)
                || first(&self.carriage_returns, start + 1).is_some_and(|at| at < close)
            {
                return None;
            }
            self.tail(line, close + 1)
                .map(|end| (start + 1..close, end))
        } else {
            let whitespace = first(&self.whitespace, start).unwrap_or(line.len());
            let close = self.matching_paren(open).unwrap_or(line.len());
            let end = whitespace.min(close);
            if self.depth_before(start) != self.depth_before(end) {
                None
            } else {
                self.tail(line, end).map(|finish| (start..end, finish))
            }
        }
    }

    fn tail(&self, line: &str, at: usize) -> Option<usize> {
        let bytes = line.as_bytes();
        if bytes.get(at) == Some(&b')') {
            return Some(at + 1);
        }
        let title_start = skip_whitespace(line, at);
        if title_start == at {
            return None;
        }
        if bytes.get(title_start) == Some(&b')') {
            return Some(title_start + 1);
        }
        let after_title = self.title(line, title_start)?;
        let finish = skip_whitespace(line, after_title);
        (bytes.get(finish) == Some(&b')')).then_some(finish + 1)
    }

    fn title(&self, line: &str, at: usize) -> Option<usize> {
        if line.as_bytes().get(at) == Some(&b'(') {
            let index = self.parens.partition_point(|paren| paren.at <= at);
            let close = self.parens.get(index)?.at;
            return (line.as_bytes()[close] == b')').then_some(close + 1);
        }
        let quotes = match line.as_bytes().get(at)? {
            b'"' => &self.double_quotes,
            b'\'' => &self.single_quotes,
            _ => return None,
        };
        let close = first(quotes, at + 1)?;
        Some(close + 1)
    }
}

fn first(values: &[usize], at: usize) -> Option<usize> {
    values
        .get(values.partition_point(|value| *value < at))
        .copied()
}

fn wiki_close(
    closes: &[usize],
    line_breaks: &[usize],
    start: usize,
    limit: usize,
) -> Option<usize> {
    let close = first(closes, start + 2)?;
    (close + 2 <= limit
        && close > start + 2
        && !first(line_breaks, start + 2).is_some_and(|at| at < close))
    .then_some(close)
}

fn skip_whitespace(line: &str, start: usize) -> usize {
    start
        + line[start..]
            .char_indices()
            .find_map(|(at, ch)| (!ch.is_whitespace()).then_some(at))
            .unwrap_or(line.len() - start)
}

fn escaped_at(line: &str, start: usize) -> bool {
    line.as_bytes()[..start]
        .iter()
        .rev()
        .take_while(|byte| **byte == b'\\')
        .count()
        % 2
        == 1
}

fn trimmed_range(line: &str, range: Range<usize>) -> Range<usize> {
    let body = &line[range.clone()];
    let start = range.start + body.len() - body.trim_start().len();
    start..start + body.trim().len()
}

fn decode_destination(source: &str) -> String {
    let mut output = String::with_capacity(source.len());
    let mut at = 0;
    while at < source.len() {
        let rest = &source[at..];
        if rest.starts_with('\\') {
            if let Some(next) = rest
                .as_bytes()
                .get(1)
                .filter(|byte| byte.is_ascii_punctuation())
            {
                output.push(*next as char);
                at += 2;
                continue;
            }
        }
        if rest.starts_with('&') {
            if let Some((length, decoded)) = super::super::styles::html_entity(rest) {
                output.push(decoded);
                at += length;
                continue;
            }
        }
        let ch = rest.chars().next().unwrap();
        output.push(ch);
        at += ch.len_utf8();
    }
    output
}

fn bare(line: &str, start: usize, limit: usize) -> Option<MatchedLink> {
    let rest = &line[start..limit];
    let scheme = ["https://", "http://", "inkcove://"]
        .into_iter()
        .find(|scheme| rest.starts_with(scheme))?;
    let mut end = rest.len();
    let mut parentheses = 0usize;
    for (at, ch) in rest.char_indices() {
        if ch == '(' {
            parentheses += 1;
        } else if ch == ')' && parentheses > 0 {
            parentheses -= 1;
        } else if ch.is_whitespace() || "<>\"'`)]}，。；：！？、》」』".contains(ch) {
            end = at;
            break;
        }
    }
    let target = rest[..end].trim_end_matches(['.', ',']);
    (target.len() > scheme.len()).then(|| MatchedLink {
        label: start..start + target.len(),
        end: start + target.len(),
        target: target.to_owned(),
        recursive: false,
    })
}

fn email(source: &str) -> bool {
    let Some((local, domain)) = source.split_once('@') else {
        return false;
    };
    if local.is_empty()
        || !local
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&ch))
        || domain.is_empty()
    {
        return false;
    }
    domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label.as_bytes()[0].is_ascii_alphanumeric()
            && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
            && label
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matched(source: &str) -> MatchedLink {
        Links::new(source).at(source, 0, source.len()).unwrap()
    }

    #[test]
    fn markdown_labels_balance_nested_brackets_and_ignore_code_and_escapes() {
        for (source, label) in [
            ("[outer [inner]](https://x/y)", "outer [inner]"),
            (r"[a \] [b] c](target)", r"a \] [b] c"),
            ("[a `]` [b] c](target)", "a `]` [b] c"),
            ("[a <code>]</code> $]$ c](target)", "a <code>]</code> $]$ c"),
            ("[a ``]`[`` c](target)", "a ``]`[`` c"),
            (
                "[<span title=\"]\">text</span>](target)",
                "<span title=\"]\">text</span>",
            ),
            ("[a [[wiki`code]] b](target)", "a [[wiki`code]] b"),
            ("[x](target)", "x"),
        ] {
            let link = matched(source);
            assert_eq!(&source[link.label], label, "{source}");
            assert_eq!(link.end, source.len());
            assert!(link.recursive);
        }
        for source in [r"\[label](target)", "[outer [inner](target)", "[ ] task"] {
            assert!(
                Links::new(source).at(source, 0, source.len()).is_none(),
                "{source}"
            );
        }
    }

    #[test]
    fn link_destinations_and_raw_wiki_labels_do_not_open_code_for_later_links() {
        for source in [
            "[first](url`with[tick) [second](target) `tail",
            "[[wiki`code]] [second](target) `tail",
        ] {
            let links = Links::new(source);
            let second = source.find("[second]").unwrap();
            let matched = links.at(source, second, source.len()).unwrap();
            assert_eq!(matched.target, "target");
            assert_eq!(&source[matched.label], "second");
        }
    }

    #[test]
    fn markdown_destinations_balance_parentheses_unescape_and_drop_titles() {
        for (source, target) in [
            ("[a](https://host/a(b(c)d)e)", "https://host/a(b(c)d)e"),
            (r"[a](notes/a\(b\)\[c\].md)", "notes/a(b)[c].md"),
            (
                r#"[a](https://x/a(b) "a title with ) and \"quotes\"")"#,
                "https://x/a(b)",
            ),
            ("[a](target 'title')", "target"),
            ("[a](target (title))", "target"),
            (r#"[a](<a b\>c> "title")"#, "a b>c"),
            ("[a](target?a=1&amp;b=2)", "target?a=1&b=2"),
            ("[a]()", ""),
            ("[a](  )", ""),
            ("[a](<> \"title\")", ""),
        ] {
            let link = matched(source);
            assert_eq!(link.target, target, "{source}");
            assert_eq!(link.end, source.len(), "{source}");
        }
        for source in [
            "[a](bad url)",
            "[a](unbalanced(foo)",
            "[a](target \"unclosed)",
            "[a](target (nested (title)))",
            "[a](<url<bad>)",
            "[a](<url\nwrong>)",
            "[a](<url\rwrong>)",
            "[a](target \"title\" garbage)",
        ] {
            assert!(
                Links::new(source).at(source, 0, source.len()).is_none(),
                "{source}"
            );
        }
    }

    #[test]
    fn wiki_aliases_keep_their_existing_raw_ranges_and_target_rules() {
        let source = "[[ target | first | 别名 ]]";
        let link = matched(source);
        assert_eq!(link.target, "target");
        assert_eq!(&source[link.label], "别名");
        assert!(!link.recursive);
        assert_eq!(matched("[[ target ]]").target, "target");
        assert_eq!(matched("[[|alias]]").target, "");
        assert_eq!(matched("[[a\rb]]").target, "a\rb");
        assert!(Links::new("[[]]").at("[[]]", 0, 4).is_none());
        let multiline = "[[a\nb]]";
        assert!(Links::new(multiline)
            .at(multiline, 0, multiline.len())
            .is_none());
    }

    #[test]
    fn angle_urls_and_email_keep_absolute_label_ranges() {
        for (source, target) in [
            ("<https://host/a(b)>", "https://host/a(b)"),
            ("<HTTP://host>", "HTTP://host"),
            ("<inkcove://agenda>", "inkcove://agenda"),
            ("<mailto:me@example.test>", "mailto:me@example.test"),
            ("<me+tag@example.test>", "mailto:me+tag@example.test"),
        ] {
            let source = format!("前 {source} 后");
            let link = Links::new(&source)
                .at(&source, "前 ".len(), source.len())
                .unwrap();
            assert_eq!(link.target, target);
            assert_eq!(&source[link.label], &source["前 <".len()..link.end - 1]);
            assert!(!link.recursive);
        }
        for source in [
            "<mochi://agenda>",
            "<https://host a>",
            "<https://>",
            "<a@@example.test>",
            "<me@-example.test>",
            "<not a link>",
        ] {
            assert!(
                Links::new(source).at(source, 0, source.len()).is_none(),
                "{source}"
            );
        }
    }

    #[test]
    fn bare_urls_preserve_supported_schemes_and_trim_sentence_punctuation() {
        for (source, target) in [
            ("https://host/a(b)).", "https://host/a(b)"),
            ("http://host/a.,", "http://host/a"),
            ("inkcove://agenda。", "inkcove://agenda"),
        ] {
            let link = matched(source);
            assert_eq!(link.target, target);
            assert_eq!(&source[link.label], target);
        }
        for source in ["mochi://agenda", "https://", "http://", "inkcove://"] {
            assert!(Links::new(source).at(source, 0, source.len()).is_none());
        }
    }

    #[test]
    fn indexed_syntax_respects_recursive_slice_limits() {
        let source = "前 [label](target) 后";
        let links = Links::new(source);
        let start = "前 ".len();
        let end = "前 [label](target)".len();
        assert_eq!(links.at(source, start, end).unwrap().end, end);
        assert!(links.at(source, start, end - 1).is_none());
        assert!(links.at(source, 1, source.len()).is_none());
        assert!(links.at(source, start, source.len() + 1).is_none());
    }

    #[test]
    fn malformed_candidates_share_the_index_instead_of_scanning_each_suffix() {
        let source = format!("{} tail", "[".repeat(20_000));
        let links = Links::new(&source);
        for at in 0..20_000 {
            assert!(links.at(&source, at, source.len()).is_none());
        }
        let source = "[a](".repeat(5_000);
        let links = Links::new(&source);
        assert!(links.markdown.is_empty());
        let source = "<".repeat(20_000);
        let links = Links::new(&source);
        for at in 0..source.len() {
            assert!(links.at(&source, at, source.len()).is_none());
        }
    }
}

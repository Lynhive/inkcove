//! One parse supplies the painted runs, editable wrappers and clickable ranges.
use super::delimiters::Delimiters;
use super::links::Links;
use super::{
    inline_code_close, match_math_at, CodeClosings, Emphasis, InlineImage, LinkSpan, Run,
    SpannedRun,
};
use crate::ui::{block_markers, document_progress, styles};
use std::iter::Peekable;
use std::ops::Range;
use std::vec::IntoIter;

const MAX_DEPTH: usize = 16;

#[derive(Default)]
pub(in crate::ui) struct InlineDocument {
    pub spans: Vec<SpannedRun>,
    pub wrappers: Vec<(Range<usize>, Range<usize>)>,
    pub links: Vec<LinkSpan>,
    pub images: Vec<InlineImage>,
}

struct Parser<'a> {
    line: &'a str,
    code: CodeClosings,
    html: styles::HtmlSpans,
    links: Links,
    comments: Vec<Range<usize>>,
}

/// These tokens take precedence over Markdown emphasis. Only their labels or
/// styled bodies start a new delimiter scope. A marker in code or a destination
/// can therefore never close a delimiter in the surrounding paragraph.
struct Token {
    full: Range<usize>,
    kind: Kind,
}

enum Kind {
    Hidden,
    Leaf(Run),
    Image {
        image: InlineImage,
        label: Option<Range<usize>>,
    },
    BareUrl,
    Group {
        body: Range<usize>,
        emphasis: Emphasis,
        literal: bool,
        target: Option<String>,
    },
}

pub(in crate::ui) fn parse_inline_document(line: &str) -> InlineDocument {
    parse_inline_document_with_references(line, &super::ReferenceContext::default())
}

pub(in crate::ui) fn parse_inline_document_with_references(
    line: &str,
    references: &super::ReferenceContext,
) -> InlineDocument {
    let mut doc = InlineDocument::default();
    if !line.bytes().any(|byte| {
        matches!(
            byte,
            b'\\' | b'&' | b'<' | b'[' | b'!' | b'`' | b'$' | b'*' | b'_' | b'~' | b'=' | b':'
        )
    }) {
        doc.source_text(line, 0..line.len(), Emphasis::None);
        return doc;
    }
    let comments = if line.contains("<!--") {
        mochi_core::markdown_scan::html_comment_ranges(line)
    } else {
        Vec::new()
    };
    // Index surrounding syntax against an equally long view. Delimiters and
    // link brackets inside a comment cannot pair with visible text outside it.
    let masked = if comments.is_empty() {
        None
    } else {
        let mut bytes = line.as_bytes().to_vec();
        for range in &comments {
            for byte in &mut bytes[range.clone()] {
                if !matches!(*byte, b'\r' | b'\n') {
                    *byte = b' ';
                }
            }
        }
        Some(String::from_utf8(bytes).expect("masked comments preserve UTF-8"))
    };
    let syntax = masked.as_deref().unwrap_or(line);
    let code = CodeClosings::new(syntax, 0);
    let html = styles::HtmlSpans::with_code(syntax, &code);
    let links = Links::indexed_with_references(syntax, &code, &html, references);
    let parser = Parser {
        line,
        code,
        html,
        links,
        comments,
    };
    parser.parse(0..line.len(), Emphasis::None, 0, &mut doc);
    // Earlier formatting commands could cross two otherwise valid style pairs.
    if line.contains('<')
        && doc.spans.iter().any(|s| {
            !s.run.emphasis.is_inline_atom()
                && s.run.emphasis.base() != Emphasis::Code
                && s.run.text.contains(['<', '*', '_', '~', '='])
        })
    {
        let mut recovered = InlineDocument::default();
        parser.parse_scope(0..line.len(), Emphasis::None, 0, &mut recovered, true);
        let visible_bytes =
            |d: &InlineDocument| d.spans.iter().map(|s| s.run.text.len()).sum::<usize>();
        if !recovered.spans.is_empty()
            && visible_bytes(&recovered) < visible_bytes(&doc)
            && recovered.has_crossed_wrappers()
        {
            doc = recovered;
        }
    }
    if doc.spans.is_empty() {
        doc.leaf(0..0, Run::plain(""));
    }
    doc
}

impl InlineDocument {
    fn has_crossed_wrappers(&self) -> bool {
        let mut ranges: Vec<_> = self.wrappers.iter().map(|(full, _)| full).collect();
        ranges.sort_unstable_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
        let mut ends = Vec::new();
        for range in ranges {
            while ends.last().is_some_and(|end| *end <= range.start) {
                ends.pop();
            }
            if ends.last().is_some_and(|end| *end < range.end) {
                return true;
            }
            ends.push(range.end);
        }
        false
    }

    fn leaf(&mut self, source: Range<usize>, run: Run) {
        self.spans.push(SpannedRun {
            start: source.start,
            end: source.end,
            source,
            run,
        });
    }

    fn source_text(&mut self, line: &str, range: Range<usize>, emphasis: Emphasis) {
        self.leaf(
            range.clone(),
            Run {
                text: line[range].into(),
                emphasis,
            },
        );
    }

    // Keep the existing single-run selection/toolbar envelope. Source mapping
    // always uses the leaf's separate exact range, even for one-character labels.
    fn enclose(&mut self, first: usize, full: &Range<usize>, body: &Range<usize>) {
        if let [span] = &mut self.spans[first..] {
            if !span.run.emphasis.is_inline_atom() && (span.start..span.end) == *body {
                span.start = full.start;
                span.end = full.end;
            }
        }
    }
}

impl Parser<'_> {
    fn token(&self, at: usize, limit: usize, depth: usize, in_link: bool) -> Option<Token> {
        let rest = &self.line[at..limit];
        let (end, kind) = match rest.as_bytes()[0] {
            b'\\' if rest.as_bytes().get(1).is_some_and(u8::is_ascii_punctuation) => {
                (at + 2, Kind::Leaf(Run::plain(&rest[1..2])))
            }
            b'&' => {
                let (len, ch) = styles::html_entity(rest)?;
                (at + len, Kind::Leaf(Run::plain(ch.to_string())))
            }
            b'$' => {
                let len = match_math_at(rest, 0)?;
                let end = at + len;
                // A complete comment owns its opening bytes even when dollar
                // delimiters on the first line could otherwise consume them.
                if self
                    .comments
                    .get(self.comments.partition_point(|range| range.end <= at))
                    .is_some_and(|range| range.start < end)
                {
                    return None;
                }
                (
                    end,
                    Kind::Leaf(Run {
                        text: rest[1..len - 1].into(),
                        emphasis: Emphasis::Math,
                    }),
                )
            }
            b'`' => {
                let (delimiter, close) = inline_code_close(&self.code, &self.line[..limit], 0, at)?;
                (
                    close + delimiter,
                    Kind::Group {
                        body: at + delimiter..close,
                        emphasis: Emphasis::Code,
                        literal: true,
                        target: None,
                    },
                )
            }
            b'<' => {
                if let Some(len) = block_markers::prefix_len(rest) {
                    (at + len, Kind::Hidden)
                } else if let Some(comment) = self
                    .comments
                    .get(self.comments.partition_point(|range| range.start < at))
                    .filter(|range| range.start == at && range.end <= limit)
                {
                    (comment.end, Kind::Hidden)
                } else if let Some((percent, len)) = document_progress::parse(rest) {
                    (
                        at + len,
                        Kind::Leaf(Run {
                            text: format!("{percent}%"),
                            emphasis: Emphasis::Progress(document_progress::MIN_WIDTH),
                        }),
                    )
                } else if let Some(len) = styles::html_br_length(rest) {
                    (at + len, Kind::Leaf(Run::plain("\n")))
                } else if let Some(mut image) = super::images::html(rest) {
                    let end = at + image.source.end;
                    image.source = at..end;
                    (end, Kind::Image { image, label: None })
                } else if let Some(span) = (depth < MAX_DEPTH)
                    .then(|| self.html.at(self.line, at, limit))
                    .flatten()
                {
                    let target = (span.flags & 32 != 0 && !in_link)
                        .then(|| {
                            styles::html_href(&rest[..span.body_start])
                                .map(styles::decode_html_entities)
                        })
                        .flatten();
                    (
                        at + span.end,
                        Kind::Group {
                            body: at + span.body_start..at + span.body_end,
                            emphasis: span.emphasis(),
                            literal: span.flags & 16 != 0,
                            target,
                        },
                    )
                } else {
                    return self.link(at, limit, depth, in_link);
                }
            }
            b'!' if depth < MAX_DEPTH => {
                let link = self.links.at(self.line, at + 1, limit)?;
                if !rest.starts_with("![") {
                    return None;
                }
                let (alt, src, width, label) = if rest.starts_with("![[") {
                    let (alt, src, width) =
                        crate::ui::editor_images::wiki(&self.line[at..link.end])?;
                    (alt, src, width, None)
                } else {
                    (String::new(), link.target, None, Some(link.label))
                };
                let image = InlineImage {
                    source: at..link.end,
                    alt,
                    src,
                    width,
                    height: None,
                    target: None,
                };
                (link.end, Kind::Image { image, label })
            }
            b'[' => {
                if let Some((label, length)) = super::footnotes::reference(rest) {
                    (
                        at + length,
                        Kind::Leaf(Run {
                            text: label.into(),
                            emphasis: Emphasis::Footnote,
                        }),
                    )
                } else {
                    return self.link(at, limit, depth, in_link);
                }
            }
            b'h' | b'i' => return self.link(at, limit, depth, in_link),
            _ => return None,
        };
        Some(Token {
            full: at..end,
            kind,
        })
    }

    fn link(&self, at: usize, limit: usize, depth: usize, in_link: bool) -> Option<Token> {
        if in_link || depth >= MAX_DEPTH {
            return None;
        }
        let link = self.links.at(self.line, at, limit)?;
        if link.label == (at..link.end) {
            return Some(Token {
                full: link.label,
                kind: Kind::BareUrl,
            });
        }
        Some(Token {
            full: at..link.end,
            kind: Kind::Group {
                body: link.label,
                emphasis: Emphasis::Link,
                literal: !link.recursive,
                target: Some(link.target),
            },
        })
    }

    fn parse(&self, range: Range<usize>, style: Emphasis, depth: usize, doc: &mut InlineDocument) {
        self.parse_scope(range, style, depth, doc, false);
    }

    fn parse_scope(
        &self,
        range: Range<usize>,
        style: Emphasis,
        depth: usize,
        doc: &mut InlineDocument,
        recover: bool,
    ) {
        let mut closing = std::collections::HashMap::new();
        let mut styles = Vec::new();
        let mut tokens = Vec::new();
        let mut protected = Vec::new();
        let mut at = range.start;
        while at < range.end {
            if let Some(end) = closing.remove(&at) {
                protected.push(at..end);
                tokens.push(Token {
                    full: at..end,
                    kind: Kind::Hidden,
                });
                at = end;
                continue;
            }
            if let Some(mut token) = self.token(at, range.end, depth, style.is_link()) {
                if recover && self.line.as_bytes()[at] == b'<' {
                    if let Kind::Group {
                        body,
                        emphasis,
                        literal: false,
                        target: None,
                    } = &token.kind
                    {
                        closing.insert(body.end, token.full.end);
                        styles.push((body.clone(), *emphasis));
                        doc.wrappers.push((token.full.clone(), body.clone()));
                        token.full.end = body.start;
                        token.kind = Kind::Hidden;
                    }
                }
                at = token.full.end;
                // A bare URL can end right before its surrounding Markdown
                // closer. Leave the trailing punctuation available for pairing.
                let mut opaque = token.full.clone();
                if matches!(token.kind, Kind::BareUrl) {
                    opaque.end = opaque.start
                        + self.line[opaque.clone()]
                            .trim_end_matches(['*', '_', '~', '='])
                            .len();
                }
                protected.push(opaque);
                tokens.push(token);
            } else {
                // 未闭合的反引号 run 整段保留，不能从它的后缀重试较短分隔符。
                at += if self.line.as_bytes()[at] == b'`' {
                    self.code.delimiter_at_before(at, range.end).unwrap_or(1)
                } else {
                    self.line[at..].chars().next().unwrap().len_utf8()
                };
            }
        }
        let delimiters = Delimiters::in_range(self.line, range.clone(), &protected);
        self.emit(
            range,
            style,
            depth,
            &delimiters,
            &mut tokens.into_iter().peekable(),
            doc,
        );
        if recover {
            let mut pending = styles.iter().peekable();
            let mut active: Vec<&(Range<usize>, Emphasis)> = Vec::new();
            for span in &mut doc.spans {
                let at = span.source.start;
                active.retain(|(body, _)| at < body.end);
                while pending.peek().is_some_and(|(body, _)| body.start <= at) {
                    let item = pending.next().unwrap();
                    if item.0.end > at {
                        if active.len() == MAX_DEPTH {
                            doc.spans.clear();
                            return;
                        }
                        active.push(item);
                    }
                }
                for (_, emphasis) in active.iter().rev() {
                    span.run.emphasis = styles::combine(span.run.emphasis, *emphasis);
                }
            }
        }
    }

    fn emit(
        &self,
        range: Range<usize>,
        style: Emphasis,
        depth: usize,
        delimiters: &Delimiters,
        tokens: &mut Peekable<IntoIter<Token>>,
        doc: &mut InlineDocument,
    ) {
        let mut plain = range.start;
        let mut at = plain;
        while at < range.end {
            if tokens.peek().is_some_and(|t| t.full.start == at) {
                if plain < at {
                    doc.source_text(self.line, plain..at, style);
                }
                let mut token = tokens.next().unwrap();
                if matches!(token.kind, Kind::BareUrl) {
                    token.full.end = token.full.end.min(range.end);
                }
                at = token.full.end;
                self.emit_token(token, style, depth, doc);
                plain = at;
            } else if let Some((start, end, finish, emphasis)) = (depth < MAX_DEPTH
                && matches!(self.line.as_bytes()[at], b'*' | b'_' | b'~' | b'='))
            .then(|| delimiters.span(at, range.end))
            .flatten()
            {
                if plain < at {
                    doc.source_text(self.line, plain..at, style);
                }
                let full = at..finish;
                let body = start..end;
                doc.wrappers.push((full.clone(), body.clone()));
                let first = doc.spans.len();
                self.emit(
                    body.clone(),
                    styles::combine(emphasis, style),
                    depth + 1,
                    delimiters,
                    tokens,
                    doc,
                );
                doc.enclose(first, &full, &body);
                at = finish;
                plain = at;
            } else {
                at += self.line[at..].chars().next().unwrap().len_utf8();
            }
        }
        if plain < range.end {
            doc.source_text(self.line, plain..range.end, style);
        }
    }

    fn emit_token(&self, token: Token, style: Emphasis, depth: usize, doc: &mut InlineDocument) {
        let full = token.full;
        match token.kind {
            Kind::Hidden => {}
            Kind::BareUrl => {
                doc.links.push(LinkSpan {
                    start: full.start,
                    end: full.end,
                    target: self.line[full.clone()].into(),
                });
                doc.source_text(self.line, full, styles::combine(Emphasis::Link, style));
            }
            Kind::Leaf(mut run) => {
                run.emphasis = styles::combine(run.emphasis, style);
                doc.leaf(full, run);
            }
            Kind::Image { mut image, label } => {
                if let Some(label) = label {
                    let mut alt = InlineDocument::default();
                    self.parse(label, Emphasis::None, depth + 1, &mut alt);
                    for span in alt.spans {
                        if matches!(span.run.emphasis, Emphasis::Image { .. }) {
                            if let Some(nested) = alt
                                .images
                                .iter()
                                .find(|nested| nested.source == span.source)
                            {
                                image.alt.push_str(&nested.alt);
                            }
                        } else {
                            image.alt.push_str(&span.run.text);
                        }
                    }
                }
                image.target = doc
                    .links
                    .iter()
                    .rev()
                    .find(|link| link.start <= full.start && full.end <= link.end)
                    .map(|link| link.target.clone());
                doc.images.push(image);
                doc.leaf(
                    full,
                    Run {
                        text: "\u{fffc}".into(),
                        emphasis: Emphasis::Image {
                            width: 0,
                            height: 0,
                        },
                    },
                );
            }
            Kind::Group {
                body,
                emphasis,
                literal,
                target,
            } => {
                if let Some(target) = target {
                    doc.links.push(LinkSpan {
                        start: full.start,
                        end: full.end,
                        target,
                    });
                }
                if body != full {
                    doc.wrappers.push((full.clone(), body.clone()));
                }
                let first = doc.spans.len();
                let style = styles::combine(emphasis, style);
                if literal || body.is_empty() {
                    doc.source_text(self.line, body.clone(), style);
                } else {
                    self.parse(body.clone(), style, depth + 1, doc);
                }
                doc.enclose(first, &full, &body);
            }
        }
    }
}

#[cfg(test)]
mod crossed_style_tests {
    use super::*;

    #[test]
    fn long_line_with_repeated_crossed_pairs_preserves_each_overlap() {
        let source = "**<u>subject** to</u> ".repeat(1000);
        let doc = parse_inline_document(&source);
        assert_eq!(
            doc.spans
                .iter()
                .filter(|s| s.run.text == "subject"
                    && matches!(s.run.emphasis, Emphasis::Styled { flags: 5, .. }))
                .count(),
            1000
        );
    }

    #[test]
    fn older_crossed_styles_keep_their_original_source_ranges() {
        for (source, plain, overlap, flags) in [
            (
                "They are **<span style='color:#df2a3f'>subject** to</span> change",
                "They are subject to change",
                "subject",
                1,
            ),
            (
                "<u>that they <span style='color:#df2a3f'>have nothing</u> to do with</span>",
                "that they have nothing to do with",
                "have nothing",
                4,
            ),
        ] {
            let doc = parse_inline_document(source);
            assert_eq!(
                doc.spans
                    .iter()
                    .map(|s| s.run.text.as_str())
                    .collect::<String>(),
                plain
            );
            let leaf = doc.spans.iter().find(|s| s.run.text == overlap).unwrap();
            assert_eq!(&source[leaf.source.clone()], overlap);
            assert_eq!(
                leaf.run.emphasis,
                Emphasis::Styled {
                    fg: Some(0xdf2a3f),
                    bg: None,
                    flags
                }
            );
        }
    }
}

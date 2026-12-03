//! Small HTML blocks supported by the native document projection.
use std::ops::Range;

const MAX_IMAGE_LINES: usize = 32;
const MAX_IMAGE_BYTES: usize = 64 * 1024;

pub(super) struct HtmlTag {
    pub name: Range<usize>,
    pub range: Range<usize>,
    pub closing: bool,
    pub self_closing: bool,
}

/// One bounded, source-preserving scan supplies block and cell boundaries.
/// Quotes and complete comments own their contents, including apparent tags.
pub(super) fn tags(source: &str) -> Vec<HtmlTag> {
    let syntax = mochi_core::markdown_scan::mask_code_and_comments(source);
    let bytes = syntax.as_bytes();
    let mut tags = Vec::new();
    let mut at = 0;
    let mut no_comment_close = false;
    while at < bytes.len() {
        let Some(relative) = syntax[at..].find('<') else {
            break;
        };
        let start = at + relative;
        if syntax[start..].starts_with("<!--") {
            if let Some(close) = (!no_comment_close)
                .then(|| syntax[start + 4..].find("-->"))
                .flatten()
            {
                at = start + 4 + close + 3;
            } else {
                no_comment_close = true;
                at = start + 4;
            }
            continue;
        }
        let mut name_start = start + 1;
        let closing = bytes.get(name_start) == Some(&b'/');
        if closing {
            name_start += 1;
        }
        let mut name_end = name_start;
        while bytes
            .get(name_end)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b':' | b'_'))
        {
            name_end += 1;
        }
        if name_start == name_end
            || !bytes
                .get(name_end)
                .is_some_and(|byte| byte.is_ascii_whitespace() || matches!(*byte, b'/' | b'>'))
        {
            at = start + 1;
            continue;
        }
        let mut quote = None;
        let mut cursor = name_end;
        let mut complete = false;
        while cursor < bytes.len() {
            let byte = bytes[cursor];
            if let Some(expected) = quote {
                if byte == expected {
                    quote = None;
                }
            } else if matches!(byte, b'\'' | b'"') {
                quote = Some(byte);
            } else if byte == b'>' {
                cursor += 1;
                complete = true;
                break;
            } else if byte == b'<' {
                break;
            }
            cursor += 1;
        }
        at = cursor;
        if !complete {
            continue;
        }
        tags.push(HtmlTag {
            name: name_start..name_end,
            range: start..cursor,
            closing,
            self_closing: syntax[name_end..cursor - 1].trim_end().ends_with('/'),
        });
    }
    tags
}

pub(super) fn table_ranges(source: &str) -> Vec<Range<usize>> {
    if !source
        .lines()
        .any(|line| starts_tag(line.trim_start(), "<table"))
    {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut stack = Vec::new();
    for tag in tags(source) {
        if !source[tag.name.clone()].eq_ignore_ascii_case("table") {
            continue;
        }
        if tag.closing {
            if let Some(open) = stack.pop() {
                ranges.push(open..tag.range.end);
            }
        } else if !tag.self_closing {
            stack.push(tag.range.start);
        }
    }
    ranges.sort_unstable_by_key(|range| range.start);
    ranges
}

pub(super) fn is_mochi_metadata(line: &str) -> bool {
    let Some(body) = line
        .strip_prefix("<!--")
        .and_then(|body| body.strip_suffix("-->"))
        .map(str::trim)
    else {
        return false;
    };
    crate::ui::code_blocks::metadata_keyword(line).is_some()
        || body == "/mochi-highlight"
        || body.split_whitespace().next() == Some("mochi-highlight")
}

/// A full comment row disappears; a comment crossing physical rows keeps one
/// untouched source slice so the inline projector can hide only its own bytes.
pub(super) fn comment_block(
    source: &str,
    lines: &[&str],
    starts: &[usize],
    first: usize,
    comments: &[Range<usize>],
) -> Option<(usize, bool)> {
    let start = starts[first];
    let mut end = start + lines[first].len();
    let from = comments.partition_point(|range| range.end <= start);
    let mut until = from;
    let mut last = first;
    while let Some(comment) = comments.get(until).filter(|range| range.start < end) {
        if comment.start < start {
            return None;
        }
        while starts[last] + lines[last].len() < comment.end {
            last += 1;
        }
        end = starts[last] + lines[last].len();
        until += 1;
    }
    if from == until {
        return None;
    }
    let mut visible = start;
    let mut hidden = true;
    for comment in &comments[from..until] {
        hidden &= source[visible..comment.start].trim().is_empty();
        visible = comment.end;
    }
    hidden &= source[visible..end].trim().is_empty();
    (hidden || last > first).then_some((last, hidden))
}

fn starts_tag(source: &str, tag: &str) -> bool {
    source
        .get(..tag.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(tag))
        && source[tag.len()..]
            .chars()
            .next()
            .is_none_or(|ch| ch.is_ascii_whitespace() || matches!(ch, '/' | '>'))
}

pub(super) fn is_hr(source: &str) -> bool {
    starts_tag(source, "<hr") && crate::ui::styles::html_tag_length(source) == Some(source.len())
}

pub(super) fn image(
    lines: &[&str],
    first: usize,
) -> Option<(String, String, Option<String>, usize)> {
    let first_line = lines[first].trim();
    if !starts_tag(first_line, "<img") {
        return None;
    }
    let mut html = String::new();
    for (relative, line) in lines[first..].iter().take(MAX_IMAGE_LINES).enumerate() {
        if relative > 0 {
            if line.trim().is_empty() {
                return None;
            }
            html.push('\n');
        }
        if html.len().saturating_add(line.len()) > MAX_IMAGE_BYTES {
            return None;
        }
        html.push_str(line);
        let trimmed = html.trim();
        if let Some(end) = crate::ui::styles::html_tag_length(trimmed) {
            if end != trimmed.len() {
                return None;
            }
            // A complete header must still be an attribute list. This keeps a
            // later Markdown heading from completing a malformed image opener.
            static IMAGE_HEADER: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
            let header = IMAGE_HEADER.get_or_init(|| {
                regex::Regex::new(r#"(?is)^<img(?:\s+[a-z_:][a-z0-9_.:-]*(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'=<>`]+))?)*\s*/?>$"#)
                    .expect("static HTML image header regex")
            });
            if !header.is_match(trimmed) {
                return None;
            }
            let (alt, src, width) = crate::ui::editor_images::html(trimmed)?;
            return Some((alt, src, width, relative + 1));
        }
        // Another tag cannot belong to this opening tag's attributes. Leaving
        // the failed candidate to the normal parser also preserves following blocks.
        if relative > 0 && line.trim_start().starts_with('<') {
            return None;
        }
    }
    None
}

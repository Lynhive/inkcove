//! 与 TipTap 输出兼容的 HTML 行内样式；只解释样式，不执行 HTML。
use super::text::Emphasis;
use mochi_core::markdown_lite::atx_heading_prefix;
pub fn aligned(line: &str) -> Option<(super::draw::Align, u8, String)> {
    let line = line.trim();
    let opening = parse_tag_at(line, 0)?;
    if opening.closing || opening.self_closing {
        return None;
    }
    let level = if opening.name.eq_ignore_ascii_case("p") {
        0
    } else {
        let name = opening.name.as_bytes();
        if name.len() != 2
            || !name[0].eq_ignore_ascii_case(&b'h')
            || !(b'1'..=b'6').contains(&name[1])
        {
            return None;
        }
        name[1] - b'0'
    };
    let body_end = line.rfind("</")?;
    let closing = parse_tag_at(line, body_end)?;
    if !closing.closing
        || closing.end != line.len()
        || !closing.name.eq_ignore_ascii_case(opening.name)
    {
        return None;
    }
    let alignment = |value: &str| {
        let value = value.split('!').next()?.trim();
        if value.eq_ignore_ascii_case("center") {
            Some(super::draw::Align::Center)
        } else if value.eq_ignore_ascii_case("right") {
            Some(super::draw::Align::Trailing)
        } else if value.eq_ignore_ascii_case("left") {
            Some(super::draw::Align::Leading)
        } else {
            None
        }
    };
    let header = &line[..opening.end];
    let align = html_attribute(header, "style", false)
        .and_then(|style| {
            style.split(';').rev().find_map(|declaration| {
                let (name, value) = declaration.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("text-align")
                    .then(|| alignment(value))
                    .flatten()
            })
        })
        .or_else(|| html_attribute(header, "align", false).and_then(alignment))?;
    Some((align, level, line.get(opening.end..body_end)?.into()))
}
pub fn align_line(line: &str, alignment: super::draw::Align) -> String {
    let cr = if line.ends_with('\r') { "\r" } else { "" };
    let raw = line.trim_end_matches('\r');
    if raw.trim().is_empty() {
        return line.into();
    }
    let (level, body) = if let Some((_, level, body)) = aligned(raw) {
        (level, body)
    } else {
        if raw.starts_with('#') {
            if let Some(heading) = atx_heading_prefix(raw) {
                if let Some(body) = heading.after_hashes.strip_prefix(' ') {
                    (heading.level as u8, body.into())
                } else {
                    (0, raw.into())
                }
            } else {
                (0, raw.into())
            }
        } else {
            (0, raw.into())
        }
    };
    let tag = if level > 0 {
        format!("h{level}")
    } else {
        "p".into()
    };
    let alignment = match alignment {
        super::draw::Align::Center => "center",
        super::draw::Align::Trailing => "right",
        _ => "left",
    };
    format!("<{tag} style=\"text-align: {alignment}\">{body}</{tag}>{cr}")
}
pub fn color(value: &str) -> Option<u32> {
    let value = value.trim();
    if value.starts_with('#') {
        return mochi_core::color::parse_hex_rgb(value);
    }
    if value.starts_with("rgb(") || value.starts_with("rgba(") {
        let values = value
            .split_once('(')?
            .1
            .trim_end_matches(')')
            .split(',')
            .take(3)
            .map(|s| s.trim().parse::<u32>().ok().filter(|n| *n <= 255))
            .collect::<Option<Vec<_>>>()?;
        if values.len() == 3 {
            return Some(values[0] << 16 | values[1] << 8 | values[2]);
        }
    }
    None
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub body_start: usize,
    pub body_end: usize,
    pub end: usize,
    pub fg: Option<u32>,
    pub bg: Option<u32>,
    pub flags: u8,
}
pub const MARK_BACKGROUND: u32 = 0xfff2cc;

impl Span {
    pub fn emphasis(&self) -> Emphasis {
        canonical_emphasis(self.fg, self.bg, self.flags)
    }
}

#[derive(Clone, Copy)]
struct HtmlTag<'a> {
    name: &'a str,
    end: usize,
    closing: bool,
    self_closing: bool,
}

fn tag_header_end(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut quote = None;
    for (offset, &byte) in bytes.get(start + 1..)?.iter().enumerate() {
        let at = start + 1 + offset;
        if let Some(q) = quote {
            if byte == q {
                quote = None;
            }
        } else if matches!(byte, b'\'' | b'"') {
            quote = Some(byte);
        } else if byte == b'<' {
            return None;
        } else if byte == b'>' {
            return Some(at + 1);
        }
    }
    None
}

fn parse_tag_at(source: &str, start: usize) -> Option<HtmlTag<'_>> {
    let bytes = source.as_bytes();
    if bytes.get(start) != Some(&b'<') {
        return None;
    }
    let mut at = start + 1;
    let closing = if bytes.get(at) == Some(&b'/') {
        at += 1;
        true
    } else {
        false
    };
    let name_start = at;
    while bytes
        .get(at)
        .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(*b, b'-' | b':' | b'_'))
    {
        at += 1;
    }
    if at == name_start
        || !bytes
            .get(at)
            .is_some_and(|b| b.is_ascii_whitespace() || matches!(*b, b'/' | b'>'))
    {
        return None;
    }
    let end = tag_header_end(source, start)?;
    let name = &source[name_start..at];
    let self_closing = source.as_bytes()[start..end - 1]
        .iter()
        .rev()
        .find(|b| !b.is_ascii_whitespace())
        .is_some_and(|b| *b == b'/');
    Some(HtmlTag {
        name,
        end,
        closing,
        self_closing,
    })
}

/// Return the length of any complete leading HTML tag header.
pub fn html_tag_length(source: &str) -> Option<usize> {
    parse_tag_at(source, 0).map(|tag| tag.end)
}

fn html_attribute<'a>(header: &'a str, wanted: &str, quoted_only: bool) -> Option<&'a str> {
    let tag = parse_tag_at(header, 0)?;
    if tag.closing || tag.end != header.len() {
        return None;
    }
    let bytes = header.as_bytes();
    let mut at = 1 + tag.name.len();
    let limit = tag.end - 1;
    while at < limit {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        if at >= limit || bytes[at] == b'/' {
            break;
        }
        let start = at;
        while bytes
            .get(at)
            .is_some_and(|b| !b.is_ascii_whitespace() && !matches!(*b, b'=' | b'/' | b'>'))
        {
            at += 1;
        }
        if at == start {
            at += 1;
            continue;
        }
        let name = &header[start..at];
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        let mut value = None;
        let mut quoted = false;
        if bytes.get(at) == Some(&b'=') {
            at += 1;
            while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
                at += 1;
            }
            match bytes.get(at).copied() {
                Some(quote @ (b'\'' | b'"')) => {
                    quoted = true;
                    at += 1;
                    let value_start = at;
                    while bytes.get(at).is_some_and(|b| *b != quote) {
                        at += 1;
                    }
                    if bytes.get(at) != Some(&quote) {
                        return None;
                    }
                    value = Some(&header[value_start..at]);
                    at += 1;
                }
                Some(_) => {
                    let value_start = at;
                    while bytes
                        .get(at)
                        .is_some_and(|b| !b.is_ascii_whitespace() && !matches!(*b, b'/' | b'>'))
                    {
                        at += 1;
                    }
                    value = Some(&header[value_start..at]);
                }
                None => return None,
            }
        }
        if name.eq_ignore_ascii_case(wanted) {
            if quoted_only && !quoted {
                return None;
            }
            return value;
        }
    }
    None
}

/// Return a quoted href on a leading a-tag header, matching attribute names case-insensitively.
pub fn html_href(header: &str) -> Option<&str> {
    let tag = parse_tag_at(header, 0)?;
    if !tag.closing && tag.name.eq_ignore_ascii_case("a") {
        html_attribute(header, "href", true)
    } else {
        None
    }
}

/// Return the byte length of a leading br tag, including optional attributes.
pub fn html_br_length(source: &str) -> Option<usize> {
    let tag = parse_tag_at(source, 0)?;
    (!tag.closing && tag.name.eq_ignore_ascii_case("br")).then_some(tag.end)
}

/// Decode one common named or numeric HTML entity at the start of source.
pub fn html_entity(source: &str) -> Option<(usize, char)> {
    let rest = source.strip_prefix('&')?;
    let bytes = rest.as_bytes();
    if bytes.first() == Some(&b'#') {
        let mut at = 1;
        let radix = if matches!(bytes.get(at), Some(b'x' | b'X')) {
            at += 1;
            16
        } else {
            10
        };
        let digits_start = at;
        let mut value = 0u32;
        let mut overflow = false;
        while let Some(&byte) = bytes.get(at) {
            let digit = match byte {
                b'0'..=b'9' => u32::from(byte - b'0'),
                b'a'..=b'f' if radix == 16 => u32::from(byte - b'a' + 10),
                b'A'..=b'F' if radix == 16 => u32::from(byte - b'A' + 10),
                _ => break,
            };
            if !overflow {
                if let Some(next) = value.checked_mul(radix).and_then(|n| n.checked_add(digit)) {
                    value = next;
                } else {
                    overflow = true;
                }
            }
            at += 1;
        }
        if at == digits_start || bytes.get(at) != Some(&b';') || overflow {
            return None;
        }
        return Some((at + 2, char::from_u32(value)?));
    }

    let mut end = 0;
    while bytes
        .get(end)
        .is_some_and(|byte| byte.is_ascii_alphabetic())
    {
        end += 1;
        if end > 8 {
            return None;
        }
    }
    if bytes.get(end) != Some(&b';') {
        return None;
    }
    let entity = rest.get(..end)?;
    let ch = match entity {
        "amp" | "AMP" => '&',
        "lt" | "LT" => '<',
        "gt" | "GT" => '>',
        "quot" | "QUOT" => '"',
        "apos" | "APOS" => '\'',
        "nbsp" | "NBSP" => '\u{00a0}',
        "mdash" | "MDASH" => '\u{2014}',
        "ndash" | "NDASH" => '\u{2013}',
        "hellip" | "HELLIP" => '\u{2026}',
        "copy" | "COPY" => '\u{00a9}',
        "reg" | "REG" => '\u{00ae}',
        "trade" | "TRADE" => '\u{2122}',
        _ => return None,
    };
    Some((end + 2, ch))
}

/// Decode supported HTML entities in a string, leaving unknown text unchanged.
pub fn decode_html_entities(source: &str) -> String {
    let mut result = String::with_capacity(source.len());
    let mut at = 0;
    while at < source.len() {
        if source.as_bytes()[at] == b'&' {
            if let Some((length, decoded)) = html_entity(&source[at..]) {
                result.push(decoded);
                at += length;
                continue;
            }
        }
        let ch = source[at..].chars().next().expect("source is non-empty");
        result.push(ch);
        at += ch.len_utf8();
    }
    result
}

fn span_style(name: &str, header: &str) -> Option<(Option<u32>, Option<u32>, u8)> {
    if name.eq_ignore_ascii_case("a") && html_href(header).is_none() {
        return None;
    }
    let mut flags = match name.to_ascii_lowercase().as_str() {
        "strong" | "b" => 1,
        "em" | "i" => 2,
        "u" => 4,
        "s" | "del" => 8,
        "code" | "kbd" => 16,
        "a" => 32,
        "span" | "mark" | "sup" | "sub" => 0,
        _ => return None,
    };
    let style = html_attribute(header, "style", false).unwrap_or_default();
    let property = |property: &str| {
        css_property(style, property).and_then(|value| color(&value.to_ascii_lowercase()))
    };
    let decoration = css_property(style, "text-decoration").unwrap_or_default();
    if decoration
        .split_ascii_whitespace()
        .any(|s| s.eq_ignore_ascii_case("underline"))
    {
        flags |= 4;
    }
    if decoration
        .split_ascii_whitespace()
        .any(|s| s.eq_ignore_ascii_case("line-through"))
    {
        flags |= 8;
    }
    Some((
        property("color"),
        property("background-color")
            .or((name.eq_ignore_ascii_case("mark")).then_some(MARK_BACKGROUND)),
        flags,
    ))
}

#[derive(Clone, Copy)]
struct LocatedTag<'a> {
    start: usize,
    tag: HtmlTag<'a>,
}

struct OpenSpan {
    start: usize,
    body_start: usize,
    fg: Option<u32>,
    bg: Option<u32>,
    flags: u8,
}

fn span_tag_name(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "strong" => Some("strong"),
        "b" => Some("b"),
        "em" => Some("em"),
        "i" => Some("i"),
        "u" => Some("u"),
        "s" => Some("s"),
        "del" => Some("del"),
        "code" => Some("code"),
        "kbd" => Some("kbd"),
        "span" => Some("span"),
        "mark" => Some("mark"),
        "sup" => Some("sup"),
        "sub" => Some("sub"),
        "a" => Some("a"),
        _ => None,
    }
}

/// Paired HTML tags, indexed by the opening tag's source offset.
pub struct HtmlSpans {
    line_len: usize,
    spans: std::collections::HashMap<usize, Span>,
}

impl HtmlSpans {
    pub fn new(line: &str) -> Self {
        Self::with_code(line, &super::text::CodeClosings::new(line, 0))
    }

    pub(super) fn with_code(line: &str, code: &super::text::CodeClosings) -> Self {
        let mut tags = Vec::new();
        let mut cursor = 0;
        while cursor < line.len() {
            let Some(relative) = line[cursor..].find('<') else {
                break;
            };
            let start = cursor + relative;
            if let Some(tag) = parse_tag_at(line, start) {
                cursor = tag.end;
                tags.push(LocatedTag { start, tag });
            } else {
                cursor = start + 1;
            }
        }

        // Pair complete code/kbd ranges first. An unmatched opener remains literal and
        // cannot hide later HTML spans.
        let mut pending_raw_closes: std::collections::HashMap<&'static str, Vec<usize>> =
            std::collections::HashMap::new();
        let mut raw_pairs = std::collections::HashMap::new();
        for (index, located) in tags.iter().enumerate().rev() {
            let Some(name @ ("code" | "kbd")) = span_tag_name(located.tag.name) else {
                continue;
            };
            if located.tag.closing {
                pending_raw_closes.entry(name).or_default().push(index);
            } else if !located.tag.self_closing {
                if let Some(close) = pending_raw_closes.get_mut(name).and_then(Vec::pop) {
                    raw_pairs.insert(index, close);
                }
            }
        }

        let mut spans = std::collections::HashMap::new();
        let mut open_by_name: std::collections::HashMap<&'static str, Vec<OpenSpan>> =
            std::collections::HashMap::new();
        let mut index = 0;
        let mut cursor = 0;
        while index < tags.len() {
            let located = tags[index];
            while cursor < located.start {
                let Some(next) = line[cursor..located.start].find(['\\', '`', '$']) else {
                    break;
                };
                let at = cursor + next;
                cursor = super::text::literal_end(code, line, at).unwrap_or(at + 1);
            }
            if cursor > located.start {
                index += 1;
                continue;
            }
            cursor = located.tag.end;
            let Some(name) = span_tag_name(located.tag.name) else {
                index += 1;
                continue;
            };
            if !located.tag.closing && !located.tag.self_closing && matches!(name, "code" | "kbd") {
                if let Some(&close_index) = raw_pairs.get(&index) {
                    let closing = tags[close_index];
                    let header = &line[located.start..located.tag.end];
                    if let Some((fg, bg, flags)) = span_style(name, header) {
                        spans.insert(
                            located.start,
                            Span {
                                body_start: located.tag.end,
                                body_end: closing.start,
                                end: closing.tag.end,
                                fg,
                                bg,
                                flags,
                            },
                        );
                    }
                    cursor = closing.tag.end;
                    index = close_index + 1;
                    continue;
                }
                index += 1;
                continue;
            }
            if located.tag.closing {
                if let Some(open) = open_by_name.get_mut(name).and_then(Vec::pop) {
                    spans.insert(
                        open.start,
                        Span {
                            body_start: open.body_start,
                            body_end: located.start,
                            end: located.tag.end,
                            fg: open.fg,
                            bg: open.bg,
                            flags: open.flags,
                        },
                    );
                }
            } else if !located.tag.self_closing {
                let header = &line[located.start..located.tag.end];
                if let Some((fg, bg, flags)) = span_style(name, header) {
                    open_by_name.entry(name).or_default().push(OpenSpan {
                        start: located.start,
                        body_start: located.tag.end,
                        fg,
                        bg,
                        flags,
                    });
                }
            }
            index += 1;
        }
        Self {
            line_len: line.len(),
            spans,
        }
    }

    /// Return a span relative to line[at..limit], when it closes before limit.
    pub fn at(&self, line: &str, at: usize, limit: usize) -> Option<Span> {
        if line.len() != self.line_len
            || at >= limit
            || limit > line.len()
            || !line.is_char_boundary(at)
            || !line.is_char_boundary(limit)
        {
            return None;
        }
        let span = *self.spans.get(&at)?;
        if span.end > limit {
            return None;
        }
        Some(Span {
            body_start: span.body_start - at,
            body_end: span.body_end - at,
            end: span.end - at,
            fg: span.fg,
            bg: span.bg,
            flags: span.flags,
        })
    }
}

pub fn html_span(source: &str) -> Option<Span> {
    HtmlSpans::new(source).at(source, 0, source.len())
}

fn css_property<'a>(style: &'a str, wanted: &str) -> Option<&'a str> {
    style.split(';').find_map(|declaration| {
        let (name, value) = declaration.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case(wanted)
            .then(|| value.trim())
    })
}

fn canonical_emphasis(fg: Option<u32>, bg: Option<u32>, flags: u8) -> Emphasis {
    if fg.is_none() && bg.is_none() {
        match flags {
            0 => return Emphasis::None,
            1 => return Emphasis::Bold,
            2 => return Emphasis::Italic,
            3 => return Emphasis::BoldItalic,
            16 => return Emphasis::Code,
            32 => return Emphasis::Link,
            64 => return Emphasis::Math,
            _ => {}
        }
    }
    Emphasis::Styled { fg, bg, flags }
}

fn emphasis_parts(emphasis: Emphasis) -> (Option<u32>, Option<u32>, u8) {
    match emphasis {
        Emphasis::Styled { fg, bg, flags } => (fg, bg, flags),
        Emphasis::Bold => (None, None, 1),
        Emphasis::BoldItalic => (None, None, 3),
        Emphasis::Italic => (None, None, 2),
        Emphasis::Code => (None, None, 16),
        Emphasis::Link => (None, None, 32),
        Emphasis::Math => (None, None, 64),
        Emphasis::None | Emphasis::Progress(_) | Emphasis::Footnote | Emphasis::Image { .. } => {
            (None, None, 0)
        }
    }
}

pub fn combine(inner: Emphasis, outer: Emphasis) -> Emphasis {
    if outer == Emphasis::None {
        return inner;
    }
    if inner == Emphasis::None {
        return outer;
    }
    if matches!(
        inner,
        Emphasis::Progress(_) | Emphasis::Footnote | Emphasis::Image { .. }
    ) {
        return inner;
    }
    if matches!(outer, Emphasis::Progress(_) | Emphasis::Footnote) {
        return outer;
    }
    let (inner_fg, inner_bg, inner_flags) = emphasis_parts(inner);
    let (outer_fg, outer_bg, outer_flags) = emphasis_parts(outer);
    canonical_emphasis(
        inner_fg.or(outer_fg),
        inner_bg.or(outer_bg),
        inner_flags | outer_flags,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_span_matches_its_own_close() {
        let s = "<span style=\"color:#abc\">甲<span>乙</span>丙</span>后";
        let span = html_span(s).unwrap();
        assert_eq!(&s[span.body_start..span.body_end], "甲<span>乙</span>丙");
        assert_eq!(span.fg, Some(0xaabbcc));
    }
    #[test]
    fn color_does_not_confuse_background() {
        let s = html_span("<mark style=\"background-color: rgb(255, 0, 0)\">重点</mark>").unwrap();
        assert_eq!(s.bg, Some(0xff0000));
        assert_eq!(s.fg, None);
    }
    #[test]
    fn cached_style_parsing_preserves_alignment_and_spaced_colors() {
        let (align, level, body) =
            aligned("  <h2 style='color: red; text-align : center'><strong>标题</strong></h2>\r\n")
                .unwrap();
        assert!(matches!(align, super::super::draw::Align::Center));
        assert_eq!(level, 2);
        assert_eq!(body, "<strong>标题</strong>");
        assert!(aligned("正文 text-align: center").is_none());
        let span =
            html_span("<span style='color : #abc; background-color : #123'>中文</span>").unwrap();
        assert_eq!(span.fg, Some(0xaabbcc));
        assert_eq!(span.bg, Some(0x112233));
    }

    #[test]
    fn block_alignment_accepts_html_align_attributes_and_prefers_css() {
        use super::super::draw::Align;
        assert_eq!(
            aligned("<p align=\"center\">居中 **内容🙂**</p>"),
            Some((Align::Center, 0, "居中 **内容🙂**".into()))
        );
        assert_eq!(
            aligned("<H2 id='title' ALIGN=RIGHT>标题</H2>"),
            Some((Align::Trailing, 2, "标题".into()))
        );
        assert_eq!(
            aligned("<p align=left style='color: red; TEXT-ALIGN: center !important'>正文</p>"),
            Some((Align::Center, 0, "正文".into()))
        );
        assert!(aligned("<p data-align='center'>正文</p>").is_none());
        assert!(aligned("<p align='center'>正文</h2>").is_none());
    }

    #[test]
    fn quoted_anchor_attributes_are_case_insensitive_and_bounded() {
        let source = "<A data-href='wrong' HREF = \"https://x.test/?a=1&amp;b=2\">label</A>";
        let header_end = source.find('>').unwrap() + 1;
        let header = &source[..header_end];
        assert_eq!(html_href(header), Some("https://x.test/?a=1&amp;b=2"));
        let span = html_span(source).unwrap();
        assert_eq!(span.flags, 32);
        assert_eq!(span.emphasis(), Emphasis::Link);
        assert_eq!(
            decode_html_entities(html_href(header).unwrap()),
            "https://x.test/?a=1&b=2"
        );
        assert!(html_span("<a data-href='x'>x</a>").is_none());
        assert!(html_span("<a hrefish='x'>x</a>").is_none());
        assert!(html_span("<a href=x>x</a>").is_none());
        assert!(html_span("<abbr href='x'>x</abbr>").is_none());
    }

    #[test]
    fn raw_code_kbd_and_script_tags_are_indexed() {
        for source in [
            "<CODE>let x = <strong>1</strong>;</CODE>",
            "<Kbd>Ctrl + <em>K</em></Kbd>",
        ] {
            let span = html_span(source).unwrap();
            assert_eq!(span.flags, 16);
            assert_eq!(span.emphasis(), Emphasis::Code);
        }
        for source in ["<sup>2</sup>", "<sub>i</sub>"] {
            let span = html_span(source).unwrap();
            assert_eq!(span.flags, 0);
            assert_eq!(span.emphasis(), Emphasis::None);
        }
    }

    #[test]
    fn html_index_shields_raw_code_and_keeps_later_tags_after_unmatched_code() {
        let source = "<mark>left <code></mark></code> right</mark>";
        let index = HtmlSpans::new(source);
        let mark = index.at(source, 0, source.len()).unwrap();
        assert_eq!(
            &source[mark.body_start..mark.body_end],
            "left <code></mark></code> right"
        );
        assert_eq!(mark.end, source.len());
        let code_start = source.find("<code>").unwrap();
        let code = index.at(source, code_start, source.len()).unwrap();
        assert_eq!(code.flags & 16, 16);
        assert!(
            source[code_start + code.body_start..code_start + code.body_end].contains("</mark>")
        );

        let source = "`<code>` <b>ok</b>";
        let index = HtmlSpans::new(source);
        assert!(index
            .at(source, source.find("<code>").unwrap(), source.len())
            .is_none());
        let bold_start = source.find("<b>").unwrap();
        let bold = index.at(source, bold_start, source.len()).unwrap();
        assert_eq!(
            &source[bold_start + bold.body_start..bold_start + bold.body_end],
            "ok"
        );

        let repeated = "<code>".repeat(20_000);
        let index = HtmlSpans::new(&repeated);
        assert!(index.at(&repeated, 0, repeated.len()).is_none());

        let repeated = "<span>x</span>".repeat(5_000);
        let index = HtmlSpans::new(&repeated);
        let span = index.at(&repeated, 0, repeated.len()).unwrap();
        assert_eq!(&repeated[span.body_start..span.body_end], "x");
    }

    #[test]
    fn br_length_and_generic_tag_length_skip_quoted_delimiters() {
        for source in ["<br>", "<BR/>", "<br />", "<br class='x>y'>tail"] {
            let length = html_br_length(source).unwrap();
            assert_eq!(&source[..length], source.split("tail").next().unwrap());
        }
        assert!(html_br_length("<bravo>").is_none());
        assert!(html_br_length("<bracket>").is_none());
        let tag = "<span title='a>b'>";
        assert_eq!(html_tag_length(&format!("{tag}body")), Some(tag.len()));
    }

    #[test]
    fn requested_html_entities_decode_and_invalid_ones_stay_literal() {
        let cases = [
            ("&amp;", '&'),
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&quot;", '"'),
            ("&apos;", '\''),
            ("&nbsp;", '\u{00a0}'),
            ("&mdash;", '\u{2014}'),
            ("&ndash;", '\u{2013}'),
            ("&hellip;", '\u{2026}'),
            ("&copy;", '\u{00a9}'),
            ("&reg;", '\u{00ae}'),
            ("&trade;", '\u{2122}'),
            ("&#8212;", '\u{2014}'),
            ("&#x2014;", '\u{2014}'),
        ];
        for (entity, expected) in cases {
            assert_eq!(html_entity(entity), Some((entity.len(), expected)));
            assert_eq!(decode_html_entities(entity), expected.to_string());
        }
        let with_zeroes = format!("&#{}65;", "0".repeat(100));
        assert_eq!(html_entity(&with_zeroes), Some((with_zeroes.len(), 'A')));
        for invalid in [
            "&unknown;",
            "&amp",
            "&#;",
            "&#xGG;",
            "&#12abc;",
            "&#1114112;",
        ] {
            assert!(html_entity(invalid).is_none(), "{invalid}");
            assert_eq!(decode_html_entities(invalid), invalid);
        }
    }

    #[test]
    fn emphasis_combine_preserves_variants_and_prefers_inner_colors() {
        let inner = Emphasis::Styled {
            fg: Some(0x112233),
            bg: Some(0x445566),
            flags: 2,
        };
        let outer = Emphasis::Styled {
            fg: Some(0xaabbcc),
            bg: Some(0xddeeff),
            flags: 8,
        };
        assert_eq!(combine(inner, Emphasis::None), inner);
        assert_eq!(combine(Emphasis::None, Emphasis::Code), Emphasis::Code);
        assert_eq!(
            combine(inner, outer),
            Emphasis::Styled {
                fg: Some(0x112233),
                bg: Some(0x445566),
                flags: 10,
            }
        );
        assert_eq!(
            combine(Emphasis::Code, Emphasis::Link),
            Emphasis::Styled {
                fg: None,
                bg: None,
                flags: 48,
            }
        );
        assert_eq!(
            combine(Emphasis::Progress(5), Emphasis::Bold),
            Emphasis::Progress(5)
        );
    }
}

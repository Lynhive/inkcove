//! Electron 版持久化的 highlight/details 块，映射到普通的富文本子块上。
//! 分隔符保留在源码里，读取时从不重新序列化。
use super::{
    document::{Block, RangedBlock},
    editor::TextBuffer,
};
use mochi_core::foundation::html::{escape_attribute, unescape_attribute};
use std::ops::Range;

pub const HEADER_HEIGHT: f32 = 34.0;
pub const INDENT: f32 = 16.0;
pub const COLORS: &[(&str, &str, u32, u32)] = &[
    ("gray", "surfaces.color.gray", 0xf3f4f6, 0xd1d5db),
    ("yellow", "surfaces.color.yellow", 0xfff7d6, 0xf4d35e),
    ("green", "surfaces.color.green", 0xeaf7ed, 0x95d5a6),
    ("blue", "surfaces.color.blue", 0xeaf3ff, 0x93c5fd),
    ("red", "surfaces.color.red", 0xfff0f0, 0xfca5a5),
    ("purple", "surfaces.color.purple", 0xf4efff, 0xc4b5fd),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Highlight,
    Details,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Toggle,
    Title,
    Color(String),
    Unwrap,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Container {
    pub kind: Kind,
    pub title: String,
    pub color: String,
    pub open: bool,
    pub header: Range<usize>,
    pub body: Range<usize>,
    pub footer: Range<usize>,
}

/// 标准 Markdown / GitHub README 中常见的 `<div align="center">...</div>` / `<center>...</center>` 对齐包裹块。
/// 只在渲染层隐藏包裹标签并应用对齐，绝不修改原文件源码。
#[derive(Debug, Clone, PartialEq)]
pub struct AlignedRegion {
    pub align: super::draw::Align,
    pub header: Range<usize>,
    pub body: Range<usize>,
    pub footer: Range<usize>,
}

pub fn attribute(source: &str, name: &str) -> Option<String> {
    static ATTRS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let regex = ATTRS.get_or_init(|| {
        regex::Regex::new(r#"([\w-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#).unwrap()
    });
    regex
        .captures_iter(source)
        .find(|c| c[1].eq_ignore_ascii_case(name))
        .map(|c| {
            let value = c.get(2).or(c.get(3)).or(c.get(4)).unwrap().as_str();
            unescape_attribute(value)
        })
}

fn default_title(kind: Kind) -> String {
    mochi_i18n::text(match kind {
        Kind::Details => "ui.containers.default_details",
        Kind::Highlight => "ui.containers.default_tips",
    })
    .to_owned()
}

pub fn escape(value: &str) -> String {
    escape_attribute(value)
}

impl Container {
    pub fn colors(&self) -> (u32, u32) {
        COLORS
            .iter()
            .find(|(name, ..)| *name == self.color)
            .map(|(_, _, bg, border)| (*bg, *border))
            .or_else(|| super::styles::color(&self.color).map(|c| (c, c)))
            .unwrap_or((COLORS[0].2, COLORS[0].3))
    }
    fn opening(&self, newline: &str) -> String {
        self.opening_with_style(newline, false)
    }

    fn opening_with_style(&self, newline: &str, html_comment: bool) -> String {
        match self.kind {
            Kind::Highlight if html_comment => format!(
                "<!-- mochi-highlight color=\"{}\" title=\"{}\" -->{newline}",
                escape(&self.color),
                escape(&self.title)
            ),
            Kind::Highlight => format!(
                ":::mochi-highlight color=\"{}\" title=\"{}\"{newline}",
                escape(&self.color),
                escape(&self.title)
            ),
            Kind::Details => format!(
                "<details{}>{newline}<summary>{}</summary>{newline}",
                if self.open { " open" } else { "" },
                escape(&self.title)
            ),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenStyle {
    Directive,
    Comment,
    Details,
}

/// Both container syntaxes use standalone delimiters. Ignore physical lines
/// inside a generic comment, while leaving its opener available to the
/// mochi-highlight handler and preserving every original byte offset.
fn structural_lines(source: &str) -> impl Iterator<Item = (usize, usize, &str)> {
    let comments = mochi_core::markdown_scan::html_comment_ranges(source);
    let mut comments = comments.into_iter().peekable();
    let mut offset = 0;
    let mut fence: Option<(char, usize)> = None;
    source.split_inclusive('\n').filter_map(move |raw| {
        let start = offset;
        offset += raw.len();
        let line = raw.trim();
        let token = start + raw.len() - raw.trim_start().len();
        while comments.peek().is_some_and(|range| range.end <= token) {
            comments.next();
        }
        if comments
            .peek()
            .is_some_and(|range| range.start < token && token < range.end)
        {
            return None;
        }
        if let Some((marker, count)) = fence {
            let n = line.chars().take_while(|c| *c == marker).count();
            if n >= count && line[n..].trim().is_empty() {
                fence = None;
            }
            return None;
        }
        if let Some((marker, count, _)) = super::document::fence_open(line) {
            fence = Some((marker, count));
            return None;
        }
        Some((start, offset, raw))
    })
}

pub fn scan(source: &str) -> Vec<Container> {
    let mut out = Vec::new();
    let mut stack: Vec<(Container, bool, OpenStyle)> = Vec::new();
    for (start, offset, raw) in structural_lines(source) {
        let line = raw.trim();
        let comment = line
            .strip_prefix("<!--")
            .and_then(|body| body.strip_suffix("-->"))
            .map(str::trim);
        let open_kind = if line.starts_with(":::mochi-highlight")
            && line[18..].chars().next().is_none_or(char::is_whitespace)
        {
            Some((Kind::Highlight, OpenStyle::Directive))
        } else if comment
            .and_then(|body| body.strip_prefix("mochi-highlight"))
            .is_some_and(|attrs| attrs.chars().next().is_none_or(char::is_whitespace))
        {
            Some((Kind::Highlight, OpenStyle::Comment))
        } else if line == "<details>" || (line.starts_with("<details ") && line.ends_with('>')) {
            Some((Kind::Details, OpenStyle::Details))
        } else {
            None
        };
        if let Some((kind, open_style)) = open_kind {
            stack.push((
                Container {
                    kind,
                    title: attribute(line, "title").unwrap_or_else(|| default_title(kind)),
                    color: attribute(line, "color").unwrap_or_else(|| "gray".into()),
                    open: kind == Kind::Highlight
                        || line
                            .trim_end_matches('>')
                            .split_whitespace()
                            .skip(1)
                            .any(|v| v == "open" || v.starts_with("open=")),
                    header: start..offset,
                    body: offset..offset,
                    footer: offset..offset,
                },
                false,
                open_style,
            ));
            continue;
        }
        let Some((panel, wrapped, open_style)) = stack.last_mut() else {
            continue;
        };
        if panel.kind == Kind::Details && panel.body.start == start {
            if let Some(summary) = line
                .strip_prefix("<summary>")
                .and_then(|s| s.strip_suffix("</summary>"))
            {
                panel.title = unescape_attribute(summary);
                panel.header.end = offset;
                panel.body.start = offset;
                continue;
            }
            if line.starts_with("<div ")
                && attribute(line, "data-type").as_deref() == Some("details-content")
            {
                panel.header.end = offset;
                panel.body.start = offset;
                *wrapped = true;
                continue;
            }
        }
        let is_comment_close = comment == Some("/mochi-highlight");
        let closes = (*open_style == OpenStyle::Directive && line == ":::")
            || (*open_style == OpenStyle::Comment && is_comment_close)
            || (*open_style == OpenStyle::Details && line == "</details>");
        if closes {
            let (mut panel, wrapped, _) = stack.pop().unwrap();
            let body_end = if wrapped {
                let body = &source[panel.body.start..start];
                body.trim_end()
                    .strip_suffix("</div>")
                    .map(|s| panel.body.start + s.len())
                    .unwrap_or(start)
            } else {
                start
            };
            panel.body.end = body_end;
            panel.footer = body_end..(start + raw.trim_end_matches(['\r', '\n']).len());
            out.push(panel);
        }
    }
    out.sort_by_key(|p| p.header.start);
    out
}

fn parse_align_value(value: &str) -> Option<super::draw::Align> {
    match value.trim().to_ascii_lowercase().as_str() {
        "center" => Some(super::draw::Align::Center),
        "right" => Some(super::draw::Align::Trailing),
        "left" => Some(super::draw::Align::Leading),
        _ => None,
    }
}

fn aligned_open_tag(line: &str) -> Option<(super::draw::Align, bool)> {
    if line.eq_ignore_ascii_case("<center>") {
        return Some((super::draw::Align::Center, true));
    }
    let is_div = line.len() > 5
        && line
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("<div"))
        && line[4..].chars().next().is_some_and(char::is_whitespace)
        && line.ends_with('>')
        && !line.to_ascii_lowercase().contains("</div>");
    if !is_div || attribute(line, "data-type").as_deref() == Some("details-content") {
        return None;
    }
    let align = attribute(line, "align")
        .and_then(|v| parse_align_value(&v))
        .or_else(|| {
            let style = attribute(line, "style")?;
            style.split(';').find_map(|decl| {
                let (k, v) = decl.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case("text-align")
                    .then(|| parse_align_value(v))
                    .flatten()
            })
        })?;
    Some((align, false))
}

pub fn scan_aligned(source: &str) -> Vec<AlignedRegion> {
    let mut out = Vec::new();
    // (region, is_center_tag, nested_plain_div_depth)
    let mut stack: Vec<(AlignedRegion, bool, usize)> = Vec::new();
    for (start, offset, raw) in structural_lines(source) {
        let line = raw.trim();
        if let Some((align, is_center)) = aligned_open_tag(line) {
            stack.push((
                AlignedRegion {
                    align,
                    header: start..offset,
                    body: offset..offset,
                    footer: offset..offset,
                },
                is_center,
                0,
            ));
            continue;
        }
        if let Some((_, is_center, nested_divs)) = stack.last_mut() {
            let is_plain_div_open = !*is_center
                && (line.eq_ignore_ascii_case("<div>")
                    || (line.len() > 5
                        && line
                            .get(..4)
                            .is_some_and(|p| p.eq_ignore_ascii_case("<div"))
                        && line[4..].chars().next().is_some_and(char::is_whitespace)
                        && line.ends_with('>')
                        && !line.to_ascii_lowercase().contains("</div>")));
            if is_plain_div_open {
                *nested_divs += 1;
                continue;
            }
            if !*is_center && line.eq_ignore_ascii_case("</div>") {
                if *nested_divs > 0 {
                    *nested_divs -= 1;
                    continue;
                }
                let (mut region, _, _) = stack.pop().unwrap();
                region.body.end = start;
                region.footer = start..(start + raw.trim_end_matches(['\r', '\n']).len());
                out.push(region);
                continue;
            }
            if *is_center && line.eq_ignore_ascii_case("</center>") {
                let (mut region, _, _) = stack.pop().unwrap();
                region.body.end = start;
                region.footer = start..(start + raw.trim_end_matches(['\r', '\n']).len());
                out.push(region);
                continue;
            }
        }
    }
    out.sort_by_key(|r| r.header.start);
    out
}

pub fn project(source: &str, blocks: &mut Vec<RangedBlock>) {
    let body_start = blocks.first().map(|b| b.start).unwrap_or(source.len());
    let panels = scan(source)
        .into_iter()
        .filter(|p| p.header.start >= body_start)
        .collect::<Vec<_>>();
    let aligned = scan_aligned(source)
        .into_iter()
        .filter(|r| r.header.start >= body_start)
        .collect::<Vec<_>>();
    if !aligned.is_empty() {
        blocks.retain(|b| {
            !aligned.iter().any(|r| {
                (r.header.start <= b.start && b.start < r.header.end)
                    || (r.footer.start <= b.start && b.end <= r.footer.end)
                    || (matches!(b.block, Block::Blank)
                        && (b.start == r.body.start
                            || (b.start >= r.body.start
                                && b.end < r.footer.start
                                && source.get(b.end..r.footer.start).is_some_and(|gap| {
                                    gap.trim().is_empty() && gap.matches('\n').count() <= 1
                                }))))
            })
        });
    }
    if panels.is_empty() {
        return;
    }
    blocks.retain(|b| {
        !panels.iter().any(|p| {
            (p.header.start <= b.start && b.start < p.header.end)
                || (p.footer.start <= b.start && b.end <= p.footer.end)
        })
    });
    for panel in panels {
        let end = source[..panel.header.end]
            .trim_end_matches(['\r', '\n'])
            .len();
        blocks.push(RangedBlock {
            start: panel.header.start,
            end,
            block: Block::Container(panel.clone()),
        });
        // 空容器在结束符前也保留一个可编辑的空段落。
        if panel.body.is_empty() {
            blocks.push(RangedBlock {
                start: panel.body.start,
                end: panel.body.start,
                block: Block::Blank,
            });
        }
    }
    blocks.sort_by_key(|b| b.start);
}

pub fn insert(buffer: &mut TextBuffer, kind: Kind) {
    let newline = if buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let (a, b) = buffer.selection();
    let (start, _) = super::format::line_range(buffer.text(), a);
    let (_, mut end) = super::format::line_range(buffer.text(), b);
    if buffer.text().as_bytes().get(end.wrapping_sub(1)) == Some(&b'\r') {
        end -= 1;
    }
    let panel = Container {
        kind,
        title: default_title(kind),
        color: "gray".into(),
        open: true,
        header: 0..0,
        body: 0..0,
        footer: 0..0,
    };
    let opening = panel.opening(newline);
    let closing = if kind == Kind::Details {
        "</details>"
    } else {
        ":::"
    };
    let body = buffer.text()[start..end].to_owned();
    let tail_nl = if end == buffer.text().len() {
        newline
    } else {
        ""
    };
    let content = format!("{opening}{body}{newline}{closing}{tail_nl}");
    let cursor = opening.len() + a - start;
    buffer.replace_range_select(start..end, &content, cursor..cursor);
}

pub fn insert_comment_highlight(buffer: &mut TextBuffer) {
    let newline = if buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let (a, b) = buffer.selection();
    let (start, _) = super::format::line_range(buffer.text(), a);
    let (_, mut end) = super::format::line_range(buffer.text(), b);
    if buffer.text().as_bytes().get(end.wrapping_sub(1)) == Some(&b'\r') {
        end -= 1;
    }
    let panel = Container {
        kind: Kind::Highlight,
        title: default_title(Kind::Highlight),
        color: "gray".into(),
        open: true,
        header: 0..0,
        body: 0..0,
        footer: 0..0,
    };
    let opening = panel.opening_with_style(newline, true);
    let closing = "<!-- /mochi-highlight -->";
    let body = buffer.text()[start..end].to_owned();
    let tail_nl = if end == buffer.text().len() {
        newline
    } else {
        ""
    };
    let content = format!("{opening}{body}{newline}{closing}{tail_nl}");
    let cursor = opening.len() + a - start;
    buffer.replace_range_select(start..end, &content, cursor..cursor);
}

pub fn update(buffer: &mut TextBuffer, panel: &Container) {
    let newline = if buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let html_comment = panel.kind == Kind::Highlight
        && buffer
            .text()
            .get(panel.header.clone())
            .is_some_and(|h| h.trim_start().starts_with("<!--"));
    let mut opening = panel.opening_with_style(newline, html_comment);
    // 保留旧版 Electron 笔记生成的可选 HTML body 包装层。
    if buffer.text()[panel.header.clone()].contains("details-content") {
        opening.push_str(&format!("<div data-type=\"details-content\">{newline}"));
    }
    buffer.replace_range_select(panel.header.clone(), &opening, 0..0);
}

pub fn unwrap(buffer: &mut TextBuffer, panel: &Container) {
    let body = buffer.text()[panel.body.clone()]
        .trim_end_matches(['\r', '\n'])
        .to_owned();
    buffer.replace_range_select(panel.header.start..panel.footer.end, &body, 0..0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_cannot_open_a_container_or_consume_its_closing_delimiter() {
        let source = concat!(
            "<!-- hidden\r\n<center>\r\n<details>\r\n</details>\r\n</center>\r\n-->\r\n",
            "<!-- mochi-highlight title=\"Real\" -->\r\n",
            "<center>\r\n<!-- example\r\n</center>\r\n```\r\n-->\r\n",
            "正文\r\n</center>\r\n<!-- /mochi-highlight -->"
        );
        let panels = scan(source);
        assert_eq!(panels.len(), 1);
        assert_eq!(panels[0].title, "Real");
        let aligned = scan_aligned(source);
        assert_eq!(aligned.len(), 1);
        assert!(source[aligned[0].body.clone()].contains("正文"));
        assert!(scan("<!-->").is_empty());
    }

    #[test]
    fn html_comment_highlight_roundtrips_without_breaking_standard_markdown() {
        let raw = "前文\n重点内容\n后文";
        let mut buffer = TextBuffer::new(raw);
        buffer.set_cursor(raw.find("重点").unwrap(), false);
        insert_comment_highlight(&mut buffer);
        let expected_tips = escape(mochi_i18n::text("ui.containers.default_tips"));
        assert!(buffer.text().contains(&format!(
            "<!-- mochi-highlight color=\"gray\" title=\"{expected_tips}\" -->"
        )));
        assert!(buffer.text().contains("<!-- /mochi-highlight -->"));
        let mut panel = scan(buffer.text()).remove(0);
        assert_eq!(panel.kind, Kind::Highlight);
        assert_eq!(panel.title, mochi_i18n::text("ui.containers.default_tips"));
        panel.color = "blue".into();
        panel.title = "核心结论".into();
        update(&mut buffer, &panel);
        assert!(buffer
            .text()
            .contains("<!-- mochi-highlight color=\"blue\" title=\"核心结论\" -->"));
        let panel = scan(buffer.text()).remove(0);
        assert_eq!(panel.color, "blue");
        assert_eq!(panel.title, "核心结论");
        unwrap(&mut buffer, &panel);
        assert_eq!(buffer.text(), raw);
    }
    #[test]
    fn electron_highlights_and_nested_details_keep_exact_child_ranges() {
        let source = ":::mochi-highlight color=\"blue\" title=\"A &amp; B\"\r\n**正文**\r\n<details open>\r\n<summary>标题</summary>\r\n内容\r\n</details>\r\n:::";
        let parsed = super::super::document::parse_ranged(source);
        let panels = scan(source);
        assert_eq!(panels.len(), 2);
        assert_eq!(panels[0].title, "A & B");
        assert!(panels[1].open);
        for value in ["**正文**", "内容"] {
            let block = parsed
                .blocks
                .iter()
                .find(|b| &source[b.start..b.end] == value)
                .unwrap();
            assert!(matches!(block.block, Block::Paragraph(_)));
        }
        assert!(!parsed.blocks.iter().any(
            |b| matches!(&b.block, Block::Paragraph(s) if s.contains("summary") || s == ":::")
        ));
    }
    #[test]
    fn fences_and_unclosed_containers_remain_literal() {
        for source in [
            "```text\n:::mochi-highlight\nx\n:::\n```",
            ":::mochi-highlight title=\"unfinished\"\nx",
            "<details>\n<summary>x</summary>",
        ] {
            assert!(scan(source).is_empty());
        }
    }
    #[test]
    fn insert_edit_unwrap_and_undo_preserve_unicode_and_crlf() {
        for kind in [Kind::Highlight, Kind::Details] {
            let raw = "前文\r\n**正文😀**\r\n后文";
            let mut buffer = TextBuffer::new(raw);
            buffer.set_cursor(raw.find("正文").unwrap(), false);
            insert(&mut buffer, kind);
            let inserted = buffer.text().to_owned();
            let mut panel = scan(buffer.text()).remove(0);
            panel.title = "新的 <标题> & \"名称\"".into();
            update(&mut buffer, &panel);
            assert_eq!(scan(buffer.text())[0].title, panel.title);
            assert!(buffer.text().contains("**正文😀**\r\n"));
            buffer.undo();
            assert_eq!(buffer.text(), inserted);
            let panel = scan(buffer.text()).remove(0);
            unwrap(&mut buffer, &panel);
            assert_eq!(buffer.text(), raw);
            buffer.undo();
            assert_eq!(buffer.text(), inserted);
            buffer.undo();
            assert_eq!(buffer.text(), raw);
        }
    }

    #[test]
    fn insert_at_eof_appends_trailing_newline_for_clean_escape_below() {
        for kind in [Kind::Highlight, Kind::Details] {
            let mut empty_buf = TextBuffer::new("");
            insert(&mut empty_buf, kind);
            assert!(
                empty_buf.text().ends_with('\n'),
                "EOF container must end with newline: {:?}",
                empty_buf.text()
            );
            let mut tail_buf = TextBuffer::new("末尾段落");
            tail_buf.set_cursor(tail_buf.text().len(), false);
            insert(&mut tail_buf, kind);
            assert!(tail_buf.text().ends_with('\n'));
        }
    }
}

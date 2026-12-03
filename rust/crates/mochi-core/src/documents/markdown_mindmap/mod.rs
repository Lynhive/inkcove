//! Markdown（`.md` / `.mc`）与 `MindMapDocument` 的双向精确映射，
//! 以及感知代码块围栏的演示文稿分页切分（`##` / `---`）。

use std::collections::HashMap;

use crate::markdown_lite::{
    atx_heading_prefix, frontmatter_boundary, is_code_fence_close, parse_code_fence_open,
    CodeFence, FrontmatterBoundary, FrontmatterPolicy,
};
use crate::mindmap::{MindMapDocument, NodePosition};

const ATTR_KIND: &str = "MOCHI_KIND";
const ATTR_MARKER: &str = "MOCHI_MARKER";
const ATTR_SLOT: &str = "MOCHI_SLOT";

const KIND_H1_ROOT: &str = "h1_root";
const KIND_DOC_ROOT: &str = "doc_root";
const KIND_HEADING: &str = "heading";
const KIND_LIST: &str = "list";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootMode {
    /// Document had a single `#` H1 heading (no earlier `##`..`######`), mapped to the map root.
    SingleH1 {
        pre_h1_raw: String,
        raw_title: String,
        display_title: String,
    },
    /// Document had zero or multiple `#` headings; map root is a virtual document node.
    VirtualDocRoot {
        initial_title: String,
        child_heading_base: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodySegment {
    Raw(String),
    ListSlot(usize),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SectionMeta {
    pub segments: Vec<BodySegment>,
    pub slot_count: usize,
    pub raw_title: String,
    pub display_title: String,
    pub original_level: usize,
    pub original_parent_id: String,
    pub tight_before: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListNodeMeta {
    pub raw_text: String,
    pub display_text: String,
    /// Indented non-list continuation lines attached to this list item (stripped of item base indent).
    pub continuation_lines: Vec<String>,
}

/// Preserved structural & prose metadata allowing lossless `MindMapDocument -> Markdown` write-back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownProjectionMeta {
    pub crlf: bool,
    pub trailing_newline: bool,
    pub frontmatter: String,
    pub root_mode: RootMode,
    pub sections: HashMap<String, SectionMeta>,
    pub list_nodes: HashMap<String, ListNodeMeta>,
}

/// A presentation slide from a `.md` or `.mc` document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownSlide {
    pub index: usize,
    pub title: String,
    pub markdown: String,
    pub byte_offset: usize,
    pub is_cover: bool,
}

#[derive(Debug, Clone)]
struct ParsedSection {
    id: String,
    level: usize,
    raw_title: String,
    display_title: String,
    tight_before: bool,
    body_lines: Vec<String>,
}

#[derive(Debug, Clone)]
struct ParsedListItem {
    id: String,
    marker: String,
    raw_text: String,
    display_text: String,
    continuation_lines: Vec<String>,
    children: Vec<ParsedListItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FenceState {
    None,
    Code { ch: char, count: usize },
    MathBlock,
    Container { count: usize },
}

fn step_fence_state(state: FenceState, line: &str) -> FenceState {
    let trimmed = line.trim_start();
    match state {
        FenceState::None => {
            if let Some(fence) = parse_code_fence_open(trimmed) {
                FenceState::Code {
                    ch: fence.marker,
                    count: fence.length,
                }
            } else if is_math_fence_line(trimmed) {
                FenceState::MathBlock
            } else if let Some(count) = parse_container_open(trimmed) {
                FenceState::Container { count }
            } else {
                FenceState::None
            }
        }
        FenceState::Code { ch, count } => {
            if is_code_fence_close(
                trimmed,
                CodeFence {
                    marker: ch,
                    length: count,
                },
            ) {
                FenceState::None
            } else {
                state
            }
        }
        FenceState::MathBlock => {
            if trimmed.trim_end().ends_with("$$") {
                FenceState::None
            } else {
                FenceState::MathBlock
            }
        }
        FenceState::Container { count } => {
            if is_container_close(trimmed, count) {
                FenceState::None
            } else {
                state
            }
        }
    }
}

fn is_math_fence_line(trimmed: &str) -> bool {
    if !trimmed.starts_with("$$") {
        return false;
    }
    let after = trimmed[2..].trim();
    after.is_empty() || !after.ends_with("$$")
}

fn parse_container_open(trimmed: &str) -> Option<usize> {
    let count = trimmed.chars().take_while(|&c| c == ':').count();
    if count >= 3 && !trimmed[count..].trim().is_empty() {
        Some(count)
    } else {
        None
    }
}

fn is_container_close(trimmed: &str, min_count: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == ':').count();
    count >= min_count && trimmed[count..].trim().is_empty()
}

/// Splits leading YAML frontmatter (`--- ... ---`) from the body, returning `(frontmatter, body)`.
pub fn split_leading_frontmatter(normalized: &str) -> (&str, &str) {
    match frontmatter_boundary(normalized, FrontmatterPolicy::markdown()) {
        FrontmatterBoundary::Closed { end, .. } => {
            // Preserve exact byte slices so unedited source keeps its original line endings.
            (&normalized[..end], &normalized[end..])
        }
        FrontmatterBoundary::Absent | FrontmatterBoundary::Unclosed { .. } => ("", normalized),
    }
}

/// Strips CommonMark optional closing `#` sequence (only when preceded by whitespace or all `#`s,
/// preserving titles such as `C#` or `F#`).
pub fn strip_trailing_atx_hashes(text: &str) -> &str {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "";
    }
    let without_hashes = trimmed.trim_end_matches('#');
    if without_hashes.is_empty() {
        return "";
    }
    if without_hashes.len() < trimmed.len() && without_hashes.ends_with([' ', '\t']) {
        without_hashes.trim_end()
    } else {
        trimmed
    }
}

fn is_known_inline_html_tag(name: &str) -> bool {
    matches!(
        name,
        "strong"
            | "b"
            | "em"
            | "i"
            | "u"
            | "s"
            | "del"
            | "ins"
            | "strike"
            | "code"
            | "tt"
            | "samp"
            | "kbd"
            | "var"
            | "mark"
            | "span"
            | "font"
            | "small"
            | "big"
            | "sub"
            | "sup"
            | "a"
            | "abbr"
            | "cite"
            | "q"
            | "dfn"
            | "ruby"
            | "rt"
            | "rp"
            | "br"
            | "wbr"
    )
}

/// Attempts to parse an inline HTML tag (`<strong ...>`, `</strong>`, `<br/>`) starting at `s`.
/// Returns `(byte_len, is_line_break)` when `s` begins with a recognized inline HTML tag, leaving
/// non-HTML angle brackets such as `Vec<u8>` or `<access_code>` untouched.
pub fn match_inline_html_tag(s: &str) -> Option<(usize, bool)> {
    let inner = s.strip_prefix('<')?;
    let close_end = inner.find('>')?;
    let tag_content = inner[..close_end].trim();
    if tag_content.is_empty() {
        return None;
    }
    let body = tag_content
        .strip_prefix('/')
        .map(str::trim_start)
        .unwrap_or(tag_content);
    let body = body.strip_suffix('/').map(str::trim_end).unwrap_or(body);
    let name_len = body
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    if name_len == 0 {
        return None;
    }
    let after_name = &body[name_len..];
    if !after_name.is_empty() && !after_name.starts_with(|c: char| c.is_ascii_whitespace()) {
        return None;
    }
    let lower_name = body[..name_len].to_ascii_lowercase();
    if !is_known_inline_html_tag(&lower_name) {
        return None;
    }
    Some((1 + close_end + 1, lower_name == "br"))
}

/// Decodes common HTML entities (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&#39;`, `&nbsp;`, numeric)
/// starting at `s`. Returns `(byte_len, decoded_char)`.
pub fn match_html_entity(s: &str) -> Option<(usize, char)> {
    let rest = s.strip_prefix('&')?;
    let semi = rest.get(..12.min(rest.len())).unwrap_or(rest).find(';')?;
    let entity = &rest[..semi];
    let ch = match entity {
        "amp" | "AMP" => '&',
        "lt" | "LT" => '<',
        "gt" | "GT" => '>',
        "quot" | "QUOT" => '"',
        "apos" | "#39" => '\'',
        "nbsp" | "NBSP" => ' ',
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            u32::from_str_radix(&entity[2..], 16)
                .ok()
                .and_then(char::from_u32)?
        }
        _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32)?,
        _ => return None,
    };
    Some((1 + semi + 1, ch))
}

fn find_unescaped_marker(s: &str, marker: &str) -> Option<usize> {
    let mut offset = 0usize;
    while let Some(pos) = s[offset..].find(marker) {
        let idx = offset + pos;
        let backslashes = s[..idx].bytes().rev().take_while(|&b| b == b'\\').count();
        if backslashes % 2 == 1 {
            offset = idx + marker.len();
            continue;
        }
        if marker.len() == 1 && s[idx..].starts_with(&marker.repeat(2)) {
            offset = idx + 2;
            continue;
        }
        return Some(idx);
    }
    None
}

fn match_markdown_link(s: &str) -> Option<(usize, &str)> {
    let label_src = s.strip_prefix('[')?;
    let mut depth = 1usize;
    let mut i = 0usize;
    let bytes = label_src.as_bytes();
    let mut label_end = None;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'[' {
            depth += 1;
        } else if bytes[i] == b']' {
            depth -= 1;
            if depth == 0 {
                label_end = Some(i);
                break;
            }
        }
        i += 1;
    }
    let label_end = label_end?;
    let after_bracket = label_src.get(label_end + 1..)?;
    let url_src = after_bracket.strip_prefix('(')?;
    let mut paren_depth = 1usize;
    let mut j = 0usize;
    let ubytes = url_src.as_bytes();
    while j < ubytes.len() {
        if ubytes[j] == b'\\' && j + 1 < ubytes.len() {
            j += 2;
            continue;
        }
        if ubytes[j] == b'(' {
            paren_depth += 1;
        } else if ubytes[j] == b')' {
            paren_depth -= 1;
            if paren_depth == 0 {
                let total = 1 + label_end + 2 + j + 1;
                return Some((total, &label_src[..label_end]));
            }
        }
        j += 1;
    }
    None
}

fn clean_inline_inner(s: &str, depth: usize) -> String {
    if depth > 12 || s.is_empty() {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < s.len() {
        let rest = &s[i..];

        // 1. HTML comments / Mochi block markers `<!-- ... -->`
        if rest.starts_with("<!--") {
            if let Some(end) = rest.find("-->") {
                i += end + 3;
                continue;
            }
        }

        // 2. Backslash escape before ASCII punctuation (`1\. ` -> `1. `, `\_` -> `_`, etc.)
        if let Some(after_slash) = rest.strip_prefix('\\') {
            if let Some(ch) = after_slash.chars().next() {
                if ch.is_ascii_punctuation() {
                    out.push(ch);
                    i += 1 + ch.len_utf8();
                    continue;
                }
            }
        }

        // 3. Inline backtick code spans (`` `code` ``) — preserve literal interior
        if rest.starts_with('`') {
            let ticks = rest.bytes().take_while(|&b| b == b'`').count();
            let after_open = &rest[ticks..];
            let mut search = 0usize;
            let mut found_close = None;
            while let Some(pos) = after_open[search..].find('`') {
                let idx = search + pos;
                let run = after_open[idx..].bytes().take_while(|&b| b == b'`').count();
                if run == ticks {
                    found_close = Some(idx);
                    break;
                }
                search = idx + run;
            }
            if let Some(close_idx) = found_close {
                let code_inner = &after_open[..close_idx];
                let trimmed_code = if code_inner.len() >= 2
                    && code_inner.starts_with(' ')
                    && code_inner.ends_with(' ')
                    && code_inner.bytes().any(|b| b != b' ')
                {
                    &code_inner[1..code_inner.len() - 1]
                } else {
                    code_inner
                };
                out.push_str(trimmed_code);
                i += ticks + close_idx + ticks;
                continue;
            }
        }

        // 4. Wiki embeds / links (`![[target|alias]]` / `[[target|alias]]`)
        if let Some(wiki_rest) = rest.strip_prefix("![[").or_else(|| rest.strip_prefix("[[")) {
            let prefix_len = rest.len() - wiki_rest.len();
            if let Some(close) = wiki_rest.find("]]") {
                let inner = &wiki_rest[..close];
                let alias = inner.rsplit('|').next().unwrap_or(inner).trim();
                out.push_str(alias);
                i += prefix_len + close + 2;
                continue;
            }
        }

        // 5. Markdown images & links (`![alt](url)` / `[label](url)`)
        if rest.starts_with("![") {
            if let Some((len, alt)) = match_markdown_link(&rest[1..]) {
                out.push_str(&clean_inline_inner(alt, depth + 1));
                i += 1 + len;
                continue;
            }
        }
        if rest.starts_with('[') {
            if let Some((len, label)) = match_markdown_link(rest) {
                out.push_str(&clean_inline_inner(label, depth + 1));
                i += len;
                continue;
            }
        }

        // 6. Inline math `$...$`
        if let Some(math_inner) = rest.strip_prefix('$') {
            if let Some(first) = math_inner.chars().next() {
                if first != ' ' && first != '\t' && first != '$' {
                    if let Some(close) = find_unescaped_marker(math_inner, "$") {
                        let tex = &math_inner[..close];
                        if !tex.is_empty()
                            && !tex.ends_with(' ')
                            && !tex.ends_with('\t')
                            && !tex.contains('\n')
                        {
                            out.push_str(tex);
                            i += 1 + close + 1;
                            continue;
                        }
                    }
                }
            }
        }

        // 7. Known inline HTML tags (`<strong>`, `</strong>`, `<code>`, `<span ...>`, `<br/>`, etc.)
        if rest.starts_with('<') {
            if let Some((tag_len, is_br)) = match_inline_html_tag(rest) {
                if is_br && !out.ends_with(' ') && !out.is_empty() {
                    out.push(' ');
                }
                i += tag_len;
                continue;
            }
        }

        // 8. HTML character entities (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&#39;`, `&nbsp;`)
        if rest.starts_with('&') {
            if let Some((ent_len, ch)) = match_html_entity(rest) {
                out.push(ch);
                i += ent_len;
                continue;
            }
        }

        // 9. Markdown emphasis & highlight markers (`***`, `___`, `**`, `__`, `~~`, `==`, `*`, `_`)
        let prev_alnum = i > 0
            && s[..i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        let mut matched_span = false;
        for marker in ["***", "___", "**", "__", "~~", "==", "*", "_"] {
            if marker.starts_with('_') && prev_alnum {
                continue;
            }
            if let Some(after_m) = rest.strip_prefix(marker) {
                if let Some(close) = find_unescaped_marker(after_m, marker) {
                    if close > 0 {
                        let after_close = &after_m[close + marker.len()..];
                        let next_alnum = marker.starts_with('_')
                            && after_close
                                .chars()
                                .next()
                                .is_some_and(|c| c.is_ascii_alphanumeric());
                        if !next_alnum {
                            out.push_str(&clean_inline_inner(&after_m[..close], depth + 1));
                            i += marker.len() + close + marker.len();
                            matched_span = true;
                            break;
                        }
                    }
                }
            }
        }
        if matched_span {
            continue;
        }

        let ch = rest.chars().next().expect("non-empty slice");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Cleans Markdown & inline HTML formatting / backslash escapes from a single line of inline text.
pub fn clean_inline_markdown(raw: &str) -> String {
    clean_inline_inner(raw.trim(), 0).trim().to_owned()
}

/// Cleans an ATX heading body for outline / mindmap / slide-title display.
pub fn clean_heading_markdown(raw: &str) -> String {
    let stripped = strip_trailing_atx_hashes(raw);
    clean_inline_inner(stripped, 0).trim().to_owned()
}

fn parse_atx_heading_1_to_6(line: &str) -> Option<(usize, String, String)> {
    let prefix = atx_heading_prefix(line)?;
    let hashes = prefix.level;
    let after = prefix.after_hashes;
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    let raw_stripped = strip_trailing_atx_hashes(after);
    let raw_title = if raw_stripped.is_empty() {
        "未命名章节".to_owned()
    } else {
        raw_stripped.to_owned()
    };
    let cleaned = sanitize_xml_title(&clean_heading_markdown(&raw_title));
    let display_title = if cleaned.trim().is_empty() {
        "未命名章节".to_owned()
    } else {
        cleaned.trim().to_owned()
    };
    Some((hashes, raw_title, display_title))
}

fn parse_any_atx_heading(line: &str) -> Option<(usize, String)> {
    let (hashes, raw_title, display_title) = parse_atx_heading_1_to_6(line)?;
    if strip_trailing_atx_hashes(&raw_title).is_empty() {
        return None;
    }
    Some((hashes, display_title))
}

fn is_thematic_break(line: &str) -> bool {
    let indent = line.chars().take_while(|&c| c == ' ').count();
    if indent > 3 {
        return false;
    }
    let rest = line[indent..].trim();
    if rest.len() < 3 {
        return false;
    }
    let mut dashes = 0usize;
    for ch in rest.chars() {
        if ch == '-' {
            dashes += 1;
        } else if ch != ' ' && ch != '\t' {
            return false;
        }
    }
    dashes >= 3
}

fn make_list_texts(trimmed: &str) -> (String, String) {
    let raw = trimmed.to_owned();
    let cleaned = sanitize_xml_title(&clean_inline_markdown(trimmed));
    let display = if cleaned.trim().is_empty() {
        sanitize_xml_title(trimmed)
    } else {
        cleaned
    };
    (raw, display)
}

fn parse_list_line(line: &str) -> Option<(usize, String, String, String)> {
    if is_thematic_break(line) {
        return None;
    }
    let mut indent = 0usize;
    let mut byte_idx = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => {
                indent += 1;
                byte_idx += 1;
            }
            '\t' => {
                indent += 4;
                byte_idx += 1;
            }
            _ => break,
        }
    }
    let rest = &line[byte_idx..];
    for bullet in ["- ", "* ", "+ "] {
        if let Some(after_bullet) = rest.strip_prefix(bullet) {
            for checkbox in ["[ ] ", "[x] ", "[X] "] {
                if let Some(task_text) = after_bullet.strip_prefix(checkbox) {
                    let trimmed = task_text.trim();
                    if trimmed.is_empty() {
                        return None;
                    }
                    let marker = format!("{bullet}{checkbox}");
                    let (raw_t, disp_t) = make_list_texts(trimmed);
                    return Some((indent, marker, raw_t, disp_t));
                }
            }
            let trimmed = after_bullet.trim();
            if trimmed.is_empty() {
                return None;
            }
            let (raw_t, disp_t) = make_list_texts(trimmed);
            return Some((indent, bullet.to_owned(), raw_t, disp_t));
        }
    }
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=9).contains(&digits) {
        let after_digits = &rest[digits..];
        for delim in [". ", ") "] {
            if let Some(item_text) = after_digits.strip_prefix(delim) {
                let trimmed = item_text.trim();
                if trimmed.is_empty() {
                    return None;
                }
                let marker = format!("{}{}", &rest[..digits], delim);
                let (raw_t, disp_t) = make_list_texts(trimmed);
                return Some((indent, marker, raw_t, disp_t));
            }
        }
    }
    None
}

fn sanitize_xml_title(input: &str) -> String {
    input
        .chars()
        .filter(|&c| {
            matches!(
                c as u32,
                0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
            )
        })
        .collect()
}

/// Projects a Markdown `.md` / `.mc` document into a Direct2D-ready `MindMapDocument`
/// together with lossless `MarkdownProjectionMeta`.
pub fn markdown_to_mindmap(
    title_fallback: &str,
    markdown: &str,
) -> (MindMapDocument, MarkdownProjectionMeta) {
    let crlf = markdown.contains("\r\n");
    let normalized = if crlf {
        markdown.replace("\r\n", "\n")
    } else {
        markdown.to_owned()
    };
    let trailing_newline = normalized.ends_with('\n');
    let (frontmatter, body) = split_leading_frontmatter(&normalized);

    let mut pre_heading_lines: Vec<String> = Vec::new();
    let mut sections: Vec<ParsedSection> = Vec::new();
    let mut next_sec_id = 1usize;
    let mut fence = FenceState::None;
    let mut prev_line_was_blank_or_start = true;

    for raw_line in body.lines() {
        let was_none = fence == FenceState::None;
        let next_fence = step_fence_state(fence, raw_line);
        if was_none && next_fence == FenceState::None {
            if let Some((level, raw_title, display_title)) = parse_atx_heading_1_to_6(raw_line) {
                let id = format!("SEC_{next_sec_id}");
                next_sec_id += 1;
                sections.push(ParsedSection {
                    id,
                    level,
                    raw_title,
                    display_title,
                    tight_before: !prev_line_was_blank_or_start,
                    body_lines: Vec::new(),
                });
                prev_line_was_blank_or_start = false;
                fence = next_fence;
                continue;
            }
        }
        fence = next_fence;
        prev_line_was_blank_or_start = raw_line.trim().is_empty();
        if let Some(current) = sections.last_mut() {
            current.body_lines.push(raw_line.to_owned());
        } else {
            pre_heading_lines.push(raw_line.to_owned());
        }
    }

    let h1_count = sections.iter().filter(|s| s.level == 1).count();
    let single_h1_first = h1_count == 1 && sections.first().is_some_and(|s| s.level == 1);

    let fallback_clean = {
        let trimmed = title_fallback.trim();
        if trimmed.is_empty() {
            "未命名文稿".to_owned()
        } else {
            sanitize_xml_title(&clean_heading_markdown(trimmed))
        }
    };

    let mut sec_meta_map: HashMap<String, SectionMeta> = HashMap::new();
    let mut list_meta_map: HashMap<String, ListNodeMeta> = HashMap::new();
    let mut next_list_id = 1usize;

    let (mut doc, root_mode, section_slice_start, root_sec_id) = if single_h1_first {
        let h1 = &sections[0];
        let mut mm = MindMapDocument::new(&h1.display_title);
        if let Some(top) = mm.top_node_mut() {
            top.set_attribute("ID", &h1.id);
            top.set_attribute(ATTR_KIND, KIND_H1_ROOT);
        }
        let (mut seg_meta, slot_lists) =
            extract_body_segments(&h1.body_lines, &mut next_list_id, &mut list_meta_map);
        seg_meta.raw_title = h1.raw_title.clone();
        seg_meta.display_title = h1.display_title.clone();
        seg_meta.original_level = 1;
        sec_meta_map.insert(h1.id.clone(), seg_meta);
        attach_slot_lists(&mut mm, &[], &slot_lists, true);
        let pre_h1_raw = if pre_heading_lines.is_empty() {
            String::new()
        } else {
            format!("{}\n", pre_heading_lines.join("\n"))
        };
        (
            mm,
            RootMode::SingleH1 {
                pre_h1_raw,
                raw_title: h1.raw_title.clone(),
                display_title: h1.display_title.clone(),
            },
            1usize,
            h1.id.clone(),
        )
    } else {
        let min_level = sections.iter().map(|s| s.level).min().unwrap_or(2);
        let child_heading_base = if min_level == 1 { 1 } else { 2 };
        let mut mm = MindMapDocument::new(&fallback_clean);
        if let Some(top) = mm.top_node_mut() {
            top.set_attribute("ID", "DOC_ROOT");
            top.set_attribute(ATTR_KIND, KIND_DOC_ROOT);
        }
        let (seg_meta, slot_lists) =
            extract_body_segments(&pre_heading_lines, &mut next_list_id, &mut list_meta_map);
        sec_meta_map.insert("DOC_ROOT".to_owned(), seg_meta);
        attach_slot_lists(&mut mm, &[], &slot_lists, true);
        (
            mm,
            RootMode::VirtualDocRoot {
                initial_title: fallback_clean,
                child_heading_base,
            },
            0usize,
            "DOC_ROOT".to_owned(),
        )
    };

    // Stack of `(heading_level, mindmap_path, section_id)` for hierarchical `#` ~ `######` attachment.
    let mut stack: Vec<(usize, Vec<usize>, String)> = vec![(0, Vec::new(), root_sec_id)];
    for sec in &sections[section_slice_start..] {
        while stack.len() > 1 && stack.last().is_some_and(|(lvl, _, _)| *lvl >= sec.level) {
            stack.pop();
        }
        let (parent_path, parent_id) = stack
            .last()
            .map(|(_, p, id)| (p.clone(), id.clone()))
            .unwrap_or_default();
        let side = parent_path.is_empty().then_some(NodePosition::Right);
        let node_path = doc
            .add_child_with_id(&parent_path, &sec.display_title, &sec.id, side)
            .expect("valid section path");
        let _ = doc.set_node_attribute(&node_path, ATTR_KIND, Some(KIND_HEADING));

        let (mut seg_meta, slot_lists) =
            extract_body_segments(&sec.body_lines, &mut next_list_id, &mut list_meta_map);
        seg_meta.raw_title = sec.raw_title.clone();
        seg_meta.display_title = sec.display_title.clone();
        seg_meta.original_level = sec.level;
        seg_meta.original_parent_id = parent_id;
        seg_meta.tight_before = sec.tight_before;
        sec_meta_map.insert(sec.id.clone(), seg_meta);
        attach_slot_lists(&mut doc, &node_path, &slot_lists, false);

        stack.push((sec.level, node_path, sec.id.clone()));
    }

    // Adapt layout & folding for large documents so initial auto-fit never shrinks nodes to illegible specks.
    optimize_large_mindmap_presentation(&mut doc);

    let meta = MarkdownProjectionMeta {
        crlf,
        trailing_newline,
        frontmatter: frontmatter.to_owned(),
        root_mode,
        sections: sec_meta_map,
        list_nodes: list_meta_map,
    };
    (doc, meta)
}

fn count_subtree_nodes(doc: &MindMapDocument, path: &[usize], visible_only: bool) -> usize {
    let mut total = 1usize;
    if visible_only && doc.node_folded(path).unwrap_or(false) {
        return total;
    }
    for child in doc.node_children(path).unwrap_or_default() {
        total += count_subtree_nodes(doc, &child, visible_only);
    }
    total
}

fn fold_at_min_depth(doc: &mut MindMapDocument, path: &[usize], min_depth: usize) {
    let children = doc.node_children(path).unwrap_or_default();
    if children.is_empty() {
        return;
    }
    for child in &children {
        fold_at_min_depth(doc, child, min_depth);
    }
    if path.len() >= min_depth {
        let _ = doc.set_folded(path, true);
    }
}

fn optimize_large_mindmap_presentation(doc: &mut MindMapDocument) {
    let root_children = doc.node_children(&[]).unwrap_or_default();
    // Balance root branches left/right when there are many top-level chapters (keeping [0] on Right).
    if root_children.len() >= 8 {
        let right_count = root_children.len().div_ceil(2);
        for (idx, child_path) in root_children.iter().enumerate() {
            let side = if idx < right_count {
                NodePosition::Right
            } else {
                NodePosition::Left
            };
            let _ = doc.set_position(child_path, Some(side));
        }
    }

    let total_nodes = count_subtree_nodes(doc, &[], false);
    if total_nodes > 32 {
        fold_at_min_depth(doc, &[], 2);
        if count_subtree_nodes(doc, &[], true) > 28 {
            fold_at_min_depth(doc, &[], 1);
        }
    }
}

fn extract_body_segments(
    lines: &[String],
    next_list_id: &mut usize,
    list_meta_map: &mut HashMap<String, ListNodeMeta>,
) -> (SectionMeta, Vec<(usize, Vec<ParsedListItem>)>) {
    let mut segments: Vec<BodySegment> = Vec::new();
    let mut slot_lists: Vec<(usize, Vec<ParsedListItem>)> = Vec::new();
    let mut raw_buf: Vec<String> = Vec::new();
    let mut slot_count = 0usize;
    let mut fence = FenceState::None;
    let mut idx = 0usize;

    while idx < lines.len() {
        let line = &lines[idx];
        let was_none = fence == FenceState::None;
        let next_fence = step_fence_state(fence, line);
        if was_none && next_fence == FenceState::None && parse_list_line(line).is_some() {
            if !raw_buf.is_empty() {
                segments.push(BodySegment::Raw(raw_buf.join("\n")));
                raw_buf.clear();
            }
            let (items, consumed_to, trailing_blanks) =
                consume_list_block(lines, idx, next_list_id, list_meta_map);
            let slot_id = slot_count;
            slot_count += 1;
            segments.push(BodySegment::ListSlot(slot_id));
            slot_lists.push((slot_id, items));
            raw_buf.extend(trailing_blanks);
            idx = consumed_to;
            fence = FenceState::None;
            continue;
        }
        fence = next_fence;
        raw_buf.push(line.clone());
        idx += 1;
    }
    if !raw_buf.is_empty() {
        segments.push(BodySegment::Raw(raw_buf.join("\n")));
    }

    (
        SectionMeta {
            segments,
            slot_count,
            ..SectionMeta::default()
        },
        slot_lists,
    )
}

fn consume_list_block(
    lines: &[String],
    start: usize,
    next_list_id: &mut usize,
    list_meta_map: &mut HashMap<String, ListNodeMeta>,
) -> (Vec<ParsedListItem>, usize, Vec<String>) {
    let mut flat: Vec<(usize, ParsedListItem)> = Vec::new();
    let mut pending_blanks: Vec<String> = Vec::new();
    let mut fence = FenceState::None;
    let mut idx = start;

    while idx < lines.len() {
        let line = &lines[idx];
        if fence != FenceState::None {
            fence = step_fence_state(fence, line);
            if let Some((_, last)) = flat.last_mut() {
                last.continuation_lines.push(line.clone());
            }
            idx += 1;
            continue;
        }
        if line.trim().is_empty() {
            pending_blanks.push(line.clone());
            idx += 1;
            continue;
        }
        let next_fence = step_fence_state(FenceState::None, line);
        if next_fence == FenceState::None {
            if let Some((indent, marker, raw_text, display_text)) = parse_list_line(line) {
                pending_blanks.clear();
                let id = format!("LST_{}", *next_list_id);
                *next_list_id += 1;
                flat.push((
                    indent,
                    ParsedListItem {
                        id,
                        marker,
                        raw_text,
                        display_text,
                        continuation_lines: Vec::new(),
                        children: Vec::new(),
                    },
                ));
                idx += 1;
                continue;
            }
        }
        // Check if this is an indented continuation line belonging to the current list item.
        let line_indent = line
            .chars()
            .take_while(|&c| c == ' ' || c == '\t')
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum::<usize>();
        let current_item_indent = flat.last().map(|(ind, _)| *ind).unwrap_or(0);
        if !flat.is_empty() && line_indent >= current_item_indent + 2 {
            fence = next_fence;
            if let Some((_, last)) = flat.last_mut() {
                last.continuation_lines.append(&mut pending_blanks);
                last.continuation_lines.push(line.clone());
            }
            idx += 1;
            continue;
        }
        break;
    }

    for (_, item) in &flat {
        if !item.continuation_lines.is_empty() || item.raw_text != item.display_text {
            list_meta_map.insert(
                item.id.clone(),
                ListNodeMeta {
                    raw_text: item.raw_text.clone(),
                    display_text: item.display_text.clone(),
                    continuation_lines: item.continuation_lines.clone(),
                },
            );
        }
    }

    let nested = nest_list_items(flat);
    (nested, idx, pending_blanks)
}

fn nest_list_items(flat: Vec<(usize, ParsedListItem)>) -> Vec<ParsedListItem> {
    let mut roots: Vec<ParsedListItem> = Vec::new();
    let mut stack: Vec<(usize, ParsedListItem)> = Vec::new();

    for (indent, item) in flat {
        while stack.last().is_some_and(|(top_ind, _)| *top_ind >= indent) {
            let (_, finished) = stack.pop().unwrap();
            if let Some((_, parent)) = stack.last_mut() {
                parent.children.push(finished);
            } else {
                roots.push(finished);
            }
        }
        stack.push((indent, item));
    }
    while let Some((_, finished)) = stack.pop() {
        if let Some((_, parent)) = stack.last_mut() {
            parent.children.push(finished);
        } else {
            roots.push(finished);
        }
    }
    roots
}

fn attach_slot_lists(
    doc: &mut MindMapDocument,
    parent_path: &[usize],
    slot_lists: &[(usize, Vec<ParsedListItem>)],
    at_root: bool,
) {
    let slot_str_cache: Vec<String> = slot_lists.iter().map(|(s, _)| s.to_string()).collect();
    for ((_, items), slot_str) in slot_lists.iter().zip(slot_str_cache.iter()) {
        for item in items {
            attach_single_list_item(doc, parent_path, item, Some(slot_str.as_str()), at_root);
        }
    }
}

fn attach_single_list_item(
    doc: &mut MindMapDocument,
    parent_path: &[usize],
    item: &ParsedListItem,
    slot_attr: Option<&str>,
    at_root: bool,
) {
    let side = at_root.then_some(NodePosition::Right);
    let Ok(path) = doc.add_child_with_id(parent_path, &item.display_text, &item.id, side) else {
        return;
    };
    let _ = doc.set_node_attribute(&path, ATTR_KIND, Some(KIND_LIST));
    let _ = doc.set_node_attribute(&path, ATTR_MARKER, Some(&item.marker));
    if let Some(slot) = slot_attr {
        let _ = doc.set_node_attribute(&path, ATTR_SLOT, Some(slot));
    }
    for child in &item.children {
        attach_single_list_item(doc, &path, child, None, false);
    }
}

/// Reconstructs the full Markdown text from an edited `MindMapDocument` and its `MarkdownProjectionMeta`,
/// preserving YAML frontmatter, prose paragraphs, code blocks, LaTeX math, and embeds.
pub fn apply_mindmap_to_markdown(doc: &MindMapDocument, meta: &MarkdownProjectionMeta) -> String {
    let mut blocks: Vec<String> = Vec::new();
    let root_title = doc
        .node_title(&[])
        .unwrap_or_else(|| "未命名文稿".to_owned())
        .replace('\n', " ");

    let child_base_level = match &meta.root_mode {
        RootMode::SingleH1 {
            pre_h1_raw,
            raw_title,
            display_title,
        } => {
            if !pre_h1_raw.is_empty() {
                blocks.push(pre_h1_raw.trim_end_matches('\n').to_owned());
            }
            let root_id = doc.node_id(&[]).unwrap_or("SEC_1");
            let emitted_root = if !raw_title.is_empty() && root_title.trim() == display_title.trim()
            {
                raw_title.as_str()
            } else {
                root_title.trim()
            };
            let mut section_lines: Vec<String> = vec![format!("# {emitted_root}")];
            emit_section_body_and_children(doc, meta, &[], Some(root_id), 1, 2, &mut section_lines);
            blocks.push(section_lines.join("\n"));
            2
        }
        RootMode::VirtualDocRoot {
            initial_title,
            child_heading_base,
        } => {
            let mut section_lines: Vec<String> = Vec::new();
            if root_title.trim() != initial_title.trim() && !root_title.trim().is_empty() {
                section_lines.push(format!("# {}", root_title.trim()));
                section_lines.push(String::new());
            }
            emit_section_body_and_children(
                doc,
                meta,
                &[],
                Some("DOC_ROOT"),
                0,
                *child_heading_base,
                &mut section_lines,
            );
            if !section_lines.is_empty() {
                blocks.push(section_lines.join("\n"));
            }
            *child_heading_base
        }
    };
    let _ = child_base_level;

    let mut body = blocks.join("\n");
    if meta.trailing_newline
        && !body.ends_with('\n')
        && (!body.is_empty() || !meta.frontmatter.is_empty())
    {
        body.push('\n');
    }
    let mut full = String::with_capacity(meta.frontmatter.len() + body.len() + 2);
    full.push_str(&meta.frontmatter);
    full.push_str(&body);

    if meta.crlf {
        full.replace('\n', "\r\n")
    } else {
        full
    }
}

fn is_list_child_node(doc: &MindMapDocument, path: &[usize], parent_heading_level: usize) -> bool {
    match doc.node_attribute(path, ATTR_KIND) {
        Some(KIND_LIST) => true,
        Some(KIND_HEADING | KIND_H1_ROOT | KIND_DOC_ROOT) => false,
        _ => {
            if parent_heading_level >= 6 {
                return true;
            }
            if let Some((_, parent_path)) = path.split_last() {
                if doc.node_attribute(parent_path, ATTR_KIND) == Some(KIND_LIST) {
                    return true;
                }
            }
            false
        }
    }
}

fn emit_section_body_and_children(
    doc: &MindMapDocument,
    meta: &MarkdownProjectionMeta,
    section_path: &[usize],
    section_id: Option<&str>,
    section_heading_level: usize,
    next_heading_level: usize,
    out_lines: &mut Vec<String>,
) {
    let children = doc.node_children(section_path).unwrap_or_default();
    let mut list_children: Vec<Vec<usize>> = Vec::new();
    let mut heading_children: Vec<Vec<usize>> = Vec::new();

    for child_path in children {
        if is_list_child_node(doc, &child_path, section_heading_level) {
            list_children.push(child_path);
        } else {
            heading_children.push(child_path);
        }
    }

    let sec_meta = section_id.and_then(|id| meta.sections.get(id));
    if let Some(sec_meta) = sec_meta {
        if sec_meta.slot_count > 0 {
            let mut slotted: Vec<Vec<Vec<usize>>> = vec![Vec::new(); sec_meta.slot_count];
            for lp in list_children {
                let slot = doc
                    .node_attribute(&lp, ATTR_SLOT)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|&s| s < sec_meta.slot_count)
                    .unwrap_or(sec_meta.slot_count - 1);
                slotted[slot].push(lp);
            }
            for seg in &sec_meta.segments {
                match seg {
                    BodySegment::Raw(raw) => {
                        for line in raw.split('\n') {
                            out_lines.push(line.to_owned());
                        }
                    }
                    BodySegment::ListSlot(slot_idx) => {
                        if let Some(items) = slotted.get(*slot_idx) {
                            for item_path in items {
                                emit_list_subtree(doc, meta, item_path, 0, out_lines);
                            }
                        }
                    }
                }
            }
        } else {
            for seg in &sec_meta.segments {
                if let BodySegment::Raw(raw) = seg {
                    for line in raw.split('\n') {
                        out_lines.push(line.to_owned());
                    }
                }
            }
            if !list_children.is_empty() {
                ensure_blank_separator(out_lines);
                for item_path in &list_children {
                    emit_list_subtree(doc, meta, item_path, 0, out_lines);
                }
            }
        }
    } else if !list_children.is_empty() {
        for item_path in &list_children {
            emit_list_subtree(doc, meta, item_path, 0, out_lines);
        }
    }

    let default_level = next_heading_level.clamp(1, 6);
    for h_path in &heading_children {
        let child_id = doc.node_id(h_path);
        let child_meta = child_id.and_then(|id| meta.sections.get(id));
        let keep_tight = child_meta.is_some_and(|cm| {
            cm.tight_before && section_id == Some(cm.original_parent_id.as_str())
        });
        if !keep_tight && out_lines.last().is_some_and(|l| !l.trim().is_empty()) {
            out_lines.push(String::new());
        }
        let h_title = doc
            .node_title(h_path)
            .unwrap_or_else(|| "新章节".to_owned())
            .replace('\n', " ");
        let emitted_title = match child_meta {
            Some(cm) if !cm.raw_title.is_empty() && h_title.trim() == cm.display_title.trim() => {
                cm.raw_title.as_str()
            }
            _ => h_title.trim(),
        };
        let emitted_level = match child_meta {
            Some(cm)
                if section_id == Some(cm.original_parent_id.as_str())
                    && cm.original_level > section_heading_level =>
            {
                cm.original_level.clamp(1, 6)
            }
            _ => default_level,
        };
        let hashes = "#".repeat(emitted_level);
        out_lines.push(format!("{hashes} {emitted_title}"));
        emit_section_body_and_children(
            doc,
            meta,
            h_path,
            child_id,
            emitted_level,
            (emitted_level + 1).min(6),
            out_lines,
        );
    }
}

fn emit_list_subtree(
    doc: &MindMapDocument,
    meta: &MarkdownProjectionMeta,
    path: &[usize],
    depth: usize,
    out_lines: &mut Vec<String>,
) {
    let indent_spaces = "  ".repeat(depth);
    let marker = doc.node_attribute(path, ATTR_MARKER).unwrap_or("- ");
    let title = doc.node_title(path).unwrap_or_default().replace('\n', " ");
    let id = doc.node_id(path);
    let extra = id.and_then(|id| meta.list_nodes.get(id));
    let sec_meta = if extra.is_none() {
        id.and_then(|id| meta.sections.get(id))
    } else {
        None
    };
    let emitted_text = match (extra, sec_meta) {
        (Some(ex), _) if !ex.raw_text.is_empty() && title.trim() == ex.display_text.trim() => {
            ex.raw_text.as_str()
        }
        (None, Some(sm)) if !sm.raw_title.is_empty() && title.trim() == sm.display_title.trim() => {
            sm.raw_title.as_str()
        }
        _ => title.trim(),
    };
    out_lines.push(format!("{indent_spaces}{marker}{emitted_text}"));

    if let Some(extra) = extra {
        for cont in &extra.continuation_lines {
            out_lines.push(cont.clone());
        }
    } else if let Some(sec_meta) = sec_meta {
        for seg in &sec_meta.segments {
            if let BodySegment::Raw(raw) = seg {
                for line in raw.split('\n') {
                    if line.is_empty() {
                        out_lines.push(String::new());
                    } else {
                        out_lines.push(format!("{indent_spaces}  {line}"));
                    }
                }
            }
        }
    }

    for child_path in doc.node_children(path).unwrap_or_default() {
        emit_list_subtree(doc, meta, &child_path, depth + 1, out_lines);
    }
}

fn ensure_blank_separator(lines: &mut Vec<String>) {
    if let Some(last) = lines.last() {
        if !last.trim().is_empty() && !last.starts_with('#') {
            lines.push(String::new());
        }
    }
}

mod slides;
pub use slides::split_markdown_slides;

#[cfg(test)]
mod tests;

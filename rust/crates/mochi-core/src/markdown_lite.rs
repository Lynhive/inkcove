//! Markdown boundary helpers shared by core parsing and editor projections.

pub use mochi_blocks::markdown_lite::*;

/// An ATX heading as displayed by the editor and stored in the note index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtxHeading<'a> {
    pub level: usize,
    pub text: &'a str,
    /// Byte offset of the trimmed title within the original line.
    pub body_start: usize,
}

/// Parses an ATX heading after at most three ASCII spaces, with a space or tab
/// after its hash run. Keep the editor's historical handling of overlong runs:
/// seven or more hashes are displayed and indexed as a level-six heading.
pub fn parse_atx_heading(line: &str) -> Option<AtxHeading<'_>> {
    let prefix = atx_hash_prefix(line, usize::MAX)?;
    if !matches!(prefix.after_hashes.as_bytes().first(), Some(b' ' | b'\t')) {
        return None;
    }
    Some(AtxHeading {
        level: prefix.level.min(6),
        text: prefix.after_hashes.trim(),
        body_start: line.len() - prefix.after_hashes.trim_start().len(),
    })
}

/// Returns the heading level for a Setext underline line.
///
/// The underline may be indented by up to three ASCII spaces and may have
/// trailing spaces or tabs. Its marker run must contain only `=` (level 1) or
/// `-` (level 2). A lone hyphen stays editable as the start of a list item.
pub fn setext_underline_level(line: &str) -> Option<usize> {
    let line = mochi_blocks::markdown_lite::trim_up_to_three_spaces(line);
    let marker = line.as_bytes().first().copied()?;
    if marker != b'=' && marker != b'-' {
        return None;
    }
    let count = line.bytes().take_while(|byte| *byte == marker).count();
    if marker == b'-' && count == 1 {
        return None;
    }
    (line[count..]
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t')))
    .then_some(if marker == b'=' { 1 } else { 2 })
}

/// Match the editor's paragraph fallback before treating its next line as Setext.
pub fn setext_title_candidate(line: &str) -> bool {
    let mut indentation = 0;
    for ch in line.chars() {
        match ch {
            ' ' => indentation += 1,
            '\t' => indentation += 4 - indentation % 4,
            _ => break,
        }
    }
    if indentation >= 4 {
        return false;
    }
    let title = crate::markdown_lite::trim_up_to_three_spaces(line).trim_end();
    if matches!(title, "" | "-" | "+" | "*")
        || title.starts_with('>')
        || title.starts_with("<!--")
        || title.starts_with("![")
        || title.starts_with("$$")
        || title.starts_with("\\[")
        || block_html_title(title)
        || crate::markdown_lite::parse_code_fence_open(title).is_some()
        || crate::markdown_lite::setext_underline_level(title).is_some()
        || crate::object_reference::ObjectReference::parse(title).is_some()
    {
        return false;
    }
    if parse_atx_heading(title).is_some()
        || atx_hash_prefix(title, usize::MAX).is_some_and(|heading| heading.after_hashes.is_empty())
    {
        return false;
    }
    if title.starts_with('[') && title.contains("]:") {
        return false;
    }
    let bytes = title.as_bytes();
    if matches!(bytes[0], b'-' | b'+' | b'*') && bytes.get(1).is_some_and(u8::is_ascii_whitespace) {
        return false;
    }
    let digits = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits > 0
        && matches!(bytes.get(digits), Some(b'.' | b')'))
        && (digits + 1 == bytes.len() || bytes.get(digits + 1).is_some_and(u8::is_ascii_whitespace))
    {
        return false;
    }
    let mut markers = title.chars().filter(|ch| !ch.is_ascii_whitespace());
    if let Some(marker @ ('*' | '_' | '-')) = markers.next() {
        let rest: Vec<_> = markers.collect();
        if rest.len() >= 2 && rest.iter().all(|&ch| ch == marker) {
            return false;
        }
    }
    // A table delimiter is a structural line rather than heading text.
    !(title.contains('|')
        && title
            .chars()
            .all(|ch| matches!(ch, '|' | '-' | ':' | ' ' | '\t')))
}

fn block_html_title(title: &str) -> bool {
    let Some(after_open) = title.strip_prefix('<') else {
        return false;
    };
    let after_open = after_open.strip_prefix('/').unwrap_or(after_open);
    let name_len = after_open
        .bytes()
        .take_while(u8::is_ascii_alphanumeric)
        .count();
    let name = after_open[..name_len].to_ascii_lowercase();
    matches!(
        name.as_str(),
        "address"
            | "article"
            | "aside"
            | "base"
            | "basefont"
            | "blockquote"
            | "body"
            | "caption"
            | "center"
            | "col"
            | "colgroup"
            | "dd"
            | "details"
            | "dialog"
            | "dir"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "frame"
            | "frameset"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "head"
            | "header"
            | "hr"
            | "html"
            | "iframe"
            | "img"
            | "legend"
            | "li"
            | "link"
            | "main"
            | "menu"
            | "menuitem"
            | "nav"
            | "noframes"
            | "ol"
            | "optgroup"
            | "option"
            | "p"
            | "param"
            | "pre"
            | "script"
            | "search"
            | "section"
            | "source"
            | "style"
            | "summary"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "title"
            | "tr"
            | "track"
            | "ul"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atx_headings_share_indentation_separators_and_legacy_level_rules() {
        for indent in ["", " ", "  ", "   "] {
            for separator in [" ", "\t", " \t "] {
                let line = format!("{indent}##{separator}Title with spaces  ");
                let heading = parse_atx_heading(&line).unwrap();
                assert_eq!(heading.level, 2);
                assert_eq!(heading.text, "Title with spaces");
                assert_eq!(&line[heading.body_start..], "Title with spaces  ");
            }
        }
        for line in [
            "    # Code",
            "\t# Code",
            "  \t# Code",
            "#Tag",
            "#\u{a0}Text",
            "#",
        ] {
            assert_eq!(parse_atx_heading(line), None, "{line:?}");
        }
        assert_eq!(parse_atx_heading("####### Legacy").unwrap().level, 6);
        assert_eq!(parse_atx_heading("# ").unwrap().text, "");
    }

    #[test]
    fn setext_underline_accepts_marker_runs_with_commonmark_indentation_and_trailing_space() {
        for indent in ["", " ", "  ", "   "] {
            assert_eq!(setext_underline_level(&format!("{indent}=")), Some(1));
            assert_eq!(setext_underline_level(&format!("{indent}===")), Some(1));
            assert_eq!(setext_underline_level(&format!("{indent}--")), Some(2));
            assert_eq!(setext_underline_level(&format!("{indent}--- \t")), Some(2));
            assert_eq!(setext_underline_level(&format!("{indent}- \t")), None);
        }
    }

    #[test]
    fn setext_underline_rejects_mixed_runs_internal_space_and_four_space_indent() {
        for line in [
            "    ---", "\t---", "- -", "=-", "--=", "-- text", "+++", "", "  \t---",
        ] {
            assert_eq!(setext_underline_level(line), None, "{line:?}");
        }
    }

    #[test]
    fn setext_title_keeps_inline_code_and_excludes_structural_lines() {
        for title in ["`code`", "`code` title", "<em>title</em>", "  Title"] {
            assert!(setext_title_candidate(title), "{title:?}");
        }
        for title in [
            "  \tTitle",
            "<HR>",
            "<p align=\"center\">Title</p>",
            "-",
            "*",
            "+",
            "1.",
            "1)",
            "12.",
            "42)",
            "- item",
            "1. item",
            "> quote",
            "---",
            "$$",
            "\\[",
        ] {
            assert!(!setext_title_candidate(title), "{title:?}");
        }
    }
}

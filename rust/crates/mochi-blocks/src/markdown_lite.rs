//! Small, dependency-free Markdown boundary helpers shared by note and attachment projections.

/// How a leading frontmatter block was recognized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontmatterBoundary {
    /// The first source line did not match the configured opening delimiter.
    Absent,
    /// The opening delimiter matched, but no configured closing delimiter was found.
    Unclosed { content_start: usize },
    /// A complete leading block. Offsets are UTF-8 byte offsets; `end` includes the closer line.
    Closed {
        content_start: usize,
        closing_start: usize,
        end: usize,
        line_count: usize,
    },
}

/// Delimiter policy for [`frontmatter_boundary`].
#[derive(Debug, Clone, Copy)]
pub struct FrontmatterPolicy<'a> {
    pub opening: &'a str,
    pub closing: &'a [&'a str],
    pub trim_opening: bool,
    pub trim_closing: bool,
    pub trim_opening_end: bool,
    pub trim_closing_end: bool,
    pub max_lines_after_opening: Option<usize>,
    pub require_opening_newline: bool,
}

impl FrontmatterPolicy<'static> {
    /// Strict Markdown frontmatter delimiters, with `...` accepted as a YAML closer.
    pub const fn markdown() -> Self {
        Self {
            opening: "---",
            closing: &["---", "..."],
            trim_opening: false,
            trim_closing: false,
            trim_opening_end: false,
            trim_closing_end: false,
            max_lines_after_opening: None,
            require_opening_newline: true,
        }
    }
}

/// Finds a closed or unclosed leading frontmatter block without parsing YAML values.
pub fn frontmatter_boundary(source: &str, policy: FrontmatterPolicy<'_>) -> FrontmatterBoundary {
    let Some((opening_line, content_start)) = source.split_inclusive('\n').next().map(|line| {
        let content = strip_line_ending(line);
        (content, line.len())
    }) else {
        return FrontmatterBoundary::Absent;
    };

    if policy.require_opening_newline && !source[..content_start].ends_with('\n') {
        return FrontmatterBoundary::Absent;
    }
    if !matches_delimiter(
        opening_line,
        policy.opening,
        policy.trim_opening,
        policy.trim_opening_end,
    ) {
        return FrontmatterBoundary::Absent;
    }

    let mut offset = content_start;
    for (index, line) in source[content_start..].split_inclusive('\n').enumerate() {
        let line_index = index + 1;
        if policy
            .max_lines_after_opening
            .is_some_and(|limit| line_index > limit)
        {
            break;
        }
        if policy.closing.iter().any(|delimiter| {
            matches_delimiter(
                strip_line_ending(line),
                delimiter,
                policy.trim_closing,
                policy.trim_closing_end,
            )
        }) {
            return FrontmatterBoundary::Closed {
                content_start,
                closing_start: offset,
                end: offset + line.len(),
                line_count: line_index + 1,
            };
        }
        offset += line.len();
    }

    FrontmatterBoundary::Unclosed { content_start }
}

fn matches_delimiter(line: &str, delimiter: &str, trim: bool, trim_end: bool) -> bool {
    if trim {
        line.trim() == delimiter
    } else if trim_end {
        line.trim_end() == delimiter
    } else {
        line == delimiter
    }
}

fn strip_line_ending(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

/// Removes at most three leading ASCII spaces, as used by CommonMark block markers.
pub fn trim_up_to_three_spaces(line: &str) -> &str {
    line.strip_prefix("   ")
        .or_else(|| line.strip_prefix("  "))
        .or_else(|| line.strip_prefix(' '))
        .unwrap_or(line)
}

/// The hash prefix and raw suffix of an ATX heading candidate.
///
/// This only parses the marker prefix. Callers retain their existing separator and title rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AtxHeadingPrefix<'a> {
    pub level: usize,
    pub after_hashes: &'a str,
}

/// Parses one to six leading `#` markers after up to three spaces.
pub fn atx_heading_prefix(line: &str) -> Option<AtxHeadingPrefix<'_>> {
    atx_hash_prefix(line, 6)
}

/// Parses a leading `#` run up to the caller's limit, without validating its separator.
///
/// This is useful for legacy editor paths that cap overlong runs to level six.
pub fn atx_hash_prefix(line: &str, max_level: usize) -> Option<AtxHeadingPrefix<'_>> {
    let line = trim_up_to_three_spaces(line);
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    if level == 0 || level > max_level {
        return None;
    }
    Some(AtxHeadingPrefix {
        level,
        after_hashes: &line[level..],
    })
}

/// A Markdown code fence marker and its minimum delimiter length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeFence {
    pub marker: char,
    pub length: usize,
}

/// Parses a code fence opener at the start of `line`, after callers apply their indent policy.
pub fn parse_code_fence_open(line: &str) -> Option<CodeFence> {
    let fence = code_fence_prefix(line)?;
    if fence.marker == '`' && line[fence.length..].contains('`') {
        return None;
    }
    Some(fence)
}

/// Parses a run of at least three backticks or tildes without validating the remaining text.
pub fn code_fence_prefix(line: &str) -> Option<CodeFence> {
    let marker = line.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let length = line.chars().take_while(|&ch| ch == marker).count();
    (length >= 3).then_some(CodeFence { marker, length })
}

/// Checks whether `line` closes a fence at the start of the line.
pub fn is_code_fence_close(line: &str, fence: CodeFence) -> bool {
    let count = line.chars().take_while(|&ch| ch == fence.marker).count();
    count >= fence.length && line[count * fence.marker.len_utf8()..].trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_boundary_keeps_configurable_delimiters_and_limits() {
        let source = "---\r\ntitle: note\r\n...\r\n# Body\r\n";
        assert_eq!(
            frontmatter_boundary(source, FrontmatterPolicy::markdown()),
            FrontmatterBoundary::Closed {
                content_start: 5,
                closing_start: 18,
                end: 23,
                line_count: 3,
            }
        );

        let dashes_only = FrontmatterPolicy {
            closing: &["---"],
            ..FrontmatterPolicy::markdown()
        };
        assert_eq!(
            frontmatter_boundary(source, dashes_only),
            FrontmatterBoundary::Unclosed { content_start: 5 }
        );

        let capped = FrontmatterPolicy {
            max_lines_after_opening: Some(1),
            ..FrontmatterPolicy::markdown()
        };
        assert_eq!(
            frontmatter_boundary("---\na: b\n---\n", capped),
            FrontmatterBoundary::Unclosed { content_start: 4 }
        );
    }

    #[test]
    fn frontmatter_boundary_distinguishes_absent_unclosed_and_closed() {
        let policy = FrontmatterPolicy::markdown();
        assert_eq!(
            frontmatter_boundary("# Heading\n---\n", policy),
            FrontmatterBoundary::Absent
        );
        assert_eq!(
            frontmatter_boundary("---\nbody", policy),
            FrontmatterBoundary::Unclosed { content_start: 4 }
        );
        assert_eq!(
            frontmatter_boundary("---\n---", policy),
            FrontmatterBoundary::Closed {
                content_start: 4,
                closing_start: 4,
                end: 7,
                line_count: 2,
            }
        );
    }

    #[test]
    fn frontmatter_boundary_preserves_caller_specific_whitespace_policy() {
        let trimmed = FrontmatterPolicy {
            trim_opening: true,
            trim_closing: true,
            require_opening_newline: false,
            ..FrontmatterPolicy::markdown()
        };
        assert!(matches!(
            frontmatter_boundary("  ---  \nkey: value\n ... \n", trimmed),
            FrontmatterBoundary::Closed { line_count: 3, .. }
        ));
        assert_eq!(
            frontmatter_boundary(
                "  ---  \nkey: value\n ... \n",
                FrontmatterPolicy::markdown()
            ),
            FrontmatterBoundary::Absent
        );
    }

    #[test]
    fn atx_prefix_parses_markers_and_leaves_separator_rules_to_callers() {
        assert_eq!(
            atx_heading_prefix("   ######\tTitle ###"),
            Some(AtxHeadingPrefix {
                level: 6,
                after_hashes: "\tTitle ###",
            })
        );
        assert_eq!(atx_heading_prefix("    # Too indented"), None);
        assert_eq!(atx_heading_prefix("####### Not ATX"), None);
        assert_eq!(
            atx_heading_prefix("#No separator"),
            Some(AtxHeadingPrefix {
                level: 1,
                after_hashes: "No separator",
            })
        );
        assert_eq!(
            atx_hash_prefix("####### legacy", usize::MAX).unwrap().level,
            7
        );
    }

    #[test]
    fn code_fences_keep_marker_length_and_closing_rules() {
        let backticks = parse_code_fence_open("````rust").unwrap();
        assert_eq!(
            backticks,
            CodeFence {
                marker: '`',
                length: 4
            }
        );
        assert!(!is_code_fence_close("```", backticks));
        assert!(is_code_fence_close("`````  ", backticks));
        assert!(!is_code_fence_close("```` rust", backticks));
        assert_eq!(parse_code_fence_open("```bad`info"), None);

        let tildes = parse_code_fence_open("~~~~txt").unwrap();
        assert_eq!(
            tildes,
            CodeFence {
                marker: '~',
                length: 4
            }
        );
        assert!(!is_code_fence_close("````", tildes));
    }
}

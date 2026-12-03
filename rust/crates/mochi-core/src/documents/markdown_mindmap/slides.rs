//! Markdown 演示文稿切页逻辑（由 `markdown_mindmap` 导出）。
use super::{
    clean_heading_markdown, clean_inline_markdown, is_thematic_break, parse_any_atx_heading,
    split_leading_frontmatter, step_fence_state, FenceState, MarkdownSlide,
};

/// Splits a `.md` or `.mc` document at level-two headings or thematic breaks, ignoring frontmatter and breaks inside code, math, or interactive blocks.
pub fn split_markdown_slides(title_fallback: &str, markdown: &str) -> Vec<MarkdownSlide> {
    let normalized = if markdown.contains("\r\n") {
        markdown.replace("\r\n", "\n")
    } else {
        markdown.to_owned()
    };
    let (frontmatter, body) = split_leading_frontmatter(&normalized);
    let frontmatter_title = extract_frontmatter_title(frontmatter);
    let fallback_raw = frontmatter_title
        .as_deref()
        .or_else(|| {
            let t = title_fallback.trim();
            (!t.is_empty()).then_some(t)
        })
        .unwrap_or("禅意演示");
    let fallback_clean = clean_heading_markdown(fallback_raw);
    let fallback = if fallback_clean.is_empty() {
        "禅意演示"
    } else {
        fallback_clean.as_str()
    };

    let mut raw_slides: Vec<(usize, Vec<String>)> = Vec::new();
    let mut current_lines: Vec<String> = Vec::new();
    let mut current_offset = frontmatter.len();
    let mut cursor_offset = frontmatter.len();
    let mut fence = FenceState::None;

    for raw_line in body.split_inclusive('\n') {
        let line_no_nl = raw_line.trim_end_matches('\n').trim_end_matches('\r');
        let was_none = fence == FenceState::None;
        let next_fence = step_fence_state(fence, line_no_nl);

        if was_none && next_fence == FenceState::None {
            // `---` horizontal rule explicitly splits slides.
            if is_thematic_break(line_no_nl) {
                if current_lines.iter().any(|l| !l.trim().is_empty()) {
                    raw_slides.push((current_offset, std::mem::take(&mut current_lines)));
                } else {
                    current_lines.clear();
                }
                cursor_offset += raw_line.len();
                current_offset = cursor_offset;
                fence = next_fence;
                continue;
            }

            // `#` (subsequent H1) or `##` (H2) starts a new slide when current slide already has content.
            if let Some((level, _)) = parse_any_atx_heading(line_no_nl) {
                if (level == 1 || level == 2) && current_lines.iter().any(|l| !l.trim().is_empty())
                {
                    raw_slides.push((current_offset, std::mem::take(&mut current_lines)));
                    current_offset = cursor_offset;
                }
            }
        }

        fence = next_fence;
        current_lines.push(line_no_nl.to_owned());
        cursor_offset += raw_line.len();
    }

    if current_lines.iter().any(|l| !l.trim().is_empty()) {
        raw_slides.push((current_offset, current_lines));
    }

    if raw_slides.is_empty() {
        return vec![MarkdownSlide {
            index: 0,
            title: fallback.to_owned(),
            markdown: format!("# {fallback}\n"),
            byte_offset: frontmatter.len(),
            is_cover: true,
        }];
    }

    raw_slides
        .into_iter()
        .enumerate()
        .map(|(index, (byte_offset, lines))| {
            let trimmed_md = trim_outer_blank_lines(&lines);
            let (title, is_cover) = infer_slide_title_and_cover(&lines, fallback, index == 0);
            MarkdownSlide {
                index,
                title,
                markdown: trimmed_md,
                byte_offset,
                is_cover,
            }
        })
        .collect()
}

fn trim_outer_blank_lines(lines: &[String]) -> String {
    let first = lines.iter().position(|l| !l.trim().is_empty()).unwrap_or(0);
    let last = lines
        .iter()
        .rposition(|l| !l.trim().is_empty())
        .map(|i| i + 1)
        .unwrap_or(lines.len());
    let mut out = lines[first..last].join("\n");
    out.push('\n');
    out
}

fn infer_slide_title_and_cover(
    lines: &[String],
    fallback: &str,
    first_slide: bool,
) -> (String, bool) {
    let mut fence = FenceState::None;
    let mut first_heading: Option<(usize, String)> = None;
    let mut has_subheading = false;
    let mut has_dense_block = false;
    let mut non_empty_lines = 0usize;
    let mut first_plain: Option<String> = None;

    for line in lines {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            non_empty_lines += 1;
        }
        let was_none = fence == FenceState::None;
        let next_fence = step_fence_state(fence, line);
        if !was_none || next_fence != FenceState::None {
            has_dense_block = true;
        }
        if was_none && next_fence == FenceState::None {
            if let Some((lvl, title)) = parse_any_atx_heading(line) {
                if first_heading.is_some() || lvl >= 2 {
                    has_subheading = true;
                }
                if first_heading.is_none() {
                    first_heading = Some((lvl, title));
                }
            } else if !trimmed.is_empty() {
                if trimmed.starts_with('|') && trimmed.ends_with('|') {
                    has_dense_block = true;
                }
                if first_plain.is_none() {
                    let clean = clean_inline_markdown(trimmed);
                    if !clean.is_empty() {
                        first_plain = Some(crate::text_util::truncate_chars(&clean, 48).to_owned());
                    }
                }
            }
        }
        fence = next_fence;
    }

    match first_heading {
        Some((1, title)) => (
            title,
            !has_subheading && !has_dense_block && non_empty_lines <= 6,
        ),
        Some((_, title)) => (title, false),
        None => (
            first_plain.unwrap_or_else(|| fallback.to_owned()),
            first_slide && !has_dense_block && non_empty_lines <= 6,
        ),
    }
}

fn extract_frontmatter_title(frontmatter: &str) -> Option<String> {
    for line in frontmatter.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("title:") {
            let val = rest.trim().trim_matches('"').trim_matches('\'').trim();
            if !val.is_empty() {
                return Some(val.to_owned());
            }
        }
    }
    None
}

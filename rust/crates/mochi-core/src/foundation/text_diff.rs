//! 基于 `git2` Myers 差分算法的统一视图与并排视图行内高亮引擎。

use std::ops::Range;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Removed,
    Added,
    HunkHeader,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedRow {
    pub kind: DiffLineKind,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: String,
    /// Byte ranges within `text` that changed (intraline word/char highlight).
    pub highlights: Vec<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideCell {
    pub line_no: u32,
    pub kind: DiffLineKind, // Context, Removed (left), or Added (right)
    pub text: String,
    pub highlights: Vec<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideBySideRow {
    pub hunk_header: Option<String>,
    pub left: Option<SideCell>,
    pub right: Option<SideCell>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextDiff {
    pub identical: bool,
    pub added_lines: usize,
    pub removed_lines: usize,
    pub hunks: usize,
    pub unified: Vec<UnifiedRow>,
    pub side_by_side: Vec<SideBySideRow>,
}

/// 计算两段文本的 Myers 差分，同时生成 Unified 与 Side-by-Side 行及 UTF-8 安全的行内高亮字节区间。
pub fn compute_text_diff(before: &str, after: &str, full_file: bool) -> TextDiff {
    let before_norm = normalize_newlines(before);
    let after_norm = normalize_newlines(after);

    if before_norm == after_norm {
        return build_identical_diff(&before_norm, full_file);
    }

    let mut opts = git2::DiffOptions::new();
    opts.context_lines(if full_file { 100_000 } else { 3 })
        .force_text(true);

    let Ok(patch) = git2::Patch::from_buffers(
        before_norm.as_bytes(),
        Some(Path::new("a")),
        after_norm.as_bytes(),
        Some(Path::new("b")),
        Some(&mut opts),
    ) else {
        return build_identical_diff(&after_norm, full_file);
    };

    let num_hunks = patch.num_hunks();
    if num_hunks == 0 {
        return build_identical_diff(&after_norm, full_file);
    }

    let mut diff = TextDiff {
        identical: false,
        added_lines: 0,
        removed_lines: 0,
        hunks: 0,
        unified: Vec::new(),
        side_by_side: Vec::new(),
    };

    for hunk_idx in 0..num_hunks {
        let Ok((hunk, line_count)) = patch.hunk(hunk_idx) else {
            continue;
        };
        diff.hunks += 1;

        if !full_file {
            let header = format!(
                "@@ -{},{} +{},{} @@",
                hunk.old_start(),
                hunk.old_lines(),
                hunk.new_start(),
                hunk.new_lines()
            );
            diff.unified.push(UnifiedRow {
                kind: DiffLineKind::HunkHeader,
                old_line: None,
                new_line: None,
                text: header.clone(),
                highlights: Vec::new(),
            });
            diff.side_by_side.push(SideBySideRow {
                hunk_header: Some(header),
                left: None,
                right: None,
            });
        }

        let mut pending_removed: Vec<(u32, String)> = Vec::new();
        let mut pending_added: Vec<(u32, String)> = Vec::new();

        for line_idx in 0..line_count {
            let Ok(line) = patch.line_in_hunk(hunk_idx, line_idx) else {
                continue;
            };
            match line.origin() {
                ' ' => {
                    flush_change_run(&mut diff, &mut pending_removed, &mut pending_added);
                    let old_no = line.old_lineno().unwrap_or(0);
                    let new_no = line.new_lineno().unwrap_or(0);
                    let text = clean_line_bytes(line.content());
                    diff.unified.push(UnifiedRow {
                        kind: DiffLineKind::Context,
                        old_line: Some(old_no),
                        new_line: Some(new_no),
                        text: text.clone(),
                        highlights: Vec::new(),
                    });
                    diff.side_by_side.push(SideBySideRow {
                        hunk_header: None,
                        left: Some(SideCell {
                            line_no: old_no,
                            kind: DiffLineKind::Context,
                            text: text.clone(),
                            highlights: Vec::new(),
                        }),
                        right: Some(SideCell {
                            line_no: new_no,
                            kind: DiffLineKind::Context,
                            text,
                            highlights: Vec::new(),
                        }),
                    });
                }
                '-' => {
                    if !pending_added.is_empty() {
                        flush_change_run(&mut diff, &mut pending_removed, &mut pending_added);
                    }
                    diff.removed_lines += 1;
                    let old_no = line.old_lineno().unwrap_or(0);
                    pending_removed.push((old_no, clean_line_bytes(line.content())));
                }
                '+' => {
                    diff.added_lines += 1;
                    let new_no = line.new_lineno().unwrap_or(0);
                    pending_added.push((new_no, clean_line_bytes(line.content())));
                }
                _ => {
                    // 忽略文件尾无换行标记（'<', '>', '='）及其他元标记，避免打断相邻增删配对。
                }
            }
        }

        flush_change_run(&mut diff, &mut pending_removed, &mut pending_added);
    }

    diff
}

fn normalize_newlines(input: &str) -> String {
    if input.contains('\r') {
        input.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        input.to_owned()
    }
}

fn clean_line_bytes(raw: &[u8]) -> String {
    let lossy = String::from_utf8_lossy(raw);
    clean_line_str(&lossy)
}

fn clean_line_str(line: &str) -> String {
    let trimmed = line.strip_suffix('\n').unwrap_or(line);
    let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
    if trimmed.contains('\t') {
        trimmed.replace('\t', "    ")
    } else {
        trimmed.to_owned()
    }
}

fn build_identical_diff(normalized: &str, full_file: bool) -> TextDiff {
    let mut diff = TextDiff {
        identical: true,
        ..TextDiff::default()
    };
    if !full_file || normalized.is_empty() {
        return diff;
    }
    let body = normalized.strip_suffix('\n').unwrap_or(normalized);
    for (idx, raw_line) in body.split('\n').enumerate() {
        let line_no = (idx + 1) as u32;
        let text = clean_line_str(raw_line);
        diff.unified.push(UnifiedRow {
            kind: DiffLineKind::Context,
            old_line: Some(line_no),
            new_line: Some(line_no),
            text: text.clone(),
            highlights: Vec::new(),
        });
        diff.side_by_side.push(SideBySideRow {
            hunk_header: None,
            left: Some(SideCell {
                line_no,
                kind: DiffLineKind::Context,
                text: text.clone(),
                highlights: Vec::new(),
            }),
            right: Some(SideCell {
                line_no,
                kind: DiffLineKind::Context,
                text,
                highlights: Vec::new(),
            }),
        });
    }
    diff
}

fn flush_change_run(
    diff: &mut TextDiff,
    pending_removed: &mut Vec<(u32, String)>,
    pending_added: &mut Vec<(u32, String)>,
) {
    if pending_removed.is_empty() && pending_added.is_empty() {
        return;
    }

    let removed = std::mem::take(pending_removed);
    let added = std::mem::take(pending_added);

    let paired = removed.len().min(added.len());
    let mut rem_highlights: Vec<Vec<Range<usize>>> = vec![Vec::new(); removed.len()];
    let mut add_highlights: Vec<Vec<Range<usize>>> = vec![Vec::new(); added.len()];

    for k in 0..paired {
        let (rh, ah) = compute_intraline_highlights(&removed[k].1, &added[k].1);
        rem_highlights[k] = rh;
        add_highlights[k] = ah;
    }

    for ((line_no, text), highlights) in removed.iter().zip(rem_highlights.iter()) {
        diff.unified.push(UnifiedRow {
            kind: DiffLineKind::Removed,
            old_line: Some(*line_no),
            new_line: None,
            text: text.clone(),
            highlights: highlights.clone(),
        });
    }

    for ((line_no, text), highlights) in added.iter().zip(add_highlights.iter()) {
        diff.unified.push(UnifiedRow {
            kind: DiffLineKind::Added,
            old_line: None,
            new_line: Some(*line_no),
            text: text.clone(),
            highlights: highlights.clone(),
        });
    }

    let max_len = removed.len().max(added.len());
    let mut rem_iter = removed.into_iter().zip(rem_highlights);
    let mut add_iter = added.into_iter().zip(add_highlights);

    for _ in 0..max_len {
        let left = rem_iter
            .next()
            .map(|((line_no, text), highlights)| SideCell {
                line_no,
                kind: DiffLineKind::Removed,
                text,
                highlights,
            });
        let right = add_iter
            .next()
            .map(|((line_no, text), highlights)| SideCell {
                line_no,
                kind: DiffLineKind::Added,
                text,
                highlights,
            });
        diff.side_by_side.push(SideBySideRow {
            hunk_header: None,
            left,
            right,
        });
    }
}

fn is_ascii_word(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn compute_intraline_highlights(left: &str, right: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if left == right {
        return (Vec::new(), Vec::new());
    }

    let l_chars: Vec<(usize, char)> = left.char_indices().collect();
    let r_chars: Vec<(usize, char)> = right.char_indices().collect();

    let mut prefix = 0usize;
    let max_prefix = l_chars.len().min(r_chars.len());
    while prefix < max_prefix && l_chars[prefix].1 == r_chars[prefix].1 {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix < (l_chars.len() - prefix)
        && suffix < (r_chars.len() - prefix)
        && l_chars[l_chars.len() - 1 - suffix].1 == r_chars[r_chars.len() - 1 - suffix].1
    {
        suffix += 1;
    }

    // 对 ASCII 标识符/单词对齐到完整词边界；CJK 字符保持逐字精确高亮。
    if prefix > 0 && is_ascii_word(l_chars[prefix - 1].1) {
        let continues_word = (prefix < l_chars.len() - suffix && is_ascii_word(l_chars[prefix].1))
            || (prefix < r_chars.len() - suffix && is_ascii_word(r_chars[prefix].1));
        if continues_word {
            while prefix > 0 && is_ascii_word(l_chars[prefix - 1].1) {
                prefix -= 1;
            }
        }
    }

    if suffix > 0 && is_ascii_word(l_chars[l_chars.len() - suffix].1) {
        let l_mid_end = l_chars.len() - suffix;
        let r_mid_end = r_chars.len() - suffix;
        let continues_word = (l_mid_end > prefix && is_ascii_word(l_chars[l_mid_end - 1].1))
            || (r_mid_end > prefix && is_ascii_word(r_chars[r_mid_end - 1].1));
        if continues_word {
            while suffix > 0 && is_ascii_word(l_chars[l_chars.len() - suffix].1) {
                suffix -= 1;
            }
        }
    }

    let left_range = char_slice_byte_range(left, &l_chars, prefix, l_chars.len() - suffix)
        .into_iter()
        .collect();
    let right_range = char_slice_byte_range(right, &r_chars, prefix, r_chars.len() - suffix)
        .into_iter()
        .collect();

    (left_range, right_range)
}

fn char_slice_byte_range(
    text: &str,
    chars: &[(usize, char)],
    start_char: usize,
    end_char: usize,
) -> Option<Range<usize>> {
    if start_char >= end_char || start_char >= chars.len() {
        return None;
    }
    let start_byte = chars[start_char].0;
    let end_byte = if end_char >= chars.len() {
        text.len()
    } else {
        chars[end_char].0
    };
    if start_byte < end_byte
        && end_byte <= text.len()
        && text.is_char_boundary(start_byte)
        && text.is_char_boundary(end_byte)
    {
        Some(start_byte..end_byte)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_valid_highlights(text: &str, highlights: &[Range<usize>]) {
        for range in highlights {
            assert!(range.start <= range.end);
            assert!(range.end <= text.len());
            assert!(text.is_char_boundary(range.start));
            assert!(text.is_char_boundary(range.end));
            let _ = &text[range.clone()];
        }
    }

    #[test]
    fn multiline_insertion_at_top_keeps_remaining_lines_as_context() {
        let mut body = String::new();
        for i in 1..=12 {
            body.push_str(&format!("line {i}: unchanged content\n"));
        }
        let after = format!("inserted header 1\ninserted header 2\n{body}");

        let diff = compute_text_diff(&body, &after, true);
        assert!(!diff.identical);
        assert_eq!(diff.added_lines, 2);
        assert_eq!(diff.removed_lines, 0);

        let context_count = diff
            .unified
            .iter()
            .filter(|row| row.kind == DiffLineKind::Context)
            .count();
        assert_eq!(context_count, 12);

        // 并排视图前两行为仅右侧新增，后续 12 行全部左右对齐为 Context。
        assert_eq!(diff.side_by_side.len(), 14);
        assert!(diff.side_by_side[0].left.is_none());
        assert_eq!(
            diff.side_by_side[0].right.as_ref().map(|c| c.kind),
            Some(DiffLineKind::Added)
        );
        assert_eq!(
            diff.side_by_side[2]
                .left
                .as_ref()
                .map(|c| (c.line_no, c.kind)),
            Some((1, DiffLineKind::Context))
        );
        assert_eq!(
            diff.side_by_side[2]
                .right
                .as_ref()
                .map(|c| (c.line_no, c.kind)),
            Some((3, DiffLineKind::Context))
        );
    }

    #[test]
    fn intraline_cjk_ascii_and_tabs_preserve_utf8_boundaries() {
        let before = "\t标题：今天天气很好，适合出门散步\nconst status_old = \"draft\";\nemoji 🚀 alpha beta\n";
        let after = "\t标题：今天心情很好，适合出门散步\nconst status_new = \"published\";\nemoji ✨ alpha gamma\n";

        let diff = compute_text_diff(before, after, false);
        assert!(!diff.identical);
        assert_eq!(diff.removed_lines, 3);
        assert_eq!(diff.added_lines, 3);

        for row in &diff.unified {
            assert_valid_highlights(&row.text, &row.highlights);
        }
        for sbs in &diff.side_by_side {
            if let Some(left) = &sbs.left {
                assert_valid_highlights(&left.text, &left.highlights);
            }
            if let Some(right) = &sbs.right {
                assert_valid_highlights(&right.text, &right.highlights);
            }
        }

        // 第 0 行是 HunkHeader，第 1 行是首条 Removed（CJK），仅高亮“天气” -> “心情”。
        let cjk_removed = &diff.unified[1];
        assert_eq!(cjk_removed.kind, DiffLineKind::Removed);
        assert_eq!(cjk_removed.highlights.len(), 1);
        assert_eq!(&cjk_removed.text[cjk_removed.highlights[0].clone()], "天气");

        let cjk_added = &diff.unified[4];
        assert_eq!(cjk_added.kind, DiffLineKind::Added);
        assert_eq!(cjk_added.highlights.len(), 1);
        assert_eq!(&cjk_added.text[cjk_added.highlights[0].clone()], "心情");
    }

    #[test]
    fn full_file_vs_compact_hunks_and_identical_modes() {
        let mut lines = Vec::new();
        for i in 1..=20 {
            lines.push(format!("section {i}"));
        }
        let before = lines.join("\n") + "\n";
        lines[19] = "section 20 updated".to_owned();
        let after = lines.join("\n") + "\n";

        let compact = compute_text_diff(&before, &after, false);
        assert!(!compact.identical);
        assert_eq!(compact.hunks, 1);
        assert!(compact
            .unified
            .iter()
            .any(|r| r.kind == DiffLineKind::HunkHeader));
        assert!(compact.unified.len() < 10);

        let full = compute_text_diff(&before, &after, true);
        assert!(!full.identical);
        assert!(!full
            .unified
            .iter()
            .any(|r| r.kind == DiffLineKind::HunkHeader));
        assert_eq!(full.side_by_side.len(), 20);

        let same_compact = compute_text_diff("a\r\nb\r\n", "a\nb\n", false);
        assert!(same_compact.identical);
        assert!(same_compact.unified.is_empty());

        let same_full = compute_text_diff("a\r\nb\r\n", "a\nb\n", true);
        assert!(same_full.identical);
        assert_eq!(same_full.unified.len(), 2);
        assert_eq!(same_full.side_by_side.len(), 2);
        assert_eq!(same_full.unified[0].text, "a");
        assert_eq!(same_full.unified[1].text, "b");
    }
}

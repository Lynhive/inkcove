//! 基于公共基线的纯 Rust 三路文本合并（diff3）。
//!
//! 仅对非结构化文本文件（最大 2 MiB，无 NUL 字节或裸 `\r`）执行行级无重叠合并；
//! 任一处存在行级交叠冲突时返回 `None`，由引擎退回“保留双方冲突副本”，
//! 绝不向用户笔记写入冲突标记。
use std::collections::HashMap;

pub const MAX_TEXT_MERGE_BYTES: usize = 2 * 1024 * 1024;
const MAX_EDIT_DISTANCE: usize = 4096;

/// Returns whether `rel_path` with raw `bytes` is eligible for plain-text 3-way merge.
/// Structured files (`.mcb`, `agenda/agenda.json`, `.mochi-appdata/*`) have domain-specific mergers.
pub fn is_text_merge_candidate(rel_path: &str, bytes: &[u8]) -> bool {
    if bytes.len() > MAX_TEXT_MERGE_BYTES || bytes.contains(&0) {
        return false;
    }
    if rel_path == "agenda/agenda.json"
        || rel_path.starts_with(".mochi-appdata/")
        || rel_path
            .as_bytes()
            .get(rel_path.len().saturating_sub(4)..)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(b".mcb"))
    {
        return false;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    !has_bare_cr(text)
}

fn has_bare_cr(text: &str) -> bool {
    let bytes = text.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\r' && bytes.get(i + 1) != Some(&b'\n') {
            return true;
        }
    }
    false
}

fn split_lines(text: &str) -> (Vec<String>, bool) {
    if text.is_empty() {
        return (Vec::new(), false);
    }
    let normalized = text.replace("\r\n", "\n");
    let trailing_nl = normalized.ends_with('\n');
    let body = normalized.strip_suffix('\n').unwrap_or(&normalized);
    let lines = body.split('\n').map(str::to_owned).collect();
    (lines, trailing_nl)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Hunk {
    base_start: usize,
    base_end: usize,
    new_start: usize,
    new_end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Equal,
    Delete,
    Insert,
}

/// Myers O(ND) diff over interned line IDs, returning contiguous edit hunks.
fn diff_hunks(base: &[u32], target: &[u32]) -> Option<Vec<Hunk>> {
    let mut prefix = 0;
    let max_prefix = base.len().min(target.len());
    while prefix < max_prefix && base[prefix] == target[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < base.len() - prefix
        && suffix < target.len() - prefix
        && base[base.len() - 1 - suffix] == target[target.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let a = &base[prefix..base.len() - suffix];
    let b = &target[prefix..target.len() - suffix];
    if a.is_empty() && b.is_empty() {
        return Some(Vec::new());
    }
    if a.is_empty() || b.is_empty() {
        return Some(vec![Hunk {
            base_start: prefix,
            base_end: base.len() - suffix,
            new_start: prefix,
            new_end: target.len() - suffix,
        }]);
    }

    let n = a.len();
    let m = b.len();
    let max_d = (n + m).min(MAX_EDIT_DISTANCE);
    let offset = max_d as isize;
    let mut v = vec![0isize; 2 * max_d + 1];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found_d = None;

    for d in 0..=max_d {
        let d_isize = d as isize;
        for k in (-d_isize..=d_isize).step_by(2) {
            let idx = (k + offset) as usize;
            let mut x = if k == -d_isize
                || (k != d_isize && v[(k - 1 + offset) as usize] < v[(k + 1 + offset) as usize])
            {
                v[(k + 1 + offset) as usize]
            } else {
                v[(k - 1 + offset) as usize] + 1
            };
            let mut y = x - k;
            while (x as usize) < n && (y as usize) < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x as usize >= n && y as usize >= m {
                trace.push(v.clone());
                found_d = Some(d);
                break;
            }
        }
        if found_d.is_some() {
            break;
        }
        trace.push(v.clone());
    }
    let d_final = found_d?;

    let mut ops_rev = Vec::new();
    let mut x = n as isize;
    let mut y = m as isize;
    for d in (1..=d_final).rev() {
        let prev = &trace[d - 1];
        let k = x - y;
        let d_isize = d as isize;
        let prev_k = if k == -d_isize
            || (k != d_isize && prev[(k - 1 + offset) as usize] < prev[(k + 1 + offset) as usize])
        {
            k + 1
        } else {
            k - 1
        };
        let prev_x = prev[(prev_k + offset) as usize];
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            ops_rev.push(Op::Equal);
            x -= 1;
            y -= 1;
        }
        if x > prev_x {
            ops_rev.push(Op::Delete);
            x -= 1;
        } else {
            ops_rev.push(Op::Insert);
            y -= 1;
        }
    }
    while x > 0 && y > 0 {
        ops_rev.push(Op::Equal);
        x -= 1;
        y -= 1;
    }

    let mut hunks: Vec<Hunk> = Vec::new();
    let mut bi = prefix;
    let mut ni = prefix;
    let mut cur: Option<Hunk> = None;
    for op in ops_rev.into_iter().rev() {
        match op {
            Op::Equal => {
                if let Some(h) = cur.take() {
                    hunks.push(h);
                }
                bi += 1;
                ni += 1;
            }
            Op::Delete => {
                let h = cur.get_or_insert(Hunk {
                    base_start: bi,
                    base_end: bi,
                    new_start: ni,
                    new_end: ni,
                });
                bi += 1;
                h.base_end = bi;
            }
            Op::Insert => {
                let h = cur.get_or_insert(Hunk {
                    base_start: bi,
                    base_end: bi,
                    new_start: ni,
                    new_end: ni,
                });
                ni += 1;
                h.new_end = ni;
            }
        }
    }
    if let Some(h) = cur.take() {
        hunks.push(h);
    }
    Some(hunks)
}

fn intern_lines<'a>(intern: &mut HashMap<&'a str, u32>, lines: &'a [String]) -> Vec<u32> {
    lines
        .iter()
        .map(|line| {
            let next = intern.len() as u32;
            *intern.entry(line.as_str()).or_insert(next)
        })
        .collect()
}

/// Attempts a clean 3-way line merge of UTF-8 text. Returns `None` if any
/// edited hunks overlap or touch without a clean resolution.
pub fn merge_text_three_way(base: &str, local: &str, remote: &str) -> Option<String> {
    if has_bare_cr(base) || has_bare_cr(local) || has_bare_cr(remote) {
        return None;
    }
    if local == remote || base == remote {
        return Some(local.to_owned());
    }
    if base == local {
        return Some(remote.to_owned());
    }

    let use_crlf = if local.contains("\r\n") {
        true
    } else if local.contains('\n') {
        false
    } else {
        remote.contains("\r\n") || base.contains("\r\n")
    };

    let (base_lines, base_nl) = split_lines(base);
    let (local_lines, local_nl) = split_lines(local);
    let (remote_lines, remote_nl) = split_lines(remote);

    let trailing_nl = if local_nl == remote_nl || remote_nl == base_nl {
        local_nl
    } else {
        remote_nl
    };

    let mut intern: HashMap<&str, u32> = HashMap::new();
    let base_ids = intern_lines(&mut intern, &base_lines);
    let local_ids = intern_lines(&mut intern, &local_lines);
    let remote_ids = intern_lines(&mut intern, &remote_lines);

    let local_hunks = diff_hunks(&base_ids, &local_ids)?;
    let remote_hunks = diff_hunks(&base_ids, &remote_ids)?;

    let mut merged: Vec<&str> = Vec::new();
    let mut bi = 0usize;
    let mut li = 0usize;
    let mut ri = 0usize;

    while li < local_hunks.len() || ri < remote_hunks.len() {
        match (local_hunks.get(li), remote_hunks.get(ri)) {
            (Some(lh), None) => {
                merged.extend(base_lines[bi..lh.base_start].iter().map(String::as_str));
                merged.extend(
                    local_lines[lh.new_start..lh.new_end]
                        .iter()
                        .map(String::as_str),
                );
                bi = lh.base_end;
                li += 1;
            }
            (None, Some(rh)) => {
                merged.extend(base_lines[bi..rh.base_start].iter().map(String::as_str));
                merged.extend(
                    remote_lines[rh.new_start..rh.new_end]
                        .iter()
                        .map(String::as_str),
                );
                bi = rh.base_end;
                ri += 1;
            }
            (Some(lh), Some(rh)) if lh.base_end < rh.base_start => {
                merged.extend(base_lines[bi..lh.base_start].iter().map(String::as_str));
                merged.extend(
                    local_lines[lh.new_start..lh.new_end]
                        .iter()
                        .map(String::as_str),
                );
                bi = lh.base_end;
                li += 1;
            }
            (Some(lh), Some(rh)) if rh.base_end < lh.base_start => {
                merged.extend(base_lines[bi..rh.base_start].iter().map(String::as_str));
                merged.extend(
                    remote_lines[rh.new_start..rh.new_end]
                        .iter()
                        .map(String::as_str),
                );
                bi = rh.base_end;
                ri += 1;
            }
            (Some(lh), Some(rh))
                if lh.base_start == rh.base_start
                    && lh.base_end == rh.base_end
                    && local_lines[lh.new_start..lh.new_end]
                        == remote_lines[rh.new_start..rh.new_end] =>
            {
                merged.extend(base_lines[bi..lh.base_start].iter().map(String::as_str));
                merged.extend(
                    local_lines[lh.new_start..lh.new_end]
                        .iter()
                        .map(String::as_str),
                );
                bi = lh.base_end;
                li += 1;
                ri += 1;
            }
            _ => return None,
        }
    }
    merged.extend(base_lines[bi..].iter().map(String::as_str));

    if merged.is_empty() {
        return Some(String::new());
    }
    let sep = if use_crlf { "\r\n" } else { "\n" };
    let mut out = merged.join(sep);
    if trailing_nl {
        out.push_str(sep);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_disjoint_markdown_edits_and_preserves_crlf() {
        let base = "# 标题\n\n第一段正文\n\n第二段正文\n\n结尾\n";
        let local = "# 标题（已修订）\n\n第一段正文\n\n第二段正文\n\n结尾\n";
        let remote = "# 标题\n\n第一段正文\n\n第二段正文\n\n结尾\n- 手机端补充\n";
        let merged = merge_text_three_way(base, local, remote).unwrap();
        assert_eq!(
            merged,
            "# 标题（已修订）\n\n第一段正文\n\n第二段正文\n\n结尾\n- 手机端补充\n"
        );

        let crlf_local = local.replace('\n', "\r\n");
        let crlf_merged = merge_text_three_way(base, &crlf_local, remote).unwrap();
        assert!(crlf_merged.contains("\r\n"));
        assert_eq!(crlf_merged.replace("\r\n", "\n"), merged);
    }

    #[test]
    fn identical_concurrent_edits_merge_and_overlapping_edits_return_none() {
        let base = "line 1\nline 2\nline 3\n";
        let same = "line 1\nline 2 edited\nline 3\n";
        assert_eq!(merge_text_three_way(base, same, same).unwrap(), same);

        let a = "line 1\nfrom A\nline 3\n";
        let b = "line 1\nfrom B\nline 3\n";
        assert!(merge_text_three_way(base, a, b).is_none());

        // Adjacent line edits without a shared context line also refuse silent merge.
        let adj_a = "line 1A\nline 2\nline 3\n";
        let adj_b = "line 1\nline 2B\nline 3\n";
        assert!(merge_text_three_way(base, adj_a, adj_b).is_none());
    }

    #[test]
    fn filters_binary_and_structured_formats() {
        assert!(is_text_merge_candidate("notes/plan.md", b"# Hello\n"));
        assert!(!is_text_merge_candidate("img.png", b"\x89PNG\r\n\x1a\n\0"));
        assert!(!is_text_merge_candidate("agenda/agenda.json", b"{}"));
        assert!(!is_text_merge_candidate("db/tasks.mcb", b"{}"));
        assert!(!is_text_merge_candidate(
            ".mochi-appdata/favorites.json",
            b"{}"
        ));
    }
}

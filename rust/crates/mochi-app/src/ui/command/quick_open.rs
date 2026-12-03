//! 快速打开文件匹配排序与安全新建笔记候选项生成。

pub(super) use mochi_core::paths::path_key;

use std::path::{Path, PathBuf};

/// 一个可快速打开的文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatFile {
    pub path: PathBuf,
    pub name: String,
    /// 相对工作区（或库）的 POSIX 路径。与文件名相同则不另起一行显示。
    pub relative: String,
    pub is_link: bool,
    /// 搜索索引提供的别名；匹配后仍指向 `path`。
    pub aliases: Vec<String>,
}

/// 遍历工作区收集文件，供后台索引不可用时降级使用。
/// 跳过索引忽略清单中的目录，并且不把目录符号链接误记成文件。
pub fn collect_files(root: &Path) -> Vec<FlatFile> {
    let mut out = Vec::new();
    let mut pending = vec![(root.to_path_buf(), String::new(), true)];
    while let Some((path, relative, is_directory)) = pending.pop() {
        if is_directory {
            let Ok(entries) = std::fs::read_dir(&path) else {
                continue;
            };
            let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries.into_iter().rev() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || mochi_core::metadata_index::is_ignored_dir_name(&name) {
                    continue;
                }
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let child_relative = if relative.is_empty() {
                    name
                } else {
                    format!("{relative}/{name}")
                };
                if file_type.is_dir() {
                    pending.push((entry.path(), child_relative, true));
                } else if file_type.is_file() || (file_type.is_symlink() && entry.path().is_file())
                {
                    pending.push((entry.path(), child_relative, false));
                }
                // Symlinked directories and non-file entries are intentionally omitted.
            }
            continue;
        }

        let Some(name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            continue;
        };
        let is_link =
            name.to_lowercase().ends_with(".mclink") || name.to_lowercase().ends_with(".url");
        out.push(FlatFile {
            path,
            name,
            relative,
            is_link,
            aliases: Vec::new(),
        });
    }
    out
}

/// 与旧调用点兼容的文件筛选器。快速打开 UI 使用 [`super::State::file_results`]，
/// 这里仅返回已有文件，保留给需要 `PathBuf` 列表的调用方。
pub fn filter_files(files: &[FlatFile], recent: &[PathBuf], query: &str) -> Vec<FlatFile> {
    file_results(files, recent, query, None, ".md", false)
        .into_iter()
        .filter(|result| !matches!(&result.kind, FileResultKind::Create))
        .map(|result| result.file)
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileResult {
    pub file: FlatFile,
    pub kind: FileResultKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileResultKind {
    Existing,
    /// 输入命中了别名；`file.path` 仍是实际目标。
    Alias(String),
    /// 输入的是一个安全的相对路径，可在 `file.path` 创建。
    Create,
}

const MAX_FILE_RESULTS: usize = 50;
const MAX_RECENT_FILES: usize = 10;

pub(super) fn file_results(
    files: &[FlatFile],
    recent: &[PathBuf],
    query: &str,
    creation_root: Option<&Path>,
    creation_extension: &str,
    loading: bool,
) -> Vec<FileResult> {
    let query = query.trim();
    if query.is_empty() {
        let mut seen_recent = std::collections::HashSet::new();
        let mut results = Vec::with_capacity(MAX_RECENT_FILES);
        for path in recent {
            let key = path_key(path);
            if !seen_recent.insert(key.clone()) {
                continue;
            }
            if let Some(file) = files.iter().find(|file| path_key(&file.path) == key) {
                results.push(FileResult {
                    file: file.clone(),
                    kind: FileResultKind::Existing,
                });
                if results.len() == MAX_RECENT_FILES {
                    break;
                }
            }
        }

        if results.is_empty() {
            let mut seen_files = std::collections::HashSet::new();
            return files
                .iter()
                .filter(|file| seen_files.insert(path_key(&file.path)))
                .take(MAX_FILE_RESULTS)
                .map(|file| FileResult {
                    file: file.clone(),
                    kind: FileResultKind::Existing,
                })
                .collect();
        }
        return results;
    }

    let q = query.to_lowercase();
    let mut recency: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (index, path) in recent.iter().enumerate() {
        recency.entry(path_key(path)).or_insert(index);
    }
    let normalized_query = mochi_core::paths::to_forward_slashes(&q);
    let mut scored: Vec<(i32, usize, usize, usize, &FlatFile, FileResultKind)> = Vec::new();
    let mut seen_files = std::collections::HashSet::new();
    let mut has_exact = false;

    for (catalog_index, file) in files.iter().enumerate() {
        if !seen_files.insert(path_key(&file.path)) {
            continue;
        }
        let file_name = file.name.to_lowercase();
        let relative = mochi_core::paths::to_forward_slashes(&file.relative).to_lowercase();
        let direct_exact = file_name == q || relative == normalized_query;
        let direct_stem_exact =
            document_stem(&file_name) == q || document_stem(&relative) == normalized_query;
        let mut best =
            score_file(file, &normalized_query).map(|score| (score, 0, FileResultKind::Existing));
        if direct_exact || direct_stem_exact {
            has_exact = true;
            if direct_exact {
                best = Some((20_000, 0, FileResultKind::Existing));
            }
        }

        for (alias_index, alias) in file.aliases.iter().enumerate() {
            let alias_lower = mochi_core::paths::to_forward_slashes(&alias.to_lowercase());
            let alias_exact = alias_lower == normalized_query;
            let alias_stem_exact = document_stem(&alias_lower) == normalized_query;
            if alias_exact || alias_stem_exact {
                has_exact = true;
            }
            let Some(score) = score_text(&alias_lower, &normalized_query) else {
                continue;
            };
            let score = if alias_exact { 20_000 } else { score };
            // A direct file match wins equal scores; alias ties preserve index order.
            let alias_rank = alias_index + 1;
            if best.as_ref().is_none_or(|(best_score, best_alias, _)| {
                score > *best_score || (score == *best_score && alias_rank < *best_alias)
            }) {
                best = Some((score, alias_rank, FileResultKind::Alias(alias.clone())));
            }
        }
        if let Some((score, alias_index, kind)) = best {
            scored.push((
                score,
                *recency.get(&path_key(&file.path)).unwrap_or(&usize::MAX),
                catalog_index,
                alias_index,
                file,
                kind,
            ));
        }
    }

    // Fuzzy score first, then MRU position; final source indices make ties stable.
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    let mut results: Vec<FileResult> = scored
        .into_iter()
        .take(MAX_FILE_RESULTS)
        .map(|(_, _, _, _, file, kind)| FileResult {
            file: file.clone(),
            kind,
        })
        .collect();

    if !loading && !has_exact {
        if let Some(root) = creation_root {
            if let Some(relative) = creation_relative_path(query, creation_extension) {
                let path = root.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
                let name = relative.rsplit('/').next().unwrap_or(&relative).to_owned();
                results.push(FileResult {
                    file: FlatFile {
                        path,
                        name,
                        relative,
                        is_link: false,
                        aliases: Vec::new(),
                    },
                    kind: FileResultKind::Create,
                });
            }
        }
    }
    results
}

fn document_stem(value: &str) -> &str {
    value
        .strip_suffix(".md")
        .or_else(|| value.strip_suffix(".mc"))
        .unwrap_or(value)
}

/// 按字符打分文件名与完整路径，各自维护匹配位置和分隔符边界。
fn score_file(file: &FlatFile, query: &str) -> Option<i32> {
    match (
        score_haystack(&file.name, query),
        score_haystack(&file.relative, query),
    ) {
        (Some(name), Some(path)) => Some(name.max(path)),
        (Some(name), None) => Some(name),
        (None, Some(path)) => Some(path),
        (None, None) => None,
    }
}

fn score_text(value: &str, query: &str) -> Option<i32> {
    score_haystack(value, query)
}

fn score_haystack(value: &str, query: &str) -> Option<i32> {
    let haystack: Vec<char> = value.to_lowercase().chars().collect();
    let mut score = 0;
    let mut last: i64 = -1;
    let mut consecutive = 0;
    for character in query.chars() {
        let from = (last + 1) as usize;
        let index = haystack
            .iter()
            .skip(from)
            .position(|candidate| *candidate == character)?
            + from;
        if index as i64 == last + 1 {
            consecutive += 1;
            score += 5 + consecutive;
        } else {
            consecutive = 0;
            score += 1;
        }
        if index == 0
            || matches!(
                haystack.get(index - 1),
                Some('/') | Some('-') | Some('_') | Some(' ')
            )
        {
            score += 10;
        }
        last = index as i64;
    }
    Some(score)
}

fn creation_relative_path(query: &str, creation_extension: &str) -> Option<String> {
    let normalized = mochi_core::paths::to_forward_slashes(query.trim());
    if !valid_windows_relative_path(&normalized) {
        return None;
    }
    let mut relative = normalized;
    let leaf = relative.rsplit('/').next()?;
    let lower = leaf.to_lowercase();
    if !lower.ends_with(".md") && !lower.ends_with(".mc") {
        let extension = if creation_extension.starts_with('.')
            && creation_extension.len() > 1
            && creation_extension
                .chars()
                .skip(1)
                .all(|c| c.is_ascii_alphanumeric())
        {
            creation_extension
        } else {
            ".md"
        };
        relative.push_str(extension);
    }
    Some(relative)
}

fn valid_windows_relative_path(path: &str) -> bool {
    if path.is_empty()
        || path.starts_with('/')
        || path.starts_with('\\')
        || path.as_bytes().get(1) == Some(&b':')
        || path.contains('\0')
    {
        return false;
    }
    for component in path.split('/') {
        if component.is_empty()
            || component == "."
            || component == ".."
            || component.ends_with('.')
            || component.ends_with(' ')
            || component
                .chars()
                .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        {
            return false;
        }
        let device_name = component
            .split('.')
            .next()
            .unwrap_or(component)
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        if matches!(
            device_name.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            device_name.strip_prefix(prefix).is_some_and(|digit| {
                matches!(
                    digit,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }) {
            return false;
        }
    }
    true
}

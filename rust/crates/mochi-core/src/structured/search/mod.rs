//! 查询 AST 决定文件与内容命中，FTS5 辅助排序。对外 span 使用 UTF-16 码元偏移。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::files::locale_compare;
use crate::metadata_index::{FtsCandidate, MetadataIndexService};
use crate::note_parser;

pub mod execution;
pub mod query;
pub mod saved;

#[cfg(test)]
mod acceptance_tests;

const PREVIEW_LENGTH: usize = 260;
const PREVIEW_LEAD: usize = 48;
const READ_CONCURRENCY: usize = 12;
const MAX_FILE_SIZE: u64 = 2 * 1024 * 1024;
const DAY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
const MAX_SPANS_PER_LINE: usize = 64;

// ---------- 结果形状（与 workspace-search.ts 的接口一一对应）----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatchSpan {
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchResultLine {
    pub id: String,
    pub path: String,
    pub line: u32,
    pub content: String,
    pub score: f64,
    pub match_start: u32,
    pub match_end: u32,
    pub spans: Vec<SearchMatchSpan>,
    pub match_text: String,
    pub occurrence: u32,
    pub base_location: Option<crate::base::BaseLocation>,
    pub image_ocr_location: Option<crate::image_ocr::ImageOcrMatchLocation>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchFileGroup {
    pub path: String,
    pub title: String,
    pub rel_path: String,
    pub score: f64,
    pub match_count: u32,
    pub title_matched: bool,
    pub mtime_ms: i64,
    pub matches: Vec<SearchResultLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchStats {
    pub total_matches: u32,
    pub total_files: usize,
    pub truncated: bool,
    pub duration_ms: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchQueryResult {
    pub groups: Vec<SearchFileGroup>,
    pub stats: SearchStats,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub use_regex: bool,
    pub whole_word: bool,
    /// 多词查询是否要求整句连续出现（否则 AND 关系）。
    pub match_phrase: bool,
    /// 限定扩展名（含点），空表示不限。
    pub extensions: Vec<String>,
    pub max_results: usize,
    pub max_per_file: usize,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            case_sensitive: false,
            use_regex: false,
            whole_word: false,
            match_phrase: false,
            extensions: Vec::new(),
            max_results: 200,
            max_per_file: 8,
        }
    }
}

// ---------- 查询解析 ----------

static QUERY_TOKENIZER: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r#""([^"]*)"|(\S+)"#).unwrap());

/// 空白拆词；`"..."` 内作为整体。
pub fn tokenize_query(raw: &str) -> Vec<String> {
    QUERY_TOKENIZER
        .captures_iter(raw)
        .filter_map(|c| {
            let term = c
                .get(1)
                .or_else(|| c.get(2))
                .map(|m| m.as_str().trim().to_owned())?;
            (!term.is_empty()).then_some(term)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedQuery {
    pub terms: Vec<String>,
    pub fts_terms: Vec<String>,
}

pub fn parse_query(raw: &str, options: &SearchOptions) -> ParsedQuery {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ParsedQuery {
            terms: vec![],
            fts_terms: vec![],
        };
    }
    if options.use_regex {
        // 正则无法转成 FTS 表达式 → fts_terms 留空，调用方回退全量扫描
        return ParsedQuery {
            terms: vec![trimmed.into()],
            fts_terms: vec![],
        };
    }
    if options.match_phrase {
        return ParsedQuery {
            terms: vec![trimmed.into()],
            fts_terms: vec![trimmed.into()],
        };
    }
    let terms = tokenize_query(trimmed);
    if terms.is_empty() {
        ParsedQuery {
            terms: vec![trimmed.into()],
            fts_terms: vec![],
        }
    } else {
        ParsedQuery {
            fts_terms: terms.clone(),
            terms,
        }
    }
}

// ---------- 匹配器 ----------

/// 查询词含 CJK 字符时，整词搜索不添加 ASCII 词边界。
///
/// `(?-u:\b)` 关闭 Unicode 词边界、退回 ASCII 语义，等价于 JS 不带 `u` 标志的 `\b`，
/// 也对应 C# 版 `RegexOptions.ECMAScript` 的行为。
fn apply_whole_word(source: &str, term: &str) -> String {
    if note_parser::contains_cjk(term) {
        source.to_owned()
    } else {
        format!(r"(?-u:\b)(?:{source})(?-u:\b)")
    }
}

fn build_term_pattern(term: &str, options: &SearchOptions) -> String {
    let source = if options.use_regex {
        term.to_owned()
    } else {
        regex::escape(term)
    };
    if options.whole_word {
        apply_whole_word(&source, term)
    } else {
        source
    }
}

pub struct QueryMatcher {
    pub combined: Regex,
    pub per_term: Vec<Regex>,
    pub terms: Vec<String>,
}

/// 正则语法非法时返回 `Err`，由调用方转为提示。
pub fn create_matcher(
    parsed: &ParsedQuery,
    options: &SearchOptions,
) -> Result<QueryMatcher, regex::Error> {
    let flags = if options.case_sensitive { "" } else { "(?i)" };
    let patterns: Vec<String> = parsed
        .terms
        .iter()
        .map(|t| build_term_pattern(t, options))
        .collect();

    let combined_src = format!(
        "{flags}{}",
        patterns
            .iter()
            .map(|p| format!("(?:{p})"))
            .collect::<Vec<_>>()
            .join("|")
    );
    let combined = Regex::new(&combined_src)?;
    let per_term = patterns
        .iter()
        .map(|p| Regex::new(&format!("{flags}{p}")))
        .collect::<Result<Vec<_>, _>>()?;

    Ok(QueryMatcher {
        combined,
        per_term,
        terms: parsed.terms.clone(),
    })
}

/// 字节偏移 → UTF-16 码元偏移。
fn to_utf16_offset(line: &str, byte_offset: usize) -> usize {
    line[..byte_offset].encode_utf16().count()
}

/// 收集一行内全部命中区间（UTF-16 偏移）；零宽匹配跳过防死循环。
pub fn collect_line_spans(line: &str, matcher: &Regex, limit: usize) -> Vec<SearchMatchSpan> {
    let mut spans = Vec::new();
    for m in matcher.find_iter(line) {
        if m.start() == m.end() {
            continue;
        }
        spans.push(SearchMatchSpan {
            start: to_utf16_offset(line, m.start()) as u32,
            end: to_utf16_offset(line, m.end()) as u32,
        });
        if spans.len() >= limit {
            break;
        }
    }
    spans
}

// ---------- 预览 ----------

/// 长行裁成以首个命中为中心的预览片段，同步平移高亮区间，两端补省略号。
///
/// 全程在 UTF-16 码元空间计算，与 JS 字符串下标语义一致
/// （若按 UTF-8 字节计数，260 的窗口对中文仅约 86 个字，预览会明显偏短）。
pub fn build_preview(line: &str, spans: &[SearchMatchSpan]) -> (String, Vec<SearchMatchSpan>) {
    let units: Vec<u16> = line.encode_utf16().collect();
    let len = units.len();
    let trimmed_start = len - line.trim_start().encode_utf16().count();
    let anchor = spans
        .first()
        .map(|s| s.start as usize)
        .unwrap_or(trimmed_start);

    if len <= PREVIEW_LENGTH && trimmed_start == 0 {
        return (line.to_owned(), spans.to_vec());
    }

    let mut start = trimmed_start.max(anchor.saturating_sub(PREVIEW_LEAD));
    if len - start < PREVIEW_LENGTH {
        start = trimmed_start.max(len.saturating_sub(PREVIEW_LENGTH));
    }
    let end = len.min(start + PREVIEW_LENGTH);

    let prefix = if start > trimmed_start { "…" } else { "" };
    let suffix = if end < len { "…" } else { "" };
    let prefix_len = prefix.encode_utf16().count();

    let shifted = spans
        .iter()
        .filter(|s| (s.end as usize) > start && (s.start as usize) < end)
        .map(|s| SearchMatchSpan {
            start: prefix_len.max((s.start as usize + prefix_len).saturating_sub(start)) as u32,
            end: (prefix_len + (end - start))
                .min((s.end as usize + prefix_len).saturating_sub(start)) as u32,
        })
        .collect();

    let body = String::from_utf16_lossy(&units[start..end]);
    (format!("{prefix}{body}{suffix}"), shifted)
}

// ---------- 打分 ----------

static HEADING_LINE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"^\s{0,3}#{1,6}\s+\S").unwrap());
static LIST_MARKER: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"^\s*(?:[-*+]|\d+\.)\s+").unwrap());

fn score_line(line: &str, spans: &[SearchMatchSpan], line_index: usize) -> f64 {
    let mut score = 1.0;
    if HEADING_LINE.is_match(line) {
        score += 3.0;
    } else if LIST_MARKER.is_match(line) {
        score += 0.3;
    }
    score += (spans.len().saturating_sub(1)).min(4) as f64 * 0.8;
    if spans.first().map(|s| s.start).unwrap_or(0) <= 8 {
        score += 0.5;
    }
    score += 1.0 / (1.0 + line_index as f64 * 0.02);
    score
}

fn normalize_for_compare(value: &str, case_sensitive: bool) -> String {
    if case_sensitive {
        value.to_owned()
    } else {
        value.to_lowercase()
    }
}

fn score_title(title: &str, terms: &[String], case_sensitive: bool) -> f64 {
    let haystack = normalize_for_compare(title, case_sensitive);
    let mut score = 0.0;
    for term in terms {
        let needle = normalize_for_compare(term, case_sensitive);
        if needle.is_empty() {
            continue;
        }
        if haystack == needle {
            score += 10.0;
        } else if haystack.starts_with(&needle) {
            score += 5.0;
        } else if haystack.contains(&needle) {
            score += 3.0;
        }
    }
    score
}

fn score_path(rel_path: &str, terms: &[String], case_sensitive: bool) -> f64 {
    let haystack = normalize_for_compare(rel_path, case_sensitive);
    terms
        .iter()
        .map(|t| normalize_for_compare(t, case_sensitive))
        .filter(|n| !n.is_empty() && haystack.contains(n.as_str()))
        .count() as f64
        * 0.6
}

fn score_recency(mtime_ms: i64, now: i64) -> f64 {
    if mtime_ms == 0 {
        return 0.0;
    }
    let age_days = (((now - mtime_ms) as f64) / DAY_MS).max(0.0);
    2.0 / (1.0 + age_days / 7.0)
}

/// bm25 是负数、越负越相关；归一到 0..3 后并入总分。
fn normalize_rank(rank: f64) -> f64 {
    if !rank.is_finite() || rank >= 0.0 {
        0.0
    } else {
        (-rank / 4.0).min(3.0)
    }
}

// ---------- 文件扫描 ----------

struct FileScan {
    lines: Vec<SearchResultLine>,
    total_matches: u32,
    matched_all_terms: bool,
}

fn scan_file_content(
    file_path: &str,
    content: &str,
    matcher: &QueryMatcher,
    max_per_file: usize,
) -> FileScan {
    let mut scored: Vec<SearchResultLine> = Vec::new();
    let mut total_matches = 0u32;

    let needs_term_check = matcher.per_term.len() > 1;
    let mut seen_terms = vec![false; matcher.per_term.len()];
    let mut occurrences: HashMap<String, u32> = HashMap::new();

    for (index, line) in content
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .enumerate()
    {
        let spans = collect_line_spans(line, &matcher.combined, MAX_SPANS_PER_LINE);
        if spans.is_empty() {
            continue;
        }
        total_matches += spans.len() as u32;

        if needs_term_check {
            for (t, re) in matcher.per_term.iter().enumerate() {
                if !seen_terms[t] && re.is_match(line) {
                    seen_terms[t] = true;
                }
            }
        }

        let units: Vec<u16> = line.encode_utf16().collect();
        let slice = |s: &SearchMatchSpan| {
            String::from_utf16_lossy(&units[s.start as usize..s.end as usize])
        };

        let match_text = slice(&spans[0]);
        let mut occurrence = 0u32;
        for (i, span) in spans.iter().enumerate() {
            let key = slice(span).to_lowercase();
            let seen = occurrences.get(&key).copied().unwrap_or(0);
            if i == 0 {
                occurrence = seen;
            }
            occurrences.insert(key, seen + 1);
        }

        let (preview_content, preview_spans) = build_preview(line, &spans);
        let first = preview_spans
            .first()
            .copied()
            .unwrap_or(SearchMatchSpan { start: 0, end: 0 });

        scored.push(SearchResultLine {
            id: format!("{file_path}:{}:{}", index + 1, spans[0].start),
            path: file_path.to_owned(),
            line: (index + 1) as u32,
            content: preview_content,
            score: score_line(line, &spans, index),
            match_start: first.start,
            match_end: first.end,
            spans: preview_spans,
            match_text,
            occurrence,
            base_location: None,
            image_ocr_location: None,
        });
    }

    scored.sort_by(|l, r| {
        r.score
            .partial_cmp(&l.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| l.line.cmp(&r.line))
    });
    scored.truncate(max_per_file);

    FileScan {
        lines: scored,
        total_matches,
        matched_all_terms: !needs_term_check || seen_terms.iter().all(|b| *b),
    }
}

fn scan_base_content(
    file_path: &str,
    content: &str,
    matcher: &QueryMatcher,
    max_per_file: usize,
) -> Option<FileScan> {
    let document = crate::base::parse_base_document(content).ok()?;
    let mut lines = Vec::new();
    let mut locations = Vec::new();
    // 将文件名加入搜索文本，但不为文件名命中设置单元格位置。
    lines.push(
        Path::new(file_path)
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    locations.push(None);
    for entry in crate::base::base_search_entries(&document) {
        for line in entry.text.lines() {
            lines.push(line.to_owned());
            locations.push(Some(entry.location.clone()));
        }
    }
    let mut scan = scan_file_content(file_path, &lines.join("\n"), matcher, max_per_file);
    for matched in &mut scan.lines {
        matched.base_location = locations
            .get(matched.line.saturating_sub(1) as usize)
            .cloned()
            .flatten();
    }
    Some(scan)
}

// ---------- 主流程 ----------

pub struct SearchService {
    workspace_path: PathBuf,
    index: Arc<MetadataIndexService>,
}

impl SearchService {
    pub fn new(workspace_path: impl AsRef<Path>, index: Arc<MetadataIndexService>) -> Self {
        Self {
            workspace_path: workspace_path.as_ref().to_path_buf(),
            index,
        }
    }

    pub fn search(&self, raw_query: &str, options: &SearchOptions) -> SearchQueryResult {
        self.search_cancellable(raw_query, options, &AtomicBool::new(false))
    }

    /// 在打开更多文件之前，先停掉已被取代的 UI 请求。现有调用方
    /// 保持同步 API 与一致的结果语义不变。
    pub fn search_cancellable(
        &self,
        raw_query: &str,
        options: &SearchOptions,
        cancel: &AtomicBool,
    ) -> SearchQueryResult {
        let started_at = crate::jstime::now_millis();
        let empty = |error: Option<String>| SearchQueryResult {
            groups: vec![],
            stats: SearchStats {
                total_matches: 0,
                total_files: 0,
                truncated: false,
                duration_ms: crate::jstime::now_millis() - started_at,
            },
            error,
        };

        if cancel.load(AtomicOrdering::Relaxed) {
            return empty(Some("搜索已取消".into()));
        }
        if !options.use_regex && !options.match_phrase {
            if raw_query.trim().is_empty() {
                return empty(None);
            }
            return match query::parse_expression(raw_query) {
                Ok(expression) => self.search_expression_cancellable(&expression, options, cancel),
                Err(error) => empty(Some(error.to_string())),
            };
        }
        let parsed = parse_query(raw_query, options);
        if parsed.terms.is_empty() {
            return empty(None);
        }

        let matcher = match create_matcher(&parsed, options) {
            Ok(m) => m,
            Err(_) => {
                return empty(Some(
                    if options.use_regex {
                        "正则表达式语法有误"
                    } else {
                        "搜索条件无法解析"
                    }
                    .into(),
                ))
            }
        };

        let candidates = self.collect_candidates(&parsed, options);
        if cancel.load(AtomicOrdering::Relaxed) {
            return empty(Some("搜索已取消".into()));
        }
        let now = crate::jstime::now_millis();
        let name_terms: &[String] = if options.use_regex {
            &[]
        } else {
            &matcher.terms
        };
        let ocr_snapshot = crate::image_ocr::ImageOcrStore::load_snapshot(&self.workspace_path);

        // 并发读文件。用作用域线程 + 原子游标做工作窃取，避免引入 rayon/tokio 依赖。
        let cursor = AtomicUsize::new(0);
        let collected: Mutex<Vec<SearchFileGroup>> = Mutex::new(Vec::new());
        let ocr_ref = ocr_snapshot.as_ref();
        let ws_root = self.workspace_path.as_path();
        std::thread::scope(|scope| {
            for _ in 0..READ_CONCURRENCY.min(candidates.len().max(1)) {
                scope.spawn(|| loop {
                    if cancel.load(AtomicOrdering::Relaxed) {
                        break;
                    }
                    let i = cursor.fetch_add(1, AtomicOrdering::Relaxed);
                    let Some(candidate) = candidates.get(i) else {
                        break;
                    };
                    if let Some(group) = scan_candidate(
                        candidate, &matcher, options, name_terms, ws_root, ocr_ref, now,
                    ) {
                        collected
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(group);
                    }
                });
            }
        });

        if cancel.load(AtomicOrdering::Relaxed) {
            return empty(Some("搜索已取消".into()));
        }
        let mut hits = collected.into_inner().unwrap_or_else(|e| e.into_inner());
        if let Some(snap) = ocr_ref {
            hits.extend(scan_ocr_pdf_groups_matcher(
                ws_root, snap, &matcher, options, name_terms, now,
            ));
        }
        hits.sort_by(|l, r| {
            r.score
                .partial_cmp(&l.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| locale_compare(&l.rel_path, &r.rel_path))
        });

        let mut limited = Vec::new();
        let mut shown = 0usize;
        for group in &hits {
            if shown >= options.max_results {
                break;
            }
            shown += group.matches.len();
            limited.push(group.clone());
        }

        SearchQueryResult {
            stats: SearchStats {
                total_matches: hits.iter().map(|g| g.match_count).sum(),
                total_files: hits.len(),
                truncated: hits.len() > limited.len(),
                duration_ms: crate::jstime::now_millis() - started_at,
            },
            groups: limited,
            error: None,
        }
    }

    /// 候选集：FTS 优先；索引帮不上忙时才扫全库
    /// （正则无法转 FTS 或无候选命中，后者用于兜底 FTS 无法词中匹配的情况）。
    fn collect_candidates(
        &self,
        parsed: &ParsedQuery,
        options: &SearchOptions,
    ) -> Vec<FtsCandidate> {
        // 写成自由函数以规避闭包的借用限制：若用闭包会持续持有 map 的可变借用，导致后续无法读取 map.is_empty()
        fn add(
            map: &mut HashMap<String, FtsCandidate>,
            options: &SearchOptions,
            candidate: FtsCandidate,
        ) {
            if !options.extensions.is_empty() {
                let ext = Path::new(&candidate.path)
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                    .unwrap_or_default();
                if !options.extensions.iter().any(|e| e.to_lowercase() == ext) {
                    return;
                }
            }
            let key = candidate.path.to_lowercase();
            // 同一文件保留带 bm25 的那份
            match map.get(&key) {
                Some(existing) if !(existing.rank == 0.0 && candidate.rank != 0.0) => {}
                _ => {
                    map.insert(key, candidate);
                }
            }
        }

        let mut map: HashMap<String, FtsCandidate> = HashMap::new();

        let fts = if parsed.fts_terms.is_empty() {
            None
        } else {
            self.index
                .find_fts_candidates(&parsed.fts_terms, options.max_results)
        };
        if let Some(list) = &fts {
            for c in list {
                add(&mut map, options, c.clone());
            }
        }

        if fts.is_none() || map.is_empty() {
            let indexed = self.index.list_indexed_files();
            if !indexed.is_empty() {
                for c in indexed {
                    add(&mut map, options, c);
                }
            } else {
                for file in collect_disk_files(&self.workspace_path) {
                    let rel = crate::paths::to_forward_slashes(
                        &file
                            .strip_prefix(&self.workspace_path)
                            .unwrap_or(&file)
                            .to_string_lossy(),
                    );
                    add(
                        &mut map,
                        options,
                        FtsCandidate {
                            path: file.to_string_lossy().into_owned(),
                            title: file
                                .file_stem()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                            rel_path: rel,
                            mtime_ms: 0,
                            rank: 0.0,
                        },
                    );
                }
            }
        }

        // 旧索引可能直接索引了引用 URL 本身（未索引显示标签）。
        // 在 base 重建索引之前，先让它留在候选集里。
        let has_ocr_sidecar = crate::image_ocr::ImageOcrStore::exists(&self.workspace_path);
        for candidate in self
            .index
            .list_indexed_files()
            .into_iter()
            .filter(|candidate| {
                let lower = candidate.path.to_ascii_lowercase();
                lower.ends_with(".mcb")
                    || (has_ocr_sidecar && (lower.ends_with(".md") || lower.ends_with(".mc")))
            })
        {
            add(&mut map, options, candidate);
        }
        map.into_values().collect()
    }
}

fn scan_candidate(
    candidate: &FtsCandidate,
    matcher: &QueryMatcher,
    options: &SearchOptions,
    name_terms: &[String],
    workspace_root: &Path,
    ocr_snapshot: Option<&crate::image_ocr::OcrWorkspaceSnapshot>,
    now: i64,
) -> Option<SearchFileGroup> {
    let meta = std::fs::metadata(&candidate.path).ok()?;
    if meta.len() > MAX_FILE_SIZE {
        return None;
    }
    let content = std::fs::read_to_string(&candidate.path).ok()?;

    let is_base = candidate.path.to_ascii_lowercase().ends_with(".mcb");
    let mut scan = if is_base {
        scan_base_content(&candidate.path, &content, matcher, options.max_per_file)?
    } else {
        scan_file_content(&candidate.path, &content, matcher, options.max_per_file)
    };
    if !is_base {
        if let Some(snap) = ocr_snapshot {
            let doc_label = Path::new(&candidate.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| candidate.title.clone());
            append_note_ocr_matches_for_matcher(
                &candidate.path,
                &doc_label,
                workspace_root,
                &content,
                snap,
                matcher,
                options.max_per_file,
                &mut scan,
            );
        }
    }
    if scan.lines.is_empty() || !scan.matched_all_terms {
        return None;
    }

    let mtime_ms = if candidate.mtime_ms != 0 {
        candidate.mtime_ms
    } else {
        meta.modified()
            .ok()
            .and_then(crate::jstime::system_time_millis)
            .unwrap_or(0)
    };

    let title_score = score_title(&candidate.title, name_terms, options.case_sensitive);
    let score = normalize_rank(candidate.rank)
        + title_score
        + score_path(&candidate.rel_path, name_terms, options.case_sensitive)
        + (1.0 + scan.total_matches as f64).log2()
        + score_recency(mtime_ms, now)
        + scan.lines[0].score * 0.4;

    Some(SearchFileGroup {
        path: candidate.path.clone(),
        title: candidate.title.clone(),
        rel_path: if candidate.rel_path.is_empty() {
            Path::new(&candidate.path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            candidate.rel_path.clone()
        },
        score,
        match_count: scan.total_matches,
        title_matched: title_score > 0.0,
        mtime_ms,
        matches: scan.lines,
    })
}

#[allow(clippy::too_many_arguments)]
fn append_note_ocr_matches_for_matcher(
    file_path: &str,
    doc_label: &str,
    workspace_root: &Path,
    content: &str,
    snap: &crate::image_ocr::OcrWorkspaceSnapshot,
    matcher: &QueryMatcher,
    max_per_file: usize,
    scan: &mut FileScan,
) {
    let image_refs =
        crate::image_ocr::extract_note_images(Path::new(file_path), workspace_root, content);
    if image_refs.is_empty() {
        return;
    }
    let mut combined_doc_and_ocr = content.to_owned();
    for img_ref in &image_refs {
        let Some(ocr_entry) = snap.get_image(&img_ref.rel_key) else {
            continue;
        };
        combined_doc_and_ocr.push('\n');
        combined_doc_and_ocr.push_str(&ocr_entry.payload.text);
        for (line_idx, ocr_line) in ocr_entry.payload.lines.iter().enumerate() {
            let spans = collect_line_spans(&ocr_line.text, &matcher.combined, MAX_SPANS_PER_LINE);
            if spans.is_empty() {
                continue;
            }
            scan.total_matches = scan.total_matches.saturating_add(spans.len() as u32);
            let u16_vec: Vec<u16> = ocr_line.text.encode_utf16().collect();
            let s0 = (spans[0].start as usize).min(u16_vec.len());
            let e0 = (spans[0].end as usize).min(u16_vec.len());
            let match_text = String::from_utf16_lossy(&u16_vec[s0..e0]);
            let boxes = crate::image_ocr::compute_match_boxes(ocr_line, &spans);
            let (raw_preview, raw_preview_spans) = build_preview(&ocr_line.text, &spans);
            let (preview_content, preview_spans) = crate::image_ocr::format_ocr_hit_preview(
                doc_label,
                img_ref.ordinal,
                false,
                &raw_preview,
                &raw_preview_spans,
            );
            let first = preview_spans
                .first()
                .copied()
                .unwrap_or(SearchMatchSpan { start: 0, end: 0 });
            scan.lines.push(SearchResultLine {
                id: format!(
                    "{file_path}:ocr:{}:{}:{}",
                    img_ref.ordinal, line_idx, spans[0].start
                ),
                path: file_path.to_owned(),
                line: img_ref.line,
                content: preview_content,
                score: score_line(&ocr_line.text, &spans, line_idx) + 0.15,
                match_start: first.start,
                match_end: first.end,
                spans: preview_spans,
                match_text,
                occurrence: 0,
                base_location: None,
                image_ocr_location: Some(crate::image_ocr::ImageOcrMatchLocation {
                    ordinal: img_ref.ordinal,
                    note_line: img_ref.line,
                    image_src: img_ref.raw_src.clone(),
                    resolved_path: img_ref.resolved_path.to_string_lossy().into_owned(),
                    is_pdf_page: false,
                    boxes,
                }),
            });
        }
    }
    if !scan.matched_all_terms && !scan.lines.is_empty() {
        scan.matched_all_terms = matcher
            .per_term
            .iter()
            .all(|re| re.is_match(&combined_doc_and_ocr));
    }
    scan.lines.truncate(max_per_file.max(1));
}

fn scan_ocr_pdf_groups_matcher(
    workspace_root: &Path,
    snap: &crate::image_ocr::OcrWorkspaceSnapshot,
    matcher: &QueryMatcher,
    options: &SearchOptions,
    name_terms: &[String],
    now: i64,
) -> Vec<SearchFileGroup> {
    if !options.extensions.is_empty()
        && !options
            .extensions
            .iter()
            .any(|e| e.eq_ignore_ascii_case(".pdf"))
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    for pages in snap.pdf_documents().values() {
        let Some((_, first_entry)) = pages.first() else {
            continue;
        };
        let Some((pdf_rel, _)) = first_entry.rel_key.rsplit_once("#page=") else {
            continue;
        };
        let full_path = workspace_root.join(pdf_rel);
        let Some((_, mtime_ms)) = crate::image_ocr::file_size_and_mtime_ms(&full_path) else {
            continue;
        };
        let doc_label = full_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| pdf_rel.to_owned());
        let title = full_path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| doc_label.clone());
        let path_str = full_path.to_string_lossy().into_owned();

        let mut full_pdf_text = String::new();
        let mut matches = Vec::new();
        let mut total_matches = 0u32;

        for (page_no, entry) in pages {
            full_pdf_text.push('\n');
            full_pdf_text.push_str(&entry.payload.text);
            for (line_idx, ocr_line) in entry.payload.lines.iter().enumerate() {
                let spans =
                    collect_line_spans(&ocr_line.text, &matcher.combined, MAX_SPANS_PER_LINE);
                if spans.is_empty() {
                    continue;
                }
                total_matches = total_matches.saturating_add(spans.len() as u32);
                let u16_vec: Vec<u16> = ocr_line.text.encode_utf16().collect();
                let s0 = (spans[0].start as usize).min(u16_vec.len());
                let e0 = (spans[0].end as usize).min(u16_vec.len());
                let match_text = String::from_utf16_lossy(&u16_vec[s0..e0]);
                let boxes = crate::image_ocr::compute_match_boxes(ocr_line, &spans);
                let (raw_preview, raw_preview_spans) = build_preview(&ocr_line.text, &spans);
                let (preview_content, preview_spans) = crate::image_ocr::format_ocr_hit_preview(
                    &doc_label,
                    *page_no,
                    true,
                    &raw_preview,
                    &raw_preview_spans,
                );
                let first = preview_spans
                    .first()
                    .copied()
                    .unwrap_or(SearchMatchSpan { start: 0, end: 0 });
                matches.push(SearchResultLine {
                    id: format!("{path_str}:pdf_ocr:{page_no}:{line_idx}:{}", spans[0].start),
                    path: path_str.clone(),
                    line: *page_no,
                    content: preview_content,
                    score: score_line(&ocr_line.text, &spans, line_idx),
                    match_start: first.start,
                    match_end: first.end,
                    spans: preview_spans,
                    match_text,
                    occurrence: 0,
                    base_location: None,
                    image_ocr_location: Some(crate::image_ocr::ImageOcrMatchLocation {
                        ordinal: *page_no,
                        note_line: *page_no,
                        image_src: String::new(),
                        resolved_path: path_str.clone(),
                        is_pdf_page: true,
                        boxes,
                    }),
                });
            }
        }
        if matches.is_empty()
            || (matcher.per_term.len() > 1
                && !matcher
                    .per_term
                    .iter()
                    .all(|re| re.is_match(&full_pdf_text)))
        {
            continue;
        }
        matches.truncate(options.max_per_file.max(1));
        let title_score = score_title(&title, name_terms, options.case_sensitive);
        let score = title_score
            + score_path(pdf_rel, name_terms, options.case_sensitive)
            + (1.0 + total_matches as f64).log2()
            + score_recency(mtime_ms, now)
            + matches[0].score * 0.4;
        out.push(SearchFileGroup {
            path: path_str,
            title,
            rel_path: pdf_rel.to_owned(),
            score,
            match_count: total_matches,
            title_matched: title_score > 0.0,
            mtime_ms,
            matches,
        });
    }
    out
}

fn collect_disk_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut visited = HashSet::new();
    walk(root, &canonical_root, &mut visited, root, &mut files);
    files
}

fn walk(
    scan_root: &Path,
    canonical_root: &Path,
    visited: &mut HashSet<PathBuf>,
    dir: &Path,
    out: &mut Vec<PathBuf>,
) {
    let Ok(canonical_dir) = dir.canonicalize() else {
        return;
    };
    if !canonical_dir.starts_with(canonical_root) || !visited.insert(canonical_dir) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if crate::watcher::is_ignored(scan_root, &path) {
            continue;
        }
        if is_link_or_reparse_point(&path) {
            continue;
        }
        match entry.file_type() {
            Ok(t) if t.is_dir() => walk(scan_root, canonical_root, visited, &path, out),
            Ok(t) if t.is_file() => {
                let ext = path
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                    .unwrap_or_default();
                if note_parser::indexable_extensions().contains(ext.as_str()) {
                    out.push(path);
                }
            }
            _ => {}
        }
    }
}

fn is_link_or_reparse_point(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|metadata| crate::paths::is_link_or_junction(&metadata))
        .unwrap_or(true)
}

#[cfg(test)]
mod tests;

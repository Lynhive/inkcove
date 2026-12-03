//! 结构化搜索表达式的求值与执行。
//!
//! FTS 全文检索结果仅作为排序参考；实际求值遍历完整的已索引文件列表，
//! 确保布尔分支、取反与子串匹配不会因 FTS 候选集截断而漏检。

use crate::paths::path_key;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use regex::Regex;

use super::query::{PropertyCondition, PropertyOp, QueryExpr, SearchScope, TaskState};
use super::{SearchFileGroup, SearchMatchSpan, SearchOptions, SearchQueryResult, SearchResultLine};
use crate::files::locale_compare;
use crate::markdown_lite::{frontmatter_boundary, FrontmatterBoundary, FrontmatterPolicy};
use crate::metadata_index::FtsCandidate;
use crate::note_parser::{self, ParsedNote};

const MAX_AST_DEPTH: usize = 64;
const MAX_AST_NODES: usize = 1024;
const MAX_AST_STRING_BYTES: usize = 16 * 1024;
const MAX_AST_TOTAL_STRING_BYTES: usize = 64 * 1024;

/// A validated expression ready for repeated evaluation.
pub struct CompiledQuery {
    root: CompiledExpr,
    positive_text: Vec<String>,
    ranking_terms: Vec<String>,
    fts_terms: Vec<String>,
    content_dependent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryCompileError {
    message: String,
}

impl std::fmt::Display for QueryCompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for QueryCompileError {}

#[derive(Clone)]
enum CompiledExpr {
    All,
    Text {
        value: String,
        matcher: Regex,
    },
    File(String),
    Path(String),
    Tag(String),
    Property(PropertyCondition),
    Task {
        state: TaskState,
        expr: Box<CompiledExpr>,
    },
    Scope {
        scope: SearchScope,
        expr: Box<CompiledExpr>,
    },
    And(Vec<CompiledExpr>),
    Or(Vec<CompiledExpr>),
    Not(Box<CompiledExpr>),
}

/// Validate nesting and field sizes, then build literal, option-aware matchers.
/// Call this before evaluating deserialized or AI-produced ASTs.
pub fn compile(
    expression: &QueryExpr,
    options: &SearchOptions,
) -> Result<CompiledQuery, QueryCompileError> {
    let mut budget = CompileBudget::default();
    let root = compile_node(expression, options, 0, &mut budget)?;
    let mut positive_text = Vec::new();
    let mut ranking_terms = Vec::new();
    let mut fts_terms = Vec::new();
    collect_terms(
        &root,
        false,
        &mut positive_text,
        &mut ranking_terms,
        &mut fts_terms,
    );
    Ok(CompiledQuery {
        root,
        positive_text,
        ranking_terms,
        fts_terms,
        content_dependent: expression_needs_document(expression),
    })
}

#[derive(Default)]
struct CompileBudget {
    nodes: usize,
    string_bytes: usize,
}

fn compile_node(
    expression: &QueryExpr,
    options: &SearchOptions,
    depth: usize,
    budget: &mut CompileBudget,
) -> Result<CompiledExpr, QueryCompileError> {
    if depth > MAX_AST_DEPTH {
        return Err(compile_error("查询嵌套层级过深"));
    }
    budget.nodes += 1;
    if budget.nodes > MAX_AST_NODES {
        return Err(compile_error("查询条件数量过多"));
    }

    let child = |expr: &QueryExpr, budget: &mut CompileBudget| {
        compile_node(expr, options, depth + 1, budget)
    };

    Ok(match expression {
        QueryExpr::All => CompiledExpr::All,
        QueryExpr::Text(value) => {
            account_string(value, budget)?;
            if value.trim().is_empty() {
                return Err(compile_error("文本搜索词不能为空"));
            }
            let escaped = regex::escape(value);
            let pattern = if options.whole_word {
                super::apply_whole_word(&escaped, value)
            } else {
                escaped
            };
            let flags = if options.case_sensitive { "" } else { "(?i)" };
            let matcher = Regex::new(&format!("{flags}{pattern}"))
                .map_err(|_| compile_error("搜索条件无法解析"))?;
            CompiledExpr::Text {
                value: value.clone(),
                matcher,
            }
        }
        QueryExpr::File(value) => {
            account_string(value, budget)?;
            if value.trim().is_empty() {
                return Err(compile_error("文件筛选值不能为空"));
            }
            CompiledExpr::File(value.clone())
        }
        QueryExpr::Path(value) => {
            account_string(value, budget)?;
            if value.trim().is_empty() {
                return Err(compile_error("路径筛选值不能为空"));
            }
            CompiledExpr::Path(crate::paths::to_forward_slashes(value))
        }
        QueryExpr::Tag(value) => {
            account_string(value, budget)?;
            let value = value.trim_start_matches('#').to_owned();
            if value.trim().is_empty() {
                return Err(compile_error("标签筛选值不能为空"));
            }
            CompiledExpr::Tag(value)
        }
        QueryExpr::Property(condition) => {
            account_string(&condition.key, budget)?;
            if condition.key.trim().is_empty() {
                return Err(compile_error("属性名称不能为空"));
            }
            if let Some(value) = &condition.value {
                account_string(value, budget)?;
            }
            match condition.op {
                PropertyOp::Exists if condition.value.is_some() => {
                    return Err(compile_error("属性 exists 条件不能带值"));
                }
                PropertyOp::Exists => {}
                _ if condition.value.is_none() => {
                    return Err(compile_error("属性比较条件缺少值"));
                }
                _ => {}
            }
            CompiledExpr::Property(condition.clone())
        }
        QueryExpr::Task { state, expr } => CompiledExpr::Task {
            state: *state,
            expr: Box::new(child(expr, budget)?),
        },
        QueryExpr::Scope { scope, expr } => CompiledExpr::Scope {
            scope: *scope,
            expr: Box::new(child(expr, budget)?),
        },
        QueryExpr::And(children) => CompiledExpr::And(
            children
                .iter()
                .map(|expr| child(expr, budget))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        QueryExpr::Or(children) => CompiledExpr::Or(
            children
                .iter()
                .map(|expr| child(expr, budget))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        QueryExpr::Not(expr) => CompiledExpr::Not(Box::new(child(expr, budget)?)),
    })
}

fn account_string(value: &str, budget: &mut CompileBudget) -> Result<(), QueryCompileError> {
    if value.len() > MAX_AST_STRING_BYTES {
        return Err(compile_error("查询字段过长"));
    }
    budget.string_bytes = budget.string_bytes.saturating_add(value.len());
    if budget.string_bytes > MAX_AST_TOTAL_STRING_BYTES {
        return Err(compile_error("查询文本总长度过大"));
    }
    Ok(())
}

fn compile_error(message: &str) -> QueryCompileError {
    QueryCompileError {
        message: message.to_owned(),
    }
}

fn collect_terms(
    expression: &CompiledExpr,
    negated: bool,
    positive_text: &mut Vec<String>,
    ranking_terms: &mut Vec<String>,
    fts_terms: &mut Vec<String>,
) {
    match expression {
        CompiledExpr::Text { value, .. } => {
            if !negated {
                push_unique(positive_text, value);
                push_unique(ranking_terms, value);
                // FTS is only a ranking source, so keep this query small and bounded.
                if value.len() <= 256 && fts_terms.len() < 16 {
                    push_unique(fts_terms, value);
                }
            }
        }
        CompiledExpr::File(value) | CompiledExpr::Path(value) => {
            if !negated {
                push_unique(ranking_terms, value);
            }
        }
        CompiledExpr::Task { expr, .. }
        | CompiledExpr::Scope { expr, .. }
        | CompiledExpr::Not(expr) => collect_terms(
            expr,
            negated ^ matches!(expression, CompiledExpr::Not(_)),
            positive_text,
            ranking_terms,
            fts_terms,
        ),
        CompiledExpr::And(children) | CompiledExpr::Or(children) => {
            for child in children {
                collect_terms(child, negated, positive_text, ranking_terms, fts_terms);
            }
        }
        CompiledExpr::All | CompiledExpr::Tag(_) | CompiledExpr::Property(_) => {}
    }
}

fn push_unique(values: &mut Vec<String>, value: &str) {
    if !values.iter().any(|existing| existing == value) {
        values.push(value.to_owned());
    }
}

fn expression_needs_document(expression: &QueryExpr) -> bool {
    match expression {
        QueryExpr::All | QueryExpr::File(_) | QueryExpr::Path(_) => false,
        QueryExpr::And(children) | QueryExpr::Or(children) => {
            children.iter().any(expression_needs_document)
        }
        QueryExpr::Not(child) => expression_needs_document(child),
        QueryExpr::Text(_)
        | QueryExpr::Tag(_)
        | QueryExpr::Property(_)
        | QueryExpr::Task { .. }
        | QueryExpr::Scope { .. } => true,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tri {
    Yes,
    No,
    Maybe,
}

/// Evaluate only file/path predicates before opening a candidate. `No` is a
/// proof that the full expression cannot match; `Maybe` always reads content.
fn prefilter(
    expression: &CompiledExpr,
    file_name: &str,
    title: &str,
    rel_path: &str,
    case_sensitive: bool,
) -> Tri {
    match expression {
        CompiledExpr::All => Tri::Yes,
        CompiledExpr::File(needle) => bool_tri(
            contains(file_name, needle, case_sensitive) || contains(title, needle, case_sensitive),
        ),
        CompiledExpr::Path(needle) => bool_tri(contains(rel_path, needle, case_sensitive)),
        CompiledExpr::And(children) => {
            let mut all_yes = true;
            for child in children {
                match prefilter(child, file_name, title, rel_path, case_sensitive) {
                    Tri::No => return Tri::No,
                    Tri::Maybe => all_yes = false,
                    Tri::Yes => {}
                }
            }
            if all_yes {
                Tri::Yes
            } else {
                Tri::Maybe
            }
        }
        CompiledExpr::Or(children) => {
            let mut all_no = true;
            for child in children {
                match prefilter(child, file_name, title, rel_path, case_sensitive) {
                    Tri::Yes => return Tri::Yes,
                    Tri::Maybe => all_no = false,
                    Tri::No => {}
                }
            }
            if all_no {
                Tri::No
            } else {
                Tri::Maybe
            }
        }
        CompiledExpr::Not(child) => {
            match prefilter(child, file_name, title, rel_path, case_sensitive) {
                Tri::Yes => Tri::No,
                Tri::No => Tri::Yes,
                Tri::Maybe => Tri::Maybe,
            }
        }
        CompiledExpr::Text { .. }
        | CompiledExpr::Tag(_)
        | CompiledExpr::Property(_)
        | CompiledExpr::Task { .. }
        | CompiledExpr::Scope { .. } => Tri::Maybe,
    }
}

fn bool_tri(value: bool) -> Tri {
    if value {
        Tri::Yes
    } else {
        Tri::No
    }
}

fn contains(haystack: &str, needle: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        haystack.contains(needle)
    } else {
        haystack.to_lowercase().contains(&needle.to_lowercase())
    }
}

struct LineRecord {
    text: String,
    line: u32,
    base_location: Option<crate::base::BaseLocation>,
    ocr_meta: Option<(
        crate::image_ocr::NoteImageRef,
        crate::image_ocr::OcrLineRecord,
    )>,
}

struct ParagraphRecord {
    lines: Vec<usize>,
    text: String,
}

struct TaskRecord {
    state: TaskState,
    text: String,
    line_index: usize,
}

struct ContentDocument {
    lines: Vec<LineRecord>,
    paragraphs: Vec<ParagraphRecord>,
    tasks: Vec<TaskRecord>,
    note: ParsedNote,
    navigation_line: u32,
    navigation_text: String,
    navigation_base_location: Option<crate::base::BaseLocation>,
}

impl ContentDocument {
    fn from_content(
        candidate: &FtsCandidate,
        content: &str,
        workspace: &Path,
        ocr_snapshot: Option<&crate::image_ocr::OcrWorkspaceSnapshot>,
    ) -> Option<Self> {
        let is_base = candidate.path.to_ascii_lowercase().ends_with(".mcb");
        let mut lines = Vec::new();
        let mut base_paragraphs = Vec::new();
        let mut extra_ocr_paragraphs = Vec::new();
        let note = if is_base {
            let document = crate::base::parse_base_document(content).ok()?;
            lines.push(LineRecord {
                text: Path::new(&candidate.path)
                    .file_stem()
                    .map(|value| value.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                line: 1,
                base_location: None,
                ocr_meta: None,
            });
            let mut line_no = 2u32;
            for entry in crate::base::base_search_entries(&document) {
                let mut entry_indices = Vec::new();
                let mut entry_lines = Vec::new();
                for line in entry.text.lines() {
                    entry_indices.push(lines.len());
                    entry_lines.push(line.to_owned());
                    lines.push(LineRecord {
                        text: line.to_owned(),
                        line: line_no,
                        base_location: Some(entry.location.clone()),
                        ocr_meta: None,
                    });
                    line_no += 1;
                }
                if !entry_indices.is_empty() {
                    base_paragraphs.push(ParagraphRecord {
                        lines: entry_indices,
                        text: entry_lines.join("\n"),
                    });
                }
            }
            note_parser::ParsedNote::default()
        } else {
            for (index, text) in content
                .split('\n')
                .map(|line| line.strip_suffix('\r').unwrap_or(line))
                .enumerate()
            {
                lines.push(LineRecord {
                    text: text.to_owned(),
                    line: index as u32 + 1,
                    base_location: None,
                    ocr_meta: None,
                });
            }
            if let Some(snap) = ocr_snapshot {
                let img_refs = crate::image_ocr::extract_note_images(
                    Path::new(&candidate.path),
                    workspace,
                    content,
                );
                for img_ref in img_refs {
                    if let Some(ocr_entry) = snap.get_image(&img_ref.rel_key) {
                        let mut para_indices = Vec::new();
                        let mut para_texts = Vec::new();
                        for (ocr_idx, ocr_line) in ocr_entry.payload.lines.iter().enumerate() {
                            if ocr_line.text.trim().is_empty() {
                                continue;
                            }
                            para_indices.push(lines.len());
                            para_texts.push(ocr_line.text.clone());
                            lines.push(LineRecord {
                                text: ocr_line.text.clone(),
                                line: 1_000_000u32
                                    .saturating_add(img_ref.ordinal.saturating_mul(2048))
                                    .saturating_add(ocr_idx as u32),
                                base_location: None,
                                ocr_meta: Some((img_ref.clone(), ocr_line.clone())),
                            });
                        }
                        if !para_indices.is_empty() {
                            extra_ocr_paragraphs.push(ParagraphRecord {
                                lines: para_indices,
                                text: para_texts.join("\n"),
                            });
                        }
                    }
                }
            }
            note_parser::parse_note(&candidate.path, content)
        };

        if lines.is_empty() {
            lines.push(LineRecord {
                text: String::new(),
                line: 1,
                base_location: None,
                ocr_meta: None,
            });
        }
        let mut paragraphs = if is_base {
            base_paragraphs
        } else {
            let normal_count = lines.iter().take_while(|l| l.ocr_meta.is_none()).count();
            build_paragraphs(&lines[..normal_count])
        };
        paragraphs.extend(extra_ocr_paragraphs);
        let tasks = build_tasks(&lines);
        let (navigation_line, navigation_text, navigation_base_location) =
            navigation_preview(candidate, content, &lines, is_base);

        Some(Self {
            lines,
            paragraphs,
            tasks,
            note,
            navigation_line,
            navigation_text,
            navigation_base_location,
        })
    }
}

fn build_paragraphs(lines: &[LineRecord]) -> Vec<ParagraphRecord> {
    let mut paragraphs = Vec::new();
    let mut current = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.text.trim().is_empty() {
            flush_paragraph(lines, &mut current, &mut paragraphs);
        } else {
            current.push(index);
        }
    }
    flush_paragraph(lines, &mut current, &mut paragraphs);
    paragraphs
}

fn flush_paragraph(
    lines: &[LineRecord],
    current: &mut Vec<usize>,
    paragraphs: &mut Vec<ParagraphRecord>,
) {
    if current.is_empty() {
        return;
    }
    let text = current
        .iter()
        .map(|index| lines[*index].text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    paragraphs.push(ParagraphRecord {
        lines: std::mem::take(current),
        text,
    });
}

fn build_tasks(lines: &[LineRecord]) -> Vec<TaskRecord> {
    static TASK_LINE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"^\s*(?:[-*+] |\d+[.)] )\[([ xX])\]\s*(.*)$").unwrap()
    });
    let mut tasks = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for (line_index, line) in lines.iter().enumerate() {
        let trimmed = line.text.trim_start();
        let marker = trimmed.chars().next().and_then(|ch| {
            if ch != '`' && ch != '~' {
                return None;
            }
            let count = trimmed
                .chars()
                .take_while(|candidate| *candidate == ch)
                .count();
            (count >= 3).then_some((ch, count))
        });
        if let Some((ch, count)) = marker {
            match fence {
                Some((open, minimum)) if ch == open && count >= minimum => fence = None,
                None => fence = Some((ch, count)),
                _ => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        let Some(captures) = TASK_LINE.captures(&line.text) else {
            continue;
        };
        let Some(checked) = captures.get(1) else {
            continue;
        };
        let state = if checked.as_str().trim().is_empty() {
            TaskState::Open
        } else {
            TaskState::Done
        };
        tasks.push(TaskRecord {
            state,
            text: captures
                .get(2)
                .map(|value| value.as_str())
                .unwrap_or_default()
                .to_owned(),
            line_index,
        });
    }
    tasks
}

fn navigation_preview(
    candidate: &FtsCandidate,
    content: &str,
    lines: &[LineRecord],
    is_base: bool,
) -> (u32, String, Option<crate::base::BaseLocation>) {
    if is_base {
        if let Some(line) = lines.iter().find(|line| !line.text.trim().is_empty()) {
            return (line.line, line.text.clone(), line.base_location.clone());
        }
    } else {
        let frontmatter_lines = match frontmatter_boundary(
            content,
            FrontmatterPolicy {
                closing: &["---"],
                trim_closing: true,
                require_opening_newline: true,
                ..FrontmatterPolicy::markdown()
            },
        ) {
            FrontmatterBoundary::Closed { line_count, .. } => line_count as u32,
            FrontmatterBoundary::Unclosed { .. } => u32::MAX,
            FrontmatterBoundary::Absent => 0,
        };
        for line in lines {
            if line.line <= frontmatter_lines {
                continue;
            }
            if !line.text.trim().is_empty() {
                return (line.line, line.text.clone(), None);
            }
        }
    }
    let title = if candidate.title.is_empty() {
        Path::new(&candidate.path)
            .file_stem()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        candidate.title.clone()
    };
    (1, title, None)
}

struct EvalContext<'a> {
    file_name: &'a str,
    title: &'a str,
    rel_path: &'a str,
    lines: &'a [LineRecord],
    paragraphs: &'a [ParagraphRecord],
    tasks: &'a [TaskRecord],
    note: &'a ParsedNote,
    region: Option<&'a str>,
    options: &'a SearchOptions,
}

#[derive(Default)]
struct EvalResult {
    matched: bool,
    highlight_terms: HashMap<String, Option<HashSet<u32>>>,
    preferred_lines: HashSet<u32>,
}

fn evaluate(expression: &CompiledExpr, context: &EvalContext<'_>) -> EvalResult {
    match expression {
        CompiledExpr::All => EvalResult {
            matched: true,
            ..Default::default()
        },
        CompiledExpr::Text { value, matcher } => {
            let matched = context
                .region
                .map(|region| matcher.is_match(region))
                .unwrap_or_else(|| {
                    context
                        .lines
                        .iter()
                        .any(|line| matcher.is_match(&line.text))
                });
            let mut highlight_terms = HashMap::new();
            if matched {
                let allowed = context
                    .region
                    .map(|_| context.lines.iter().map(|line| line.line).collect());
                highlight_terms.insert(value.clone(), allowed);
            }
            EvalResult {
                matched,
                highlight_terms,
                preferred_lines: HashSet::new(),
            }
        }
        CompiledExpr::File(needle) => EvalResult {
            matched: contains(context.file_name, needle, context.options.case_sensitive)
                || contains(context.title, needle, context.options.case_sensitive),
            ..Default::default()
        },
        CompiledExpr::Path(needle) => EvalResult {
            matched: contains(context.rel_path, needle, context.options.case_sensitive),
            ..Default::default()
        },
        CompiledExpr::Tag(needle) => EvalResult {
            matched: context
                .note
                .tags
                .iter()
                .any(|tag| tag_matches(&tag.tag, needle, context.options.case_sensitive)),
            ..Default::default()
        },
        CompiledExpr::Property(condition) => EvalResult {
            matched: property_matches(
                &context.note.properties,
                condition,
                context.options.case_sensitive,
            ),
            ..Default::default()
        },
        CompiledExpr::Task { state, expr } => {
            let mut combined = EvalResult::default();
            for task in context.tasks {
                if *state != TaskState::Any && *state != task.state {
                    continue;
                }
                let line = &context.lines[task.line_index];
                let lines = std::slice::from_ref(line);
                let local_paragraphs = build_paragraphs(lines);
                let local_tasks = vec![TaskRecord {
                    state: task.state,
                    text: task.text.clone(),
                    line_index: 0,
                }];
                let task_context = EvalContext {
                    file_name: context.file_name,
                    title: context.title,
                    rel_path: context.rel_path,
                    lines,
                    paragraphs: &local_paragraphs,
                    tasks: &local_tasks,
                    note: context.note,
                    region: Some(&task.text),
                    options: context.options,
                };
                let result = evaluate(expr, &task_context);
                if result.matched {
                    combined.matched = true;
                    let no_child_highlights = result.highlight_terms.is_empty();
                    let no_child_preferred_lines = result.preferred_lines.is_empty();
                    merge_highlights(&mut combined.highlight_terms, result.highlight_terms);
                    combined
                        .preferred_lines
                        .extend(result.preferred_lines.iter().copied());
                    if no_child_highlights && no_child_preferred_lines {
                        combined.preferred_lines.insert(line.line);
                    }
                }
            }
            combined
        }
        CompiledExpr::Scope { scope, expr } => match scope {
            SearchScope::Line => {
                let mut combined = EvalResult::default();
                for line in context.lines {
                    let lines = std::slice::from_ref(line);
                    let local_paragraphs = build_paragraphs(lines);
                    let local_tasks = scoped_tasks(context, &[line.line]);
                    let line_context = EvalContext {
                        file_name: context.file_name,
                        title: context.title,
                        rel_path: context.rel_path,
                        lines,
                        paragraphs: &local_paragraphs,
                        tasks: &local_tasks,
                        note: context.note,
                        region: Some(&line.text),
                        options: context.options,
                    };
                    let result = evaluate(expr, &line_context);
                    if result.matched {
                        combined.matched = true;
                        let no_child_highlights = result.highlight_terms.is_empty();
                        let no_child_preferred_lines = result.preferred_lines.is_empty();
                        merge_highlights(&mut combined.highlight_terms, result.highlight_terms);
                        combined
                            .preferred_lines
                            .extend(result.preferred_lines.iter().copied());
                        if no_child_highlights
                            && no_child_preferred_lines
                            && !line.text.trim().is_empty()
                        {
                            combined.preferred_lines.insert(line.line);
                        }
                    }
                }
                combined
            }
            SearchScope::Paragraph => {
                let mut combined = EvalResult::default();
                for paragraph in context.paragraphs {
                    let owned_lines = paragraph
                        .lines
                        .iter()
                        .map(|index| {
                            let line = &context.lines[*index];
                            LineRecord {
                                text: line.text.clone(),
                                line: line.line,
                                base_location: line.base_location.clone(),
                                ocr_meta: line.ocr_meta.clone(),
                            }
                        })
                        .collect::<Vec<_>>();
                    let local_paragraphs = build_paragraphs(&owned_lines);
                    let selected_lines = paragraph
                        .lines
                        .iter()
                        .map(|index| context.lines[*index].line)
                        .collect::<Vec<_>>();
                    let local_tasks = scoped_tasks(context, &selected_lines);
                    let paragraph_context = EvalContext {
                        file_name: context.file_name,
                        title: context.title,
                        rel_path: context.rel_path,
                        lines: &owned_lines,
                        paragraphs: &local_paragraphs,
                        tasks: &local_tasks,
                        note: context.note,
                        region: Some(&paragraph.text),
                        options: context.options,
                    };
                    let result = evaluate(expr, &paragraph_context);
                    if result.matched {
                        combined.matched = true;
                        let no_child_highlights = result.highlight_terms.is_empty();
                        let no_child_preferred_lines = result.preferred_lines.is_empty();
                        merge_highlights(&mut combined.highlight_terms, result.highlight_terms);
                        combined
                            .preferred_lines
                            .extend(result.preferred_lines.iter().copied());
                        if no_child_highlights && no_child_preferred_lines {
                            if let Some(first) =
                                owned_lines.iter().find(|line| !line.text.trim().is_empty())
                            {
                                combined.preferred_lines.insert(first.line);
                            }
                        }
                    }
                }
                combined
            }
        },
        CompiledExpr::And(children) => {
            let mut combined = EvalResult {
                matched: true,
                ..Default::default()
            };
            for child in children {
                let result = evaluate(child, context);
                if !result.matched {
                    return EvalResult::default();
                }
                let preferred_lines = result.preferred_lines.iter().copied().collect::<Vec<_>>();
                merge_highlights(&mut combined.highlight_terms, result.highlight_terms);
                combined.preferred_lines.extend(preferred_lines);
            }
            combined
        }
        CompiledExpr::Or(children) => {
            let mut combined = EvalResult::default();
            for child in children {
                let result = evaluate(child, context);
                if result.matched {
                    combined.matched = true;
                    let preferred_lines =
                        result.preferred_lines.iter().copied().collect::<Vec<_>>();
                    merge_highlights(&mut combined.highlight_terms, result.highlight_terms);
                    combined.preferred_lines.extend(preferred_lines);
                }
            }
            combined
        }
        CompiledExpr::Not(child) => EvalResult {
            matched: !evaluate(child, context).matched,
            // Negative terms affect truth, never snippets or highlights.
            highlight_terms: HashMap::new(),
            preferred_lines: HashSet::new(),
        },
    }
}

fn merge_highlights(
    target: &mut HashMap<String, Option<HashSet<u32>>>,
    source: HashMap<String, Option<HashSet<u32>>>,
) {
    for (term, lines) in source {
        match target.get_mut(&term) {
            None => {
                target.insert(term, lines);
            }
            Some(existing) => match (existing, lines) {
                (Some(existing), Some(lines)) => existing.extend(lines),
                (existing, None) => *existing = None,
                (None, Some(_)) => {}
            },
        }
    }
}

fn scoped_tasks(context: &EvalContext<'_>, selected_lines: &[u32]) -> Vec<TaskRecord> {
    context
        .tasks
        .iter()
        .filter_map(|task| {
            let line = context.lines.get(task.line_index)?;
            let local_index = selected_lines
                .iter()
                .position(|line_no| *line_no == line.line)?;
            Some(TaskRecord {
                state: task.state,
                text: task.text.clone(),
                line_index: local_index,
            })
        })
        .collect()
}

fn tag_matches(actual: &str, query: &str, case_sensitive: bool) -> bool {
    let actual = actual.trim_start_matches('#');
    let query = query.trim_start_matches('#');
    let actual_cmp = if case_sensitive {
        actual.to_owned()
    } else {
        actual.to_lowercase()
    };
    let query_cmp = if case_sensitive {
        query.to_owned()
    } else {
        query.to_lowercase()
    };
    actual_cmp == query_cmp
        || actual_cmp
            .strip_prefix(&query_cmp)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn property_key_group(key: &str) -> Option<&'static str> {
    match key.trim().to_lowercase().as_str() {
        "状态" | "status" => Some("status"),
        "日期" | "date" => Some("date"),
        "别名" | "aliases" | "alias" => Some("aliases"),
        "标签" | "tags" | "tag" => Some("tags"),
        _ => None,
    }
}

fn property_key_matches(left: &str, right: &str, case_sensitive: bool) -> bool {
    if equal_text(left, right, case_sensitive) {
        return true;
    }
    if !case_sensitive {
        if let (Some(a), Some(b)) = (property_key_group(left), property_key_group(right)) {
            return a == b;
        }
    }
    false
}

fn property_matches(
    properties: &[note_parser::ParsedProperty],
    condition: &PropertyCondition,
    case_sensitive: bool,
) -> bool {
    let matching = properties
        .iter()
        .filter(|property| property_key_matches(&property.key, &condition.key, case_sensitive))
        .collect::<Vec<_>>();
    if condition.op == PropertyOp::Exists {
        return !matching.is_empty();
    }
    // `!=` follows SQL's missing-value behavior: an absent property is unknown,
    // so it does not match. Wrap an equality in Not(...) to include missing keys.
    if matching.is_empty() {
        return false;
    }
    let value = condition.value.as_deref().unwrap_or_default();
    match condition.op {
        PropertyOp::Exists => true,
        PropertyOp::Eq => matching.iter().any(|property| {
            compare_values(&property.value, &property.value_type, value, case_sensitive)
                == Some(std::cmp::Ordering::Equal)
        }),
        PropertyOp::NotEq => matching.iter().all(|property| {
            compare_values(&property.value, &property.value_type, value, case_sensitive)
                != Some(std::cmp::Ordering::Equal)
        }),
        PropertyOp::Contains => matching.iter().any(|property| {
            let left = property.value.as_str();
            contains(left, value, case_sensitive)
        }),
        PropertyOp::Lt => matching.iter().any(|property| {
            compare_values(&property.value, &property.value_type, value, case_sensitive)
                == Some(std::cmp::Ordering::Less)
        }),
        PropertyOp::Lte => matching.iter().any(|property| {
            compare_values(&property.value, &property.value_type, value, case_sensitive)
                .is_some_and(|ordering| ordering != std::cmp::Ordering::Greater)
        }),
        PropertyOp::Gt => matching.iter().any(|property| {
            compare_values(&property.value, &property.value_type, value, case_sensitive)
                == Some(std::cmp::Ordering::Greater)
        }),
        PropertyOp::Gte => matching.iter().any(|property| {
            compare_values(&property.value, &property.value_type, value, case_sensitive)
                .is_some_and(|ordering| ordering != std::cmp::Ordering::Less)
        }),
    }
}

fn equal_text(left: &str, right: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        left == right
    } else {
        left.to_lowercase() == right.to_lowercase()
    }
}

fn compare_values(
    left: &str,
    left_type: &str,
    right: &str,
    case_sensitive: bool,
) -> Option<std::cmp::Ordering> {
    let left_type = if left_type == "list" {
        note_parser::infer_value_type(left)
    } else {
        left_type.to_owned()
    };
    let right_type = note_parser::infer_value_type(right);
    if left_type != right_type {
        let text_or_date = matches!(left_type.as_str(), "date" | "text")
            && matches!(right_type.as_str(), "date" | "text");
        if !text_or_date {
            return None;
        }
    }
    if left_type == "number" && right_type == "number" {
        return left
            .parse::<f64>()
            .ok()?
            .partial_cmp(&right.parse::<f64>().ok()?);
    }
    if left_type == "boolean" && right_type == "boolean" {
        return parse_bool(left)?.partial_cmp(&parse_bool(right)?);
    }
    let (left, right) = if case_sensitive {
        (left.to_owned(), right.to_owned())
    } else {
        (left.to_lowercase(), right.to_lowercase())
    };
    Some(left.cmp(&right))
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" => Some(true),
        "false" | "no" => Some(false),
        _ => None,
    }
}

impl super::SearchService {
    pub fn search_expression(
        &self,
        expression: &QueryExpr,
        options: &SearchOptions,
    ) -> SearchQueryResult {
        self.search_expression_cancellable(expression, options, &AtomicBool::new(false))
    }

    pub fn search_expression_cancellable(
        &self,
        expression: &QueryExpr,
        options: &SearchOptions,
        cancel: &AtomicBool,
    ) -> SearchQueryResult {
        let started_at = crate::jstime::now_millis();
        let empty = |error: Option<String>| SearchQueryResult {
            groups: Vec::new(),
            stats: super::SearchStats {
                total_matches: 0,
                total_files: 0,
                truncated: false,
                duration_ms: crate::jstime::now_millis() - started_at,
            },
            error,
        };
        if cancel.load(Ordering::Relaxed) {
            return empty(Some("搜索已取消".to_owned()));
        }
        let compiled = match compile(expression, options) {
            Ok(compiled) => compiled,
            Err(error) => return empty(Some(error.to_string())),
        };

        let mut candidates = self.index.list_indexed_files();
        if candidates.is_empty() {
            candidates = super::collect_disk_files(&self.workspace_path)
                .into_iter()
                .map(|path| {
                    let rel_path = crate::paths::forward_slash_path(
                        path.strip_prefix(&self.workspace_path).unwrap_or(&path),
                    );
                    FtsCandidate {
                        title: path
                            .file_stem()
                            .map(|value| value.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        path: path.to_string_lossy().into_owned(),
                        rel_path,
                        mtime_ms: 0,
                        rank: 0.0,
                    }
                })
                .collect();
        }
        if cancel.load(Ordering::Relaxed) {
            return empty(Some("搜索已取消".to_owned()));
        }

        let rank_hints = if compiled.fts_terms.is_empty() {
            Vec::new()
        } else {
            self.index
                .find_fts_candidates(&compiled.fts_terms, options.max_results)
                .unwrap_or_default()
        };
        let rank_by_path = rank_hints
            .into_iter()
            .map(|candidate| (path_key(&candidate.path), candidate.rank))
            .collect::<HashMap<_, _>>();
        for candidate in &mut candidates {
            if let Some(rank) = rank_by_path.get(&path_key(&candidate.path)) {
                candidate.rank = *rank;
            }
        }

        if !options.extensions.is_empty() {
            candidates.retain(|candidate| {
                let ext = Path::new(&candidate.path)
                    .extension()
                    .map(|ext| format!(".{}", ext.to_string_lossy().to_lowercase()))
                    .unwrap_or_default();
                options
                    .extensions
                    .iter()
                    .any(|allowed| allowed.to_lowercase() == ext)
            });
        }
        deduplicate_candidates(&mut candidates);

        let now = crate::jstime::now_millis();
        let ocr_snapshot = crate::image_ocr::ImageOcrStore::load_snapshot(&self.workspace_path);
        let ocr_ref = ocr_snapshot.as_ref();
        let cursor = AtomicUsize::new(0);
        let collected: Mutex<Vec<SearchFileGroup>> = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..super::READ_CONCURRENCY.min(candidates.len().max(1)) {
                scope.spawn(|| loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let index = cursor.fetch_add(1, Ordering::Relaxed);
                    let Some(candidate) = candidates.get(index) else {
                        break;
                    };
                    if let Some(group) = scan_expression_candidate(
                        candidate,
                        &compiled,
                        options,
                        &self.workspace_path,
                        ocr_ref,
                        now,
                    ) {
                        collected
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .push(group);
                    }
                });
            }
        });

        if cancel.load(Ordering::Relaxed) {
            return empty(Some("搜索已取消".to_owned()));
        }
        let mut hits = collected
            .into_inner()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(snap) = ocr_ref {
            hits.extend(scan_ocr_pdf_groups_expression(
                &self.workspace_path,
                snap,
                &compiled,
                options,
                now,
            ));
        }
        hits.sort_by(|left, right| {
            right
                .score
                .partial_cmp(&left.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| locale_compare(&left.rel_path, &right.rel_path))
        });
        let mut groups = Vec::new();
        let mut shown = 0usize;
        for group in &hits {
            if shown >= options.max_results {
                break;
            }
            shown += group.matches.len();
            groups.push(group.clone());
        }
        SearchQueryResult {
            stats: super::SearchStats {
                total_matches: hits.iter().map(|group| group.match_count).sum(),
                total_files: hits.len(),
                truncated: hits.len() > groups.len(),
                duration_ms: crate::jstime::now_millis() - started_at,
            },
            groups,
            error: None,
        }
    }
}

mod scanning;
use scanning::*;
fn merge_spans(spans: Vec<SearchMatchSpan>) -> Vec<SearchMatchSpan> {
    let mut merged: Vec<SearchMatchSpan> = Vec::new();
    for span in spans {
        if let Some(last) = merged.last_mut() {
            if span.start < last.end {
                last.end = last.end.max(span.end);
                continue;
            }
        }
        merged.push(span);
    }
    merged
}

fn utf16_slice(line: &str, span: &SearchMatchSpan) -> String {
    let units = line.encode_utf16().collect::<Vec<_>>();
    String::from_utf16_lossy(&units[span.start as usize..span.end as usize])
}

impl CompiledExpr {
    fn find_text_matcher(&self, target: &str) -> Option<&Regex> {
        match self {
            Self::Text { value, matcher } if value == target => Some(matcher),
            Self::Task { expr, .. } | Self::Scope { expr, .. } | Self::Not(expr) => {
                expr.find_text_matcher(target)
            }
            Self::And(children) | Self::Or(children) => children
                .iter()
                .find_map(|child| child.find_text_matcher(target)),
            _ => None,
        }
    }
}

fn effective_mtime(candidate: &FtsCandidate, metadata: &std::fs::Metadata) -> i64 {
    if candidate.mtime_ms != 0 {
        candidate.mtime_ms
    } else {
        metadata
            .modified()
            .ok()
            .and_then(crate::jstime::system_time_millis)
            .unwrap_or(0)
    }
}

fn relative_path(workspace: &Path, candidate: &FtsCandidate) -> String {
    let path = PathBuf::from(&candidate.path);
    let relative = path
        .strip_prefix(workspace)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| {
            if candidate.rel_path.is_empty() {
                path.file_name()
                    .map(|value| value.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                candidate.rel_path.clone()
            }
        });
    crate::paths::to_forward_slashes(&relative)
}

fn deduplicate_candidates(candidates: &mut Vec<FtsCandidate>) {
    let mut seen = HashSet::new();
    candidates.retain(|candidate| seen.insert(path_key(&candidate.path)));
}

#[cfg(test)]
mod tests;

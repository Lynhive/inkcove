//! 文件夹即多维表格（Folder-as-Base 双向实时投影）。
//!
//! 将任意本地文件夹下的 `.md` / `.mc` 纯文本笔记实时映射为多维表格记录：
//! - 文件名（不含扩展名）映射为主标题列（重命名标题列即重命名磁盘文件）；
//! - 其余表头字段与每篇笔记顶部的 YAML Frontmatter 属性双向同步（保留注释、行序与未纳管字段）；
//! - 外部编辑器或云同步在文件夹中增删改 `.md` 时，自动同步新增或更新对应记录行；
//! - 行详情下半屏直接编辑原 `.md` 正文，不生成 `.documents/` 附属文件。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};

use crate::base::{
    create_base_field, create_base_view, create_id, format_cell_value, serialize_base_document,
    BaseDocument, BaseField, BaseOption, BaseRecord, BaseTable, FieldType, OptionColor, ViewType,
    OPTION_COLORS,
};
use crate::files::FileService;

pub const FOLDER_SIDECAR_NAME: &str = ".folder.mcb";
pub const FOLDER_BINDING_KEY: &str = "folderBinding";
pub const SELF_FILE_KEY: &str = "selfFile";
pub const SOURCE_FILE_KEY: &str = "sourceFile";
pub const FRONTMATTER_KEY_ATTR: &str = "frontmatterKey";
pub const FOLDER_ROLE_ATTR: &str = "folderRole";
pub const FILE_NAME_ROLE: &str = "fileName";
pub const FILE_KIND_ROLE: &str = "fileKind";
pub const SUBFOLDER_ROLE: &str = "subFolder";

const MAX_SCAN_DEPTH: usize = 6;

#[derive(Debug, Clone, PartialEq)]
pub enum FrontmatterPatchValue {
    Scalar(Value),
    List(Vec<String>),
}

#[derive(Debug, Default, Clone)]
pub struct FolderMutationPlan {
    /// `(from_path, to_path)`：标题列修改引发的文件重命名。
    pub renames: Vec<(PathBuf, PathBuf)>,
    /// `(target_path, full_content)`：新建行或 Frontmatter 属性变更需写回磁盘的完整笔记文本。
    pub writes: Vec<(PathBuf, String)>,
    /// 在多维表格中删除记录行时对应的原文件路径。
    pub deletes: Vec<PathBuf>,
}

impl FolderMutationPlan {
    pub fn is_empty(&self) -> bool {
        self.renames.is_empty() && self.writes.is_empty() && self.deletes.is_empty()
    }

    pub fn tree_structure_changed(&self) -> bool {
        !self.renames.is_empty() || !self.deletes.is_empty()
    }
}

pub fn folder_sidecar_path(folder: &Path) -> PathBuf {
    folder.join(FOLDER_SIDECAR_NAME)
}

pub fn is_folder_sidecar_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(FOLDER_SIDECAR_NAME))
}

pub fn display_title_for_base_path(path: &Path) -> Option<String> {
    if !is_folder_sidecar_path(path) {
        return None;
    }
    path.parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
}

use crate::paths::{strip_verbatim_prefix, strip_verbatim_str};

pub fn is_folder_base(doc: &BaseDocument) -> bool {
    doc.extra
        .get(FOLDER_BINDING_KEY)
        .and_then(Value::as_object)
        .and_then(|obj| obj.get("folder"))
        .and_then(Value::as_str)
        .is_some()
}

pub use is_folder_base as is_folder_projection;

fn normalized_existing_path(path: &Path) -> PathBuf {
    path.canonicalize()
        .map(|p| crate::paths::strip_verbatim_prefix(&p))
        .unwrap_or_else(|_| crate::paths::strip_verbatim_prefix(path))
}

pub fn is_safe_relative_source_path(rel: &str) -> bool {
    if rel.is_empty()
        || rel.starts_with(['/', '\\'])
        || rel.contains(':')
        || rel.chars().any(char::is_control)
    {
        return false;
    }
    rel.split(['/', '\\'])
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

pub fn is_markdown_note_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "md" | "mc" | "markdown"))
}

pub fn is_markdown_rel_path(rel: &str) -> bool {
    is_markdown_note_path(Path::new(rel))
}

pub fn is_folder_markdown_record(doc: &BaseDocument, record_index: usize) -> bool {
    if !is_folder_base(doc) {
        return false;
    }
    let Some(record) = active_table(doc).and_then(|t| t.records.get(record_index)) else {
        return false;
    };
    match record.extra.get(SOURCE_FILE_KEY).and_then(Value::as_str) {
        Some(src) => is_markdown_rel_path(src),
        None => true,
    }
}

pub fn bound_folder_path(mcb_path: &Path, doc: &BaseDocument) -> Option<PathBuf> {
    let rel = doc
        .extra
        .get(FOLDER_BINDING_KEY)?
        .as_object()?
        .get("folder")?
        .as_str()?;
    let clean_rel = crate::paths::to_native_separators(&strip_verbatim_str(rel.trim()));
    let rel_path = Path::new(&clean_rel);
    if rel_path.is_absolute() {
        return Some(crate::image_ocr::lexical_normalize(&strip_verbatim_prefix(
            rel_path,
        )));
    }
    let base_dir = crate::paths::normalize_native_path(mcb_path.parent()?);
    if clean_rel.is_empty() || clean_rel == "." {
        Some(crate::image_ocr::lexical_normalize(&base_dir))
    } else {
        Some(crate::image_ocr::lexical_normalize(
            &base_dir.join(&clean_rel),
        ))
    }
}

pub fn set_folder_base_self_file(mcb_path: &Path, doc: &mut BaseDocument) {
    if is_folder_sidecar_path(mcb_path) {
        return;
    }
    let Some(bound) = bound_folder_path(mcb_path, doc) else {
        return;
    };
    let clean_bound = normalized_existing_path(&bound);
    let clean_mcb = match mcb_path.parent() {
        Some(parent) => match mcb_path.file_name() {
            Some(name) => normalized_existing_path(parent).join(name),
            None => strip_verbatim_prefix(mcb_path),
        },
        None => strip_verbatim_prefix(mcb_path),
    };
    let self_rel = clean_mcb
        .strip_prefix(&clean_bound)
        .ok()
        .map(Path::to_path_buf)
        .or_else(|| {
            strip_verbatim_prefix(mcb_path)
                .strip_prefix(&bound)
                .ok()
                .map(Path::to_path_buf)
        })
        .map(|p| crate::paths::forward_slash_path(&p))
        .filter(|s| !s.is_empty());
    let mut remove_self_lower: Option<String> = None;
    if let Some(binding) = doc
        .extra
        .get_mut(FOLDER_BINDING_KEY)
        .and_then(Value::as_object_mut)
    {
        if let Some(rel) = self_rel {
            remove_self_lower = Some(rel.to_lowercase());
            binding.insert(SELF_FILE_KEY.into(), Value::String(rel));
        } else {
            binding.remove(SELF_FILE_KEY);
        }
    }
    if let Some(self_lower) = remove_self_lower {
        if let Some(table) = active_table_mut(doc) {
            table.records.retain(|r| {
                r.extra
                    .get(SOURCE_FILE_KEY)
                    .and_then(Value::as_str)
                    .is_none_or(|src| {
                        crate::paths::to_forward_slashes(src).to_lowercase() != self_lower
                    })
            });
        }
    }
}

pub fn record_note_path(
    mcb_path: &Path,
    doc: &BaseDocument,
    record_index: usize,
) -> Option<PathBuf> {
    let folder = bound_folder_path(mcb_path, doc)?;
    let table = active_table(doc)?;
    let record = table.records.get(record_index)?;
    let rel = record.extra.get(SOURCE_FILE_KEY)?.as_str()?;
    if !is_safe_relative_source_path(rel) {
        return None;
    }
    let mut out = folder;
    for seg in rel.split(['/', '\\']) {
        out.push(seg);
    }
    Some(out)
}

pub fn is_file_name_field(field: &BaseField) -> bool {
    field.extra.get(FOLDER_ROLE_ATTR).and_then(Value::as_str) == Some(FILE_NAME_ROLE)
}

fn is_file_kind_field(field: &BaseField) -> bool {
    field.extra.get(FOLDER_ROLE_ATTR).and_then(Value::as_str) == Some(FILE_KIND_ROLE)
}

fn is_subfolder_field(field: &BaseField) -> bool {
    field.extra.get(FOLDER_ROLE_ATTR).and_then(Value::as_str) == Some(SUBFOLDER_ROLE)
}

pub fn is_derived_folder_field(field: &BaseField) -> bool {
    matches!(
        field.extra.get(FOLDER_ROLE_ATTR).and_then(Value::as_str),
        Some(FILE_KIND_ROLE | SUBFOLDER_ROLE)
    )
}

pub fn frontmatter_key_of(field: &BaseField) -> String {
    if let Some(explicit) = field
        .extra
        .get(FRONTMATTER_KEY_ATTR)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return explicit.to_owned();
    }
    match field.name.trim() {
        "状态" | "Status" => "status".into(),
        "评分" | "星级" | "Rating" => "rating".into(),
        "标签" | "Tags" => "tags".into(),
        "截止日" | "截止日期" | "Due" => "due".into(),
        other => sanitize_yaml_key(other),
    }
}

fn sanitize_yaml_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "property".into();
    }
    trimmed
        .chars()
        .map(|c| {
            if matches!(c, ':' | '\r' | '\n' | '#' | '[' | ']' | '{' | '}') {
                '_'
            } else {
                c
            }
        })
        .collect()
}

fn active_table(doc: &BaseDocument) -> Option<&BaseTable> {
    if let Some(id) = doc.active_table_id.as_deref() {
        if let Some(t) = doc.tables.iter().find(|t| t.id == id) {
            return Some(t);
        }
    }
    doc.tables.first()
}

fn active_table_mut(doc: &mut BaseDocument) -> Option<&mut BaseTable> {
    let active_id = doc.active_table_id.clone();
    if let Some(id) = active_id.as_deref() {
        if doc.tables.iter().any(|t| t.id == id) {
            return doc.tables.iter_mut().find(|t| t.id == id);
        }
    }
    doc.tables.first_mut()
}

// ------------------------------------------------------------ Surgical YAML Frontmatter

#[derive(Debug, Clone)]
struct ParsedFrontmatterSpan {
    key: String,
    start_line: usize,
    end_line: usize,
    values: Vec<String>,
    is_list: bool,
}

fn detect_newline(s: &str) -> &'static str {
    if s.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// 拆分顶部的 YAML Frontmatter（不含首尾 `---` 行）与下方 Markdown 正文。
pub fn split_frontmatter_and_body(raw: &str) -> (Option<String>, String) {
    let content = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    match crate::markdown_lite::frontmatter_boundary(
        content,
        crate::markdown_lite::FrontmatterPolicy::markdown(),
    ) {
        crate::markdown_lite::FrontmatterBoundary::Closed {
            content_start,
            closing_start,
            end,
            ..
        } => {
            let fm_inner = content[content_start..closing_start]
                .trim_end_matches(['\r', '\n'])
                .to_owned();
            let rest = &content[end..];
            let body = rest
                .strip_prefix("\r\n")
                .or_else(|| rest.strip_prefix('\n'))
                .unwrap_or(rest)
                .to_owned();
            (Some(fm_inner), body)
        }
        crate::markdown_lite::FrontmatterBoundary::Absent
        | crate::markdown_lite::FrontmatterBoundary::Unclosed { .. } => (None, content.to_owned()),
    }
}

/// 在保留原有 YAML Frontmatter（含注释与未纳管属性）的前提下替换下方 Markdown 正文。
pub fn replace_markdown_body_preserving_frontmatter(existing_raw: &str, new_body: &str) -> String {
    let bom = if existing_raw.starts_with('\u{feff}') {
        "\u{feff}"
    } else {
        ""
    };
    let nl = detect_newline(existing_raw);
    let normalized_body = if nl == "\r\n" {
        new_body.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        new_body.replace("\r\n", "\n")
    };
    let (fm, _) = split_frontmatter_and_body(existing_raw);
    match fm {
        Some(inner) => {
            if normalized_body.is_empty() {
                format!("{bom}---{nl}{inner}{nl}---{nl}")
            } else {
                format!("{bom}---{nl}{inner}{nl}---{nl}{nl}{normalized_body}")
            }
        }
        None => format!("{bom}{normalized_body}"),
    }
}

fn parse_frontmatter_spans(fm_inner: &str) -> Vec<ParsedFrontmatterSpan> {
    let lines: Vec<&str> = fm_inner
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut spans = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || line.starts_with(' ')
            || line.starts_with('\t')
        {
            i += 1;
            continue;
        }
        let Some(colon) = line.find(':') else {
            i += 1;
            continue;
        };
        let key = line[..colon].trim();
        if key.is_empty() {
            i += 1;
            continue;
        }
        let rest = strip_inline_yaml_comment(line[colon + 1..].trim());
        if rest.starts_with('[') && rest.ends_with(']') && rest.len() >= 2 {
            let items = split_inline_yaml_array(&rest[1..rest.len() - 1]);
            spans.push(ParsedFrontmatterSpan {
                key: key.to_owned(),
                start_line: i,
                end_line: i + 1,
                values: items,
                is_list: true,
            });
            i += 1;
            continue;
        }
        if !rest.is_empty() {
            spans.push(ParsedFrontmatterSpan {
                key: key.to_owned(),
                start_line: i,
                end_line: i + 1,
                values: vec![unquote_yaml_scalar(rest)],
                is_list: false,
            });
            i += 1;
            continue;
        }
        // `key:` 后跟缩进列表或块内容
        let mut cursor = i + 1;
        let mut items = Vec::new();
        let mut saw_list_item = false;
        while cursor < lines.len() {
            let sub = lines[cursor];
            if sub.trim().is_empty() {
                // 仅当下一非空行仍是缩进行时才跨过空行
                let next_indented = lines[cursor + 1..]
                    .iter()
                    .find(|l| !l.trim().is_empty())
                    .is_some_and(|l| {
                        l.starts_with(' ')
                            || l.starts_with('\t')
                            || l.trim_start().starts_with("- ")
                    });
                if next_indented {
                    cursor += 1;
                    continue;
                }
                break;
            }
            let st = sub.trim_start();
            if let Some(item_rest) = st.strip_prefix("- ") {
                saw_list_item = true;
                let cleaned = unquote_yaml_scalar(strip_inline_yaml_comment(item_rest.trim()));
                if !cleaned.is_empty() {
                    items.push(cleaned);
                }
                cursor += 1;
            } else if st == "-" {
                saw_list_item = true;
                cursor += 1;
            } else if sub.starts_with(' ') || sub.starts_with('\t') {
                cursor += 1;
            } else {
                break;
            }
        }
        spans.push(ParsedFrontmatterSpan {
            key: key.to_owned(),
            start_line: i,
            end_line: cursor,
            values: items,
            is_list: saw_list_item,
        });
        i = cursor.max(i + 1);
    }
    spans
}

fn strip_inline_yaml_comment(raw: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_backslash = false;
    for (idx, ch) in raw.char_indices() {
        if in_double {
            if ch == '"' && !prev_backslash {
                in_double = false;
            }
            prev_backslash = ch == '\\' && !prev_backslash;
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        match ch {
            '"' => in_double = true,
            '\'' => in_single = true,
            '#' if idx == 0 || raw[..idx].ends_with(char::is_whitespace) => {
                return raw[..idx].trim_end();
            }
            _ => {}
        }
    }
    raw
}

fn split_inline_yaml_array(inner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_backslash = false;
    for ch in inner.chars() {
        if in_double {
            if ch == '"' && !prev_backslash {
                in_double = false;
            }
            prev_backslash = ch == '\\' && !prev_backslash;
            cur.push(ch);
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            cur.push(ch);
            continue;
        }
        match ch {
            '"' => {
                in_double = true;
                cur.push(ch);
            }
            '\'' => {
                in_single = true;
                cur.push(ch);
            }
            ',' => {
                let item = unquote_yaml_scalar(cur.trim());
                if !item.is_empty() {
                    out.push(item);
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let tail = unquote_yaml_scalar(cur.trim());
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

fn unquote_yaml_scalar(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let inner = &s[1..s.len() - 1];
        return inner
            .replace("\\n", "\n")
            .replace("\\\"", "\"")
            .replace("\\\\", "\\");
    }
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        return s[1..s.len() - 1].replace("''", "'");
    }
    s.to_owned()
}

fn format_yaml_scalar_str(s: &str) -> String {
    if s.is_empty() {
        return "\"\"".into();
    }
    let lower = s.to_ascii_lowercase();
    let ambiguous_keyword = matches!(
        lower.as_str(),
        "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "~"
    );
    let looks_numeric = s.parse::<f64>().is_ok();
    let needs_quote = ambiguous_keyword
        || looks_numeric
        || s.starts_with(char::is_whitespace)
        || s.ends_with(char::is_whitespace)
        || s.starts_with([
            '-', '?', ':', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@',
            '`',
        ])
        || s.contains(": ")
        || s.contains(" #")
        || s.contains(['\n', '\r', '"']);
    if needs_quote {
        let escaped = s
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\r', "")
            .replace('\n', "\\n");
        format!("\"{escaped}\"")
    } else {
        s.to_owned()
    }
}

fn format_frontmatter_entry(key: &str, val: &FrontmatterPatchValue) -> Option<Vec<String>> {
    match val {
        FrontmatterPatchValue::Scalar(v) => match v {
            Value::Null => None,
            Value::String(s) if s.is_empty() => None,
            Value::String(s) => Some(vec![format!("{key}: {}", format_yaml_scalar_str(s))]),
            Value::Bool(b) => Some(vec![format!("{key}: {b}")]),
            Value::Number(n) => Some(vec![format!("{key}: {n}")]),
            Value::Object(obj) => {
                // DateRange `{ start, end }`
                let start = obj.get("start").and_then(Value::as_str).unwrap_or("");
                let end = obj.get("end").and_then(Value::as_str).unwrap_or("");
                if start.is_empty() && end.is_empty() {
                    None
                } else {
                    Some(vec![format!(
                        "{key}: {}",
                        format_yaml_scalar_str(&format!("{start} ~ {end}"))
                    )])
                }
            }
            Value::Array(arr) => {
                if arr.len() == 2 {
                    if let (Some(start), Some(end)) = (arr[0].as_str(), arr[1].as_str()) {
                        if !start.is_empty() || !end.is_empty() {
                            return Some(vec![format!(
                                "{key}: {}",
                                format_yaml_scalar_str(&format!("{start} ~ {end}"))
                            )]);
                        }
                    }
                }
                let items: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(format_yaml_scalar_str)
                    .collect();
                if items.is_empty() {
                    None
                } else {
                    Some(vec![format!("{key}: [{}]", items.join(", "))])
                }
            }
        },
        FrontmatterPatchValue::List(items) => {
            let formatted: Vec<String> = items
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(format_yaml_scalar_str)
                .collect();
            if formatted.is_empty() {
                None
            } else {
                Some(vec![format!("{key}: [{}]", formatted.join(", "))])
            }
        }
    }
}

fn span_matches_patch(span: &ParsedFrontmatterSpan, patch: Option<&FrontmatterPatchValue>) -> bool {
    match patch {
        None => span.values.is_empty(),
        Some(FrontmatterPatchValue::List(items)) => {
            let clean: Vec<&str> = items
                .iter()
                .map(String::as_str)
                .filter(|s| !s.is_empty())
                .collect();
            let cur: Vec<&str> = span.values.iter().map(String::as_str).collect();
            span.is_list && clean == cur
        }
        Some(FrontmatterPatchValue::Scalar(v)) => {
            if span.is_list || span.values.len() != 1 {
                return false;
            }
            let cur = span.values[0].as_str();
            match v {
                Value::Null => false,
                Value::String(s) => cur == s,
                Value::Bool(b) => cur.eq_ignore_ascii_case(&b.to_string()),
                Value::Number(n) => cur.parse::<f64>().ok() == n.as_f64(),
                _ => false,
            }
        }
    }
}

/// 局部修补笔记顶部的 YAML Frontmatter：保留注释、原有键顺序与未纳管嵌套块。
pub fn patch_frontmatter_properties(
    existing_raw: &str,
    updates: &[(String, Option<FrontmatterPatchValue>)],
) -> String {
    if updates.is_empty() {
        return existing_raw.to_owned();
    }
    let bom = if existing_raw.starts_with('\u{feff}') {
        "\u{feff}"
    } else {
        ""
    };
    let nl = detect_newline(existing_raw);
    let (fm_opt, body) = split_frontmatter_and_body(existing_raw);

    let mut lines: Vec<String> = match &fm_opt {
        Some(inner) if !inner.is_empty() => inner
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
            .collect(),
        _ => Vec::new(),
    };
    let spans = match &fm_opt {
        Some(inner) if !inner.is_empty() => parse_frontmatter_spans(inner),
        _ => Vec::new(),
    };

    // 从后往前替换已有键的行区间，这样前面的行号不会漂移
    let mut indexed_updates: Vec<(
        Option<&ParsedFrontmatterSpan>,
        &str,
        Option<&FrontmatterPatchValue>,
    )> = updates
        .iter()
        .map(|(k, v)| {
            let found = spans
                .iter()
                .find(|s| s.key.eq_ignore_ascii_case(k) || s.key == *k);
            (found, k.as_str(), v.as_ref())
        })
        .collect();

    let mut replacements: Vec<(usize, usize, Vec<String>)> = Vec::new();
    let mut appended: Vec<String> = Vec::new();
    let mut any_change = false;

    for (found, key, patch) in &mut indexed_updates {
        if let Some(span) = *found {
            if span_matches_patch(span, *patch) {
                continue;
            }
            any_change = true;
            let new_lines = patch
                .and_then(|p| format_frontmatter_entry(&span.key, p))
                .unwrap_or_default();
            replacements.push((span.start_line, span.end_line, new_lines));
        } else if let Some(p) = *patch {
            if let Some(new_lines) = format_frontmatter_entry(key, p) {
                any_change = true;
                appended.extend(new_lines);
            }
        }
    }

    if !any_change {
        return existing_raw.to_owned();
    }

    replacements.sort_by(|a, b| b.0.cmp(&a.0));
    for (start, end, rep) in replacements {
        if start <= end && end <= lines.len() {
            lines.splice(start..end, rep);
        }
    }
    lines.extend(appended);

    let has_meaningful_line = lines.iter().any(|l| !l.trim().is_empty());
    let body_norm = if nl == "\r\n" {
        body.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        body.replace("\r\n", "\n")
    };

    if !has_meaningful_line {
        return format!("{bom}{body_norm}");
    }
    let fm_joined = lines.join(nl);
    if body_norm.is_empty() {
        format!("{bom}---{nl}{fm_joined}{nl}---{nl}")
    } else {
        format!("{bom}---{nl}{fm_joined}{nl}---{nl}{nl}{body_norm}")
    }
}

// ------------------------------------------------ Schema Inference & Projection

fn should_skip_scan_dir(name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "node_modules" | "target" | "dist" | "dist-electron" | "release" | "__pycache__" | "build"
    ) || lower.ends_with(".documents")
}

fn should_skip_scan_file(name: &str) -> bool {
    if name.starts_with('.') || name.starts_with("~$") {
        return true;
    }
    let lower = name.to_ascii_lowercase();
    matches!(lower.as_str(), "thumbs.db" | "desktop.ini")
        || lower.ends_with(".backup")
        || lower.ends_with(".tmp")
        || lower.ends_with('~')
        || lower.contains(".tmp-")
}

fn file_stem_and_ext(file_name: &str) -> (&str, &str) {
    if file_name.len() > ".link.json".len()
        && file_name.to_ascii_lowercase().ends_with(".link.json")
    {
        let cut = file_name.len() - ".link.json".len();
        return (&file_name[..cut], &file_name[cut..]);
    }
    if let Some(dot) = file_name.rfind('.').filter(|&d| d > 0) {
        (&file_name[..dot], &file_name[dot..])
    } else {
        (file_name, "")
    }
}

fn split_rel_dir_stem_ext(rel_src: &str) -> (&str, &str, &str) {
    let (parent_dir, file_name) = match rel_src.rfind(['/', '\\']) {
        Some(sep) => (&rel_src[..sep], &rel_src[sep + 1..]),
        None => ("", rel_src),
    };
    let (stem, ext) = file_stem_and_ext(file_name);
    (parent_dir, stem, ext)
}

fn join_rel_path(parent_dir: &str, file_name: &str) -> String {
    let p = parent_dir.trim_matches(['/', '\\']);
    if p.is_empty() {
        file_name.to_owned()
    } else {
        format!("{}/{file_name}", crate::paths::to_forward_slashes(p))
    }
}

fn rel_to_fs_path(folder: &Path, rel_src: &str) -> PathBuf {
    let mut out = folder.to_path_buf();
    for seg in rel_src.split(['/', '\\']).filter(|s| !s.is_empty()) {
        out.push(seg);
    }
    out
}

fn file_kind_label_and_color(rel_src: &str) -> (&'static str, OptionColor) {
    let lower = rel_src.to_ascii_lowercase();
    if lower.ends_with(".link.json") || lower.ends_with(".url") {
        return ("链接", OptionColor::Gray);
    }
    let ext = Path::new(&lower)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    match ext {
        "md" | "mc" | "markdown" => ("笔记", OptionColor::Blue),
        "pdf" => ("PDF", OptionColor::Red),
        "mcb" => ("多维表格", OptionColor::Purple),
        "mcanvas" => ("画布", OptionColor::Orange),
        "mm" => ("导图", OptionColor::Green),
        "exam" => ("试卷", OptionColor::Yellow),
        "docx" | "doc" | "rtf" | "txt" | "epub" => ("文档", OptionColor::Blue),
        "xlsx" | "xls" | "csv" | "tsv" => ("表格", OptionColor::Green),
        "pptx" | "ppt" => ("演示", OptionColor::Orange),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" => {
            ("图片", OptionColor::Pink)
        }
        "mp3" | "wav" | "flac" | "m4a" | "ogg" | "mp4" | "mkv" | "mov" | "webm" => {
            ("音视频", OptionColor::Purple)
        }
        "html" | "htm" => ("网页", OptionColor::Orange),
        "json" | "yaml" | "yml" | "toml" | "xml" => ("数据", OptionColor::Gray),
        _ => ("文件", OptionColor::Gray),
    }
}

fn sanitize_note_stem(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']).to_owned();
    if trimmed.is_empty() {
        "未命名笔记".into()
    } else {
        trimmed
    }
}

fn pick_option_color(index: usize) -> OptionColor {
    OPTION_COLORS[index % OPTION_COLORS.len()]
}

fn ensure_select_option(field: &mut BaseField, label: &str) -> String {
    if let Some(existing) = field
        .options
        .iter()
        .find(|o| o.label == label || o.id == label)
    {
        return existing.id.clone();
    }
    let color = pick_option_color(field.options.len());
    let opt = BaseOption {
        id: create_id("opt"),
        label: label.to_owned(),
        color,
        extra: Map::new(),
    };
    let id = opt.id.clone();
    field.options.push(opt);
    id
}

fn frontmatter_span_to_cell(field: &mut BaseField, span: &ParsedFrontmatterSpan) -> Option<Value> {
    match field.field_type {
        FieldType::MultiSelect => {
            let items: Vec<String> = if span.is_list {
                span.values.clone()
            } else {
                span.values
                    .first()
                    .map(|s| {
                        s.split([',', '，'])
                            .map(str::trim)
                            .filter(|t| !t.is_empty())
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            if items.is_empty() {
                return None;
            }
            let mut seen = HashSet::new();
            let mut ids = Vec::new();
            for label in items {
                let opt_id = ensure_select_option(field, &label);
                if seen.insert(opt_id.clone()) {
                    ids.push(Value::String(opt_id));
                }
            }
            (!ids.is_empty()).then_some(Value::Array(ids))
        }
        FieldType::SingleSelect => {
            let label = span.values.first()?.trim();
            if label.is_empty() {
                return None;
            }
            let id = ensure_select_option(field, label);
            Some(Value::String(id))
        }
        FieldType::Number | FieldType::Progress => {
            let raw = span.values.first()?.trim();
            let n = raw.parse::<f64>().ok().filter(|n| n.is_finite())?;
            let val = if field.field_type == FieldType::Progress {
                n.clamp(0.0, 100.0)
            } else {
                n
            };
            serde_json::Number::from_f64(val).map(Value::Number)
        }
        FieldType::Checkbox => {
            let raw = span.values.first()?.trim().to_ascii_lowercase();
            match raw.as_str() {
                "true" | "yes" | "1" | "on" => Some(Value::Bool(true)),
                "false" | "no" | "0" | "off" => Some(Value::Bool(false)),
                _ => None,
            }
        }
        FieldType::Date => {
            let raw = span.values.first()?.trim();
            let date_part = raw.get(..10).unwrap_or(raw);
            chrono::NaiveDate::parse_from_str(date_part, "%Y-%m-%d")
                .ok()
                .map(|d| Value::String(d.format("%Y-%m-%d").to_string()))
        }
        FieldType::DateTime => {
            let raw = span.values.first()?.trim();
            crate::base::normalize_date_time_input(raw).map(Value::String)
        }
        FieldType::DateRange => {
            if span.is_list && span.values.len() == 2 {
                let combined = format!("{} ~ {}", span.values[0].trim(), span.values[1].trim());
                crate::base::normalize_date_range_input(&combined)
            } else {
                let raw = span.values.first()?.trim().replace("..", " ~ ");
                crate::base::normalize_date_range_input(&raw)
            }
        }
        FieldType::Text | FieldType::Url => {
            let joined = if span.is_list {
                span.values.join(", ")
            } else {
                span.values.first().cloned().unwrap_or_default()
            };
            (!joined.is_empty()).then_some(Value::String(joined))
        }
        FieldType::Reference | FieldType::Document => {
            let mut seen = HashSet::new();
            let items: Vec<Value> = span
                .values
                .iter()
                .filter(|v| {
                    if field.field_type == FieldType::Document {
                        crate::base::is_valid_document_reference(v)
                    } else {
                        crate::base::is_valid_base_reference(v)
                    }
                })
                .filter(|v| seen.insert((*v).clone()))
                .cloned()
                .map(Value::String)
                .collect();
            (!items.is_empty()).then_some(Value::Array(items))
        }
        FieldType::CreatedTime | FieldType::UpdatedTime | FieldType::Formula => None,
    }
}

fn cell_to_frontmatter_patch(
    field: &BaseField,
    cell: Option<&Value>,
) -> Option<FrontmatterPatchValue> {
    let cell = cell?;
    if crate::base::is_cell_empty(cell) {
        return None;
    }
    match field.field_type {
        FieldType::SingleSelect => {
            let opt_id = cell.as_str()?;
            let label = field
                .options
                .iter()
                .find(|o| o.id == opt_id)
                .map(|o| o.label.clone())
                .unwrap_or_else(|| opt_id.to_owned());
            (!label.is_empty()).then_some(FrontmatterPatchValue::Scalar(Value::String(label)))
        }
        FieldType::MultiSelect => {
            let arr = cell.as_array()?;
            let labels: Vec<String> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(|id| {
                    field
                        .options
                        .iter()
                        .find(|o| o.id == id)
                        .map(|o| o.label.clone())
                        .unwrap_or_else(|| id.to_owned())
                })
                .filter(|s| !s.is_empty())
                .collect();
            (!labels.is_empty()).then_some(FrontmatterPatchValue::List(labels))
        }
        FieldType::Checkbox => cell
            .as_bool()
            .map(|b| FrontmatterPatchValue::Scalar(Value::Bool(b))),
        FieldType::Number | FieldType::Progress => cell
            .as_number()
            .cloned()
            .map(|n| FrontmatterPatchValue::Scalar(Value::Number(n))),
        FieldType::Date | FieldType::DateTime | FieldType::Text | FieldType::Url => cell
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| FrontmatterPatchValue::Scalar(Value::String(s.to_owned()))),
        FieldType::DateRange => match cell {
            Value::Array(arr) if arr.len() == 2 => {
                let start = arr[0].as_str().unwrap_or("");
                let end = arr[1].as_str().unwrap_or("");
                (!start.is_empty() || !end.is_empty()).then(|| {
                    FrontmatterPatchValue::Scalar(Value::String(format!("{start} ~ {end}")))
                })
            }
            Value::Object(obj) => {
                let start = obj.get("start").and_then(Value::as_str).unwrap_or("");
                let end = obj.get("end").and_then(Value::as_str).unwrap_or("");
                (!start.is_empty() || !end.is_empty()).then(|| {
                    FrontmatterPatchValue::Scalar(Value::String(format!("{start} ~ {end}")))
                })
            }
            Value::String(s) if !s.is_empty() => {
                Some(FrontmatterPatchValue::Scalar(Value::String(s.clone())))
            }
            _ => None,
        },
        FieldType::Reference | FieldType::Document => {
            let items: Vec<String> = cell
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            (!items.is_empty()).then_some(FrontmatterPatchValue::List(items))
        }
        FieldType::CreatedTime | FieldType::UpdatedTime | FieldType::Formula => None,
    }
}

fn infer_custom_field(key: &str, samples: &[ParsedFrontmatterSpan]) -> BaseField {
    let non_empty: Vec<&ParsedFrontmatterSpan> =
        samples.iter().filter(|s| !s.values.is_empty()).collect();
    let any_list = non_empty.iter().any(|s| s.is_list);
    let field_type = if any_list {
        FieldType::MultiSelect
    } else if !non_empty.is_empty()
        && non_empty.iter().all(|s| {
            s.values.len() == 1
                && matches!(
                    s.values[0].to_ascii_lowercase().as_str(),
                    "true" | "false" | "yes" | "no"
                )
        })
    {
        FieldType::Checkbox
    } else if !non_empty.is_empty()
        && non_empty
            .iter()
            .all(|s| s.values.len() == 1 && s.values[0].parse::<f64>().is_ok())
    {
        FieldType::Number
    } else if !non_empty.is_empty()
        && non_empty.iter().all(|s| {
            s.values.len() == 1
                && chrono::NaiveDate::parse_from_str(&s.values[0], "%Y-%m-%d").is_ok()
        })
    {
        FieldType::Date
    } else if !non_empty.is_empty()
        && non_empty.iter().all(|s| {
            s.values.len() == 1
                && (s.values[0].starts_with("http://") || s.values[0].starts_with("https://"))
        })
    {
        FieldType::Url
    } else {
        FieldType::Text
    };
    let mut field = create_base_field(field_type, key);
    field
        .extra
        .insert(FRONTMATTER_KEY_ATTR.into(), Value::String(key.to_owned()));
    field
}

fn ensure_select_option_colored(
    field: &mut BaseField,
    label: &str,
    default_color: OptionColor,
) -> String {
    if let Some(existing) = field
        .options
        .iter()
        .find(|o| o.label == label || o.id == label)
    {
        return existing.id.clone();
    }
    let opt = BaseOption {
        id: create_id("opt"),
        label: label.to_owned(),
        color: default_color,
        extra: Map::new(),
    };
    let id = opt.id.clone();
    field.options.push(opt);
    id
}

fn create_file_kind_field() -> BaseField {
    let mut f = create_base_field(FieldType::SingleSelect, "文件类型");
    f.width = Some(120.0);
    f.extra.insert(
        FOLDER_ROLE_ATTR.into(),
        Value::String(FILE_KIND_ROLE.into()),
    );
    f
}

fn create_subfolder_field() -> BaseField {
    let mut f = create_base_field(FieldType::Text, "子目录");
    f.width = Some(150.0);
    f.extra.insert(
        FOLDER_ROLE_ATTR.into(),
        Value::String(SUBFOLDER_ROLE.into()),
    );
    f
}

fn compute_binding_folder_str(mcb_parent: &Path, target_folder: &Path) -> String {
    let p_norm = normalized_existing_path(mcb_parent);
    let t_norm = normalized_existing_path(target_folder);
    let same = if cfg!(windows) {
        p_norm
            .to_string_lossy()
            .eq_ignore_ascii_case(&t_norm.to_string_lossy())
    } else {
        p_norm == t_norm
    };
    if same {
        return ".".into();
    }
    if let Ok(sub) = t_norm.strip_prefix(&p_norm) {
        let s = crate::paths::forward_slash_path(sub);
        if !s.is_empty() {
            return s;
        }
    }
    let p_comps: Vec<_> = p_norm.components().collect();
    let t_comps: Vec<_> = t_norm.components().collect();
    let common = p_comps
        .iter()
        .zip(&t_comps)
        .take_while(|(a, b)| {
            if cfg!(windows) {
                a.as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
            } else {
                a == b
            }
        })
        .count();
    let up_count = p_comps.len().saturating_sub(common);
    if common >= 2 && up_count <= 4 {
        let mut parts: Vec<String> = vec!["..".into(); up_count];
        for comp in &t_comps[common..] {
            parts.push(comp.as_os_str().to_string_lossy().into_owned());
        }
        if !parts.is_empty() {
            return parts.join("/");
        }
    }
    crate::paths::forward_slash_path(&t_norm)
}

/// 为指定文件夹构建全新的 Folder-as-Base 多维表格（`mcb_parent` 为 `.mcb` 所在父目录，`target_folder` 为绑定的目标文件夹）。
pub fn build_folder_base_document_for(
    mcb_parent: &Path,
    target_folder: &Path,
) -> Result<BaseDocument> {
    if !target_folder.is_dir() {
        bail!("目标文件夹不存在: {}", target_folder.display());
    }
    let folder = strip_verbatim_prefix(target_folder);
    let folder_name = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "文件夹视图".into());

    // 预扫描文件夹内 Markdown 笔记，看 rating 是否采用非数值字符串，并收集自定义属性键
    let mut rating_non_numeric = false;
    let mut custom_order: Vec<String> = Vec::new();
    let mut custom_samples: HashMap<String, Vec<ParsedFrontmatterSpan>> = HashMap::new();
    let builtin_keys = ["status", "rating", "tags", "due", "title"];

    for rel_file in list_folder_files(&folder, None) {
        if !is_markdown_rel_path(&rel_file) {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(rel_to_fs_path(&folder, &rel_file)) {
            if let (Some(fm_inner), _) = split_frontmatter_and_body(&raw) {
                for span in parse_frontmatter_spans(&fm_inner) {
                    let lower = span.key.to_ascii_lowercase();
                    if lower == "rating"
                        && span
                            .values
                            .first()
                            .is_some_and(|v| !v.is_empty() && v.parse::<f64>().is_err())
                    {
                        rating_non_numeric = true;
                    }
                    if !builtin_keys.contains(&lower.as_str()) {
                        if !custom_samples.contains_key(&span.key) {
                            custom_order.push(span.key.clone());
                        }
                        custom_samples
                            .entry(span.key.clone())
                            .or_default()
                            .push(span);
                    }
                }
            }
        }
    }

    let mut f_title = create_base_field(FieldType::Text, "标题");
    f_title.width = Some(240.0);
    f_title.extra.insert(
        FOLDER_ROLE_ATTR.into(),
        Value::String(FILE_NAME_ROLE.into()),
    );

    let mut f_status = create_base_field(FieldType::SingleSelect, "状态");
    f_status
        .extra
        .insert(FRONTMATTER_KEY_ATTR.into(), Value::String("status".into()));
    f_status.options = vec![
        BaseOption {
            id: create_id("opt"),
            label: "待读".into(),
            color: OptionColor::Gray,
            extra: Map::new(),
        },
        BaseOption {
            id: create_id("opt"),
            label: "在读".into(),
            color: OptionColor::Blue,
            extra: Map::new(),
        },
        BaseOption {
            id: create_id("opt"),
            label: "已读完".into(),
            color: OptionColor::Green,
            extra: Map::new(),
        },
    ];
    let status_field_id = f_status.id.clone();

    let mut f_rating = if rating_non_numeric {
        create_base_field(FieldType::SingleSelect, "评分")
    } else {
        create_base_field(FieldType::Number, "评分")
    };
    f_rating
        .extra
        .insert(FRONTMATTER_KEY_ATTR.into(), Value::String("rating".into()));

    let mut f_tags = create_base_field(FieldType::MultiSelect, "标签");
    f_tags
        .extra
        .insert(FRONTMATTER_KEY_ATTR.into(), Value::String("tags".into()));

    let mut f_due = create_base_field(FieldType::Date, "截止日");
    f_due
        .extra
        .insert(FRONTMATTER_KEY_ATTR.into(), Value::String("due".into()));

    let f_kind = create_file_kind_field();
    let f_subfolder = create_subfolder_field();

    let mut fields = vec![
        f_title,
        f_status,
        f_rating,
        f_tags,
        f_due,
        f_kind,
        f_subfolder,
    ];
    for key in custom_order {
        if let Some(samples) = custom_samples.get(&key) {
            fields.push(infer_custom_field(&key, samples));
        }
    }

    let grid_view = create_base_view("表格视图", ViewType::Grid);
    let mut board_view = create_base_view("看板视图", ViewType::Board);
    board_view.group_by = Some(status_field_id);

    let active_view_id = Some(grid_view.id.clone());
    let table = BaseTable {
        id: create_id("tbl"),
        name: folder_name,
        fields,
        records: Vec::new(),
        views: vec![grid_view, board_view],
        active_view_id,
        extra: Map::new(),
    };
    let table_id = table.id.clone();
    let binding_folder = compute_binding_folder_str(mcb_parent, &folder);
    let mut extra = Map::new();
    extra.insert(
        FOLDER_BINDING_KEY.into(),
        json!({ "folder": binding_folder }),
    );

    let mut doc = BaseDocument {
        format: "mochi-base".into(),
        version: 1,
        tables: vec![table],
        active_table_id: Some(table_id),
        extra,
    };
    let _ = sync_folder_to_base_dir(&folder, &mut doc, |_| None);
    Ok(doc)
}

/// 为指定文件夹构建全新的 Folder-as-Base 多维表格（含表格视图 + 按状态分组的看板视图，并自动发现已有 Frontmatter 属性列）。
pub fn build_folder_base_document(folder: &Path) -> Result<BaseDocument> {
    build_folder_base_document_for(folder, folder)
}

/// 打开或初始化 `<folder>/.folder.mcb`，并完成一次从磁盘文件到表格的同步。
pub fn ensure_folder_base_sidecar(folder: &Path) -> Result<(PathBuf, BaseDocument)> {
    let sidecar = folder_sidecar_path(folder);
    let mut doc = match fs::read_to_string(&sidecar)
        .ok()
        .and_then(|raw| crate::base::parse_base_document(&raw).ok())
        .filter(is_folder_base)
    {
        Some(existing) => existing,
        None => build_folder_base_document(folder)?,
    };
    let _ = sync_folder_to_base_dir(folder, &mut doc, |_| None);
    let raw = serialize_base_document(&doc)?;
    FileService::new()
        .write_file_safe(&sidecar, &raw)
        .with_context(|| format!("无法写入文件夹表格视图配置: {}", sidecar.display()))?;
    Ok((sidecar, doc))
}

mod sync;
use sync::list_folder_files;
pub use sync::{plan_base_mutations_to_folder, sync_folder_to_base_dir};

#[cfg(test)]
mod tests;

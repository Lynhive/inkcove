//! Notion 导出 ZIP 与 RFC-4180 CSV 到 Mochi 多维表格（`.mcb`）的导入器。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use chrono::NaiveDate;
use serde_json::{Map, Value};

use crate::base::{
    is_valid_document_reference, serialize_base_document, touch_record_created, BaseDocument,
    BaseField, BaseOption, BaseRecord, BaseTable, BaseView, FieldType, OptionColor, ViewType,
    BASE_DOCUMENT_VERSION,
};
use crate::mochi_url::{build_mochi_resource_url, ResourceKind};

use super::{available_path_for_name, decode_url, obsidian, references, write_new, Report};

const MAX_ZIP_UNCOMPRESSED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 20_000;
const MAX_NESTED_ZIP_DEPTH: usize = 2;

const SELECT_PALETTE: [OptionColor; 8] = [
    OptionColor::Blue,
    OptionColor::Green,
    OptionColor::Orange,
    OptionColor::Purple,
    OptionColor::Pink,
    OptionColor::Yellow,
    OptionColor::Red,
    OptionColor::Gray,
];

#[derive(Debug, Clone)]
struct RawArchiveFile {
    orig_rel: String,
    bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EntryKind {
    Markdown,
    Csv { is_all_variant: bool },
    Docx,
    Asset,
}

#[derive(Debug, Clone)]
struct ArchiveItem {
    orig_rel: String,
    clean_segments: Vec<String>,
    clean_stem: String,
    ext: String,
    file_uuid: Option<String>,
    folder_uuids: Vec<(String, Vec<String>)>,
    kind: EntryKind,
    dest_path: PathBuf,
    bytes: Vec<u8>,
    skipped_duplicate_of: Option<usize>,
}

#[derive(Default)]
struct LinkLookup {
    by_orig_rel: HashMap<String, PathBuf>,
    by_clean_rel: HashMap<String, PathBuf>,
    by_uuid: HashMap<String, PathBuf>,
}

/// 导入普通或 Notion 导出的 `.zip` 压缩包（支持外层嵌套 `Export-xxx.zip` 自动解包）。
pub(super) fn import_zip(
    source: &Path,
    target_dir: &Path,
    workspace_root: Option<&Path>,
    report: &mut Report,
) -> Result<PathBuf> {
    let raw_files = extract_zip_entries_bounded(source)?;
    ensure!(!raw_files.is_empty(), "ZIP 压缩包内没有可导入的文件");

    let mut items = Vec::with_capacity(raw_files.len());
    for raw in raw_files {
        let parts: Vec<&str> = raw
            .orig_rel
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        if parts.is_empty() || is_ignored_archive_entry(&parts) {
            continue;
        }

        let mut clean_dirs = Vec::new();
        let mut folder_uuids = Vec::new();
        for dir_seg in &parts[..parts.len() - 1] {
            let (clean_dir, dir_uuid, _) = strip_notion_uuid_stem(dir_seg, false);
            clean_dirs.push(sanitize_segment(&clean_dir));
            if let Some(u) = dir_uuid {
                folder_uuids.push((u, clean_dirs.clone()));
            }
        }

        let (raw_stem, raw_ext) = split_file_stem_ext(parts[parts.len() - 1]);
        let ext_lower = raw_ext.to_ascii_lowercase();
        let (clean_stem_raw, file_uuid, is_all_variant) =
            strip_notion_uuid_stem(raw_stem, ext_lower == "csv");
        let clean_stem = sanitize_segment(&clean_stem_raw);

        let (kind, out_ext) = match ext_lower.as_str() {
            "md" | "markdown" => (EntryKind::Markdown, "md".to_owned()),
            "csv" => (EntryKind::Csv { is_all_variant }, "mcb".to_owned()),
            "docx" => (EntryKind::Docx, "md".to_owned()),
            _ => (EntryKind::Asset, raw_ext.to_owned()),
        };

        let mut clean_segments = clean_dirs;
        clean_segments.push(if out_ext.is_empty() {
            clean_stem.clone()
        } else {
            format!("{clean_stem}.{out_ext}")
        });

        items.push(ArchiveItem {
            orig_rel: raw.orig_rel,
            clean_segments,
            clean_stem,
            ext: out_ext,
            file_uuid,
            folder_uuids,
            kind,
            dest_path: PathBuf::new(),
            bytes: raw.bytes,
            skipped_duplicate_of: None,
        });
    }
    ensure!(!items.is_empty(), "ZIP 压缩包内没有有效内容");

    let shared_top_dir = detect_shared_top_folder(&items);
    let zip_stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Notion Import".to_owned());
    let root_name = shared_top_dir
        .clone()
        .unwrap_or_else(|| sanitize_segment(&strip_notion_uuid_stem(&zip_stem, false).0));
    let root_dest = available_path_for_name(target_dir, &root_name, true)?;
    fs::create_dir_all(&root_dest)?;

    // 去重同一目录下同库的 `<Name> <uuid>.csv` 与 `<Name> <uuid>_all.csv`
    mark_duplicate_csvs(&mut items, shared_top_dir.is_some());

    // Pass 1：分配不冲突的目标路径，建立路径与 UUID 查找表
    let mut allocated_lower: HashSet<String> = HashSet::new();
    for item in &mut items {
        if item.skipped_duplicate_of.is_some() {
            continue;
        }
        let rel_dirs = relative_dir_segments(&item.clean_segments, shared_top_dir.is_some());
        let parent_dir = rel_dirs
            .iter()
            .fold(root_dest.clone(), |acc, s| acc.join(s));
        item.dest_path = allocate_unique_in_tree(
            &parent_dir,
            &rel_dirs.join("/"),
            &item.clean_stem,
            &item.ext,
            &mut allocated_lower,
        );
    }
    for idx in 0..items.len() {
        if let Some(winner) = items[idx].skipped_duplicate_of {
            items[idx].dest_path = items[winner].dest_path.clone();
        }
    }

    let lookup = build_link_lookup(&items, &root_dest, shared_top_dir.is_some());

    // Pass 2a：落盘附件与内嵌 DOCX，随后重写并落盘 Markdown
    for item in items.iter().filter(|i| i.skipped_duplicate_of.is_none()) {
        match item.kind {
            EntryKind::Asset => {
                write_with_parent(&item.dest_path, &item.bytes)?;
                report.resources += 1;
            }
            EntryKind::Docx => {
                let dir = item.dest_path.parent().unwrap_or(&root_dest);
                let md = super::docx::convert_docx_bytes_to_markdown(&item.bytes, dir, report)?;
                write_with_parent(&item.dest_path, md.as_bytes())?;
                record_script_if_needed(&item.dest_path, report);
            }
            EntryKind::Markdown | EntryKind::Csv { .. } => {}
        }
    }

    for item in items
        .iter()
        .filter(|i| i.skipped_duplicate_of.is_none() && i.kind == EntryKind::Markdown)
    {
        let normalized = obsidian::normalize_images(&String::from_utf8_lossy(&item.bytes));
        let rewritten =
            rewrite_notion_markdown_links(&normalized, &item.orig_rel, &item.dest_path, &lookup);
        write_with_parent(&item.dest_path, rewritten.as_bytes())?;
        record_script_if_needed(&item.dest_path, report);
    }

    // Pass 2b：CSV -> `.mcb` 多维表格
    for item in items
        .iter()
        .filter(|i| i.skipped_duplicate_of.is_none() && matches!(i.kind, EntryKind::Csv { .. }))
    {
        let companion = item
            .dest_path
            .parent()
            .unwrap_or(&root_dest)
            .join(&item.clean_stem);
        let csv_text = String::from_utf8_lossy(&item.bytes);
        let base_json = convert_csv_str_to_base_json(
            &csv_text,
            &item.clean_stem,
            Some(&companion),
            Some(&item.orig_rel),
            &lookup,
            workspace_root,
        )?;
        write_with_parent(&item.dest_path, base_json.as_bytes())?;
    }

    Ok(root_dest)
}

/// 将独立的 `.csv` 文件转换为 Mochi 多维表格 `.mcb` 并写入目标目录。
pub(super) fn import_csv_file(
    source: &Path,
    target_dir: &Path,
    workspace_root: Option<&Path>,
) -> Result<PathBuf> {
    let raw_stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "数据表".to_owned());
    let clean_stem = sanitize_segment(&strip_notion_uuid_stem(&raw_stem, true).0);
    let dest = available_path_for_name(target_dir, &format!("{clean_stem}.mcb"), false)?;

    let bytes = fs::read(source).with_context(|| format!("读取 CSV 失败 {}", source.display()))?;
    ensure!(
        bytes.len() as u64 <= MAX_ZIP_UNCOMPRESSED_BYTES,
        "CSV 文件超过大小限制"
    );
    let csv_text = String::from_utf8(bytes).context("CSV 不是有效的 UTF-8 文本")?;
    let companion_dir = source.parent().map(|p| p.join(&raw_stem));
    let base_json = convert_csv_str_to_base_json(
        &csv_text,
        &clean_stem,
        companion_dir.as_deref(),
        None,
        &LinkLookup::default(),
        workspace_root,
    )?;
    write_new(&dest, base_json.as_bytes())?;
    Ok(dest)
}

fn write_with_parent(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    write_new(path, bytes)
}

fn record_script_if_needed(path: &Path, report: &mut Report) {
    if crate::script_security::file_contains_script(path) {
        report.script_documents.push(path.to_path_buf());
    }
}

fn detect_shared_top_folder(items: &[ArchiveItem]) -> Option<String> {
    let mut shared: Option<&str> = None;
    for item in items {
        if item.clean_segments.len() < 2 {
            return None;
        }
        let top = item.clean_segments[0].as_str();
        match shared {
            None => shared = Some(top),
            Some(prev) if !prev.eq_ignore_ascii_case(top) => return None,
            _ => {}
        }
    }
    shared.map(str::to_owned)
}

fn mark_duplicate_csvs(items: &mut [ArchiveItem], strip_top: bool) {
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, item) in items.iter().enumerate() {
        if matches!(item.kind, EntryKind::Csv { .. }) {
            let dirs = relative_dir_segments(&item.clean_segments, strip_top);
            let id = item
                .file_uuid
                .clone()
                .unwrap_or_else(|| item.clean_stem.to_lowercase());
            groups
                .entry(format!("{}::{id}", dirs.join("/").to_lowercase()))
                .or_default()
                .push(idx);
        }
    }
    for indices in groups.values().filter(|v| v.len() > 1) {
        let best = *indices
            .iter()
            .max_by_key(|&&i| csv_richness_score(&items[i].bytes, &items[i].kind))
            .unwrap();
        for &idx in indices {
            if idx != best {
                items[idx].skipped_duplicate_of = Some(best);
            }
        }
    }
}

fn build_link_lookup(items: &[ArchiveItem], root_dest: &Path, strip_top: bool) -> LinkLookup {
    let mut lookup = LinkLookup {
        by_orig_rel: HashMap::new(),
        by_clean_rel: HashMap::new(),
        by_uuid: HashMap::new(),
    };
    for item in items {
        for (f_uuid, segs) in &item.folder_uuids {
            let slice = if strip_top {
                segs.get(1..).unwrap_or(&[])
            } else {
                segs.as_slice()
            };
            if !slice.is_empty() {
                lookup
                    .by_uuid
                    .entry(f_uuid.clone())
                    .or_insert_with(|| root_dest.join(slice.join("/")));
            }
        }
    }
    for item in items {
        let orig_key = normalize_rel_key(&item.orig_rel);
        lookup
            .by_orig_rel
            .insert(orig_key.clone(), item.dest_path.clone());
        if strip_top {
            if let Some((_, rest)) = orig_key.split_once('/') {
                lookup
                    .by_orig_rel
                    .entry(rest.to_owned())
                    .or_insert_with(|| item.dest_path.clone());
            }
        }
        if let Ok(rel) = item.dest_path.strip_prefix(root_dest) {
            lookup.by_clean_rel.insert(
                normalize_rel_key(&rel.to_string_lossy()),
                item.dest_path.clone(),
            );
        }
        if let Some(uuid) = &item.file_uuid {
            lookup.by_uuid.insert(uuid.clone(), item.dest_path.clone());
        }
    }
    lookup
}

fn extract_zip_entries_bounded(source: &Path) -> Result<Vec<RawArchiveFile>> {
    let file =
        fs::File::open(source).with_context(|| format!("无法打开 ZIP {}", source.display()))?;
    let mut archive = zip::ZipArchive::new(file).context("无效或损坏的 ZIP 压缩包")?;
    let (mut total_bytes, mut total_entries, mut out) = (0u64, 0usize, Vec::new());
    collect_from_archive(
        &mut archive,
        0,
        &mut total_bytes,
        &mut total_entries,
        &mut out,
    )?;
    Ok(out)
}

fn collect_from_archive<R: Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    depth: usize,
    total_bytes: &mut u64,
    total_entries: &mut usize,
    out: &mut Vec<RawArchiveFile>,
) -> Result<()> {
    ensure!(archive.len() <= MAX_ZIP_ENTRIES, "ZIP 条目数量超过安全上限");
    let (mut has_direct_docs, mut inner_zips, mut regular_files) = (false, Vec::new(), Vec::new());

    for i in 0..archive.len() {
        *total_entries += 1;
        ensure!(
            *total_entries <= MAX_ZIP_ENTRIES,
            "ZIP 累计条目数量超过上限"
        );

        let entry = archive.by_index(i).context("读取 ZIP 条目失败")?;
        ensure!(!entry.is_symlink(), "拒绝包含符号链接的 ZIP 压缩包");
        let raw_name = crate::paths::to_forward_slashes(entry.name());
        if entry.is_dir() || raw_name.ends_with('/') {
            validate_zip_rel_path(&raw_name)?;
            continue;
        }
        let clean_rel = validate_zip_rel_path(&raw_name)?;
        if clean_rel.is_empty() {
            continue;
        }
        let parts: Vec<&str> = clean_rel.split('/').collect();
        if is_ignored_archive_entry(&parts) {
            continue;
        }

        let remaining = MAX_ZIP_UNCOMPRESSED_BYTES
            .checked_sub(*total_bytes)
            .filter(|&rem| entry.size() <= rem)
            .context("ZIP 解压总大小超过 256 MiB 上限")?;
        let mut buf = Vec::new();
        entry.take(remaining + 1).read_to_end(&mut buf)?;
        ensure!(
            buf.len() as u64 <= remaining,
            "ZIP 解压大小超过 256 MiB 上限"
        );
        *total_bytes += buf.len() as u64;

        let lower = clean_rel.to_ascii_lowercase();
        if lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".csv") {
            has_direct_docs = true;
        }
        if depth < MAX_NESTED_ZIP_DEPTH && lower.ends_with(".zip") {
            inner_zips.push(RawArchiveFile {
                orig_rel: clean_rel,
                bytes: buf,
            });
        } else {
            regular_files.push(RawArchiveFile {
                orig_rel: clean_rel,
                bytes: buf,
            });
        }
    }

    out.extend(regular_files);
    if !has_direct_docs && !inner_zips.is_empty() {
        for inner_file in inner_zips {
            let mut inner = zip::ZipArchive::new(Cursor::new(inner_file.bytes))
                .context("解包 Notion 内层 Export ZIP 失败")?;
            collect_from_archive(&mut inner, depth + 1, total_bytes, total_entries, out)?;
        }
    } else {
        out.extend(inner_zips);
    }
    Ok(())
}

fn validate_zip_rel_path(raw: &str) -> Result<String> {
    let trimmed = raw.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    ensure!(
        !raw.starts_with(['/', '\\']) && raw.as_bytes().get(1) != Some(&b':'),
        "拒绝包含绝对或盘符路径的 ZIP 条目：{raw}"
    );
    let mut normalized = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        ensure!(seg != ".." && !seg.contains('\0'), "非法 ZIP 路径段：{raw}");
        ensure!(!is_windows_reserved_name(seg), "拒绝保留设备名：{seg}");
        normalized.push(seg);
    }
    Ok(normalized.join("/"))
}

fn is_windows_reserved_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment).trim();
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && matches!(upper.as_bytes()[3], b'1'..=b'9'))
}

fn is_ignored_archive_entry(parts: &[&str]) -> bool {
    parts.iter().any(|p| p.eq_ignore_ascii_case("__MACOSX"))
        || matches!(parts.last().copied(), Some(".DS_Store" | "Thumbs.db"))
}

/// 剥离 Notion 导出的 `<名称> <32位hex>`、`<名称> <8-4-4-4-12>`（以及 CSV 的 `_all` 尾缀）。
pub(super) fn strip_notion_uuid_stem(stem: &str, is_csv: bool) -> (String, Option<String>, bool) {
    let trimmed = stem.trim();
    if is_csv {
        if let Some(without_all) = strip_ci_suffix(trimmed, "_all") {
            if let Some((clean, uuid32)) = split_trailing_uuid(without_all) {
                return (clean, Some(uuid32), true);
            }
        }
    }
    if let Some((clean, uuid32)) = split_trailing_uuid(trimmed) {
        return (clean, Some(uuid32), false);
    }
    (trimmed.to_owned(), None, false)
}

fn strip_ci_suffix<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    let pos = text.len().checked_sub(suffix.len())?;
    text.is_char_boundary(pos)
        .then(|| text.split_at(pos))
        .and_then(|(head, tail)| tail.eq_ignore_ascii_case(suffix).then_some(head))
}

fn split_trailing_uuid(text: &str) -> Option<(String, String)> {
    let (prefix, token) = text.rsplit_once(' ')?;
    let prefix = prefix.trim();
    (!prefix.is_empty())
        .then(|| normalize_uuid32(token.trim()).map(|u| (prefix.to_owned(), u)))
        .flatten()
}

fn normalize_uuid32(token: &str) -> Option<String> {
    if token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(token.to_ascii_lowercase());
    }
    if token.len() == 36 {
        let p: Vec<&str> = token.split('-').collect();
        if p.len() == 5
            && [p[0].len(), p[1].len(), p[2].len(), p[3].len(), p[4].len()] == [8, 4, 4, 4, 12]
            && p.iter().all(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Some(p.concat().to_ascii_lowercase());
        }
    }
    None
}

fn extract_trailing_uuid_anywhere(s: &str) -> Option<String> {
    let leaf = s.trim().trim_end_matches('/').rsplit('/').next()?;
    let (stem_no_ext, _) = split_file_stem_ext(leaf);
    let stem = strip_ci_suffix(stem_no_ext, "_all").unwrap_or(stem_no_ext);
    if let Some(pos) = stem.len().checked_sub(32) {
        if stem.is_char_boundary(pos)
            && stem[pos..].bytes().all(|b| b.is_ascii_hexdigit())
            && (pos == 0 || matches!(stem.as_bytes()[pos - 1], b' ' | b'-' | b'_'))
        {
            return Some(stem[pos..].to_ascii_lowercase());
        }
    }
    split_trailing_uuid(stem).map(|(_, u)| u)
}

pub(super) fn sanitize_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim();
    if trimmed.is_empty() {
        "Untitled".to_owned()
    } else if is_windows_reserved_name(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

fn split_file_stem_ext(leaf: &str) -> (&str, &str) {
    match leaf.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => (stem, ext),
        _ => (leaf, ""),
    }
}

fn relative_dir_segments(clean_segments: &[String], strip_top: bool) -> Vec<String> {
    let dirs = clean_segments.split_last().map_or(&[][..], |(_, d)| d);
    if strip_top && !dirs.is_empty() {
        dirs[1..].to_vec()
    } else {
        dirs.to_vec()
    }
}

fn allocate_unique_in_tree(
    parent_dir: &Path,
    parent_rel: &str,
    stem: &str,
    ext: &str,
    allocated_lower: &mut HashSet<String>,
) -> PathBuf {
    let ext_dot = if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    };
    for attempt in 0..10_000usize {
        let name = if attempt == 0 {
            format!("{stem}{ext_dot}")
        } else {
            format!("{stem} ({attempt}){ext_dot}")
        };
        let key = if parent_rel.is_empty() {
            name.to_lowercase()
        } else {
            format!("{}/{}", parent_rel.to_lowercase(), name.to_lowercase())
        };
        let full = parent_dir.join(&name);
        if !allocated_lower.contains(&key) && fs::symlink_metadata(&full).is_err() {
            allocated_lower.insert(key);
            return full;
        }
    }
    parent_dir.join(format!(
        "{stem}-{}{ext_dot}",
        crate::paths::random_base36(6)
    ))
}

fn csv_richness_score(bytes: &[u8], kind: &EntryKind) -> (usize, usize, u8) {
    let rows = parse_rfc4180_csv(&String::from_utf8_lossy(bytes));
    let cols = rows.first().map_or(0, Vec::len);
    let regular = u8::from(matches!(
        kind,
        EntryKind::Csv {
            is_all_variant: false
        }
    ));
    (cols, rows.len(), regular)
}

fn rewrite_notion_markdown_links(
    content: &str,
    md_orig_rel: &str,
    md_dest_path: &Path,
    lookup: &LinkLookup,
) -> String {
    let md_orig_parent = md_orig_rel.rsplit_once('/').map_or("", |(p, _)| p);
    let Some(md_dest_dir) = md_dest_path.parent() else {
        return content.to_owned();
    };

    let mut edits = Vec::new();
    for (range, raw_url) in references(content) {
        if raw_url.is_empty() || raw_url.starts_with('#') || raw_url.starts_with("//") {
            continue;
        }
        let (path_part, suffix) =
            raw_url.split_at(raw_url.find(['?', '#']).unwrap_or(raw_url.len()));
        let target_dest = if path_part.contains("://") {
            path_part
                .contains("notion.so/")
                .then(|| extract_trailing_uuid_anywhere(path_part))
                .flatten()
                .and_then(|u| lookup.by_uuid.get(&u).cloned())
        } else if path_part.contains(':') {
            None
        } else {
            let decoded = decode_url(path_part).unwrap_or_else(|| path_part.to_owned());
            resolve_archive_link_target(md_orig_parent, &decoded, lookup)
        };

        let Some(target_dest) = target_dest else {
            continue;
        };
        let full_target = format!(
            "{}{suffix}",
            relative_posix_between(md_dest_dir, &target_dest)
        );
        let already_angled = range.start > 0
            && content.as_bytes().get(range.start - 1) == Some(&b'<')
            && content.as_bytes().get(range.end) == Some(&b'>');
        let needs_angles = full_target
            .chars()
            .any(|c| c.is_ascii_whitespace() || matches!(c, '(' | ')'));
        let replacement = if needs_angles && !already_angled {
            format!("<{full_target}>")
        } else {
            full_target
        };
        if replacement != content[range.clone()] {
            edits.push((range, replacement));
        }
    }

    edits.sort_by_key(|(r, _)| r.start);
    edits.dedup_by(|a, b| a.0 == b.0);
    let mut out = content.to_owned();
    for (range, replacement) in edits.into_iter().rev() {
        out.replace_range(range, &replacement);
    }
    out
}

fn resolve_archive_link_target(
    base_orig_dir: &str,
    decoded_link: &str,
    lookup: &LinkLookup,
) -> Option<PathBuf> {
    let joined = join_and_normalize_posix(base_orig_dir, decoded_link)?;
    if let Some(found) = lookup.by_orig_rel.get(&normalize_rel_key(&joined)) {
        return Some(found.clone());
    }
    let cleaned = clean_link_segments(&joined);
    if let Some(found) = lookup.by_clean_rel.get(&normalize_rel_key(&cleaned)) {
        return Some(found.clone());
    }
    if let Some(stem) = cleaned.strip_suffix(".csv") {
        if let Some(found) = lookup
            .by_clean_rel
            .get(&normalize_rel_key(&format!("{stem}.mcb")))
        {
            return Some(found.clone());
        }
    }
    extract_trailing_uuid_anywhere(decoded_link).and_then(|u| lookup.by_uuid.get(&u).cloned())
}

fn clean_link_segments(rel: &str) -> String {
    let parts: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
    let Some((&leaf, dirs)) = parts.split_last() else {
        return String::new();
    };
    let mut out: Vec<String> = dirs
        .iter()
        .map(|s| sanitize_segment(&strip_notion_uuid_stem(s, false).0))
        .collect();
    let (stem, ext) = split_file_stem_ext(leaf);
    let safe = sanitize_segment(&strip_notion_uuid_stem(stem, ext.eq_ignore_ascii_case("csv")).0);
    out.push(if ext.is_empty() {
        safe
    } else {
        format!("{safe}.{ext}")
    });
    out.join("/")
}

fn join_and_normalize_posix(base_dir: &str, rel: &str) -> Option<String> {
    let rel = crate::paths::to_forward_slashes(rel);
    let mut stack: Vec<&str> = if rel.starts_with('/') {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop()?;
            }
            other => stack.push(other),
        }
    }
    Some(stack.join("/"))
}

fn relative_posix_between(from_dir: &Path, to_file: &Path) -> String {
    let from_parts: Vec<_> = from_dir.components().collect();
    let to_parts: Vec<_> = to_file.components().collect();
    let common = from_parts
        .iter()
        .zip(to_parts.iter())
        .take_while(|(a, b)| components_eq(**a, **b))
        .count();
    let mut rel: Vec<String> = (common..from_parts.len())
        .map(|_| "..".to_owned())
        .collect();
    rel.extend(
        to_parts[common..]
            .iter()
            .map(|p| p.as_os_str().to_string_lossy().into_owned()),
    );
    if rel.is_empty() {
        ".".to_owned()
    } else if !rel[0].starts_with('.') {
        format!("./{}", rel.join("/"))
    } else {
        rel.join("/")
    }
}

fn components_eq(a: std::path::Component<'_>, b: std::path::Component<'_>) -> bool {
    #[cfg(windows)]
    {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn normalize_rel_key(rel: &str) -> String {
    crate::paths::to_forward_slashes(rel)
        .trim_matches('/')
        .to_lowercase()
}

/// 解析 RFC-4180 CSV（支持 UTF-8 BOM、引号包裹的多行字段及 `""` 转义）。
pub(super) fn parse_rfc4180_csv(input: &str) -> Vec<Vec<String>> {
    let text = input.strip_prefix('\u{feff}').unwrap_or(input);
    let (mut rows, mut row, mut field, mut in_quotes) =
        (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    let _ = chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else if ch == '\r' {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                field.push('\n');
            } else {
                field.push(ch);
            }
        } else {
            match ch {
                '"' if field.is_empty() => in_quotes = true,
                ',' => row.push(std::mem::take(&mut field)),
                '\r' | '\n' => {
                    if ch == '\r' && chars.peek() == Some(&'\n') {
                        let _ = chars.next();
                    }
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                other => field.push(other),
            }
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    while rows
        .last()
        .is_some_and(|r| r.len() == 1 && r[0].trim().is_empty())
    {
        rows.pop();
    }
    rows
}

fn convert_csv_str_to_base_json(
    csv_text: &str,
    table_name: &str,
    companion_dir: Option<&Path>,
    csv_orig_rel: Option<&str>,
    lookup: &LinkLookup,
    workspace_root: Option<&Path>,
) -> Result<String> {
    let rows = parse_rfc4180_csv(csv_text);
    let raw_headers = rows
        .first()
        .cloned()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| vec!["名称".to_owned()]);
    let data_rows = rows.get(1..).unwrap_or(&[]);
    let col_count = raw_headers
        .len()
        .max(data_rows.iter().map(Vec::len).max().unwrap_or(1));

    let mut used_names = HashSet::new();
    let headers: Vec<String> = (0..col_count)
        .map(|col| {
            let base = raw_headers
                .get(col)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if col == 0 {
                        "名称".into()
                    } else {
                        format!("列 {}", col + 1)
                    }
                });
            dedup_field_name(&base, &mut used_names)
        })
        .collect();

    let csv_orig_parent = csv_orig_rel
        .and_then(|r| r.rsplit_once('/').map(|(p, _)| p))
        .unwrap_or("");

    let mut fields = Vec::with_capacity(col_count + 1);
    let mut specs = Vec::with_capacity(col_count);
    for (col_idx, header) in headers.iter().enumerate() {
        let fid = format!("fld_{}", col_idx + 1);
        if col_idx == 0 {
            fields.push(BaseField {
                id: fid,
                name: header.clone(),
                field_type: FieldType::Text,
                width: Some(220.0),
                ..BaseField::default()
            });
            specs.push(ColSpec::Text);
        } else {
            let cells: Vec<&str> = data_rows
                .iter()
                .map(|r| r.get(col_idx).map_or("", |s| s.trim()))
                .collect();
            let (field, spec) = infer_column_schema(
                &fid,
                header,
                &cells,
                csv_orig_parent,
                lookup,
                workspace_root,
            );
            fields.push(field);
            specs.push(spec);
        }
    }

    // 伴生行子页面 `<DB Name>/<Row Primary Title>.md` -> `Document` 引用列
    let companion_index = companion_dir.and_then(build_companion_md_index);
    let row_companion_urls: Vec<Option<String>> = data_rows
        .iter()
        .map(|row| {
            let primary = row.first().map_or("", |s| s.trim());
            (!primary.is_empty())
                .then(|| {
                    companion_index
                        .as_ref()
                        .and_then(|idx| lookup_companion_md(idx, primary))
                })
                .flatten()
                .map(|md| build_mochi_resource_url(&md, ResourceKind::File, workspace_root))
                .filter(|u| is_valid_document_reference(u))
        })
        .collect();

    let companion_fid = row_companion_urls.iter().any(Option::is_some).then(|| {
        let fid = format!("fld_{}", fields.len() + 1);
        fields.push(BaseField {
            id: fid.clone(),
            name: dedup_field_name("关联页面", &mut used_names),
            field_type: FieldType::Document,
            width: Some(200.0),
            ..BaseField::default()
        });
        fid
    });

    let mut records = Vec::with_capacity(data_rows.len());
    for (row_idx, row) in data_rows.iter().enumerate() {
        if row.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        let mut values = Map::new();
        for (col_idx, spec) in specs.iter().enumerate() {
            let raw_cell = row.get(col_idx).map_or("", |s| s.trim());
            if !raw_cell.is_empty() {
                if let Some(val) =
                    encode_cell_for_spec(spec, raw_cell, csv_orig_parent, lookup, workspace_root)
                {
                    values.insert(fields[col_idx].id.clone(), val);
                }
            }
        }
        if let (Some(fid), Some(Some(url))) = (&companion_fid, row_companion_urls.get(row_idx)) {
            values.insert(fid.clone(), Value::Array(vec![Value::String(url.clone())]));
        }
        let mut rec = BaseRecord {
            id: format!("rec_{}", row_idx + 1),
            values,
            extra: Map::new(),
        };
        touch_record_created(&mut rec);
        records.push(rec);
    }

    let mut views = vec![BaseView {
        id: "view_grid".into(),
        name: "表格视图".into(),
        view_type: ViewType::Grid,
        ..BaseView::default()
    }];
    if let Some(sel) = fields
        .iter()
        .find(|f| f.field_type == FieldType::SingleSelect)
    {
        views.push(BaseView {
            id: "view_board".into(),
            name: "看板视图".into(),
            view_type: ViewType::Board,
            group_by: Some(sel.id.clone()),
            ..BaseView::default()
        });
    }

    let doc = BaseDocument {
        format: "mochi-base".into(),
        version: BASE_DOCUMENT_VERSION as u32,
        tables: vec![BaseTable {
            id: "tbl_1".into(),
            name: if table_name.trim().is_empty() {
                "数据表".into()
            } else {
                table_name.trim().into()
            },
            fields,
            records,
            views,
            active_view_id: Some("view_grid".into()),
            extra: Map::new(),
        }],
        active_table_id: Some("tbl_1".into()),
        extra: Map::new(),
    };
    serialize_base_document(&doc)
}

enum ColSpec {
    Text,
    Checkbox,
    Number,
    Date,
    DateTime,
    Url,
    Document,
    SingleSelect(HashMap<String, String>),
    MultiSelect(HashMap<String, String>),
}

fn infer_column_schema(
    fid: &str,
    header: &str,
    cells: &[&str],
    csv_orig_parent: &str,
    lookup: &LinkLookup,
    workspace_root: Option<&Path>,
) -> (BaseField, ColSpec) {
    let non_empty: Vec<&str> = cells.iter().copied().filter(|s| !s.is_empty()).collect();
    let h_lower = header.trim().to_lowercase();
    let is_multi_hdr = matches!(
        h_lower.as_str(),
        "tags" | "标签" | "multi-select" | "multiselect"
    );
    let is_select_hdr = matches!(
        h_lower.as_str(),
        "status"
            | "状态"
            | "priority"
            | "优先级"
            | "category"
            | "分类"
            | "stage"
            | "阶段"
            | "type"
            | "类型"
    );

    if is_multi_hdr {
        let (opts, map) =
            build_select_options(fid, non_empty.iter().flat_map(|c| split_multi_tokens(c)));
        return (
            make_field(fid, header, FieldType::MultiSelect, opts),
            ColSpec::MultiSelect(map),
        );
    }
    if non_empty.is_empty() {
        return if is_select_hdr {
            (
                make_field(fid, header, FieldType::SingleSelect, Vec::new()),
                ColSpec::SingleSelect(HashMap::new()),
            )
        } else {
            (
                make_field(fid, header, FieldType::Text, Vec::new()),
                ColSpec::Text,
            )
        };
    }
    if non_empty.iter().all(|v| parse_bool_cell(v).is_some()) {
        return (
            make_field(fid, header, FieldType::Checkbox, Vec::new()),
            ColSpec::Checkbox,
        );
    }
    if let Some(dates) = non_empty
        .iter()
        .map(|v| parse_notion_date_or_datetime(v))
        .collect::<Option<Vec<_>>>()
    {
        return if dates.iter().any(|(_, dt)| *dt) {
            (
                make_field(fid, header, FieldType::DateTime, Vec::new()),
                ColSpec::DateTime,
            )
        } else {
            (
                make_field(fid, header, FieldType::Date, Vec::new()),
                ColSpec::Date,
            )
        };
    }
    if non_empty.iter().all(|v| parse_clean_number(v).is_some()) {
        return (
            make_field(fid, header, FieldType::Number, Vec::new()),
            ColSpec::Number,
        );
    }
    if (!lookup.by_uuid.is_empty() || !lookup.by_orig_rel.is_empty())
        && non_empty.iter().all(|v| {
            resolve_cell_document_urls(v, csv_orig_parent, lookup, workspace_root)
                .is_some_and(|u| !u.is_empty())
        })
    {
        return (
            make_field(fid, header, FieldType::Document, Vec::new()),
            ColSpec::Document,
        );
    }
    if non_empty.iter().all(|v| is_external_http_url(v)) {
        return (
            make_field(fid, header, FieldType::Url, Vec::new()),
            ColSpec::Url,
        );
    }
    if non_empty
        .iter()
        .all(|v| v.chars().count() <= 36 && !v.contains('\n'))
    {
        let (opts, map) = build_select_options(fid, non_empty.iter().map(|s| (*s).to_owned()));
        if opts.len() <= 20 && (opts.len() < non_empty.len() || is_select_hdr) {
            return (
                make_field(fid, header, FieldType::SingleSelect, opts),
                ColSpec::SingleSelect(map),
            );
        }
    }
    (
        make_field(fid, header, FieldType::Text, Vec::new()),
        ColSpec::Text,
    )
}

fn build_select_options(
    fid: &str,
    labels: impl Iterator<Item = String>,
) -> (Vec<BaseOption>, HashMap<String, String>) {
    let (mut options, mut map) = (Vec::new(), HashMap::new());
    for label in labels {
        if !label.is_empty() && !map.contains_key(&label) {
            let id = format!("{fid}_opt_{}", options.len() + 1);
            let color = SELECT_PALETTE[options.len() % SELECT_PALETTE.len()];
            options.push(BaseOption {
                id: id.clone(),
                label: label.clone(),
                color,
                extra: Map::new(),
            });
            map.insert(label, id);
        }
    }
    (options, map)
}

fn make_field(fid: &str, name: &str, field_type: FieldType, options: Vec<BaseOption>) -> BaseField {
    BaseField {
        id: fid.into(),
        name: name.into(),
        field_type,
        options,
        ..BaseField::default()
    }
}

fn encode_cell_for_spec(
    spec: &ColSpec,
    raw: &str,
    csv_orig_parent: &str,
    lookup: &LinkLookup,
    workspace_root: Option<&Path>,
) -> Option<Value> {
    match spec {
        ColSpec::Text | ColSpec::Url => Some(Value::String(raw.to_owned())),
        ColSpec::Checkbox => parse_bool_cell(raw).map(Value::Bool),
        ColSpec::Number => parse_clean_number(raw)
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number),
        ColSpec::Date => {
            let (iso, _) = parse_notion_date_or_datetime(raw)?;
            Some(Value::String(iso.get(..10)?.to_owned()))
        }
        ColSpec::DateTime => {
            let (iso, has_time) = parse_notion_date_or_datetime(raw)?;
            Some(Value::String(if has_time {
                iso
            } else {
                format!("{iso}T00:00")
            }))
        }
        ColSpec::Document => {
            let urls = resolve_cell_document_urls(raw, csv_orig_parent, lookup, workspace_root)?;
            (!urls.is_empty()).then(|| Value::Array(urls.into_iter().map(Value::String).collect()))
        }
        ColSpec::SingleSelect(map) => map.get(raw).cloned().map(Value::String),
        ColSpec::MultiSelect(map) => {
            let mut seen = HashSet::new();
            let ids: Vec<Value> = split_multi_tokens(raw)
                .into_iter()
                .filter_map(|t| map.get(&t).cloned())
                .filter(|id| seen.insert(id.clone()))
                .map(Value::String)
                .collect();
            (!ids.is_empty()).then_some(Value::Array(ids))
        }
    }
}

fn parse_bool_cell(s: &str) -> Option<bool> {
    let t = s.trim();
    if t == "☑" || t.eq_ignore_ascii_case("yes") || t.eq_ignore_ascii_case("true") {
        Some(true)
    } else if t == "☐" || t.eq_ignore_ascii_case("no") || t.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn parse_clean_number(s: &str) -> Option<f64> {
    let t = s.trim();
    let u = t.strip_prefix(['+', '-']).unwrap_or(t);
    if u.is_empty() || (u.starts_with('0') && u.len() > 1 && !u.starts_with("0.")) {
        return None;
    }
    if !u.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    t.parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && serde_json::Number::from_f64(*n).is_some())
}

fn is_external_http_url(s: &str) -> bool {
    let t = s.trim();
    (t.starts_with("http://") || t.starts_with("https://"))
        && !t.chars().any(char::is_whitespace)
        && t.len() > 8
}

fn parse_notion_date_or_datetime(raw: &str) -> Option<(String, bool)> {
    let s = raw.trim();
    if s.len() >= 8 && s.as_bytes()[0].is_ascii_digit() {
        let (d_str, t_opt) = s
            .split_once('T')
            .or_else(|| s.split_once(' '))
            .map_or((s, None), |(d, t)| (d.trim(), Some(t.trim())));
        if let Some(date) = parse_numeric_ymd(d_str) {
            let iso = date.format("%Y-%m-%d").to_string();
            return match t_opt {
                Some(tp) => Some((format!("{iso}T{}", parse_time_hhmm(tp)?), true)),
                None => Some((iso, false)),
            };
        }
    }
    parse_english_month_date(s)
}

fn parse_numeric_ymd(s: &str) -> Option<NaiveDate> {
    let sep = if s.contains('-') {
        '-'
    } else if s.contains('/') {
        '/'
    } else {
        return None;
    };
    let p: Vec<&str> = s.split(sep).collect();
    if p.len() != 3 || p[0].len() != 4 {
        return None;
    }
    let (y, m, d) = (p[0].parse().ok()?, p[1].parse().ok()?, p[2].parse().ok()?);
    (1000..=9999)
        .contains(&y)
        .then(|| NaiveDate::from_ymd_opt(y, m, d))
        .flatten()
}

fn parse_time_hhmm(raw: &str) -> Option<String> {
    let clean = raw
        .trim()
        .trim_end_matches('Z')
        .split(['+', '-'])
        .next()?
        .trim();
    let (num, pm) = if let Some(t) = strip_ci_suffix(clean, "am") {
        (t.trim(), Some(false))
    } else if let Some(t) = strip_ci_suffix(clean, "pm") {
        (t.trim(), Some(true))
    } else {
        (clean, None)
    };
    let hm: Vec<&str> = num.split(':').collect();
    if !(2..=3).contains(&hm.len()) {
        return None;
    }
    let (mut h, m): (u32, u32) = (hm[0].parse().ok()?, hm[1].parse().ok()?);
    if m > 59 {
        return None;
    }
    if let Some(is_pm) = pm {
        if !(1..=12).contains(&h) {
            return None;
        }
        h = if is_pm && h < 12 {
            h + 12
        } else if !is_pm && h == 12 {
            0
        } else {
            h
        };
    } else if h > 23 {
        return None;
    }
    Some(format!("{h:02}:{m:02}"))
}

fn parse_english_month_date(s: &str) -> Option<(String, bool)> {
    let (month_day, rest) = s.split_once(',')?;
    let mut it = month_day.split_whitespace();
    let (m_str, d_str) = (it.next()?, it.next()?);
    if it.next().is_some() {
        return None;
    }
    let month = match m_str.to_ascii_lowercase().as_str() {
        "jan" | "january" => 1,
        "feb" | "february" => 2,
        "mar" | "march" => 3,
        "apr" | "april" => 4,
        "may" => 5,
        "jun" | "june" => 6,
        "jul" | "july" => 7,
        "aug" | "august" => 8,
        "sep" | "sept" | "september" => 9,
        "oct" | "october" => 10,
        "nov" | "november" => 11,
        "dec" | "december" => 12,
        _ => return None,
    };
    let rest = rest.trim();
    let year: i32 = rest.get(..4)?.parse().ok()?;
    let date = NaiveDate::from_ymd_opt(year, month, d_str.parse().ok()?)?;
    let iso = date.format("%Y-%m-%d").to_string();
    let tail = rest[4..].trim();
    if tail.is_empty() {
        Some((iso, false))
    } else {
        let hhmm = parse_time_hhmm(tail.split(" (").next().unwrap_or(tail).trim())?;
        Some((format!("{iso}T{hhmm}"), true))
    }
}

fn resolve_cell_document_urls(
    raw_cell: &str,
    csv_orig_parent: &str,
    lookup: &LinkLookup,
    workspace_root: Option<&Path>,
) -> Option<Vec<String>> {
    let (mut urls, mut seen) = (Vec::new(), HashSet::new());
    for piece in raw_cell.split(',') {
        let item = piece.trim();
        if item.is_empty() {
            continue;
        }
        let target = item
            .rsplit_once('(')
            .and_then(|(_, r)| r.strip_suffix(')'))
            .unwrap_or(item)
            .trim();
        let decoded = decode_url(target).unwrap_or_else(|| target.to_owned());
        let found = extract_trailing_uuid_anywhere(&decoded)
            .and_then(|u| lookup.by_uuid.get(&u).cloned())
            .or_else(|| resolve_archive_link_target(csv_orig_parent, &decoded, lookup))?;
        let url = build_mochi_resource_url(&found, ResourceKind::File, workspace_root);
        if !is_valid_document_reference(&url) {
            return None;
        }
        if seen.insert(url.clone()) {
            urls.push(url);
        }
    }
    (!urls.is_empty()).then_some(urls)
}

fn split_multi_tokens(raw: &str) -> Vec<String> {
    raw.split([',', '，'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn dedup_field_name(base: &str, used: &mut HashSet<String>) -> String {
    let clean = if base.trim().is_empty() {
        "未命名".to_owned()
    } else {
        base.trim().to_owned()
    };
    if used.insert(clean.clone()) {
        return clean;
    }
    for i in 2..10_000 {
        let c = format!("{clean} ({i})");
        if used.insert(c.clone()) {
            return c;
        }
    }
    format!("{clean}_{}", crate::paths::random_base36(4))
}

fn build_companion_md_index(companion_dir: &Path) -> Option<HashMap<String, PathBuf>> {
    let entries = fs::read_dir(companion_dir).ok()?;
    let mut map = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
        {
            if let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) {
                let (clean, _, _) = strip_notion_uuid_stem(&stem, false);
                map.insert(clean.to_lowercase(), path.clone());
                map.insert(sanitize_segment(&clean).to_lowercase(), path);
            }
        }
    }
    (!map.is_empty()).then_some(map)
}

fn lookup_companion_md(index: &HashMap<String, PathBuf>, row_title: &str) -> Option<PathBuf> {
    index
        .get(&row_title.trim().to_lowercase())
        .or_else(|| index.get(&sanitize_segment(row_title).to_lowercase()))
        .cloned()
}

#[cfg(test)]
mod tests;

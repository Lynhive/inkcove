//! 用户显式发起的导入。原始文件和目标位置的既有文件绝不覆盖。
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    ops::Range,
    path::{Path, PathBuf},
};

use anyhow::{bail, Context, Result};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};

mod docx;
mod notion;
mod obsidian;

#[derive(Debug, Default)]
pub struct Report {
    pub imported: Vec<PathBuf>,
    pub resources: usize,
    pub warnings: Vec<String>,
    /// 成功导入且含可运行文档脚本的文件，独立于导入错误。
    pub script_documents: Vec<PathBuf>,
}

/// 每个顶层条目独立导入，避免一个读不了的条目掩盖其余成功的导入。
/// Markdown 按「原始目录」为基准改写。
pub fn copy_paths(sources: &[PathBuf], target: &Path) -> Report {
    let mut report = Report::default();
    let mut seen = HashSet::new();
    let mut assets = HashMap::new();
    for source in sources {
        let result = (|| -> Result<Option<PathBuf>> {
            let source = source
                .canonicalize()
                .with_context(|| format!("无法读取 {}", source.display()))?;
            if !seen.insert(source.clone()) {
                return Ok(None);
            }
            let target = target.canonicalize().context("目标文件夹已不可访问")?;
            if !target.is_dir() {
                bail!("目标必须是文件夹");
            }
            if source.is_dir() && crate::paths::path_is_within(&source, &target) {
                bail!("不能将文件夹复制到自身或其子文件夹");
            }
            let workspace_root = detect_workspace_root(&target);
            let meta = fs::symlink_metadata(&source)?;
            if meta.file_type().is_symlink() {
                bail!("跳过符号链接或目录联接，请直接拖入实际来源");
            }
            if meta.is_file() {
                if is_zip(&source) && crate::transfer::inspect(&source)?.is_none() {
                    let dest = notion::import_zip(
                        &source,
                        &target,
                        workspace_root.as_deref(),
                        &mut report,
                    )?;
                    return Ok(Some(dest));
                }
                if is_docx(&source) {
                    let dest = docx::import_docx_file(&source, &target, &mut report)?;
                    return Ok(Some(dest));
                }
                if is_csv(&source) {
                    let dest =
                        notion::import_csv_file(&source, &target, workspace_root.as_deref())?;
                    return Ok(Some(dest));
                }
            }
            let destination = available_path(&target, &source)?;
            let source_root = source.is_dir().then_some(source.as_path());
            copy_entry(
                &source,
                &destination,
                source_root,
                workspace_root.as_deref(),
                &mut report,
                &mut assets,
            )?;
            Ok(Some(destination))
        })();
        match result {
            Ok(Some(path)) => report.imported.push(path),
            Ok(None) => {}
            Err(error) => report
                .warnings
                .push(format!("{}：{error:#}", source.display())),
        }
    }
    report
}

fn detect_workspace_root(target: &Path) -> Option<PathBuf> {
    target
        .ancestors()
        .find(|ancestor| ancestor.join(".mochi").is_dir())
        .map(Path::to_path_buf)
}

pub fn available_path(target: &Path, source: &Path) -> Result<PathBuf> {
    let name = source.file_name().context("来源没有文件名")?;
    available_path_for_name(target, &name.to_string_lossy(), source.is_dir())
}

pub(super) fn available_path_for_name(
    target: &Path,
    desired_name: &str,
    is_dir: bool,
) -> Result<PathBuf> {
    let first = target.join(desired_name);
    if fs::symlink_metadata(&first).is_err() {
        return Ok(first);
    }
    let path_obj = Path::new(desired_name);
    let (stem, extension) = if is_dir {
        (desired_name.to_owned(), String::new())
    } else {
        (
            path_obj
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| desired_name.to_owned()),
            path_obj
                .extension()
                .map(|ext| format!(".{}", ext.to_string_lossy()))
                .unwrap_or_default(),
        )
    };
    for i in 1..10000 {
        let candidate = target.join(format!("{stem} ({i}){extension}"));
        if fs::symlink_metadata(&candidate).is_err() {
            return Ok(candidate);
        }
    }
    bail!("同名文件过多，请更换目标目录")
}

type Assets = HashMap<(PathBuf, PathBuf), PathBuf>;

fn copy_entry(
    source: &Path,
    destination: &Path,
    source_root: Option<&Path>,
    workspace_root: Option<&Path>,
    report: &mut Report,
    assets: &mut Assets,
) -> Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    let linked = metadata.file_type().is_symlink();
    if linked {
        bail!("跳过符号链接或目录联接，请直接拖入实际来源");
    }
    if metadata.is_dir() {
        fs::create_dir(destination)?;
        // 先复制子资源再改写笔记，这样源目录自带的 `assets`
        // 就不会和导入笔记生成的资源目录撞名。
        let entries = fs::read_dir(source)?.collect::<std::io::Result<Vec<_>>>()?;
        let (notes, rest): (Vec<_>, Vec<_>) = entries
            .into_iter()
            .partition(|e| is_markdown(&e.path()) && e.path().is_file());
        for entry in rest.into_iter().chain(notes) {
            let child_path = entry.path();
            let child_meta = fs::symlink_metadata(&child_path);
            let is_regular_file = child_meta
                .as_ref()
                .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink());
            let child_result = if is_regular_file && is_docx(&child_path) {
                docx::import_docx_file(&child_path, destination, report).map(|_| ())
            } else if is_regular_file && is_csv(&child_path) {
                notion::import_csv_file(&child_path, destination, workspace_root).map(|_| ())
            } else if is_regular_file
                && is_zip(&child_path)
                && matches!(crate::transfer::inspect(&child_path), Ok(None))
            {
                notion::import_zip(&child_path, destination, workspace_root, report).map(|_| ())
            } else {
                copy_entry(
                    &child_path,
                    &destination.join(entry.file_name()),
                    source_root,
                    workspace_root,
                    report,
                    assets,
                )
            };
            if let Err(error) = child_result {
                report
                    .warnings
                    .push(format!("{}：{error:#}", child_path.display()));
            }
        }
    } else if metadata.is_file() {
        if is_markdown(source) {
            let content = fs::read_to_string(source).context("Markdown 不是有效的 UTF-8 文档")?;
            let content = obsidian::normalize_images(&content);
            let content =
                import_references(&content, source, destination, source_root, report, assets);
            write_new(destination, content.as_bytes())?;
        } else {
            copy_new(source, destination)?;
        }
        if crate::script_security::file_contains_script(destination) {
            report.script_documents.push(destination.to_path_buf());
        }
    } else {
        bail!("只能导入普通文件或文件夹");
    }
    Ok(())
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"))
}

fn is_docx(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("docx"))
}

fn is_csv(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
}

fn is_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
}

fn write_new(path: &Path, content: &[u8]) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Err(error) = file.write_all(content) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error.into());
    }
    Ok(())
}

fn copy_new(source: &Path, destination: &Path) -> Result<()> {
    let mut input = fs::File::open(source)?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    if let Err(error) = std::io::copy(&mut input, &mut output) {
        drop(output);
        let _ = fs::remove_file(destination);
        return Err(error.into());
    }
    Ok(())
}

fn is_note_document(path: &Path) -> bool {
    is_markdown(path)
        || path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mc"))
}

fn wikilink_targets_note(path: &Path, source_root: Option<&Path>) -> bool {
    if path.extension().is_none() || is_note_document(path) {
        return true;
    }
    let raw = path.as_os_str();
    for ext in [".md", ".markdown", ".mc"] {
        let mut candidate = raw.to_os_string();
        candidate.push(ext);
        if Path::new(&candidate).is_file() {
            return true;
        }
    }
    let Some(root) = source_root else {
        return false;
    };
    let Some(target_stem) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    tree_contains_note_stem(root, target_stem)
}

fn tree_contains_note_stem(dir: &Path, target_stem: &str) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if tree_contains_note_stem(&path, target_stem) {
                return true;
            }
        } else if meta.is_file()
            && is_note_document(&path)
            && path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|stem| stem.eq_ignore_ascii_case(target_stem))
        {
            return true;
        }
    }
    false
}

fn import_references(
    content: &str,
    source: &Path,
    destination: &Path,
    source_root: Option<&Path>,
    report: &mut Report,
    assets: &mut Assets,
) -> String {
    let mut edits = Vec::new();
    for ParsedReference {
        range,
        url,
        is_wikilink,
    } in collect_references(content)
    {
        let Some((path, suffix)) = local_reference(&url, source.parent().unwrap()) else {
            continue;
        };
        let result = (|| -> Result<String> {
            let path = match path.canonicalize() {
                Ok(canonical) => canonical,
                Err(_) if is_wikilink && wikilink_targets_note(&path, source_root) => {
                    return Ok(url.clone());
                }
                Err(error) => {
                    return Err(error).with_context(|| format!("引用资源不存在：{url}"));
                }
            };
            if !path.is_file() {
                return Ok(url.clone());
            }
            if let Some(root) = source_root {
                if is_note_document(&path) && crate::paths::path_is_within(root, &path) {
                    return Ok(url.clone());
                }
            }
            let directory = destination
                .parent()
                .context("目标文档目录不可用")?
                .join("assets");
            let key = (path.clone(), directory.clone());
            let saved = if let Some(saved) = assets.get(&key) {
                saved.clone()
            } else {
                fs::create_dir_all(&directory)?;
                anyhow::ensure!(
                    crate::paths::path_is_within(
                        &destination.parent().unwrap().canonicalize()?,
                        &directory.canonicalize()?
                    ),
                    "资源目录指向文档目录之外，未写入"
                );
                let extension = path
                    .extension()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let name = format!(
                    "import-{}{}",
                    crate::paths::random_base36(16),
                    if extension.is_empty() {
                        String::new()
                    } else {
                        format!(".{extension}")
                    }
                );
                let saved = directory.join(name);
                copy_new(&path, &saved)?;
                assets.insert(key, saved.clone());
                report.resources += 1;
                saved
            };
            Ok(format!(
                "./assets/{}{suffix}",
                encode_filename(&saved.file_name().unwrap().to_string_lossy())
            ))
        })();
        match result {
            Ok(replacement) if replacement != url => edits.push((range, replacement)),
            Ok(_) => {}
            Err(error) => report
                .warnings
                .push(format!("{}：{error:#}", source.display())),
        }
    }
    edits.sort_by_key(|(range, _)| range.start);
    edits.dedup_by(|a, b| a.0 == b.0);
    let mut result = content.to_owned();
    for (range, replacement) in edits.into_iter().rev() {
        result.replace_range(range, &replacement);
    }
    result
}

fn encode_filename(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn decode_url(value: &str) -> Option<String> {
    let mut decoded = Vec::new();
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                decoded.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(decoded).ok()
}

fn local_reference(value: &str, base: &Path) -> Option<(PathBuf, String)> {
    if value.is_empty() || value.starts_with('#') || value.starts_with("//") {
        return None;
    }
    let split = value.find(['?', '#']).unwrap_or(value.len());
    let (value, suffix) = value.split_at(split);
    if value.to_ascii_lowercase().starts_with("file:") {
        return url::Url::parse(value)
            .ok()?
            .to_file_path()
            .ok()
            .map(|path| (path, suffix.into()));
    }
    // Windows 盘符前缀算本地路径；其他 scheme（http、data、mailto、
    // mochi…）原样保留，不发任何网络请求。
    let drive = value.as_bytes().get(1) == Some(&b':') && value.as_bytes()[0].is_ascii_alphabetic();
    if value.contains(':') && !drive {
        return None;
    }
    let path = PathBuf::from(crate::paths::to_forward_slashes(&decode_url(value)?));
    Some((
        if path.is_absolute() {
            path
        } else {
            base.join(path)
        },
        suffix.into(),
    ))
}

struct ParsedReference {
    range: Range<usize>,
    url: String,
    is_wikilink: bool,
}

fn references(content: &str) -> Vec<(Range<usize>, String)> {
    collect_references(content)
        .into_iter()
        .map(|reference| (reference.range, reference.url))
        .collect()
}

/// 用解析器给出的 span，行内/围栏代码里的示例永远不会被改写。
/// 原始 Markdown 的其余部分逐字节保留，CRLF 也不例外。
fn collect_references(content: &str) -> Vec<ParsedReference> {
    let parser = Parser::new_ext(content, Options::all());
    let mut refs = Vec::new();
    for (_, definition) in parser.reference_definitions().iter() {
        let raw = &content[definition.span.clone()];
        if let Some(start) = raw.find("]:") {
            if let Some(range) = destination_range(raw, start + 2) {
                refs.push(ParsedReference {
                    range: range.start + definition.span.start..range.end + definition.span.start,
                    url: definition.dest.to_string(),
                    is_wikilink: false,
                });
            }
        }
    }
    for (event, span) in parser.into_offset_iter() {
        match event {
            Event::Start(
                Tag::Image {
                    link_type,
                    dest_url,
                    ..
                }
                | Tag::Link {
                    link_type,
                    dest_url,
                    ..
                },
            ) => {
                let raw = &content[span.clone()];
                let range = match link_type {
                    LinkType::Inline => inline_destination(raw),
                    LinkType::WikiLink { .. } => raw.find("[[").map(|start| {
                        let start = start + 2;
                        let end = raw[start..]
                            .find(['|', ']'])
                            .map_or(raw.len(), |n| start + n);
                        start..end
                    }),
                    _ => None,
                };
                if let Some(range) = range {
                    refs.push(ParsedReference {
                        range: range.start + span.start..range.end + span.start,
                        url: dest_url.to_string(),
                        is_wikilink: matches!(link_type, LinkType::WikiLink { .. }),
                    });
                }
            }
            Event::Html(_) | Event::InlineHtml(_) => {
                // 处理 HTML 的 image/audio/video 与附件属性；只扫真正的标签，
                // 不碰周围文本和注释。
                static TAGS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                    regex::Regex::new(r#"(?is)<(?:img|audio|video|source|a|object)\b[^>]*>"#)
                        .unwrap()
                });
                static ATTRS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                    regex::Regex::new(
                        r#"(?i)\s(?:src|href|poster|data)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#,
                    )
                    .unwrap()
                });
                if content[span.clone()].trim_start().starts_with("<!--") {
                    continue;
                }
                for tag in TAGS.find_iter(&content[span.clone()]) {
                    for captures in ATTRS.captures_iter(tag.as_str()) {
                        if let Some(value) = captures
                            .get(1)
                            .or_else(|| captures.get(2))
                            .or_else(|| captures.get(3))
                        {
                            let start = span.start + tag.start() + value.start();
                            refs.push(ParsedReference {
                                range: start..start + value.len(),
                                url: value.as_str().replace("&amp;", "&").replace("&quot;", "\""),
                                is_wikilink: false,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    refs
}

fn inline_destination(raw: &str) -> Option<Range<usize>> {
    // 找到外层标签的收括号（标签里可以再嵌一张图）。
    let bytes = raw.as_bytes();
    let mut depth = 0;
    let mut i = usize::from(bytes.first() == Some(&b'!'));
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 && bytes.get(i + 1) == Some(&b'(') {
                    return destination_range(raw, i + 2);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn destination_range(raw: &str, mut start: usize) -> Option<Range<usize>> {
    let bytes = raw.as_bytes();
    while bytes.get(start).is_some_and(u8::is_ascii_whitespace) {
        start += 1;
    }
    let angle = bytes.get(start) == Some(&b'<');
    if angle {
        start += 1;
    }
    let mut end = start;
    let mut depth = 0;
    while end < bytes.len() {
        match bytes[end] {
            b'\\' => {
                end += 2;
                continue;
            }
            b'>' if angle => break,
            b'(' if !angle => depth += 1,
            b')' if !angle && depth == 0 => break,
            b')' if !angle => depth -= 1,
            b if !angle && b.is_ascii_whitespace() => break,
            _ => {}
        }
        end += 1;
    }
    (end > start && end <= raw.len()).then_some(start..end)
}

#[cfg(test)]
mod tests;

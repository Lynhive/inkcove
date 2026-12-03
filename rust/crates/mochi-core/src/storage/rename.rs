//! 文件改名时一起移动伴生数据与笔记本地图片资产；预检冲突，失败时回滚已完成的移动。
use crate::paths::normalize_lexical_path;

use anyhow::{bail, Context, Result};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Windows 下同一父目录内仅改变文件名大小写的重命名（`source` 与 `target` 指向同一文件实体）。
pub fn is_case_only_rename(source: &Path, target: &Path) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let (Some(src_parent), Some(dst_parent)) = (source.parent(), target.parent()) else {
        return false;
    };
    let (Some(src_name), Some(dst_name)) = (source.file_name(), target.file_name()) else {
        return false;
    };
    src_name != dst_name
        && crate::paths::paths_equal(src_parent, dst_parent)
        && crate::paths::component_key(src_name) == crate::paths::component_key(dst_name)
}

pub fn with_companions(from: &Path, to: &Path) -> Result<()> {
    with_companions_and_source(from, to, None).map(|_| ())
}

/// 移动文件及其伴生文件/本地 `./assets/` 插图。
/// 若调用方传入打开标签页中的未保存缓冲区文本 `live_source_override`，
/// 会一并识别其中刚粘贴尚未落盘保存的 `./assets/` 图片引用，并在相对路径需要改写时返回更新后的文本。
pub fn with_companions_and_source(
    from: &Path,
    to: &Path,
    live_source_override: Option<&str>,
) -> Result<Option<String>> {
    if from == to {
        return Ok(None);
    }
    let mut pairs = vec![(from.to_path_buf(), to.to_path_buf())];
    let mut rewrites = Vec::new();
    let mut asset_copies: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut redundant_assets_to_remove: Vec<PathBuf> = Vec::new();
    let mut old_assets_dir_cleanup: Option<PathBuf> = None;
    let mut updated_live_source: Option<String> = None;

    if from.is_file() {
        let old = from.to_string_lossy();
        let new = to.to_string_lossy();
        let old_comment = PathBuf::from(crate::sidecars::comment_sidecar_path(&old));
        let new_comment = PathBuf::from(crate::sidecars::comment_sidecar_path(&new));
        if old_comment.is_file() {
            let original = std::fs::read(&old_comment)?;
            let mut value: serde_json::Value =
                serde_json::from_slice(&original).context("批注文件损坏，未进行重命名")?;
            let object = value
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("批注文件不是 JSON 对象"))?;
            object.insert("sourcePath".into(), new.to_string().into());
            object.insert("updatedAt".into(), crate::jstime::now().into());
            let old_assets =
                crate::paths::to_forward_slashes(&crate::sidecars::comment_assets_dir(&old));
            let new_assets =
                crate::paths::to_forward_slashes(&crate::sidecars::comment_assets_dir(&new));
            if let Some(items) = object
                .get_mut("comments")
                .and_then(serde_json::Value::as_array_mut)
            {
                for item in items {
                    if let Some(attachments) = item
                        .get_mut("attachments")
                        .and_then(serde_json::Value::as_array_mut)
                    {
                        for attachment in attachments {
                            if let Some(path) =
                                attachment.get("path").and_then(serde_json::Value::as_str)
                            {
                                let normalized = crate::paths::to_forward_slashes(path);
                                if let Some(rest) =
                                    normalized.strip_prefix(&(old_assets.clone() + "/"))
                                {
                                    attachment["path"] = format!("{new_assets}/{rest}").into();
                                }
                            }
                        }
                    }
                }
            }
            rewrites.push((
                old_comment.clone(),
                new_comment.clone(),
                original,
                format!("{}\n", crate::json2::serialize(&value)?),
            ));
            if old_comment != new_comment {
                pairs.push((old_comment, new_comment));
            }
        }
        let old_outline = PathBuf::from(crate::sidecars::outline_color_sidecar_path(&old));
        let new_outline = PathBuf::from(crate::sidecars::outline_color_sidecar_path(&new));
        match std::fs::metadata(&old_outline) {
            Ok(metadata) => {
                if !metadata.is_file() {
                    bail!("大纲颜色路径不是文件：{}", old_outline.display());
                }
                let original = std::fs::read(&old_outline)?;
                let mut value: serde_json::Value =
                    serde_json::from_slice(&original).context("大纲颜色文件损坏，未进行重命名")?;
                let object = value
                    .as_object_mut()
                    .ok_or_else(|| anyhow::anyhow!("大纲颜色文件不是 JSON 对象"))?;
                object.insert("sourcePath".into(), new.to_string().into());
                rewrites.push((
                    old_outline.clone(),
                    new_outline.clone(),
                    original,
                    format!("{}\n", crate::json2::serialize(&value)?),
                ));
                if old_outline != new_outline {
                    pairs.push((old_outline, new_outline));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("无法读取大纲颜色文件，未进行重命名"),
        }
        for (old, new) in [
            (
                format!("{old}.blocks-backup"),
                format!("{new}.blocks-backup"),
            ),
            (
                format!("{old}.blocks-restore-backup"),
                format!("{new}.blocks-restore-backup"),
            ),
            (
                crate::sidecars::comment_assets_dir(&old),
                crate::sidecars::comment_assets_dir(&new),
            ),
            (
                crate::sidecars::annotation_sidecar_path(&old),
                crate::sidecars::annotation_sidecar_path(&new),
            ),
            (
                crate::sub_documents::sidecar_path(&old),
                crate::sub_documents::sidecar_path(&new),
            ),
        ] {
            let old = PathBuf::from(old);
            let new = PathBuf::from(new);
            if old.exists() && old != new {
                pairs.push((old, new));
            }
        }

        // 跨文件夹移动 Markdown / MC 笔记时，一并迁移 `./assets/` 插图并重写其他本地相对图片路径
        if is_note_file(from) {
            if let (Some(old_parent), Some(new_parent)) = (from.parent(), to.parent()) {
                if normalize_lexical_path(old_parent) != normalize_lexical_path(new_parent) {
                    let disk_bytes = std::fs::read(from)?;
                    let disk_text = std::str::from_utf8(&disk_bytes).ok().map(ToOwned::to_owned);
                    let plan = plan_note_image_relocation(
                        from,
                        old_parent,
                        new_parent,
                        disk_text.as_deref(),
                        live_source_override,
                    )?;
                    old_assets_dir_cleanup = Some(old_parent.join("assets"));
                    for mv in plan.moves {
                        if !pairs.iter().any(|(s, _)| s == &mv.0) {
                            pairs.push(mv);
                        }
                    }
                    asset_copies = plan.copies;
                    redundant_assets_to_remove = plan.redundant_sources;
                    if let (Some(orig_str), Some(rewritten_disk)) = (disk_text, plan.rewritten_disk)
                    {
                        if rewritten_disk != orig_str {
                            rewrites.push((
                                from.to_path_buf(),
                                to.to_path_buf(),
                                disk_bytes,
                                rewritten_disk,
                            ));
                        }
                    }
                    updated_live_source = plan.rewritten_live;
                }
            }
        }
    }

    for (source, target) in &pairs {
        if target.exists() && !is_case_only_rename(source, target) {
            bail!("目标已存在，未覆盖：{}", target.display())
        }
    }
    for (_, target) in &asset_copies {
        if target.exists() {
            bail!("目标已存在，未覆盖：{}", target.display())
        }
    }

    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut copied: Vec<PathBuf> = Vec::new();
    let mut rewritten = 0;
    let result = (|| -> Result<()> {
        for (source, target) in &pairs {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::rename(source, target)
                .with_context(|| format!("无法移动 {}", source.display()))?;
            moved.push((source.clone(), target.clone()));
        }
        for (source, target) in &asset_copies {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(source, target)
                .with_context(|| format!("无法复制图片资产 {}", source.display()))?;
            copied.push(target.clone());
        }
        for (_, target, _, updated) in &rewrites {
            crate::files::FileService::new().write_file_safe(target, updated)?;
            rewritten += 1;
        }
        Ok(())
    })();

    if let Err(error) = result {
        let mut failures = Vec::new();
        for target in copied.iter().rev() {
            let _ = std::fs::remove_file(target);
        }
        for (source, target) in moved.iter().rev() {
            if let Err(e) = std::fs::rename(target, source) {
                failures.push(format!("{}：{e}", target.display()));
            }
        }
        for (source, _, original, _) in rewrites.iter().take(rewritten) {
            if source.exists() {
                if let Err(e) = crate::files::FileService::new().write_bytes_safe(source, original)
                {
                    failures.push(e.to_string());
                }
            }
        }
        if failures.is_empty() {
            return Err(error);
        }
        bail!("{error}；部分回滚失败，请检查：{}", failures.join("；"))
    }

    for stale in redundant_assets_to_remove {
        let _ = std::fs::remove_file(stale);
    }
    if let Some(assets_dir) = old_assets_dir_cleanup {
        remove_dir_if_empty(&assets_dir);
    }

    Ok(updated_live_source)
}

#[derive(Default)]
struct NoteImagePlan {
    moves: Vec<(PathBuf, PathBuf)>,
    copies: Vec<(PathBuf, PathBuf)>,
    redundant_sources: Vec<PathBuf>,
    rewritten_disk: Option<String>,
    rewritten_live: Option<String>,
}

#[derive(Clone, Debug)]
struct ImageRefSpan {
    range: Range<usize>,
    raw_target: String,
    angle_bracketed: bool,
}

fn is_note_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("mc"))
}

fn plan_note_image_relocation(
    moving_note: &Path,
    old_parent: &Path,
    new_parent: &Path,
    disk_source: Option<&str>,
    live_source: Option<&str>,
) -> Result<NoteImagePlan> {
    let disk_spans = disk_source.map(scan_local_image_spans).unwrap_or_default();
    let live_spans = live_source.map(scan_local_image_spans).unwrap_or_default();
    if disk_spans.is_empty() && live_spans.is_empty() {
        return Ok(NoteImagePlan::default());
    }

    let old_parent_norm = normalize_lexical_path(old_parent);
    let new_parent_norm = normalize_lexical_path(new_parent);
    let old_assets_dir = old_parent_norm.join("assets");
    let new_assets_dir = new_parent_norm.join("assets");

    let mut target_mapping: HashMap<String, String> = HashMap::new();
    let mut planned_sources: HashSet<PathBuf> = HashSet::new();
    let mut reserved_targets: HashSet<PathBuf> = HashSet::new();
    let mut plan = NoteImagePlan::default();
    let mut sibling_texts_cache: Option<Vec<String>> = None;

    for span in disk_spans.iter().chain(live_spans.iter()) {
        if target_mapping.contains_key(&span.raw_target) {
            continue;
        }
        let (path_part, suffix) = split_query_or_fragment(&span.raw_target);
        let decoded = percent_decode_path(path_part);
        let old_asset = normalize_lexical_path(&old_parent_norm.join(&decoded));
        if !old_asset.is_file() {
            continue;
        }

        if let Ok(rel_in_assets) = old_asset.strip_prefix(&old_assets_dir) {
            let desired = new_assets_dir.join(rel_in_assets);
            let shared_by_sibling = is_asset_shared_by_siblings(
                old_parent,
                moving_note,
                rel_in_assets,
                &mut sibling_texts_cache,
            );

            let final_target = if planned_sources.contains(&old_asset) {
                plan.moves
                    .iter()
                    .chain(plan.copies.iter())
                    .find(|(src, _)| src == &old_asset)
                    .map(|(_, dst)| dst.clone())
                    .unwrap_or(desired)
            } else if desired.exists() {
                let same_bytes = std::fs::read(&desired)
                    .ok()
                    .zip(std::fs::read(&old_asset).ok())
                    .is_some_and(|(a, b)| a == b);
                if same_bytes && !reserved_targets.contains(&desired) {
                    planned_sources.insert(old_asset.clone());
                    if !shared_by_sibling {
                        plan.redundant_sources.push(old_asset.clone());
                    }
                    desired
                } else {
                    let unique = unique_asset_destination(&desired, &reserved_targets);
                    planned_sources.insert(old_asset.clone());
                    reserved_targets.insert(unique.clone());
                    if shared_by_sibling {
                        plan.copies.push((old_asset.clone(), unique.clone()));
                    } else {
                        plan.moves.push((old_asset.clone(), unique.clone()));
                    }
                    unique
                }
            } else if reserved_targets.contains(&desired) {
                let unique = unique_asset_destination(&desired, &reserved_targets);
                planned_sources.insert(old_asset.clone());
                reserved_targets.insert(unique.clone());
                if shared_by_sibling {
                    plan.copies.push((old_asset.clone(), unique.clone()));
                } else {
                    plan.moves.push((old_asset.clone(), unique.clone()));
                }
                unique
            } else {
                planned_sources.insert(old_asset.clone());
                reserved_targets.insert(desired.clone());
                if shared_by_sibling {
                    plan.copies.push((old_asset.clone(), desired.clone()));
                } else {
                    plan.moves.push((old_asset.clone(), desired.clone()));
                }
                desired
            };

            let new_rel_in_assets = crate::paths::forward_slash_path(
                final_target
                    .strip_prefix(&new_assets_dir)
                    .unwrap_or(rel_in_assets),
            );
            // 若原路径本来就是 `./assets/<同名>` 或 `assets/<同名>` 且未发生重名改名，无需改动正文
            let resolves_naturally =
                normalize_lexical_path(&new_parent_norm.join(&decoded)) == final_target;
            if !resolves_naturally {
                let formatted_rel = format_relative_target(
                    &format!("./assets/{new_rel_in_assets}"),
                    span.angle_bracketed,
                    path_part.contains("%20"),
                );
                target_mapping.insert(span.raw_target.clone(), format!("{formatted_rel}{suffix}"));
            }
        } else {
            // 位于 `./assets/` 之外的本地相对图片（如 `../shared/diagram.png`）：重写相对路径
            if let Some(rel) = relative_path_between(&new_parent_norm, &old_asset) {
                let formatted_rel =
                    format_relative_target(&rel, span.angle_bracketed, path_part.contains("%20"));
                let replacement = format!("{formatted_rel}{suffix}");
                if replacement != span.raw_target {
                    target_mapping.insert(span.raw_target.clone(), replacement);
                }
            }
        }
    }

    if !target_mapping.is_empty() {
        if let Some(disk) = disk_source {
            let updated = apply_span_replacements(disk, &disk_spans, &target_mapping);
            if updated != disk {
                plan.rewritten_disk = Some(updated);
            }
        }
        if let Some(live) = live_source {
            let updated = apply_span_replacements(live, &live_spans, &target_mapping);
            if updated != live {
                plan.rewritten_live = Some(updated);
            }
        }
    }

    Ok(plan)
}

fn apply_span_replacements(
    source: &str,
    spans: &[ImageRefSpan],
    mapping: &HashMap<String, String>,
) -> String {
    let mut edits: Vec<(Range<usize>, &str)> = spans
        .iter()
        .filter_map(|s| {
            mapping
                .get(&s.raw_target)
                .map(|rep| (s.range.clone(), rep.as_str()))
        })
        .collect();
    if edits.is_empty() {
        return source.to_owned();
    }
    edits.sort_by_key(|(r, _)| r.start);
    let mut out = String::with_capacity(source.len() + 32);
    let mut cursor = 0usize;
    for (range, rep) in edits {
        if range.start < cursor || range.end > source.len() {
            continue;
        }
        out.push_str(&source[cursor..range.start]);
        out.push_str(rep);
        cursor = range.end;
    }
    out.push_str(&source[cursor..]);
    out
}

fn scan_local_image_spans(source: &str) -> Vec<ImageRefSpan> {
    let masked = mask_code_regions(source);
    let bytes = masked.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        // 1. Markdown 图片 `![alt](target)`
        if bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[') {
            if let Some((span, next_i)) = parse_markdown_image_at(source, &masked, i) {
                if is_local_relative_asset_target(&span.raw_target) {
                    out.push(span);
                }
                i = next_i;
                continue;
            }
        }
        // 2. HTML `<img ... src="..." ...>`
        if bytes[i] == b'<'
            && masked
                .get(i + 1..i + 4)
                .is_some_and(|tag| tag.eq_ignore_ascii_case("img"))
            && bytes
                .get(i + 4)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'/')
        {
            if let Some((span, next_i)) = parse_html_img_at(source, &masked, i) {
                if is_local_relative_asset_target(&span.raw_target) {
                    out.push(span);
                }
                i = next_i;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn mask_code_regions(source: &str) -> String {
    let mut masked = source.as_bytes().to_vec();
    let Ok(code_re) = regex::Regex::new(r"(?s)```.*?```|~~~.*?~~~|`[^`\r\n]*`") else {
        return source.to_owned();
    };
    for m in code_re.find_iter(source) {
        for b in &mut masked[m.range()] {
            if *b != b'\n' && *b != b'\r' {
                *b = b' ';
            }
        }
    }
    String::from_utf8(masked).unwrap_or_else(|_| source.to_owned())
}

fn parse_markdown_image_at(
    original: &str,
    masked: &str,
    bang_pos: usize,
) -> Option<(ImageRefSpan, usize)> {
    let bytes = masked.as_bytes();
    let mut depth = 1usize;
    let mut pos = bang_pos + 2;
    while pos < bytes.len() && depth > 0 {
        match bytes[pos] {
            b'\\' => pos += 2,
            b'[' => {
                depth += 1;
                pos += 1;
            }
            b']' => {
                depth -= 1;
                pos += 1;
            }
            b'\n' => return None,
            _ => pos += 1,
        }
    }
    if depth != 0 || bytes.get(pos) != Some(&b'(') {
        return None;
    }
    let open_paren = pos;
    let mut cursor = open_paren + 1;
    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
        cursor += 1;
    }
    if cursor >= bytes.len() {
        return None;
    }
    if bytes[cursor] == b'<' {
        let start = cursor + 1;
        let mut end = start;
        while end < bytes.len() && bytes[end] != b'>' && bytes[end] != b'\n' {
            end += 1;
        }
        if bytes.get(end) != Some(&b'>') {
            return None;
        }
        let mut close = end + 1;
        while close < bytes.len() && bytes[close] != b')' && bytes[close] != b'\n' {
            close += 1;
        }
        if bytes.get(close) != Some(&b')') {
            return None;
        }
        let raw_target = original.get(start..end)?.trim().to_owned();
        return Some((
            ImageRefSpan {
                range: start..end,
                raw_target,
                angle_bracketed: true,
            },
            close + 1,
        ));
    }

    let start = cursor;
    let mut paren_depth = 0usize;
    while cursor < bytes.len() {
        let b = bytes[cursor];
        if b == b'\n' || b == b'\r' {
            return None;
        }
        if b == b'\\' {
            cursor += 2;
            continue;
        }
        if b == b'(' {
            paren_depth += 1;
            cursor += 1;
            continue;
        }
        if b == b')' {
            if paren_depth == 0 {
                break;
            }
            paren_depth -= 1;
            cursor += 1;
            continue;
        }
        if paren_depth == 0 && matches!(b, b' ' | b'\t') {
            break;
        }
        cursor += 1;
    }
    let target_end = cursor;
    let mut close = cursor;
    while close < bytes.len() && bytes[close] != b')' {
        if bytes[close] == b'\n' {
            return None;
        }
        close += 1;
    }
    if bytes.get(close) != Some(&b')') || target_end <= start {
        return None;
    }
    let raw_target = original.get(start..target_end)?.trim().to_owned();
    Some((
        ImageRefSpan {
            range: start..target_end,
            raw_target,
            angle_bracketed: false,
        },
        close + 1,
    ))
}

fn parse_html_img_at(original: &str, masked: &str, lt_pos: usize) -> Option<(ImageRefSpan, usize)> {
    let rest = masked.get(lt_pos..)?;
    let close_rel = rest.find('>')?;
    let tag_end = lt_pos + close_rel + 1;
    let tag = &original[lt_pos..tag_end];
    let attr_re =
        regex::Regex::new(r#"(?i)\bsrc\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>"']+))"#).ok()?;
    let caps = attr_re.captures(tag)?;
    let matched = caps
        .get(1)
        .or_else(|| caps.get(2))
        .or_else(|| caps.get(3))?;
    let range = (lt_pos + matched.start())..(lt_pos + matched.end());
    Some((
        ImageRefSpan {
            range,
            raw_target: matched.as_str().trim().to_owned(),
            angle_bracketed: true,
        },
        tag_end,
    ))
}

fn is_local_relative_asset_target(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty()
        || t.starts_with('#')
        || t.starts_with('/')
        || t.starts_with('\\')
        || (t.len() >= 2 && t.as_bytes()[0].is_ascii_alphabetic() && t.as_bytes()[1] == b':')
    {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    for scheme in [
        "http://",
        "https://",
        "data:",
        "inkcove://",
        "file://",
        "mailto:",
        "blob:",
        "javascript:",
    ] {
        if lower.starts_with(scheme) {
            return false;
        }
    }
    true
}

fn split_query_or_fragment(raw: &str) -> (&str, &str) {
    match raw.find(['?', '#']) {
        Some(idx) => (&raw[..idx], &raw[idx..]),
        None => (raw, ""),
    }
}

fn percent_decode_path(input: &str) -> String {
    crate::mochi_url::percent_decode(input)
}

fn relative_path_between(base_dir: &Path, target_file: &Path) -> Option<String> {
    let base_comps: Vec<_> = base_dir.components().collect();
    let target_comps: Vec<_> = target_file.components().collect();
    if base_comps.first() != target_comps.first() {
        return None;
    }
    let common = base_comps
        .iter()
        .zip(target_comps.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts = Vec::new();
    for _ in common..base_comps.len() {
        parts.push("..".to_owned());
    }
    for comp in &target_comps[common..] {
        parts.push(comp.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join("/");
    if joined.starts_with("../") || joined.starts_with("./") {
        Some(joined)
    } else {
        Some(format!("./{joined}"))
    }
}

fn format_relative_target(rel: &str, angle_bracketed: bool, encode_spaces: bool) -> String {
    if !angle_bracketed && (encode_spaces || rel.contains(' ')) {
        rel.replace(' ', "%20")
    } else {
        rel.to_owned()
    }
}

fn unique_asset_destination(desired: &Path, reserved: &HashSet<PathBuf>) -> PathBuf {
    let parent = desired.parent().unwrap_or_else(|| Path::new("."));
    let stem = desired
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "asset".into());
    let ext = desired
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for n in 1..10_000usize {
        let candidate = parent.join(format!("{stem}-{n}{ext}"));
        if !candidate.exists() && !reserved.contains(&candidate) {
            return candidate;
        }
    }
    parent.join(format!("{stem}-{}{ext}", crate::paths::random_base36(6)))
}

fn is_asset_shared_by_siblings(
    old_parent: &Path,
    moving_note: &Path,
    rel_in_assets: &Path,
    cache: &mut Option<Vec<String>>,
) -> bool {
    let texts = cache.get_or_insert_with(|| {
        let mut list = Vec::new();
        if let Ok(entries) = std::fs::read_dir(old_parent) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path == moving_note || !is_note_file(&path) {
                    continue;
                }
                if let Ok(text) = std::fs::read_to_string(&path) {
                    list.push(text);
                }
            }
        }
        list
    });
    let needle = crate::paths::forward_slash_path(rel_in_assets);
    let encoded = needle.replace(' ', "%20");
    texts
        .iter()
        .any(|text| text.contains(&needle) || text.contains(&encoded))
}

fn remove_dir_if_empty(dir: &Path) {
    if let Ok(mut entries) = std::fs::read_dir(dir) {
        if entries.next().is_none() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_block_backup_follows_document_rename_and_format_upgrade() {
        let root = crate::test_support::TempWorkspace::new("mochi-block-rename-");
        let from = root.join("old.md");
        let to = root.join("new.mc");
        std::fs::write(&from, "旧版转换后的正文\n").unwrap();
        std::fs::write(
            crate::document_blocks::conversion_backup_path(&from),
            "恢复原文\n",
        )
        .unwrap();
        with_companions(&from, &to).unwrap();
        assert!(!crate::document_blocks::conversion_backup_path(&from).exists());
        assert!(crate::document_blocks::conversion_backup_path(&to).exists());
        assert_eq!(
            crate::document_blocks::restore_file(&to, "旧版转换后的正文\n")
                .unwrap()
                .source,
            "恢复原文\n"
        );
        let resolved = root.canonicalize().unwrap();
        assert!(resolved.starts_with(std::env::temp_dir().canonicalize().unwrap()));
        assert!(resolved
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("mochi-block-rename-"));
    }

    #[test]
    #[cfg(windows)]
    fn locked_companion_rolls_back_the_main_file_move() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = crate::test_support::TempWorkspace::new("mochi-rename-locked-");
        let from = root.join("old.pdf");
        let to = root.join("new.pdf");
        std::fs::write(&from, b"original").unwrap();
        let side = PathBuf::from(crate::sidecars::annotation_sidecar_path(
            &from.to_string_lossy(),
        ));
        std::fs::create_dir_all(side.parent().unwrap()).unwrap();
        std::fs::write(&side, b"annotations").unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&side)
            .unwrap();
        assert!(with_companions(&from, &to).is_err());
        assert_eq!(std::fs::read(&from).unwrap(), b"original");
        assert!(!to.exists());
        drop(lock);
    }

    #[test]
    fn moves_comments_assets_and_preserves_markdown_bytes() {
        let root = crate::test_support::TempWorkspace::new("mochi-rename-");
        let from = root.join("旧.md");
        let to = root.join("新.md");
        let body = b"# note\r\n\r\n**body**";
        std::fs::write(&from, body).unwrap();
        let assets = crate::sidecars::comment_assets_dir(&from.to_string_lossy());
        std::fs::create_dir_all(&assets).unwrap();
        let attachment = Path::new(&assets).join("file.txt");
        std::fs::write(&attachment, b"attachment").unwrap();
        let comment = crate::sidecars::comment_sidecar_path(&from.to_string_lossy());
        std::fs::write(
            &comment,
            serde_json::json!({"sourcePath":from,"custom":7,"comments":[{"attachments":[{"path":attachment}]}]})
                .to_string(),
        )
        .unwrap();
        with_companions(&from, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), body);
        assert!(!from.exists());
        let moved =
            std::fs::read_to_string(crate::sidecars::comment_sidecar_path(&to.to_string_lossy()))
                .unwrap();
        let value: serde_json::Value = serde_json::from_str(&moved).unwrap();
        assert_eq!(value["custom"], 7);
        assert!(Path::new(
            value["comments"][0]["attachments"][0]["path"]
                .as_str()
                .unwrap()
        )
        .is_file());
        assert!(moved.ends_with('\n'));
    }

    #[test]
    fn companion_collision_is_checked_before_moving_source() {
        let root = crate::test_support::TempWorkspace::new("mochi-rename-conflict-");
        let from = root.join("old.pdf");
        let to = root.join("new.pdf");
        std::fs::write(&from, b"pdf").unwrap();
        let old = PathBuf::from(crate::sidecars::annotation_sidecar_path(
            &from.to_string_lossy(),
        ));
        let new = PathBuf::from(crate::sidecars::annotation_sidecar_path(
            &to.to_string_lossy(),
        ));
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(old, b"old").unwrap();
        std::fs::write(&new, b"existing").unwrap();
        assert!(with_companions(&from, &to).is_err());
        assert!(from.exists());
        assert!(!to.exists());
        assert_eq!(std::fs::read(new).unwrap(), b"existing");
    }

    #[test]
    fn moving_note_across_folders_migrates_local_assets_and_rewrites_external_relative_images() {
        let root = crate::test_support::TempWorkspace::new("mochi-rename-note-images-");
        let inbox = root.join("收件箱");
        let inbox_assets = inbox.join("assets");
        let shared_dir = root.join("共享图库");
        let target_dir = root.join("项目").join("2026");
        std::fs::create_dir_all(&inbox_assets).unwrap();
        std::fs::create_dir_all(&shared_dir).unwrap();

        std::fs::write(inbox_assets.join("shot1.png"), b"png-exclusive").unwrap();
        std::fs::write(inbox_assets.join("resized.png"), b"png-resized").unwrap();
        std::fs::write(inbox_assets.join("shared.png"), b"png-shared").unwrap();
        std::fs::write(shared_dir.join("arch.png"), b"png-arch").unwrap();

        // 同目录另一篇笔记也引用了 shared.png，移动草稿时必须保留原图并复制一份到目标目录
        std::fs::write(inbox.join("保留笔记.md"), "![共用](./assets/shared.png)\n").unwrap();

        let draft = inbox.join("草稿.md");
        let content = "\
# 架构草稿

![截图](./assets/shot1.png)
<img src=\"./assets/resized.png\" alt=\"缩放\" width=\"50%\">
![共用图](./assets/shared.png)
![全局架构](../共享图库/arch.png)

```markdown
![代码块示例不迁移](./assets/not_real.png)
```
";
        std::fs::write(&draft, content).unwrap();

        let dest = target_dir.join("架构.md");
        with_companions(&draft, &dest).unwrap();

        // 独占图片已迁入 项目/2026/assets/，旧目录不再残留
        assert!(!inbox_assets.join("shot1.png").exists());
        assert!(!inbox_assets.join("resized.png").exists());
        assert_eq!(
            std::fs::read(target_dir.join("assets/shot1.png")).unwrap(),
            b"png-exclusive"
        );
        assert_eq!(
            std::fs::read(target_dir.join("assets/resized.png")).unwrap(),
            b"png-resized"
        );

        // 被同目录其他笔记共用的图片在两边都完好可读
        assert_eq!(
            std::fs::read(inbox_assets.join("shared.png")).unwrap(),
            b"png-shared"
        );
        assert_eq!(
            std::fs::read(target_dir.join("assets/shared.png")).unwrap(),
            b"png-shared"
        );

        // 外部相对路径 `../共享图库/arch.png` 自动改写为 `../../共享图库/arch.png`
        let moved_md = std::fs::read_to_string(&dest).unwrap();
        assert!(moved_md.contains("![全局架构](../../共享图库/arch.png)"));
        assert!(
            target_dir
                .join("../../共享图库/arch.png")
                .canonicalize()
                .is_ok(),
            "rewritten relative path must resolve to arch.png: {moved_md}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn case_only_rename_succeeds_with_companions() {
        let root = crate::test_support::TempWorkspace::new("mochi-rename-case-");
        let from = root.join("readme.md");
        let to = root.join("README.md");
        std::fs::write(&from, "# hello\n").unwrap();
        let old_backup = PathBuf::from(format!("{}.blocks-backup", from.to_string_lossy()));
        std::fs::write(&old_backup, "backup").unwrap();

        assert!(is_case_only_rename(&from, &to));
        with_companions(&from, &to).unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "# hello\n");
        let new_backup = PathBuf::from(format!("{}.blocks-backup", to.to_string_lossy()));
        assert_eq!(std::fs::read_to_string(&new_backup).unwrap(), "backup");
    }
}

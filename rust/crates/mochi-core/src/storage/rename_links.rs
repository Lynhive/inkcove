//! 对齐 Electron computeRenamedTarget / rewriteLinkOccurrences；只替换链接目标字节区间。
use crate::paths::normalize_lexical_path as clean_path;
use crate::paths::path_component_eq as comp_eq;

use crate::metadata_index::NoteLink;
use std::{
    collections::HashSet,
    ops::Range,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug)]
pub struct Edit {
    pub range: Range<usize>,
    pub replacement: String,
}

pub fn renamed_target(raw: &str, path: &Path) -> String {
    let (base, fragment) = raw
        .find('#')
        .map(|i| (&raw[..i], &raw[i..]))
        .unwrap_or((raw, ""));
    let normalized = crate::paths::to_forward_slashes(base);
    let cut = normalized.rfind('/').map(|i| i + 1).unwrap_or(0);
    let name = &normalized[cut..];
    let title = path.file_stem().unwrap_or_default().to_string_lossy();
    let keeps_extension = name.rsplit_once('.').is_some_and(|(_, e)| !e.is_empty());
    let ext = if keeps_extension {
        path.extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default()
    } else {
        String::new()
    };
    format!("{}{title}{ext}{fragment}", &normalized[..cut])
}

fn target_key(raw: &str) -> String {
    crate::note_parser::object_link_target_key(raw)
        .unwrap_or_else(|| crate::note_parser::normalize_link_target_exact(raw))
}

fn relative_posix_path(from_dir: &Path, to_path: &Path) -> Option<String> {
    let from_comps: Vec<Component<'_>> = from_dir.components().collect();
    let to_comps: Vec<Component<'_>> = to_path.components().collect();

    let from_anchor_len = from_comps
        .iter()
        .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
        .count();
    let to_anchor_len = to_comps
        .iter()
        .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
        .count();
    if from_anchor_len != to_anchor_len {
        return None;
    }
    for i in 0..from_anchor_len {
        if !comp_eq(from_comps[i], to_comps[i]) {
            return None;
        }
    }

    let mut common = from_anchor_len;
    while common < from_comps.len()
        && common < to_comps.len()
        && comp_eq(from_comps[common], to_comps[common])
    {
        common += 1;
    }

    let mut parts: Vec<String> = Vec::new();
    for comp in &from_comps[common..] {
        if matches!(comp, Component::Normal(_)) {
            parts.push("..".into());
        } else {
            return None;
        }
    }
    for comp in &to_comps[common..] {
        parts.push(comp.as_os_str().to_string_lossy().into_owned());
    }
    Some(parts.join("/"))
}

fn strip_leaf_extension(posix_path: &str) -> String {
    let cut = posix_path.rfind('/').map(|i| i + 1).unwrap_or(0);
    let leaf = &posix_path[cut..];
    if let Some((stem, ext)) = leaf.rsplit_once('.') {
        if !stem.is_empty() && !ext.is_empty() {
            return format!("{}{stem}", &posix_path[..cut]);
        }
    }
    posix_path.to_owned()
}

fn is_note_like_extension(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "md" | "mc" | "mdx" | "txt"
    )
}

fn matches_moved_file(candidate: &Path, moved_from: &Path) -> bool {
    if crate::paths::paths_equal(candidate, moved_from) {
        return true;
    }
    if candidate.extension().is_none() {
        if let Some(ext) = moved_from.extension().and_then(|e| e.to_str()) {
            if is_note_like_extension(ext)
                && crate::paths::paths_equal(candidate.with_extension(ext), moved_from)
            {
                return true;
            }
        }
    }
    false
}

fn candidate_or_note_exists(candidate: &Path) -> bool {
    if candidate.exists() {
        return true;
    }
    if candidate.extension().is_none() {
        for ext in ["md", "mc", "mdx", "txt"] {
            if candidate.with_extension(ext).exists() {
                return true;
            }
        }
    }
    false
}

fn rename_object_target(
    raw: &str,
    old_path: &Path,
    new_path: &Path,
    workspace_root: &Path,
) -> String {
    let (base, fragment) = raw
        .find('#')
        .map(|i| (&raw[..i], &raw[i..]))
        .unwrap_or((raw, ""));
    let root = workspace_root.to_string_lossy().into_owned();
    let old = old_path.to_string_lossy().into_owned();
    let new = new_path.to_string_lossy().into_owned();
    let renamed = crate::base_reference_paths::rename_base_reference(
        base,
        &crate::base_reference_paths::BaseReferenceRename {
            workspace_path: &root,
            old_path: &old,
            new_path: &new,
        },
    );
    if renamed == base {
        raw.to_owned()
    } else {
        format!("{renamed}{fragment}")
    }
}

struct MoveContext {
    moved_from: PathBuf,
    moved_to: PathBuf,
    ws_root: Option<PathBuf>,
    source_old_dir: PathBuf,
    source_new_dir: PathBuf,
    is_dir_move: bool,
    is_single_moved_note_self: bool,
}

impl MoveContext {
    fn new(
        source_path: &Path,
        old_path: &Path,
        new_path: &Path,
        workspace_root: Option<&Path>,
    ) -> Self {
        let moved_from = clean_path(old_path);
        let moved_to = clean_path(new_path);
        let ws_root = workspace_root.map(clean_path);
        let is_dir_move = new_path.is_dir()
            || (!new_path.exists()
                && !old_path.exists()
                && new_path.extension().is_none()
                && old_path.extension().is_none());
        let old_side = clean_path(Path::new(&crate::sub_documents::sidecar_path(
            &moved_from.to_string_lossy(),
        )));
        let new_side = clean_path(Path::new(&crate::sub_documents::sidecar_path(
            &moved_to.to_string_lossy(),
        )));
        let source_new = clean_path(source_path);
        let is_single_moved_note_self =
            !is_dir_move && crate::paths::paths_equal(&source_new, &moved_to);
        let source_old = if is_single_moved_note_self {
            moved_from.clone()
        } else if is_dir_move {
            crate::paths::strip_path_prefix(&source_new, &moved_to)
                .map(|rest| clean_path(&moved_from.join(rest)))
                .unwrap_or_else(|| source_new.clone())
        } else if let Some(rest) = crate::paths::strip_path_prefix(&source_new, &new_side) {
            clean_path(&old_side.join(rest))
        } else {
            source_new.clone()
        };
        let source_old_dir = source_old.parent().unwrap_or(Path::new("")).to_path_buf();
        let source_new_dir = source_new.parent().unwrap_or(Path::new("")).to_path_buf();
        Self {
            moved_from,
            moved_to,
            ws_root,
            source_old_dir,
            source_new_dir,
            is_dir_move,
            is_single_moved_note_self,
        }
    }

    fn rewrite_markdown_target(
        &self,
        link: &crate::note_parser::ParsedLink,
        indexed: &[NoteLink],
        indexed_match: bool,
    ) -> Option<(String, String)> {
        let (raw_base, fragment) = link
            .target_raw
            .find('#')
            .map(|i| (&link.target_raw[..i], &link.target_raw[i..]))
            .unwrap_or((&link.target_raw, ""));
        if raw_base.is_empty() {
            return None;
        }
        let decoded_base = crate::note_parser::decode_uri(raw_base);
        let norm_base = crate::paths::to_forward_slashes(&decoded_base);
        let (anchor_old_dir, anchor_new_dir, leading_slash, rel_part) =
            if norm_base.starts_with('/') {
                let ws = self.ws_root.as_deref()?;
                (ws, ws, true, norm_base.trim_start_matches('/'))
            } else {
                (
                    self.source_old_dir.as_path(),
                    self.source_new_dir.as_path(),
                    false,
                    norm_base.as_str(),
                )
            };
        let cand = clean_path(&anchor_old_dir.join(rel_part));

        let target_moved = if !self.is_dir_move {
            matches_moved_file(&cand, &self.moved_from).then(|| self.moved_to.clone())
        } else {
            crate::paths::strip_path_prefix(&cand, &self.moved_from)
                .map(|rest| clean_path(&self.moved_to.join(rest)))
        };

        let final_abs = if let Some(moved_target) = target_moved {
            moved_target
        } else if !leading_slash
            && !crate::paths::paths_equal(&self.source_old_dir, &self.source_new_dir)
        {
            // 单篇笔记跨目录移动时，其自身 Markdown 图片嵌入已由 `rename::with_companions_and_source`
            // 迁移 `./assets/` 或重写相对图片路径，此处不能二次回指旧目录。
            if self.is_single_moved_note_self && link.kind == "embed" {
                return None;
            }
            let explicit_rel = norm_base.starts_with("./") || norm_base.starts_with("../");
            let indexed_tp = indexed
                .iter()
                .find(|l| {
                    l.kind == link.kind && target_key(&l.target_raw) == target_key(&link.target_raw)
                })
                .and_then(|l| l.target_path.as_deref())
                .map(clean_path);
            if explicit_rel || candidate_or_note_exists(&cand) {
                cand
            } else if let Some(tp) = indexed_tp {
                tp
            } else {
                return None;
            }
        } else if !self.is_dir_move
            && indexed_match
            && self.moved_from.parent() == self.moved_to.parent()
        {
            let fallback = renamed_target(&link.target_raw, &self.moved_to);
            let fallback_angle = crate::note_parser::decode_uri(&fallback);
            return Some((fallback.replace(' ', "%20"), fallback_angle));
        } else {
            return None;
        };

        let mut rel = relative_posix_path(anchor_new_dir, &final_abs)?;
        if rel.is_empty() {
            rel = ".".into();
        }
        let old_leaf = norm_base.rsplit('/').next().unwrap_or(&norm_base);
        let keeps_ext = old_leaf
            .rsplit_once('.')
            .is_some_and(|(_, e)| !e.is_empty());
        if !keeps_ext {
            rel = strip_leaf_extension(&rel);
        }
        if leading_slash {
            rel = format!("/{rel}");
        } else if norm_base.starts_with("./") && !rel.starts_with("../") && !rel.starts_with("./") {
            rel = format!("./{rel}");
        }
        let angle_rep = format!("{rel}{fragment}");
        let plain_rep = format!("{}{fragment}", rel.replace(' ', "%20"));
        Some((plain_rep, angle_rep))
    }

    fn rewrite_wiki_target(
        &self,
        link: &crate::note_parser::ParsedLink,
        indexed: &[NoteLink],
    ) -> Option<String> {
        let (raw_base, fragment) = link
            .target_raw
            .find('#')
            .map(|i| (&link.target_raw[..i], &link.target_raw[i..]))
            .unwrap_or((&link.target_raw, ""));
        if raw_base.is_empty() {
            return None;
        }
        let norm_base = crate::paths::to_forward_slashes(raw_base);

        if norm_base.contains('/') {
            let explicit_rel = norm_base.starts_with("./") || norm_base.starts_with("../");
            let mut anchors: Vec<(PathBuf, PathBuf)> =
                vec![(self.source_old_dir.clone(), self.source_new_dir.clone())];
            if !explicit_rel {
                if let Some(ws) = &self.ws_root {
                    anchors.push((ws.clone(), ws.clone()));
                    if let Some(rel_from_ws) = crate::paths::strip_path_prefix(&self.moved_from, ws)
                    {
                        if let Some(Component::Normal(first_seg)) = rel_from_ws.components().next()
                        {
                            let lib_root = ws.join(first_seg);
                            if !crate::paths::paths_equal(&lib_root, &self.moved_from) {
                                let new_lib_anchor =
                                    if crate::paths::path_is_within(&lib_root, &self.moved_to) {
                                        lib_root.clone()
                                    } else {
                                        ws.clone()
                                    };
                                anchors.push((lib_root, new_lib_anchor));
                            }
                        }
                    }
                }
            }

            let mut resolved_pair: Option<(PathBuf, PathBuf)> = None;
            for (old_anchor, new_anchor) in anchors {
                let cand = clean_path(&old_anchor.join(&norm_base));
                if !self.is_dir_move {
                    if matches_moved_file(&cand, &self.moved_from) {
                        resolved_pair = Some((new_anchor, self.moved_to.clone()));
                        break;
                    }
                } else if let Some(rest) = crate::paths::strip_path_prefix(&cand, &self.moved_from)
                {
                    resolved_pair = Some((new_anchor, clean_path(&self.moved_to.join(rest))));
                    break;
                }
            }

            if resolved_pair.is_none()
                && explicit_rel
                && !crate::paths::paths_equal(&self.source_old_dir, &self.source_new_dir)
            {
                let cand = clean_path(&self.source_old_dir.join(&norm_base));
                if candidate_or_note_exists(&cand) {
                    resolved_pair = Some((self.source_new_dir.clone(), cand));
                }
            }

            let (new_anchor, final_abs) = resolved_pair?;
            let mut rel = relative_posix_path(&new_anchor, &final_abs)?;
            let old_leaf = norm_base.rsplit('/').next().unwrap_or(&norm_base);
            let keeps_ext = old_leaf
                .rsplit_once('.')
                .is_some_and(|(_, e)| !e.is_empty());
            if !keeps_ext {
                rel = strip_leaf_extension(&rel);
            }
            if norm_base.starts_with("./") && !rel.starts_with("../") && !rel.starts_with("./") {
                rel = format!("./{rel}");
            }
            return Some(format!("{rel}{fragment}"));
        }

        // 无路径分隔符的裸双链 `[[标题]]` / `![[资源.png]]`：文件夹整体移动时文件名未变，无需重写
        if self.is_dir_move {
            return None;
        }
        let key = target_key(&link.target_raw);
        let indexed_entry = indexed
            .iter()
            .find(|l| l.kind == link.kind && target_key(&l.target_raw) == key);
        let matches_moved = match indexed_entry.and_then(|l| l.target_path.as_deref()) {
            Some(tp) => crate::paths::paths_equal(clean_path(tp), &self.moved_from),
            None => {
                let raw_lower = norm_base.trim().to_lowercase();
                let old_name = self
                    .moved_from
                    .file_name()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                let old_stem = self
                    .moved_from
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                let is_note = self
                    .moved_from
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(is_note_like_extension);
                (!old_name.is_empty() && raw_lower == old_name)
                    || (is_note && !old_stem.is_empty() && raw_lower == old_stem)
            }
        };
        matches_moved.then(|| renamed_target(&link.target_raw, &self.moved_to))
    }
}

pub fn edits(source_path: &Path, source: &str, indexed: &[NoteLink], new_path: &Path) -> Vec<Edit> {
    edits_internal(source_path, source, indexed, None, new_path, None)
}

/// 把 `old_path` 移动到 `new_path` 时改写相关链接。
///
/// 旧版 [`edits`] API 只知道目的地，普通 wikilink 继续用它。
/// 跨文件夹移动或目录改名时结合 `source_path`、`old_path`、`new_path` 与 `workspace_root`
/// 精确重算 Markdown 相对链接、`[](<带空格路径>)`、带路径 `[[双链]]`、裸双链与 Mochi URL。
pub fn edits_for_move(
    source_path: &Path,
    source: &str,
    indexed: &[NoteLink],
    old_path: &Path,
    new_path: &Path,
    workspace_root: &Path,
) -> Vec<Edit> {
    edits_internal(
        source_path,
        source,
        indexed,
        Some(old_path),
        new_path,
        Some(workspace_root),
    )
}

fn emit_markdown_edits(
    edits: &mut Vec<Edit>,
    offset: usize,
    line: &str,
    raw_target: &str,
    plain_target: &str,
    angle_target: &str,
) {
    let escaped = regex::escape(raw_target);
    if plain_target != raw_target {
        if let Ok(plain_re) = regex::Regex::new(&format!(r"(\]\(){escaped}([)\s])")) {
            for capture in plain_re.captures_iter(line) {
                let start = offset + capture.get(1).unwrap().end();
                edits.push(Edit {
                    range: start..start + raw_target.len(),
                    replacement: plain_target.to_owned(),
                });
            }
        }
    }
    if angle_target != raw_target {
        if let Ok(angle_re) = regex::Regex::new(&format!(r"(\]\(\s*<){escaped}>")) {
            for capture in angle_re.captures_iter(line) {
                let start = offset + capture.get(1).unwrap().end();
                edits.push(Edit {
                    range: start..start + raw_target.len(),
                    replacement: angle_target.to_owned(),
                });
            }
        }
    }
}

fn edits_internal(
    source_path: &Path,
    source: &str,
    indexed: &[NoteLink],
    old_path: Option<&Path>,
    new_path: &Path,
    workspace_root: Option<&Path>,
) -> Vec<Edit> {
    let keys = indexed
        .iter()
        .map(|l| (l.kind.clone(), target_key(&l.target_raw)))
        .collect::<HashSet<_>>();
    let move_ctx = old_path.map(|old| MoveContext::new(source_path, old, new_path, workspace_root));

    // 使用原始 Markdown 取坐标，不能使用 .mc 的 HTML 纯文本索引坐标。
    let parsed = crate::note_parser::parse_note("reference.md", source);
    let prefix = source.len().saturating_sub(parsed.body.len());
    let line_shift = source[..prefix].bytes().filter(|b| *b == b'\n').count();
    let mut masked = source.as_bytes().to_vec();
    let code = regex::Regex::new(r"(?s)```.*?```|~~~.*?~~~|`[^`\r\n]*`").unwrap();
    for m in code.find_iter(source) {
        for b in &mut masked[m.range()] {
            if *b != b'\n' && *b != b'\r' {
                *b = b' ';
            }
        }
    }
    let masked = String::from_utf8(masked).unwrap();
    let mut starts = Vec::new();
    let mut offset = 0;
    for line in masked.split_inclusive('\n') {
        starts.push((offset, line));
        offset += line.len();
    }
    let mut seen = HashSet::new();
    let mut edits = Vec::new();
    for link in parsed.links {
        let is_object = crate::note_parser::object_link_target_key(&link.target_raw).is_some();
        let indexed_match = keys.contains(&(link.kind.clone(), target_key(&link.target_raw)));
        if move_ctx.is_none() && !is_object && !indexed_match {
            continue;
        }
        if !seen.insert((link.line, link.kind.clone(), link.target_raw.clone())) {
            continue;
        }
        let Some((offset, line)) = starts.get(link.line.saturating_sub(1) as usize + line_shift)
        else {
            continue;
        };
        let markdown_style = link.kind == "markdown"
            || (link.kind == "embed"
                && (line.contains(&format!("]({}", link.target_raw))
                    || line.contains(&format!("](<{}", link.target_raw))));

        if is_object {
            let (Some(old_path), Some(workspace_root)) = (old_path, workspace_root) else {
                continue;
            };
            let target = rename_object_target(&link.target_raw, old_path, new_path, workspace_root);
            if target == link.target_raw {
                continue;
            }
            if link.kind == "object" {
                for start in line.match_indices(&link.target_raw).map(|(start, _)| start) {
                    edits.push(Edit {
                        range: offset + start..offset + start + link.target_raw.len(),
                        replacement: target.clone(),
                    });
                }
            } else if markdown_style {
                emit_markdown_edits(
                    &mut edits,
                    *offset,
                    line,
                    &link.target_raw,
                    &target,
                    &target,
                );
            }
            continue;
        }

        if let Some(ctx) = &move_ctx {
            if markdown_style {
                if let Some((plain_target, angle_target)) =
                    ctx.rewrite_markdown_target(&link, indexed, indexed_match)
                {
                    emit_markdown_edits(
                        &mut edits,
                        *offset,
                        line,
                        &link.target_raw,
                        &plain_target,
                        &angle_target,
                    );
                }
            } else if let Some(target) = ctx.rewrite_wiki_target(&link, indexed) {
                if target != link.target_raw {
                    let pattern = format!(r"(!?\[\[){}(\||\]\])", regex::escape(&link.target_raw));
                    if let Ok(pattern) = regex::Regex::new(&pattern) {
                        for capture in pattern.captures_iter(line) {
                            let start = offset + capture.get(1).unwrap().end();
                            edits.push(Edit {
                                range: start..start + link.target_raw.len(),
                                replacement: target.clone(),
                            });
                        }
                    }
                }
            }
            continue;
        }

        let target = renamed_target(&link.target_raw, new_path);
        if target == link.target_raw {
            continue;
        }
        if markdown_style {
            emit_markdown_edits(
                &mut edits,
                *offset,
                line,
                &link.target_raw,
                &target.replace(' ', "%20"),
                &target,
            );
        } else {
            let pattern = format!(r"(!?\[\[){}(\||\]\])", regex::escape(&link.target_raw));
            let Ok(pattern) = regex::Regex::new(&pattern) else {
                continue;
            };
            for capture in pattern.captures_iter(line) {
                let start = offset + capture.get(1).unwrap().end();
                edits.push(Edit {
                    range: start..start + link.target_raw.len(),
                    replacement: target.clone(),
                });
            }
        }
    }
    edits.sort_by_key(|e| e.range.start);
    edits.dedup_by(|a, b| a.range == b.range);
    edits
}
pub fn apply(source: &str, edits: &[Edit]) -> String {
    let mut result = source.to_owned();
    for edit in edits.iter().rev() {
        result.replace_range(edit.range.clone(), &edit.replacement);
    }
    result
}
pub fn map_offset(offset: usize, edits: &[Edit]) -> usize {
    let mut delta = 0isize;
    for edit in edits {
        if offset < edit.range.start {
            break;
        }
        if offset < edit.range.end {
            let mut rel = (offset - edit.range.start).min(edit.replacement.len());
            while rel > 0 && !edit.replacement.is_char_boundary(rel) {
                rel -= 1;
            }
            return (edit.range.start as isize + delta) as usize + rel;
        }
        delta += edit.replacement.len() as isize - edit.range.len() as isize;
    }
    (offset as isize + delta).max(0) as usize
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_preserves_alias_fragments_and_crlf_even_after_unsaved_line_insertions() {
        let source = "插入的新行\r\n[[旧#标题|显示名]] 和 ![[旧]]\r\n[说明](旧.md#^块)\r\n";
        let parsed = crate::note_parser::parse_note("ref.md", source);
        let links = parsed
            .links
            .iter()
            .map(|l| NoteLink {
                source_path: "ref.md".into(),
                source_title: String::new(),
                target_raw: l.target_raw.clone(),
                target_path: None,
                kind: l.kind.clone(),
                heading: None,
                block_id: None,
                alias: None,
                line: 1,
                context: String::new(),
            })
            .collect::<Vec<_>>();
        let edits = edits(Path::new("ref.md"), source, &links, Path::new("新名字.md"));
        let result = apply(source, &edits);
        assert_eq!(
            result,
            "插入的新行\r\n[[新名字#标题|显示名]] 和 ![[新名字]]\r\n[说明](新名字.md#^块)\r\n"
        );
        assert_eq!(map_offset(source.len(), &edits), result.len());
    }
    #[test]
    fn target_keeps_path_and_extension_style() {
        assert_eq!(
            renamed_target("../folder/old.md#h", Path::new("new.md")),
            "../folder/new.md#h"
        );
        assert_eq!(
            renamed_target("old#^block", Path::new("new.mc")),
            "new#^block"
        );
    }

    #[test]
    fn rename_rewrites_mochi_urls_and_preserves_query_metadata() {
        let old = Path::new("D:/ws/notes/old.md");
        let new = Path::new("D:/ws/notes/new.mc");
        let raw = "inkcove://open?path=notes%2Fold.md&label=alias&view=card&future=x%2Fy";
        let source = format!("{raw}\n[卡片]({raw}#标题)\n");
        let edits = edits_for_move(
            Path::new("D:/ws/index.md"),
            &source,
            &[],
            old,
            new,
            Path::new("D:/ws"),
        );
        let result = apply(&source, &edits);
        assert!(result.contains("path=notes%2Fnew.mc"), "{result}");
        assert!(
            result.contains("&label=alias&view=card&future=x%2Fy"),
            "{result}"
        );
        assert!(result.contains("future=x%2Fy#标题"), "{result}");
        assert!(!result.contains("path=notes%2Fold.md"), "{result}");
    }

    #[test]
    fn rename_rewrites_block_urls_without_merging_their_ids() {
        let old = Path::new("D:/ws/notes/old.md");
        let new = Path::new("D:/ws/notes/new.md");
        let id = "block_00000000-0000-4000-8000-000000000001";
        let raw = format!(
            "inkcove://block?path=notes%2Fold.md&id={id}&label=alias&view=card&future=x%2Fy"
        );
        let source = format!("{raw}\n[卡片]({raw}#标题)\n");
        let edits = edits_for_move(
            Path::new("D:/ws/index.md"),
            &source,
            &[],
            old,
            new,
            Path::new("D:/ws"),
        );
        let result = apply(&source, &edits);
        assert_eq!(result.matches("path=notes%2Fnew.md").count(), 2, "{result}");
        assert_eq!(result.matches(&format!("&id={id}")).count(), 2, "{result}");
        assert!(
            result.contains("&label=alias&view=card&future=x%2Fy"),
            "{result}"
        );
        assert!(result.contains("future=x%2Fy#标题"), "{result}");
    }

    #[test]
    fn frontmatter_and_inline_code_do_not_shift_or_create_edits() {
        let source = "---\r\ntitle: test\r\n---\r\n`[[old]]` and [[old]]\r\n";
        let link = NoteLink {
            source_path: "a.md".into(),
            source_title: String::new(),
            target_raw: "old".into(),
            target_path: None,
            kind: "wiki".into(),
            heading: None,
            block_id: None,
            alias: None,
            line: 1,
            context: String::new(),
        };
        let edits = edits(Path::new("a.md"), source, &[link], Path::new("new.md"));
        assert_eq!(
            apply(source, &edits),
            "---\r\ntitle: test\r\n---\r\n`[[old]]` and [[new]]\r\n"
        );
    }

    #[test]
    fn cross_folder_file_move_rewrites_relative_markdown_angle_brackets_wikilinks_and_outgoing() {
        let ws = Path::new("D:/ws");
        let old = Path::new("D:/ws/知识库/sub/旧 笔记.md");
        let new = Path::new("D:/ws/知识库/archive/新 笔记.md");

        let ref_source = concat!(
            "[普通](./sub/旧%20笔记.md#第一节)\n",
            "[尖括号](<./sub/旧 笔记.md#第一节> \"标题\")\n",
            "[[sub/旧 笔记#第一节|别名]] 与 [[旧 笔记]]\n",
        );
        let ref_edits = edits_for_move(
            Path::new("D:/ws/知识库/index.md"),
            ref_source,
            &[],
            old,
            new,
            ws,
        );
        assert_eq!(
            apply(ref_source, &ref_edits),
            concat!(
                "[普通](./archive/新%20笔记.md#第一节)\n",
                "[尖括号](<./archive/新 笔记.md#第一节> \"标题\")\n",
                "[[archive/新 笔记#第一节|别名]] 与 [[新 笔记]]\n",
            )
        );

        // 被移动笔记自身：出链相对路径自动重算，但已由 rename.rs 迁移的 ./assets/ 图片嵌入不被二次改坏
        let self_source = "[兄弟](./sibling.md)\n![插图](./assets/pic.png)\n";
        let self_edits = edits_for_move(new, self_source, &[], old, new, ws);
        assert_eq!(
            apply(self_source, &self_edits),
            "[兄弟](../sub/sibling.md)\n![插图](./assets/pic.png)\n"
        );
    }

    #[test]
    fn folder_rename_updates_descendant_note_and_asset_links_and_rebases_external_outgoing() {
        let ws = Path::new("D:/ws");
        let old_dir = Path::new("D:/ws/旧目录");
        let new_dir = Path::new("D:/ws/归档/2026/新目录");

        let root_source = concat!(
            "[带空格](<./旧目录/子笔记 A.md#节>)\n",
            "![图](./旧目录/架构图.png)\n",
            "[[旧目录/子笔记 A|子笔记]]\n",
        );
        let root_edits = edits_for_move(
            Path::new("D:/ws/index.md"),
            root_source,
            &[],
            old_dir,
            new_dir,
            ws,
        );
        assert_eq!(
            apply(root_source, &root_edits),
            concat!(
                "[带空格](<./归档/2026/新目录/子笔记 A.md#节>)\n",
                "![图](./归档/2026/新目录/架构图.png)\n",
                "[[归档/2026/新目录/子笔记 A|子笔记]]\n",
            )
        );

        // 被移动文件夹内部的笔记：指向文件夹内的 `./同级.md` 不变，指向外部的 `../index.md` 自动加深层级
        let child_source = "[同级](./同级.md)\n[首页](../index.md)\n";
        let child_edits = edits_for_move(
            Path::new("D:/ws/归档/2026/新目录/子笔记 A.md"),
            child_source,
            &[],
            old_dir,
            new_dir,
            ws,
        );
        assert_eq!(
            apply(child_source, &child_edits),
            "[同级](./同级.md)\n[首页](../../../index.md)\n"
        );
    }

    #[test]
    fn duplicate_filename_in_another_folder_is_not_clobbered_on_move() {
        let ws = Path::new("D:/ws");
        let other_note = Path::new("D:/ws/a/readme.md");
        let moved_from = Path::new("D:/ws/b/readme.md");
        let moved_to = Path::new("D:/ws/c/guide.md");
        let indexed = vec![NoteLink {
            source_path: "D:/ws/index.md".into(),
            source_title: "index".into(),
            target_raw: "readme".into(),
            target_path: Some(other_note.into()),
            kind: "wiki".into(),
            heading: None,
            block_id: None,
            alias: None,
            line: 1,
            context: String::new(),
        }];
        let source = "[A](./a/readme.md) [B](./b/readme.md) [[readme]] [[b/readme]]\n";
        let result = apply(
            source,
            &edits_for_move(
                Path::new("D:/ws/index.md"),
                source,
                &indexed,
                moved_from,
                moved_to,
                ws,
            ),
        );
        assert_eq!(
            result,
            "[A](./a/readme.md) [B](./c/guide.md) [[readme]] [[c/guide]]\n"
        );
    }

    #[test]
    fn map_offset_snaps_to_utf8_char_boundary_inside_multibyte_replacement() {
        let source = "[[old_note]]";
        let edits = vec![Edit {
            range: 2..10,
            replacement: "新笔记".into(),
        }];
        let updated = apply(source, &edits);
        for offset in 0..=source.len() {
            let mapped = map_offset(offset, &edits);
            assert!(
                updated.is_char_boundary(mapped),
                "offset {offset} mapped to non-char boundary {mapped} in {updated:?}"
            );
        }
    }
}

//! 引用卡片运行时内容摘要与图片缩略图预览（不写入 `.mcanvas` 磁盘 JSON）。
use super::super::text::{self, Emphasis, Run};
use super::*;
use mochi_blocks::markdown_lite::{
    atx_heading_prefix, code_fence_prefix, frontmatter_boundary, FrontmatterBoundary,
    FrontmatterPolicy,
};
use mochi_core::canvas::{Card, Target};
use mochi_core::object_reference::{resolve_block_reference, ObjectKind, ObjectReference};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone)]
pub enum PreviewBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    Bullet(String),
    Todo { done: bool, text: String },
    Quote(String),
    Code(String),
}

#[derive(Debug, Clone)]
pub enum ResolvedPreview {
    Image {
        path: String,
        dimensions: Option<(u32, u32)>,
    },
    Rich {
        subtitle: Option<String>,
        blocks: Vec<PreviewBlock>,
        image: Option<(String, Option<(u32, u32)>)>,
    },
    Empty,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    stamp: Option<(Option<SystemTime>, u64)>,
    preview: ResolvedPreview,
}

#[derive(Debug, Default)]
pub struct PreviewCache {
    entries: HashMap<String, CacheEntry>,
}

impl PreviewCache {
    pub fn resolve(&mut self, workspace: Option<&Path>, target: &Target) -> ResolvedPreview {
        let key = match target {
            Target::Mochi { url } => format!("mochi:{url}"),
            Target::PdfAnnotation {
                path,
                annotation_id,
            } => format!("pdf:{path}#{annotation_id}"),
        };
        let target_file = match target {
            Target::Mochi { url } => {
                ObjectReference::parse(url).and_then(|r| r.resolve_path(workspace))
            }
            Target::PdfAnnotation { path, .. } => workspace.map(|root| root.join(path)),
        };
        let stamp = target_file
            .as_deref()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| (m.modified().ok(), m.len()));
        if let Some(hit) = self.entries.get(&key) {
            if hit.stamp == stamp {
                return hit.preview.clone();
            }
        }
        let preview = load_target_preview(workspace, target, target_file.as_deref());
        if self.entries.len() >= 256 {
            self.entries.clear();
        }
        self.entries.insert(
            key,
            CacheEntry {
                stamp,
                preview: preview.clone(),
            },
        );
        preview
    }
}

fn is_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
            )
        })
}

fn load_target_preview(
    workspace: Option<&Path>,
    target: &Target,
    resolved_path: Option<&Path>,
) -> ResolvedPreview {
    match target {
        Target::PdfAnnotation {
            path,
            annotation_id,
        } => {
            if let Some(full) = resolved_path {
                let sidecar = mochi_core::sidecars::load_pdf_annotations(&full.to_string_lossy());
                if let Some(ann) = sidecar.annotations.iter().find(|a| a.id == *annotation_id) {
                    if let Some(txt) = ann.text.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    {
                        return ResolvedPreview::Rich {
                            subtitle: Some(format!("P.{}", ann.page)),
                            blocks: vec![PreviewBlock::Quote(txt.to_owned())],
                            image: None,
                        };
                    }
                }
            }
            let _ = path;
            ResolvedPreview::Empty
        }
        Target::Mochi { url } => {
            let Some(reference) = ObjectReference::parse(url) else {
                return ResolvedPreview::Empty;
            };
            if let Some(path) = resolved_path {
                if is_image_ext(path) && path.is_file() {
                    return ResolvedPreview::Image {
                        path: path.to_string_lossy().into_owned(),
                        dimensions: super::super::imginfo::dimensions(path),
                    };
                }
            }
            if reference.kind == ObjectKind::Block {
                if let Ok(resolved) = resolve_block_reference(url, workspace) {
                    let (blocks, image) = extract_markdown_preview(
                        &resolved.content,
                        Some(&resolved.path),
                        workspace,
                    );
                    if !blocks.is_empty() || image.is_some() {
                        return ResolvedPreview::Rich {
                            subtitle: reference.path.clone(),
                            blocks,
                            image,
                        };
                    }
                }
            }
            if let Some(path) = resolved_path {
                if path.is_file()
                    && path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| {
                            matches!(
                                ext.to_ascii_lowercase().as_str(),
                                "md" | "markdown" | "mc" | "txt"
                            )
                        })
                {
                    if let Ok(raw) = std::fs::read_to_string(path) {
                        let snippet: String =
                            mochi_core::text_util::truncate_chars(&raw, 6000).to_owned();
                        let (blocks, image) =
                            extract_markdown_preview(&snippet, Some(path), workspace);
                        if !blocks.is_empty() || image.is_some() {
                            return ResolvedPreview::Rich {
                                subtitle: reference.path.clone(),
                                blocks,
                                image,
                            };
                        }
                    }
                }
            }
            if let Some(snippet) = reference.snippet.filter(|s| !s.trim().is_empty()) {
                let (blocks, image) = extract_markdown_preview(&snippet, resolved_path, workspace);
                if !blocks.is_empty() {
                    return ResolvedPreview::Rich {
                        subtitle: reference.path.clone(),
                        blocks,
                        image,
                    };
                }
            }
            ResolvedPreview::Empty
        }
    }
}

#[allow(clippy::type_complexity)]
pub(super) fn extract_markdown_preview(
    source: &str,
    doc_path: Option<&Path>,
    workspace: Option<&Path>,
) -> (Vec<PreviewBlock>, Option<(String, Option<(u32, u32)>)>) {
    let frontmatter_lines = match frontmatter_boundary(
        source,
        FrontmatterPolicy {
            trim_opening: true,
            trim_closing: true,
            require_opening_newline: false,
            ..FrontmatterPolicy::markdown()
        },
    ) {
        FrontmatterBoundary::Closed { line_count, .. } => line_count,
        FrontmatterBoundary::Unclosed { .. } => source.lines().count(),
        FrontmatterBoundary::Absent => 0,
    };
    let lines = source.lines().skip(frontmatter_lines);

    let mut blocks = Vec::new();
    let mut hero_image: Option<(String, Option<(u32, u32)>)> = None;
    let mut in_code = false;
    let mut code_buf = Vec::new();
    let mut para_buf = String::new();

    let flush_para = |para: &mut String, out: &mut Vec<PreviewBlock>| {
        let cleaned = clean_inline_markdown(para.trim());
        para.clear();
        if !cleaned.is_empty() && out.len() < 16 {
            out.push(PreviewBlock::Paragraph(cleaned));
        }
    };

    for raw_line in lines {
        if blocks.len() >= 16 {
            break;
        }
        let trimmed = strip_block_comment(raw_line).trim();
        if code_fence_prefix(trimmed).is_some() {
            flush_para(&mut para_buf, &mut blocks);
            if in_code {
                if !code_buf.is_empty() && blocks.len() < 16 {
                    blocks.push(PreviewBlock::Code(code_buf.join("\n")));
                }
                code_buf.clear();
                in_code = false;
            } else {
                in_code = true;
            }
            continue;
        }
        if in_code {
            if code_buf.len() < 4 {
                code_buf.push(raw_line.trim_end().to_owned());
            }
            continue;
        }
        if trimmed.is_empty() {
            flush_para(&mut para_buf, &mut blocks);
            continue;
        }
        if hero_image.is_none() {
            if let Some(img_ref) = extract_markdown_image(trimmed) {
                if let Some(resolved) = resolve_local_image(&img_ref, doc_path, workspace) {
                    let dims = super::super::imginfo::dimensions(&resolved);
                    hero_image = Some((resolved.to_string_lossy().into_owned(), dims));
                    if trimmed.starts_with("![") && trimmed.ends_with(')') {
                        continue;
                    }
                }
            }
        }
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            flush_para(&mut para_buf, &mut blocks);
            continue;
        }
        if let Some((level, rest)) = parse_heading(trimmed) {
            flush_para(&mut para_buf, &mut blocks);
            let text = clean_inline_markdown(rest);
            if !text.is_empty() {
                blocks.push(PreviewBlock::Heading { level, text });
            }
            continue;
        }
        if let Some(quote) = trimmed.strip_prefix('>') {
            flush_para(&mut para_buf, &mut blocks);
            let text = clean_inline_markdown(quote.trim());
            if !text.is_empty() {
                blocks.push(PreviewBlock::Quote(text));
            }
            continue;
        }
        if let Some((done, rest)) = parse_todo(trimmed) {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(PreviewBlock::Todo {
                done,
                text: clean_inline_markdown(rest),
            });
            continue;
        }
        if let Some(rest) = parse_bullet(trimmed) {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(PreviewBlock::Bullet(clean_inline_markdown(rest)));
            continue;
        }
        if !para_buf.is_empty() {
            para_buf.push(' ');
        }
        para_buf.push_str(trimmed);
    }
    flush_para(&mut para_buf, &mut blocks);
    if in_code && !code_buf.is_empty() && blocks.len() < 16 {
        blocks.push(PreviewBlock::Code(code_buf.join("\n")));
    }
    (blocks, hero_image)
}

fn strip_block_comment(line: &str) -> &str {
    if let Some(idx) = line.find("<!--") {
        if line[idx..].contains("mochi:") {
            return &line[..idx];
        }
    }
    line
}

fn parse_heading(line: &str) -> Option<(u8, &str)> {
    let heading = atx_heading_prefix(line)?;
    let rest = heading.after_hashes.strip_prefix(' ')?;
    Some((heading.level as u8, rest.trim()))
}

fn parse_todo(line: &str) -> Option<(bool, &str)> {
    let rest = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("+ "))?;
    if let Some(t) = rest
        .strip_prefix("[x] ")
        .or_else(|| rest.strip_prefix("[X] "))
    {
        Some((true, t.trim()))
    } else {
        rest.strip_prefix("[ ] ").map(|t| (false, t.trim()))
    }
}

fn parse_bullet(line: &str) -> Option<&str> {
    if let Some(rest) = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("+ "))
    {
        return Some(rest.trim());
    }
    let digits = line.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 {
        if let Some(rest) = line[digits..].strip_prefix(". ") {
            return Some(rest.trim());
        }
    }
    None
}

fn extract_markdown_image(line: &str) -> Option<String> {
    let start = line.find("![")?;
    let after_alt = &line[start + 2..];
    let mid = after_alt.find("](")?;
    let after_open = &after_alt[mid + 2..];
    let end = after_open.find(')')?;
    let raw = after_open[..end].trim();
    let src = raw
        .split_whitespace()
        .next()
        .unwrap_or(raw)
        .trim_matches('<')
        .trim_matches('>');
    (!src.is_empty() && !src.starts_with("http://") && !src.starts_with("https://"))
        .then(|| mochi_core::mochi_url::form_decode(src))
}

fn resolve_local_image(
    src: &str,
    doc_path: Option<&Path>,
    workspace: Option<&Path>,
) -> Option<PathBuf> {
    let candidate = Path::new(src);
    if candidate.is_absolute() && candidate.is_file() && is_image_ext(candidate) {
        return Some(candidate.to_path_buf());
    }
    if let Some(doc) = doc_path.and_then(Path::parent) {
        let joined = doc.join(src);
        if joined.is_file() && is_image_ext(&joined) {
            return Some(joined);
        }
    }
    if let Some(ws) = workspace {
        let joined = ws.join(src.trim_start_matches('/'));
        if joined.is_file() && is_image_ext(&joined) {
            return Some(joined);
        }
    }
    None
}

fn clean_inline_markdown(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '[' {
            if let Some(close_alt) = chars[i + 2..].iter().position(|&c| c == ']') {
                let paren_pos = i + 2 + close_alt + 1;
                if paren_pos < chars.len() && chars[paren_pos] == '(' {
                    if let Some(close_url) = chars[paren_pos + 1..].iter().position(|&c| c == ')') {
                        i = paren_pos + 1 + close_url + 1;
                        continue;
                    }
                }
            }
        }
        if chars[i] == '[' && i + 1 < chars.len() && chars[i + 1] == '[' {
            if let Some(end) = chars[i + 2..]
                .windows(2)
                .position(|w| w[0] == ']' && w[1] == ']')
            {
                let inner: String = chars[i + 2..i + 2 + end].iter().collect();
                let display = inner
                    .split_once('|')
                    .map(|(_, alias)| alias)
                    .unwrap_or(&inner);
                out.push_str(display);
                i = i + 2 + end + 2;
                continue;
            }
        }
        if chars[i] == '[' {
            if let Some(close_lbl) = chars[i + 1..].iter().position(|&c| c == ']') {
                let paren_pos = i + 1 + close_lbl + 1;
                if paren_pos < chars.len() && chars[paren_pos] == '(' {
                    if let Some(close_url) = chars[paren_pos + 1..].iter().position(|&c| c == ')') {
                        let lbl: String = chars[i + 1..i + 1 + close_lbl].iter().collect();
                        out.push_str(&lbl);
                        i = paren_pos + 1 + close_url + 1;
                        continue;
                    }
                }
            }
        }
        if matches!(chars[i], '*' | '_' | '`' | '~') {
            i += 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn paint_card(list: &mut DrawList, state: &State, card: &Card, r: Rect, p: &Palette) {
    let accent = card.color.unwrap_or(p.accent);
    list.rounded_surface(
        r,
        10.0,
        card.color
            .map(|c| theme::mix(c, p.surface, 0.14))
            .unwrap_or(p.surface),
    );
    list.rounded_border(r, 10.0, card.color.unwrap_or(p.border));

    let zoom = state.document.viewport.zoom as f32;
    let (kind_label, title) = match &card.target {
        Target::Mochi { url } => ObjectReference::parse(url)
            .map(|ref_obj| {
                let kind = if ref_obj
                    .path
                    .as_deref()
                    .is_some_and(|p| is_image_ext(Path::new(p)))
                {
                    "图片"
                } else {
                    ref_obj.kind.label()
                };
                (kind, ref_obj.display_label())
            })
            .unwrap_or((
                mochi_i18n::text("surfaces.canvas.invalid_reference"),
                mochi_i18n::text("surfaces.canvas.unreadable_link").into(),
            )),
        Target::PdfAnnotation { path, .. } => (
            mochi_i18n::text("surfaces.canvas.pdf_annotation"),
            path.rsplit('/').next().unwrap_or(path).into(),
        ),
    };

    let workspace = state.effective_workspace_root();
    let preview = state
        .preview_cache
        .lock()
        .ok()
        .map(|mut cache| cache.resolve(workspace.as_deref(), &card.target))
        .unwrap_or(ResolvedPreview::Empty);

    list.push_clip(r);
    let logical_w = card.width as f32;
    let logical_h = card.height as f32;
    let pad_x = 14.0;
    let inner_w = (logical_w - pad_x * 2.0).max(40.0);

    let paint_scaled_text = |list: &mut DrawList,
                             lx: f32,
                             ly: f32,
                             lw: f32,
                             lh: f32,
                             txt: String,
                             style: TextStyle,
                             color: u32,
                             emphasis: Emphasis| {
        let start = list.cmds().len();
        list.text_run(
            Rect::from_size(r.left + lx * zoom, r.top + ly * zoom, lw * zoom, lh * zoom),
            txt,
            style,
            color,
            Align::Leading,
            emphasis,
        );
        if (zoom - 1.0).abs() > 0.001 {
            list.scale_text_since(start, zoom);
        }
    };

    // 顶部类型徽章 + 标题
    paint_scaled_text(
        list,
        pad_x,
        10.0,
        inner_w,
        20.0,
        kind_label.to_owned(),
        TextStyle::Tiny,
        accent,
        Emphasis::Bold,
    );
    paint_scaled_text(
        list,
        pad_x,
        32.0,
        inner_w,
        26.0,
        title.clone(),
        TextStyle::Body,
        p.foreground,
        Emphasis::Bold,
    );

    let mut cursor_y = 62.0;
    let enlarged = logical_h >= 185.0 || logical_w >= 340.0;

    match preview {
        ResolvedPreview::Image { path, dimensions } => {
            let avail_h = (logical_h - cursor_y - 12.0).max(28.0);
            let thumb_box = Rect::from_size(
                r.left + pad_x * zoom,
                r.top + cursor_y * zoom,
                inner_w * zoom,
                avail_h * zoom,
            );
            paint_fitted_thumbnail(list, thumb_box, &path, &title, dimensions, p);
        }
        ResolvedPreview::Rich {
            subtitle,
            blocks,
            image,
        } => {
            if enlarged {
                if let Some(sub) = subtitle.filter(|s| !s.is_empty()) {
                    paint_scaled_text(
                        list,
                        pad_x,
                        cursor_y - 2.0,
                        inner_w,
                        18.0,
                        sub,
                        TextStyle::Tiny,
                        p.muted,
                        Emphasis::None,
                    );
                    cursor_y += 18.0;
                }
                list.hline(
                    r.left + pad_x * zoom,
                    r.right - pad_x * zoom,
                    r.top + cursor_y * zoom,
                    theme::mix(p.border, p.surface, 0.55),
                );
                cursor_y += 8.0;
            } else {
                cursor_y += 4.0;
            }

            if let Some((img_path, dims)) = image {
                if blocks.is_empty() || logical_h >= 210.0 {
                    let max_img_h = if blocks.is_empty() {
                        (logical_h - cursor_y - 12.0).max(36.0)
                    } else {
                        ((logical_h - cursor_y) * 0.42).clamp(64.0, 180.0)
                    };
                    if cursor_y + max_img_h <= logical_h - 10.0 {
                        let thumb_box = Rect::from_size(
                            r.left + pad_x * zoom,
                            r.top + cursor_y * zoom,
                            inner_w * zoom,
                            max_img_h * zoom,
                        );
                        paint_fitted_thumbnail(list, thumb_box, &img_path, &title, dims, p);
                        cursor_y += max_img_h + 8.0;
                    }
                }
            }

            let bottom_limit = logical_h - 12.0;
            let mut truncated = false;
            'blocks: for block in &blocks {
                if cursor_y + 18.0 > bottom_limit {
                    truncated = true;
                    break;
                }
                match block {
                    PreviewBlock::Heading { level, text: htxt } => {
                        if !enlarged && cursor_y > 70.0 {
                            // 紧凑卡片将小标题作为加粗摘要行呈现
                        }
                        let style = if *level <= 2 && enlarged {
                            TextStyle::Label
                        } else {
                            TextStyle::Small
                        };
                        let lh = 20.0;
                        let lines = text::wrap_runs(
                            &[Run {
                                text: htxt.clone(),
                                emphasis: Emphasis::Bold,
                            }],
                            style,
                            inner_w,
                        );
                        for line in lines.iter().take(2) {
                            if cursor_y + lh > bottom_limit {
                                truncated = true;
                                break 'blocks;
                            }
                            let rendered: String = line.iter().map(|r| r.text.as_str()).collect();
                            paint_scaled_text(
                                list,
                                pad_x,
                                cursor_y,
                                inner_w,
                                lh,
                                rendered,
                                style,
                                p.foreground,
                                Emphasis::Bold,
                            );
                            cursor_y += lh;
                        }
                        cursor_y += 2.0;
                    }
                    PreviewBlock::Paragraph(ptxt) => {
                        let lh = 19.0;
                        let lines = text::wrap_runs(&[Run::plain(ptxt)], TextStyle::Small, inner_w);
                        for line in &lines {
                            if cursor_y + lh > bottom_limit {
                                truncated = true;
                                break 'blocks;
                            }
                            let rendered: String = line.iter().map(|r| r.text.as_str()).collect();
                            paint_scaled_text(
                                list,
                                pad_x,
                                cursor_y,
                                inner_w,
                                lh,
                                rendered,
                                TextStyle::Small,
                                theme::mix(p.foreground, p.muted, 0.78),
                                Emphasis::None,
                            );
                            cursor_y += lh;
                        }
                        cursor_y += 4.0;
                    }
                    PreviewBlock::Bullet(btxt) => {
                        let line_text = format!("• {btxt}");
                        let lh = 19.0;
                        let lines =
                            text::wrap_runs(&[Run::plain(&line_text)], TextStyle::Small, inner_w);
                        for line in lines.iter().take(if enlarged { 3 } else { 1 }) {
                            if cursor_y + lh > bottom_limit {
                                truncated = true;
                                break 'blocks;
                            }
                            let rendered: String = line.iter().map(|r| r.text.as_str()).collect();
                            paint_scaled_text(
                                list,
                                pad_x,
                                cursor_y,
                                inner_w,
                                lh,
                                rendered,
                                TextStyle::Small,
                                theme::mix(p.foreground, p.muted, 0.82),
                                Emphasis::None,
                            );
                            cursor_y += lh;
                        }
                        cursor_y += 2.0;
                    }
                    PreviewBlock::Todo { done, text: ttxt } => {
                        let prefix = if *done { "☑ " } else { "☐ " };
                        let line_text = format!("{prefix}{ttxt}");
                        let lh = 19.0;
                        if cursor_y + lh > bottom_limit {
                            truncated = true;
                            break;
                        }
                        paint_scaled_text(
                            list,
                            pad_x,
                            cursor_y,
                            inner_w,
                            lh,
                            line_text,
                            TextStyle::Small,
                            if *done { p.muted } else { p.foreground },
                            Emphasis::None,
                        );
                        cursor_y += lh + 2.0;
                    }
                    PreviewBlock::Quote(qtxt) => {
                        let lh = 19.0;
                        let lines = text::wrap_runs(
                            &[Run::plain(qtxt)],
                            TextStyle::Small,
                            (inner_w - 12.0).max(32.0),
                        );
                        let quote_start = cursor_y;
                        for line in lines.iter().take(if enlarged { 3 } else { 2 }) {
                            if cursor_y + lh > bottom_limit {
                                truncated = true;
                                break;
                            }
                            let rendered: String = line.iter().map(|r| r.text.as_str()).collect();
                            paint_scaled_text(
                                list,
                                pad_x + 10.0,
                                cursor_y,
                                inner_w - 10.0,
                                lh,
                                rendered,
                                TextStyle::Small,
                                p.muted,
                                Emphasis::Italic,
                            );
                            cursor_y += lh;
                        }
                        if cursor_y > quote_start {
                            list.rounded_rect(
                                Rect::from_size(
                                    r.left + pad_x * zoom,
                                    r.top + (quote_start + 2.0) * zoom,
                                    (2.5 * zoom).max(1.5),
                                    (cursor_y - quote_start - 4.0).max(8.0) * zoom,
                                ),
                                1.0,
                                accent,
                            );
                            cursor_y += 4.0;
                        }
                        if truncated {
                            break;
                        }
                    }
                    PreviewBlock::Code(code) => {
                        if !enlarged {
                            let first = code.lines().next().unwrap_or("").trim();
                            if !first.is_empty() && cursor_y + 20.0 <= bottom_limit {
                                paint_scaled_text(
                                    list,
                                    pad_x,
                                    cursor_y,
                                    inner_w,
                                    20.0,
                                    first.to_owned(),
                                    TextStyle::Mono,
                                    p.muted,
                                    Emphasis::None,
                                );
                                cursor_y += 22.0;
                            }
                            continue;
                        }
                        let code_lines: Vec<&str> = code.lines().take(3).collect();
                        let box_h = code_lines.len() as f32 * 17.0 + 10.0;
                        if cursor_y + box_h > bottom_limit {
                            truncated = true;
                            break;
                        }
                        list.rounded_surface(
                            Rect::from_size(
                                r.left + pad_x * zoom,
                                r.top + cursor_y * zoom,
                                inner_w * zoom,
                                box_h * zoom,
                            ),
                            6.0,
                            p.surface_muted,
                        );
                        let mut cy = cursor_y + 5.0;
                        for cline in code_lines {
                            paint_scaled_text(
                                list,
                                pad_x + 8.0,
                                cy,
                                (inner_w - 16.0).max(24.0),
                                17.0,
                                cline.to_owned(),
                                TextStyle::Mono,
                                p.foreground,
                                Emphasis::None,
                            );
                            cy += 17.0;
                        }
                        cursor_y += box_h + 5.0;
                    }
                }
            }
            if truncated && logical_h >= 130.0 {
                paint_scaled_text(
                    list,
                    logical_w - pad_x - 18.0,
                    logical_h - 22.0,
                    18.0,
                    18.0,
                    "…".into(),
                    TextStyle::Small,
                    p.muted,
                    Emphasis::Bold,
                );
            }
        }
        ResolvedPreview::Empty => {
            if logical_h >= 120.0 {
                paint_scaled_text(
                    list,
                    pad_x,
                    (logical_h - 32.0).max(68.0),
                    inner_w,
                    22.0,
                    mochi_i18n::text("surfaces.canvas.open_hint").into(),
                    TextStyle::Small,
                    p.muted,
                    Emphasis::None,
                );
            }
        }
    }
    list.pop_clip();
}

fn paint_fitted_thumbnail(
    list: &mut DrawList,
    area: Rect,
    path: &str,
    alt: &str,
    dimensions: Option<(u32, u32)>,
    p: &Palette,
) {
    if area.is_empty() {
        return;
    }
    list.rounded_surface(area, 6.0, p.surface_muted);
    let dest = if let Some((w, h)) = dimensions.filter(|(w, h)| *w > 0 && *h > 0) {
        let scale = (area.width() / w as f32).min(area.height() / h as f32);
        let dw = (w as f32 * scale).max(1.0);
        let dh = (h as f32 * scale).max(1.0);
        let cx = (area.left + area.right) / 2.0;
        let cy = (area.top + area.bottom) / 2.0;
        Rect::new(cx - dw / 2.0, cy - dh / 2.0, cx + dw / 2.0, cy + dh / 2.0)
    } else {
        area
    };
    list.image_thumbnail(dest, path.to_owned(), alt.to_owned());
    list.rounded_border(area, 6.0, theme::mix(p.border, p.surface_muted, 0.5));
}

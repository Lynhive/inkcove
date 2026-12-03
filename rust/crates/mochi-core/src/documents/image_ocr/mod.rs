//! 全库图像透视眼核心侧车存储（`.mochi/image_ocr.db`）、笔记插图解析与搜索命中坐标换算。
//!
//! 设计目标：
//! - OCR 文本和归一化词框保存在 SQLite 侧车库中，在索引、查询或读取图片信息时按需打开连接。
//! - 支持笔记内嵌本地图片（`![alt](assets/x.png)`、`<img src="...">`、`![[x.png]]`）与扫描版 PDF 页（`rel_path.pdf#page=N`）；
//! - 根据 UTF-16 命中区间和 OCR 词框估算归一化图像坐标，供编辑器和 PDF 阅读器定位结果。

pub use crate::paths::normalize_lexical_path as lexical_normalize;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::paths;
use crate::search::SearchMatchSpan;

pub const SIDECAR_DB_REL_PATH: &str = ".mochi/image_ocr.db";

/// 相对整张图片宽高的归一化矩形（`0.0 ..= 1.0`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OcrNormBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl OcrNormBox {
    pub fn clamped(self) -> Self {
        let x = self.x.clamp(0.0, 1.0);
        let y = self.y.clamp(0.0, 1.0);
        let w = self.w.max(0.004).min(1.0 - x);
        let h = self.h.max(0.004).min(1.0 - y);
        Self { x, y, w, h }
    }
}

/// 单个 OCR 词块及其归一化边界框。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrWordBox {
    pub text: String,
    pub rect: OcrNormBox,
}

/// 单行 OCR 文本及其包含的词级边界框。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrLineRecord {
    pub text: String,
    pub words: Vec<OcrWordBox>,
    pub rect: OcrNormBox,
}

/// 一张图片（或一页扫描 PDF）的完整 OCR 识别载荷。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OcrDocumentPayload {
    pub width: u32,
    pub height: u32,
    pub text: String,
    pub lines: Vec<OcrLineRecord>,
}

/// 从侧车库读出的单条已索引记录。
#[derive(Debug, Clone, PartialEq)]
pub struct OcrStoredEntry {
    pub rel_key: String,
    pub size_bytes: u64,
    pub mtime_ms: i64,
    pub payload: OcrDocumentPayload,
}

/// 附着在 `SearchResultLine` 上的图像透视眼定位载荷。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageOcrMatchLocation {
    /// 笔记内第几张插图（1-based），或扫描版 PDF 的页码（1-based）。
    pub ordinal: u32,
    /// 笔记中插图所在源码行号（1-based）；PDF 命中为 1。
    pub note_line: u32,
    /// 笔记中的原始图片 `src`（如 `./assets/17315.png`）。
    pub image_src: String,
    /// 解析后的图片或 PDF 绝对路径。
    pub resolved_path: String,
    /// 是否为扫描版 PDF 页命中。
    pub is_pdf_page: bool,
    /// 命中词在原图中的归一化边界框列表（`0.0..=1.0`）。
    pub boxes: Vec<OcrNormBox>,
}

/// 笔记中解析出的一处本地插图引用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteImageRef {
    /// 1-based 插图序号（按文档出现顺序）。
    pub ordinal: u32,
    /// 1-based 源码行号。
    pub line: u32,
    pub alt: String,
    pub raw_src: String,
    pub resolved_path: PathBuf,
    /// 工作区相对键（正斜杠小写规范化前保留原大小写展示，查询用 `normalize_rel_key`）。
    pub rel_key: String,
}

/// 供工作区搜索按需加载的只读 OCR 快照。
#[derive(Debug, Default)]
pub struct OcrWorkspaceSnapshot {
    entries_by_lower_key: HashMap<String, OcrStoredEntry>,
    /// `rel_pdf_path_lower -> Vec<(page_1_based, OcrStoredEntry)>`
    pdf_pages: HashMap<String, Vec<(u32, OcrStoredEntry)>>,
}

impl OcrWorkspaceSnapshot {
    pub fn is_empty(&self) -> bool {
        self.entries_by_lower_key.is_empty() && self.pdf_pages.is_empty()
    }

    pub fn get_image(&self, rel_key: &str) -> Option<&OcrStoredEntry> {
        self.entries_by_lower_key
            .get(&normalize_lookup_key(rel_key))
    }

    pub fn pdf_documents(&self) -> &HashMap<String, Vec<(u32, OcrStoredEntry)>> {
        &self.pdf_pages
    }
}

pub fn normalize_lookup_key(rel_key: &str) -> String {
    paths::to_forward_slashes(rel_key)
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_lowercase()
}

/// 统一规范化图片引用字符串以便跨语法精确匹配：
/// 解码 `%20` 等百分号编码、剥离首尾 `<...>`、统一 `/` 与 `\`、剥离前导 `./`。
pub fn normalize_image_src_for_match(raw: &str) -> String {
    let trimmed = raw.trim();
    let unangled = trimmed
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(trimmed)
        .trim();
    let decoded = percent_decode_basic(unangled);
    let slashed = paths::to_forward_slashes(&decoded);
    let mut clean = slashed.trim();
    while let Some(rest) = clean.strip_prefix("./") {
        clean = rest;
    }
    clean.to_owned()
}

pub fn workspace_rel_key(workspace_root: &Path, target: &Path) -> Option<String> {
    if !paths::path_is_within(workspace_root, target) {
        return None;
    }
    let norm_root = lexical_normalize(&paths::normalize_native_path(workspace_root));
    let norm_target = lexical_normalize(&paths::normalize_native_path(target));
    let root_comps: Vec<_> = norm_root.components().collect();
    let target_comps: Vec<_> = norm_target.components().collect();
    if target_comps.len() <= root_comps.len() {
        return None;
    }
    let mut rel = PathBuf::new();
    for comp in &target_comps[root_comps.len()..] {
        rel.push(comp.as_os_str());
    }
    let slash = paths::to_forward_slashes(&rel.to_string_lossy());
    let clean = slash.trim_start_matches('/');
    (!clean.is_empty()).then(|| clean.to_owned())
}

pub fn pdf_page_rel_key(
    workspace_root: &Path,
    pdf_path: &Path,
    page_zero_based: u32,
) -> Option<String> {
    let base = workspace_rel_key(workspace_root, pdf_path)?;
    Some(format!("{base}#page={}", page_zero_based + 1))
}

fn parse_pdf_page_key(rel_key: &str) -> Option<(&str, u32)> {
    let (pdf_rel, page_str) = rel_key.rsplit_once("#page=")?;
    if !pdf_rel.to_ascii_lowercase().ends_with(".pdf") {
        return None;
    }
    let page = page_str.parse::<u32>().ok().filter(|&p| p >= 1)?;
    Some((pdf_rel, page))
}

/// 独立侧车 OCR 索引库（`<workspace>/.mochi/image_ocr.db`）。
pub struct ImageOcrStore {
    conn: Connection,
}

impl ImageOcrStore {
    pub fn db_path(workspace_root: &Path) -> PathBuf {
        workspace_root.join(".mochi").join("image_ocr.db")
    }

    pub fn exists(workspace_root: &Path) -> bool {
        Self::db_path(workspace_root).is_file()
    }

    pub fn open(workspace_root: &Path) -> Result<Self> {
        let db_path = Self::db_path(workspace_root);
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建 OCR 侧车目录失败: {}", parent.display()))?;
        }
        let conn = Connection::open(&db_path)
            .with_context(|| format!("打开 OCR 侧车库失败: {}", db_path.display()))?;
        conn.busy_timeout(std::time::Duration::from_millis(2500))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS image_ocr_entries (
                 lookup_key   TEXT PRIMARY KEY,
                 rel_key      TEXT NOT NULL,
                 size_bytes   INTEGER NOT NULL,
                 mtime_ms     INTEGER NOT NULL,
                 img_width    INTEGER NOT NULL,
                 img_height   INTEGER NOT NULL,
                 full_text    TEXT NOT NULL,
                 lines_json   TEXT NOT NULL,
                 indexed_at   INTEGER NOT NULL
             );",
        )?;
        Ok(Self { conn })
    }

    pub fn open_if_exists(workspace_root: &Path) -> Option<Self> {
        if !Self::exists(workspace_root) {
            return None;
        }
        Self::open(workspace_root).ok()
    }

    pub fn needs_indexing(&self, rel_key: &str, size_bytes: u64, mtime_ms: i64) -> bool {
        let lookup = normalize_lookup_key(rel_key);
        let existing: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT size_bytes, mtime_ms FROM image_ocr_entries WHERE lookup_key = ?1",
                params![lookup],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        match existing {
            Some((old_size, old_mtime)) => old_size != size_bytes as i64 || old_mtime != mtime_ms,
            None => true,
        }
    }

    pub fn upsert(
        &self,
        rel_key: &str,
        size_bytes: u64,
        mtime_ms: i64,
        payload: &OcrDocumentPayload,
    ) -> Result<()> {
        let lookup = normalize_lookup_key(rel_key);
        let clean_rel = paths::to_forward_slashes(rel_key)
            .trim_start_matches("./")
            .trim_start_matches('/')
            .to_owned();
        let lines_json = serde_json::to_string(&payload.lines)?;
        let now = crate::jstime::now_millis();
        self.conn.execute(
            "INSERT INTO image_ocr_entries
                (lookup_key, rel_key, size_bytes, mtime_ms, img_width, img_height, full_text, lines_json, indexed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(lookup_key) DO UPDATE SET
                rel_key = excluded.rel_key,
                size_bytes = excluded.size_bytes,
                mtime_ms = excluded.mtime_ms,
                img_width = excluded.img_width,
                img_height = excluded.img_height,
                full_text = excluded.full_text,
                lines_json = excluded.lines_json,
                indexed_at = excluded.indexed_at",
            params![
                lookup,
                clean_rel,
                size_bytes as i64,
                mtime_ms,
                payload.width as i64,
                payload.height as i64,
                payload.text,
                lines_json,
                now,
            ],
        )?;
        Ok(())
    }

    pub fn get(&self, rel_key: &str) -> Option<OcrStoredEntry> {
        let lookup = normalize_lookup_key(rel_key);
        self.conn
            .query_row(
                "SELECT rel_key, size_bytes, mtime_ms, img_width, img_height, full_text, lines_json
                 FROM image_ocr_entries WHERE lookup_key = ?1",
                params![lookup],
                |row| {
                    let rk: String = row.get(0)?;
                    let size: i64 = row.get(1)?;
                    let mtime: i64 = row.get(2)?;
                    let w: i64 = row.get(3)?;
                    let h: i64 = row.get(4)?;
                    let full_text: String = row.get(5)?;
                    let lines_raw: String = row.get(6)?;
                    let lines: Vec<OcrLineRecord> =
                        serde_json::from_str(&lines_raw).unwrap_or_default();
                    Ok(OcrStoredEntry {
                        rel_key: rk,
                        size_bytes: size.max(0) as u64,
                        mtime_ms: mtime,
                        payload: OcrDocumentPayload {
                            width: w.max(0) as u32,
                            height: h.max(0) as u32,
                            text: full_text,
                            lines,
                        },
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn load_snapshot(workspace_root: &Path) -> Option<OcrWorkspaceSnapshot> {
        let store = Self::open_if_exists(workspace_root)?;
        let mut stmt = store
            .conn
            .prepare(
                "SELECT lookup_key, rel_key, size_bytes, mtime_ms, img_width, img_height, full_text, lines_json
                 FROM image_ocr_entries WHERE full_text != ''",
            )
            .ok()?;
        let rows = stmt
            .query_map([], |row| {
                let lookup_key: String = row.get(0)?;
                let rel_key: String = row.get(1)?;
                let size: i64 = row.get(2)?;
                let mtime: i64 = row.get(3)?;
                let w: i64 = row.get(4)?;
                let h: i64 = row.get(5)?;
                let full_text: String = row.get(6)?;
                let lines_raw: String = row.get(7)?;
                let lines: Vec<OcrLineRecord> =
                    serde_json::from_str(&lines_raw).unwrap_or_default();
                Ok((
                    lookup_key,
                    OcrStoredEntry {
                        rel_key,
                        size_bytes: size.max(0) as u64,
                        mtime_ms: mtime,
                        payload: OcrDocumentPayload {
                            width: w.max(0) as u32,
                            height: h.max(0) as u32,
                            text: full_text,
                            lines,
                        },
                    },
                ))
            })
            .ok()?;

        let mut snap = OcrWorkspaceSnapshot::default();
        for item in rows.flatten() {
            let (lookup_key, entry) = item;
            if let Some((pdf_rel, page_no)) = parse_pdf_page_key(&entry.rel_key) {
                snap.pdf_pages
                    .entry(normalize_lookup_key(pdf_rel))
                    .or_default()
                    .push((page_no, entry));
            } else {
                snap.entries_by_lower_key.insert(lookup_key, entry);
            }
        }
        for pages in snap.pdf_pages.values_mut() {
            pages.sort_by_key(|(p, _)| *p);
        }
        (!snap.is_empty()).then_some(snap)
    }
}

pub fn file_size_and_mtime_ms(path: &Path) -> Option<(u64, i64)> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(crate::jstime::system_time_millis)
        .unwrap_or(0);
    Some((meta.len(), mtime_ms))
}

pub fn is_indexable_raster_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff"
            )
        })
}

/// 从 Markdown / `.mc` 笔记源码中按出现顺序提取全部本地图片引用（自动跳过代码块围栏）。
pub fn extract_note_images(
    note_path: &Path,
    workspace_root: &Path,
    markdown: &str,
) -> Vec<NoteImageRef> {
    let Some(note_dir) = note_path.parent() else {
        return Vec::new();
    };
    let norm_ws = lexical_normalize(workspace_root);
    let mut out = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut ordinal = 0u32;

    for (line_idx, raw_line) in markdown.lines().enumerate() {
        let trimmed = raw_line.trim_start();
        if let Some((fc, fcount)) = fence {
            let count = trimmed.chars().take_while(|&c| c == fc).count();
            if count >= fcount && trimmed[count * fc.len_utf8()..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if let Some(first) = trimmed.chars().next() {
            if first == '`' || first == '~' {
                let count = trimmed.chars().take_while(|&c| c == first).count();
                if count >= 3
                    && (first != '`' || !trimmed[count * first.len_utf8()..].contains('`'))
                {
                    fence = Some((first, count));
                    continue;
                }
            }
        }

        for (alt, raw_src) in extract_image_tokens_on_line(raw_line) {
            if let Some(resolved) = resolve_local_note_image(note_dir, &norm_ws, &raw_src) {
                if let Some(rel_key) = workspace_rel_key(&norm_ws, &resolved) {
                    ordinal += 1;
                    out.push(NoteImageRef {
                        ordinal,
                        line: (line_idx + 1) as u32,
                        alt,
                        raw_src,
                        resolved_path: resolved,
                        rel_key,
                    });
                }
            }
        }
    }
    out
}

fn extract_image_tokens_on_line(line: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        // 1. Wiki image `![[path|width]]`
        if line[i..].starts_with("![[") {
            if let Some(end_rel) = line[i + 3..].find("]]") {
                let inner = line[i + 3..i + 3 + end_rel].trim();
                let target = inner.split('|').next().unwrap_or(inner).trim();
                if !target.is_empty() {
                    found.push((String::new(), target.to_owned()));
                }
                i += 3 + end_rel + 2;
                continue;
            }
        }
        // 2. Markdown image `![alt](src)`
        if line[i..].starts_with("![") {
            if let Some((alt, src, consumed)) = parse_md_image_at(&line[i..]) {
                if !src.is_empty() {
                    found.push((alt, src));
                }
                i += consumed;
                continue;
            }
        }
        // 3. HTML `<img ... src="..." ...>`
        if line[i..].len() >= 5 && line.as_bytes()[i] == b'<' {
            let tail = &line[i..];
            if tail
                .get(1..5)
                .is_some_and(|tag| tag.eq_ignore_ascii_case("img "))
            {
                if let Some(close_rel) = tail.find('>') {
                    let tag_str = &tail[..=close_rel];
                    if let Some(src) = extract_html_attr(tag_str, "src") {
                        let alt = extract_html_attr(tag_str, "alt").unwrap_or_default();
                        found.push((alt, src));
                    }
                    i += close_rel + 1;
                    continue;
                }
            }
        }
        let step = line[i..].chars().next().map_or(1, char::len_utf8);
        i += step;
    }
    found
}

fn parse_md_image_at(s: &str) -> Option<(String, String, usize)> {
    if !s.starts_with("![") {
        return None;
    }
    let mut depth = 1usize;
    let mut close_bracket = None;
    let mut chars = s[2..].char_indices();
    while let Some((idx, ch)) = chars.next() {
        if ch == '\\' {
            let _ = chars.next();
            continue;
        }
        if ch == '[' {
            depth += 1;
        } else if ch == ']' {
            depth -= 1;
            if depth == 0 {
                close_bracket = Some(2 + idx);
                break;
            }
        }
    }
    let cb = close_bracket?;
    let alt = s[2..cb].to_owned();
    let after_cb = s.get(cb + 1..)?;
    if !after_cb.starts_with('(') {
        return None;
    }
    let inner_start = cb + 2;
    let rest = &s[inner_start..];
    if let Some(stripped) = rest.trim_start().strip_prefix('<') {
        let lead_ws = rest.len() - rest.trim_start().len();
        let angle_close = stripped.find('>')?;
        let url = stripped[..angle_close].trim().to_owned();
        let after_angle = &stripped[angle_close + 1..];
        let close_paren = after_angle.find(')')?;
        let total = inner_start + lead_ws + 1 + angle_close + 1 + close_paren + 1;
        return Some((alt, url, total));
    }
    let mut paren_depth = 1usize;
    let mut close_paren = None;
    for (idx, ch) in rest.char_indices() {
        if ch == '(' {
            paren_depth += 1;
        } else if ch == ')' {
            paren_depth -= 1;
            if paren_depth == 0 {
                close_paren = Some(idx);
                break;
            }
        }
    }
    let cp = close_paren?;
    let raw_inside = rest[..cp].trim();
    // Strip optional title `"title"` or `'title'`
    let url = raw_inside
        .split_whitespace()
        .next()
        .unwrap_or(raw_inside)
        .trim()
        .to_owned();
    Some((alt, url, inner_start + cp + 1))
}

fn extract_html_attr(tag: &str, attr_name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{attr_name}=");
    let pos = lower.find(&needle)?;
    let rest = tag[pos + needle.len()..].trim_start();
    if let Some(quote) = rest.chars().next().filter(|&c| c == '"' || c == '\'') {
        let body = &rest[quote.len_utf8()..];
        let end = body.find(quote)?;
        Some(body[..end].trim().to_owned())
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        Some(rest[..end].trim().to_owned())
    }
}

fn resolve_local_note_image(note_dir: &Path, norm_ws: &Path, raw_src: &str) -> Option<PathBuf> {
    let raw_trimmed = raw_src.trim();
    let trimmed = raw_trimmed
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(raw_trimmed)
        .trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("inkcove://")
    {
        return None;
    }
    let clean = percent_decode_basic(trimmed.strip_prefix("file:///").unwrap_or(trimmed));
    let candidate = if Path::new(&clean).is_absolute() {
        lexical_normalize(Path::new(&clean))
    } else if clean.starts_with('/') || clean.starts_with('\\') {
        lexical_normalize(&norm_ws.join(clean.trim_start_matches(['/', '\\'])))
    } else {
        let rel_cand = lexical_normalize(&note_dir.join(&clean));
        if rel_cand.exists() || clean.contains('/') || clean.contains('\\') {
            rel_cand
        } else {
            // 裸 Wiki 文件名 `![[17315.png]]` 同时回退查找 `note_dir/assets/17315.png`。
            let in_assets = lexical_normalize(&note_dir.join("assets").join(&clean));
            if in_assets.exists() {
                in_assets
            } else {
                rel_cand
            }
        }
    };
    if !paths::path_is_within(norm_ws, &candidate) {
        return None;
    }
    is_indexable_raster_image(&candidate).then_some(candidate)
}

fn percent_decode_basic(input: &str) -> String {
    crate::mochi_url::percent_decode(input)
}

/// 根据 OCR 词框和 UTF-16 偏移比例估算命中框。没有词框时，在行框内按比例估算。
pub fn compute_match_boxes(line: &OcrLineRecord, spans: &[SearchMatchSpan]) -> Vec<OcrNormBox> {
    if spans.is_empty() {
        return Vec::new();
    }
    if line.words.is_empty() {
        let total_u16 = line.text.encode_utf16().count().max(1) as f32;
        return spans
            .iter()
            .map(|sp| {
                let f0 = (sp.start as f32 / total_u16).clamp(0.0, 1.0);
                let f1 = (sp.end as f32 / total_u16).clamp(f0 + 0.02, 1.0);
                OcrNormBox {
                    x: line.rect.x + line.rect.w * f0,
                    y: line.rect.y,
                    w: line.rect.w * (f1 - f0),
                    h: line.rect.h,
                }
                .clamped()
            })
            .collect();
    }

    // Locate each word's UTF-16 `[w_start, w_end)` inside `line.text`.
    let mut word_ranges: Vec<(u32, u32, OcrNormBox)> = Vec::with_capacity(line.words.len());
    let mut byte_cursor = 0usize;
    let mut u16_cursor = 0u32;
    for w in &line.words {
        if w.text.is_empty() {
            continue;
        }
        if let Some(rel_byte) = line.text[byte_cursor..].find(&w.text) {
            let skipped = &line.text[byte_cursor..byte_cursor + rel_byte];
            u16_cursor += skipped.encode_utf16().count() as u32;
            let w_u16 = w.text.encode_utf16().count() as u32;
            word_ranges.push((u16_cursor, u16_cursor + w_u16, w.rect));
            byte_cursor += rel_byte + w.text.len();
            u16_cursor += w_u16;
        }
    }

    let mut boxes = Vec::new();
    for sp in spans {
        if sp.end <= sp.start {
            continue;
        }
        let mut union_box: Option<(f32, f32, f32, f32)> = None;
        for &(ws, we, wrect) in &word_ranges {
            if we <= sp.start || ws >= sp.end {
                continue;
            }
            let w_len = (we - ws).max(1) as f32;
            let local_s = (sp.start.max(ws) - ws) as f32 / w_len;
            let local_e = (sp.end.min(we) - ws) as f32 / w_len;
            let bx0 = wrect.x + wrect.w * local_s;
            let bx1 = wrect.x + wrect.w * local_e.max(local_s + 0.04);
            let by0 = wrect.y;
            let by1 = wrect.y + wrect.h;
            union_box = Some(match union_box {
                None => (bx0, by0, bx1, by1),
                Some((x0, y0, x1, y1)) => (x0.min(bx0), y0.min(by0), x1.max(bx1), y1.max(by1)),
            });
        }
        if let Some((x0, y0, x1, y1)) = union_box {
            boxes.push(
                OcrNormBox {
                    x: x0,
                    y: y0,
                    w: (x1 - x0).max(0.008),
                    h: (y1 - y0).max(0.008),
                }
                .clamped(),
            );
        } else {
            boxes.push(line.rect.clamped());
        }
    }
    boxes
}

/// 生成直观的搜索结果文案，例如：
/// `命中《深度学习排错.md》第 3 张截图内的文字：RuntimeError: CUDA out of memory`
pub fn format_ocr_hit_preview(
    doc_label: &str,
    ordinal: u32,
    is_pdf_page: bool,
    raw_preview: &str,
    raw_spans: &[SearchMatchSpan],
) -> (String, Vec<SearchMatchSpan>) {
    let prefix = if is_pdf_page {
        format!("命中《{doc_label}》第 {ordinal} 页扫描内的文字：")
    } else {
        format!("命中《{doc_label}》第 {ordinal} 张截图内的文字：")
    };
    let shift = prefix.encode_utf16().count() as u32;
    let shifted = raw_spans
        .iter()
        .map(|sp| SearchMatchSpan {
            start: sp.start.saturating_add(shift),
            end: sp.end.saturating_add(shift),
        })
        .collect();
    (format!("{prefix}{raw_preview}"), shifted)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod normalization_tests {
    use super::*;

    #[test]
    fn normalizes_percent_encoding_slashes_dot_prefix_and_angle_brackets() {
        assert_eq!(
            normalize_image_src_for_match(" <./assets\\my%20diagram%2B1.png> "),
            "assets/my diagram+1.png"
        );
        assert_eq!(
            normalize_image_src_for_match("././assets/my diagram+1.png"),
            "assets/my diagram+1.png"
        );
    }
}

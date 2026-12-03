//! 识别可查看文件类型，并维护图片预览状态和展示信息。
use crate::ui::interaction::{HitList, ScrollState};
use std::path::Path;

use super::draw::{Align, DrawList, TextStyle};
use super::highlight;
use super::icons::Icon;
use super::layout::Rect;
use super::text::{self, Emphasis};
use super::theme::{self, Palette};

/// 按文件名判断用哪个查看器。`Text` 交给编辑器。与 `FileViewer.detectFileType` 同一张表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Base,
    Canvas,
    MindMap,
    Exam,
    Text,
    Image,
    Pdf,
    Document,
    Spreadsheet,
    Presentation,
    LegacyPresentation,
    Code(String),
    Html,
    Link,
    Unsupported,
}

pub fn detect(path: &Path) -> Kind {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if name.ends_with(".link.json") {
        return Kind::Link;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mcb" => Kind::Base,
        "mcanvas" => Kind::Canvas,
        "mm" => Kind::MindMap,
        "exam" => Kind::Exam,
        "md" | "markdown" | "mc" | "txt" => Kind::Text,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" | "ico" => Kind::Image,
        "pdf" => Kind::Pdf,
        "doc" | "docx" => Kind::Document,
        "xls" | "xlsx" => Kind::Spreadsheet,
        "pptx" => Kind::Presentation,
        "ppt" => Kind::LegacyPresentation,
        "html" | "htm" => Kind::Html,
        "js" | "jsx" | "ts" | "tsx" | "py" | "rb" | "java" | "c" | "cpp" | "cs" | "go" | "rs"
        | "php" | "css" | "scss" | "json" | "xml" | "yaml" | "yml" | "sh" | "bash" | "sql"
        | "swift" | "kt" | "r" | "diff" => Kind::Code(code_language(&ext)),
        _ => Kind::Unsupported,
    }
}

/// `CodeViewer.getLanguageFromExtension`。
pub fn code_language(ext: &str) -> String {
    match ext {
        "js" | "jsx" => "javascript",
        "ts" | "tsx" => "typescript",
        "py" => "python",
        "rb" => "ruby",
        "java" => "java",
        "c" => "c",
        "cpp" => "cpp",
        "cs" => "csharp",
        "go" => "go",
        "rs" => "rust",
        "php" => "php",
        "css" => "css",
        "scss" => "scss",
        "json" => "json",
        "xml" => "xml",
        "yaml" | "yml" => "yaml",
        "md" => "markdown",
        "sh" | "bash" => "bash",
        "sql" => "sql",
        "swift" => "swift",
        "kt" => "kotlin",
        "r" => "r",
        _ => "plaintext",
    }
    .to_owned()
}

/// `formatFileSize`：B / KB / MB，保留两位。
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.2} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

// ---------- 状态 ----------

#[derive(Debug, Clone, PartialEq)]
pub struct ImageState {
    pub scale: f32,
    /// 0 / 90 / 180 / 270。
    pub rotation: u16,
    pub offset: (f32, f32),
    pub natural: Option<(u32, u32)>,
    pub file_size: u64,
    pub dragging: Option<(f32, f32)>,
}

impl ImageState {
    pub fn new(natural: Option<(u32, u32)>, file_size: u64) -> Self {
        ImageState {
            scale: 1.0,
            rotation: 0,
            offset: (0.0, 0.0),
            natural,
            file_size,
            dragging: None,
        }
    }
    pub fn zoom_in(&mut self) {
        self.scale = (self.scale * 1.2).min(5.0);
    }
    pub fn zoom_out(&mut self) {
        self.scale = (self.scale / 1.2).max(0.1);
    }
    pub fn rotate(&mut self) {
        self.rotation = (self.rotation + 90) % 360;
    }
    pub fn reset(&mut self) {
        *self = ImageState {
            scale: 1.0,
            rotation: 0,
            offset: (0.0, 0.0),
            ..self.clone()
        };
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodeState {
    pub language: String,
    pub lines: Vec<String>,
    pub tokens: Vec<Vec<highlight::Span>>,
    pub scroll: f32,
    /// 「Copied!」提示的截止时刻（毫秒时间戳）；`None` 显示「Copy」。
    pub copied_until: Option<u64>,
}

impl CodeState {
    pub fn new(language: &str, content: &str) -> Self {
        let lines: Vec<String> = content
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
            .collect();
        let tokens = highlight::highlight(language, &lines);
        CodeState {
            language: language.to_owned(),
            lines,
            tokens,
            scroll: 0.0,
            copied_until: None,
        }
    }
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinkState {
    pub content: String,
    pub scroll: f32,
    pub busy: bool,
    pub title: String,
    pub description: String,
    pub url: String,
    pub cached: bool,
    pub cached_at: Option<String>,
}

impl LinkState {
    /// `.link.json`：`{ url, title, description, favicon, cached, cachedAt }`。
    pub fn parse(json: &str, fallback_title: &str) -> Option<LinkState> {
        let v: serde_json::Value = serde_json::from_str(json).ok()?;
        let url = v.get("url")?.as_str()?.to_owned();
        Some(LinkState {
            content: String::new(),
            scroll: 0.0,
            busy: false,
            title: v
                .get("title")
                .and_then(|t| t.as_str())
                .filter(|t| !t.is_empty())
                .unwrap_or(fallback_title)
                .to_owned(),
            description: v
                .get("description")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_owned(),
            url,
            cached: v.get("cached").and_then(|c| c.as_bool()).unwrap_or(false),
            cached_at: v
                .get("cachedAt")
                .and_then(|c| c.as_str())
                .map(str::to_owned),
        })
    }
}

/// PDF：页面尺寸来自工作线程，位图按需渲染（`pdf.rs`）。
#[derive(Debug, Clone, PartialEq)]
pub struct PdfState {
    pub annotations: super::pdf_annotations::State,
    /// 每页的 DIP 尺寸（96 DPI）。为空表示还在加载。
    pub sizes: Vec<(f32, f32)>,
    /// 每页位图是否已渲染好（像素尺寸）。
    pub ready: Vec<Option<(u32, u32)>>,
    /// 已向工作线程要过的页（避免每帧重发）。
    pub requested: Vec<bool>,
    /// 每页当前请求的倍率，用于丢弃倍率变化前迟到的渲染结果。
    pub requested_scale: Vec<Option<f32>>,
    /// 当前保留的 PNG 源字节数；PDF 源由视图层显式管理生命周期。
    pub cached_png_bytes: Vec<usize>,
    pub loading: bool,
    pub error: Option<String>,
    pub scroll: f32,
    pub zoom: f32,
    pub resume_page: Option<usize>,
    pub document_path: Option<std::path::PathBuf>,
    pub converting: bool,
}

impl PdfState {
    pub fn new() -> Self {
        PdfState {
            annotations: super::pdf_annotations::State::default(),
            sizes: Vec::new(),
            ready: Vec::new(),
            requested: Vec::new(),
            requested_scale: Vec::new(),
            cached_png_bytes: Vec::new(),
            loading: true,
            error: None,
            scroll: 0.0,
            zoom: 1.0,
            resume_page: None,
            document_path: None,
            converting: false,
        }
    }

    pub fn loaded(&mut self, sizes: Vec<(f32, f32)>) {
        let n = sizes.len();
        self.sizes = sizes;
        self.ready = vec![None; n];
        self.requested = vec![false; n];
        self.requested_scale = vec![None; n];
        self.cached_png_bytes = vec![0; n];
        self.loading = false;
        self.error = None;
    }

    pub fn page_count(&self) -> usize {
        self.sizes.len()
    }
    pub fn zoom_by(&mut self, body: Rect, factor: f32) -> bool {
        let page = pdf_current_page(body, self).saturating_sub(1);
        let zoom = (self.zoom * factor).clamp(0.5, 3.0);
        if zoom == self.zoom {
            return false;
        }
        self.zoom = zoom;
        self.ready.fill(None);
        self.requested.fill(false);
        self.requested_scale.fill(None);
        self.cached_png_bytes.fill(0);
        if let Some(r) = pdf_page_rects(body, self).get(page) {
            self.scroll = (r.top - body.top - PDF_LABEL_H).max(0.0);
        }
        true
    }

    /// 位图键：`mem://pdf/<路径>#<页>`。
    pub fn page_key(path: &Path, index: usize) -> String {
        format!("mem://pdf/{}#{index}", path.to_string_lossy())
    }
}

impl Default for PdfState {
    fn default() -> Self {
        Self::new()
    }
}
/// 一个打开着的查看器标签的内容。
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Base(super::base_view::State),
    Canvas(super::canvas_view::State),
    MindMap(super::mindmap_view::State),
    Exam(super::exam_view::State),
    Spreadsheet(super::sheet_view::State),
    Image(ImageState),
    Code(CodeState),
    Link(LinkState),
    Pdf(PdfState),
    /// 声明了 `mochi-interactive` 的 HTML 互动页面。
    Interactive(super::interactive::State),
    /// 不支持 / 读不出来：`message` 为 `Some` 时是错误页。
    Unsupported {
        message: Option<String>,
    },
}

fn load_parsed<T>(
    path: &Path,
    error_key: &str,
    parse: impl FnOnce(String) -> anyhow::Result<T>,
    wrap: impl FnOnce(T) -> Content,
) -> Content {
    match std::fs::read_to_string(path)
        .map_err(anyhow::Error::from)
        .and_then(parse)
    {
        Ok(state) => wrap(state),
        Err(error) => Content::Unsupported {
            message: Some(mochi_i18n::message(
                error_key,
                &[("error", error.to_string())],
            )),
        },
    }
}

/// 读文件并建好内容。读盘只在这里发生一次。
pub fn load(path: &Path, kind: &Kind) -> Content {
    match kind {
        Kind::Base => load_parsed(
            path,
            "surfaces.viewer.base",
            super::base_view::State::parse,
            |mut state| {
                if let Some(folder) =
                    mochi_core::folder_base::bound_folder_path(path, &state.document)
                {
                    let before = state.document.clone();
                    mochi_core::folder_base::set_folder_base_self_file(path, &mut state.document);
                    let synced = mochi_core::folder_base::sync_folder_to_base_dir(
                        &folder,
                        &mut state.document,
                        |_| None,
                    );
                    if synced || !mochi_core::base::same_document_content(&before, &state.document)
                    {
                        state.saved_document = state.document.clone();
                        if let Ok(synced_raw) =
                            mochi_core::base::serialize_base_document(&state.document)
                        {
                            if synced_raw != state.saved_raw {
                                let _ = mochi_core::files::FileService::new()
                                    .write_file_safe(path, &synced_raw)
                                    .or_else(|_| std::fs::write(path, &synced_raw));
                            }
                            state.saved_raw = synced_raw;
                        }
                    }
                }
                Content::Base(state)
            },
        ),
        Kind::Canvas => load_parsed(
            path,
            "surfaces.viewer.canvas",
            |raw| super::canvas_view::State::parse(&raw),
            |mut state| {
                state.set_context_paths(None, Some(path.to_path_buf()));
                Content::Canvas(state)
            },
        ),
        Kind::MindMap => load_parsed(
            path,
            "surfaces.viewer.mindmap",
            |raw| super::mindmap_view::State::parse(&raw),
            Content::MindMap,
        ),
        Kind::Exam => match std::fs::read_to_string(path) {
            Ok(raw) => Content::Exam(super::exam_view::State::new(raw)),
            Err(e) => Content::Unsupported {
                message: Some(e.to_string()),
            },
        },
        Kind::Image => {
            let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            Content::Image(ImageState::new(super::imginfo::dimensions(path), size))
        }
        Kind::Code(lang) => match std::fs::read_to_string(path) {
            Ok(s) => Content::Code(CodeState::new(lang, &s)),
            Err(e) => Content::Unsupported {
                message: Some(mochi_i18n::message(
                    "ui.viewer.failed_load_code",
                    &[("error", e.to_string())],
                )),
            },
        },
        Kind::Link => {
            let stem = path
                .file_name()
                .map(|n| n.to_string_lossy().replace(".link.json", ""))
                .unwrap_or_default();
            match std::fs::read_to_string(path)
                .ok()
                .and_then(|s| LinkState::parse(&s, &stem))
            {
                Some(l) => Content::Link(l),
                None => Content::Unsupported {
                    message: Some(mochi_i18n::text("ui.viewer.failed_load_link").to_owned()),
                },
            }
        }
        Kind::Pdf => {
            let mut s = PdfState::new();
            s.annotations.items =
                mochi_core::sidecars::load_pdf_annotations(&path.to_string_lossy()).annotations;
            Content::Pdf(s)
        }
        Kind::Document | Kind::Presentation | Kind::LegacyPresentation => {
            Content::Pdf(PdfState::new())
        }
        Kind::Spreadsheet => Content::Spreadsheet(super::sheet_view::State {
            loading: true,
            ..Default::default()
        }),
        Kind::Html if super::interactive::is_interactive_file(path) => {
            Content::Interactive(super::interactive::State::load(path))
        }
        _ => Content::Unsupported { message: None },
    }
}

/// 任意文件通用加载结果：供右键菜单「通过墨池打开」与外部拖放预览使用。
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum UniversalLoad {
    EditableText { content: String, source_mode: bool },
    Viewer(Content),
}

const MAX_UNIVERSAL_TEXT_BYTES: u64 = 16 * 1024 * 1024;
const BINARY_HEX_PREVIEW_BYTES: usize = 4096;

fn extra_code_language(path: &Path) -> Option<&'static str> {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if matches!(file_name.as_str(), "dockerfile" | "containerfile") {
        return Some("bash");
    }
    if matches!(file_name.as_str(), "makefile" | "gnumakefile") {
        return Some("bash");
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    Some(match ext.as_str() {
        "html" | "htm" | "xhtml" | "vue" | "svelte" => "xml",
        "jsonc" | "json5" | "geojson" => "json",
        "h" | "hh" => "c",
        "hpp" | "hxx" | "cc" | "cxx" => "cpp",
        "toml" | "ini" | "cfg" | "conf" | "properties" | "editorconfig" => "yaml",
        "ps1" | "psm1" | "psd1" | "bat" | "cmd" | "zsh" | "fish" => "bash",
        "lua" | "zig" | "dart" | "scala" | "groovy" | "gradle" | "Lock" => "plaintext",
        _ => return None,
    })
}

fn decode_text_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(&bytes[3..])
            .ok()
            .filter(|text| !text.contains('\0'))
            .map(str::to_owned);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) && bytes.len().is_multiple_of(2) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        return String::from_utf16(&units)
            .ok()
            .filter(|text| !text.contains('\0'));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len().is_multiple_of(2) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
            .collect();
        return String::from_utf16(&units)
            .ok()
            .filter(|text| !text.contains('\0'));
    }
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return None;
    }
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

fn format_binary_hex_preview(path: &Path, sample: &[u8], total_bytes: u64) -> String {
    use std::fmt::Write;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let mut out = String::new();
    let _ = writeln!(out, "// {} ({})", name, format_size(total_bytes));
    if total_bytes > sample.len() as u64 {
        let _ = writeln!(
            out,
            "// {}",
            mochi_i18n::message(
                "ui.viewer.binary_preview_truncated",
                &[
                    ("shown", sample.len().to_string()),
                    ("total", format_size(total_bytes)),
                ],
            )
        );
    } else {
        let _ = writeln!(
            out,
            "// {}",
            mochi_i18n::text("ui.viewer.binary_preview_header")
        );
    }
    out.push('\n');
    if sample.is_empty() {
        out.push_str("(0 B)");
        return out;
    }
    for (row_idx, chunk) in sample.chunks(16).enumerate() {
        let offset = row_idx * 16;
        let _ = write!(out, "{offset:08x}  ");
        for i in 0..16 {
            if let Some(byte) = chunk.get(i) {
                let _ = write!(out, "{byte:02x} ");
            } else {
                out.push_str("   ");
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        for &byte in chunk {
            let ch = if (0x20..=0x7E).contains(&byte) {
                byte as char
            } else {
                '.'
            };
            out.push(ch);
        }
        out.push_str("|\n");
    }
    out
}

/// 尝试以最佳方式加载任意磁盘文件：
/// - 原生支持格式（笔记、多维表格、画布、导图、试卷、图片、PDF、表格、代码、互动页）走各自原生视图；
/// - 其余扩展名的 UTF-8 / UTF-16 文本文件进入可编辑文本/代码视图；
/// - 二进制文件或超大文件只读取头部字节，用于十六进制预览。
pub fn load_universal(path: &Path) -> Option<UniversalLoad> {
    use std::io::Read;
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let total_bytes = metadata.len();
    let kind = detect(path);
    match &kind {
        Kind::Text => {
            if total_bytes <= MAX_UNIVERSAL_TEXT_BYTES {
                if let Ok(bytes) = std::fs::read(path) {
                    if let Some(text) = decode_text_bytes(&bytes) {
                        return Some(UniversalLoad::EditableText {
                            content: text,
                            source_mode: false,
                        });
                    }
                }
            }
        }
        Kind::Html if super::interactive::is_interactive_file(path) => {
            return Some(UniversalLoad::Viewer(Content::Interactive(
                super::interactive::State::load(path),
            )));
        }
        Kind::Html => {
            if total_bytes <= MAX_UNIVERSAL_TEXT_BYTES {
                if let Ok(bytes) = std::fs::read(path) {
                    if let Some(text) = decode_text_bytes(&bytes) {
                        return Some(UniversalLoad::Viewer(Content::Code(CodeState::new(
                            "xml", &text,
                        ))));
                    }
                }
            }
        }
        Kind::Unsupported => {
            if total_bytes <= MAX_UNIVERSAL_TEXT_BYTES {
                if let Ok(bytes) = std::fs::read(path) {
                    if let Some(text) = decode_text_bytes(&bytes) {
                        if let Some(lang) = extra_code_language(path) {
                            return Some(UniversalLoad::Viewer(Content::Code(CodeState::new(
                                lang, &text,
                            ))));
                        }
                        return Some(UniversalLoad::EditableText {
                            content: text,
                            source_mode: true,
                        });
                    }
                }
            }
        }
        _ => {
            return Some(UniversalLoad::Viewer(load(path, &kind)));
        }
    }

    let mut file = std::fs::File::open(path).ok()?;
    let mut sample = Vec::with_capacity(BINARY_HEX_PREVIEW_BYTES.min(total_bytes as usize));
    let _ = (&mut file)
        .take(BINARY_HEX_PREVIEW_BYTES as u64)
        .read_to_end(&mut sample);
    let hex = format_binary_hex_preview(path, &sample, total_bytes);
    Some(UniversalLoad::Viewer(Content::Code(CodeState::new(
        "plaintext",
        &hex,
    ))))
}

// ---------- PDF 页面几何 ----------

/// 页面列：`px-6 py-5`，页与页 `gap-4`，每页上方 `text-[11px]` 的「第 N 页」标签 + `gap-1`。
pub const PDF_PAD_X: f32 = 24.0;
pub const PDF_PAD_Y: f32 = 20.0;
pub const PDF_GAP: f32 = 16.0;
pub const PDF_LABEL_H: f32 = 16.0 + 4.0;
/// pdf.js 默认按 800 宽渲染（`pageState?.width ?? 800`）。
pub const PDF_DEFAULT_WIDTH: f32 = 800.0;
const PDF_TOOLBAR_H: f32 = 40.0 + 1.0;

/// 每一页在内容坐标（未滚动）里的矩形，按容器宽度与缩放算。
pub fn pdf_page_rects(body: Rect, s: &PdfState) -> Vec<Rect> {
    let avail = (body.width() - PDF_PAD_X * 2.0).max(100.0);
    let mut y = body.top + PDF_PAD_Y;
    let mut out = Vec::with_capacity(s.sizes.len());
    for (w, h) in &s.sizes {
        let display_w = PDF_DEFAULT_WIDTH.min(avail) * s.zoom;
        let display_h = (h / w.max(1.0)) * display_w;
        let left = (body.left + body.right) / 2.0 - display_w / 2.0;
        y += PDF_LABEL_H;
        out.push(Rect::new(left, y, left + display_w, y + display_h));
        y += display_h + PDF_GAP;
    }
    out
}

pub fn pdf_content_height(body: Rect, s: &PdfState) -> f32 {
    match pdf_page_rects(body, s).last() {
        Some(last) => last.bottom - body.top + PDF_PAD_Y,
        None => 0.0,
    }
}

/// 当前滚动位置下可见的页（含上下各一页的预取）。
pub fn pdf_visible_pages(body: Rect, s: &PdfState) -> Vec<usize> {
    let rects = pdf_page_rects(body, s);
    let mut visible: Vec<usize> = rects
        .iter()
        .enumerate()
        .filter(|(_, r)| r.bottom - s.scroll >= body.top && r.top - s.scroll <= body.bottom)
        .map(|(i, _)| i)
        .collect();
    if let (Some(&first), Some(&last)) = (visible.first(), visible.last()) {
        if first > 0 {
            visible.insert(0, first - 1);
        }
        if last + 1 < rects.len() {
            visible.push(last + 1);
        }
    }
    visible
}

/// 视口中央落在第几页（1 起）。工具栏的页码显示用。
pub fn pdf_current_page(body: Rect, s: &PdfState) -> usize {
    let mid = body.top + body.height() / 2.0 + s.scroll;
    let rects = pdf_page_rects(body, s);
    rects
        .iter()
        .position(|r| mid < r.bottom + PDF_GAP / 2.0)
        .map(|i| i + 1)
        .unwrap_or(rects.len())
}

// ---------- 排版与绘制 ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Canvas(super::canvas_view::Hit),
    MindMap(super::mindmap_view::Hit),
    ZoomIn,
    ZoomOut,
    Rotate,
    Reset,
    /// 图片区：按下开始拖动。
    ImageCanvas,
    Copy,
    OpenExternal,
    OpenLink,
    RefreshCache,
    Body,
    /// PDF 工具栏的标注工具。
    PdfTool(&'static str),
    PdfReload,
    PdfShowInFolder,
    PdfOpenExternal,
    PdfPrev,
    PdfNext,
    PdfEditText,
    PdfPage,
    Sheet(super::sheet_view::Hit),
    Base(super::base_view::Hit),
    Exam(super::exam_view::Hit),
    Interactive(super::interactive::Hit),
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub entries: Vec<(Rect, Hit)>,
    pub body: Rect,
    pub content_height: f32,
    pub area: Rect,
    pub base: Option<super::base_view::Layout>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        HitList::new(&self.entries).last_at(x, y).map(|(_, h)| *h)
    }
    pub fn max_scroll(&self) -> f32 {
        ScrollState::new(self.content_height, self.body.height()).max_offset()
    }
}

const TOOLBAR_H: f32 = 8.0 + 32.0 + 8.0 + 1.0;
const BUTTON: f32 = 32.0;
const CODE_LINE_H: f32 = 24.0;

fn link_cache_key(l: &LinkState) -> &'static str {
    if l.busy {
        "ui.viewer.caching"
    } else if l.cached {
        "ui.viewer.refresh_cache"
    } else {
        "ui.viewer.cache_content"
    }
}

pub fn layout(area: Rect, content: &Content) -> Layout {
    let mut lay = Layout {
        area,
        ..Layout::default()
    };
    if area.is_empty() {
        return lay;
    }
    match content {
        Content::Base(s) => {
            let l = super::base_view::layout(s, area);
            lay.entries = l.entries.iter().map(|&(r, h)| (r, Hit::Base(h))).collect();
            lay.body = l.body;
            lay.content_height = l.max_y + l.body.height();
            lay.base = Some(l);
        }
        Content::Canvas(s) => {
            let l = super::canvas_view::layout(s, area);
            lay.entries = l
                .entries
                .into_iter()
                .map(|(r, h)| (r, Hit::Canvas(h)))
                .collect();
            lay.body = l.body;
        }
        Content::MindMap(s) => {
            let l = super::mindmap_view::layout(s, area);
            lay.entries = l
                .entries
                .into_iter()
                .map(|(r, h)| (r, Hit::MindMap(h)))
                .collect();
            lay.body = l.body;
        }
        Content::Interactive(s) => {
            let (entries, body, height) = s.layout_entries(area);
            lay.entries = entries
                .into_iter()
                .map(|(r, h)| (r, Hit::Interactive(h)))
                .collect();
            lay.body = body;
            lay.content_height = height;
        }
        Content::Exam(s) => {
            let l = super::exam_view::layout(s, area);
            lay.entries = l
                .entries
                .into_iter()
                .map(|(r, h)| (r, Hit::Exam(h)))
                .collect();
            lay.body = l.body;
            lay.content_height = l.height;
        }
        Content::Spreadsheet(s) => {
            let l = super::sheet_view::layout(s, area);
            lay.entries = l
                .entries
                .into_iter()
                .map(|(r, h)| (r, Hit::Sheet(h)))
                .collect();
            lay.body = l.body;
            lay.content_height = l.max_y + l.body.height();
        }
        Content::Image(_) => {
            let top = area.top + 8.0;
            let mut x = area.left + 8.0;
            for hit in [Hit::ZoomIn, Hit::ZoomOut, Hit::Rotate, Hit::Reset] {
                lay.entries
                    .push((Rect::new(x, top, x + BUTTON, top + BUTTON), hit));
                x += BUTTON + 8.0;
            }
            lay.body = Rect::new(area.left, area.top + TOOLBAR_H, area.right, area.bottom);
            lay.entries.push((lay.body, Hit::ImageCanvas));
        }
        Content::Code(c) => {
            let copy_text_w =
                text::measure(mochi_i18n::text("ui.viewer.copy"), TextStyle::Label).max(
                    text::measure(mochi_i18n::text("ui.viewer.copied"), TextStyle::Label),
                );
            let copy_w = (copy_text_w + 48.0).max(72.0);
            let top = area.top + 8.0;
            lay.entries.push((
                Rect::new(
                    area.right - 8.0 - copy_w,
                    top,
                    area.right - 8.0,
                    top + BUTTON,
                ),
                Hit::Copy,
            ));
            lay.body = Rect::new(area.left, area.top + TOOLBAR_H, area.right, area.bottom);
            lay.entries.push((lay.body, Hit::Body));
            lay.content_height = 16.0 + c.lines.len() as f32 * CODE_LINE_H + 16.0;
        }
        Content::Link(l) => {
            // 卡片 `p-6`，内容 `max-w-3xl`（768）居中；按钮 `px-4 py-2` → 40 高
            let inner_w = 768.0f32.min(area.width() - 48.0);
            let left = area.left + (area.width() - inner_w) / 2.0;
            let mut y = area.top + 24.0;
            let title_height = TextStyle::Display.line_height().max(36.0);
            y += (title_height + 4.0).max(40.0); // 标题 + 标题后的留白
            if !l.description.is_empty() {
                y += 24.0 + 16.0;
            }
            y += 20.0 + 16.0; // url 行 + mb-4
            let text_left = left + 40.0 + 16.0;
            let open_w = text::measure(
                mochi_i18n::text("ui.viewer.open_in_browser"),
                TextStyle::Label,
            ) + 56.0;
            let cache_w =
                text::measure(mochi_i18n::text(link_cache_key(l)), TextStyle::Label) + 56.0;
            lay.entries.push((
                Rect::new(text_left, y, text_left + open_w, y + 40.0),
                Hit::OpenLink,
            ));
            lay.entries.push((
                Rect::new(
                    text_left + open_w + 8.0,
                    y,
                    text_left + open_w + 8.0 + cache_w,
                    y + 40.0,
                ),
                Hit::RefreshCache,
            ));
            y += 40.0;
            if l.cached_at.is_some() {
                y += 8.0 + 16.0;
            }
            lay.body = Rect::new(area.left, y + 24.0 + 1.0, area.right, area.bottom);
            lay.entries.push((lay.body, Hit::Body));
            lay.content_height = 48.0
                + text::wrap_runs(
                    &[text::Run::plain(&l.content)],
                    TextStyle::Body,
                    lay.body.width().min(816.0) - 48.0,
                )
                .len() as f32
                    * TextStyle::Body.line_height();
        }
        Content::Pdf(s) => {
            // 窄主栏分成标题/页码与工具两行，所有命中区都留在主栏内。
            let compact = area.width() < 720.0;
            let count = 8 + usize::from(s.annotations.selected().is_some_and(|a| a.kind == "text"));
            let button = if compact {
                ((area.width() - 33.0 - count as f32 * 4.0) / count as f32).clamp(16.0, 32.0)
            } else {
                32.0
            };
            let top = area.top + 4.0 + if compact { 40.0 } else { 0.0 };
            let mut x = area.right - 12.0;
            for hit in [Hit::PdfOpenExternal, Hit::PdfShowInFolder, Hit::PdfReload] {
                lay.entries
                    .push((Rect::new(x - button, top, x, top + 32.0), hit));
                x -= button + 4.0;
            }
            x -= 4.0 + 1.0 + 4.0; // mx-1 分隔线
            if s.annotations.selected().is_some_and(|a| a.kind == "text") {
                lay.entries
                    .push((Rect::new(x - button, top, x, top + 32.0), Hit::PdfEditText));
                x -= button + 4.0;
            }
            for tool in [
                "surfaces.pdf.tool.delete",
                "surfaces.pdf.tool.text",
                "surfaces.pdf.tool.rect",
                "surfaces.pdf.tool.circle",
                "surfaces.pdf.tool.select",
            ] {
                lay.entries.push((
                    Rect::new(x - button, top, x, top + 32.0),
                    Hit::PdfTool(tool),
                ));
                x -= button + 4.0;
            }
            // 页码：「‹ 3 / 12 ›」，用前后翻页按钮切换
            x -= 8.0;
            if compact {
                x = area.right - 12.0;
            }
            let page_top = area.top + 6.0;
            lay.entries.push((
                Rect::new(x - 28.0, page_top, x, page_top + 28.0),
                Hit::PdfNext,
            ));
            lay.entries.push((
                Rect::new(x - 88.0, page_top, x - 28.0, page_top + 28.0),
                Hit::PdfPage,
            ));
            x -= 28.0 + 56.0 + 4.0;
            lay.entries.push((
                Rect::new(x - 28.0, page_top, x, page_top + 28.0),
                Hit::PdfPrev,
            ));
            lay.body = Rect::new(
                area.left,
                area.top + PDF_TOOLBAR_H + if compact { 40.0 } else { 0.0 },
                area.right,
                area.bottom,
            );
            lay.entries.push((lay.body, Hit::Body));
            lay.content_height = pdf_content_height(lay.body, s);
        }
        Content::Unsupported { message: None } => {
            // 居中的按钮：`px-4 py-2` 40 高
            let w = text::measure(
                mochi_i18n::text("ui.viewer.open_external"),
                TextStyle::Label,
            ) + 56.0;
            let cx = (area.left + area.right) / 2.0;
            let cy = (area.top + area.bottom - 41.0) / 2.0;
            // 图标 80 + mb-4 + 标题 28 + mb-2 + 说明 24 + mb-6 + 按钮 40 = 212 → 从中心往上摆
            let block_top = cy - 106.0;
            lay.entries.push((
                Rect::from_size(cx - w / 2.0, block_top + 172.0, w, 40.0),
                Hit::OpenExternal,
            ));
            lay.body = Rect::new(area.left, area.top, area.right, area.bottom - 41.0);
        }
        Content::Unsupported { message: Some(_) } => {
            lay.body = area;
        }
    }
    lay
}

pub struct Model<'a> {
    pub content: &'a Content,
    pub path: &'a Path,
    /// 图片的解析后路径（与 `DrawCmd::Image` 的 src 一致）。
    pub image_src: &'a str,
    pub now_ms: u64,
    pub hover: Option<Hit>,
}

pub fn paint(list: &mut DrawList, area: Rect, lay: &Layout, m: &Model, p: &Palette) {
    if area.is_empty() {
        return;
    }
    list.push_clip(area);
    if !matches!(m.content, Content::Base(_)) {
        list.rect(area, p.background);
    }
    match m.content {
        Content::Base(s) => {
            if let Some(l) = lay.base.as_ref().filter(|_| lay.area == area) {
                super::base_view::paint(list, area, s, l, p);
            } else {
                let l = super::base_view::layout(s, area);
                super::base_view::paint(list, area, s, &l, p);
            }
        }
        Content::Canvas(s) => {
            let l = super::canvas_view::layout(s, area);
            let hover = m.hover.and_then(|hit| match hit {
                Hit::Canvas(hit) => Some(hit),
                _ => None,
            });
            super::canvas_view::paint(list, area, s, &l, hover, p);
        }
        Content::MindMap(s) => {
            let l = super::mindmap_view::layout(s, area);
            let hover = m.hover.and_then(|hit| match hit {
                Hit::MindMap(hit) => Some(hit),
                _ => None,
            });
            super::mindmap_view::paint(list, area, s, &l, hover, p);
        }
        Content::Exam(s) => {
            let l = super::exam_view::layout(s, area);
            super::exam_view::paint(list, area, s, &l, p);
        }
        Content::Interactive(s) => {
            let hover = m.hover.and_then(|hit| match hit {
                Hit::Interactive(hit) => Some(hit),
                _ => None,
            });
            s.paint(list, area, hover, p);
        }
        Content::Spreadsheet(s) => {
            let l = super::sheet_view::layout(s, area);
            let name = m.path.file_name().unwrap_or_default().to_string_lossy();
            super::sheet_view::paint(list, area, s, &l, &name, p);
        }
        Content::Image(s) => paint_image(list, area, lay, s, m, p),
        Content::Code(c) => paint_code(list, area, lay, c, m, p),
        Content::Link(l) => paint_link(list, area, lay, l, m, p),
        Content::Pdf(s) => paint_pdf(list, area, lay, s, m, p),
        Content::Unsupported { message: Some(msg) } => {
            let row = Rect::new(
                area.left,
                (area.top + area.bottom) / 2.0 - 12.0,
                area.right,
                (area.top + area.bottom) / 2.0 + 12.0,
            );
            let w = text::measure(msg, TextStyle::Body) + 28.0;
            let left = (area.left + area.right) / 2.0 - w / 2.0;
            list.icon_centered(
                Rect::new(left, row.top, left + 20.0, row.bottom),
                Icon::ALERT_CIRCLE,
                20.0,
                0xDC2626,
            );
            list.text(
                Rect::new(left + 28.0, row.top, left + w, row.bottom),
                msg.clone(),
                TextStyle::Body,
                0xDC2626,
            );
        }
        Content::Unsupported { message: None } => paint_unsupported(list, area, lay, m, p),
    }
    list.pop_clip();
}

mod painting;
use painting::*;
#[cfg(test)]
mod tests;

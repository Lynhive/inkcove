//! macOS 文档区状态：parse → layout → paint → DrawList → Skia 帧。
//!
//! 这段就是阶段 1 的 `Session` 同一条 L03→L04→L05 无头接线（`render::render`），
//! 只是把「整篇退 PNG」换成「视口 → BGRA 原始像素」给 AppKit 的 CGImage 上屏。
//! 文档数据/排版/绘制都调用单一代码根的 `ui::document`，不另写一套渲染。

use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context, Result};

use crate::render::backend::Backend;
use crate::ui::document::{self, Decoration, Layout};
use crate::ui::draw::{Align, DrawList};
use crate::ui::layout::Rect;
use crate::ui::theme;
use crate::ui::measurement::Backend as _;

/// 一帧的原始像素（BGRA premultiplied，top-down，行距 width_px*4）。
pub struct Frame {
    pub bytes: Vec<u8>,
    pub width_px: u32,
    pub height_px: u32,
}

/// 一条命中：`line` 是 `layout.lines` 下标，`start`/`end` 是「该行所有 run 文本拼起来」
/// 之后的 UTF-8 字节范围（含大小写折叠前的原始文本坐标）。
#[derive(Debug, Clone, Copy)]
pub struct TextMatch {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    /// TableRow：`(cell_index, cell_line_index)`（该格内第几行）；非表格行为 None。
    pub cell: Option<(usize, usize)>,
}

fn runs_text(runs: &[crate::ui::text::Run]) -> String {
    let mut text = String::new();
    for run in runs {
        text.push_str(&run.text);
    }
    text
}

/// 在 `text` 里找 `needle`（已小写）。返回原文字节范围；小写化改变长度时用 lower→原文字节表。
fn text_ranges(needle: &str, text: &str) -> Vec<(usize, usize)> {
    if text.is_empty() || needle.is_empty() {
        return Vec::new();
    }
    let mut lowered = String::with_capacity(text.len());
    let mut map: Vec<usize> = Vec::with_capacity(text.len() + 1);
    for (bi, ch) in text.char_indices() {
        for lc in ch.to_lowercase() {
            lowered.push(lc);
            for _ in 0..lc.len_utf8() {
                map.push(bi);
            }
        }
    }
    map.push(text.len());
    if !lowered.contains(needle) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut search_from = 0usize;
    while search_from < lowered.len() {
        let Some(rel) = lowered[search_from..].find(needle) else {
            break;
        };
        let ls = search_from + rel;
        let le = ls + needle.len();
        out.push((map[ls], map[le]));
        search_from = le.max(ls + 1);
    }
    out
}

/// 一段 runs 里 [start,end) → (起始宽, 结束宽)（相对这一段的行首，按 `measure_runs` 累加）。
fn run_x_range(
    runs: &[crate::ui::text::Run],
    style: crate::ui::draw::TextStyle,
    start: usize,
    end: usize,
) -> Option<(f32, f32)> {
    let mut run_start = 0usize;
    let mut run_x = 0.0f32;
    let mut x0: Option<f32> = None;
    let mut x1: Option<f32> = None;
    for run in runs {
        let run_end = run_start + run.text.len();
        if run_end == run_start {
            continue;
        }
        let width_at = |local: usize| -> f32 {
            let local = local.min(run.text.len());
            let prefix = &run.text[..local];
            if prefix.is_empty() {
                0.0
            } else {
                crate::ui::text::measure_runs(
                    &[crate::ui::text::Run {
                        text: prefix.to_owned(),
                        emphasis: run.emphasis.clone(),
                    }],
                    style,
                )
            }
        };
        if x0.is_none() && start < run_end && end > run_start {
            x0 = Some(run_x + width_at(start.saturating_sub(run_start)));
        }
        if x1.is_none() && end <= run_end && end > run_start {
            x1 = Some(run_x + width_at(end.saturating_sub(run_start)));
        }
        run_x += crate::ui::text::measure_runs(std::slice::from_ref(run), style);
        run_start = run_end;
        if x0.is_some() && x1.is_some() {
            break;
        }
    }
    Some((x0?, x1?))
}

/// 命中在文档坐标系里的矩形（x 已含 viewport 左边距 + line.x）。
pub struct MatchRect {
    pub left: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// 文档里一个互动块的运行时身份（与 Windows `view/document_embeds.rs` 的 Key 同构）。
pub struct EmbedSpec {
    pub key: crate::ui::ai_embeds::Key,
    pub html: std::rc::Rc<str>,
}

/// 标题条 / body 的点击动作（语义与 Windows `view/document_embeds.rs::EmbedAction` 相同）。
/// `Source` / `Select` 里的范围是该 `Document` 自己的 `source`（文稿 = 全文；演示 = 当前 slide）。
pub enum EmbedAction {
    Source(std::ops::Range<usize>),
    Select(std::ops::Range<usize>),
    Run(crate::ui::ai_embeds::Key, std::rc::Rc<str>),
}

/// 一篇已打开文档的解析 + 排版结果（可滚动；width 变化时重排）。
pub struct Document {
    pub path: PathBuf,
    pub source: String,
    pub parsed: document::Parsed,
    pub layout: Layout,
    pub layout_width: f32,
    pub scroll: f32,
    /// 最近一次重排时的视口高度提示（clamp 用；由调用方在变更后修正）。
    pub viewport_height_hint: f32,
    /// 文档内互动块（```mochi-interactive``` / ```mochi-widget```）的运行时池。
    /// 复用 Windows 同一条 `ui::ai_embeds::Pool` → `ui::interactive::State` 管线。
    pub embeds: crate::ui::ai_embeds::Pool,
    /// 按 block 下标对齐的互动块 key/source。
    pub embed_specs: Vec<Option<EmbedSpec>>,
}

fn build_embed_specs(parsed: &document::Parsed, path: &Path) -> Vec<Option<EmbedSpec>> {
    use std::collections::HashMap;
    let mut copies: HashMap<u64, usize> = HashMap::new();
    let mut specs = Vec::with_capacity(parsed.blocks.len());
    for block in &parsed.blocks {
        if let document::Block::Interactive(html) = &block.block {
            let mut hash: u64 = 0xcbf29ce484222325;
            for byte in html.as_bytes() {
                hash ^= *byte as u64;
                hash = hash.wrapping_mul(0x100000001b3);
            }
            let copy = copies.entry(hash).or_insert(0);
            let anchor = *copy;
            *copy += 1;
            specs.push(Some(EmbedSpec {
                key: crate::ui::ai_embeds::Key {
                    session: Some(path.to_string_lossy().into_owned()),
                    message: format!("{hash:016x}"),
                    anchor,
                },
                html: std::rc::Rc::from(html.as_str()),
            }));
        } else {
            specs.push(None);
        }
    }
    specs
}

impl Document {
    pub fn open(backend: &Backend, path: &Path, width: f32) -> Result<Self> {
        let source = std::fs::read_to_string(path)
            .with_context(|| format!("读取文档失败：{}", path.display()))?;
        Ok(Self::from_source(backend, path, source, width))
    }

    pub fn from_source(
        backend: &Backend,
        path: &Path,
        source: String,
        width: f32,
    ) -> Self {
        let t0 = std::time::Instant::now();
        let parsed = document::parse_ranged(&source);
        let t_parse = t0.elapsed().as_secs_f64() * 1000.0;
        let t1 = std::time::Instant::now();
        let layout = Self::layout(backend, path, &parsed, &source, width);
        let t_layout = t1.elapsed().as_secs_f64() * 1000.0;
        let t2 = std::time::Instant::now();
        let embed_specs = build_embed_specs(&parsed, path);
        let t_embed = t2.elapsed().as_secs_f64() * 1000.0;
        eprintln!("[inkcove] document load: parse {t_parse:.0}ms layout {t_layout:.0}ms embeds {t_embed:.0}ms");
        Self {
            path: path.to_path_buf(),
            source,
            parsed,
            layout,
            layout_width: width,
            scroll: 0.0,
            viewport_height_hint: 0.0,
            embeds: crate::ui::ai_embeds::Pool::default(),
            embed_specs,
        }
    }

    fn layout(
        backend: &Backend,
        path: &Path,
        parsed: &document::Parsed,
        source: &str,
        width: f32,
    ) -> Layout {
        let viewport = Rect::new(0.0, 0.0, width.max(1.0), 0.0);
        let content_width = document::content_width(viewport);
        let base_dir = path.parent();
        let images = |src: &str| backend.image_dimensions(src, base_dir);
        document::layout_editor_with_references(
            &parsed.blocks,
            source,
            None,
            content_width,
            &images,
            &parsed.references,
        )
    }

    /// 宽度变化后按新宽度重排（resize 走这里）。
    pub fn relayout(&mut self, backend: &Backend, width: f32, viewport_height: f32) {
        self.viewport_height_hint = viewport_height;
        if (self.layout_width - width).abs() < 0.25 {
            self.layout_width = width;
            self.scroll = self.scroll.clamp(0.0, self.max_scroll(viewport_height));
            return;
        }
        self.layout = Self::layout(backend, &self.path, &self.parsed, &self.source, width);
        self.layout_width = width;
        self.scroll = self.scroll.clamp(0.0, self.max_scroll(viewport_height));
    }

    pub fn max_scroll(&self, viewport_height: f32) -> f32 {
        (self.layout.height - viewport_height.max(0.0)).max(0.0)
    }

    pub fn set_scroll(&mut self, value: f32, viewport_height: f32) {
        self.scroll = value.clamp(0.0, self.max_scroll(viewport_height));
    }

    /// 与 headless `render.rs::background_index` 同口径：跨行卡片的背景行下标。
    pub fn background_index(&self) -> Vec<usize> {
        self.layout
            .lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| {
                matches!(
                    line.decoration,
                    Decoration::Container { .. } | Decoration::CodeHeader { .. }
                )
                .then_some(index)
            })
            .collect()
    }

    fn embed_rect(&self, line: &document::LaidOutLine, area: Rect, scroll: f32) -> Rect {
        Rect::from_size(
            area.left + crate::ui::editor_preferences::current().padding_left + line.x,
            area.top + line.y - scroll,
            (document::content_width(area) - line.x * 2.0).max(40.0),
            line.height,
        )
    }

    /// 文档内互动块：复用 `ui::ai_embeds::Pool`（进入视口 auto_activate，绘制 header + body）。
    /// `scroll` 由调用方给：文稿传 `self.scroll`，演示传 `Runtime.slide_scroll`
    /// （演示的 `area` 是 `layout_slide_stage(...).content_rect`）。
    pub fn paint_embeds(&self, list: &mut DrawList, area: Rect, scroll: f32) {
        let palette = theme::tokens().palette(false);
        list.push_clip(area);
        let first = self
            .layout
            .lines
            .partition_point(|line| line.y + line.height < scroll);
        let end = self
            .layout
            .lines
            .partition_point(|line| line.y <= scroll + area.height());
        for line in &self.layout.lines[first.min(end)..end] {
            if line.decoration != Decoration::Interactive {
                continue;
            }
            let rect = self.embed_rect(line, area, scroll);
            if rect.intersect(&area).is_empty() {
                continue;
            }
            let Some(spec) = self.embed_specs.get(line.block).and_then(|spec| spec.as_ref())
            else {
                continue;
            };
            self.embeds.auto_activate(
                spec.key.clone(),
                mochi_i18n::text("app.document.html_demo"),
                &spec.html,
            );
            let header = Rect::new(rect.left, rect.top, rect.right, rect.top + 36.0);
            list.rect(header, palette.surface_muted);
            if header.width() > 240.0 {
                list.text(
                    Rect::new(
                        header.left + 12.0,
                        header.top + 7.0,
                        header.right - 144.0,
                        header.bottom,
                    ),
                    mochi_i18n::text("app.document.html_demo"),
                    crate::ui::draw::TextStyle::Caption,
                    palette.muted,
                );
            }
            // 「源码」「选中」两个标题条按钮：几何 / 文案照 Windows `paint_embeds`。
            for (button, label) in [
                (source_button(rect), "app.document.html_source"),
                (select_button(rect), "app.document.html_select"),
            ] {
                list.text_aligned(
                    button,
                    mochi_i18n::text(label),
                    crate::ui::draw::TextStyle::Caption,
                    palette.accent,
                    crate::ui::draw::Align::Center,
                );
            }
            let body = Rect::new(rect.left, rect.top + 36.0, rect.right, rect.bottom);
            if self.embeds.is_active(&spec.key) {
                self.embeds.paint(&spec.key, list, body, area, palette);
            } else {
                list.text_aligned(
                    body,
                    mochi_i18n::text("app.document.html_run"),
                    crate::ui::draw::TextStyle::Body,
                    palette.accent,
                    crate::ui::draw::Align::Center,
                );
            }
        }
        list.pop_clip();
    }

    /// 命中顺序照 Windows `view/document_embeds.rs::embed_action`：
    /// 「源码」按钮 → 标题条其余 → 未激活的 body（点击运行）。返回的 byte range 属于
    /// 这个 `Document` 的 `source`，调用方负责映射回全文。
    pub fn embed_action(
        &self,
        area: Rect,
        scroll: f32,
        x: f32,
        y: f32,
    ) -> Option<EmbedAction> {
        if !area.contains(x, y) {
            return None;
        }
        for line in &self.layout.lines {
            if line.decoration != Decoration::Interactive {
                continue;
            }
            let rect = self.embed_rect(line, area, scroll);
            if !rect.contains(x, y) {
                continue;
            }
            let Some(block) = self.parsed.blocks.get(line.block) else {
                continue;
            };
            if source_button(rect).contains(x, y) {
                return Some(EmbedAction::Source(block.start..block.end));
            }
            if y < rect.top + 36.0 {
                return Some(EmbedAction::Select(block.start..block.end));
            }
            let Some(spec) = self.embed_specs.get(line.block).and_then(|spec| spec.as_ref())
            else {
                continue;
            };
            if !self.embeds.is_active(&spec.key) {
                return Some(EmbedAction::Run(spec.key.clone(), spec.html.clone()));
            }
        }
        None
    }

    /// 一个块在 `source` 里的原文（`block.start..block.end`）。
    pub fn block_source(&self, index: usize) -> Option<&str> {
        let block = self.parsed.blocks.get(index)?;
        self.source.get(block.start..block.end)
    }

    /// 把一帧（视口）画进 DrawList 再交给 Skia 光栅成 BGRA 像素。
    pub fn frame(
        &self,
        backend: &Backend,
        viewport_width: f32,
        viewport_height: f32,
        scale: f32,
        overlay: &Overlay<'_>,
    ) -> Result<Frame> {
        let viewport = Rect::new(0.0, 0.0, viewport_width.max(1.0), viewport_height.max(1.0));
        let palette = theme::tokens().palette(false);
        let backgrounds = self.background_index();
        let mut list = DrawList::new();
        document::paint_in_indexed(
            &mut list,
            viewport,
            &self.layout,
            self.scroll,
            self.path.parent(),
            palette,
            &backgrounds,
            None,
        );
        // 文档内互动块（```mochi-interactive``` 等）：在正文占位卡片上覆盖真实互动页。
        self.paint_embeds(&mut list, viewport, self.scroll);
        // 点选：把命中的那一行高亮（OVERLAY，半透明）。
        if let Some(index) = overlay.selection {
            if let Some(line) = self.layout.lines.get(index) {
                let top = line.y - self.scroll;
                if top + line.height > 0.0 && top < viewport_height {
                    list.rect_alpha(
                        Rect::new(0.0, top, viewport_width, top + line.height.max(1.0)),
                        0x2563EB,
                        0.16,
                    );
                }
            }
        }
        if let Some(find) = overlay.find.as_ref() {
            paint_find_overlay(&mut list, backend, self, self.scroll, viewport, viewport_width, find);
        }
        anyhow::ensure!(
            backend.list_is_balanced(&list),
            "绘制指令的裁剪栈没有配平"
        );
        let width_px = (viewport_width * scale).round().max(1.0) as u32;
        let height_px = (viewport_height * scale).round().max(1.0) as u32;
        let bytes = backend.replay_to_rgba(&list, width_px, height_px, scale, false)?;
        self.embeds.end_frame();
        Ok(Frame {
            bytes,
            width_px,
            height_px,
        })
    }

    /// 文档坐标 y（= 视口 y + scroll）落在哪一行；点选用。
    pub fn line_at_document_y(&self, doc_y: f32) -> Option<usize> {
        self.layout
            .lines
            .iter()
            .position(|line| doc_y >= line.y && doc_y < line.y + line.height.max(1.0))
    }

    /// 所有命中（按文档顺序，大小写不敏感，按可见文本 runs 拼起来）。
    /// 表格行不是按 `line.runs` 排的：逐 cell / cell-line 搜（给 match_rect 提供坐标）。
    pub fn find_matches(&self, query: &str) -> Vec<TextMatch> {
        let needle = query.to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (line_index, line) in self.layout.lines.iter().enumerate() {
            // 只有「文字是按普通 run 画出来的」且有可靠命中几何的 decoration 才参与查找。
            // 自定义绘制的（Image alt / CodeHeader 语言名 / ObjectReference / AiLocator / Math /
            // Mermaid / Interactive / LinkedBase / Divider）一律不进查找 —— 它们是「误高亮」的来源：
            //  - Image 行的 runs 是 [alt, src]（不画），按行高当高亮 = 贯穿整张图的黄带；
            //  - 其余的自定义排版，其文字位置/样式不在 line.runs 的通用几何里。
            // 这样今后新增的 decoration 默认「不可搜」，不会再冒出新一类错位。
            let searchable = matches!(
                line.decoration,
                Decoration::None
                    | Decoration::FootnoteDefinition
                    | Decoration::QuoteBar { .. }
                    | Decoration::Callout { .. }
                    | Decoration::HeadingUnderline
                    | Decoration::Container { .. }
                    | Decoration::TableRow { .. }
                    | Decoration::CodeBackground { .. }
            );
            if !searchable {
                continue;
            }
            if matches!(line.decoration, Decoration::TableRow { .. }) {
                for (ci, cell) in line.table_cells.iter().enumerate() {
                    for (li, row) in cell.lines.iter().enumerate() {
                        let text = runs_text(&row.runs);
                        for (start, end) in text_ranges(&needle, &text) {
                            out.push(TextMatch {
                                line: line_index,
                                start,
                                end,
                                cell: Some((ci, li)),
                            });
                        }
                    }
                }
                continue;
            }
            let text = runs_text(&line.runs);
            for (start, end) in text_ranges(&needle, &text) {
                out.push(TextMatch {
                    line: line_index,
                    start,
                    end,
                    cell: None,
                });
            }
        }
        out
    }

    /// 一条命中 → 文档坐标系矩形（复刻 paint 的 run 宽度累加：measure_runs + line.x + padding_left）。
    pub fn match_rect(&self, backend: &Backend, m: &TextMatch) -> Option<MatchRect> {
        let line = self.layout.lines.get(m.line)?;
        let padding_left = crate::ui::editor_preferences::current().padding_left;
        if let Some((ci, li)) = m.cell {
            // 表格：TableCellLayout / TableCellLine 的几何（painting.rs TableRow 分支）。
            let cell = line.table_cells.get(ci)?;
            let row = cell.lines.get(li)?;
            let prefs = crate::ui::editor_preferences::current();
            let padding = prefs.table_padding;
            let mut cell_left = padding_left + line.x;
            for previous in &line.table_cells[..ci] {
                cell_left += previous.width;
            }
            let text_left = cell_left + padding + 4.0;
            let text_right = cell_left + cell.width - padding - 4.0;
            let row_y = line.y
                + padding
                + cell.lines[..li].iter().map(|line| line.height).sum::<f32>();
            let style = crate::ui::draw::TextStyle::Table;
            let row_width: f32 = row
                .runs
                .iter()
                .map(|run| crate::ui::text::run_width(run, style))
                .sum();
            let row_start_x = match cell.align {
                Align::Center => text_left + ((text_right - text_left - row_width) / 2.0).max(0.0),
                Align::Trailing => (text_right - row_width).max(text_left),
                Align::Leading => text_left,
            };
            let (x0, x1) = run_x_range(&row.runs, style, m.start, m.end)?;
            return Some(MatchRect {
                left: row_start_x + x0,
                y: row_y,
                width: (x1 - x0).max(0.0),
                height: row.height.max(1.0),
            });
        }
        // 特殊排版：Container 的标题不是按 runs 从行首排的 —— paint 把它画在 x+36，
        // 用 TextStyle::Title（见 painting.rs 的 Decoration::Container 分支）。
        // 不特判的话高亮会落在左边的图标区（用户看到的「接口用途」错位）。
        let (x_offset, style) = match line.decoration {
            Decoration::Container { .. } => (36.0, crate::ui::draw::TextStyle::Title),
            _ => (0.0, line.style),
        };
        let (x0, x1) = run_x_range(&line.runs, style, m.start, m.end)?;
        Some(MatchRect {
            left: padding_left + line.x + x_offset + x0,
            y: line.y,
            width: (x1 - x0).max(0.0),
            height: line.height.max(1.0),
        })
    }
}

/// 「源码」按钮：在「选中」左侧留 4pt（Windows `source_button`，同几何）。
fn source_button(rect: Rect) -> Rect {
    let select = select_button(rect);
    Rect::new(
        select.left - 4.0 - select.width(),
        select.top,
        select.left - 4.0,
        select.bottom,
    )
}

/// 「选中」按钮：标题条最右，宽 = 半条宽夹 1..66pt（Windows `select_button`，同几何）。
fn select_button(rect: Rect) -> Rect {
    let width = ((rect.width() - 12.0) * 0.5).clamp(1.0, 66.0);
    Rect::new(
        rect.right - 4.0 - width,
        rect.top + 4.0,
        rect.right - 4.0,
        rect.top + 32.0,
    )
}

/// 一次已打开文档 + 渲染后端（`Rc` 必须活到 `measurement::Backend` 注册表失活）。
pub struct Session {
    pub backend: Rc<Backend>,
}

impl Session {
    pub fn new() -> Result<Self> {
        let backend = Rc::new(Backend::new()?);
        crate::ui::measurement::register(
            backend.clone() as Rc<dyn crate::ui::measurement::Backend>
        );
        Ok(Self { backend })
    }
}

/// 传给一帧绘制的覆盖层：点选行 + 查找/IME 条。
#[derive(Default)]
pub struct Overlay<'a> {
    pub selection: Option<usize>,
    pub find: Option<FindOverlay<'a>>,
}

pub struct FindOverlay<'a> {
    pub query: &'a str,
    pub marked: &'a str,
    /// 当前命中在 `find_matches` 列表里的下标（find_next 定位）。
    pub current: Option<usize>,
}

/// 查找条 + 命中高亮（文稿与演示页共用）：`area` 是文档内容区的窗口矩形（文稿 = 全视口；
/// 演示 = stage.content_rect），命中的 `doc` 坐标要加 `area.top/left`。查找条始终画在窗口最上 34pt。
pub fn paint_find_overlay(
    list: &mut DrawList,
    backend: &Backend,
    doc: &Document,
    scroll: f32,
    area: Rect,
    viewport_width: f32,
    find: &FindOverlay<'_>,
) {
    // 查找高亮：所有命中 → 淡黄；当前命中（find_next 定位的）→ 琥珀色。
    let matches = if find.query.is_empty() {
        Vec::new()
    } else {
        doc.find_matches(find.query)
    };
    for (index, m) in matches.iter().enumerate() {
        if let Some(rect) = doc.match_rect(backend, m) {
            let top = area.top + rect.y - scroll;
            if top + rect.height > area.top && top < area.bottom {
                let (color, alpha) = if find.current == Some(index) {
                    (0xFFB703, 0.60)
                } else {
                    (0xFFE066, 0.55)
                };
                list.rect_alpha(
                    Rect::new(
                        area.left + rect.left,
                        top,
                        area.left + rect.left + rect.width.max(2.0),
                        top + rect.height,
                    ),
                    color,
                    alpha,
                );
            }
        }
    }
    let bar = 34.0_f32.min(area.height());
    list.rect(Rect::new(0.0, 0.0, viewport_width, bar), 0xF1F3F5);
    list.line_seg(
        (0.0, bar - 0.5),
        (viewport_width, bar - 0.5),
        0xCBD5E1,
        1.0,
    );
    let style = crate::ui::draw::TextStyle::Search;
    let prefix = format!("Find: {}", find.query);
    if find.query.is_empty() && find.marked.is_empty() {
        list.text(
            Rect::new(14.0, 7.0, (viewport_width - 28.0).max(20.0), 20.0),
            "Type to find in this document",
            style,
            0x94A3B8,
        );
    } else {
        let full = format!("{prefix}{}", find.marked);
        list.text(
            Rect::new(14.0, 7.0, (viewport_width - 28.0).max(20.0), 20.0),
            full,
            style,
            0x111827,
        );
    }
    if !find.marked.is_empty() {
        let pwidth = backend
            .shape(&prefix, style, crate::ui::text::Emphasis::None)
            .map(|s| s.width)
            .unwrap_or(0.0);
        let mwidth = backend
            .shape(find.marked, style, crate::ui::text::Emphasis::None)
            .map(|s| s.width)
            .unwrap_or(0.0);
        list.line_seg(
            (14.0 + pwidth, 29.0),
            (14.0 + pwidth + mwidth.max(2.0), 29.0),
            0x2563EB,
            1.5,
        );
    }
    if !find.query.is_empty() {
        let count = format!(
            "{} match{}",
            matches.len(),
            if matches.len() == 1 { "" } else { "es" }
        );
        let count_left = (viewport_width - 170.0).max(140.0);
        list.text_aligned(
            Rect::new(count_left, 6.0, count_left + 156.0, 28.0),
            count,
            style,
            if matches.is_empty() { 0xB91C1C } else { 0x475569 },
            Align::Trailing,
        );
    }
}

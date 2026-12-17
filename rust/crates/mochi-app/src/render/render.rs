//! headless 渲染管线（契约 §5.2 / §7 M2）。
//!
//! 一条从 `.md`/`.mc` 到 PNG 的贯通线，复用 L02/L03/L04 的原实现：
//!
//! ```text
//! measurement::Backend 注册（fonts.rs：fontdb + rustybuzz + Skia Typeface）
//!   ↓
//! parse_ranged                     ui::document：Markdown → 块 + 源码范围
//!   ↓
//! layout_editor_with_references    L03：块 → Layout（行/装饰/块高），度量走 L05
//!   ↓
//! paint_in_indexed                 L03：Layout → DrawList（纯值指令流）
//!   ↓
//! replay_to_png                    L05（Linux）：DrawList → Skia CPU 光栅 → PNG
//! ```
//!
//! 尺寸口径（契约 §7）：`width` 是逻辑宽度（CSS px），`dpi` 是缩放倍数，
//! 输出像素宽 = `round(width × dpi)`，高由内容决定（> 0）。

use crate::render::backend::Backend;
use crate::ui::document::{self, Layout};
use crate::ui::draw::DrawList;
use crate::ui::layout::Rect;
use crate::ui::measurement;
use crate::ui::theme;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// 渲染选项。
#[derive(Debug, Clone)]
pub struct RenderOptions {
    /// 逻辑宽度（CSS px）。
    pub width: f32,
    /// 缩放倍数（1.0 = 96 DPI，2.0 = 96×2）。
    pub dpi: f32,
    /// 深色主题。
    pub dark: bool,
    /// 相对图片路径的基准目录（默认取输入文件所在目录）。
    pub base_dir: Option<PathBuf>,
    /// 高度上限（逻辑 px），防御异常输入把画布撑爆；0 表示不限制。
    pub max_height: f32,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            width: 760.0,
            dpi: 2.0,
            dark: false,
            base_dir: None,
            max_height: 100_000.0,
        }
    }
}

/// 一次渲染的产物。
#[derive(Debug, Clone)]
pub struct RenderOutput {
    /// PNG 字节。
    pub png: Vec<u8>,
    /// 输出像素宽（= round(width × dpi)）。
    pub width_px: u32,
    /// 输出像素高。
    pub height_px: u32,
    /// 逻辑排版高度（未乘 dpi）。
    pub layout_height: f32,
    /// 文档大纲（标题层级、文本、y 坐标）。
    pub headings: Vec<document::Heading>,
    /// 块级语义统计（与像素无关，供测试与验收）。
    pub stats: crate::render::semantic::DocStats,
    /// 实际加载到的字体链（sans 后接 mono），写进验收记录。
    pub font_chain: Vec<String>,
}

/// 一个渲染会话：持有后端（字体/成形缓存）并保证 `measurement::Backend` 的注册期覆盖整次排版+回放。
///
/// 注册表只持 `Weak`，所以 `Session` 必须把 `Rc<Backend>` 持有到 dropout 为止；
/// `Session` 结束后后端自动从注册表失活（下一次 `register` 时清理）。
struct Session {
    backend: Rc<Backend>,
}

impl Session {
    fn new() -> Result<Self> {
        let backend = Rc::new(Backend::new()?);
        measurement::register(
            backend.clone() as Rc<dyn measurement::Backend>,
        );
        Ok(Self { backend })
    }

    fn font_chain(&self) -> Vec<String> {
        self.backend.font_chain()
    }

    /// L03：解析 + 排版。`content_width` 与 `ui/document/painting.rs:1272` 同口径。
    fn layout(
        &self,
        source: &str,
        options: &RenderOptions,
    ) -> Result<(document::Parsed, Layout)> {
        let parsed = document::parse_ranged(source);
        let viewport = Rect::new(0.0, 0.0, options.width, 0.0);
        let content_width = document::content_width(viewport);
        let images = |src: &str| -> Option<(u32, u32)> {
            self.backend
                .image_dimensions(src, options.base_dir.as_deref())
        };
        let layout = document::layout_editor_with_references(
            &parsed.blocks,
            source,
            None,
            content_width,
            &images,
            &parsed.references,
        );
        Ok((parsed, layout))
    }
}

/// 一次 headless 渲染。返回 PNG 字节与几何信息。
pub fn render_markdown(source: &str, options: &RenderOptions) -> Result<RenderOutput> {
    anyhow::ensure!(
        options.width.is_finite() && options.width > 0.0,
        "width 必须是正数"
    );
    anyhow::ensure!(
        options.dpi.is_finite() && options.dpi > 0.0,
        "dpi 必须是正数"
    );

    let session = Session::new()?;
    let (parsed, layout) = session.layout(source, options)?;
    let stats = crate::render::semantic::stats(&parsed);
    let font_chain = session.font_chain();

    // 高度：布局总高即内容高（已含上下内边距）。
    let mut layout_height = layout.height.max(1.0);
    if options.max_height > 0.0 {
        layout_height = layout_height.min(options.max_height);
    }
    let layout_height = layout_height.ceil();
    let area = Rect::new(0.0, 0.0, options.width, layout_height);

    // L03 → 指令流。
    let palette = theme::tokens().palette(options.dark);
    let mut list = DrawList::new();
    let backgrounds = background_index(&layout);
    document::paint_in_indexed(
        &mut list,
        area,
        &layout,
        // 单页导出没有滚动位置：从文档顶部开始画。
        0.0,
        options.base_dir.as_deref(),
        palette,
        &backgrounds,
        None,
    );
    anyhow::ensure!(
        session.backend.list_is_balanced(&list),
        "绘制指令的裁剪栈没有配平"
    );

    // L05：指令流 → 像素 → PNG。
    let width_px = (options.width * options.dpi).round().max(1.0) as u32;
    let height_px = (layout_height * options.dpi).round().max(1.0) as u32;
    let png = session
        .backend
        .replay_to_png(&list, width_px, height_px, options.dpi, options.dark)
        .context("回放 DrawList 到 PNG 失败")?;

    Ok(RenderOutput {
        png,
        width_px,
        height_px,
        layout_height,
        headings: layout.headings.clone(),
        stats,
        font_chain,
    })
}

/// 渲染一个文件；`base_dir` 默认取文件所在目录（手册的 19 张相对路径图片靠它）。
pub fn render_file(path: &Path, mut options: RenderOptions) -> Result<RenderOutput> {
    let source = std::fs::read_to_string(path)
        .with_context(|| format!("读取输入文件失败：{}", path.display()))?;
    if options.base_dir.is_none() {
        options.base_dir = path.parent().map(Path::to_path_buf);
    }
    render_markdown(&source, &options)
}

/// 契约 §8.3 的 Layout 几何快照：与 `render_markdown` 走同一条解析/排版链，
/// 但导出几何 JSON 而不出像素。
///
/// 冻结顺序（硬性）：必须接上真实字形（本后端）后才能冻结；冻结后逐字段比对。
pub fn layout_snapshot(
    source: &str,
    options: &RenderOptions,
) -> Result<crate::render::snapshot::LayoutSnapshot> {
    let session = Session::new()?;
    let (parsed, layout) = session.layout(source, options)?;
    Ok(crate::render::snapshot::snapshot_from_render(
        &parsed,
        &layout,
        source,
        options.width,
        session.font_chain(),
    ))
}

/// 对一个文件生成 Layout 快照；`base_dir` 规则同 [`render_file`]。
pub fn layout_snapshot_file(
    path: &Path,
    mut options: RenderOptions,
) -> Result<crate::render::snapshot::LayoutSnapshot> {
    let source = std::fs::read_to_string(path)
        .with_context(|| format!("读取输入文件失败：{}", path.display()))?;
    if options.base_dir.is_none() {
        options.base_dir = path.parent().map(Path::to_path_buf);
    }
    layout_snapshot(&source, &options)
}

/// 与 Windows 版 `DocPane::rebuild_background_index` 同口径：含跨行背景的装饰行下标。
fn background_index(layout: &Layout) -> Vec<usize> {
    layout
        .lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            matches!(
                line.decoration,
                document::Decoration::Container { .. } | document::Decoration::CodeHeader { .. }
            )
            .then_some(index)
        })
        .collect()
}

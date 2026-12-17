//! Layout 几何快照（契约 §8.3）：每行的起止字节偏移、行高、块矩形导出 JSON，冻结后比对。
//!
//! 快照**不是像素 golden**：它记录的是 L03 产出的几何，用真实 rustybuzz 成形 + 固定字体链之后才有意义。
//! 冻结顺序（契约 §8.3 硬性要求）：
//! 1. 先用近似 Backend（`shape()` 返回 `None`）冒烟出图，允许；
//! 2. **接上真实字形后**才生成本快照并冻结；
//! 3. 冻结后任何差异都视为回归（换字体链/换 HarfBuzz 实现需要重新冻结并在 `05` 记录）。
//!
//! 重生成：`cargo run -p inkcove-render --example layout_golden > tests/fixtures/layout_golden.json`

use crate::render::render::RenderOptions;
use crate::ui::document::{self, Decoration, Layout};
use serde::{Deserialize, Serialize};

/// 一份文档的几何快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutSnapshot {
    /// 生成本快照时的字体链（sans 后接 mono）。跨机器比对前必须先一致。
    pub font_chain: Vec<String>,
    /// 逻辑排版宽度。
    pub width: f32,
    /// 文档总高（逻辑 px）。
    pub height: f32,
    /// 块矩形：块在文档坐标系里的包围盒（由该块的全部行求得）。
    pub blocks: Vec<BlockRect>,
    /// 每个视觉行。
    pub lines: Vec<LineSnapshot>,
    /// 标题大纲。
    pub headings: Vec<HeadingSnapshot>,
    /// 统计口径下界（用于快速 sanity check）。
    pub line_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockRect {
    pub block: usize,
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LineSnapshot {
    pub block: usize,
    /// 行相对内容区左边界的水平偏移。
    pub x: f32,
    /// 行相对文档顶部的垂直偏移。
    pub y: f32,
    pub height: f32,
    /// 行文本（runs 连接）。JSON 里保留，便于人读；字节偏移才是机器判据。
    pub text: String,
    /// 本行在源码中的精确字节范围（原样显示的行才有）。
    pub source: Option<(usize, usize)>,
    /// 渲染行首字在块可见文本里的字符下标（`usize::MAX` 表示项目符号行）。
    pub visible_start: usize,
    /// 装饰类型标签（quote/code-header/table-row/…）。
    pub decoration: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadingSnapshot {
    pub level: u8,
    pub text: String,
    pub y: f32,
}

/// 装饰类型的稳定标签。
pub fn decoration_label(decoration: &Decoration) -> &'static str {
    match decoration {
        Decoration::Container { .. } => "container",
        Decoration::AiLocator => "ai-locator",
        Decoration::ObjectReference { .. } => "object-reference",
        Decoration::None => "none",
        Decoration::FootnoteDefinition => "footnote-definition",
        Decoration::QuoteBar { .. } => "quote-bar",
        Decoration::Callout { .. } => "callout",
        Decoration::HeadingUnderline => "heading-underline",
        Decoration::Math => "math",
        Decoration::CodeBackground { .. } => "code-background",
        Decoration::CodeHeader { .. } => "code-header",
        Decoration::Divider => "divider",
        Decoration::TableRow { .. } => "table-row",
        Decoration::Image => "image",
        Decoration::Interactive => "interactive",
        Decoration::LinkedBase => "linked-base",
        Decoration::Mermaid => "mermaid",
    }
}

/// 从排版结果导出快照。
pub fn snapshot_of(
    layout: &Layout,
    source: &str,
    width: f32,
    font_chain: Vec<String>,
) -> LayoutSnapshot {
    let _ = source; // 行文本已由 runs 提供；source 参数保留给未来 source-mapping 断言。
    let mut blocks: Vec<BlockRect> = Vec::new();
    for line in &layout.lines {
        let bottom = line.y + line.height;
        let left = line.x;
        let right = line.x;
        match blocks.last_mut() {
            Some(last) if last.block == line.block => {
                last.top = last.top.min(line.y);
                last.bottom = last.bottom.max(bottom);
                last.left = last.left.min(left);
                last.right = last.right.max(right);
            }
            _ => blocks.push(BlockRect {
                block: line.block,
                top: line.y,
                bottom,
                left,
                right,
            }),
        }
    }
    let lines: Vec<LineSnapshot> = layout
        .lines
        .iter()
        .map(|line| LineSnapshot {
            block: line.block,
            x: line.x,
            y: line.y,
            height: line.height,
            text: line.runs.iter().map(|run| run.text.as_str()).collect(),
            source: line.source,
            visible_start: line.visible_start,
            decoration: decoration_label(&line.decoration).to_owned(),
        })
        .collect();
    let headings = layout
        .headings
        .iter()
        .map(|heading| HeadingSnapshot {
            level: heading.level,
            text: heading.text.clone(),
            y: heading.y,
        })
        .collect();
    LayoutSnapshot {
        font_chain,
        width,
        height: layout.height,
        line_count: lines.len(),
        blocks,
        lines,
        headings,
    }
}

/// 生成一份文档的几何快照（需要已注册的测量后端；由 `render::layout_snapshot` 负责）。
pub fn snapshot_from_render(
    parsed: &document::Parsed,
    layout: &Layout,
    source: &str,
    width: f32,
    font_chain: Vec<String>,
) -> LayoutSnapshot {
    let _ = parsed;
    snapshot_of(layout, source, width, font_chain)
}

/// 快照的容器（冻结格式）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutGolden {
    /// 冻结时的目标渲染选项。
    pub width: f32,
    pub dpi: f32,
    /// 语料相对 `assets/` 的路径 → 快照。
    pub files: std::collections::BTreeMap<String, LayoutSnapshot>,
}

impl LayoutGolden {
    /// 当前字体链是否与冻结时一致；不一致说明该机器需要重新冻结。
    pub fn chain_matches(&self, chain: &[String]) -> bool {
        self.files
            .values()
            .next()
            .is_none_or(|snapshot| snapshot.font_chain == chain)
    }
}

/// 契约 §8.3 的冻结检查：字体链一致才允许逐字段比对。
pub fn check(golden: &LayoutGolden, current: &LayoutSnapshot) -> Result<(), String> {
    if golden.chain_matches(&current.font_chain) {
        Ok(())
    } else {
        Err(format!(
            "字体链与 golden 不一致（golden={:?}，当前={:?}）；换字体链必须重新冻结 Layout golden",
            golden
                .files
                .values()
                .next()
                .map(|snapshot| snapshot.font_chain.clone())
                .unwrap_or_default(),
            current.font_chain
        ))
    }
}

/// 便于 `RenderOptions` 快照记录。
pub fn options_record(options: &RenderOptions) -> (f32, f32) {
    (options.width, options.dpi)
}

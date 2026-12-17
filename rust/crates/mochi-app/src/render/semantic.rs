//! 文档语义统计（契约 §8.2）：从解析结果统计块序列与数量，不依赖像素。
//!
//! 语义断言测试用它对 18 份 `.mc` 模板、使用手册与用户指南做回归；
//! 统计口径只依赖 `ui::document::Parsed`，与渲染后端无关。

use crate::ui::document::{self, Block, Parsed};
use serde::{Deserialize, Serialize};

/// 一份文档的块级统计。
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocStats {
    /// 块序列（按源码顺序），元素是稳定的块类型标签。
    pub sequence: Vec<String>,
    /// H1–H6 各级标题数量。
    pub headings: [usize; 6],
    pub paragraphs: usize,
    pub list_items: usize,
    pub quotes: usize,
    pub callouts: usize,
    pub code_blocks: usize,
    /// 每个代码块的语言标签（按出现顺序）。
    pub code_langs: Vec<String>,
    /// 代码块正文行数合计。
    pub code_lines: usize,
    pub tables: usize,
    /// 表格行数合计（含表头）。
    pub table_rows: usize,
    /// 每张表格的列数（按出现顺序）。
    pub table_cols: Vec<usize>,
    pub images: usize,
    /// 图片 `src`（按出现顺序，保留相对路径原样）。
    pub image_srcs: Vec<String>,
    pub math_blocks: usize,
    pub dividers: usize,
    pub containers: usize,
    pub interactive: usize,
    pub linked_bases: usize,
    pub blanks: usize,
    pub footnote_definitions: usize,
    pub aligned: usize,
    pub object_references: usize,
    pub ai_locators: usize,
}

impl DocStats {
    /// 块总数。
    pub fn block_count(&self) -> usize {
        self.sequence.len()
    }
}

fn label(block: &Block) -> &'static str {
    match block {
        Block::Container(_) => "container",
        Block::AiLocator(_) => "ai-locator",
        Block::ObjectReference(_) => "object-reference",
        Block::Heading { .. } => "heading",
        Block::Paragraph(_) => "paragraph",
        Block::FootnoteDefinition { .. } => "footnote-definition",
        Block::Aligned { .. } => "aligned",
        Block::Math(_) => "math",
        Block::ListItem { .. } => "list-item",
        Block::Quote { .. } => "quote",
        Block::Callout { .. } => "callout",
        Block::Code { .. } => "code",
        Block::Interactive(_) => "interactive",
        Block::LinkedBase { .. } => "linked-base",
        Block::Table { .. } => "table",
        Block::Image { .. } => "image",
        Block::Divider => "divider",
        Block::Blank => "blank",
    }
}

/// 统计一份已解析文档。
pub fn stats(parsed: &Parsed) -> DocStats {
    let mut s = DocStats::default();
    for ranged in &parsed.blocks {
        s.sequence.push(label(&ranged.block).to_owned());
        match &ranged.block {
            Block::Container(_) => s.containers += 1,
            Block::AiLocator(_) => s.ai_locators += 1,
            Block::ObjectReference(_) => s.object_references += 1,
            Block::Heading { level, .. } => {
                let index = usize::from(*level).saturating_sub(1).min(5);
                s.headings[index] += 1;
            }
            Block::Paragraph(_) => s.paragraphs += 1,
            Block::FootnoteDefinition { .. } => s.footnote_definitions += 1,
            Block::Aligned { .. } => s.aligned += 1,
            Block::Math(_) => s.math_blocks += 1,
            Block::ListItem { .. } => s.list_items += 1,
            Block::Quote { .. } => s.quotes += 1,
            Block::Callout { .. } => s.callouts += 1,
            Block::Code { lang, lines } => {
                s.code_blocks += 1;
                s.code_langs.push(lang.clone());
                s.code_lines += lines.len();
            }
            Block::Interactive(_) => s.interactive += 1,
            Block::LinkedBase { .. } => s.linked_bases += 1,
            Block::Table { rows, .. } => {
                s.tables += 1;
                s.table_rows += rows.len();
                s.table_cols
                    .push(rows.iter().map(Vec::len).max().unwrap_or(0));
            }
            Block::Image { src, .. } => {
                s.images += 1;
                s.image_srcs.push(src.clone());
            }
            Block::Divider => s.dividers += 1,
            Block::Blank => s.blanks += 1,
        }
    }
    s
}

/// 解析源码并统计。
pub fn stats_of(source: &str) -> DocStats {
    stats(&document::parse_ranged(source))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_headings_tables_and_code() {
        let source = "# 一\n\n## 二\n\n正文\n\n```rust\nfn main() {}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let s = stats_of(source);
        assert_eq!(s.headings[0], 1);
        assert_eq!(s.headings[1], 1);
        assert!(s.paragraphs >= 1);
        assert_eq!(s.code_blocks, 1);
        assert_eq!(s.code_langs, vec!["rust".to_owned()]);
        assert_eq!(s.tables, 1);
        assert_eq!(s.table_cols, vec![2]);
    }
}

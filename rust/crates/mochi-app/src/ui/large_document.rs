//! 按标题分页且不丢失内容，与 Electron 的 largeDocument 行为一致。
//! 完整源码保留在 TextBuffer 中，只排版当前页面。
use super::{
    document::{Block, Heading, Parsed},
    draw::{Align, DrawList, TextStyle},
    icons::Icon,
    layout::Rect,
    theme::{self, Palette},
};
use std::ops::Range;

pub const SIZE_BYTES: usize = 512 * 1024;
pub const HEADING_COUNT: usize = 180;
pub const LINE_COUNT: usize = 8_000;
pub const TARGET_CHARS: usize = 48_000;
pub const MAX_HEADINGS: usize = 36;
pub const HARD_CHARS: usize = 96_000;
pub const BAR_HEIGHT: f32 = 34.0;

#[derive(Debug, Clone)]
pub struct Chunk {
    pub blocks: Range<usize>,
    pub source: Range<usize>,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub chunks: Vec<Chunk>,
    pub headings: Vec<Heading>,
    pub heading_blocks: Vec<usize>,
}

fn heading(block: &Block) -> Option<(u8, &str)> {
    match block {
        Block::Heading { level, text }
        | Block::Aligned {
            level: level @ 1..=6,
            text,
            ..
        } => Some((*level, text)),
        _ => None,
    }
}

impl Plan {
    pub fn build(source: &str, parsed: &Parsed) -> Option<Self> {
        let heading_blocks: Vec<_> = parsed
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(i, rb)| heading(&rb.block).map(|_| i))
            .collect();
        if source.len() < SIZE_BYTES
            && heading_blocks.len() < HEADING_COUNT
            && source.bytes().filter(|&b| b == b'\n').count() + usize::from(!source.is_empty())
                < LINE_COUNT
        {
            return None;
        }
        let mut plan = Self {
            chunks: Vec::new(),
            headings: Vec::new(),
            heading_blocks,
        };
        // 解析器已经能识别代码围栏、表格、数学公式和容器
        // 边界。不要把代码示例中的“# text”误当成标题，
        // 也不要把容器与它的结束标记拆开。
        let mut units = Vec::new();
        let mut i = 0;
        while i < parsed.blocks.len() {
            let start = i;
            i += 1;
            if let Block::Container(panel) = &parsed.blocks[start].block {
                while i < parsed.blocks.len() && parsed.blocks[i].start < panel.footer.end {
                    i += 1;
                }
            }
            units.push(start..i);
        }
        if units.is_empty() {
            return None;
        }
        let offset = |index: usize| {
            if index == 0 {
                0
            } else {
                parsed.blocks.get(index).map_or(source.len(), |b| b.start)
            }
        };
        let heading_count = |range: &Range<usize>| {
            plan.heading_blocks.partition_point(|&b| b < range.end)
                - plan.heading_blocks.partition_point(|&b| b < range.start)
        };
        let mut sections: Vec<Range<usize>> = Vec::new();
        for (index, unit) in units.iter().enumerate() {
            if index == 0 || heading(&parsed.blocks[unit.start].block).is_some() {
                sections.push(index..index + 1);
            } else {
                sections.last_mut().unwrap().end = index + 1;
            }
        }
        let mut pieces: Vec<(Range<usize>, usize, usize)> = Vec::new();
        for section in sections {
            let blocks = units[section.start].start..units[section.end - 1].end;
            let chars = source[offset(blocks.start)..offset(blocks.end)]
                .encode_utf16()
                .count();
            if chars <= HARD_CHARS {
                let count = heading_count(&blocks);
                pieces.push((blocks, chars, count));
            } else {
                // 即使没有标题，过长的段落也可以按完整的
                // Markdown 块分页；单个超大的块仍保持完整。
                for unit in &units[section] {
                    let chars = source[offset(unit.start)..offset(unit.end)]
                        .encode_utf16()
                        .count();
                    pieces.push((unit.clone(), chars, heading_count(unit)));
                }
            }
        }
        let mut bucket: Option<Range<usize>> = None;
        let (mut chars, mut count) = (0, 0);
        for (piece, n, h) in pieces {
            if bucket.is_some() && (chars + n > TARGET_CHARS || count + h > MAX_HEADINGS) {
                plan.chunks.push(Chunk {
                    blocks: bucket.take().unwrap(),
                    source: 0..0,
                    title: String::new(),
                });
                chars = 0;
                count = 0;
            }
            if let Some(bucket) = &mut bucket {
                bucket.end = piece.end;
            } else {
                bucket = Some(piece);
            }
            chars += n;
            count += h;
        }
        if let Some(blocks) = bucket {
            plan.chunks.push(Chunk {
                blocks,
                source: 0..0,
                title: String::new(),
            });
        }
        plan.rebase(source, parsed);
        Some(plan)
    }

    /// 行内编辑会保留块索引。调整页面的字节范围并刷新
    /// 标题标签时，不要重新分配页面或丢失当前所在章节。
    pub fn rebase(&mut self, source: &str, parsed: &Parsed) {
        let stable_ids = crate::ui::block_markers::StableIdIndex::new(source);
        self.headings = self
            .heading_blocks
            .iter()
            .filter_map(|&i| {
                let block = parsed.blocks.get(i)?;
                let (level, text) = heading(&block.block)?;
                Some(Heading {
                    level,
                    text: crate::ui::text::plain_heading_with_references(text, &parsed.references),
                    y: 0.0,
                    id: stable_ids.id_before(source, block.start),
                    color: None,
                })
            })
            .collect();
        for chunk in &mut self.chunks {
            chunk.source = if chunk.blocks.start == 0 {
                0
            } else {
                parsed.blocks[chunk.blocks.start].start
            }
                ..parsed
                    .blocks
                    .get(chunk.blocks.end)
                    .map_or(source.len(), |b| b.start);
            let hi = self
                .heading_blocks
                .partition_point(|&i| i < chunk.blocks.start);
            chunk.title = if self
                .heading_blocks
                .get(hi)
                .is_some_and(|&i| i < chunk.blocks.end)
            {
                self.headings[hi].text.clone()
            } else if chunk.blocks.start == 0 && !self.headings.is_empty() {
                mochi_i18n::text("surfaces.large_document.preamble").into()
            } else {
                mochi_i18n::text("surfaces.large_document.body").into()
            };
        }
    }

    pub fn chunk_at(&self, offset: usize) -> usize {
        self.chunks
            .partition_point(|chunk| chunk.source.start <= offset)
            .saturating_sub(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Previous,
    Next,
    Toggle,
}

pub fn action_enabled(plan: &Plan, current: usize, paged: bool, action: Action) -> bool {
    match action {
        Action::Toggle => true,
        Action::Previous => paged && current > 0,
        Action::Next => paged && current + 1 < plan.chunks.len(),
    }
}

pub fn buttons(area: Rect) -> [(Rect, Action); 3] {
    let right_pad = if area.width() > 180.0 { 10.0 } else { 4.0 };
    let inner_w = (area.width() - right_pad * 2.0).max(0.0);
    let nav_w = (inner_w / 3.2).min(56.0);
    let toggle_w = (inner_w / 3.6).min(46.0);
    let btn_h = (area.height() - 10.0).clamp(1.0, 24.0);
    let top = area.top + (area.height() - btn_h) * 0.5;
    let right = (area.right - right_pad).max(area.left);
    let next_rect = Rect::from_size((right - nav_w).max(area.left), top, nav_w, btn_h);
    let prev_rect = Rect::from_size(
        (next_rect.left - 2.0 - nav_w).max(area.left),
        top,
        nav_w,
        btn_h,
    );
    // 在模式切换按钮与上下翻段按钮之间留出细分隔线间距。
    let toggle_rect = Rect::from_size(
        (prev_rect.left - 9.0 - toggle_w).max(area.left),
        top,
        toggle_w,
        btn_h,
    );
    [
        (toggle_rect, Action::Toggle),
        (prev_rect, Action::Previous),
        (next_rect, Action::Next),
    ]
}

pub fn paint(
    list: &mut DrawList,
    area: Rect,
    plan: &Plan,
    current: usize,
    paged: bool,
    p: &Palette,
) {
    paint_with_hover(list, area, plan, current, paged, None, p);
}

pub fn paint_with_hover(
    list: &mut DrawList,
    area: Rect,
    plan: &Plan,
    current: usize,
    paged: bool,
    hover: Option<Action>,
    p: &Palette,
) {
    if area.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    let bar_bg = theme::mix(
        p.surface_muted,
        p.area_main_default,
        if dark { 0.30 } else { 0.28 },
    );
    list.rect(area, bar_bg);
    list.hline(
        area.left,
        area.right,
        area.top,
        theme::mix(
            p.border,
            p.area_main_default,
            if dark { 0.45 } else { 0.50 },
        ),
    );
    list.hline(
        area.left,
        area.right,
        (area.bottom - 1.0).max(area.top),
        theme::mix(
            p.border,
            p.area_main_default,
            if dark { 0.72 } else { 0.78 },
        ),
    );

    let controls = buttons(area);
    let left_pad = if area.width() > 180.0 { 12.0 } else { 6.0 };
    let mut text_left = area.left + left_pad;
    if controls[0].0.left - area.left > 120.0 {
        list.icon_centered(
            Rect::new(
                area.left + left_pad,
                area.top,
                area.left + left_pad + 14.0,
                area.bottom,
            ),
            Icon::BOOK_OPEN,
            13.0,
            p.muted,
        );
        text_left = area.left + left_pad + 19.0;
    }
    let text_right = (controls[0].0.left - 8.0).max(text_left);
    let max_text_w = (text_right - text_left).max(0.0);

    if paged && current < plan.chunks.len() {
        let title = plan.chunks[current].title.as_str();
        let full = mochi_i18n::message(
            "surfaces.large_document.chunk_title",
            &[
                ("index", (current + 1).to_string()),
                ("total", plan.chunks.len().to_string()),
                ("title", title.to_owned()),
            ],
        );
        if let Some(prefix) = (!title.is_empty())
            .then(|| full.strip_suffix(title))
            .flatten()
        {
            let prefix_w = super::text::measure(prefix, TextStyle::Caption);
            if prefix_w + 24.0 < max_text_w {
                list.text(
                    Rect::new(text_left, area.top, text_left + prefix_w, area.bottom),
                    prefix,
                    TextStyle::Caption,
                    p.muted,
                );
                let title_rect = Rect::new(text_left + prefix_w, area.top, text_right, area.bottom);
                list.text(
                    title_rect,
                    super::text::ellipsize(title, TextStyle::Caption, title_rect.width()),
                    TextStyle::Caption,
                    p.foreground,
                );
            } else {
                list.text(
                    Rect::new(text_left, area.top, text_right, area.bottom),
                    super::text::ellipsize(&full, TextStyle::Caption, max_text_w),
                    TextStyle::Caption,
                    p.muted,
                );
            }
        } else {
            list.text(
                Rect::new(text_left, area.top, text_right, area.bottom),
                super::text::ellipsize(&full, TextStyle::Caption, max_text_w),
                TextStyle::Caption,
                p.muted,
            );
        }
    } else {
        let label = mochi_i18n::text("surfaces.large_document.full_hint");
        list.text(
            Rect::new(text_left, area.top, text_right, area.bottom),
            super::text::ellipsize(label, TextStyle::Caption, max_text_w),
            TextStyle::Caption,
            p.muted,
        );
    }

    let divider_x = (controls[0].0.right + controls[1].0.left) * 0.5;
    if controls[1].0.left > controls[0].0.right + 2.0 && area.height() > 16.0 {
        list.vline(
            divider_x,
            area.top + 9.0,
            area.bottom - 9.0,
            theme::mix(p.border, bar_bg, 0.72),
        );
    }

    for (rect, action) in controls {
        if rect.is_empty() {
            continue;
        }
        let enabled = action_enabled(plan, current, paged, action);
        let hovered = enabled && hover == Some(action);
        let label = match action {
            Action::Toggle => {
                if paged {
                    mochi_i18n::text("surfaces.large_document.full")
                } else {
                    mochi_i18n::text("surfaces.large_document.chunk")
                }
            }
            Action::Previous => {
                if rect.width() < 46.0 {
                    "‹"
                } else {
                    mochi_i18n::text("surfaces.large_document.previous")
                }
            }
            Action::Next => {
                if rect.width() < 46.0 {
                    "›"
                } else {
                    mochi_i18n::text("surfaces.large_document.next")
                }
            }
        };
        if hovered {
            list.rounded_rect(
                rect,
                theme::RADIUS_SMALL,
                theme::mix(p.foreground, bar_bg, if dark { 0.11 } else { 0.07 }),
            );
        } else if action == Action::Toggle {
            list.rounded_rect(
                rect,
                theme::RADIUS_SMALL,
                theme::mix(p.foreground, bar_bg, if dark { 0.06 } else { 0.04 }),
            );
        }
        let fg = if !enabled {
            theme::mix(p.muted, bar_bg, 0.45)
        } else if hovered {
            p.foreground
        } else {
            theme::mix(p.foreground, p.muted, 0.78)
        };
        list.text_aligned(rect, label, TextStyle::Caption, fg, Align::Center);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn vocab() -> String {
        (0..220)
            .map(|i| format!("### 单词 {i}😀\r\n\r\n- **释义**：内容\r\n\r\n"))
            .collect()
    }
    #[test]
    fn chunks_default_to_electron_thresholds_and_join_byte_exactly() {
        let source = format!("\r\n前言\r\n{}", vocab());
        let parsed = super::super::document::parse_ranged(&source);
        let plan = Plan::build(&source, &parsed).unwrap();
        assert!(plan.chunks.len() > 1);
        assert_eq!(
            plan.chunks
                .iter()
                .map(|c| &source[c.source.clone()])
                .collect::<String>(),
            source
        );
        for (hi, &bi) in plan.heading_blocks.iter().enumerate() {
            let chunk = &plan.chunks[plan.chunk_at(parsed.blocks[bi].start)];
            assert!(chunk.blocks.contains(&bi));
            assert!(hi < plan.headings.len());
        }
        assert!(Plan::build(
            "# small\n",
            &super::super::document::parse_ranged("# small\n")
        )
        .is_none());
    }
    #[test]
    fn fake_code_headings_and_containers_are_not_split() {
        let source = format!(
            "```md\n{}\n```\n\n:::mochi-highlight color=\"blue\"\n{}\n:::\n\n{}",
            vocab(),
            vocab(),
            vocab()
        );
        let parsed = super::super::document::parse_ranged(&source);
        let plan = Plan::build(&source, &parsed).unwrap();
        assert_eq!(plan.headings.len(), 440);
        for chunk in &plan.chunks {
            for block in &parsed.blocks {
                if let Block::Container(panel) = &block.block {
                    assert!(
                        !(block.start < chunk.source.start
                            && chunk.source.start < panel.footer.end)
                    );
                }
            }
        }
        assert_eq!(
            plan.chunks
                .iter()
                .map(|c| &source[c.source.clone()])
                .collect::<String>(),
            source
        );
    }
    #[test]
    fn heading_free_text_pages_at_blocks_without_cutting_utf8_or_tables() {
        let source = "段落😀内容\n\n".repeat(40_000);
        let parsed = super::super::document::parse_ranged(&source);
        let plan = Plan::build(&source, &parsed).unwrap();
        assert!(plan.chunks.len() > 2);
        assert_eq!(
            plan.chunks
                .iter()
                .map(|c| &source[c.source.clone()])
                .collect::<String>(),
            source
        );
    }
}

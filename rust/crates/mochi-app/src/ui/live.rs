//! 原生所见即所得的几何层。渲染出的字形保留源码区间，
//! 因此可以做选区和输入，而无需暴露 Markdown 语法或改写文件。
//! 可选的「当前块源码」偏好也走同一条布局路径。

use super::document::{self, Block, Layout, Parsed};
use super::draw::DrawList;
use super::editor::TextBuffer;
use super::layout::Rect;
use super::text;
#[cfg(test)]
use super::theme;
use super::theme::Palette;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

mod block_boundaries;
mod painting;

pub use painting::{caret_in_area, paint_overlay, paint_selection};
pub(crate) mod keyboard_navigation;

#[cfg(test)]
mod incremental_differential_tests;
#[cfg(test)]
mod selection_tests;

pub const CARET_WIDTH: f32 = 2.0;

/// 一次完整排版：解析结果 + 视觉行。按 (内容, 光标所在块, 宽度) 缓存。
#[derive(Debug, Clone, Default)]
pub struct LiveLayout {
    pub parsed: Parsed,
    pub layout: Layout,
    pub(crate) references: text::ReferenceContext,
    // 几何信息每个块都有，但源码/字形映射只有被选区、光标或输入
    // 碰到的块才需要。为每个字符都急切建一个单元，大文档的内存会翻倍。
    maps: Vec<OnceCell<super::rich::Mapping>>,
    source: Rc<str>,
    mapping_cache: MappingCache,
    content_width: f32,
}

/// 未变行内块的源码映射的有界缓存。建映射要在布局之后把行内语法
/// 再扫一遍；按块的精确源码保留缓存，编辑只动了别的块时就省下
/// 这份工作。块在文档中移动时，区间随之平移。
#[derive(Debug, Clone, Default)]
pub struct MappingCache(Rc<RefCell<MappingStore>>);

#[derive(Debug, Default)]
struct MappingStore {
    entries: HashMap<u64, Vec<MappingEntry>>,
    count: usize,
    bytes: usize,
    #[cfg(test)]
    hits: usize,
    #[cfg(test)]
    misses: usize,
}

#[derive(Debug, Clone)]
struct MappingEntry {
    source: Rc<str>,
    start: usize,
    kind: u8,
    reference_fingerprint: u64,
    mapping: super::rich::Mapping,
}

const MAX_MAPPING_ENTRIES: usize = 8192;
const MAX_MAPPING_BYTES: usize = 16 * 1024 * 1024;

impl MappingCache {
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    #[cfg(test)]
    fn get(&self, rb: &document::RangedBlock, source: &str) -> super::rich::Mapping {
        self.get_with_references(rb, source, &text::ReferenceContext::new(source))
    }

    fn get_with_references(
        &self,
        rb: &document::RangedBlock,
        source: &str,
        references: &text::ReferenceContext,
    ) -> super::rich::Mapping {
        self.0.borrow_mut().get(rb, source, references)
    }

    #[cfg(test)]
    fn stats(&self) -> (usize, usize, usize) {
        let store = self.0.borrow();
        (store.count, store.hits, store.misses)
    }
}

impl MappingStore {
    fn get(
        &mut self,
        rb: &document::RangedBlock,
        source: &str,
        references: &text::ReferenceContext,
    ) -> super::rich::Mapping {
        let Some(kind) = mapping_kind(&rb.block) else {
            return super::rich::Mapping::block_with_references(rb, source, references);
        };
        let raw = source.get(rb.start..rb.end).unwrap_or("");
        let hash = mapping_hash(raw, kind) ^ references.fingerprint;
        if let Some(entry) = self.entries.get(&hash).and_then(|entries| {
            entries.iter().find(|entry| {
                entry.kind == kind
                    && entry.source.as_ref() == raw
                    && entry.reference_fingerprint == references.fingerprint
            })
        }) {
            let mut mapping = entry.mapping.clone();
            let delta = rb.start as isize - entry.start as isize;
            if delta != 0 {
                mapping.rebase(delta);
            }
            #[cfg(test)]
            {
                self.hits += 1;
            }
            return mapping;
        }
        #[cfg(test)]
        {
            self.misses += 1;
        }
        // 映射和缓存键共用这一份不可变的原始块。映射的普通单元指向它；
        // 只有公式单元另持一份共享字符串。
        let raw_storage: Rc<str> = Rc::from(raw);
        let mapping = super::rich::Mapping::block_with_storage_and_references(
            rb,
            source,
            raw_storage.clone(),
            references,
        );
        let bytes = mapping
            .memory_bytes()
            .saturating_add(std::mem::size_of::<MappingEntry>());
        // 绝不为了放进一个新条目而驱逐还活着的条目。长文档的映射数据
        // 合理地超过有界缓存很正常：顺序遍历一遍时如果驱逐最老的条目，
        // 下一次编辑按同样顺序走一遍文档，一边重建前缀一边驱逐后缀，
        // 然后又 miss 后缀（整库抖动）。准入在硬上限处停止，
        // 已付过成本的全部保留；未缓存的块照样正确布局，
        // 之后编辑文档还能复用留下的这批。
        if bytes <= MAX_MAPPING_BYTES
            && self.count < MAX_MAPPING_ENTRIES
            && self.bytes.saturating_add(bytes) <= MAX_MAPPING_BYTES
        {
            self.entries.entry(hash).or_default().push(MappingEntry {
                source: raw_storage,
                start: rb.start,
                kind,
                reference_fingerprint: references.fingerprint,
                mapping: mapping.clone(),
            });
            self.count += 1;
            self.bytes += bytes;
        }
        mapping
    }
}

fn mapping_kind(block: &Block) -> Option<u8> {
    Some(match block {
        Block::Paragraph(_) => 0,
        Block::Heading { .. } => 1,
        Block::ListItem { .. } => 2,
        Block::Quote { .. } => 3,
        Block::Callout { header: true, .. } => 6,
        Block::Callout { header: false, .. } => 7,
        Block::Aligned { .. } => 4,
        Block::FootnoteDefinition { .. } => 5,
        _ => return None,
    })
}

fn mapping_hash(source: &str, kind: u8) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    kind.hash(&mut hasher);
    source.hash(&mut hasher);
    hasher.finish()
}

fn changed_range_touches_block_boundary(source: &str, start: usize, end: usize) -> bool {
    let mut line_at = source[..start].rfind('\n').map_or(0, |at| at + 1);
    let mut lines = source[line_at..].split('\n').peekable();
    let is_setext = |line: &str| {
        mochi_core::markdown_lite::setext_underline_level(line.strip_suffix('\r').unwrap_or(line))
            .is_some()
    };
    while let Some(line) = lines.next() {
        // Setext 的下一行能改变当前行；公式和注释的闭合符能改变之前的多行。
        if is_setext(line)
            || lines.peek().is_some_and(|next| is_setext(next))
            || line.trim_start().starts_with("\\[")
            || line.trim() == "\\]"
            || line.contains("<!--")
            || line.contains("-->")
        {
            return true;
        }
        let line_end = line_at + line.len();
        if line_end >= end {
            break;
        }
        line_at = line_end + 1;
    }
    false
}

pub fn layout(
    source: &str,
    cursor: Option<usize>,
    width: f32,
    images: document::ImageSizer,
) -> LiveLayout {
    let parsed = document::parse_ranged(source);
    layout_parsed(source, parsed, cursor, width, images, None, None)
}

/// 布局一篇已解析的文档，并复用调用方给出的有界本地布局缓存。
/// 把解析放在这个函数之外对编辑路径很重要：块查找、图片发现、
/// 代码卡对账和布局都需要同一份 `Parsed`。
pub fn layout_cached(
    source: &str,
    parsed: document::Parsed,
    cursor: Option<usize>,
    width: f32,
    images: document::ImageSizer,
    cache: &mut document::LayoutCache,
    mappings: &mut MappingCache,
) -> LiveLayout {
    layout_parsed(
        source,
        parsed,
        cursor,
        width,
        images,
        Some(cache),
        Some(mappings),
    )
}

fn layout_parsed(
    source: &str,
    parsed: document::Parsed,
    cursor: Option<usize>,
    width: f32,
    images: document::ImageSizer,
    cache: Option<&mut document::LayoutCache>,
    mappings: Option<&mut MappingCache>,
) -> LiveLayout {
    let live_line_source = super::editor_preferences::current().live_line_source;
    // 每个可编辑空块都已有精确的源码行。只有用户显式开启「源码行」
    // 偏好时，光标移动才会改变几何。
    let active = cursor
        .filter(|_| live_line_source)
        .and_then(|c| parsed.block_at(c));
    let layout = match cache {
        Some(cache) => document::layout_editor_cached_with_references(
            &parsed.blocks,
            source,
            active,
            width,
            images,
            cache,
            &parsed.references,
        ),
        None => document::layout_editor_with_references(
            &parsed.blocks,
            source,
            active,
            width,
            images,
            &parsed.references,
        ),
    };
    let maps = parsed.blocks.iter().map(|_| OnceCell::new()).collect();
    let references = parsed.references.clone();
    LiveLayout {
        parsed,
        layout,
        maps,
        source: Rc::from(source),
        references,
        mapping_cache: mappings.as_deref().cloned().unwrap_or_default(),
        content_width: width,
    }
}

/// 表格单元格按表格自身字号使用同一套富文本源码映射。
pub fn inline_layout(source: &str, width: f32, style: super::draw::TextStyle) -> LiveLayout {
    inline_layout_impl(
        source,
        width,
        style,
        false,
        false,
        &text::ReferenceContext::new(source),
    )
}

/// 与表格显示使用同样的严格列内换行，保留每条续行的可见文本映射。
pub fn inline_cell_layout(
    source: &str,
    width: f32,
    style: super::draw::TextStyle,
    header: bool,
) -> LiveLayout {
    inline_cell_layout_with_references(
        source,
        width,
        style,
        header,
        &text::ReferenceContext::new(source),
    )
}

pub fn inline_cell_layout_with_references(
    source: &str,
    width: f32,
    style: super::draw::TextStyle,
    header: bool,
    references: &text::ReferenceContext,
) -> LiveLayout {
    inline_layout_impl(source, width, style, true, header, references)
}

fn inline_layout_impl(
    source: &str,
    width: f32,
    style: super::draw::TextStyle,
    cell: bool,
    header: bool,
    references: &text::ReferenceContext,
) -> LiveLayout {
    let block = document::RangedBlock {
        block: Block::Paragraph(source.into()),
        start: 0,
        end: source.len(),
    };
    let map = super::rich::Mapping::inline_with_references(source, 0..source.len(), references);
    let mut y = 0.0;
    let mut runs = text::parse_inline_with_references(source, references);
    if header {
        for run in &mut runs {
            if run.emphasis == text::Emphasis::None {
                run.emphasis = text::Emphasis::Bold;
            }
        }
    }
    let wrapped = if cell {
        super::math_runs::wrap_cell_mapped(&runs, style, width)
    } else {
        super::math_runs::wrap_mapped(&runs, style, width)
    };
    let lines = wrapped
        .into_iter()
        .map(|(runs, visible_start)| {
            let height = text::runs_height(&runs, style);
            let line = document::LaidOutLine {
                table_cells: Vec::new(),
                inline_images: Vec::new(),
                runs,
                style,
                x: 0.0,
                y,
                height,
                decoration: document::Decoration::None,
                block: 0,
                source: None,
                visible_start,
                tokens: Vec::new(),
            };
            y += height;
            line
        })
        .collect();
    LiveLayout {
        parsed: Parsed {
            references: references.clone(),
            blocks: vec![block],
            body_start: 0,
        },
        layout: Layout {
            lines,
            height: y,
            headings: Vec::new(),
            table_widths: Default::default(),
            table_alignments: Default::default(),
            table_references: references.clone(),
        },
        maps: vec![OnceCell::from(map)],
        source: Rc::from(source),
        references: references.clone(),
        mapping_cache: MappingCache::default(),
        content_width: width,
    }
}

impl LiveLayout {
    pub fn clear_view(&mut self, blocks: std::ops::Range<usize>) {
        for mapping in &mut self.maps[blocks] {
            mapping.take();
        }
        self.layout = Layout::default();
    }
    pub fn pending(source: &str, parsed: Parsed, mappings: &MappingCache, width: f32) -> Self {
        let references = parsed.references.clone();
        let maps = parsed.blocks.iter().map(|_| OnceCell::new()).collect();
        Self {
            parsed,
            layout: Layout::default(),
            maps,
            source: Rc::from(source),
            references,
            mapping_cache: mappings.clone(),
            content_width: width,
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// 只对单个物理行内块重排，不重新解析、不重新成形邻居。
    /// 结构性编辑刻意走完整的解析路径；这条快速通道绝不允许
    /// 跨 Markdown 块边界乱猜。
    pub fn update_inline(&mut self, source: &str, width: f32) -> bool {
        let before = self.source.as_ref();
        if before == source || super::editor_preferences::current().live_line_source {
            return false;
        }
        let (prefix, before_end, after_end) = super::editor::changed_bounds(before, source);
        if changed_range_touches_block_boundary(before, prefix, before_end)
            || changed_range_touches_block_boundary(source, prefix, after_end)
        {
            return false;
        }
        let Some(bi) = self.parsed.block_at(prefix) else {
            return false;
        };
        let rb = &self.parsed.blocks[bi];
        let preceding_end = bi.checked_sub(1).map_or(self.parsed.body_start, |index| {
            self.parsed.blocks[index].end
        });
        if before
            .get(preceding_end..rb.start)
            .is_some_and(|gap| gap.contains("]:"))
        {
            return false;
        }
        if before_end > rb.end
            || self
                .parsed
                .blocks
                .iter()
                .any(|rb| matches!(rb.block, Block::Container(_)))
            || !matches!(rb.block, Block::Paragraph(_) | Block::Heading { .. })
        {
            return false;
        }
        let delta = source.len() as isize - before.len() as isize;
        let end = rb.end.saturating_add_signed(delta);
        let Some(raw) = source.get(rb.start..end) else {
            return false;
        };
        let old_raw = &before[rb.start..rb.end];
        // 表格、HTML 和围栏语法可能影响相邻块的解析结果，即使单独解析当前行仍为段落也不走增量路径。
        if [raw, old_raw].iter().any(|raw| {
            raw.contains(['\n', '\r', '|', '<'])
                || raw.contains("![")
                || raw.contains("]:")
                || raw.trim_start().starts_with(":::")
                || raw.trim_start().starts_with("$$")
                || document::fence_open(raw.trim_start()).is_some()
        }) {
            return false;
        }
        let mut next = document::parse_ranged(raw);
        if next.blocks.len() != 1 || next.body_start != 0 {
            return false;
        }
        let next_block = next.blocks.remove(0).block;
        if !match (&rb.block, &next_block) {
            (Block::Paragraph(_), Block::Paragraph(_)) => true,
            (Block::Heading { level: a, .. }, Block::Heading { level: b, .. }) => a == b,
            _ => false,
        } {
            return false;
        }
        let replacement = document::RangedBlock {
            block: next_block,
            start: rb.start,
            end,
        };
        let range = self.layout.block_line_range(bi);
        if range.is_empty() {
            return false;
        }
        let mut local = document::layout_editor_with_references(
            std::slice::from_ref(&replacement),
            source,
            None,
            width,
            &|_| None,
            &self.references,
        );
        let Some(first) = local.lines.first() else {
            return false;
        };
        let y_offset = self.layout.lines[range.start].y - first.y;
        let old_bottom =
            self.layout.lines[range.end - 1].y + self.layout.lines[range.end - 1].height;
        for line in &mut local.lines {
            line.block = bi;
            line.y += y_offset;
        }
        let last = local.lines.last().unwrap();
        let height_delta = last.y + last.height - old_bottom;
        for line in &mut self.layout.lines[range.end..] {
            line.y += height_delta;
            if let Some((start, end)) = &mut line.source {
                *start = start.saturating_add_signed(delta);
                *end = end.saturating_add_signed(delta);
            }
            for item in &mut line.inline_images {
                let source = &mut item.image.source;
                source.start = source.start.saturating_add_signed(delta);
                source.end = source.end.saturating_add_signed(delta);
            }
        }
        let first_rendered = self.layout.lines.first().map_or(0, |line| line.block);
        let heading_index = self.parsed.blocks[first_rendered.min(bi)..bi]
            .iter()
            .filter(|rb| {
                matches!(
                    rb.block,
                    Block::Heading { .. } | Block::Aligned { level: 1..=6, .. }
                )
            })
            .count();
        let is_heading = matches!(replacement.block, Block::Heading { .. });
        if is_heading {
            let mut heading = local.headings.remove(0);
            heading.y += y_offset;
            self.layout.headings[heading_index] = heading;
        }
        for heading in &mut self.layout.headings[heading_index + usize::from(is_heading)..] {
            heading.y += height_delta;
        }
        self.layout.height += height_delta;
        self.layout.lines.splice(range, local.lines);
        self.parsed.blocks[bi] = replacement;
        for block in &mut self.parsed.blocks[bi + 1..] {
            block.start = block.start.saturating_add_signed(delta);
            block.end = block.end.saturating_add_signed(delta);
        }
        self.maps[bi].take();
        for mapping in &mut self.maps[bi + 1..] {
            if let Some(mapping) = mapping.get_mut() {
                mapping.rebase(delta);
            }
        }
        self.source = Rc::from(source);
        true
    }

    pub(crate) fn mapping(&self, block: usize) -> &super::rich::Mapping {
        self.maps[block].get_or_init(|| {
            self.mapping_cache.get_with_references(
                &self.parsed.blocks[block],
                &self.source,
                &self.references,
            )
        })
    }

    /// 光标可停留的最小偏移：文档头部之后。
    pub fn min_offset(&self) -> usize {
        self.parsed.body_start
    }

    fn line_of_offset(&self, offset: usize) -> Option<usize> {
        // 精确行优先。范围含右端；软换行处两行共享边界点并归入前一行，
        // 避免在软换行处按 End 时光标跳到下一行开头。
        let block = self.parsed.block_at(offset)?;
        let range = self.layout.block_line_range(block);
        self.layout.lines[range.clone()]
            .iter()
            .position(|l| matches!(l.source, Some((s, e)) if s <= offset && offset <= e))
            .map(|index| range.start + index)
    }

    /// 光标偏移 → (视觉行下标, 行内 x)。光标不在任何精确行上（理论上不会：活动块总是
    /// 原样显示）时退回到所属块的第一行行首。
    pub fn locate(&self, offset: usize) -> Option<(usize, f32)> {
        if let Some((line, rect)) = self.outer_caret(offset) {
            return Some((line, rect.left - self.layout.lines[line].x));
        }
        if let Some(i) = self.line_of_offset(offset) {
            let line = &self.layout.lines[i];
            let (s, _) = line.source.unwrap();
            let full: String = line.runs.iter().map(|r| r.text.as_str()).collect();
            let local = (offset - s).min(full.len());
            if let Some(shape) = super::measurement::shape(&full, line.style, text::Emphasis::None)
            {
                return Some((i, shape.caret(local)));
            }
            let prefix = &full[..floor_char_boundary(&full, local)];
            return Some((i, text::measure(prefix, line.style)));
        }
        let bi = self.parsed.block_at(offset)?;
        let visible = self.mapping(bi).visible_at(offset);
        let range = self.layout.block_line_range(bi);
        let i = self.layout.lines[range.clone()]
            .iter()
            .position(|l| {
                l.block == bi
                    && l.visible_start != usize::MAX
                    && l.visible_start <= visible
                    && visible
                        <= l.visible_start + l.runs.iter().map(text::visible_len).sum::<usize>()
            })
            .or_else(|| (!range.is_empty()).then_some(0))?
            + range.start;
        Some((
            i,
            run_caret(
                &self.layout.lines[i],
                visible.saturating_sub(self.layout.lines[i].visible_start),
            ),
        ))
    }

    /// 光标矩形（相对文档坐标，未加 area 与滚动）。
    pub fn caret(&self, offset: usize) -> Option<Rect> {
        if let Some((_, rect)) = self.outer_caret(offset) {
            return Some(rect);
        }
        let (i, x) = self.locate(offset)?;
        let line = &self.layout.lines[i];
        if line.decoration == document::Decoration::Interactive {
            let block = &self.parsed.blocks[line.block];
            let height = super::draw::TextStyle::Document.line_height();
            let y = if offset <= block.start {
                line.y
            } else {
                line.y + line.height - height
            };
            return Some(Rect::from_size(line.x, y, CARET_WIDTH, height));
        }
        Some(Rect::new(
            line.x + x,
            line.y,
            line.x + x + CARET_WIDTH,
            line.y + line.height,
        ))
    }

    /// y 落在第几行。行之间的空隙归上一行；顶部之上归第一行、底部之下归最后一行。
    pub fn line_at(&self, y: f32) -> Option<usize> {
        let lines = &self.layout.lines;
        if lines.is_empty() {
            return None;
        }
        Some(lines.partition_point(|line| line.y <= y).saturating_sub(1))
    }

    /// 点击 (x, y) → 源码偏移。
    pub fn hit(&self, source: &str, x: f32, y: f32) -> Option<usize> {
        let mut i = self.line_at(y)?;
        // Footnote labels and their body share one baseline. Their exact source
        // line precedes the body line, so the horizontal region resolves the tie.
        if let Some(label) = i.checked_sub(1).filter(|&label| {
            let label = &self.layout.lines[label];
            let body = &self.layout.lines[i];
            label.block == body.block
                && label.y == body.y
                && label.source.is_some()
                && label.decoration == document::Decoration::FootnoteDefinition
                && x < body.x
        }) {
            i = label;
        }
        if let Some(offset) = self.outer_hit(i, x, Some(y)) {
            return Some(offset);
        }
        Some(self.offset_in_line(source, i, x))
    }

    /// 返回指针下字形的源码位置。链接命中使用字形本身，避免字形右半边
    /// 对应的最近光标跳到下一个链接或其后的普通文字。
    pub(crate) fn link_source_under_x(&self, i: usize, x: f32) -> Option<usize> {
        let line = self.layout.lines.get(i)?;
        if line.source.is_some() || line.visible_start == usize::MAX {
            return None;
        }
        let mut left = line.x;
        let mut visible = line.visible_start;
        for (run_index, run) in line.runs.iter().enumerate() {
            let width = text::run_width(run, line.style);
            if !run.text.is_empty() && x >= left && x < left + width {
                if matches!(run.emphasis, text::Emphasis::Image { .. }) {
                    return line
                        .inline_images
                        .iter()
                        .find(|item| item.run == run_index)
                        .filter(|item| item.image.target.is_some())
                        .map(|item| item.image.source.start);
                }
                if !run.emphasis.is_link() {
                    return None;
                }
                let local_x = x - left - text::inline_code_padding(line.style, run.emphasis);
                let byte = if run.emphasis.is_inline_atom() {
                    0
                } else if let Some(shape) =
                    super::measurement::shape(&run.text, line.style, run.emphasis)
                {
                    // 字形簇可以从右向左排列，也可以包含多个 Unicode 字符。
                    shape
                        .clusters
                        .iter()
                        .find(|cluster| {
                            local_x >= cluster.leading.min(cluster.trailing)
                                && local_x < cluster.leading.max(cluster.trailing)
                        })
                        .or_else(|| {
                            shape.clusters.iter().min_by(|a, b| {
                                let distance = |cluster: &super::measurement::Cluster| {
                                    let start = cluster.leading.min(cluster.trailing);
                                    let end = cluster.leading.max(cluster.trailing);
                                    (start - local_x).max(local_x - end).max(0.0)
                                };
                                distance(a).total_cmp(&distance(b))
                            })
                        })
                        .map_or(0, |cluster| cluster.start)
                } else {
                    let mut right = 0.0;
                    let mut byte = 0;
                    for (start, ch) in run.text.char_indices() {
                        byte = start;
                        right += text::advance_for(ch, line.style, run.emphasis)
                            * line.style.font_size();
                        if local_x < right {
                            break;
                        }
                    }
                    byte
                };
                visible += run.text[..byte].chars().count();
                return Some(self.mapping(line.block).source_at(visible));
            }
            left += width;
            visible += text::visible_len(run);
        }
        None
    }

    /// 第 `i` 行上横坐标 `x`（相对内容区左缘）对应的源码偏移。
    pub fn offset_in_line(&self, source: &str, i: usize, x: f32) -> usize {
        if let Some(offset) = self.outer_hit(i, x, None) {
            return offset;
        }
        let line = &self.layout.lines[i];
        let local_x = (x - line.x).max(0.0);
        if line.source.is_none()
            && matches!(&self.parsed.blocks[line.block].block, Block::Callout { header: true, text, .. } if text.is_empty())
        {
            let map = self.mapping(line.block);
            return if local_x < text::measure_runs(&line.runs, line.style) * 0.5 {
                map.start
            } else {
                map.end
            };
        }
        // 走到 x 处是第几个字符（过了字符中线算右边）
        let mut walked = 0.0;
        let mut chars = 0usize;
        let mut bytes = 0usize;
        'runs: for run in &line.runs {
            if line.source.is_none() && run.emphasis.is_inline_atom() {
                let width = text::run_width(run, line.style);
                if local_x < walked + width / 2.0 {
                    break;
                }
                walked += width;
                chars += text::visible_len(run);
                bytes += run.text.len();
                continue;
            }
            if let Some(shape) = super::measurement::shape(&run.text, line.style, run.emphasis) {
                if local_x <= walked + shape.width {
                    let byte = shape.hit(local_x - walked);
                    bytes += byte;
                    chars += run.text[..byte].chars().count();
                    break;
                }
                walked += shape.width;
                bytes += run.text.len();
                chars += run.text.chars().count();
                continue;
            }
            for ch in run.text.chars() {
                let w = text::advance_for(ch, line.style, run.emphasis) * line.style.font_size();
                if local_x < walked + w / 2.0 {
                    break 'runs;
                }
                walked += w;
                chars += 1;
                bytes += ch.len_utf8();
            }
        }
        if let Some((s, _)) = line.source {
            return s + bytes;
        }
        // 渲染行：可见字符序号 → 源码偏移
        let rb = &self.parsed.blocks[line.block];
        let block_src = source.get(rb.start..rb.end).unwrap_or("");
        if line.visible_start == usize::MAX {
            // 项目符号：落到文字开头
            return rb.start + content_start(&rb.block, block_src);
        }
        self.mapping(line.block)
            .source_at(line.visible_start + chars)
    }

    /// 上下移动。`desired_x` 是跨多次移动保持的目标横坐标（相对内容区左缘）。
    pub fn move_vertical(&self, source: &str, offset: usize, delta: i32, desired_x: f32) -> usize {
        let Some((i, _)) = self.locate(offset) else {
            return offset;
        };
        let n = self.layout.lines.len() as i32;
        let mut target = i as i32 + delta;
        // 跳过没有文字的装饰行（分隔线）
        while target >= 0
            && target < n
            && self.layout.lines[target as usize].source.is_none()
            && (self.layout.lines[target as usize].runs.is_empty()
                || self.layout.lines[target as usize].visible_start == usize::MAX)
        {
            target += delta.signum();
        }
        if target < 0 {
            return self.line_bounds(offset).0.min(offset);
        }
        if target >= n {
            return self.line_bounds(offset).1.max(offset);
        }
        self.offset_in_line(source, target as usize, desired_x)
    }

    /// 当前行的首/尾偏移（Home / End）。渲染行退回块的首/尾。
    pub fn line_bounds(&self, offset: usize) -> (usize, usize) {
        if self.outer_caret(offset).is_some() {
            let block = &self.parsed.blocks[self.parsed.block_at(offset).unwrap()];
            return (block.start, block.end);
        }
        if let Some(i) = self.line_of_offset(offset) {
            return self.layout.lines[i].source.unwrap();
        }
        let Some((i, _)) = self.locate(offset) else {
            return (offset, offset);
        };
        let line = &self.layout.lines[i];
        let map = self.mapping(line.block);
        (
            map.source_at(line.visible_start),
            map.source_at(
                line.visible_start + line.runs.iter().map(text::visible_len).sum::<usize>(),
            ),
        )
    }

    pub fn move_horizontal(&self, buffer: &mut TextBuffer, right: bool, extend: bool) {
        if buffer.has_selection() && !extend {
            let (a, b) = buffer.selection();
            buffer.set_cursor(if right { b } else { a }, false);
            return;
        }
        let at = buffer.cursor();
        let Some(bi) = self.parsed.block_at(at) else {
            return;
        };
        let rb = &self.parsed.blocks[bi];
        let code_body = super::rich::code_body(rb, buffer.text());
        let editable_code = matches!(
            &rb.block,
            Block::Code { lang, .. } if !lang.eq_ignore_ascii_case("mochi-button")
        );
        if !super::editor_preferences::current().live_line_source && rb.block.has_outer_caret() {
            let next = if editable_code {
                if right && at <= rb.start {
                    Some(code_body.start)
                } else if right && at == code_body.end && at < rb.end {
                    Some(rb.end)
                } else if !right && at >= rb.end && code_body.end < rb.end {
                    Some(code_body.end)
                } else if !right && at == code_body.start {
                    Some(rb.start)
                } else {
                    None
                }
            } else if right && at < rb.end {
                Some(rb.end)
            } else if !right && at > rb.start {
                Some(rb.start)
            } else {
                None
            };
            if let Some(next) = next {
                buffer.set_cursor(next, extend);
                return;
            }
        }
        if super::editor_preferences::current().live_line_source
            || (editable_code
                && if right {
                    at < code_body.end
                } else {
                    at > code_body.start
                })
        {
            if right {
                buffer.move_right(extend);
            } else if at > self.min_offset() {
                buffer.move_left(extend);
            }
            return;
        }
        let map = self.mapping(bi);
        let next = if right {
            map.units
                .iter()
                .find(|u| u.source.end > at)
                .map(|u| u.source.end)
        } else {
            map.units
                .iter()
                .rev()
                .find(|u| u.source.start < at)
                .map(|u| u.source.start)
        };
        let next = next.or_else(|| {
            let target = if right {
                self.layout
                    .lines
                    .iter()
                    .find(|l| l.block > bi && l.visible_start != usize::MAX)
            } else {
                self.layout
                    .lines
                    .iter()
                    .rev()
                    .find(|l| l.block < bi && l.visible_start != usize::MAX)
            }?;
            Some(if let Some((s, e)) = target.source {
                if right {
                    s
                } else {
                    e
                }
            } else if right {
                self.mapping(target.block).start
            } else {
                self.mapping(target.block).end
            })
        });
        if let Some(next) = next {
            buffer.set_cursor(next.max(self.min_offset()), extend);
        }
    }

    pub fn selected_text(&self, buffer: &TextBuffer) -> String {
        let (a, b) = buffer.selection();
        let mut text = String::new();
        for (i, rb) in self.parsed.blocks.iter().enumerate() {
            if rb.end < a || rb.start >= b {
                continue;
            }
            let value = if let Block::Container(panel) = &rb.block {
                panel.title.clone()
            } else if matches!(rb.block, Block::FootnoteDefinition { .. }) {
                let raw = &buffer.text()[rb.start..rb.end];
                let mut value = String::new();
                if let Some(label) = text::footnotes::definition_label_range(raw) {
                    let label = rb.start + label.start..rb.start + label.end;
                    let start = a.max(label.start);
                    let end = b.min(label.end);
                    if start < end {
                        value.push_str(&buffer.text()[start..end]);
                    }
                    // Copy the original field separator when selection crosses
                    // from the label into the body; the hidden `]:` stays hidden.
                    let body = super::rich::body_range(rb, buffer.text());
                    let start = a.max(label.end + 2);
                    let end = b.min(body.start);
                    if start < end {
                        value.push_str(&buffer.text()[start..end]);
                    }
                }
                for unit in self
                    .mapping(i)
                    .units
                    .iter()
                    .filter(|unit| unit.source.start < b && unit.source.end > a)
                {
                    value.push_str(unit.text.as_str());
                }
                value
            } else if matches!(rb.block, Block::Code { .. }) {
                let range = super::rich::code_body(rb, buffer.text());
                buffer.text()[a.max(range.start).min(range.end)..b.min(range.end).max(range.start)]
                    .to_owned()
            } else {
                self.mapping(i)
                    .units
                    .iter()
                    .filter(|u| u.source.start < b && u.source.end > a)
                    .map(|u| u.text.as_str())
                    .collect()
            };
            text.push_str(&value);
            // Blank blocks contribute their original line endings. A gap with
            // skipped syntax contributes only the preceding block's ending,
            // even if a hidden comment or definition spans several lines.
            if let Some(next) = self.parsed.blocks.get(i + 1) {
                let gap = &buffer.text()[rb.end..next.start];
                let separator_len = if gap.trim().is_empty() {
                    gap.len()
                } else {
                    gap.bytes()
                        .take_while(|b| matches!(b, b'\r' | b'\n'))
                        .count()
                };
                let start = rb.end.max(a);
                let end = (rb.end + separator_len).min(b);
                if start < end {
                    text.push_str(&buffer.text()[start..end]);
                }
            }
        }
        text
    }
}

/// 在每个完整的成形 run 内测量，保留粗体/斜体宽度和公式原子。
/// 对展平后的纯字符串测量会把光标放到错误的字形上。
fn run_caret(line: &document::LaidOutLine, mut visible: usize) -> f32 {
    let mut x = 0.0;
    for run in &line.runs {
        let n = text::visible_len(run);
        if visible >= n {
            x += text::run_width(run, line.style);
            visible -= n;
            continue;
        }
        if run.emphasis.is_inline_atom() {
            return x;
        }
        let byte = run
            .text
            .char_indices()
            .nth(visible)
            .map(|(i, _)| i)
            .unwrap_or(run.text.len());
        return x + super::measurement::shape(&run.text, line.style, run.emphasis)
            .map(|s| s.caret(byte))
            .unwrap_or_else(|| {
                run.text[..byte]
                    .chars()
                    .map(|c| {
                        text::advance_for(c, line.style, run.emphasis) * line.style.font_size()
                    })
                    .sum()
            });
    }
    x
}

fn floor_char_boundary(s: &str, index: usize) -> usize {
    let mut i = index.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// 块可见文本在块源码里从第几个字节开始（跳过 `# `、`> `、`- [ ] ` 这类前缀）。
fn content_start(block: &Block, block_src: &str) -> usize {
    if matches!(block, Block::FootnoteDefinition { .. }) {
        return text::footnotes::definition(block_src).map_or(0, |(_, start)| start);
    }
    let indent = block_src.len() - block_src.trim_start().len();
    let trimmed = &block_src[indent..];
    let prefix = match block {
        Block::Aligned { .. } => trimmed.find('>').map(|i| i + 1).unwrap_or(0),
        Block::Heading { .. } => {
            return mochi_core::markdown_lite::parse_atx_heading(block_src)
                .map_or(indent, |heading| heading.body_start);
        }
        Block::Quote { .. } => document::quote_prefix(trimmed).1,
        Block::Callout { header, .. } => document::callout_body_start(trimmed, *header),
        Block::ListItem { .. } => {
            let mut p = 0;
            for bullet in [
                "- [ ] ", "- [x] ", "- [X] ", "* [ ] ", "* [x] ", "+ [ ] ", "- ", "* ", "+ ",
            ] {
                if trimmed.starts_with(bullet) {
                    p = bullet.len();
                    break;
                }
            }
            if p == 0 {
                let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
                if digits > 0
                    && (trimmed[digits..].starts_with(". ") || trimmed[digits..].starts_with(") "))
                {
                    p = digits + 2;
                }
            }
            p
        }
        Block::Code { .. } => return trimmed.find('\n').map_or(0, |i| indent + i + 1),
        _ => 0,
    };
    indent + prefix
}

/// 可见字符序号 → 块内字节偏移。
/// 测试与实际命中测试复用同一份叶子源码映射。
#[cfg(test)]
pub fn visible_to_source(block: &Block, block_src: &str, visible_index: usize) -> usize {
    let rb = document::RangedBlock {
        block: block.clone(),
        start: 0,
        end: block_src.len(),
    };
    super::rich::Mapping::block(&rb, block_src).source_at(visible_index)
}

#[cfg(test)]
mod tests;

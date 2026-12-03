//! 在富文本块内容与 Markdown 源码范围之间建立映射。
use super::*;

#[derive(Debug, Clone)]
pub struct Mapping {
    pub units: UnitList,
    pub(super) wrappers: WrapperList,
    pub start: usize,
    pub end: usize,
}

/// 定位真正的行内正文，包括 HTML 对齐包裹和列表缩进。在已知正文里
/// 搜索，才不会匹配到目标或 HTML 属性里的 wiki 链接别名。
pub fn body_range(rb: &RangedBlock, source: &str) -> Range<usize> {
    let raw = &source[rb.start..rb.end];
    if matches!(rb.block, Block::FootnoteDefinition { .. }) {
        let start = text::footnotes::definition(raw).map_or(0, |(_, start)| start);
        return rb.start + start..rb.end;
    }
    let body = match &rb.block {
        Block::Heading { text, .. }
        | Block::ListItem { text, .. }
        | Block::Aligned { text, .. }
        | Block::Paragraph(text)
        | Block::Quote { text, .. }
        | Block::Callout { text, .. } => text,
        _ => return rb.start..rb.end,
    };
    let prefix = match &rb.block {
        Block::Aligned { .. } => raw.find('>').map(|i| i + 1).unwrap_or(0),
        Block::Quote { .. } => crate::ui::document::quote_prefix(raw).1,
        Block::Callout { header, .. } => crate::ui::document::callout_body_start(raw, *header),
        Block::Heading { .. } => setext_title_prefix(raw).unwrap_or_else(|| {
            mochi_core::markdown_lite::parse_atx_heading(raw)
                .map_or(0, |heading| heading.body_start)
        }),
        Block::ListItem { .. } => {
            let indent = raw.len() - raw.trim_start().len();
            let s = &raw[indent..];
            let task = s.as_bytes();
            let n = if task.len() >= 6
                && matches!(task[0], b'-' | b'*' | b'+')
                && task[1..3] == *b" ["
                && matches!(task[3], b' ' | b'x' | b'X')
                && task[4..6] == *b"] "
            {
                6
            } else if s.starts_with('>') {
                1
            } else {
                s.find(' ').map(|i| i + 1).unwrap_or(0)
            };
            (indent + n).min(raw.len())
        }
        _ => 0,
    };
    let start = rb.start + prefix + raw[prefix..].find(body.as_str()).unwrap_or(0);
    start..(start + body.len()).min(rb.end)
}

fn setext_title_prefix(raw: &str) -> Option<usize> {
    let newline = raw.find('\n')?;
    let title = raw[..newline].strip_suffix('\r').unwrap_or(&raw[..newline]);
    let underline = &raw[newline + 1..];
    mochi_core::markdown_lite::setext_underline_level(underline)?;
    Some(title.len() - title.trim_start_matches(' ').len())
}

fn default_callout_label(rb: &RangedBlock, source: &str) -> Option<Range<usize>> {
    if !matches!(&rb.block, Block::Callout { header: true, text, .. } if text.is_empty()) {
        return None;
    }
    let (label, _) = crate::ui::document::callout_label_ranges(source.get(rb.start..rb.end)?)?;
    Some(rb.start + label.start..rb.start + label.end)
}

impl Mapping {
    /// 普通文本块的廉价精确答案。有歧义的标记交给 `block_text`，
    /// 评论序号的过滤结果因此保持不变。
    pub(in crate::ui) fn obvious_block_text(rb: &RangedBlock, source: &str) -> Option<bool> {
        if default_callout_label(rb, source).is_some() {
            return Some(true);
        }
        if matches!(rb.block, Block::Code { .. }) {
            return Some(!source[code_body(rb, source)].is_empty());
        }
        if matches!(
            rb.block,
            Block::Container(_)
                | Block::Table { .. }
                | Block::Image { .. }
                | Block::Interactive(_)
                | Block::LinkedBase { .. }
                | Block::Divider
                | Block::AiLocator(_)
                | Block::ObjectReference(_)
                | Block::Math(_)
        ) {
            return Some(false);
        }
        let body = &source[body_range(rb, source)];
        if body.is_empty() {
            return Some(false);
        }
        // 链接/HTML/实体/公式会吞掉本该可见的字母。
        // 没有这些结构时，字母或空白穿过行内标记仍会保留。
        if !body.contains(['<', '[', '$', '&'])
            && body
                .chars()
                .any(|ch| ch.is_alphanumeric() || ch.is_whitespace())
        {
            Some(true)
        } else {
            None
        }
    }

    /// 返回可见的锚点文字，不分配字符表，也不建编辑映射。
    /// 公式保留可读的 `$…$` 标签，其余文字与渲染结果一致。
    pub(in crate::ui) fn block_text(rb: &RangedBlock, source: &str) -> String {
        let references = if source
            .get(rb.start..rb.end)
            .is_some_and(|raw| raw.contains('['))
        {
            text::ReferenceContext::new(source)
        } else {
            text::ReferenceContext::default()
        };
        Self::block_text_with_references(rb, source, &references)
    }

    pub(in crate::ui) fn block_text_with_references(
        rb: &RangedBlock,
        source: &str,
        references: &text::ReferenceContext,
    ) -> String {
        if let Some(label) = default_callout_label(rb, source) {
            return source[label].to_owned();
        }
        if matches!(rb.block, Block::Code { .. }) {
            return source[code_body(rb, source)].to_owned();
        }
        if matches!(
            rb.block,
            Block::Container(_)
                | Block::Table { .. }
                | Block::Image { .. }
                | Block::Interactive(_)
                | Block::LinkedBase { .. }
                | Block::Divider
                | Block::AiLocator(_)
                | Block::ObjectReference(_)
                | Block::Math(_)
        ) {
            return String::new();
        }
        let content = &source[body_range(rb, source)];
        let mut text = String::with_capacity(content.len());
        for span in text::parse_inline_document_with_references(content, references).spans {
            if span.run.emphasis.base() == crate::ui::text::Emphasis::Math {
                text.push('$');
                text.push_str(&span.run.text);
                text.push('$');
                continue;
            }
            text.push_str(&span.run.text);
        }
        text
    }

    /// 缓存的块可能因文档前方的编辑而移动。单元和包裹区间相对于
    /// 共享源码保持不变；rebase 只挪动这个轻量视图的原点。
    pub(in crate::ui) fn rebase(&mut self, delta: isize) {
        self.units.rebase(delta);
        self.wrappers.rebase(delta);
        self.start = self.start.saturating_add_signed(delta);
        self.end = self.end.saturating_add_signed(delta);
    }

    pub fn inline(source: &str, range: Range<usize>) -> Self {
        let references = if source[range.clone()].contains('[') {
            text::ReferenceContext::new(source)
        } else {
            text::ReferenceContext::default()
        };
        Self::inline_with_references(source, range, &references)
    }

    pub fn inline_with_references(
        source: &str,
        range: Range<usize>,
        references: &text::ReferenceContext,
    ) -> Self {
        let storage: Rc<str> = Rc::from(&source[range.clone()]);
        Self::from_inline_storage_with_references(storage, 0..range.len(), range.start, references)
    }

    /// 为代码体和评论锚点构造单字符映射（其源码字符全部原样可见）。
    pub(in crate::ui) fn plain(source: &str, range: Range<usize>) -> Self {
        let storage: Rc<str> = Rc::from(&source[range.clone()]);
        let mut builder = UnitBuilder::default();
        for (visible, (start, ch)) in storage.char_indices().enumerate() {
            let end = start + ch.len_utf8();
            builder.push_source(start..end, visible..visible + 1);
        }
        let (chunks, unit_count) = builder.finish(&storage);
        Self::from_parts(
            storage,
            range.start,
            chunks,
            unit_count,
            Vec::new(),
            range.start,
            range.end,
        )
    }

    pub(super) fn from_inline_storage_with_references(
        storage: Rc<str>,
        content_range: Range<usize>,
        origin: usize,
        references: &text::ReferenceContext,
    ) -> Self {
        let content = &storage[content_range.clone()];
        let parsed = text::parse_inline_document_with_references(content, references);
        let mut wrappers = parsed
            .wrappers
            .into_iter()
            .map(|(full, body)| WrapperData {
                full: content_range.start + full.start..content_range.start + full.end,
                body: content_range.start + body.start..content_range.start + body.end,
            })
            .collect::<Vec<_>>();
        wrappers.sort_by_key(|w| (w.full.start, w.full.end, w.body.start, w.body.end));
        wrappers.dedup();
        let mut visible = 0;
        let mut builder = UnitBuilder::default();
        for span in parsed.spans {
            let source =
                content_range.start + span.source.start..content_range.start + span.source.end;
            let raw = &storage[source.clone()];
            if span.run.emphasis.is_inline_atom() {
                let count = text::visible_len(&span.run);
                let text = if span.run.emphasis.base() == text::Emphasis::Math {
                    UnitText::Source(source.clone())
                } else {
                    UnitText::Owned(Rc::from(span.run.text))
                };
                builder.push_single(UnitData {
                    source,
                    visible: visible..visible + count,
                    text,
                });
                visible += count;
                continue;
            }
            if raw == span.run.text {
                for (at, ch) in raw.char_indices() {
                    let start = source.start + at;
                    builder.push_source(start..start + ch.len_utf8(), visible..visible + 1);
                    visible += 1;
                }
            } else if !span.run.text.is_empty() {
                let count = text::visible_len(&span.run);
                builder.push_single(UnitData {
                    source,
                    visible: visible..visible + count,
                    text: UnitText::Owned(Rc::from(span.run.text)),
                });
                visible += count;
            }
        }
        let (chunks, unit_count) = builder.finish(&storage);
        let mut start = origin + content_range.start;
        let mut end = origin + content_range.end;
        if let Some(first) = chunks.first() {
            start = origin + first.source_start();
        }
        if let Some(last) = chunks.last() {
            end = origin + last.source_end();
        }
        // 空的 HTML 标记是合法的输入位置，不是可见的标签。
        if unit_count == 0 {
            if let Some(w) = wrappers.iter().rev().find(|w| w.body.is_empty()) {
                start = origin + w.body.start;
                end = origin + w.body.end;
            }
        }
        Self::from_parts(storage, origin, chunks, unit_count, wrappers, start, end)
    }

    pub fn block(rb: &RangedBlock, source: &str) -> Self {
        let references = if source
            .get(rb.start..rb.end)
            .is_some_and(|raw| raw.contains('['))
        {
            text::ReferenceContext::new(source)
        } else {
            text::ReferenceContext::default()
        };
        Self::block_with_references(rb, source, &references)
    }

    pub fn block_with_references(
        rb: &RangedBlock,
        source: &str,
        references: &text::ReferenceContext,
    ) -> Self {
        if matches!(
            rb.block,
            Block::Code { .. }
                | Block::Container(_)
                | Block::Table { .. }
                | Block::Image { .. }
                | Block::Interactive(_)
                | Block::LinkedBase { .. }
                | Block::Divider
                | Block::AiLocator(_)
                | Block::ObjectReference(_)
                | Block::Math(_)
        ) {
            return Self::empty(rb.start, rb.end);
        }
        let raw = source.get(rb.start..rb.end).unwrap_or("");
        let storage: Rc<str> = Rc::from(raw);
        Self::block_with_storage_and_references(rb, source, storage, references)
    }

    /// Tables have a separate cell editor, but source selections still need the
    /// same whole-leaf contract for their images and surrounding link wrappers.
    pub(super) fn selection_block_with_references(
        rb: &RangedBlock,
        source: &str,
        references: &text::ReferenceContext,
    ) -> Self {
        if matches!(rb.block, Block::Table { .. }) {
            Self::inline_with_references(source, rb.start..rb.end, references)
        } else {
            Self::block_with_references(rb, source, references)
        }
    }

    /// 与 [`Mapping::block`] 相同，但复用缓存条目的不可变原始块存储，
    /// 缓存键与映射便不必各自持有重复的文本。
    pub(in crate::ui) fn block_with_storage_and_references(
        rb: &RangedBlock,
        source: &str,
        storage: Rc<str>,
        references: &text::ReferenceContext,
    ) -> Self {
        if default_callout_label(rb, source).is_some() {
            if let Some((label, syntax)) = crate::ui::document::callout_label_ranges(&storage) {
                let start = rb.start + label.start;
                let end = rb.start + label.end;
                let visible = storage[label.clone()].chars().count();
                let mut builder = UnitBuilder::default();
                builder.push_single(UnitData {
                    source: label.clone(),
                    visible: 0..visible,
                    text: UnitText::Source(label.clone()),
                });
                let (chunks, count) = builder.finish(&storage);
                return Self::from_parts(
                    storage,
                    rb.start,
                    chunks,
                    count,
                    vec![WrapperData {
                        full: syntax,
                        body: label,
                    }],
                    start,
                    end,
                );
            }
        }
        if matches!(
            rb.block,
            Block::Code { .. }
                | Block::Container(_)
                | Block::Table { .. }
                | Block::Image { .. }
                | Block::Interactive(_)
                | Block::LinkedBase { .. }
                | Block::Divider
                | Block::AiLocator(_)
                | Block::ObjectReference(_)
                | Block::Math(_)
        ) {
            return Self::empty(rb.start, rb.end);
        }
        let body = body_range(rb, source);
        let content_range = body.start.saturating_sub(rb.start)..body.end.saturating_sub(rb.start);
        Self::from_inline_storage_with_references(storage, content_range, rb.start, references)
    }

    pub(super) fn from_parts(
        storage: Rc<str>,
        origin: usize,
        chunks: Vec<UnitChunk>,
        unit_count: usize,
        wrappers: Vec<WrapperData>,
        start: usize,
        end: usize,
    ) -> Self {
        let data = Rc::new(MappingData {
            storage,
            chunks,
            unit_count,
            wrappers,
        });
        Self {
            units: UnitList::new(data.clone(), origin),
            wrappers: WrapperList::new(data, origin),
            start,
            end,
        }
    }

    pub(super) fn empty(start: usize, end: usize) -> Self {
        Self {
            units: UnitList::default(),
            wrappers: WrapperList::default(),
            start,
            end,
        }
    }

    pub(in crate::ui) fn memory_bytes(&self) -> usize {
        // 两个视图共享同一份 `MappingData`；分配只计一次。
        self.units.memory_bytes()
    }

    pub fn source_at(&self, visible: usize) -> usize {
        let chunks = &self.units.data.chunks;
        let index = chunks.partition_point(|chunk| chunk.visible().end <= visible);
        let Some(chunk) = chunks.get(index) else {
            return self.end;
        };
        match chunk {
            UnitChunk::Source(chunk) => {
                if visible <= chunk.visible.start {
                    self.units.origin + chunk.source.start
                } else {
                    let unit = (visible - chunk.visible.start).min(chunk.unit_count() - 1);
                    self.units.origin + chunk.byte_at(&self.units.data.storage, unit)
                }
            }
            UnitChunk::Single(unit) => {
                if visible <= unit.visible.start {
                    self.units.origin + unit.source.start
                } else {
                    self.units.origin + unit.source.end
                }
            }
        }
    }

    /// A projected leaf owns its complete source spelling. Selection endpoints
    /// received from source mode or an external caller must not split an entity,
    /// explicit break, formula, or inline image when rich editing resumes.
    pub(in crate::ui) fn expand_atomic_range(&self, range: Range<usize>) -> Range<usize> {
        if range.is_empty() {
            return range;
        }
        let mut expanded = range;
        for chunk in &self.units.data.chunks {
            let UnitChunk::Single(unit) = chunk else {
                continue;
            };
            let start = self.units.origin + unit.source.start;
            let end = self.units.origin + unit.source.end;
            if start < expanded.end && end > expanded.start {
                expanded.start = expanded.start.min(start);
                expanded.end = expanded.end.max(end);
            }
        }
        expanded
    }

    pub(super) fn atomic_range_at(&self, source: usize) -> Option<Range<usize>> {
        self.units.data.chunks.iter().find_map(|chunk| {
            let UnitChunk::Single(unit) = chunk else {
                return None;
            };
            let range = self.units.origin + unit.source.start..self.units.origin + unit.source.end;
            (range.start < source && source < range.end).then_some(range)
        })
    }

    /// An explicit break has no glyph, but its complete source spelling still
    /// needs selection feedback at the end of the preceding visual row.
    pub(in crate::ui) fn line_break_source(&self, visible: usize) -> Option<Range<usize>> {
        let data = &self.units.data;
        let index = data
            .chunks
            .partition_point(|chunk| chunk.visible().end <= visible);
        match data.chunks.get(index)? {
            UnitChunk::Source(chunk) => {
                let start = chunk.byte_at(&data.storage, visible - chunk.visible.start);
                (data.storage.as_bytes().get(start) == Some(&b'\n'))
                    .then_some(self.units.origin + start..self.units.origin + start + 1)
            }
            UnitChunk::Single(unit) => {
                let unit = unit.view(data, self.units.origin);
                (unit.visible.start == visible && unit.text.as_str() == "\n").then_some(unit.source)
            }
        }
    }

    pub fn visible_at(&self, source: usize) -> usize {
        let chunks = &self.units.data.chunks;
        let index = chunks.partition_point(|chunk| {
            self.units.origin.saturating_add(chunk.source_end()) <= source
        });
        let Some(chunk) = chunks.get(index) else {
            return chunks.last().map(|chunk| chunk.visible().end).unwrap_or(0);
        };
        match chunk {
            UnitChunk::Source(chunk) => {
                let relative = source.saturating_sub(self.units.origin);
                chunk.visible.start
                    + chunk.first_unit_with_end_after(&self.units.data.storage, relative)
            }
            UnitChunk::Single(unit) => unit.visible.start,
        }
    }
}

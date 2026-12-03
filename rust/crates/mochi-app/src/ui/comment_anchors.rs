//! 兼容 Electron 版的 UTF-16 评论锚点，作用于编辑器可见文本。
use super::{
    document::{self, Block},
    rich::Mapping,
    text::ReferenceContext,
};
use mochi_core::sidecars::CommentAnchor;
use std::ops::Range;
#[cfg(test)]
struct TextBlock {
    mapping: Mapping,
    text: String,
    kind: &'static str,
    start: usize,
    end: usize,
}
#[cfg(test)]
fn blocks(source: &str) -> Vec<TextBlock> {
    let mut out = Vec::new();
    for rb in document::parse_ranged(source).blocks {
        let kind = match rb.block {
            Block::Heading { .. } => "heading",
            Block::Code { .. } => "codeBlock",
            _ => "paragraph",
        };
        let mapping = if matches!(rb.block, Block::Code { .. }) {
            let range = super::rich::code_body(&rb, source);
            Mapping::plain(source, range)
        } else {
            Mapping::block(&rb, source)
        };
        if mapping.units.is_empty() {
            continue;
        }
        let start = mapping.units.iter().next().unwrap().source.start;
        let end = mapping.units.iter().next_back().unwrap().source.end;
        let text = mapping.units.iter().map(|u| u.text.as_str()).collect();
        out.push(TextBlock {
            start,
            end,
            mapping,
            text,
            kind,
        });
    }
    out
}
fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}
fn byte_at(text: &str, offset: usize) -> usize {
    let mut n = 0;
    for (i, ch) in text.char_indices() {
        if n >= offset {
            return i;
        }
        n += ch.len_utf16();
    }
    text.len()
}
#[cfg(test)]
fn legacy_create(source: &str, range: Range<usize>, kind: &str) -> Option<CommentAnchor> {
    let blocks = blocks(source);
    let (index, block) = blocks
        .iter()
        .enumerate()
        .find(|(_, b)| b.start <= range.end && range.start <= b.end)?;
    let before = block
        .mapping
        .units
        .iter()
        .take_while(|u| u.source.end <= range.start)
        .map(|u| u.text.as_str())
        .collect::<String>();
    let selected = block
        .mapping
        .units
        .iter()
        .filter(|u| u.source.start < range.end && u.source.end > range.start)
        .map(|u| u.text.as_str())
        .collect::<String>();
    let start = utf16_len(&before);
    let end = start + utf16_len(&selected);
    Some(CommentAnchor {
        kind: kind.into(),
        selected_text: selected,
        block_text: block.text.clone(),
        block_type: block.kind.into(),
        block_index: index as i64,
        start_offset: start as i64,
        end_offset: end as i64,
        prefix: block.text
            [byte_at(&block.text, start.saturating_sub(32))..byte_at(&block.text, start)]
            .into(),
        suffix: block.text[byte_at(&block.text, end)..byte_at(&block.text, end + 32)].into(),
    })
}
#[cfg(test)]
fn dice(a: &str, b: &str) -> f64 {
    let normalize = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .encode_utf16()
            .collect::<Vec<_>>()
    };
    let (a, b) = (normalize(a), normalize(b));
    if a == b {
        return 1.0;
    }
    if a.len() < 2 || b.len() < 2 {
        return 0.0;
    }
    let mut pairs = std::collections::HashMap::new();
    for pair in a.windows(2) {
        *pairs.entry((pair[0], pair[1])).or_insert(0) += 1;
    }
    let mut hits = 0;
    for pair in b.windows(2) {
        if let Some(count) = pairs.get_mut(&(pair[0], pair[1])) {
            if *count > 0 {
                *count -= 1;
                hits += 1;
            }
        }
    }
    2.0 * hits as f64 / (a.len() + b.len() - 2) as f64
}
#[cfg(test)]
fn legacy_resolve(source: &str, anchor: &CommentAnchor) -> Option<Range<usize>> {
    if anchor.kind == "document" {
        return None;
    }
    let blocks = blocks(source);
    let (block, score) = blocks
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let score = dice(&anchor.block_text, &b.text)
                + if b.kind == anchor.block_type {
                    0.08
                } else {
                    0.0
                }
                + (0.06 - (i as i64 - anchor.block_index).abs() as f64 * 0.01).max(0.0)
                + if !anchor.selected_text.is_empty() && b.text.contains(&anchor.selected_text) {
                    0.25
                } else {
                    0.0
                };
            (b, score)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    if score < 0.18 {
        return None;
    }
    let selected = (!anchor.selected_text.is_empty())
        .then(|| block.text.find(&anchor.selected_text))
        .flatten();
    let start = selected
        .or_else(|| {
            (!anchor.prefix.is_empty())
                .then(|| {
                    block
                        .text
                        .find(&anchor.prefix)
                        .map(|i| i + anchor.prefix.len())
                })
                .flatten()
        })
        .unwrap_or_else(|| byte_at(&block.text, anchor.start_offset.max(0) as usize));
    let end = selected
        .map(|i| i + anchor.selected_text.len())
        .or_else(|| {
            (!anchor.suffix.is_empty())
                .then(|| block.text[start..].find(&anchor.suffix).map(|i| i + start))
                .flatten()
        })
        .unwrap_or_else(|| byte_at(&block.text, anchor.end_offset.max(0) as usize))
        .max(start);
    let mut offset = 0;
    let mut chosen = block.mapping.units.iter().filter(|u| {
        let from = offset;
        offset += u.text.as_str().len();
        from < end && offset > start
    });
    let first = chosen.next()?;
    let last = chosen.last().unwrap_or_else(|| first.clone());
    Some(first.source.start..last.source.end)
}
struct IndexedBlock {
    parsed_index: usize,
    text: std::cell::OnceCell<String>,
    legacy_break_text: std::cell::OnceCell<Option<String>>,
    kind: &'static str,
}

#[derive(Default)]
pub struct IndexCache {
    source: String,
    entries: Vec<IndexEntry>,
    reference_fingerprint: u64,
}

struct IndexEntry {
    range: Range<usize>,
    variant: std::mem::Discriminant<Block>,
    nonempty: bool,
}

/// 为一批锚点建一个轻量的可见文本索引。文档已有的解析结果直接借用；
/// 只有最终命中的块才需要字符映射。
pub struct Resolver<'a> {
    source: &'a str,
    parsed: &'a document::Parsed,
    blocks: Vec<IndexedBlock>,
    next_parsed: usize,
    cache: Option<&'a mut IndexCache>,
    next_entries: Vec<IndexEntry>,
}

fn block_kind(block: &Block) -> &'static str {
    match block {
        Block::Heading { .. } => "heading",
        Block::Code { .. } => "codeBlock",
        _ => "paragraph",
    }
}

fn mapping(block: &document::RangedBlock, source: &str, references: &ReferenceContext) -> Mapping {
    if matches!(block.block, Block::Code { .. }) {
        Mapping::plain(source, super::rich::code_body(block, source))
    } else {
        Mapping::block_with_references(block, source, references)
    }
}

fn normalize(text: &str) -> Vec<u16> {
    let mut units = Vec::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !units.is_empty() {
            units.push(b' ' as u16);
        }
        units.extend(word.encode_utf16());
    }
    units
}

struct Dice {
    units: Vec<u16>,
    pairs: std::collections::HashMap<(u16, u16), usize>,
}

impl Dice {
    fn new(text: &str) -> Self {
        let units = normalize(text);
        let mut pairs = std::collections::HashMap::new();
        for pair in units.windows(2) {
            *pairs.entry((pair[0], pair[1])).or_insert(0) += 1;
        }
        Self { units, pairs }
    }

    fn score(&self, text: &str) -> f64 {
        let units = normalize(text);
        if self.units == units {
            return 1.0;
        }
        if self.units.len() < 2 || units.len() < 2 {
            return 0.0;
        }
        let mut used = std::collections::HashMap::new();
        let mut hits = 0;
        for pair in units.windows(2) {
            let key = (pair[0], pair[1]);
            if let Some(&limit) = self.pairs.get(&key) {
                let count = used.entry(key).or_insert(0usize);
                if *count < limit {
                    *count += 1;
                    hits += 1;
                }
            }
        }
        2.0 * hits as f64 / (self.units.len() + units.len() - 2) as f64
    }
}

impl<'a> Resolver<'a> {
    pub fn new(source: &'a str, parsed: &'a document::Parsed) -> Self {
        Self {
            source,
            parsed,
            blocks: Vec::new(),
            next_parsed: 0,
            cache: None,
            next_entries: Vec::new(),
        }
    }

    pub fn with_cache(
        source: &'a str,
        parsed: &'a document::Parsed,
        cache: &'a mut IndexCache,
    ) -> Self {
        let mut resolver = Self::new(source, parsed);
        if cache.reference_fingerprint != parsed.references.fingerprint() {
            cache.entries.clear();
            cache.reference_fingerprint = parsed.references.fingerprint();
        }
        resolver.cache = Some(cache);
        resolver
    }

    fn fill_to(&mut self, count: usize) {
        while self.blocks.len() < count && self.next_parsed < self.parsed.blocks.len() {
            let parsed_index = self.next_parsed;
            self.next_parsed += 1;
            let block = &self.parsed.blocks[parsed_index];
            let text = std::cell::OnceCell::new();
            let variant = std::mem::discriminant(&block.block);
            let reused = self.cache.as_ref().and_then(|cache| {
                let entry = cache.entries.get(parsed_index)?;
                (entry.variant == variant
                    && cache.source[entry.range.clone()] == self.source[block.start..block.end])
                    .then_some(entry.nonempty)
            });
            let nonempty = reused.unwrap_or_else(|| {
                Mapping::obvious_block_text(block, self.source).unwrap_or_else(|| {
                    !text
                        .get_or_init(|| {
                            Mapping::block_text_with_references(
                                block,
                                self.source,
                                &self.parsed.references,
                            )
                        })
                        .is_empty()
                })
            });
            if self.cache.is_some() {
                self.next_entries.push(IndexEntry {
                    range: block.start..block.end,
                    variant,
                    nonempty,
                });
            }
            if nonempty {
                self.blocks.push(IndexedBlock {
                    parsed_index,
                    text,
                    legacy_break_text: std::cell::OnceCell::new(),
                    kind: block_kind(&block.block),
                });
            }
        }
    }

    fn text<'b>(&self, block: &'b IndexedBlock) -> &'b str {
        block.text.get_or_init(|| {
            Mapping::block_text_with_references(
                &self.parsed.blocks[block.parsed_index],
                self.source,
                &self.parsed.references,
            )
        })
    }

    fn legacy_break_text<'b>(&self, block: &'b IndexedBlock) -> Option<&'b str> {
        block
            .legacy_break_text
            .get_or_init(|| {
                let text = self.text(block);
                if !text.contains('\n') {
                    return None;
                }
                let mapping = mapping(
                    &self.parsed.blocks[block.parsed_index],
                    self.source,
                    &self.parsed.references,
                );
                let mut legacy = String::with_capacity(text.len());
                let mut changed = false;
                for unit in mapping.units.iter() {
                    let raw = &self.source[unit.source];
                    if unit.text.as_str() == "\n"
                        && super::styles::html_br_length(raw) == Some(raw.len())
                    {
                        legacy.push(' ');
                        changed = true;
                    } else {
                        legacy.push_str(unit.text.as_str());
                    }
                }
                // Both projections use one byte, so every match retains its exact
                // byte position in the current visible text.
                changed.then_some(legacy)
            })
            .as_deref()
    }

    fn find_text(&self, block: &IndexedBlock, from: usize, needle: &str) -> Option<usize> {
        if let Some(offset) = self.text(block).get(from..)?.find(needle) {
            return Some(from + offset);
        }
        if !needle.contains(' ') {
            return None;
        }
        self.legacy_break_text(block)?
            .get(from..)?
            .find(needle)
            .map(|offset| from + offset)
    }

    pub fn resolve(&mut self, anchor: &CommentAnchor) -> Option<Range<usize>> {
        if anchor.kind == "document" {
            return None;
        }
        let dice = Dice::new(&anchor.block_text);
        if let Ok(index) = usize::try_from(anchor.block_index) {
            self.fill_to(index.saturating_add(1));
            if let Some(block) = self.blocks.get(index) {
                let text = self.text(block);
                // 只有这个原始序号能拿到完整的邻近加分。其余各项都到上限
                // 时，后面未见过的块不可能追平或超过它。这种常见情形下
                // 连剩余的过滤索引都不用建。
                if block.kind == anchor.block_type
                    && (anchor.selected_text.is_empty()
                        || self.find_text(block, 0, &anchor.selected_text).is_some())
                    && dice.score(text) == 1.0
                {
                    return self.range(index, anchor);
                }
            }
        }
        self.fill_to(usize::MAX);
        if self.blocks.is_empty() {
            return None;
        }
        let preferred = usize::try_from(anchor.block_index)
            .ok()
            .filter(|&i| i < self.blocks.len())
            .unwrap_or(0);
        let mut best: Option<(usize, f64)> = None;
        let possible_selected: Vec<bool> = self
            .blocks
            .iter()
            .map(|block| {
                let rb = &self.parsed.blocks[block.parsed_index];
                let raw = &self.source[rb.start..rb.end];
                // HTML breaks and decoded entities can contribute characters
                // that never occur literally in the source.
                !anchor.selected_text.is_empty()
                    && (raw.contains(['<', '&']) || is_subsequence(raw, &anchor.selected_text))
            })
            .collect();
        // 附近未变化的锚点常可获得满分，分数边界仅用于剪枝，不影响候选内容与全局平局规则。
        // 优先尝试包含选中文本的候选块，再尝试其余块，
        // 避免过期序号先对文件前缀执行高开销模糊匹配而延后命中文件后部未变化的锚点。
        for index in std::iter::once(preferred)
            .chain((0..self.blocks.len()).filter(|&i| i != preferred && possible_selected[i]))
            .chain((0..self.blocks.len()).filter(|&i| i != preferred && !possible_selected[i]))
        {
            let block = &self.blocks[index];
            let kind = if block.kind == anchor.block_type {
                0.08
            } else {
                0.0
            };
            let distance = (index as i128 - i128::from(anchor.block_index)).unsigned_abs();
            let nearby = (0.06 - distance as f64 * 0.01).max(0.0);
            let upper = 1.0 + kind + nearby + if possible_selected[index] { 0.25 } else { 0.0 };
            if best.is_some_and(|(old_index, score)| {
                upper < score || (upper == score && index < old_index)
            }) {
                continue;
            }
            let text = self.text(block);
            let selected = if !anchor.selected_text.is_empty()
                && self.find_text(block, 0, &anchor.selected_text).is_some()
            {
                0.25
            } else {
                0.0
            };
            let upper = 1.0 + kind + nearby + selected;
            if best.is_some_and(|(old_index, score)| {
                upper < score || (upper == score && index < old_index)
            }) {
                continue;
            }
            let score = dice.score(text) + kind + nearby + selected;
            if best.is_none_or(|(old_index, old_score)| {
                score > old_score || (score == old_score && index > old_index)
            }) {
                best = Some((index, score));
            }
        }
        let (index, score) = best?;
        if score < 0.18 {
            return None;
        }
        self.range(index, anchor)
    }

    fn range(&self, index: usize, anchor: &CommentAnchor) -> Option<Range<usize>> {
        let block = &self.blocks[index];
        let text = self.text(block);
        let expected = byte_at(text, anchor.start_offset.max(0) as usize);
        let mut selected = None;
        let mut best = None;
        let mut from = 0;
        if !anchor.selected_text.is_empty() {
            while let Some(at) = self.find_text(block, from, &anchor.selected_text) {
                let end = at + anchor.selected_text.len();
                let context =
                    usize::from(!anchor.prefix.is_empty() && text[..at].ends_with(&anchor.prefix))
                        + usize::from(
                            !anchor.suffix.is_empty() && text[end..].starts_with(&anchor.suffix),
                        );
                let score = (context, std::cmp::Reverse(at.abs_diff(expected)));
                if best.is_none_or(|old| score > old) {
                    best = Some(score);
                    selected = Some(at);
                }
                let Some(ch) = text[at..].chars().next() else {
                    break;
                };
                from = at + ch.len_utf8();
            }
        }
        let start = selected
            .or_else(|| {
                (!anchor.prefix.is_empty())
                    .then(|| {
                        self.find_text(block, 0, &anchor.prefix)
                            .map(|i| i + anchor.prefix.len())
                    })
                    .flatten()
            })
            .unwrap_or_else(|| byte_at(text, anchor.start_offset.max(0) as usize));
        let end = selected
            .map(|i| i + anchor.selected_text.len())
            .or_else(|| {
                (!anchor.suffix.is_empty())
                    .then(|| self.find_text(block, start, &anchor.suffix))
                    .flatten()
            })
            .unwrap_or_else(|| byte_at(text, anchor.end_offset.max(0) as usize))
            .max(start);
        let mapping = mapping(
            &self.parsed.blocks[block.parsed_index],
            self.source,
            &self.parsed.references,
        );
        let mut offset = 0;
        let mut chosen = mapping.units.iter().filter(|unit| {
            let from = offset;
            offset += unit.text.as_str().len();
            from < end && offset > start
        });
        let first = chosen.next()?;
        let last = chosen.last().unwrap_or_else(|| first.clone());
        Some(first.source.start..last.source.end)
    }
}

impl Drop for Resolver<'_> {
    fn drop(&mut self) {
        if self.next_parsed == 0 {
            return;
        }
        if let Some(cache) = &mut self.cache {
            // 复用容量，只保留索引成员资格，不留下过期的可见文本或几何
            // 信息。编辑或结构性解析之后，每条复用项都要靠源码字节完全
            // 一致且块变体相同来校验。
            cache.source.clear();
            cache.source.push_str(self.source);
            cache.entries = std::mem::take(&mut self.next_entries);
        }
    }
}

fn is_subsequence(mut source: &str, visible: &str) -> bool {
    for ch in visible.chars() {
        let Some(offset) = source.find(ch) else {
            return false;
        };
        source = &source[offset + ch.len_utf8()..];
    }
    true
}

pub fn resolve(source: &str, anchor: &CommentAnchor) -> Option<Range<usize>> {
    Resolver::new(source, &document::parse_ranged(source)).resolve(anchor)
}

pub fn create(source: &str, range: Range<usize>, kind: &str) -> Option<CommentAnchor> {
    let parsed = document::parse_ranged(source);
    let mut resolver = Resolver::new(source, &parsed);
    resolver.fill_to(usize::MAX);
    for (index, block) in resolver.blocks.iter().enumerate() {
        let rb = &parsed.blocks[block.parsed_index];
        if rb.end < range.start || rb.start > range.end {
            continue;
        }
        let mapping = mapping(rb, source, &parsed.references);
        let Some(first) = mapping.units.first() else {
            continue;
        };
        let Some(last) = mapping.units.last() else {
            continue;
        };
        if first.source.start > range.end || last.source.end < range.start {
            continue;
        }
        let before: String = mapping
            .units
            .iter()
            .take_while(|u| u.source.end <= range.start)
            .map(|u| u.text.as_str())
            .collect();
        let selected: String = mapping
            .units
            .iter()
            .filter(|u| u.source.start < range.end && u.source.end > range.start)
            .map(|u| u.text.as_str())
            .collect();
        let start = utf16_len(&before);
        let end = start + utf16_len(&selected);
        let text = resolver.text(block);
        return Some(CommentAnchor {
            kind: kind.into(),
            selected_text: selected,
            block_text: text.to_owned(),
            block_type: block.kind.into(),
            block_index: index as i64,
            start_offset: start as i64,
            end_offset: end as i64,
            prefix: text[byte_at(text, start.saturating_sub(32))..byte_at(text, start)].into(),
            suffix: text[byte_at(text, end)..byte_at(text, end + 32)].into(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor_for(source: &str, selected_source: &str) -> (CommentAnchor, Range<usize>) {
        let start = source.find(selected_source).unwrap();
        let range = start..start + selected_source.len();
        (create(source, range.clone(), "text").unwrap(), range)
    }

    #[test]
    fn inline_highlight_syntax_is_visible_and_uses_utf16_offsets() {
        let source = "前文 ==高亮🙂== 后文";
        let (anchor, selected_source) = anchor_for(source, "高亮🙂");

        assert_eq!(anchor.selected_text, "高亮🙂");
        assert_eq!(anchor.block_text, "前文 高亮🙂 后文");
        assert_eq!(anchor.start_offset, utf16_len("前文 ") as i64);
        assert_eq!(anchor.end_offset, utf16_len("前文 高亮🙂") as i64);
        assert_eq!(resolve(source, &anchor), Some(selected_source));

        let reformatted = source.replace("==", "");
        let reformatted_start = reformatted.find("高亮🙂").unwrap();
        assert_eq!(
            resolve(&reformatted, &anchor),
            Some(reformatted_start..reformatted_start + "高亮🙂".len())
        );
    }

    #[test]
    fn inline_code_and_kbd_keep_markdown_delimiters_as_literal_text() {
        let source = "前 <code>*literal* &amp;🙂</code> <kbd>_key_</kbd> 后";
        let (code_anchor, code_source) = anchor_for(source, "*literal* &amp;🙂");

        assert_eq!(code_anchor.selected_text, "*literal* &amp;🙂");
        assert_eq!(code_anchor.block_text, "前 *literal* &amp;🙂 _key_ 后");
        assert_eq!(code_anchor.start_offset, utf16_len("前 ") as i64);
        assert_eq!(
            code_anchor.end_offset,
            utf16_len("前 *literal* &amp;🙂") as i64
        );
        assert_eq!(resolve(source, &code_anchor), Some(code_source));

        let (kbd_anchor, kbd_source) = anchor_for(source, "_key_");
        assert_eq!(kbd_anchor.selected_text, "_key_");
        assert_eq!(
            kbd_anchor.start_offset,
            utf16_len("前 *literal* &amp;🙂 ") as i64
        );
        assert_eq!(
            kbd_anchor.end_offset,
            utf16_len("前 *literal* &amp;🙂 _key_") as i64
        );
        assert_eq!(resolve(source, &kbd_anchor), Some(kbd_source));
    }

    #[test]
    fn non_bmp_numeric_entity_and_inline_break_use_visible_utf16_offsets() {
        let source = "前🙂 &#x1F642;<br>尾";
        let start = source.find("&#x1F642;").unwrap();
        let end = source.find("尾").unwrap() + "尾".len();
        let source_range = start..end;
        let anchor = create(source, source_range.clone(), "text").unwrap();

        assert_eq!(anchor.selected_text, "🙂\n尾");
        assert_eq!(anchor.block_text, "前🙂 🙂\n尾");
        assert_eq!(anchor.start_offset, utf16_len("前🙂 ") as i64);
        assert_eq!(anchor.end_offset, utf16_len("前🙂 🙂\n尾") as i64);
        assert_eq!(resolve(source, &anchor), Some(source_range));
    }

    #[test]
    fn anchors_after_progress_use_its_displayed_label_for_offsets() {
        let source = "前文 <progress value=\"25\" max=\"100\"></progress> **目标🙂** 后文";
        let (anchor, selected_source) = anchor_for(source, "目标🙂");

        assert_eq!(anchor.selected_text, "目标🙂");
        assert_eq!(anchor.block_text, "前文 25% 目标🙂 后文");
        assert_eq!(anchor.start_offset, utf16_len("前文 25% ") as i64);
        assert_eq!(anchor.end_offset, utf16_len("前文 25% 目标🙂") as i64);
        assert_eq!(resolve(source, &anchor), Some(selected_source));

        let changed = source.replace("value=\"25\"", "value=\"75\"");
        let changed_start = changed.find("目标🙂").unwrap();
        assert_eq!(
            resolve(&changed, &anchor),
            Some(changed_start..changed_start + "目标🙂".len())
        );
    }

    #[test]
    fn creation_and_resolution_use_visible_text_for_nested_links_and_highlights() {
        let source = "前文 <mark><strong>[中🙂](https://example.test/note)</strong></mark> 后文";
        let (anchor, selected_source) = anchor_for(source, "中🙂");

        assert_eq!(anchor.selected_text, "中🙂");
        assert_eq!(anchor.block_text, "前文 中🙂 后文");
        assert_eq!(anchor.start_offset, utf16_len("前文 ") as i64);
        assert_eq!(anchor.end_offset, utf16_len("前文 中🙂") as i64);
        assert_eq!(resolve(source, &anchor), Some(selected_source.clone()));

        let reformatted = source
            .replace("<mark><strong>", "<strong>")
            .replace("</strong></mark>", "</strong>")
            .replace("[中🙂](https://example.test/note)", "中🙂");
        let reformatted_start = reformatted.find("中🙂").unwrap();
        assert_eq!(
            resolve(&reformatted, &anchor),
            Some(reformatted_start..reformatted_start + "中🙂".len())
        );
    }

    #[test]
    fn creation_and_resolution_map_decoded_entities_and_inline_line_breaks() {
        let source = "前🙂 &amp;中&nbsp;后<br>尾";
        let start = source.find("&amp;").unwrap();
        let end = source.find("尾").unwrap() + "尾".len();
        let source_range = start..end;
        let anchor = create(source, source_range.clone(), "text").unwrap();

        assert_eq!(anchor.selected_text, "&中\u{00a0}后\n尾");
        assert_eq!(anchor.block_text, "前🙂 &中\u{00a0}后\n尾");
        assert_eq!(anchor.start_offset, utf16_len("前🙂 ") as i64);
        assert_eq!(
            anchor.end_offset,
            utf16_len("前🙂 &中\u{00a0}后\n尾") as i64
        );
        assert_eq!(resolve(source, &anchor), Some(source_range));
    }

    #[test]
    fn inline_break_anchors_survive_spelling_changes_and_competing_space_text() {
        let original = "甲<br>乙";
        let anchor = create(original, 0..original.len(), "text").unwrap();
        assert_eq!(anchor.selected_text, "甲\n乙");
        let changed = "甲 乙\n\n甲<BR />乙";
        let start = changed.rfind('甲').unwrap();
        assert_eq!(resolve(changed, &anchor), Some(start..changed.len()));

        // Persisted anchors used a space for this same single visible unit.
        let mut older = anchor.clone();
        older.selected_text = older.selected_text.replace('\n', " ");
        older.block_text = older.block_text.replace('\n', " ");
        assert_eq!(resolve(original, &older), Some(0..original.len()));
    }

    #[test]
    fn legacy_break_space_anchors_follow_text_and_context_after_prefix_edits() {
        let original = "前段<br>定位<br>尾";
        let selected_start = original.find("定位").unwrap();
        let mut across = create(original, selected_start..original.len(), "text").unwrap();
        across.selected_text = across.selected_text.replace('\n', " ");
        across.block_text = across.block_text.replace('\n', " ");
        across.prefix = across.prefix.replace('\n', " ");
        let changed = "新增前段<br/>定位<BR />尾";
        assert_eq!(
            resolve(changed, &across),
            Some(changed.find("定位").unwrap()..changed.len())
        );
        let competing = "前段 定位 X尾\n\n新增内容很长前段<br/>定位<BR />尾";
        assert_eq!(
            resolve(competing, &across),
            Some(competing.rfind("定位").unwrap()..competing.len())
        );

        let mut contextual = create(
            original,
            selected_start..selected_start + "定位".len(),
            "text",
        )
        .unwrap();
        contextual.block_text = contextual.block_text.replace('\n', " ");
        contextual.prefix = contextual.prefix.replace('\n', " ");
        contextual.suffix = contextual.suffix.replace('\n', " ");
        let replaced = "新增前段<br/>替换<BR />尾";
        let replaced_start = replaced.find("替换").unwrap();
        assert_eq!(
            resolve(replaced, &contextual),
            Some(replaced_start..replaced_start + "替换".len())
        );

        let break_start = original.find("<br>").unwrap();
        let mut only_break = create(original, break_start..break_start + 4, "text").unwrap();
        only_break.selected_text = " ".into();
        only_break.block_text = only_break.block_text.replace('\n', " ");
        only_break.suffix = only_break.suffix.replace('\n', " ");
        let changed_break = changed.find("<br/>").unwrap();
        assert_eq!(
            resolve(changed, &only_break),
            Some(changed_break..changed_break + 5)
        );
    }

    #[test]
    fn persisted_block_markers_are_hidden_from_anchor_text_and_ordinals() {
        const MARKER: &str = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
        let source = format!("首段\n\n{MARKER}\n\n第二段 **目标🙂**");
        let (anchor, selected_source) = anchor_for(&source, "目标🙂");

        assert_eq!(anchor.selected_text, "目标🙂");
        assert_eq!(anchor.block_text, "第二段 目标🙂");
        assert_eq!(anchor.block_index, 1);
        assert_eq!(resolve(&source, &anchor), Some(selected_source));

        let without_marker = source.replacen(&format!("{MARKER}\n\n"), "", 1);
        let unmarked_start = without_marker.find("目标🙂").unwrap();
        assert_eq!(
            resolve(&without_marker, &anchor),
            Some(unmarked_start..unmarked_start + "目标🙂".len())
        );
    }

    #[test]
    fn unchanged_anchor_only_materializes_winning_block_text() {
        let mut source = String::from("狂**热**\n\n");
        for index in 0..5000 {
            source.push_str(&format!("ordinary paragraph {index}\n\n"));
        }
        let anchor = legacy_create(&source, 0.."狂**热**".len(), "text").unwrap();
        assert_eq!(anchor.selected_text, "狂热");
        let parsed = document::parse_ranged(&source);
        let mut resolver = Resolver::new(&source, &parsed);
        assert!(resolver
            .blocks
            .iter()
            .all(|block| block.text.get().is_none()));
        assert_eq!(resolver.resolve(&anchor), legacy_resolve(&source, &anchor));
        assert_eq!(
            resolver.blocks.len(),
            1,
            "do not index the untouched suffix"
        );
        assert_eq!(
            resolver
                .blocks
                .iter()
                .filter(|block| block.text.get().is_some())
                .count(),
            1
        );
        let moved = format!("前置\n\n{source}");
        assert_eq!(resolve(&moved, &anchor), legacy_resolve(&moved, &anchor));
    }

    #[test]
    fn stale_anchor_ordinal_prioritizes_selected_text_and_preserves_global_ties() {
        let original = "n. 狂**热**";
        let anchor = legacy_create(original, 3..original.len(), "text").unwrap();
        let mut source = String::new();
        for index in 0..5000 {
            source.push_str(&format!("ordinary paragraph {index}\n\n"));
        }
        source.push_str(original);
        source.push_str("\n\n");
        source.push_str(original);
        let parsed = document::parse_ranged(&source);
        let mut resolver = Resolver::new(&source, &parsed);
        let resolved = resolver.resolve(&anchor);
        assert_eq!(resolved, legacy_resolve(&source, &anchor));
        assert!(resolved.unwrap().start > source.rfind(original).unwrap());
        assert_eq!(
            resolver
                .blocks
                .iter()
                .filter(|block| block.text.get().is_some())
                .count(),
            3,
            "only the stored ordinal and two possible matches need inline parsing"
        );
    }

    #[test]
    fn nonempty_shortcuts_preserve_filtered_block_ordinals() {
        let cases = [
            "",
            " ",
            "中文",
            "a",
            "😀",
            "&amp;",
            "&#65;",
            "<span></span>",
            "<b> </b>",
            "[ ](url)",
            "[[target|]]",
            "$x$",
            "**",
            "---",
            "\\*",
            "a\nb",
        ];
        for body in cases {
            for (open, close) in [
                ("", ""),
                ("**", "**"),
                ("_", "_"),
                ("~~", "~~"),
                ("`", "`"),
                ("==", "=="),
                ("<span>", "</span>"),
                ("[", "](url)"),
                ("$", "$"),
            ] {
                for prefix in ["", "# ", "- ", "> "] {
                    let source = format!("{prefix}{open}{body}{close}\n\nfollowing\n");
                    let parsed = document::parse_ranged(&source);
                    let mut resolver = Resolver::new(&source, &parsed);
                    resolver.fill_to(usize::MAX);
                    let reference = blocks(&source);
                    assert_eq!(resolver.blocks.len(), reference.len(), "{source:?}");
                    for (new, old) in resolver.blocks.iter().zip(&reference) {
                        assert_eq!(resolver.text(new), old.text, "{source:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn lightweight_text_and_fuzzy_resolution_match_character_mapping_reference() {
        let source = "# 标题😀\n\n前文 **粗体** _斜体_ `代码` \\*转义\\*\n- 列表 [标签](https://example.com)\n> 引用 [[目标|别名]]\n\n<span style=\"color: red\">红色</span> $x^2$ &amp; 中文\n\n```rust\nlet 中文 = 1;\n```\n\n| A | B |\n| - | - |\n| 甲 | 乙 |\n\n---\n\n重复目标\n\n重复目标\n";
        let parsed = document::parse_ranged(source);
        let mut indexed = Resolver::new(source, &parsed);
        indexed.fill_to(usize::MAX);
        let reference = blocks(source);
        assert_eq!(indexed.blocks.len(), reference.len());
        for (new, old) in indexed.blocks.iter().zip(&reference) {
            assert_eq!(indexed.text(new), old.text);
            assert_eq!(new.kind, old.kind);
            let selected = old.start..old.end;
            assert_eq!(
                create(source, selected.clone(), "text"),
                legacy_create(source, selected, "text")
            );
        }
        for selected in [
            "粗体",
            "标签",
            "别名",
            "红色",
            "x^2",
            "let 中文",
            "重复目标",
        ] {
            let start = source.find(selected).unwrap();
            let anchor = legacy_create(source, start..start + selected.len(), "text").unwrap();
            let mut cache = IndexCache::default();
            for changed in [
                source.to_owned(),
                format!("前置新段落\n\n{source}"),
                source.replace("**", ""),
                source.replace(selected, "替换😀"),
                source.replace('\n', "\r\n"),
            ] {
                for index in [-5, anchor.block_index, 500] {
                    let mut anchor = anchor.clone();
                    anchor.block_index = index;
                    assert_eq!(
                        resolve(&changed, &anchor),
                        legacy_resolve(&changed, &anchor),
                        "{selected}, index={index}"
                    );
                    let parsed = document::parse_ranged(&changed);
                    assert_eq!(
                        Resolver::with_cache(&changed, &parsed, &mut cache).resolve(&anchor),
                        legacy_resolve(&changed, &anchor),
                        "cached {selected}, index={index}"
                    );
                }
            }
        }
    }

    #[test]
    fn prepared_dice_preserves_whitespace_unicode_and_multiset_counts() {
        let cases = [
            "",
            " ",
            "a",
            "aa",
            "aaaa",
            "abab",
            "a  b\n\tc",
            "😀😀中",
            "狂热",
            "狂热 狂热",
        ];
        for a in cases {
            for b in cases {
                assert_eq!(Dice::new(a).score(b), dice(a, b), "{a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn utf16_anchors_follow_unicode_text_when_blocks_move_or_format_changes() {
        let source = "# 标题\n\n前文😀**选中的文字**后文";
        let start = source.find("选中的文字").unwrap();
        let anchor = create(source, start..start + "选中的文字".len(), "text").unwrap();
        assert_eq!(anchor.start_offset, 4);
        assert_eq!(anchor.selected_text, "选中的文字");
        for changed in [
            source.to_owned(),
            format!("新段落\n{source}"),
            source.replace("**", ""),
        ] {
            let range = resolve(&changed, &anchor).unwrap();
            assert_eq!(&changed[range], "选中的文字");
        }
    }
}

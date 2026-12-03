//! 缓存文档排版结果，并处理表格 HTML 和换行文本。
use super::*;

/// 编辑器布局中昂贵部分的有界缓存。
///
/// 文档解析仍按变更后的缓冲区全量做一次，但改了一个块，不应让其他所有
/// 未变动的段落重新付出行内标记解析、整形和换行的代价。缓存项只包含
/// 局部的视觉行；组合文档时由调用方提供当前的 y/x/块序号/源码坐标，
/// 因此前方文本移动了字节偏移之后，后面的块依然可以复用。
///
/// 缓存挂载在 `DocPane` 实例上以限定单编辑器内存上限，并在文档关闭后自动释放文本。
#[derive(Default)]
pub struct LayoutCache {
    pub(super) references: text::ReferenceContext,
    pub(super) wrapped: HashMap<u64, Vec<WrappedEntry>>,
    pub(super) order: VecDeque<(u64, u64)>,
    pub(super) entries: usize,
    pub(super) next_id: u64,
    pub(super) bytes: usize,
    pub(super) preferences: Option<crate::ui::editor_preferences::Preferences>,
    pub(super) measurement_epoch: u64,
    pub(super) generation: u64,
    pub(super) active_generation: Option<u64>,
    #[cfg(test)]
    pub(super) hits: usize,
    #[cfg(test)]
    pub(super) misses: usize,
}

pub(super) fn parse_html_table(html: &str) -> Option<(Vec<Vec<String>>, bool)> {
    parse_html_table_cells(html).map(|(rows, header)| {
        let mut rows = rows
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|cell| cell.content.text)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        for row in &mut rows {
            row.resize(cols, String::new());
        }
        (rows, header)
    })
}

/// 可见单元格文字到原始 HTML 内部源码的逐字符映射。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HtmlCellContent {
    pub text: String,
    /// 每个可见 Unicode 字符对应的单元格内源码字节范围；实体映射到整个实体。
    pub source_map: Vec<std::ops::Range<usize>>,
}

impl HtmlCellContent {
    /// 可见文本边界映射到单元格内部源码边界。
    pub fn source_offset(&self, visible: usize, source_len: usize) -> usize {
        let mut visible = visible.min(self.text.len());
        while !self.text.is_char_boundary(visible) {
            visible -= 1;
        }
        let char_index = self.text[..visible].chars().count();
        if let Some(unit) = self.source_map.get(char_index) {
            unit.start
        } else {
            self.source_map.last().map_or(source_len, |unit| unit.end)
        }
    }

    /// 只替换可见文本变化对应的源码范围，保留周围 HTML 标签和单元格格式。
    pub fn edit_source(&self, initial: &str, source: &str, edited: &str) -> String {
        let mut prefix = initial
            .bytes()
            .zip(edited.bytes())
            .take_while(|(left, right)| left == right)
            .count();
        while !initial.is_char_boundary(prefix) || !edited.is_char_boundary(prefix) {
            prefix -= 1;
        }
        let original_tail = &initial[prefix..];
        let edited_tail = &edited[prefix..];
        let mut suffix = original_tail
            .bytes()
            .rev()
            .zip(edited_tail.bytes().rev())
            .take_while(|(left, right)| left == right)
            .count();
        while !initial.is_char_boundary(initial.len() - suffix)
            || !edited.is_char_boundary(edited.len() - suffix)
        {
            suffix -= 1;
        }
        let original_end = initial.len() - suffix;
        let edited_end = edited.len() - suffix;
        let first_unit = initial[..prefix].chars().count();
        let last_unit = initial[..original_end].chars().count();
        let removed = &self.source_map[first_unit..last_unit];
        let insertion = encode_html_text(&edited[prefix..edited_end]);
        if removed.is_empty() {
            let at = self.source_offset(prefix, source.len());
            let mut result = String::with_capacity(source.len() + insertion.len());
            result.push_str(&source[..at]);
            result.push_str(&insertion);
            result.push_str(&source[at..]);
            return result;
        }
        let mut result = String::with_capacity(source.len() + insertion.len());
        let mut at = 0;
        for (index, range) in removed.iter().enumerate() {
            result.push_str(&source[at..range.start]);
            if index == 0 {
                result.push_str(&insertion);
            }
            at = range.end;
        }
        result.push_str(&source[at..]);
        result
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HtmlTableCell {
    /// 单元格内部 HTML 的范围，相对于整个 `<table>` 源码。
    pub range: std::ops::Range<usize>,
    pub content: HtmlCellContent,
}

/// 解析 HTML 表格，并保留每个可见单元格到原始源码的范围映射。
pub(crate) fn parse_html_table_cells(html: &str) -> Option<(Vec<Vec<HtmlTableCell>>, bool)> {
    let tags = super::html_blocks::tags(html);
    if !tags
        .iter()
        .any(|tag| tag.closing && html[tag.name.clone()].eq_ignore_ascii_case("table"))
    {
        return None;
    }
    let mut rows = Vec::new();
    let mut cells = Vec::new();
    let mut in_row = false;
    let mut cell: Option<(usize, bool)> = None;
    let mut table_depth = 0usize;
    let mut header = false;
    for tag in tags {
        let name = &html[tag.name.clone()];
        if name.eq_ignore_ascii_case("table") {
            if tag.closing {
                table_depth = table_depth.saturating_sub(1);
            } else if !tag.self_closing {
                table_depth += 1;
            }
            continue;
        }
        if table_depth != 1 {
            continue;
        }
        if name.eq_ignore_ascii_case("tr") {
            cell = None;
            if tag.closing {
                if in_row && !cells.is_empty() {
                    rows.push(std::mem::take(&mut cells));
                }
                in_row = false;
            } else {
                cells.clear();
                in_row = true;
            }
            continue;
        }
        let is_header = name.eq_ignore_ascii_case("th");
        if !in_row || !(is_header || name.eq_ignore_ascii_case("td")) {
            continue;
        }
        if tag.closing {
            if let Some((start, was_header)) = cell
                .take()
                .filter(|(_, was_header)| *was_header == is_header)
            {
                let range = start..tag.range.start;
                cells.push(HtmlTableCell {
                    content: html_cell_content(&html[range.clone()]),
                    range,
                });
                header |= was_header;
            }
        } else if !tag.self_closing {
            cell = Some((tag.range.end, is_header));
        }
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return None;
    }
    Some((rows, header))
}

/// 解码与表格渲染相同的 HTML 文本子集，并保留实体和普通字符的源码边界。
pub(crate) fn html_cell_content(value: &str) -> HtmlCellContent {
    let comments = mochi_core::markdown_scan::html_comment_ranges(value);
    let mut text = String::new();
    let mut source_map = Vec::new();
    let mut at = 0;
    while at < value.len() {
        let rest = &value[at..];
        if rest.starts_with("<!--") {
            if let Some(comment) = comments
                .get(comments.partition_point(|range| range.start < at))
                .filter(|range| range.start == at)
            {
                at = comment.end;
                continue;
            }
        } else if rest.starts_with('<') {
            if let Some(length) = crate::ui::styles::html_tag_length(rest) {
                let tag_end = at + length;
                if crate::ui::styles::html_br_length(rest) == Some(length) {
                    text.push('\n');
                    source_map.push(at..tag_end);
                }
                at = tag_end;
                continue;
            }
        }
        if rest.starts_with('&') {
            if let Some(end) = rest.find(';') {
                let entity_end = at + end + 1;
                let decoded = match &value[at..entity_end] {
                    "&nbsp;" => Some(' '),
                    "&lt;" => Some('<'),
                    "&gt;" => Some('>'),
                    "&amp;" => Some('&'),
                    "&quot;" => Some('"'),
                    _ => None,
                };
                if let Some(ch) = decoded {
                    text.push(ch);
                    source_map.push(at..entity_end);
                    at = entity_end;
                    continue;
                }
            }
        }
        let ch = rest.chars().next().expect("non-empty HTML fragment");
        text.push(ch);
        source_map.push(at..at + ch.len_utf8());
        at += ch.len_utf8();
    }
    let incidental = |ch: &char, range: &std::ops::Range<usize>| {
        ch.is_whitespace()
            && crate::ui::styles::html_br_length(&value[range.clone()]) != Some(range.len())
    };
    let leading = text
        .chars()
        .zip(&source_map)
        .take_while(|(ch, range)| incidental(ch, range))
        .count();
    let trailing = text
        .chars()
        .rev()
        .zip(source_map.iter().rev())
        .take_while(|(ch, range)| incidental(ch, range))
        .count();
    let end = source_map.len().saturating_sub(trailing);
    HtmlCellContent {
        text: text
            .chars()
            .skip(leading)
            .take(end.saturating_sub(leading))
            .collect(),
        source_map: source_map.get(leading..end).unwrap_or_default().to_vec(),
    }
}

fn encode_html_text(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => encoded.push_str("&amp;"),
            '<' => encoded.push_str("&lt;"),
            '>' => encoded.push_str("&gt;"),
            '\r' => {}
            _ => encoded.push(ch),
        }
    }
    encoded
}

#[derive(Clone)]
pub(super) struct WrappedEntry {
    pub(super) id: u64,
    pub(super) generation: u64,
    pub(super) text: String,
    pub(super) style: TextStyle,
    pub(super) width_bits: u32,
    pub(super) lines: Vec<WrappedLine>,
    pub(super) bytes: usize,
}

#[derive(Clone)]
pub(super) struct WrappedLine {
    pub(super) runs: Vec<Run>,
    pub(super) visible_start: usize,
    pub(super) height: f32,
}

// 独立的 wrapped() 调用沿用旧的有界 FIFO 行为。进行中的编辑器布局是
// 一个代际快照，允许超出这些上限，以便大文档在下一次编辑时继续复用；
// finish_generation 会丢弃当前快照没有触及的条目。
pub(super) const MAX_WRAPPED_ENTRIES: usize = 8192;

pub(super) const MAX_WRAPPED_BYTES: usize = 16 * 1024 * 1024;

impl LayoutCache {
    pub(crate) fn clear(&mut self) {
        self.wrapped.clear();
        self.order.clear();
        self.entries = 0;
        self.next_id = 0;
        self.bytes = 0;
        self.generation = 0;
        self.active_generation = None;
        #[cfg(test)]
        {
            self.hits = 0;
            self.misses = 0;
        }
    }

    pub(super) fn update_references(&mut self, references: &text::ReferenceContext) {
        if self.references.fingerprint != references.fingerprint {
            self.clear();
        }
        self.references = references.clone();
    }

    pub(super) fn prepare(&mut self) {
        let preferences = crate::ui::editor_preferences::current();
        let epoch = crate::ui::measurement::epoch();
        if self.preferences.as_ref() != Some(&preferences) || self.measurement_epoch != epoch {
            self.clear();
            self.preferences = Some(preferences);
            self.measurement_epoch = epoch;
        }
        // 渐进式遍历可能因为编辑、缩放、模式切换或文档变更，在调用方走到
        // `finish_generation` 之前被取消。这里在开始下一个快照之前先关掉
        // 上一个；否则活跃的代际会绕过 FIFO 上限，被放弃的编辑会无限累积。
        self.finish_generation();
        self.generation = self.generation.wrapping_add(1).max(1);
        self.active_generation = Some(self.generation);
    }

    pub(super) fn finish_generation(&mut self) {
        let Some(generation) = self.active_generation.take() else {
            return;
        };
        let mut live_ids = HashSet::new();
        let mut removed_entries = 0usize;
        let mut removed_bytes = 0usize;
        for bucket in self.wrapped.values_mut() {
            bucket.retain(|entry| {
                if entry.generation == generation {
                    live_ids.insert(entry.id);
                    true
                } else {
                    removed_entries += 1;
                    removed_bytes = removed_bytes.saturating_add(entry.bytes);
                    false
                }
            });
        }
        self.wrapped.retain(|_, bucket| !bucket.is_empty());
        self.entries = self.entries.saturating_sub(removed_entries);
        self.bytes = self.bytes.saturating_sub(removed_bytes);
        self.order.retain(|(_, id)| live_ids.contains(id));
    }

    pub(super) fn wrapped(&mut self, text: &str, style: TextStyle, width: f32) -> Vec<WrappedLine> {
        let width_bits = width.to_bits();
        let key_hash = wrapped_hash(text, style, width_bits);
        let generation = self.active_generation;
        // 非编辑器代际期间采用 FIFO 淘汰，保证任意规模缓存下的 O(1) 查找。
        // 代际进行中则保留本轮条目直至结束，确保顺序遍历覆盖整个活动文档且不会提前淘汰开头块。
        let hit = self.wrapped.get_mut(&key_hash).and_then(|entries| {
            let entry = entries.iter_mut().find(|entry| {
                entry.style == style && entry.width_bits == width_bits && entry.text == text
            })?;
            if let Some(generation) = generation {
                entry.generation = generation;
            }
            Some(entry.lines.clone())
        });
        if let Some(lines) = hit {
            #[cfg(test)]
            {
                self.hits += 1;
            }
            return lines;
        }

        #[cfg(test)]
        {
            self.misses += 1;
        }
        let runs = text::parse_inline_with_references(text, &self.references);
        let lines = crate::ui::math_runs::wrap_mapped(&runs, style, width)
            .into_iter()
            .map(|(runs, visible_start)| WrappedLine {
                height: text::runs_height(&runs, style),
                runs,
                visible_start,
            })
            .collect::<Vec<_>>();
        let bytes = text.len()
            + lines
                .iter()
                .map(|line| {
                    std::mem::size_of::<WrappedLine>()
                        + line
                            .runs
                            .iter()
                            .map(|run| std::mem::size_of::<Run>() + run.text.len())
                            .sum::<usize>()
                })
                .sum::<usize>();
        if bytes <= MAX_WRAPPED_BYTES {
            if generation.is_none() {
                while self.entries >= MAX_WRAPPED_ENTRIES
                    || self.bytes.saturating_add(bytes) > MAX_WRAPPED_BYTES
                {
                    let Some(old) = self.order.pop_front() else {
                        break;
                    };
                    if let Some(bucket) = self.wrapped.get_mut(&old.0) {
                        if let Some(index) = bucket.iter().position(|entry| entry.id == old.1) {
                            let removed = bucket.swap_remove(index);
                            self.bytes = self.bytes.saturating_sub(removed.bytes);
                            self.entries = self.entries.saturating_sub(1);
                        }
                        if bucket.is_empty() {
                            self.wrapped.remove(&old.0);
                        }
                    }
                }
            }
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1);
            self.wrapped
                .entry(key_hash)
                .or_default()
                .push(WrappedEntry {
                    id,
                    generation: generation.unwrap_or(0),
                    text: text.to_owned(),
                    style,
                    width_bits,
                    lines: lines.clone(),
                    bytes,
                });
            self.order.push_back((key_hash, id));
            self.entries += 1;
            self.bytes += bytes;
        }
        lines
    }

    #[cfg(test)]
    pub(super) fn stats(&self) -> (usize, usize, usize) {
        (self.entries, self.hits, self.misses)
    }
}

fn wrapped_hash(text: &str, style: TextStyle, width_bits: u32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    style.hash(&mut hasher);
    width_bits.hash(&mut hasher);
    hasher.finish()
}

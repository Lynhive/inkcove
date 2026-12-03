//! 源码和富文本共用缓冲区及撤销栈。内部偏移按 UTF-8 字节计，必须落在字符边界。
//! 与 IMM32、DirectWrite 交互时再转换 UTF-16 码元。

use super::draw::TextStyle;
use super::text::{self, Run};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

mod painting;
mod source_layout;

#[cfg(test)]
use painting::CARET_WIDTH;
pub use painting::{
    caret_rect, caret_rect_with_affinity, content_width, max_scroll, paint, paint_with_affinity,
    EDITOR_PADDING,
};
pub use source_layout::{layout, CaretAffinity, EditorLayout, VisualLine};

fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// 寻找 UTF-8 安全的替换点，而不让带解释的迭代器逐字节走两份
/// 多 MB 的快照。切片相等走 memcmp；只有边界碎块需要逐字节/逐字符检查。
pub(crate) fn changed_bounds(before: &str, after: &str) -> (usize, usize, usize) {
    let (a, b) = (before.as_bytes(), after.as_bytes());
    let limit = a.len().min(b.len());
    let mut prefix = 0;
    while prefix + 64 <= limit && a[prefix..prefix + 64] == b[prefix..prefix + 64] {
        prefix += 64;
    }
    prefix += a[prefix..limit]
        .iter()
        .zip(&b[prefix..limit])
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(prefix) || !after.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let mut suffix = 0;
    let remaining = limit - prefix;
    while suffix + 64 <= remaining
        && a[a.len() - suffix - 64..a.len() - suffix] == b[b.len() - suffix - 64..b.len() - suffix]
    {
        suffix += 64;
    }
    suffix += a[prefix..a.len() - suffix]
        .iter()
        .rev()
        .zip(b[prefix..b.len() - suffix].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(before.len() - suffix)
        || !after.is_char_boundary(after.len() - suffix)
    {
        suffix -= 1;
    }
    (prefix, before.len() - suffix, after.len() - suffix)
}

/// 128 位双哈希 + 精确长度指纹，用于判定正文是否与上次落盘基线一致，
/// 彻底省去每个打开标签页 1× 全文件 `saved_text` 内存副本。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SavedFingerprint {
    len: usize,
    h1: u64,
    h2: u64,
}

impl SavedFingerprint {
    fn of(text: &str) -> Self {
        let bytes = text.as_bytes();
        // FNV-1a 64-bit
        let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
        // Independent SplitMix-seeded 64-bit mixer
        let mut h2: u64 = 0x9e37_79b9_7f4a_7c15 ^ (bytes.len() as u64);
        let mut chunks = bytes.chunks_exact(8);
        for chunk in chunks.by_ref() {
            let word = u64::from_le_bytes(chunk.try_into().unwrap());
            h1 = (h1 ^ word).wrapping_mul(0x0000_0100_0000_01b3);
            h2 = h2
                .wrapping_add(word.rotate_left(17))
                .wrapping_mul(0xbf58_476d_1ce4_e5b9);
        }
        for &b in chunks.remainder() {
            h1 = (h1 ^ (b as u64)).wrapping_mul(0x0000_0100_0000_01b3);
            h2 = h2
                .wrapping_add((b as u64).wrapping_mul(0x94d0_49bb_1331_11eb))
                .rotate_left(7);
        }
        h1 ^= h1 >> 33;
        h2 ^= h2 >> 31;
        Self {
            len: bytes.len(),
            h1,
            h2,
        }
    }
}

/// 一个可编辑的文本缓冲区。
#[derive(Debug, Clone)]
pub struct TextBuffer {
    /// Stable across edits; distinguishes a replacement field from its predecessor
    /// when late native input messages still refer to the previous buffer.
    identity: u64,
    text: String,
    saved: SavedFingerprint,
    /// 单调递增的内容代数，供布局缓存做 O(1) 变更判定，避免每帧对大文档重新计算哈希。
    revision: u64,
    /// 光标位置（字节偏移，恒在字符边界上）。
    cursor: usize,
    /// 选区的另一端。与 `cursor` 相等表示没有选区。
    anchor: usize,
    /// 输入法组合串（不写入 `text`），避免组合期间的半成品污染撤销栈并被误存盘。
    composition: Option<Composition>,
    /// 内容是否被改过。
    dirty: bool,
    /// 保存实际变更与选区；连续输入/退格仍合并成一步，但不复制整篇正文。
    undo: VecDeque<HistoryStep>,
    redo: Vec<HistoryStep>,
    last_edit: Option<EditKind>,
    last_edit_at: Option<std::time::Instant>,
    #[cfg(test)]
    coalesce_clock: Option<std::time::Instant>,
}

#[derive(Debug, Clone)]
struct HistoryStep {
    changes: Vec<TextChange>,
    cursor: usize,
    anchor: usize,
    /// 光标导航等操作会结束连续输入，单纯的输入停顿只拆分撤销步。
    after_undo_break: bool,
}

#[derive(Debug, Clone)]
struct TextChange {
    at: usize,
    // 退格会前插完整的 UTF-8 字符。按键按住不放时，
    // VecDeque 避免反复拷贝已累计的删除文本。
    removed: VecDeque<u8>,
    inserted: String,
}

/// 上一次编辑的种类，决定下一次要不要另起一步撤销记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    /// 连续插入可打印字符（合并）。
    Typing,
    /// 连续退格（合并）。
    Backspacing,
    /// 其它编辑操作（换行、粘贴、删除选区、格式化），各自独立成步。
    Other,
}

const UNDO_LIMIT: usize = 2000;
const UNDO_COALESCE_IDLE: std::time::Duration = std::time::Duration::from_millis(1200);

pub(crate) fn delimiter_depends_on_code_or_math(input: &str) -> bool {
    matches!(input, "*" | "**" | "~" | "~~" | "=" | "==" | "$" | "$$")
}

fn selection_wrap_pair(input: &str, in_code_or_math: bool) -> Option<(&'static str, &'static str)> {
    match input {
        "(" => Some(("(", ")")),
        "[" => Some(("[", "]")),
        "{" => Some(("{", "}")),
        "\"" => Some(("\"", "\"")),
        "'" => Some(("'", "'")),
        "`" => Some(("`", "`")),
        "（" => Some(("（", "）")),
        "【" => Some(("【", "】")),
        "《" => Some(("《", "》")),
        "「" => Some(("「", "」")),
        "『" => Some(("『", "』")),
        "〈" => Some(("〈", "〉")),
        "“" | "”" => Some(("“", "”")),
        "‘" | "’" => Some(("‘", "’")),
        "*" if !in_code_or_math => Some(("*", "*")),
        "**" if !in_code_or_math => Some(("**", "**")),
        "~" if !in_code_or_math => Some(("~", "~")),
        "~~" if !in_code_or_math => Some(("~~", "~~")),
        "=" if !in_code_or_math => Some(("=", "=")),
        "==" if !in_code_or_math => Some(("==", "==")),
        "$" if !in_code_or_math => Some(("$", "$")),
        "$$" if !in_code_or_math => Some(("$$", "$$")),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WordClass {
    Word,
    Space,
    Cjk,
    Punct,
}

fn word_class(c: char) -> WordClass {
    if c.is_whitespace() {
        WordClass::Space
    } else if c.is_alphanumeric() && (c as u32) < 0x2E80 {
        WordClass::Word
    } else if c.is_alphanumeric() {
        WordClass::Cjk
    } else if c == '_' {
        WordClass::Word
    } else {
        WordClass::Punct
    }
}

/// 进行中的输入法组合。
#[derive(Debug, Clone, PartialEq)]
pub struct Composition {
    /// 组合串本身（例如拼音「zhongwen」或候选「中文」）。
    pub text: String,
    /// 光标在组合串里的字节偏移。
    pub cursor: usize,
    /// 在显示文字中的位置。选区替换在 commit 之前只是预览，
    /// 所以取消 IME 绝不会删掉选中的原文。
    pub start: usize,
    preview: Option<String>,
}

impl TextBuffer {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let saved = SavedFingerprint::of(&text);
        TextBuffer {
            identity: next_revision(),
            text,
            saved,
            revision: next_revision(),
            cursor: 0,
            anchor: 0,
            composition: None,
            dirty: false,
            undo: VecDeque::new(),
            redo: Vec::new(),
            last_edit: None,
            last_edit_at: None,
            #[cfg(test)]
            coalesce_clock: None,
        }
    }

    pub fn identity(&self) -> u64 {
        self.identity
    }

    /// 生成用于富文本编辑或 IME 预览的一次性浅拷贝，仅保留当前文本与选区，省略撤销历史快照。
    pub(crate) fn preview(&self) -> Self {
        Self {
            identity: self.identity,
            text: self.text.clone(),
            saved: self.saved,
            revision: self.revision,
            cursor: self.cursor,
            anchor: self.anchor,
            composition: None,
            dirty: self.dirty,
            undo: VecDeque::new(),
            redo: Vec::new(),
            last_edit: None,
            last_edit_at: None,
            #[cfg(test)]
            coalesce_clock: self.coalesce_clock,
        }
    }

    /// 只存替换内容。分组边界与光标恢复与过去的全文快照保持一致，
    /// 包括导航之后的编辑。
    fn change(&mut self, kind: EditKind, range: std::ops::Range<usize>, with: &str) {
        // 格式化/IME 事务有时会提交整篇文档、却只改了很小的区域。
        // 历史里只保留那块区域，调用方最终的光标/选区位置不变。
        let before = &self.text[range.clone()];
        let (prefix, before_end, after_end) = changed_bounds(before, with);
        let range = range.start + prefix..range.start + before_end;
        let with = &with[prefix..after_end];
        let now = std::time::Instant::now();
        #[cfg(test)]
        let now = self.coalesce_clock.unwrap_or(now);
        let within_idle = self
            .last_edit_at
            .is_some_and(|prev| now.saturating_duration_since(prev) <= UNDO_COALESCE_IDLE);
        let coalesce = kind != EditKind::Other && self.last_edit == Some(kind) && within_idle;
        if !coalesce || self.undo.is_empty() {
            self.undo.push_back(HistoryStep {
                changes: Vec::new(),
                cursor: self.cursor,
                anchor: self.anchor,
                after_undo_break: self.last_edit.is_none(),
            });
            if self.undo.len() > UNDO_LIMIT {
                self.undo.pop_front();
            }
        }
        let changes = &mut self.undo.back_mut().unwrap().changes;
        let removed = &self.text[range.clone()];
        let merged = if let Some(previous) = changes.last_mut() {
            if kind == EditKind::Typing
                && previous.removed.is_empty()
                && range.is_empty()
                && range.start == previous.at + previous.inserted.len()
            {
                previous.inserted.push_str(with);
                true
            } else if kind == EditKind::Backspacing
                && previous.inserted.is_empty()
                && with.is_empty()
                && range.end == previous.at
            {
                for byte in removed.bytes().rev() {
                    previous.removed.push_front(byte);
                }
                previous.at = range.start;
                true
            } else {
                false
            }
        } else {
            false
        };
        if !merged {
            changes.push(TextChange {
                at: range.start,
                removed: removed.as_bytes().iter().copied().collect(),
                inserted: with.to_owned(),
            });
        }
        self.text.replace_range(range, with);
        self.revision = next_revision();
        self.last_edit = Some(kind);
        self.last_edit_at = Some(now);
        self.redo.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some(mut step) = self.undo.pop_back() else {
            return false;
        };
        let (cursor, anchor) = (step.cursor, step.anchor);
        step.cursor = self.cursor;
        step.anchor = self.anchor;
        for change in step.changes.iter_mut().rev() {
            let removed =
                std::str::from_utf8(change.removed.make_contiguous()).expect("recorded UTF-8 edit");
            self.text
                .replace_range(change.at..change.at + change.inserted.len(), removed);
        }
        self.redo.push(step);
        // 历史可能产生于转换或外部刷新文字之前。
        // 恢复的字节偏移绝不能落在 UTF-8 字符中间。
        self.cursor = self.clamp_boundary(cursor);
        self.anchor = self.clamp_boundary(anchor);
        self.composition = None;
        self.dirty = true;
        self.last_edit = None;
        self.last_edit_at = None;
        self.revision = next_revision();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(mut step) = self.redo.pop() else {
            return false;
        };
        let (cursor, anchor) = (step.cursor, step.anchor);
        step.cursor = self.cursor;
        step.anchor = self.anchor;
        for change in &step.changes {
            self.text.replace_range(
                change.at..change.at + change.removed.len(),
                &change.inserted,
            );
        }
        self.undo.push_back(step);
        self.cursor = self.clamp_boundary(cursor);
        self.anchor = self.clamp_boundary(anchor);
        self.composition = None;
        self.dirty = true;
        self.last_edit = None;
        self.last_edit_at = None;
        self.revision = next_revision();
        true
    }

    /// 双击选词：向两侧扩到「词」的边界。字母数字下划线连成一词；CJK 一个字一词
    /// （没有分词器，选一个字比把整句选中更接近浏览器的行为）；空白选整段空白。
    pub fn select_word(&mut self) {
        let text = &self.text;
        if text.is_empty() {
            return;
        }
        let at = self.clamp_boundary(self.cursor);
        // 光标在行尾时看前一个字符
        let probe = if at >= text.len() || text[at..].starts_with('\n') {
            match text[..at].chars().next_back() {
                Some(c) => at - c.len_utf8(),
                None => return,
            }
        } else {
            at
        };
        let ch = text[probe..].chars().next().unwrap();
        let class = word_class(ch);
        if class == WordClass::Cjk {
            self.anchor = probe;
            self.cursor = probe + ch.len_utf8();
            return;
        }
        let mut start = probe;
        while let Some(c) = text[..start].chars().next_back() {
            if word_class(c) != class || c == '\n' {
                break;
            }
            start -= c.len_utf8();
        }
        let mut end = probe;
        for c in text[probe..].chars() {
            if word_class(c) != class || c == '\n' {
                break;
            }
            end += c.len_utf8();
        }
        self.anchor = start;
        self.cursor = end;
    }

    /// 用一段新文本替换 `range`，并将光标置于替换文本之后（供格式化操作使用，计为单步撤销记录）。
    pub fn replace_range(&mut self, range: std::ops::Range<usize>, with: &str) {
        let start = self.clamp_boundary(range.start);
        let end = self.clamp_boundary(range.end).max(start);
        self.change(EditKind::Other, start..end, with);
        self.cursor = start + with.len();
        self.anchor = self.cursor;
        self.dirty = true;
    }

    /// 替换 `range` 并把选区设为 `select`（相对新文本起点）。包裹选区成粗体后要保持选中。
    pub fn replace_range_select(
        &mut self,
        range: std::ops::Range<usize>,
        with: &str,
        select: std::ops::Range<usize>,
    ) {
        self.replace_range(range.clone(), with);
        let base = self.clamp_boundary(range.start);
        self.anchor = self.clamp_boundary(base + select.start);
        self.cursor = self.clamp_boundary(base + select.end);
    }

    /// 将紧接着输入的触发符与补全合为一步撤销，原本就在文档里的字符仍可恢复。
    /// 替换范围可包含缩进，但只有 `typed_start` 之后的输入能并入补全的撤销步。
    pub(crate) fn expand_typed_trigger(
        &mut self,
        range: std::ops::Range<usize>,
        typed_start: usize,
        replacement: &str,
        caret: usize,
    ) {
        let mut end = range.end;
        let mut typing = Vec::new();
        let mut continuous = self.last_edit.is_some();
        while continuous && end > typed_start {
            let Some([change]) = self.undo.back().map(|step| step.changes.as_slice()) else {
                break;
            };
            if !change.removed.is_empty()
                || change.inserted.is_empty()
                || change.at < typed_start
                || change.at + change.inserted.len() != end
            {
                break;
            }
            end = change.at;
            let step = self.undo.pop_back().unwrap();
            continuous = !step.after_undo_break;
            typing.push(step);
        }

        self.replace_range_select(range, replacement, caret..caret);
        if let Some(mut first) = typing.pop() {
            for step in typing.into_iter().rev() {
                first.changes.extend(step.changes);
            }
            let completion = self.undo.back_mut().unwrap();
            first.changes.append(&mut completion.changes);
            *completion = first;
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// 隐藏身份与创建它所属块的编辑一起持久化。
    /// 撤销/重做把用户的编辑和新 ID 放在同一个事务里。
    pub fn replace_persisted_source(&mut self, source: &str, merge_undo: bool) {
        if self.text == source {
            return;
        }
        let cursor = super::block_markers::remap_offset(&self.text, source, self.cursor);
        let anchor = super::block_markers::remap_offset(&self.text, source, self.anchor);
        let merge = merge_undo && !self.undo.is_empty();
        self.replace_range_select(0..self.text.len(), source, anchor..cursor);
        if merge && self.undo.len() > 1 {
            let step = self.undo.pop_back().unwrap();
            self.undo.back_mut().unwrap().changes.extend(step.changes);
        }
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn dirty(&self) -> bool {
        self.dirty
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 清除脏标记。仅在写盘确实成功后调用，防止写入失败时误判为已保存。
    pub fn mark_saved(&mut self) {
        self.dirty = false;
        self.saved = SavedFingerprint::of(&self.text);
    }
    /// 正文已写入，但格式迁移尚未完成；更新冲突基线，保留待保存状态以便重试。
    pub fn mark_written_pending_migration(&mut self) {
        self.mark_saved();
        self.dirty = true;
    }
    pub fn matches_saved(&self, text: &str) -> bool {
        self.saved.len == text.len() && self.saved == SavedFingerprint::of(text)
    }

    /// 外部改写或云同步热重载：直接采纳磁盘文本并平移光标/选区，
    /// 绝不将同步前的旧正文压入 `undo` 撤销栈，防止 `Ctrl+Z` 回退并覆盖云端新内容。
    pub fn reload_from_disk(&mut self, disk: &str) {
        let (prefix, before_end, after_end) = changed_bounds(&self.text, disk);
        let has_selection = self.anchor != self.cursor;
        let sel_min = self.anchor.min(self.cursor);
        let remap = |pos: usize| -> usize {
            if pos < prefix {
                pos
            } else if pos > before_end {
                after_end + (pos - before_end)
            } else if prefix == before_end {
                if has_selection && pos == sel_min {
                    after_end
                } else {
                    prefix
                }
            } else if pos == before_end {
                after_end
            } else {
                prefix + (pos - prefix).min(after_end - prefix)
            }
        };
        let next_anchor = remap(self.anchor);
        let next_cursor = remap(self.cursor);
        self.text.clear();
        self.text.push_str(disk);
        self.saved = SavedFingerprint::of(disk);
        self.anchor = self.clamp_boundary(next_anchor);
        self.cursor = self.clamp_boundary(next_cursor);
        self.composition = None;
        self.dirty = false;
        self.undo.clear();
        self.redo.clear();
        self.last_edit = None;
        self.last_edit_at = None;
        self.revision = next_revision();
    }

    /// 恢复同一编辑事务的文字和撤销历史；写盘基线属于当前文档，不能随预览回滚。
    pub(crate) fn restore_edit_snapshot(&mut self, mut snapshot: Self) {
        debug_assert_eq!(self.identity, snapshot.identity);
        snapshot.saved = self.saved;
        snapshot.dirty |= !snapshot.matches_saved(&snapshot.text);
        snapshot.revision = next_revision();
        *self = snapshot;
    }

    #[allow(dead_code)]
    pub fn composition(&self) -> Option<&Composition> {
        self.composition.as_ref()
    }

    /// 选区的字节范围（起点 <= 终点）。没有选区时两端相等。
    pub fn selection(&self) -> (usize, usize) {
        if self.cursor <= self.anchor {
            (self.cursor, self.anchor)
        } else {
            (self.anchor, self.cursor)
        }
    }

    pub fn has_selection(&self) -> bool {
        self.cursor != self.anchor
    }

    /// 选中的文本。复制/剪切会用它。
    #[allow(dead_code)]
    pub fn selected_text(&self) -> &str {
        let (a, b) = self.selection();
        &self.text[a..b]
    }

    /// 把光标放到 `offset`（会夹到字符边界）。`extend` 为真时保留选区起点。
    pub fn set_cursor(&mut self, offset: usize, extend: bool) {
        let offset = self.clamp_boundary(offset);
        if self.cursor != offset || (!extend && self.anchor != offset) {
            self.last_edit = None;
            self.last_edit_at = None;
        }
        self.cursor = offset;
        if !extend {
            self.anchor = self.cursor;
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    /// 块级或选区逐行缩进 / 反缩进（`Tab` / `Shift+Tab`），保留选区且合并为单步撤销。
    pub fn indent_lines(&mut self, bounds: Option<std::ops::Range<usize>>, outdent: bool) -> bool {
        let lo = bounds.as_ref().map_or(0, |r| r.start.min(self.text.len()));
        let hi = bounds
            .as_ref()
            .map_or(self.text.len(), |r| r.end.min(self.text.len()))
            .max(lo);
        let (raw_a, raw_b) = self.selection();
        let reversed = self.cursor < self.anchor;

        if raw_a == raw_b {
            let caret = raw_a.clamp(lo, hi);
            if !outdent {
                if caret != self.cursor || self.anchor != caret {
                    self.set_cursor(caret, false);
                }
                self.insert("  ");
                return true;
            }
            let slice = &self.text[lo..hi];
            let rel = caret - lo;
            let line_start = lo + slice[..rel].rfind('\n').map_or(0, |i| i + 1);
            let rest = &self.text[line_start..hi];
            let strip = if rest.starts_with("  ") {
                2
            } else if rest.starts_with(' ') || rest.starts_with('\t') {
                1
            } else {
                0
            };
            if strip == 0 {
                return true;
            }
            let new_caret = caret.saturating_sub(strip).max(line_start);
            self.replace_range(line_start..line_start + strip, "");
            self.set_cursor(new_caret, false);
            return true;
        }

        let sel_a = raw_a.clamp(lo, hi);
        let sel_b = raw_b.clamp(lo, hi).max(sel_a);
        if sel_a == sel_b {
            return false;
        }
        let region = &self.text[lo..hi];
        let first_line_start = lo + region[..sel_a - lo].rfind('\n').map_or(0, |i| i + 1);
        // 若选区终点刚好停在下一行行首（换行符之后），不缩进那条未真正选中的尾行
        let effective_b = if sel_b > sel_a && self.text[..sel_b].ends_with('\n') {
            if self.text[..sel_b].ends_with("\r\n") && sel_b >= sel_a + 2 {
                sel_b - 2
            } else {
                sel_b - 1
            }
        } else {
            sel_b
        };
        let last_line_end = lo
            + (effective_b - lo)
            + region[effective_b - lo..]
                .find('\n')
                .unwrap_or(region.len() - (effective_b - lo));

        let target = &self.text[first_line_start..last_line_end];
        let multiline = target.contains('\n');
        let mut rebuilt = String::with_capacity(target.len() + 32);
        let mut new_sel_a = sel_a - first_line_start;
        let mut total_delta: isize = 0;
        let mut changed = false;

        for (idx, part) in target.split_inclusive('\n').enumerate() {
            let (body, ending) = if let Some(stripped) = part.strip_suffix("\r\n") {
                (stripped, "\r\n")
            } else if let Some(stripped) = part.strip_suffix('\n') {
                (stripped, "\n")
            } else {
                (part, "")
            };
            if outdent {
                let strip = if body.starts_with("  ") {
                    2
                } else if body.starts_with(' ') || body.starts_with('\t') {
                    1
                } else {
                    0
                };
                if strip > 0 {
                    changed = true;
                }
                if idx == 0 {
                    new_sel_a = new_sel_a.saturating_sub(strip);
                }
                total_delta -= strip as isize;
                rebuilt.push_str(&body[strip..]);
                rebuilt.push_str(ending);
            } else if multiline && body.is_empty() {
                rebuilt.push_str(ending);
            } else {
                changed = true;
                if idx == 0 && new_sel_a > 0 {
                    new_sel_a += 2;
                }
                total_delta += 2;
                rebuilt.push_str("  ");
                rebuilt.push_str(body);
                rebuilt.push_str(ending);
            }
        }

        if !changed {
            return true;
        }
        let orig_rel_b = sel_b - first_line_start;
        let new_sel_b = orig_rel_b
            .saturating_add_signed(total_delta)
            .clamp(new_sel_a, rebuilt.len());
        self.replace_range(first_line_start..last_line_end, &rebuilt);
        let abs_a = first_line_start + new_sel_a;
        let abs_b = first_line_start + new_sel_b;
        if reversed {
            self.set_cursor(abs_b, false);
            self.set_cursor(abs_a, true);
        } else {
            self.set_cursor(abs_a, false);
            self.set_cursor(abs_b, true);
        }
        true
    }

    /// 选中单行文本时敲成对括号/引号/行内标记，自动包裹选区并保持内部文字选中。
    pub fn try_wrap_selection_with_delimiter(
        &mut self,
        input: &str,
        in_code_or_math: bool,
    ) -> bool {
        if !self.has_selection() {
            return false;
        }
        let (a, b) = self.selection();
        let selected = &self.text[a..b];
        if selected.is_empty() || selected.contains(['\n', '\r']) {
            return false;
        }
        let Some((open, close)) = selection_wrap_pair(input, in_code_or_math) else {
            return false;
        };
        let sel_len = selected.len();
        let wrapped = format!("{open}{selected}{close}");
        self.replace_range_select(a..b, &wrapped, open.len()..open.len() + sel_len);
        true
    }

    /// 插入文本；若存在选区则先删除选区再插入。
    pub fn insert(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        // 单字符连敲与中文输入法短词连续上屏合并为一句；停顿超时、空白换行、粘贴、替换选区各自断组
        let char_count = s.chars().count();
        let typing = !self.has_selection()
            && !s.contains(['\n', '\r'])
            && !s.chars().all(char::is_whitespace)
            && (char_count == 1 || (char_count <= 16 && !s.is_ascii()));
        let sentence_break = typing
            && s.chars()
                .last()
                .is_some_and(|c| matches!(c, '。' | '！' | '？' | '；' | '.' | '!' | '?' | ';'));
        let (start, end) = self.selection();
        self.change(
            if typing {
                EditKind::Typing
            } else {
                EditKind::Other
            },
            start..end,
            s,
        );
        if sentence_break {
            self.last_edit = None;
            self.last_edit_at = None;
        }
        self.cursor = start + s.len();
        self.anchor = self.cursor;
        self.dirty = true;
    }

    /// 剪贴板等显式事务不能与打字合并成一组。
    pub fn break_undo_group(&mut self) {
        self.last_edit = None;
        self.last_edit_at = None;
    }

    #[cfg(test)]
    pub(crate) fn freeze_undo_coalesce_clock(&mut self) {
        self.coalesce_clock = Some(std::time::Instant::now());
    }

    #[cfg(test)]
    pub(crate) fn expire_undo_coalesce_window(&mut self) {
        self.last_edit_at = Some(
            std::time::Instant::now() - UNDO_COALESCE_IDLE - std::time::Duration::from_millis(50),
        );
    }

    /// 退格。有选区时删选区，否则删光标前一个字符（不是一个字节）。
    pub fn delete_backward(&mut self) {
        if self.has_selection() {
            let (start, end) = self.selection();
            self.change(EditKind::Other, start..end, "");
            self.cursor = start;
            self.anchor = start;
            self.dirty = true;
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let start = self.prev_boundary(self.cursor);
        self.change(EditKind::Backspacing, start..self.cursor, "");
        self.cursor = start;
        self.anchor = start;
        self.dirty = true;
    }

    pub fn delete_forward(&mut self) {
        if self.has_selection() {
            let (start, end) = self.selection();
            self.change(EditKind::Other, start..end, "");
            self.cursor = start;
            self.anchor = start;
            self.dirty = true;
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        let end = self.next_boundary(self.cursor);
        self.change(EditKind::Other, self.cursor..end, "");
        self.dirty = true;
    }

    // IME 组合串不进入 text，只叠加绘制，避免进入撤销栈或被自动保存。
    pub fn set_composition(&mut self, text: &str, cursor: usize) {
        if text.is_empty() {
            self.composition = None;
            return;
        }
        let mut cursor = cursor.min(text.len());
        while !text.is_char_boundary(cursor) {
            cursor -= 1;
        }
        self.composition = Some(Composition {
            text: text.to_owned(),
            cursor,
            start: self.selection().0,
            preview: None,
        });
    }

    pub fn composition_preview(&mut self, preview: String, start: usize) {
        if let Some(c) = self.composition.as_mut() {
            c.preview = Some(preview);
            c.start = start;
        }
    }

    /// 提交组合串：把它真正插进文本。
    pub fn commit_composition(&mut self, text: &str) {
        self.composition = None;
        self.insert(text);
    }

    /// 取消组合（按 Esc 或切走焦点）。组合串直接丢弃，文本不变。
    pub fn cancel_composition(&mut self) {
        self.composition = None;
    }

    /// 绘制用：组合串插进去之后的那一行文本长什么样。
    ///
    /// 返回 (整段文本, 组合串在其中的字节范围)。没有组合时范围为空。
    pub fn display_text(&self) -> (std::borrow::Cow<'_, str>, Option<(usize, usize)>) {
        use std::borrow::Cow;
        match &self.composition {
            Some(c) => {
                let s = if let Some(preview) = &c.preview {
                    Cow::Borrowed(preview.as_str())
                } else {
                    let mut s = self.text.clone();
                    let (a, b) = self.selection();
                    s.replace_range(a..b, &c.text);
                    Cow::Owned(s)
                };
                (s, Some((c.start, c.start + c.text.len())))
            }
            // 光标闪烁和打字不能为了拿一份相同的文字就把整个文档复制一遍。
            // 只有 IME 替换才需要缓冲。
            None => (Cow::Borrowed(self.text.as_str()), None),
        }
    }

    /// 光标在显示文本里的位置。组合期间光标在组合串内部。
    pub fn display_cursor(&self) -> usize {
        match &self.composition {
            Some(c) => c.start + c.cursor,
            None => self.cursor,
        }
    }

    /// 把 [`Self::display_text`] 里的字节偏移换算回已提交的源码偏移。
    /// IME 预览可能通过富文本编辑器替换选区，所以显示出的变化
    /// 并不总是 `composition.text` 的原样粘贴；需要从公共的
    /// UTF-8 前缀/后缀推导出真正变化的区间。
    pub fn source_offset_from_display(&self, offset: usize) -> usize {
        if self.composition.is_none() {
            return self.clamp_boundary(offset);
        }
        let (display, _) = self.display_text();
        let display = display.as_ref();
        let source = self.text.as_str();

        let mut prefix = source
            .bytes()
            .zip(display.bytes())
            .take_while(|(left, right)| left == right)
            .count();
        while !source.is_char_boundary(prefix) || !display.is_char_boundary(prefix) {
            prefix -= 1;
        }

        let source_tail = &source[prefix..];
        let display_tail = &display[prefix..];
        let mut suffix = source_tail
            .bytes()
            .rev()
            .zip(display_tail.bytes().rev())
            .take_while(|(left, right)| left == right)
            .count();
        while !source.is_char_boundary(source.len() - suffix)
            || !display.is_char_boundary(display.len() - suffix)
        {
            suffix -= 1;
        }

        let display_end = display.len() - suffix;
        let source_end = source.len() - suffix;
        let offset = offset.min(display.len());
        let mapped = if offset <= prefix {
            offset
        } else if offset >= display_end {
            source_end + offset - display_end
        } else if offset - prefix <= display_end - offset {
            prefix
        } else {
            source_end
        };
        self.clamp_boundary(mapped)
    }

    // ---------- 字符边界 ----------

    fn clamp_boundary(&self, offset: usize) -> usize {
        let offset = offset.min(self.text.len());
        if offset > 0 && self.text.as_bytes().get(offset - 1..offset + 1) == Some(b"\r\n") {
            return offset - 1;
        }
        if self.text.is_char_boundary(offset) {
            offset
        } else {
            self.prev_boundary(offset)
        }
    }

    fn prev_boundary(&self, from: usize) -> usize {
        let mut i = from.saturating_sub(1);
        while i > 0 && !self.text.is_char_boundary(i) {
            i -= 1;
        }
        if i > 0 && self.text.as_bytes().get(i - 1..i + 1) == Some(b"\r\n") {
            i -= 1;
        }
        i
    }

    fn next_boundary(&self, from: usize) -> usize {
        let mut i = (from + 1).min(self.text.len());
        while i < self.text.len() && !self.text.is_char_boundary(i) {
            i += 1;
        }
        if i > 0 && self.text.as_bytes().get(i - 1..i + 1) == Some(b"\r\n") {
            i += 1;
        }
        i
    }

    /// 光标左移一个字符。
    pub fn move_left(&mut self, extend: bool) {
        if self.has_selection() && !extend {
            let (start, _) = self.selection();
            self.set_cursor(start, false);
            return;
        }
        let next = self.prev_boundary(self.cursor);
        self.set_cursor(next, extend);
    }

    pub fn move_right(&mut self, extend: bool) {
        if self.has_selection() && !extend {
            let (_, end) = self.selection();
            self.set_cursor(end, false);
            return;
        }
        let next = self.next_boundary(self.cursor);
        self.set_cursor(next, extend);
    }

    /// 字节偏移 → UTF-16 码元偏移。给 IMM32 和 DirectWrite 用。
    #[allow(dead_code)]
    pub fn utf16_offset(&self, byte_offset: usize) -> usize {
        self.text[..byte_offset.min(self.text.len())]
            .encode_utf16()
            .count()
    }
}

/// `utf16_offset` 的逆；IMM32 偏移不能直接用于 Rust 字符串切片。
pub fn byte_offset_from_utf16(text: &str, units: usize) -> usize {
    let mut consumed = 0usize;
    for (byte, ch) in text.char_indices() {
        if consumed >= units {
            return byte;
        }
        consumed += ch.len_utf16();
    }
    text.len()
}

#[cfg(test)]
mod source_mapping_regressions;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod block_identity_tests;

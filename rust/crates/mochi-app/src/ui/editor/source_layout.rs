//! Source visual lines, incremental layout, and caret mapping.
use super::{changed_bounds, text, Run, TextStyle};

/// 排好版的编辑面：视觉行 + 偏移映射。
#[derive(Debug, Clone, Default)]
pub struct EditorLayout {
    pub lines: Vec<VisualLine>,
    pub height: f32,
}

/// A soft-wrap boundary has one byte offset and two visual caret positions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CaretAffinity {
    /// The end of the preceding visual line at a shared offset.
    #[default]
    Upstream,
    /// The start of the following visual line at that same offset.
    Downstream,
}

/// 一个视觉行。`start` / `end` 是它在显示文本里的字节范围。
#[derive(Debug, Clone, PartialEq)]
pub struct VisualLine {
    pub runs: Vec<Run>,
    pub start: usize,
    pub end: usize,
    /// 标记该行是否以硬换行结束（用于区分软换行，决定光标能否停在行尾之后）。
    pub hard_break: bool,
    pub y: f32,
}

/// 把文本排成视觉行。
///
/// 与文档视图共用 `text::wrap_runs`，并额外记录每行在源码中的字节范围，
/// 以支持光标偏移与屏幕坐标之间的双向映射。
pub fn layout(text: &str, style: TextStyle, max_width: f32) -> EditorLayout {
    let mut lines = Vec::new();
    let mut y = 0.0;
    let mut offset = 0;

    // 先按硬换行切段，段内再软换行。两步分开做，才知道哪个行尾是硬换行。
    for (i, para) in text.split('\n').enumerate() {
        if i > 0 {
            offset += 1; // 跳过 '\n' 本身
        }
        // 保留原始源码不做行内解析：`parse_inline` 会剥离 `**` 等语法标记导致行字节范围与源码失配，
        // 从而引起光标整体偏移；编辑器偏移必须与源码保持 1:1 对应。
        let source_len = para.len();
        let para = para.strip_suffix('\r').unwrap_or(para);
        let wrapped = text::wrap_source(para, style, max_width);
        let count = wrapped.len();
        let mut local = 0usize;
        for (j, line_runs) in wrapped.into_iter().enumerate() {
            let len: usize = line_runs.iter().map(|r| r.text.len()).sum();
            lines.push(VisualLine {
                runs: line_runs,
                start: offset + local,
                end: offset + local + len,
                hard_break: j + 1 == count,
                y,
            });
            local += len;
            y += style.line_height();
        }
        offset += source_len;
    }

    EditorLayout { lines, height: y }
}

impl EditorLayout {
    /// 仅对受编辑影响的硬换行段落重新调用 DirectWrite 折行。按索引定位其余视觉行，调整字节偏移和纵坐标。
    pub fn update_incremental(
        &mut self,
        old_text: &str,
        new_text: &str,
        style: TextStyle,
        max_width: f32,
    ) {
        if self.lines.is_empty() {
            *self = layout(new_text, style, max_width);
            return;
        }
        let (prefix, old_end, new_end) = changed_bounds(old_text, new_text);
        if prefix == old_end && prefix == new_end {
            return;
        }
        let para_start = old_text[..prefix].rfind('\n').map_or(0, |i| i + 1);
        let old_para_end = old_text[old_end..]
            .find('\n')
            .map_or(old_text.len(), |i| old_end + i);
        let new_para_end = new_text[new_end..]
            .find('\n')
            .map_or(new_text.len(), |i| new_end + i);

        let first_line = self.lines.partition_point(|line| line.start < para_start);
        let end_line = self
            .lines
            .partition_point(|line| line.start <= old_para_end);
        let old_line_count = end_line.saturating_sub(first_line);

        let line_height = style.line_height();
        let mut replacement = Vec::new();
        let mut y = first_line as f32 * line_height;
        let mut offset = para_start;
        let changed_slice = &new_text[para_start..new_para_end];
        for (i, para) in changed_slice.split('\n').enumerate() {
            if i > 0 {
                offset += 1;
            }
            let source_len = para.len();
            let para = para.strip_suffix('\r').unwrap_or(para);
            let wrapped = text::wrap_source(para, style, max_width);
            let count = wrapped.len();
            let mut local = 0usize;
            for (j, line_runs) in wrapped.into_iter().enumerate() {
                let len: usize = line_runs.iter().map(|r| r.text.len()).sum();
                replacement.push(VisualLine {
                    runs: line_runs,
                    start: offset + local,
                    end: offset + local + len,
                    hard_break: j + 1 == count,
                    y,
                });
                local += len;
                y += line_height;
            }
            offset += source_len;
        }

        let new_line_count = replacement.len();
        let byte_delta = new_para_end as isize - old_para_end as isize;
        let y_delta = (new_line_count as isize - old_line_count as isize) as f32 * line_height;
        self.lines.splice(first_line..end_line, replacement);
        if byte_delta != 0 || y_delta != 0.0 {
            for line in &mut self.lines[first_line + new_line_count..] {
                line.start = line.start.saturating_add_signed(byte_delta);
                line.end = line.end.saturating_add_signed(byte_delta);
                line.y += y_delta;
            }
        }
        self.height = self.lines.len() as f32 * line_height;
    }

    /// 字节偏移 → (视觉行下标, 行内 x 偏移)。O(log L) 二分定位。
    pub fn locate(&self, offset: usize, style: TextStyle) -> (usize, f32) {
        self.locate_with_affinity(offset, CaretAffinity::Upstream, style)
    }

    pub fn locate_with_affinity(
        &self,
        offset: usize,
        affinity: CaretAffinity,
        style: TextStyle,
    ) -> (usize, f32) {
        let mut i = self.lines.partition_point(|line| line.end < offset);
        if affinity == CaretAffinity::Downstream
            && self
                .lines
                .get(i)
                .is_some_and(|line| !line.hard_break && line.end == offset)
            && self
                .lines
                .get(i + 1)
                .is_some_and(|line| line.start == offset)
        {
            i += 1;
        }
        if let Some(line) = self.lines.get(i) {
            let local = offset.saturating_sub(line.start);
            let full = line
                .runs
                .iter()
                .map(|r| r.text.as_str())
                .collect::<String>();
            if let Some(shape) =
                crate::ui::measurement::shape(&full, style, crate::ui::text::Emphasis::None)
            {
                return (i, shape.caret(local));
            }
            let prefix = self.prefix_text(i, local);
            return (i, text::measure(&prefix, style));
        }
        let last = self.lines.len().saturating_sub(1);
        let x = self
            .lines
            .last()
            .map(|l| text::measure_runs(&l.runs, style))
            .unwrap_or(0.0);
        (last, x)
    }

    /// (视觉行下标, 行内 x) → 字节偏移。点击定位用。
    pub fn offset_at(&self, line_index: usize, x: f32, style: TextStyle) -> usize {
        let Some(line) = self.lines.get(line_index) else {
            return self.lines.last().map(|l| l.end).unwrap_or(0);
        };
        let full: String = line.runs.iter().map(|r| r.text.as_str()).collect();
        if let Some(shape) =
            crate::ui::measurement::shape(&full, style, crate::ui::text::Emphasis::None)
        {
            return line.start + shape.hit(x);
        }
        let mut walked = 0.0;
        let mut byte = 0;
        for ch in full.chars() {
            let w = style.advance_em(ch) * style.font_size();
            // 点击超过字符宽度中线时定位到字符右侧，确保点击字符右半边时光标落点符合预期。
            if x < walked + w / 2.0 {
                return line.start + byte;
            }
            walked += w;
            byte += ch.len_utf8();
        }
        line.start + byte
    }

    /// 点击的 y 落在第几行。
    pub fn line_at(&self, y: f32, style: TextStyle) -> usize {
        if y < 0.0 {
            return 0;
        }
        let index = (y / style.line_height()) as usize;
        index.min(self.lines.len().saturating_sub(1))
    }

    /// 上下移动光标：保持 x 不变，换一行重新定位。
    ///
    /// `desired_x` 是跨多次上下移动保持不变的目标横坐标。不记住它的话，
    /// 从长行移到短行再移回来，光标会永久停在短行的行尾。
    pub fn move_vertical(
        &self,
        offset: usize,
        delta: i32,
        desired_x: f32,
        style: TextStyle,
    ) -> usize {
        self.move_vertical_with_affinity(offset, CaretAffinity::Upstream, delta, desired_x, style)
            .0
    }

    pub fn move_vertical_with_affinity(
        &self,
        offset: usize,
        affinity: CaretAffinity,
        delta: i32,
        desired_x: f32,
        style: TextStyle,
    ) -> (usize, CaretAffinity) {
        let (line, _) = self.locate_with_affinity(offset, affinity, style);
        let target = line as i32 + delta;
        if target < 0 {
            return (
                self.lines.first().map_or(0, |line| line.start),
                CaretAffinity::Upstream,
            );
        }
        if target >= self.lines.len() as i32 {
            return (
                self.lines.last().map_or(0, |line| line.end),
                CaretAffinity::Upstream,
            );
        }
        let target = target as usize;
        let offset = self.offset_at(target, desired_x, style);
        (offset, self.affinity_at(target, offset))
    }

    pub fn affinity_at(&self, line: usize, offset: usize) -> CaretAffinity {
        if line > 0
            && self
                .lines
                .get(line)
                .is_some_and(|line| line.start == offset)
            && self
                .lines
                .get(line - 1)
                .is_some_and(|line| !line.hard_break && line.end == offset)
        {
            CaretAffinity::Downstream
        } else {
            CaretAffinity::Upstream
        }
    }

    fn prefix_text(&self, line: usize, local: usize) -> String {
        let full: String = self.lines[line]
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        full.get(..local.min(full.len()))
            .unwrap_or(&full)
            .to_owned()
    }

    /// 某一行的行首/行尾偏移。Home / End 用。
    pub fn line_bounds(&self, line: usize) -> (usize, usize) {
        match self.lines.get(line) {
            Some(l) => (l.start, l.end),
            None => (0, 0),
        }
    }
}

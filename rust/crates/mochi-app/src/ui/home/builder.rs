//! 首页排版的基础构件：纵向游标、卡片、标题与文字换行。
use super::*;

/// 排版游标。每个 Builder 负责一列：`left..right` 是列的外边界，
/// 卡片内容再按 `panel_padding()` 内缩。
pub(super) struct Builder {
    pub(super) blocks: Vec<Block>,
    pub(super) left: f32,
    pub(super) right: f32,
    /// 当前纵向游标（绝对坐标）。
    pub(super) y: f32,
}

/// 一张打开中的卡片：底板先进列表（它在内容底下），高度等内容排完再回填。
pub(super) struct OpenCard {
    index: usize,
    top: f32,
}

impl Builder {
    pub(super) fn new(left: f32, right: f32, y: f32) -> Self {
        Builder {
            blocks: Vec::new(),
            left,
            right: right.max(left + 1.0),
            y,
        }
    }

    /// 同一纵向位置开一列，用于并排的两张卡片。
    pub(super) fn column(&self, left: f32, right: f32) -> Builder {
        Builder::new(left, right, self.y)
    }

    /// 把并排的列收回来，游标落在较高一列的底部。
    pub(super) fn join(&mut self, columns: Vec<Builder>) {
        for column in columns {
            self.y = self.y.max(column.y);
            self.blocks.extend(column.blocks);
        }
    }

    pub(super) fn width(&self) -> f32 {
        (self.right - self.left).max(1.0)
    }

    pub(super) fn inner_left(&self) -> f32 {
        self.left + panel_padding()
    }

    pub(super) fn inner_right(&self) -> f32 {
        (self.right - panel_padding()).max(self.inner_left() + 1.0)
    }

    pub(super) fn inner_width(&self) -> f32 {
        self.inner_right() - self.inner_left()
    }

    pub(super) fn space(&mut self, amount: f32) {
        self.y += amount;
    }

    /// 页面分区标题：标题 + 细线，右侧可带一个文字入口。
    pub(super) fn band(&mut self, title: &str, note: &str, link: Option<(&str, Action)>) {
        let h = 28.0;
        let mut right = self.right;
        if let Some((label, action)) = link {
            let w = text::measure(label, TextStyle::Caption) + 20.0;
            let rect = Rect::new(self.right - w, self.y, self.right, self.y + h);
            self.blocks.push(Block::Link {
                rect,
                text: label.to_owned(),
                action,
            });
            right = rect.left - 8.0;
        }
        self.blocks.push(Block::BandTitle {
            rect: Rect::new(self.left, self.y, right, self.y + h),
            title: title.to_owned(),
            note: note.to_owned(),
        });
        self.y += h + 12.0;
    }

    pub(super) fn open_card(&mut self) -> OpenCard {
        let index = self.blocks.len();
        self.blocks.push(Block::Card { rect: Rect::ZERO });
        let top = self.y;
        self.y += panel_padding();
        OpenCard { index, top }
    }

    pub(super) fn close_card(&mut self, card: OpenCard) {
        self.y += panel_padding();
        if let Some(Block::Card { rect }) = self.blocks.get_mut(card.index) {
            *rect = Rect::new(self.left, card.top, self.right, self.y);
        }
    }

    /// 卡片标题行：左侧标题，右侧元信息（放不下时省略）。
    pub(super) fn card_title(&mut self, title: &str, meta: &str) {
        let h = TextStyle::Title.line_height();
        self.blocks.push(Block::CardTitle {
            rect: Rect::new(self.inner_left(), self.y, self.inner_right(), self.y + h),
            title: title.to_owned(),
            meta: meta.to_owned(),
        });
        self.y += h + 8.0;
    }

    pub(super) fn line(&mut self, text: impl Into<String>, style: TextStyle, muted: bool) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        let h = style.line_height();
        self.blocks.push(Block::Text {
            rect: Rect::new(self.inner_left(), self.y, self.inner_right(), self.y + h),
            text,
            style,
            muted,
        });
        self.y += h;
    }

    /// 多行说明：按宽度断行，最多 `max_lines` 行，超出的最后一行加省略号。
    pub(super) fn paragraph(
        &mut self,
        text: &str,
        style: TextStyle,
        muted: bool,
        max_lines: usize,
    ) {
        for line in wrap(text, style, self.inner_width(), max_lines) {
            self.line(line, style, muted);
        }
    }

    pub(super) fn divider(&mut self) {
        self.blocks.push(Block::Divider {
            rect: Rect::new(self.inner_left(), self.y, self.inner_right(), self.y + 1.0),
        });
        self.y += 1.0;
    }

    /// 横排的药丸入口，放不下就换行。
    pub(super) fn chips(&mut self, items: Vec<(Icon, String, Action)>, left: f32, right: f32) {
        let h = 28.0;
        let mut x = left;
        let mut row_top = self.y;
        let max_chip = (right - left).max(60.0);
        for (icon, label, action) in items {
            let width = (text::measure(&label, TextStyle::Caption) + 46.0).min(max_chip);
            if x > left && x + width > right {
                x = left;
                row_top += h + 8.0;
            }
            self.blocks.push(Block::Chip {
                rect: Rect::new(x, row_top, x + width, row_top + h),
                icon,
                text: label,
                action,
            });
            x += width + 8.0;
        }
        self.y = row_top + h;
    }

    /// 平分若干列：返回每列的 (left, right)。
    pub(super) fn split(&self, count: usize, gap: f32) -> Vec<(f32, f32)> {
        let count = count.max(1);
        let width = ((self.width() - gap * (count - 1) as f32) / count as f32).max(1.0);
        (0..count)
            .map(|i| {
                let left = self.left + i as f32 * (width + gap);
                (left, left + width)
            })
            .collect()
    }
}

/// 按宽度断行；超过 `max_lines` 时截断并在最后一行加省略号。
///
/// 与 `text::ellipsize` 使用同一套测量，断出的每一行绘制时不会再被截断。
/// 中日文按字断，拉丁文按词断，过长的单词按字符硬断。
pub(super) fn wrap(text: &str, style: TextStyle, width: f32, max_lines: usize) -> Vec<String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() || max_lines == 0 {
        return Vec::new();
    }
    let mut tokens: Vec<String> = Vec::new();
    for ch in text.chars() {
        let wide = crate::ui::draw::is_wide(ch);
        match tokens.last_mut() {
            Some(last)
                if !wide
                    && ch != ' '
                    && !last.ends_with(' ')
                    && !last.chars().last().is_some_and(crate::ui::draw::is_wide) =>
            {
                last.push(ch)
            }
            Some(last) if ch == ' ' => last.push(ch),
            // 避头标点跟着前一个字，不会单独落到下一行行首。
            Some(last) if "，。、；：！？）」』”’》〉…,.;:!?)".contains(ch) => {
                last.push(ch)
            }
            _ => tokens.push(ch.to_string()),
        }
    }
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for token in tokens {
        let candidate = format!("{line}{token}");
        if line.is_empty() || text::measure(candidate.trim_end(), style) <= width {
            line = candidate;
            continue;
        }
        lines.push(line.trim_end().to_owned());
        line = token;
    }
    if !line.trim().is_empty() {
        lines.push(line.trim_end().to_owned());
    }
    if lines.len() <= max_lines {
        return lines;
    }
    // 把下一行接到最后一行后面再按宽度截断，省略号自然落在被截掉的位置。
    let overflow = format!("{}{}", lines[max_lines - 1], lines[max_lines]);
    lines.truncate(max_lines);
    if let Some(last) = lines.last_mut() {
        *last = text::ellipsize(&overflow, style, width);
    }
    lines
}

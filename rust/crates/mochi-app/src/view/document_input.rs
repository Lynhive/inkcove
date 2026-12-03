//! 处理文档点击、任务勾选、链接打开和文本选择。
use super::*;

impl DocPane {
    /// 点击定位光标。坐标是客户区坐标。
    pub fn click(
        &mut self,
        area: Rect,
        buffer: &mut TextBuffer,
        scroll: f32,
        x: f32,
        y: f32,
        extend: bool,
    ) {
        let tab = self
            .key
            .and_then(|(tab, _, _, _, _)| (tab != usize::MAX).then_some(tab));
        let origin_x = area.left + crate::ui::editor_preferences::current().padding_left;
        let local_x = x - origin_x;
        let local_y = y - area.top + scroll;
        // 指针点击会结束 IME 组合输入，因此应先取消组合，
        // 再进行命中测试并重新排版已提交的源码。若将
        // 预览中的字节位置反向映射到替换前的内容，
        // 这种反向映射本身就有歧义（尤其当前后预览中都出现相同的中日韩文字时）；旧的反向映射可能
        // 会选择段落末尾，但屏幕上显示的光标却在
        // 段落中间。下一个字符只会写入已提交的源码缓冲区，
        // 因此命中测试也必须使用这个缓冲区。
        //
        buffer.cancel_composition();
        // 外部缓冲区更新后、界面重绘前，也可能收到点击事件。
        // `ensure` 通常能命中缓存，但仍须确保命中测试
        // 使用的几何信息与当前源码版本一致。
        self.ensure_buffer(area, tab, buffer, Some(buffer.cursor()));
        if !extend && !crate::ui::editor_preferences::current().live_line_source {
            if let Some(at) = self.callout_fold_at(area, scroll, x, y) {
                Self::toggle_callout(buffer, at);
                return;
            }
        }
        let offset = self.live.hit(buffer.text(), local_x, local_y);
        if let Some(mut offset) = offset {
            offset = offset.max(self.live.min_offset());
            if !extend && !crate::ui::editor_preferences::current().live_line_source {
                if let Some(rb) = self
                    .live
                    .parsed
                    .block_at(offset)
                    .map(|i| &self.live.parsed.blocks[i])
                {
                    match &rb.block {
                        document::Block::Image { .. } => {
                            let image = self.image_rect(area, scroll, rb.start);
                            if image.is_some_and(|rect| rect.contains(x, y)) {
                                let end = after_line_break(buffer.text(), rb.end);
                                buffer.set_cursor(rb.start, false);
                                buffer.set_cursor(end, true);
                                return;
                            }
                            if image.is_some_and(|rect| x >= rect.right) {
                                offset = rb.end;
                            }
                        }
                        document::Block::Divider if offset == rb.start => {
                            let end = after_line_break(buffer.text(), rb.end);
                            buffer.set_cursor(rb.start, false);
                            buffer.set_cursor(end, true);
                            return;
                        }
                        _ => {}
                    }
                }
            }
            buffer.set_cursor(offset, extend);
            self.desired_x = self
                .live
                .locate(offset)
                .map(|(i, x)| self.live.layout.lines[i].x + x)
                .unwrap_or(local_x);
        }
    }

    /// 重设目标横坐标。左右移动或编辑之后调（必须在重排之后）。
    pub fn sync_desired_x(&mut self, cursor: usize) {
        if let Some((i, x)) = self.live.locate(cursor) {
            self.desired_x = self.live.layout.lines[i].x + x;
        }
    }

    pub fn callout_fold_at(&self, area: Rect, scroll: f32, x: f32, y: f32) -> Option<usize> {
        if !area.contains(x, y) {
            return None;
        }
        let origin_x = area.left + crate::ui::editor_preferences::current().padding_left;
        let local_y = y - area.top + scroll;
        let line = self.live.layout.lines.get(self.live.line_at(local_y)?)?;
        if !matches!(
            line.decoration,
            document::Decoration::Callout {
                start: true,
                fold: Some(_),
                ..
            }
        ) || local_y < line.y
            || local_y >= line.y + line.height
            || x < origin_x + line.x - 18.0
            || x >= origin_x + line.x
        {
            return None;
        }
        let rb = self.live.parsed.blocks.get(line.block)?;
        let raw = self.live.source().get(rb.start..rb.end)?;
        let prefix = document::quote_prefix(raw).1;
        let at = prefix + raw[prefix..].find(']')? + 1;
        matches!(raw.as_bytes().get(at), Some(b'+' | b'-')).then_some(rb.start + at)
    }

    pub fn toggle_callout(buffer: &mut TextBuffer, at: usize) -> bool {
        let replacement = match buffer.text().get(at..at + 1) {
            Some("+") => "-",
            Some("-") => "+",
            _ => return false,
        };
        let (start, end) = buffer.selection();
        let cursor = buffer.cursor();
        let anchor = if cursor == start { end } else { start };
        buffer.replace_range(at..at + 1, replacement);
        buffer.set_cursor(anchor, false);
        buffer.set_cursor(cursor, true);
        true
    }

    /// 点击或悬停落在任务项的勾选框方框内时，返回源码中 `[` 的字节偏移。
    /// 仅匹配绘制出的勾选框矩形本身，点击同行文字或右侧空白不触发勾选。
    pub fn task_checkbox_at(&self, area: Rect, scroll: f32, x: f32, y: f32) -> Option<usize> {
        if !area.contains(x, y) {
            return None;
        }
        let origin_x = area.left + crate::ui::editor_preferences::current().padding_left;
        let top = area.top - scroll;
        let local_y = y - area.top + scroll;
        let start = self
            .live
            .layout
            .lines
            .partition_point(|line| line.y + line.height < local_y);
        let line = self.live.layout.lines[start..]
            .iter()
            .take_while(|line| line.y <= local_y)
            .find(|line| {
                if line.source.is_some()
                    || line.visible_start != usize::MAX
                    || line.runs.len() != 1
                    || !matches!(line.runs[0].text.as_str(), "☐" | "☑")
                {
                    return false;
                }
                let size = document::CHECKBOX_SIZE.min(line.height);
                let bx = origin_x + line.x;
                let by = top + line.y + (line.height - size) * 0.5;
                Rect::new(bx, by, bx + size, by + size).contains(x, y)
            })?;
        let rb = &self.live.parsed.blocks[line.block];
        let src = self.live.source().get(rb.start..rb.end)?;
        Some(rb.start + src.find('[')?)
    }

    pub fn toggle_task(buffer: &mut TextBuffer, at: usize) -> bool {
        let replacement = match buffer.text().get(at..at + 3) {
            Some("[ ]") => "x",
            Some("[x]" | "[X]") => " ",
            _ => return false,
        };
        let (start, end) = buffer.selection();
        let cursor = buffer.cursor();
        let anchor = if cursor == start { end } else { start };
        buffer.replace_range(at + 1..at + 2, replacement);
        buffer.set_cursor(anchor, false);
        buffer.set_cursor(cursor, true);
        true
    }

    /// 点击落在代码块头部的复制按钮上时，返回代码正文（不含围栏）。
    pub fn code_copy_at(
        &self,
        area: Rect,
        text: &str,
        scroll: f32,
        x: f32,
        y: f32,
    ) -> Option<String> {
        self.code_copy_hit_at(area, text, scroll, x, y)
            .map(|(_, code)| code)
    }

    /// 点击落在代码块头部的复制按钮上时，返回 `(块起始偏移, 代码正文)`。
    pub fn code_copy_hit_at(
        &self,
        area: Rect,
        text: &str,
        scroll: f32,
        x: f32,
        y: f32,
    ) -> Option<(usize, String)> {
        let crate::ui::code_blocks::Hit::Copy(start) = self.code_header_at(area, scroll, x, y)?
        else {
            return None;
        };
        let rb = self
            .live
            .parsed
            .blocks
            .iter()
            .find(|rb| rb.start == start)?;
        let code = match &rb.block {
            document::Block::Code { lines, .. } => lines.join("\n"),
            _ => {
                // 活动块：从源码里去掉首尾围栏行
                let src = text.get(rb.start..rb.end)?;
                let mut it: Vec<&str> = src.lines().collect();
                if it
                    .first()
                    .map(|l| l.trim_start().starts_with("```"))
                    .unwrap_or(false)
                {
                    it.remove(0);
                }
                if it
                    .last()
                    .map(|l| l.trim_start().starts_with("```"))
                    .unwrap_or(false)
                {
                    it.pop();
                }
                it.join("\n")
            }
        };
        Some((start, code))
    }

    /// 点击落在渲染态的链接文字上时，返回链接目标。活动块露着源码，点它是编辑不是跳转。
    pub fn link_at(&self, area: Rect, text: &str, scroll: f32, x: f32, y: f32) -> Option<String> {
        if !area.contains(x, y) {
            return None;
        }
        let origin_x = area.left + crate::ui::editor_preferences::current().padding_left;
        let local_x = x - origin_x;
        let local_y = y - area.top + scroll;
        let i = self.live.line_at(local_y)?;
        let line = &self.live.layout.lines[i];
        if line.source.is_some() || local_y < line.y || local_y >= line.y + line.height {
            return None;
        }
        if matches!(
            line.decoration,
            document::Decoration::AiLocator | document::Decoration::ObjectReference { .. }
        ) {
            if !area.contains(x, y)
                || local_y < line.y
                || local_y >= line.y + line.height
                || local_x < line.x
                || local_x >= line.x + document::content_width(area)
            {
                return None;
            }
            let rb = &self.live.parsed.blocks[line.block];
            if let document::Block::ObjectReference(reference) = &rb.block {
                if reference.text_style
                    && local_x
                        >= line.x
                            + (crate::ui::text::measure(
                                &reference.label,
                                crate::ui::draw::TextStyle::Document,
                            ) + 48.0)
                                .min(document::content_width(area))
                {
                    return None;
                }
                return Some(reference.target.clone());
            }
            return text.get(rb.start..rb.end).map(str::to_owned);
        }
        let offset = self.live.link_source_under_x(i, local_x)?;
        let rb = &self.live.parsed.blocks[line.block];
        let block_src = text.get(rb.start..rb.end)?;
        crate::ui::text::link_at_with_references(
            block_src,
            offset.saturating_sub(rb.start),
            &self.live.references,
        )
        .map(|l| l.target)
    }

    pub fn link_region(
        &self,
        area: Rect,
        text: &str,
        scroll: f32,
        x: f32,
        y: f32,
    ) -> Option<(String, Rect)> {
        let target = self.link_at(area, text, scroll, x, y)?;
        let origin = area.left + crate::ui::editor_preferences::current().padding_left;
        let line = &self.live.layout.lines[self.live.line_at(y - area.top + scroll)?];
        match line.decoration {
            document::Decoration::AiLocator => {
                let card_w = document::content_width(area);
                let card = Rect::new(
                    (origin + line.x).max(area.left),
                    (area.top + line.y - scroll).max(area.top),
                    (origin + line.x + card_w).min(area.right),
                    (area.top + line.y + line.height - scroll).min(area.bottom),
                );
                return card.contains(x, y).then_some((target, card));
            }
            document::Decoration::ObjectReference { text_style } => {
                let card_w = if text_style {
                    (crate::ui::text::measure(
                        line.runs.first().map(|r| r.text.as_str()).unwrap_or(""),
                        crate::ui::draw::TextStyle::Document,
                    ) + 48.0)
                        .min(document::content_width(area))
                } else {
                    document::content_width(area)
                };
                let card = Rect::new(
                    (origin + line.x).max(area.left),
                    (area.top + line.y - scroll).max(area.top),
                    (origin + line.x + card_w).min(area.right),
                    (area.top + line.y + line.height - scroll).min(area.bottom),
                );
                return card.contains(x, y).then_some((target, card));
            }
            _ => {}
        }
        let mut left = origin + line.x;
        for run in &line.runs {
            let width = crate::ui::text::measure_runs(std::slice::from_ref(run), line.style);
            if x >= left && x < left + width {
                return Some((
                    target,
                    Rect::new(
                        left.max(area.left),
                        (area.top + line.y - scroll).max(area.top),
                        (left + width).min(area.right),
                        (area.top + line.y + line.height - scroll).min(area.bottom),
                    ),
                ));
            }
            left += width;
        }
        Some((
            target,
            Rect::new(
                origin + line.x,
                (area.top + line.y - scroll).max(area.top),
                area.right,
                (area.top + line.y + line.height - scroll).min(area.bottom),
            ),
        ))
    }

    /// 编辑相关的按键。与源码模式同一套键位；只有几何来源不同。
    ///
    /// 复合结构（代码、表格、公式等）先选中当前块，连续第二次 Ctrl+A 才扩展
    /// 到整篇文档。这与编辑器内的嵌套块选择一致，也避免在代码块里想复制时
    /// 误把整篇笔记放进剪贴板。
    pub fn select_current_block_or_all(&self, buffer: &mut TextBuffer) {
        let selection = buffer.selection();
        if let Some(block) = self
            .live
            .parsed
            .block_at(buffer.cursor())
            .and_then(|index| self.live.parsed.blocks.get(index))
            .filter(|block| {
                matches!(
                    block.block,
                    document::Block::Container(_)
                        | document::Block::AiLocator(_)
                        | document::Block::ObjectReference(_)
                        | document::Block::Math(_)
                        | document::Block::Quote { .. }
                        | document::Block::Callout { .. }
                        | document::Block::Code { .. }
                        | document::Block::Table { .. }
                        | document::Block::Image { .. }
                        | document::Block::Divider
                )
            })
        {
            let block_range = (block.start, block.end);
            if selection != block_range {
                buffer.set_cursor(block.start, false);
                buffer.set_cursor(block.end, true);
                return;
            }
        }
        buffer.set_cursor(self.live.min_offset(), false);
        buffer.set_cursor(buffer.text().len(), true);
    }

    pub fn handle_key(
        &self,
        buffer: &mut TextBuffer,
        key: u16,
        shift: bool,
        ctrl: bool,
    ) -> KeyOutcome {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT,
            VK_TAB, VK_UP,
        };
        let min = self.live.min_offset();
        let live_line_source = crate::ui::editor_preferences::current().live_line_source;
        if key == VK_ESCAPE.0 && !live_line_source && self.live.collapse_atomic_selection(buffer) {
            return KeyOutcome::MOVED;
        }
        if !ctrl && [VK_LEFT.0, VK_RIGHT.0, VK_UP.0, VK_DOWN.0].contains(&key) {
            if let Some(offset) = self.adjacent_page_caret(
                buffer.cursor(),
                key == VK_RIGHT.0 || key == VK_DOWN.0,
                key == VK_UP.0 || key == VK_DOWN.0,
            ) {
                buffer.set_cursor(offset, shift);
                return KeyOutcome::MOVED;
            }
        }
        match key {
            k if k == VK_LEFT.0 => {
                if ctrl {
                    self.live.move_word(buffer, false, shift);
                } else {
                    self.live.move_horizontal(buffer, false, shift);
                }
                KeyOutcome::MOVED
            }
            k if k == VK_RIGHT.0 => {
                if ctrl {
                    self.live.move_word(buffer, true, shift);
                } else {
                    self.live.move_horizontal(buffer, true, shift);
                }
                KeyOutcome::MOVED
            }
            k if k == VK_UP.0 || k == VK_DOWN.0 => {
                let delta = if k == VK_UP.0 { -1 } else { 1 };
                let next = self
                    .live
                    .move_vertical(buffer.text(), buffer.cursor(), delta, self.desired_x)
                    .max(min);
                buffer.set_cursor(next, shift);
                KeyOutcome::MOVED_VERTICALLY
            }
            k if k == VK_HOME.0 => {
                let (start, _) = self.live.line_bounds(buffer.cursor());
                buffer.set_cursor(if ctrl { min } else { start.max(min) }, shift);
                KeyOutcome::MOVED
            }
            k if k == VK_END.0 => {
                let (_, end) = self.live.line_bounds(buffer.cursor());
                buffer.set_cursor(if ctrl { buffer.text().len() } else { end }, shift);
                KeyOutcome::MOVED
            }
            k if k == VK_BACK.0 => {
                if !crate::ui::editor_preferences::current().live_line_source {
                    crate::ui::rich::delete(buffer, true, &self.live.parsed);
                    return KeyOutcome::EDITED;
                }
                if buffer.cursor() > min || buffer.has_selection() {
                    buffer.delete_backward();
                }
                KeyOutcome::EDITED
            }
            k if k == VK_DELETE.0 => {
                if !crate::ui::editor_preferences::current().live_line_source {
                    crate::ui::rich::delete(buffer, false, &self.live.parsed);
                    return KeyOutcome::EDITED;
                }
                buffer.delete_forward();
                KeyOutcome::EDITED
            }
            k if k == VK_RETURN.0 => {
                if live_line_source {
                    buffer.insert("\n");
                } else if self.live.enter_after_selected_atomic(buffer) {
                    return KeyOutcome::EDITED;
                } else {
                    crate::ui::rich::enter(buffer, shift);
                }
                KeyOutcome::EDITED
            }
            k if k == VK_TAB.0 => {
                crate::ui::rich::indent(buffer, shift);
                KeyOutcome::EDITED
            }
            _ if ctrl && key == b'A' as u16 => {
                self.select_current_block_or_all(buffer);
                KeyOutcome::MOVED
            }
            _ => KeyOutcome::IGNORED,
        }
    }
}

fn after_line_break(source: &str, end: usize) -> usize {
    if source
        .get(end..)
        .is_some_and(|tail| tail.starts_with("\r\n"))
    {
        end + 2
    } else if source.get(end..).is_some_and(|tail| tail.starts_with('\n')) {
        end + 1
    } else {
        end
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};

    fn assert_link_glyph_hits(
        source: &str,
        width: f32,
        target: impl Fn(usize) -> &'static str,
    ) -> usize {
        use crate::ui::text;

        let area = Rect::new(15.0, 20.0, width + 15.0, 1800.0);
        let mut pane = DocPane::default();
        pane.ensure(area, None, Some(source), None);
        let origin = area.left + crate::ui::editor_preferences::current().padding_left;
        let mut glyphs = 0;
        for line in &pane.live.layout.lines {
            let mut left = origin + line.x;
            let y = area.top + line.y + line.height / 2.0;
            for run in &line.runs {
                let width = text::run_width(run, line.style);
                if run.emphasis.is_link() {
                    for (byte, ch) in run.text.char_indices() {
                        let a =
                            text::caret_x_with_emphasis(&run.text, byte, line.style, run.emphasis);
                        let b = text::caret_x_with_emphasis(
                            &run.text,
                            byte + ch.len_utf8(),
                            line.style,
                            run.emphasis,
                        );
                        if (a - b).abs() < 0.001 {
                            continue;
                        }
                        for fraction in [0.01, 0.25, 0.75, 0.99] {
                            let x = left + a + (b - a) * fraction;
                            assert_eq!(
                                pane.link_at(area, source, 0.0, x, y).as_deref(),
                                Some(target(glyphs)),
                                "wrong target at {ch:?} in {run:?}, x={x}, source={source}"
                            );
                            let (actual, region) =
                                pane.link_region(area, source, 0.0, x, y).unwrap();
                            assert_eq!(actual, target(glyphs));
                            assert!(region.contains(x, y));
                        }
                        glyphs += 1;
                    }
                } else if width > 0.0 && !run.text.trim().is_empty() {
                    assert_eq!(
                        pane.link_at(area, source, 0.0, left + width / 2.0, y),
                        None,
                        "ordinary text must remain ordinary: {run:?}"
                    );
                }
                left += width;
            }
        }
        glyphs
    }

    #[test]
    fn editing_an_earlier_paragraph_preserves_the_inline_image_link() {
        const IMAGE: &str = "![图](p.png)";
        const TARGET: &str = "https://example.com/image";
        let area = Rect::new(0.0, 0.0, 800.0, 600.0);
        let mut buffer = TextBuffer::new(format!("a\n\n正文 [{IMAGE}]({TARGET})"));
        buffer.set_cursor(1, false);
        let mut pane = DocPane::default();
        let check = |pane: &mut DocPane, buffer: &TextBuffer| {
            pane.ensure_buffer(area, Some(0), buffer, Some(buffer.cursor()));
            let (frame, image) = pane
                .layout_lines()
                .iter()
                .flat_map(|line| document::inline_image_frames(line, area, 0.0))
                .next()
                .unwrap();
            let x = (frame.left + frame.right) / 2.0;
            let y = (frame.top + frame.bottom) / 2.0;
            assert_eq!(
                pane.link_at(area, buffer.text(), 0.0, x, y).as_deref(),
                Some(TARGET)
            );
            assert_eq!(buffer.text().get(image.source.clone()), Some(IMAGE));
        };

        check(&mut pane, &buffer);
        pane.insert(&mut buffer, "中文");
        check(&mut pane, &buffer);
        buffer.delete_backward();
        check(&mut pane, &buffer);
    }

    #[test]
    fn every_nested_markdown_link_glyph_resolves_across_wrapping() {
        let body = "before &amp; &#x1F600; [plain **bold _italic_** `code` &amp; after](https://example.com/nested) plain";
        for prefix in ["", "- ", "> "] {
            let source = format!("{prefix}{body}");
            for width in [290.0, 900.0] {
                assert!(
                    assert_link_glyph_hits(&source, width, |_| "https://example.com/nested") > 20
                );
            }
        }
    }

    #[test]
    fn every_reference_link_glyph_resolves_across_wrapping_and_block_prefixes() {
        let body =
            "before &amp; [full **bold _italic_** `code` &amp; after][ ref ] [ref][] [ref] plain";
        for prefix in ["", "- ", "> "] {
            let source =
                format!("{prefix}{body}\n\n[REF]: https://example.com/reference \"Title\"\n");
            for width in [290.0, 900.0] {
                assert!(
                    assert_link_glyph_hits(&source, width, |_| "https://example.com/reference")
                        > 20
                );
            }
        }
    }

    #[test]
    fn every_nested_html_link_glyph_resolves_after_entities_and_breaks() {
        let body = "before &amp; &#x1F600; <a href=\"https://example.com/html\">plain <strong>bold <em>italic</em></strong> <code>code</code> &amp; after<br>second</a> plain";
        for prefix in ["", "- ", "> "] {
            let source = format!("{prefix}{body}");
            for width in [290.0, 900.0] {
                assert!(
                    assert_link_glyph_hits(&source, width, |_| "https://example.com/html") > 25
                );
            }
        }
    }

    #[test]
    fn adjacent_link_glyphs_keep_their_own_targets_to_their_right_edges() {
        let source = "[LEFT](https://example.com/left)[RIGHT](https://example.com/right) plain";
        assert_eq!(
            assert_link_glyph_hits(source, 900.0, |glyph| if glyph < 4 {
                "https://example.com/left"
            } else {
                "https://example.com/right"
            }),
            9
        );
    }

    #[test]
    fn shaped_link_glyph_hits_follow_clusters_in_both_text_directions() {
        use crate::ui::measurement::{self, Backend, Cluster, Shape};
        use crate::ui::text::Emphasis;
        use std::rc::Rc;

        struct FixedShapes;
        impl Backend for FixedShapes {
            fn shape(&self, value: &str, _: TextStyle, _: Emphasis) -> Option<Rc<Shape>> {
                let count = value.chars().count();
                let rtl = value
                    .chars()
                    .any(|ch| ('\u{0590}'..='\u{05ff}').contains(&ch));
                let clusters = value
                    .char_indices()
                    .enumerate()
                    .map(|(index, (start, ch))| {
                        let leading = if rtl { count - index } else { index } as f32 * 10.0;
                        let trailing = if rtl { leading - 10.0 } else { leading + 10.0 };
                        Cluster {
                            start,
                            end: start + ch.len_utf8(),
                            leading,
                            trailing,
                            advance: 10.0,
                        }
                    })
                    .collect();
                Some(Rc::new(Shape {
                    width: count as f32 * 10.0,
                    clusters,
                }))
            }
        }

        let backend: Rc<dyn Backend> = Rc::new(FixedShapes);
        measurement::register(backend.clone());
        assert_eq!(
            assert_link_glyph_hits("[LEFT](https://example.com/shaped) plain", 900.0, |_| {
                "https://example.com/shaped"
            }),
            4
        );
        assert_eq!(
            assert_link_glyph_hits("[אב](https://example.com/rtl) plain", 900.0, |_| {
                "https://example.com/rtl"
            }),
            2
        );
    }

    #[test]
    fn rendered_image_selects_only_on_the_image_and_right_gutter_places_caret_after_it() {
        let source = "<img src=\"photo.png\" alt=\"photo\" width=\"40%\">\nfollowing";
        let area = Rect::new(0.0, 0.0, 800.0, 500.0);
        let mut pane = DocPane::default();
        let mut buffer = TextBuffer::new(source);
        pane.ensure(area, None, Some(source), Some(0));
        let image = pane
            .live
            .parsed
            .blocks
            .iter()
            .find(|block| matches!(block.block, document::Block::Image { .. }))
            .unwrap();
        let start = image.start;
        let source_end = image.end;
        let end = after_line_break(source, source_end);
        let rect = pane.image_rect(area, 0.0, start).unwrap();

        pane.click(
            area,
            &mut buffer,
            0.0,
            rect.left + 4.0,
            rect.top + 4.0,
            false,
        );
        assert_eq!(buffer.selection(), (start, end));

        buffer.set_cursor(start, false);
        pane.click(
            area,
            &mut buffer,
            0.0,
            rect.right + 24.0,
            rect.top + rect.height() / 2.0,
            false,
        );
        assert!(!buffer.has_selection());
        assert_eq!(buffer.cursor(), source_end);
        assert_eq!(
            buffer.text(),
            source,
            "clicking must not rewrite the source"
        );
    }

    #[test]
    fn selected_image_escape_collapses_and_enter_adds_a_paragraph_below() {
        let source = "<img src=\"photo.png\" alt=\"photo\" width=\"40%\">\nfollowing";
        let area = Rect::new(0.0, 0.0, 800.0, 500.0);
        let mut pane = DocPane::default();
        let mut buffer = TextBuffer::new(source);
        pane.ensure(area, None, Some(source), Some(0));
        let image = pane
            .live
            .parsed
            .blocks
            .iter()
            .find(|block| matches!(block.block, document::Block::Image { .. }))
            .unwrap();
        let start = image.start;
        let end = after_line_break(source, image.end);
        buffer.set_cursor(start, false);
        buffer.set_cursor(end, true);

        let escaped = pane.handle_key(&mut buffer, VK_ESCAPE.0, false, false);
        assert!(escaped.handled);
        assert!(!escaped.text_changed);
        assert!(!buffer.has_selection());
        assert_eq!(buffer.text(), source);

        buffer.set_cursor(start, false);
        buffer.set_cursor(end, true);
        let entered = pane.handle_key(&mut buffer, VK_RETURN.0, false, false);
        assert!(entered.handled && entered.text_changed);
        assert_eq!(
            buffer.text(),
            source.replacen("\nfollowing", "\n\nfollowing", 1)
        );
        assert_eq!(buffer.cursor(), end);
    }

    #[test]
    fn callout_disclosure_click_toggles_only_the_fold_marker_and_undo_restores_it() {
        let source = "> [!warning]- 标题🙂\r\n> 正文\r\n后文";
        let area = Rect::new(0.0, 0.0, 800.0, 500.0);
        let mut pane = DocPane::default();
        let mut buffer = TextBuffer::new(source);
        pane.ensure(area, None, Some(source), Some(0));
        assert!(!pane.live.layout.lines.iter().any(|line| line.block == 1));
        let header = &pane.live.layout.lines[0];
        let x = crate::ui::editor_preferences::current().padding_left + header.x - 9.0;
        let y = header.y + header.height * 0.5;
        let at = pane.callout_fold_at(area, 0.0, x, y).unwrap();
        assert_eq!(&source[at..at + 1], "-");
        assert_eq!(buffer.text(), source);
        pane.click(area, &mut buffer, 0.0, x, y, false);
        assert_eq!(buffer.text(), source.replacen("]-", "]+", 1));
        pane.ensure(area, None, Some(buffer.text()), Some(buffer.cursor()));
        assert!(pane.live.layout.lines.iter().any(|line| line.block == 1));
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
        pane.ensure(area, None, Some(buffer.text()), Some(buffer.cursor()));
        assert!(!pane.live.layout.lines.iter().any(|line| line.block == 1));
    }
}

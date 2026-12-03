//! 处理 AI Markdown 内容中的文本选择、命中检测和链接交互。
use super::*;

impl Layout {
    /// 按绘制顺序返回可见文本与公式片段。这里始终从与 `paint_scrolled` 相同的
    /// 布局记录派生，保证 Markdown 换行、加样式、公式块或代码/表格区域
    /// 横向滚动时，拖拽选区不会跟着漂移。
    pub fn selectable_text(&self, offsets: Option<&Offsets>) -> Vec<SelectableText> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(item_index, item)| {
                let offset = self
                    .scroll_regions
                    .iter()
                    .find(|region| region.items.contains(&item_index))
                    .map(|region| region.offset(offsets))
                    .unwrap_or(0.0);
                match item {
                    Item::Text {
                        rect,
                        run,
                        style,
                        break_before,
                        ..
                    } => {
                        if run.text.is_empty() {
                            return None;
                        }
                        Some(SelectableText {
                            rect: Rect::new(
                                rect.left - offset,
                                rect.top,
                                rect.right - offset,
                                rect.bottom,
                            ),
                            text: run.text.clone(),
                            style: *style,
                            emphasis: run.emphasis,
                            break_before: *break_before,
                        })
                    }
                    Item::Math {
                        rect,
                        tex,
                        size,
                        display,
                        break_before,
                        ..
                    } => {
                        let trimmed = tex.trim();
                        if trimmed.is_empty() {
                            return None;
                        }
                        let standalone = (*size - 15.0 * 1.08).abs() < (*size - 14.0 * 1.08).abs();
                        Some(SelectableText {
                            rect: Rect::new(
                                rect.left - offset,
                                rect.top,
                                rect.right - offset,
                                rect.bottom,
                            ),
                            text: if *display {
                                format!("$$\n{trimmed}\n$$")
                            } else {
                                format!("${trimmed}$")
                            },
                            style: TextStyle::Ai {
                                kind: 0,
                                standalone,
                            },
                            emphasis: Emphasis::Math,
                            break_before: *break_before,
                        })
                    }
                    _ => None,
                }
            })
            .collect()
    }

    /// 命中一个可见文本或公式片段，返回最近的 UTF-8 光标边界。
    /// 指针坐标是正文局部坐标，当前横向偏移由助手消息布局提供。
    pub fn text_point_at(&self, x: f32, y: f32, offsets: Option<&Offsets>) -> Option<TextPoint> {
        let fragments = self.selectable_text(offsets);
        if fragments.is_empty() {
            return None;
        }
        let in_line = fragments
            .iter()
            .enumerate()
            .filter(|(_, fragment)| y >= fragment.rect.top && y <= fragment.rect.bottom)
            .min_by(|(_, a), (_, b)| {
                horizontal_distance(a.rect, x).total_cmp(&horizontal_distance(b.rect, x))
            });
        let (index, fragment) = in_line.or_else(|| {
            fragments.iter().enumerate().min_by(|(_, a), (_, b)| {
                vertical_distance(a.rect, y)
                    .total_cmp(&vertical_distance(b.rect, y))
                    .then_with(|| {
                        horizontal_distance(a.rect, x).total_cmp(&horizontal_distance(b.rect, x))
                    })
            })
        })?;
        let offset = if fragment.emphasis.base() == Emphasis::Math {
            if x < (fragment.rect.left + fragment.rect.right) / 2.0 {
                0
            } else {
                fragment.text.len()
            }
        } else if x <= fragment.rect.left {
            0
        } else if x >= fragment.rect.right {
            fragment.text.len()
        } else {
            text::offset_at_x_with_emphasis(
                &fragment.text,
                fragment.style,
                fragment.emphasis,
                x - fragment.rect.left,
            )
        };
        Some(TextPoint {
            fragment: index,
            offset,
        })
    }

    /// 需要绘制在选区底下的矩形。相邻 run 的强调样式不同时，
    /// 同一行可能出现多个矩形。
    pub fn text_selection_rects(
        &self,
        first: TextPoint,
        last: TextPoint,
        offsets: Option<&Offsets>,
    ) -> Vec<Rect> {
        let fragments = self.selectable_text(offsets);
        if fragments.is_empty() {
            return Vec::new();
        }
        let (first, last) = if first <= last {
            (first, last)
        } else {
            (last, first)
        };
        if first.fragment >= fragments.len() || last.fragment >= fragments.len() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (index, fragment) in fragments.iter().enumerate() {
            if index < first.fragment || index > last.fragment {
                continue;
            }
            let from = if index == first.fragment {
                first.offset
            } else {
                0
            };
            let to = if index == last.fragment {
                last.offset
            } else {
                fragment.text.len()
            };
            let from = utf8_boundary(&fragment.text, from);
            let to = utf8_boundary(&fragment.text, to);
            if from >= to {
                continue;
            }
            let (left, right) = if fragment.emphasis.base() == Emphasis::Math {
                (
                    if from == 0 {
                        fragment.rect.left
                    } else {
                        fragment.rect.right
                    },
                    if to == 0 {
                        fragment.rect.left
                    } else {
                        fragment.rect.right
                    },
                )
            } else {
                (
                    fragment.rect.left
                        + text::caret_x_with_emphasis(
                            &fragment.text,
                            from,
                            fragment.style,
                            fragment.emphasis,
                        ),
                    fragment.rect.left
                        + text::caret_x_with_emphasis(
                            &fragment.text,
                            to,
                            fragment.style,
                            fragment.emphasis,
                        ),
                )
            };
            let rect = Rect::new(
                left.min(right),
                fragment.rect.top,
                left.max(right),
                fragment.rect.bottom,
            );
            if !rect.is_empty() {
                out.push(rect);
            }
        }
        out
    }

    /// 查找所有不区分大小写的关键词出现位置，并返回每次出现对应的正文局部高亮矩形列表。
    pub fn search_match_rects(&self, query: &str, offsets: Option<&Offsets>) -> Vec<Vec<Rect>> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let fragments = self.selectable_text(offsets);
        if fragments.is_empty() {
            return Vec::new();
        }
        let mut haystack_lower = String::new();
        let mut byte_to_start: Vec<TextPoint> = Vec::new();
        let mut byte_to_end: Vec<TextPoint> = Vec::new();

        for (frag_idx, frag) in fragments.iter().enumerate() {
            if frag_idx > 0 {
                let sep_char = match frag.break_before {
                    BreakBefore::None => None,
                    BreakBefore::SoftWrap { space } => space.then_some(' '),
                    BreakBefore::Tab | BreakBefore::Newline => Some('\n'),
                };
                if let Some(ch) = sep_char {
                    let sep = TextPoint {
                        fragment: frag_idx,
                        offset: 0,
                    };
                    haystack_lower.push(ch);
                    byte_to_start.push(sep);
                    byte_to_end.push(sep);
                }
            }
            for (char_byte_idx, ch) in frag.text.char_indices() {
                let char_end = char_byte_idx + ch.len_utf8();
                let start_pt = TextPoint {
                    fragment: frag_idx,
                    offset: char_byte_idx,
                };
                let end_pt = TextPoint {
                    fragment: frag_idx,
                    offset: char_end,
                };
                let lower: String = ch.to_lowercase().collect();
                for _ in 0..lower.len() {
                    byte_to_start.push(start_pt);
                    byte_to_end.push(end_pt);
                }
                haystack_lower.push_str(&lower);
            }
        }

        let mut matches = Vec::new();
        let mut from = 0;
        while from < haystack_lower.len() {
            let Some(rel) = haystack_lower[from..].find(&needle) else {
                break;
            };
            let start = from + rel;
            let end = start + needle.len();
            if end > 0 && end <= byte_to_end.len() && start < byte_to_start.len() {
                let first = byte_to_start[start];
                let last = byte_to_end[end - 1];
                let rects = self.text_selection_rects(first, last, offsets);
                if !rects.is_empty() {
                    matches.push(rects);
                }
            }
            from = end.max(start + 1);
            while from < haystack_lower.len() && !haystack_lower.is_char_boundary(from) {
                from += 1;
            }
        }
        matches
    }

    /// 提取拖拽选区对应的已渲染文本。仅在真实段落、列表项、代码块行与表格边界
    /// 插入分隔符，因视口宽度产生的自动软换行不会变成硬换行。
    pub fn selected_text(
        &self,
        first: TextPoint,
        last: TextPoint,
        offsets: Option<&Offsets>,
    ) -> String {
        let fragments = self.selectable_text(offsets);
        if fragments.is_empty() {
            return String::new();
        }
        let (first, last) = if first <= last {
            (first, last)
        } else {
            (last, first)
        };
        if first.fragment >= fragments.len() || last.fragment >= fragments.len() {
            return String::new();
        }
        let mut output = String::new();
        for (index, fragment) in fragments.iter().enumerate() {
            if index < first.fragment || index > last.fragment {
                continue;
            }
            let from = utf8_boundary(
                &fragment.text,
                if index == first.fragment {
                    first.offset
                } else {
                    0
                },
            );
            let to = utf8_boundary(
                &fragment.text,
                if index == last.fragment {
                    last.offset
                } else {
                    fragment.text.len()
                },
            );
            if from >= to {
                continue;
            }
            let slice = &fragment.text[from..to];
            if !output.is_empty() {
                match fragment.break_before {
                    BreakBefore::None => {}
                    BreakBefore::SoftWrap { space } => {
                        if space && !output.ends_with(' ') && !slice.starts_with(' ') {
                            output.push(' ');
                        }
                    }
                    BreakBefore::Tab => output.push('\t'),
                    BreakBefore::Newline => output.push('\n'),
                }
            }
            output.push_str(slice);
        }
        output
    }

    pub(super) fn target_contains(
        &self,
        a: &CopyTarget,
        x: f32,
        y: f32,
        offsets: Option<&Offsets>,
        area: bool,
    ) -> bool {
        if let Some(region) = a.scroll.and_then(|i| self.scroll_regions.get(i)) {
            if !region.viewport.contains(x, y) {
                return false;
            }
            if area && matches!(a.payload.kind, CopyKind::Table | CopyKind::Code) {
                return true;
            }
            return a.hit.contains(x + region.offset(offsets), y);
        }
        if area {
            a.area.contains(x, y)
        } else {
            a.hit.contains(x, y)
        }
    }
    pub fn content_at(
        &self,
        x: f32,
        y: f32,
        offsets: Option<&Offsets>,
        hover: bool,
    ) -> Option<usize> {
        if let Some((i, _, _)) = self
            .copy_targets()
            .rev()
            .find(|(i, _, _)| self.target_contains(&self.actions[*i], x, y, offsets, false))
        {
            return Some(i);
        }
        if hover {
            self.actions
                .iter()
                .enumerate()
                .rev()
                .find(|(_, a)| self.target_contains(a, x, y, offsets, true))
                .map(|(i, _)| i)
        } else {
            None
        }
    }
    pub fn link_at(&self, x: f32, y: f32, offsets: Option<&Offsets>) -> Option<String> {
        self.link_region(x, y, offsets).map(|(target, _)| target)
    }
    pub fn link_region(&self, x: f32, y: f32, offsets: Option<&Offsets>) -> Option<(String, Rect)> {
        self.links.iter().rev().find_map(|link| {
            if !self.page_visible(link.page, offsets) {
                return None;
            }
            if let Some(region) = link.scroll.and_then(|index| self.scroll_regions.get(index)) {
                if region.viewport.contains(x, y)
                    && link.hit.contains(x + region.offset(offsets), y)
                {
                    let offset = region.offset(offsets);
                    return Some((
                        link.target.clone(),
                        Rect::new(
                            (link.hit.left - offset).max(region.viewport.left),
                            link.hit.top.max(region.viewport.top),
                            (link.hit.right - offset).min(region.viewport.right),
                            link.hit.bottom.min(region.viewport.bottom),
                        ),
                    ));
                }
                return None;
            }
            link.hit
                .contains(x, y)
                .then(|| (link.target.clone(), link.hit))
        })
    }
    #[cfg(test)]
    pub fn hover_at(&self, x: f32, y: f32) -> Option<usize> {
        self.content_at(x, y, None, true)
    }
    #[cfg(test)]
    pub fn hit_at(&self, x: f32, y: f32) -> Option<usize> {
        self.content_at(x, y, None, false)
    }
    pub fn copy_payload(&self, index: usize) -> Option<&CopyPayload> {
        self.actions.get(index).map(|a| &a.payload)
    }
    pub fn copy_targets(&self) -> impl DoubleEndedIterator<Item = (usize, Rect, CopyKind)> + '_ {
        self.actions
            .iter()
            .enumerate()
            .map(|(i, a)| (i, a.hit, a.payload.kind))
    }
    #[cfg(test)]
    pub fn paint(&self, list: &mut DrawList, origin: (f32, f32), clip: Rect, p: &Palette) {
        self.paint_with_hover(list, origin, clip, p, None)
    }
    #[cfg(test)]
    pub fn paint_with_hover(
        &self,
        list: &mut DrawList,
        origin: (f32, f32),
        clip: Rect,
        p: &Palette,
        hover: Option<usize>,
    ) {
        self.paint_interactive(list, origin, clip, p, hover, false)
    }
    #[cfg(test)]
    pub fn paint_interactive(
        &self,
        list: &mut DrawList,
        origin: (f32, f32),
        clip: Rect,
        p: &Palette,
        hover: Option<usize>,
        hot: bool,
    ) {
        self.paint_scrolled(list, origin, clip, p, hover, hot, None, None)
    }
    pub fn paint_scrolled(
        &self,
        list: &mut DrawList,
        origin: (f32, f32),
        clip: Rect,
        p: &Palette,
        hover: Option<usize>,
        hot: bool,
        offsets: Option<&Offsets>,
        hover_region: Option<ScrollId>,
    ) {
        self.paint_scrolled_with_embeds(
            list,
            origin,
            clip,
            p,
            hover,
            hot,
            offsets,
            hover_region,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint_scrolled_with_embeds(
        &self,
        list: &mut DrawList,
        origin: (f32, f32),
        clip: Rect,
        p: &Palette,
        hover: Option<usize>,
        hot: bool,
        offsets: Option<&Offsets>,
        hover_region: Option<ScrollId>,
        embed_active: Option<&dyn Fn(usize) -> bool>,
    ) {
        list.push_clip(clip);
        // Keep AI code cards aligned with the editor's code style and custom colors.
        let (code_background, code_header, code_border, code_foreground) =
            crate::ui::document::code_card_colors(p);
        let code_dark = theme::luminance(code_background) < 0.5;
        let moved = |r: Rect| {
            Rect::new(
                r.left + origin.0,
                r.top + origin.1,
                r.right + origin.0,
                r.bottom + origin.1,
            )
        };
        let mut region_cursor = 0;
        for (item_index, item) in self.items.iter().enumerate() {
            while self
                .scroll_regions
                .get(region_cursor)
                .is_some_and(|r| r.items.end <= item_index)
            {
                region_cursor += 1;
            }
            let region = self
                .scroll_regions
                .get(region_cursor)
                .filter(|r| r.items.contains(&item_index));
            if let Some(region) = region.filter(|r| r.items.start == item_index) {
                list.push_clip(moved(region.viewport));
            }
            let offset = region.map_or(0.0, |r| r.offset(offsets));
            let shifted = |r: Rect| Rect::new(r.left - offset, r.top, r.right - offset, r.bottom);
            let moved = |r: Rect| moved(shifted(r));
            match item {
                Item::Text {
                    rect,
                    run,
                    style,
                    tone,
                    syntax,
                    ..
                } => {
                    let mut r = moved(*rect);
                    if r.bottom < clip.top
                        || r.top > clip.bottom
                        || (run.emphasis.base() == Emphasis::Math && !list.rect_visible(r))
                    {
                        if region.is_some_and(|r| r.items.end == item_index + 1) {
                            list.pop_clip();
                        }
                        continue;
                    }
                    let link = run.emphasis.is_link();
                    let color = if let Some(token) = syntax {
                        highlight::color(*token, code_dark)
                    } else if link {
                        match run.emphasis {
                            Emphasis::Styled {
                                fg: Some(color), ..
                            } => color,
                            _ => p.accent_text(),
                        }
                    } else {
                        match tone {
                            Tone::Code => code_foreground,
                            Tone::Muted => p.muted,
                            _ => p.foreground,
                        }
                    };
                    if run.emphasis.base() == Emphasis::Code {
                        let font = style.font_size() * 0.9;
                        let cy = (r.top + r.bottom) / 2.0;
                        list.rounded_rect(
                            Rect::new(r.left, cy - font * 0.65, r.right, cy + font * 0.65),
                            4.0,
                            theme::mix(p.accent, p.area_assistant_default, 0.1),
                        );
                        let padding = text::inline_code_padding(*style, run.emphasis);
                        r.left += padding;
                        r.right -= padding;
                    }
                    if run.emphasis.base() == Emphasis::Math
                        && hover
                            .and_then(|i| self.actions.get(i))
                            .is_some_and(|a| a.payload.kind == CopyKind::Formula && a.hit == *rect)
                    {
                        list.rounded_rect_alpha(r, 4.0, p.accent, 0.12);
                    }
                    list.text_run(
                        r,
                        run.text.clone(),
                        *style,
                        color,
                        Align::Leading,
                        run.emphasis,
                    );
                }
                Item::CodeBox(r) => {
                    let r = moved(*r);
                    if crate::ui::settings_values::boolean("background.enabled", false) {
                        list.rect_alpha(
                            r,
                            code_background,
                            if theme::is_dark(p) { 0.5 } else { 0.6 },
                        );
                    } else {
                        list.rect(r, code_background);
                    }
                    list.rounded_border(r, 0.0, code_border);
                }
                Item::CodeHeader { rect, language } => {
                    let r = moved(*rect);
                    list.rect(r, code_header);
                    let available = (r.width() - 86.0).max(1.0);
                    list.text_aligned(
                        Rect::new(r.left + 12.0, r.top, r.left + 12.0 + available, r.bottom),
                        text::ellipsize(language, TextStyle::Small, available),
                        TextStyle::Small,
                        code_foreground,
                        Align::Leading,
                    );
                }
                Item::ParagraphCard(r) => {
                    let r = moved(*r);
                    list.rect_alpha(r, p.accent, 0.05);
                    list.rect(Rect::new(r.left, r.top, r.left + 3.0, r.bottom), p.accent);
                }
                Item::QuoteBar(r) => list.rect(moved(*r), p.border),
                Item::Checkbox(r, checked) => list.checkbox(moved(*r), *checked, p),
                Item::Rule(r) => list.rect(moved(*r), p.border),
                Item::Cell(r, header) => {
                    let r = moved(*r);
                    if *header {
                        list.rect(r, p.surface);
                    }
                    list.rounded_border(r, 0.0, p.border);
                }
                Item::Math {
                    rect,
                    tex,
                    size,
                    wrap,
                    ..
                } => {
                    let r = moved(*rect);
                    if list.rect_visible(r) {
                        if hover
                            .and_then(|i| self.actions.get(i))
                            .is_some_and(|a| a.payload.kind == CopyKind::Formula && a.hit == *rect)
                        {
                            list.rounded_rect_alpha(moved(*rect), 4.0, p.accent, 0.12);
                        }
                        list.math_wrapped(r, tex, *size, p.foreground, *wrap)
                    }
                }
                Item::PushClip(r) => list.push_clip(moved(*r)),
                Item::PopClip => list.pop_clip(),
                Item::ObjectCard { .. }
                | Item::ListFrame(_)
                | Item::Pager { .. }
                | Item::Picture { .. }
                | Item::EmbedCard { .. } => {
                    rich::paint_item(self, list, item, &moved, p, offsets, embed_active)
                }
            }
            if region.is_some_and(|r| r.items.end == item_index + 1) {
                list.pop_clip();
            }
        }
        if let Some(target) = hover.and_then(|i| self.actions.get(i)) {
            match target.payload.kind {
                CopyKind::Formula => {}
                CopyKind::Table | CopyKind::Code => {
                    let region = target.scroll.and_then(|i| self.scroll_regions.get(i));
                    if let Some(region) = region {
                        list.push_clip(moved(region.viewport));
                    }
                    let offset = region.map_or(0.0, |r| r.offset(offsets));
                    let r = moved(Rect::new(
                        target.hit.left - offset,
                        target.hit.top,
                        target.hit.right - offset,
                        target.hit.bottom,
                    ));
                    list.rounded_rect(
                        r,
                        theme::RADIUS_SMALL,
                        if hot { p.surface_muted } else { p.surface },
                    );
                    list.rounded_border(r, theme::RADIUS_SMALL, p.border);
                    let label = mochi_i18n::text(if target.payload.kind == CopyKind::Code {
                        "surfaces.markdown.copy_code"
                    } else {
                        "surfaces.markdown.copy_table"
                    });
                    let color = p.foreground;
                    if target.payload.kind == CopyKind::Code {
                        list.icon_centered(
                            Rect::new(r.left + 5.0, r.top, r.left + 21.0, r.bottom),
                            Icon::COPY,
                            13.0,
                            color,
                        );
                        list.text_aligned(
                            Rect::new(r.left + 21.0, r.top, r.right - 4.0, r.bottom),
                            label,
                            TextStyle::Small,
                            color,
                            Align::Center,
                        );
                    } else {
                        list.text_aligned(r, label, TextStyle::Small, color, Align::Center);
                    }
                    if region.is_some() {
                        list.pop_clip();
                    }
                }
            }
        }
        for region in &self.scroll_regions {
            let hovered = hover_region == Some(region.id);
            let track = moved(region.track);
            let bar_track = Rect::new(
                track.left + 2.0,
                track.top + 2.0,
                track.right - 2.0,
                track.bottom - 2.0,
            );
            if hovered && !bar_track.is_empty() {
                list.rounded_rect(
                    bar_track,
                    2.0,
                    theme::mix(p.surface_muted, p.area_assistant_default, 0.65),
                );
            }
            let r = moved(region.thumb(region.offset(offsets)));
            let bar_thumb = Rect::new(r.left + 2.0, r.top + 2.0, r.right - 2.0, r.bottom - 2.0);
            if !bar_thumb.is_empty() {
                list.rounded_rect(
                    bar_thumb,
                    2.0,
                    if hovered {
                        theme::mix(p.muted, p.foreground, 0.35)
                    } else {
                        theme::mix(p.border, p.muted, 0.35)
                    },
                );
            }
        }
        list.pop_clip();
    }
}

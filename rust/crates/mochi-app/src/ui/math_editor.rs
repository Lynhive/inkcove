//! 公式对话框的几何信息和预览，共用文档的原生渲染器。
use super::{
    draw::{DrawList, TextStyle},
    layout::Rect,
    math_layout,
    theme::Palette,
    widgets::TextField,
};
use std::ops::Range;

/// Keep the source range separate from the rendered, atomic math run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Formula {
    pub range: Range<usize>,
    pub body: Range<usize>,
    pub display: bool,
}

pub fn formula(source: &str, range: Range<usize>, display: bool) -> Option<Formula> {
    let raw = source.get(range.clone())?;
    let (open, close) = if display {
        let trimmed = raw.trim();
        if trimmed.starts_with("$$") && trimmed.ends_with("$$") {
            ("$$", "$$")
        } else if trimmed.starts_with("\\[") && trimmed.ends_with("\\]") {
            ("\\[", "\\]")
        } else {
            return None;
        }
    } else {
        if !raw.starts_with('$') || raw.starts_with("$$") || !raw.ends_with('$') {
            return None;
        }
        ("$", "$")
    };
    let leading = if display {
        raw.len() - raw.trim_start().len()
    } else {
        0
    };
    let trailing = if display {
        raw.len() - raw.trim_end().len()
    } else {
        0
    };
    let mut start = range.start + leading + open.len();
    let mut end = range.end - trailing - close.len();
    if start > end {
        return None;
    }
    if display {
        if let Some(newline) = source[start..end].find('\n') {
            if source[start..start + newline].trim().is_empty() {
                start += newline + 1;
            }
        }
        if let Some(newline) = source[start..end].rfind('\n') {
            if source[start + newline + 1..end].trim().is_empty() {
                end = start + newline;
                if source[..end].ends_with('\r') {
                    end -= 1;
                }
            }
        }
    }
    Some(Formula {
        range,
        body: start..end,
        display,
    })
}

pub fn encode_body(value: &str, display: bool, newline: &str) -> String {
    let normalized = value.replace("\r\n", "\n").replace('\r', "\n");
    if display {
        normalized.replace('\n', newline)
    } else {
        let flattened = normalized.replace('\n', " ");
        let mut result = String::new();
        let mut backslashes = 0;
        for ch in flattened.trim().chars() {
            if ch == '$' && backslashes % 2 == 0 {
                result.push('\\');
            }
            result.push(ch);
            backslashes = if ch == '\\' { backslashes + 1 } else { 0 };
        }
        result
    }
}

/// Commit the TeX body while preserving delimiters and their line breaks.
pub fn replace(buffer: &mut super::editor::TextBuffer, target: &Formula, value: &str) -> bool {
    let newline = if buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let body = encode_body(value, target.display, newline);
    let (range, replacement) = if body.trim().is_empty() {
        (target.range.clone(), String::new())
    } else {
        (target.body.clone(), body)
    };
    let end = target
        .range
        .end
        .saturating_add_signed(replacement.len() as isize - range.len() as isize);
    let changed = buffer.text().get(range.clone()) != Some(replacement.as_str());
    if changed {
        buffer.replace_range_select(range, &replacement, 0..0);
    }
    buffer.set_cursor(end.min(buffer.text().len()), false);
    changed
}

/// Prose gets inline math; an empty line or multiline selection gets a block.
pub fn insert(buffer: &mut super::editor::TextBuffer) -> Option<Formula> {
    let (a, b) = buffer.selection();
    let parsed = super::document::parse_ranged(buffer.text());
    if parsed.blocks.iter().any(|rb| {
        matches!(rb.block, super::document::Block::Code { .. }) && rb.start < a && b < rb.end
    }) {
        return None;
    }
    for rb in &parsed.blocks {
        if b < rb.start || a > rb.end {
            continue;
        }
        let candidates = if matches!(rb.block, super::document::Block::Math(_)) {
            vec![(rb.start..rb.end, true)]
        } else if matches!(
            rb.block,
            super::document::Block::Paragraph(_)
                | super::document::Block::Heading { .. }
                | super::document::Block::ListItem { .. }
                | super::document::Block::Quote { .. }
                | super::document::Block::Callout { .. }
                | super::document::Block::Aligned { .. }
        ) {
            let body = super::rich::body_range(rb, buffer.text());
            super::text::parse_inline_spans(&buffer.text()[body.clone()])
                .into_iter()
                .filter(|span| span.run.emphasis.base() == super::text::Emphasis::Math)
                .map(|span| (body.start + span.start..body.start + span.end, false))
                .collect()
        } else {
            Vec::new()
        };
        for (range, display) in candidates {
            if range.start <= a && b <= range.end && (a < b || (range.start < a && a < range.end)) {
                return formula(buffer.text(), range, display);
            }
        }
    }
    let source = buffer.text();
    let line_start = source[..a].rfind('\n').map_or(0, |i| i + 1);
    let line_end = source[b..].find('\n').map_or(source.len(), |i| b + i);
    let selected = buffer.selected_text();
    let display = selected.contains(['\r', '\n'])
        || (selected.trim().is_empty() && source[line_start..line_end].trim().is_empty());
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let content = if selected.trim().is_empty() {
        "x"
    } else {
        selected.trim()
    };
    let content = encode_body(content, display, newline);
    let (markdown, prefix) = if display {
        let before = if source[line_start..a].trim().is_empty() {
            ""
        } else {
            newline
        };
        let after = if source[b..line_end].trim().is_empty() {
            ""
        } else {
            newline
        };
        (
            format!("{before}$${newline}{content}{newline}$${after}"),
            before.len(),
        )
    } else {
        (format!("${content}$"), 0)
    };
    super::rich::insert(buffer, &markdown);
    let start = buffer.cursor().checked_sub(markdown.len())? + prefix;
    let length = if display {
        4 + newline.len() * 2 + content.len()
    } else {
        2 + content.len()
    };
    let range = if display {
        let parsed = super::document::parse_ranged(buffer.text());
        let rb = parsed.blocks.iter().find(|rb| {
            matches!(rb.block, super::document::Block::Math(_))
                && rb.start <= start
                && start + length <= rb.end
        })?;
        rb.start..rb.end
    } else {
        start..start + length
    };
    formula(buffer.text(), range, display)
}

pub struct Layout {
    pub dialog: Rect,
    pub title: Rect,
    pub editor: Rect,
    pub preview: Rect,
    pub close: Rect,
    pub footer: f32,
}

pub fn layout(viewport: Rect) -> Layout {
    let width = (viewport.width() - 40.0).clamp(280.0, 1040.0);
    let height = (viewport.height() - 48.0).clamp(300.0, 580.0);
    let dialog = Rect::from_size(
        (viewport.left + (viewport.width() - width) / 2.0).round(),
        (viewport.top + (viewport.height() - height) / 2.0).round(),
        width,
        height,
    );
    let title = Rect::from_size(
        dialog.left + 24.0,
        dialog.top + 24.0,
        width - 80.0,
        TextStyle::Large.line_height().max(28.0),
    );
    let footer = dialog.bottom - 60.0;
    let content = Rect::new(
        dialog.left + 24.0,
        dialog.top + 120.0,
        dialog.right - 24.0,
        footer - 32.0,
    );
    let (editor, preview) = if width >= 700.0 {
        let mid = (content.left + content.right) / 2.0;
        (
            Rect::new(content.left, content.top, mid - 10.0, content.bottom),
            Rect::new(mid + 10.0, content.top, content.right, content.bottom),
        )
    } else {
        let mid = (content.top + content.bottom) / 2.0;
        (
            Rect::new(content.left, content.top, content.right, mid - 20.0),
            Rect::new(content.left, mid + 20.0, content.right, content.bottom),
        )
    };
    Layout {
        dialog,
        title,
        editor,
        preview,
        footer,
        close: Rect::from_size(dialog.right - 40.0, dialog.top + 16.0, 24.0, 24.0),
    }
}

pub fn paint(list: &mut DrawList, viewport: Rect, field: &mut TextField, p: &Palette) {
    let layout = layout(viewport);
    for (rect, key) in [
        (layout.editor, "ui.math_editor.label.source"),
        (layout.preview, "ui.math_editor.label.preview"),
    ] {
        list.text(
            Rect::new(rect.left, rect.top - 26.0, rect.right, rect.top - 6.0),
            mochi_i18n::text(key),
            TextStyle::Label,
            p.muted,
        );
    }
    field.paint_multiline(list, layout.editor, true, p);
    let preview = layout.preview;
    list.rounded_rect(preview, 6.0, p.background);
    list.rounded_border(preview, 6.0, p.border);
    let inner = Rect::new(
        preview.left + 16.0,
        preview.top + 16.0,
        preview.right - 16.0,
        preview.bottom - 16.0,
    );
    list.push_clip(inner);
    let tex = field.text().trim();
    if tex.is_empty() {
        list.text(
            inner,
            mochi_i18n::text("ui.math_editor.preview.empty"),
            TextStyle::Label,
            p.muted,
        );
    } else if let Some((width, height)) = math_layout::size_wrapped(tex, 22.0, inner.width()) {
        let scale = (inner.height() / height.max(1.0))
            .min(inner.width() / width.max(1.0))
            .min(1.0);
        let rect = Rect::from_size(
            inner.left + (inner.width() - width * scale) / 2.0,
            inner.top + (inner.height() - height * scale) / 2.0,
            width * scale,
            height * scale,
        );
        list.math_wrapped(rect, tex, 22.0 * scale, p.foreground, inner.width() * scale);
    } else {
        list.text(
            inner,
            mochi_i18n::text("ui.math_editor.preview.render_error"),
            TextStyle::Label,
            p.danger,
        );
    }
    list.pop_clip();
    list.text(
        Rect::new(
            layout.editor.left,
            layout.footer + 8.0,
            layout.dialog.right - 180.0,
            layout.footer + 28.0,
        ),
        mochi_i18n::text("ui.math_editor.footer"),
        TextStyle::Caption,
        p.muted,
    );
}

const LIVE_PREVIEW_HEADER_H: f32 = 24.0;
const LIVE_PREVIEW_PAD_X: f32 = 14.0;
const LIVE_PREVIEW_PAD_Y: f32 = 10.0;

pub fn preview_card_height(raw_tex: &str, card_width: f32, display: bool) -> f32 {
    let inner_w = (card_width - LIVE_PREVIEW_PAD_X * 2.0).max(40.0);
    let font_size = if display { 20.0 } else { 17.0 };
    let tex = raw_tex.trim();
    let body_h = if tex.is_empty() {
        TextStyle::Label.line_height()
    } else if let Some((_, h)) = math_layout::size_wrapped(tex, font_size, inner_w) {
        h.clamp(24.0, 180.0)
    } else {
        TextStyle::Label.line_height()
    };
    LIVE_PREVIEW_HEADER_H + LIVE_PREVIEW_PAD_Y * 2.0 + body_h
}

/// 在原位公式源码输入框下方（或上方）绘制 Direct2D 实时公式渲染对照卡片。
pub fn paint_live_preview_card(
    list: &mut DrawList,
    rect: Rect,
    raw_tex: &str,
    display: bool,
    p: &Palette,
) {
    if rect.is_empty() {
        return;
    }
    list.rounded_rect(rect, 8.0, p.surface);
    list.rounded_border(rect, 8.0, p.border);

    let header = Rect::new(
        rect.left + LIVE_PREVIEW_PAD_X,
        rect.top + 6.0,
        rect.right - LIVE_PREVIEW_PAD_X,
        rect.top + LIVE_PREVIEW_HEADER_H,
    );
    list.text(
        header,
        mochi_i18n::text("ui.math_editor.label.preview"),
        TextStyle::Caption,
        p.muted,
    );
    let hint = if display {
        mochi_i18n::text("ui.math_editor.shortcut_hint")
    } else {
        "Enter 完成 · Esc 取消"
    };
    let hint_w = super::text::measure(hint, TextStyle::Caption);
    if header.width() > hint_w + 64.0 {
        list.text(
            Rect::new(
                header.right - hint_w - 2.0,
                header.top,
                header.right,
                header.bottom,
            ),
            hint,
            TextStyle::Caption,
            p.muted,
        );
    }

    let inner = Rect::new(
        rect.left + LIVE_PREVIEW_PAD_X,
        rect.top + LIVE_PREVIEW_HEADER_H + 4.0,
        rect.right - LIVE_PREVIEW_PAD_X,
        rect.bottom - LIVE_PREVIEW_PAD_Y,
    );
    if inner.is_empty() {
        return;
    }
    list.push_clip(inner);
    let tex = raw_tex.trim();
    let font_size = if display { 20.0 } else { 17.0 };
    if tex.is_empty() {
        list.text(
            inner,
            mochi_i18n::text("ui.math_editor.preview.empty"),
            TextStyle::Label,
            p.muted,
        );
    } else if let Some((width, height)) = math_layout::size_wrapped(tex, font_size, inner.width()) {
        let scale = (inner.height() / height.max(1.0))
            .min(inner.width() / width.max(1.0))
            .min(1.0);
        let x = if display {
            inner.left + (inner.width() - width * scale).max(0.0) / 2.0
        } else {
            inner.left
        };
        let math_rect = Rect::from_size(
            x,
            inner.top + (inner.height() - height * scale).max(0.0) / 2.0,
            width * scale,
            height * scale,
        );
        list.math_wrapped(
            math_rect,
            tex,
            font_size * scale,
            p.foreground,
            inner.width() * scale,
        );
    } else {
        list.text(
            inner,
            mochi_i18n::text("ui.math_editor.preview.render_error"),
            TextStyle::Label,
            p.danger,
        );
    }
    list.pop_clip();
}

#[cfg(test)]
mod source_tests {
    use super::*;
    use crate::ui::{
        document::{self, Block},
        editor::TextBuffer,
    };

    #[test]
    fn insertion_stays_inline_in_prose_and_selected_text() {
        for (source, selection, expected) in [
            ("前文后文", "前文".len().."前文".len(), "前文$x$后文"),
            ("前 a+b 后", "前 ".len().."前 a+b".len(), "前 $a+b$ 后"),
            ("a+b", 0..3, "$a+b$"),
            ("- 列表正文", "- ".len().."- ".len(), "- $x$列表正文"),
            ("**a+b**", 2..5, "$a+b$"),
        ] {
            let mut buffer = TextBuffer::new(source);
            buffer.set_cursor(selection.start, false);
            buffer.set_cursor(selection.end, true);
            let target = insert(&mut buffer).unwrap();
            assert!(!target.display, "{source}");
            assert_eq!(buffer.text(), expected);
            assert!(!buffer.text().contains('\n'));
            let parsed = document::parse_ranged(buffer.text());
            assert!(!parsed
                .blocks
                .iter()
                .any(|rb| matches!(rb.block, Block::Math(_))));
            assert!(crate::ui::text::parse_inline_spans(buffer.text())
                .iter()
                .any(|span| span.run.emphasis.base() == crate::ui::text::Emphasis::Math));
        }
    }

    #[test]
    fn empty_line_insertion_preserves_line_endings_and_neighbor_paragraphs() {
        for newline in ["\n", "\r\n"] {
            let source = format!("前{newline}{newline}后");
            let mut buffer = TextBuffer::new(&source);
            buffer.set_cursor("前".len() + newline.len(), false);
            let target = insert(&mut buffer).unwrap();
            assert!(target.display);
            assert_eq!(
                buffer.text(),
                format!("前{newline}$${newline}x{newline}$${newline}后")
            );
            assert_eq!(&buffer.text()[target.body], "x");
            assert!(buffer.undo());
            assert_eq!(buffer.text(), source);
        }
    }

    #[test]
    fn whitespace_only_line_uses_the_full_parsed_formula_range() {
        let mut buffer = TextBuffer::new("前\n  \n后");
        buffer.set_cursor("前\n ".len(), false);
        let target = insert(&mut buffer).unwrap();
        let parsed = document::parse_ranged(buffer.text());
        let rb = parsed
            .blocks
            .iter()
            .find(|rb| matches!(rb.block, Block::Math(_)))
            .unwrap();
        assert_eq!(target.range, rb.start..rb.end);
        assert_eq!(&buffer.text()[target.body], "x");
    }

    #[test]
    fn existing_formula_is_reused_but_code_is_not_math() {
        let source = "前 $a+b$ 后";
        let mut buffer = TextBuffer::new(source);
        let start = source.find('a').unwrap();
        buffer.set_cursor(start, false);
        buffer.set_cursor(start + 1, true);
        let target = insert(&mut buffer).unwrap();
        assert_eq!(buffer.text(), source);
        assert_eq!(&buffer.text()[target.range], "$a+b$");
        let code = "```tex\n$x$\n```";
        let mut buffer = TextBuffer::new(code);
        buffer.set_cursor(code.find('x').unwrap(), false);
        assert!(insert(&mut buffer).is_none());
        assert_eq!(buffer.text(), code);
    }

    #[test]
    fn replacing_a_math_body_preserves_fences_crlf_and_undo() {
        for (open, close) in [("$$", "$$"), ("\\[", "\\]")] {
            for newline in ["\n", "\r\n"] {
                let source = format!("前{newline}{open}{newline}a+b{newline}{close}{newline}后");
                let parsed = document::parse_ranged(&source);
                let rb = parsed
                    .blocks
                    .iter()
                    .find(|rb| matches!(rb.block, Block::Math(_)))
                    .unwrap();
                let target = formula(&source, rb.start..rb.end, true).unwrap();
                assert_eq!(&source[target.body.clone()], "a+b");
                let mut buffer = TextBuffer::new(&source);
                assert!(replace(&mut buffer, &target, "x\ny"));
                assert_eq!(
                    buffer.text(),
                    format!("前{newline}{open}{newline}x{newline}y{newline}{close}{newline}后")
                );
                assert!(!buffer.has_selection());
                assert_eq!(&buffer.text()[buffer.cursor()..], format!("{newline}后"));
                assert!(buffer.undo());
                assert_eq!(buffer.text(), source);
            }
        }
        let mut buffer = TextBuffer::new("$$a+b$$");
        let target = formula(buffer.text(), 0..buffer.text().len(), true).unwrap();
        replace(&mut buffer, &target, "y");
        assert_eq!(buffer.text(), "$$y$$");
    }

    #[test]
    fn inline_body_edits_keep_the_atom_and_leave_the_caret_after_it() {
        let mut buffer = TextBuffer::new("前 $x$ 后");
        let start = buffer.text().find('$').unwrap();
        let target = formula(buffer.text(), start..start + 3, false).unwrap();
        replace(&mut buffer, &target, "a\n+\\$b");
        assert_eq!(buffer.text(), "前 $a +\\$b$ 后");
        let spans = crate::ui::text::parse_inline_spans(buffer.text());
        let span = spans
            .iter()
            .find(|span| span.run.emphasis.base() == crate::ui::text::Emphasis::Math)
            .unwrap();
        assert_eq!(span.run.text, "a +\\$b");
        assert_eq!(buffer.cursor(), span.end);
        crate::ui::rich::insert(&mut buffer, "继续");
        assert_eq!(buffer.text(), "前 $a +\\$b$继续 后");
    }
}

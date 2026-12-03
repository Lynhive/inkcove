//! 可见词边界跳转与原子渲染块的键盘导航处理。
use super::{Block, LiveLayout};
use crate::ui::{document, editor::TextBuffer, editor_preferences};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WordKind {
    Whitespace,
    Word,
    Punctuation,
    Cjk,
    Atomic,
}

#[derive(Debug, Clone)]
struct NavUnit {
    source: Option<Range<usize>>,
    kind: WordKind,
}

impl NavUnit {
    fn visible(unit: crate::ui::rich::Unit<'_>) -> Self {
        let mut chars = unit.text.as_str().chars();
        let first = chars.next();
        let kind = match (first, chars.next()) {
            (Some(_), Some(_)) => WordKind::Atomic,
            (Some(ch), None) => word_kind(ch),
            (None, _) => WordKind::Atomic,
        };
        Self {
            source: Some(unit.source),
            kind,
        }
    }

    fn boundary() -> Self {
        Self {
            source: None,
            kind: WordKind::Whitespace,
        }
    }

    fn start(&self) -> Option<usize> {
        self.source.as_ref().map(|range| range.start)
    }

    fn end(&self) -> Option<usize> {
        self.source.as_ref().map(|range| range.end)
    }
}

/// Streams the visible mapping units around a caret and treats block boundaries
/// as whitespace. It maps only blocks reached by navigation, preserving the
/// editor's lazy inline mapping behavior for long documents.
struct VisibleUnits<'a> {
    layout: &'a LiveLayout,
    right: bool,
    next_block: Option<usize>,
    step_right: bool,
    current: Option<crate::ui::rich::UnitIter<'a>>,
    pending: Option<NavUnit>,
}

impl<'a> VisibleUnits<'a> {
    fn new(layout: &'a LiveLayout, at: usize, right: bool) -> Option<Self> {
        let block = layout.parsed.block_at(at)?;
        let mut current = layout.mapping(block).units.iter();
        let mut pending = None;
        if right {
            for unit in current.by_ref() {
                if unit.source.end > at {
                    pending = Some(NavUnit::visible(unit));
                    break;
                }
            }
        } else {
            while let Some(unit) = current.next_back() {
                if unit.source.start < at {
                    pending = Some(NavUnit::visible(unit));
                    break;
                }
            }
        }
        let next_block = if right {
            (block + 1 < layout.parsed.blocks.len()).then_some(block + 1)
        } else {
            block.checked_sub(1)
        };
        Some(Self {
            layout,
            right,
            next_block,
            step_right: right,
            current: Some(current),
            pending,
        })
    }
}

impl Iterator for VisibleUnits<'_> {
    type Item = NavUnit;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(unit) = self.pending.take() {
            return Some(unit);
        }
        if let Some(current) = &mut self.current {
            let unit = if self.right {
                current.next()
            } else {
                current.next_back()
            };
            if let Some(unit) = unit {
                return Some(NavUnit::visible(unit));
            }
            self.current = None;
        }

        let block = self.next_block.take()?;
        self.next_block = if self.step_right {
            (block + 1 < self.layout.parsed.blocks.len()).then_some(block + 1)
        } else {
            block.checked_sub(1)
        };
        self.current = Some(self.layout.mapping(block).units.iter());
        // A block break is visible spacing for navigation, while its
        // Markdown syntax remains absent from the stream.
        Some(NavUnit::boundary())
    }
}

impl LiveLayout {
    /// Move by visible words, keeping inline Markdown syntax out of the caret path.
    /// CJK characters are individual stops; runs of Latin letters, digits,
    /// underscores, whitespace, and punctuation move as groups.
    pub(crate) fn move_word(&self, buffer: &mut TextBuffer, right: bool, extend: bool) {
        if buffer.has_selection() && !extend {
            let (start, end) = buffer.selection();
            buffer.set_cursor(if right { end } else { start }, false);
            return;
        }

        let source = buffer.text();
        let at = buffer.cursor();
        let min = self.min_offset();
        if editor_preferences::current().live_line_source {
            let target = raw_word_target(source, min..source.len(), at, right);
            buffer.set_cursor(target.max(min), extend);
            return;
        }

        if let Some(block) = self.parsed.block_at(at) {
            let ranged = &self.parsed.blocks[block];
            if matches!(&ranged.block, Block::Code { .. }) {
                let body = crate::ui::rich::code_body(ranged, source);
                let in_body = if right {
                    at < body.end
                } else {
                    at > body.start
                };
                if in_body {
                    let target = raw_word_target(source, body, at, right);
                    buffer.set_cursor(target, extend);
                    return;
                }
            }
        }

        if let Some(target) = visible_word_target(self, at, right) {
            buffer.set_cursor(target.max(min), extend);
        } else if !right {
            // An empty or whitespace-only rendered region has no mapped word
            // unit. Ctrl+Left still needs a stable boundary, as it does in
            // source mode.
            buffer.set_cursor(min, extend);
        }
    }

    /// Enter after a whole selected image or divider without replacing its source.
    /// The insertion is a single newline edit so one Undo restores the original.
    pub(crate) fn enter_after_selected_atomic(&self, buffer: &mut TextBuffer) -> bool {
        let Some((block, _)) = selected_atomic_block(buffer, &self.parsed) else {
            return false;
        };
        crate::ui::rich::enter_after_block(buffer, block.end);
        true
    }

    /// Escape dismisses the active whole-block selection without changing mode.
    pub(crate) fn collapse_atomic_selection(&self, buffer: &mut TextBuffer) -> bool {
        if selected_atomic_block(buffer, &self.parsed).is_none() {
            return false;
        }
        buffer.set_cursor(buffer.cursor(), false);
        true
    }
}

fn selected_atomic_block<'a>(
    buffer: &TextBuffer,
    parsed: &'a document::Parsed,
) -> Option<(&'a document::RangedBlock, usize)> {
    if !buffer.has_selection() {
        return None;
    }
    let (start, end) = buffer.selection();
    let source = buffer.text();
    parsed.blocks.iter().find_map(|block| {
        if start != block.start
            || !matches!(
                block.block,
                Block::Image { .. } | Block::Interactive(_) | Block::Divider
            )
        {
            return None;
        }
        let after_line = if source
            .get(block.end..)
            .is_some_and(|tail| tail.starts_with("\r\n"))
        {
            block.end + 2
        } else if source
            .get(block.end..)
            .is_some_and(|tail| tail.starts_with('\n'))
        {
            block.end + 1
        } else {
            block.end
        };
        (end == block.end || end == after_line).then_some((block, after_line))
    })
}

fn visible_word_target(layout: &LiveLayout, at: usize, right: bool) -> Option<usize> {
    let mut units = VisibleUnits::new(layout, at, right)?;
    if right {
        let first = units.next()?;
        let run = (first.kind != WordKind::Whitespace).then_some(first.kind);
        let mut passed_run = run.is_none();
        let mut last_end = first.end();
        for unit in units {
            if let Some(end) = unit.end() {
                last_end = Some(end);
            }
            if !passed_run {
                if same_run(run.unwrap(), unit.kind) {
                    continue;
                }
                passed_run = true;
            }
            if unit.kind == WordKind::Whitespace {
                continue;
            }
            return unit.start();
        }
        last_end
    } else {
        let mut run = None;
        let mut run_start = None;
        let mut leading_whitespace_start = None;
        for unit in &mut units {
            if unit.kind == WordKind::Whitespace {
                if run.is_some() {
                    return run_start;
                }
                if let Some(start) = unit.start() {
                    leading_whitespace_start = Some(start);
                }
                continue;
            }
            match run {
                None => {
                    run = Some(unit.kind);
                    run_start = unit.start();
                }
                Some(kind) if same_run(kind, unit.kind) => {
                    run_start = unit.start();
                }
                Some(_) => return run_start,
            }
        }
        run_start.or(leading_whitespace_start)
    }
}

fn raw_word_target(source: &str, range: Range<usize>, at: usize, right: bool) -> usize {
    let at = at.clamp(range.start, range.end);
    if right {
        let mut run = None;
        let mut past_run = false;
        let mut last_end = at;
        for (relative, ch) in source[at..range.end].char_indices() {
            let start = at + relative;
            let end = start + ch.len_utf8();
            let kind = word_kind(ch);
            last_end = end;
            if let Some(previous) = run {
                if same_run(previous, kind) {
                    continue;
                }
                run = None;
                past_run = true;
            }
            if past_run {
                if kind == WordKind::Whitespace {
                    continue;
                }
                return start;
            }
            if kind == WordKind::Whitespace {
                // Starting in whitespace means the next word is the target;
                // whitespace after a word is skipped after that word ends.
                past_run = true;
            } else {
                run = Some(kind);
            }
        }
        last_end
    } else {
        let mut run = None;
        let mut run_start = None;
        for (relative, ch) in source[range.start..at].char_indices().rev() {
            let start = range.start + relative;
            let kind = word_kind(ch);
            if kind == WordKind::Whitespace {
                if run.is_some() {
                    return run_start.unwrap_or(start);
                }
                continue;
            }
            match run {
                None => {
                    run = Some(kind);
                    run_start = Some(start);
                }
                Some(previous) if same_run(previous, kind) => run_start = Some(start),
                Some(_) => return run_start.unwrap_or(start),
            }
        }
        run_start.unwrap_or(range.start)
    }
}

fn same_run(left: WordKind, right: WordKind) -> bool {
    left == right
        && matches!(
            left,
            WordKind::Word | WordKind::Punctuation | WordKind::Whitespace
        )
}

fn word_kind(ch: char) -> WordKind {
    if ch.is_whitespace() {
        WordKind::Whitespace
    } else if is_cjk(ch) {
        WordKind::Cjk
    } else if ch.is_alphanumeric() || ch == '_' {
        WordKind::Word
    } else {
        WordKind::Punctuation
    }
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x11ff
            | 0x2e80..=0x2fff
            | 0x3040..=0x30ff
            | 0x3100..=0x31ff
            | 0x3400..=0x4dbf
            | 0x4e00..=0x9fff
            | 0xac00..=0xd7af
            | 0xf900..=0xfaff
            | 0x20000..=0x2fa1f
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{document, editor_preferences, live};

    const WIDTH: f32 = 600.0;

    fn layout(source: &str) -> LiveLayout {
        live::layout(source, None, WIDTH, &|_| None)
    }

    #[test]
    fn visible_word_navigation_skips_markdown_syntax_and_extends_selection() {
        let source = "**Alpha**  beta! next";
        let alpha = source.find("Alpha").unwrap();
        let beta = source.find("beta").unwrap();
        let live = layout(source);
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(alpha + 2, false);
        live.move_word(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), beta);

        buffer.set_cursor(alpha + 2, false);
        live.move_word(&mut buffer, true, true);
        assert_eq!(buffer.selection(), (alpha + 2, beta));
    }

    #[test]
    fn punctuation_and_cjk_have_stable_word_stops() {
        let source = "one, two。中文 next";
        let live = layout(source);
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(source.find("one").unwrap(), false);
        live.move_word(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), source.find(',').unwrap());
        live.move_word(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), source.find("two").unwrap());
        live.move_word(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), source.find('。').unwrap());
        live.move_word(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), source.find("中").unwrap());
        live.move_word(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), source.find("文").unwrap());

        let whitespace = source.find(" two").unwrap();
        buffer.set_cursor(whitespace, false);
        live.move_word(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), source.find("two").unwrap());
    }

    #[test]
    fn rendered_ctrl_left_from_leading_or_only_whitespace_reaches_first_boundary() {
        for (source, cursor) in [("   word", 3), ("   ", 3)] {
            let live = layout(source);
            let mut buffer = TextBuffer::new(source);
            buffer.set_cursor(cursor, false);
            live.move_word(&mut buffer, false, false);
            assert_eq!(buffer.cursor(), 0, "source {source:?}");
        }
    }

    #[test]
    fn source_mode_word_navigation_counts_markdown_source() {
        struct Restore(editor_preferences::Preferences);
        impl Drop for Restore {
            fn drop(&mut self) {
                editor_preferences::set(self.0.clone());
            }
        }
        let old = editor_preferences::current();
        let _restore = Restore(old.clone());
        let mut preferences = old;
        preferences.live_line_source = true;
        editor_preferences::set(preferences);

        let source = "**one   two** tail";
        let live = layout(source);
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(0, false);
        live.move_word(&mut buffer, true, false);
        assert_eq!(
            buffer.cursor(),
            2,
            "source mode stops after the raw ** marker"
        );
        live.move_word(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), source.find("two").unwrap());

        buffer.set_cursor(source.find("   ").unwrap(), false);
        live.move_word(&mut buffer, true, false);
        assert_eq!(buffer.cursor(), source.find("two").unwrap());
    }

    #[test]
    fn source_mode_ctrl_left_from_whitespace_only_tail_reaches_previous_word() {
        struct Restore(editor_preferences::Preferences);
        impl Drop for Restore {
            fn drop(&mut self) {
                editor_preferences::set(self.0.clone());
            }
        }
        let old = editor_preferences::current();
        let _restore = Restore(old.clone());
        let mut preferences = old;
        preferences.live_line_source = true;
        editor_preferences::set(preferences);

        let source = "first\nsecond\n   ";
        let live = layout(source);
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(source.len(), false);
        live.move_word(&mut buffer, false, false);
        assert_eq!(buffer.cursor(), source.find("second").unwrap());
    }

    #[test]
    fn selected_atomic_enter_inserts_a_blank_line_and_one_undo_restores_it() {
        for (source, atom, newline) in [
            ("![alt](image.png)\nfollowing", "![alt](image.png)", "\n"),
            ("---\r\nfollowing", "---", "\r\n"),
            ("![alt](image.png)", "![alt](image.png)", "\n"),
        ] {
            let parsed = document::parse_ranged(source);
            let block = parsed
                .blocks
                .iter()
                .find(|block| {
                    matches!(
                        block.block,
                        Block::Image { .. } | Block::Interactive(_) | Block::Divider
                    )
                })
                .unwrap();
            let block_start = block.start;
            let block_end = block.end;
            let mut buffer = TextBuffer::new(source);
            buffer.set_cursor(block_start, false);
            let end = if source[block_end..].starts_with("\r\n") {
                block_end + 2
            } else if source[block_end..].starts_with('\n') {
                block_end + 1
            } else {
                block_end
            };
            buffer.set_cursor(end, true);
            let live = LiveLayout::pending(source, parsed, &Default::default(), 600.0);
            assert!(live.enter_after_selected_atomic(&mut buffer));
            assert!(buffer.text().starts_with(atom));
            assert_eq!(buffer.text().matches(atom).count(), 1);
            let separator = if end > block_end {
                format!("{atom}{newline}{newline}")
            } else {
                format!("{atom}{newline}")
            };
            assert!(buffer.text().contains(separator.as_str()));
            if end > block_end {
                assert_eq!(buffer.cursor(), end);
            } else {
                assert_eq!(buffer.cursor(), source.len() + newline.len());
            }
            buffer.undo();
            assert_eq!(buffer.text(), source);
        }
    }

    #[test]
    fn escape_collapses_an_atomic_selection_without_editing_source() {
        let source = "![alt](image.png)\nnext";
        let parsed = document::parse_ranged(source);
        let block = &parsed.blocks[0];
        let block_start = block.start;
        let block_end = block.end;
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(block_start, false);
        buffer.set_cursor(block_end + 1, true);
        let live = LiveLayout::pending(source, parsed, &Default::default(), 600.0);
        assert!(live.collapse_atomic_selection(&mut buffer));
        assert!(!buffer.has_selection());
        assert_eq!(buffer.cursor(), block_end + 1);
        assert_eq!(buffer.text(), source);
    }

    #[test]
    fn horizontal_arrows_collapse_selected_atomic_block_to_its_edges() {
        let source = "before\n![alt](image.png)\nafter";
        let live = layout(source);
        let block = live
            .parsed
            .blocks
            .iter()
            .find(|block| matches!(block.block, Block::Image { .. }))
            .unwrap();
        let mut right = TextBuffer::new(source);
        right.set_cursor(block.start, false);
        right.set_cursor(block.end + 1, true);
        live.move_horizontal(&mut right, true, false);
        assert_eq!(right.cursor(), block.end + 1);

        let mut left = TextBuffer::new(source);
        left.set_cursor(block.start, false);
        left.set_cursor(block.end + 1, true);
        live.move_horizontal(&mut left, false, false);
        assert_eq!(left.cursor(), block.start);
    }
}

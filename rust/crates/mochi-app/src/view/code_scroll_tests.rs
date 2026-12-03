use super::*;

struct CodePreferencesGuard(crate::ui::editor_preferences::Preferences);

impl CodePreferencesGuard {
    fn horizontal_scroll() -> Self {
        let previous = crate::ui::editor_preferences::current();
        let mut preferences = crate::ui::editor_preferences::Preferences::default();
        preferences.code_wrap = false;
        crate::ui::editor_preferences::set(preferences);
        Self(previous)
    }
}

impl Drop for CodePreferencesGuard {
    fn drop(&mut self) {
        crate::ui::editor_preferences::set(self.0.clone());
    }
}

fn overflow_source() -> String {
    format!("```text\n{}\n```", "0123456789".repeat(80))
}

#[test]
fn code_text_and_selection_share_the_viewport_with_unequal_document_padding() {
    let _preferences = CodePreferencesGuard::horizontal_scroll();
    let mut preferences = crate::ui::editor_preferences::current();
    preferences.padding_left = 20.0;
    preferences.padding_right = 80.0;
    preferences.max_width = 2000.0;
    crate::ui::editor_preferences::set(preferences);
    let area = Rect::new(24.0, 36.0, 824.0, 640.0);
    let mut buffer = TextBuffer::new(overflow_source());
    buffer.select_all();
    let mut pane = DocPane::default();
    pane.ensure_buffer(area, Some(0), &buffer, None);
    let body = document::code_body_rect(&pane.live.layout, 0, area, 0.0).unwrap();
    for overlay in [false, true] {
        let mut list = DrawList::new();
        let palette = theme::tokens().palette(false);
        if overlay {
            pane.paint_overlay(&mut list, area, &buffer, 0.0, true, false, palette);
        } else {
            pane.paint(&mut list, area, 0.0, palette);
        }
        assert!(list.cmds().iter().any(|cmd| matches!(cmd,
            crate::ui::draw::DrawCmd::PushClip { rect }
                if (rect.left - body.left).abs() < 0.01 && (rect.right - body.right).abs() < 0.01
        )), "code text and selection must use the same fixed viewport");
    }
}

fn code_block_index(pane: &DocPane, start: usize) -> usize {
    pane.live
        .parsed
        .blocks
        .iter()
        .position(|block| {
            block.start == start && matches!(block.block, document::Block::Code { .. })
        })
        .unwrap()
}

fn scrollbar(pane: &DocPane, area: Rect, start: usize) -> (Rect, Rect, f32) {
    pane.code_scrollbars(area, 0.0)
        .into_iter()
        .find_map(|(block_start, track, thumb, max)| {
            (block_start == start).then_some((track, thumb, max))
        })
        .unwrap()
}

#[test]
fn code_scroll_offsets_are_independent_per_block_and_document() {
    let _preferences = CodePreferencesGuard::horizontal_scroll();
    let area = Rect::new(40.0, 50.0, 820.0, 760.0);
    let line = "abcdefghij".repeat(80);
    let source = format!("```text\n{line}\n```\n\n```text\n{line}\n```");
    let buffer = TextBuffer::new(source.clone());
    let mut pane = DocPane::default();
    pane.set_code_document(std::path::Path::new("first.md"));
    pane.ensure_buffer(area, Some(0), &buffer, None);

    let blocks = pane
        .live
        .parsed
        .blocks
        .iter()
        .filter(|block| matches!(block.block, document::Block::Code { .. }))
        .map(|block| block.start)
        .collect::<Vec<_>>();
    assert_eq!(blocks.len(), 2);
    let (track_a, thumb_a, max_a) = scrollbar(&pane, area, blocks[0]);
    let (track_b, thumb_b, max_b) = scrollbar(&pane, area, blocks[1]);
    assert!(max_a > 0.0 && max_b > 0.0);

    let second_block = code_block_index(&pane, blocks[1]);
    let second_line_x = pane
        .live
        .layout
        .lines_for_block(second_block)
        .iter()
        .find(|line| matches!(line.decoration, document::Decoration::CodeBackground { .. }))
        .unwrap()
        .x;
    pane.set_code_scroll(blocks[0], max_a * 0.6);
    let (moved_track_a, moved_thumb_a, _) = scrollbar(&pane, area, blocks[0]);
    assert_eq!(track_a, moved_track_a);
    assert!(moved_thumb_a.left > thumb_a.left + 1.0);
    let second_line_x_after_first_scroll = pane
        .live
        .layout
        .lines_for_block(second_block)
        .iter()
        .find(|line| matches!(line.decoration, document::Decoration::CodeBackground { .. }))
        .unwrap()
        .x;
    assert_eq!(second_line_x_after_first_scroll, second_line_x);

    pane.set_code_scroll(blocks[1], max_b * 0.4);
    let (_, moved_thumb_b, _) = scrollbar(&pane, area, blocks[1]);
    assert!(moved_thumb_b.left > thumb_b.left + 1.0);

    pane.set_code_document(std::path::Path::new("second.md"));
    pane.ensure_buffer(area, Some(1), &buffer, None);
    let (_, fresh_thumb_a, _) = scrollbar(&pane, area, blocks[0]);
    let (_, fresh_thumb_b, _) = scrollbar(&pane, area, blocks[1]);
    assert!(fresh_thumb_a.left < track_a.left + 1.0);
    assert!(fresh_thumb_b.left < track_b.left + 1.0);

    pane.set_code_document(std::path::Path::new("first.md"));
    pane.ensure_buffer(area, Some(0), &buffer, None);
    let (_, restored_thumb_a, _) = scrollbar(&pane, area, blocks[0]);
    let (_, restored_thumb_b, _) = scrollbar(&pane, area, blocks[1]);
    assert!((restored_thumb_a.left - moved_thumb_a.left).abs() < 1.0);
    assert!((restored_thumb_b.left - moved_thumb_b.left).abs() < 1.0);
    assert_eq!(buffer.text(), source);
}

#[test]
fn end_reveals_the_row_end_and_keeps_the_caret_visible_at_the_viewport_edge() {
    let _preferences = CodePreferencesGuard::horizontal_scroll();
    let area = Rect::new(24.0, 36.0, 824.0, 640.0);
    let source = overflow_source();
    let row_start = source.find('\n').unwrap() + 1;
    let row_end = source.rfind('\n').unwrap();
    let mut buffer = TextBuffer::new(source.clone());
    buffer.set_cursor(row_start, false);
    let mut pane = DocPane::default();
    pane.ensure_buffer(area, Some(0), &buffer, Some(buffer.cursor()));

    let outcome = pane.handle_key(
        &mut buffer,
        windows::Win32::UI::Input::KeyboardAndMouse::VK_END.0,
        false,
        false,
    );
    assert!(outcome.handled);
    assert_eq!(buffer.cursor(), row_end);
    assert!(pane.reveal_code_caret(area, buffer.cursor()));

    let (_, thumb, max) = scrollbar(&pane, area, 0);
    let (track, _, _) = scrollbar(&pane, area, 0);
    assert!((thumb.left + thumb.width() - (track.left + track.width())).abs() < 1.0);
    let body = document::code_body_rect(&pane.live.layout, 0, area, 0.0).unwrap();
    let mut list = DrawList::new();
    pane.paint_overlay(
        &mut list,
        area,
        &buffer,
        0.0,
        true,
        true,
        theme::tokens().palette(false),
    );
    let caret = list
        .cmds()
        .iter()
        .find_map(|command| match command {
            crate::ui::draw::DrawCmd::Caret { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("row-end caret should still be emitted after scrolling to max");
    assert!((caret.left - body.right).abs() < 1.0);
    assert!(
        list.cmds().iter().any(|command| matches!(
            command,
            crate::ui::draw::DrawCmd::PushClip { rect }
                if (rect.right - (body.right + crate::ui::live::CARET_WIDTH)).abs() < 1.0
        )),
        "the caret clip must include the caret width at the code viewport edge"
    );
    assert!(max > 0.0);
    assert_eq!(buffer.text(), source);
}

#[test]
fn repeated_edge_drag_selection_scrolls_both_directions_without_losing_its_anchor() {
    let _preferences = CodePreferencesGuard::horizontal_scroll();
    let area = Rect::new(32.0, 40.0, 832.0, 700.0);
    let source = overflow_source();
    let anchor = source.find('\n').unwrap() + 1;
    let mut buffer = TextBuffer::new(source.clone());
    buffer.set_cursor(anchor, false);
    let mut pane = DocPane::default();
    pane.ensure_buffer(area, Some(0), &buffer, Some(anchor));
    let body = document::code_body_rect(&pane.live.layout, 0, area, 0.0).unwrap();
    let y = body.top + TextStyle::DocumentMono.line_height() / 2.0;

    for _ in 0..5 {
        pane.drag_select(area, &mut buffer, 0.0, body.right + 24.0, y);
    }
    let (right_track, right_thumb, max) = scrollbar(&pane, area, 0);
    let right_offset = ((right_thumb.left - right_track.left)
        / (right_track.width() - right_thumb.width()).max(1.0)
        * max)
        .clamp(0.0, max);
    let right_cursor = buffer.cursor();
    assert!(right_offset > 0.0);
    assert!(right_cursor > anchor);
    assert_eq!(buffer.selection().0, anchor);

    let mut probe = TextBuffer::new(source.clone());
    pane.click(area, &mut probe, 0.0, body.left + 88.0, y, false);
    assert!(
        probe.cursor() > anchor + 20,
        "hit testing follows the scrolled source column"
    );

    pane.drag_select(area, &mut buffer, 0.0, body.left - 24.0, y);
    let (left_track, left_thumb, left_max) = scrollbar(&pane, area, 0);
    let left_offset = ((left_thumb.left - left_track.left)
        / (left_track.width() - left_thumb.width()).max(1.0)
        * left_max)
        .clamp(0.0, left_max);
    assert!(
        left_offset < right_offset,
        "dragging past the left edge should scroll back"
    );
    assert!(buffer.cursor() < right_cursor);
    assert_eq!(
        buffer.selection().0,
        anchor,
        "the original drag anchor must remain fixed"
    );
    assert_eq!(buffer.text(), source);
}

#[test]
fn outer_code_caret_survives_pointer_release_without_scrolling_the_code_body() {
    let _preferences = CodePreferencesGuard::horizontal_scroll();
    let area = Rect::new(32.0, 40.0, 832.0, 700.0);
    let source = overflow_source();
    let mut buffer = TextBuffer::new(&source);
    let mut pane = DocPane::default();
    pane.ensure_buffer(area, Some(0), &buffer, Some(0));
    let body = document::code_body_rect(&pane.live.layout, 0, area, 0.0).unwrap();
    let header = pane.code_header_rect(area, 0.0, 0).unwrap();
    let x = header.right + 4.0;
    let y = body.top + body.height() / 2.0;
    for offset in [0.0, 120.0] {
        pane.set_code_scroll(0, offset);
        let before_offset = pane.code_offset(0, area);
        pane.click(area, &mut buffer, 0.0, x, y, false);
        assert_eq!(buffer.cursor(), source.len());
        assert!(!buffer.has_selection());
        assert!(!pane.reveal_code_caret(area, buffer.cursor()));
        assert_eq!(pane.code_offset(0, area), before_offset);
        assert!(!pane.drag_select(area, &mut buffer, 0.0, x, y));
        assert_eq!(buffer.cursor(), source.len());
        assert!(!buffer.has_selection());
        assert_eq!(pane.code_offset(0, area), before_offset);
        assert_eq!(buffer.text(), source);
    }
}

#[test]
fn wrapped_or_collapsed_code_blocks_do_not_expose_horizontal_scrollbars() {
    let _preferences = CodePreferencesGuard::horizontal_scroll();
    let area = Rect::new(20.0, 30.0, 820.0, 700.0);
    let source = overflow_source();
    let buffer = TextBuffer::new(source.clone());
    let mut pane = DocPane::default();
    pane.ensure_buffer(area, Some(0), &buffer, None);
    crate::ui::editor_preferences::set({
        let mut preferences = crate::ui::editor_preferences::current();
        preferences.code_wrap = true;
        preferences
    });
    pane.invalidate();
    pane.ensure_buffer(area, Some(0), &buffer, None);
    assert!(pane.code_scrollbars(area, 0.0).is_empty());
    assert!(document::code_scrollbar(&pane.live.layout, 0, area, 0.0).is_none());

    crate::ui::editor_preferences::set({
        let mut preferences = crate::ui::editor_preferences::current();
        preferences.code_wrap = false;
        preferences
    });
    let collapsed_source =
        format!("<!-- mochi-code-block title=\"Folded\" collapsed=\"true\" -->\n{source}");
    let collapsed_buffer = TextBuffer::new(collapsed_source);
    pane.ensure_buffer(area, Some(1), &collapsed_buffer, None);
    let collapsed_block = pane
        .live
        .parsed
        .blocks
        .iter()
        .position(|block| matches!(block.block, document::Block::Code { .. }))
        .unwrap();
    assert!(document::code_body_rect(&pane.live.layout, collapsed_block, area, 0.0).is_none());
    assert!(pane.code_scrollbars(area, 0.0).is_empty());
}

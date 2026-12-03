use super::*;

fn wrapped_source() -> (SourcePane, TextBuffer, Rect) {
    let area = Rect::new(30.0, 40.0, 190.0, 1040.0);
    let buffer = TextBuffer::new("ab中🙂 一二三四五六七八九十 ".repeat(12));
    let mut pane = SourcePane::default();
    pane.ensure(area, 0, &buffer);
    assert!(pane.layout.lines.len() > 3);
    assert!(!pane.layout.lines[0].hard_break);
    assert_eq!(pane.layout.lines[0].end, pane.layout.lines[1].start);
    (pane, buffer, area)
}

fn click_start(pane: &mut SourcePane, buffer: &mut TextBuffer, area: Rect, line: usize) {
    pane.click(
        area,
        buffer,
        0.0,
        area.left + editor::EDITOR_PADDING,
        area.top + editor::EDITOR_PADDING + pane.layout.lines[line].y + 1.0,
        false,
    );
}

fn press(pane: &mut SourcePane, buffer: &mut TextBuffer, area: Rect, key: u16, shift: bool) {
    let outcome = pane.handle_key(buffer, key, shift, false);
    assert!(outcome.handled);
    // Match App::after_source_selection_change: ensure first, then resync x for Home/End.
    pane.ensure(area, 0, buffer);
    if !outcome.keep_desired {
        pane.sync_desired_x(buffer.cursor());
    }
}

fn assert_caret(pane: &SourcePane, buffer: &TextBuffer, area: Rect, line: usize, at_start: bool) {
    let caret = pane.caret_rect(area, buffer, 0.0);
    assert_eq!(
        caret.top,
        area.top + editor::EDITOR_PADDING + pane.layout.lines[line].y
    );
    if at_start {
        assert_eq!(caret.left, area.left + editor::EDITOR_PADDING);
    }
    let mut list = DrawList::new();
    pane.paint(
        &mut list,
        area,
        buffer,
        0.0,
        true,
        theme::tokens().palette(false),
    );
    assert_eq!(
        list.caret_rect(),
        Some(caret),
        "paint and IME/scroll geometry must agree"
    );
}

#[test]
fn clicking_a_wrapped_line_start_keeps_the_caret_on_the_clicked_line() {
    let (mut pane, mut buffer, area) = wrapped_source();
    let boundary = pane.layout.lines[1].start;
    pane.click(
        area,
        &mut buffer,
        0.0,
        area.right - editor::EDITOR_PADDING,
        area.top + editor::EDITOR_PADDING + 1.0,
        false,
    );
    assert_eq!(buffer.cursor(), boundary);
    assert_caret(&pane, &buffer, area, 0, false);

    // The byte offset does not change, so a cursor-offset-only cache misses this click.
    click_start(&mut pane, &mut buffer, area, 1);
    assert_eq!(buffer.cursor(), boundary);
    assert_eq!(pane.desired_x, 0.0);
    pane.ensure(area, 0, &buffer);
    pane.sync_desired_x(buffer.cursor());
    assert_caret(&pane, &buffer, area, 1, true);

    let scroll = theme::EDIT_STYLE.line_height();
    pane.click(
        area,
        &mut buffer,
        scroll,
        area.left + editor::EDITOR_PADDING,
        area.top + editor::EDITOR_PADDING + 1.0,
        false,
    );
    assert_eq!(buffer.cursor(), boundary);
    assert_eq!(
        pane.caret_rect(area, &buffer, scroll).top,
        area.top + editor::EDITOR_PADDING
    );
}

#[test]
fn repeated_up_and_down_visit_each_wrapped_line_at_column_zero() {
    let (mut pane, mut buffer, area) = wrapped_source();
    click_start(&mut pane, &mut buffer, area, 0);
    for line in 1..=3 {
        press(&mut pane, &mut buffer, area, 0x28, false);
        assert_eq!(buffer.cursor(), pane.layout.lines[line].start);
        assert_caret(&pane, &buffer, area, line, true);
    }
    for line in (0..3).rev() {
        press(&mut pane, &mut buffer, area, 0x26, false);
        assert_eq!(buffer.cursor(), pane.layout.lines[line].start);
        assert_caret(&pane, &buffer, area, line, true);
    }
}

#[test]
fn vertical_moves_from_a_line_end_keep_the_target_visual_line() {
    let (mut pane, mut buffer, area) = wrapped_source();
    click_start(&mut pane, &mut buffer, area, 0);
    press(&mut pane, &mut buffer, area, 0x23, false);
    let desired_x = pane.desired_x;
    for line in 1..=3 {
        let expected = pane.layout.offset_at(line, desired_x, theme::EDIT_STYLE);
        press(&mut pane, &mut buffer, area, 0x28, false);
        assert_eq!(buffer.cursor(), expected);
        assert_eq!(pane.desired_x, desired_x);
        assert_caret(&pane, &buffer, area, line, false);
    }
    for line in (0..3).rev() {
        let expected = pane.layout.offset_at(line, desired_x, theme::EDIT_STYLE);
        press(&mut pane, &mut buffer, area, 0x26, false);
        assert_eq!(buffer.cursor(), expected);
        assert_eq!(pane.desired_x, desired_x);
        assert_caret(&pane, &buffer, area, line, false);
    }
}

#[test]
fn home_and_end_keep_the_current_visual_line_at_shared_boundaries() {
    let (mut pane, mut buffer, area) = wrapped_source();
    click_start(&mut pane, &mut buffer, area, 1);
    for _ in 0..2 {
        press(&mut pane, &mut buffer, area, 0x24, false);
        assert_eq!(buffer.cursor(), pane.layout.lines[1].start);
        assert_caret(&pane, &buffer, area, 1, true);
    }
    for _ in 0..2 {
        press(&mut pane, &mut buffer, area, 0x23, false);
        assert_eq!(buffer.cursor(), pane.layout.lines[1].end);
        assert_caret(&pane, &buffer, area, 1, false);
    }
    press(&mut pane, &mut buffer, area, 0x24, false);
    assert_caret(&pane, &buffer, area, 1, true);
    press(&mut pane, &mut buffer, area, 0x26, false);
    assert_caret(&pane, &buffer, area, 0, true);
    press(&mut pane, &mut buffer, area, 0x23, false);
    assert_eq!(buffer.cursor(), pane.layout.lines[0].end);
    assert_caret(&pane, &buffer, area, 0, false);
}

#[test]
fn shift_vertical_selection_crosses_soft_wraps_in_both_directions() {
    let (mut pane, mut buffer, area) = wrapped_source();
    click_start(&mut pane, &mut buffer, area, 1);
    let anchor = buffer.cursor();
    press(&mut pane, &mut buffer, area, 0x28, true);
    assert_eq!(buffer.selection(), (anchor, pane.layout.lines[2].start));
    assert_caret(&pane, &buffer, area, 2, true);
    press(&mut pane, &mut buffer, area, 0x26, true);
    assert!(!buffer.has_selection());
    assert_caret(&pane, &buffer, area, 1, true);
    press(&mut pane, &mut buffer, area, 0x26, true);
    assert_eq!(buffer.selection(), (0, anchor));
    assert_caret(&pane, &buffer, area, 0, true);
}

#[test]
fn soft_wrap_affinity_is_scoped_to_the_current_buffer_state() {
    let (mut pane, mut buffer, area) = wrapped_source();
    click_start(&mut pane, &mut buffer, area, 1);
    let boundary = buffer.cursor();
    pane.invalidate();
    pane.ensure(area, 0, &buffer);
    assert_caret(&pane, &buffer, area, 1, true);

    let next_boundary = pane.layout.lines[2].start;
    buffer.set_cursor(next_boundary, false);
    pane.ensure(area, 0, &buffer);
    assert_caret(&pane, &buffer, area, 1, false);
    click_start(&mut pane, &mut buffer, area, 1);

    let mut replacement = TextBuffer::new(buffer.text());
    replacement.set_cursor(boundary, false);
    pane.ensure(area, 0, &replacement);
    assert_caret(&pane, &replacement, area, 0, false);

    click_start(&mut pane, &mut buffer, area, 1);
    let at_end = buffer.text().len();
    buffer.replace_range(at_end..at_end, "末");
    buffer.set_cursor(boundary, false);
    pane.ensure(area, 0, &buffer);
    assert_caret(&pane, &buffer, area, 0, false);
}

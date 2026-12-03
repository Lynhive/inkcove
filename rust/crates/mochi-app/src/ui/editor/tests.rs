use super::*;

#[test]
fn chunked_change_bounds_match_bytewise_utf8_safe_replacements() {
    for padding in [0, 1, 63, 64, 65, 257] {
        for (a, b) in [
            ("中文🙂", "中文🙃"),
            ("a", ""),
            ("", "中"),
            ("same", "same"),
            ("abc", "xyz"),
        ] {
            let before = format!("{}{a}{}", "x".repeat(padding), "尾".repeat(padding));
            let after = format!("{}{b}{}", "x".repeat(padding), "尾".repeat(padding));
            let (start, old_end, new_end) = changed_bounds(&before, &after);
            assert_eq!(&before[..start], &after[..start]);
            assert_eq!(&before[old_end..], &after[new_end..]);
            let mut replaced = before.clone();
            replaced.replace_range(start..old_end, &after[start..new_end]);
            assert_eq!(replaced, after);
        }
    }
}

const S: TextStyle = TextStyle::Body;

#[test]
fn large_notes_keep_two_hundred_undo_steps_without_two_hundred_note_copies() {
    let source = "原文 unchanged\r\n".repeat(16_384);
    let mut buffer = TextBuffer::new(source.clone());
    let total = UNDO_LIMIT + 50;
    for _ in 0..total {
        buffer.set_cursor(0, false);
        buffer.insert("x");
    }
    assert_eq!(buffer.undo.len(), UNDO_LIMIT);
    let retained: usize = buffer
        .undo
        .iter()
        .flat_map(|step| &step.changes)
        .map(|change| change.removed.capacity() + change.inserted.capacity())
        .sum();
    assert!(
        retained < 128 * 1024,
        "small edits retained {retained} bytes of text history"
    );
    for _ in 0..UNDO_LIMIT {
        assert!(buffer.undo());
    }
    assert!(!buffer.undo());
    assert_eq!(buffer.text(), format!("{}{}", "x".repeat(50), source));
    for _ in 0..UNDO_LIMIT {
        assert!(buffer.redo());
    }
    assert!(!buffer.redo());
    assert_eq!(buffer.text(), format!("{}{}", "x".repeat(total), source));
}

#[test]
fn whole_note_transactions_store_the_difference_and_restore_reverse_selections() {
    let source = format!("{}甲😀乙\r\n尾", "正文\n".repeat(4096));
    let mut buffer = TextBuffer::new(&source);
    let at = source.find("甲😀乙").unwrap();
    buffer.set_cursor(at + "甲😀乙".len(), false);
    buffer.set_cursor(at, true);
    let before_selection = (buffer.cursor, buffer.anchor);
    let next = source.replace("甲😀乙", "甲🙂乙");
    buffer.replace_range_select(0..source.len(), &next, at..at + "甲🙂乙".len());
    let after_selection = (buffer.cursor, buffer.anchor);
    let change = &buffer.undo[0].changes[0];
    assert!(change.removed.len() + change.inserted.len() <= 8);
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
    assert_eq!((buffer.cursor, buffer.anchor), before_selection);
    assert!(buffer.redo());
    assert_eq!(buffer.text(), next);
    assert_eq!((buffer.cursor, buffer.anchor), after_selection);
}

#[test]
fn long_unicode_typing_and_backspacing_remain_two_compact_history_groups() {
    let mut buffer = TextBuffer::new("前缀\r\n");
    buffer.set_cursor(buffer.text().len(), false);
    for _ in 0..10_000 {
        buffer.insert("🙂");
    }
    let typed = buffer.text().to_owned();
    for _ in 0..10_000 {
        buffer.delete_backward();
    }
    assert_eq!(buffer.text(), "前缀\r\n");
    assert_eq!(buffer.undo.len(), 2);
    assert!(buffer.undo.iter().all(|step| step.changes.len() == 1));
    assert!(buffer.undo());
    assert_eq!(buffer.text(), typed);
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "前缀\r\n");
    assert!(buffer.redo());
    assert_eq!(buffer.text(), typed);
    assert!(buffer.redo());
    assert_eq!(buffer.text(), "前缀\r\n");
}

#[test]
fn consecutive_typing_undoes_as_one_step_but_a_newline_starts_another() {
    let mut b = TextBuffer::new("");
    for ch in ["a", "b", "c"] {
        b.insert(ch);
    }
    b.insert("\n");
    b.insert("d");
    assert_eq!(b.text(), "abc\nd");
    assert!(b.undo());
    assert_eq!(b.text(), "abc\n", "撤销一步只退掉换行之后敲的字");
    assert!(b.undo());
    assert_eq!(b.text(), "abc", "换行自己是一步");
    assert!(b.undo());
    assert_eq!(b.text(), "", "连续敲的 abc 合并成一步");
    assert!(!b.undo());
    // 重做按原路回去
    assert!(b.redo());
    assert_eq!(b.text(), "abc");
    assert_eq!(b.cursor(), 3);
}

#[test]
fn a_fresh_edit_after_undo_discards_the_redo_stack() {
    let mut b = TextBuffer::new("x");
    b.set_cursor(1, false);
    b.insert("y");
    b.undo();
    assert!(b.can_redo());
    b.insert("z");
    assert!(!b.can_redo());
    assert_eq!(b.text(), "xz");
}

#[test]
fn backspaces_coalesce_and_deleting_a_selection_is_its_own_step() {
    let mut b = TextBuffer::new("abcdef");
    b.set_cursor(6, false);
    b.delete_backward();
    b.delete_backward();
    assert_eq!(b.text(), "abcd");
    b.set_cursor(0, false);
    b.set_cursor(2, true);
    b.delete_backward();
    assert_eq!(b.text(), "cd");
    b.undo();
    assert_eq!(b.text(), "abcd");
    b.undo();
    assert_eq!(b.text(), "abcdef", "两次退格是一步");
}

#[test]
fn double_click_selects_a_latin_word_or_a_single_cjk_character() {
    let mut b = TextBuffer::new("hello_world 你好 foo\nbar");
    b.set_cursor(2, false);
    b.select_word();
    assert_eq!(b.selected_text(), "hello_world");
    // 中文：一个字
    let ni = "hello_world ".len();
    b.set_cursor(ni + 3, false);
    b.select_word();
    assert_eq!(b.selected_text(), "好");
    // 行尾：看前一个词，不越过换行
    let eol = "hello_world 你好 foo".len();
    b.set_cursor(eol, false);
    b.select_word();
    assert_eq!(b.selected_text(), "foo");
    // 空白：选整段空白
    b.set_cursor("hello_world".len(), false);
    b.select_word();
    assert_eq!(b.selected_text(), " ");
}

#[test]
fn replace_range_select_keeps_the_wrapped_text_selected() {
    let mut b = TextBuffer::new("加粗这个词");
    b.replace_range_select(6..12, "**这个**", 2..8);
    assert_eq!(b.text(), "加粗**这个**词");
    assert_eq!(b.selection(), (8, 14));
    assert_eq!(b.selected_text(), "这个");
    b.undo();
    assert_eq!(b.text(), "加粗这个词");
}

fn buf(text: &str) -> TextBuffer {
    TextBuffer::new(text)
}

#[test]
fn inserting_advances_the_cursor_past_what_was_typed() {
    let mut b = buf("");
    b.insert("你好");
    assert_eq!(b.text(), "你好");
    assert_eq!(b.cursor(), "你好".len());
    assert!(b.dirty());
}

#[test]
fn backspace_removes_one_character_not_one_byte() {
    // 中文一个字三个字节；按字节删会把它劈成乱码
    let mut b = buf("你好");
    b.set_cursor(b.text().len(), false);
    b.delete_backward();
    assert_eq!(b.text(), "你");
    b.delete_backward();
    assert_eq!(b.text(), "");
}

#[test]
fn backspace_at_the_start_does_nothing() {
    let mut b = buf("abc");
    b.set_cursor(0, false);
    b.delete_backward();
    assert_eq!(b.text(), "abc");
    assert_eq!(b.cursor(), 0);
}

#[test]
fn delete_forward_removes_one_character_and_leaves_the_cursor_put() {
    let mut b = buf("你好");
    b.set_cursor(0, false);
    b.delete_forward();
    assert_eq!(b.text(), "好");
    assert_eq!(b.cursor(), 0);
}

#[test]
fn typing_over_a_selection_replaces_it() {
    let mut b = buf("abcdef");
    b.set_cursor(1, false);
    b.set_cursor(4, true);
    assert_eq!(b.selected_text(), "bcd");
    b.insert("X");
    assert_eq!(b.text(), "aXef");
    assert!(!b.has_selection());
}

#[test]
fn backspace_with_a_selection_deletes_the_selection_not_one_char() {
    let mut b = buf("abcdef");
    b.set_cursor(1, false);
    b.set_cursor(4, true);
    b.delete_backward();
    assert_eq!(b.text(), "aef");
    assert_eq!(b.cursor(), 1);
}

#[test]
fn a_cursor_landing_mid_character_is_snapped_to_a_boundary() {
    // 光标停在多字节字符中间会让后续所有切片 panic
    let mut b = buf("中文");
    b.set_cursor(1, false); // "中" 的第二个字节
    assert_eq!(b.cursor(), 0);
    b.set_cursor(4, false);
    assert_eq!(b.cursor(), 3);
}

#[test]
fn arrow_keys_move_by_character() {
    let mut b = buf("中a文");
    b.set_cursor(0, false);
    b.move_right(false);
    assert_eq!(b.cursor(), 3);
    b.move_right(false);
    assert_eq!(b.cursor(), 4);
    b.move_left(false);
    assert_eq!(b.cursor(), 3);
}

#[test]
fn shift_arrow_extends_the_selection() {
    let mut b = buf("abcd");
    b.set_cursor(0, false);
    b.move_right(true);
    b.move_right(true);
    assert_eq!(b.selected_text(), "ab");
    // 不带 shift 再动一次，选区收起
    b.move_right(false);
    assert!(!b.has_selection());
}

#[test]
fn select_all_covers_the_whole_buffer() {
    let mut b = buf("中文 mixed");
    b.select_all();
    assert_eq!(b.selected_text(), "中文 mixed");
}

// ---------- 输入法 ----------

#[test]
fn a_composition_is_not_written_into_the_buffer() {
    // 组合期间写进去的话，自动保存会把未提交的拼音存进文件
    let mut b = buf("");
    b.set_composition("zhongwen", 8);
    assert_eq!(b.text(), "", "组合串不该进缓冲区");
    assert!(!b.dirty(), "只是在组合，还没改动内容");
    assert_eq!(b.composition().map(|c| c.text.as_str()), Some("zhongwen"));
}

#[test]
fn committing_a_composition_inserts_the_final_text() {
    let mut b = buf("");
    b.set_composition("zhongwen", 8);
    b.commit_composition("中文");
    assert_eq!(b.text(), "中文");
    assert_eq!(b.cursor(), "中文".len());
    assert!(b.composition().is_none());
    assert!(b.dirty());
}

#[test]
fn cancelling_a_composition_leaves_the_text_untouched() {
    let mut b = buf("原文");
    b.set_cursor(b.text().len(), false);
    b.set_composition("pinyin", 6);
    b.cancel_composition();
    assert_eq!(b.text(), "原文");
    assert!(b.composition().is_none());
}

#[test]
fn composing_over_selection_defers_replacement_until_commit() {
    // 选中一段再用输入法打字，应该替换掉选中的内容
    let mut b = buf("abcdef");
    b.set_cursor(1, false);
    b.set_cursor(4, true);
    b.set_composition("zw", 2);
    assert_eq!(b.text(), "abcdef", "未提交的输入不能删除原文");
    assert_eq!(b.display_text().0, "azwef");
    assert!(!b.dirty());
    b.commit_composition("中文");
    assert_eq!(b.text(), "a中文ef");
}

#[test]
fn the_display_text_shows_the_composition_inline_at_the_cursor() {
    let mut b = buf("前后");
    b.set_cursor("前".len(), false);
    b.set_composition("zw", 2);
    let (shown, range) = b.display_text();
    assert_eq!(shown, "前zw后");
    assert_eq!(range, Some(("前".len(), "前zw".len())));
    // 光标在组合串内部
    assert_eq!(b.display_cursor(), "前zw".len());
}

#[test]
fn without_a_composition_the_display_text_is_just_the_buffer() {
    let b = buf("原文");
    let (shown, range) = b.display_text();
    assert_eq!(shown, "原文");
    assert!(matches!(shown, std::borrow::Cow::Borrowed(_)));
    assert_eq!(
        shown.as_ptr(),
        b.text().as_ptr(),
        "无组合输入时应借用正文，不能每帧复制全文"
    );
    assert_eq!(range, None);
    assert_eq!(b.display_cursor(), 0);
}

#[test]
fn an_empty_composition_clears_it() {
    // 输入法在退格删光拼音时会发一个空串
    let mut b = buf("");
    b.set_composition("zh", 2);
    b.set_composition("", 0);
    assert!(b.composition().is_none());
}

#[test]
fn utf16_offsets_are_what_imm32_and_directwrite_expect() {
    let b = buf("a中𝄞");
    assert_eq!(b.utf16_offset(0), 0);
    assert_eq!(b.utf16_offset(1), 1); // 'a'
    assert_eq!(b.utf16_offset(4), 2); // + '中'
                                      // 星文平面字符占两个 UTF-16 码元
    assert_eq!(b.utf16_offset(b.text().len()), 4);
}

// ---------- 视觉行映射 ----------

#[test]
fn hard_breaks_produce_separate_lines() {
    let l = layout("一\n二\n三", S, 1000.0);
    assert_eq!(l.lines.len(), 3);
    assert!(l.lines.iter().all(|x| x.hard_break));
    assert_eq!(l.lines[0].start, 0);
    assert_eq!(l.lines[1].start, "一\n".len());
    assert_eq!(l.lines[2].start, "一\n二\n".len());
}

#[test]
fn a_long_line_soft_wraps_and_only_the_last_piece_is_a_hard_break() {
    let l = layout("一二三四五六七八九十", S, 65.0);
    assert!(l.lines.len() > 1);
    assert!(!l.lines[0].hard_break, "软换行不是硬换行");
    assert!(l.lines.last().unwrap().hard_break);
}

#[test]
fn line_ranges_tile_the_text_without_gaps_or_overlap() {
    // 范围错一个字节，光标定位就会整体偏移
    let src = "第一行\n这是一段很长的中文需要软换行的内容\n末行";
    let l = layout(src, S, 78.0);
    for pair in l.lines.windows(2) {
        let gap = pair[1].start - pair[0].end;
        assert!(
            gap <= 1,
            "行之间空了 {gap} 字节：{:?} → {:?}",
            pair[0],
            pair[1]
        );
    }
    assert_eq!(l.lines.last().unwrap().end, src.len());
}

#[test]
fn an_empty_line_still_gets_a_visual_line() {
    // 连续两个换行中间那个空行必须占位，否则光标下不去
    let l = layout("上\n\n下", S, 500.0);
    assert_eq!(l.lines.len(), 3);
    assert_eq!(l.lines[1].start, l.lines[1].end);
}

#[test]
fn locating_the_end_of_a_soft_wrapped_line_stays_on_that_line() {
    // 归到下一行行首的话，在软换行处按 End 光标会跳走，看着像没反应
    let l = layout("一二三四五六七八九十", S, 65.0);
    let first_end = l.lines[0].end;
    let (line, _) = l.locate(first_end, S);
    assert_eq!(line, 0);
}

#[test]
fn explicit_affinity_distinguishes_both_sides_of_each_soft_wrap() {
    let l = layout("ab中🙂 一二三四五六七八九十".repeat(6).as_str(), S, 65.0);
    for (line, pair) in l.lines.windows(2).enumerate() {
        if pair[0].hard_break {
            continue;
        }
        let offset = l.offset_at(line + 1, 0.0, S);
        assert_eq!(offset, pair[0].end);
        assert_eq!(l.locate(offset, S).0, line);
        let affinity = l.affinity_at(line + 1, offset);
        assert_eq!(affinity, CaretAffinity::Downstream);
        assert_eq!(l.locate_with_affinity(offset, affinity, S), (line + 1, 0.0));
    }
}

#[test]
fn locate_and_offset_at_are_inverses() {
    let src = "abc 中文 def\n第二行";
    let l = layout(src, S, 1000.0);
    for offset in [0usize, 1, 4, 7, 11, src.find('第').unwrap()] {
        let (line, x) = l.locate(offset, S);
        assert_eq!(l.offset_at(line, x, S), offset, "偏移 {offset} 往返对不上");
    }
}

#[test]
fn clicking_past_the_middle_of_a_character_lands_after_it() {
    // 按左边界判定的话，点字的右半边光标会跑到左边去
    let l = layout("中文", S, 500.0);
    let w = S.advance_em('中') * S.font_size();
    assert_eq!(l.offset_at(0, w * 0.2, S), 0);
    assert_eq!(l.offset_at(0, w * 0.8, S), "中".len());
}

#[test]
fn clicking_past_the_end_of_a_line_lands_at_its_end() {
    let l = layout("短", S, 500.0);
    assert_eq!(l.offset_at(0, 9999.0, S), "短".len());
}

#[test]
fn line_at_maps_y_to_a_line_and_clamps() {
    let l = layout("一\n二\n三", S, 500.0);
    assert_eq!(l.line_at(0.0, S), 0);
    assert_eq!(l.line_at(S.line_height() * 1.5, S), 1);
    assert_eq!(l.line_at(9999.0, S), 2);
    assert_eq!(l.line_at(-5.0, S), 0);
}

#[test]
fn vertical_movement_keeps_the_desired_x_across_a_short_line() {
    // 不记住目标 x 的话，从长行移到短行再移回来，光标会永久停在短行的行尾
    let src = "很长的一行内容在这里\n短\n另一个很长的行在这里";
    let l = layout(src, S, 1000.0);
    let start = src.find('容').unwrap();
    let (_, x) = l.locate(start, S);

    let down1 = l.move_vertical(start, 1, x, S); // → 短行，落在行尾
    let down2 = l.move_vertical(down1, 1, x, S); // → 第三行，应回到原 x
    let (line, x2) = l.locate(down2, S);
    assert_eq!(line, 2);
    assert!(
        (x2 - x).abs() < S.font_size(),
        "目标 x 没保持住：{x2} vs {x}"
    );
}

#[test]
fn vertical_movement_is_clamped_at_both_ends() {
    let l = layout("一\n二", S, 500.0);
    assert_eq!(l.move_vertical(0, -1, 0.0, S), 0);
    let last = l.lines.last().unwrap().start;
    assert_eq!(l.locate(l.move_vertical(last, 1, 0.0, S), S).0, 1);
}

#[test]
fn line_bounds_give_home_and_end() {
    let l = layout("第一行\n第二行", S, 500.0);
    assert_eq!(l.line_bounds(1), ("第一行\n".len(), "第一行\n第二行".len()));
    assert_eq!(l.line_bounds(99), (0, 0));
}

#[test]
fn utf16_units_convert_back_to_byte_offsets() {
    // 中文一个字是 1 个码元、3 个字节；直接当字节用会把光标插进字的中间
    let s = "a中文";
    assert_eq!(byte_offset_from_utf16(s, 0), 0);
    assert_eq!(byte_offset_from_utf16(s, 1), 1);
    assert_eq!(byte_offset_from_utf16(s, 2), 4);
    assert_eq!(byte_offset_from_utf16(s, 3), 7);
    // 超出范围夹到末尾，不能返回越界的偏移
    assert_eq!(byte_offset_from_utf16(s, 99), s.len());
}

#[test]
fn utf16_conversion_round_trips_through_the_buffer() {
    let b = buf("a中𝄞文");
    for byte in [0usize, 1, 4, 8, b.text().len()] {
        let units = b.utf16_offset(byte);
        assert_eq!(
            byte_offset_from_utf16(b.text(), units),
            byte,
            "{byte} 往返对不上"
        );
    }
}

#[test]
fn a_composition_is_painted_with_a_highlight_and_an_underline() {
    // 组合串必须一眼看得出还没提交，否则用户会以为已经输入完了
    use crate::ui::draw::{DrawCmd, DrawList};
    use crate::ui::layout::Rect;
    use crate::ui::theme;

    let mut b = buf("前后");
    b.set_cursor("前".len(), false);
    b.set_composition("zw", 2);
    let (shown, _) = b.display_text();
    let lay = layout(&shown, S, 500.0);

    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    let area = Rect::new(0.0, 0.0, 600.0, 400.0);
    paint(&mut list, area, &b, &lay, S, 0.0, true, &p);
    assert!(list.finish().is_ok());

    let tint = theme::mix(p.accent, p.area_main_default, 0.14);
    let underline: Vec<&Rect> = list
        .cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Rect { rect, color } if *color == p.accent => Some(rect),
            _ => None,
        })
        .collect();
    assert!(
        list.cmds()
            .iter()
            .any(|c| matches!(c, DrawCmd::Rect { color, .. } if *color == tint)),
        "组合串没有底色"
    );
    // 强调色的矩形有两个：下划线和光标。下划线是扁的
    assert!(
        underline.iter().any(|r| r.height() <= 2.0),
        "组合串没有下划线"
    );
    // 组合串本身画出来了
    assert!(list
        .cmds()
        .iter()
        .any(|c| matches!(c, DrawCmd::Text { text, .. } if text.contains("zw"))));
}

#[test]
fn the_caret_is_not_drawn_without_focus() {
    use crate::ui::draw::{DrawCmd, DrawList};
    use crate::ui::layout::Rect;
    use crate::ui::theme;

    let b = buf("内容");
    let lay = layout(b.text(), S, 500.0);
    let p = *theme::tokens().palette(false);
    let area = Rect::new(0.0, 0.0, 600.0, 400.0);

    let mut focused = DrawList::new();
    paint(&mut focused, area, &b, &lay, S, 0.0, true, &p);
    let mut blurred = DrawList::new();
    paint(&mut blurred, area, &b, &lay, S, 0.0, false, &p);

    let carets = |l: &DrawList| {
        l.cmds()
            .iter()
            .filter(|c| {
                matches!(c, DrawCmd::Caret { color, rect, .. }
                if *color == p.foreground && rect.width() <= CARET_WIDTH)
            })
            .count()
    };
    assert_eq!(carets(&focused), 1);
    assert_eq!(carets(&blurred), 0);
}

#[test]
fn a_selection_is_highlighted_across_the_lines_it_covers() {
    use crate::ui::draw::{DrawCmd, DrawList};
    use crate::ui::layout::Rect;
    use crate::ui::theme;

    let mut b = buf("第一行
第二行
第三行");
    b.set_cursor(0, false);
    b.set_cursor(b.text().len(), true);
    let lay = layout(b.text(), S, 500.0);
    let mut list = DrawList::new();
    let p = *theme::tokens().palette(false);
    paint(
        &mut list,
        Rect::new(0.0, 0.0, 600.0, 400.0),
        &b,
        &lay,
        S,
        0.0,
        true,
        &p,
    );

    let tint = theme::mix(p.accent, p.area_main_default, 0.22);
    let bands = list
        .cmds()
        .iter()
        .filter(|c| matches!(c, DrawCmd::Rect { color, .. } if *color == tint))
        .count();
    assert_eq!(bands, 3, "三行都该有选区底色");
}

#[test]
fn an_empty_buffer_lays_out_to_one_empty_line() {
    let l = layout("", S, 500.0);
    assert_eq!(l.lines.len(), 1);
    assert_eq!(l.lines[0].start, 0);
    assert_eq!(l.lines[0].end, 0);
    assert_eq!(l.locate(0, S), (0, 0.0));
}

#[test]
fn incremental_editor_layout_matches_full_layout_across_edits() {
    let style = crate::ui::theme::EDIT_STYLE;
    let width = 320.0;
    let mut text = String::from(
        "# Title\r\n\r\nFirst paragraph with some text that wraps nicely across multiple visual lines.\n\nSecond paragraph 中文与 emoji 🚀 测试。\n\nTail line",
    );
    let mut inc = layout(&text, style, width);

    let edits: Vec<(usize, usize, &str)> = vec![
        // Single-char insert inside wrapped paragraph
        (25, 25, "X"),
        // Multi-line insert creating new paragraphs
        (40, 40, "\nInserted line A\nInserted line B\n"),
        // Delete across paragraph boundary
        (10, 35, ""),
        // Insert at very end
        (text.len().min(60), text.len().min(60), "\nAppended tail\n"),
        // Replace entire middle with CJK
        (5, 18, "替换后的中文段落内容测试"),
    ];

    for (raw_start, raw_end, replacement) in edits {
        let mut start = raw_start.min(text.len());
        while start > 0 && !text.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = raw_end.min(text.len()).max(start);
        while end < text.len() && !text.is_char_boundary(end) {
            end += 1;
        }
        let mut next = text.clone();
        next.replace_range(start..end, replacement);
        inc.update_incremental(&text, &next, style, width);
        let full = layout(&next, style, width);
        assert_eq!(inc.lines, full.lines);
        assert!((inc.height - full.height).abs() < 0.01);
        for probe in [0, next.len() / 3, next.len() / 2, next.len()] {
            let mut p = probe;
            while p > 0 && !next.is_char_boundary(p) {
                p -= 1;
            }
            assert_eq!(inc.locate(p, style), full.locate(p, style));
        }
        text = next;
    }
}

#[test]
fn saved_fingerprint_tracks_dirty_reload_and_snapshot_without_duplicating_text() {
    let mut buf = TextBuffer::new("hello world");
    assert!(buf.matches_saved("hello world"));
    assert!(!buf.matches_saved("hello world!"));
    let snapshot = buf.clone();
    buf.insert("!");
    assert!(buf.dirty());
    buf.mark_saved();
    assert!(!buf.dirty());
    assert!(buf.matches_saved("!hello world"));
    buf.restore_edit_snapshot(snapshot);
    assert!(buf.dirty());
    buf.reload_from_disk("remote sync content");
    assert!(!buf.dirty());
    assert!(buf.matches_saved("remote sync content"));
}

#[test]
#[ignore = "manual large-file SourcePane benchmark; run in release with --ignored --nocapture"]
fn bench_large_file_incremental_source_edit() {
    let style = crate::ui::theme::EDIT_STYLE;
    let width = 760.0;
    let mut text = String::with_capacity(400_000);
    for i in 0..8_000 {
        text.push_str(&format!(
            "Line {i:05}: The quick brown fox jumps over the lazy dog — 墨池大文件源码性能基准。\n"
        ));
    }
    let mut inc = layout(&text, style, width);
    let mid = text.len() / 2;
    let mut mid_boundary = mid;
    while !text.is_char_boundary(mid_boundary) {
        mid_boundary += 1;
    }

    let t0 = std::time::Instant::now();
    let mut next = text.clone();
    next.insert(mid_boundary, 'A');
    let full = layout(&next, style, width);
    let full_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t1 = std::time::Instant::now();
    inc.update_incremental(&text, &next, style, width);
    let inc_ms = t1.elapsed().as_secs_f64() * 1000.0;

    assert_eq!(inc.lines.len(), full.lines.len());
    println!(
        "Large source file (8,000 lines, {} bytes): full={:.2} ms, incremental={:.3} ms, speedup={:.1}x",
        next.len(),
        full_ms,
        inc_ms,
        full_ms / inc_ms.max(0.0001)
    );
    assert!(inc_ms < full_ms);
}

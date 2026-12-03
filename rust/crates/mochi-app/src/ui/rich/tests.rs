use super::*;

#[test]
fn shared_mapping_survives_original_source_drop_and_independent_rebasing() {
    let source = String::from("**中文🙂** 与 $x^2$ 和 \\*转义");
    let map = Mapping::inline(&source, 0..source.len());
    let expected = map
        .units
        .iter()
        .map(|unit| (unit.source, unit.text.as_str().to_owned()))
        .collect::<Vec<_>>();
    let mut moved = map.clone();
    assert!(Rc::ptr_eq(&map.units.data, &moved.units.data));
    drop(source);
    moved.rebase(123);
    assert_eq!(
        map.units
            .iter()
            .map(|unit| (unit.source, unit.text.as_str().to_owned()))
            .collect::<Vec<_>>(),
        expected
    );
    moved.rebase(-123);
    drop(map);
    assert_eq!(
        moved
            .units
            .iter()
            .map(|unit| (unit.source, unit.text.as_str().to_owned()))
            .collect::<Vec<_>>(),
        expected
    );
    assert!(moved.units.iter().any(|unit| unit.text == "$x^2$"));
}

#[test]
fn rebasing_cached_mapping_moves_hidden_wrappers_with_visible_units() {
    let source = "**中文** and [link](note.md)";
    let prefix = "前一段\n\n";
    let combined = format!("{prefix}{source}");
    let mut cached = Mapping::inline(source, 0..source.len());
    cached.rebase(prefix.len() as isize);
    let fresh = Mapping::inline(&combined, prefix.len()..combined.len());
    assert_eq!(cached.wrappers, fresh.wrappers);
    assert_eq!((cached.start, cached.end), (fresh.start, fresh.end));
    assert_eq!(
        cached
            .units
            .iter()
            .map(|u| (u.source, u.text.as_str().to_owned()))
            .collect::<Vec<_>>(),
        fresh
            .units
            .iter()
            .map(|u| (u.source, u.text.as_str().to_owned()))
            .collect::<Vec<_>>()
    );
}

#[test]
fn composing_with_prior_edits_keeps_the_real_undo_history_intact() {
    let original = "**中文** tail";
    let mut buffer = TextBuffer::new(original);
    buffer.set_cursor(buffer.text().len(), false);
    buffer.insert(" first edit");
    let edited = buffer.text().to_owned();
    let at = edited.find("中文").unwrap();
    buffer.set_cursor(at, false);
    buffer.set_cursor(at + "中文".len(), true);
    compose(&mut buffer, "输入😀", "输入😀".len());
    assert!(buffer.display_text().0.contains("输入😀"));
    buffer.cancel_composition();
    assert_eq!(buffer.text(), edited);
    assert!(buffer.undo());
    assert_eq!(buffer.text(), original);
}

fn selected(source: &str, range: Range<usize>) -> TextBuffer {
    let mut b = TextBuffer::new(source);
    b.set_cursor(range.start, false);
    b.set_cursor(range.end, true);
    b
}

#[test]
fn selected_markdown_keeps_adjacent_editor_paragraphs_separate() {
    for (newline, expected) in [("\n", "a\n\nb"), ("\r\n", "a\r\n\r\nb")] {
        let source = format!("a{newline}b");
        let buffer = selected(&source, 0..source.len());
        let selection = buffer.selection();
        assert_eq!(selected_markdown(&buffer), expected);
        assert_eq!(buffer.text(), source);
        assert_eq!(buffer.selection(), selection);
    }
}

#[test]
fn selected_markdown_restores_prefixes_when_copying_multiple_list_items() {
    let source = "- 一\n- 二";
    let start = source.find('一').unwrap();
    let end = source.find('二').unwrap() + '二'.len_utf8();
    let buffer = selected(source, start..end);
    assert_eq!(selected_markdown(&buffer), "- 一\n- 二");
    assert_eq!(buffer.text(), source);
}

#[test]
fn selected_markdown_fences_partial_code_with_language_and_safe_marker() {
    let source = "```rust\nlet s = \"```\";\n后文\n```\n尾";
    let start = source.find("let").unwrap();
    let end = source.find("\n后文").unwrap();
    let buffer = selected(source, start..end);
    assert_eq!(
        selected_markdown(&buffer),
        "````rust\nlet s = \"```\";\n````"
    );
    assert_eq!(buffer.text(), source);
}

#[test]
fn selected_markdown_strips_container_shell_and_keeps_nested_marks() {
    let source =
        "<details open>\r\n<summary>标题</summary>\r\n<u>**内😀**</u>\r\n</details>\r\n后文";
    let body_start = source.find('内').unwrap();
    let body_end = body_start + "内😀".len();
    let partial = selected(source, body_start..body_end);
    assert_eq!(selected_markdown(&partial), "<u>**内😀**</u>");
    assert_eq!(partial.text(), source);

    let parsed = super::super::document::parse_ranged(source);
    let container = parsed
        .blocks
        .iter()
        .find_map(|block| match &block.block {
            Block::Container(panel) => Some(panel),
            _ => None,
        })
        .unwrap();
    let whole = selected(source, container.header.start..container.footer.end);
    assert_eq!(selected_markdown(&whole), "标题\r\n\r\n<u>**内😀**</u>\r\n");
    assert_eq!(whole.text(), source);
}

#[test]
fn selected_code_inside_a_container_keeps_literal_markdown() {
    let source = "<details open>\n<summary>代码示例</summary>\n```rust\nlet s = \"**literal**\";\n```\n</details>";
    let start = source.find("let s").unwrap();
    let end = start + "let s = \"**literal**\";".len();
    let buffer = selected(source, start..end);
    let copied = selected_markdown(&buffer);
    assert_eq!(copied, "```rust\nlet s = \"**literal**\";\n```");
    let whole = selected(source, 0..source.len());
    let copied = selected_markdown(&whole);
    assert!(copied.starts_with("代码示例\n\n"));
    assert!(copied.contains("```rust\nlet s = \"**literal**\";\n```"));
    assert!(!copied.contains("</details>"));
    assert_eq!(whole.text(), source);
}

#[test]
fn formatted_copy_excludes_hidden_frontmatter() {
    let source = "---\ntitle: metadata\n---\n\n**可见正文**";
    let buffer = selected(source, 0..source.len());
    let copied = selected_markdown(&buffer);
    assert!(!copied.contains("metadata"));
    assert!(copied.contains("**可见正文**"));
    assert_eq!(buffer.text(), source);
}

#[test]
fn maps_styled_unicode_links_and_aliases_to_their_label_not_target() {
    for (source, label) in [
        ("**中文😀**", "中文😀"),
        ("[[alias-target|alias]]", "alias"),
        ("<span style=\"color: red\">red</span>", "red"),
        ("[label](label.md)", "label"),
    ] {
        let map = Mapping::inline(source, 0..source.len());
        let start = source.rfind(label).unwrap();
        let start = if source.starts_with('[') && !source.starts_with("[[") {
            1
        } else {
            start
        };
        assert_eq!(map.start, start, "{source}");
        for u in &map.units {
            assert_eq!(u.text.as_str(), &source[u.source.clone()]);
        }
        assert_eq!(
            map.units
                .iter()
                .map(|u| u.text.as_str())
                .collect::<String>(),
            label
        );
    }
}

#[test]
fn partial_deletion_preserves_paired_syntax_and_undo() {
    let source = "**hello** world";
    let mut b = selected(source, 3..11);
    insert(&mut b, "");
    assert_eq!(b.text(), "**h**orld");
    assert!(b.undo());
    assert_eq!(b.text(), source);
    assert_eq!(b.selection(), (3, 11));
    assert!(b.redo());
    assert_eq!(b.text(), "**h**orld");
}

#[test]
fn replacement_across_html_closers_preserves_the_remaining_style() {
    let source = "<u>hello</u> world";
    let mut b = selected(source, 4..14);
    insert(&mut b, "中");
    assert_eq!(b.text(), "<u>h中</u>orld");
}

#[test]
fn deleting_all_visible_text_removes_markers_and_link_targets() {
    for source in [
        "**中文**",
        "[中文](note.md)",
        "<u>中文</u>",
        "<mark><u>中文</u></mark>",
    ] {
        let start = source.find("中文").unwrap();
        let mut b = selected(source, start..start + 6);
        insert(&mut b, "");
        assert_eq!(b.text(), "", "{source}");
        assert!(b.undo());
        assert_eq!(b.text(), source);
    }
}

#[test]
fn backspace_at_mark_end_deletes_a_character_and_then_the_empty_mark() {
    let mut b = selected("**中😀**", 9..9);
    let parsed = super::super::document::parse_ranged(b.text());
    delete(&mut b, true, &parsed);
    assert_eq!(b.text(), "**中**");
    let parsed = super::super::document::parse_ranged(b.text());
    delete(&mut b, true, &parsed);
    assert_eq!(b.text(), "");
}

#[test]
fn deleting_last_character_consumes_its_persisted_marker_without_reparsing() {
    let marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
    let next_marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000002 -->";
    let source = format!("{marker}\r\n中\r\n{next_marker}\r\n后");
    let at = source.find('中').unwrap() + '中'.len_utf8();
    let mut buffer = selected(&source, at..at);
    let parsed = super::super::document::parse_ranged(buffer.text());
    super::super::document::reset_parse_count();
    delete(&mut buffer, true, &parsed);
    assert_eq!(
        buffer.text(),
        format!("{next_marker}\r\n后"),
        "the removed block's marker/newline must not become an orphan"
    );
    assert_eq!(super::super::document::parse_count(), 0);
    let document = mochi_blocks::model::Document::import("editor", buffer.text()).unwrap();
    assert_eq!(
        document.blocks[0].id.as_str(),
        "block_00000000-0000-4000-8000-000000000002"
    );
}

#[test]
fn merging_marked_paragraphs_consumes_only_the_merged_block_markers() {
    let one = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
    let two = "<!-- mochi:block block_00000000-0000-4000-8000-000000000002 -->";
    let three = "<!-- mochi:block block_00000000-0000-4000-8000-000000000003 -->";
    let source = format!("{one}\n甲\n{two}\n乙\n{three}\n丙");
    let at = source.find("乙").unwrap();
    let mut buffer = selected(&source, at..at);
    let parsed = super::super::document::parse_ranged(buffer.text());
    delete(&mut buffer, true, &parsed);
    assert_eq!(buffer.text(), format!("{one}\n甲乙\n{three}\n丙"));
    let at = buffer.text().find("丙").unwrap();
    buffer.set_cursor(at, false);
    let parsed = super::super::document::parse_ranged(buffer.text());
    delete(&mut buffer, true, &parsed);
    assert_eq!(buffer.text(), format!("{one}\n甲乙丙"));
    let document = mochi_blocks::model::Document::import("editor", buffer.text()).unwrap();
    assert_eq!(document.blocks.len(), 1);
    assert_eq!(
        document.blocks[0].id.as_str(),
        "block_00000000-0000-4000-8000-000000000001"
    );
}

#[test]
fn entering_at_a_marked_block_start_moves_the_marker_with_the_old_content() {
    let marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
    for (source, body, expected_prefix) in [
        (
            format!("{marker}\r\n中文"),
            "中文",
            format!("\r\n{marker}\r\n"),
        ),
        (
            format!("{marker}\n- 中文"),
            "中文",
            format!("- \n{marker}\n- "),
        ),
    ] {
        let at = source.find(body).unwrap();
        let mut buffer = selected(&source, at..at);
        enter(&mut buffer, false);
        assert!(
            buffer.text().starts_with(&expected_prefix),
            "marker moved across the new block boundary: {}",
            buffer.text()
        );
        let document = mochi_blocks::model::Document::import("editor", buffer.text()).unwrap();
        let block = document
            .blocks
            .iter()
            .find(|block| block.id.as_str() == "block_00000000-0000-4000-8000-000000000001")
            .unwrap();
        assert!(block.content.contains(body));
    }
}

#[test]
fn deleting_formula_and_divider_consumes_their_markers() {
    let marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
    for body in ["$$x^2$$", "---"] {
        let source = format!("{marker}\n{body}\n后文");
        let at = source.find(body).unwrap();
        let mut buffer = selected(&source, at..at);
        let parsed = super::super::document::parse_ranged(buffer.text());
        delete(&mut buffer, false, &parsed);
        assert_eq!(buffer.text(), "\n后文", "{body}");
        assert!(!buffer.text().contains("mochi:block"));
        mochi_blocks::model::Document::import("editor", buffer.text()).unwrap();
    }
}

#[test]
fn copying_a_marked_document_never_leaks_hidden_ids() {
    let one = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
    let two = "<!-- mochi:block block_00000000-0000-4000-8000-000000000002 -->";
    let source = format!("{one}\r\n中文\r\n{two}\r\n<u>表格</u>");
    let buffer = selected(&source, 0..source.len());
    let copied = selected_markdown(&buffer);
    assert!(!copied.contains("mochi:block"));
    assert!(copied.contains("中文"));
    assert!(copied.contains("<u>表格</u>"));
    assert_eq!(buffer.text(), source);
}

#[test]
fn typing_from_ctrl_home_skips_a_leading_marker_without_reparsing() {
    let marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000001 -->";
    let source = format!("{marker}\n正文");
    let mut buffer = TextBuffer::new(&source);
    let parsed = super::super::document::parse_ranged(buffer.text());
    super::super::document::reset_parse_count();
    insert_parsed(&mut buffer, "前", &parsed);
    assert_eq!(
        buffer.text(),
        format!("{marker}\n前正文"),
        "input at byte zero must remain in the marked original block"
    );
    assert_eq!(super::super::document::parse_count(), 0);
    let document = mochi_blocks::model::Document::import("editor", buffer.text()).unwrap();
    assert_eq!(
        document.blocks[0].id.as_str(),
        "block_00000000-0000-4000-8000-000000000001"
    );
}

#[test]
fn list_enter_continues_and_empty_enter_exits_with_one_undo() {
    for (source, expected) in [
        ("- 一", "- 一\n- "),
        ("2. 二", "2. 二\n3. "),
        ("- [x] 任务", "- [x] 任务\n- [ ] "),
        ("> 引用", "> 引用\n> "),
    ] {
        let mut b = selected(source, source.len()..source.len());
        enter(&mut b, false);
        assert_eq!(b.text(), expected);
        enter(&mut b, false);
        assert!(
            !b.text().ends_with("- ") && !b.text().ends_with("> ") && !b.text().ends_with("3. ")
        );
        assert!(b.undo());
        assert_eq!(b.text(), expected);
    }
}

#[test]
fn enter_splits_a_mark_and_exits_headings_at_the_end() {
    let mut b = selected("**abcd**", 4..4);
    enter(&mut b, false);
    assert_eq!(b.text(), "**ab**\n**cd**");
    let mut b = selected("# **标题**", 10..10);
    enter(&mut b, false);
    assert_eq!(b.text(), "# **标题**\n");
}

#[test]
fn join_paragraphs_and_lift_list_preserve_frontmatter() {
    let source = "---\ntitle: 保留\n---\n前段\n\n- 后段";
    let at = source.find("后段").unwrap();
    let mut b = selected(source, at..at);
    delete(&mut b, true, &super::super::document::parse_ranged(source));
    assert_eq!(b.text(), source.replace("- 后段", "后段"));
    let parsed = super::super::document::parse_ranged(b.text());
    delete(&mut b, true, &parsed);
    assert_eq!(b.text(), source.replace("前段\n\n- 后段", "前段\n后段"));
    let parsed = super::super::document::parse_ranged(b.text());
    delete(&mut b, true, &parsed);
    assert_eq!(b.text(), source.replace("前段\n\n- 后段", "前段后段"));
}

#[test]
fn blank_line_deletion_removes_only_one_boundary_and_can_be_undone() {
    for newline in ["\n", "\r\n"] {
        for (prefix, suffix) in [
            ("", ""),
            ("**前文**", "后文"),
            ("---\ntitle: 保留\n---\n前文", ""),
        ] {
            for backward in [false, true] {
                let source = format!("{prefix}{}{suffix}", newline.repeat(3));
                let at = prefix.len() + if backward { newline.len() * 3 } else { 0 };
                let mut buffer = selected(&source, at..at);
                for remaining in (0..3).rev() {
                    let before = buffer.text().to_owned();
                    let cursor = buffer.cursor();
                    let parsed = super::super::document::parse_ranged(&before);
                    delete(&mut buffer, backward, &parsed);
                    let expected = format!("{prefix}{}{suffix}", newline.repeat(remaining));
                    assert_eq!(buffer.text(), expected);
                    assert_eq!(
                        buffer.cursor(),
                        cursor - if backward { newline.len() } else { 0 }
                    );
                    assert!(buffer.undo());
                    assert_eq!(buffer.text(), before);
                    assert_eq!(buffer.cursor(), cursor);
                    assert!(buffer.redo());
                    assert_eq!(buffer.text(), expected);
                }
            }
        }
    }
}

#[test]
fn typing_marks_do_not_turn_into_horizontal_rules() {
    let mut b = TextBuffer::new("");
    apply_format(&mut b, super::super::format::Format::Bold);
    let live = super::super::live::layout(b.text(), Some(b.cursor()), 400.0, &|_| None);
    assert!(live.caret(b.cursor()).is_some());
    assert!(!live
        .parsed
        .blocks
        .iter()
        .any(|b| matches!(b.block, Block::Divider)));
    insert(&mut b, "中文");
    assert_eq!(
        text::parse_inline(b.text())[0].emphasis.base(),
        text::Emphasis::Bold
    );
}

#[test]
fn ime_replacement_can_cancel_without_data_loss_and_commit_in_one_undo() {
    let source = "**hello** world";
    let mut b = selected(source, 3..11);
    compose(&mut b, "zhongwen", 8);
    assert_eq!(b.text(), source);
    assert!(!b.dirty());
    assert_eq!(b.display_text().0, "**hzhongwen**orld");
    b.cancel_composition();
    assert_eq!(b.text(), source);
    assert_eq!(b.selection(), (3, 11));
    compose(&mut b, "zhongwen", 8);
    b.cancel_composition();
    insert(&mut b, "中文😀");
    assert_eq!(b.text(), "**h中文😀**orld");
    b.undo();
    assert_eq!(b.text(), source);
    assert_eq!(b.selection(), (3, 11));
}

#[test]
fn nested_mark_rendering_mapping_and_deletion_agree() {
    for source in ["***中文***", "**加粗和*斜体***", "<u>**中文**</u>"] {
        let map = Mapping::inline(source, 0..source.len());
        let shown = text::parse_inline(source)
            .iter()
            .map(|r| r.text.as_str())
            .collect::<String>();
        assert!(!shown.contains('*'), "{shown}");
        assert_eq!(
            map.units
                .iter()
                .map(|u| u.text.as_str())
                .collect::<String>(),
            shown
        );
        let mut b = selected(source, map.start..map.end);
        insert(&mut b, "");
        assert_eq!(b.text(), "", "{source}");
    }
}

#[test]
fn enter_at_both_edges_of_a_mark_preserves_the_pair() {
    let mut b = selected("**bold** tail", 6..6);
    enter(&mut b, false);
    assert_eq!(b.text(), "**bold**\n tail");
    let mut b = selected("**bold** tail", 2..2);
    enter(&mut b, false);
    assert_eq!(b.text(), "\n**bold** tail");
}

#[test]
fn toggling_existing_bold_preserves_text_on_both_sides() {
    for source in ["**abcdef**", "<strong>abcdef</strong>"] {
        let at = source.find('c').unwrap();
        let mut b = selected(source, at..at + 2);
        apply_format(&mut b, super::super::format::Format::Bold);
        let spans = text::parse_inline(b.text());
        assert_eq!(
            spans.iter().map(|r| r.text.as_str()).collect::<String>(),
            "abcdef"
        );
        assert!(spans
            .iter()
            .any(|r| r.text == "cd" && r.emphasis == text::Emphasis::None));
        b.undo();
        assert_eq!(b.text(), source);
    }
}

#[test]
fn italic_selection_uses_stable_rich_markup_and_keeps_text_visible() {
    let source = "前文 selected text 后文";
    let start = source.find("selected").unwrap();
    let end = start + "selected text".len();
    let mut b = selected(source, start..end);
    apply_format(&mut b, super::super::format::Format::Italic);
    assert_eq!(b.text(), "前文 <em>selected text</em> 后文");
    assert_eq!(b.selected_text(), "selected text");
    assert_eq!(
        text::parse_inline(b.text())
            .iter()
            .map(|span| span.text.as_str())
            .collect::<String>(),
        source
    );
    apply_format(&mut b, super::super::format::Format::Italic);
    assert_eq!(b.text(), source);
}

#[test]
fn italic_markup_keeps_an_entire_cjk_paragraph_visible() {
    let source = "提示词与 Skills";
    let mut buffer = selected(source, 0..source.len());
    apply_format(&mut buffer, super::super::format::Format::Italic);
    let parsed = super::super::document::parse_ranged(buffer.text());
    let layout =
        super::super::document::layout_editor(&parsed.blocks, buffer.text(), None, 600.0, &|_| {
            None
        });
    let visible = layout
        .lines
        .iter()
        .flat_map(|line| line.runs.iter())
        .map(|run| run.text.as_str())
        .collect::<String>();
    assert_eq!(visible, source);
    assert!(layout
        .lines
        .iter()
        .flat_map(|line| &line.runs)
        .any(|run| { run.emphasis.base() == super::super::text::Emphasis::Italic }));
}

#[test]
fn container_boundaries_remain_paired_during_editing() {
    for newline in ["\n", "\r\n"] {
        let source = [
            "before",
            ":::mochi-highlight title=\"Tips\"",
            "inside",
            ":::",
            "after",
        ]
        .join(newline);
        for (at, backwards) in [
            (source.find("inside").unwrap() + 6, false),
            (source.find("after").unwrap(), true),
        ] {
            let mut b = selected(&source, at..at);
            delete(
                &mut b,
                backwards,
                &super::super::document::parse_ranged(&source),
            );
            assert_eq!(b.text(), source, "deletion crossed a container boundary");
        }
        let at = source.find("inside").unwrap();
        let mut b = selected(&source, at..at);
        delete(&mut b, true, &super::super::document::parse_ranged(&source));
        assert_eq!(b.text(), ["before", "inside", "after"].join(newline));
        b.undo();
        assert_eq!(b.text(), source);
        for range in [0..at + 2, at + 2..source.len()] {
            let mut b = selected(&source, range);
            insert(&mut b, "new");
            assert_eq!(
                super::super::containers::scan(b.text()).len(),
                1,
                "{}",
                b.text()
            );
            b.undo();
            assert_eq!(b.text(), source);
        }
    }
}

#[test]
fn typing_and_composing_on_closed_header_open_its_body_atomically() {
    let source = "<details>\n<summary>标题</summary>\n正文\n</details>";
    let mut b = selected(source, 0..0);
    compose(&mut b, "中文", 6);
    assert_eq!(b.text(), source);
    assert!(b.display_text().0.contains("<details open>"));
    b.cancel_composition();
    insert(&mut b, "中文");
    assert!(b.text().contains("中文正文\n</details>"));
    assert_eq!(super::super::containers::scan(b.text()).len(), 1);
    b.undo();
    assert_eq!(b.text(), source);
}

#[test]
fn escaped_punctuation_is_deleted_with_its_escape() {
    let mut b = selected("\\*tail", 2..2);
    let parsed = super::super::document::parse_ranged(b.text());
    delete(&mut b, true, &parsed);
    assert_eq!(b.text(), "tail");
    b.undo();
    assert_eq!(b.text(), "\\*tail");
    let source = "[a\\[b\\]](note.md)";
    let map = Mapping::inline(source, 0..source.len());
    assert_eq!(
        map.units
            .iter()
            .map(|u| u.text.as_str())
            .collect::<String>(),
        "a[b]"
    );
}

fn assert_inline_mapping_contract(source: &str, expected: &str) -> Mapping {
    let parsed = text::parse_inline_document(source);
    let rendered = parsed
        .spans
        .iter()
        .map(|span| span.run.text.as_str())
        .collect::<String>();
    assert_eq!(rendered, expected, "rendering {source:?}");

    let mut expected_units = Vec::new();
    let mut visible = 0;
    for span in &parsed.spans {
        let raw = &source[span.source.clone()];
        if raw == span.run.text {
            for (at, ch) in raw.char_indices() {
                let start = span.source.start + at;
                expected_units.push((
                    start..start + ch.len_utf8(),
                    ch.to_string(),
                    visible..visible + 1,
                ));
                visible += 1;
            }
        } else if !span.run.text.is_empty() {
            let count = span.run.text.chars().count();
            expected_units.push((
                span.source.clone(),
                span.run.text.clone(),
                visible..visible + count,
            ));
            visible += count;
        }
    }

    let map = Mapping::inline(source, 0..source.len());
    let actual_units = map
        .units
        .iter()
        .map(|unit| (unit.source, unit.text.as_str().to_owned(), unit.visible))
        .collect::<Vec<_>>();
    assert_eq!(actual_units, expected_units, "source units for {source:?}");
    assert_eq!(
        actual_units
            .iter()
            .map(|(_, text, _)| text.as_str())
            .collect::<String>(),
        expected,
        "mapped text for {source:?}"
    );

    let mut parsed_wrappers = parsed.wrappers;
    parsed_wrappers.sort_by_key(|(full, body)| (full.start, full.end, body.start, body.end));
    let mut mapped_wrappers = map
        .wrappers
        .iter()
        .map(|wrapper| (wrapper.full, wrapper.body))
        .collect::<Vec<_>>();
    mapped_wrappers.sort_by_key(|(full, body)| (full.start, full.end, body.start, body.end));
    assert_eq!(mapped_wrappers, parsed_wrappers, "wrappers for {source:?}");

    assert_eq!(
        visible,
        expected.chars().count(),
        "visible count for {source:?}"
    );
    for index in 0..=visible {
        let source_at = map.source_at(index);
        assert!(
            source.is_char_boundary(source_at),
            "caret boundary {source_at} in {source:?}"
        );
        assert_eq!(
            map.visible_at(source_at),
            index,
            "caret round trip for {source:?} at {index}"
        );
    }
    map
}

#[test]
fn inline_render_mapping_caret_and_selection_cover_rich_syntax() {
    let cases = [
        ("intraword and whitespace", "foo_bar_baz and x * y", "foo_bar_baz and x * y"),
        ("CJK adjacency", "前**中文重点**后", "前中文重点后"),
        ("highlight marks", "前 ==重点内容== 后", "前 重点内容 后"),
        (
            "nested link label",
            "[**中文 _标签_**](https://example.test/path \"说明\")",
            "中文 标签",
        ),
        (
            "URL, title, angle URL and inkcove URL",
            "[网页](https://example.test/path \"标题\") <https://example.test/a> inkcove://note/中文",
            "网页 https://example.test/a inkcove://note/中文",
        ),
        (
            "HTML anchor",
            "<a href=\"https://example.test\"><strong>锚点内容</strong></a>",
            "锚点内容",
        ),
        ("sup and sub", "H<sup>2</sup>O + CO<sub>2</sub>", "H2O + CO2"),
        (
            "raw code and kbd",
            "`<b>&amp;</b>` <kbd>Ctrl+&lt;K&gt;</kbd>",
            "<b>&amp;</b> Ctrl+&lt;K&gt;",
        ),
        ("unequal inner ticks", "`a``b`", "a``b"),
        ("longer inner ticks", "``a```b``", "a```b"),
        ("Unicode code", "前 `中``🙂é` 后", "前 中``🙂é 后"),
        ("unclosed tick runs", "前 ```a``🙂 后", "前 ```a``🙂 后"),
        ("entities and emoji", "中 &amp; &#x1F642; 🙂", "中 & 🙂 🙂"),
        ("br line breaks", "甲<br/>乙<br>丙", "甲\n乙\n丙"),
    ];

    for (name, source, expected) in cases {
        let map = assert_inline_mapping_contract(source, expected);
        let visible_count = expected.chars().count();
        let mut buffer = TextBuffer::new(source);
        let start = map.source_at(0);
        let end = map.source_at(visible_count);
        buffer.set_cursor(start, false);
        buffer.set_cursor(end, true);
        let live = super::super::live::layout(source, Some(start), 900.0, &|_| None);
        assert_eq!(
            live.selected_text(&buffer),
            expected,
            "full selection: {name}"
        );

        if visible_count > 1 {
            let partial_start = map.source_at(1);
            let partial_end = map.source_at(visible_count - 1);
            buffer.set_cursor(partial_start, false);
            buffer.set_cursor(partial_end, true);
            let partial = expected
                .chars()
                .skip(1)
                .take(visible_count - 2)
                .collect::<String>();
            assert_eq!(
                live.selected_text(&buffer),
                partial,
                "partial selection: {name}"
            );
        }

        for index in 0..=visible_count {
            let at = map.source_at(index);
            let caret = live.caret(at).unwrap();
            let hit = live.hit(source, caret.left, (caret.top + caret.bottom) / 2.0);
            assert_eq!(
                hit,
                Some(at),
                "caret hit in {name} at visible boundary {index}"
            );
        }
    }
}

#[test]
fn inline_code_combining_marks_keep_exact_source_mapping_and_selection() {
    let source = "前 `中``🙂e\u{301}` 后";
    let expected = "前 中``🙂e\u{301} 后";
    let map = assert_inline_mapping_contract(source, expected);
    let boundaries = [0, 3, 5, 8, 9, 10, 14, 15, 18, 19, 22];
    for (visible, at) in boundaries.into_iter().enumerate() {
        assert_eq!(map.source_at(visible), at);
        assert_eq!(map.visible_at(at), visible);
    }

    // 组合字符共享视觉位置，源码映射仍须保留每个 UTF-8 字符边界。
    let live = super::super::live::layout(source, Some(map.start), 900.0, &|_| None);
    let mut buffer = selected(source, 5..17);
    assert_eq!(live.selected_text(&buffer), "中``🙂e\u{301}");
    buffer.set_cursor(map.start, false);
    buffer.set_cursor(map.end, true);
    assert_eq!(live.selected_text(&buffer), expected);
}

#[test]
fn inline_code_rendering_mapping_and_wrapper_bounds_share_the_parser() {
    for (source, expected, full, body) in [
        ("text `**raw**` tail", "text **raw** tail", 5..14, 6..13),
        ("`🙂`", "🙂", 0..6, 1..5),
        ("`a``b`", "a``b", 0..6, 1..5),
        ("``a```b``", "a```b", 0..9, 2..7),
        ("`中``🙂`", "中``🙂", 0..11, 1..10),
        ("````", "", 0..4, 2..2),
        ("````raw````", "raw", 0..11, 4..7),
        ("````raw", "raw", 0..4, 2..2),
    ] {
        let parsed = text::parse_inline_document(source);
        assert_eq!(
            parsed
                .spans
                .iter()
                .map(|span| span.run.text.as_str())
                .collect::<String>(),
            expected,
            "rendered {source:?}"
        );
        let map = assert_inline_mapping_contract(source, expected);
        let code = parsed
            .spans
            .iter()
            .find(|span| span.run.emphasis.base() == text::Emphasis::Code)
            .unwrap_or_else(|| panic!("missing code run in {source:?}"));
        assert_eq!(
            &source[code.start..code.end],
            &source[full.clone()],
            "full code range"
        );
        assert_eq!(
            &source[code.source.clone()],
            &source[body.clone()],
            "code source body"
        );
        let wrapper = map
            .wrappers
            .iter()
            .find(|wrapper| wrapper.full == full)
            .unwrap_or_else(|| panic!("missing code wrapper in {source:?}"));
        assert_eq!(wrapper.body, body, "mapped code body in {source:?}");
    }
}

#[test]
fn empty_inline_code_keeps_the_middle_caret_when_typing_and_undoing() {
    let source = "````";
    let map = assert_inline_mapping_contract(source, "");
    assert_eq!((map.start, map.end), (2, 2));
    assert_eq!(map.source_at(0), 2);

    let mut buffer = TextBuffer::new(source);
    buffer.set_cursor(map.source_at(0), false);
    insert(&mut buffer, "中`🙂");
    assert_eq!(buffer.text(), "``中`🙂``");
    assert_inline_mapping_contract(buffer.text(), "中`🙂");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
    assert_eq!(buffer.cursor(), 2);
    assert!(buffer.redo());
    assert_eq!(buffer.text(), "``中`🙂``");
}

#[test]
fn rich_partial_backspace_and_full_delete_undo_keep_syntax_atomic() {
    let cases = [
        ("intraword/whitespace", "foo_bar_baz and x * y", "foo_bar_baz and x * y", 1),
        ("CJK", "前**中文重点**后", "前中文重点后", 2),
        ("==", "==重要文字==", "重要文字", 2),
        (
            "nested label and titled URL",
            "[**中文 _标签_**](https://example.test/path \"说明\")",
            "中文 标签",
            3,
        ),
        (
            "URL title angle and inkcove",
            "[网页](<https://example.test/a b> \"标题\") <https://example.test/a> inkcove://note/中文",
            "网页 https://example.test/a inkcove://note/中文",
            1,
        ),
        (
            "HTML anchor",
            "<a href=\"https://example.test\"><strong>锚点内容</strong></a>",
            "锚点内容",
            2,
        ),
        ("sup/sub", "<sup>123</sup><sub>abc</sub>", "123abc", 1),
        ("raw code", "`a<z>&amp;b`", "a<z>&amp;b", 2),
        ("ticks inside code", "`中``🙂`", "中``🙂", 1),
        ("raw kbd", "<kbd>Ctrl+Key</kbd>", "Ctrl+Key", 5),
        ("entity and emoji", "A&amp;&#x1F642;🙂B", "A&🙂🙂B", 1),
        ("br as a line break", "甲<br/>乙", "甲\n乙", 1),
    ];

    for (name, source, expected, remove_index) in cases {
        let map = assert_inline_mapping_contract(source, expected);
        let unit = map
            .units
            .iter()
            .find(|unit| unit.visible.start <= remove_index && remove_index < unit.visible.end)
            .unwrap_or_else(|| panic!("missing visible unit {remove_index} in {name}"));
        let partial_source = format!(
            "{}{}",
            &source[..unit.source.start],
            &source[unit.source.end..]
        );

        let mut selected_buffer = selected(source, unit.source.clone());
        insert(&mut selected_buffer, "");
        assert_eq!(
            selected_buffer.text(),
            partial_source,
            "partial selection: {name}"
        );
        assert!(selected_buffer.undo(), "partial undo: {name}");
        assert_eq!(
            selected_buffer.text(),
            source,
            "partial undo source: {name}"
        );
        assert_eq!(
            selected_buffer.selection(),
            (unit.source.start, unit.source.end)
        );
        assert!(selected_buffer.redo(), "partial redo: {name}");
        assert_eq!(
            selected_buffer.text(),
            partial_source,
            "partial redo source: {name}"
        );

        let parsed = super::super::document::parse_ranged(source);
        let cursor = unit.source.end;
        let mut backspace = TextBuffer::new(source);
        backspace.set_cursor(cursor, false);
        delete(&mut backspace, true, &parsed);
        assert_eq!(backspace.text(), partial_source, "backspace: {name}");
        assert!(backspace.undo(), "backspace undo: {name}");
        assert_eq!(backspace.text(), source, "backspace undo source: {name}");
        assert_eq!(backspace.cursor(), cursor, "backspace undo caret: {name}");
        assert!(backspace.redo(), "backspace redo: {name}");
        assert_eq!(
            backspace.text(),
            partial_source,
            "backspace redo source: {name}"
        );

        let cursor = unit.source.start;
        let mut forward_delete = TextBuffer::new(source);
        forward_delete.set_cursor(cursor, false);
        delete(&mut forward_delete, false, &parsed);
        assert_eq!(forward_delete.text(), partial_source, "delete: {name}");
        assert!(forward_delete.undo(), "delete undo: {name}");
        assert_eq!(forward_delete.text(), source, "delete undo source: {name}");
        assert_eq!(forward_delete.cursor(), cursor, "delete undo caret: {name}");
        assert!(forward_delete.redo(), "delete redo: {name}");
        assert_eq!(
            forward_delete.text(),
            partial_source,
            "delete redo source: {name}"
        );

        let mut full = selected(source, map.start..map.end);
        insert(&mut full, "");
        assert_eq!(full.text(), "", "full delete: {name}");
        assert!(full.undo(), "full undo: {name}");
        assert_eq!(full.text(), source, "full undo source: {name}");
        assert_eq!(
            full.selection(),
            (map.start, map.end),
            "full undo selection: {name}"
        );
        assert!(full.redo(), "full redo: {name}");
        assert_eq!(full.text(), "", "full redo: {name}");
    }
}

#[test]
fn formatting_across_inline_breaks_preserves_tag_spelling_and_undo() {
    let source = "甲<br/>乙";
    let bold_source = "**甲<br/>乙**";
    let mut buffer = selected(source, 0..source.len());
    apply_format(&mut buffer, crate::ui::format::Format::Bold);
    assert_eq!(buffer.text(), bold_source);
    let runs = text::parse_inline(buffer.text());
    assert_eq!(
        runs.iter().map(|run| run.text.as_str()).collect::<String>(),
        "甲\n乙"
    );
    assert!(runs
        .iter()
        .all(|run| run.emphasis.base() == text::Emphasis::Bold));
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
    assert!(buffer.redo());
    assert_eq!(buffer.text(), bold_source);
}

#[test]
fn nested_markdown_link_selection_maps_only_its_decoded_label() {
    let source = "[**A&amp;中文**](<https://example.test/a b> \"title\")";
    let expected = "A&中文";
    let map = assert_inline_mapping_contract(source, expected);
    let label = source.find("**A&amp;中文**").unwrap()..source.find("](").unwrap();
    assert!(map
        .units
        .iter()
        .all(|unit| label.start <= unit.source.start && unit.source.end <= label.end));

    let parsed = text::parse_inline_document(source);
    assert_eq!(parsed.links.len(), 1);
    assert_eq!(parsed.links[0].target, "https://example.test/a b");
    assert_eq!(parsed.links[0].start, 0);
    assert_eq!(parsed.links[0].end, source.len());

    let mut buffer = selected(source, map.start..map.end);
    let live = super::super::live::layout(source, Some(map.start), 600.0, &|_| None);
    assert_eq!(live.selected_text(&buffer), expected);
    assert_eq!(selected_markdown(&buffer), source);
    insert(&mut buffer, "");
    assert_eq!(buffer.text(), "");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), source);
}

#[test]
fn long_plain_mapping_compresses_units_and_keeps_offset_queries() {
    let source = "a".repeat(1_000_000);
    let map = Mapping::inline(&source, 0..source.len());

    assert_eq!(map.units.len(), source.len());
    assert!(map.memory_bytes() < source.len() * 2);
    assert_eq!(map.source_at(0), 0);
    assert_eq!(map.source_at(255), 255);
    assert_eq!(map.source_at(256), 256);
    assert_eq!(map.source_at(source.len()), source.len());
    assert_eq!(map.visible_at(0), 0);
    assert_eq!(map.visible_at(255), 255);
    assert_eq!(map.visible_at(256), 256);
    assert_eq!(map.visible_at(source.len()), source.len());

    let mut units = map.units.iter();
    assert_eq!(units.len(), source.len());
    assert_eq!(units.next().unwrap().text, "a");
    assert_eq!(units.next_back().unwrap().text, "a");
    assert_eq!(units.len(), source.len() - 2);
}

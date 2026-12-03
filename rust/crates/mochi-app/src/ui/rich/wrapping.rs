//! Apply a visual selection to visible leaves, keeping existing markup balanced.
use super::*;

pub(crate) fn wrap_selection(
    buffer: &mut TextBuffer,
    parsed: &Parsed,
    open: &str,
    close: &str,
) -> bool {
    let (a, b) = buffer.selection();
    if a == b {
        return false;
    }
    let source = buffer.text();
    let added = crate::ui::styles::html_span(&format!("{open}{close}")).map(|span| span.emphasis());
    let mut result = String::new();
    let mut cursor = a;
    let mut selection = None;
    let mut last = 0;
    let mut structured = false;
    let mut toggle_off = matches!(open, "<u>" | "<em>" | "<strong>" | "<s>" | "<code>");
    let mut selected_shells = Vec::new();
    for block in parsed.blocks.iter().filter(|rb| rb.start < b && rb.end > a) {
        let bodies = match &block.block {
            Block::Table { .. } => super::color::table_cells(block, source),
            Block::Paragraph(_)
            | Block::ListItem { .. }
            | Block::Quote { .. }
            | Block::Heading { .. }
            | Block::Aligned { .. }
            | Block::FootnoteDefinition { .. }
            | Block::Callout { .. } => vec![body_range(block, source)],
            _ => continue,
        };
        for body in bodies {
            if body.start >= b || body.end <= a {
                continue;
            }
            let raw = &source[body.clone()];
            let inline = text::parse_inline_document_with_references(raw, &parsed.references);
            structured |= !inline.wrappers.is_empty() || a < body.start || b > body.end;
            if !structured && a >= body.start && b <= body.end {
                return false;
            }
            let exact_shells: std::collections::HashMap<_, _> = inline
                .wrappers
                .iter()
                .filter(|(full, inner)| toggle_off && &raw[full.start..inner.start] == open)
                .map(|(full, inner)| (inner.clone(), full))
                .collect();
            let code_wrappers: std::collections::HashMap<_, _> = inline
                .wrappers
                .iter()
                .filter(|(full, inner)| {
                    let start = &raw[full.start..inner.start];
                    start.starts_with('`')
                        || start
                            .get(..5)
                            .is_some_and(|s| s.eq_ignore_ascii_case("<code"))
                        || start
                            .get(..4)
                            .is_some_and(|s| s.eq_ignore_ascii_case("<kbd"))
                })
                .map(|(full, inner)| (inner.clone(), full))
                .collect();
            for span in inline.spans {
                let leaf = body.start + span.source.start..body.start + span.source.end;
                let start = a.max(leaf.start);
                let end = b.min(leaf.end);
                if start >= end {
                    continue;
                }
                if toggle_off {
                    if let Some(full) = exact_shells
                        .get(&span.source)
                        .filter(|_| start == leaf.start && end == leaf.end)
                    {
                        selected_shells
                            .push((body.start + full.start..body.start + full.end, leaf.clone()));
                    } else {
                        toggle_off = false;
                    }
                }
                let mut range = start..end;
                let mut prefix = String::new();
                let mut suffix = String::new();
                // Code is literal. Split its shell and apply the new style outside it.
                let already_styled = added.is_some_and(|new| {
                    crate::ui::styles::combine(new, span.run.emphasis) == span.run.emphasis
                });
                if let Some(full) = code_wrappers.get(&span.source).filter(|_| !already_styled) {
                    let left = &raw[full.start..span.source.start];
                    let right = &raw[span.source.end..full.end];
                    range = body.start + full.start..body.start + full.end;
                    if start > leaf.start {
                        prefix.push_str(&format!("{left}{}{right}", &source[leaf.start..start]));
                    }
                    prefix.push_str(open);
                    prefix.push_str(left);
                    suffix.push_str(right);
                    suffix.push_str(close);
                    if end < leaf.end {
                        suffix.push_str(&format!("{left}{}{right}", &source[end..leaf.end]));
                    }
                } else if !already_styled {
                    prefix.push_str(open);
                    suffix.push_str(close);
                }
                if selection.is_none() {
                    cursor = range.start;
                }
                result.push_str(&source[cursor..range.start]);
                result.push_str(&prefix);
                selection.get_or_insert((cursor, result.len()));
                result.push_str(&source[start..end]);
                last = result.len();
                result.push_str(&suffix);
                cursor = range.end;
            }
        }
    }
    if !structured {
        return false;
    }
    if toggle_off && !selected_shells.is_empty() {
        let first = selected_shells[0].0.start;
        cursor = first;
        result.clear();
        for (shell, leaf) in selected_shells {
            result.push_str(&source[cursor..shell.start]);
            result.push_str(&source[leaf]);
            cursor = shell.end;
        }
        buffer.replace_range_select(first..cursor, &result, 0..result.len());
        return true;
    }
    if let Some((first, selected_start)) = selection {
        if source[first..cursor] != result {
            buffer.replace_range_select(first..cursor, &result, selected_start..last);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::format::Format;
    use text::Emphasis;

    #[test]
    fn selection_crossing_bold_then_color_keeps_the_visible_words() {
        let source = "They are **subject** to change";
        let mut buffer = TextBuffer::new(source);
        let start = source.find("subject").unwrap();
        let end = source.find(" change").unwrap();
        buffer.set_cursor(start, false);
        buffer.set_cursor(end, true);
        let parsed = crate::ui::document::parse_ranged(source);
        assert!(wrap_selection(
            &mut buffer,
            &parsed,
            "<span style='color:#df2a3f'>",
            "</span>"
        ));
        apply_format(&mut buffer, Format::Underline);
        let runs = text::parse_inline(buffer.text());
        assert_eq!(
            runs.iter().map(|r| r.text.as_str()).collect::<String>(),
            "They are subject to change"
        );
        assert!(runs.iter().any(|r| r.text == "subject"
            && r.emphasis
                == Emphasis::Styled {
                    fg: Some(0xdf2a3f),
                    bg: None,
                    flags: 5
                }));
        assert!(runs.iter().any(|r| r.text == " to"
            && r.emphasis
                == Emphasis::Styled {
                    fg: Some(0xdf2a3f),
                    bg: None,
                    flags: 4
                }));
        apply_format(&mut buffer, Format::Underline);
        assert!(!buffer.text().contains("<u>"));
        assert!(buffer.undo());
        assert!(buffer.undo());
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
    }

    #[test]
    fn clearing_the_overlap_in_an_old_file_preserves_the_neighbor_color() {
        let source = "They are **<span style='color:#df2a3f'>subject** to</span> change";
        let mut buffer = TextBuffer::new(source);
        let at = source.find("subject").unwrap();
        buffer.set_cursor(at, false);
        buffer.set_cursor(at + 7, true);
        apply_format(&mut buffer, Format::ClearFormat);
        assert_eq!(
            buffer.text(),
            "They are subject<span style='color:#df2a3f'> to</span> change"
        );
        assert_eq!(buffer.selected_text(), "subject");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
    }

    #[test]
    fn color_inside_inline_code_stays_outside_its_literal_body() {
        let source = "before `中文abc` after";
        let mut buffer = TextBuffer::new(source);
        let start = source.find("文").unwrap();
        buffer.set_cursor(start, false);
        buffer.set_cursor(start + "文a".len(), true);
        let parsed = crate::ui::document::parse_ranged(source);
        assert!(wrap_selection(
            &mut buffer,
            &parsed,
            "<span style='color:#abc'>",
            "</span>"
        ));
        let runs = text::parse_inline(buffer.text());
        assert_eq!(
            runs.iter().map(|r| r.text.as_str()).collect::<String>(),
            "before 中文abc after"
        );
        assert!(runs.iter().any(|r| r.text == "文a"
            && r.emphasis
                == Emphasis::Styled {
                    fg: Some(0xaabbcc),
                    bg: None,
                    flags: 16
                }));
    }
}

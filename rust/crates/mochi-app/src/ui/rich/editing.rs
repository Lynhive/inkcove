//! 在富文本块中插入、替换和删除内容，并处理代码块文本。
use super::*;

fn is_script_button(block: &Block) -> bool {
    matches!(block, Block::Code { lang, .. } if lang.eq_ignore_ascii_case("mochi-button"))
}

fn is_setext_heading(rb: &RangedBlock, source: &str) -> bool {
    if !matches!(rb.block, Block::Heading { .. }) {
        return false;
    }
    let Some(raw) = source.get(rb.start..rb.end) else {
        return false;
    };
    let Some((_, underline)) = raw.split_once('\n') else {
        return false;
    };
    mochi_core::markdown_lite::setext_underline_level(underline).is_some()
}

/// 替换可见选区，且不留下不配对的格式包裹。
pub fn insert(buffer: &mut TextBuffer, value: &str) {
    if buffer.has_selection() {
        replace(buffer, buffer.selection(), value);
        return;
    }
    let parsed = crate::ui::document::parse_ranged(buffer.text());
    insert_parsed(buffer, value, &parsed);
}

/// 活动编辑器已持有当前缓冲的解析结果；每敲一个可打印字符
/// 都把整篇笔记重新解析一遍就太浪费了。
pub fn insert_parsed(buffer: &mut TextBuffer, value: &str, parsed: &Parsed) {
    if !buffer.has_selection() {
        // Ctrl+Home 落在字节零，但转换过的文档可能以隐藏的独立标记开头
        //（文档头部也可能位于更前面）。新输入必须写入可见正文，
        // 才不会插到标记之前、把那条身份注释变成另一个块的前缀。
        // 这里复用既有的标记扫描；可打印输入无需重解析编辑器文档。
        if buffer.cursor() < parsed.body_start {
            buffer.set_cursor(parsed.body_start, false);
        }
        if let Some(hidden) =
            crate::ui::block_markers::hidden_range_at(buffer.text(), buffer.cursor())
        {
            buffer.set_cursor(hidden.end, false);
        }
        if !value.is_empty() {
            if let Some(bi) = parsed.block_at(buffer.cursor()) {
                let rb = &parsed.blocks[bi];
                let raw = &buffer.text()[rb.start..rb.end];
                if raw.contains("![")
                    || raw
                        .as_bytes()
                        .windows(4)
                        .any(|tag| tag.eq_ignore_ascii_case(b"<img"))
                {
                    let map = Mapping::block_with_references(rb, buffer.text(), &parsed.references);
                    if let Some(atom) = map.atomic_range_at(buffer.cursor()) {
                        buffer.set_cursor(atom.end, false);
                    }
                }
                if matches!(&rb.block, Block::Callout { header: true, text, .. } if text.is_empty())
                    && !value.starts_with(['\r', '\n'])
                {
                    let raw = &buffer.text()[rb.start..rb.end];
                    let separator = if raw.ends_with(char::is_whitespace)
                        || value.starts_with(char::is_whitespace)
                    {
                        ""
                    } else {
                        " "
                    };
                    let replacement = format!("{separator}{value}");
                    let caret = replacement.len();
                    buffer.replace_range_select(rb.end..rb.end, &replacement, caret..caret);
                    return;
                }
                if matches!(rb.block, Block::Blank | Block::Paragraph(_))
                    && table_needs_separator(parsed, bi, buffer.text())
                {
                    // 旧文件可能只以一道换行离开表格。先保留结构分隔，
                    // 再输入普通段落，含管道的文字也不会重新并入表格。
                    let newline = preferred_newline(buffer.text(), rb.start);
                    let cursor = buffer.cursor();
                    let replacement =
                        format!("{newline}{}{value}", &buffer.text()[rb.start..cursor]);
                    let caret = replacement.len();
                    buffer.replace_range_select(rb.start..cursor, &replacement, caret..caret);
                    return;
                }
                if matches!(rb.block, Block::Table { .. })
                    && buffer.cursor() == rb.end
                    && matches!(value, "\n" | "\r\n")
                {
                    enter_after_table(buffer, rb.end);
                    return;
                }
                if matches!(
                    rb.block,
                    Block::Table { .. }
                        | Block::Image { .. }
                        | Block::Interactive(_)
                        | Block::LinkedBase { .. }
                        | Block::Divider
                ) || is_script_button(&rb.block)
                    || (rb.block.has_outer_caret()
                        && (buffer.cursor() == rb.start || buffer.cursor() == rb.end))
                {
                    // A caret beside an atomic block is a text insertion point,
                    // never a position inside its hidden Markdown or HTML.
                    let newline = if buffer.text().contains("\r\n") {
                        "\r\n"
                    } else {
                        "\n"
                    };
                    let before = buffer.cursor() <= rb.start;
                    let at = if before {
                        let start = if matches!(rb.block, Block::Code { .. }) {
                            crate::ui::code_blocks::metadata(buffer.text(), rb.start)
                                .0
                                .start
                        } else if matches!(rb.block, Block::Table { .. }) {
                            mochi_core::table_style::attached_metadata_range(
                                buffer.text(),
                                rb.start,
                            )
                            .start
                        } else {
                            rb.start
                        };
                        crate::ui::block_markers::standalone_marker_before(buffer.text(), start)
                            .map(|marker| marker.start)
                            .unwrap_or(start)
                    } else {
                        rb.end
                    };
                    let replacement = if before {
                        if value.ends_with('\n') {
                            value.to_owned()
                        } else {
                            format!("{value}{newline}")
                        }
                    } else if matches!(rb.block, Block::Table { .. }) {
                        format!("{newline}{newline}{value}")
                    } else if value.starts_with('\n') || value.starts_with("\r\n") {
                        value.to_owned()
                    } else {
                        format!("{newline}{value}")
                    };
                    let caret = if before {
                        if matches!(value, "\n" | "\r\n") {
                            0
                        } else {
                            value.len()
                        }
                    } else {
                        replacement.len()
                    };
                    buffer.replace_range_select(at..at, &replacement, caret..caret);
                    return;
                }
            }
        }
        if let Some(Block::Container(panel)) = parsed
            .block_at(buffer.cursor())
            .map(|i| &parsed.blocks[i].block)
        {
            let newline = if buffer.text().contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            let cursor = buffer.cursor();
            if !value.is_empty() && panel.open && cursor <= panel.header.start {
                let at = crate::ui::block_markers::standalone_marker_before(
                    buffer.text(),
                    panel.header.start,
                )
                .map(|m| m.start)
                .unwrap_or(panel.header.start);
                let replacement = if value.ends_with('\n') {
                    value.to_owned()
                } else {
                    format!("{value}{newline}")
                };
                let caret = if matches!(value, "\n" | "\r\n") {
                    0
                } else {
                    value.len()
                };
                buffer.replace_range_select(at..at, &replacement, caret..caret);
                return;
            }
            if !value.is_empty() && cursor >= panel.footer.end {
                let replacement = if value.starts_with('\n') || value.starts_with("\r\n") {
                    value.to_owned()
                } else {
                    format!("{newline}{value}")
                };
                let caret = replacement.len();
                buffer.replace_range_select(
                    panel.footer.end..panel.footer.end,
                    &replacement,
                    caret..caret,
                );
                return;
            }
            // 键盘导航可能落在卡片头部。插入到它的正文里，
            // 并在同一撤销事务中把闭合的卡片展开。
            let mut draft = buffer.preview();
            let mut panel = panel.clone();
            panel.open = true;
            crate::ui::containers::update(&mut draft, &panel);
            let Some(panel) = crate::ui::containers::scan(draft.text())
                .into_iter()
                .find(|p| p.header.start == panel.header.start)
            else {
                buffer.insert(value);
                return;
            };
            draft.set_cursor(panel.body.start, false);
            draft.insert(&format!(
                "{value}{}",
                if panel.body.is_empty() { newline } else { "" }
            ));
            let caret = panel.body.start + value.len();
            buffer.replace_range_select(0..buffer.text().len(), draft.text(), caret..caret);
            return;
        }
        buffer.insert(value);
        return;
    }
    replace(buffer, buffer.selection(), value);
}

pub fn compose(buffer: &mut TextBuffer, value: &str, cursor: usize) {
    buffer.set_composition(value, cursor);
    if !value.is_empty() {
        let mut preview = buffer.preview();
        insert(&mut preview, value);
        let text = preview.text().to_owned();
        let mut start = preview.cursor().saturating_sub(value.len()).min(text.len());
        while start > 0 && !text.is_char_boundary(start) {
            start -= 1;
        }
        if !text[start..].starts_with(value) {
            let at_cursor = preview.cursor().min(text.len());
            if text.is_char_boundary(at_cursor) && text[at_cursor..].starts_with(value) {
                start = at_cursor;
            }
        }
        buffer.composition_preview(text, start);
    }
}

fn replace(buffer: &mut TextBuffer, (mut a, mut b): (usize, usize), value: &str) {
    let source = buffer.text();
    let parsed = crate::ui::document::parse_ranged(source);
    a = a.max(parsed.body_start);
    let mut wrappers = Vec::new();
    for rb in &parsed.blocks {
        if (rb.end < a || rb.start > b || matches!(rb.block, Block::Code { .. } | Block::Math(_)))
            && !matches!(rb.block, Block::Container(_))
        {
            continue;
        }
        if let Block::Container(panel) = &rb.block {
            wrappers.push(Wrapper {
                full: panel.header.start..panel.footer.end,
                body: panel.body.clone(),
            });
            continue;
        }
        let map = Mapping::selection_block_with_references(rb, source, &parsed.references);
        let expanded = map.expand_atomic_range(a..b);
        a = expanded.start;
        b = expanded.end;
        wrappers.extend(map.wrappers.iter());
    }
    loop {
        let old = (a, b);
        for w in &wrappers {
            if a <= w.body.start && b >= w.body.end && a < w.full.end && b > w.full.start {
                a = a.min(w.full.start);
                b = b.max(w.full.end);
            }
        }
        if old == (a, b) {
            break;
        }
    }
    let mut keep = Vec::new();
    for w in &wrappers {
        if a <= w.full.start && b >= w.full.end {
            continue;
        }
        for r in [w.full.start..w.body.start, w.body.end..w.full.end] {
            let start = r.start.max(a);
            let end = r.end.min(b);
            if start < end {
                keep.push(start..end);
            }
        }
    }
    keep.sort_by_key(|r| r.start);
    let mut replacement = value.to_owned();
    let mut end = a;
    for r in keep {
        let start = r.start.max(end);
        if start < r.end {
            let structural = parsed.blocks.iter().any(|rb| {
                matches!(&rb.block, Block::Container(p)
                if p.header.start == start || p.footer.start == start)
            });
            if structural
                && !replacement.ends_with('\n')
                && (!replacement.is_empty() || (a > 0 && source.as_bytes()[a - 1] != b'\n'))
            {
                replacement.push_str(if source.contains("\r\n") {
                    "\r\n"
                } else {
                    "\n"
                });
            }
            replacement.push_str(&source[start..r.end]);
            end = r.end;
        }
    }
    if value.is_empty()
        && parsed
            .blocks
            .iter()
            .any(|rb| a <= rb.start && b >= rb.end && rb.start < rb.end)
    {
        let range = crate::ui::block_markers::deletion_range(source, a..b);
        a = range.start;
        b = range.end;
    }
    buffer.replace_range_select(a..b, &replacement, value.len()..value.len());
}

pub fn delete(buffer: &mut TextBuffer, backward: bool, parsed: &Parsed) {
    if buffer.has_selection() {
        insert(buffer, "");
        return;
    }
    let cursor = buffer.cursor();
    let Some(bi) = parsed.block_at(cursor) else {
        return;
    };
    let rb = &parsed.blocks[bi];
    if matches!(rb.block, Block::Blank) {
        if let Some(panel) = parsed.blocks.iter().find_map(|b| match &b.block {
            Block::Container(p) if p.body.is_empty() && rb.start == p.body.start => Some(p),
            _ => None,
        }) {
            if backward {
                crate::ui::containers::unwrap(buffer, panel);
            }
            return;
        }
        if let Some(table) = bi
            .checked_sub(1)
            .and_then(|index| parsed.blocks.get(index))
            .filter(|previous| {
                matches!(previous.block, Block::Table { .. })
                    && buffer.text()[previous.end..rb.start].trim().is_empty()
            })
        {
            let next_break = line_break_len(buffer.text(), rb.end);
            if next_break > 0 {
                buffer.replace_range(rb.start..rb.end + next_break, "");
            } else if backward {
                buffer.replace_range(table.end..rb.end, "");
            }
            return;
        }
        if !backward || rb.start > parsed.body_start {
            delete_blank_line(buffer, rb, backward);
        }
        return;
    }
    if !backward && rb.block.has_outer_caret() && cursor == rb.end {
        if let Some(blank) = parsed
            .blocks
            .get(bi + 1)
            .filter(|b| matches!(b.block, Block::Blank))
        {
            if matches!(rb.block, Block::Table { .. }) {
                let next_break = line_break_len(buffer.text(), blank.end);
                if next_break > 0 {
                    buffer.replace_range(blank.start..blank.end + next_break, "");
                    buffer.set_cursor(rb.end, false);
                } else {
                    buffer.replace_range(rb.end..blank.end, "");
                }
                return;
            }
            // 留下空行自己的换行，组件和下一块仍各占独立源码行。
            if line_break_len(buffer.text(), rb.end) > 0 && blank.start > rb.end {
                buffer.replace_range(rb.end..blank.end, "");
            }
            return;
        }
        return;
    }
    if backward && rb.block.has_outer_caret() && cursor == rb.start {
        if let Some(blank) = bi
            .checked_sub(1)
            .and_then(|index| parsed.blocks.get(index))
            .filter(|b| matches!(b.block, Block::Blank))
        {
            let len = line_break_len(buffer.text(), blank.end);
            if len > 0 && blank.end + len == rb.start {
                buffer.replace_range(blank.start..rb.start, "");
            }
        }
        return;
    }
    if let Block::Container(panel) = &rb.block {
        crate::ui::containers::unwrap(buffer, panel);
        return;
    }
    if matches!(
        rb.block,
        Block::Math(_)
            | Block::Image { .. }
            | Block::Interactive(_)
            | Block::LinkedBase { .. }
            | Block::Divider
            | Block::AiLocator(_)
            | Block::ObjectReference(_)
    ) || is_script_button(&rb.block)
        || (matches!(rb.block, Block::Table { .. })
            && ((backward && cursor >= rb.end) || (!backward && cursor <= rb.start)))
    {
        let start = if is_script_button(&rb.block) {
            crate::ui::code_blocks::metadata(buffer.text(), rb.start)
                .0
                .start
        } else if matches!(rb.block, Block::Table { .. }) {
            mochi_core::table_style::attached_metadata_range(buffer.text(), rb.start).start
        } else {
            rb.start
        };
        let nl1 = line_break_len(buffer.text(), rb.end);
        let mut end = rb.end + nl1;
        if matches!(rb.block, Block::Table { .. }) && nl1 > 0 {
            let nl2 = line_break_len(buffer.text(), end);
            if nl2 > 0
                && buffer
                    .text()
                    .get(end + nl2..)
                    .is_some_and(|t| !t.is_empty() && !t.starts_with(['\r', '\n']))
            {
                end += nl2;
            }
        }
        let consume_newline = is_script_button(&rb.block)
            || matches!(rb.block, Block::Table { .. } | Block::LinkedBase { .. });
        let mut range = crate::ui::block_markers::deletion_range(
            buffer.text(),
            start..if consume_newline { end } else { rb.end },
        );
        if consume_newline && nl1 == 0 && range.start > parsed.body_start {
            let before = &buffer.text()[parsed.body_start..range.start];
            if before.ends_with("\r\n") {
                range.start -= 2;
            } else if before.ends_with('\n') {
                range.start -= 1;
            }
        }
        buffer.replace_range(range, "");
        return;
    }
    if matches!(rb.block, Block::Code { .. }) {
        let body = code_body(rb, buffer.text());
        if backward && cursor >= rb.end {
            buffer.set_cursor(body.end, false);
            return;
        }
        if !backward && cursor <= rb.start {
            buffer.set_cursor(body.start, false);
            return;
        }
        if (backward && cursor > body.start) || (!backward && cursor < body.end) {
            if backward {
                buffer.delete_backward();
            } else {
                buffer.delete_forward();
            }
        }
        return;
    }
    if matches!(rb.block, Block::Table { .. }) {
        return;
    }
    let map = Mapping::block_with_references(rb, buffer.text(), &parsed.references);
    let unit = if backward {
        map.units.iter().rev().find(|u| u.source.start < cursor)
    } else {
        map.units.iter().find(|u| u.source.end > cursor)
    };
    if let Some(unit) = unit {
        // 带标记块的最后一个可见单元被删掉后，把整行连同标记一起消费掉。
        // 只留标记的话，下次转换/保存时下一个块会继承这个旧 ID。
        // 这个助手只动语法；上面的 `parsed` 是编辑器现成的解析结果，
        // 普通删除字符依旧不做全文档解析。
        if map.units.len() == 1 {
            let range = crate::ui::block_markers::deletion_range_for_block(
                buffer.text(),
                rb.start..rb.end,
                unit.source.clone(),
            );
            if range != unit.source {
                buffer.replace_range(range, "");
                return;
            }
        }
        replace(buffer, (unit.source.start, unit.source.end), "");
        return;
    }
    // 光标在列表/标题/引用的开头时，先把它提升为段落。
    let body = body_range(rb, buffer.text());
    if backward && cursor <= body.start && is_setext_heading(rb, buffer.text()) {
        // A Setext heading stores its syntax after the title. Removing that
        // suffix demotes it to a paragraph while preserving the title bytes.
        buffer.replace_range(body.end..rb.end, "");
        return;
    }
    if backward
        && body.start > rb.start
        && matches!(
            rb.block,
            Block::Heading { .. }
                | Block::ListItem { .. }
                | Block::FootnoteDefinition { .. }
                | Block::Quote { .. }
                | Block::Callout { .. }
        )
    {
        if let Block::Quote { depth, .. } = rb.block {
            if depth > 1 {
                let raw = &buffer.text()[rb.start..body.start];
                let marker = raw.rfind('>').unwrap_or(0);
                buffer.replace_range(rb.start + marker..body.start, "");
                return;
            }
        }
        buffer.replace_range(rb.start..body.start, "");
        return;
    }
    // 空行也是可编辑的行：只合并相邻块，一次 Backspace/Delete 删掉
    // 一个换行，空文档里同样适用。
    let neighbour = if backward {
        parsed.blocks[..bi].last()
    } else {
        parsed.blocks.get(bi + 1)
    };
    if let Some(other) = neighbour {
        if let Block::Container(panel) = &other.block {
            if backward {
                crate::ui::containers::unwrap(buffer, panel);
            }
            return;
        }
        if matches!(
            other.block,
            Block::Code { .. }
                | Block::Math(_)
                | Block::Table { .. }
                | Block::Image { .. }
                | Block::Interactive(_)
                | Block::LinkedBase { .. }
                | Block::Divider
                | Block::AiLocator(_)
                | Block::ObjectReference(_)
        ) {
            if backward {
                buffer.set_cursor(other.end, false);
            }
            return;
        }
        let (a, b) = if backward {
            (other.end, body.start)
        } else {
            (rb.end, body_range(other, buffer.text()).start)
        };
        if parsed.blocks.iter().any(|rb| {
            matches!(&rb.block, Block::Container(p)
            if a < p.footer.end && b > p.footer.start || a < p.header.end && b > p.header.start)
        }) {
            return;
        }
        buffer.replace_range(a..b, "");
    }
}

fn line_break_len(source: &str, at: usize) -> usize {
    match source.get(at..) {
        Some(tail) if tail.starts_with("\r\n") => 2,
        Some(tail) if tail.starts_with('\n') => 1,
        _ => 0,
    }
}

fn preferred_newline(source: &str, at: usize) -> &'static str {
    if line_break_len(source, at) == 2 || source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

fn table_needs_separator(parsed: &Parsed, block: usize, source: &str) -> bool {
    block
        .checked_sub(1)
        .and_then(|index| parsed.blocks.get(index))
        .is_some_and(|previous| {
            let newline = line_break_len(source, previous.end);
            matches!(previous.block, Block::Table { .. })
                && newline > 0
                && previous.end + newline == parsed.blocks[block].start
        })
}

fn delete_blank_line(buffer: &mut TextBuffer, block: &RangedBlock, backward: bool) {
    let source = buffer.text();
    let range = if backward {
        let before = &source[..block.start];
        let len = if before.ends_with("\r\n") {
            2
        } else if before.ends_with('\n') {
            1
        } else {
            0
        };
        if len == 0 {
            return;
        }
        block.start - len..block.end
    } else {
        let len = line_break_len(source, block.end);
        if len == 0 {
            return;
        }
        block.start..block.end + len
    };
    buffer.replace_range(range, "");
}

/// 在独占源码行的组件后创建空段落。现有换行留在组件上，
/// 新换行放在它后面，所以后文、身份标记与关闭围栏都保持原样。
pub(crate) fn enter_after_block(buffer: &mut TextBuffer, end: usize) {
    let source = buffer.text();
    let len = line_break_len(source, end);
    let newline = if len == 2 || (len == 0 && source.contains("\r\n")) {
        "\r\n"
    } else {
        "\n"
    };
    let at = end + len;
    let caret = if len == 0 { newline.len() } else { 0 };
    buffer.replace_range_select(at..at, newline, caret..caret);
}

/// 表格与可编辑段落之间始终留一道真实的 Markdown 空白分隔。
pub(crate) fn enter_after_table(buffer: &mut TextBuffer, end: usize) {
    let source = buffer.text();
    let newline = preferred_newline(source, end);
    let first_break = line_break_len(source, end);
    if first_break == 0 {
        let value = newline.repeat(2);
        let caret = value.len();
        buffer.replace_range_select(end..end, &value, caret..caret);
        return;
    }
    let next = end + first_break;
    let tail = &source[next..];
    let content_end = tail
        .find('\n')
        .map(|offset| next + offset)
        .map(|at| at - usize::from(source.as_bytes().get(at.wrapping_sub(1)) == Some(&b'\r')))
        .unwrap_or(source.len());
    let blank = source[next..content_end].trim().is_empty();
    let second_break = line_break_len(source, content_end);
    let (at, value, caret) = if blank && second_break > 0 {
        (content_end + second_break, newline.to_owned(), 0)
    } else if blank {
        (next, newline.to_owned(), newline.len())
    } else {
        (next, newline.repeat(2), newline.len())
    };
    buffer.replace_range_select(at..at, &value, caret..caret);
}

pub fn code_body(rb: &RangedBlock, source: &str) -> Range<usize> {
    let raw = &source[rb.start..rb.end];
    let start = rb.start + raw.find('\n').map(|i| i + 1).unwrap_or(0);
    let close = raw.rfind('\n').filter(|i| {
        let last = raw[i + 1..].trim();
        crate::ui::document::fence_open(raw.lines().next().unwrap_or("").trim()).is_some_and(
            |(marker, n, _)| {
                last.chars().take_while(|c| *c == marker).count() >= n
                    && last.chars().all(|c| c == marker)
            },
        )
    });
    let mut end = close.map(|i| rb.start + i).unwrap_or(rb.end).max(start);
    if end > start && source.as_bytes().get(end - 1) == Some(&b'\r') {
        end -= 1;
    }
    start..end
}

pub fn enter(buffer: &mut TextBuffer, shift: bool) {
    let parsed = crate::ui::document::parse_ranged(buffer.text());
    let Some(bi) = parsed.block_at(buffer.cursor()) else {
        insert(buffer, "\n");
        return;
    };
    let rb = &parsed.blocks[bi];
    let newline = if buffer.text().contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    if !buffer.has_selection()
        && matches!(&rb.block, Block::Callout { header: true, text, .. } if text.is_empty())
    {
        buffer.set_cursor(rb.end, false);
    }
    if !buffer.has_selection()
        && matches!(rb.block, Block::Blank | Block::Paragraph(_))
        && table_needs_separator(&parsed, bi, buffer.text())
    {
        let mut draft = buffer.preview();
        let cursor = buffer.cursor() + newline.len();
        draft.replace_range(rb.start..rb.start, newline);
        draft.set_cursor(cursor, false);
        enter(&mut draft, shift);
        let (start, before_end, after_end) =
            crate::ui::editor::changed_bounds(buffer.text(), draft.text());
        buffer.replace_range(start..before_end, &draft.text()[start..after_end]);
        buffer.set_cursor(draft.cursor(), false);
        return;
    }
    if !buffer.has_selection() && matches!(rb.block, Block::Table { .. }) {
        if buffer.cursor() <= rb.start {
            let start =
                mochi_core::table_style::attached_metadata_range(buffer.text(), rb.start).start;
            let at = crate::ui::block_markers::standalone_marker_before(buffer.text(), start)
                .map(|marker| marker.start)
                .unwrap_or(start);
            buffer.replace_range_select(at..at, newline, 0..0);
        } else {
            enter_after_table(buffer, rb.end);
        }
        return;
    }
    if !buffer.has_selection() && rb.block.has_outer_caret() && buffer.cursor() <= rb.start {
        let start = if matches!(rb.block, Block::Code { .. }) {
            crate::ui::code_blocks::metadata(buffer.text(), rb.start)
                .0
                .start
        } else {
            rb.start
        };
        let at = crate::ui::block_markers::standalone_marker_before(buffer.text(), start)
            .map(|marker| marker.start)
            .unwrap_or(start);
        buffer.replace_range_select(at..at, newline, 0..0);
        return;
    }
    if !buffer.has_selection() && rb.block.has_outer_caret() && buffer.cursor() == rb.end {
        enter_after_block(buffer, rb.end);
        return;
    }
    if let Block::Container(panel) = &rb.block {
        if !buffer.has_selection() && buffer.cursor() <= panel.header.start {
            let at = crate::ui::block_markers::standalone_marker_before(
                buffer.text(),
                panel.header.start,
            )
            .map(|marker| marker.start)
            .unwrap_or(panel.header.start);
            buffer.replace_range_select(at..at, newline, 0..0);
            return;
        }
        if !buffer.has_selection() && (buffer.cursor() >= panel.footer.end || !panel.open) {
            enter_after_block(buffer, panel.footer.end);
            return;
        }
        buffer.set_cursor(panel.body.start, false);
        buffer.insert(newline);
        return;
    }
    if !buffer.has_selection() && is_script_button(&rb.block) {
        if buffer.cursor() <= rb.start {
            let start = crate::ui::code_blocks::metadata(buffer.text(), rb.start)
                .0
                .start;
            let at = crate::ui::block_markers::standalone_marker_before(buffer.text(), start)
                .map(|marker| marker.start)
                .unwrap_or(start);
            buffer.replace_range_select(at..at, newline, 0..0);
        } else {
            enter_after_block(buffer, rb.end);
        }
        return;
    }
    if matches!(rb.block, Block::Code { .. } | Block::Math(_)) {
        buffer.insert(newline);
        return;
    }
    let body = body_range(rb, buffer.text());
    let prefix = buffer.text()[rb.start..body.start].to_owned();
    let map = Mapping::block_with_references(rb, buffer.text(), &parsed.references);
    if !buffer.has_selection()
        && buffer.cursor() == map.start
        && !map.units.is_empty()
        && matches!(
            rb.block,
            Block::Heading { .. } | Block::Aligned { level: 1..=6, .. }
        )
    {
        // 可见起点可能位于 #、HTML 或行内格式的后面。新增段落放在
        // 整条标题及其身份标记之前，原有语法和正文作为整体下移。
        let at = crate::ui::block_markers::standalone_marker_before(buffer.text(), rb.start)
            .map(|marker| marker.start)
            .unwrap_or(rb.start);
        buffer.replace_range_select(at..at, newline, 0..0);
        return;
    }
    if map.units.is_empty()
        && matches!(
            rb.block,
            Block::ListItem { .. } | Block::Quote { .. } | Block::Callout { header: false, .. }
        )
    {
        if let Block::Quote { depth, .. } = rb.block {
            if depth > 1 {
                let marker = buffer.text()[rb.start..rb.end].rfind('>').unwrap_or(0);
                buffer.replace_range(rb.start + marker..rb.end, "");
                return;
            }
        }
        buffer.replace_range(rb.start..rb.end, "");
        return;
    }
    let continuation = match &rb.block {
        Block::ListItem { marker, .. } if !shift => {
            if marker == "☑" || marker == "☐" {
                prefix.replace("[x]", "[ ]").replace("[X]", "[ ]")
            } else if let Some(n) = marker.strip_suffix('.').and_then(|n| n.parse::<u64>().ok()) {
                let indent = prefix.len() - prefix.trim_start().len();
                format!("{}{}. ", &prefix[..indent], n.saturating_add(1))
            } else {
                prefix
            }
        }
        Block::Quote { .. } | Block::Callout { header: false, .. } if !shift => prefix,
        Block::Callout { header: true, .. } if !shift => {
            let raw = &buffer.text()[rb.start..rb.end];
            raw[..crate::ui::document::quote_prefix(raw).1].to_owned()
        }
        _ => String::new(),
    };
    // 在带标记块的可见起点拆分时，原内容必须连同旧标记一起保留。
    // 只在 `body.start` 插入换行会留下 `marker\n\nnew text`，
    // 下次解析可能把这个 ID 挂到新出现的空块/续块上。于是把标记行
    // 与新行整体交换位置，做成一次可撤销的编辑。
    // 这个分支刻意只覆盖已知的可见起点；普通打字和块内回车
    // 仍走快速缓存解析路径。
    if !buffer.has_selection() && buffer.cursor() == map.start {
        if let Some(marker_line) =
            crate::ui::block_markers::standalone_marker_before(buffer.text(), rb.start)
        {
            let source = buffer.text();
            let prefix = source[marker_line.start..body.start].to_owned();
            let mut moved = continuation.clone();
            moved.push_str(newline);
            moved.push_str(&prefix);
            let caret = if continuation.is_empty() {
                newline.len()
            } else {
                continuation.len()
            };
            buffer.replace_range_select(marker_line.start..body.start, &moved, caret..caret);
            return;
        }
    }
    // 在段落边界拆分标记，两半才都仍然合法。
    let mut at = buffer.cursor();
    if !buffer.has_selection() {
        for w in &map.wrappers {
            if at == w.body.end {
                at = w.full.end;
            } else if at == w.body.start {
                at = w.full.start;
            }
        }
        buffer.set_cursor(at, false);
    }
    let mut active = map
        .wrappers
        .iter()
        .filter(|w| w.body.start < at && at < w.body.end)
        .collect::<Vec<_>>();
    active.sort_by_key(|w| w.full.start);
    let mut value = String::new();
    for w in active.iter().rev() {
        value.push_str(&buffer.text()[w.body.end..w.full.end]);
    }
    value.push_str(newline);
    value.push_str(&continuation);
    for w in active {
        value.push_str(&buffer.text()[w.full.start..w.body.start]);
    }
    // 光标在带标记 run 的末尾时，插到它的闭合语法之后。
    if !buffer.has_selection() && at >= map.end {
        buffer.set_cursor(rb.end, false);
    }
    insert(buffer, &value);
}

pub fn indent(buffer: &mut TextBuffer, outdent: bool) {
    let parsed = crate::ui::document::parse_ranged(buffer.text());
    let (sel_a, sel_b) = buffer.selection();
    let probe = if buffer.has_selection() {
        sel_a
    } else {
        buffer.cursor()
    };
    let Some(rb) = parsed.block_at(probe).map(|i| &parsed.blocks[i]) else {
        buffer.indent_lines(None, outdent);
        return;
    };

    // 1. 围栏代码块与多行数学块：在块体范围内逐行缩进 / 反缩进，绝不把多行选中代码替换清空
    if matches!(rb.block, Block::Code { .. })
        && (rb.start < probe || sel_a < sel_b)
        && sel_b <= rb.end
    {
        let body = code_body(rb, buffer.text());
        buffer.indent_lines(Some(body), outdent);
        return;
    }
    if matches!(rb.block, Block::Math(_)) && (rb.start < probe || sel_a < sel_b) && sel_b <= rb.end
    {
        if let Some(f) = crate::ui::math_editor::formula(buffer.text(), rb.start..rb.end, true) {
            buffer.indent_lines(Some(f.body), outdent);
            return;
        }
    }
    // 折叠/高亮容器内部的代码块同样保护
    if let Block::Container(panel) = &rb.block {
        if panel.body.start <= sel_a && sel_b <= panel.body.end {
            let inner_src = &buffer.text()[panel.body.clone()];
            let inner_parsed = crate::ui::document::parse_ranged(inner_src);
            let rel_probe = probe - panel.body.start;
            if let Some(inner_rb) = inner_parsed
                .block_at(rel_probe)
                .map(|i| &inner_parsed.blocks[i])
            {
                if matches!(inner_rb.block, Block::Code { .. }) {
                    let inner_body = code_body(inner_rb, inner_src);
                    let abs_body =
                        (panel.body.start + inner_body.start)..(panel.body.start + inner_body.end);
                    buffer.indent_lines(Some(abs_body), outdent);
                    return;
                }
            }
        }
    }

    // 2. 跨多行选区（如同时选中多条列表项或多行源码）：统一按行缩进 / 反缩进
    if buffer.has_selection() && buffer.selected_text().contains('\n') {
        buffer.indent_lines(None, outdent);
        return;
    }

    // 3. 单条列表项缩进 / 反缩进
    if matches!(rb.block, Block::ListItem { .. }) {
        let has_sel = buffer.has_selection();
        let (sel_a, sel_b) = buffer.selection();
        let reversed = has_sel && buffer.cursor() == sel_a;
        if outdent {
            let line = &buffer.text()[rb.start..rb.end];
            let count = if line.starts_with('\t') {
                1
            } else if line.starts_with("  ") {
                2
            } else if line.starts_with(' ') {
                1
            } else {
                0
            };
            if count == 0 {
                return;
            }
            buffer.replace_range(rb.start..rb.start + count, "");
            if has_sel {
                let new_a = sel_a.saturating_sub(count).max(rb.start);
                let new_b = sel_b.saturating_sub(count).max(new_a);
                if reversed {
                    buffer.set_cursor(new_b, false);
                    buffer.set_cursor(new_a, true);
                } else {
                    buffer.set_cursor(new_a, false);
                    buffer.set_cursor(new_b, true);
                }
            } else {
                buffer.set_cursor(sel_a.saturating_sub(count).max(rb.start), false);
            }
        } else {
            buffer.replace_range(rb.start..rb.start, "  ");
            if has_sel {
                let new_a = sel_a + 2;
                let new_b = sel_b + 2;
                if reversed {
                    buffer.set_cursor(new_b, false);
                    buffer.set_cursor(new_a, true);
                } else {
                    buffer.set_cursor(new_a, false);
                    buffer.set_cursor(new_b, true);
                }
            } else {
                buffer.set_cursor(sel_a + 2, false);
            }
        }
    } else if outdent || buffer.has_selection() {
        buffer.indent_lines(None, outdent);
    } else {
        insert(buffer, "  ");
    }
}

fn is_clearable_wrapper(open: &str) -> bool {
    if matches!(open, "**" | "__" | "*" | "_" | "~~" | "***" | "___") || open.starts_with('`') {
        return true;
    }
    let Some(rest) = open.strip_prefix('<') else {
        return false;
    };
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    matches!(
        name.as_str(),
        "span" | "mark" | "u" | "s" | "del" | "strong" | "b" | "em" | "i" | "code"
    )
}

fn clear_format_rich(buffer: &mut TextBuffer) {
    let (a, b) = buffer.selection();
    if a == b {
        return;
    }
    let parsed = crate::ui::document::parse_ranged(buffer.text());
    let map = parsed.block_at(a).map(|i| {
        Mapping::block_with_references(&parsed.blocks[i], buffer.text(), &parsed.references)
    });
    let mut enclosing: Vec<(Range<usize>, Range<usize>)> = map
        .as_ref()
        .map(|m| {
            let source = buffer.text();
            m.wrappers
                .iter()
                .filter(|w| w.body.start <= a && b <= w.body.end)
                .filter(|w| is_clearable_wrapper(&source[w.full.start..w.body.start]))
                .map(|w| (w.full.clone(), w.body.clone()))
                .collect()
        })
        .unwrap_or_default();
    if enclosing.is_empty() {
        crate::ui::format::apply(buffer, crate::ui::format::Format::ClearFormat);
        return;
    }
    enclosing.sort_by(|(af, _), (bf, _)| af.start.cmp(&bf.start).then_with(|| bf.end.cmp(&af.end)));
    if enclosing
        .windows(2)
        .any(|pair| pair[0].0.end < pair[1].0.end)
    {
        clear_crossed_styles(buffer, a..b, &enclosing);
        return;
    }
    let outer = enclosing[0].0.clone();
    let base = outer.start;
    let mut cur = buffer.text()[outer.clone()].to_owned();
    let mut rel_a = a - base;
    let mut rel_b = b - base;
    for (full, body) in &mut enclosing {
        full.start -= base;
        full.end -= base;
        body.start -= base;
        body.end -= base;
    }
    // Unwrap enclosing wrappers from innermost to outermost, keeping outer offsets in sync.
    for idx in (0..enclosing.len()).rev() {
        let (full, body) = enclosing[idx].clone();
        let open = cur[full.start..body.start].to_owned();
        let close = cur[body.end..full.end].to_owned();
        let mut replacement = String::new();
        if rel_a > body.start {
            replacement.push_str(&open);
            replacement.push_str(&cur[body.start..rel_a]);
            replacement.push_str(&close);
        }
        let next_a = full.start + replacement.len();
        replacement.push_str(&cur[rel_a..rel_b]);
        let next_b = full.start + replacement.len();
        if rel_b < body.end {
            replacement.push_str(&open);
            replacement.push_str(&cur[rel_b..body.end]);
            replacement.push_str(&close);
        }
        let delta = replacement.len() as isize - full.len() as isize;
        cur.replace_range(full, &replacement);
        rel_a = next_a;
        rel_b = next_b;
        for (outer_full, outer_body) in &mut enclosing[..idx] {
            outer_body.end = outer_body.end.saturating_add_signed(delta);
            outer_full.end = outer_full.end.saturating_add_signed(delta);
        }
    }
    // Also strip any inline formatting nested inside the selection.
    let stripped = crate::ui::format::strip_inline_formatting(&cur[rel_a..rel_b]);
    let stripped_len = stripped.len();
    cur.replace_range(rel_a..rel_b, &stripped);
    buffer.replace_range_select(outer, &cur, rel_a..rel_a + stripped_len);
}

/// All these wrappers cover the selection, but their closing tags are out of order.
fn clear_crossed_styles(
    buffer: &mut TextBuffer,
    selection: Range<usize>,
    shells: &[(Range<usize>, Range<usize>)],
) {
    let source = buffer.text();
    let mut edges = vec![selection.start, selection.end];
    for (full, body) in shells {
        edges.extend([full.start, body.start, body.end, full.end]);
    }
    edges.sort_unstable();
    edges.dedup();
    let mut result = String::new();
    let mut selected = 0..0;
    for pair in edges.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a == selection.start {
            selected.start = result.len();
            result.push_str(&crate::ui::format::strip_inline_formatting(
                &source[selection.clone()],
            ));
            selected.end = result.len();
        } else if !shells.iter().any(|(full, body)| {
            (full.start <= a && a < body.start) || (body.end <= a && a < full.end)
        }) {
            let mut closers = Vec::new();
            for (full, body) in shells.iter().filter(|(_, body)| body.contains(&a)) {
                let left = &source[full.start..body.start];
                let right = &source[body.end..full.end];
                // HTML also covers leading/trailing whitespace in a split Markdown run.
                let (left, right) = match left {
                    "**" | "__" => ("<strong>", "</strong>"),
                    "*" | "_" => ("<em>", "</em>"),
                    "~~" => ("<s>", "</s>"),
                    _ => (left, right),
                };
                result.push_str(left);
                closers.push(right);
            }
            result.push_str(&source[a..b]);
            for close in closers.into_iter().rev() {
                result.push_str(close);
            }
        }
    }
    buffer.replace_range_select(edges[0]..*edges.last().unwrap(), &result, selected);
}

pub fn apply_format(buffer: &mut TextBuffer, format: crate::ui::format::Format) {
    use crate::ui::format::Format;
    if format == Format::ClearFormat {
        clear_format_rich(buffer);
        return;
    }
    let parsed = crate::ui::document::parse_ranged(buffer.text());
    apply_inline_format(buffer, format, &parsed);
}

pub(crate) fn apply_inline_format(
    buffer: &mut TextBuffer,
    format: crate::ui::format::Format,
    parsed: &Parsed,
) {
    use crate::ui::format::Format;
    let (open, close) = match format {
        Format::Bold => ("<strong>", "</strong>"),
        Format::Italic => ("<em>", "</em>"),
        Format::Underline => ("<u>", "</u>"),
        Format::Strike => ("<s>", "</s>"),
        Format::Code => ("<code>", "</code>"),
        _ => {
            crate::ui::format::apply(buffer, format);
            return;
        }
    };
    let (a, b) = buffer.selection();
    if parsed.blocks.iter().any(|block| {
        if !matches!(&block.block, Block::Callout { header: true, text, .. } if text.is_empty()) {
            return false;
        }
        let Some((label, _)) =
            crate::ui::document::callout_label_ranges(&buffer.text()[block.start..block.end])
        else {
            return false;
        };
        let start = block.start + label.start;
        let end = block.start + label.end;
        if a == b {
            start <= a && a <= end
        } else {
            a < end && b > start
        }
    }) {
        return;
    }
    let map = parsed.block_at(a).map(|i| {
        Mapping::block_with_references(&parsed.blocks[i], buffer.text(), &parsed.references)
    });
    let wrapper = map.as_ref().and_then(|m| {
        m.wrappers
            .iter()
            .filter(|w| w.body.start <= a && b <= w.body.end)
            .filter(|w| {
                let prefix = &buffer.text()[w.full.start..w.body.start];
                prefix == open
                    || match format {
                        Format::Bold => matches!(prefix, "**" | "__" | "<b>"),
                        Format::Italic => matches!(prefix, "*" | "_" | "<i>"),
                        Format::Strike => matches!(prefix, "~~" | "<del>"),
                        Format::Code => prefix == "`",
                        _ => false,
                    }
            })
            .min_by_key(|w| w.full.len())
    });
    if let Some(w) = wrapper {
        let source = buffer.text();
        let open = &source[w.full.start..w.body.start];
        let close = &source[w.body.end..w.full.end];
        let mut value = String::new();
        if a > w.body.start {
            value.push_str(open);
            value.push_str(&source[w.body.start..a]);
            value.push_str(close);
        }
        let start = value.len();
        value.push_str(&source[a..b]);
        let end = value.len();
        if b < w.body.end {
            value.push_str(open);
            value.push_str(&source[b..w.body.end]);
            value.push_str(close);
        }
        buffer.replace_range_select(w.full, &value, start..end);
        return;
    }
    if buffer.has_selection() {
        if super::wrap_selection(buffer, parsed, open, close) {
            return;
        }
        // 富文本模式把标记序列化成 HTML。Markdown 的单个 `*` 斜体分隔符
        // 在空白/标点边界有歧义，重新解析可能对应到另一段源码区间，
        // Ctrl+I 按下时选中的字形就会消失。空光标路径用的是无歧义标签，
        // 这里也用它，让可见选区保持稳定。
        if format == Format::Italic {
            let source = buffer.selected_text().to_owned();
            let (wrapped, selection) =
                crate::ui::format::wrap_inline_segments(&source, open, close);
            buffer.replace_range_select(a..b, &wrapped, selection);
        } else {
            crate::ui::format::apply(buffer, format);
        }
        return;
    }
    let at = buffer.cursor();
    if buffer.text()[..at].ends_with(open) && buffer.text()[at..].starts_with(close) {
        buffer.replace_range(at - open.len()..at + close.len(), "");
        return;
    }
    // HTML 本来就是 Mochi Markdown 格式的一部分。空标记仍是合法的
    // 插入位置，不像 ****（那是一条 Markdown 水平线）。
    buffer.replace_range_select(at..at, &format!("{open}{close}"), open.len()..open.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mochi_button_block_deletes_atomically_on_backspace_and_delete() {
        let source = "前文\n\n```mochi-button\n{\"label\":\"执行\",\"tools\":[{\"tool\":\"console_navigate\",\"args\":{}}]}\n```\n\n后文\n";
        for (at_end, backward) in [(true, true), (false, false)] {
            let mut buffer = TextBuffer::new(source);
            let parsed = crate::ui::document::parse_ranged(source);
            let btn = parsed
                .blocks
                .iter()
                .find(|b| is_script_button(&b.block))
                .unwrap();
            buffer.set_cursor(if at_end { btn.end } else { btn.start }, false);
            delete(&mut buffer, backward, &parsed);
            assert!(
                !buffer.text().contains("mochi-button"),
                "脚本按钮块应被原子删除: {}",
                buffer.text()
            );
            assert!(buffer.text().contains("前文") && buffer.text().contains("后文"));
            assert!(buffer.undo());
            assert_eq!(buffer.text(), source);
        }
    }

    #[test]
    fn bof_and_eof_containers_tables_and_code_blocks_escape_cleanly_and_undo() {
        // 1. BOF & EOF container outer typing and Enter
        let container_src = ":::mochi-highlight color=\"blue\" title=\"Note\"\n内容\n:::";
        let mut buf = TextBuffer::new(container_src);
        buf.set_cursor(0, false);
        insert(&mut buf, "顶部文字");
        assert_eq!(buf.text(), format!("顶部文字\n{container_src}"));
        assert!(buf.undo());

        buf.set_cursor(0, false);
        enter(&mut buf, false);
        assert_eq!(buf.text(), format!("\n{container_src}"));
        assert_eq!(buf.cursor(), 0);
        assert!(buf.undo());

        buf.set_cursor(container_src.len(), false);
        insert(&mut buf, "底部文字");
        assert_eq!(buf.text(), format!("{container_src}\n底部文字"));
        assert!(buf.undo());

        buf.set_cursor(container_src.len(), false);
        enter(&mut buf, false);
        assert_eq!(buf.text(), format!("{container_src}\n"));
        assert_eq!(buf.cursor(), container_src.len() + 1);

        // 2. BOF Table Enter at rb.start vs rb.end & Backspace/Delete table removal
        let marker = "<!-- mochi:block block_00000000-0000-4000-8000-000000000009 -->";
        let table_src = format!("{marker}\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n后文");
        let tbl_start = table_src.find("| A |").unwrap();
        let mut tbuf = TextBuffer::new(&table_src);
        tbuf.set_cursor(tbl_start, false);
        enter(&mut tbuf, false);
        assert_eq!(tbuf.text(), format!("\n{table_src}"));
        assert_eq!(tbuf.cursor(), 0);
        assert!(tbuf.undo());

        // Backspace at col 0 of paragraph below table moves onto table outer end, then deletes table
        let after_pos = table_src.find("后文").unwrap();
        tbuf.set_cursor(after_pos, false);
        let parsed = crate::ui::document::parse_ranged(tbuf.text());
        delete(&mut tbuf, true, &parsed);
        let tbl_end = parsed.blocks[0].end;
        assert_eq!(tbuf.cursor(), tbl_end);
        delete(&mut tbuf, true, &parsed);
        assert_eq!(tbuf.text(), "后文");
        assert!(tbuf.undo());
        assert_eq!(tbuf.text(), table_src);

        // 3. Code block with metadata at rb.start: Enter keeps metadata attached to code fence
        let meta = "<!-- mochi-code-block title=\"Demo\" collapsed=\"false\" -->";
        let code_src = format!("{meta}\n```rs\nfn main() {{}}\n```");
        let fence_start = code_src.find("```rs").unwrap();
        let mut cbuf = TextBuffer::new(&code_src);
        cbuf.set_cursor(fence_start, false);
        enter(&mut cbuf, false);
        assert_eq!(cbuf.text(), format!("\n{code_src}"));
        assert_eq!(cbuf.cursor(), 0);
    }

    #[test]
    fn ime_compose_at_offset_zero_before_atomic_block_and_container_does_not_underflow() {
        // 1. Offset 0 before an atomic divider with newline composition value (previously underflowed `0 - 1`)
        let mut divider_buf = TextBuffer::new("---\n后文");
        divider_buf.set_cursor(0, false);
        compose(&mut divider_buf, "\n", 1);
        let (preview, range) = divider_buf.display_text();
        let (start, end) = range.expect("composition active");
        assert!(preview.is_char_boundary(start) && preview.is_char_boundary(end));
        assert_eq!(&preview[start..end], "\n");

        // 2. Offset 0 before a table with multibyte IME composition text
        let mut table_buf = TextBuffer::new("| A | B |\n| --- | --- |\n| 1 | 2 |");
        table_buf.set_cursor(0, false);
        compose(&mut table_buf, "你好", "你".len());
        let (preview, range) = table_buf.display_text();
        let (start, end) = range.expect("composition active");
        assert!(preview.is_char_boundary(start) && preview.is_char_boundary(end));
        assert_eq!(&preview[start..end], "你好");

        // 3. Offset 0 before an open container header with newline composition
        let container_src = ":::mochi-highlight color=\"blue\" title=\"Note\"\n内容\n:::";
        let mut open_container_buf = TextBuffer::new(container_src);
        open_container_buf.set_cursor(0, false);
        compose(&mut open_container_buf, "\n", 1);
        let (preview, range) = open_container_buf.display_text();
        let (start, end) = range.expect("composition active");
        assert!(preview.is_char_boundary(start) && preview.is_char_boundary(end));
        assert_eq!(&preview[start..end], "\n");

        // 4. Cursor on closed details container header with IME composition
        let closed_details = "<details>\n<summary>折叠</summary>\n正文\n</details>";
        let mut closed_buf = TextBuffer::new(closed_details);
        closed_buf.set_cursor(0, false);
        compose(&mut closed_buf, "测试", "测试".len());
        let (preview, range) = closed_buf.display_text();
        let (start, end) = range.expect("composition active");
        assert!(preview.is_char_boundary(start) && preview.is_char_boundary(end));
        assert_eq!(&preview[start..end], "测试");
    }

    #[test]
    fn clear_format_unwraps_enclosing_and_nested_wrappers() {
        let mut buf = TextBuffer::new("<span style=\"color:#f00\">**hello world**</span>");
        let start = buf.text().find("hello").unwrap();
        let end = start + "hello".len();
        buf.set_cursor(start, false);
        buf.set_cursor(end, true);
        apply_format(&mut buf, crate::ui::format::Format::ClearFormat);
        assert_eq!(
            buf.text(),
            "hello<span style=\"color:#f00\">** world**</span>"
        );
        assert_eq!(buf.selected_text(), "hello");
    }

    #[test]
    fn italic_on_multiline_selection_wraps_each_paragraph_separately() {
        let mut buf = TextBuffer::new("first\n\nsecond");
        let end = buf.text().len();
        buf.set_cursor(0, false);
        buf.set_cursor(end, true);
        apply_format(&mut buf, crate::ui::format::Format::Italic);
        assert_eq!(buf.text(), "<em>first</em>\n\n<em>second</em>");
    }

    #[test]
    fn list_indent_handles_tab_noop_outdent_and_preserves_selection() {
        let mut noop = TextBuffer::new("- item");
        noop.set_cursor(2, false);
        indent(&mut noop, true);
        assert_eq!(noop.text(), "- item");
        assert!(!noop.dirty());

        let mut tabbed = TextBuffer::new("\t- item");
        tabbed.set_cursor(3, false);
        tabbed.set_cursor(7, true);
        indent(&mut tabbed, true);
        assert_eq!(tabbed.text(), "- item");
        assert_eq!(tabbed.selected_text(), "item");

        indent(&mut tabbed, false);
        assert_eq!(tabbed.text(), "  - item");
        assert_eq!(tabbed.selected_text(), "item");
    }
}

//! 移除单一颜色属性，同时保留原文本及其余嵌套样式标签。
use super::*;

#[derive(Default)]
struct Fragment {
    text: String,
    start: usize,
    end: usize,
}
impl Fragment {
    fn append(&mut self, next: Fragment) {
        if self.text.is_empty() {
            self.start = next.start;
        }
        self.end = self.text.len() + next.end;
        self.text.push_str(&next.text);
    }
}
struct Change {
    range: Range<usize>,
    text: String,
    selection: Range<usize>,
}

/// A caret splits its active color shell. Neighbors keep their style; the next
/// insertion uses the document's default color and the other active formatting.
pub fn clear_color(buffer: &mut TextBuffer, highlight: bool) -> bool {
    let source = buffer.text();
    let (mut a, mut b) = buffer.selection();
    let parsed = crate::ui::document::parse_ranged(source);
    let mut wrappers = Vec::new();
    let mut visible = Vec::new();
    let mut excluded = Vec::new();
    let mut tables = Vec::new();
    for block in &parsed.blocks {
        if let Block::Container(panel) = &block.block {
            excluded.push(panel.header.clone());
            excluded.push(panel.footer.clone());
        }
        if matches!(
            block.block,
            Block::Code { .. } | Block::Math(_) | Block::Interactive(_) | Block::Image { .. }
        ) {
            excluded.push(block.start..block.end);
            continue;
        }
        let maps = if matches!(block.block, Block::Table { .. }) {
            let cells = table_cells(block, source);
            let mut cursor = block.start;
            for cell in &cells {
                excluded.push(cursor..cell.start);
                cursor = cell.end;
            }
            excluded.push(cursor..block.end);
            let maps = cells
                .iter()
                .map(|cell| {
                    Mapping::inline_with_references(source, cell.clone(), &parsed.references)
                })
                .collect::<Vec<_>>();
            tables.push((block.start..block.end, cells));
            maps
        } else {
            vec![Mapping::block_with_references(
                block,
                source,
                &parsed.references,
            )]
        };
        for map in maps {
            for unit in &map.units {
                visible.push(unit.source.clone());
                if a == b && unit.source.start < a && a < unit.source.end {
                    return false;
                }
                if a < b {
                    if unit.source.start < a && a < unit.source.end {
                        a = unit.source.start;
                    }
                    if unit.source.start < b && b < unit.source.end {
                        b = unit.source.end;
                    }
                }
            }
            wrappers.extend(map.wrappers.iter());
        }
    }
    if a < b && !visible.iter().any(|unit| unit.start < b && unit.end > a) {
        return false;
    }
    let code = wrappers
        .iter()
        .filter(|wrapper| {
            let open = &source[wrapper.full.start..wrapper.body.start];
            open.starts_with('`')
                || open
                    .get(..5)
                    .is_some_and(|tag| tag.eq_ignore_ascii_case("<code"))
                || open
                    .get(..4)
                    .is_some_and(|tag| tag.eq_ignore_ascii_case("<kbd"))
        })
        .map(|wrapper| wrapper.full.clone())
        .collect::<Vec<_>>();
    // Code contents are literal source, including markup-looking text. Keep a
    // code wrapper's own style editable, but never treat its contents as wrappers.
    wrappers.retain(|wrapper| {
        !code.iter().any(|range| {
            range != &wrapper.full
                && range.start <= wrapper.full.start
                && wrapper.full.end <= range.end
        })
    });
    excluded.extend(code);
    // Also balance HTML links and spans that cross physical paragraph lines.
    collect_html(source, parsed.body_start, &excluded, &mut wrappers);
    wrappers.retain(|wrapper| {
        tables.iter().all(|(table, cells)| {
            wrapper.full.end <= table.start
                || wrapper.full.start >= table.end
                || cells
                    .iter()
                    .any(|cell| cell.start <= wrapper.full.start && wrapper.full.end <= cell.end)
        })
    });
    wrappers.sort_by_key(|wrapper| {
        (
            wrapper.full.start,
            std::cmp::Reverse(wrapper.full.end),
            wrapper.body.start,
        )
    });
    wrappers.dedup();
    if a == b
        && wrappers.iter().any(|wrapper| {
            (wrapper.full.start < a && a < wrapper.body.start)
                || (wrapper.body.end < a && a < wrapper.full.end)
        })
    {
        return false;
    }
    let targets = wrappers
        .iter()
        .filter(|wrapper| {
            let selected = if a == b {
                wrapper.body.start <= a && a <= wrapper.body.end
            } else {
                a < wrapper.body.end && b > wrapper.body.start
            };
            selected && cleared_edges(source, wrapper, highlight).is_some()
        })
        .collect::<Vec<_>>();
    let roots = targets
        .iter()
        .copied()
        .filter(|candidate| {
            !targets.iter().any(|outer| {
                outer.full != candidate.full
                    && outer.full.start <= candidate.full.start
                    && outer.full.end >= candidate.full.end
            })
        })
        .collect::<Vec<_>>();
    if roots.is_empty() {
        return false;
    }
    let mut changes = Vec::new();
    for root in roots {
        let start = a.clamp(root.body.start, root.body.end);
        let end = b.clamp(root.body.start, root.body.end);
        let mut text = String::new();
        if start > root.body.start {
            let before = render_node(
                source,
                &wrappers,
                root,
                root.body.start..start,
                false,
                highlight,
                false,
            );
            // A selection inside a nested wrapper can leave only opening tags
            // before it. Such a fragment must not create an empty color shell.
            if before.start < before.end {
                text.push_str(&before.text);
            }
        }
        let middle = render_node(source, &wrappers, root, start..end, true, highlight, a == b);
        let selected = text.len() + middle.start..text.len() + middle.end;
        text.push_str(&middle.text);
        if end < root.body.end {
            let after = render_node(
                source,
                &wrappers,
                root,
                end..root.body.end,
                false,
                highlight,
                false,
            );
            if after.start < after.end {
                text.push_str(&after.text);
            }
        }
        changes.push(Change {
            range: root.full.clone(),
            text,
            selection: selected,
        });
    }
    let mapped = |at: usize, end: bool| {
        let mut delta = 0isize;
        for change in &changes {
            if at < change.range.start {
                break;
            }
            if at <= change.range.end {
                let local = if end {
                    change.selection.end
                } else {
                    change.selection.start
                };
                return change.range.start.saturating_add_signed(delta) + local;
            }
            delta += change.text.len() as isize - change.range.len() as isize;
        }
        at.saturating_add_signed(delta)
    };
    let selection = mapped(a, false)..mapped(b, true);
    let mut result = source.to_owned();
    for change in changes.iter().rev() {
        result.replace_range(change.range.clone(), &change.text);
    }
    if result == source {
        return false;
    }
    buffer.replace_range_select(0..source.len(), &result, selection);
    true
}

pub(super) fn table_cells(block: &RangedBlock, source: &str) -> Vec<Range<usize>> {
    let raw = &source[block.start..block.end];
    if let Some((rows, _)) = crate::ui::document::parse_html_table_cells(raw) {
        return rows
            .into_iter()
            .flatten()
            .map(|cell| block.start + cell.range.start..block.start + cell.range.end)
            .collect();
    }
    let mut cells = Vec::new();
    let mut offset = block.start;
    for (row, line) in raw.split_inclusive('\n').enumerate() {
        if row != 1 {
            cells.extend(crate::ui::table_edit::ranges(line, offset));
        }
        offset += line.len();
    }
    cells
}

fn children<'a>(wrappers: &'a [Wrapper], body: &Range<usize>) -> Vec<&'a Wrapper> {
    let mut result = Vec::new();
    let mut end = body.start;
    for wrapper in wrappers {
        if wrapper.full.start >= end
            && wrapper.full.start >= body.start
            && wrapper.full.end <= body.end
        {
            result.push(wrapper);
            end = wrapper.full.end;
        }
    }
    result
}

fn render_node(
    source: &str,
    wrappers: &[Wrapper],
    node: &Wrapper,
    clip: Range<usize>,
    clear: bool,
    highlight: bool,
    caret: bool,
) -> Fragment {
    let (open, close) = if clear {
        cleared_edges(source, node, highlight).unwrap_or_else(|| original_edges(source, node))
    } else {
        original_edges(source, node)
    };
    let children = children(wrappers, &node.body);
    let mut body = Fragment::default();
    if caret {
        if let Some(child) = children
            .iter()
            .find(|child| child.body.start <= clip.start && clip.start <= child.body.end)
        {
            body = render_node(source, wrappers, child, clip, clear, highlight, true);
        }
    } else {
        let mut cursor = node.body.start;
        for child in children {
            append_raw(&mut body, source, cursor..child.full.start, &clip);
            let start = child.body.start.max(clip.start);
            let end = child.body.end.min(clip.end);
            if start < end
                || (child.body.is_empty()
                    && clip.start <= child.full.start
                    && child.full.end <= clip.end)
            {
                body.append(render_node(
                    source,
                    wrappers,
                    child,
                    start..end,
                    clear,
                    highlight,
                    false,
                ));
            }
            cursor = child.full.end;
        }
        append_raw(&mut body, source, cursor..node.body.end, &clip);
    }
    Fragment {
        start: open.len() + body.start,
        end: open.len() + body.end,
        text: format!("{open}{}{close}", body.text),
    }
}

fn append_raw(fragment: &mut Fragment, source: &str, range: Range<usize>, clip: &Range<usize>) {
    let start = range.start.max(clip.start);
    let end = range.end.min(clip.end);
    if start < end {
        let text = source[start..end].to_owned();
        let end = text.len();
        fragment.append(Fragment {
            text,
            start: 0,
            end,
        });
    }
}
fn original_edges(source: &str, wrapper: &Wrapper) -> (String, String) {
    (
        source[wrapper.full.start..wrapper.body.start].to_owned(),
        source[wrapper.body.end..wrapper.full.end].to_owned(),
    )
}

fn cleared_edges(source: &str, wrapper: &Wrapper, highlight: bool) -> Option<(String, String)> {
    let header = &source[wrapper.full.start..wrapper.body.start];
    if highlight && header == "==" {
        return Some((String::new(), String::new()));
    }
    let (name, name_range, _) = tag(header, 0)?;
    let mark = highlight && name == "mark";
    let mut edits = Vec::new();
    let bytes = header.as_bytes();
    let mut at = name_range.end;
    while at < header.len() {
        let attr_start = at;
        while at < header.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let key_start = at;
        while at < header.len()
            && (bytes[at].is_ascii_alphanumeric() || matches!(bytes[at], b'-' | b'_' | b':'))
        {
            at += 1;
        }
        if key_start == at {
            break;
        }
        let style = header[key_start..at].eq_ignore_ascii_case("style");
        while at < header.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if bytes.get(at) != Some(&b'=') {
            continue;
        }
        at += 1;
        while at < header.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let quote = bytes
            .get(at)
            .copied()
            .filter(|quote| matches!(quote, b'\'' | b'"'));
        if quote.is_some() {
            at += 1;
        }
        let value_start = at;
        while at < header.len()
            && if let Some(quote) = quote {
                bytes[at] != quote
            } else {
                !bytes[at].is_ascii_whitespace() && bytes[at] != b'>'
            }
        {
            at += 1;
        }
        let value_end = at;
        if quote.is_some() && at < header.len() {
            at += 1;
        }
        if style {
            let value = &header[value_start..value_end];
            let stripped = strip_css(value, highlight);
            if stripped != value {
                if stripped.trim().is_empty() {
                    edits.push((attr_start..at, String::new()));
                } else {
                    edits.push((value_start..value_end, stripped));
                }
            }
        }
    }
    if edits.is_empty() && !mark {
        return None;
    }
    let mut open = header.to_owned();
    for (range, replacement) in edits.into_iter().rev() {
        open.replace_range(range, &replacement);
    }
    let close = if mark {
        open.replace_range(name_range.clone(), "span");
        "</span>".to_owned()
    } else {
        source[wrapper.body.end..wrapper.full.end].to_owned()
    };
    let new_name_end = if mark {
        name_range.start + 4
    } else {
        name_range.end
    };
    if matches!(name.as_str(), "span" | "mark")
        && open[new_name_end..]
            .trim()
            .trim_end_matches('>')
            .trim()
            .is_empty()
    {
        Some((String::new(), String::new()))
    } else {
        Some((open, close))
    }
}

fn strip_css(css: &str, highlight: bool) -> String {
    let mut result = String::new();
    let mut start = 0;
    let mut quote = None;
    let mut parens = 0usize;
    let mut escaped = false;
    for (at, ch) in css.char_indices().chain(std::iter::once((css.len(), ';'))) {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            }
            continue;
        }
        if matches!(ch, '\'' | '"') {
            quote = Some(ch);
            continue;
        }
        if ch == '(' {
            parens += 1;
        }
        if ch == ')' {
            parens = parens.saturating_sub(1);
        }
        if ch == ';' && parens == 0 {
            let end = (at + usize::from(at < css.len())).min(css.len());
            let declaration = &css[start..at];
            let key = declaration
                .split_once(':')
                .map(|(key, _)| key.trim())
                .unwrap_or("");
            let remove = if highlight {
                key.eq_ignore_ascii_case("background-color")
                    || key.eq_ignore_ascii_case("background")
            } else {
                key.eq_ignore_ascii_case("color")
            };
            if !remove {
                result.push_str(&css[start..end]);
            }
            start = end;
        }
    }
    result
}

fn tag(source: &str, start: usize) -> Option<(String, Range<usize>, usize)> {
    let bytes = source.as_bytes();
    if bytes.get(start) != Some(&b'<') {
        return None;
    }
    let mut at = start + 1 + usize::from(bytes.get(start + 1) == Some(&b'/'));
    let name_start = at;
    while at < source.len() && bytes[at].is_ascii_alphanumeric() {
        at += 1;
    }
    if at == name_start {
        return None;
    }
    let name_end = at;
    let mut quote = None;
    while at < source.len() {
        let ch = bytes[at];
        if let Some(active) = quote {
            if ch == active {
                quote = None;
            }
        } else if matches!(ch, b'\'' | b'"') {
            quote = Some(ch);
        } else if ch == b'>' {
            return Some((
                source[name_start..name_end].to_ascii_lowercase(),
                name_start..name_end,
                at + 1,
            ));
        }
        at += 1;
    }
    None
}

fn collect_html(
    source: &str,
    start: usize,
    excluded: &[Range<usize>],
    wrappers: &mut Vec<Wrapper>,
) {
    let mut stack: Vec<(String, usize, usize)> = Vec::new();
    let mut at = start;
    while at < source.len() {
        if let Some(range) = excluded
            .iter()
            .find(|range| range.start <= at && at < range.end)
        {
            at = range.end;
            continue;
        }
        if source.as_bytes()[at] != b'<' {
            at += source[at..].chars().next().unwrap().len_utf8();
            continue;
        }
        if source[at..].starts_with("<!--") {
            at = source[at + 4..]
                .find("-->")
                .map(|end| at + 4 + end + 3)
                .unwrap_or(source.len());
            continue;
        }
        if source.as_bytes()[..at]
            .iter()
            .rev()
            .take_while(|byte| **byte == b'\\')
            .count()
            % 2
            == 1
        {
            at += 1;
            continue;
        }
        let Some((name, _, end)) = tag(source, at) else {
            at += 1;
            continue;
        };
        if !matches!(
            name.as_str(),
            "span" | "mark" | "strong" | "b" | "em" | "i" | "u" | "s" | "del" | "a" | "code"
        ) {
            at = end;
            continue;
        }
        if source.as_bytes().get(at + 1) == Some(&b'/') {
            if let Some(index) = stack.iter().rposition(|(open, _, _)| *open == name) {
                let (_, full_start, body_start) = stack[index].clone();
                stack.truncate(index);
                wrappers.push(Wrapper {
                    full: full_start..end,
                    body: body_start..at,
                });
            }
        } else if !source[at..end]
            .trim_end_matches('>')
            .trim_end()
            .ends_with('/')
        {
            stack.push((name, at, end));
        }
        at = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn select(source: &str, selected: &str) -> TextBuffer {
        let mut buffer = TextBuffer::new(source);
        let start = source.find(selected).unwrap();
        buffer.set_cursor(start, false);
        buffer.set_cursor(start + selected.len(), true);
        buffer
    }
    #[test]
    fn clear_markdown_highlight_keeps_raw_keyboard_text_and_undo() {
        let source = "==**高亮**==<kbd>==字面==<mark>原文</mark></kbd>";
        let mut buffer = select(source, "高亮");
        assert!(clear_color(&mut buffer, true));
        assert_eq!(
            buffer.text(),
            "**高亮**<kbd>==字面==<mark>原文</mark></kbd>"
        );
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
        assert!(!clear_color(&mut select(source, "原文"), true));
    }
    #[test]
    fn foreground_clear_preserves_nested_bold_links_neighbor_color_and_undo() {
        let source = "<span style=\"color: #123456; background-color: #FFF2CC\">**a[中间](https://example.com)b**</span>";
        let mut buffer = select(source, "中间");
        assert!(clear_color(&mut buffer, false));
        assert!(
            buffer
                .text()
                .contains("color: #123456; background-color: #FFF2CC\">**a**</span>"),
            "{}",
            buffer.text()
        );
        assert!(
            buffer.text().contains(
                "<span style=\" background-color: #FFF2CC\">**[中间](https://example.com)**</span>"
            ),
            "{}",
            buffer.text()
        );
        assert!(
            buffer
                .text()
                .contains("color: #123456; background-color: #FFF2CC\">**b**</span>"),
            "{}",
            buffer.text()
        );
        assert_eq!(buffer.selected_text(), "中间");
        buffer.undo();
        assert_eq!(buffer.text(), source);
        assert_eq!(buffer.selected_text(), "中间");
        buffer.redo();
        assert_eq!(buffer.selected_text(), "中间");
    }
    #[test]
    fn highlight_clear_removes_implicit_mark_background_and_preserves_other_css() {
        let source = "<mark style='color:#2878C7;background-color:#ffff00;letter-spacing:1px'><strong><a href='/x'>a中b</a></strong></mark>";
        let mut buffer = select(source, "中");
        assert!(clear_color(&mut buffer, true));
        assert!(buffer.text().contains("<span style='color:#2878C7;letter-spacing:1px'><strong><a href='/x'>中</a></strong></span>"), "{}", buffer.text());
        assert!(buffer.text().contains("<mark style='color:#2878C7;background-color:#ffff00;letter-spacing:1px'><strong><a href='/x'>a</a></strong></mark>"));
        assert_eq!(buffer.selected_text(), "中");
        let mut implicit = select("<mark>甲乙</mark>", "甲乙");
        assert!(clear_color(&mut implicit, true));
        assert_eq!(implicit.text(), "甲乙");
    }
    #[test]
    fn full_clear_removes_all_nested_foreground_and_uses_theme_text_in_dark_mode() {
        let source = "<span style=\"color:#D64545\"><strong style=\"color:#2878C7;font-weight:700\">文字</strong></span>";
        assert!(crate::ui::text::parse_inline(source)
            .iter()
            .any(|run| matches!(
                run.emphasis,
                crate::ui::text::Emphasis::Styled { fg: Some(_), .. }
            )));
        let mut buffer = select(source, "文字");
        assert!(clear_color(&mut buffer, false));
        assert_eq!(
            buffer.text(),
            "<strong style=\"font-weight:700\">文字</strong>"
        );
        assert!(!buffer.text().contains("#000000"));
        let cleared = buffer.text().to_owned();
        assert!(!clear_color(&mut buffer, false));
        buffer.undo();
        assert_eq!(buffer.text(), source);
        buffer.redo();
        assert_eq!(buffer.text(), cleared);
        let runs = crate::ui::text::parse_inline(buffer.text());
        assert!(runs.iter().all(|run| !matches!(
            run.emphasis,
            crate::ui::text::Emphasis::Styled { fg: Some(_), .. }
        )));
        for dark in [false, true] {
            let p = crate::ui::theme::tokens().palette(dark);
            assert!(crate::ui::theme::contrast(p.foreground, p.background) >= 4.5);
        }
        let mut highlight = select("<mark><strong>文字</strong></mark>", "文字");
        assert!(clear_color(&mut highlight, true));
        assert_eq!(highlight.text(), "<strong>文字</strong>");
    }
    #[test]
    fn caret_clear_preserves_paragraph_and_neighbors_and_types_with_other_formatting() {
        let source = "前文\n<span style=\"color:red\"><strong>ab</strong></span>\n后文";
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(source.find("ab").unwrap() + 1, false);
        assert!(clear_color(&mut buffer, false));
        assert!(buffer.text().starts_with("前文\n"));
        assert!(buffer.text().ends_with("\n后文"));
        assert!(!buffer.has_selection());
        insert(&mut buffer, "中");
        assert!(
            buffer
                .text()
                .contains("</span><strong>中</strong><span style=\"color:red\">"),
            "{}",
            buffer.text()
        );
        buffer.undo();
        buffer.undo();
        assert_eq!(buffer.text(), source);
        let mut empty = TextBuffer::new("段落<span style=\"color:red\"></span>结尾");
        empty.set_cursor(empty.text().find("</span>").unwrap(), false);
        assert!(clear_color(&mut empty, false));
        assert_eq!(empty.text(), "段落结尾");
        let mut plain = select("普通段落", "普通");
        assert!(!clear_color(&mut plain, false));
        assert_eq!(plain.text(), "普通段落");
    }
    #[test]
    fn css_removal_is_exact_case_insensitive_and_preserves_quoted_values() {
        assert_eq!(
            strip_css(
                "background:url('a;b');color:red;--token:'x;y';border:1px solid red",
                false
            ),
            "background:url('a;b');--token:'x;y';border:1px solid red"
        );
        assert_eq!(
            strip_css(
                "COLOR:red; color:blue; background-color:yellow; border-color:red",
                false
            ),
            " background-color:yellow; border-color:red"
        );
        assert_eq!(
            strip_css("background:red;background-color:blue;color:white", true),
            "color:white"
        );
        let source =
            "<span data-label=\"style='color:red'\" style='color:red;font-style:italic'>字</span>";
        let mut buffer = select(source, "字");
        assert!(clear_color(&mut buffer, false));
        assert!(buffer.text().contains("data-label=\"style='color:red'\""));
        assert!(buffer.text().contains("style='font-style:italic'"));
        let source = "<span style='color:red'><strong>正文</strong></span>";
        let mut syntax = select(source, "<strong>");
        assert!(!clear_color(&mut syntax, false));
        assert_eq!(syntax.text(), source);
        syntax.set_cursor(source.find("strong").unwrap() + 1, false);
        assert!(!clear_color(&mut syntax, false));
        assert_eq!(syntax.text(), source);
    }
    #[test]
    fn clear_across_disjoint_wrappers_keeps_plain_text_blocks_and_literal_code() {
        let source = "<span style='color:red'>甲乙</span>\n中间\n<span style='color:blue'>丙丁</span>\n\n`<span style='color:red'>源码</span>`";
        let mut buffer = TextBuffer::new(source);
        buffer.set_cursor(source.find('乙').unwrap(), false);
        buffer.set_cursor(source.find('丁').unwrap(), true);
        assert!(clear_color(&mut buffer, false));
        assert!(
            buffer.text().contains(
                "<span style='color:red'>甲</span>乙\n中间\n丙<span style='color:blue'>丁</span>"
            ),
            "{}",
            buffer.text()
        );
        assert!(buffer
            .text()
            .ends_with("`<span style='color:red'>源码</span>`"));
        assert_eq!(buffer.selected_text(), "乙\n中间\n丙");
        let source = "<span style='color:red'>a $x+y$ b</span>";
        let mut atomic = select(source, "x+y");
        assert!(clear_color(&mut atomic, false));
        assert_eq!(atomic.selected_text(), "$x+y$");
        assert!(atomic
            .text()
            .contains("</span>$x+y$<span style='color:red'>"));
    }

    fn assert_cleared_cell_style(buffer: &TextBuffer, highlight: bool) {
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        let table = parsed
            .blocks
            .iter()
            .find(|block| matches!(block.block, Block::Table { .. }))
            .unwrap();
        let cells = table_cells(table, buffer.text());
        assert_eq!(cells.len(), 4);
        let cell = cells
            .iter()
            .find(|cell| buffer.text()[(*cell).clone()].contains('甲'))
            .unwrap();
        let runs = crate::ui::text::parse_inline(&buffer.text()[cell.clone()]);
        let selected = runs.iter().find(|run| run.text.contains('甲')).unwrap();
        let neighbor = runs.iter().find(|run| run.text.contains('乙')).unwrap();
        match selected.emphasis {
            crate::ui::text::Emphasis::Styled { fg, bg, flags } => {
                assert_eq!(fg, highlight.then_some(0xEF4444));
                assert_eq!(bg, (!highlight).then_some(0xFFF2CC));
                assert_ne!(flags & 1, 0);
            }
            emphasis => panic!("expected retained style: {emphasis:?}"),
        }
        assert!(matches!(
            neighbor.emphasis,
            crate::ui::text::Emphasis::Styled {
                fg: Some(0xEF4444),
                bg: Some(0xFFF2CC),
                ..
            }
        ));
        assert_eq!(buffer.selected_text(), "甲");
    }

    #[test]
    fn markdown_table_cells_clear_foreground_and_highlight_without_changing_table_or_literal_code()
    {
        let literal = "`<span style='color:#EF4444;background-color:#FFF2CC'>literal</span>`";
        for highlight in [false, true] {
            let tag = if highlight { "mark" } else { "span" };
            let source = format!("前段\r\n\r\n| h | code |\r\n| :--- | ---: |\r\n| a<{tag} style='color:#EF4444;background-color:#FFF2CC'><strong>甲乙</strong></{tag}>b | {literal} |\r\n\r\n后段");
            let mut buffer = select(&source, "甲");
            assert!(clear_color(&mut buffer, highlight));
            assert!(buffer
                .text()
                .starts_with("前段\r\n\r\n| h | code |\r\n| :--- | ---: |\r\n| a"));
            assert!(buffer
                .text()
                .ends_with(&format!("b | {literal} |\r\n\r\n后段")));
            assert_cleared_cell_style(&buffer, highlight);
            buffer.undo();
            assert_eq!(buffer.text(), source);
            assert_eq!(buffer.selected_text(), "甲");
            buffer.redo();
            assert_cleared_cell_style(&buffer, highlight);
            let mut code = select(&source, "literal");
            assert!(!clear_color(&mut code, highlight));
            assert_eq!(code.text(), source);
        }
    }

    #[test]
    fn html_table_cells_clear_foreground_and_highlight_preserve_cell_tags_and_undo() {
        let literal = "`<mark style='color:#EF4444;background-color:#FFF2CC'>literal</mark>`";
        for highlight in [false, true] {
            let tag = if highlight { "mark" } else { "span" };
            let source = format!("前段\n\n<table data-id='keep'><thead><tr><th>h</th><th>code</th></tr></thead><tbody><tr><td data-row='keep'>a<{tag} style='color:#EF4444;background-color:#FFF2CC'><strong>甲乙</strong></{tag}>b</td><td>{literal}</td></tr></tbody></table>\n\n后段");
            let mut buffer = select(&source, "甲");
            assert!(clear_color(&mut buffer, highlight));
            assert!(buffer.text().starts_with("前段\n\n<table data-id='keep'><thead><tr><th>h</th><th>code</th></tr></thead><tbody><tr><td data-row='keep'>a"));
            assert!(buffer.text().ends_with(&format!(
                "b</td><td>{literal}</td></tr></tbody></table>\n\n后段"
            )));
            assert_cleared_cell_style(&buffer, highlight);
            buffer.undo();
            assert_eq!(buffer.text(), source);
            buffer.redo();
            assert_cleared_cell_style(&buffer, highlight);
            let mut code = select(&source, "literal");
            assert!(!clear_color(&mut code, highlight));
            assert_eq!(code.text(), source);
        }
        let source = "<table><tr><td><code><span style='color:#EF4444'>literal</span></code></td></tr></table>";
        let mut code = select(source, "literal");
        assert!(!clear_color(&mut code, false));
        assert_eq!(code.text(), source);
    }
}

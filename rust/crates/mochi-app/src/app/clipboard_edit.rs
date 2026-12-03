//! 真实剪贴板内容会在进入文档时转换。表单字段和源码始终保留原文；
//! 只有 AI 输入框和富文档编辑器会把剪贴板图片作为附件处理。
use super::*;

impl App {
    pub(super) fn table_cell_clipboard_active(&self) -> bool {
        self.input_text_target() == TextTarget::Focused && self.focus == Focus::TableCell
    }
    fn ai_input_clipboard_active(&self) -> bool {
        self.input_text_target() == TextTarget::Focused && self.focus == Focus::AiInput
    }
    pub(crate) fn active_cursor_in_code_or_math(&self) -> bool {
        if self.input_text_target() == TextTarget::Focused
            && matches!(self.focus, Focus::Math | Focus::CodeTitle)
        {
            return true;
        }
        let Some(buffer) = self
            .editing_file()
            .then(|| self.shell.active()?.buffer())
            .flatten()
        else {
            return false;
        };
        if self.content() == MainContent::Document {
            if let Some(parsed) = self.doc.cached_parsed(buffer.text()) {
                return cursor_in_code_or_math_with_parsed(
                    buffer.text(),
                    parsed,
                    buffer.cursor(),
                    buffer.selection(),
                );
            }
        }
        cursor_in_code_or_math_context(buffer.text(), buffer.cursor(), buffer.selection())
    }
    fn clipboard_rich_target(&self) -> bool {
        self.table_cell_clipboard_active()
            || (self.editing_file()
                && self.content() == MainContent::Document
                && !self.active_cursor_in_code_or_math())
    }
    pub(super) fn clipboard_paste_mode(&mut self, plain: bool) -> bool {
        self.clipboard_paste_mode_with(
            plain,
            platform::read_clipboard_text,
            platform::read_clipboard_html,
            platform::read_clipboard_image,
            || platform::desktop_files::read_file_clipboard().map(|c| c.map(|c| c.paths)),
        )
    }

    /// 剪贴板来源可注入，便于在不访问系统剪贴板的情况下覆盖 AI 附件粘贴链路。
    pub(super) fn clipboard_paste_mode_with(
        &mut self,
        plain: bool,
        mut read_text: impl FnMut() -> Option<String>,
        mut read_html: impl FnMut() -> Option<String>,
        read_image: impl FnOnce() -> anyhow::Result<Option<Vec<u8>>>,
        read_files: impl FnOnce() -> anyhow::Result<Option<Vec<PathBuf>>>,
    ) -> bool {
        if self.input_text_target() == TextTarget::Blocked {
            return false;
        }
        let table_cell = self.table_cell_clipboard_active();
        if table_cell {
            if let Some(edit) = self.table_editing.as_mut() {
                edit.multi_range = None;
                edit.multi_rects.clear();
            }
        }
        let in_code_or_math = self.active_cursor_in_code_or_math();
        let rich_target = self.clipboard_rich_target();
        let mut cached_text: Option<Option<String>> = None;
        let mut get_text =
            || -> Option<String> { cached_text.get_or_insert_with(&mut read_text).clone() };

        // 在代码块或公式块内粘贴时读取纯文本，以保留原始缩进。
        if in_code_or_math {
            let Some(text) = get_text() else {
                return true;
            };
            return self.insert_clipboard_content(&text, plain);
        }

        // 选词贴链接：选中单行非网址文字时按 Ctrl+V 粘贴 URL，自动包裹为 `[选词](url)`
        if !plain && self.can_paste_url_over_selection() {
            if let Some(text) = get_text() {
                if let Some(url) = standalone_paste_url(&text) {
                    if self.paste_url_over_selection(&url) {
                        return true;
                    }
                }
            }
        }

        if !plain && rich_target && !table_cell {
            if let Some(text) = get_text() {
                if crate::ui::latex_paste::formula_block(&text).is_some() {
                    return self.insert_clipboard_content(&text, false);
                }
            }
        }

        let html_fragment = if !plain && rich_target {
            read_html()
        } else {
            None
        };
        let single_img_html = html_fragment
            .as_deref()
            .is_some_and(crate::ui::paste::is_single_image_html);

        // 当剪贴板无 HTML，或 HTML 仅含单个 `<img>`（浏览器右键「复制图片」）时，
        // 优先读取剪贴板位图落盘为本地 `./assets/*.png`，避免插入防盗链远程外链。
        if !plain && (html_fragment.is_none() || single_img_html) {
            let pasted = if table_cell {
                self.paste_table_cell_image_with(read_image, read_files)
            } else if self.ai_input_clipboard_active() {
                self.paste_ai_image_with(read_image) || self.paste_ai_attachments_with(read_files)
            } else {
                rich_target && self.paste_editor_image_with(read_image)
            };
            if pasted {
                return true;
            }
        }

        if let Some(html) = html_fragment {
            if let Some(source) = crate::ui::paste::from_html(&html) {
                if !source.is_empty() {
                    return self.insert_formatted_clipboard_content(&source);
                }
            }
        }

        if !table_cell && !self.editing_file() && self.focused_field_mut().is_none() {
            return false;
        }
        let Some(text) = get_text() else {
            return true;
        };
        self.insert_clipboard_content(&text, plain)
    }

    fn can_paste_url_over_selection(&self) -> bool {
        if self.table_cell_clipboard_active() {
            return self
                .table_editing
                .as_ref()
                .is_some_and(|e| eligible_link_label_selection(&e.field.buffer));
        }
        if !self.editing_file() {
            return false;
        }
        let content = self.content();
        if content != MainContent::Document && content != MainContent::Source {
            return false;
        }
        self.shell
            .active()
            .and_then(|tab| tab.buffer())
            .is_some_and(eligible_link_label_selection)
    }

    fn paste_url_over_selection(&mut self, url: &str) -> bool {
        let dest = if url.contains(['(', ')']) {
            format!("<{url}>")
        } else {
            url.to_owned()
        };
        let apply = |buf: &mut crate::ui::editor::TextBuffer| {
            let (a, b) = buf.selection();
            let link = format!("[{}]({dest})", buf.selected_text());
            buf.break_undo_group();
            buf.replace_range(a..b, &link);
            buf.break_undo_group();
        };
        if self.table_cell_clipboard_active() {
            let Some(edit) = self.table_editing.as_mut() else {
                return false;
            };
            edit.multi_range = None;
            edit.multi_rects.clear();
            apply(&mut edit.field.buffer);
            self.invalidate_main();
            return true;
        }
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return false;
        };
        apply(buffer);
        self.after_edit(true);
        true
    }

    fn insert_formatted_clipboard_content(&mut self, source: &str) -> bool {
        self.insert_clipboard_content(source, false)
    }

    pub(super) fn separate_clipboard_blocks(&self, source: &str) -> String {
        let mut value = source.to_owned();
        if !self.table_cell_clipboard_active() && self.clipboard_rich_target() {
            if let Some(buffer) = self.shell.active().and_then(|tab| tab.buffer()) {
                let (start, end) = buffer.selection();
                let parsed = crate::ui::document::parse_ranged(source);
                let standalone = |block: &crate::ui::document::RangedBlock| {
                    !matches!(
                        block.block,
                        crate::ui::document::Block::Paragraph(_)
                            | crate::ui::document::Block::Blank
                    )
                };
                let left = buffer.text()[..start].rsplit('\n').next().unwrap_or("");
                let right = buffer.text()[end..].split('\n').next().unwrap_or("");
                // 在现有段落中间粘贴时，列表、表格和围栏代码
                // 必须各自占据独立的源码行。
                if parsed.blocks.first().is_some_and(standalone) && !left.trim().is_empty() {
                    value.insert_str(0, "\n\n");
                }
                if parsed.blocks.last().is_some_and(standalone) && !right.trim().is_empty() {
                    value.push_str("\n\n");
                }
            }
        }
        value
    }

    /// 剪贴板和菜单输入共用同一条路径，并留有纯数据测试接口，方便编写回归
    /// 测试。生产读取流程不会使用测试夹具提供方。
    pub(super) fn insert_clipboard_content(&mut self, text: &str, plain: bool) -> bool {
        if text.is_empty() {
            return true;
        }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let rich_target = self.clipboard_rich_target();
        let table_cell = self.table_cell_clipboard_active();
        let source = if plain && rich_target {
            crate::ui::paste::plain_text_source(&normalized)
        } else if rich_target && !table_cell {
            let source = crate::ui::latex_paste::formula_block(&normalized).unwrap_or(normalized);
            self.separate_clipboard_blocks(&source)
        } else {
            normalized
        };
        if table_cell {
            if let Some(edit) = self.table_editing.as_mut() {
                edit.multi_range = None;
                edit.multi_rects.clear();
                edit.field.buffer.break_undo_group();
                crate::ui::rich::insert(&mut edit.field.buffer, &source);
                edit.field.buffer.break_undo_group();
            }
            self.invalidate_main();
            return true;
        }
        if self.editing_file() {
            let in_code_or_math = self.active_cursor_in_code_or_math();
            let rich = !in_code_or_math
                && self.content() == MainContent::Document
                && !crate::ui::editor_preferences::current().live_line_source;
            if let Some(buffer) = self.shell.active_buffer_mut() {
                buffer.break_undo_group();
                let source = if buffer.text().contains("\r\n") {
                    source.replace('\n', "\r\n")
                } else {
                    source
                };
                if rich {
                    crate::ui::rich::insert(buffer, &source);
                } else {
                    buffer.insert(&source);
                }
                buffer.break_undo_group();
            }
            self.after_edit(true);
            return true;
        }
        let target = self.input_text_target();
        let multiline = (target == TextTarget::Dialog
            && self
                .overlays
                .dialog
                .as_ref()
                .is_some_and(|d| d.is_multiline_editor()))
            || (target == TextTarget::Focused
                && (matches!(
                    self.focus,
                    Focus::AiInput
                        | Focus::AgentSource
                        | Focus::AiMemoryEdit
                        | Focus::InboxEdit
                        | Focus::CommentCompose
                        | Focus::BaseCell
                        | Focus::BaseDetailBody
                        | Focus::MindMapNode
                ) || (self.focus == Focus::Workflow && !self.workflows.view.searching)
                    || (self.focus == Focus::CanvasText
                        && matches!(
                            self.viewer_tab(),
                            Some((_, viewer::Content::Canvas(state)))
                                if state
                                    .editor
                                    .as_ref()
                                    .is_some_and(|e| matches!(e.kind, canvas_view::EditKind::Text(_)))
                        ))
                    || self.agenda_multiline_focused()
                    || self.math_multiline_focused()));
        let source = if multiline {
            source
        } else {
            source.replace('\n', " ")
        };
        let Some(field) = self.focused_field_mut() else {
            return false;
        };
        field.buffer.break_undo_group();
        field.buffer.insert(&source);
        field.buffer.break_undo_group();
        if target == TextTarget::Focused && self.focus == Focus::AgentSource {
            if let Some(editor) = self.agent.source_editor.as_mut() {
                editor.dirty = true;
            }
        }
        self.after_field_edit();
        true
    }
    pub(super) fn clipboard_copy_focused_field(&mut self, cut: bool) -> bool {
        self.clipboard_copy_focused_field_with(cut, platform::copy_to_clipboard)
    }
    pub(super) fn clipboard_copy_focused_field_with(
        &mut self,
        cut: bool,
        write: impl FnOnce(&str) -> bool,
    ) -> bool {
        let Some(field) = self.focused_field_mut() else {
            return false;
        };
        if !field.buffer.has_selection() {
            return true;
        }
        if !write(field.buffer.selected_text()) {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.clipboard.copy_failed_preserved"),
            );
            return true;
        }
        if cut {
            field.buffer.delete_backward();
            self.after_field_edit();
        }
        true
    }

    pub(super) fn clipboard_copy_formatted_with(
        &mut self,
        cut: bool,
        write: impl FnOnce(&str, Option<&str>) -> bool,
    ) -> bool {
        let table_cell = self.table_cell_clipboard_active();
        if !table_cell && !self.editing_file() {
            return self.clipboard_copy_focused_field_with(cut, |plain| write(plain, None));
        }
        let (plain, source, references) = if table_cell {
            let Some(edit) = self.table_editing.as_ref() else {
                return false;
            };
            if !edit.field.buffer.has_selection() {
                return true;
            }
            (
                edit.selected_text(),
                crate::ui::rich::selected_markdown(&edit.field.buffer),
                edit.cell.references.clone(),
            )
        } else {
            let Some(buffer) = self.shell.active().and_then(|tab| tab.buffer()) else {
                return false;
            };
            if !buffer.has_selection() {
                return true;
            }
            (
                self.doc.selected_text(buffer),
                crate::ui::rich::selected_markdown(buffer),
                if self.doc.display_source() == buffer.text() {
                    self.doc.parsed().references.clone()
                } else {
                    crate::ui::text::ReferenceContext::new(buffer.text())
                },
            )
        };
        let html = formatted_clipboard_html(&source, &references);
        if !write(&plain, Some(&html)) {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.clipboard.copy_failed_preserved"),
            );
            return true;
        }
        if cut {
            if table_cell {
                if let Some(edit) = self.table_editing.as_mut() {
                    crate::ui::rich::insert(&mut edit.field.buffer, "");
                }
            } else {
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    crate::ui::rich::insert(buffer, "");
                }
                self.after_edit(true);
            }
        }
        true
    }

    pub(super) fn clipboard_menu_items() -> Vec<MenuItem<MenuAction>> {
        vec![
            MenuItem::new(
                mochi_i18n::text("app.clipboard.paste"),
                MenuAction::EditorPaste,
            ),
            MenuItem::new(
                mochi_i18n::text("app.clipboard.paste_plain_text"),
                MenuAction::EditorPastePlain,
            ),
        ]
    }
}

fn formatted_clipboard_html(
    source: &str,
    references: &crate::ui::text::ReferenceContext,
) -> String {
    let options = pulldown_cmark::Options::ENABLE_TABLES
        | pulldown_cmark::Options::ENABLE_STRIKETHROUGH
        | pulldown_cmark::Options::ENABLE_TASKLISTS;
    let resolve = |link: pulldown_cmark::BrokenLink<'_>| {
        let (destination, title) = references.resolve(link.reference.as_ref())?;
        Some((
            pulldown_cmark::CowStr::from(destination.to_owned()),
            pulldown_cmark::CowStr::from(title.unwrap_or("").to_owned()),
        ))
    };
    let parser =
        pulldown_cmark::Parser::new_with_broken_link_callback(source, options, Some(resolve));
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, parser);
    html
}

pub(crate) fn cursor_in_code_or_math_context(
    source: &str,
    cursor: usize,
    selection: (usize, usize),
) -> bool {
    let parsed = crate::ui::document::parse_ranged(source);
    cursor_in_code_or_math_with_parsed(source, &parsed, cursor, selection)
}

fn cursor_in_code_or_math_with_parsed(
    source: &str,
    parsed: &crate::ui::document::Parsed,
    cursor: usize,
    selection: (usize, usize),
) -> bool {
    let cursor = cursor.min(source.len());
    let (start, end) = (selection.0.min(source.len()), selection.1.min(source.len()));
    if let Some(index) = parsed.block_at(cursor) {
        let block = &parsed.blocks[index];
        let replacing_block = start < end && start <= block.start && end >= block.end;
        if !replacing_block {
            match &block.block {
                crate::ui::document::Block::Code { .. } | crate::ui::document::Block::Math(_)
                    if cursor > block.start && cursor < block.end =>
                {
                    return true;
                }
                crate::ui::document::Block::Container(panel)
                    if cursor >= panel.body.start && cursor <= panel.body.end =>
                {
                    let inner_src = &source[panel.body.clone()];
                    let rel_cursor = cursor - panel.body.start;
                    let rel_sel = (
                        start.saturating_sub(panel.body.start),
                        end.saturating_sub(panel.body.start).min(inner_src.len()),
                    );
                    if cursor_in_code_or_math_context(inner_src, rel_cursor, rel_sel) {
                        return true;
                    }
                }
                _ => {}
            }
        }
    }

    // 检测尚未闭合的代码围栏（``` / ~~~）或数学块（$$）
    let mut open_fence: Option<(char, usize)> = None;
    let mut in_math_fence = false;
    let mut pos = 0usize;
    for raw_line in source.split_inclusive('\n') {
        let line_start = pos;
        let line_end = pos + raw_line.len();
        pos = line_end;
        if line_start > cursor {
            break;
        }
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim_start();
        if let Some((marker, count)) = open_fence {
            if cursor >= line_end {
                let close_n = trimmed.chars().take_while(|&c| c == marker).count();
                if close_n >= count && trimmed[close_n * marker.len_utf8()..].trim().is_empty() {
                    open_fence = None;
                }
            }
        } else if trimmed.trim() == "$$" {
            if cursor > line_start {
                in_math_fence = !in_math_fence;
            }
        } else if !in_math_fence {
            if let Some((marker, count, _)) = crate::ui::document::fence_open(trimmed) {
                if cursor >= line_end {
                    open_fence = Some((marker, count));
                }
            }
        }
    }
    if open_fence.is_some() || in_math_fence {
        return true;
    }

    // 检测当前行内的行内代码 `` `...` `` 或行内公式 `$...$`
    let line_start = source[..cursor].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line_end = source[cursor..]
        .find('\n')
        .map(|i| cursor + i)
        .unwrap_or(source.len());
    let line = source[line_start..line_end].trim_end_matches('\r');
    let col = cursor.saturating_sub(line_start).min(line.len());
    cursor_in_inline_code_or_math(line, col)
}

fn cursor_in_inline_code_or_math(line: &str, col: usize) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'`' {
            let open_start = i;
            let ticks = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            i += ticks;
            let body_start = i;
            let mut closed = None;
            while i < bytes.len() {
                if bytes[i] == b'`' {
                    let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                    if run == ticks {
                        closed = Some(i);
                        i += run;
                        break;
                    }
                    i += run;
                } else {
                    i += 1;
                }
            }
            if let Some(body_end) = closed {
                if col >= body_start && col <= body_end && open_start < body_end {
                    return true;
                }
                continue;
            }
            return false;
        }
        if bytes[i] == b'$' {
            let dollars = bytes[i..].iter().take_while(|&&b| b == b'$').count();
            if dollars <= 2 {
                i += dollars;
                let body_start = i;
                let mut closed = None;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'$' {
                        let run = bytes[i..].iter().take_while(|&&b| b == b'$').count();
                        if run == dollars {
                            closed = Some(i);
                            i += run;
                            break;
                        }
                        i += run;
                    } else {
                        i += 1;
                    }
                }
                if let Some(body_end) = closed {
                    if col >= body_start && col <= body_end {
                        return true;
                    }
                    continue;
                }
            }
        }
        i += 1;
    }
    false
}

fn standalone_paste_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    for scheme in ["https://", "http://", "inkcove://", "mailto:"] {
        if lower.starts_with(scheme) && trimmed.len() > scheme.len() {
            return Some(trimmed.to_owned());
        }
    }
    None
}

fn eligible_link_label_selection(buffer: &crate::ui::editor::TextBuffer) -> bool {
    if !buffer.has_selection() {
        return false;
    }
    let (a, b) = buffer.selection();
    let selected = &buffer.text()[a..b];
    if selected.trim().is_empty()
        || selected.contains(['\n', '\r', '[', ']'])
        || standalone_paste_url(selected).is_some()
    {
        return false;
    }
    let before = &buffer.text()[..a];
    let after = &buffer.text()[b..];
    if before.ends_with("](") || (before.ends_with('[') && after.starts_with("](")) {
        return false;
    }
    true
}

#[cfg(test)]
mod tests;

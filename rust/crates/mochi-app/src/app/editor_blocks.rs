//! 可见工具栏与右键菜单共用的编辑器块控件。
use super::*;

mod table_controls;
use crate::ui::containers::{self, Action, Container, Kind};

pub(super) struct TableColumnDrag {
    pub start: usize,
    pub column: usize,
    pub x: f32,
    pub widths: Vec<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BlockEdit {
    Delete,
    InsertAbove,
    InsertBelow,
}

/// 中文输入可用三个间隔号和可选的小写语言名代替反引号。
fn chinese_code_fence(line: &str) -> Option<(char, usize, &str)> {
    let count = line.chars().take_while(|ch| *ch == '·').count();
    if count < 3 {
        return None;
    }
    let language = &line[count * '·'.len_utf8()..];
    language
        .chars()
        .all(|ch| ch.is_ascii_lowercase())
        .then_some(('`', count, language))
}

/// 在一行围栏后按 Enter，立刻生成一个闭合的空代码块，光标停在两道围栏
/// 之间。用户从三个反引号开始时，自动升级为四个反引号：三反引号可以安全地
/// 出现在代码内容或粘贴内容内，而不会提前关闭刚创建的代码块。
pub(super) fn complete_code_fence_on_newline(buffer: &mut crate::ui::editor::TextBuffer) -> bool {
    if buffer.has_selection() {
        return false;
    }
    let cursor = buffer.cursor();
    let text = buffer.text();
    let start = text[..cursor].rfind('\n').map(|at| at + 1).unwrap_or(0);
    let line = &text[start..cursor];
    // 只合并实际触发符的输入历史，撤销围栏时不能吸收先前的 Tab。
    let line = line.trim_start();
    let trigger_start = cursor - line.len();
    let chinese = chinese_code_fence(line);
    let Some((marker, count, language)) =
        chinese.or_else(|| crate::ui::document::fence_open(line.trim()))
    else {
        return false;
    };
    // 围栏内部输入任何围栏都交给 Markdown 原样保存：达到外层长度的是关闭围栏，
    // 比外层短（例如四反引号块内的三个反引号）则是普通代码文本。两者都不能再
    // 自动创建嵌套围栏，否则会破坏已有代码块。
    if active_fence_before(&text[..start]).is_some() {
        if chinese.is_some() {
            buffer.replace_range(
                trigger_start..cursor,
                &format!("{}{language}", "`".repeat(count)),
            );
        }
        return false;
    }
    let count = if marker == '`' && count == 3 {
        4
    } else {
        count
    };
    let fence = marker.to_string().repeat(count);
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    // 光标后还有同一行文字时，把它留在闭围栏之后的独立行。
    let after = if text[cursor..]
        .chars()
        .next()
        .is_some_and(|ch| ch != '\r' && ch != '\n')
    {
        newline
    } else {
        ""
    };
    let caret = fence.len() + language.len() + newline.len();
    let block = format!("{fence}{language}{newline}{newline}{fence}{after}");
    buffer.expand_typed_trigger(start..cursor, trigger_start, &block, caret);
    true
}

/// 两个反引号加 Enter 是行内代码的输入手势：补上右侧两个反引号，
/// 光标回到中间；仅此手势会创建空行内代码，普通 ` `` ` 输入仍保持可见。
pub(super) fn complete_inline_code_on_newline(buffer: &mut crate::ui::editor::TextBuffer) -> bool {
    if buffer.has_selection() {
        return false;
    }
    let cursor = buffer.cursor();
    let text = buffer.text();
    let start = text[..cursor].rfind('\n').map(|at| at + 1).unwrap_or(0);
    if &text[start..cursor] != "``" || active_fence_before(&text[..start]).is_some() {
        return false;
    }
    buffer.insert("``");
    buffer.set_cursor(cursor, false);
    true
}

fn active_fence_before(before: &str) -> Option<(char, usize)> {
    let mut open: Option<(char, usize)> = None;
    for line in before.lines() {
        let trimmed = line.trim();
        if let Some((active_marker, active_count)) = open {
            let n = trimmed
                .chars()
                .take_while(|current| *current == active_marker)
                .count();
            if n >= active_count && trimmed[n..].trim().is_empty() {
                open = None;
            }
        } else if let Some((next_marker, next_count, _)) = crate::ui::document::fence_open(trimmed)
        {
            open = Some((next_marker, next_count));
        }
    }
    open
}

fn block_end(block: &crate::ui::document::RangedBlock) -> usize {
    match &block.block {
        crate::ui::document::Block::Container(panel) => panel.footer.end,
        _ => block.end,
    }
}

fn line_break_len(source: &str, at: usize) -> usize {
    let Some(tail) = source.get(at..) else {
        return 0;
    };
    if tail.starts_with("\r\n") {
        2
    } else if tail.starts_with('\n') || tail.starts_with('\r') {
        1
    } else {
        0
    }
}

/// 富容器内渲染出来的行，在块级操作上归属该容器。`parse_ranged` 特意保留
/// 了可编辑的正文子块以便映射文本，但拿子块的结尾做"在下方插入"会把新行
/// 插到闭合定界符之前。因此选最内层的容器，嵌套面板才能追加到用户正在
/// 操作的那个面板下方。
fn enclosing_container(
    parsed: &crate::ui::document::Parsed,
    start: usize,
) -> Option<&crate::ui::document::RangedBlock> {
    parsed
        .blocks
        .iter()
        .filter(|block| match &block.block {
            crate::ui::document::Block::Container(panel) => {
                panel.header.start <= start && start <= panel.footer.end
            }
            _ => false,
        })
        .max_by_key(|block| block.start)
}

/// 对源码缓冲区执行块级右键编辑。
///
/// 解析区间不含行尾换行。在该边界追加一个换行，恰好得到一个可编辑的空行，
/// 同时保留原有分隔线和后面的所有块。删除时会一并吃掉块自身的尾部换行
/// （如果有的话），这样删除文档中间的块就不会留下悬空空行。
fn apply_block_edit(
    buffer: &mut crate::ui::editor::TextBuffer,
    start: usize,
    action: BlockEdit,
) -> bool {
    let parsed = crate::ui::document::parse_ranged(buffer.text());
    let Some(selected) = parsed.blocks.iter().find(|b| b.start == start) else {
        return false;
    };
    if action != BlockEdit::Delete {
        // 被点中句柄的可能只是正文段落/表格行，而操作明确针对外层功能块。
        // 先取完整容器的页脚，再决定插入边界；普通顶层块仍用自己的结尾。
        let block = enclosing_container(&parsed, start).unwrap_or(selected);
        let at = if action == BlockEdit::InsertAbove {
            let start = if matches!(block.block, crate::ui::document::Block::Code { .. }) {
                crate::ui::code_blocks::metadata(buffer.text(), block.start)
                    .0
                    .start
            } else if matches!(block.block, crate::ui::document::Block::Table { .. }) {
                mochi_core::table_style::attached_metadata_range(buffer.text(), block.start).start
            } else {
                block.start
            };
            crate::ui::block_markers::standalone_marker_before(buffer.text(), start)
                .map(|marker| marker.start)
                .unwrap_or(start)
        } else {
            block_end(block)
        };
        let newline = if buffer.text().contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let cursor = if action == BlockEdit::InsertAbove {
            0
        } else {
            newline.len()
        };
        buffer.replace_range_select(at..at, newline, cursor..cursor);
    } else {
        let end = block_end(selected);
        let start = if matches!(selected.block, crate::ui::document::Block::Code { .. }) {
            crate::ui::code_blocks::metadata(buffer.text(), selected.start)
                .0
                .start
        } else if matches!(selected.block, crate::ui::document::Block::Table { .. }) {
            mochi_core::table_style::attached_metadata_range(buffer.text(), selected.start).start
        } else {
            selected.start
        };
        let delete_end = end + line_break_len(buffer.text(), end);
        let range = crate::ui::block_markers::deletion_range(buffer.text(), start..delete_end);
        buffer.replace_range(range, "");
    }
    true
}

impl App {
    pub(super) fn editor_image_source(&self, start: usize) -> Option<String> {
        let buffer = self.shell.active()?.buffer()?;
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        let block = parsed.blocks.iter().find(|b| b.start == start)?;
        let crate::ui::document::Block::Image { src, .. } = &block.block else {
            return None;
        };
        Some(crate::ui::document::resolve_image_src(
            src,
            self.active_file_path()?.parent(),
        ))
    }

    pub(super) fn editor_block_items(start: usize) -> Vec<MenuItem<MenuAction>> {
        let mut items = vec![
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.change_paragraph_type"),
                MenuAction::BlockParagraphMenu,
            ),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.change_format"),
                MenuAction::BlockFormatMenu,
            ),
        ];
        if crate::ui::settings_values::installed_packs()
            .supports(mochi_core::official_packs::OfficialPackId::MochiAi)
        {
            items.push(MenuItem::new(
                mochi_i18n::text("app.editor_blocks.ai_actions"),
                MenuAction::BlockAiMenu,
            ));
        }
        items.extend([
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.delete_block"),
                MenuAction::Block(start, BlockEdit::Delete),
            )
            .icon(Icon::TRASH2)
            .separated(),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.insert_line_above"),
                MenuAction::Block(start, BlockEdit::InsertAbove),
            )
            .icon(Icon::PLUS)
            .shortcut("Ctrl+Shift+Enter"),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.insert_line_below"),
                MenuAction::Block(start, BlockEdit::InsertBelow),
            )
            .icon(Icon::PLUS)
            .shortcut("Ctrl+Enter"),
        ]);
        items
    }

    pub(super) fn open_block_paragraph_menu(&mut self) {
        let mut items = vec![MenuItem::new(
            mochi_i18n::text("app.editor_blocks.paragraph.body"),
            MenuAction::Format(Format::Heading(0)),
        )];
        items.extend((1..=6).map(|level| {
            MenuItem::new(
                mochi_i18n::message(
                    "app.editor_blocks.paragraph.heading_level",
                    &[("level", level.to_string())],
                ),
                MenuAction::Format(Format::Heading(level)),
            )
        }));
        items.extend([
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.unordered_list"),
                MenuAction::Format(Format::BulletList),
            )
            .separated(),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.ordered_list"),
                MenuAction::Format(Format::OrderedList),
            ),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.task_list"),
                MenuAction::Format(Format::TaskList),
            ),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.quote"),
                MenuAction::Format(Format::Quote),
            ),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.code_block"),
                MenuAction::Format(Format::CodeBlock),
            ),
        ]);
        self.open_menu_submenu(items);
    }

    pub(super) fn open_block_format_menu(&mut self) {
        let items = [
            ("bold", Format::Bold),
            ("italic", Format::Italic),
            ("underline", Format::Underline),
            ("strikethrough", Format::Strike),
            ("inline_code", Format::Code),
            ("clear_format", Format::ClearFormat),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (key, format))| {
            let item = MenuItem::new(
                mochi_i18n::text(&format!("app.editor_formatting.format.{key}")),
                MenuAction::Format(format),
            );
            if index == 5 {
                item.separated()
            } else {
                item
            }
        })
        .collect::<Vec<_>>();
        let mut items = items;
        items.extend([
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.text_color"),
                MenuAction::BlockColorMenu(false),
            )
            .separated(),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.background_color"),
                MenuAction::BlockColorMenu(true),
            ),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.align_left"),
                MenuAction::BlockAlign(Align::Leading),
            )
            .separated(),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.align_center"),
                MenuAction::BlockAlign(Align::Center),
            ),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.align_right"),
                MenuAction::BlockAlign(Align::Trailing),
            ),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.decrease_indent"),
                MenuAction::BlockIndent(true),
            )
            .separated(),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.increase_indent"),
                MenuAction::BlockIndent(false),
            ),
        ]);
        self.open_menu_submenu(items);
    }

    pub(super) fn open_block_color_menu(&mut self, highlight: bool) {
        let (items, current) = self.editor_color_items(highlight);
        self.open_color_menu_submenu(items, current);
    }

    pub(super) fn apply_block_alignment(&mut self, alignment: Align) {
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        let (a, b) = buffer.selection();
        let (start, _) = crate::ui::format::line_range(buffer.text(), a);
        let (_, end) = crate::ui::format::line_range(buffer.text(), b);
        let replacement = buffer.text()[start..end]
            .split('\n')
            .map(|line| crate::ui::styles::align_line(line, alignment))
            .collect::<Vec<_>>()
            .join("\n");
        buffer.replace_range(start..end, &replacement);
        self.after_doc_edit(false);
    }

    pub(super) fn apply_block_indent(&mut self, outdent: bool) {
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        crate::ui::rich::indent(buffer, outdent);
        self.after_doc_edit(false);
    }

    pub(super) fn open_block_ai_menu(&mut self) {
        let configured = self
            .shell
            .workspace()
            .map(|workspace| {
                mochi_core::ai::agent_config::AgentConfigService::new(&workspace.root)
                    .load_quick_actions()
            })
            .unwrap_or_default();
        let items = if configured.is_empty() {
            [
                (
                    "app.editor_blocks.ai.polish",
                    "润色以下文本，修正错别字，优化表达，保持原有格式和结构不变，直接输出完整内容：\n\n{{selection}}",
                    false,
                ),
                (
                    "app.editor_blocks.ai.shorten",
                    "精简压缩以下内容，去除冗余表达，保留核心信息与原有格式，直接输出精简结果：\n\n{{selection}}",
                    false,
                ),
                (
                    "app.editor_blocks.ai.expand",
                    "适度扩写丰富以下内容，补充必要细节与衔接，保持原有风格与格式，直接输出结果：\n\n{{selection}}",
                    false,
                ),
                (
                    "app.editor_blocks.ai.fix_typos",
                    "纠正以下文本中的错别字、标点与语病，不改变原意与原有格式，直接输出修正后的文本：\n\n{{selection}}",
                    false,
                ),
                (
                    "app.editor_blocks.ai.continue_writing",
                    "继续写作以下内容，保持风格和格式一致，直接输出续写部分：\n\n{{selection}}",
                    true,
                ),
                (
                    "app.editor_blocks.ai.summarize",
                    "用简洁的语言总结以下内容：\n\n{{selection}}",
                    false,
                ),
                (
                    "app.editor_blocks.ai.translate",
                    "将以下文本翻译成{{targetLanguage}}，保持原有格式：\n\n{{selection}}",
                    false,
                ),
                (
                    "app.editor_blocks.ai.adjust_format",
                    "调整以下内容的 Markdown 格式使其更易读，保持内容不变：\n\n{{selection}}",
                    false,
                ),
                (
                    "app.editor_blocks.ai.highlight_key_points",
                    "用**粗体**标记关键概念和核心术语，保持原有结构不变：\n\n{{selection}}",
                    false,
                ),
            ]
            .into_iter()
            .map(|(label_key, prompt, append)| {
                MenuItem::new(
                    mochi_i18n::text(label_key),
                    MenuAction::SelectionAi(prompt.into(), append),
                )
                .icon(Icon::SPARKLES)
            })
            .collect()
        } else {
            configured
                .into_iter()
                .filter(|action| action.enabled)
                .map(|action| {
                    MenuItem::new(
                        action.name,
                        MenuAction::SelectionAi(action.prompt_template, action.apply == "append"),
                    )
                    .icon(Icon::SPARKLES)
                })
                .collect()
        };
        self.open_menu_submenu(items);
    }

    pub(super) fn editor_image_items(start: usize) -> Vec<MenuItem<MenuAction>> {
        let mut items = Self::clipboard_menu_items();
        items.extend([
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.image.preview"),
                MenuAction::PreviewEditorImage(start),
            )
            .icon(Icon::IMAGE),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.image.copy"),
                MenuAction::CopyEditorImage(start),
            )
            .icon(Icon::COPY),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.image.adjust_width"),
                MenuAction::ImageWidth(start),
            )
            .icon(Icon::IMAGE),
        ]);
        items.extend(Self::editor_block_items(start));
        items
    }
    pub(super) fn copy_editor_image(&mut self, start: usize) {
        let Some(src) = self.editor_image_source(start) else {
            return;
        };
        let bytes = self
            .renderer
            .image_bytes(&src)
            .map(<[u8]>::to_vec)
            .or_else(|| std::fs::read(&src).ok());
        let copied =
            bytes.is_some_and(|bytes| platform::copy_image(HWND(self.hwnd_raw as *mut _), &bytes));
        if !copied {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.editor_blocks.image.copy_failed"),
            );
        }
    }
    pub(super) fn paint_editor_controls(&mut self, palette: &Palette) {
        if self.content() != MainContent::Document {
            return;
        }
        if self
            .table_editing
            .as_ref()
            .is_some_and(|e| e.multi_range.is_some())
        {
            self.refresh_table_multi_rects();
        }
        self.list.push_clip(self.editor_area);
        for (_, track, thumb, _) in self
            .doc
            .table_scrollbars(self.editor_area, self.shell.active_scroll())
        {
            self.list.rounded_rect(track, 5.0, palette.surface_muted);
            self.list.rounded_rect(thumb, 5.0, palette.muted);
        }
        let pointer = self.window_motion.pointer_pos.or(self.block_pointer);
        if let Some((mx, my)) = pointer {
            for (_, _, handle, _) in self
                .doc
                .table_column_handles(self.editor_area, self.shell.active_scroll())
            {
                if handle.contains(mx, my) {
                    self.list.rect_alpha(
                        Rect::from_size(handle.left + 3.0, handle.top, 2.0, handle.height()),
                        palette.accent,
                        0.82,
                    );
                }
            }
        }
        for (_, add_row, add_col) in self.table_quick_add_rects() {
            let row_hover = pointer.is_some_and(|(mx, my)| add_row.contains(mx, my));
            self.list.rounded_rect(
                add_row,
                5.0,
                if row_hover {
                    theme::mix(palette.accent, palette.surface, 0.16)
                } else {
                    palette.surface_muted
                },
            );
            self.list.rounded_border(
                add_row,
                5.0,
                if row_hover {
                    palette.accent
                } else {
                    palette.border
                },
            );
            let row_fg = if row_hover {
                palette.accent
            } else {
                palette.muted
            };
            let row_label = if add_row.width() >= 84.0 {
                "+ 添加行"
            } else {
                "+"
            };
            self.list.text_aligned(
                add_row,
                row_label,
                TextStyle::Caption,
                row_fg,
                Align::Center,
            );

            let col_hover = pointer.is_some_and(|(mx, my)| add_col.contains(mx, my));
            self.list.rounded_rect(
                add_col,
                5.0,
                if col_hover {
                    theme::mix(palette.accent, palette.surface, 0.16)
                } else {
                    palette.surface_muted
                },
            );
            self.list.rounded_border(
                add_col,
                5.0,
                if col_hover {
                    palette.accent
                } else {
                    palette.border
                },
            );
            self.list.icon_centered(
                add_col,
                Icon::PLUS,
                13.0,
                if col_hover {
                    palette.accent
                } else {
                    palette.muted
                },
            );
        }
        self.paint_editor_image_controls(palette);
        self.list.pop_clip();
    }

    pub(super) fn begin_editor_control_drag(&mut self, x: f32, y: f32) -> bool {
        if !self.editor_area.contains(x, y) {
            return false;
        }
        if self.click_editor_image_controls(x, y) {
            return true;
        }
        if self.begin_code_scroll_drag(x, y) {
            return true;
        }
        for (start, column, handle, widths) in self
            .doc
            .table_column_handles(self.editor_area, self.shell.active_scroll())
        {
            if handle.contains(x, y) {
                self.editor_pointer.table_column_drag = Some(TableColumnDrag {
                    start,
                    column,
                    x,
                    widths,
                });
                self.drag = Some(Drag {
                    target: DragTarget::EditorTableColumn,
                    grab_offset: 0.0,
                });
                return true;
            }
        }
        if self.click_table_quick_add(x, y) {
            return true;
        }
        for (start, track, thumb, max) in self
            .doc
            .table_scrollbars(self.editor_area, self.shell.active_scroll())
        {
            if track.contains(x, y) {
                let grab = if thumb.contains(x, y) {
                    x - thumb.left
                } else {
                    thumb.width() / 2.0
                };
                self.editor_pointer.table_drag = Some((start, track, thumb.width(), max));
                self.drag = Some(Drag {
                    target: DragTarget::EditorTable,
                    grab_offset: grab,
                });
                self.doc.set_table_scroll(
                    start,
                    ((x - track.left - grab) / (track.width() - thumb.width()).max(1.0) * max)
                        .clamp(0.0, max),
                );
                return true;
            }
        }
        false
    }

    pub(super) fn resize_editor_table_column(&mut self, x: f32) -> bool {
        let Some(drag) = &self.editor_pointer.table_column_drag else {
            return false;
        };
        let mut widths = drag.widths.clone();
        if drag.column >= widths.len() {
            return false;
        }
        let min_w = crate::ui::document::TABLE_CELL_MIN_WIDTH;
        let delta = x - drag.x;
        if drag.column + 1 == widths.len() {
            widths[drag.column] = (widths[drag.column] + delta).max(min_w);
        } else {
            let right = drag.column + 1;
            let total = widths[drag.column] + widths[right];
            let left = (widths[drag.column] + delta).clamp(min_w, (total - min_w).max(min_w));
            widths[drag.column] = left;
            widths[right] = (total - left).max(min_w);
        }
        self.doc.set_table_widths(drag.start, widths);
        true
    }

    pub(super) fn editor_insert_items() -> Vec<MenuItem<MenuAction>> {
        vec![
            MenuItem::new(
                mochi_i18n::text("app.document.html_demo"),
                MenuAction::InsertHtmlDemo,
            )
            .icon(Icon::PLAY),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.insert.script_button"),
                MenuAction::InsertScriptButton,
            )
            .icon(Icon::CODE2),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.insert.object"),
                MenuAction::InsertObject,
            )
            .icon(Icon::LINK2),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.insert.math"),
                MenuAction::InsertMath,
            )
            .icon(Icon::CODE),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.code_block"),
                MenuAction::Format(Format::CodeBlock),
            )
            .icon(Icon::CODE2),
            MenuItem::new(
                mochi_i18n::text("ui.slash.mermaid"),
                MenuAction::InsertMermaid,
            )
            .icon(Icon::GIT_BRANCH),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.table"),
                MenuAction::Format(Format::Table),
            )
            .icon(Icon::TABLE),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.task_list"),
                MenuAction::Format(Format::TaskList),
            )
            .icon(Icon::CHECK_SQUARE),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.progress"),
                MenuAction::Format(Format::Progress),
            )
            .icon(Icon::SLIDERS_HORIZONTAL),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.quote"),
                MenuAction::Format(Format::Quote),
            )
            .icon(Icon::QUOTE),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.insert.highlight_block"),
                MenuAction::Format(Format::HighlightBlock),
            )
            .icon(Icon::PENCIL_LINE),
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.insert.details"),
                MenuAction::Format(Format::Details),
            )
            .icon(Icon::CHEVRON_RIGHT),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.divider"),
                MenuAction::Format(Format::Rule),
            )
            .icon(Icon::MINUS),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.image"),
                MenuAction::Format(Format::Image),
            )
            .icon(Icon::IMAGE),
            MenuItem::new(
                mochi_i18n::text("app.editor_formatting.format.link"),
                MenuAction::Format(Format::Link),
            )
            .icon(Icon::LINK),
        ]
    }

    pub(super) fn slash_insert_items() -> Vec<MenuItem<MenuAction>> {
        Self::slash_catalog_items()
    }

    pub(super) fn remove_slash_at(
        buffer: &mut crate::ui::editor::TextBuffer,
        offset: usize,
    ) -> bool {
        if buffer.text().as_bytes().get(offset) != Some(&b'/') {
            return false;
        }
        let end = buffer.cursor().max(offset + 1).min(buffer.text().len());
        buffer.replace_range(offset..end, "");
        buffer.set_cursor(offset, false);
        true
    }

    /// 调用前已插入 `/`。选中命令会移除触发符；直接关掉菜单则把 `/` 保留为
    /// 普通文档内容。
    pub(super) fn open_slash_insert_menu(&mut self) -> bool {
        if self.content() != MainContent::Document || !self.editor_engaged {
            return false;
        }
        let Some(buffer) = self.shell.active().and_then(|tab| tab.buffer()) else {
            return false;
        };
        if buffer.has_selection() {
            return false;
        }
        let cursor = buffer.cursor();
        if cursor == 0 || &buffer.text()[cursor - 1..cursor] != "/" {
            return false;
        }
        let buffer_id = buffer.identity();
        let slash_offset = cursor - 1;
        let line_start = buffer.text()[..slash_offset]
            .rfind('\n')
            .map_or(0, |at| at + 1);
        let Some(path) = self.active_file_path() else {
            return false;
        };
        let anchor = self
            .doc
            .caret_rect(self.editor_area, buffer, self.shell.active_scroll())
            .map(|caret| (caret.left, caret.bottom + 6.0))
            .unwrap_or((self.editor_area.left + 24.0, self.editor_area.top + 8.0));
        let mut menu = Menu::open_at(
            Self::slash_insert_items(),
            anchor.0,
            anchor.1,
            self.renderer.viewport(),
        );
        if !menu.items.is_empty() {
            menu.hover = Some(0);
        }
        self.record_slash_sync(buffer_id, &path, slash_offset, line_start, "");
        self.overlays.menu = Some(menu);
        self.overlays.slash_trigger = Some((path, slash_offset));
        self.toolbar_menu = Some(ToolbarMenu::Insert);
        true
    }

    pub(super) fn open_block_menu(&mut self, start: usize, empty: bool, x: f32, y: f32) {
        if empty {
            if let Some(buffer) = self.shell.active_buffer_mut() {
                buffer.set_cursor(start, false);
            }
            self.overlays.menu = Some(Menu::open_at(
                Self::editor_insert_items(),
                x,
                y,
                self.renderer.viewport(),
            ));
            return;
        }
        if self.editor_container(start).is_some() {
            self.open_container_menu(start, x, y);
            return;
        }
        let active_path = self.active_file_path();
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        let Some(block) = parsed.blocks.iter().find(|b| b.start == start) else {
            return;
        };
        buffer.set_cursor(block.start, false);
        buffer.set_cursor(block.end, true);
        if matches!(
            block.block,
            crate::ui::document::Block::ObjectReference(_)
                | crate::ui::document::Block::AiLocator(_)
        ) {
            let mut items = Self::clipboard_menu_items();
            items.extend([
                MenuItem::new(
                    mochi_i18n::text("app.editor_blocks.object_presentation.card"),
                    MenuAction::ObjectPresentation(start, false),
                ),
                MenuItem::new(
                    mochi_i18n::text("app.editor_blocks.object_presentation.text"),
                    MenuAction::ObjectPresentation(start, true),
                ),
            ]);
            items.extend(Self::editor_block_items(start));
            self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
            self.focus = Focus::Main;
            self.editor_engaged = true;
            return;
        }
        let items = if matches!(block.block, crate::ui::document::Block::Image { .. }) {
            Self::editor_image_items(start)
        } else {
            let mut items = Self::clipboard_menu_items();
            items.push(
                MenuItem::new(
                    mochi_i18n::text("app.menu.comment_selection"),
                    MenuAction::CommentSelection,
                )
                .icon(Icon::MESSAGE_SQUARE),
            );
            if matches!(block.block, crate::ui::document::Block::Heading { .. }) {
                let folded = active_path
                    .as_ref()
                    .is_some_and(|p| self.doc.folded_headings_for(p).contains(&start));
                items.push(
                    MenuItem::new(
                        if folded {
                            "展开标题下内容"
                        } else {
                            "折叠标题下内容"
                        },
                        MenuAction::ToggleHeadingFold(start),
                    )
                    .icon(Icon::CHEVRON_RIGHT)
                    .separated(),
                );
            }
            if matches!(block.block, crate::ui::document::Block::Table { .. }) {
                items.push(Self::table_borders_menu_item(start).separated());
            }
            items.extend(Self::editor_block_items(start));
            items
        };
        self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
        self.focus = Focus::Main;
        self.editor_engaged = true;
        self.after_doc_edit(false);
    }

    pub(super) fn edit_block(&mut self, start: usize, action: BlockEdit) {
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        if !apply_block_edit(buffer, start, action) {
            return;
        }
        self.focus = Focus::Main;
        self.editor_engaged = true;
        self.after_doc_edit(true);
    }

    pub(super) fn insert_row_at_active_block(&mut self, above: bool) -> bool {
        if self.overlays.settings_overlay.is_some()
            || self.overlays.dialog.is_some()
            || self.focus != Focus::Main
            || !matches!(self.content(), MainContent::Document | MainContent::Source)
        {
            return false;
        }
        let Some(buffer) = self.shell.active().and_then(|tab| tab.buffer()) else {
            return false;
        };
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        let Some(index) = parsed.block_at(buffer.cursor()) else {
            return false;
        };
        let start = parsed.blocks[index].start;
        self.edit_block(
            start,
            if above {
                BlockEdit::InsertAbove
            } else {
                BlockEdit::InsertBelow
            },
        );
        true
    }

    pub(super) fn set_object_presentation(&mut self, start: usize, text: bool) {
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        let Some(block) = parsed.blocks.iter().find(|b| b.start == start) else {
            return;
        };
        let Some(reference) =
            crate::ui::object_link::ObjectLink::parse(&buffer.text()[block.start..block.end])
        else {
            return;
        };
        buffer.replace_range(block.start..block.end, &reference.with_presentation(text));
        self.editor_engaged = false;
        self.after_doc_edit(true);
    }
    pub(super) fn import_editor_image(&mut self, path: &Path) {
        let result = std::fs::read(path)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| self.insert_editor_image_bytes(&bytes));
        if let Err(error) = result {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.editor_blocks.image.insert_failed",
                    &[("error", error.to_string())],
                ),
            );
        }
    }

    pub(super) fn insert_editor_image_bytes(&mut self, bytes: &[u8]) -> anyhow::Result<()> {
        let note = self.active_file_path().ok_or_else(|| {
            anyhow::anyhow!(mochi_i18n::text("app.editor_blocks.image.open_note_first"))
        })?;
        anyhow::ensure!(
            self.shell.active().and_then(|t| t.buffer()).is_some(),
            mochi_i18n::text("app.editor_blocks.image.open_editable_note_first")
        );
        let reference = crate::ui::editor_images::store(&note, bytes)?;
        if let Some(parent) = note.parent() {
            self.enqueue_ocr_for_image(&parent.join(reference.trim_start_matches("./")));
        }
        let buffer = self.shell.active_buffer_mut().unwrap();
        format::insert_block(buffer, &format!("![]({reference})"));
        self.focus = Focus::Main;
        self.editor_engaged = true;
        self.after_doc_edit(true);
        Ok(())
    }

    pub(super) fn paste_editor_image_with(
        &mut self,
        read: impl FnOnce() -> anyhow::Result<Option<Vec<u8>>>,
    ) -> bool {
        if !self.editing_file() || self.content() != MainContent::Document {
            return false;
        }
        let result = match read() {
            Ok(Some(bytes)) => self.insert_editor_image_bytes(&bytes),
            Ok(None) => return false,
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.editor_blocks.image.paste_failed",
                    &[("error", error.to_string())],
                ),
            );
        }
        true
    }

    pub(super) fn open_image_width(&mut self, start: usize) {
        let Some(path) = self.active_file_path() else {
            return;
        };
        let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) else {
            return;
        };
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        let Some(block) = parsed.blocks.iter().find(|b| b.start == start) else {
            return;
        };
        let crate::ui::document::Block::Image { width, .. } = &block.block else {
            return;
        };
        let original = buffer.text()[block.start..block.end].to_owned();
        let mut field = TextField::localized("app.editor_blocks.image.width_placeholder");
        field.set_text(width.as_deref().unwrap_or("100%"));
        self.overlays.dialog = Some(Dialog::prompt(
            mochi_i18n::text("app.editor_blocks.image.adjust_width"),
            mochi_i18n::text("app.editor_blocks.image.width_description"),
            field,
            vec![
                DialogButton {
                    label: mochi_i18n::text("app.common.cancel").into(),
                    kind: ButtonKind::Ghost,
                    action: DialogAction::Dismiss,
                },
                DialogButton {
                    label: mochi_i18n::text("app.common.save").into(),
                    kind: ButtonKind::Primary,
                    action: DialogAction::ImageWidth {
                        path,
                        start,
                        original,
                        identity: buffer.identity(),
                        revision: buffer.revision(),
                    },
                },
            ],
            DialogAction::Dismiss,
        ));
        self.focus = Focus::Dialog;
    }

    pub(super) fn finish_image_width(
        &mut self,
        path: &Path,
        start: usize,
        original: &str,
        identity: u64,
        revision: u64,
    ) {
        if self.active_file_path().as_deref() != Some(path) {
            return;
        }
        let width = self
            .overlays
            .dialog
            .as_ref()
            .and_then(|d| d.field.as_ref())
            .map(|f| f.text().trim().to_owned())
            .unwrap_or_default();
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        if buffer.identity() != identity
            || buffer.revision() != revision
            || buffer.composition().is_some()
            || buffer.text().get(start..start + original.len()) != Some(original)
        {
            if let Some(dialog) = self.overlays.dialog.as_mut() {
                dialog.error =
                    mochi_i18n::text("app.editor_blocks.container.content_changed").into();
            }
            return;
        }
        if !crate::ui::editor_images::resize(buffer, start, &width) {
            if let Some(dialog) = self.overlays.dialog.as_mut() {
                dialog.error = mochi_i18n::text("app.editor_blocks.image.invalid_width").into();
            }
            return;
        }
        let parsed = crate::ui::document::parse_ranged(buffer.text());
        super::editor_image_controls::select_image(buffer, &parsed, start);
        self.close_dialog();
        self.editor_engaged = true;
        self.after_doc_edit(false);
    }

    pub(super) fn insert_editor_table(&mut self, rows: usize, cols: usize) {
        if let Some(buffer) = self.shell.active_buffer_mut() {
            table_edit::insert(buffer, rows, cols);
            self.focus = Focus::Main;
            self.editor_engaged = true;
            self.after_doc_edit(true);
        }
    }
    fn editor_container(&self, start: usize) -> Option<Container> {
        let buffer = self.shell.active()?.buffer()?;
        containers::scan(buffer.text())
            .into_iter()
            .find(|p| p.header.start == start)
    }

    pub(super) fn open_container_menu(&mut self, start: usize, x: f32, y: f32) {
        let Some(panel) = self.editor_container(start) else {
            return;
        };
        if let Some(buffer) = self.shell.active_buffer_mut() {
            buffer.set_cursor(panel.header.start, false);
            buffer.set_cursor(panel.footer.end, true);
        }
        self.focus = Focus::Main;
        self.editor_engaged = true;
        let mut items = Self::clipboard_menu_items();
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.container.edit_title"),
                MenuAction::Container(start, Action::Title),
            )
            .icon(Icon::PENCIL_LINE),
        );
        if panel.kind == Kind::Details {
            items.push(
                MenuItem::new(
                    mochi_i18n::text(if panel.open {
                        "app.editor_blocks.container.collapse"
                    } else {
                        "app.editor_blocks.container.expand"
                    }),
                    MenuAction::Container(start, Action::Toggle),
                )
                .icon(Icon::CHEVRON_DOWN),
            );
        } else {
            for (color, _label, _background, border) in containers::COLORS {
                let label = mochi_i18n::text(&format!("app.editor_blocks.container.color.{color}"));
                items.push(
                    MenuItem::new(
                        label,
                        MenuAction::Container(start, Action::Color((*color).into())),
                    )
                    .color(*border)
                    .checked(panel.color == *color),
                );
            }
        }
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.container.unwrap"),
                MenuAction::Container(start, Action::Unwrap),
            )
            .icon(Icon::PILCROW),
        );
        items.extend(Self::editor_block_items(start));
        self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
    }

    pub(super) fn container_action(&mut self, start: usize, action: Action) {
        let Some(mut panel) = self.editor_container(start) else {
            return;
        };
        if action == Action::Title {
            let Some(path) = self.active_file_path() else {
                return;
            };
            let original = self.shell.active().unwrap().buffer().unwrap().text()
                [panel.header.clone()]
            .to_owned();
            let mut field = TextField::localized("app.editor_blocks.container.title_placeholder");
            field.set_text(&panel.title);
            self.overlays.dialog = Some(Dialog::prompt(
                mochi_i18n::text("app.editor_blocks.container.edit_title"),
                "",
                field,
                vec![
                    DialogButton {
                        label: mochi_i18n::text("app.common.cancel").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::Dismiss,
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.common.save").into(),
                        kind: ButtonKind::Primary,
                        action: DialogAction::ContainerTitle {
                            path,
                            start,
                            original,
                        },
                    },
                ],
                DialogAction::Dismiss,
            ));
            self.focus = Focus::Dialog;
            return;
        }
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        let editing_body = action == Action::Unwrap;
        match action {
            Action::Toggle => {
                panel.open = !panel.open;
                containers::update(buffer, &panel);
            }
            Action::Color(color) => {
                panel.color = color;
                containers::update(buffer, &panel);
            }
            Action::Unwrap => containers::unwrap(buffer, &panel),
            Action::Title => unreachable!(),
        }
        self.focus = Focus::Main;
        self.editor_engaged = editing_body;
        self.after_doc_edit(true);
    }

    pub(super) fn finish_container_title(&mut self, path: &Path, start: usize, original: &str) {
        if self.active_file_path().as_deref() != Some(path) {
            return;
        }
        let Some(mut panel) = self.editor_container(start) else {
            return;
        };
        let title = self
            .overlays
            .dialog
            .as_ref()
            .and_then(|d| d.field.as_ref())
            .map(|f| f.text().trim().to_owned())
            .unwrap_or_default();
        if title.is_empty() {
            if let Some(dialog) = self.overlays.dialog.as_mut() {
                dialog.error =
                    mochi_i18n::text("app.editor_blocks.container.title_required").into();
            }
            return;
        }
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        if buffer.text().get(panel.header.clone()) != Some(original) {
            if let Some(dialog) = self.overlays.dialog.as_mut() {
                dialog.error =
                    mochi_i18n::text("app.editor_blocks.container.content_changed").into();
            }
            return;
        }
        panel.title = title;
        containers::update(buffer, &panel);
        self.close_dialog();
        self.editor_engaged = false;
        self.after_doc_edit(true);
    }

    pub(super) fn insert_editor_math(&mut self) {
        if !self.commit_title() || !self.commit_table_cell() {
            return;
        }
        let inline_field = self.content() == MainContent::Document
            && !crate::ui::editor_preferences::current().live_line_source;
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        let Some(formula) = crate::ui::math_editor::insert(buffer) else {
            return;
        };
        if !inline_field {
            buffer.set_cursor(formula.body.start, false);
            buffer.set_cursor(formula.body.end, true);
            self.focus = Focus::Main;
            self.editor_engaged = true;
            self.after_edit(true);
            return;
        }
        buffer.set_cursor(formula.range.end, false);
        self.after_doc_edit(true);
        self.begin_math_edit(formula.range, "", formula.display);
        if let Some(edit) = self.math_editing.as_mut() {
            edit.field.select_all();
        }
    }
}

#[cfg(test)]
#[path = "editor_blocks/tests.rs"]
mod tests;

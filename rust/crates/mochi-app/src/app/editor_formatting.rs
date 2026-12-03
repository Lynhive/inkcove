//! 处理编辑器格式工具栏、快捷键和文字样式修改。
use super::*;

impl App {
    /// 光标所在行的标题级别（工具栏按钮文字与宽度取决于它）。
    pub(super) fn current_heading_level(&self) -> u8 {
        if self.table_editing.is_some() {
            return 0;
        }
        self.shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| {
                let (start, end) = format::line_range(b.text(), b.cursor());
                crate::ui::styles::aligned(&b.text()[start..end])
                    .and_then(|(_, lvl, _)| (lvl > 0).then_some(lvl))
                    .unwrap_or_else(|| format::heading_level_at(b.text(), b.cursor()))
            })
            .unwrap_or(0)
    }

    pub(super) fn current_line_align(&self) -> Align {
        self.shell
            .active()
            .and_then(|t| t.buffer())
            .and_then(|b| {
                let (start, end) = format::line_range(b.text(), b.cursor());
                crate::ui::styles::aligned(&b.text()[start..end]).map(|(align, _, _)| align)
            })
            .unwrap_or(Align::Leading)
    }

    pub(super) fn toolbar_history_state(&self) -> (bool, bool) {
        if let Some(edit) = self.table_editing.as_ref() {
            return (edit.field.buffer.can_undo(), edit.field.buffer.can_redo());
        }
        self.shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| (b.can_undo(), b.can_redo()))
            .unwrap_or((false, false))
    }

    pub(super) fn toolbar_hit_enabled(&self, hit: toolbar::Hit) -> bool {
        let (can_undo, can_redo) = self.toolbar_history_state();
        match hit {
            toolbar::Hit::Undo => can_undo,
            toolbar::Hit::Redo => can_redo,
            _ => true,
        }
    }

    pub(super) fn plugin_toolbar_reserved_width(&self) -> f32 {
        let slots: Vec<_> = self
            .plugin_slots()
            .into_iter()
            .filter(|slot| slot.contribution.slot == mochi_core::plugins::PluginSlot::EditorToolbar)
            .collect();
        if slots.is_empty() {
            return 0.0;
        }
        let mut total = 8.0_f32;
        for slot in slots.iter().rev().take(2) {
            let w = (crate::ui::text::measure(&slot.contribution.title, TextStyle::Caption) + 32.0)
                .min(150.0);
            total += w + 6.0;
        }
        total
    }

    /// 上一帧工具栏的排布（命中测试用，扣除右侧插件按钮占宽）。
    pub(super) fn toolbar_layout(&self) -> toolbar::Layout {
        let reserved =
            self.plugin_toolbar_reserved_width() + self.doc_lens_reserved_toolbar_width();
        let effective = Rect::new(
            self.toolbar_area.left,
            self.toolbar_area.top,
            (self.toolbar_area.right - reserved).max(self.toolbar_area.left),
            self.toolbar_area.bottom,
        );
        toolbar::layout_with_more(
            effective,
            self.current_heading_level(),
            crate::ui::settings_values::boolean("editor.simpleDocumentMode", true),
            self.supports_doc_lens(),
        )
    }

    /// 工具栏按钮。
    pub(super) fn on_toolbar_click(&mut self, hit: toolbar::Hit) {
        if !self.toolbar_hit_enabled(hit) {
            return;
        }
        let lay = self.toolbar_layout();
        let viewport = self.renderer.viewport();
        match hit {
            toolbar::Hit::Undo | toolbar::Hit::Redo => {
                let redo = hit == toolbar::Hit::Redo;
                if let Some(edit) = self.table_editing.as_mut() {
                    let changed = if redo {
                        edit.field.buffer.redo()
                    } else {
                        edit.field.buffer.undo()
                    };
                    if changed {
                        self.invalidate_main();
                    }
                } else {
                    self.undo_redo(redo);
                }
            }
            toolbar::Hit::ApplyColor(highlight) => {
                self.apply_last_color(highlight);
            }
            toolbar::Hit::Color(highlight) => {
                let (items, current) = self.editor_color_items(highlight);
                let config = self.color_palette_config_for(&items, current);
                let anchor = lay
                    .color_split_rect(highlight)
                    .or_else(|| lay.rect_of(toolbar::Hit::Color(highlight)))
                    .unwrap_or(if lay.more_rect.is_empty() {
                        self.toolbar_area
                    } else {
                        lay.more_rect
                    });
                self.overlays.menu = Some(
                    Menu::open_anchored(items, anchor, viewport).with_color_palette_config(
                        current,
                        Self::color_picker_action,
                        config,
                        viewport,
                    ),
                );
                self.toolbar_menu = Some(ToolbarMenu::Color(highlight));
            }
            toolbar::Hit::AlignPicker => {
                use crate::ui::icons::Icon;
                let current_align = self.current_line_align();
                let items = vec![
                    MenuItem::new(
                        mochi_i18n::text("app.editor_formatting.align_left"),
                        MenuAction::ToolbarAction(toolbar::Hit::Align(Align::Leading)),
                    )
                    .icon(Icon::ALIGN_LEFT)
                    .checked(current_align == Align::Leading),
                    MenuItem::new(
                        mochi_i18n::text("app.editor_formatting.align_center"),
                        MenuAction::ToolbarAction(toolbar::Hit::Align(Align::Center)),
                    )
                    .icon(Icon::ALIGN_CENTER)
                    .checked(current_align == Align::Center),
                    MenuItem::new(
                        mochi_i18n::text("app.editor_formatting.align_right"),
                        MenuAction::ToolbarAction(toolbar::Hit::Align(Align::Trailing)),
                    )
                    .icon(Icon::ALIGN_RIGHT)
                    .checked(current_align == Align::Trailing),
                ];
                let anchor =
                    lay.rect_of(toolbar::Hit::AlignPicker)
                        .unwrap_or(if lay.more_rect.is_empty() {
                            self.toolbar_area
                        } else {
                            lay.more_rect
                        });
                self.overlays.menu = Some(Menu::open_anchored(items, anchor, viewport));
                self.toolbar_menu = Some(ToolbarMenu::Align);
            }
            toolbar::Hit::Align(alignment) => {
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    let (a, b) = buffer.selection();
                    let (start, _) = crate::ui::format::line_range(buffer.text(), a);
                    let (_, end) = crate::ui::format::line_range(buffer.text(), b);
                    let replacement = buffer.text()[start..end]
                        .split('\n')
                        .map(|l| crate::ui::styles::align_line(l, alignment))
                        .collect::<Vec<_>>()
                        .join("\n");
                    buffer.replace_range(start..end, &replacement);
                    self.after_doc_edit(false);
                }
            }
            toolbar::Hit::IndentPicker => {
                use crate::ui::icons::Icon;
                let items = vec![
                    MenuItem::new(
                        mochi_i18n::text("app.editor_blocks.increase_indent"),
                        MenuAction::ToolbarAction(toolbar::Hit::Indent(false)),
                    )
                    .icon(Icon::INDENT_INCREASE)
                    .shortcut("Tab"),
                    MenuItem::new(
                        mochi_i18n::text("app.editor_blocks.decrease_indent"),
                        MenuAction::ToolbarAction(toolbar::Hit::Indent(true)),
                    )
                    .icon(Icon::INDENT_DECREASE)
                    .shortcut("Shift+Tab"),
                ];
                let anchor = lay.rect_of(toolbar::Hit::IndentPicker).unwrap_or(
                    if lay.more_rect.is_empty() {
                        self.toolbar_area
                    } else {
                        lay.more_rect
                    },
                );
                self.overlays.menu = Some(Menu::open_anchored(items, anchor, viewport));
                self.toolbar_menu = Some(ToolbarMenu::Indent);
            }
            toolbar::Hit::Indent(outdent) => {
                self.apply_block_indent(outdent);
            }
            toolbar::Hit::ImportMarkdown => {
                if let Some(path) = platform::pick_file(HWND(self.hwnd_raw as *mut _)) {
                    match std::fs::read_to_string(path) {
                        Ok(source) => {
                            if let Some(buffer) = self.shell.active_buffer_mut() {
                                let len = buffer.text().len();
                                buffer.replace_range(0..len, &source);
                                self.after_edit(false);
                            }
                        }
                        Err(error) => self.show_global_error_in(
                            crate::ui::notifications::Category::Document,
                            error.to_string(),
                        ),
                    }
                }
            }
            toolbar::Hit::ExportMarkdown => {
                if let Some(source) = self.active_file_path() {
                    // 工具栏和文件树右键共用同一个导出面板，避免工具栏只能导出
                    // Markdown、而用户还要另找菜单才能得到 PDF / HTML。
                    self.overlays.export_form =
                        Some(crate::ui::export_dialog::State::new(source, "pdf".into()));
                    self.focus = Focus::Dialog;
                }
            }
            toolbar::Hit::FormatPainter => {
                self.toggle_or_arm_format_painter();
            }
            toolbar::Hit::Format(f) => self.apply_format(f),
            toolbar::Hit::HeadingPicker => {
                let level = self.current_heading_level();
                let items: Vec<MenuItem<MenuAction>> = toolbar::HEADING_OPTIONS
                    .iter()
                    .map(|(l, label_key, icon)| {
                        MenuItem::new(
                            mochi_i18n::text(label_key),
                            MenuAction::Format(Format::Heading(*l)),
                        )
                        .icon(*icon)
                        .checked(*l == level)
                    })
                    .collect();
                self.overlays.menu = Some(Menu::open_at(
                    items,
                    lay.heading_rect.left,
                    lay.heading_rect.bottom + 6.0,
                    viewport,
                ));
                self.toolbar_menu = Some(ToolbarMenu::Heading);
            }
            toolbar::Hit::More => {
                use crate::ui::icons::Icon;
                let overflow = &lay.overflow_hits;
                let all_fallback =
                    lay.entries.is_empty() || (!self.supports_doc_lens() && overflow.is_empty());
                let inline_overflowed =
                    all_fallback || overflow.contains(&toolbar::Hit::Format(Format::Bold));
                let mut items: Vec<MenuItem<MenuAction>> = self.doc_lens_menu_items();
                let lens_count = items.len();
                let (can_undo, can_redo) = self.toolbar_history_state();

                if overflow.contains(&toolbar::Hit::Undo) {
                    let mut undo = MenuItem::new(
                        mochi_i18n::text("ui.toolbar.tooltip.undo"),
                        MenuAction::ToolbarAction(toolbar::Hit::Undo),
                    )
                    .icon(Icon::UNDO2)
                    .disabled(!can_undo);
                    if !items.is_empty() {
                        undo = undo.separated();
                    }
                    items.push(undo);
                    items.push(
                        MenuItem::new(
                            mochi_i18n::text("ui.toolbar.tooltip.redo"),
                            MenuAction::ToolbarAction(toolbar::Hit::Redo),
                        )
                        .icon(Icon::REDO2)
                        .disabled(!can_redo),
                    );
                }
                if overflow.contains(&toolbar::Hit::FormatPainter) {
                    let mut painter = MenuItem::new(
                        mochi_i18n::text("ui.toolbar.tooltip.format_painter"),
                        MenuAction::ToolbarAction(toolbar::Hit::FormatPainter),
                    )
                    .icon(Icon::PAINTBRUSH)
                    .checked(self.craft.painter.is_some());
                    if items.len() == lens_count && lens_count > 0 {
                        painter = painter.separated();
                    }
                    items.push(painter);
                }

                if inline_overflowed {
                    let mut item = MenuItem::new(
                        mochi_i18n::text("app.editor_formatting.more_formats"),
                        MenuAction::ToolbarAction(toolbar::Hit::MoreFormatting),
                    )
                    .icon(Icon::BOLD);
                    if !items.is_empty() {
                        item = item.separated();
                    }
                    items.push(item);
                }

                if all_fallback || overflow.contains(&toolbar::Hit::Color(false)) {
                    let mut text_color = MenuItem::new(
                        mochi_i18n::text("app.editor_formatting.text_color"),
                        MenuAction::ToolbarAction(toolbar::Hit::Color(false)),
                    )
                    .icon(Icon::FONT_COLOR_A);
                    if !items.is_empty() {
                        text_color = text_color.separated();
                    }
                    items.push(text_color);
                    items.push(
                        MenuItem::new(
                            mochi_i18n::text("app.editor_formatting.background_highlight"),
                            MenuAction::ToolbarAction(toolbar::Hit::Color(true)),
                        )
                        .icon(Icon::HIGHLIGHTER),
                    );
                }

                if all_fallback || overflow.contains(&toolbar::Hit::AlignPicker) {
                    let current_align = self.current_line_align();
                    let mut left = MenuItem::new(
                        mochi_i18n::text("app.editor_formatting.align_left"),
                        MenuAction::ToolbarAction(toolbar::Hit::Align(Align::Leading)),
                    )
                    .icon(Icon::ALIGN_LEFT)
                    .checked(current_align == Align::Leading);
                    if !items.is_empty() {
                        left = left.separated();
                    }
                    items.push(left);
                    items.push(
                        MenuItem::new(
                            mochi_i18n::text("app.editor_formatting.align_center"),
                            MenuAction::ToolbarAction(toolbar::Hit::Align(Align::Center)),
                        )
                        .icon(Icon::ALIGN_CENTER)
                        .checked(current_align == Align::Center),
                    );
                    items.push(
                        MenuItem::new(
                            mochi_i18n::text("app.editor_formatting.align_right"),
                            MenuAction::ToolbarAction(toolbar::Hit::Align(Align::Trailing)),
                        )
                        .icon(Icon::ALIGN_RIGHT)
                        .checked(current_align == Align::Trailing),
                    );
                    if !inline_overflowed {
                        for (key, format, icon) in [
                            ("unordered_list", Format::BulletList, Icon::LIST),
                            ("ordered_list", Format::OrderedList, Icon::LIST_ORDERED),
                            ("task_list", Format::TaskList, Icon::CHECK_SQUARE),
                        ] {
                            items.push(
                                MenuItem::new(
                                    mochi_i18n::text(&format!(
                                        "app.editor_formatting.format.{key}"
                                    )),
                                    MenuAction::ToolbarAction(toolbar::Hit::Format(format)),
                                )
                                .icon(icon),
                            );
                        }
                    }
                    items.push(
                        MenuItem::new(
                            mochi_i18n::text("app.editor_blocks.increase_indent"),
                            MenuAction::ToolbarAction(toolbar::Hit::Indent(false)),
                        )
                        .icon(Icon::INDENT_INCREASE),
                    );
                    items.push(
                        MenuItem::new(
                            mochi_i18n::text("app.editor_blocks.decrease_indent"),
                            MenuAction::ToolbarAction(toolbar::Hit::Indent(true)),
                        )
                        .icon(Icon::INDENT_DECREASE),
                    );
                }

                if !inline_overflowed && overflow.contains(&toolbar::Hit::Format(Format::Link)) {
                    for (idx, (label_key, format, icon)) in [
                        (
                            "app.editor_formatting.format.link",
                            Format::Link,
                            Icon::LINK,
                        ),
                        (
                            "app.editor_formatting.format.table",
                            Format::Table,
                            Icon::TABLE,
                        ),
                        (
                            "app.editor_formatting.format.image",
                            Format::Image,
                            Icon::IMAGE,
                        ),
                        (
                            "app.editor_formatting.format.quote",
                            Format::Quote,
                            Icon::QUOTE,
                        ),
                        (
                            "app.editor_blocks.insert.highlight_block",
                            Format::HighlightBlock,
                            Icon::PENCIL_LINE,
                        ),
                        (
                            "app.editor_blocks.insert.details",
                            Format::Details,
                            Icon::CHEVRON_RIGHT,
                        ),
                        (
                            "app.editor_formatting.format.code_block",
                            Format::CodeBlock,
                            Icon::CODE2,
                        ),
                        (
                            "app.editor_formatting.format.divider",
                            Format::Rule,
                            Icon::MINUS,
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let mut item = MenuItem::new(
                            mochi_i18n::text(label_key),
                            MenuAction::ToolbarAction(toolbar::Hit::Format(format)),
                        )
                        .icon(icon);
                        if idx == 0 && !items.is_empty() {
                            item = item.separated();
                        }
                        items.push(item);
                    }
                }

                if all_fallback || overflow.contains(&toolbar::Hit::ImportMarkdown) {
                    let mut import = MenuItem::new(
                        mochi_i18n::text("app.editor_formatting.import_markdown"),
                        MenuAction::ToolbarAction(toolbar::Hit::ImportMarkdown),
                    )
                    .icon(Icon::UPLOAD);
                    if !items.is_empty() {
                        import = import.separated();
                    }
                    items.push(import);
                    items.push(
                        MenuItem::new(
                            mochi_i18n::text("app.editor_formatting.export"),
                            MenuAction::ToolbarAction(toolbar::Hit::ExportMarkdown),
                        )
                        .icon(Icon::DOWNLOAD),
                    );
                }

                let anchor = if lay.more_rect.is_empty() {
                    self.toolbar_area
                } else {
                    lay.more_rect
                };
                self.overlays.menu = Some(Menu::open_anchored(items, anchor, viewport));
                self.toolbar_menu = Some(ToolbarMenu::More);
            }
            toolbar::Hit::MoreFormatting => {
                use crate::ui::icons::Icon;
                let items = [
                    (
                        "app.editor_formatting.format.bold",
                        Format::Bold,
                        Icon::BOLD,
                    ),
                    (
                        "app.editor_formatting.format.italic",
                        Format::Italic,
                        Icon::ITALIC,
                    ),
                    (
                        "app.editor_formatting.format.strikethrough",
                        Format::Strike,
                        Icon::STRIKETHROUGH,
                    ),
                    (
                        "app.editor_formatting.format.underline",
                        Format::Underline,
                        Icon::UNDERLINE,
                    ),
                    (
                        "app.editor_formatting.format.inline_code",
                        Format::Code,
                        Icon::CODE,
                    ),
                    (
                        "app.editor_formatting.format.clear_format",
                        Format::ClearFormat,
                        Icon::ERASER,
                    ),
                    (
                        "app.editor_formatting.format.unordered_list",
                        Format::BulletList,
                        Icon::LIST,
                    ),
                    (
                        "app.editor_formatting.format.ordered_list",
                        Format::OrderedList,
                        Icon::LIST_ORDERED,
                    ),
                    (
                        "app.editor_formatting.format.task_list",
                        Format::TaskList,
                        Icon::CHECK_SQUARE,
                    ),
                    (
                        "app.editor_formatting.format.table",
                        Format::Table,
                        Icon::TABLE,
                    ),
                    (
                        "app.editor_formatting.format.image",
                        Format::Image,
                        Icon::IMAGE,
                    ),
                    (
                        "app.editor_formatting.format.link",
                        Format::Link,
                        Icon::LINK,
                    ),
                    (
                        "app.editor_blocks.insert.highlight_block",
                        Format::HighlightBlock,
                        Icon::PENCIL_LINE,
                    ),
                    (
                        "app.editor_blocks.insert.details",
                        Format::Details,
                        Icon::CHEVRON_RIGHT,
                    ),
                    (
                        "app.editor_formatting.format.code_block",
                        Format::CodeBlock,
                        Icon::CODE2,
                    ),
                    (
                        "app.editor_formatting.format.quote",
                        Format::Quote,
                        Icon::QUOTE,
                    ),
                    (
                        "app.editor_formatting.format.divider",
                        Format::Rule,
                        Icon::MINUS,
                    ),
                ]
                .into_iter()
                .map(|(label_key, format, icon)| {
                    MenuItem::new(
                        mochi_i18n::text(label_key),
                        MenuAction::ToolbarAction(toolbar::Hit::Format(format)),
                    )
                    .icon(icon)
                })
                .collect();
                self.open_menu_submenu(items);
            }
            toolbar::Hit::Insert => {
                let items = Self::editor_insert_items();
                self.overlays.menu = Some(Menu::open_at(
                    items,
                    lay.insert_rect.left,
                    lay.insert_rect.bottom + 6.0,
                    viewport,
                ));
                self.toolbar_menu = Some(ToolbarMenu::Insert);
            }
        }
    }

    pub fn on_alt_shortcut(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if ctrl && !shift && key == 0x53 {
            if !self.has_agenda() {
                return false;
            }
            self.state.view = WorkspaceView::Schedule;
            self.focus = Focus::Main;
            self.invalidate_main();
            return true;
        }
        if ctrl && !shift && key == 0x44 {
            self.state.view = WorkspaceView::Home;
            self.focus = Focus::Main;
            self.reload_home_dashboard();
            self.invalidate_main();
            return true;
        }
        if ctrl && !shift && (0x30..=0x36).contains(&key) && self.editing_file() {
            self.apply_format(Format::Heading((key - 0x30) as u8));
            return true;
        }
        if key == 0x43 && shift && !ctrl && self.editing_file() {
            self.apply_last_color(true)
        } else {
            false
        }
    }

    pub(super) fn apply_last_color(&mut self, highlight: bool) -> bool {
        let color = self.last_editor_color(highlight);
        self.apply_text_color(highlight, color);
        true
    }

    pub(super) fn apply_text_color(&mut self, highlight: bool, color: u32) {
        let rich = self.content() == MainContent::Document
            && !crate::ui::editor_preferences::current().live_line_source;
        if let Some(buffer) = self.shell.active_buffer_mut() {
            let fresh;
            let parsed = if !rich || !buffer.has_selection() {
                None
            } else if self.doc.display_source() == buffer.text() {
                Some(self.doc.parsed())
            } else {
                fresh = crate::ui::document::parse_ranged(buffer.text());
                Some(&fresh)
            };
            super::editor_craft::wrap_color_tag(buffer, highlight, color, parsed);
            self.after_doc_edit(false);
            self.notify_extended_markdown_once();
        }
    }

    /// 对当前文件执行一个格式化操作，然后走编辑收尾。
    pub(super) fn apply_format(&mut self, f: Format) {
        if f == Format::Table {
            if !self.commit_table_cell() {
                return;
            }
            let from_toolbar = self.toolbar_hover == Some(toolbar::Hit::Format(Format::Table))
                || self.toolbar_menu.is_some();
            let caret_anchor = (!from_toolbar)
                .then(|| {
                    self.shell
                        .active()
                        .and_then(|t| t.buffer())
                        .and_then(|b| {
                            self.doc
                                .caret_rect(self.editor_area, b, self.shell.active_scroll())
                        })
                        .or_else(|| self.caret_in_client())
                        .filter(|c| {
                            !self.editor_area.is_empty()
                                && c.bottom >= self.editor_area.top
                                && c.top <= self.editor_area.bottom
                        })
                        .map(|c| (c.left, c.bottom + 6.0))
                })
                .flatten();
            let (x, y) = if let Some(pos) = caret_anchor {
                pos
            } else {
                let toolbar = self.toolbar_layout();
                toolbar
                    .rect_of(toolbar::Hit::Format(Format::Table))
                    .or((!toolbar.more_rect.is_empty()).then_some(toolbar.more_rect))
                    .map(|rect| (rect.left, rect.bottom + 6.0))
                    .unwrap_or((self.editor_area.left + 24.0, self.editor_area.top + 8.0))
            };
            self.overlays.table_picker = Some(crate::ui::table_picker::Picker::open(
                x,
                y,
                self.renderer.viewport(),
            ));
            return;
        }
        let rich = self.content() == MainContent::Document
            && !crate::ui::editor_preferences::current().live_line_source;
        if rich && matches!(f, Format::Link | Format::Image) {
            let Some(path) = self.active_file_path() else {
                return;
            };
            let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) else {
                return;
            };
            let action = DialogAction::InsertEditorLink {
                image: f == Format::Image,
                path,
                range: buffer.selection(),
                original: buffer.selected_text().into(),
                label: self.doc.selected_text(buffer),
            };
            self.overlays.dialog = Some(Dialog {
                title: if f == Format::Image {
                    mochi_i18n::text("app.editor_formatting.insert_image.title")
                } else {
                    mochi_i18n::text("app.editor_formatting.insert_link.title")
                }
                .into(),
                description: if f == Format::Image {
                    mochi_i18n::text("app.editor_formatting.insert_image.description")
                } else {
                    mochi_i18n::text("app.editor_formatting.insert_link.description")
                }
                .into(),
                field: Some(TextField::new("https://")),
                fields: Vec::new(),
                active_field: 0,
                error: String::new(),
                note: None,
                buttons: vec![
                    DialogButton {
                        label: mochi_i18n::text("app.common.cancel").into(),
                        kind: ButtonKind::Ghost,
                        action: DialogAction::Dismiss,
                    },
                    DialogButton {
                        label: mochi_i18n::text("app.editor_formatting.insert").into(),
                        kind: ButtonKind::Primary,
                        action,
                    },
                ],
                dismiss: DialogAction::Dismiss,
                hover: None,
            });
            if f == Format::Image {
                if let Some(dialog) = self.overlays.dialog.as_mut() {
                    dialog.buttons.insert(
                        1,
                        DialogButton {
                            label: mochi_i18n::text("app.editor_formatting.choose_local_image")
                                .into(),
                            kind: ButtonKind::Ghost,
                            action: DialogAction::PickEditorImage,
                        },
                    );
                }
            }
            self.focus = Focus::Dialog;
            return;
        }
        let is_plain_md = self
            .active_file_path()
            .and_then(|p| p.extension().map(|e| e.eq_ignore_ascii_case("md")))
            .unwrap_or(false);
        let simple_mode = crate::ui::settings_values::boolean("editor.simpleDocumentMode", true);
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        if f == Format::HighlightBlock && is_plain_md && simple_mode {
            crate::ui::containers::insert_comment_highlight(buffer);
            self.focus = Focus::Main;
            self.editor_engaged = true;
            self.after_edit(true);
            self.notify_extended_markdown_once();
            return;
        }
        if rich && f != Format::ClearFormat && self.doc.display_source() == buffer.text() {
            crate::ui::rich::apply_inline_format(buffer, f, self.doc.parsed());
        } else if rich {
            crate::ui::rich::apply_format(buffer, f);
        } else {
            format::apply(buffer, f);
        }
        self.focus = Focus::Main;
        self.editor_engaged = true;
        self.after_edit(true);
        if matches!(f, Format::HighlightBlock | Format::Details) {
            self.notify_extended_markdown_once();
        }
    }
}

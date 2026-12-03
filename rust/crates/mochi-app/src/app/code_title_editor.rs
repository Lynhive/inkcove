//! 代码卡片标题编辑复用应用的输入框、输入法与剪贴板路由。
use super::*;

pub(super) struct Editing {
    tab: u64,
    buffer: u64,
    revision: u64,
    start: usize,
    original: String,
    pub field: TextField,
}

impl App {
    pub(super) fn open_code_language_menu(&mut self, start: usize) {
        let Some(header) =
            self.doc
                .code_header_rect(self.editor_area, self.shell.active_scroll(), start)
        else {
            return;
        };
        let current = self
            .shell
            .active()
            .and_then(|tab| tab.buffer())
            .and_then(|buffer| {
                code_blocks::language_range(buffer.text(), start)
                    .and_then(|range| buffer.text().get(range))
            })
            .unwrap_or("")
            .split_whitespace()
            .next()
            .unwrap_or("plaintext");
        let mut languages = code_blocks::LANGUAGES.to_vec();
        const COMMON: &[&str] = &[
            "plaintext",
            "javascript",
            "typescript",
            "python",
            "rust",
            "java",
            "go",
            "html",
            "css",
            "json",
            "markdown",
            "sql",
            "bash",
        ];
        languages.sort_by_key(|language| {
            (
                COMMON
                    .iter()
                    .position(|common| common == language)
                    .unwrap_or(COMMON.len()),
                *language,
            )
        });
        if !languages.contains(&current) {
            languages.insert(0, current);
        }
        let items = languages
            .into_iter()
            .map(|language| {
                MenuItem::new(language, MenuAction::CodeLanguage(start, language.into()))
                    .checked(language == current)
            })
            .collect();
        let viewport = self.renderer.viewport();
        let mut menu = Menu::open_searchable_anchored(
            items,
            code_blocks::language_rect(header),
            viewport,
            mochi_i18n::text("app.editor.code.search_language"),
        );
        menu.hover = menu.items.iter().position(|item| item.checked);
        menu.move_selection(0);
        self.overlays.menu = Some(menu);
        self.editor_engaged = false;
    }

    pub(super) fn code_control_at(&self, x: f32, y: f32) -> Option<code_blocks::Hit> {
        if self.content() != MainContent::Document
            || !self.editor_area.contains(x, y)
            || self.has_modal_input_scope()
            || self.split.rendering
        {
            return None;
        }
        self.doc
            .code_header_at(self.editor_area, self.shell.active_scroll(), x, y)
    }

    pub(super) fn paint_code_header_controls(&mut self, area: Rect, scroll: f32, p: &Palette) {
        if self.split.rendering {
            return;
        }
        let menu_start = self
            .overlays
            .menu
            .as_ref()
            .and_then(|menu| menu.items.first())
            .and_then(|item| {
                if let MenuAction::CodeLanguage(start, _) = item.action {
                    Some(start)
                } else {
                    None
                }
            });
        let hovered = self
            .window_motion
            .pointer_pos
            .and_then(|(x, y)| self.code_control_at(x, y));
        let language_start = menu_start.or(match hovered {
            Some(code_blocks::Hit::Language(start)) => Some(start),
            _ => None,
        });
        self.list.push_clip(area);
        if let Some(start) = language_start {
            if let Some(header) = self.doc.code_header_rect(area, scroll, start) {
                let rect = code_blocks::language_rect(header);
                if let Some(menu) = self.overlays.menu.as_mut().filter(|_| menu_start.is_some()) {
                    menu.reanchor_anchored(rect, self.renderer.viewport());
                }
                let show_title = crate::ui::document::code_show_title();
                let control = if show_title {
                    Rect::new(
                        rect.left - 5.0,
                        rect.top + 4.0,
                        rect.right - 4.0,
                        rect.bottom - 3.0,
                    )
                } else {
                    rect
                };
                self.list.rounded_rect(control, 4.0, p.hover_background());
                let language = self
                    .shell
                    .active()
                    .and_then(|tab| tab.buffer())
                    .and_then(|buffer| {
                        code_blocks::language_range(buffer.text(), start)
                            .and_then(|range| buffer.text().get(range))
                    })
                    .unwrap_or("")
                    .trim();
                let label = if language.is_empty() {
                    "plaintext"
                } else {
                    language
                };
                self.list.text_run(
                    Rect::new(
                        rect.left,
                        rect.top,
                        rect.right - if show_title { 24.0 } else { 0.0 },
                        rect.bottom,
                    ),
                    crate::ui::text::ellipsize(
                        label,
                        TextStyle::Caption,
                        (rect.width() - if show_title { 24.0 } else { 0.0 }).max(0.0),
                    ),
                    TextStyle::Caption,
                    p.foreground,
                    if show_title {
                        crate::ui::draw::Align::Leading
                    } else {
                        crate::ui::draw::Align::Trailing
                    },
                    crate::ui::text::Emphasis::Bold,
                );
                if show_title {
                    self.list.icon_centered(
                        Rect::new(rect.right - 22.0, rect.top, rect.right - 8.0, rect.bottom),
                        crate::ui::icons::Icon::CHEVRON_DOWN,
                        13.0,
                        p.foreground,
                    );
                }
            }
        }
        if let Some(edit) = self.code_title_editing.as_mut() {
            if let Some(header) = self.doc.code_header_rect(area, scroll, edit.start) {
                let rect = code_blocks::title_rect(header);
                self.list.rect(
                    Rect::new(rect.left, header.top + 1.0, rect.right, header.bottom),
                    crate::ui::document::code_card_colors(p).1,
                );
                let mut look = FieldLook::inline(p);
                look.padding_left = 0.0;
                look.padding_right = 0.0;
                edit.field.paint(
                    &mut self.list,
                    rect,
                    self.focus == Focus::CodeTitle,
                    p,
                    look,
                );
            }
        }
        self.list.pop_clip();
    }
}

impl App {
    pub(super) fn begin_code_title_edit(&mut self, start: usize, x: f32) {
        self.commit_code_title();
        let Some(tab) = self.shell.active() else {
            return;
        };
        let Some(buffer) = tab.buffer() else { return };
        if code_blocks::language_range(buffer.text(), start).is_none() {
            return;
        }
        let original = code_blocks::metadata(buffer.text(), start).1.title;
        let mut field = TextField::new("");
        field.style = TextStyle::Caption;
        field.set_text(&original);
        if let Some(header) = self
            .doc
            .code_header_rect(self.editor_area, tab.scroll, start)
        {
            field.click(x - code_blocks::title_rect(header).left, false);
        }
        self.code_title_editing = Some(Editing {
            tab: tab.id,
            buffer: buffer.identity(),
            revision: buffer.revision(),
            start,
            original,
            field,
        });
        self.focus = Focus::CodeTitle;
        self.editor_engaged = false;
        self.editor_ai.invalidate();
    }

    pub(super) fn commit_code_title(&mut self) {
        let Some(mut edit) = self.code_title_editing.take() else {
            return;
        };
        edit.field.buffer.cancel_composition();
        let title = edit.field.text().replace(['\r', '\n'], " ");
        let mut changed = false;
        if title != edit.original {
            if let Some(buffer) = self
                .shell
                .tabs_mut()
                .iter_mut()
                .find(|tab| tab.id == edit.tab)
                .and_then(|tab| tab.buffer_mut())
                .filter(|buffer| {
                    buffer.identity() == edit.buffer && buffer.revision() == edit.revision
                })
            {
                if code_blocks::language_range(buffer.text(), edit.start).is_some() {
                    let (range, mut attrs) = code_blocks::metadata(buffer.text(), edit.start);
                    let old_len = buffer.text().len();
                    let (a, b) = buffer.selection();
                    let cursor = buffer.cursor();
                    let anchor = if cursor == a { b } else { a };
                    attrs.title = title;
                    code_blocks::update(buffer, edit.start, attrs);
                    let delta = buffer.text().len() as isize - old_len as isize;
                    let moved = |offset: usize| {
                        if offset >= range.end {
                            offset.saturating_add_signed(delta)
                        } else if offset > range.start {
                            range.end.saturating_add_signed(delta)
                        } else {
                            offset
                        }
                    };
                    buffer.set_cursor(moved(anchor), false);
                    buffer.set_cursor(moved(cursor), true);
                    changed = true;
                }
            }
        }
        if self.focus == Focus::CodeTitle {
            self.focus = Focus::Main;
        }
        if self
            .drag
            .is_some_and(|drag| drag.target == DragTarget::CodeTitleSelect)
        {
            self.drag = None;
        }
        if changed {
            self.doc.invalidate();
            self.source.invalidate();
            self.invalidate_workspace_panes();
            self.status_bar.invalidate_word_count();
            self.schedule_autosave();
            if self.shell.active_tab_id() == Some(edit.tab)
                && self.content() == MainContent::Document
            {
                if let Some(buffer) = self.shell.active().and_then(|tab| tab.buffer()) {
                    self.doc
                        .ensure_buffer(self.editor_area, self.shell.active_tab(), buffer, None);
                }
            }
        }
    }

    pub(super) fn reconcile_code_title_editing(&mut self) {
        let stale = self.code_title_editing.as_ref().is_some_and(|edit| {
            self.shell.active_tab_id() != Some(edit.tab)
                || self.content() != MainContent::Document
                || self.focus != Focus::CodeTitle
                || self
                    .shell
                    .active()
                    .and_then(|tab| tab.buffer())
                    .is_none_or(|buffer| {
                        buffer.identity() != edit.buffer || buffer.revision() != edit.revision
                    })
        });
        if stale {
            self.commit_code_title();
        }
    }

    pub(super) fn code_title_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        let Some(edit) = self.code_title_editing.as_mut() else {
            return false;
        };
        if key == 13 && edit.field.buffer.composition().is_some() {
            return true;
        }
        if ctrl && matches!(key, 0x5a | 0x59) {
            if key == 0x59 || shift {
                edit.field.buffer.redo();
            } else {
                edit.field.buffer.undo();
            }
            return true;
        }
        let result = if key == 9 {
            FieldKey::Submit
        } else {
            edit.field.key(key, shift, ctrl)
        };
        match result {
            FieldKey::Submit => self.commit_code_title(),
            FieldKey::Cancel => {
                self.code_title_editing = None;
                self.drag = None;
                self.focus = Focus::Main;
            }
            FieldKey::Edited => {}
            FieldKey::Ignored => return false,
        }
        true
    }

    pub(super) fn code_title_pointer(&mut self, x: f32, y: f32, extend: bool) -> bool {
        let Some(edit) = self.code_title_editing.as_ref() else {
            return false;
        };
        let rect = self
            .doc
            .code_header_rect(self.editor_area, self.shell.active_scroll(), edit.start)
            .map(code_blocks::title_rect);
        let Some(rect) = rect else {
            self.commit_code_title();
            return false;
        };
        if extend || (self.editor_area.contains(x, y) && rect.contains(x, y)) {
            self.code_title_editing
                .as_mut()
                .unwrap()
                .field
                .click(x - rect.left, extend || shift_down());
            self.focus = Focus::CodeTitle;
            self.drag = Some(Drag {
                target: DragTarget::CodeTitleSelect,
                grab_offset: 0.0,
            });
            return true;
        }
        self.commit_code_title();
        false
    }
}

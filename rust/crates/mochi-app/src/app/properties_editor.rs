//! 编辑 YAML Frontmatter 属性，包括增删字段、更改状态和按属性搜索。
use super::*;
use crate::ui::editor::TextBuffer;
use crate::ui::properties_header::{self, EditTarget, Hit, PropKind};

pub(super) struct PropsInlineEdit {
    pub path: PathBuf,
    pub target: EditTarget,
    pub field: TextField,
}

impl PropsInlineEdit {
    pub(super) fn click_property_chip_text(&mut self, chip_rect: Rect, x: f32, extend: bool) {
        let prefix_w = properties_header::edit_chip_prefix_width(&self.target);
        let local_x = (x - chip_rect.left - 6.0 - prefix_w).max(0.0);
        self.field.style = TextStyle::Tiny;
        self.field.click(local_x, extend);
    }
}

/// 仅替换文档头部的 Frontmatter 前缀（`0..old_frontmatter_end`），保留正文光标与选区并按字节增量平移。
pub(super) fn apply_frontmatter_edit(buffer: &mut TextBuffer, next_source: &str) -> bool {
    let old = buffer.text();
    if old == next_source {
        return false;
    }
    let old_body_start = crate::ui::document::parse_ranged(old).body_start;
    let old_fm_end = properties_header::frontmatter_end(old, old_body_start);
    let new_body_start = crate::ui::document::parse_ranged(next_source).body_start;
    let new_fm_end = properties_header::frontmatter_end(next_source, new_body_start);

    let (rep_end, rep_with) = if old[old_fm_end..] == next_source[new_fm_end..] {
        (old_fm_end, &next_source[..new_fm_end])
    } else if old_fm_end == 0 && next_source.ends_with(old) {
        let prefix_len = next_source.len() - old.len();
        (0, &next_source[..prefix_len])
    } else {
        let (_, old_end, new_end) = crate::ui::editor::changed_bounds(old, next_source);
        (old_end, &next_source[..new_end])
    };

    let (sel_a, sel_b) = buffer.selection();
    let old_cursor = buffer.cursor();
    let old_anchor = if old_cursor == sel_a { sel_b } else { sel_a };
    let new_prefix_len = rep_with.len();
    let total_len = next_source.len();
    let shift = |pos: usize| -> usize {
        if pos < rep_end {
            new_body_start.min(total_len)
        } else {
            (pos - rep_end + new_prefix_len)
                .max(new_body_start)
                .min(total_len)
        }
    };
    let next_anchor = shift(old_anchor);
    let next_cursor = shift(old_cursor);
    buffer.replace_range_select(0..rep_end, rep_with, next_anchor..next_cursor);
    true
}

impl App {
    pub(super) fn sync_doc_props_editing(&mut self) {
        let snapshot = self.craft.props_edit.as_ref().map(|ed| {
            let (shown, _) = ed.field.buffer.display_text();
            let cursor = ed.field.buffer.display_cursor();
            let selection = (ed.field.buffer.has_selection()
                && ed.field.buffer.composition().is_none())
            .then(|| ed.field.buffer.selection());
            (
                ed.path.clone(),
                properties_header::EditingSnapshot {
                    target: ed.target.clone(),
                    text: shown.into_owned(),
                    cursor,
                    selection,
                },
            )
        });
        self.doc.set_props_editing(snapshot);
    }

    pub(super) fn click_property_chip_text(&mut self, chip_rect: Rect, x: f32, extend: bool) {
        if let Some(ed) = self.craft.props_edit.as_mut() {
            ed.click_property_chip_text(chip_rect, x, extend);
        }
        self.sync_doc_props_editing();
        self.focus = Focus::PropertyChip;
        self.invalidate_main();
    }

    pub(super) fn open_search_with_query(&mut self, query: &str) {
        self.open_search();
        if let Some(search) = self.overlays.search.as_mut() {
            search.query.set_text(query);
        }
        self.search_changed();
    }

    pub(super) fn properties_layout(&self) -> Option<properties_header::Layout> {
        if self.content() != MainContent::Document
            || crate::ui::editor_preferences::current().live_line_source
        {
            return None;
        }
        let path = self.active_file_path()?;
        let buffer = self.shell.active()?.buffer()?;
        let collapsed = self.doc.is_props_collapsed(&path);
        let editing_state = self
            .craft
            .props_edit
            .as_ref()
            .filter(|ed| ed.path == path)
            .map(|ed| (&ed.target, ed.field.buffer.display_text().0));
        let editing = editing_state
            .as_ref()
            .map(|(target, shown)| (*target, shown.as_ref()));
        Some(properties_header::compute_layout(
            self.editor_area,
            self.shell.active_scroll(),
            buffer.text(),
            self.doc.body_start(),
            false,
            collapsed,
            editing,
        ))
    }

    pub(super) fn update_properties_hover(&mut self, x: f32, y: f32) -> bool {
        let next = if self.content() == MainContent::Document && self.editor_area.contains(x, y) {
            self.properties_layout()
                .and_then(|lay| lay.hit(x, y).cloned())
        } else {
            None
        };
        self.doc.set_props_hover(next)
    }

    pub(super) fn handle_properties_click(&mut self, x: f32, y: f32) -> bool {
        let Some(lay) = self.properties_layout() else {
            return false;
        };
        let Some(hit) = lay.hit(x, y).cloned() else {
            return false;
        };
        let Some(path) = self.active_file_path() else {
            return false;
        };
        match hit {
            Hit::InitFrontmatter => {
                let today = chrono::Local::now().format("%Y-%m-%d").to_string();
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    let body_start = crate::ui::document::parse_ranged(buffer.text()).body_start;
                    let next =
                        properties_header::ensure_frontmatter(buffer.text(), body_start, &today);
                    let _ = apply_frontmatter_edit(buffer, &next);
                    self.doc.set_props_collapsed(&path, false);
                    self.after_doc_edit(true);
                }
                true
            }
            Hit::ToggleCollapse => {
                let next = !self.doc.is_props_collapsed(&path);
                self.doc.set_props_collapsed(&path, next);
                self.invalidate_main();
                true
            }
            Hit::AddPropertyMenu => {
                let items = vec![
                    MenuItem::new(
                        mochi_i18n::text("ui.properties.key.tags"),
                        MenuAction::PropertyPresetAdd("tags".into()),
                    )
                    .icon(Icon::HASH),
                    MenuItem::new(
                        mochi_i18n::text("ui.properties.key.aliases"),
                        MenuAction::PropertyPresetAdd("aliases".into()),
                    )
                    .icon(Icon::LINK2),
                    MenuItem::new(
                        mochi_i18n::text("ui.properties.key.status"),
                        MenuAction::PropertySetStatus("status".into(), "待复习".into()),
                    )
                    .icon(Icon::SPARKLES),
                    MenuItem::new(
                        mochi_i18n::text("ui.properties.key.date"),
                        MenuAction::PropertyPresetAdd("date".into()),
                    )
                    .icon(Icon::CALENDAR),
                    MenuItem::new("自定义属性 (键:值)", MenuAction::PropertyCustomNew)
                        .icon(Icon::PLUS)
                        .separated(),
                ];
                self.overlays.menu =
                    Some(Menu::open_at(items, x, y + 6.0, self.renderer.viewport()));
                true
            }
            Hit::Edit(target) => {
                // 点击已激活的输入框时定位光标
                if let Some(active_rect) = lay.active_input_rect {
                    if self
                        .craft
                        .props_edit
                        .as_ref()
                        .is_some_and(|ed| ed.path == path && ed.target == target)
                    {
                        self.click_property_chip_text(active_rect, x, shift_down());
                        return true;
                    }
                }
                // 状态胶囊单击弹出常用状态快捷选项 + 自定义输入
                if let EditTarget::Scalar { ref key } = target {
                    if PropKind::classify(key) == PropKind::Status {
                        let current = self
                            .shell
                            .active()
                            .and_then(|t| t.buffer())
                            .and_then(|b| {
                                properties_header::parse_frontmatter(
                                    b.text(),
                                    self.doc.body_start(),
                                )
                                .into_iter()
                                .find(|p| p.key == *key)
                                .and_then(|p| p.values.into_iter().next())
                            })
                            .unwrap_or_default();
                        let mut items: Vec<MenuItem<MenuAction>> =
                            ["待复习", "进行中", "已完成", "草稿"]
                                .into_iter()
                                .map(|status| {
                                    MenuItem::new(
                                        status,
                                        MenuAction::PropertySetStatus(
                                            key.clone(),
                                            status.to_owned(),
                                        ),
                                    )
                                    .checked(current == status)
                                })
                                .collect();
                        items.push(
                            MenuItem::new(
                                "自定义状态…",
                                MenuAction::PropertyBeginEdit(target.clone()),
                            )
                            .icon(Icon::PENCIL_LINE)
                            .separated(),
                        );
                        self.overlays.menu =
                            Some(Menu::open_at(items, x, y + 6.0, self.renderer.viewport()));
                        return true;
                    }
                }
                self.begin_property_chip_edit(target);
                true
            }
            Hit::RemoveListItem { key, index } => {
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    let body_start = crate::ui::document::parse_ranged(buffer.text()).body_start;
                    let next =
                        properties_header::remove_list_item(buffer.text(), body_start, &key, index);
                    if apply_frontmatter_edit(buffer, &next) {
                        self.after_doc_edit(true);
                    }
                }
                true
            }
            Hit::RemoveProperty { key } => {
                if let Some(buffer) = self.shell.active_buffer_mut() {
                    let body_start = crate::ui::document::parse_ranged(buffer.text()).body_start;
                    let next = properties_header::remove_property(buffer.text(), body_start, &key);
                    if apply_frontmatter_edit(buffer, &next) {
                        self.after_doc_edit(true);
                    }
                }
                true
            }
            Hit::StructuredSearch { query } => {
                self.open_search_with_query(&query);
                true
            }
        }
    }

    pub(super) fn begin_property_chip_edit(&mut self, target: EditTarget) {
        let Some(path) = self.active_file_path() else {
            return;
        };
        let initial = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| {
                let body_start = crate::ui::document::parse_ranged(b.text()).body_start;
                let props = properties_header::parse_frontmatter(b.text(), body_start);
                match &target {
                    EditTarget::Scalar { key } => props
                        .into_iter()
                        .find(|p| p.key == *key)
                        .map(|p| {
                            if p.values.len() > 1 {
                                p.values.join(", ")
                            } else {
                                p.values.into_iter().next().unwrap_or_default()
                            }
                        })
                        .unwrap_or_default(),
                    EditTarget::ListItem { key, index } => props
                        .into_iter()
                        .find(|p| p.key == *key)
                        .and_then(|p| p.values.get(*index).cloned())
                        .unwrap_or_default(),
                    EditTarget::NewListItem { .. } | EditTarget::NewProperty => String::new(),
                }
            })
            .unwrap_or_default();
        let mut field = TextField::new("");
        field.style = TextStyle::Tiny;
        field.set_text(&initial);
        field.buffer.select_all();
        self.craft.props_edit = Some(PropsInlineEdit {
            path: path.clone(),
            target,
            field,
        });
        self.doc.set_props_collapsed(&path, false);
        self.sync_doc_props_editing();
        self.focus = Focus::PropertyChip;
        self.invalidate_main();
    }

    pub(super) fn commit_property_chip(&mut self) -> bool {
        let Some(edit) = self.craft.props_edit.take() else {
            return true;
        };
        self.sync_doc_props_editing();
        if self.focus == Focus::PropertyChip {
            self.focus = Focus::Main;
        }
        if self.active_file_path().as_ref() != Some(&edit.path) {
            return true;
        }
        let val = edit.field.buffer.display_text().0.trim().to_owned();
        if let Some(buffer) = self.shell.active_buffer_mut() {
            let current = buffer.text();
            let body_start = crate::ui::document::parse_ranged(current).body_start;
            let updated = match edit.target {
                EditTarget::Scalar { key } => {
                    if val.is_empty() {
                        Some(properties_header::remove_property(
                            current, body_start, &key,
                        ))
                    } else {
                        Some(properties_header::set_scalar(
                            current, body_start, &key, &val,
                        ))
                    }
                }
                EditTarget::ListItem { key, index } => Some(properties_header::update_list_item(
                    current, body_start, &key, index, &val,
                )),
                EditTarget::NewListItem { key } => (!val.is_empty())
                    .then(|| properties_header::add_list_item(current, body_start, &key, &val)),
                EditTarget::NewProperty => {
                    if let Some((k, v)) = val.split_once([':', '：']) {
                        let k = k.trim();
                        let v = v.trim();
                        (!k.is_empty()).then(|| {
                            if PropKind::classify(k).is_list() && !v.is_empty() {
                                properties_header::add_list_item(current, body_start, k, v)
                            } else {
                                properties_header::set_scalar(current, body_start, k, v)
                            }
                        })
                    } else if !val.is_empty() {
                        Some(properties_header::set_scalar(current, body_start, &val, ""))
                    } else {
                        None
                    }
                }
            };
            if let Some(next) = updated {
                if apply_frontmatter_edit(buffer, &next) {
                    self.after_doc_edit(true);
                    return true;
                }
            }
        }
        self.invalidate_main();
        true
    }

    pub(super) fn cancel_property_chip(&mut self) {
        self.craft.props_edit = None;
        self.sync_doc_props_editing();
        if self.focus == Focus::PropertyChip {
            self.focus = Focus::Main;
        }
        self.invalidate_main();
    }

    pub(super) fn on_property_chip_char(&mut self, ch: char) -> bool {
        let changed = self
            .craft
            .props_edit
            .as_mut()
            .is_some_and(|ed| ed.field.char(ch));
        if changed {
            self.sync_doc_props_editing();
            self.invalidate_main();
        }
        changed
    }

    pub(super) fn on_property_chip_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        let Some(ed) = self.craft.props_edit.as_mut() else {
            self.focus = Focus::Main;
            return false;
        };
        if ctrl && (key == 0x5a || key == 0x59) {
            let changed = if key == 0x59 || shift {
                ed.field.buffer.redo()
            } else {
                ed.field.buffer.undo()
            };
            if changed {
                self.sync_doc_props_editing();
                self.invalidate_main();
            }
            return true;
        }
        match ed.field.key(key, shift, ctrl) {
            FieldKey::Submit => self.commit_property_chip(),
            FieldKey::Cancel => {
                self.cancel_property_chip();
                true
            }
            FieldKey::Edited => {
                self.sync_doc_props_editing();
                self.invalidate_main();
                true
            }
            FieldKey::Ignored => false,
        }
    }

    pub(super) fn apply_property_preset_action(&mut self, key: &str, preset_val: Option<&str>) {
        let Some(path) = self.active_file_path() else {
            return;
        };
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        if let Some(buffer) = self.shell.active_buffer_mut() {
            let mut text = buffer.text().to_owned();
            let mut body_start = crate::ui::document::parse_ranged(&text).body_start;
            if body_start == 0 {
                text = properties_header::ensure_frontmatter(&text, 0, &today);
                body_start = crate::ui::document::parse_ranged(&text).body_start;
            }
            let kind = PropKind::classify(key);
            if let Some(val) = preset_val {
                let next = properties_header::set_scalar(&text, body_start, key, val);
                let _ = apply_frontmatter_edit(buffer, &next);
                self.doc.set_props_collapsed(&path, false);
                self.after_doc_edit(true);
                return;
            }
            if kind == PropKind::Date {
                let next = properties_header::set_scalar(&text, body_start, key, &today);
                let _ = apply_frontmatter_edit(buffer, &next);
                self.doc.set_props_collapsed(&path, false);
                self.after_doc_edit(true);
                self.begin_property_chip_edit(EditTarget::Scalar {
                    key: key.to_owned(),
                });
                return;
            }
            if apply_frontmatter_edit(buffer, &text) {
                self.after_doc_edit(true);
            }
        }
        self.doc.set_props_collapsed(&path, false);
        let target = if PropKind::classify(key).is_list() {
            EditTarget::NewListItem {
                key: key.to_owned(),
            }
        } else {
            EditTarget::Scalar {
                key: key.to_owned(),
            }
        };
        self.begin_property_chip_edit(target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_frontmatter_edit_preserves_body_selection_and_undo() {
        let initial = "---\ntags: [rust]\n---\n\nHello world body";
        let mut buffer = TextBuffer::new(initial);
        let world_start = initial.find("world").unwrap();
        let world_end = world_start + "world".len();
        buffer.set_cursor(world_start, false);
        buffer.set_cursor(world_end, true);
        assert_eq!(buffer.selected_text(), "world");

        let body_start = crate::ui::document::parse_ranged(buffer.text()).body_start;
        let next = properties_header::add_list_item(buffer.text(), body_start, "tags", "mochi");
        assert!(apply_frontmatter_edit(&mut buffer, &next));
        assert_eq!(buffer.selected_text(), "world");

        buffer.undo();
        assert_eq!(buffer.text(), initial);
        assert_eq!(buffer.selected_text(), "world");
    }

    #[test]
    fn apply_frontmatter_edit_init_and_remove_keep_body_cursor() {
        let raw = "# Title\nParagraph here";
        let mut buffer = TextBuffer::new(raw);
        let here_pos = raw.find("here").unwrap();
        buffer.set_cursor(here_pos, false);

        let with_fm = properties_header::ensure_frontmatter(buffer.text(), 0, "2026-11-17");
        assert!(apply_frontmatter_edit(&mut buffer, &with_fm));
        assert_eq!(&buffer.text()[buffer.cursor()..], "here");

        let bs = crate::ui::document::parse_ranged(buffer.text()).body_start;
        let step1 = properties_header::remove_property(buffer.text(), bs, "tags");
        assert!(apply_frontmatter_edit(&mut buffer, &step1));
        let bs = crate::ui::document::parse_ranged(buffer.text()).body_start;
        let step2 = properties_header::remove_property(buffer.text(), bs, "状态");
        assert!(apply_frontmatter_edit(&mut buffer, &step2));
        let bs = crate::ui::document::parse_ranged(buffer.text()).body_start;
        let step3 = properties_header::remove_property(buffer.text(), bs, "日期");
        assert!(apply_frontmatter_edit(&mut buffer, &step3));
        assert_eq!(&buffer.text()[buffer.cursor()..], "here");
    }
}

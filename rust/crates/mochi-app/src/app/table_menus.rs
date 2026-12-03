//! 指针所在 Markdown 表格的行列与对齐编辑菜单。
use super::*;

impl App {
    pub(super) fn table_context_menu_items(at: usize) -> Vec<MenuItem<MenuAction>> {
        vec![
            MenuItem::new(
                mochi_i18n::text("app.table.menu.paste"),
                MenuAction::EditorPaste,
            )
            .icon(Icon::CLIPBOARD_PASTE)
            .shortcut("Ctrl+V"),
            MenuItem::new(
                mochi_i18n::text("app.table.menu.paste_plain"),
                MenuAction::EditorPastePlain,
            )
            .icon(Icon::CLIPBOARD_TYPE)
            .shortcut("Ctrl+Shift+V"),
            MenuItem::new(
                mochi_i18n::text("app.table.menu.blank_row_above"),
                MenuAction::TableBlankRow(at, false),
            )
            .icon(Icon::ARROW_UP)
            .separated(),
            MenuItem::new(
                mochi_i18n::text("app.table.menu.blank_row_below"),
                MenuAction::TableBlankRow(at, true),
            )
            .icon(Icon::ARROW_DOWN),
            Self::table_submenu_item(
                mochi_i18n::text("app.table.menu.rows"),
                MenuAction::TableRowsMenu(at),
                Icon::ROWS,
            )
            .separated(),
            Self::table_submenu_item(
                mochi_i18n::text("app.table.menu.columns"),
                MenuAction::TableColumnsMenu(at),
                Icon::COLUMNS,
            ),
            Self::table_submenu_item(
                mochi_i18n::text("app.table.menu.paragraph"),
                MenuAction::TableParagraphMenu(at),
                Icon::PLUS,
            ),
            Self::table_borders_menu_item(at).separated(),
            Self::table_action_item(at, table_edit::Action::DeleteTable, Icon::TRASH2)
                .danger()
                .separated(),
        ]
    }

    pub(super) fn table_borders_menu_item(at: usize) -> MenuItem<MenuAction> {
        MenuItem::new(
            mochi_i18n::text("app.table.menu.borders"),
            MenuAction::TableBorders(at),
        )
        .icon(Icon::LAYOUT_GRID)
    }

    fn table_submenu_item(
        label: &'static str,
        action: MenuAction,
        icon: Icon,
    ) -> MenuItem<MenuAction> {
        let mut item = MenuItem::new(label, action).icon(icon);
        // `Menu::open` estimates the width before paint, so reserve space for
        // the chevron as soon as the menu items are built.
        item.has_submenu = true;
        item
    }

    fn table_action_item(
        at: usize,
        action: table_edit::Action,
        icon: Icon,
    ) -> MenuItem<MenuAction> {
        let label = table_edit::ACTIONS
            .iter()
            .find_map(|(label, candidate)| (*candidate == action).then_some(*label))
            .expect("table edit action must have a menu label");
        let item = MenuItem::new(mochi_i18n::text(label), MenuAction::Table(at, action)).icon(icon);
        match action {
            table_edit::Action::DeleteRow | table_edit::Action::DeleteColumn => item.danger(),
            _ => item,
        }
    }

    fn table_row_menu_items(at: usize) -> Vec<MenuItem<MenuAction>> {
        [
            (table_edit::Action::RowBefore, Icon::ARROW_UP),
            (table_edit::Action::RowAfter, Icon::ARROW_DOWN),
            (table_edit::Action::DeleteRow, Icon::TRASH2),
        ]
        .into_iter()
        .map(|(action, icon)| Self::table_action_item(at, action, icon))
        .collect()
    }

    fn table_column_menu_items(at: usize) -> Vec<MenuItem<MenuAction>> {
        [
            (table_edit::Action::ColumnBefore, Icon::ARROW_LEFT),
            (table_edit::Action::ColumnAfter, Icon::ARROW_RIGHT),
            (table_edit::Action::DeleteColumn, Icon::TRASH2),
        ]
        .into_iter()
        .map(|(action, icon)| Self::table_action_item(at, action, icon))
        .collect()
    }

    fn table_paragraph_menu_items(at: usize) -> Vec<MenuItem<MenuAction>> {
        [
            (table_edit::Action::ParagraphBefore, Icon::ARROW_UP),
            (table_edit::Action::ParagraphAfter, Icon::ARROW_DOWN),
        ]
        .into_iter()
        .map(|(action, icon)| Self::table_action_item(at, action, icon))
        .collect()
    }

    pub(super) fn insert_blank_table_row(&mut self, at: usize, below: bool) {
        if !self.commit_table_cell() {
            return;
        }
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        let Some(cell) = table_edit::insert_row(buffer, at, below) else {
            return;
        };
        self.after_doc_edit(true);
        self.focus = Focus::Main;
        self.pending_table_cell = Some(cell);
        self.invalidate_main();
    }

    /// 新行排版完成后把光标放进对应单元格。
    pub(super) fn begin_pending_table_cell(&mut self) {
        let Some(offset) = self.pending_table_cell.take() else {
            return;
        };
        let Some(text) = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| b.text().to_owned())
        else {
            return;
        };
        let cell = self
            .doc
            .table_cells(self.editor_area, &text, self.shell.active_scroll())
            .into_iter()
            .find(|cell| cell.range.start <= offset && offset <= cell.range.end);
        if let Some(cell) = cell {
            let x = cell.rect.left + 12.0;
            self.begin_table_cell(cell, x);
            self.invalidate_main();
        }
    }

    pub(super) fn open_table_rows_menu(&mut self, at: usize) {
        self.open_menu_submenu(Self::table_row_menu_items(at));
    }

    pub(super) fn open_table_columns_menu(&mut self, at: usize) {
        self.open_menu_submenu(Self::table_column_menu_items(at));
    }

    pub(super) fn open_table_paragraph_menu(&mut self, at: usize) {
        self.open_menu_submenu(Self::table_paragraph_menu_items(at));
    }

    pub(super) fn open_table_borders_popup(&mut self, at: usize) {
        if !self.commit_table_cell() {
            return;
        }
        let Some(path) = self.active_file_path() else {
            return;
        };
        let Some((table_start, borders)) =
            self.shell.active().and_then(|t| t.buffer()).and_then(|b| {
                let parsed = crate::ui::document::parse_ranged(b.text());
                let block = parsed.blocks.iter().find(|blk| {
                    blk.start <= at
                        && at <= blk.end
                        && matches!(blk.block, crate::ui::document::Block::Table { .. })
                })?;
                let (_, meta) = mochi_core::table_style::metadata_before(b.text(), block.start);
                Some((block.start, meta.borders))
            })
        else {
            return;
        };
        self.overlays.menu = None;
        self.overlays.table_picker = None;
        self.overlays.table_borders_popup = Some(
            crate::ui::table_borders_popup::TableBordersPopup::open(path, table_start, borders),
        );
        self.invalidate_main();
    }

    pub(super) fn apply_table_borders_popup(&mut self) {
        let Some(popup) = self.overlays.table_borders_popup.take() else {
            return;
        };
        if self.active_file_path().as_deref() != Some(popup.path.as_path()) {
            self.invalidate_main();
            return;
        }
        let changed = self.shell.active_buffer_mut().is_some_and(|buffer| {
            table_edit::update_borders(buffer, popup.table_start, popup.borders)
        });
        if changed {
            self.after_doc_edit(true);
        } else {
            self.invalidate_main();
        }
    }

    pub(super) fn on_table_borders_down(&mut self, x: f32, y: f32) -> bool {
        use crate::ui::table_borders_popup::Hit;
        let viewport = self.renderer.viewport();
        let Some(hit) = self
            .overlays
            .table_borders_popup
            .as_ref()
            .map(|popup| popup.hit(viewport, x, y))
        else {
            return false;
        };
        match hit {
            Hit::Outside | Hit::Close | Hit::Cancel => {
                self.overlays.table_borders_popup = None;
                self.invalidate_main();
            }
            Hit::Preset(preset) => {
                if let Some(popup) = self.overlays.table_borders_popup.as_mut() {
                    popup.borders = preset.borders();
                }
                self.invalidate_main();
            }
            Hit::Edge(edge) => {
                if let Some(popup) = self.overlays.table_borders_popup.as_mut() {
                    edge.toggle(&mut popup.borders);
                }
                self.invalidate_main();
            }
            Hit::Reset => {
                if let Some(popup) = self.overlays.table_borders_popup.as_mut() {
                    popup.borders = mochi_core::table_style::TableBorders::all();
                }
                self.invalidate_main();
            }
            Hit::Apply => self.apply_table_borders_popup(),
            Hit::Inside => {}
        }
        true
    }

    pub(super) fn on_table_borders_move(&mut self, x: f32, y: f32) -> bool {
        let viewport = self.renderer.viewport();
        let Some(popup) = self.overlays.table_borders_popup.as_mut() else {
            return false;
        };
        popup.set_hover(viewport, x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_table_menu_keeps_every_legacy_action_bound_to_the_clicked_cell() {
        let at = 137;
        let root = App::table_context_menu_items(at);

        assert_eq!(root.len(), 9);
        assert_eq!(root[0].action, MenuAction::EditorPaste);
        assert_eq!(root[0].shortcut.as_deref(), Some("Ctrl+V"));
        assert!(root[0].icon.is_some());
        assert_eq!(root[1].action, MenuAction::EditorPastePlain);
        assert_eq!(root[1].shortcut.as_deref(), Some("Ctrl+Shift+V"));
        assert!(root[1].icon.is_some());
        assert!(root[2].separator_before);
        assert_eq!(root[2].action, MenuAction::TableBlankRow(at, false));
        assert_eq!(root[3].action, MenuAction::TableBlankRow(at, true));
        // The grouped submenus, borders dialog, and delete follow the two direct row inserts.
        let root = &root[2..];
        assert!(root[2..5].iter().all(|item| item.has_submenu));
        assert!(root[2].separator_before);
        assert_eq!(root[2].action, MenuAction::TableRowsMenu(at));
        assert_eq!(root[3].action, MenuAction::TableColumnsMenu(at));
        assert_eq!(root[4].action, MenuAction::TableParagraphMenu(at));
        assert!(root[5].separator_before);
        assert_eq!(root[5].action, MenuAction::TableBorders(at));
        assert!(root[6].separator_before && root[6].danger);

        let groups = App::table_row_menu_items(at)
            .into_iter()
            .chain(App::table_column_menu_items(at))
            .chain(App::table_paragraph_menu_items(at));
        let mut actual = groups
            .map(|item| match item.action {
                MenuAction::Table(target, action) => {
                    assert_eq!(target, at);
                    action
                }
                other => panic!("unexpected grouped table action: {other:?}"),
            })
            .collect::<Vec<_>>();
        match &root[6].action {
            MenuAction::Table(target, action) => {
                assert_eq!(*target, at);
                actual.push(*action);
            }
            other => panic!("unexpected table delete action: {other:?}"),
        }
        let expected = table_edit::ACTIONS
            .iter()
            .map(|(_, action)| *action)
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }

    #[test]
    fn table_group_actions_are_recognized_as_submenus_before_layout() {
        for action in [
            MenuAction::TableRowsMenu(1),
            MenuAction::TableColumnsMenu(1),
            MenuAction::TableParagraphMenu(1),
        ] {
            assert!(App::menu_action_opens_submenu(&action));
        }
    }
}

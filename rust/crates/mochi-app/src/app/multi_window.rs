//! 多独立窗体创建、动态标题同步、文件区标签跨窗移入/拖拽脱离与快速切窗调度。
use super::*;
use crate::platform::deep_link::WindowTabTransfer;

const TEAR_OFF_OUTSIDE_PX: i32 = 36;

impl App {
    pub(super) fn computed_window_title(&self) -> String {
        let app_name = mochi_i18n::text("common.app.name");
        let active_label = if self.state.view == WorkspaceView::MochiAi {
            Some(mochi_i18n::text("app.tab.ai_assistant").to_owned())
        } else {
            self.shell
                .active()
                .map(|tab| tab.display_title())
                .filter(|title| !title.trim().is_empty())
        };
        let workspace_name = self
            .shell
            .workspace()
            .map(|ws| ws.name.trim())
            .filter(|name| !name.is_empty());
        match (active_label, workspace_name) {
            (Some(tab), Some(ws)) => format!("{tab} — {ws} · {app_name}"),
            (Some(tab), None) => format!("{tab} · {app_name}"),
            (None, Some(ws)) => format!("{ws} · {app_name}"),
            (None, None) => app_name.to_owned(),
        }
    }

    pub(super) fn sync_native_window_title(&mut self) {
        if self.hwnd_raw == 0 {
            return;
        }
        let next = self.computed_window_title();
        if self.last_window_title == next {
            return;
        }
        self.last_window_title = next.clone();
        // SAFETY: `self.hwnd_raw` 在窗口生命周期内有效，`HSTRING` 提供以 NUL 结尾的 UTF-16 缓冲区。
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowTextW(
                HWND(self.hwnd_raw as *mut _),
                &windows::core::HSTRING::from(next),
            );
        }
    }

    /// 跨窗体迁移或在新窗打开前确保目标路径已安全落盘；若保存冲突则弹出冲突提示并中止。
    fn prepare_tab_index_for_transfer(
        &mut self,
        index: usize,
    ) -> Option<(u64, Option<PathBuf>, bool)> {
        let tab = self.shell.tabs().get(index)?;
        let tab_id = tab.id;
        let is_dirty = tab.dirty();
        let initial_path = tab.path().map(Path::to_path_buf);
        if is_dirty {
            if !self.shell.save_tab(index) {
                if let Some(path) = initial_path {
                    if self.shell.has_disk_conflict(&path) {
                        self.show_save_conflict(path);
                        self.invalidate_main();
                        self.sync_state();
                        return None;
                    }
                }
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::text("app.window.save_before_new_window"),
                );
                return None;
            }
            self.sync_document_format_changes();
        }
        let updated = self
            .shell
            .tab_index_by_id(tab_id)
            .and_then(|i| self.shell.tabs().get(i))?;
        let path = updated.path().map(Path::to_path_buf);
        let ai = path.is_none() && self.state.view == WorkspaceView::MochiAi;
        if path.is_none() && !ai {
            return None;
        }
        Some((tab_id, path, ai))
    }

    fn close_transferred_tab_by_id(&mut self, tab_id: u64) {
        if tab_id == split::AI_TAB {
            if self.workspace_panes_visible() {
                let panes_with_ai: Vec<_> = self
                    .split
                    .layout
                    .panes()
                    .iter()
                    .filter(|p| p.tabs().contains(&split::AI_TAB))
                    .map(|p| p.id())
                    .collect();
                for pane in panes_with_ai {
                    let _ = self.close_workspace_tab(pane, split::AI_TAB);
                }
            } else if self.state.view == WorkspaceView::MochiAi {
                self.state.view = WorkspaceView::Editor;
                self.sync_state();
                self.invalidate_main();
            }
            return;
        }
        let Some(index) = self.shell.tab_index_by_id(tab_id) else {
            return;
        };
        if self.shell.tabs()[index].pinned {
            return;
        }
        if self.workspace_panes_visible() {
            let panes = self.split.layout.panes();
            let holder = panes
                .iter()
                .find(|p| p.id() == self.split.layout.focused_pane && p.tabs().contains(&tab_id))
                .or_else(|| panes.iter().find(|p| p.tabs().contains(&tab_id)))
                .map(|p| p.id());
            if let Some(pane) = holder {
                let _ = self.close_workspace_tab(pane, tab_id);
                return;
            }
        }
        if self.close_tab_with_conflict_ui(index) {
            self.sync_state();
            self.invalidate_main();
        }
    }

    pub(super) fn open_new_window(&mut self, document: Option<&Path>, ai: bool) {
        let _ = self.open_new_window_at(document, ai, None);
    }

    pub(super) fn open_new_window_at(
        &mut self,
        document: Option<&Path>,
        ai: bool,
        window_pos: Option<(i32, i32)>,
    ) -> bool {
        let mut resolved_doc = document.map(Path::to_path_buf);
        if let Some(path) = resolved_doc.as_deref() {
            if let Some(idx) = self.shell.tabs().iter().position(|t| {
                t.path()
                    .is_some_and(|open| mochi_core::paths::paths_equal(open, path))
            }) {
                let Some((_, updated_path, _)) = self.prepare_tab_index_for_transfer(idx) else {
                    return false;
                };
                resolved_doc = updated_path;
            }
        }
        let pos = window_pos.or_else(|| platform::deep_link::cascaded_window_origin(self.hwnd_raw));
        match crate::window_launch::spawn_at(
            self.shell.workspace().map(|w| w.root.as_path()),
            resolved_doc.as_deref(),
            ai,
            pos,
        ) {
            Ok(()) => {
                self.show_global_notice_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::text("app.window.new_window_opened"),
                );
                true
            }
            Err(error) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "app.window.new_window_open_failed",
                        &[("error", error.to_string())],
                    ),
                );
                false
            }
        }
    }

    pub(super) fn active_tab_index_for_window_move(&self) -> Option<usize> {
        let index = self.shell.active_tab()?;
        let tab = self.shell.tabs().get(index)?;
        (tab.path().is_some() || self.state.view == WorkspaceView::MochiAi).then_some(index)
    }

    pub(super) fn move_tab_to_new_window(&mut self, index: usize) {
        let Some((tab_id, path, ai)) = self.prepare_tab_index_for_transfer(index) else {
            return;
        };
        if self.open_new_window_at(path.as_deref(), ai, None) {
            self.close_transferred_tab_by_id(tab_id);
        }
    }

    pub(super) fn move_active_tab_to_new_window(&mut self) {
        if let Some(index) = self.active_tab_index_for_window_move() {
            self.move_tab_to_new_window(index);
        } else if self.state.view == WorkspaceView::MochiAi
            && self.open_new_window_at(None, true, None)
        {
            self.close_transferred_tab_by_id(split::AI_TAB);
        }
    }

    pub(super) fn move_tab_to_existing_window(&mut self, index: usize, target_hwnd: isize) {
        if target_hwnd == 0 || target_hwnd == self.hwnd_raw {
            return;
        }
        let Some((tab_id, path, ai)) = self.prepare_tab_index_for_transfer(index) else {
            return;
        };
        let transfer = WindowTabTransfer { path, ai };
        if platform::deep_link::send_tab_to_window(target_hwnd, &transfer) {
            self.close_transferred_tab_by_id(tab_id);
        } else {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("app.window.transfer_failed"),
            );
        }
    }

    pub(super) fn move_tab_id_to_existing_window(&mut self, tab_id: u64, target_hwnd: isize) {
        if target_hwnd == 0 || target_hwnd == self.hwnd_raw {
            return;
        }
        if tab_id == split::AI_TAB {
            let transfer = WindowTabTransfer {
                path: None,
                ai: true,
            };
            if platform::deep_link::send_tab_to_window(target_hwnd, &transfer) {
                self.close_transferred_tab_by_id(split::AI_TAB);
            }
            return;
        }
        if let Some(index) = self.shell.tab_index_by_id(tab_id) {
            self.move_tab_to_existing_window(index, target_hwnd);
        }
    }

    pub(super) fn tear_off_tab_id_to_new_window(
        &mut self,
        tab_id: u64,
        window_pos: Option<(i32, i32)>,
    ) {
        if tab_id == split::AI_TAB {
            if self.open_new_window_at(None, true, window_pos) {
                self.close_transferred_tab_by_id(split::AI_TAB);
            }
            return;
        }
        let Some(index) = self.shell.tab_index_by_id(tab_id) else {
            return;
        };
        let Some((resolved_id, path, ai)) = self.prepare_tab_index_for_transfer(index) else {
            return;
        };
        if self.open_new_window_at(path.as_deref(), ai, window_pos) {
            self.close_transferred_tab_by_id(resolved_id);
        }
    }

    /// 拖拽文件区标签页松手时：若落在另一个墨池窗口内则直接移入该窗口；若拖出当前窗外则脱离为新独立窗体。
    pub(super) fn try_drop_dragged_tab_across_windows(
        &mut self,
        tab_id: u64,
        x_dip: f32,
        y_dip: f32,
    ) -> bool {
        let Some(((sx, sy), outside_px)) =
            platform::deep_link::client_dips_to_screen_and_outside_px(self.hwnd_raw, x_dip, y_dip)
        else {
            return false;
        };
        if let Some(target_hwnd) =
            platform::deep_link::find_other_mochi_window_at_point(sx, sy, self.hwnd_raw)
        {
            self.move_tab_id_to_existing_window(tab_id, target_hwnd);
            return true;
        }
        if outside_px >= TEAR_OFF_OUTSIDE_PX {
            self.tear_off_tab_id_to_new_window(tab_id, Some((sx - 120, sy - 18)));
            return true;
        }
        false
    }

    /// 接收来自其他墨池窗体转入的标签页并激活为常驻标签。
    pub fn receive_transferred_tab(&mut self, hwnd: HWND, transfer: WindowTabTransfer) {
        self.overlays.settings_overlay = None;
        self.overlays.menu = None;
        self.overlays.command = None;
        self.overlays.search = None;
        if transfer.ai && self.has_mochi_ai() {
            self.state.view = WorkspaceView::MochiAi;
            self.focus = Focus::AiInput;
            self.sync_state();
            self.invalidate_main();
            return;
        }
        if let Some(path) = transfer.path {
            self.state.view = WorkspaceView::Editor;
            self.focus = Focus::Main;
            if self.shell.is_workspace_path(&path) {
                self.open_file_from_ui(&path);
            } else {
                self.open_external_files_in_tabs(hwnd, std::slice::from_ref(&path));
                let _ = self.shell.promote_active_tab();
                self.persist_workspace_layout();
            }
            self.sync_state();
            self.invalidate_main();
        }
    }

    pub(super) fn switch_to_mochi_window(&mut self, target_hwnd: isize) {
        if target_hwnd == 0 || target_hwnd == self.hwnd_raw {
            return;
        }
        if !platform::deep_link::activate_mochi_window(target_hwnd) {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::text("app.window.switch_failed"),
            );
        }
    }

    pub(super) fn move_tab_to_window_submenu_items(
        &self,
        tab_index: usize,
    ) -> Vec<MenuItem<MenuAction>> {
        let mut items: Vec<MenuItem<MenuAction>> =
            platform::deep_link::enumerate_mochi_windows(self.hwnd_raw)
                .into_iter()
                .filter(|w| !w.is_current)
                .map(|w| {
                    MenuItem::new(w.label, MenuAction::MoveTabToWindow(tab_index, w.hwnd))
                        .icon(Icon::APP_WINDOW)
                })
                .collect();
        let has_peers = !items.is_empty();
        let mut new_win = MenuItem::new(
            mochi_i18n::text("app.menu.move_to_new_window_create"),
            MenuAction::MoveTabToNewWindow(tab_index),
        )
        .icon(Icon::PLUS);
        if has_peers {
            new_win = new_win.separated();
        }
        items.push(new_win);
        items
    }

    pub(super) fn move_active_tab_to_window_submenu_items(&self) -> Vec<MenuItem<MenuAction>> {
        if let Some(index) = self.active_tab_index_for_window_move() {
            return self.move_tab_to_window_submenu_items(index);
        }
        vec![MenuItem::new(
            mochi_i18n::text("app.menu.move_to_new_window_create"),
            MenuAction::MoveActiveTabToNewWindow,
        )
        .icon(Icon::PLUS)
        .disabled(self.state.view != WorkspaceView::MochiAi)]
    }

    pub(super) fn switch_window_submenu_items(&self) -> Vec<MenuItem<MenuAction>> {
        let windows = platform::deep_link::enumerate_mochi_windows(self.hwnd_raw);
        let mut items: Vec<MenuItem<MenuAction>> = windows
            .into_iter()
            .map(|w| {
                MenuItem::new(w.label, MenuAction::ActivateWindow(w.hwnd))
                    .checked(w.is_current)
                    .icon(Icon::APP_WINDOW)
            })
            .collect();
        let has_windows = !items.is_empty();
        let mut create = MenuItem::new(
            mochi_i18n::text("app.window.new_independent_window"),
            MenuAction::NewWindow(None, false),
        )
        .icon(Icon::PLUS)
        .shortcut("Ctrl+Shift+N");
        if has_windows {
            create = create.separated();
        }
        items.push(create);
        items
    }

    pub(super) fn title_bar_new_window_menu_items(&self) -> Vec<MenuItem<MenuAction>> {
        let can_move_active = self.active_tab_index_for_window_move().is_some()
            || self.state.view == WorkspaceView::MochiAi;
        let mut items = vec![
            MenuItem::new(
                mochi_i18n::text("app.window.new_independent_window"),
                MenuAction::NewWindow(None, false),
            )
            .icon(Icon::PLUS)
            .shortcut("Ctrl+Shift+N"),
            MenuItem::new(
                mochi_i18n::text("app.window.move_active_tab_to_new_window"),
                MenuAction::MoveActiveTabToNewWindow,
            )
            .icon(Icon::EXTERNAL_LINK)
            .disabled(!can_move_active),
        ];
        let windows = platform::deep_link::enumerate_mochi_windows(self.hwnd_raw);
        for (idx, w) in windows.into_iter().enumerate() {
            let mut item = MenuItem::new(w.label, MenuAction::ActivateWindow(w.hwnd))
                .checked(w.is_current)
                .icon(Icon::APP_WINDOW);
            if idx == 0 {
                item = item.separated();
            }
            items.push(item);
        }
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.menu.hide"),
                MenuAction::HideTitleBarEntry("navigation.titleBar.newWindow"),
            )
            .separated(),
        );
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computed_window_title_and_transfer_receiver_promote_tab_and_expose_window_menus() {
        let dir_dir = tempfile::tempdir().unwrap();
        let dir = dir_dir.path().to_path_buf();
        std::fs::create_dir_all(dir.join("知识库/英语")).unwrap();
        std::fs::create_dir_all(dir.join(".mochi")).unwrap();
        std::fs::write(dir.join(".mochi/libraries.json"), "[]").unwrap();
        let ws_note = dir.join("知识库/英语/长难句.md");
        std::fs::write(&ws_note, "# 长难句\n").unwrap();
        let ext_note_dir = tempfile::tempdir().unwrap();
        let ext_note = ext_note_dir.path().join("fixture.md");
        std::fs::write(&ext_note, "# 外部标签\n").unwrap();

        {
            let settings = crate::test_support::SettingsFixture::new();
            let mut app = App::with_settings(settings.service()).unwrap();
            app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
            app.open_workspace(HWND::default(), dir.clone(), false)
                .unwrap();
            assert!(app
                .computed_window_title()
                .contains(&app.shell.workspace().unwrap().name));

            app.receive_transferred_tab(
                HWND::default(),
                WindowTabTransfer {
                    path: Some(ws_note.clone()),
                    ai: false,
                },
            );
            assert_eq!(app.shell.active().unwrap().path(), Some(ws_note.as_path()));
            assert!(!app.shell.active().unwrap().is_preview());
            assert!(app.computed_window_title().contains("长难句"));

            // 跨窗转入的外部文件也自动转正为常驻标签页，不会被后续预览顶掉
            app.receive_transferred_tab(
                HWND::default(),
                WindowTabTransfer {
                    path: Some(ext_note.clone()),
                    ai: false,
                },
            );
            assert_eq!(app.shell.active().unwrap().path(), Some(ext_note.as_path()));
            assert!(!app.shell.active().unwrap().is_preview());

            let title_menu = app.title_bar_new_window_menu_items();
            assert!(title_menu
                .iter()
                .any(|item| matches!(item.action, MenuAction::NewWindow(None, false))));
            assert!(title_menu.iter().any(|item| matches!(
                item.action,
                MenuAction::MoveActiveTabToNewWindow
            ) && !item.disabled));

            let move_sub = app.move_tab_to_window_submenu_items(0);
            assert!(move_sub
                .iter()
                .any(|item| matches!(item.action, MenuAction::MoveTabToNewWindow(0))));
            let switch_sub = app.switch_window_submenu_items();
            assert!(switch_sub
                .iter()
                .any(|item| matches!(item.action, MenuAction::NewWindow(None, false))));
        }
    }
}

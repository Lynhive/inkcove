//! 维护文档未读状态，并更新文件树中的未读标记。
use super::*;
use mochi_core::document_unread::{key, Store};

impl App {
    pub(super) fn refresh_document_unread(&mut self) -> bool {
        let root = self.shell.workspace().map(|ws| ws.root.clone());
        let mut changed = false;
        if self.nav.unread_root != root {
            changed |= !self.nav.unread.is_empty();
            self.nav.unread = Default::default();
            self.nav.unread_root = root.clone();
            self.nav.unread_stamp = None;
        }
        let Some(root) = root else {
            return changed;
        };
        let store = Store::new(&root);
        let stamp = store.file_stamp();
        if stamp == self.nav.unread_stamp {
            if stamp.is_none() && !self.nav.unread.is_empty() {
                self.nav.unread = Default::default();
                return true;
            }
            return changed;
        }
        self.nav.unread_stamp = stamp;
        if stamp.is_none() {
            if !self.nav.unread.is_empty() {
                self.nav.unread = Default::default();
                return true;
            }
            return changed;
        }
        if let Ok(snapshot) = store.snapshot() {
            if self.nav.unread != snapshot {
                self.nav.unread = snapshot;
                changed = true;
            }
        }
        changed
    }

    pub(super) fn acknowledge_visible_documents(&mut self) {
        if (self.state.view != WorkspaceView::Editor && !self.workspace_panes_visible())
            || self.overlays.settings_overlay.is_some()
            || self.overlays.dialog.is_some()
            || self.overlays.search.is_some()
            || self.overlays.command.is_some()
            || self.overlays.object_picker.is_some()
            || self.overlays.global_import.is_some()
            || self.overlays.image_preview.is_some()
            || self.notification_open()
        {
            return;
        }
        let Some(root) = self.nav.unread_root.clone() else {
            return;
        };
        let mut changed = false;
        for path in self.visible_workspace_paths() {
            if let Some(token) = self.nav.unread.documents.get(&key(&path)) {
                let ready = self
                    .shell
                    .tabs()
                    .iter()
                    .find(|tab| tab.path().is_some_and(|p| key(p) == key(&path)))
                    .is_some_and(|tab| match &tab.kind {
                        TabKind::File { buffer, .. } => std::fs::read_to_string(&path)
                            .is_ok_and(|text| buffer.matches_saved(&text)),
                        TabKind::Viewer { content, .. } => match content {
                            crate::ui::viewer::Content::Pdf(state) => {
                                !state.loading
                                    && state.error.is_none()
                                    && state.ready.iter().any(Option::is_some)
                            }
                            crate::ui::viewer::Content::Spreadsheet(state) => {
                                !state.loading && state.error.is_empty()
                            }
                            crate::ui::viewer::Content::Image(state) => state.natural.is_some(),
                            crate::ui::viewer::Content::Unsupported { .. } => false,
                            _ => true,
                        },
                        _ => false,
                    });
                if !ready {
                    continue;
                }
                changed |= Store::new(&root).read(&path, token).unwrap_or(false);
            }
        }
        if changed {
            self.refresh_document_unread();
        }
    }

    pub(super) fn show_document_unread(&self) -> bool {
        crate::ui::settings_values::boolean("sidebar.showUnreadIndicators", true)
    }

    pub(super) fn paint_document_unread_tree(&mut self, layout: &SidebarLayout, p: &Palette) {
        if !self.show_document_unread() {
            return;
        }
        self.list.push_clip(layout.content);
        for (rect, hit) in &layout.entries {
            if let SidebarHit::Row(index) = hit {
                if self
                    .shell
                    .rows()
                    .get(*index)
                    .is_some_and(|row| self.nav.unread.has(&row.path))
                {
                    self.list.rounded_rect(
                        Rect::from_size(rect.right - 10.0, rect.top + 4.0, 6.0, 6.0),
                        3.0,
                        p.accent,
                    );
                }
            }
        }
        self.list.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reading_only_visible_documents_clears_ancestors_and_hiding_badges_keeps_state() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let temp_dir = tempfile::tempdir().unwrap();
        let temp = temp_dir.path().to_path_buf();
        let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
            temp.join("settings.json"),
        ))))
        .unwrap();
        app.shell.open_workspace(&temp, || {}).unwrap();
        let index = app.shell.create_library("knowledge-base", "情报").unwrap();
        let folder =
            PathBuf::from(&app.shell.workspace().unwrap().libraries[index].path).join("行业");
        std::fs::create_dir(&folder).unwrap();
        let a = folder.join("a.md");
        let b = folder.join("b.md");
        std::fs::write(&a, "# A\n内容").unwrap();
        std::fs::write(&b, "# B\n内容").unwrap();
        Store::new(&temp).mark(&[a.clone(), b.clone()]).unwrap();
        app.refresh_document_unread();
        assert!(app.nav.unread.has(&folder));
        app.shell.open_file_with_mode(&b, true);
        app.shell.open_file_with_mode(&a, true);
        app.state.view = WorkspaceView::Editor;
        app.shell.select_library(index);
        app.shell.refresh_tree();
        app.shell.expand_all();
        for _ in 0..200 {
            app.shell.poll_tree_loads();
            if !app.shell.tree_loading_pending() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        app.sync_state();
        let output = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/unread-qa");
        std::fs::create_dir_all(&output).unwrap();
        let snapshot = app.renderer.prepare_snapshot(1200, 800, 96.0).unwrap();
        app.paint(HWND::default()).unwrap();
        app.renderer
            .save_snapshot(&snapshot, &output.join("unread.png"))
            .unwrap();
        let dots = |app: &App| {
            app.list.cmds().iter().filter(|cmd| matches!(cmd,crate::ui::draw::DrawCmd::RoundedRect{rect,radius,..} if rect.width()==6.0 && rect.height()==6.0 && *radius==3.0)).count()
        };
        assert!(
            dots(&app) >= 5,
            "未读文档、文件夹和打开的文档标签应显示提示"
        );
        app.state.view = WorkspaceView::Home;
        app.acknowledge_visible_documents();
        assert_eq!(app.nav.unread.documents.len(), 2);
        app.state.view = WorkspaceView::Editor;
        app.acknowledge_visible_documents();
        assert!(!app.nav.unread.has(&a));
        assert!(app.nav.unread.has(&b));
        assert!(app.nav.unread.has(&folder));
        app.paint(HWND::default()).unwrap();
        app.renderer
            .save_snapshot(&snapshot, &output.join("one-read.png"))
            .unwrap();
        std::fs::write(&a, "# A 新版").unwrap();
        Store::new(&temp).mark(std::slice::from_ref(&a)).unwrap();
        app.refresh_document_unread();
        app.acknowledge_visible_documents();
        assert!(app.nav.unread.has(&a), "尚未显示新正文时不能清除未读");
        app.shell.open_file(&a);
        app.acknowledge_visible_documents();
        assert!(!app.nav.unread.has(&a));
        app.settings
            .set("app.sidebar.showUnreadIndicators", "false");
        app.load_chrome_settings();
        assert!(!app.show_document_unread());
        assert!(Store::new(&temp).snapshot().unwrap().has(&b));
        app.paint(HWND::default()).unwrap();
        assert_eq!(dots(&app), 0);
        app.renderer
            .save_snapshot(&snapshot, &output.join("hidden.png"))
            .unwrap();
        app.shell.open_file(&b);
        app.acknowledge_visible_documents();
        assert!(app.nav.unread.is_empty());
    }
}

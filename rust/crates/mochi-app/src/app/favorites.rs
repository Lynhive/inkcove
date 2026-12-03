//! 维护收藏列表，并处理收藏入口和知识库导航。
use super::*;

impl App {
    pub(super) fn favorite_menu_item(&self, path: &Path) -> MenuItem<MenuAction> {
        MenuItem::new(
            mochi_i18n::text(if self.shell.is_favorite(path) {
                "app.favorite.remove"
            } else {
                "app.favorite.add"
            })
            .to_owned(),
            MenuAction::ToggleFavorite(path.to_path_buf()),
        )
        .icon(Icon::STAR)
    }

    /// 已收藏路径的规范化键，供文件树和标签栏逐行比对（不触碰文件系统）。
    pub(super) fn favorite_keys(&self) -> std::collections::HashSet<String> {
        self.shell
            .favorite_paths()
            .iter()
            .map(|path| crate::ui::tree_preferences::path_key(path))
            .collect()
    }

    pub(super) fn toggle_favorite(&mut self, path: &Path) {
        let result = self.shell.toggle_favorite(path);
        self.reload_favorites();
        self.reload_home_dashboard();
        let (message, error) = match result {
            Ok(true) => (mochi_i18n::text("app.favorite.added").to_owned(), None),
            Ok(false) => (mochi_i18n::text("app.favorite.removed").to_owned(), None),
            Err(error) => {
                let message = mochi_i18n::message(
                    "app.favorite.operation_failed",
                    &[("error", error.to_string())],
                );
                (message.clone(), Some(message))
            }
        };
        if let Some(error) = error {
            self.views.favorites.error = error.clone();
            self.show_global_error_in(crate::ui::notifications::Category::Document, error);
        }
        self.state.status_text = message;
        // 星标立即出现在文件树与标签栏上。
        self.invalidate_main();
    }

    pub(super) fn reload_favorites(&mut self) {
        self.shell.reload_favorites();
        self.views.favorites.docs.clear();
        self.views.favorites.error = self.shell.favorites_error().to_owned();
        if let Some(ws) = self.shell.workspace() {
            let libraries = ws
                .libraries
                .iter()
                .map(|l| (l.name.clone(), PathBuf::from(&l.path)))
                .collect::<Vec<_>>();
            self.views.favorites.docs =
                views::favorites::collect(&self.shell.favorite_paths(), &ws.root, &libraries);
        }
        self.views.favorites.loaded = true;
    }

    pub(super) fn open_favorites(&mut self) {
        self.finish_sidebar_edit();
        self.shell.select_favorites();
        self.reset_file_sidebar();
        self.reload_favorites();
        self.sync_state();
    }

    pub(super) fn open_knowledge(&mut self) {
        let already_in_tree = self.is_in_directory_tree_page();
        self.finish_sidebar_edit();
        if already_in_tree {
            if let Some(type_id) = self.shell.scope_type_id().map(str::to_owned) {
                if self.shell.selected_library().is_some()
                    || self.shell.focused_tree_folder().is_some()
                {
                    self.side = SidebarState::default();
                }
                self.shell.select_type(&type_id);
            }
            self.sync_state();
            self.invalidate_main();
            return;
        }
        let was_favorites = self.shell.favorites_selected();
        self.shell.leave_favorites();
        self.shell.show_file_tab();
        if was_favorites {
            self.side = SidebarState::default();
        }
        self.outline.sidebar_active = false;
        self.state.sidebar_visible = true;
        self.state.view = WorkspaceView::Editor;
        self.focus = Focus::Main;
        self.invalidate_main();
        self.sync_state();
    }

    fn reset_file_sidebar(&mut self) {
        self.side = SidebarState::default();
        self.outline.sidebar_active = false;
        self.state.sidebar_visible = true;
        self.state.view = WorkspaceView::Editor;
        self.focus = Focus::Main;
        self.invalidate_main();
    }

    pub(super) fn on_document_list_context(&mut self, x: f32, y: f32) {
        let path = match self.views.recent_layout.hit(x, y) {
            Some(views::recent::Hit::Doc(i)) => self
                .views
                .recent
                .filtered()
                .get(i)
                .map(|doc| doc.path.clone()),
            _ => None,
        };
        if let Some(path) = path {
            self.overlays.menu = Some(Menu::open_at(
                vec![self.favorite_menu_item(&path)],
                x,
                y,
                self.renderer.viewport(),
            ));
        }
    }

    pub(super) fn open_dashboard_document(&mut self, path: &Path) {
        if self.shell.favorites_selected() {
            self.side = SidebarState::default();
            self.outline.sidebar_active = false;
        }
        self.shell.leave_favorites();
        // 按路径匹配目标库，因为不同类型的库可能存在同名情况。
        let library = self.shell.workspace().and_then(|ws| {
            ws.libraries
                .iter()
                .enumerate()
                .filter(|(_, lib)| path.starts_with(&lib.path))
                .max_by_key(|(_, lib)| lib.path.len())
                .map(|(index, _)| index)
        });
        if let Some(index) = library {
            self.shell.select_library(index);
        }
        if self.open_file_from_ui(path) {
            self.state.view = WorkspaceView::Editor;
            self.focus = Focus::Main;
            self.invalidate_main();
            self.sync_state();
        } else {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                self.shell.status().to_owned(),
            );
            self.reload_favorites();
        }
    }
}

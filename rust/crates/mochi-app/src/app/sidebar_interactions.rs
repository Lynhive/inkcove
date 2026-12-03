//! 处理侧边栏点击、展开和文件树拖放。
use super::*;

impl App {
    pub(super) fn on_sidebar_click(&mut self, x: f32, y: f32) {
        if self.plugin_sidebar_click(x, y) {
            return;
        }
        let Some(hit) = self.side.layout.hit(x, y) else {
            return;
        };
        let hit = match hit {
            SidebarHit::Row(i) | SidebarHit::RowChevron(i) => {
                let Some(row) = self
                    .side
                    .layout
                    .row_path(i)
                    .and_then(|path| self.shell.rows().iter().position(|row| row.path == path))
                else {
                    return;
                };
                if matches!(hit, SidebarHit::RowChevron(_)) {
                    SidebarHit::RowChevron(row)
                } else {
                    SidebarHit::Row(row)
                }
            }
            hit => hit,
        };
        match hit {
            SidebarHit::Back => self.run_menu_action(MenuAction::LeaveTreeFolder),
            SidebarHit::Title => {
                if self.shell.favorites_selected() {
                    return;
                }
                self.finish_sidebar_edit();
                self.open_sidebar_scope_menu();
            }
            SidebarHit::ExpandAll => {
                self.shell.step_tree_levels(&mut self.side.expanding_levels);
            }
            SidebarHit::Refresh => {
                self.shell.refresh_tree();
                self.sync_state();
            }
            SidebarHit::Search => {
                self.focus = Focus::SidebarSearch;
                if let Some(r) = self.side.layout.rect_of(SidebarHit::Search) {
                    // 文字起点 = 框左 + pl-8
                    self.side.search.click(x - (r.left + 32.0), false);
                }
            }
            SidebarHit::SearchClear => {
                self.side.search.clear();
                self.side.scroll = 0.0;
            }
            SidebarHit::RowChevron(i) => {
                self.shell.select(i);
                self.shell.toggle(i);
            }
            SidebarHit::Row(i) => {
                self.begin_sidebar_tree_drag(i, x, y);
            }
            SidebarHit::Editor => {
                self.focus = Focus::SidebarEditor;
                if let (Some(e), Some(left)) = (
                    self.side.editing.as_mut(),
                    self.side.layout.editor_text_left(),
                ) {
                    e.field.click(x - left, false);
                }
            }
            SidebarHit::Blank => {
                self.focus = Focus::Main;
            }
        }
    }

    pub(super) fn begin_sidebar_tree_drag(&mut self, row: usize, x: f32, y: f32) {
        // 搜索结果和收藏树并不是完整的同级列表，拖放会让落点语义含混，保留单击。
        if self.shell.favorites_selected()
            || !sidebar::effective_tree_query(self.side.search.text()).is_empty()
            || self.side.editing.is_some()
        {
            self.activate_sidebar_row(row);
            return;
        }
        let Some(source_row) = self.shell.rows().get(row).cloned() else {
            return;
        };
        let Some(workspace_root) = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
        else {
            return;
        };
        let source = source_row.path;
        self.shell.select(row);
        self.side.tree_drag = Some(SidebarTreeDrag {
            source_path: source,
            source_is_dir: source_row.is_dir,
            source_is_mapped_folder: source_row.is_mapped_folder,
            workspace_root,
            start_x: x,
            start_y: y,
            pointer_x: x,
            pointer_y: y,
            pressed_at: std::time::Instant::now(),
            active: false,
            drop: None,
        });
        if source_row.is_mapped_folder {
            self.side.tree_drag_timer = Some(MAPPED_FOLDER_HOLD_MS);
        }
        // 立即请求鼠标捕获；普通行越过移动阈值开始拖动，映射目录还支持长按启动。
        self.drag = Some(Drag {
            target: DragTarget::SidebarTree,
            grab_offset: 0.0,
        });
    }

    pub(super) fn activate_sidebar_row(&mut self, row: usize) {
        // 目录切换展开，文件单击即打开标签。
        self.shell.select(row);
        let Some(item) = self.shell.rows().get(row) else {
            return;
        };
        if item.is_dir {
            self.shell.toggle(row);
        } else {
            let path = item.path.clone();
            if self.open_file_from_ui(&path) {
                self.invalidate_main();
                self.state.view = WorkspaceView::Editor;
                self.sync_state();
            }
        }
        self.focus = Focus::Main;
    }

    pub(super) fn update_sidebar_tree_drag(&mut self, x: f32, y: f32) -> bool {
        let workspace_root = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.as_path());
        if self.side.tree_drag.as_ref().is_some_and(|drag| {
            workspace_root.is_none_or(|root| root != drag.workspace_root.as_path())
        }) {
            self.cancel_sidebar_tree_drag();
            return true;
        }
        let Some(drag) = self.side.tree_drag.as_mut() else {
            return false;
        };
        drag.pointer_x = x;
        drag.pointer_y = y;
        if !drag.active {
            let dx = x - drag.start_x;
            let dy = y - drag.start_y;
            let moved = dx.hypot(dy) >= TREE_DRAG_THRESHOLD;
            let held = drag.source_is_mapped_folder
                && drag.pressed_at.elapsed()
                    >= std::time::Duration::from_millis(u64::from(MAPPED_FOLDER_HOLD_MS));
            if !moved && !held {
                return false;
            }
            drag.active = true;
        }
        let next = self.side.layout.drop_row(x, y).and_then(|(row, rect)| {
            let path = self.side.layout.row_path(row)?;
            let target = self.shell.rows().iter().find(|row| row.path == path)?;
            if (target.is_mapped_folder && !drag.source_is_mapped_folder)
                || target.path == drag.source_path
                || (drag.source_is_dir && target.path.starts_with(&drag.source_path))
            {
                None
            } else {
                // 行内按上 30%、中间 40%、下 30% 分成三段。
                let center_band = rect.height() * 0.20;
                let middle = (rect.top + rect.bottom) / 2.0;
                let kind = if target.is_dir
                    && !target.is_mapped_folder
                    && (y - middle).abs() <= center_band
                {
                    SidebarTreeDropKind::Into
                } else if y < middle {
                    SidebarTreeDropKind::Before
                } else {
                    SidebarTreeDropKind::After
                };
                Some(SidebarTreeDrop {
                    path: target.path.clone(),
                    kind,
                })
            }
        });
        if drag.drop == next {
            if drag.source_is_mapped_folder {
                self.side.tree_drag_timer = Some(40);
            }
            return false;
        }
        drag.drop = next;
        if drag.source_is_mapped_folder {
            self.side.tree_drag_timer = Some(40);
        }
        true
    }

    pub(super) fn sidebar_tree_drag_timer(&mut self) {
        let Some(drag) = self.side.tree_drag.as_ref() else {
            self.side.tree_drag_timer = None;
            return;
        };
        if self
            .shell
            .workspace()
            .is_none_or(|workspace| workspace.root != drag.workspace_root)
        {
            self.cancel_sidebar_tree_drag();
            return;
        }
        let (x, y) = (drag.pointer_x, drag.pointer_y);
        self.update_sidebar_tree_drag(x, y);
        self.side.tree_drag_timer = self
            .side
            .tree_drag
            .as_ref()
            .filter(|drag| drag.source_is_mapped_folder)
            .map(|_| 40);
    }

    pub(super) fn finish_sidebar_tree_drag(&mut self) {
        let Some(drag) = self.side.tree_drag.take() else {
            return;
        };
        self.side.tree_drag_timer = None;
        if self
            .shell
            .workspace()
            .is_none_or(|workspace| workspace.root != drag.workspace_root)
        {
            return;
        }
        if !drag.active {
            if let Some(row) = self
                .shell
                .rows()
                .iter()
                .position(|row| row.path == drag.source_path)
            {
                self.activate_sidebar_row(row);
            }
            return;
        }
        let Some(drop) = drag.drop else {
            return;
        };
        let target = drop.path;
        let position = match drop.kind {
            SidebarTreeDropKind::Before => TreeDropPosition::Before,
            SidebarTreeDropKind::After => TreeDropPosition::After,
            SidebarTreeDropKind::Into => TreeDropPosition::Into,
        };
        if !self.shell.manual_sort_enabled()
            && matches!(position, TreeDropPosition::Before | TreeDropPosition::After)
        {
            self.show_global_notice("当前按名称排序\n切换为手动排序后，可拖拽调整顺序");
            return;
        }
        let result = if drag.source_is_mapped_folder {
            self.shell
                .move_mapped_folder_for_tree_drop(&drag.source_path, &target, position)
        } else {
            self.shell
                .move_for_tree_drop(&drag.source_path, &target, position)
        };
        match result {
            Ok(destination) => {
                if let Some(row) = self
                    .shell
                    .rows()
                    .iter()
                    .position(|row| row.path == destination)
                {
                    self.shell.select(row);
                }
                self.side.hover = None;
                self.sync_state();
                self.invalidate_main();
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::System,
                mochi_i18n::message("app.sidebar.move_failed", &[("error", error.to_string())]),
            ),
        }
    }

    pub fn cancel_sidebar_tree_drag(&mut self) -> bool {
        self.side.tree_drag_timer = None;
        let changed = self.side.tree_drag.take().is_some();
        if self
            .drag
            .is_some_and(|drag| drag.target == DragTarget::SidebarTree)
        {
            self.drag = None;
        }
        changed
    }

    pub(super) fn start_sidebar_edit(&mut self, kind: EditKind, initial: &str) {
        // Retire a closing menu before assigning the newly opened field's focus.
        // Otherwise its delayed scope pop restores the previous editor focus.
        self.overlays.menu = None;
        self.sync_input_scopes();
        self.cancel_sidebar_tree_drag();
        // 目录下新建：先把目录展开，输入框才有地方出现在它的子项中
        if let EditKind::NewFile { parent } | EditKind::NewFolder { parent } = &kind {
            if !parent.as_os_str().is_empty() {
                self.shell.expand(parent);
            }
        }
        self.side.editing = Some(Editing::new(kind, initial));
        self.side.reveal_editor = true;
        self.focus = Focus::SidebarEditor;
        self.sync_input_scopes();
        self.invalidate_main();
    }

    /// 提交内联编辑。返回 `true` 表示编辑框应关闭。
    pub(super) fn confirm_sidebar_edit(&mut self) -> bool {
        let Some(e) = self.side.editing.as_mut() else {
            return true;
        };
        let is_folder = matches!(e.kind, EditKind::NewFolder { .. })
            || matches!(e.kind, EditKind::Rename { row } if self.shell.rows().get(row).map(|r| r.is_dir).unwrap_or(false));
        let is_mapped_folder = matches!(
            e.kind,
            EditKind::Rename { row }
                if self
                    .shell
                    .rows()
                    .get(row)
                    .is_some_and(|r| r.is_mapped_folder)
        );
        let extension = if let EditKind::Rename { row } = &e.kind {
            self.shell
                .rows()
                .get(*row)
                .map(|row| {
                    let file_name = row
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| row.name.clone());
                    let name_lc = file_name.to_ascii_lowercase();
                    if name_lc.len() > ".link.json".len() && name_lc.ends_with(".link.json") {
                        ".link.json".to_owned()
                    } else {
                        row.path
                            .extension()
                            .map(|extension| format!(".{}", extension.to_string_lossy()))
                            .unwrap_or_default()
                    }
                })
                .unwrap_or_default()
        } else {
            sidebar::default_document_extension().to_owned()
        };
        let name =
            match sidebar::finalize_name_with_extension(e.field.text(), is_folder, &extension) {
                Ok(n) => n,
                Err(err) => {
                    e.error = err.to_owned();
                    return false;
                }
            };
        let kind = e.kind.clone();
        let result: anyhow::Result<Option<PathBuf>> = match kind {
            EditKind::NewFile { parent } => self.shell.create_file(&parent, &name).map(Some),
            EditKind::NewFolder { parent } => {
                self.shell.create_folder(&parent, &name).map(|_| None)
            }
            EditKind::Rename { row } => {
                let Some(from) = self.shell.rows().get(row).map(|r| r.path.clone()) else {
                    return true;
                };
                if is_mapped_folder {
                    self.rename_mapped_folder_mount(&from, &name).map(|_| None)
                } else {
                    let renamed = self.shell.rename(&from, &name);
                    if renamed.is_ok() {
                        self.remember_split_active();
                    }
                    renamed.map(|_| None)
                }
            }
        };
        match result {
            Ok(created) => {
                self.side.editing = None;
                self.focus = Focus::Main;
                if let Some(path) = created {
                    if self.open_file_from_ui(&path) {
                        self.state.view = WorkspaceView::Editor;
                    }
                }
                self.invalidate_main();
                self.sync_state();
                true
            }
            Err(err) => {
                if let Some(e) = self.side.editing.as_mut() {
                    e.error = err.to_string();
                }
                false
            }
        }
    }

    /// 失焦：有内容就确认，否则取消（`InlineEditor.handleBlur`）。
    pub(super) fn finish_sidebar_edit(&mut self) {
        let has_text = self
            .side
            .editing
            .as_ref()
            .map(|e| !e.field.text().trim().is_empty())
            .unwrap_or(false);
        if !has_text || !self.confirm_sidebar_edit() {
            self.side.editing = None;
            if self.focus == Focus::SidebarEditor {
                self.focus = Focus::Main;
            }
        }
    }

    pub(super) fn rename_mapped_folder_mount(
        &mut self,
        source_path: &Path,
        raw_name: &str,
    ) -> anyhow::Result<()> {
        let name = raw_name.trim();
        if name.is_empty() || name.chars().any(|c| matches!(c, '/' | '\\' | '\0')) {
            anyhow::bail!(mochi_i18n::text("ui.sidebar.error.name_invalid"));
        }
        let Some(ws_root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            anyhow::bail!(mochi_i18n::text("app.workspace.open_first"));
        };
        let service = mochi_core::mapped_folders::Service::new(&ws_root);
        let mut config = service.load()?;
        let target_canon = source_path
            .canonicalize()
            .unwrap_or_else(|_| source_path.to_path_buf());
        let Some(idx) = config.folders.iter().position(|f| {
            let src = Path::new(&f.source)
                .canonicalize()
                .unwrap_or_else(|_| PathBuf::from(&f.source));
            mochi_core::paths::paths_equal(&src, &target_canon)
        }) else {
            anyhow::bail!("映射文件夹不存在");
        };
        let parent_dir = config.folders[idx].parent().to_path_buf();
        let lib_dir = PathBuf::from(&config.folders[idx].library_path);
        let self_id = config.folders[idx].id.clone();
        if config.folders.iter().any(|other| {
            other.id != self_id
                && mochi_core::paths::paths_equal(Path::new(&other.library_path), &lib_dir)
                && mochi_core::paths::paths_equal(other.parent(), &parent_dir)
                && other.name.eq_ignore_ascii_case(name)
        }) {
            anyhow::bail!("同级目录下已存在同名映射文件夹");
        }
        config.folders[idx].name = name.to_owned();
        service.save(&config)?;
        self.shell.refresh_tree();
        Ok(())
    }

    pub(super) fn unmap_mapped_folder_if_root(&mut self, path: &Path) -> bool {
        let Some(ws_root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return false;
        };
        let service = mochi_core::mapped_folders::Service::new(&ws_root);
        let Ok(mut config) = service.load() else {
            return false;
        };
        let target_canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let before = config.folders.len();
        config.folders.retain(|f| {
            let src = Path::new(&f.source)
                .canonicalize()
                .unwrap_or_else(|_| PathBuf::from(&f.source));
            !mochi_core::paths::paths_equal(&src, &target_canon)
        });
        if config.folders.len() == before {
            return false;
        }
        if let Err(error) = service.save(&config) {
            if let Some(dialog) = self.overlays.dialog.as_mut() {
                dialog.error = error.to_string();
            }
            return true;
        }
        self.close_dialog();
        self.shell.refresh_tree();
        self.invalidate_main();
        self.sync_state();
        self.state.status_text = if mochi_i18n::locale().starts_with("en") {
            "Unmapped external folder (source directory preserved)".into()
        } else {
            "已移除外部文件夹映射（原目录完整保留）".into()
        };
        true
    }

    pub(super) fn mapped_folder_menu_items(path: &std::path::Path) -> Vec<MenuItem<MenuAction>> {
        let p = path.to_path_buf();
        let mut items = vec![
            MenuItem::new(
                mochi_i18n::text("app.tree.enter_folder"),
                MenuAction::EnterTreeFolder(p.clone()),
            )
            .icon(Icon::FOLDER_OPEN),
            MenuItem::new(
                mochi_i18n::text("app.menu.open_folder_as_base"),
                MenuAction::OpenFolderAsBase(p.clone()),
            )
            .icon(Icon::TABLE),
            MenuItem::new(
                mochi_i18n::text("app.menu.new_mapped_folder"),
                MenuAction::NewMappedFolder(p.clone()),
            )
            .icon(Icon::FOLDER_COG),
        ];
        let mut appearance = Self::tree_appearance_menu_items(path, true);
        if let Some(first) = appearance.first_mut() {
            first.separator_before = true;
        }
        items.extend(appearance);
        items.extend([
            MenuItem::new(
                mochi_i18n::text("app.menu.copy_path"),
                MenuAction::CopyPath(p.clone()),
            )
            .icon(Icon::COPY)
            .separated(),
            MenuItem::new(
                mochi_i18n::text("app.menu.copy_mochi_link"),
                MenuAction::CopyMochiUrl(p.clone(), true),
            )
            .icon(Icon::LINK2),
            MenuItem::new(
                mochi_i18n::text("app.menu.show_in_file_manager"),
                MenuAction::ShowInExplorer(p.clone()),
            )
            .icon(Icon::FOLDER_OPEN),
            MenuItem::new(
                mochi_i18n::text("app.menu.ai_permissions"),
                MenuAction::AiPermission(p.clone()),
            )
            .icon(Icon::SHIELD)
            .separated(),
            MenuItem::new(
                mochi_i18n::text("app.menu.properties"),
                MenuAction::Properties(p),
            )
            .icon(Icon::INFO)
            .separated(),
        ]);
        items
    }

    pub(super) fn expand_and_find_revealed_row(
        &mut self,
        root: &Path,
        parents: Vec<PathBuf>,
        target_path: &Path,
    ) -> Option<usize> {
        for parent in parents {
            let dir_name = parent
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if dir_name.len() > 5
                && dir_name.starts_with('.')
                && dir_name.to_ascii_lowercase().ends_with(".sub")
            {
                if let Some(grand) = parent.parent() {
                    self.shell
                        .expand(&grand.join(&dir_name[1..dir_name.len() - 4]));
                }
                continue;
            }
            if parent
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("documents"))
            {
                let stem = parent.with_extension("");
                let mut matched_doc = false;
                if stem.is_file() {
                    self.shell.expand(&stem);
                    matched_doc = true;
                }
                for ext in ["md", "mc", "mcb", "markdown"] {
                    let doc_parent = stem.with_extension(ext);
                    if self.shell.rows().iter().any(|r| {
                        r.has_children && mochi_core::paths::paths_equal(&r.path, &doc_parent)
                    }) {
                        self.shell.expand(&doc_parent);
                        matched_doc = true;
                    }
                }
                if !matched_doc {
                    self.shell.expand(&parent);
                }
                continue;
            }
            self.shell.expand(&parent);
        }
        let target_fwd = mochi_core::paths::to_forward_slashes(&target_path.to_string_lossy());
        for (rel_parent, children) in mochi_core::sub_documents::load(root).relations.iter() {
            if children.iter().any(|c| {
                mochi_core::paths::paths_equal(Path::new(c), target_path) || c == &target_fwd
            }) {
                self.shell
                    .expand(&mochi_core::paths::normalize_native_path(Path::new(
                        rel_parent,
                    )));
            }
        }
        let visible_all = sidebar::visible_rows(self.shell.rows(), "");
        visible_all
            .into_iter()
            .find(|&idx| mochi_core::paths::paths_equal(&self.shell.rows()[idx].path, target_path))
            .or_else(|| {
                self.shell
                    .rows()
                    .iter()
                    .position(|entry| mochi_core::paths::paths_equal(&entry.path, target_path))
            })
    }
}
